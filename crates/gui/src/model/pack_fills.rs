//! Per-output packing fills and the `_rmaos`/`_rfaos` choice (packing-fills Task 2, DECISIONS Note R-fills-1).
//!
//! Note TE1. The recipe entry and the output that receives the fills can have different first sources.
//! Use the keys of the landed plan for both, including joined and shared helpers.
//!
//! Picking `_rfaos` also moves the set to Advanced skin, but only through the engine: with the recipe resolved to
//! `rfaos` it suggests `skin_albedo` and `skin_sk` for the members whose sub-type is inferred, so nothing else is
//! written and a member the user set stays put.
use super::file_tables::{place, table_value, unusable, RowTables};
use super::items::{key_of, ItemKind};
use super::AppModel;
use crate::project::{without_ext, EntryMove, ProjectDoc};
use crate::sets_doc::SetsDoc;
use engine::config::{PackRecipe, RawMap, Target};
use engine::discover::is_input_ext;
use engine::helper::{fills_value, FillTarget, HelperRole, HelperSel, FILLS_FIELD, ROLE_FIELD};
use engine::pack::{recipes_for_sel, ChannelSource, RawInput, RecipeKind};
use engine::policy::ResolvedJob;
use engine::skeleton::{Regrouped, PACKED_SUFFIXES};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The role each channel of a packed output holds, R to A, where a fill can stand in for a missing source.
/// `ChannelSource::Default` carries no role, so this table names it. The env-mask `_m` and the parallax map have
/// nothing to fill; the complex `_m` has no fuzz or AO channel and its R (the env mask) takes the metallic fill.
pub fn channel_roles(kind: RecipeKind) -> [Option<RawMap>; 4] {
    use RawMap::*;
    match kind {
        RecipeKind::Rmaos => [Some(Roughness), Some(Metallic), Some(Ao), Some(Specular)],
        RecipeKind::Rfaos => [Some(Roughness), Some(Fuzz), Some(Ao), Some(Specular)],
        RecipeKind::CpmM => [None, Some(Glossiness), Some(Metallic), Some(Height)],
        RecipeKind::Parallax | RecipeKind::VanillaM | RecipeKind::Group { .. } => [None; 4],
    }
}

/// The engine's reason (`PACK-RECIPE-UNBUILDABLE`) shown when RFAOS cannot be built.
pub const RFAOS_UNBUILDABLE: &str = "RFAOS needs a roughness, glossiness or AO source";

/// The same for RMAOS, which the engine leaves unbuilt without a word.
const RMAOS_UNBUILDABLE: &str = "RMAOS needs a roughness, glossiness, AO or metallic source";

/// Why RMAOS is off where the set inherits `rfaos`.
pub const RFAOS_INHERITED: &str = "A preset or the project's own settings give this set packing.recipe = rfaos, which is read before a choice of RMAOS. Change it there.";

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
pub(crate) fn fill_fields(role: RawMap) -> impl Iterator<Item = String> {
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
pub(crate) fn has_direct_fill(job: &ResolvedJob, role: RawMap) -> bool {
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

/// A `[files]` key spelled as a packed output's: `<folder>/<base>_<suffix>`, with or without an extension.
struct PackedEntry {
    key: String,
    lower: String,
    base: usize,
    stem: usize,
}

impl PackedEntry {
    fn of(key: String) -> Option<Self> {
        let lower = key.to_lowercase();
        let parts = |stem: &str| {
            let mut bases = PACKED_SUFFIXES.iter().map(|s| stem.strip_suffix(s));
            let base = bases.find_map(|b| b?.strip_suffix('_'))?;
            Some((base.len(), stem.len()))
        };
        // `rock_rmaos.v2_rmaos` is the file of the set `rock_rmaos.v2`, so the whole name is asked first.
        let file = || without_ext(&lower).filter(|s| is_input_ext(&lower[s.len() + 1..]));
        let (base, stem) = parts(&lower).or_else(|| parts(file()?))?;
        Some(Self {
            key,
            lower,
            base,
            stem,
        })
    }

    fn base(&self) -> &str {
        &self.lower[..self.base]
    }

    /// The key without an extension: one for all the spellings that name one packed output.
    fn stem(&self) -> &str {
        &self.lower[..self.stem]
    }
}

/// How the names of the packed outputs change (`AppModel::packed_names`), all but the new names in lower case.
struct PackedNames<'a> {
    /// The new base of each landed packed output, by its key.
    keys: HashMap<String, &'a str>,
    /// The new base by the old one, for the outputs no plan has now. It stays while a file keeps it.
    bases: HashMap<String, &'a str>,
    /// The bases no file had.
    new: HashSet<String>,
}

fn kind_of(choice: PackRecipe) -> Option<RecipeKind> {
    match choice {
        PackRecipe::Rmaos => Some(RecipeKind::Rmaos),
        PackRecipe::Rfaos => Some(RecipeKind::Rfaos),
        PackRecipe::Auto => None,
    }
}

fn has_settings(key: &str) -> String {
    format!("{key} already has settings in sdc.toml")
}

/// Why `a` and `b`, two spellings of one packed file's key, can't both move. The new keys can be one, so that the entries
/// become one, or sort the other way round, so that the other entry decides: neither changes a value unasked.
fn clash(p: &ProjectDoc, a: &EntryMove, b: &EntryMove) -> Option<String> {
    let (first, last) = if a.from < b.from { (a, b) } else { (b, a) };
    if first.to < last.to {
        return None;
    }
    if first.to == last.to {
        let held = |m: &&EntryMove| p.skipped_at(&["files", &m.from]);
        if let Some(place) = [first, last].iter().find_map(held) {
            return Some(unusable(&place));
        }
    }
    let then = p.named_fields(&last.from);
    let now = p.named_fields(&first.from);
    let (field, _) = now
        .iter()
        .find(|(f, v)| then.get(*f).is_some_and(|w| w != *v))?;
    let (a, b) = (&first.from, &last.from);
    Some(format!("sdc.toml sets {field} differently for {a} and {b}"))
}

/// The `packing.recipe` written on the `[files]` entry `{base}_{suffix}`, `Auto` when none or unreadable: the one
/// parse `explicit_recipe` and `recipe_written` share (final wave Group 8, ledger 129).
fn written_recipe(value: Option<serde_json::Value>) -> PackRecipe {
    value
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or(PackRecipe::Auto)
}

/// Source facts that cannot be recovered from the new output (PU11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRecipe {
    pub(super) key: String,
    diffuse: String,
    set: String,
    match_name: String,
    direct: bool,
}

/// A switch to another recipe that can be made.
pub(super) struct Switch {
    mark: String,
    /// The key of the output it packs, and the tables of that output and of the other one.
    key: String,
    to: RowTables<'static>,
    other: RowTables<'static>,
    /// The tables of the recipe itself, for the new choice and the other (`recipe_pair`).
    recipe_to: RowTables<'static>,
    recipe_other: RowTables<'static>,
    /// The one fill each channel of the new recipe keeps, by its field.
    fills: Vec<(RawMap, String, Value)>,
    /// The fills the switch removes or replaces, for the card.
    notes: Vec<String>,
}

impl AppModel {
    fn recipe_pair(&self, key: Option<&str>, base: &str) -> [RowTables<'static>; 2] {
        let base = key
            .and_then(|k| self.item(k))
            .and_then(|i| i.recipe_base())
            .unwrap_or(base);
        ["rfaos", "rmaos"].map(|s| self.packed_tables(key, &format!("{base}_{s}")))
    }

    /// The switch of the set `base` from the recipe `current` to `new`, or why it cannot be made: its choice, or a fill it
    /// takes along, has no table to go to, or a shared one would still decide, or a fill it would move, drop or write over
    /// can't be used (Note PV).
    fn recipe_switch(
        &self,
        p: &ProjectDoc,
        item: &str,
        base: &str,
        current: RecipeKind,
        new: RecipeKind,
        before: Option<&PendingRecipe>,
    ) -> Result<Switch, String> {
        let from = format!("{base}_{}", current.suffix());
        let [rfaos, rmaos] = self.recipe_pair(Some(item), base);
        let (recipe_to, recipe_other) = match new {
            RecipeKind::Rfaos => (rfaos, rmaos),
            _ => (rmaos, rfaos),
        };
        let key = self
            .item(item)
            .and_then(|i| i.recipe_names.as_ref())
            .map(|n| {
                if new == RecipeKind::Rfaos {
                    &n.rfaos
                } else {
                    &n.rmaos
                }
            })
            .cloned()
            .unwrap_or_else(|| format!("{base}_{}", new.suffix()));
        let to = self.packed_tables(Some(item), &key);
        let other = self.packed_tables(Some(item), &from);
        if to.unnamed() || recipe_to.unnamed() || self.reserved_pack(&from.to_lowercase()) {
            return Err(NAME_TAKEN.into());
        }
        let job = self.packed_job(item);
        // The fill in force: a table under another extension can hold one that sorts after it and never applied.
        let applied = job.map(|_| {
            let mut tables = self.file_tables(item);
            if let Some(before) = before {
                // New tables can appear during the wait. Only the old output's extension was active.
                tables.own = other
                    .own(p)
                    .iter()
                    .filter(|k| engine::overrides::path_key_matches(k, &before.match_name))
                    .cloned()
                    .collect();
            }
            RowTables::Own(tables)
        });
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
            let masked = before.map_or_else(
                || job.is_some_and(|j| has_direct_fill(j, r)),
                |b| r == RawMap::Roughness && b.direct,
            );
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
                .then(|| recipe_other.shared_sets(p, "packing.recipe"))
                .flatten()
        };
        let off = recipe_to.why(p, "packing.recipe").or_else(wins);
        match off.or_else(|| fills.iter().find_map(|(_, f, _)| to.why(p, f))) {
            Some(why) => Err(why.to_string()),
            None => Ok(Switch {
                mark: self
                    .recipe_mark(item)
                    .unwrap_or_else(|| format!("{}_rfaos", base.to_lowercase())),
                key,
                to,
                other,
                recipe_to,
                recipe_other,
                fills,
                notes,
            }),
        }
    }

    /// The recipe follows the name the engine reads it under, even when the fills have a different name.
    pub(super) fn recipe_mark(&self, item: &str) -> Option<String> {
        let base = self.item(item)?.recipe_base()?;
        Some(format!("{}_rfaos", base.to_lowercase()))
    }

    /// Whether `[files]` has an entry that can be a packed output's: spelled like one, and not a texture's own.
    pub(super) fn has_packed_entries(&self) -> bool {
        let keys = self.project.as_ref().map(ProjectDoc::file_keys);
        let keys = keys.unwrap_or_default().into_iter();
        let loose = |key: &str| self.item(key).is_some_and(|i| i.kind != ItemKind::Packed);
        keys.filter_map(PackedEntry::of).any(|e| !loose(&e.key))
    }

    /// The names of the packed outputs once the sets `now` are `then`. A landed one follows its first source.
    fn packed_names<'a>(&self, now: &Regrouped, then: &'a Regrouped) -> PackedNames<'a> {
        fn base_of(g: &Regrouped) -> Vec<Option<&str>> {
            let mut out = vec![None; g.files.len()];
            for (id, set) in &g.sets {
                for &f in &set.members {
                    out[f] = Some(g.packed_base(id, f));
                }
            }
            out
        }
        let was: Vec<_> = (base_of(now).into_iter())
            .map(|b| b.map(str::to_lowercase))
            .collect();
        let is = base_of(then);
        let mut bases = HashMap::new();
        let mut new = HashSet::new();
        for (a, b) in was.iter().zip(&is) {
            let (Some(a), Some(b)) = (a, *b) else {
                continue;
            };
            let to = b.to_lowercase();
            if *a == to {
                bases.insert(a.clone(), b);
            } else {
                bases.entry(a.clone()).or_insert(b);
                new.insert(to);
            }
        }
        new.retain(|b| !bases.contains_key(b));
        let files = now.files.iter().enumerate();
        let at: HashMap<String, usize> = files.map(|(i, f)| (f.to_lowercase(), i)).collect();
        let root = self.root.clone().unwrap_or_default();
        let keys = self.items.iter().filter_map(|i| {
            let job = i.job.as_ref().filter(|j| j.pack.is_some())?;
            let first = *at.get(&key_of(&root, &job.input).to_lowercase())?;
            let entry = PackedEntry::of(i.key.clone())?;
            // A shared or a joined helper has another name than the output: the set's own files tell.
            (was[first].as_deref() == Some(entry.base())).then_some((entry.lower, is[first]?))
        });
        PackedNames {
            keys: keys.collect(),
            bases,
            new,
        }
    }

    /// Where the `[files]` entries of packed outputs go when the sets `now` become `then`: the engine finds them by the
    /// name the sources are read under. An error when a new key has settings already, which would mix, or when two entries
    /// of one file would not mean the same any more (`clash`).
    pub(super) fn packed_entry_moves(
        &self,
        now: &Regrouped,
        then: &Regrouped,
    ) -> Result<Vec<EntryMove>, String> {
        let Some(p) = self.project.as_ref() else {
            return Ok(vec![]);
        };
        let keys = p.file_keys().into_iter();
        let entries: Vec<PackedEntry> = keys.filter_map(PackedEntry::of).collect();
        if entries.is_empty() {
            return Ok(vec![]);
        }
        let names = self.packed_names(now, then);
        // Those of `keys` that name a file on disk, which no new name moves.
        let on_disk = |keys: HashSet<String>| -> HashSet<String> {
            let files = now.files.iter().map(|f| f.to_lowercase());
            let forms = files.flat_map(|f| [without_ext(&f).map(str::to_string), Some(f)]);
            forms.flatten().filter(|f| keys.contains(f)).collect()
        };
        let disk = on_disk(entries.iter().map(|e| e.lower.clone()).collect());
        let mut moves: Vec<EntryMove> = vec![];
        let mut of_file: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut from: HashMap<String, &str> = HashMap::new();
        let mut stay = vec![];
        for e in &entries {
            let landed = names.keys.get(e.stem());
            let to = landed.or_else(|| names.bases.get(e.base()));
            let to = to.filter(|to| to.to_lowercase() != e.base());
            let copy = disk.contains(&e.lower);
            let Some(to) = to.filter(|_| !copy || landed.is_some()) else {
                stay.push(e);
                continue;
            };
            if copy {
                stay.push(e);
            }
            let stem = format!("{to}{}", &e.lower[e.base..e.stem]).to_lowercase();
            if from.insert(stem, e.stem()).is_some_and(|f| f != e.stem()) {
                return Err(has_settings(&e.key));
            }
            let entry = EntryMove {
                from: e.key.clone(),
                to: format!("{to}{}", &e.lower[e.base..]),
                copy,
            };
            let others = of_file.entry(e.stem()).or_default();
            if let Some(why) = others.iter().find_map(|i| clash(p, &moves[*i], &entry)) {
                return Err(why);
            }
            others.push(moves.len());
            moves.push(entry);
        }
        let taken = stay.into_iter().find(|e| {
            from.contains_key(e.stem())
                || (names.new.contains(e.base()) && !disk.contains(&e.lower))
        });
        if let Some(e) = taken {
            return Err(has_settings(&e.key));
        }
        let to = moves.iter().map(|m| m.to.to_lowercase()).collect();
        match on_disk(to).into_iter().min() {
            Some(name) => Err(format!("{name} is the name of another texture")),
            None => Ok(moves),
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
        self.recipe_switch(p, packed_key, base, current, new, None)
            .err()
            .or_else(|| {
                let mut pair = self.recipe_pair(Some(packed_key), base).into_iter();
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
        // A read by the old spelling after a switch may have no item left under that key.
        let owner = self.item(packed_key).map(|i| i.key.as_str());
        let [on_rfaos, on_rmaos] = (self.recipe_pair(owner, base))
            .map(|t| written_recipe(t.own_value(p, "packing.recipe")));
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
        let tables = self.row_tables(packed_key);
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
        if item.job.as_ref()?.pack.as_ref()?.kind == new
            || (new == RecipeKind::Rmaos
                && item
                    .recipe_names
                    .as_ref()
                    .is_some_and(|n| n.fuzz_can_start_rmaos))
        {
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

    /// Buildability only (PU11). An inferred fuzz role can change with the edit itself.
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
        let mut pair = self.recipe_pair(Some(packed_key), base).into_iter();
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
        let pair = self.recipe_pair(Some(packed_key), base);
        let mark = self.recipe_mark(packed_key);
        self.edit_docs("Packing recipe", None, true, move |p, s| {
            if let Some(mark) = mark {
                s.set_auto_recipe(&mark, false);
            }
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
        if choice == PackRecipe::Rmaos {
            let index = self.view_index();
            if (index.of_member(packed_key)).is_some_and(|v| v.rfaos_inherited) {
                return Some(RFAOS_INHERITED.to_string());
            }
        }
        self.write_packing_recipe(packed_key, choice, None)
    }

    /// [`Self::set_packing_recipe`] for a caller that already knows no inherited `rfaos` stands in the way.
    pub(super) fn write_packing_recipe(
        &mut self,
        packed_key: &str,
        choice: PackRecipe,
        follow: Option<&str>,
    ) -> Option<String> {
        let (Some(new), Some((base, current))) = (kind_of(choice), split_packed_key(packed_key))
        else {
            return None;
        };
        if self.target != Target::Cs || self.project.as_ref().is_none_or(ProjectDoc::read_only) {
            return None;
        }
        if follow.is_some() && !self.recipe_writable() {
            return None;
        }
        if let Some(why) = self.recipe_unbuildable(packed_key, new) {
            if let Some(diffuse) = follow.filter(|_| new == RecipeKind::Rfaos) {
                self.wait_for_recipe(diffuse, packed_key);
            }
            return Some(why.to_string());
        }
        let p = self.project.as_ref()?;
        let switch = match self.recipe_switch(p, packed_key, base, current, new, None) {
            Ok(s) => s,
            Err(why) => return Some(why),
        };
        self.batch_edit("Packing recipe", |m| {
            m.edit_docs("Packing recipe", None, true, |p, s| {
                switch.write(p, choice, current != new);
                s.set_auto_recipe(&switch.mark, follow.is_some() && new == RecipeKind::Rfaos);
            });
            let dropped = m.batch_dropped.get_or_insert_default();
            if !switch.notes.is_empty() {
                dropped.insert(switch.key, switch.notes.join("; "));
            }
        });
        None
    }

    // A bulk type pick needs one file check, even when it switches many recipes.
    fn recipe_writable(&self) -> bool {
        let check = || {
            self.sets_doc
                .as_ref()
                .is_some_and(|s| s.write_off().is_none())
        };
        match &self.batch_once {
            Some(batch) => *batch.recipe_writable.get_or_init(check),
            None => check(),
        }
    }

    fn wait_for_recipe(&mut self, diffuse: &str, packed: &str) {
        if self.recipe_written(packed) {
            return;
        }
        let Some(i) = self.item(packed) else { return };
        let Some(set) = &i.set_key else { return };
        let pending = PendingRecipe {
            key: i.key.clone(),
            diffuse: diffuse.to_owned(),
            set: set.clone(),
            match_name: super::file_tables::match_name(&i.key, i.job.as_ref()).into_owned(),
            direct: i
                .job
                .as_ref()
                .is_some_and(|j| has_direct_fill(j, RawMap::Roughness)),
        };
        let id = self.follow_id("recipe");
        let merge = self.follow_key(id);
        self.follow
            .push((super::history::Follow::Recipe(Box::new(pending)), merge));
    }

    pub(super) fn landed_recipe(&mut self, pending: &PendingRecipe) -> Option<Switch> {
        if self.own_subtype(&pending.diffuse).as_ref()?.as_str()? != "skin_albedo"
            || self.item(&pending.diffuse)?.set_key.as_ref()? != &pending.set
        {
            return None;
        }
        if self.disputed_rfaos(&pending.set) || self.disputed_pack(&pending.key) {
            self.messages
                .notify(super::messages::Severity::Info, NAME_TAKEN);
            return None;
        }
        let (item, _) = self.lead_packed(&pending.diffuse, &|| self.view_index())?;
        let landed = self.item(&item)?;
        let (base, current) = split_packed_key(&pending.key)?;
        let p = self.project.as_ref()?;
        if landed.set_key.as_ref()? != &pending.set
            || landed.job.as_ref()?.pack.as_ref()?.kind != RecipeKind::Rfaos
            || self.recipe_written(&item)
            || !self
                .sets_doc
                .as_ref()?
                .recipe_editable(&self.recipe_mark(&item)?)
            || !self.recipe_writable()
            || p.read_only()
            || self.target != Target::Cs
            || self
                .recipe_pair(Some(&item), base)
                .iter()
                .any(|t| t.skipped(p, "packing.recipe").is_some())
        {
            return None;
        }
        let switch = self
            .recipe_switch(p, &item, base, current, RecipeKind::Rfaos, Some(pending))
            .ok()?;
        (switch.key == landed.key).then_some(switch)
    }
}

impl Switch {
    fn write(&self, p: &mut ProjectDoc, choice: PackRecipe, moves: bool) {
        for (role, field, v) in &self.fills {
            self.to.set_alone(p, field, v);
            for f in fill_fields(*role).filter(|f| f != field) {
                self.to.clear(p, &[&f]);
            }
        }
        if moves {
            for role in RawMap::ALL {
                self.other.clear(p, &[&fill_field(role)]);
            }
        }
        self.recipe_to
            .set_alone(p, "packing.recipe", &json!(choice));
        self.recipe_other.reset(p, "packing.recipe", &[]);
    }

    pub(super) fn finish(&self, p: &mut ProjectDoc, s: &mut SetsDoc) {
        s.set_auto_recipe(&self.mark, true);
        self.write(p, PackRecipe::Rfaos, true);
    }

    pub(super) fn note(&self) -> Option<(String, String)> {
        (!self.notes.is_empty()).then(|| (self.key.clone(), self.notes.join("; ")))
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
        let helpers = channel_helpers(self, packed_key);
        let mut writes = vec![];
        for (key, ..) in &helpers {
            let Some(h) = self.item(key).and_then(|i| i.helper.as_ref()) else {
                continue;
            };
            let mut list = self.current_fills(key, h);
            let held = list.iter().any(same);
            list.retain(|t| !same(t));
            if helper == Some(key.as_str()) {
                list.push(target);
            } else if !held {
                continue;
            }
            writes.push((key.as_str(), self.row_tables(key), list));
        }
        // The file that feeds the channel without a list that says so: its own list may be the one that can't be used. Its
        // key comes from the path, because not every source has a helper report.
        let feeds = match (&now, &self.root) {
            (Some(ChannelSource::Source { path, .. }), Some(root)) => Some(key_of(root, path)),
            _ => None,
        };
        let unlisted = feeds.filter(|k| helper != Some(k) && !writes.iter().any(|(w, ..)| *w == k));
        let off = self.project.as_ref().and_then(|p| {
            let listed = writes.iter().find_map(|(k, tables, _)| {
                let other = || {
                    let place = tables.skipped(p, FILLS_FIELD)?;
                    (helper != Some(*k)).then(|| unusable(&place))
                };
                let why = tables.why(p, FILLS_FIELD).map(|w| w.to_string());
                Some(((*k).to_owned(), why.or_else(other)?))
            });
            listed.or_else(|| {
                let k = unlisted?;
                // A refused pack's source can have no writable table. Its unusable
                // list still matters even though this edit never writes to that source.
                let place = p
                    .matching_file_keys(&k)
                    .iter()
                    .find_map(|t| p.skipped_at(&place(t, FILLS_FIELD)))?;
                Some((k, unusable(&place)))
            })
        });
        if let Some((key, why)) = off {
            return self.refuse(&key, FILLS_FIELD, &why);
        }
        self.write_helper_fills("Channel source", helper, writes);
    }

    /// A suggested fuzz green missing from the hand choices would turn Auto into _rmaos
    /// as soon as the map has a list. Keep the displayed recipe in the same step (TJ3).
    fn keep_fuzz_recipe(&self, key: &str, list: &[FillTarget]) -> Option<String> {
        let green = FillTarget::Packed {
            suffix: "rfaos",
            channel: 1,
        };
        let h = self.item(key)?.helper.as_ref()?;
        if h.fills_hand_set
            || !list.contains(&green)
            || !h.fills.contains(&green)
            || h.options.contains(&green)
        {
            return None;
        }
        let packed = self.items.iter().find(|i| {
            i.set_key.as_ref() == Some(&h.set_key)
                && i.job
                    .as_ref()
                    .and_then(|j| j.pack.as_ref())
                    .is_some_and(|p| p.kind == RecipeKind::Rfaos)
        })?;
        Some(packed.key.clone())
    }

    pub(super) fn write_helper_fills(
        &mut self,
        label: &str,
        helper: Option<&str>,
        writes: Vec<(&str, RowTables<'_>, Vec<FillTarget>)>,
    ) {
        let recipe = writes
            .iter()
            .find_map(|(k, _, list)| self.keep_fuzz_recipe(k, list));
        let write = move |p: &mut ProjectDoc| {
            for (k, tables, list) in writes {
                let ids = json!(list.iter().map(FillTarget::id).collect::<Vec<_>>());
                if helper == Some(k) {
                    tables.set(p, FILLS_FIELD, &ids);
                } else {
                    tables.set_beside(p, FILLS_FIELD, &ids);
                }
            }
        };
        let Some(key) = recipe else {
            return self.edit(label, write);
        };
        let choice = PackRecipe::Rfaos;
        if let Some(why) = self.recipe_off(&key, choice) {
            return self.refuse(&key, "packing.recipe", &why);
        }
        self.batch_edit(label, |m| {
            if let Some(why) = m.set_packing_recipe(&key, choice) {
                return m.refuse(&key, "packing.recipe", &why);
            }
            m.edit(label, write);
        });
    }
}

/// What the card shows for one channel of a packed output.
#[derive(Debug, Clone, PartialEq)]
pub enum FillRow {
    ReadOnly(String),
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

pub(crate) fn packed_lane(channel: &ChannelSource, neutral: Option<u8>) -> String {
    match channel {
        ChannelSource::Source { path, channel, .. } => {
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            let source = ["R", "G", "B", "A"][usize::from(channel.unwrap_or(0))];
            format!("{file} ({source})")
        }
        _ => neutral.map_or_else(|| "Missing image".to_string(), |v| format!("Neutral {v}")),
    }
}

/// The fill rows of the packed item `key`, in channel order (empty for vanilla `_m` and the parallax map).
pub fn fill_rows(model: &AppModel, key: &str) -> Vec<FillRow> {
    let Some(item) = model.item(key) else {
        return vec![];
    };
    let Some(pk) = item.job.as_ref().and_then(|j| j.displayed_pack()) else {
        return vec![];
    };
    if matches!(pk.kind, RecipeKind::Group { .. }) {
        let Some(d) = pk.kind.subtype().definition() else {
            return vec![];
        };
        return pk
            .channels
            .iter()
            .enumerate()
            .filter_map(|(i, ch)| {
                let label = super::labels::lane(d, i)?;
                let value = packed_lane(ch, d.neutral[i]);
                Some(FillRow::ReadOnly(format!("{label}  {value}")))
            })
            .collect();
    }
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
