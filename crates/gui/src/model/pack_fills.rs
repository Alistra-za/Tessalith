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
use super::file_tables::RowTables;
use super::AppModel;
use crate::project::ProjectDoc;
use engine::config::{PackRecipe, RawMap, Target};
use engine::helper::{FillTarget, HelperRole, FILLS_FIELD};
use engine::pack::{recipes_for_with, ChannelSource, RawInput, RecipeKind};
use serde_json::{json, Value};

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

/// The roles both `_rmaos` and `_rfaos` have, which follow the output across a recipe switch.
const SHARED_FILLS: [RawMap; 3] = [RawMap::Roughness, RawMap::Ao, RawMap::Specular];

fn role_name(role: RawMap) -> String {
    role.id().to_owned()
}

pub(super) fn fill_field(role: RawMap) -> String {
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
    /// The fills both recipes have, with what the other output and this one hold for each.
    fills: Vec<(RawMap, Option<Value>, Option<Value>)>,
}

impl AppModel {
    /// The tables of the `_rfaos` and the `_rmaos` output of the set `base`.
    fn recipe_pair(&self, base: &str) -> [RowTables<'static>; 2] {
        ["rfaos", "rmaos"].map(|s| self.packed_tables(&format!("{base}_{s}")))
    }

    /// The switch of the set `base` from the recipe `current` to `new`, or why it cannot be made: its choice, or a fill it
    /// takes along, has no table to go to, or a shared one would still decide.
    fn recipe_switch(
        &self,
        p: &ProjectDoc,
        base: &str,
        current: RecipeKind,
        new: RecipeKind,
    ) -> Result<Switch, &'static str> {
        let [rfaos, rmaos] = self.recipe_pair(base);
        let (to, other) = match new {
            RecipeKind::Rfaos => (rfaos, rmaos),
            _ => (rmaos, rfaos),
        };
        let from = format!("{base}_{}", current.suffix());
        // The fill in force: a table under another extension can hold one that sorts after it and never applied.
        let applied = (self.packed_job(&from)).map(|_| RowTables::Own(self.file_tables(&from)));
        let held = |f: &str| applied.as_ref().and_then(|t| t.own_value(p, f));
        let fills: Vec<_> = (SHARED_FILLS.into_iter().filter(|_| current != new))
            .map(|r| {
                let f = fill_field(r);
                let moved = held(&f).or_else(|| other.own_value(p, &f));
                (r, moved, to.own_value(p, &f))
            })
            .collect();
        // The `_rfaos` table wins over the `_rmaos` one, so one another texture shares would still decide.
        let wins = || {
            (new == RecipeKind::Rmaos)
                .then(|| other.shared_sets(p, "packing.recipe"))
                .flatten()
        };
        let mut set = fills.iter().filter(|(_, a, b)| a.is_some() || b.is_some());
        let off = to.off(p, "packing.recipe").or_else(wins);
        match off.or_else(|| set.find_map(|(r, ..)| to.off(p, &fill_field(*r)))) {
            Some(why) => Err(why),
            None => Ok(Switch {
                key: format!("{base}_{}", new.suffix()),
                to,
                other,
                fills,
            }),
        }
    }

    /// Why `set_packing_recipe` has no table to make `choice` in for the packed output `packed_key`. Nothing for a choice
    /// it makes no switch for: one the maps cannot build keeps the recipe there is.
    pub(super) fn recipe_off(&self, packed_key: &str, choice: PackRecipe) -> Option<&'static str> {
        let (new, (base, current)) = (kind_of(choice)?, split_packed_key(packed_key)?);
        let p = self.project.as_ref()?;
        if self.target != Target::Cs
            || p.read_only()
            || (new == RecipeKind::Rfaos && self.rfaos_unbuildable(packed_key).is_some())
        {
            return None;
        }
        self.recipe_switch(p, base, current, new).err()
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
                return self.refuse(packed_key, &field, why);
            }
        }
        let tables = self.row_tables(packed_key, &field);
        self.dropped_fills.remove(packed_key);
        self.edit_docs("Fill value", None, true, move |p, _| match value {
            Some(v) => tables.set(p, &field, &json!(v)),
            None => tables.clear(p, &[&field]),
        });
    }

    /// Why the set of the cs packed output `packed_key` cannot build `_rfaos`, if it cannot (final review I2): the
    /// engine's rule (`recipes_for_with` with `rfaos`) on the sources the output is planned from. `_rfaos` has no
    /// metallic channel, so a metallic-only set gets `PACK-RECIPE-UNBUILDABLE` and keeps `_rmaos`. `None` when
    /// there is nothing to judge (no planned packed job).
    pub fn rfaos_unbuildable(&self, packed_key: &str) -> Option<&'static str> {
        let pk = self.item(packed_key)?.job.as_ref()?.pack.as_ref()?;
        if pk.kind == RecipeKind::Rfaos {
            return None;
        }
        let raw: Vec<RawInput> = pk
            .channels
            .iter()
            .filter_map(|c| match c {
                ChannelSource::Source { path, role, .. } => Some(RawInput {
                    path: path.clone(),
                    role: *role,
                }),
                _ => None,
            })
            .collect();
        let built = recipes_for_with(Target::Cs, &raw, PackRecipe::Rfaos, false)
            .0
            .iter()
            .any(|r| r.kind == RecipeKind::Rfaos);
        (!built).then_some(RFAOS_UNBUILDABLE)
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
        // shortcut: a rejected `sdc.toml` is asked by the key alone, a dot in it included; upgrade if the Clear recipe
        // button, which is off then, is reported on the wrong texture.
        if p.blamed() {
            return ["rmaos", "rfaos"]
                .iter()
                .any(|s| written(p.snapshot_file_value(&format!("{base}_{s}"), "packing.recipe")));
        }
        let mut pair = self.recipe_pair(base).into_iter();
        pair.any(|t| written(t.own_value(p, "packing.recipe")))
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
                t.clear(p, &["packing.recipe"]);
            }
        });
        self.dropped_fills.clear();
    }

    /// Choose `_rmaos` or `_rfaos` for the set that owns the packed output `packed_key`, as one undo step.
    /// `Auto` is not a choice the card offers. RFAOS on a set that cannot build it changes nothing and returns
    /// the reason: the fills never move to a key whose output is not planned (final review I2), so the key a note
    /// goes on (`to`) is always the key of the card shown after the re-plan.
    pub fn set_packing_recipe(&mut self, packed_key: &str, choice: PackRecipe) -> Option<String> {
        let (Some(new), Some((base, current))) = (kind_of(choice), split_packed_key(packed_key))
        else {
            return None;
        };
        if self.target != Target::Cs || self.project.as_ref().is_none_or(ProjectDoc::read_only) {
            return None;
        }
        if new == RecipeKind::Rfaos {
            if let Some(why) = self.rfaos_unbuildable(packed_key) {
                return Some(why.to_string());
            }
        }
        let p = self.project.as_ref()?;
        let Switch {
            key: note_key,
            to,
            other,
            fills,
        } = match self.recipe_switch(p, base, current, new) {
            Ok(s) => s,
            Err(why) => return Some(why.to_string()),
        };
        let moves = current != new;
        // A fill with no channel in the new recipe is removed; the card says so.
        let mut notes: Vec<String> = vec![];
        if moves {
            let dropped: Vec<String> = RawMap::ALL
                .into_iter()
                .filter(|r| !SHARED_FILLS.contains(r))
                .filter(|r| other.own_value(p, &fill_field(*r)).is_some())
                .map(role_name)
                .collect();
            if !dropped.is_empty() {
                let why = if new == RecipeKind::Rfaos {
                    "RFAOS has no metallic channel"
                } else {
                    "RMAOS has no fuzz channel"
                };
                notes.push(format!("{} fill removed ({why})", dropped.join(", ")));
            }
            for (r, moved, there) in &fills {
                if let (Some(a), Some(b)) = (moved, there) {
                    if a != b {
                        notes.push(format!(
                            "{} fill {a} not moved: the _{} entry already had {b}",
                            role_name(*r),
                            new.suffix()
                        ));
                    }
                }
            }
        }
        self.edit_docs("Packing recipe", None, true, move |p, _| {
            for (role, moved, there) in &fills {
                if let Some(v) = there.as_ref().or(moved.as_ref()) {
                    to.set_alone(p, &fill_field(*role), v);
                }
            }
            if moves {
                for role in RawMap::ALL {
                    other.clear(p, &[&fill_field(role)]);
                }
            }
            to.set_alone(p, "packing.recipe", &json!(choice));
            other.clear(p, &["packing.recipe"]);
        });
        // Only the latest switch's notes show.
        self.dropped_fills.clear();
        if !notes.is_empty() {
            self.dropped_fills.insert(note_key, notes.join("; "));
            self.dropped_fills_step = self.history.pushes;
        }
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
    /// channel. A helper not touched keeps no key, so its suggestion stays live.
    pub fn set_channel_helper(&mut self, packed_key: &str, channel: u8, helper: Option<&str>) {
        let Some(kind) = self
            .item(packed_key)
            .and_then(|i| i.job.as_ref()?.pack.as_ref())
            .map(|p| p.kind)
        else {
            return;
        };
        let target = FillTarget::Packed {
            suffix: kind.suffix(),
            channel,
        };
        let mut writes: Vec<(String, Vec<FillTarget>)> = vec![];
        for (key, ..) in channel_helpers(self, packed_key) {
            let Some(h) = self.item(&key).and_then(|i| i.helper.clone()) else {
                continue;
            };
            let mut list = self.current_fills(&key, &h);
            let held = list.contains(&target);
            list.retain(|t| *t != target);
            if helper == Some(key.as_str()) {
                list.push(target);
            } else if !held {
                continue;
            }
            writes.push((key, list));
        }
        self.edit("Channel source", move |p| {
            for (k, list) in writes {
                let ids: Vec<String> = list.iter().map(FillTarget::id).collect();
                p.set_file_value(&k, FILLS_FIELD, &json!(ids));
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
                ChannelSource::Fill { role: r, code } => FillRow::Value {
                    role,
                    // An inverted fill (glossiness for a roughness channel) is stored as 255 - fill.
                    shown: if *r == role { *code } else { 255 - *code },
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
