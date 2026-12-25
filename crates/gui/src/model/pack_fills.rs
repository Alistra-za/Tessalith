//! Per-output packing fills and the `_rmaos`/`_rfaos` choice (packing-fills Task 2, DECISIONS Note R-fills-1).
//!
//! A fill and a recipe are fields of the packed output's own `[files."<folder>/<base>_<suffix>"]` entry. The
//! engine reads `packing.recipe` from either packed key (`_rfaos` wins), so the GUI writes it on the key of the
//! recipe it picks and removes it from the other: the two never disagree, and the key that holds the choice is
//! the one the output has after the re-plan (a recipe left on the other key would show up as an unmatched entry).
//!
//! Picking `_rfaos` also moves the set to Advanced skin, but only through the engine: with the recipe resolved to
//! `rfaos` it suggests `skin_albedo` and `skin_sk` for the members whose sub-type is inferred, so nothing else is
//! written and a member the user set stays put.
use super::file_tables::{table_value, unusable, RowTables};
use super::items::key_of;
use super::AppModel;
use crate::project::ProjectDoc;
use engine::config::{PackRecipe, RawMap, Target};
use engine::helper::{fills_value, FillTarget, HelperRole, HelperSel, FILLS_FIELD, ROLE_FIELD};
use engine::pack::{recipes_for_sel, ChannelSource, RawInput, RecipeKind};
use engine::policy::ResolvedJob;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

/// The role each channel of a packed output holds, R to A, where a fill can stand in for a missing source.
/// `ChannelSource::Default` carries no role, so this table names it. The env-mask `_m` and the parallax map have
/// nothing to fill; the complex `_m` has no fuzz or AO channel and its R (the env mask) takes the metallic fill.
pub fn channel_roles(kind: RecipeKind) -> [Option<RawMap>; 4] {
    use RawMap::*;
    match kind {
        RecipeKind::Rmaos => [Some(Roughness), Some(Metallic), Some(Ao), Some(Specular)],
        RecipeKind::Rfaos => [Some(Roughness), Some(Fuzz), Some(Ao), Some(Specular)],
        RecipeKind::CpmM => [None, Some(Glossiness), Some(Metallic), Some(Height)],
        RecipeKind::Parallax | RecipeKind::VanillaM => [None; 4],
    }
}

/// The engine's reason (`PACK-RECIPE-UNBUILDABLE`) shown when RFAOS cannot be built.
pub const RFAOS_UNBUILDABLE: &str = "RFAOS needs a roughness, glossiness or AO source";

/// The same for RMAOS, which the engine leaves unbuilt without a word.
const RMAOS_UNBUILDABLE: &str = "RMAOS needs a roughness, glossiness, AO or metallic source";

/// Why a recipe change is off where the one name every first source gives the output is another texture's too (Note PU11).
const NAME_TAKEN: &str = "A packing recipe change is written under the texture's name without a file extension, and that name also belongs to another texture.";

/// The role whose fill the engine inverts for a channel of `role` that has no fill of its own.
fn inverse(role: RawMap) -> Option<RawMap> {
    match role {
        RawMap::Roughness => Some(RawMap::Glossiness),
        RawMap::Glossiness => Some(RawMap::Roughness),
        _ => None,
    }
}

/// The fields a fill of the channel `role` can stand in: its own, which wins, then the inverse one.
pub(super) fn fill_fields(role: RawMap) -> impl Iterator<Item = String> {
    [Some(role), inverse(role)]
        .into_iter()
        .flatten()
        .map(fill_field)
}

/// The inverse fill `tables` hold for the channel `role`: its field and the value it gives the channel.
fn inverse_fill(p: &ProjectDoc, tables: &RowTables, role: RawMap) -> Option<(String, Value)> {
    let field = fill_field(inverse(role)?);
    let v = tables.own_value(p, &field)?.as_u64()?;
    Some((field, json!(255u64.checked_sub(v)?)))
}

/// Whether a direct fill decides the channel `role` of `job`, so that an inverse one, which the engine asks last, has no
/// effect. It can come from a preset, `[subtypes]` or `[defaults]` as well as from the output's own tables. The landed
/// channel says which fill won: the profile can hold one of a rule that matched only after the packing.
pub(super) fn has_direct_fill(job: &ResolvedJob, role: RawMap) -> bool {
    let landed = job.pack.as_ref().and_then(|p| {
        let mut channels = channel_roles(p.kind).into_iter().zip(&p.channels);
        channels.find(|(r, _)| *r == Some(role)).map(|(_, c)| c)
    });
    match landed {
        Some(ChannelSource::Fill { role: won, .. }) => *won == role,
        _ => job.profile.packing.fill.get(role).is_some(),
    }
}

fn role_name(role: RawMap) -> String {
    role.id().to_owned()
}

fn fill_field(role: RawMap) -> String {
    format!("packing.fill.{}", role.id())
}

/// `(<folder>/<base>, the recipe the key names)` of a cs packed key.
fn split_packed_key(key: &str) -> Option<(&str, RecipeKind)> {
    if let Some(base) = key.strip_suffix("_rmaos") {
        Some((base, RecipeKind::Rmaos))
    } else {
        key.strip_suffix("_rfaos").map(|b| (b, RecipeKind::Rfaos))
    }
}

fn kind_of(choice: PackRecipe) -> Option<RecipeKind> {
    match choice {
        PackRecipe::Rmaos => Some(RecipeKind::Rmaos),
        PackRecipe::Rfaos => Some(RecipeKind::Rfaos),
        PackRecipe::Auto => None,
    }
}

/// The `packing.recipe` written on the `[files]` entry `{base}_{suffix}`, `Auto` when none or unreadable: the one
/// parse `explicit_recipe` and `recipe_written` share (final wave Group 8, ledger 129).
fn written_recipe(value: Option<serde_json::Value>) -> PackRecipe {
    value
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or(PackRecipe::Auto)
}

/// A switch to another recipe that can be made.
struct Switch {
    /// The key of the output it packs, and the tables of that output and of the other one.
    key: String,
    to: RowTables<'static>,
    other: RowTables<'static>,
    /// The one fill each channel of the new recipe keeps, by its field.
    fills: Vec<(RawMap, String, Value)>,
    /// The fills the switch removes or replaces, for the card.
    notes: Vec<String>,
}

impl AppModel {
    /// The tables of the `_rfaos` and the `_rmaos` output of the set `base`.
    fn recipe_pair(&self, base: &str) -> [RowTables<'static>; 2] {
        ["rfaos", "rmaos"].map(|s| self.packed_tables(&format!("{base}_{s}")))
    }

    /// The switch of the set `base` from the recipe `current` to `new`, or why it cannot be made: its choice, or a fill it
    /// takes along, has no table to go to, or a shared one would still decide, or a fill it would move, drop or write over
    /// can't be used (Note PV).
    fn recipe_switch(
        &self,
        p: &ProjectDoc,
        base: &str,
        current: RecipeKind,
        new: RecipeKind,
    ) -> Result<Switch, String> {
        let [rfaos, rmaos] = self.recipe_pair(base);
        let (to, other) = match new {
            RecipeKind::Rfaos => (rfaos, rmaos),
            _ => (rmaos, rfaos),
        };
        let from = format!("{base}_{}", current.suffix());
        let job = self.packed_job(&from);
        // The fill in force: a table under another extension can hold one that sorts after it and never applied.
        let applied = job.map(|_| RowTables::Own(self.file_tables(&from)));
        let sources = || applied.iter().chain([&other]);
        let (mut fills, mut notes) = (vec![], vec![]);
        let roles: Vec<RawMap> = (channel_roles(new).into_iter().flatten())
            .filter(|_| current != new)
            .collect();
        if current != new {
            let held = |t: &RowTables, r: RawMap| t.skipped(p, &fill_field(r));
            let mut from = RawMap::ALL.into_iter();
            let mut into = roles.iter().flat_map(|r| [Some(*r), inverse(*r)]).flatten();
            let place = from
                .find_map(|r| sources().find_map(|t| held(t, r)))
                .or_else(|| into.find_map(|r| held(&to, r)));
            if let Some(place) = place {
                return Err(unusable(&place));
            }
            let recipe = new.suffix().to_uppercase();
            let kept = |r: RawMap| roles.contains(&r) || inverse(r).is_some();
            for r in RawMap::ALL.into_iter().filter(|r| !kept(*r)) {
                if other.own_value(p, &fill_field(r)).is_some() {
                    let role = role_name(r);
                    notes.push(format!(
                        "{role} fill removed ({recipe} has no {role} channel)"
                    ));
                }
            }
        }
        for r in roles {
            let (role, field) = (role_name(r), fill_field(r));
            let masked = job.is_some_and(|j| has_direct_fill(j, r));
            let direct = |t: &RowTables| t.own_value(p, &field);
            let held = |t: &RowTables| {
                let inverted = || inverse_fill(p, t, r).filter(|_| !masked).map(|f| f.1);
                direct(t).or_else(inverted)
            };
            let in_force = applied.as_ref().and_then(held);
            // A fill that never applied gives way to any the new name holds.
            let dormant = in_force.is_none();
            let moved = in_force.or_else(|| held(&other));
            if moved.is_none() && sources().any(|t| inverse_fill(p, t, r).is_some()) {
                let name = inverse(r).map_or_else(String::new, role_name);
                notes.push(format!(
                    "{name} fill removed (a {role} fill from outside the file's entry was in force)"
                ));
            }
            // An inverse fill waiting under the new name keeps its spelling: what the new output inherits is not known
            // yet, and a direct fill there would mask it.
            let (there, waiting) = (direct(&to), inverse_fill(p, &to, r));
            let stays = there.is_some() || (dormant && waiting.is_some());
            let had = there.as_ref().or(waiting.as_ref().map(|w| &w.1));
            if let (Some(a), Some(b)) = (&moved, had.filter(|b| moved.as_ref() != Some(*b))) {
                let entry = new.suffix();
                notes.push(if stays {
                    format!("{role} fill {a} not moved: the _{entry} entry already had {b}")
                } else {
                    format!("{role} fill {a} replaced the {b} the _{entry} entry had")
                });
            }
            let moved = moved.filter(|_| !stays);
            let kept = (there.or(moved)).map(|v| (field.clone(), v)).or_else(|| {
                let (f, _) = waiting?;
                let v = to.own_value(p, &f)?;
                Some((f, v))
            });
            fills.extend(kept.map(|(f, v)| (r, f, v)));
        }
        // The `_rfaos` table wins over the `_rmaos` one, so one another texture shares would still decide.
        let wins = || {
            (new == RecipeKind::Rmaos)
                .then(|| other.shared_sets(p, "packing.recipe"))
                .flatten()
        };
        if to.unnamed() {
            return Err(NAME_TAKEN.into());
        }
        let off = to.why(p, "packing.recipe").or_else(wins);
        match off.or_else(|| fills.iter().find_map(|(_, f, _)| to.why(p, f))) {
            Some(why) => Err(why.to_string()),
            None => Ok(Switch {
                key: format!("{base}_{}", new.suffix()),
                to,
                other,
                fills,
                notes,
            }),
        }
    }

    /// Why the recipe of the packed output `packed_key` cannot follow another edit to `choice`: `set_packing_recipe` would
    /// refuse, or write over a recipe that can't be used, which only the user's own pick of it does (Note PV). Nothing for
    /// a choice it makes no switch for: one the maps cannot build keeps the recipe there is.
    pub(super) fn recipe_off(&self, packed_key: &str, choice: PackRecipe) -> Option<String> {
        let (new, (base, current)) = (kind_of(choice)?, split_packed_key(packed_key)?);
        let p = self.project.as_ref()?;
        if self.target != Target::Cs
            || p.read_only()
            || self.recipe_unbuildable(packed_key, new).is_some()
        {
            return None;
        }
        self.recipe_switch(p, base, current, new).err().or_else(|| {
            let mut pair = self.recipe_pair(base).into_iter();
            let place = pair.find_map(|t| t.skipped(p, "packing.recipe"))?;
            Some(unusable(&place))
        })
    }

    /// The recipe a packed output was explicitly given: the `_rfaos` key wins, then the `_rmaos` key, then the
    /// output's own resolved `packing.recipe` (a project or preset value). `Auto` when nobody chose.
    pub fn explicit_recipe(&self, packed_key: &str) -> PackRecipe {
        let (Some(p), Some((base, _))) = (self.project.as_ref(), split_packed_key(packed_key))
        else {
            return PackRecipe::Auto;
        };
        let [on_rfaos, on_rmaos] =
            (self.recipe_pair(base)).map(|t| written_recipe(t.own_value(p, "packing.recipe")));
        if on_rfaos != PackRecipe::Auto {
            return on_rfaos;
        }
        if on_rmaos != PackRecipe::Auto {
            return on_rmaos;
        }
        self.item(packed_key)
            .and_then(|i| i.job.as_ref())
            .map_or(PackRecipe::Auto, |j| j.profile.packing.recipe)
    }

    /// Fill (`Some`) or reset (`None`) one channel of the packed output `packed_key`, as one undo step. It edits
    /// `sdc.toml` only, so it works while `sdc-project.toml` is read-only.
    pub fn set_pack_fill(&mut self, packed_key: &str, role: RawMap, value: Option<u8>) {
        if self.project.as_ref().is_none_or(ProjectDoc::read_only) {
            return;
        }
        let field = fill_field(role);
        if value.is_some() {
            if let Some(why) = self.row_off(packed_key, &field) {
                return self.refuse(packed_key, &field, &why);
            }
        }
        let tables = self.row_tables(packed_key, &field);
        self.dropped_fills.remove(packed_key);
        self.edit_docs("Fill value", None, true, move |p, _| {
            for f in fill_fields(role).skip(1) {
                tables.clear(p, &[&f]);
            }
            match value {
                Some(v) => tables.set(p, &field, &json!(v)),
                None => tables.reset(p, &field, &[]),
            }
        });
    }

    /// Why the set of the cs packed output `packed_key` cannot build `_rfaos`, if it cannot (final review I2). `_rfaos`
    /// has no metallic channel, so a metallic-only set gets `PACK-RECIPE-UNBUILDABLE` and keeps `_rmaos`. `None` when
    /// there is nothing to judge (no planned packed job).
    pub fn rfaos_unbuildable(&self, packed_key: &str) -> Option<&'static str> {
        self.recipe_unbuildable(packed_key, RecipeKind::Rfaos)
    }

    /// Why a written recipe `new` would not give the set of `packed_key` that output: the engine's rule
    /// (`recipes_for_sel`) on the set's raw maps and what `sdc.toml` requests of each.
    fn recipe_unbuildable(&self, packed_key: &str, new: RecipeKind) -> Option<&'static str> {
        let item = self.item(packed_key)?;
        if item.job.as_ref()?.pack.as_ref()?.kind == new {
            return None;
        }
        // The engine falls back to `auto` for an `rfaos` it cannot start, never for an `rmaos` (`chosen_recipe`).
        let (picks, why) = match new {
            RecipeKind::Rfaos => (
                &[PackRecipe::Rfaos, PackRecipe::Auto][..],
                RFAOS_UNBUILDABLE,
            ),
            _ => (&[PackRecipe::Rmaos][..], RMAOS_UNBUILDABLE),
        };
        let (raw, sel) = self.raw_maps(item.set_key.as_deref()?);
        let built = picks.iter().any(|pick| {
            let recipes = recipes_for_sel(Target::Cs, &raw, *pick, false, &sel).0;
            recipes.iter().any(|r| r.kind == new)
        });
        (!built).then_some(why)
    }

    /// The raw maps the set `set` can pack from, with what `sdc.toml` requests of each. A fuzz map counts only with a role
    /// set by hand: whether the engine counts another depends on what the edit itself changes (Note PU11).
    fn raw_maps(&self, set: &str) -> (Vec<RawInput>, BTreeMap<std::path::PathBuf, HelperSel>) {
        let (mut raw, mut sel) = (vec![], BTreeMap::new());
        let Some(doc) = &self.project else {
            return (raw, sel);
        };
        let mut cache = self.own_cache.borrow_mut();
        cache.sync(self.items_rev(), doc.rev());
        let sources = cache.sources.get_or_init(|| self.packing_sources());
        for i in sources.get(set).into_iter().flatten() {
            let i = &self.items[*i];
            let Some(h) = &i.helper else { continue };
            let asked = |f: &str| table_value(doc, i.job.as_ref(), &i.key, f);
            let hand = (asked(ROLE_FIELD).as_ref())
                .and_then(Value::as_str)
                .and_then(HelperRole::parse);
            let HelperRole::Raw(role) = hand.unwrap_or(h.role) else {
                continue;
            };
            if hand.is_none() && role == RawMap::Fuzz {
                continue;
            }
            raw.push(RawInput {
                path: i.input.clone(),
                role,
            });
            let asked = HelperSel {
                role: hand,
                fills: asked(FILLS_FIELD).as_ref().and_then(fills_value),
                ..HelperSel::default()
            };
            sel.insert(i.input.clone(), asked);
        }
        (raw, sel)
    }

    /// The helpers of each set, those it shares included, by its key.
    fn packing_sources(&self) -> HashMap<String, Vec<usize>> {
        let mut sources: HashMap<String, Vec<usize>> = HashMap::new();
        for (n, i) in self.items.iter().enumerate() {
            let helper = i.helper.iter();
            for set in helper.flat_map(|h| std::iter::once(&h.set_key).chain(&h.shared_with)) {
                sources.entry(set.clone()).or_default().push(n);
            }
        }
        sources
    }

    /// Task 5a review F1: a recipe is written on either `[files]` entry of the set that owns the cs packed output
    /// `packed_key` (`_rmaos`, `_rfaos`), parsed as `explicit_recipe` does: a hand-written `auto` is not written.
    /// This is what `clear_packing_recipe` can clear, so it decides whether Clear recipe is offered; a recipe from
    /// the project or a preset is out of its reach.
    pub fn recipe_written(&self, packed_key: &str) -> bool {
        let (Some(p), Some((base, _))) = (self.project.as_ref(), split_packed_key(packed_key))
        else {
            return false;
        };
        if self.target != Target::Cs {
            return false;
        }
        let written = |value| written_recipe(value) != PackRecipe::Auto;
        let mut pair = self.recipe_pair(base).into_iter();
        pair.any(|t| t.any_own(p, "packing.recipe", written))
    }

    /// Owner A1-4, A1-8: take `packing.recipe` off both packed keys of the set that owns `packed_key` (`_rmaos` and
    /// `_rfaos`), as one undo step; the shader and the maps decide the recipe again. Fills stay where
    /// they are. Does nothing for a non-packed key, off the cs target or on a read-only `sdc.toml`.
    pub fn clear_packing_recipe(&mut self, packed_key: &str) {
        let Some((base, _)) = split_packed_key(packed_key) else {
            return;
        };
        if self.target != Target::Cs || self.project.as_ref().is_none_or(ProjectDoc::read_only) {
            return;
        }
        let pair = self.recipe_pair(base);
        self.edit_docs("Packing recipe", None, true, move |p, _| {
            for t in &pair {
                t.reset(p, "packing.recipe", &[]);
            }
        });
        self.dropped_fills.clear();
    }

    /// Choose `_rmaos` or `_rfaos` for the set that owns the packed output `packed_key`, as one undo step.
    /// `Auto` is not a choice the card offers. A recipe the set cannot build changes nothing and returns the reason: the
    /// fills never move to a key whose output is not planned (final review I2), so the key a note goes on (`to`) is
    /// always the key of the card shown after the re-plan.
    pub fn set_packing_recipe(&mut self, packed_key: &str, choice: PackRecipe) -> Option<String> {
        let (Some(new), Some((base, current))) = (kind_of(choice), split_packed_key(packed_key))
        else {
            return None;
        };
        if self.target != Target::Cs || self.project.as_ref().is_none_or(ProjectDoc::read_only) {
            return None;
        }
        if let Some(why) = self.recipe_unbuildable(packed_key, new) {
            return Some(why.to_string());
        }
        let p = self.project.as_ref()?;
        let Switch {
            key: note_key,
            to,
            other,
            fills,
            notes,
        } = match self.recipe_switch(p, base, current, new) {
            Ok(s) => s,
            Err(why) => return Some(why),
        };
        let moves = current != new;
        self.batch_edit("Packing recipe", |m| {
            m.edit_docs("Packing recipe", None, true, move |p, _| {
                for (role, field, v) in &fills {
                    to.set_alone(p, field, v);
                    for f in fill_fields(*role).filter(|f| f != field) {
                        to.clear(p, &[&f]);
                    }
                }
                if moves {
                    for role in RawMap::ALL {
                        other.clear(p, &[&fill_field(role)]);
                    }
                }
                to.set_alone(p, "packing.recipe", &json!(choice));
                other.reset(p, "packing.recipe", &[]);
            });
            let dropped = m.batch_dropped.get_or_insert_default();
            if !notes.is_empty() {
                dropped.insert(note_key, notes.join("; "));
            }
        });
        None
    }
}

/// Note DY18: the greyscale helpers of the packed output's set, `(item key, file name, role)`, in the engine's order
/// (by file name), but not a hair flow, which feeds no packed output (Note PP). Note HH7: the helpers the set shares are listed too; a pick writes the file's one row.
pub fn channel_helpers(model: &AppModel, packed_key: &str) -> Vec<(String, String, HelperRole)> {
    let Some(set) = model.item(packed_key).and_then(|i| i.set_key.clone()) else {
        return vec![];
    };
    model
        .items
        .iter()
        .filter_map(|i| Some((i, i.helper.as_ref()?)))
        .filter(|(_, h)| h.role != HelperRole::Raw(RawMap::HairFlow))
        .filter(|(_, h)| h.set_key == set || h.shared_with.contains(&set))
        .map(|(i, h)| (i.key.clone(), i.name.clone(), h.role))
        .collect()
}

impl AppModel {
    /// Note DY18: make `helper` (an item key; `None` = a value) the source of channel `channel` of the packed output
    /// `packed_key`, as one undo step. Every helper of the set whose current list (its hand-set `helper.fills`, else
    /// the engine's reported fills) holds the channel gets that list without it; `helper` gets its list plus the
    /// channel. A helper not touched keeps no key, so its suggestion stays live. Note PY5: its list is named as its own
    /// set packs it, which can be the other output than this one. Nothing is written, and a message says why, where another
    /// helper's list can't be used or `helper`'s has no place to go to (Note PV).
    pub fn set_channel_helper(&mut self, packed_key: &str, channel: u8, helper: Option<&str>) {
        let Some((kind, now)) = self
            .item(packed_key)
            .and_then(|i| i.job.as_ref()?.pack.as_ref())
            .map(|p| (p.kind, p.channels.get(channel as usize).cloned()))
        else {
            return;
        };
        let target = FillTarget::Packed {
            suffix: kind.suffix(),
            channel,
        };
        let same = |t: &FillTarget| t.named_for(kind.suffix()) == target;
        let mut writes: Vec<(String, Vec<FillTarget>)> = vec![];
        for (key, ..) in channel_helpers(self, packed_key) {
            let Some(h) = self.item(&key).and_then(|i| i.helper.clone()) else {
                continue;
            };
            let mut list = self.current_fills(&key, &h);
            let held = list.iter().any(same);
            list.retain(|t| !same(t));
            if helper == Some(key.as_str()) {
                list.push(target);
            } else if !held {
                continue;
            }
            writes.push((key, list));
        }
        // The file that feeds the channel without a list that says so: its own list may be the one that can't be used. Its
        // key comes from the path, because not every source has a helper report.
        let feeds = match (&now, &self.root) {
            (Some(ChannelSource::Source { path, .. }), Some(root)) => Some(key_of(root, path)),
            _ => None,
        };
        let unlisted = feeds.filter(|k| helper != Some(k) && !writes.iter().any(|(w, _)| w == k));
        let off = self.project.as_ref().and_then(|p| {
            let listed = writes.iter().find_map(|(k, _)| {
                let tables = RowTables::Key(k.as_str().into());
                let other = || {
                    let place = tables.skipped(p, FILLS_FIELD)?;
                    (helper != Some(k.as_str())).then(|| unusable(&place))
                };
                let why = tables.why(p, FILLS_FIELD).map(|w| w.to_string());
                Some((k.clone(), why.or_else(other)?))
            });
            listed.or_else(|| {
                let k = unlisted?;
                let place = RowTables::Key(k.as_str().into()).skipped(p, FILLS_FIELD)?;
                Some((k, unusable(&place)))
            })
        });
        if let Some((key, why)) = off {
            return self.refuse(&key, FILLS_FIELD, &why);
        }
        let helper = helper.map(str::to_owned);
        self.edit("Channel source", move |p| {
            for (k, list) in writes {
                let ids = json!(list.iter().map(FillTarget::id).collect::<Vec<_>>());
                let tables = RowTables::Key(k.as_str().into());
                if helper.as_ref() == Some(&k) {
                    tables.set(p, FILLS_FIELD, &ids);
                } else {
                    tables.set_beside(p, FILLS_FIELD, &ids);
                }
            }
        });
    }
}

/// What the card shows for one channel of a packed output.
#[derive(Debug, Clone, PartialEq)]
pub enum FillRow {
    /// The channel has a source file. `key` is the file's item key; `hand_set` when that file is a helper whose
    /// `helper.fills` was set by hand (the card's picker writes it).
    FromFile {
        role: RawMap,
        file: String,
        key: String,
        hand_set: bool,
    },
    /// No source: a 0..=255 value (the fill, or the neutral default that stands in), with a reset when the
    /// output's own entry holds the key.
    Value {
        role: RawMap,
        shown: u8,
        own_key: bool,
        /// Why no value can be set.
        off: Option<&'static str>,
    },
}

/// The fill rows of the packed item `key`, in channel order (empty for vanilla `_m` and the parallax map).
pub fn fill_rows(model: &AppModel, key: &str) -> Vec<FillRow> {
    let Some(item) = model.item(key) else {
        return vec![];
    };
    let Some(pk) = item.job.as_ref().and_then(|j| j.pack.as_ref()) else {
        return vec![];
    };
    let own = model.row_owns(key).fills;
    channel_roles(pk.kind)
        .into_iter()
        .zip(&pk.channels)
        .zip(own)
        .filter_map(|((role, ch), own)| {
            let role = role?;
            Some(match ch {
                ChannelSource::Source { path, .. } => {
                    let key = model
                        .root
                        .as_deref()
                        .map(|r| super::items::key_of(r, path))
                        .unwrap_or_default();
                    FillRow::FromFile {
                        role,
                        file: path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                        hand_set: model
                            .item(&key)
                            .and_then(|i| i.helper.as_ref())
                            .is_some_and(|h| h.fills_hand_set),
                        key,
                    }
                }
                ChannelSource::Fill { code, .. } => FillRow::Value {
                    role,
                    shown: *code,
                    own_key: own.own,
                    off: own.off,
                },
                ChannelSource::Default { value } => FillRow::Value {
                    role,
                    shown: (value * 255.0).round().clamp(0.0, 255.0) as u8,
                    own_key: false,
                    off: own.off,
                },
                ChannelSource::MirrorR | ChannelSource::Opaque => return None,
            })
        })
        .collect()
}
