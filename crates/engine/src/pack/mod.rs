//! Channel packing (spec §6.4, DECISIONS Notes H and M, plan M2.5): the raw single-channel maps of one texture
//! set become packed outputs per target. This file is pure (which recipes run, what each channel holds);
//! `assemble` builds the image and `plan` wires both into `Engine::plan`.
pub mod assemble;
pub mod plan;

use crate::config::{ChannelKind, GraySource, PackRecipe, PackingSpec, RawMap, Subtype, Target};
use crate::policy::SourceStamp;
use crate::presets::Provenance;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Whether `a` and `b` have the same aspect ratio, by exact cross-multiplication.
pub(crate) fn same_aspect(a: (u32, u32), b: (u32, u32)) -> bool {
    u64::from(a.0) * u64::from(b.1) == u64::from(b.0) * u64::from(a.1)
}

/// The size every source is brought to (Note FM30): the largest by area when all share one aspect ratio, else
/// `None`. With one aspect and a larger area a source is larger on both sides, so the rest only grow.
pub(crate) fn common_size(sizes: &[(u32, u32)]) -> Option<(u32, u32)> {
    let first = *sizes.first()?;
    if !sizes.iter().all(|&s| same_aspect(first, s)) {
        return None;
    }
    sizes
        .iter()
        .copied()
        .max_by_key(|&(w, h)| u64::from(w) * u64::from(h))
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RecipeKind {
    /// `cs` `<base>_rmaos.dds`: roughness, metallic, AO, specular.
    Rmaos,
    /// `cs` `<base>_rfaos.dds`: roughness, fuzz, AO, specular.
    Rfaos,
    /// `cs` `<base>_p.dds`: height (BC4).
    Parallax,
    /// Complex `<base>_m.dds` of a vanilla complex-material set: env mask, glossiness, metallic, height (Note AZ3).
    CpmM,
    /// `vanilla` env-mask `<base>_m.dds` (BC4).
    VanillaM,
    Group {
        suffix: GroupSuffix,
        subtype: Subtype,
    },
}

// Recipes, like subtype ids, are Copy. Keep a single spelling per distinct
// group suffix across reloads, never one allocation per packed texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct GroupSuffix(&'static str);

impl From<&str> for GroupSuffix {
    fn from(s: &str) -> Self {
        use std::{collections::BTreeSet, sync::Mutex};
        static SUFFIXES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
        let mut suffixes = SUFFIXES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&known) = suffixes.get(s) {
            return Self(known);
        }
        let suffix = &*Box::leak(s.to_owned().into_boxed_str());
        suffixes.insert(suffix);
        Self(suffix)
    }
}

impl<'de> Deserialize<'de> for GroupSuffix {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        String::deserialize(de).map(|s| Self::from(s.as_str()))
    }
}

impl RecipeKind {
    pub fn subtype(self) -> Subtype {
        match self {
            RecipeKind::Rmaos => Subtype::Rmaos,
            RecipeKind::Rfaos => Subtype::SkinRfaos,
            RecipeKind::Parallax => Subtype::Height,
            RecipeKind::CpmM => Subtype::ComplexMaterial,
            RecipeKind::VanillaM => Subtype::Envmask,
            RecipeKind::Group { subtype, .. } => subtype,
        }
    }

    /// The §6.1 suffix of the output, `<base>_<suffix>.dds`.
    pub fn suffix(self) -> &'static str {
        match self {
            RecipeKind::Rmaos => "rmaos",
            RecipeKind::Rfaos => "rfaos",
            RecipeKind::Parallax => "p",
            RecipeKind::CpmM | RecipeKind::VanillaM => "m",
            RecipeKind::Group { suffix, .. } => suffix.0,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            RecipeKind::Rmaos => "rmaos",
            RecipeKind::Rfaos => "rfaos",
            RecipeKind::Parallax => "parallax",
            RecipeKind::CpmM => "cpm_m",
            RecipeKind::VanillaM => "vanilla_m",
            RecipeKind::Group { subtype, .. } => subtype.id(),
        }
    }
}

/// The quantity a channel holds when no source map provides it (spec §6.4 defaults table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    Roughness,
    Glossiness,
    Metallic,
    Ao,
    Specular,
    EnvMask,
    Height,
    /// The G channel of `_rfaos` (DECISIONS Note R-fills-1).
    Fuzz,
}

impl Slot {
    pub fn id(self) -> &'static str {
        match self {
            Slot::Roughness => "roughness",
            Slot::Glossiness => "glossiness",
            Slot::Metallic => "metallic",
            Slot::Ao => "ao",
            Slot::Specular => "specular",
            Slot::EnvMask => "env_mask",
            Slot::Height => "height",
            Slot::Fuzz => "fuzz",
        }
    }

    /// The kind the slot holds (Note PR4).
    pub const fn kind(self) -> ChannelKind {
        match self {
            Slot::Roughness => ChannelKind::Roughness,
            Slot::Glossiness => ChannelKind::Glossiness,
            Slot::Metallic => ChannelKind::Metallic,
            Slot::Ao => ChannelKind::Ao,
            Slot::Specular => ChannelKind::Specular,
            Slot::EnvMask => ChannelKind::EnvMask,
            Slot::Height => ChannelKind::Height,
            Slot::Fuzz => ChannelKind::FuzzMask,
        }
    }
}

/// The channel of a CS `_rmaos` that holds `slot` (R roughness, G metallic, B AO, A specular; DECISIONS Note CN).
pub fn rmaos_channel(slot: Slot) -> Option<u8> {
    Subtype::Rmaos
        .info()
        .channel_of(slot.kind())
        .map(|c| c as u8)
}

/// Whether the B (AO) of a pre-packed `_rmaos`/`_rfaos` image holds AO (Note CO103): it varies by 2/255 or more, or
/// it is not near white. A flat white B is empty, and a generated AO may fill it.
pub fn b_has_content(b: &crate::analyse::ChannelStats) -> bool {
    // A hair under the stated thresholds, so 8-bit codes 2 apart or a mean of exactly 250 count.
    f64::from(b.max - b.min) * 255.0 >= 2.0 - 1e-3 || b.mean * 255.0 <= 250.0 + 1e-3
}

/// The `ChannelSource::Source.channel` that reads a source's luma (Note DY), past R, G, B and A.
pub const LUMA_CHANNEL: u8 = 4;

/// A raw map of one set waiting for a recipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawInput {
    pub path: PathBuf,
    pub role: RawMap,
}

/// What a channel needs, before fills and defaults are known.
#[derive(Debug, Clone, PartialEq)]
pub enum ChannelNeed {
    /// R (or luma) of a source; `invert` stores 1 − x (glossiness ↔ roughness). `channel` reads that channel
    /// (0..=2) instead, for a multi-channel `_orm` (DECISIONS Note AL).
    Source {
        path: PathBuf,
        role: RawMap,
        invert: bool,
        channel: Option<u8>,
    },
    /// No source: a fill value or the neutral default of the slot.
    Missing(Slot),
    /// A copy of R: the unused G and B of a single-channel output, so the image stays grey.
    MirrorR,
    /// Opaque alpha of an output whose alpha carries nothing.
    Opaque,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Recipe {
    pub kind: RecipeKind,
    /// R, G, B, A.
    pub channels: [ChannelNeed; 4],
}

impl Recipe {
    /// Every source, in channel order, each path once. A recipe always has at least one (its trigger).
    pub fn sources(&self) -> Vec<(PathBuf, RawMap)> {
        let mut v: Vec<(PathBuf, RawMap)> = vec![];
        for c in &self.channels {
            if let ChannelNeed::Source { path, role, .. } = c {
                if !v.iter().any(|(p, _)| p == path) {
                    v.push((path.clone(), *role));
                }
            }
        }
        v
    }
}

/// A raw map that no recipe of the target uses (`PACK-UNUSED-INPUT`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unused {
    pub path: PathBuf,
    pub role: RawMap,
    pub reason: String,
}

/// `p`'s file name for a message or a sort key: borrowed unless the name is not UTF-8, empty when there is none.
pub(crate) fn file_name(p: &Path) -> std::borrow::Cow<'_, str> {
    p.file_name().unwrap_or_default().to_string_lossy()
}

/// The PACK-UNUSED-INPUT reason of a `_curves`/cavity map (Note CN3); the GUI shows it as an Info row (FC7).
pub const ALSO_ONLY: &str = "read only by Also export as (Vanilla / Complex material)";

/// The PACK-UNUSED-INPUT reason of a helper with `helper.fills = []`.
const NO_FILLS: &str = "helper.fills is empty: not used";

/// Why green under the other name is refused (Note PY3).
const GREEN_IS_FUZZ: &str = "the set packs _rfaos, whose G is fuzz, not metallic; use rfaos.g for fuzz, or set the packing recipe to rmaos for metallic";
const GREEN_IS_METALLIC: &str = "the set packs _rmaos, whose G is metallic, not fuzz; use rmaos.g for metallic, or pick the Advanced Skin shader for fuzz";

/// Why a raw map of `role` takes part in no recipe of `target` (DECISIONS Note M2); `complex` is a vanilla set
/// that packs the complex `_m` (Note AZ).
fn unused_reason(
    target: Target,
    complex: bool,
    recipe: PackRecipe,
    role: RawMap,
    have: &BTreeMap<RawMap, &RawInput>,
) -> String {
    // An `_orm` counts as a roughness, metallic and AO source (Note AL1).
    let has = |r: RawMap| {
        have.contains_key(&r)
            || (matches!(r, RawMap::Roughness | RawMap::Metallic | RawMap::Ao)
                && have.contains_key(&RawMap::Orm))
    };
    match (target, role) {
        (_, RawMap::Orm) => "a loose map is used for each channel it could supply".into(),
        // `Rmaos` is never a file-name role (`raw_role`), so its arm is a fallback only.
        (_, RawMap::Curves | RawMap::Cavity | RawMap::Rmaos) => ALSO_ONLY.into(),
        (_, RawMap::Opacity) => "only fills a colour texture's alpha; no target in the set".into(),
        (_, RawMap::FuzzWeight) => "only fills a PBR _f alpha; no _f planned".into(),
        (_, RawMap::SubsurfaceWeight) => "only fills a PBR _s alpha; no _s planned".into(),
        (Target::Cs, RawMap::Glossiness) if has(RawMap::Roughness) => {
            "roughness is used: the _rmaos/_rfaos R channel is roughness".into()
        }
        (Target::Cs, RawMap::Fuzz) if recipe == PackRecipe::Rmaos => {
            "the set is set to _rmaos (packing.recipe)".into()
        }
        (Target::Cs, RawMap::Metallic) if recipe == PackRecipe::Rfaos || has(RawMap::Fuzz) => {
            "_rfaos has no metallic channel".into()
        }
        (Target::Cs, _) => {
            "nothing to pack: _rmaos/_rfaos need a roughness, glossiness, AO or metallic source"
                .into()
        }
        (Target::Vanilla, RawMap::Roughness) if complex && has(RawMap::Glossiness) => {
            "glossiness is used: the complex _m G channel is glossiness".into()
        }
        (Target::Vanilla, RawMap::Specular) if has(RawMap::Metallic) => {
            "the env mask comes from the metallic source".into()
        }
        (Target::Vanilla, RawMap::Ao | RawMap::Fuzz) if complex => {
            format!("the complex _m has no {} channel", role.id())
        }
        (Target::Vanilla, _) if complex => {
            "nothing to pack: the complex _m needs a roughness, glossiness, metallic or height source"
                .into()
        }
        (Target::Vanilla, _) => {
            "vanilla packs only an env-mask _m, from a metallic or specular source".into()
        }
    }
}

/// The recipes of one set under `target` (spec §6.4 recipe table) and the raw maps none of them uses, with
/// `packing.recipe = auto`, for a set whose shader is not complex material.
pub fn recipes_for(target: Target, raw: &[RawInput]) -> (Vec<Recipe>, Vec<Unused>) {
    recipes_for_with(target, raw, PackRecipe::Auto, false)
}

/// [`recipes_for`] with the set's `packing.recipe` (it only matters on cs, DECISIONS Note R-fills-1) and whether
/// the set's shader is complex material: under vanilla such a set packs the complex `_m` instead of the env-mask
/// `_m` (Note AZ); cs ignores it.
pub fn recipes_for_with(
    target: Target,
    raw: &[RawInput],
    pack_recipe: PackRecipe,
    complex: bool,
) -> (Vec<Recipe>, Vec<Unused>) {
    recipes_for_sel(target, raw, pack_recipe, complex, &BTreeMap::new())
}

/// The slot channel `ch` of a `kind` recipe holds; `None` for a mirrored or opaque filler.
pub(crate) fn slot_of(kind: RecipeKind, ch: usize) -> Option<Slot> {
    Some(match kind.subtype().info().channel_layout()[ch]? {
        ChannelKind::Roughness => Slot::Roughness,
        ChannelKind::Glossiness => Slot::Glossiness,
        ChannelKind::Metallic => Slot::Metallic,
        ChannelKind::Ao => Slot::Ao,
        ChannelKind::Specular => Slot::Specular,
        ChannelKind::EnvMask => Slot::EnvMask,
        ChannelKind::Height => Slot::Height,
        ChannelKind::FuzzMask => Slot::Fuzz,
        _ => return None,
    })
}

/// [`recipes_for_with`] with each raw input's hand-set `helper.*` selectors (DECISIONS Note DY; empty = today).
/// An input with `helper.fills` takes no suggested slot (the next file of its role may, M13) and fills the packed
/// channels it names, creating that recipe when the set would build none; among inputs naming one channel the first
/// by path wins. `helper.read` and `helper.invert` apply wherever an input lands, suggested or hand-set. On cs an
/// `rmaos` and an `rfaos` target of R, B or A are the same (Note PY1).
pub fn recipes_for_sel(
    target: Target,
    raw: &[RawInput],
    pack_recipe: PackRecipe,
    complex: bool,
    sel: &BTreeMap<PathBuf, crate::helper::HelperSel>,
) -> (Vec<Recipe>, Vec<Unused>) {
    let r = set_recipes(target, raw, pack_recipe, complex, sel, false);
    (r.recipes, r.unused)
}

/// What [`set_recipes`] plans for one set.
pub(crate) struct SetRecipes {
    pub recipes: Vec<Recipe>,
    pub unused: Vec<Unused>,
    /// Each input's hand-set packed targets that got no channel, with the reason (Note PY4), whether another landed or
    /// not.
    pub skipped: Vec<(PathBuf, Vec<(crate::helper::FillTarget, String)>)>,
}

/// [`recipes_for_sel`], and with `as_written` a cs target fills only the output it names: how `chosen_recipe` finds the
/// key of a written recipe (Note PY2).
pub(crate) fn set_recipes(
    target: Target,
    raw: &[RawInput],
    pack_recipe: PackRecipe,
    complex: bool,
    sel: &BTreeMap<PathBuf, crate::helper::HelperSel>,
    as_written: bool,
) -> SetRecipes {
    use crate::helper::FillTarget;
    use ChannelNeed::{MirrorR, Missing, Opaque};
    use RawMap::*;
    let assigned = |p: &Path| sel.get(p).is_some_and(|s| s.assigned());
    let mut sorted: Vec<&RawInput> = raw.iter().collect();
    // Note DY (Ruling 8): an assigned source (hand-set role or fills) comes before a suggested one.
    sorted.sort_by(|a, b| (!assigned(&a.path), &a.path).cmp(&(!assigned(&b.path), &b.path)));
    // DECISIONS Note M13: one source per role, the first by path.
    let mut by_role: BTreeMap<RawMap, &RawInput> = BTreeMap::new();
    let mut unused = vec![];
    let mut hand: Vec<(&RawInput, &[FillTarget])> = vec![];
    for r in sorted {
        let fills = sel.get(&r.path).and_then(|s| s.fills.as_deref());
        // Note PP: `helper::plan` places a hair flow; its list, perhaps left from another role, forces no recipe.
        if r.role == HairFlow {
            let reason = match fills {
                Some([]) => NO_FILLS,
                _ => crate::helper::plan::FLOW_FILLS_N_ONLY,
            };
            unused.push(Unused {
                path: r.path.clone(),
                role: r.role,
                reason: reason.into(),
            });
            continue;
        }
        if let Some(fills) = fills {
            hand.push((r, fills));
            continue;
        }
        match by_role.get(&r.role) {
            Some(first) => unused.push(Unused {
                path: r.path.clone(),
                role: r.role,
                reason: format!(
                    "another {} source is used: {}",
                    r.role.id(),
                    file_name(&first.path)
                ),
            }),
            None => {
                by_role.insert(r.role, r);
            }
        }
    }
    let src = |role: RawMap, invert: bool| {
        by_role.get(&role).map(|r| ChannelNeed::Source {
            path: r.path.clone(),
            role,
            invert,
            channel: None,
        })
    };
    // Note AL1: an `_orm` holds AO in R, roughness in G and metallic in B.
    let orm = |channel: u8, invert: bool| {
        by_role.get(&Orm).map(|r| ChannelNeed::Source {
            path: r.path.clone(),
            role: Orm,
            invert,
            channel: Some(channel),
        })
    };
    let has = |role: RawMap| by_role.contains_key(&role);
    // The layout of a pre-packed `_rmaos`/`_rfaos` image, from its name.
    let prepacked = by_role.get(&Rmaos).map(|img| {
        let stem = img.path.file_stem().unwrap_or_default().to_string_lossy();
        match crate::group::split_suffix(&stem).1.as_deref() {
            Some("rfaos") => RecipeKind::Rfaos,
            _ => RecipeKind::Rmaos,
        }
    });
    // The cs `_rmaos`/`_rfaos` this set packs, as built below.
    let cs_pack = prepacked.unwrap_or(
        if pack_recipe == PackRecipe::Rfaos || (pack_recipe == PackRecipe::Auto && has(Fuzz)) {
            RecipeKind::Rfaos
        } else {
            RecipeKind::Rmaos
        },
    );
    let named = |t: &FillTarget| {
        if target == Target::Cs && !as_written {
            t.named_for(cs_pack.suffix())
        } else {
            *t
        }
    };
    // A hand-set target's recipe and channel; `Err(None)` for an alpha target (not packing's).
    let packed_target = |t: FillTarget| -> Result<(RecipeKind, usize), Option<String>> {
        let FillTarget::Packed { suffix, channel } = t else {
            return Err(None);
        };
        let kind = match (target, suffix) {
            (Target::Cs, "p") => Ok(RecipeKind::Parallax),
            (Target::Cs, "rmaos" | "rfaos") if suffix == cs_pack.suffix() => Ok(cs_pack),
            (Target::Cs, "rmaos" | "rfaos") if cs_pack == RecipeKind::Rfaos => {
                Err(GREEN_IS_FUZZ.into())
            }
            (Target::Cs, "rmaos" | "rfaos") => Err(GREEN_IS_METALLIC.into()),
            (Target::Vanilla, "m") if complex => Ok(RecipeKind::CpmM),
            (Target::Vanilla, "m") if channel == 0 => Ok(RecipeKind::VanillaM),
            (Target::Vanilla, "m") => Err("the env-mask _m has only R".into()),
            (Target::Cs, _) => Err(format!("the cs target packs no _{suffix}")),
            (Target::Vanilla, _) => Err(format!("the vanilla target packs no _{suffix}")),
        };
        kind.map(|k| (k, usize::from(channel))).map_err(Some)
    };
    // Recipes a hand-set fill builds even when the set's suggested sources start none.
    let forced: BTreeSet<RecipeKind> = hand
        .iter()
        .flat_map(|(_, fills)| fills.iter())
        .filter_map(|t| packed_target(named(t)).ok().map(|(k, _)| k))
        .collect();
    let mut recipes = vec![];
    match target {
        Target::Cs => {
            // `_rfaos` has no metallic channel, so a lone metallic map cannot start a forced `_rfaos`.
            let triggers: &[RawMap] = if pack_recipe == PackRecipe::Rfaos {
                &[Roughness, Glossiness, Ao, Orm]
            } else {
                &[Roughness, Glossiness, Ao, Metallic, Orm]
            };
            // Note CO104 (Track A R1), HC1: `plan_packing` passes a pre-packed `_rmaos`/`_rfaos` image only beside a
            // generated AO for its empty B and/or a specular for its flat A. Every other channel comes from the image.
            if let (Some(img), Some(kind)) = (by_role.get(&Rmaos), prepacked) {
                let ch = |slot: Slot| ChannelNeed::Source {
                    path: img.path.clone(),
                    role: Rmaos,
                    invert: false,
                    channel: rmaos_channel(slot),
                };
                recipes.push(Recipe {
                    kind,
                    channels: [
                        ch(Slot::Roughness),
                        ch(Slot::Metallic),
                        src(Ao, false).unwrap_or_else(|| ch(Slot::Ao)),
                        src(Specular, false).unwrap_or_else(|| ch(Slot::Specular)),
                    ],
                });
            } else if triggers.iter().copied().any(has) || forced.contains(&cs_pack) {
                // A loose map wins its slot over the `_orm` channel (DECISIONS Note AL2).
                let rough = src(Roughness, false)
                    .or_else(|| src(Glossiness, true))
                    .or_else(|| orm(1, false))
                    .unwrap_or(Missing(Slot::Roughness));
                let ao = src(Ao, false)
                    .or_else(|| orm(0, false))
                    .unwrap_or(Missing(Slot::Ao));
                let spec = src(Specular, false).unwrap_or(Missing(Slot::Specular));
                // DECISIONS Note R-fills-1: `auto` is `_rfaos` when a fuzz source reaches it, which only a fuzz map
                // the set reads as the skin mask does (Fuzz-1; a PBR-read one is its own `pbr_fuzz` job); `rfaos`
                // always is, with the G channel filled or defaulted when there is none; `rmaos` never is.
                let fuzz = match pack_recipe {
                    PackRecipe::Auto => src(Fuzz, false),
                    PackRecipe::Rfaos => Some(src(Fuzz, false).unwrap_or(Missing(Slot::Fuzz))),
                    PackRecipe::Rmaos => None,
                };
                match fuzz {
                    // Note AL5: an ORM's B has nowhere to go in an `_rfaos`.
                    Some(fuzz) => recipes.push(Recipe {
                        kind: RecipeKind::Rfaos,
                        channels: [rough, fuzz, ao, spec],
                    }),
                    None => {
                        let metal = src(Metallic, false)
                            .or_else(|| orm(2, false))
                            .unwrap_or(Missing(Slot::Metallic));
                        recipes.push(Recipe {
                            kind: RecipeKind::Rmaos,
                            channels: [rough, metal, ao, spec],
                        })
                    }
                }
            }
            if let Some(h) = src(Height, false).or_else(|| {
                forced
                    .contains(&RecipeKind::Parallax)
                    .then_some(Missing(Slot::Height))
            }) {
                recipes.push(Recipe {
                    kind: RecipeKind::Parallax,
                    channels: [h, MirrorR, MirrorR, Opaque],
                });
            }
        }
        Target::Vanilla if complex => {
            if [Roughness, Glossiness, Metallic, Height, Orm]
                .into_iter()
                .any(has)
                || forced.contains(&RecipeKind::CpmM)
            {
                let metal = src(Metallic, false).or_else(|| orm(2, false));
                let gloss = src(Glossiness, false)
                    .or_else(|| src(Roughness, true))
                    .or_else(|| orm(1, true));
                recipes.push(Recipe {
                    kind: RecipeKind::CpmM,
                    channels: [
                        metal
                            .clone()
                            .or_else(|| src(Specular, false))
                            .unwrap_or(Missing(Slot::EnvMask)),
                        gloss.unwrap_or(Missing(Slot::Glossiness)),
                        metal.unwrap_or(Missing(Slot::Metallic)),
                        src(Height, false).unwrap_or(Missing(Slot::Height)),
                    ],
                });
            }
        }
        Target::Vanilla => {
            if let Some(env) = src(Metallic, false)
                .or_else(|| orm(2, false))
                .or_else(|| src(Specular, false))
                .or_else(|| {
                    forced
                        .contains(&RecipeKind::VanillaM)
                        .then_some(Missing(Slot::EnvMask))
                })
            {
                recipes.push(Recipe {
                    kind: RecipeKind::VanillaM,
                    channels: [env, MirrorR, MirrorR, Opaque],
                });
            }
        }
    }
    // Hand-set fills, in path order: an assigned source replaces what the channel holds (DECISIONS Note DY).
    let mut winner: BTreeMap<(RecipeKind, usize), &Path> = BTreeMap::new();
    let mut displaced: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut skipped = vec![];
    for (r, fills) in &hand {
        let mut landed = false;
        // Each target, what joins its id to the reason in the unused message, and the reason.
        let mut why: Vec<(FillTarget, &str, String)> = vec![];
        // The list can name a channel twice (Note PY1). A bit for each channel of each recipe.
        let mut asked = 0u32;
        for t in fills.iter().map(named) {
            let (kind, ch) = match packed_target(t) {
                Ok(k) => k,
                Err(None) => continue,
                Err(Some(e)) => {
                    why.push((t, ": ", e));
                    continue;
                }
            };
            let index = match kind {
                RecipeKind::Rmaos => 0,
                RecipeKind::Rfaos => 1,
                RecipeKind::Parallax => 2,
                RecipeKind::CpmM => 3,
                RecipeKind::VanillaM => 4,
                RecipeKind::Group { .. } => continue,
            };
            let bit = 1 << (index * 4 + ch as u32);
            if asked & bit != 0 {
                continue;
            }
            asked |= bit;
            if let Some(w) = winner.get(&(kind, ch)) {
                why.push((t, " is ", format!("filled by {}", file_name(w))));
                continue;
            }
            let Some(recipe) = recipes.iter_mut().find(|x| x.kind == kind) else {
                why.push((t, ": ", format!("no _{} is planned", kind.suffix())));
                continue;
            };
            // A hand-set role that took this slot is assigned too: the first by path keeps it (Ruling 8).
            if let ChannelNeed::Source { path: held, .. } = &recipe.channels[ch] {
                if assigned(held) && *held < r.path {
                    why.push((t, " is ", format!("filled by {}", file_name(held))));
                    continue;
                }
            }
            // Glossiness into a roughness slot (or back) is stored inverted, as a suggested source is.
            let inverse = r.role.kind().and_then(ChannelKind::inverse);
            let invert = slot_of(kind, ch).is_some_and(|s| Some(s.kind()) == inverse);
            let old = std::mem::replace(
                &mut recipe.channels[ch],
                ChannelNeed::Source {
                    path: r.path.clone(),
                    role: r.role,
                    invert,
                    channel: None,
                },
            );
            if let ChannelNeed::Source { path, .. } = old {
                displaced
                    .entry(path)
                    .or_insert_with(|| format!("{} is filled by {}", t.id(), file_name(&r.path)));
            }
            winner.insert((kind, ch), &r.path);
            landed = true;
        }
        if !landed {
            let reason = match why.first() {
                Some((t, joint, e)) => format!("{}{joint}{e}", t.id()),
                None if fills.is_empty() => NO_FILLS.into(),
                None => "helper.fills names no packed channel".into(),
            };
            unused.push(Unused {
                path: r.path.clone(),
                role: r.role,
                reason,
            });
        }
        if !why.is_empty() {
            let why = why.into_iter().map(|(t, _, e)| (t, e)).collect();
            skipped.push((r.path.clone(), why));
        }
    }
    // `helper.read` and `helper.invert` apply wherever a selected source landed.
    for recipe in &mut recipes {
        for c in &mut recipe.channels {
            if let ChannelNeed::Source {
                path,
                invert,
                channel,
                ..
            } = c
            {
                if let Some(s) = sel.get(path) {
                    *invert ^= s.invert;
                    if let Some(read) = s.read {
                        *channel = Some(read.channel());
                    }
                }
            }
        }
    }
    let used: BTreeSet<PathBuf> = recipes
        .iter()
        .flat_map(|r| r.sources())
        .map(|(p, _)| p)
        .collect();
    for r in by_role.values() {
        if !used.contains(&r.path) {
            unused.push(Unused {
                path: r.path.clone(),
                role: r.role,
                reason: displaced.remove(&r.path).unwrap_or_else(|| {
                    unused_reason(target, complex, pack_recipe, r.role, &by_role)
                }),
            });
        }
    }
    unused.sort_by(|a, b| a.path.cmp(&b.path));
    SetRecipes {
        recipes,
        unused,
        skipped,
    }
}

/// The suffixes a set's recipes would add (spec §6.4 "Set membership", DECISIONS Note M7), from the raw roles
/// present, before anything is resolved.
pub fn predicted_suffixes(
    target: Target,
    complex: bool,
    roles: &BTreeSet<RawMap>,
) -> Vec<&'static str> {
    let raw: Vec<RawInput> = roles
        .iter()
        .map(|r| RawInput {
            path: PathBuf::from(r.id()),
            role: *r,
        })
        .collect();
    recipes_for_with(target, &raw, PackRecipe::Auto, complex)
        .0
        .iter()
        .map(|r| r.kind.suffix())
        .collect()
}

/// What a packed channel holds; serialised in `file_planned` (`job.pack.channels`) and the manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum ChannelSource {
    /// R (or luma) of a raw source; `invert` stores 1 − x. `channel` reads that channel of an `_orm` (0..=2,
    /// DECISIONS Note AL) or an `_rmaos` (0..=3, alpha included, Note CN) instead; absent otherwise, so no other
    /// job's JSON changes.
    Source {
        path: PathBuf,
        role: RawMap,
        invert: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<u8>,
    },
    /// A user fill (`packing.fill.<role>`); `code` is the 8-bit value written (255 − fill when inverted).
    Fill { role: RawMap, code: u8 },
    /// The neutral default of spec §6.4, 0..=1.
    Default { value: f32 },
    /// A copy of R.
    MirrorR,
    /// 1.0.
    Opaque,
}

impl ChannelSource {
    /// The channel's provenance (DECISIONS Note M12); `None` for a mirrored or opaque filler channel.
    pub fn provenance(&self, gray: GraySource) -> Option<Provenance> {
        match self {
            ChannelSource::Source {
                path,
                invert,
                channel,
                ..
            } => Some(Provenance::Source(format!(
                "{}{}:{}",
                if *invert { "1-" } else { "" },
                file_name(path),
                match (channel, gray) {
                    (Some(LUMA_CHANNEL), _) => "luma",
                    (Some(c), _) => ["R", "G", "B", "A"][usize::from(*c)],
                    (None, g) => g.label(),
                }
            ))),
            ChannelSource::Fill { code, .. } => Some(Provenance::Fill(code.to_string())),
            ChannelSource::Default { value } => Some(Provenance::Default(value.to_string())),
            ChannelSource::MirrorR | ChannelSource::Opaque => None,
        }
    }
}

/// A user fill for a missing slot (DECISIONS Note M5): the slot's own role, else the inverse quantity's role
/// inverted (roughness ↔ glossiness); the env mask takes the metallic, else the specular fill (Note M1).
fn fill_for(slot: Slot, p: &PackingSpec) -> Option<ChannelSource> {
    let direct = |role: RawMap| {
        p.fill
            .get(role)
            .map(|code| ChannelSource::Fill { role, code })
    };
    let inverted = |role: RawMap| {
        p.fill.get(role).map(|code| ChannelSource::Fill {
            role,
            code: 255 - code,
        })
    };
    match slot {
        Slot::Roughness => direct(RawMap::Roughness).or_else(|| inverted(RawMap::Glossiness)),
        Slot::Glossiness => direct(RawMap::Glossiness).or_else(|| inverted(RawMap::Roughness)),
        Slot::Metallic => direct(RawMap::Metallic),
        Slot::Ao => direct(RawMap::Ao),
        Slot::Specular => direct(RawMap::Specular),
        Slot::EnvMask => direct(RawMap::Metallic).or_else(|| direct(RawMap::Specular)),
        Slot::Height => direct(RawMap::Height),
        Slot::Fuzz => direct(RawMap::Fuzz),
    }
}

/// The neutral default of a slot (spec §6.4 defaults table, DECISIONS Note M1).
fn default_for(slot: Slot, p: &PackingSpec) -> f32 {
    match slot {
        Slot::Roughness => p.roughness_default as f32,
        Slot::Glossiness => (1.0 - p.roughness_default) as f32,
        Slot::Metallic | Slot::EnvMask => 0.0,
        Slot::Ao | Slot::Specular => 1.0,
        // 0: complex material on, parallax off (CS runs parallax only for 4/255 < alpha < 251/255, Spike S8; owner
        // 2026-10-10, amending Note M1's 0.5).
        Slot::Height => 0.0,
        // 0: no fuzz, for an `_rfaos` built without a fuzz source (Note R-fills-1).
        Slot::Fuzz => 0.0,
    }
}

/// The channels of a recipe with fills and defaults applied, and the channels that took a neutral default
/// (index, slot): each raises `PACK-DEFAULTED`; a filled channel does not (DECISIONS Note M5).
pub fn resolve_channels(r: &Recipe, p: &PackingSpec) -> ([ChannelSource; 4], Vec<(usize, Slot)>) {
    let mut defaulted = vec![];
    let channels = std::array::from_fn(|i| match &r.channels[i] {
        ChannelNeed::Source {
            path,
            role,
            invert,
            channel,
        } => ChannelSource::Source {
            path: path.clone(),
            role: *role,
            invert: *invert,
            channel: *channel,
        },
        ChannelNeed::MirrorR => ChannelSource::MirrorR,
        ChannelNeed::Opaque => ChannelSource::Opaque,
        ChannelNeed::Missing(slot) => fill_for(*slot, p).unwrap_or_else(|| {
            defaulted.push((i, *slot));
            ChannelSource::Default {
                value: default_for(*slot, p),
            }
        }),
    });
    (channels, defaulted)
}

/// One source of a packed job and its size and modification time when planning read it (final review I7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PackSource {
    pub path: PathBuf,
    pub role: RawMap,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stamp: Option<SourceStamp>,
    /// Note DY: the source's explicit `helper.read`, kept apart from the channel a recipe assigns (`_orm`, `_rmaos`),
    /// so the record names it. Absent otherwise, so no other job's JSON changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<crate::helper::HelperRead>,
}

/// How a packed output is built (`ResolvedJob::pack`). `sources[0].path` is the job's `input` (Note M8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PackJob {
    pub kind: RecipeKind,
    /// R, G, B, A.
    pub channels: [ChannelSource; 4],
    /// The `channels.grayscale_source` this recipe was planned with (provenance, analysis and report all use it).
    /// The pipeline assembles with this value, not with the final profile's, so the written image is the one that
    /// was analysed (DECISIONS Note M6). Serialised, so it shows in `file_planned` and the manifest.
    pub gray: GraySource,
    pub sources: Vec<PackSource>,
}

/// Whether the channel `path` feeds is stored inverted (DECISIONS N7).
pub fn invert_of(pk: &PackJob, path: &Path) -> bool {
    pk.channels
        .iter()
        .any(|c| matches!(c, ChannelSource::Source { path: p, invert: true, .. } if p == path))
}

/// Note DY: `read:<id>` for a source with an explicit `helper.read` (recorded as `SourceRef.fill`), so a changed
/// read re-encodes under `if-changed`; `None` without one.
pub fn read_of(s: &PackSource) -> Option<String> {
    s.read.map(|r| format!("read:{}", r.id()))
}

/// What `SourceRef.fill` records for a packed source; the pipeline records it and `if-changed` compares it, so the
/// two never drift. `read:<id>` as [`read_of`] when set, then `ch:<rgba>`, every channel the source feeds (Note
/// DY21), then `,inv:<rgba>` when only some of those channels are stored inverted (Note HS3).
pub fn source_fill(pk: &PackJob, s: &PackSource) -> String {
    let mut fed = String::new();
    let mut inv = String::new();
    for (c, l) in pk.channels.iter().zip(['r', 'g', 'b', 'a']) {
        if let ChannelSource::Source { path, invert, .. } = c {
            if *path == s.path {
                fed.push(l);
                if *invert {
                    inv.push(l);
                }
            }
        }
    }
    // Note HS3: `invert_of` is one flag per source, so a toggle that flips every channel of a mixed source shows
    // only here.
    let ch = if inv.is_empty() || inv == fed {
        format!("ch:{fed}")
    } else {
        format!("ch:{fed},inv:{inv}")
    };
    match read_of(s) {
        Some(r) => format!("{r},{ch}"),
        None => ch,
    }
}

#[cfg(test)]
mod tests {
    use super::common_size;
    use super::{slot_of, ChannelKind, RecipeKind, Slot};

    /// Note PR4: every recipe channel holds, as a slot, the kind its output sub-type's layout places there; the
    /// mirrored and opaque fillers are no slot and no kind. Catches `Slot::Fuzz` read as metallic or weight and a
    /// recipe whose channel order drifts from its output's layout.
    #[test]
    fn recipe_slots_hold_their_outputs_kinds() {
        for (slot, kind) in [
            (Slot::Roughness, ChannelKind::Roughness),
            (Slot::Glossiness, ChannelKind::Glossiness),
            (Slot::Metallic, ChannelKind::Metallic),
            (Slot::Ao, ChannelKind::Ao),
            (Slot::Specular, ChannelKind::Specular),
            (Slot::EnvMask, ChannelKind::EnvMask),
            (Slot::Height, ChannelKind::Height),
            (Slot::Fuzz, ChannelKind::FuzzMask),
        ] {
            assert_eq!(slot.kind(), kind, "{slot:?}");
        }
        for kind in [
            RecipeKind::Rmaos,
            RecipeKind::Rfaos,
            RecipeKind::Parallax,
            RecipeKind::CpmM,
            RecipeKind::VanillaM,
        ] {
            for (ch, want) in kind.subtype().channel_layout().into_iter().enumerate() {
                assert_eq!(
                    slot_of(kind, ch).map(Slot::kind),
                    want,
                    "{kind:?} channel {ch}"
                );
            }
        }
    }

    #[test]
    fn common_size_is_the_largest_of_one_aspect() {
        // Three sizes, in no order.
        assert_eq!(
            common_size(&[(64, 32), (256, 128), (128, 64)]),
            Some((256, 128))
        );
        // The first is a multiple of the second but not the largest.
        assert_eq!(
            common_size(&[(128, 64), (64, 32), (512, 256)]),
            Some((512, 256))
        );
        // A ratio that is not a power of two, and one size.
        assert_eq!(common_size(&[(600, 400), (900, 600)]), Some((900, 600)));
        assert_eq!(common_size(&[(48, 40)]), Some((48, 40)));
    }

    #[test]
    fn common_size_is_none_for_mixed_aspects_or_no_sources() {
        assert_eq!(common_size(&[(64, 64), (64, 32)]), None);
        // The odd one out is not the first, and the sizes are otherwise multiples.
        assert_eq!(common_size(&[(64, 32), (128, 64), (256, 255)]), None);
        assert_eq!(common_size(&[]), None);
    }

    /// The shared name is borrowed for UTF-8 and empty without a name.
    #[test]
    fn file_name_borrows_utf8_and_is_empty_without_a_name() {
        use super::file_name;
        use std::borrow::Cow;
        use std::path::Path;
        let p = Path::new("a/b/Rock_É.dds");
        assert!(matches!(file_name(p), Cow::Borrowed("Rock_É.dds")));
        assert_eq!(file_name(Path::new("..")), "");
        assert_eq!(file_name(Path::new("")), "");
    }
}
