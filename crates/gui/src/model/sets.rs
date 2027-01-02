//! The user's texture sets (M3b spec §3, §6.1): views for the Sets column and set editor, shared-slot ownership,
//! the engine inputs (`set_edits`, `output_paths`) and the drop rules. No egui types.
use super::history::CreatedFile;
use super::items::{ItemKind, ItemStatus, SetItem, TextureItem};
use super::txst_map::{
    fill_from_records, link_slots, record_shared_sets, slot_path_key, source_of, sources_at,
};
use super::AppModel;
use crate::pgp::prefix::{
    active_matches, check_file_name, check_rel_path, derive_match_diffuse, is_path_key, output_rel,
    prefix_is_typed, prefix_of, slot_match_path, slot_suffixes, strip_lead, MATCH_KEYS,
};
use crate::pgp::settings::Settings;
use crate::sets_doc::{names_file, DiffuseRecord, SetEntry, SetsDoc, SlotRef, SlotSource, TxstMap};
use engine::codes::{Code, Warning};
use engine::config::{Subtype, Target};
use engine::group::{base_of, split_vocab, VocabRole};
use engine::overrides::path_key_matches;
use engine::pack::RecipeKind;
use engine::sets::{fold_id, same_id, set_id, OutputKey, SetEdit};
use engine::shader::{SetShader, Shader, ShaderPick};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) use super::borrowed_unused::all_set_warnings;
pub use super::borrowed_unused::{borrowed_unused, WarningsBySet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SlotKind {
    // Group and slot in file order. The numbers name a slot across a selection of sets.
    Group(usize, usize),
    Diffuse,
    Normal,
    Emissive,
    /// The Advanced skin `_sk` (slot 3, shared with the emissive).
    SkinSk,
    Height,
    Rmaos,
    Coat,
    Fuzz,
    Subsurface,
    // Note GI (X12): the landscape sets' XPMF maps; no PGPatcher slot. Last, so the others keep their order.
    ProjectedNoise,
    DetailNormal,
    /// The Advanced skin `_wet` (slot 9) and `_detail_n` (slot 10): numbers past the game's, so the cards, locks and
    /// borrows (keyed by number) work on them while no game-facing writer sees them (`game_slot`).
    SkinWet,
    SkinDetail,
    Extra(usize),
}

/// The highest slot the game (PGPatcher `slotN`, a TXST, a NIF) has; the skin members' 9 and 10 are sdc's own.
pub const LAST_GAME_SLOT: u8 = 8;
/// The highest slot sdc numbers (the skin `_detail_n`).
pub const LAST_SLOT: u8 = 10;

impl SlotKind {
    pub(super) fn shader_map(self) -> bool {
        !matches!(self, Self::Extra(_) | Self::Group(..))
    }

    /// Every slot kind, in the slot commands' order. The set editor orders its cards by `slot_row` (F1 spec §5).
    pub const ALL: [SlotKind; 13] = [
        SlotKind::Diffuse,
        SlotKind::Normal,
        SlotKind::Rmaos,
        SlotKind::Height,
        SlotKind::Emissive,
        SlotKind::SkinSk,
        SlotKind::Subsurface,
        SlotKind::Coat,
        SlotKind::Fuzz,
        SlotKind::ProjectedNoise,
        SlotKind::DetailNormal,
        SlotKind::SkinWet,
        SlotKind::SkinDetail,
    ];
    /// The slot's number for the cards, locks and borrows: PGPatcher's 1-based `slotN` (DECISIONS P6), then 9 and 10
    /// for the skin `_wet` and `_detail_n`; `None` for the XPMF maps, which no slot, lock or borrow holds (Note GI).
    /// Anything the game reads (a `slotN`, a TXST or NIF slot, a 3D preview binding) takes `game_slot` instead.
    pub fn slot_number(self) -> Option<u8> {
        Some(match self {
            SlotKind::Diffuse => 1,
            SlotKind::Normal => 2,
            SlotKind::Emissive | SlotKind::SkinSk => 3,
            SlotKind::Height => 4,
            SlotKind::Rmaos => 6,
            SlotKind::Coat | SlotKind::Fuzz => 7,
            SlotKind::Subsurface => 8,
            SlotKind::SkinWet => 9,
            SlotKind::SkinDetail => 10,
            SlotKind::ProjectedNoise
            | SlotKind::DetailNormal
            | SlotKind::Group(..)
            | SlotKind::Extra(_) => return None,
        })
    }
    /// The slot the game has: `slot_number` up to [`LAST_GAME_SLOT`]; `None` for the XPMF maps and the skin members.
    pub fn game_slot(self) -> Option<u8> {
        self.slot_number().filter(|&n| n <= LAST_GAME_SLOT)
    }
    fn shared_skin_map(self) -> bool {
        matches!(
            self,
            Self::Normal | Self::SkinSk | Self::SkinWet | Self::SkinDetail
        )
    }
    /// One card: the same kind, or two kinds of one PGPatcher slot (3 or 7, Note AO).
    pub fn shares_card(self, o: SlotKind) -> bool {
        self == o
            || self
                .slot_number()
                .is_some_and(|n| o.slot_number() == Some(n))
    }
    /// The canonical file suffix under the prefix (`""` for the diffuse).
    pub fn suffix(self) -> &'static str {
        match self {
            SlotKind::Diffuse => "",
            SlotKind::Normal => "n",
            SlotKind::Emissive => "g",
            SlotKind::SkinSk => "sk",
            SlotKind::Height => "p",
            SlotKind::Rmaos => "rmaos",
            SlotKind::Coat => "cnr",
            SlotKind::Fuzz => "f",
            SlotKind::Subsurface => "s",
            SlotKind::ProjectedNoise => "noise",
            SlotKind::DetailNormal => "detail",
            SlotKind::SkinWet => "wet",
            SlotKind::SkinDetail => "detail_n",
            SlotKind::Group(..) | SlotKind::Extra(_) => "",
        }
    }
    /// The kind's name, with no file ending and no slot number (`numbered` adds it).
    pub fn label(self) -> &'static str {
        match self {
            SlotKind::Diffuse => "Diffuse",
            SlotKind::Normal => "Normal",
            SlotKind::Emissive => "Emissive",
            SlotKind::SkinSk => "Skin",
            SlotKind::Height => "Height",
            SlotKind::Rmaos => "RMAOS",
            SlotKind::Coat => "Coat normal",
            SlotKind::Fuzz => "Fuzz",
            SlotKind::Subsurface => "Subsurface",
            SlotKind::ProjectedNoise => "Projected noise",
            SlotKind::DetailNormal => "Detail normal",
            SlotKind::SkinWet => "Skin wet",
            SlotKind::SkinDetail => "Skin detail",
            SlotKind::Group(..) => "Group map",
            SlotKind::Extra(_) => "Extra map",
        }
    }
}

/// Note GI (X16): the Detail normal card's hover in a landscape set.
pub const DETAIL_NORMAL_HOVER: &str =
    "Community Shaders doesn't draw the projected detail normal in this build; it shows without CS.";

/// Note NZ5: whose names a set's PGPatcher slots 3 and 8 take, from its shader: every place that names a slot asks
/// `card` (or a function over it), so they agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotNames {
    /// The PBR family: slot 3 is the emissive.
    Pbr,
    /// Advanced Skin: slot 3 is the `_sk`.
    Skin,
    /// A PBR set with no shader pick: slot 3 can be either.
    PbrUnpicked,
    Other,
}

impl SlotNames {
    /// The names for `shader`, the set's pick or saved choice; without one, for a set that is `pbr` by its files.
    pub fn of(shader: Option<Shader>, pbr: bool) -> Self {
        match shader {
            Some(s) if s.is_pbr_family() => Self::Pbr,
            Some(Shader::AdvancedSkin) => Self::Skin,
            None if pbr => Self::PbrUnpicked,
            _ => Self::Other,
        }
    }

    /// The name of slot `n` where it is not a kind's own label: slots 3 and 7 hold two kinds (Note AO), and slot 8 of a
    /// PBR set the subsurface `_s` or the coat diffuse `_coat` (Note NZ6).
    fn card(self, n: u8) -> Option<&'static str> {
        match (n, self) {
            (3, Self::Pbr) => Some(SlotKind::Emissive.label()),
            (3, Self::Skin) => Some(SlotKind::SkinSk.label()),
            (3, _) => Some("Emissive / Skin"),
            (7, _) => Some("Coat normal / Fuzz"),
            (8, Self::Pbr | Self::PbrUnpicked) => Some("Subsurface / Coat diffuse"),
            _ => None,
        }
    }

    /// `card`, else the kind's own label.
    fn short(self, kind: SlotKind) -> &'static str {
        kind.slot_number()
            .and_then(|n| self.card(n))
            .unwrap_or(kind.label())
    }
}

/// The name of slot 6, by the pack it holds (Note HE1).
fn rmaos_text(rfaos: bool) -> &'static str {
    if rfaos {
        "RFAOS"
    } else {
        SlotKind::Rmaos.label()
    }
}

/// `name` with the number the game has the slot under, "Height (slot 4)"; the name alone for a map with none (the XPMF
/// maps, and the skin `_wet` and `_detail_n`, whose 9 and 10 are sdc's own). A table, since each empty row asks each
/// frame: every name `SlotNames::short` and `SetView::slot_text` give a game slot is in it.
fn numbered(name: &'static str) -> &'static str {
    match name {
        "Diffuse" => "Diffuse (slot 1)",
        "Normal" => "Normal (slot 2)",
        "Emissive" => "Emissive (slot 3)",
        "Skin" => "Skin (slot 3)",
        "Emissive / Skin" => "Emissive / Skin (slot 3)",
        "Height" => "Height (slot 4)",
        "RMAOS" => "RMAOS (slot 6)",
        "RFAOS" => "RFAOS (slot 6)",
        "Coat normal / Fuzz" => "Coat normal / Fuzz (slot 7)",
        "Subsurface" => "Subsurface (slot 8)",
        "Subsurface / Coat diffuse" => "Subsurface / Coat diffuse (slot 8)",
        _ => name,
    }
}

/// `slot` as a menu or a message outside the rows names it, in a set that takes `names`: with its number only where the
/// slot's name is not the kind's own (`SlotNames::card`).
pub fn slot_label(slot: SlotKind, names: SlotNames) -> &'static str {
    slot.slot_number()
        .and_then(|n| names.card(n))
        .map_or(slot.label(), numbered)
}

/// Note AO: the kinds `names` gives a card of `slot`'s PGPatcher slot (`Coat normal or Fuzz` for slot 7). A drop still
/// takes every kind of the slot.
pub fn slot_kinds_label(slot: SlotKind, names: SlotNames) -> String {
    match (slot.slot_number(), names) {
        (Some(3), SlotNames::Pbr) => return SlotKind::Emissive.label().into(),
        (Some(3), SlotNames::Skin) => return SlotKind::SkinSk.label().into(),
        (Some(8), SlotNames::Pbr | SlotNames::PbrUnpicked) => {
            return format!("{} or Coat diffuse", SlotKind::Subsurface.label())
        }
        _ => {}
    }
    let kinds: Vec<&str> = SlotKind::ALL
        .iter()
        .filter(|k| k.shares_card(slot))
        .map(|k| k.label())
        .collect();
    kinds.join(" or ")
}

/// Note FI11 (A15): slot `n` as the set editor's empty card names it, without the "(slot n)" its title adds (the Match
/// menu and Slot commands say the number themselves). Slot 5 has no card: the cubemap. A vanilla set (`None`) takes the
/// Meshes tab's name for the texture-set slot (`edit_slot_label`, read only; keep in step with nif_edit.rs).
pub fn slot_name(names: Option<SlotNames>, n: u8) -> &'static str {
    let Some(names) = names else {
        return super::meshes::nif_edit::edit_slot_label(0, 0, 0, usize::from(n.max(1) - 1));
    };
    match SlotKind::ALL.iter().find(|k| k.slot_number() == Some(n)) {
        Some(k) => names.short(*k),
        None => "Cubemap",
    }
}

/// The title of `slot`'s row holding the file `key` in a set drawn by `shader`: a grass file in the Diffuse row is
/// "Complex grass", and a `_coat` source in the Subsurface slot the coat colour + strength (M6 Track E spec §3.1,
/// DECISIONS Note U2), decided by the file name. `key` is empty for a file no item names (a typed path, a record's).
pub fn card_title(
    slot: SlotKind,
    key: &str,
    shader: Option<Shader>,
    names: SlotNames,
) -> &'static str {
    if slot == SlotKind::Diffuse && shader == Some(Shader::ComplexGrass) {
        return "Complex grass";
    }
    // Only this slot reads the file name: the row of an own file comes here each frame.
    if slot == SlotKind::Subsurface {
        let stem = Path::new(key)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        if split_vocab(&stem).is_some_and(|(_, v)| v.role == VocabRole::CoatColour) {
            return "Coat colour + strength";
        }
    }
    // A file in slot 3 is one kind: its own label.
    if !key.is_empty() && slot.slot_number() == Some(3) {
        return slot.label();
    }
    names.short(slot)
}

/// One row of the Match row, or one choice of the + menu (F1 spec §3.2): slot number, slot name, path (stored
/// form, no `.dds`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotMatch {
    pub n: u8,
    pub slot: String,
    pub path: String,
}

/// Why Edit match… is off on a set the editor shows no JSON panel for (no Match row).
pub const EDIT_MATCH_OFF: &str =
    "This set has no PGPatcher JSON settings, so it has no match rules";

/// The field Edit match… focuses: the first match's path box (`match<N>`, a pending Diffuse included), else `match`, the
/// + that adds one.
pub fn edit_match_field(m: &AppModel, v: &SetView) -> String {
    match m.match_rows(v).first() {
        Some(m) => format!("match{}", m.n),
        None => "match".to_string(),
    }
}

/// Whether slot `n` (1 to 8) of `v` has a row in `slot_matches`. The set editor asks each frame, so it allocates nothing.
pub(super) fn has_match_row(v: &SetView, n: u8) -> bool {
    let filled = |s: &str| !s.trim().is_empty();
    match v.settings.get(MATCH_KEYS[usize::from(n - 1)]) {
        None => n == 1 && v.derived_match.as_deref().is_some_and(filled),
        Some(Value::String(s)) => n != 1 || filled(s),
        Some(_) => false,
    }
}

/// The stored matches of `v`: its active slot matches plus the empty rows (`matchN = ""`, N ≥ 2: added by + and not
/// filled in yet; `match1 = ""` is the diffuse turned off). `AppModel::match_rows` adds the pending Diffuse row.
pub fn slot_matches(v: &SetView) -> Vec<SlotMatch> {
    let derived = v.derived_match.as_deref().unwrap_or("");
    let empty = (2..=8u8).filter(|n| {
        v.settings
            .get(MATCH_KEYS[usize::from(n - 1)])
            .and_then(Value::as_str)
            .is_some_and(|s| s.trim().is_empty())
    });
    let mut active: Vec<SlotMatch> = active_matches(&v.settings, derived)
        .into_iter()
        .chain(empty.map(|n| (n, String::new())))
        .map(|(n, path)| SlotMatch {
            n,
            slot: v.slot_name(n).to_string(),
            path,
        })
        .collect();
    active.sort_by_key(|a| a.n);
    active
}

/// The slots 1 to 8 of `v` without a row in `slot_matches`, which + offers. The diffuse starts from the derived path,
/// any other slot the set fills from `slot_match_path` (DECISIONS V1), the rest empty (owner, 2026-10-12).
pub fn free_slots(v: &SetView) -> Vec<SlotMatch> {
    let derived = v.derived_match.as_deref().unwrap_or("");
    let filled: Vec<SlotKind> = v
        .slots
        .iter()
        .filter(|(_, f)| f.is_filled())
        .map(|(k, _)| *k)
        .collect();
    // Prefilled only when PGPatcher's slot-N list strips the suffix, so its prefix is sdc's (controller ruling): `_s` in
    // slot 8 would split it, so that row starts empty.
    let path = |n: u8| {
        filled
            .iter()
            .find(|k| {
                k.slot_number() == Some(n)
                    && slot_suffixes(n).contains(&format!("_{}", k.suffix()).as_str())
            })
            .map_or_else(String::new, |k| slot_match_path(derived, k.suffix()))
    };
    (1..=8u8)
        .filter(|n| !has_match_row(v, *n))
        .map(|n| SlotMatch {
            n,
            slot: v.slot_name(n).to_string(),
            path: if n == 1 { derived.to_string() } else { path(n) },
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotFill {
    Empty,
    Own {
        item: String,
    },
    /// A finished output of set `from`, used here through a slot command. `from` is the set that owns the file, also
    /// when the share passes through sets that share the slot in turn (Note JN1).
    Borrowed {
        from: String,
        item: String,
    },
}

impl SlotFill {
    /// The item this fill uses (own or borrowed), if any.
    pub fn item(&self) -> Option<&str> {
        match self {
            Self::Own { item } | Self::Borrowed { item, .. } => Some(item),
            Self::Empty => None,
        }
    }

    /// The slot holds a file (own or borrowed).
    pub fn is_filled(&self) -> bool {
        !matches!(self, Self::Empty)
    }
}

/// A line of an `[[sets]]` entry that matches nothing: the card's red "?" chip and a Problems row (Note DU).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Missing {
    /// The entry's files have all gone (its fix is Delete set).
    NoFilesLeft,
    /// An `add` or `remove` path that names no file.
    File(String),
    /// The entry's own `borrow.slot<slot>` line, from set `from`, which fills nothing (Note NS15): set `from` is gone
    /// (`!empty`), or (`empty`) it exports no file there: it has none of its own and the sets it shares that slot from
    /// in turn end with none, or the shares loop back. `itself`: the line names the set itself, which keeps its own
    /// file.
    Borrow {
        slot: u8,
        from: String,
        empty: bool,
        itself: bool,
    },
}

impl Missing {
    pub fn text(&self) -> String {
        match self {
            Missing::NoFilesLeft => NO_FILES_LEFT.into(),
            Missing::File(f) => f.clone(),
            Missing::Borrow {
                slot,
                from,
                empty,
                itself,
            } => {
                let none = match (itself, empty) {
                    (true, _) => " (this set itself)",
                    (false, true) => " (it has none)",
                    (false, false) => "",
                };
                // The skin slots past the game's have no `slotN` a user knows: name them.
                let name = SlotKind::ALL
                    .iter()
                    .find(|k| *slot > LAST_GAME_SLOT && k.slot_number() == Some(*slot))
                    .map_or_else(|| format!("slot{slot}"), |k| k.label().to_string());
                format!("{name} from {from}{none}")
            }
        }
    }
}

/// Note HL5: where a set's `derived_match` (the entry's `match1`) comes from, in this order: a mapping (a base, or a
/// record's slot 1), the PBR albedo or diffuse, the set's own base path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchFrom {
    Albedo,
    Mapping,
    BasePath,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GroupCard {
    group: Arc<engine::target_file::Group>,
    assigned: Option<Arc<HashMap<std::path::PathBuf, usize>>>,
    titles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SetView {
    pub(crate) group: Option<Arc<GroupCard>>,
    pub(crate) extras: Option<Arc<BTreeMap<usize, ExtraRow>>>,
    /// Note JW1: empty cells of the final linked row, in display order.
    pub empty: Vec<SlotKind>,
    /// Note JW1: the card description and last hover line, or an empty string for a full card.
    pub empty_line: String,
    /// The engine key (`""` for a created set with no members yet).
    pub key: String,
    pub id: String,
    /// Item keys of every member, packed outputs and raw sources included.
    pub members: Vec<String>,
    pub slots: BTreeMap<SlotKind, SlotFill>,
    /// The set's own items whose slot a borrow fills, with that slot: they are written all the same (Note RL10).
    pub displaced: Vec<(SlotKind, String)>,
    /// A TruePBR JSON set: the diffuse resolves to `pbr_albedo`. Not `skin_albedo` since AG90 (owner: Advanced skin
    /// sets get no PGPatcher JSON); the engine's PBR follow-ons still use [`is_pbr_diffuse`].
    pub pbr: bool,
    /// Note HL5: the set is written as a PGPatcher JSON entry: `pbr`, or a PBR-picked set with no `pbr_albedo`
    /// (not a skin or shared set).
    pub json: bool,
    /// Note RL: the set's own files are written under `prefix` on Community Shaders: a set with a PBR albedo, and one
    /// without that has an entry and whose files no mapping and no `output_name` places.
    pub own_prefix: bool,
    /// Note HL5: what `derived_match` came from.
    pub match_from: Option<MatchFrom>,
    /// The diffuse resolves to `skin_albedo`: an Advanced skin set (no JSON, the skin card, AG90).
    pub skin: bool,
    /// A shared skin set (Note HG): marked Advanced skin, holding no diffuse and no Rmaos, only the maps other skin
    /// sets use. Derived in the GUI by [`is_shared`].
    pub shared: bool,
    /// Slots (record numbering, 1-based) an empty slot of the set's texture set record took from the set that writes
    /// that path: slot → that set's id. Each is also a `SlotFill::Borrowed` in `slots` (Note HG).
    pub filled: BTreeMap<u8, String>,
    /// Slots the user turned a record fill off for (`no_fill`): slot → the id of the set that writes the path, empty
    /// when no set does any more.
    pub fill_off: BTreeMap<u8, String>,
    /// Slots the record names that no set in the project writes: slot → the record path. They count as supplied.
    pub record_supplied: BTreeMap<u8, String>,
    /// The Rmaos slot holds (or, empty, would hold) an RFAOS pack: the slot reads RFAOS, not RMAOS (Note HE1).
    pub rfaos: bool,
    pub created: bool,
    /// `add`/`remove`/`share` entries of `sdc-project.toml` that match no file (Review focus 1).
    pub missing: Vec<Missing>,
    /// Note HH7: item keys of the helpers of other sets (or of no set) this set shares (`SetEntry::share`).
    pub shared_helpers: Vec<String>,
    /// Slots whose finished output this set owns while another set borrows it.
    pub owns: Vec<SlotKind>,
    pub derived_match: Option<String>,
    /// Note RL7: `derived_match` as the set's own files spell it, where it is the set's base path. It names the outputs
    /// only (`path_match`).
    pub spelled_match: Option<String>,
    /// The output prefix, or why there is none (shown, and an export block for a PBR set on CS).
    pub prefix: Option<String>,
    pub prefix_error: Option<String>,
    /// The set's own JSON settings.
    pub settings: Settings,
    /// M6: the engine's shader pick (from the plan), the saved choice (from `sdc-project.toml`), and the set's
    /// SHADER-* warnings.
    pub shader: Option<ShaderPick>,
    pub shader_choice: Option<SetShader>,
    pub set_warnings: Vec<Warning>,
    /// F3a Task 8: the locked slot numbers (`SetEntry::lock`).
    pub locks: BTreeSet<u8>,
    /// The texture set record the set is mapped to (`SetEntry::txst`), for the card line and the menu.
    pub txst: Option<TxstMap>,
    pub(crate) output_name: Option<String>,
    pub(crate) cs_txst: Option<Box<super::cs_pbr::CsBlock>>,
    pub(crate) cs_mato: Option<Box<super::cs_pbr::CsBlock>>,
    pub(crate) shows_cm_card: bool,
    /// The engine's recipe reports for this set (`SetItem::recipes`), read by the Sets column pill.
    pub recipes: Vec<engine::events::RecipeReport>,
    /// The set's `_rfaos` keeps `rfaos` with no `[files]` entry saying so.
    pub rfaos_inherited: bool,
    /// The id's last parts that tell it from every other set (see [`short_names`]). Set by `build_views`; a view
    /// `splice_views` rebuilds keeps its old value.
    pub short: String,
    /// Game slot (1..=8) → the non-empty string `slotN` the set's JSON entry carries, resolved to the set that writes
    /// that path. Only a set that writes a PGPatcher entry (`pbr_export::writes_entry`) has any (`link_slots`); set by
    /// `build_views`.
    pub linked: BTreeMap<u8, SlotLink>,
    /// Note RG: game slot → the texture its `slotN` follows (`SetEntry::slot_links`, only a line whose stored string is
    /// still the `slotN`). `link_slots` puts the path that texture is written to now into `settings`, so every reader
    /// of the view takes it from there.
    pub slot_refs: BTreeMap<u8, SlotRef>,
    /// The fills the exported JSON's feature keys read (`feature_slots`): `slots` with the own and borrowed fills of
    /// each game slot that holds a link from another set (a path, typed or picked, that resolves to a set's output)
    /// or a clear (`slotN = ""`) left out, and each such link's file under the row it fills (`SlotLink::row`). `None`
    /// when no link counts and no game slot is cleared over an own or borrowed file. Only a set that writes a PGPatcher
    /// entry
    /// (`pbr_export::writes_entry`) has any (`link_slots`); set by `build_views` and `splice_views`.
    pub features: Option<BTreeMap<SlotKind, SlotFill>>,
    /// The files this set's own members write (review E13): each own slot's planned output in slot order, then every
    /// other member with a job in member order (a complex `_m` or a packed output that fills no slot, an own file a
    /// borrow displaced, a second member of one kind), each path once. Each entry is the member's slot kind (`slot_of`;
    /// `None` for an unslotted member), the item's key and its output path. Borrowed and linked slots are other sets'
    /// files. Set at the end of `finish_view`, so both view builders give it.
    pub outputs: Vec<(Option<SlotKind>, String, PathBuf)>,
}

/// A `slotN` path of a set's JSON entry, and what it names (review E1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotLink {
    /// The path the JSON names (backslashes): the `slotN` value, or where the texture it follows is written now (Note
    /// RG).
    pub path: String,
    /// The set whose output this path is (its id), when one writes it.
    pub from: Option<String>,
    /// That set's `short` name.
    pub from_short: Option<String>,
    /// The item key that writes it (any planned output of that set, `txst_map::written_outputs`).
    pub item: Option<String>,
    /// The source item's slot kind (`slot_of`), Z9's "exact slot kind": `None` when no set writes the path, and for an
    /// output that fills no slot (a complex `_m`), which is a local file but counts for no feature (`set_features`).
    pub kind: Option<SlotKind>,
    /// The row this link fills: `kind`, or for a typed path `link_row_kind(v, n)`. `None` for game slot 5.
    pub row: Option<SlotKind>,
    /// That row's title (`SetView::link_title`), resolved with the link: the source's file names it. `""` without a row.
    pub title: &'static str,
    /// Note RG2: why the texture this link follows is no file the export writes. `path` is then the stored string, which
    /// no reader may take for a file, and `from` and `item` are `None`.
    pub broken: Option<String>,
}

/// The displayed occupant the user agreed to replace. Keep the full key or path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BorrowOccupant {
    Own { item: String },
    Borrowed { item: String, from: String },
    Record { path: String },
}

impl BorrowOccupant {
    pub(super) fn from_shown(shown: SlotShown<'_>) -> Option<Self> {
        match shown {
            SlotShown::Own { item } => Some(Self::Own { item: item.into() }),
            SlotShown::Borrowed { item, from } => Some(Self::Borrowed {
                item: item.into(),
                from: from.into(),
            }),
            SlotShown::Record { path } => Some(Self::Record { path: path.into() }),
            _ => None,
        }
    }

    fn matches(&self, shown: &SlotShown<'_>) -> bool {
        match (self, shown) {
            (Self::Own { item }, SlotShown::Own { item: current }) => item == current,
            (
                Self::Borrowed { item, from },
                SlotShown::Borrowed {
                    item: current,
                    from: owner,
                },
            ) => item == current && same_id(from, owner),
            (Self::Record { path }, SlotShown::Record { path: current }) => path == current,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BorrowOutcome {
    Joined,
    AskReplace {
        kind: SlotKind,
        existing: BorrowOccupant,
    },
    Refused(String),
}

/// What the exported JSON carries for a kind's row, in the order `slots_of` writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotShown<'a> {
    Linked(&'a SlotLink),
    /// An own or borrowed file whose game slot holds a link for another kind (slot 7: a `_f` under a link to a
    /// `_cnr`): the JSON's `slotN` is the link, so this file is not written there.
    Replaced {
        item: &'a str,
        by: &'a SlotLink,
    },
    /// `slotN = ""` over a slot the set fills: the JSON leaves it empty.
    Cleared {
        item: &'a str,
    },
    Own {
        item: &'a str,
    },
    Borrowed {
        from: &'a str,
        item: &'a str,
    },
    Record {
        path: &'a str,
    },
    Empty,
}

impl SlotShown<'_> {
    /// Whether the row counts as holding a texture.
    pub fn is_filled(&self) -> bool {
        matches!(
            self,
            SlotShown::Linked(_)
                | SlotShown::Own { .. }
                | SlotShown::Borrowed { .. }
                | SlotShown::Record { .. }
        )
    }
}

/// The settings keys of the game slots, so a reader allocates none (`slot_shown` runs per row per frame).
pub(super) const SLOT_KEYS: [&str; LAST_GAME_SLOT as usize] = [
    "slot1", "slot2", "slot3", "slot4", "slot5", "slot6", "slot7", "slot8",
];

/// The `slotN` value of game slot `n` (1..=8) when it is a string: `Some("")` is an explicit clear.
pub(crate) fn slot_string(s: &Settings, n: u8) -> Option<&str> {
    match s.get(*SLOT_KEYS.get(usize::from(n).checked_sub(1)?)?) {
        Some(Value::String(p)) => Some(p),
        _ => None,
    }
}

/// Whether `s` holds a link: a non-empty string `slotN` for some game slot. A clear (`slotN = ""`) names no set.
pub(crate) fn has_slot_link(s: &Settings) -> bool {
    (1..=LAST_GAME_SLOT).any(|n| slot_string(s, n).is_some_and(|p| !p.is_empty()))
}

/// Whether `s` clears a game slot (`slotN = ""` for some N).
pub(crate) fn has_slot_clear(s: &Settings) -> bool {
    (1..=LAST_GAME_SLOT).any(|n| slot_string(s, n) == Some(""))
}

/// The fills that decide `v`'s PGPatcher feature keys and their blocks (review E1, Task 12). No allocation, so a
/// per-frame reader can call it.
pub fn feature_slots(v: &SetView) -> &BTreeMap<SlotKind, SlotFill> {
    v.features.as_ref().unwrap_or(&v.slots)
}

/// One file or path the exported JSON names in `v`'s slots (review E1, Task 15a), in the three states Export checks:
/// a local file (`Fill`, `Linked`), a typed path no set writes (`External`), or nothing (a cleared slot has no item).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonFile<'a> {
    /// An own or borrowed file the JSON keeps: no `slotN` overrides its game slot (or it has none, 9 and 10).
    Fill(SlotKind, &'a SlotFill),
    /// A `slotN` that names a set's output: a local file, on the row the link fills.
    Linked(u8, &'a SlotLink),
    /// A `slotN` no set writes, on game slot `n`: it fills the slot, and there is no local file to check.
    External(u8),
    /// Note RG2: a followed texture the export does not write: it fills the slot, so nothing else is said to be missing,
    /// and Export holds the set's entry.
    Broken(u8, &'a SlotLink),
}

impl JsonFile<'_> {
    /// Whether this fills `kind`'s row: a fill of that kind, a link on that row, or a typed path or a link whose texture
    /// is gone (so nobody knows its kind) on its game slot.
    pub fn fills(&self, kind: SlotKind) -> bool {
        match self {
            JsonFile::Fill(k, _) => *k == kind,
            JsonFile::Linked(_, l) => l.row == Some(kind),
            JsonFile::Broken(n, _) | JsonFile::External(n) => kind.game_slot() == Some(*n),
        }
    }
}

/// What `v`'s exported JSON names, from the fields its feature keys read (`feature_slots`, `linked`), so Export checks
/// the material it writes: the fills of `feature_slots` (a cleared slot's are already left out) except those on a game
/// slot that holds a `slotN` link, then each link, as `Linked` when it names a set's output, else `External`. On a set
/// that writes no entry (`linked` empty, `features` unset) these are its own and borrowed fills. No allocation.
pub fn json_files(v: &SetView) -> impl Iterator<Item = JsonFile<'_>> {
    let fills = feature_slots(v)
        .iter()
        .filter(|(k, f)| {
            k.shader_map()
                && f.is_filled()
                && !k.game_slot().is_some_and(|n| v.linked.contains_key(&n))
        })
        .map(|(k, f)| JsonFile::Fill(*k, f));
    let links = v.linked.iter().map(|(n, l)| match (&l.broken, &l.from) {
        (Some(_), _) => JsonFile::Broken(*n, l),
        (None, Some(_)) => JsonFile::Linked(*n, l),
        (None, None) => JsonFile::External(*n),
    });
    fills.chain(links)
}

/// Whether the JSON `v` writes keeps its own or borrowed fill of `kind` (ruling 3b-F8): a `JsonFile::Fill` of that
/// kind, so no `slotN` link or clear overrides its game slot. The one answer to "slot string or fill" for Export's
/// clash, `unresolved_slots` and the editor's conflict rows (`view_row`).
pub fn json_keeps_fill(v: &SetView, kind: SlotKind) -> bool {
    json_files(v).any(|f| matches!(f, JsonFile::Fill(k, _) if k == kind))
}

/// What `kind`'s row of `v` shows: the one rule is that it reads what the exported JSON carries (`slots_of`):
/// a link first, then an own or borrowed file the link or an empty `slotN` overrides, then the file itself.
pub fn slot_shown(v: &SetView, kind: SlotKind) -> SlotShown<'_> {
    if let Some(l) = v.linked.values().find(|l| l.row == Some(kind)) {
        return SlotShown::Linked(l);
    }
    let file = match v.slots.get(&kind) {
        Some(SlotFill::Own { item }) => Some(SlotShown::Own { item }),
        Some(SlotFill::Borrowed { from, item }) => Some(SlotShown::Borrowed { from, item }),
        _ => None,
    };
    if let Some(file) = file {
        let item = match &file {
            SlotShown::Own { item } | SlotShown::Borrowed { item, .. } => *item,
            _ => "",
        };
        if let Some(n) = kind.game_slot() {
            if let Some(by) = v.linked.get(&n) {
                return SlotShown::Replaced { item, by };
            }
            // A clear counts only on a set that writes an entry, where `link_slots` left the file out of `features`
            // (Task 15a): elsewhere no JSON carries the `slotN`, and the file shows as itself.
            if slot_string(&v.settings, n) == Some("")
                && v.features.as_ref().is_some_and(|f| !f.contains_key(&kind))
            {
                return SlotShown::Cleared { item };
            }
        }
        return file;
    }
    match kind.slot_number().and_then(|n| v.record_supplied.get(&n)) {
        Some(path) => SlotShown::Record { path },
        None => SlotShown::Empty,
    }
}

/// Whether the link or clear on slot `kind` speaks for `v`'s own file there, so the card has no picture of that file.
pub fn own_file_hidden(v: &SetView, kind: SlotKind) -> bool {
    matches!(
        slot_shown(v, kind),
        SlotShown::Replaced { .. } | SlotShown::Linked(_) | SlotShown::Cleared { .. }
    )
}

/// Whether `v`'s card has a picture of `item`: in one of its slots, or as a member beside them (docked, folded in a
/// "+K" list or trailing).
pub fn card_shows(v: &SetView, item: &str) -> bool {
    let own = |f: &SlotFill| matches!(f, SlotFill::Own { item: i } if i == item);
    view_row(v).iter().any(|c| match slot_shown(v, c.kind) {
        SlotShown::Own { item: i } | SlotShown::Borrowed { item: i, .. } => i == item,
        SlotShown::Linked(l) => l.item.as_deref() == Some(item),
        _ => false,
    }) || v.members.iter().any(|m| m == item)
        && !v
            .slots
            .iter()
            .any(|(k, f)| own(f) && own_file_hidden(v, *k))
}

/// A typed path's row: the kind the view already has on game slot `n`, else 1 Diffuse, 2 Normal, 3 Emissive,
/// 4 Height, 6 Rmaos, 7 Coat, 8 Subsurface; `None` for 5.
pub fn link_row_kind(v: &SetView, n: u8) -> Option<SlotKind> {
    v.slots
        .keys()
        .find(|k| k.game_slot() == Some(n))
        .copied()
        .or(match n {
            1 => Some(SlotKind::Diffuse),
            2 => Some(SlotKind::Normal),
            3 => Some(SlotKind::Emissive),
            4 => Some(SlotKind::Height),
            6 => Some(SlotKind::Rmaos),
            7 => Some(SlotKind::Coat),
            8 => Some(SlotKind::Subsurface),
            _ => None,
        })
}

/// The joined tails a set's member names carry past the base (Note GW1): `_detail_n` in a Landscape, PBR Landscape
/// or Advanced skin set, `_wet` in an Advanced skin set only, and `_detail` / `_detailnorm` in those and in a plain
/// set that joined one (`Detail`). A lone `rock_detail` is its own set with no tail, as in the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tails {
    Plain,
    Detail,
    Landscape,
    Skin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtraRow {
    title: String,
    suffix: String,
    locked: bool,
}

impl SetView {
    pub fn is_group(&self) -> bool {
        self.group_id().is_some()
    }
    pub(crate) fn group_id(&self) -> Option<&str> {
        group_pick(self.shader.as_ref(), self.shader_choice.as_ref())
    }

    /// A group is named by its bare file, or the first filled slot if it has none.
    pub(super) fn name_slot(&self) -> Option<SlotKind> {
        if !self.is_group() {
            return Some(SlotKind::Diffuse);
        }
        self.slots
            .keys()
            .copied()
            .find(|&k| self.group_suffix(k) == Some(""))
            .or_else(|| self.slots.keys().next().copied())
    }
    pub(super) fn name_fill(&self) -> Option<&SlotFill> {
        self.slots.get(&self.name_slot()?)
    }
    pub(crate) fn locked(&self, kind: SlotKind) -> bool {
        if let SlotKind::Extra(i) = kind {
            return self
                .extras
                .as_ref()
                .and_then(|e| e.get(&i))
                .is_some_and(|e| e.locked);
        }
        kind.slot_number().is_some_and(|n| self.locks.contains(&n))
    }

    pub(crate) fn group_title(&self, kind: SlotKind) -> Option<&str> {
        if let SlotKind::Extra(i) = kind {
            return Some(&self.extras.as_ref()?.get(&i)?.title);
        }
        let SlotKind::Group(_, i) = kind else {
            return None;
        };
        self.group.as_ref()?.titles.get(i).map(String::as_str)
    }

    pub(crate) fn group_kind(&self, i: usize) -> Option<SlotKind> {
        let g = &self.group.as_ref()?.group;
        g.slots.get(i)?;
        Some(SlotKind::Group(g.order, i))
    }
    pub(crate) fn group_suffix(&self, slot: SlotKind) -> Option<&str> {
        if let SlotKind::Extra(i) = slot {
            return Some(&self.extras.as_ref()?.get(&i)?.suffix);
        }
        let SlotKind::Group(_, i) = slot else {
            return None;
        };
        Some(&self.group.as_ref()?.group.slots.get(i)?.suffix)
    }
    fn group_item(
        m: &AppModel,
        group: &engine::target_file::Group,
        item: &TextureItem,
    ) -> Option<SlotKind> {
        let name = read_name(m, item);
        let stem = Path::new(&name).file_stem()?.to_str()?;
        let i = m
            .type_mode()
            .rules?
            .group_slot(&group.id, stem, &m.suffix_aliases)?;
        Some(SlotKind::Group(group.order, i))
    }

    pub(crate) fn incoming(&self, m: &AppModel, item: &TextureItem) -> Option<SlotKind> {
        if !self.is_group() {
            return slot_of(item);
        }
        let card = self.group.as_ref()?;
        if let Some(assigned) = &card.assigned {
            if let Some(&n) = assigned.get(&item.input) {
                return self.group_kind(n);
            }
            if self.members.contains(&item.key) {
                return None;
            }
        }
        Self::group_item(m, &card.group, item)
    }

    pub(crate) fn cs_block(&self, kind: super::cs_pbr::Kind) -> Option<&super::cs_pbr::CsBlock> {
        match kind {
            super::cs_pbr::Kind::Txst => self.cs_txst.as_deref(),
            super::cs_pbr::Kind::Mato => self.cs_mato.as_deref(),
        }
    }

    /// The tails this set's member names read (see [`Tails`]).
    pub fn tails(&self) -> Tails {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::TailWalks);
        if self.skin || self.shared {
            Tails::Skin
        } else if self.landscape_host() {
            Tails::Landscape
        } else if self.joined_detail() {
            Tails::Detail
        } else {
            Tails::Plain
        }
    }

    /// The engine's detail host rule for landscape (`api::detail_host`): the pick or the saved choice is Landscape or
    /// PBR Landscape, or the first member's path says landscape.
    fn landscape_host(&self) -> bool {
        let is = |s: Shader| matches!(s, Shader::Landscape | Shader::PbrLandscape);
        self.shader
            .as_ref()
            .and_then(|p| p.shader.builtin())
            .is_some_and(is)
            || self
                .shader_choice
                .as_ref()
                .and_then(SetShader::builtin)
                .is_some_and(is)
            || self.members.first().is_some_and(|k| {
                engine::suggest::landscape_path(&k.replace('\\', "/").to_lowercase())
            })
    }

    /// A member is `<another member's base>_detail` or `_detailnorm`: the engine joined it (`group_sets_with`).
    fn joined_detail(&self) -> bool {
        let stems: Vec<String> = self
            .members
            .iter()
            .filter_map(|k| Path::new(k).file_stem())
            .map(|s| s.to_string_lossy().to_lowercase())
            .collect();
        let bases: HashSet<String> = stems
            .iter()
            .map(|s| engine::group::split_suffix_with(s, &BTreeMap::new()).base)
            .collect();
        stems.iter().any(|s| {
            engine::group::DETAIL_SPELLINGS.iter().any(|sp| {
                s.strip_suffix(&format!("_{sp}"))
                    .is_some_and(|b| bases.contains(b))
            })
        })
    }

    /// The match the output prefix is made of when no `matchN` is typed.
    pub(super) fn path_match(&self) -> &str {
        let spelled = self.spelled_match.as_deref();
        spelled.or(self.derived_match.as_deref()).unwrap_or("")
    }

    /// `item` is the set's own file for `slot`, also while a borrow fills that.
    fn holds(&self, slot: SlotKind, item: &str) -> bool {
        matches!(self.slots.get(&slot), Some(SlotFill::Own { item: own }) if own == item)
            || (self.displaced.iter()).any(|(k, own)| *k == slot && own == item)
    }

    pub(crate) fn new(key: String, id: String, members: Vec<String>) -> SetView {
        SetView {
            key,
            id,
            members,
            group: None,
            extras: None,
            slots: BTreeMap::new(),
            displaced: vec![],
            pbr: false,
            json: false,
            own_prefix: false,
            match_from: None,
            skin: false,
            shared: false,
            filled: BTreeMap::new(),
            fill_off: BTreeMap::new(),
            record_supplied: BTreeMap::new(),
            empty: vec![],
            empty_line: String::new(),
            rfaos: false,
            created: false,
            missing: vec![],
            shared_helpers: vec![],
            owns: vec![],
            derived_match: None,
            spelled_match: None,
            prefix: None,
            prefix_error: None,
            settings: Settings::new(),
            shader: None,
            shader_choice: None,
            set_warnings: vec![],
            locks: BTreeSet::new(),
            txst: None,
            output_name: None,
            cs_txst: None,
            cs_mato: None,
            shows_cm_card: false,
            recipes: vec![],
            rfaos_inherited: false,
            short: String::new(),
            linked: BTreeMap::new(),
            slot_refs: BTreeMap::new(),
            features: None,
            outputs: vec![],
        }
    }

    /// Whose names this set's slots take (Note NZ5): its shader's, the saved choice on a card with no pick yet.
    pub fn slot_names(&self) -> SlotNames {
        let pick = self.shader.as_ref().and_then(|p| p.shader.builtin());
        SlotNames::of(
            pick.or_else(|| self.shader_choice.as_ref().and_then(SetShader::builtin)),
            self.pbr,
        )
    }

    /// The slot's name in this set: `SlotKind::label`, but the Rmaos slot of an RFAOS set says RFAOS (Note HE1) and a
    /// PBR set's slot 8 both its maps.
    pub fn slot_text(&self, k: SlotKind) -> &'static str {
        match k {
            SlotKind::Rmaos => rmaos_text(self.rfaos),
            SlotKind::Subsurface => self.slot_names().short(k),
            _ => k.label(),
        }
    }

    /// [`slot_name`] for this set: the cards' names for a set that writes a PGPatcher entry. Advanced Skin names its
    /// slots 3 and 8 in a set that writes none too (Notes NZ5, NZ6), where the Meshes tab's names are another shader's.
    /// Slot 6 holding an RFAOS pack is RFAOS in any set (Note HE1).
    pub fn slot_name(&self, n: u8) -> &'static str {
        if n == 6 && self.rfaos {
            return self.slot_text(SlotKind::Rmaos);
        }
        let names = self.slot_names();
        let cards = self.json || (names == SlotNames::Skin && matches!(n, 3 | 8));
        slot_name(cards.then_some(names), n)
    }

    /// [`slot_label`] for this set: the Rmaos slot reads `slot_text`.
    pub fn slot_label(&self, slot: SlotKind) -> &str {
        if let Some(label) = self.group_title(slot) {
            return label;
        }
        if slot == SlotKind::Rmaos {
            self.slot_text(slot)
        } else {
            slot_label(slot, self.slot_names())
        }
    }

    /// The title of the editor's row for `slot`, which shows `shown` (Note PA7): the name of its texture alone, and for
    /// an empty row the slot's name with the game's slot number. The Output files lines use it too, so a file has one
    /// name in both places (final wave Group 2).
    pub fn row_title(&self, slot: SlotKind, shown: &SlotShown<'_>) -> &str {
        if let Some(label) = self.group_title(slot) {
            return label;
        }
        match shown {
            SlotShown::Linked(l) => l.title,
            SlotShown::Replaced { item, .. }
            | SlotShown::Cleared { item }
            | SlotShown::Own { item }
            | SlotShown::Borrowed { item, .. } => self.file_title(slot, item),
            // Nothing says which of the slot's maps a record's path is.
            SlotShown::Record { .. } => self.file_title(slot, ""),
            SlotShown::Empty if slot == SlotKind::Rmaos => numbered(self.slot_text(slot)),
            SlotShown::Empty => numbered(self.slot_names().short(slot)),
        }
    }

    /// `row_title` of a row holding this set's file `key`: `card_title`, and `slot_text` for the Rmaos slot.
    fn file_title(&self, slot: SlotKind, key: &str) -> &'static str {
        if slot == SlotKind::Rmaos {
            return self.slot_text(slot);
        }
        let shader = self.shader.as_ref().and_then(|p| p.shader.builtin());
        card_title(slot, key, shader, self.slot_names())
    }

    /// `SlotLink::title`: the row `row` linked to `source`, the item that writes the path when that fills a slot, with
    /// the shader of its set. The source names slot 6 (RMAOS or RFAOS) and slot 1 (Diffuse or Complex grass), whatever
    /// this set's own is (Note PA7).
    pub(super) fn link_title(
        &self,
        row: SlotKind,
        source: Option<(&TextureItem, Option<Shader>)>,
    ) -> &'static str {
        match source {
            Some((i, _)) if row == SlotKind::Rmaos && slot_of(i) == Some(row) => {
                rmaos_text(is_rfaos(i))
            }
            Some((i, shader)) if row == SlotKind::Diffuse && slot_of(i) == Some(row) => {
                card_title(row, &i.key, shader, self.slot_names())
            }
            _ => self.file_title(row, source.map_or("", |(i, _)| &i.key)),
        }
    }

    /// Whether slot number `n` holds a texture borrowed from another set.
    pub(crate) fn borrows_slot(&self, n: u8) -> bool {
        self.slots
            .iter()
            .any(|(k, f)| k.slot_number() == Some(n) && matches!(f, SlotFill::Borrowed { .. }))
    }
}

/// Whether `v` is written as PGPatcher JSON: a PBR set under Community Shaders (the set card badge), with or without a
/// PBR albedo (Note HL5). An Advanced skin set is not (AG90).
pub fn is_json_set(v: &SetView, target: Target) -> bool {
    v.json && target == Target::Cs
}

/// The set's pick is `pbr_grass` (PBR grass design §4.3): its PGPatcher settings are the grass view.
pub fn is_pbr_grass(v: &SetView) -> bool {
    v.shader
        .as_ref()
        .is_some_and(|p| p.shader == Shader::PbrGrass)
}

pub const BADGE_PBR_LANDSCAPE: &str = "PBR Landscape → CS JSON";
pub const BADGE_PBR_LANDSCAPE_PGP: &str = "PBR Landscape → CS + PGPatcher JSON";
pub const BADGE_PBR_LANDSCAPE_PGP_ONLY: &str = "PBR Landscape → PGPatcher JSON (no CS records yet)";
pub const BADGE_PBR_LANDSCAPE_NONE: &str = "PBR Landscape (no JSON yet)";
/// A PBR pick on Community Shaders whose slots are all empty or kept DDS: the target is not the reason.
pub const BADGE_PBR_NOTHING_TO_WRITE: &str = "PBR set (no texture to write, so no JSON)";

/// The Sets column badge. A PBR Landscape set's says what it writes (Note BM, review I2): CS records when a block
/// has an EDID, the PGPatcher entry when the set is a PGPatcher JSON set its statics rule keeps.
pub fn badge_text(m: &AppModel, v: &SetView) -> &'static str {
    if v.is_group() {
        "Shader group"
    } else if v.shared {
        "shared skin maps (no JSON)"
    } else if v.skin {
        "Advanced skin"
    } else if is_pbr_landscape(v) {
        match (m.cs_records_written(v), m.pgp_written(v)) {
            (true, true) => BADGE_PBR_LANDSCAPE_PGP,
            (true, false) => BADGE_PBR_LANDSCAPE,
            (false, true) => BADGE_PBR_LANDSCAPE_PGP_ONLY,
            (false, false) => BADGE_PBR_LANDSCAPE_NONE,
        }
    } else if is_json_set(v, m.target) {
        "PBR → JSON"
    } else if super::also::is_pbr_set(v) {
        // Note HL5: the JSON is written on Community Shaders only, and only for a set with a filled slot.
        if m.target == Target::Cs {
            BADGE_PBR_NOTHING_TO_WRITE
        } else {
            "PBR set (no JSON on this target)"
        }
    } else {
        "vanilla set (no JSON)"
    }
}

/// Layout v2 A5: the short kind on the set card's pill (`badge_text` is its hover).
pub fn kind_text(m: &AppModel, v: &SetView) -> &'static str {
    if v.is_group() {
        "Shader group"
    } else if v.shared {
        "shared"
    } else if v.skin {
        "skin"
    } else if is_pbr_landscape(v) {
        "PBR Landscape"
    } else if is_json_set(v, m.target) {
        "PBR → JSON"
    } else if super::also::is_pbr_set(v) {
        "PBR, no JSON"
    } else {
        "vanilla"
    }
}

/// The set's pick is `pbr_landscape` (Note BM): it gets the PBR Landscape card and badge.
pub fn is_pbr_landscape(v: &SetView) -> bool {
    v.shader
        .as_ref()
        .is_some_and(|p| p.shader == Shader::PbrLandscape)
}

/// Whether the set editor draws the TruePBR panel and the JSON path errors: a JSON set, or any set but a skin set
/// that already has JSON settings (so existing edits are never hidden). `pbr_export::export_blocks` checks `v.pbr`.
pub fn shows_json_panel(v: &SetView, target: Target) -> bool {
    is_json_set(v, target) || (!v.skin && !v.settings.is_empty())
}

/// A diffuse sub-type whose members follow as PBR (DECISIONS P5, Note R): `pbr_albedo`, or the Advanced skin
/// `skin_albedo` (final review C1). It no longer puts a skin set in the PGPatcher JSON: `SetView::pbr` does (AG90).
/// Not the engine's `is_pbr_color`, which decides sRGB and leaves `skin_albedo` (UNORM) out.
pub fn is_pbr_diffuse(st: Subtype) -> bool {
    matches!(st, Subtype::PbrAlbedo | Subtype::SkinAlbedo)
}

/// The slot card a resolved sub-type fills; `None` for sub-types without a card (env mask, complex `_m`,
/// `msn_specular`, backlight, …). Complex grass is one file in the Diffuse card.
pub fn slot_kind(st: Subtype) -> Option<SlotKind> {
    Some(match st {
        Subtype::Custom(_) => return None,
        Subtype::PbrAlbedo
        | Subtype::Diffuse
        | Subtype::LandscapeDiffuse
        | Subtype::SkinAlbedo
        | Subtype::ComplexGrass => SlotKind::Diffuse,
        Subtype::PbrNormal
        | Subtype::Normal
        | Subtype::LandscapeNormal
        | Subtype::Msn
        | Subtype::HairNormalFlow => SlotKind::Normal,
        Subtype::PbrEmissive | Subtype::Glow => SlotKind::Emissive,
        Subtype::SkinSk => SlotKind::SkinSk,
        Subtype::Height => SlotKind::Height,
        Subtype::Rmaos | Subtype::SkinRfaos => SlotKind::Rmaos,
        Subtype::CoatNormal => SlotKind::Coat,
        Subtype::PbrFuzz => SlotKind::Fuzz,
        Subtype::PbrSubsurface => SlotKind::Subsurface,
        Subtype::ProjectedNoise => SlotKind::ProjectedNoise,
        Subtype::DetailNormal => SlotKind::DetailNormal,
        Subtype::SkinWet => SlotKind::SkinWet,
        Subtype::SkinDetail => SlotKind::SkinDetail,
        Subtype::SubsurfaceTint
        | Subtype::BacklightTint
        | Subtype::UiSky
        | Subtype::Envmask
        | Subtype::ComplexMaterial
        | Subtype::Flow
        | Subtype::MsnSpecular
        | Subtype::GenericTwoChannel
        | Subtype::GenericData
        | Subtype::HdrSky
        | Subtype::Cubemap
        | Subtype::Gray => return None,
    })
}

/// Whether `item` is an RFAOS pack, planned or ready-made.
fn is_rfaos(item: &TextureItem) -> bool {
    item.job.as_ref().is_some_and(|j| {
        j.pack.as_ref().is_some_and(|p| p.kind == RecipeKind::Rfaos)
            || j.profile.subtype == Subtype::SkinRfaos
    })
}

/// The slot a texture fills, by its resolved sub-type. Raw packing sources and items without a job have none.
pub fn slot_of(item: &TextureItem) -> Option<SlotKind> {
    if matches!(item.status, ItemStatus::PackedInto(_)) || item.kind == ItemKind::Helper {
        return None;
    }
    if let Some(n) = item.extra {
        return (item.job.is_some() || item.unreadable || item.kind == ItemKind::Dds)
            .then_some(SlotKind::Extra(n));
    }
    job_slot(item.job.as_ref()?)
}

pub(super) fn job_slot(job: &engine::policy::ResolvedJob) -> Option<SlotKind> {
    job.offer
        .extra
        .map(SlotKind::Extra)
        .or_else(|| slot_kind(job.profile.subtype))
}

/// Review E10: the slot card a shader map role (`MapRole::label`, a SHADER-MISSING-MAP's `data.map`) goes in, for Go
/// to set's outline; `None` for a role with no card (`_i`, `complex_grass`) or a label nothing knows.
pub fn slot_for_shader_map(label: &str) -> Option<SlotKind> {
    // Not in `map_slot`: that table answers which slot a missing map a record or a borrow could fill, and nothing
    // fills the diffuse slot there.
    if matches!(label, "albedo" | "diffuse" | "skin_albedo") {
        return Some(SlotKind::Diffuse);
    }
    // `map_slot`'s numbers name these kinds; 7 is `_i`, which has no card (Coat and Fuzz share the number).
    match map_slot(label)? {
        2 => Some(SlotKind::Normal),
        3 => Some(SlotKind::Emissive),
        4 => Some(SlotKind::Height),
        6 => Some(SlotKind::Rmaos),
        _ => None,
    }
}

/// The slot cards shader `s` can use (F1 spec §5, DECISIONS V8): each role's sub-types mapped through `slot_kind`.
/// Roles matched by suffix only (`_e`, `_i`, `_sk` on Skin/Eye) map to none.
pub fn usable_slots(s: Shader) -> BTreeSet<SlotKind> {
    let spec = s.spec();
    spec.required
        .iter()
        .chain(spec.optional)
        .flat_map(|r| r.subtypes.iter().copied())
        .filter_map(slot_kind)
        .collect()
}

/// Note PW: the types shader `s` reads from the file in `slot`, by its own table, the one it is made for first (`PBR
/// Landscape` lists `pbr_albedo` before the plain diffuse it also takes). A role that asks for a suffix names no type.
fn types_read(s: Shader, target: Target, slot: SlotKind) -> impl Iterator<Item = Subtype> {
    let spec = s.spec_for(target);
    let roles = spec.required.iter().chain(spec.optional);
    roles
        .filter(|r| r.suffixes.is_empty())
        .flat_map(|r| r.subtypes.iter().copied())
        .filter(move |st| slot_kind(*st) == Some(slot))
}

/// Note PW: the one type the set's shader reads in the slot of its member `item`, when `item` holds another. `None` where
/// the shader reads the file, reads nothing in that slot or takes one of several types, and for a file whose type is
/// not its entry's to set (a packed output, a kept DDS, a normal with a packed flow).
pub(crate) fn expected_type(m: &AppModel, v: &SetView, item: &str) -> Option<Subtype> {
    let shader = v.shader.as_ref()?.shader.builtin()?;
    let i = m.item(item).filter(|i| !i.kept_dds())?;
    let job = i.job.as_ref().filter(|j| j.pack.is_none())?;
    if super::helpers::packed_flow(job).is_some() {
        return None;
    }
    let slot = slot_of(i)?;
    // An `_i` is typed `diffuse` too, but is no albedo.
    if slot == SlotKind::Diffuse && read_suffix(m, item).as_deref() == Some("i") {
        return None;
    }
    let mut types = types_read(shader, m.target, slot);
    let one = types.next()?;
    (types.next().is_none() && one != job.profile.subtype).then_some(one)
}

/// The suffix of the name texture `key` is read as.
pub(crate) fn read_suffix(m: &AppModel, key: &str) -> Option<String> {
    let name = m.read_as_of(key);
    let stem = Path::new(name.as_deref().unwrap_or(key)).file_stem()?;
    engine::group::split_suffix_with(&stem.to_string_lossy(), &m.suffix_aliases).suffix
}

/// Why a shader pick is refused when the diffuse's old type has nowhere to go.
const NO_RECORD: &str = "Tessalith can't store this texture's old type, because project in sdc-project.toml is not a table. Remove that line, reload, then pick the shader again.";

/// What a shader pick does to the set's own diffuse (Note PW, `AppModel::diffuse_follow`).
struct DiffuseFollow {
    item: String,
    /// The type to write, where `[files]` holds another.
    to: Option<Subtype>,
    /// Auto, and nothing was written before the first pick: the type goes again.
    clear: bool,
    /// What `auto_skin` holds for it afterwards.
    record: Option<DiffuseRecord>,
    /// A PBR pick beside a fuzz map lists it in `auto_pbr` too: the leave step's mark once the map is gone (Fuzz-9).
    fuzz_step: bool,
    /// Why the whole pick is refused.
    off: Option<String>,
}

/// One slot card of the set editor (F1 spec §5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotCell {
    pub kind: SlotKind,
    pub fill: SlotFill,
    /// False for a filled slot the set's shader does not use: it stays, outlined, and says why.
    pub usable: bool,
    /// Note AO: another filled kind in the same PGPatcher slot (`_f` beside `_cnr`, `_sk` beside `_g`): a conflict.
    pub clash: Option<SlotKind>,
}

/// The set's slot cards in PGPatcher slot order 1–8, one per slot (Note AO: slots 3 and 7 hold two kinds each; the
/// card holds the filled one, else the first in `SlotKind` order, and a second filled one is its `clash`). These
/// are every slot the picked shader can use, filled or empty, plus every filled slot it cannot use. With no pick yet,
/// only the filled slots show (F1 spec §5).
pub fn slot_row(pick: Option<&ShaderPick>, slots: &BTreeMap<SlotKind, SlotFill>) -> Vec<SlotCell> {
    let usable = pick.and_then(|p| p.shader.builtin()).map(usable_slots);
    let filled = |k: &SlotKind| slots.get(k).is_some_and(SlotFill::is_filled);
    let mut kinds: Vec<SlotKind> = SlotKind::ALL
        .into_iter()
        .filter(|k| filled(k) || usable.as_ref().is_some_and(|u| u.contains(k)))
        .collect();
    // The XPMF maps (no PGPatcher slot) come last.
    kinds.sort_by_key(|k| (k.slot_number().unwrap_or(u8::MAX), *k));
    let mut cells: Vec<SlotCell> = vec![];
    for kind in kinds {
        let cell = SlotCell {
            kind,
            fill: slots.get(&kind).cloned().unwrap_or(SlotFill::Empty),
            usable: usable.as_ref().is_none_or(|u| u.contains(&kind)),
            clash: None,
        };
        match cells.last_mut() {
            Some(c) if c.kind.shares_card(kind) => {
                if filled(&c.kind) && filled(&kind) {
                    c.clash = Some(kind);
                } else if filled(&kind) {
                    *c = cell;
                }
            }
            _ => cells.push(cell),
        }
    }
    cells
}

/// Note HG4: a shared set shows only the maps other skin sets use; its diffuse and `_rfaos` cards are not drawn.
pub fn shared_cells(v: &SetView, cells: Vec<SlotCell>) -> Vec<SlotCell> {
    if !v.shared {
        return cells;
    }
    cells
        .into_iter()
        .filter(|c| c.kind.shared_skin_map())
        .collect()
}

/// A chip's letter (A3): the slot's suffix in capitals, "D" for the diffuse.
pub fn chip_letter(v: &SetView, k: SlotKind) -> String {
    if let Some(s) = v.group_suffix(k) {
        return if s.is_empty() {
            "Bare".into()
        } else {
            s.to_owned()
        };
    }
    match k.suffix() {
        "" => "D".to_string(),
        _ if k == SlotKind::Rmaos => v.slot_text(k).to_string(),
        s => s.to_uppercase(),
    }
}

/// Note JW1: resolve the empty slots once, after links and record fills, for each rebuilt card.
fn finish_empty(views: &mut [SetView]) {
    for v in views {
        for cell in view_row(v) {
            if matches!(slot_shown(v, cell.kind), SlotShown::Empty) {
                v.empty_line
                    .push_str(if v.empty.is_empty() { "Empty: " } else { ", " });
                v.empty_line.push_str(&chip_letter(v, cell.kind));
                v.empty.push(cell.kind);
            }
        }
    }
}

/// `v`'s slot cards as the exported JSON reads them (review E1): `shared_cells(slot_row(…))`, where a card that holds
/// a link takes the link's kind. `slot_row` keeps the first kind of a shared card when neither is filled, so a link
/// to the other kind (a `_f` on slot 7) would read empty.
pub fn view_row(v: &SetView) -> Vec<SlotCell> {
    if v.is_group() {
        let Some(card) = &v.group else {
            return vec![];
        };
        return (0..card.group.slots.len())
            .map(|i| {
                let kind = SlotKind::Group(card.group.order, i);
                SlotCell {
                    kind,
                    fill: v.slots.get(&kind).cloned().unwrap_or(SlotFill::Empty),
                    usable: true,
                    clash: None,
                }
            })
            .collect();
    }
    let mut cells = shared_cells(v, slot_row(v.shader.as_ref(), &v.slots));
    if let Some(extras) = &v.extras {
        for &i in extras.keys() {
            let kind = SlotKind::Extra(i);
            if let Some(fill) = v.slots.get(&kind) {
                cells.push(SlotCell {
                    kind,
                    fill: fill.clone(),
                    usable: true,
                    clash: None,
                });
            }
        }
    }
    // Ruling 3b-F8: a conflict is what Export's clash reads, both fills kept by the JSON (a clear or a link leaves one
    // path on the slot, so none). Ruling 3b-F14: the read allocates nothing (`json_files` is an iterator over the view)
    // and runs only for a card whose raw slots clash, so a frame without a clash does no new work.
    for c in &mut cells {
        c.clash = c
            .clash
            .filter(|k| json_keeps_fill(v, c.kind) && json_keeps_fill(v, *k));
    }
    if v.linked.is_empty() {
        return cells;
    }
    // The shader's usable kinds are built once, and only when a link replaces a cell.
    let mut usable: Option<Option<BTreeSet<SlotKind>>> = None;
    for c in &mut cells {
        let Some(k) = c
            .kind
            .game_slot()
            .and_then(|n| v.linked.get(&n))
            .and_then(|l| l.row)
            .filter(|k| c.kind.shares_card(*k))
        else {
            continue;
        };
        *c = SlotCell {
            kind: k,
            fill: v.slots.get(&k).cloned().unwrap_or(SlotFill::Empty),
            usable: usable
                .get_or_insert_with(|| {
                    v.shader
                        .as_ref()
                        .and_then(|p| p.shader.builtin())
                        .map(usable_slots)
                })
                .as_ref()
                .is_none_or(|u| u.contains(&k)),
            clash: None,
        };
    }
    cells
}

/// The slot rows the set editor draws for `v`, in order: its [`view_row`] cards, less the skin `_wet` and
/// `_detail_n` cards outside an Advanced skin set. Review E4's status line sends a missing map to its row's
/// **Assign…** only when the row is here.
pub fn editor_cells(v: &SetView) -> Vec<SlotCell> {
    view_row(v)
        .into_iter()
        .filter(|c| {
            v.skin || v.shared || !matches!(c.kind, SlotKind::SkinWet | SlotKind::SkinDetail)
        })
        .collect()
}

/// A stored `slotN` string no card shows (Note NS14): a link or clear on game slot `n` that no card of that slot
/// displays. `path` is empty for a clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkOnly<'a> {
    pub n: u8,
    pub path: &'a str,
}

/// The stored `slotN` strings of `v` that none of `cells` (its `editor_cells`) displays, in slot order, on any set that
/// stores one. A card displays the command when its own shown state is the link or the clear (`slot_shown`), so a
/// link under statics Never, which `slot_shown` reads as the own file, and a clear over an empty card, get a row.
/// Reads the settings, not `v.linked`: a set whose statics drop its entry has no `linked`. Allocates nothing.
pub fn link_only_rows<'a>(
    v: &'a SetView,
    cells: &'a [SlotCell],
) -> impl Iterator<Item = LinkOnly<'a>> {
    (1..=LAST_GAME_SLOT)
        .filter_map(|n| slot_string(&v.settings, n).map(|path| LinkOnly { n, path }))
        .filter(move |l| {
            !cells.iter().any(|c| {
                c.kind.game_slot() == Some(l.n)
                    && matches!(
                        slot_shown(v, c.kind),
                        SlotShown::Linked(_) | SlotShown::Cleared { .. }
                    )
            })
        })
}
/// A shared skin set: marked Advanced skin, with members, and every one of them a map a shared set may hold. That
/// is the engine's rule (`group::mark_shared_skin`: `_n`, `_sk`, `_wet`, `_detail_n`), so a set the engine
/// unmarked after a hand edit (a `_p`, a diffuse, an `_rfaos`) is not shared here either. A lone `_rfaos` is not shared.
fn is_shared(v: &SetView, m: &AppModel) -> bool {
    v.shader
        .as_ref()
        .is_some_and(|p| p.shader == Shader::AdvancedSkin)
        && !v.members.is_empty()
        && v.slots
            .iter()
            .all(|(k, f)| matches!(k,SlotKind::Extra(_)) || k.shared_skin_map() || !f.is_filled())
        // Every member is one of those maps. One in a slot is decided by the slot; one in no slot (a kept DDS has no
        // job, so no slot) by its name, as the engine reads it (`member_split`, so a joined `x_wet` counts).
        && v.members.iter().filter(|k|m.item(k).is_none_or(|it|it.shader_map())).all(|key| {
            let slot = v
                .slots
                .iter()
                .find(|(_, f)| f.item() == Some(key.as_str()))
                .map(|(k, _)| k);
            match slot {
                Some(k) => k.shared_skin_map(),
                None => kept_member_is_shared_map(key,&m.suffix_aliases),
            }
        })
}

/// A member with no slot reads as `_n`, `_sk`, `_wet` or `_detail_n` by its file name (the engine's member rule).
fn kept_member_is_shared_map(key: &str, aliases: &BTreeMap<String, String>) -> bool {
    use engine::group::{member_split, TextureSet, SKIN_DETAIL, SKIN_WET};
    let set = TextureSet {
        key: String::new(),
        members: vec![],
        suffixes: [SKIN_WET, SKIN_DETAIL].map(String::from).into(),
        shared_skin: false,
        shares: vec![],
    };
    let stem = Path::new(key)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let suffix = member_split(&stem, &set, aliases).suffix;
    matches!(suffix.as_deref(), Some("n" | "sk" | SKIN_WET | SKIN_DETAIL))
}

/// Note AO: why a card's slot is in conflict (both kinds of slot 3 or 7 filled), if it is.
pub fn slot_clash_text(cell: &SlotCell) -> Option<String> {
    slot_conflict(&[cell.kind], cell.clash?)
}

/// Why `incoming` cannot join a set holding `existing`, if it cannot (spec §4.1: `_cnr` and `_f` share slot 7;
/// the emissive `_g` and the Advanced skin `_sk` share slot 3).
pub fn slot_conflict(existing: &[SlotKind], incoming: SlotKind) -> Option<String> {
    let clash = |other: SlotKind| existing.contains(&other);
    match incoming {
        SlotKind::Coat if clash(SlotKind::Fuzz) => Some(SLOT7_CLASH.into()),
        SlotKind::Fuzz if clash(SlotKind::Coat) => Some(SLOT7_CLASH.into()),
        SlotKind::Emissive if clash(SlotKind::SkinSk) => Some(SLOT3_CLASH.into()),
        SlotKind::SkinSk if clash(SlotKind::Emissive) => Some(SLOT3_CLASH.into()),
        _ => None,
    }
}

const SLOT7_CLASH: &str =
    "a set cannot hold both a coat normal (_cnr) and a fuzz map (_f): both use slot 7";
const SLOT3_CLASH: &str =
    "a set cannot hold both an emissive map (_g) and a skin _sk map: both use slot 3";

pub(super) fn entry_of<'a>(entries: &'a [SetEntry], id: &str) -> Option<&'a SetEntry> {
    entries.iter().find(|e| same_id(&e.id, id))
}

fn dir_of(key: &str) -> &str {
    key.rsplit_once('/').map_or("", |(d, _)| d)
}

/// The automatic set id file `item_key` takes from its name: its folder and base name (`a/rock01_n.png` → `a/rock01`).
fn auto_id(item_key: &str) -> String {
    let stem = Path::new(item_key)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    let (dir, base) = (dir_of(item_key), base_of(&stem));
    if dir.is_empty() {
        base
    } else {
        format!("{dir}/{base}")
    }
}

/// Fuzz-9: the PBR type an explicit PBR-family pick gives an untouched member holding `st`; anything else stays (`None`).
/// The set's own diffuse is `diffuse_follow`'s, a tangent-space normal `normal_plan`'s.
// shortcut: no `_s` arm, so an untouched `subsurface_tint` in a fuzz-map set stays under the PBR pick (JQ58); upgrade:
// add the arm with `engine::suggest`'s rule for `_s` (follow-up F13).
fn pbr_member_type(st: Subtype) -> Option<Subtype> {
    match st {
        Subtype::Glow => Some(Subtype::PbrEmissive),
        _ => None,
    }
}

/// Final review B-I2: the inverse of `pbr_member_type`, for an explicit pick outside the PBR family.
fn vanilla_member_type(st: Subtype) -> Option<Subtype> {
    match st {
        Subtype::PbrEmissive => Some(Subtype::Glow),
        _ => None,
    }
}

/// Fuzz-9: `key` is a fuzz map by its file name (`_fuzz`, `_sheen`). Asked through `AppModel::fuzz_file`.
fn is_fuzz_member(key: &str) -> bool {
    engine::group::is_fuzz_stem(
        &Path::new(key)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy(),
    )
}

/// Note JH1: the path texture `item` is read as: its `[inputs]` alias when the plan applied it (the job's game path
/// ends with it, or it ends with the game path below a mod's folder, as `input_name_plan` checks), else its key. A refused alias (IN-ALIAS-INVALID) leaves the key.
fn read_name(m: &AppModel, item: &TextureItem) -> String {
    m.applied_name(&item.key)
        .filter(|a| planned_as(item, a))
        .unwrap_or_else(|| item.key.clone())
}

/// Whether the plan on screen reads `item` under the project-relative name `name`.
fn planned_as(item: &TextureItem, name: &str) -> bool {
    let (game, name) = (
        super::rename::lower(super::input_name::no_ext(
            item.job.as_ref().map_or("", |j| j.game_path.as_str()),
        )),
        super::rename::lower(super::input_name::no_ext(name)),
    );
    game == name
        || game.ends_with(&format!("/{name}"))
        || super::input_name::mod_folder(&name, &game).is_some()
}

/// The stem the diffuse's output has when it mirrors its source (DECISIONS N2): the stem of the name it is read as
/// (`read_name`), without a colour term (`rock01_albedo` → `rock01`, as Discover names the output). Taken from the
/// source, never from the plan's output, which an output path has already moved under the prefix.
fn mirrored_stem(read: &str) -> String {
    let stem = Path::new(read)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    match split_vocab(&stem) {
        Some((base, v)) if v.role == VocabRole::Colour => base,
        _ => stem,
    }
}

/// Every set, in display order (audit 7, DECISIONS Note Y7): built once per change of its inputs.
pub fn views(m: &AppModel) -> Arc<Vec<SetView>> {
    super::cached(
        m,
        |c| c.views.clone(),
        |c, v| c.views = Some(v),
        || Arc::new(build_views(m)),
    )
}

/// Document-only cards have no plan warnings. Seed their resolved view to exercise coded Problems rows.
#[cfg(feature = "test-hooks")]
pub fn inject_view_warnings(m: &mut AppModel, id: &str, warnings: Vec<Warning>) {
    m.invalidate_views();
    views(m);
    let mut cache = m.view_cache().borrow_mut();
    let views = Arc::make_mut(cache.views.as_mut().unwrap());
    views.iter_mut().find(|v| v.id == id).unwrap().set_warnings = warnings;
}

#[cfg(test)]
thread_local! {
    /// Test probe: how many deep clones `set_views` made on this thread.
    pub static SET_VIEWS_CLONES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub fn set_views(m: &AppModel) -> Vec<SetView> {
    #[cfg(test)]
    SET_VIEWS_CLONES.with(|c| c.set(c.get() + 1));
    // shortcut: a clone per call for the ~20 callers that take ownership; switch them to `views` if it shows in a profile.
    (*views(m)).clone()
}

#[cfg(feature = "test-hooks")]
thread_local! {
    /// Full model checks for drop choices on this test thread.
    pub static DROP_PRECHECKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };

    /// Test probe: how many times the plan's output paths were built on this thread (ruling 3b-F14).
    static ENGINE_INPUT_BUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Tests: how many times the export inputs were built on this thread.
#[cfg(feature = "test-hooks")]
pub fn engine_input_builds() -> u64 {
    ENGINE_INPUT_BUILDS.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
thread_local! {
    /// Test probe (ruling 3b-F21): the reads of the export configuration (`also_config`, a clone) and of the export
    /// folder (`export_root`) on this thread, the two values the output folder is made of.
    static ROOT_READS: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

#[cfg(feature = "test-hooks")]
thread_local! {
    /// Tests: the sets `lent_file` read on this thread to find what a borrow line leads to.
    pub static LENT_HOPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(feature = "test-hooks")]
thread_local! {
    /// Tests: game paths worked out from a job's output on this thread (`projected_slot`).
    pub static SLOT_PATHS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Count one read of the export configuration (`config`) or of the export folder.
#[cfg(feature = "test-hooks")]
pub(crate) fn count_root_read(config: bool) {
    ROOT_READS.with(|c| {
        let (cfg, folder) = c.get();
        c.set(if config {
            (cfg + 1, folder)
        } else {
            (cfg, folder + 1)
        });
    });
}

#[cfg(feature = "test-hooks")]
thread_local! {
    /// Test probe (ruling 3b-F24): how many times the From another set settled check (`settled_wait`) ran.
    static SETTLED_CHECKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Count one run of the settled check.
#[cfg(feature = "test-hooks")]
pub(crate) fn count_settled_check() {
    SETTLED_CHECKS.with(|c| c.set(c.get() + 1));
}

/// Tests: how many times the settled check behind the From another set rows and click ran on this thread.
#[cfg(feature = "test-hooks")]
pub fn settled_check_builds() -> u64 {
    SETTLED_CHECKS.with(std::cell::Cell::get)
}

/// Tests: (export configuration reads, export folder reads) on this thread so far.
#[cfg(feature = "test-hooks")]
pub fn root_reads() -> (u64, u64) {
    ROOT_READS.with(std::cell::Cell::get)
}

/// The two folders a job's output is read under, the output folder first, then the export folder. Ruling 3b-F21: one
/// read of the export configuration and one of the export folder make both; called once per index build or menu
/// call, never per member.
pub(crate) fn output_roots(m: &AppModel) -> [PathBuf; 2] {
    let export = m.export_root();
    [m.output_root_in(&export), export]
}

/// Tests: how many whole `build_views` builds ran (a splice is not one).
#[cfg(feature = "test-hooks")]
pub fn view_builds(m: &AppModel) -> u64 {
    m.view_builds.get()
}

#[cfg(feature = "test-hooks")]
thread_local! {
    /// Whole member searches for an item's slot lock on this thread.
    pub static LOCK_SEARCHES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `view_reads`' value: slot, sub-type, waiting, game path, job key, the settled job's output, unreadable, written.
pub(crate) type ViewReads<'a> = (
    Option<SlotKind>,
    Option<Subtype>,
    bool,
    Option<&'a str>,
    &'a str,
    Option<&'a std::ffi::OsStr>,
    bool,
    bool,
);

/// What the views read of an item besides its key and set: an item whose value of this is unchanged leaves its set's
/// view as it was (final fix I2). Every item field `build_views` reads (round 2 B): `base_view` `slot_of` (status
/// `PackedInto`, kind `Helper`, `job.profile.subtype`); `entry_view` the keys (`add`/`remove` matching);
/// `finish_view` the diffuse's `job.profile.subtype`, its key and the name it is read as (`read_name`: its alias,
/// checked against `job.game_path`, so an alias that keeps the set id still rebuilds the view, Note JH1). The keys are
/// compared apart (`full_plan_changes`), the rest of a view comes from its `SetItem` (compared whole) and the sets
/// document (in the views key), and `waiting` decides whether a lone member's set has a card (`card_hidden`).
/// `link_slots` reads the output path to find the set a `slotN` link names: `job_key`, and the settled job's output
/// (`projected_slot`, ruling 3b-F45), whose spelling can change while the folded job key stays (a mapping
/// removed between two spellings of one folder), so a moved output rebuilds the views and no link is carried.
/// `unreadable` decides which missing-map warnings the view keeps (`drop_unreadable_maps`).
/// `output_suffix` and `recipe_suffix` feed `engine_inputs` and the export blocks, not the views.
/// `link_slots` takes a file that is not written (`writes_own_output`) for no texture a slot can name.
pub(crate) fn view_reads(i: &TextureItem) -> ViewReads<'_> {
    (
        slot_of(i),
        i.job.as_ref().map(|j| j.profile.subtype),
        i.waiting,
        i.job.as_ref().map(|j| j.game_path.as_str()),
        i.job_key.as_str(),
        i.job.as_ref().map(|j| j.output.as_os_str()),
        i.unreadable,
        writes_own_output(i),
    )
}

/// Order: the saved `order` first (ids compared folded, the first listing of an id wins), then the rest by id. The
/// order is folded into a map once, so each view costs one lookup, not a scan of `order` per comparison.
fn sort_by_saved_order(views: &mut [SetView], order: &[String]) {
    let mut at: HashMap<String, usize> = HashMap::with_capacity(order.len());
    for (i, o) in order.iter().enumerate() {
        at.entry(fold_id(o)).or_insert(i);
    }
    views.sort_by_cached_key(|v| {
        (
            at.get(&fold_id(&v.id)).copied().unwrap_or(usize::MAX),
            v.id.clone(),
        )
    });
}

/// Every set, in display order, with its slots, ownership and prefix.
fn build_views(m: &AppModel) -> Vec<SetView> {
    #[cfg(feature = "test-hooks")]
    m.view_builds.set(m.view_builds.get() + 1);
    let root = m.sets_root();
    let entries = m.active_entries();
    // The first entry of each folded id, as `entry_of` finds it (a duplicate id never wins).
    let first_of = share_entries(&entries);
    // A set whose rename waits for its plan has its entry under the new id.
    let first_entry = |id: &str| first_of.get(&fold_id(m.doc_id(id))).map(|&i| &entries[i]);
    let order = m.sets_doc.as_ref().map(|d| d.order()).unwrap_or_default();

    let (shown, hidden): (Vec<&SetItem>, Vec<&SetItem>) = m
        .sets
        .iter()
        .partition(|s| !card_hidden(m, &entries, &root, s));
    let hidden: HashSet<String> = hidden
        .iter()
        .map(|s| fold_id(&set_id(&root, &s.key)))
        .collect();
    let mut views: Vec<SetView> = shown.iter().map(|s| base_view(m, &root, s)).collect();
    let mut seen: HashSet<String> = views.iter().map(|v| fold_id(m.doc_id(&v.id))).collect();
    // Created sets that have no members yet, and entries whose files have all gone (spec §7.1: shown as missing,
    // never silently dropped). Note GY5: an entry that says nothing about a hidden set is neither.
    for e in entries.iter() {
        let id = fold_id(&e.id);
        if !seen.contains(&id) && !hidden.contains(&id) {
            views.push(SetView::new(String::new(), e.id.clone(), vec![]));
            seen.insert(id);
        }
    }
    sort_by_saved_order(&mut views, &order);
    // Note HF4: a group's members come straight after its first member, so `index`, Move up, Move down and Move to
    // see what is on screen.
    if let Some(d) = m.sets_doc.as_ref() {
        super::set_groups::pull_groups(&mut views, &d.groups());
    }
    let own_slots: Vec<(String, BTreeMap<SlotKind, SlotFill>)> = views
        .iter()
        .map(|v| (v.id.clone(), v.slots.clone()))
        .collect();
    let mut own_of: HashMap<String, usize> = HashMap::with_capacity(own_slots.len());
    for (i, (id, _)) in own_slots.iter().enumerate() {
        own_of.entry(fold_id(m.doc_id(id))).or_insert(i);
    }
    let own =
        |from: &str, n: u8| (own_of.get(&fold_id(from))).map(|&i| own_in_slot(&own_slots[i].1, n));
    // A borrow names a set as the documents do.
    let lender_borrow = |id: &str, n: u8| {
        let e = &entries[*first_of.get(&fold_id(id))?];
        e.borrow.get(&n).cloned()
    };
    let by_key = ItemsByKey::new(&m.items);
    let mut lent = Lent::new();
    for v in &mut views {
        if let Some(e) = first_entry(&v.id) {
            entry_view(m, &by_key, v, e, &own, &lender_borrow, &mut lent);
        }
    }
    // A record still names the view id while a rename waits for its plan.
    if entries.iter().any(|e| e.txst.is_some()) {
        fill_from_records(m, &mut views, &own_slots, |id| {
            first_of.get(&fold_id(id)).map(|&i| &entries[i])
        });
    }
    for v in &mut views {
        finish_view(m, v, None);
    }
    let ids: Vec<&str> = views.iter().map(|v| v.id.as_str()).collect();
    let shorts = short_names(&ids);
    for (v, s) in views.iter_mut().zip(shorts) {
        v.short = s;
    }
    // Review E1: after `finish_view` (`exports_json` reads `json`) and the short names (a link names its source's).
    link_slots(m, &mut views);
    finish_empty(&mut views);
    let owners = owners(&views);
    let shared = shared_items(&owners);
    for v in &mut views {
        v.owns = owns_of(v, &shared);
    }
    views
}

/// A short display name per set id, in the order of `ids`: the last `k` parts, `k` the smallest value from
/// `min(2, parts)` up for which no other id has the same last `k` parts (compared folded, as `same_id` does, Note
/// BF). Parts are split as `fold_id` splits them (at `/` or `\`, the ends trimmed; final wave Group 8, ledger 19),
/// and a short keeps the id's own separators. Ids equal after folding keep the whole id.
pub fn short_names(ids: &[&str]) -> Vec<String> {
    const SEP: [char; 2] = ['/', '\\'];
    let parts: Vec<Vec<&str>> = ids
        .iter()
        .map(|id| id.trim_matches(SEP).split(SEP).collect())
        .collect();
    let folded: Vec<Vec<String>> = parts
        .iter()
        .map(|p| p.iter().map(|s| fold_id(s)).collect())
        .collect();
    let mut k: Vec<usize> = parts.iter().map(|p| p.len().min(2)).collect();
    let mut done = vec![false; ids.len()];
    let deepest = parts.iter().map(Vec::len).max().unwrap_or(0);
    for round in 1..=deepest {
        if !k.iter().zip(&done).any(|(&ki, &d)| !d && ki == round) {
            continue;
        }
        let mut count: HashMap<&[String], usize> = HashMap::new();
        for f in &folded {
            *count
                .entry(&f[f.len().saturating_sub(round)..])
                .or_default() += 1;
        }
        for i in 0..ids.len() {
            if done[i] || k[i] != round {
                continue;
            }
            let f = &folded[i];
            if count[&f[f.len().saturating_sub(round)..]] == 1 || round >= f.len() {
                done[i] = true;
            } else {
                k[i] += 1;
            }
        }
    }
    ids.iter()
        .zip(&parts)
        .zip(&k)
        .map(|((id, p), &k)| {
            if k >= p.len() {
                return id.to_string();
            }
            // k < p.len(), so the trimmed id has at least k separators.
            let t = id.trim_matches(SEP);
            t.rmatch_indices(SEP)
                .nth(k - 1)
                .map_or(t, |(i, _)| &t[i + 1..])
                .to_string()
        })
        .collect()
}

/// Note HF1: the set has a member and every one that is not a packed output is in no set (a packed output follows
/// its raw maps). Such a set has no card, whatever its entry holds.
fn all_no_set(m: &AppModel, s: &SetItem) -> bool {
    let mut any = false;
    for k in &s.members {
        if m.item(k).is_some_and(|i| i.kind == ItemKind::Packed) {
            continue;
        }
        if !m.is_no_set(k) {
            return false;
        }
        any = true;
    }
    any
}

/// Note GY5: a set whose only member waits for a type has no card, unless the user created it or set something on it
/// (its sets-doc entry holds more than its id: a shader back to Auto or the last lock removed leaves only the id).
/// Note HF1: nor has a set whose files are all in no set.
fn card_hidden(m: &AppModel, entries: &[SetEntry], root: &Path, s: &SetItem) -> bool {
    all_no_set(m, s)
        || matches!(s.members.as_slice(), [k] if m.item(k).is_some_and(|i| i.waiting))
            && entry_of(entries, &set_id(root, &s.key)).is_none_or(|e| {
                *e == SetEntry {
                    id: e.id.clone(),
                    ..Default::default()
                }
            })
}

/// Note GY5: whether the plan's set `key` has a card, without building the views (a plan's selection pruning).
pub(crate) fn has_card(m: &AppModel, key: &str) -> bool {
    #[cfg(feature = "test-hooks")]
    super::count_identity_work();
    let entries = m.sets_doc.as_ref().map(|d| d.entries()).unwrap_or_default();
    m.sets
        .iter()
        .find(|s| {
            #[cfg(feature = "test-hooks")]
            super::hot(super::Hot::SetKeyScans);
            s.key == key
        })
        .is_some_and(|s| !card_hidden(m, &entries, &m.sets_root(), s))
}

/// `has_card` for many keys: the plan's sets, the document entries and the root are read once, not once per key.
pub(crate) fn has_card_fn(m: &AppModel) -> impl Fn(&str) -> bool + '_ {
    let entries = m.sets_doc.as_ref().map(|d| d.entries()).unwrap_or_default();
    let root = m.sets_root();
    let mut by_key: HashMap<&str, &SetItem> = HashMap::with_capacity(m.sets.len());
    for s in &m.sets {
        by_key.entry(s.key.as_str()).or_insert(s);
    }
    move |key| {
        by_key
            .get(key)
            .is_some_and(|s| !card_hidden(m, &entries, &root, s))
    }
}
/// Note GY5: how many of the plan's sets have a card (the status line's count; run per plan and per undo, not per
/// frame).
pub(crate) fn carded_sets(m: &AppModel) -> usize {
    let entries = m.sets_doc.as_ref().map(|d| d.entries()).unwrap_or_default();
    let root = m.sets_root();
    m.sets
        .iter()
        .filter(|s| !card_hidden(m, &entries, &root, s))
        .count()
}

/// Whether set-line key `key` (project-relative, possibly without an extension) names something on disk under `root`.
/// A key whose folder cannot be read (renamed, unplugged, permission) counts as present: a line is cleared only when
/// its folder is there and the file is not (Note HE3).
fn key_on_disk(root: &Path, key: &str) -> bool {
    if root.join(key).exists() {
        return true;
    }
    let (dir, prefix) = match key.rsplit_once('/') {
        Some((d, _)) => (root.join(d), format!("{d}/")),
        None => (root.to_path_buf(), String::new()),
    };
    match std::fs::read_dir(dir) {
        Ok(rd) => rd.flatten().any(|e| {
            path_key_matches(key, &format!("{prefix}{}", e.file_name().to_string_lossy()))
        }),
        Err(_) => true,
    }
}

/// A set's view from its plan alone: members, shader pick, warnings, recipes and its own (unborrowed) slots.
fn base_view(m: &AppModel, root: &Path, s: &SetItem) -> SetView {
    let mut v = SetView::new(s.key.clone(), set_id(root, &s.key), s.members.clone());
    v.shader.clone_from(&s.shader);
    v.set_warnings.clone_from(&s.warnings);
    v.recipes.clone_from(&s.recipes);
    v.rfaos_inherited = s.rfaos_inherited;
    if let Some(group) =
        group_pick(v.shader.as_ref(), None).and_then(|id| m.type_mode().rules?.group(id))
    {
        for key in &v.members {
            let Some(item) = m.item(key) else { continue };
            let index = match item.kind {
                ItemKind::Helper => None,
                ItemKind::Packed => item
                    .job
                    .as_ref()
                    .and_then(|j| j.displayed_pack())
                    .and_then(|p| group.slots.iter().position(|s| s.recipe == Some(p.kind))),
                _ => s
                    .group_slots
                    .as_ref()
                    .and_then(|slots| slots.get(&item.input))
                    .copied(),
            };
            if let Some(i) = index {
                let kind = SlotKind::Group(group.order, i);
                v.slots
                    .entry(kind)
                    .or_insert_with(|| SlotFill::Own { item: key.clone() });
            }
        }
        let mut titles = Vec::with_capacity(group.slots.len());
        for (i, slot) in group.slots.iter().enumerate() {
            let tail = if slot.suffix.is_empty() {
                "the bare file"
            } else {
                &slot.suffix
            };
            let mut title = format!("{} ({tail})", super::labels::type_info(slot.st).label);
            if let Some(key) = v
                .slots
                .get(&SlotKind::Group(group.order, i))
                .and_then(SlotFill::item)
            {
                if let Some(st) = m
                    .item(key)
                    .and_then(|item| item.job.as_ref())
                    .map(|j| j.profile.subtype)
                    .filter(|&st| st != slot.st)
                {
                    title.push_str(" as ");
                    title.push_str(super::labels::type_info(st).label);
                }
            } else if slot.required {
                title.push_str(" required");
            }
            titles.push(title);
        }
        v.group = Some(Arc::new(GroupCard {
            group: group.clone(),
            assigned: s.group_slots.clone(),
            titles,
        }));
        return v;
    }
    v.slots = own_fills(m, &s.members);
    if let Some(rules) = m.type_mode().rules.filter(|r| !r.extras.is_empty()) {
        for (&kind, fill) in &v.slots {
            let SlotKind::Extra(i) = kind else {
                continue;
            };
            let Some(slot) = rules.extras.get(i) else {
                continue;
            };
            let st = fill
                .item()
                .and_then(|k| m.item(k)?.job.as_ref())
                .map_or(slot.st, |j| j.profile.subtype);
            let title = format!("{} ({})", super::labels::type_info(st).label, slot.suffix);
            Arc::make_mut(v.extras.get_or_insert_with(Arc::default)).insert(
                i,
                ExtraRow {
                    title,
                    suffix: slot.suffix.clone(),
                    locked: false,
                },
            );
        }
    }
    drop_supplied_missing_maps(m, &mut v);
    drop_unreadable_maps(m, &mut v);
    v
}

/// A set's own slot fills, before any borrow: each slot takes the first member whose resolved sub-type fills it
/// (`slot_of`). The set resolver lends these (`build_views`' `own_slots`), and the shared-alpha follow-on reads the
/// same fills (Note JS7, N8-b).
pub(super) fn own_fills(m: &AppModel, members: &[String]) -> BTreeMap<SlotKind, SlotFill> {
    let mut slots = BTreeMap::new();
    for mk in members {
        if let Some(slot) = m.item(mk).and_then(slot_of) {
            slots
                .entry(slot)
                .or_insert(SlotFill::Own { item: mk.clone() });
        }
    }
    slots
}

/// The lighting-shader slot (1-based, as `SlotKind::slot_number`) a required map of `Shader::spec` goes in, from
/// `MapRole::label`; `None` for the diffuse-like roles, which are never the missing one beside a diffuse.
pub fn map_slot(label: &str) -> Option<u8> {
    match label {
        "_n" | "_n/_msn" | "_n (model-space)" => Some(2),
        "_g" => Some(3),
        "_p" => Some(4),
        "_rmaos" | "skin_rfaos" | "_m complex" => Some(6),
        // Multilayer's inner layer: texture slot t6, no `SlotKind` (it has no subtype).
        "_i" => Some(7),
        _ => None,
    }
}

/// `map_slot`, and slot 1 for the diffuse-like roles (`albedo`, `diffuse`, `skin_albedo`, `complex_grass`): a link on
/// slot 1 answers a missing diffuse as a link on slot 2 answers a missing normal.
pub(crate) fn linked_map_slot(label: &str) -> Option<u8> {
    map_slot(label).or_else(|| {
        matches!(
            label,
            "albedo" | "diffuse" | "skin_albedo" | "complex_grass"
        )
        .then_some(1)
    })
}

/// The slot number of the map a `SHADER-MISSING-MAP` names (`map_slot`); `None` for any other warning. A number, not
/// a `SlotKind`: `_i` has slot 7 and no kind.
pub(crate) fn missing_map_slot(w: &Warning) -> Option<u8> {
    (w.code == Code::ShaderMissingMap)
        .then(|| w.data["map"].as_str().and_then(map_slot))
        .flatten()
}

/// A tangent-space normal (HH8's name for it): the tangent family (Note PR1). Not a packed hair normal, whose blue
/// holds flow: only CS hair's own role reads one (Note PP).
fn tangent_space_normal(st: Subtype) -> bool {
    !st.is_custom()
        && matches!(
            st.normal_family(),
            Some(engine::config::NormalFamily::Tangent(_))
        )
}

/// Note HH8: whether a resolved borrow fills the slot of the missing map `w` names with a file whose sub-type answers
/// the role the set's shader needs for it. B1-5: the engine's `MapRole::matches` decides (sub-type only, so a role
/// matched by suffix, such as `_i`, is never answered by a borrow). B1-6: a role a tangent-space normal answers takes
/// any tangent-space normal, since the borrower only names the lender's exported file.
fn borrow_answers(m: &AppModel, v: &SetView, w: &Warning) -> bool {
    if w.code == Code::PackUnusedInput && w.data["missing_slot"] == "fuzz" {
        // Slot 7 also holds coat normals, so the slot number alone is not enough.
        return matches!(
            v.slots.get(&SlotKind::Fuzz),
            Some(SlotFill::Borrowed { .. })
        );
    }
    let Some(n) = missing_map_slot(w) else {
        return false;
    };
    let Some(spec) = v
        .shader
        .as_ref()
        .and_then(|p| p.shader.builtin())
        .map(|s| s.spec_for(m.target))
    else {
        return false;
    };
    let Some(role) = spec
        .required
        .iter()
        .find(|r| w.data["map"].as_str() == Some(r.label))
    else {
        return false;
    };
    let takes_normal = [Subtype::Normal, Subtype::PbrNormal]
        .into_iter()
        .any(|st| role.matches(None, Some(st)));
    let answers =
        |st: Subtype| role.matches(None, Some(st)) || takes_normal && tangent_space_normal(st);
    v.slots.iter().any(|(k, f)| match f {
        SlotFill::Borrowed { item, .. } if k.slot_number() == Some(n) => m
            .item(item)
            .and_then(|i| i.job.as_ref())
            .is_some_and(|j| answers(j.profile.subtype)),
        _ => false,
    })
}

/// Note HE4: a missing-map warning goes when a live mesh's texture set or a winning TXST that names this set's
/// diffuse (under the name the set is read as) has that map's slot filled. The scan is not asked whether the game
/// uses it (owner's word).
fn drop_supplied_missing_maps(m: &AppModel, v: &mut SetView) {
    if m.known.supplies.is_empty() {
        return;
    }
    let Some(SlotFill::Own { item }) = v.slots.get(&SlotKind::Diffuse) else {
        return;
    };
    let Some(job) = m.item(item).and_then(|i| i.job.as_ref()) else {
        return;
    };
    let Some(stem) = job.output.file_stem().map(|s| s.to_string_lossy()) else {
        return;
    };
    let diffuse = format!("{}.dds", engine::shader::mesh_key(&job.game_path, &stem));
    let Some(&bits) = m.known.supplies.get(&diffuse) else {
        return;
    };
    v.set_warnings
        .retain(|w| !missing_map_slot(w).is_some_and(|n| bits & (1 << (n - 1)) != 0));
}

/// On leaving a group, recover both the ordinary role and its type for the
/// shader's follow-up record. A mask may have been the group's Diffuse.
pub(super) fn shader_member<'a>(
    m: &AppModel,
    v: &'a SetView,
    slot: SlotKind,
) -> Option<(&'a String, Subtype)> {
    if !v.is_group() {
        let SlotFill::Own { item } = v.slots.get(&slot)? else {
            return None;
        };
        return Some((item, m.item(item)?.job.as_ref()?.profile.subtype));
    }
    let suffixes = v.members.iter().filter_map(|k| read_suffix(m, k)).collect();
    v.members.iter().find_map(|key| {
        let item = m.item(key)?;
        let job = item.job.as_ref()?;
        let st = if matches!(
            job.provenance.get("subtype"),
            Some(engine::presets::Provenance::Set)
        ) {
            suggested_type(m, key, read_suffix(m, key).as_deref(), &suffixes, false)?
        } else {
            // Keep explicit types and ordinary extra maps.
            slot_of(item)?;
            job.profile.subtype
        };
        (slot_kind(st) == Some(slot)).then_some((key, st))
    })
}

fn suggested_type(
    m: &AppModel,
    key: &str,
    suffix: Option<&str>,
    set_suffixes: &std::collections::BTreeSet<String>,
    advanced_skin: bool,
) -> Option<Subtype> {
    use engine::suggest::{suggest, SuggestContext};
    suggest(&SuggestContext {
        target: m.target,
        suffix,
        game_path: key,
        set_suffixes,
        alpha: engine::presets::AlphaContent::None,
        is_float: false,
        advanced_skin,
        may_wait: false,
    })
    .first()
    .map(|s| s.subtype)
}

/// Note RJ4: a missing-map warning goes when a file of the set that can't be read is that map by its name: the file's
/// own row says what is wrong. Such a file has no job, so its type is what the engine suggests for its suffix, as for
/// a kept DDS, and the engine's slot assignment says which map that fills.
fn drop_unreadable_maps(m: &AppModel, v: &mut SetView) {
    let Some(pick) = v.shader.as_ref().and_then(|p| p.shader.builtin()) else {
        return;
    };
    let mut unreadable = v
        .members
        .iter()
        .filter(|k| m.item(k).is_some_and(|i| i.shader_map() && i.unreadable))
        .peekable();
    if unreadable.peek().is_none() {
        return;
    }
    let set_suffixes = v.members.iter().filter_map(|k| read_suffix(m, k)).collect();
    let maps: Vec<_> = unreadable
        .map(|key| {
            let suffix = read_suffix(m, key);
            let subtype = suggested_type(
                m,
                key,
                suffix.as_deref(),
                &set_suffixes,
                pick == Shader::AdvancedSkin,
            );
            engine::shader::MemberMap {
                name: key.clone(),
                suffix,
                subtype,
            }
        })
        .collect();
    let filled = engine::shader::assign(pick.spec_for(m.target), &maps);
    v.set_warnings.retain(|w| {
        w.code != Code::ShaderMissingMap
            || !(filled.iter().flatten()).any(|r| w.data["map"].as_str() == Some(r.label))
    });
}

/// The own file a numbered borrow reads, including the first kind when two kinds share a number.
pub(super) fn own_in_slot(
    slots: &BTreeMap<SlotKind, SlotFill>,
    n: u8,
) -> Option<(SlotKind, String)> {
    slots.iter().find_map(|(k, f)| match f {
        SlotFill::Own { item } if k.slot_number() == Some(n) => Some((*k, item.clone())),
        _ => None,
    })
}

/// What `lent_file` answers.
type LentFile = Result<(SlotKind, String, String), bool>;

/// The answers of `lent_file` during one rebuild of the views, by lender as the line spells it (the owner's id is spelled
/// as a line does too) and slot.
type Lent = HashMap<(String, u8), LentFile>;

/// Notes NS15, VQ1: the finished file as (kind, item, owner), independent of PGPatcher commands.
/// A lender's own file wins only when its share leads to none (a loop, a gone set or an empty slot).
/// `own` gives a set's own file in a slot, `None` for no such set. `Err(empty)`: `lender` is gone (`!empty`), or
/// exports no file. `shared_alpha::shared_into_regular` walks the same chain and must give the same answer.
fn lent_file(
    borrower: &str,
    lender: &str,
    n: u8,
    own: &impl Fn(&str, u8) -> Option<Option<(SlotKind, String)>>,
    lender_borrow: &impl Fn(&str, u8) -> Option<String>,
    lent: &mut Lent,
) -> LentFile {
    let mut seen = HashSet::from([fold_id(borrower)]);
    let mut walk = vec![];
    let mut next = Some(lender.to_string());
    let mut looped = false;
    let mut hit = Err(true);
    while let Some(id) = next {
        if !seen.insert(fold_id(&id)) {
            looped = true;
            break;
        }
        let key = (id, n);
        if let Some(known) = lent.get(&key) {
            hit.clone_from(known);
            break;
        }
        #[cfg(feature = "test-hooks")]
        LENT_HOPS.with(|c| c.set(c.get() + 1));
        let Some(file) = own(&key.0, n) else {
            hit = Err(false);
            break;
        };
        next = lender_borrow(&key.0, n);
        walk.push((key, file));
    }
    for (key, file) in walk.into_iter().rev() {
        if hit.is_err() {
            hit = file
                .map(|(kind, item)| (kind, item, key.0.clone()))
                .ok_or(true);
        }
        // A loop ends where its walk began, so another borrower gets another answer.
        if !looped {
            lent.insert(key, hit.clone());
        }
    }
    hit
}

/// The plan's items by the forms a `[files]`-style key matches (Note N2), built when the first line needs it: the first
/// item (in plan order) of a key, as `m.items.iter().find(|i| path_key_matches(key, &i.key))` finds it. Keyed by the
/// plan's items; a rebuild makes its own.
struct ItemsByKey<'a> {
    items: &'a [TextureItem],
    first: std::cell::OnceCell<HashMap<String, usize>>,
}

impl<'a> ItemsByKey<'a> {
    fn new(items: &'a [TextureItem]) -> Self {
        ItemsByKey {
            items,
            first: Default::default(),
        }
    }

    fn find(&self, key: &str) -> Option<&'a TextureItem> {
        let first = self.first.get_or_init(|| {
            let mut first = HashMap::with_capacity(self.items.len());
            for (n, i) in self.items.iter().enumerate() {
                let (full, stem) = key_forms(&i.key);
                first.entry(full).or_insert(n);
                if let Some(stem) = stem {
                    first.entry(stem).or_insert(n);
                }
            }
            first
        });
        first.get(&key.to_lowercase()).map(|&n| &self.items[n])
    }
}

/// Entry data: created flag, settings, missing members, borrowed slots. `own` is `lent_file`'s; `lender_borrow` gives set
/// `id`'s own `borrow.slot<n>` line (Note NS15: a chain is followed).
fn entry_view(
    m: &AppModel,
    items: &ItemsByKey,
    v: &mut SetView,
    e: &SetEntry,
    own: &impl Fn(&str, u8) -> Option<Option<(SlotKind, String)>>,
    lender_borrow: &impl Fn(&str, u8) -> Option<String>,
    lent: &mut Lent,
) {
    v.created = e.created;
    v.shader_choice.clone_from(&e.shader);
    if v.is_group() && v.group.is_none() {
        v.slots.clear();
    }
    v.settings = e.settings.clone();
    v.slot_refs = (e.slot_links.iter())
        .filter(|(n, r)| slot_string(&v.settings, **n) == Some(&r.path))
        .map(|(n, r)| (*n, r.clone()))
        .collect();
    v.locks.clone_from(&e.lock);
    if let Some(extras) = v.extras.as_mut().filter(|_| !e.extra_locks.is_empty()) {
        for row in Arc::make_mut(extras).values_mut() {
            row.locked = e.extra_locks.contains(&row.suffix.to_ascii_lowercase());
        }
    }
    v.txst.clone_from(&e.txst);
    v.output_name.clone_from(&e.output_name);
    v.cs_txst = e.cs_txst.clone().map(Box::new);
    v.cs_mato = e.cs_mato.clone().map(Box::new);
    v.shows_cm_card = e.cm.is_some();
    if v.key.is_empty() && !e.created {
        v.missing.push(Missing::NoFilesLeft);
    }
    for f in e.add.iter().chain(&e.remove).chain(&e.share) {
        if items.find(f).is_none() {
            v.missing.push(Missing::File(f.clone()));
        }
    }
    v.shared_helpers = e
        .share
        .iter()
        .filter_map(|f| items.find(f))
        .map(|i| i.key.clone())
        // The engine ignores a share of a member (Note HH1).
        .filter(|k| !v.members.contains(k))
        .collect();
    let id = m.doc_id(&v.id);
    for (slot, from) in &e.borrow {
        let hit = lent_file(id, from, *slot, own, lender_borrow, lent);
        match hit {
            Ok((kind, item, owner)) => {
                let lent = SlotFill::Borrowed { from: owner, item };
                if let Some(SlotFill::Own { item }) = v.slots.insert(kind, lent) {
                    v.displaced.push((kind, item));
                }
            }
            Err(empty) => v.missing.push(Missing::Borrow {
                slot: *slot,
                from: from.clone(),
                empty,
                itself: same_id(from, id),
            }),
        }
    }
    // Note HH8: a slot a resolved borrow fills answers the shader's missing-map warning when the borrowed file's type
    // fits the role. An unresolved borrow (a `Missing::Borrow`) fills nothing and keeps it.
    let mut warnings = std::mem::take(&mut v.set_warnings);
    warnings.retain(|w| !borrow_answers(m, v, w));
    v.set_warnings = warnings;
}

/// `derive_match_diffuse` of a texture path (`textures/a/b.dds`, any slashes, `.dds` optional).
fn match_of_path(p: &str) -> String {
    let p = p.replace('\\', "/");
    let p = p.strip_suffix(".dds").unwrap_or(&p);
    let (dir, stem) = p.rsplit_once('/').unwrap_or(("", p));
    derive_match_diffuse(dir, stem)
}

/// Note HL5: `derived_match` and where it came from. A JSON set takes the first that exists: its mapping's base, a
/// record's slot 1 (no albedo owner), the albedo (the diffuse, as before, under the name it is read as, `read_name`),
/// the set's own base path.
fn set_match(v: &mut SetView, diffuse: Option<&str>) {
    let albedo = diffuse.map(|r| derive_match_diffuse(dir_of(r), &mirrored_stem(r)));
    let mapped = v.txst.as_ref().and_then(|t| match &t.base {
        Some(b) => Some(match_of_path(b)),
        None => t.slots.get(&1).filter(|_| !v.pbr).map(|p| match_of_path(p)),
    });
    let (m, from) = match (v.json, mapped, albedo) {
        (true, Some(m), _) => (Some(m), Some(MatchFrom::Mapping)),
        (_, _, Some(a)) => (Some(a), Some(MatchFrom::Albedo)),
        (true, None, None) => (Some(match_of_path(&v.id)), Some(MatchFrom::BasePath)),
        _ => (None, None),
    };
    v.derived_match = m;
    v.match_from = from;
}

/// The id of `v` as its own files spell it when they agree, else as it is: an id has the folded name, and a diffuse that
/// joins the set must not respell its files, which the exports' record goes by (LY19, Note RL7).
fn spelled_id(m: &AppModel, v: &SetView) -> String {
    let spelled = |key: &String| {
        let item = m.item(key).filter(|i| i.kind != ItemKind::Packed)?;
        let read = read_name(m, item);
        let stem = Path::new(&read).file_stem()?.to_string_lossy();
        let term = split_vocab(&stem).map(|(base, _)| base);
        let suffix = engine::group::split_suffix_with(&stem, &m.suffix_aliases).base;
        let dir = dir_of(&read);
        (term.into_iter().chain([suffix]))
            .map(|base| match dir {
                "" => base,
                dir => format!("{dir}/{base}"),
            })
            .find(|at| same_id(at, &v.id))
    };
    let mut all = v.members.iter().filter_map(spelled);
    match all.next() {
        Some(first) if all.all(|x| x == first) => first,
        _ => v.id.clone(),
    }
}

/// `v` as the next plan gives it with the setting `key` at `value` and its own diffuse read as `read`: the settings, the
/// derived match and the output prefix.
pub(super) fn proposed_view(v: &SetView, key: &str, value: Option<Value>, read: &str) -> SetView {
    let mut v = v.clone();
    match value {
        Some(value) => v.settings.insert(key.into(), value),
        None => v.settings.remove(key),
    };
    view_read_as(v, read)
}

/// `v` with the match and the output prefix it derives from its diffuse once that is read as `read`.
fn view_read_as(mut v: SetView, read: &str) -> SetView {
    set_match(&mut v, Some(read));
    v.spelled_match = None;
    set_prefix(&mut v);
    v
}

/// The prefix of `v` where something the user typed gives it (a rename, a match, a mapping, the set's own name) and not the
/// place of its files (Note RL4).
pub(super) fn typed_prefix<'a>(m: &AppModel, v: &'a SetView) -> Option<&'a str> {
    let prefix = v.prefix.as_deref().filter(|_| v.own_prefix)?;
    chosen_prefix(m, v).then_some(prefix)
}

// A stored name can take the prefix's folder without owning that prefix (SA2).
fn chosen_prefix(m: &AppModel, v: &SetView) -> bool {
    let named_so = |key: &String| {
        let item = m.item(key).filter(|i| i.kind != ItemKind::Packed);
        item.is_some_and(|i| same_id(&auto_id(&read_name(m, i)), &v.id))
    };
    let from_files = match v.match_from {
        Some(MatchFrom::Albedo) => true,
        Some(MatchFrom::BasePath) => v.members.iter().any(named_so),
        _ => false,
    };
    !from_files || prefix_is_typed(&v.settings, v.path_match())
}

/// Whether PBR set `v` writes under `textures\pbr\` (Note RL1, RL2): it writes an entry and no mapping places its files.
fn takes_prefix(v: &SetView) -> bool {
    if !v.json || v.txst.is_some() {
        return false;
    }
    let derived = v.derived_match.as_deref().unwrap_or("");
    let txst = v.cs_block(super::cs_pbr::Kind::Txst);
    !(txst.is_some_and(|b| b.statics == super::cs_pbr::Statics::Never)
        || crate::pgp::prefix::matches_nothing(&v.settings, derived))
}

/// The output prefix of `v`, or why there is none, and whether its own files are written under it. No scan is asked
/// (Note RL2): a scan that ends must not move files.
fn set_prefix(v: &mut SetView) {
    v.own_prefix = v.pbr || (v.output_name.is_none() && takes_prefix(v));
    let prefix = prefix_of(&v.settings, v.path_match());
    v.prefix_error = prefix.as_ref().err().map(|e| e.0.clone());
    v.prefix = prefix.ok();
}

/// `views` with `proposed`, whose diffuse is read as `read`, in the place of its set, in the order the next plan gives
/// them: there it has the id `new_id`, which `doc` has already. The view keeps the id of the documents as they are. A set
/// that borrows the diffuse, through another set too, is named after it as well.
pub(super) fn with_proposed(
    views: &[SetView],
    proposed: &SetView,
    read: &str,
    new_id: &str,
    doc: Option<&SetsDoc>,
) -> Vec<SetView> {
    let mut then = views.to_vec();
    let of = |v: &SetView| (v.slots.get(&SlotKind::Diffuse)?.item()).map(str::to_string);
    let diffuse = of(proposed);
    for v in then.iter_mut().filter(|v| of(v) == diffuse) {
        *v = view_read_as(v.clone(), read);
    }
    if let Some(v) = then.iter_mut().find(|v| v.id == proposed.id) {
        *v = proposed.clone();
        v.id = new_id.into();
    }
    sort_by_saved_order(&mut then, &doc.map(|d| d.order()).unwrap_or_default());
    if let Some(d) = doc {
        super::set_groups::pull_groups(&mut then, &d.groups());
    }
    if let Some(v) = then.iter_mut().find(|v| v.id == new_id) {
        v.id.clone_from(&proposed.id);
    }
    then
}

/// A projected Share can supply a diffuse whose type pick hasn't landed yet (TE3).
fn finish_view(m: &AppModel, v: &mut SetView, diffuse_pick: Option<Subtype>) {
    let diffuse = match v.slots.get(&SlotKind::Diffuse) {
        Some(SlotFill::Own { item: k } | SlotFill::Borrowed { item: k, .. }) => m.item(k),
        _ => None,
    };
    let st = diffuse_pick.or_else(|| diffuse?.job.as_ref().map(|j| j.profile.subtype));
    // AG90: everything that reads `pbr` is PGPatcher JSON.
    v.pbr = !v.is_group() && st == Some(Subtype::PbrAlbedo);
    v.skin = !v.is_group() && st == Some(Subtype::SkinAlbedo);
    v.shared = !v.is_group() && is_shared(v, m);
    // Note HL5: a PBR pick with no `pbr_albedo` is a JSON set too (the mesh keeps its own diffuse).
    // A set with no texture filled (all kept DDS, no job) writes none.
    v.json = v.pbr
        || (!v.skin
            && !v.shared
            && v.slots
                .iter()
                .any(|(k, f)| !matches!(k, SlotKind::Extra(_)) && f.is_filled())
            && v.shader.as_ref().is_some_and(|p| p.shader == Shader::Pbr));
    // Note HE1: the Rmaos slot reads RFAOS when its item is an RFAOS pack; an empty slot follows the shader.
    v.rfaos = match v.slots.get(&SlotKind::Rmaos).and_then(SlotFill::item) {
        Some(k) => m.item(k).is_some_and(is_rfaos),
        None => v
            .shader
            .as_ref()
            .is_some_and(|p| p.shader == Shader::AdvancedSkin),
    };
    if is_pbr_grass(v) {
        crate::pgp::settings::grass_view(&mut v.settings);
    }
    set_match(v, diffuse.map(|i| read_name(m, i)).as_deref());
    v.spelled_match =
        (v.match_from == Some(MatchFrom::BasePath)).then(|| match_of_path(&spelled_id(m, v)));
    set_prefix(v);
    // Output files shows the plan's exact spelling, which view_reads compares even for equivalent paths.
    v.outputs.clear();
    for (kind, fill) in &v.slots {
        let SlotFill::Own { item } = fill else {
            continue;
        };
        let Some(out) = m.item(item).and_then(|i| i.job.as_ref()).map(|j| &j.output) else {
            continue;
        };
        if !v.outputs.iter().any(|(_, _, p)| p == out) {
            v.outputs.push((Some(*kind), item.clone(), out.clone()));
        }
    }
    // Then every other member that converts, in member order (final wave Group 2): one that fills no slot
    // (`unslotted_packed`'s items), an own file a borrow displaced, a second member of one kind.
    for key in &v.members {
        let Some(i) = m.item(key) else {
            continue;
        };
        let Some(job) = i.job.as_ref() else {
            continue;
        };
        v.shows_cm_card |= i.shader_map() && super::cm_json::is_cm_member(v, job.profile.subtype);
        let out = &job.output;
        if !v.outputs.iter().any(|(_, _, p)| p == out) {
            v.outputs.push((slot_of(i), key.clone(), out.clone()));
        }
    }
}

/// The files the set's own slots write (`SetView::outputs`).
pub fn set_outputs(v: &SetView) -> &[(Option<SlotKind>, String, PathBuf)] {
    &v.outputs
}

/// Keep the item order of `owners` within each owner's marks.
fn shared_items(owners: &Ownership) -> HashMap<&str, Vec<&str>> {
    let mut shared = HashMap::new();
    for ((item, users), owner) in owners {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::ShareProbes);
        if let Some(id) = owner.as_deref().filter(|_| users.len() > 1) {
            shared
                .entry(id)
                .or_insert_with(Vec::new)
                .push(item.as_str());
        }
    }
    shared
}

/// The slots of `v` whose output it owns while another set also uses it.
fn owns_of(v: &SetView, shared: &HashMap<&str, Vec<&str>>) -> Vec<SlotKind> {
    #[cfg(feature = "test-hooks")]
    super::hot(super::Hot::ShareProbes);
    shared
        .get(v.id.as_str())
        .into_iter()
        .flatten()
        .filter_map(|&item| {
            v.slots
                .iter()
                .find(|(_, f)| f.item() == Some(item))
                .map(|(k, _)| *k)
        })
        .collect()
}

/// Note FL: `views` after a partial plan replaced the `scope` sets (the engine refuses any membership change, and the
/// sets document is unchanged): the scope sets' views are built again, with every view that borrows from one of them
/// and the ownership marks of every view sharing an output with them. Equal to `build_views` on the same model
/// (pinned by `fast_replan::views_after_a_partial_equal_a_fresh_build`).
pub(crate) fn splice_views(m: &AppModel, views: &mut Vec<SetView>, scope: &BTreeSet<String>) {
    // shortcut: above 32 sets, including borrowers, all cards are rebuilt. Only a bulk edit or
    // a widely shared change pays for that refresh, once per partial plan. Revisit the cutoff
    // if a profile shows card builds delaying those edits.
    if scope.len() > 32 || m.renaming().is_some() {
        *views = build_views(m);
        return;
    }
    let entries = m.active_entries();
    let root = m.sets_root();
    let mut by_key = HashMap::with_capacity(m.sets.len());
    for s in &m.sets {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::ShareProbes);
        by_key.entry(s.key.as_str()).or_insert(s);
    }
    let set_of = |key: &str| by_key.get(key).copied();
    // Note GY5: a scope set whose card comes or goes changes the list itself.
    let mut shown = HashSet::new();
    let mut next = vec![];
    for v in views.iter().filter(|v| scope.contains(&v.key)) {
        shown.insert(&v.key);
        next.push(fold_id(&v.id));
    }
    let card_moves = scope
        .iter()
        .filter_map(|k| set_of(k))
        .any(|s| shown.contains(&s.key) == card_hidden(m, &entries, &root, s));
    // shortcut: a mapped project rebuilds every view (a fill reads other sets' paths); index writers by path if a
    // project with many mapped sets shows it in a profile. A project with a linked slot (a non-empty string `slotN`)
    // rebuilds every view too: a link reads another set's output path, and the splice does not know which sets it
    // reads; upgrade when a splice can name the sets a link reads.
    if card_moves
        || entries
            .iter()
            .any(|e| e.txst.is_some() || has_slot_link(&e.settings))
    {
        *views = build_views(m);
        return;
    }
    // Note JN1: a chain's far end reads the scope set's files too, so every hop is rebuilt (pinned by
    // fast_replan::views_after_a_partial_equal_a_fresh_build).
    let mut lends_to: HashMap<String, Vec<String>> = HashMap::new();
    for e in entries.iter() {
        for lender in e.borrow.values() {
            let to = lends_to.entry(fold_id(lender)).or_default();
            to.push(fold_id(&e.id));
        }
    }
    let mut rebuild: HashSet<String> = HashSet::new();
    while let Some(id) = next.pop() {
        next.extend(lends_to.remove(&id).unwrap_or_default());
        rebuild.insert(id);
    }
    let affected: Vec<usize> = (0..views.len())
        .filter(|&i| {
            let v = &views[i];
            scope.contains(&v.key) || rebuild.contains(&fold_id(&v.id))
        })
        .collect();
    // A small scope can reach a long chain of borrowers.
    if affected.len() > 32 {
        *views = build_views(m);
        return;
    }
    let first = share_entries(&entries);
    let entry = |id: &str| first.get(&fold_id(id)).map(|&i| &entries[i]);
    let lender_borrow = |id: &str, n: u8| {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::ShareProbes);
        entry(id)?.borrow.get(&n).cloned()
    };
    // Only a borrower needs the index. Its lenders can span the whole project even for a one-card splice.
    let lenders = std::cell::OnceCell::new();
    let own = |from: &str, n: u8| {
        let index = lenders.get_or_init(|| {
            let mut index = HashMap::with_capacity(views.len());
            for v in views.iter() {
                #[cfg(feature = "test-hooks")]
                super::hot(super::Hot::ShareProbes);
                index.entry(fold_id(&v.id)).or_insert(v);
            }
            index
        });
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::ShareProbes);
        let v = index.get(&fold_id(from))?;
        Some(set_of(&v.key).and_then(|s| own_in_slot(&own_fills(m, &s.members), n)))
    };
    let mut rebuilt = vec![];
    let by_key = ItemsByKey::new(&m.items);
    let mut lent = Lent::new();
    for &i in &affected {
        let old = &views[i];
        let mut v = match set_of(&old.key) {
            Some(s) => base_view(m, &root, s),
            None => SetView::new(old.key.clone(), old.id.clone(), vec![]),
        };
        if let Some(e) = entry(&v.id) {
            entry_view(m, &by_key, &mut v, e, &own, &lender_borrow, &mut lent);
        }
        finish_view(m, &mut v, None);
        v.short.clone_from(&old.short);
        rebuilt.push(v);
    }
    // Task 12: a cleared slot sets `features` on the way `build_views` does. No link exists on this path (a project
    // with one rebuilt every view above), so the link index is not built.
    link_slots(m, &mut rebuilt);
    finish_empty(&mut rebuilt);
    // The outputs whose users may have changed: every item the rebuilt views used before or use now.
    let mut touched: HashSet<String> = HashSet::new();
    for (&i, v) in affected.iter().zip(&rebuilt) {
        for v in [&views[i], v] {
            touched.extend(
                v.slots
                    .values()
                    .filter_map(|f| f.item().map(str::to_string)),
            );
            touched.extend(v.displaced.iter().map(|(_, item)| item.clone()));
        }
    }
    for (&i, v) in affected.iter().zip(rebuilt) {
        views[i] = v;
    }
    // Every view using a touched output gets its marks again; their marks read all their own outputs' users.
    let marked: Vec<usize> = (0..views.len())
        .filter(|&i| {
            views[i]
                .slots
                .values()
                .any(|f| f.item().is_some_and(|it| touched.contains(it)))
        })
        .collect();
    let items: HashSet<&str> = marked
        .iter()
        .flat_map(|&i| views[i].slots.values().filter_map(SlotFill::item))
        .collect();
    let owners: Ownership = owners_of(views, |it| items.contains(it));
    let shared = shared_items(&owners);
    for i in marked {
        views[i].owns = owns_of(&views[i], &shared);
    }
}

/// For each used output item: (item, the ids of the sets using it in display order) → the owner id, the first set among
/// them whose prefix may name it (spec §3.3), or `None`. A set with a PBR albedo names a file it borrows too; one
/// without names only its own (Note RL3), so a map borrowed from a set that isn't PBR stays where that set reads it.
/// Its own diffuse is no PBR texture and stays where the mesh has it (Note RL9). It names an own file
/// a borrow displaced too (Note RL10), unless its diffuse is borrowed: its prefix is the lender's then. A set with a PBR
/// albedo names no displaced file, for it may name the borrowed one at the same path.
type Ownership = Vec<((String, Vec<String>), Option<String>)>;

fn owners(views: &[SetView]) -> Ownership {
    owners_of(views, |_| true)
}

/// `owners`, for the items `keep` takes only.
fn owners_of(views: &[SetView], keep: impl Fn(&str) -> bool) -> Ownership {
    let mut users: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
    for v in views {
        for (kind, f) in &v.slots {
            if let Some(item) = f.item() {
                if !keep(item) {
                    continue;
                }
                let names_own =
                    v.own_prefix && *kind != SlotKind::Diffuse && matches!(f, SlotFill::Own { .. });
                users
                    .entry(item.to_string())
                    .or_default()
                    .push((v.id.clone(), v.pbr || names_own));
            }
        }
        let lent_diffuse = matches!(
            v.slots.get(&SlotKind::Diffuse),
            Some(SlotFill::Borrowed { .. })
        );
        if v.own_prefix && !v.pbr && !lent_diffuse {
            for (_, item) in v.displaced.iter().filter(|(_, item)| keep(item)) {
                users
                    .entry(item.clone())
                    .or_default()
                    .push((v.id.clone(), true));
            }
        }
    }
    users
        .into_iter()
        .map(|(item, us)| {
            let owner = us
                .iter()
                .find(|(_, names)| *names)
                .map(|(id, _)| id.clone());
            ((item, us.into_iter().map(|(id, _)| id).collect()), owner)
        })
        .collect()
}

/// The suffix of `item`'s output under a set prefix (M3b spec: `<prefix><canonical suffix>.dds`): its slot's,
/// except that an `_rfaos` keeps `rfaos` (the packed file suffix stays `_rfaos`, DECISIONS Note R-skin-1), where
/// the RMAOS slot's suffix would rename it `_rmaos` (final review C1).
fn output_suffix<'a>(m: &'a AppModel, item: &TextureItem, slot: SlotKind) -> &'a str {
    if let SlotKind::Extra(n) = slot {
        if let Some(s) = m.target_rules.as_ref().and_then(|r| r.extras.get(n)) {
            return s.suffix.strip_prefix('_').unwrap_or(&s.suffix);
        }
    }
    match item.job.as_ref().map(|j| j.profile.subtype) {
        Some(Subtype::SkinRfaos) => "rfaos",
        _ => slot.suffix(),
    }
}

/// The recipe suffix of a packed item (`rmaos`, `rfaos`, `p`, `m`).
pub(super) fn recipe_suffix(i: &TextureItem) -> Option<String> {
    let pk = i.job.as_ref()?.pack.as_ref()?;
    Some(pk.kind.suffix().to_string())
}

/// The engine inputs of the current documents and plan (spec §2.1, DECISIONS P1–P2).
pub fn engine_inputs(m: &AppModel) -> (Vec<SetEdit>, BTreeMap<OutputKey, PathBuf>) {
    plan_outputs(m, &views(m), None, None)
}

/// Membership edits in the order the engine applies them.
pub(super) fn membership_edits(doc: Option<&SetsDoc>) -> Vec<SetEdit> {
    let entries = doc.map(|d| d.entries()).unwrap_or_default();
    let mut edits = vec![];
    for e in entries.iter().filter(|e| e.created) {
        edits.push(SetEdit::Create { set: e.id.clone() });
    }
    for e in entries.iter() {
        if let Some(from) = &e.renamed_from {
            edits.push(SetEdit::Rename {
                from: from.clone(),
                to: e.id.clone(),
            });
        }
    }
    for e in entries.iter() {
        for f in &e.add {
            edits.push(SetEdit::Move {
                file: f.clone(),
                to: e.id.clone(),
            });
        }
    }
    for e in entries.iter() {
        for f in &e.remove {
            edits.push(SetEdit::Remove { file: f.clone() });
        }
    }
    // Note HF1: the no-set files, last, so each leaves the set the other edits put it in.
    if let Some(d) = doc {
        edits.extend(d.no_set().into_iter().map(|file| SetEdit::NoSet { file }));
    }
    // Note HH: shares after that, so each names its set in its final shape.
    for e in entries.iter() {
        for f in &e.share {
            edits.push(SetEdit::Share {
                file: f.clone(),
                to: e.id.clone(),
            });
        }
    }
    edits
}

/// When submitting a plan, retain the game paths of the mappings and prefixes that win collision checks. `prefixed` gets
/// the outputs the prefix of a set without a PBR albedo names (`BatchRequest::prefixed_outputs`).
pub(super) fn plan_outputs(
    m: &AppModel,
    views: &[SetView],
    mut game_paths: Option<&mut BTreeMap<OutputKey, PathBuf>>,
    mut prefixed: Option<&mut BTreeSet<OutputKey>>,
) -> (Vec<SetEdit>, BTreeMap<OutputKey, PathBuf>) {
    #[cfg(feature = "test-hooks")]
    ENGINE_INPUT_BUILDS.with(|c| c.set(c.get() + 1));
    let edits = membership_edits(m.sets_doc.as_ref());
    let mut paths = BTreeMap::new();
    let cs = m.target == Target::Cs;
    // F3b D2: a set's `output_name` on any target. On CS they are compared with the candidates (`add_stored_names`).
    let mut named = if cs {
        vec![]
    } else {
        output_name_paths(m, views)
    };
    let record = super::txst_map::record_outputs(m, views);
    if !cs && record.is_empty() {
        paths.extend(named);
        return (edits, paths);
    }
    // Note HG (agent ruling, overrides the brief's insertion order): a record path beats every other path for its
    // key *before* the duplicate checks, so a name a record replaced reserves nothing. The checks below then run on
    // final paths, on every target, and a record path that loses one leaves its file on its default path.
    let rec_keys: BTreeSet<OutputKey> = record.iter().map(|(_, k, _, _)| k.clone()).collect();
    named.retain(|(k, _)| !rec_keys.contains(k));
    let mut candidates = if cs {
        output_candidates(m, views)
    } else {
        vec![]
    };
    let stored = if cs {
        add_stored_names(m, views, &mut candidates)
    } else {
        BTreeSet::new()
    };
    candidates.retain(|(_, k, _)| !rec_keys.contains(k));
    // Mirrored outputs: textures with no explicit path, now or in the plan on screen, write their job key. An owned
    // path on one is held back too (the engine would skip both as IN-DUPLICATE and the plan would not settle);
    // `path_collisions` reports it.
    let mut explicit: BTreeSet<&OutputKey> = candidates.iter().map(|(_, c, _)| c).collect();
    explicit.extend(named.iter().map(|(c, _)| c));
    explicit.extend(rec_keys.iter());
    let last = m.last_inputs.as_ref().map(|l| &l.output_paths);
    let owners = packed_owners(views);
    // Ruling 3b-F21: the folders once per build, not per item (`export_key_in`).
    let prefix = m.plan_prefix();
    let mirrored: BTreeSet<String> = m
        .items
        .iter()
        // Only a texture that will be written (skipped and failed files have no job, as in `path_collisions`).
        .filter(|it| it.job.is_some() && !it.job_key.is_empty())
        .filter(|it| {
            let k = item_output_key_in(&owners, it).unwrap_or(OutputKey::File(it.key.clone()));
            !explicit.contains(&k) && !last.is_some_and(|l| l.contains_key(&k))
        })
        // Note HQ6: explicit paths are under the export folder, job keys under the plan's output root.
        .map(|it| super::export_key_in(&prefix, &it.job_key))
        .collect();
    let no_albedo: HashSet<&str> = match prefixed {
        Some(_) => views.iter().filter(|v| !v.pbr).map(|v| &*v.id).collect(),
        None => HashSet::new(),
    };
    let mut seen = BTreeSet::new();
    let named = named.into_iter().map(|(k, rel)| (String::new(), k, rel));
    for (owner, key, rel) in named.chain(candidates) {
        if !cs {
            // Off cs an output name takes no checks, as before records existed; it only reserves its path.
            seen.insert(rel.to_string_lossy().replace('\\', "/").to_lowercase());
            paths.insert(key, rel);
            continue;
        }
        if mirrored.contains(&rel.to_string_lossy().replace('\\', "/").to_lowercase()) {
            continue;
        }
        // Two outputs on one path: keep the first in display order. Export is blocked by `path_collisions` (Task 11),
        // and the engine never sees the collision, so the plan is stable. (Sending both would make the engine skip
        // both as IN-DUPLICATE, the sets would stop being PBR sets, the paths would vanish, and the two-pass planning
        // would flip between two plans.)
        if seen.insert(rel.to_string_lossy().replace('\\', "/").to_lowercase()) {
            // A stored name's file keeps its source's game folder, except where it moves under `textures\pbr\` (SA2).
            let as_named = stored.contains(&key);
            if !owner.is_empty() && (!as_named || rel.starts_with("textures/pbr")) {
                if let Some(game) = game_paths.as_deref_mut() {
                    game.insert(key.clone(), rel.clone());
                }
                if let Some(own) = prefixed
                    .as_deref_mut()
                    .filter(|_| !as_named && no_albedo.contains(&*owner))
                {
                    own.insert(key.clone());
                }
            }
            paths.insert(key, rel);
        }
    }
    // Record paths last: they take the same checks on every target.
    for (_, key, rel, game_path) in record {
        let low = rel.to_string_lossy().replace('\\', "/").to_lowercase();
        if !mirrored.contains(&low) && seen.insert(low) {
            if let Some(game) = game_paths.as_deref_mut() {
                game.insert(key.clone(), PathBuf::from(game_path.to_ascii_lowercase()));
            }
            paths.insert(key, rel);
        }
    }
    (edits, paths)
}

/// F3b D2: the explicit path of every output of each set with an `output_name`: the output's own folder and Skyrim
/// suffix, the new base name. A PBR albedo set on CS is left out (its prefix and `rename` name its outputs), and
/// so is a name `check_output_name` refuses (a hand edit).
pub fn output_name_paths(m: &AppModel, views: &[SetView]) -> Vec<(OutputKey, PathBuf)> {
    let all = stored_names(m, views).into_iter();
    all.map(|n| (n.key, n.path)).collect()
}

/// Add the `output_name` requests to the CS candidates, in display order, so that two outputs at one path are seen
/// whoever asks for it. A set with a stored name names its own files, whoever else uses them. Returns their keys.
pub(super) fn add_stored_names(
    m: &AppModel,
    views: &[SetView],
    candidates: &mut Vec<(String, OutputKey, PathBuf)>,
) -> BTreeSet<OutputKey> {
    let named = stored_names(m, views);
    let keys: BTreeSet<OutputKey> = named.iter().map(|n| n.key.clone()).collect();
    if !named.is_empty() {
        candidates.retain(|(_, k, _)| !keys.contains(k));
        candidates.extend(named.into_iter().map(|n| (n.owner, n.key, n.path)));
        let order: HashMap<&str, usize> = (views.iter().enumerate().rev())
            .map(|(n, v)| (v.id.as_str(), n))
            .collect();
        candidates.sort_by_key(|(o, _, _)| order.get(o.as_str()).copied());
    }
    keys
}

pub(super) struct StoredName {
    owner: String,
    pub key: OutputKey,
    pub path: PathBuf,
    /// RL4: the named file before an automatic PBR prefix moved it out of its source folder.
    pub also: Option<PathBuf>,
}

pub(super) fn stored_names(m: &AppModel, views: &[SetView]) -> Vec<StoredName> {
    let entries = m.sets_doc.as_ref().map(|d| d.entries()).unwrap_or_default();
    let mut out = vec![];
    // Once per pass: the identity the engine accepts for every file.
    let defaults = entries
        .iter()
        .any(|e| e.output_name.is_some())
        .then(|| DefaultOutputs::new(m))
        .flatten();
    // Ruling 3b-F21: the folders once per pass, not per member (`export_rel_in`).
    let mut prefix = None;
    for e in first_entries(&entries) {
        let Some(name) = e.output_name.as_deref() else {
            continue;
        };
        if check_output_name(name).is_err() {
            continue;
        }
        let Some(v) = views.iter().find(|v| same_id(&v.id, &e.id)) else {
            continue;
        };
        if m.renames_outputs(v) {
            continue;
        }
        // A PBR set's files lie where they lie without the name (SA2); its plain diffuse stays where the mesh has it (RL9).
        let pbr_folder = m.target == Target::Cs && takes_prefix(v);
        let automatic = pbr_folder && !chosen_prefix(m, v);
        let diffuse = v.slots.get(&SlotKind::Diffuse).and_then(SlotFill::item);
        for key in &v.members {
            let Some(item) = m.item(key) else { continue };
            if item.job.is_none() || item.job_key.is_empty() {
                continue;
            }
            // Note HG: the default output of the file as it is now, never the last plan's `job_key`, which a record
            // mapping or an earlier name may have moved.
            let Some(from) = defaults.as_ref().and_then(|d| d.key(item, &v.members)) else {
                continue;
            };
            let Some(rel) = v
                .incoming(m, item)
                .and_then(|kind| v.group_suffix(kind))
                .map(|end| Path::new(&from).with_file_name(format!("{name}{end}.dds")))
                .or_else(|| renamed_output(&from, name, v.tails()))
            else {
                continue;
            };
            let Some(k) = member_output_key(v, item) else {
                continue;
            };
            let prefix = prefix.get_or_insert_with(|| m.plan_prefix());
            let mut at = super::export_rel_in(prefix, &rel);
            let mut also = None;
            if let Some(prefix) = v.prefix.as_deref().filter(|_| pbr_folder) {
                if let (Some(file), true) = (at.file_name(), diffuse != Some(key.as_str())) {
                    let to = output_rel(prefix, "").with_file_name(file);
                    // One place in two spellings keeps the file's: the record of an earlier export holds that one.
                    let low = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
                    if low(&to) != low(&at) {
                        if automatic {
                            also = Some(at);
                        }
                        at = to;
                    }
                }
            }
            out.push(StoredName {
                owner: v.id.clone(),
                key: k,
                path: at,
                also,
            });
        }
    }
    out
}

/// The file `key` of the folder `root`, with the output that mirrors its name below `out_root`.
fn mirrored(root: &Path, out_root: &Path, key: &str, dds: bool) -> engine::discover::InputFile {
    use engine::discover::InputKind;
    let rel = PathBuf::from(key);
    engine::discover::InputFile {
        path: root.join(&rel),
        output: out_root.join(&rel).with_extension("dds"),
        game_path: String::new(),
        rel,
        kind: if dds {
            InputKind::Dds
        } else {
            InputKind::Image
        },
        real_rel: None,
    }
}

/// Note HG: the default output key (`/`, lower case, relative to the export root) of every file when no output path
/// is sent for it, from what is true now and as the engine accepts it: one `apply_read_as` over all the project's
/// files with the project's `[inputs]` (so a refused alias leaves its file as it is, as in the plan), then
/// `canonicalise_outputs`. A packed output is named after its first source by `pack::plan::virtual_input`, or after the
/// diffuse that gives it its name (Note PY7, `ResolvedJob::named`). No output name or record mapping can reach it.
/// Built once per `output_name_paths` pass.
pub struct DefaultOutputs<'a> {
    out_root: &'a Path,
    root: &'a Path,
    files: HashMap<String, engine::discover::InputFile>,
}

impl<'a> DefaultOutputs<'a> {
    /// `None` without a root.
    pub fn new(m: &'a AppModel) -> Option<Self> {
        use engine::discover::{apply_read_as, canonicalise_outputs, InputFile};
        let (root, out_root) = (m.root.as_deref()?, m.sets_root.as_deref()?);
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::DefaultBuilds);
        let (keys, mut list): (Vec<&str>, Vec<InputFile>) = m
            .items
            .iter()
            .filter(|i| i.kind != ItemKind::Packed)
            .map(|i| {
                let f = mirrored(root, out_root, &i.key, i.kind == ItemKind::Dds);
                (i.key.as_str(), f)
            })
            .unzip();
        let aliases = m
            .project
            .as_ref()
            .map(|p| p.read_as_all())
            .unwrap_or_default();
        apply_read_as(&mut list, root, out_root, &aliases);
        canonicalise_outputs(&mut list, &m.suffix_aliases);
        Some(DefaultOutputs {
            out_root,
            root,
            files: keys.into_iter().map(String::from).zip(list).collect(),
        })
    }

    /// `item`'s default output key, `members` being its set's; `None` for a packed output without a job or a known
    /// first source.
    pub fn key(&self, item: &TextureItem, members: &[String]) -> Option<String> {
        let output = self.output(item, members)?;
        Some(engine::manifest::output_key(self.out_root, &output))
    }

    /// The file `key` names, as the engine spells it.
    pub(super) fn output(&self, item: &TextureItem, members: &[String]) -> Option<PathBuf> {
        use engine::pack::plan::{files_stem, virtual_input, virtual_stem};
        Some(if item.kind == ItemKind::Packed {
            let job = item.job.as_ref()?;
            let pk = job.pack.as_ref()?;
            if let Some(n) = &job.named {
                return Some(self.out_root.join(&n.rel).with_extension("dds"));
            }
            let first = pk.sources.first()?.path.strip_prefix(self.root).ok()?;
            let first = self
                .files
                .get(first.to_string_lossy().replace('\\', "/").as_str())?;
            // Note HS2: a joined helper's output is named after the set's member it stands in for, in the folder of the
            // first source, where the engine writes it without a name (Note RU4).
            let stem = files_stem(job, pk.kind).to_lowercase();
            let named = |f: &&engine::discover::InputFile| {
                virtual_stem(&f.rel, pk.kind).to_lowercase() == stem
            };
            let anchor = Some(first)
                .filter(named)
                .or_else(|| members.iter().filter_map(|k| self.files.get(k)).find(named))
                .unwrap_or(first);
            let name = virtual_input(anchor, pk.kind).output;
            (virtual_input(first, pk.kind).output).with_file_name(name.file_name()?)
        } else {
            self.files.get(&item.key)?.output.clone()
        })
    }
}
/// What follows the base name of a member `stem` of a set: its Skyrim suffix or exporter term (`_n`, `_roughness`),
/// and the joined `_wet`, `_detail_n`, `_detail` and `_detailnorm` of the sets that take them ([`Tails`]), as the engine reads them (`group::member_split`, with the preset's suffix `aliases`). `""` for the colour member.
pub fn member_tail<'a>(stem: &'a str, tails: Tails, aliases: &BTreeMap<String, String>) -> &'a str {
    use engine::group::{member_split, TextureSet, DETAIL_SPELLINGS, SKIN_DETAIL, SKIN_WET};
    // `member_split` reads only the set's suffixes: a skin set may hold every joined member.
    let mut suffixes: BTreeSet<String> = BTreeSet::new();
    if tails != Tails::Plain {
        suffixes.extend(DETAIL_SPELLINGS.map(String::from));
    }
    if matches!(tails, Tails::Landscape | Tails::Skin) {
        suffixes.insert(SKIN_DETAIL.into());
    }
    if tails == Tails::Skin {
        suffixes.insert(SKIN_WET.into());
    }
    let set = TextureSet {
        key: String::new(),
        members: vec![],
        suffixes,
        shared_skin: false,
        shares: vec![],
    };
    let base = member_split(stem, &set, aliases).base;
    // The base is a prefix of `stem`, so the cut is on a char boundary.
    &stem[base.len().min(stem.len())..]
}

/// `job_key` (an output path relative to the export root) with its base name replaced by `name`: the folder and the
/// suffix stay (`armor/wall_n.dds`, `steel` → `armor/steel_n.dds`; in a skin set `x_wet.dds` → `steel_wet.dds`).
/// Applying it twice gives the same path, because `check_output_name` refuses a name that ends in a suffix.
pub fn renamed_output(job_key: &str, name: &str, tails: Tails) -> Option<PathBuf> {
    let p = Path::new(job_key);
    let stem = p.file_stem()?.to_string_lossy();
    // Everything after the base stays: a Skyrim suffix, or an exporter term an output keeps (`_roughness` on a
    // target that packs nothing), so two members never land on one name.
    let file = format!("{name}{}.dds", member_tail(&stem, tails, &BTreeMap::new()));
    Some(match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.join(file),
        _ => PathBuf::from(file),
    })
}

/// The prefix PBR set `v` gets with `rename` in place of its own (Note HJ5): a file name or a whole path.
pub fn renamed_prefix(v: &SetView, rename: &str) -> Result<String, String> {
    let mut s = v.settings.clone();
    s.insert("rename".into(), Value::String(rename.to_string()));
    prefix_of(&s, v.path_match()).map_err(|e| e.0)
}

/// The `rename` PBR set `v` stores for `typed` (Note HJ5, HJ6): its last component alone when that gives the same
/// prefix, so a set whose folder stays stores the shorter form; else the whole path, with `\`. The folder is
/// compared ignoring ASCII case, as Windows and PGPatcher do (a Case change over a whole path keeps it).
pub fn rename_value(v: &SetView, typed: &str) -> Result<String, String> {
    let full = renamed_prefix(v, typed)?;
    let last = typed.rsplit(['\\', '/']).next().unwrap_or(typed);
    // `last` ends both prefixes, so ignoring case here ignores it in the folder only.
    Ok(
        if renamed_prefix(v, last).is_ok_and(|p| p.eq_ignore_ascii_case(&full)) {
            last.to_string()
        } else {
            typed.replace('/', "\\")
        },
    )
}

/// F3b: whether `name` can be an output base name. A name ending in a map suffix (`wall_n`) is refused: the
/// suffix belongs to each output, and the name would be read back as a base plus that suffix.
pub fn check_output_name(name: &str) -> Result<(), String> {
    check_named(name, "output name")
}

/// `check_output_name` for a named field (a PGPatcher `rename`'s last component shares it).
pub fn check_named(name: &str, field: &str) -> Result<(), String> {
    check_file_name(name, field).map_err(|e| e.0)?;
    let base = base_of(name);
    if base.len() < name.len() {
        return Err(format!(
            "{field}: ends in {}, a map suffix; each output keeps its own ({name:?})",
            &name[base.len()..]
        ));
    }
    // Note GW1: `_detail` and `_detailnorm` are tails in the sets that joined them.
    let lower = name.to_lowercase();
    if let Some(sp) = engine::group::DETAIL_SPELLINGS
        .iter()
        .find(|sp| lower.ends_with(&format!("_{sp}")))
    {
        return Err(format!(
            "{field}: ends in _{sp}, a map suffix; each output keeps its own ({name:?})"
        ));
    }
    Ok(())
}

/// Local file read by this game slot, after borrows, JSON links and clears.
fn slot_item(v: &SetView, slot: SlotKind) -> Option<&str> {
    json_files(v).find_map(|file| match file {
        JsonFile::Fill(kind, fill) if kind == slot => fill.item(),
        JsonFile::Linked(n, link) if Some(n) == slot.game_slot() && link.kind == Some(slot) => {
            link.item.as_deref()
        }
        _ => None,
    })
}

/// Group the own and borrowed roughness slots. Only the normal selection follows JSON links and clears (Note LE).
pub fn shared_roughness(m: &AppModel) -> Vec<engine::api::SharedRoughness> {
    if m.target != Target::Cs {
        return Vec::new();
    }
    let views = views(m);
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for v in views.iter() {
        if let Some(item) = v.slots.get(&SlotKind::Rmaos).and_then(SlotFill::item) {
            groups.entry(item).or_default().push(v);
        }
    }
    let root = m.sets_root();
    let job = |item: &str| m.item(item)?.job.as_ref();
    groups
        .into_iter()
        .filter(|(_, users)| users.len() > 1)
        .filter_map(|(item, users)| {
            let roughness = job(item)?;
            let users = users
                .into_iter()
                .map(|v| {
                    let normal = slot_item(v, SlotKind::Normal)
                        .and_then(job)
                        .map(|n| (set_id(&root, &n.set_key), n.input.clone()));
                    (v.id.clone(), normal)
                })
                .collect();
            Some(engine::api::SharedRoughness {
                producer: set_id(&root, &roughness.set_key),
                source: roughness.pack.is_none().then(|| roughness.input.clone()),
                subtype: roughness.profile.subtype,
                users,
            })
        })
        .collect()
}

/// Borrower id → owner id for every set whose Normal slot borrows another set's `_n` (DECISIONS Note R
/// M4-final-1). The engine bakes the borrower's own roughness member from that `_n`. Empty off `cs`.
pub fn borrowed_normal(m: &AppModel) -> BTreeMap<String, String> {
    borrowed_normals(m).0
}

/// `borrowed_normal` and, from the same walk, borrower id → the input of the item its Normal slot reads
/// (`BatchRequest::borrowed_normal_input`, Notes IP2, NP3). A borrower whose item has no job yet gets
/// no input entry, so the engine checks every member of its lender. Both are empty off `cs`.
pub fn borrowed_normals(m: &AppModel) -> (BTreeMap<String, String>, BTreeMap<String, PathBuf>) {
    let mut owners = BTreeMap::new();
    let mut inputs = BTreeMap::new();
    if m.target != Target::Cs {
        return (owners, inputs);
    }
    let views = views(m);
    for v in views.iter() {
        let Some(SlotFill::Borrowed { from, item }) = v.slots.get(&SlotKind::Normal) else {
            continue;
        };
        // The owner's id as the engine knows it (`from` is matched case-insensitively in `set_views`).
        let Some(owner) = views.iter().find(|o| same_id(&o.id, from)) else {
            continue;
        };
        owners.insert(v.id.clone(), owner.id.clone());
        if let Some(j) = m.item(item).and_then(|i| i.job.as_ref()) {
            inputs.insert(v.id.clone(), j.input.clone());
        }
    }
    (owners, inputs)
}

pub(super) use crate::sets_doc::first_entries;

/// Entry id → the saved shader choice (M6, `BatchRequest::set_shaders`).
pub fn set_shaders(m: &AppModel) -> BTreeMap<String, SetShader> {
    let entries = m.active_entries();
    let mut out: BTreeMap<String, SetShader> = first_entries(&entries)
        .filter_map(|e| Some((e.id.clone(), e.shader.clone()?)))
        .collect();
    // Note HG (R7): a set with no colour map, mapped to a record whose colour a skin set writes, is skin too. A
    // `shader` the user chose is in `out` already and wins.
    if entries.iter().any(|e| e.txst.is_some()) {
        for id in record_shared_sets(m, &views(m)) {
            out.entry(id).or_insert(Shader::AdvancedSkin.into());
        }
    }
    out
}

/// Note BM: the ids of the sets with a `[sets.cs_txst]` block (sent as `BatchRequest::cs_txst_sets`).
pub fn cs_txst_sets(m: &AppModel) -> BTreeSet<String> {
    let entries = m.active_entries();
    entries
        .iter()
        .filter(|e| e.cs_txst.is_some())
        .map(|e| e.id.clone())
        .collect()
}

pub const GROUP_SLOTS: &str = "This group uses file endings instead of numbered game slots.";
/// The project keeps its Skyrim blocks when a group takes over a set. Only membership,
/// the shader and the output name still apply. Build this before the views, since record
/// fills and borrow chains already need the answer while building them.
#[derive(Clone, Default)]
pub(crate) struct ActiveSets {
    entries: Arc<Vec<SetEntry>>,
    groups: Option<Arc<HashSet<String>>>,
}

impl AppModel {
    fn active_sets(&self) -> ActiveSets {
        // A bulk edit changes sdc.toml once per texture. Output folders (part of ViewKey)
        // would parse it each time, but only the planned sets and saved picks matter here.
        let key = (
            self.items_rev,
            self.inputs_rev,
            self.doc_rev(),
            self.mode_key(),
        );
        if let Some((prev, sets)) = &self.view_cache().borrow().active_sets {
            if *prev == key {
                return sets.clone();
            }
        }
        let sets = self.build_active_sets();
        self.view_cache().borrow_mut().active_sets = Some((key, sets.clone()));
        sets
    }

    fn build_active_sets(&self) -> ActiveSets {
        let entries = self
            .sets_doc
            .as_ref()
            .map(|d| d.entries())
            .unwrap_or_default();
        let mut groups = HashSet::new();
        let root = std::cell::OnceCell::new();
        if self.has_shader_groups() {
            for s in &self.sets {
                if group_pick(s.shader.as_ref(), None).is_some() {
                    let id = set_id(root.get_or_init(|| self.sets_root()), &s.key);
                    groups.insert(fold_id(self.doc_id(&id)));
                }
            }
        }
        for e in entries.iter() {
            if group_pick(None, e.shader.as_ref()).is_some() {
                groups.insert(fold_id(&e.id));
            }
        }
        if groups.is_empty() {
            return ActiveSets {
                entries,
                groups: None,
            };
        }
        let active = entries
            .iter()
            .map(|e| {
                if groups.contains(&fold_id(&e.id)) {
                    SetEntry {
                        id: e.id.clone(),
                        created: e.created,
                        renamed_from: e.renamed_from.clone(),
                        add: e.add.clone(),
                        remove: e.remove.clone(),
                        share: e.share.clone(),
                        shader: e.shader.clone(),
                        output_name: e.output_name.clone(),
                        ..Default::default()
                    }
                } else {
                    e.clone()
                }
            })
            .collect();
        ActiveSets {
            entries: Arc::new(active),
            groups: Some(Arc::new(groups)),
        }
    }

    pub(crate) fn active_entries(&self) -> Arc<Vec<SetEntry>> {
        self.active_sets().entries
    }

    pub(crate) fn skyrim_active(&self, set: &str) -> bool {
        let groups = || self.active_sets().groups;
        let ids = match &self.batch_once {
            Some(batch) => batch.group_ids.get_or_init(groups).clone(),
            None => groups(),
        };
        !ids.is_some_and(|ids| ids.contains(&fold_id(self.doc_id(set))))
    }
}

fn group_pick<'a>(
    planned: Option<&'a ShaderPick>,
    saved: Option<&'a SetShader>,
) -> Option<&'a str> {
    saved
        .into_iter()
        .chain(planned.map(|p| &p.shader))
        .find(|s| s.builtin().is_none())
        .map(SetShader::id)
}

impl AppModel {
    pub(crate) fn group_selected(&self) -> bool {
        self.active_sets().groups.is_some()
            && self
                .resolved_selection()
                .view()
                .is_some_and(|v| v.is_group())
    }
    pub(crate) fn has_target_slots(&self) -> bool {
        self.target_rules
            .as_ref()
            .is_some_and(|r| !r.groups.is_empty() || !r.extras.is_empty())
    }
    pub(crate) fn has_shader_groups(&self) -> bool {
        self.target_rules
            .as_ref()
            .is_some_and(|r| !r.groups.is_empty())
    }
}
/// The Shader dropdown's choices for `target` (after "Auto").
pub fn shader_options(target: Target) -> Vec<SetShader> {
    Shader::available(target)
        .iter()
        .copied()
        .map(SetShader::from)
        .collect()
}

/// Every owned output's explicit path, sorted by its owner's display position: (owner id, key, path relative to
/// the export root). Duplicate paths are kept here; `engine_inputs` drops them and `path_collisions` reports them.
/// A path that fails `check_rel_path` is never a candidate: the engine joins these under the export folder as given.
pub fn output_candidates(m: &AppModel, views: &[SetView]) -> Vec<(String, OutputKey, PathBuf)> {
    // Every view of an id with its position, in display order: the first one is what a linear `find` would give.
    let mut by_id: HashMap<&str, Vec<(usize, &SetView)>> = HashMap::new();
    for (n, v) in views.iter().enumerate() {
        by_id.entry(v.id.as_str()).or_default().push((n, v));
    }
    let pos = |id: &str| by_id.get(id).map_or(usize::MAX, |vs| vs[0].0);
    let mut out = vec![];
    for ((item_key, users), owner) in owners(views) {
        let Some(owner) = owner else { continue };
        let Some(&(_, ov)) = by_id.get(owner.as_str()).and_then(|vs| vs.first()) else {
            continue;
        };
        let Some(prefix) = &ov.prefix else { continue };
        let Some(item) = m.item(&item_key) else {
            continue;
        };
        let Some(slot) = slot_of(item) else { continue };
        let rel = output_rel(prefix, output_suffix(m, item, slot));
        if check_rel_path(&rel.to_string_lossy(), "output path").is_err() {
            continue;
        }
        let key = if item.kind == ItemKind::Packed {
            // The set holding the item (its source set) names a packed output.
            let source = users
                .iter()
                .find(|id| {
                    by_id
                        .get(id.as_str())
                        .is_some_and(|vs| vs.iter().any(|(_, v)| v.holds(slot, &item_key)))
                })
                .cloned()
                .unwrap_or(owner.clone());
            let Some(suffix) = recipe_suffix(item) else {
                continue;
            };
            OutputKey::Packed {
                set: source,
                suffix,
            }
        } else {
            OutputKey::File(item.key.clone())
        };
        out.push((owner, key, rel));
    }
    out.sort_by_key(|(o, _, _)| pos(o));
    out
}

/// The linear `engine_inputs` and `output_candidates` the indexed ones replaced (fast re-plan final fix I1), kept to
/// pin that both give equal results (`model::tests::engine_inputs_equal_the_linear_scan`).
#[cfg(test)]
pub(crate) mod linear {
    use super::*;

    pub(crate) fn engine_inputs(m: &AppModel) -> (Vec<SetEdit>, BTreeMap<OutputKey, PathBuf>) {
        let (edits, _) = super::engine_inputs(m);
        let mut paths = BTreeMap::new();
        let views = views(m);
        let cs = m.target == Target::Cs;
        let mut named = if cs {
            vec![]
        } else {
            output_name_paths(m, &views)
        };
        let record = super::super::txst_map::record_paths(m, &views);
        if !cs && record.is_empty() {
            paths.extend(named);
            return (edits, paths);
        }
        named.retain(|(k, _)| !record.iter().any(|(r, _)| r == k));
        let mut candidates = if cs {
            output_candidates(m, &views)
        } else {
            vec![]
        };
        if cs {
            super::add_stored_names(m, &views, &mut candidates);
        }
        candidates.retain(|(_, k, _)| !record.iter().any(|(r, _)| r == k));
        let explicit = |k: &OutputKey| {
            candidates.iter().any(|(_, c, _)| c == k)
                || named.iter().any(|(c, _)| c == k)
                || record.iter().any(|(c, _)| c == k)
                || m.last_inputs
                    .as_ref()
                    .is_some_and(|l| l.output_paths.contains_key(k))
        };
        let mirrored: BTreeSet<String> = m
            .items
            .iter()
            .filter(|it| it.job.is_some() && !it.job_key.is_empty())
            .filter(|it| {
                let k = item_output_key(&views, it).unwrap_or(OutputKey::File(it.key.clone()));
                !explicit(&k)
            })
            .map(|it| m.export_key(&it.job_key))
            .collect();
        let mut seen = BTreeSet::new();
        let named = named.into_iter().map(|(k, rel)| (String::new(), k, rel));
        for (_, key, rel) in named.chain(candidates) {
            let low = rel.to_string_lossy().replace('\\', "/").to_lowercase();
            if !cs {
                seen.insert(low);
                paths.insert(key, rel);
            } else if !mirrored.contains(&low) && seen.insert(low) {
                paths.insert(key, rel);
            }
        }
        for (key, rel) in record {
            let low = rel.to_string_lossy().replace('\\', "/").to_lowercase();
            if !mirrored.contains(&low) && seen.insert(low) {
                paths.insert(key, rel);
            }
        }
        (edits, paths)
    }

    pub(crate) fn output_candidates(
        m: &AppModel,
        views: &[SetView],
    ) -> Vec<(String, OutputKey, PathBuf)> {
        let pos = |id: &str| views.iter().position(|v| v.id == id).unwrap_or(usize::MAX);
        let mut out = vec![];
        for ((item_key, users), owner) in owners(views) {
            let Some(owner) = owner else { continue };
            let Some(ov) = views.iter().find(|v| v.id == owner) else {
                continue;
            };
            let Some(prefix) = &ov.prefix else { continue };
            let Some(item) = m.item(&item_key) else {
                continue;
            };
            let Some(slot) = slot_of(item) else { continue };
            let rel = output_rel(prefix, output_suffix(m, item, slot));
            if check_rel_path(&rel.to_string_lossy(), "output path").is_err() {
                continue;
            }
            let key = if item.kind == ItemKind::Packed {
                let source = users
                    .iter()
                    .find(|id| {
                        views
                            .iter()
                            .any(|v| &v.id == *id && v.holds(slot, &item_key))
                    })
                    .cloned()
                    .unwrap_or(owner.clone());
                let Some(suffix) = recipe_suffix(item) else {
                    continue;
                };
                OutputKey::Packed {
                    set: source,
                    suffix,
                }
            } else {
                OutputKey::File(item.key.clone())
            };
            out.push((owner, key, rel));
        }
        out.sort_by_key(|(o, _, _)| pos(o));
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropChoice {
    Move,
    Share,
    Duplicate,
}

impl DropChoice {
    pub(crate) fn offered(kind: Option<ItemKind>) -> &'static [Self] {
        if kind == Some(ItemKind::Helper) {
            &[Self::Move, Self::Share]
        } else {
            &[Self::Move, Self::Share, Self::Duplicate]
        }
    }

    /// Item-only refusals for slot drops. A raw helper shared as a file bypasses the slot.
    pub(crate) fn slot_refusal(
        self,
        kind: Option<ItemKind>,
        slot: Option<SlotKind>,
    ) -> Option<&'static str> {
        match self {
            Self::Move if kind == Some(ItemKind::Packed) => Some(PACKED_MOVE),
            Self::Duplicate if kind == Some(ItemKind::Packed) => Some(PACKED_DUPLICATE),
            Self::Duplicate if kind == Some(ItemKind::Helper) => Some(HELPER_DUPLICATE),
            Self::Share if slot.is_none() && kind == Some(ItemKind::Helper) =>
                Some("Only a raw helper can be shared as a file."),
            Self::Share if slot.is_none() =>
                Some("only a finished texture can be shared; duplicate the source to use it in two sets"),
            // A borrow is a PGPatcher slot (`borrow.slotN`): the XPMF maps have none.
            Self::Share if matches!(slot, Some(SlotKind::Group(..) | SlotKind::Extra(_))) => Some(GROUP_SLOTS),
            Self::Share if slot.is_some_and(|s| s.slot_number().is_none()) =>
                Some("Projected noise and Detail normal can't be shared between sets; duplicate the texture instead"),
            _ => None,
        }
    }
}

/// Note HH5: a helper with a raw-map role, which a set can read without owning it (a `share` line).
pub(crate) fn is_shareable_helper(item: &TextureItem) -> bool {
    item.kind == ItemKind::Helper
        && item
            .helper
            .as_ref()
            .is_some_and(|h| matches!(h.role, engine::helper::HelperRole::Raw(_)))
}

/// Note JW6: the edit or confirmation that follows a successful drop precheck.
enum DropPlan {
    ShareHelper(SetView),
    Slot {
        target: SetView,
        slot: Option<SlotKind>,
        existing: Option<SlotFill>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropOutcome {
    Joined,
    AskReplace { kind: SlotKind, existing: SlotFill },
    AskChoice { from: String },
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotCommand {
    FromSet,
    Path(String),
    /// Note RG: the file item `0` (its key) writes, and wherever it is written later.
    Link(String),
    Clear,
    /// The editor row's **Unlink** and **Use this file** (ruling 3b-W1): removes the stored `slotN` (a link, a typed
    /// path or `""`) and nothing else, so what is under it (an own or shared file, a record's, or nothing) fills the
    /// slot again. A borrow line stays, and no set sharing through this one is retargeted.
    RemoveSlotKey,
}

pub(super) const READ_ONLY: &str = "sdc-project.toml is read-only";
/// Note JW5: why a helper is never duplicated (a helper is shared as the file itself, Note HH5).
pub const HELPER_DUPLICATE: &str = "a helper cannot be duplicated; share it instead";
const PACKED_MOVE: &str =
    "a packed map follows its raw maps; move those, or share the finished map";
const PACKED_REMOVE: &str = "a packed map follows its raw maps; remove those instead";
const PACKED_DUPLICATE: &str =
    "A packed map cannot be duplicated. Share its finished output or move its raw maps.";
const SHARED_SOURCE_CHANGED: &str = "The shared source changed. Drag the chip again.";
const DESTINATION_SLOT_CHANGED: &str = "The destination slot changed. Drag the chip again.";
/// The `missing` line of an `[[sets]]` entry whose files have all gone.
const NO_FILES_LEFT: &str = "no texture of this set is left in the folder";

/// Match-related keys change output paths, so editing them re-plans (DECISIONS P7).
fn replans(key: &str) -> bool {
    key.starts_with("match") || key == "path_contains" || key == "rename"
}

/// The game slot a settings key commands (`slot1` to `slot8`).
fn game_slot_key(key: &str) -> Option<u8> {
    let n = key.strip_prefix("slot")?.parse().ok()?;
    (1..=LAST_GAME_SLOT).contains(&n).then_some(n)
}

/// F3a Task 8: why a locked slot refuses a slot command or a bulk edit.
pub const SLOT_LOCKED: &str = "slot locked";

/// Why `slot` of `v` takes no change: it is locked (F3a Task 8).
pub(super) fn lock_refusal(v: &SetView, slot: Option<SlotKind>) -> Result<(), String> {
    if let Some(k @ SlotKind::Extra(_)) = slot.filter(|k| v.locked(*k)) {
        return Err(format!(
            "{} of {} is locked. Unlock it first.",
            v.slot_label(k),
            v.id
        ));
    }
    match slot.and_then(SlotKind::slot_number) {
        Some(n) if v.locks.contains(&n) => {
            Err(format!("slot {n} of {} is locked; unlock it first", v.id))
        }
        _ => Ok(()),
    }
}

/// Why `item` cannot leave `v`, its set: it fills a locked slot there.
fn leaves_locked_slot(v: &SetView, item: &str) -> Result<(), String> {
    let own = |f: &SlotFill| matches!(f, SlotFill::Own { item: i } if i == item);
    let slot = v.slots.iter().find(|(_, f)| own(f)).map(|(k, _)| *k);
    lock_refusal(v, slot)
}

/// A type pick knows the incoming kind before the plan can supply the new file (TE3).
fn share_slot_allowed(target: &SetView, kind: SlotKind) -> Result<(), String> {
    if target.shared && !kind.shared_skin_map() {
        return Err(format!(
            "{} is a shared skin set and has no {} slot",
            target.id,
            kind.label()
        ));
    }
    if matches!(kind, SlotKind::SkinWet | SlotKind::SkinDetail) && !(target.skin || target.shared) {
        return Err(format!(
            "{} is not an Advanced skin set; only those use a wet or detail map",
            target.id
        ));
    }
    if let Some(why) = target.slots.keys().find_map(|&k| slot_conflict(&[k], kind)) {
        return Err(why);
    }
    lock_refusal(target, Some(kind))
}

/// Why an edit that reads the plan is off when the last plan failed and none runs.
pub const PLAN_AGAIN: &str = "The plan must run again first.";
const CHAIN_WAIT: &str =
    "Another set shares this slot through yours. Undo the last change or fix the planning error, then try again.";
/// Why an edit that reads the plan is off while a plan or a scan-database read is out.
const STILL_PLANNING: &str = "Tessalith is still planning. Try again in a moment.";

/// Whether a slot command was refused with `why` only because the plan was not there yet (Note RG4).
pub fn is_plan_wait(why: &str) -> bool {
    [STILL_PLANNING, PLAN_AGAIN, CHAIN_WAIT].contains(&why)
}

/// Note RG4: why a slot takes no file of the project.
const NO_SLOT_LINKS: &str = "This set's slot_links in sdc-project.toml is not a table, so the slot could not follow the file. Remove that line first.";

/// The view whose members list `item` (`AppModel::set_of_item`'s lookup, borrowed).
fn view_with_member<'a>(views: &'a [SetView], item: &str) -> Option<&'a SetView> {
    views.iter().find(|v| v.members.iter().any(|k| k == item))
}

/// Note JN4 (B2-3): the sets a Delete set or a Remove from set leaves with an empty shared slot, listed before the
/// edit (B2-9).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LostShares {
    /// The sets' ids, in display order.
    pub sets: Vec<String>,
    /// The file names (`TextureItem::name`) they shared, sorted.
    pub files: Vec<String>,
    /// The same files' item keys, sorted.
    pub keys: Vec<String>,
    /// How many (set, slot) pairs go empty.
    pub slots: usize,
}

/// Note TE3: a share that follows its file to another slot number.
pub(super) struct SlotFollow {
    pub lender: String,
    pub from: u8,
    pub to: u8,
    pub sets: Vec<String>,
}

pub(super) struct ShareSnapshot {
    entries: Arc<Vec<SetEntry>>,
    first: HashMap<String, usize>,
    shares: Vec<SharedNow>,
}

fn share_entries(entries: &[SetEntry]) -> HashMap<String, usize> {
    let mut first = HashMap::with_capacity(entries.len());
    for (i, e) in entries.iter().enumerate() {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::ShareProbes);
        first.entry(fold_id(&e.id)).or_insert(i);
    }
    first
}

/// Note TE4: a share line that read a file.
pub(super) struct SharedNow {
    set: String,
    slot: u8,
    line: String,
    item: String,
    input: PathBuf,
    name: String,
}

/// Note JN5 (B2-6, B2-7): a shared file that leaves its set for the first set sharing it that can take it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Handoff {
    /// The file's item key.
    pub file: String,
    /// Its file name, for the toast.
    pub name: String,
    /// The set it leaves, and its slot number there.
    pub lender: String,
    pub slot: u8,
    /// The set that takes it.
    pub heir: String,
    /// How many other sets share it from the heir afterwards: every other entry in `sdc-project.toml` whose line
    /// named the lender for slot `n`, the skipped ones included. Counted from the entries, NOT the views: a set
    /// whose files are all in no set has no view (`all_no_set`, `card_hidden`) yet its line is rewritten too.
    pub others: usize,
}

/// What `delete_counted` did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Deleted {
    /// How many textures went to no set.
    pub moved: usize,
    pub lost: LostShares,
    /// The files handed to a sharing set, in slot order (Note JN5).
    pub handoffs: Vec<Handoff>,
}

/// Note JN5: the toast sentence for one hand-over.
fn handoff_text(h: &Handoff) -> String {
    let (name, heir) = (&h.name, &h.heir);
    match h.others {
        0 => format!("{name} went to {heir}, which shared it."),
        1 => {
            format!("{name} went to {heir}, which shared it; 1 other set now shares it from there.")
        }
        k => format!(
            "{name} went to {heir}, which shared it; {k} other sets now share it from there."
        ),
    }
}

/// Note JN4: "a", "a and b", "a, b and c", or "a, b, c and 2 more" (at most three names).
fn list_ids(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        [a, b, c, rest @ ..] => format!("{a}, {b}, {c} and {} more", rest.len()),
    }
}

/// Note JN4 (B2-3): the sentence that names the sets left with an empty shared slot; `None` when `lost.sets` is
/// empty. `what` is "it" for Remove from set, and `list_ids(&lost.files)` for Delete set.
fn lost_share_text(lost: &LostShares, what: &str) -> Option<String> {
    let (who, tail) = match lost.sets.as_slice() {
        [] => return None,
        [one] => (one.clone(), ".".to_string()),
        all => (
            format!("{} sets", all.len()),
            format!(": {}.", list_ids(all)),
        ),
    };
    let place = if lost.slots == 1 {
        "that slot is empty now"
    } else {
        "those slots are empty now"
    };
    Some(format!("{who} shared {what}; {place}{tail}"))
}

/// Note DW3: the items in a locked slot of their own set (`BatchRequest::pinned_files`); a borrowing set's lock is
/// left out, so it never changes the owner's reading.
pub fn pinned_files(m: &AppModel) -> BTreeSet<String> {
    locked_items(m)
        .into_iter()
        .filter(|(_, why)| why == SLOT_LOCKED)
        .map(|(k, _)| k)
        .collect()
}

#[cfg(test)]
thread_local! {
    pub(super) static LOCK_MAP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The items filling a locked slot of any set (F3a Task 8), with the reason bulk edits skip them: "slot locked" in
/// the set that owns the texture, else "slot locked in <set>" for a set borrowing it. The own lock wins.
pub fn locked_items(m: &AppModel) -> BTreeMap<String, String> {
    #[cfg(test)]
    LOCK_MAP_BUILDS.set(LOCK_MAP_BUILDS.get() + 1);
    let mut out = BTreeMap::new();
    for v in views(m).iter() {
        for (k, f) in &v.slots {
            if !v.locked(*k) {
                continue;
            }
            match f {
                SlotFill::Own { item } => {
                    out.insert(item.clone(), SLOT_LOCKED.to_string());
                }
                SlotFill::Borrowed { item, .. } => {
                    out.entry(item.clone())
                        .or_insert_with(|| format!("{SLOT_LOCKED} in {}", v.id));
                }
                SlotFill::Empty => {}
            }
        }
    }
    out
}

/// What `slot_gives_of` says for a slot the set has no file for.
pub const NOTHING: &str = "nothing";

/// The set's own file names at slot `n`, or "nothing".
pub fn slot_gives_of(m: &AppModel, v: &SetView, n: u8) -> String {
    let names: Vec<String> = SlotKind::ALL
        .iter()
        .filter(|s| s.slot_number() == Some(n))
        .filter_map(|s| match v.slots.get(s)? {
            SlotFill::Own { item } => m.item(item).map(|i| i.name.clone()),
            _ => None,
        })
        .collect();
    if names.is_empty() {
        NOTHING.into()
    } else {
        names.join(", ")
    }
}

/// Why a member outside a `textures` folder cannot be linked (F3a Task 8).
pub const NO_GAME_PATH: &str = "no game path (not under a textures folder)";

/// Ruling 3b-F21: why a From another set row is off while a plan or a scan-database read runs (`AppModel::pick_waits`).
pub const PICK_PLANNING: &str = "Planning: pick a file once the plan has finished";
/// Ruling 3b-F25: why a From another set row is off when no plan runs but the plan on screen is out of date or failed
/// (`AppModel::pick_waits`). A proposed string, for the owner to word.
pub const PICK_PLAN_AGAIN: &str =
    "The plan must run again first: pick a file once a new plan has finished";

/// F3a Task 8: the path the game loads `item`'s output from, in the form Path… stores (relative to Data\,
/// backslashes, `.dds`): the game path of its settled job (`projected_slot`). Ruling 3b-F21: only on a settled
/// plan (`AppModel::pick_waits` says why not), and never a path a pending edit asks for. A member whose output is under
/// no `textures` folder has none.
pub fn member_game_path(m: &AppModel, item: &str) -> Result<String, String> {
    if let Some(why) = m.pick_waits() {
        return Err(why.into());
    }
    let it = m.item(item).ok_or_else(|| format!("no texture {item}"))?;
    let key = item_output_key(&views(m), it);
    member_game_path_in(m, &output_roots(m), it, key.as_ref())
}

/// `member_game_path` over the folders the caller read once per call (`output_roots`, rulings 3b-F14 and 3b-F21),
/// on a settled plan. A member outside the plan's game locations keeps its disabled reason.
pub(crate) fn member_game_path_in(
    m: &AppModel,
    roots: &[PathBuf; 2],
    it: &TextureItem,
    key: Option<&OutputKey>,
) -> Result<String, String> {
    if !writes_own_output(it) || it.job_key.is_empty() {
        return Err(format!("{} writes no output", it.name));
    }
    projected_slot(m, roots, it, key).ok_or_else(|| NO_GAME_PATH.into())
}

/// F45: the landed plan supplies the game directory. Engine renames affect only the final filename.
pub(crate) fn projected_slot(
    m: &AppModel,
    roots: &[PathBuf; 2],
    it: &TextureItem,
    key: Option<&OutputKey>,
) -> Option<String> {
    #[cfg(feature = "test-hooks")]
    SLOT_PATHS.with(|c| c.set(c.get() + 1));
    let job = it
        .job
        .as_ref()
        .filter(|_| it.shader_map() && writes_own_output(it))?;
    if it.job_key.is_empty() {
        return None;
    }
    projected_job_slot(m, roots, &job.output, &job.game_path, key)
}

pub(super) fn projected_job_slot(
    m: &AppModel,
    roots: &[PathBuf; 2],
    output: &Path,
    game_path: &str,
    key: Option<&OutputKey>,
) -> Option<String> {
    if !roots.iter().any(|root| output.starts_with(root)) {
        return None;
    }
    let game = key
        .and_then(|k| m.slot_paths.get(k))
        .map(PathBuf::as_path)
        .unwrap_or_else(|| Path::new(game_path));
    let mut path: PathBuf = game
        .components()
        .filter(|c| *c != std::path::Component::CurDir)
        .collect();
    if !path
        .components()
        .next()?
        .as_os_str()
        .eq_ignore_ascii_case("textures")
    {
        return None;
    }
    path.set_file_name(output.file_name()?);
    Some(path.to_string_lossy().replace('/', "\\"))
}

/// The game path a member's export writes (wave 2 #4, Note R9): the folder of `game_path` and the file name of
/// `output`, as the engine's `colour_mesh_key` and `gras_key` take them (`leaf_normal.png` writes `leaf_n.dds`).
/// `/`-separated.
pub(crate) fn written_game_path(job: &engine::policy::ResolvedJob) -> String {
    let name = job.output.file_name().unwrap_or_default().to_string_lossy();
    match job.game_path.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/{name}"),
        None => name.into_owned(),
    }
}

/// Sharing adds no member to keep an automatic set alive after Replace.
fn share_keeps_member(target: &SetView, existing: Option<&SlotFill>) -> Result<(), String> {
    if matches!(existing, Some(SlotFill::Own { .. }))
        && target.members.len() == 1
        && !target.created
    {
        return Err(format!(
            "{} would have no texture of its own left; move another texture in first",
            target.id
        ));
    }
    Ok(())
}

/// Empty `slot` of set `id` in the document: its own occupant leaves the set, a borrow is dropped. Part of a replace.
fn clear_slot(s: &mut SetsDoc, id: &str, slot: Option<SlotKind>, existing: &Option<SlotFill>) {
    match existing {
        Some(SlotFill::Own { item }) => s.remove_member(id, item),
        Some(SlotFill::Borrowed { .. }) => {
            if let Some(n) = slot.and_then(SlotKind::slot_number) {
                s.set_borrow(id, n, None);
            }
        }
        _ => {}
    }
}

/// A set that may take files (a drop, a hand-over: Note JN5): it still has files, or the user created it.
fn takes_files(v: &SetView) -> bool {
    !v.key.is_empty() || v.created
}

/// Note JN5: hand-over `h` in the document. The heir takes the file; the lender's own line for that slot, when it
/// names the lender itself, goes (the lender would share back the file it gave away: t5 Minor 5); the sets sharing
/// the slot from the lender share it from the heir.
fn hand_over(s: &mut SetsDoc, h: &Handoff) {
    s.add_member(&h.heir, &h.file);
    // Fresh: a `SetsDoc` mutator that changes the entries bumps the revision (`delete_set` does). On Delete set the
    // lender's entry is gone already, so nothing is written for it (`set_borrow` would make the entry again).
    let self_line = s.entries().iter().any(|e| {
        same_id(&e.id, &h.lender) && e.borrow.get(&h.slot).is_some_and(|f| same_id(f, &h.lender))
    });
    if self_line {
        s.set_borrow(&h.lender, h.slot, None);
    }
    s.retarget_slot_borrows(&h.lender, h.slot, &h.heir);
}

/// The two forms a `[files]`-style key is compared with (Note N2): `rel` lower-cased, and that without the last
/// extension of its file name when a stem is left. `engine::overrides::KeyForms` keeps its fields private, so this
/// uses one GUI copy for no-set, member and shared-alpha lookups; `is_no_set_agrees_with_the_engine_rule` holds the two together.
pub(super) fn key_forms(rel: &str) -> (String, Option<String>) {
    let full = rel.to_lowercase();
    let (dir, name) = full.rsplit_once('/').unwrap_or(("", full.as_str()));
    let stem = match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => Some(if dir.is_empty() {
            stem.to_string()
        } else {
            format!("{dir}/{stem}")
        }),
        _ => None,
    };
    (full, stem)
}

impl AppModel {
    /// Note HF1: the texture `item_key` is in no set (`[project] no_set`): not on a card, written nowhere, its
    /// warnings and questions counted by nothing.
    pub fn is_no_set(&self, item_key: &str) -> bool {
        let Some(d) = &self.sets_doc else {
            return false;
        };
        let keys = d.no_set_lowered();
        if keys.is_empty() {
            return false;
        }
        let (full, stem) = key_forms(item_key);
        keys.contains(&full) || stem.is_some_and(|s| keys.contains(&s))
    }

    /// The plan's set keys whose files are all in no set, per view key.
    pub(super) fn no_set_sets(&self) -> Arc<HashSet<String>> {
        super::cached(
            self,
            |c| c.no_set_sets.clone(),
            |c, v| c.no_set_sets = Some(v),
            || {
                Arc::new(
                    self.sets
                        .iter()
                        .filter(|s| all_no_set(self, s))
                        .map(|s| s.key.clone())
                        .collect(),
                )
            },
        )
    }

    /// Notes HF1, HF9: whether set `set_key` takes part in the run: false for a no-set texture's set; with an export
    /// scope, true only for its sets; otherwise false for an excluded group's sets. Every gate and count that reads a
    /// texture's questions or files asks this.
    pub fn in_run(&self, set_key: &str) -> bool {
        self.in_run_of(set_key, self.export_scope())
    }

    /// `in_run` for a run of `scope` (`None`: the whole project), whatever scope is set.
    pub(super) fn in_run_of(
        &self,
        set_key: &str,
        scope: Option<&super::export_scope::ExportScope>,
    ) -> bool {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::RunAsks);
        if self.no_set_sets().contains(set_key) {
            return false;
        }
        match scope {
            Some(s) => s.keys.contains(set_key),
            None => !self.excluded_sets().contains(set_key),
        }
    }

    /// Note HF1: whether `item`'s questions, warnings and file count: it is not in no set and its set is in the run.
    pub fn item_in_run(&self, item: &TextureItem) -> bool {
        !self.is_no_set(&item.key) && item.set_key.as_deref().is_none_or(|k| self.in_run(k))
    }

    /// The view of `set` for an edit. The read-only refusal comes before the missing-set one.
    fn editable_view(&self, set: &str) -> Result<SetView, String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        self.view_of(set).ok_or_else(|| format!("no set {set}"))
    }

    pub(super) fn view_of(&self, id: &str) -> Option<SetView> {
        views(self).iter().find(|v| same_id(&v.id, id)).cloned()
    }

    /// Tests: `set_of_item` (the lookup stays private).
    #[cfg(feature = "test-hooks")]
    pub fn set_of_item_probe(&self, item: &str) -> Option<SetView> {
        self.set_of_item(item)
    }

    /// The one check from a texture to its set: a no-set texture has none, because its set has no view.
    pub(crate) fn set_of_item(&self, item: &str) -> Option<SetView> {
        view_with_member(&views(self), item).cloned()
    }

    /// Whether the set edits are taken: `project_editable`, and no set's new id waits for its plan (`renaming`).
    pub(crate) fn sets_editable(&self) -> bool {
        self.renaming().is_none() && self.project_editable()
    }

    /// Whether the project settings saved at once are taken: not while either project file is read-only (Note PV:
    /// nothing is planned or saved while `sdc.toml` can't be used).
    pub(super) fn project_editable(&self) -> bool {
        !self.toml_unusable() && self.sets_doc.as_ref().is_some_and(|d| !d.read_only())
    }

    /// Whether slot `n` of set `set` is locked (F3a Task 8).
    pub fn slot_locked(&self, set: &str, n: u8) -> bool {
        views(self)
            .iter()
            .any(|v| same_id(&v.id, set) && v.locks.contains(&n))
    }

    pub fn set_extra_lock(&mut self, set: &str, index: usize, on: bool) -> Result<(), String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        let v = self.view_of(set).ok_or_else(|| format!("no set {set}"))?;
        let suffix = v
            .group_suffix(SlotKind::Extra(index))
            .ok_or("The extra map is no longer in the set.")?
            .to_owned();
        let id = v.id;
        let label = if on { "Lock" } else { "Unlock" };
        self.edit_docs(
            &format!("{label} {suffix} of {id}"),
            None,
            true,
            move |_, d| d.set_extra_lock(&id, &suffix, on),
        );
        Ok(())
    }

    /// Lock (or unlock) slot `n` of set `set`, as one step (F3a Task 8), re-planned: the engine reads the pinned
    /// files (Note DW).
    pub fn set_slot_lock(&mut self, set: &str, n: u8, on: bool) -> Result<(), String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        // sdc's pin covers the skin `_wet` and `_detail_n` (9, 10) too.
        if !(1..=LAST_SLOT).contains(&n) {
            return Err(format!("slot{n}: there are slots 1 to {LAST_SLOT}"));
        }
        let id = self.view_of(set).ok_or_else(|| format!("no set {set}"))?.id;
        if !self.skyrim_active(set) {
            return Err(GROUP_SLOTS.into());
        }
        let label = if on { "Lock" } else { "Unlock" };
        self.edit_docs(
            &format!("{label} slot {n} of {id}"),
            None,
            true,
            move |_, d| d.set_lock(&id, n, on),
        );
        Ok(())
    }

    /// Drop the borrow of slot `n` (9 or 10: the skin `_wet` and `_detail_n`, which no slot command clears) of set `set`.
    /// Refused on a pinned slot and a read-only `sdc-project.toml`; writes no PGPatcher setting.
    pub fn clear_slot_borrow(&mut self, set: &str, n: u8) -> Result<(), String> {
        let v = self.editable_view(set)?;
        if n <= LAST_GAME_SLOT || n > LAST_SLOT {
            return Err(format!("slot{n} is cleared by its slot command"));
        }
        if v.locks.contains(&n) {
            return Err(SLOT_LOCKED.into());
        }
        // Before `borrows_slot`: a line can look dead until the plan lands.
        if self.borrow_line(&v.id, n).is_some() {
            self.line_wait()?;
        }
        if !v.borrows_slot(n) {
            return Err(format!("slot {n} of {} borrows nothing", v.id));
        }
        self.clear_borrow(v, n)
    }

    fn clear_borrow(&mut self, v: SetView, n: u8) -> Result<(), String> {
        // Note HG: a record fill is turned off; there is no borrow line to drop.
        let fill = v.filled.contains_key(&n);
        let to = if fill { None } else { self.passed_on(&v, n)? };
        let id = v.id;
        self.edit_docs(
            &format!("Clear slot {n} of {id}"),
            None,
            true,
            move |_, s| {
                if fill {
                    s.set_no_fill(&id, n, true);
                } else {
                    s.set_borrow(&id, n, None);
                    // Only a game slot can also have a PGPatcher command.
                    if n <= LAST_GAME_SLOT {
                        s.set_value(&id, &format!("slot{n}"), None);
                    }
                    // Note JN4 (B2-12): a line that passed a chain on passes its sharing sets on, in this step.
                    if let Some(x) = &to {
                        s.retarget_slot_borrows(&id, n, x);
                    }
                }
            },
        );
        Ok(())
    }

    /// Note HG: turn slot `n`'s record fill of set `set` back on (the `no_fill` key removed), re-planned. Refused on a
    /// pinned slot, a read-only `sdc-project.toml`, and a slot whose fill is not off.
    pub fn restore_fill(&mut self, set: &str, n: u8) -> Result<(), String> {
        let v = self.editable_view(set)?;
        if v.locks.contains(&n) {
            return Err(SLOT_LOCKED.into());
        }
        if !v.fill_off.contains_key(&n) {
            return Err(format!("slot {n} of {} is not turned off", v.id));
        }
        let id = v.id;
        self.edit_docs(
            &format!("Use slot {n} from the record"),
            None,
            true,
            move |_, d| d.set_no_fill(&id, n, false),
        );
        Ok(())
    }

    /// Note AN: turn slot `n`'s PGPatcher lock key of set `set` on (`true`) or off (the key removed), as one step.
    pub fn set_pgp_lock(&mut self, set: &str, n: u8, on: bool) -> Result<(), String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        let key = crate::pgp::prefix::lock_key(n)
            .ok_or_else(|| format!("slot{n} has no PGPatcher lock that keeps its texture"))?;
        let id = self.view_of(set).ok_or_else(|| format!("no set {set}"))?.id;
        self.set_json_value(&id, key, on.then_some(Value::Bool(true)));
        Ok(())
    }

    /// Why `item` cannot leave its set: it fills a locked slot there (F3a Task 8).
    pub(crate) fn leaves_locked(&self, item: &str) -> Result<(), String> {
        #[cfg(feature = "test-hooks")]
        LOCK_SEARCHES.with(|c| c.set(c.get() + 1));
        // Borrowed from the cached views, not cloned: this runs per drawn row per frame.
        let views = views(self);
        view_with_member(&views, item).map_or(Ok(()), |v| leaves_locked_slot(v, item))
    }

    /// Note JN2 (B2-1): the slot `item` lends, as (its set's id, slot number `n`): a borrow of slot `n` from that set
    /// resolves to `item`. That is, among the set's own fills (the map `own` gives `entry_view`: `base_view`'s slots,
    /// before any borrow), `item` is the first `SlotFill::Own`, in `SlotKind` order, whose kind has slot number `n`:
    /// the same rule as `entry_view`'s hit. `None` for a no-set texture, a second file of a kind, the second kind of
    /// slot 3 or 7, a helper or packing source with no slot, or a slot with no number (Projected noise, Detail normal).
    /// `None` too when the set's own borrow line for slot `n` resolves: the set lends that file, not its own (NS15).
    /// Reads the last plan, so the edit asks `share_wait` first.
    pub(crate) fn lent_slot(&self, item: &str) -> Option<(String, u8)> {
        self.first_own(item)
            .filter(|(v, n)| !v.borrows_slot(*n))
            .map(|(v, n)| (v.id, n))
    }

    /// TE2. A packed item can disappear while its source is still on disk. A target that lends
    /// another set's pack cannot take over the shares, so name the sets that will lose theirs.
    fn move_shares(
        &self,
        item: &str,
        target: Option<&SetView>,
    ) -> (Vec<(String, u8)>, Option<String>) {
        let mut lent: Vec<_> = self.lent_slot(item).into_iter().collect();
        let Some(v) = self.set_of_item(item) else {
            return (lent, None);
        };
        let mut blocked = vec![];
        for p in v.members.iter().filter(|p| self.last_raw_map_of(item, p)) {
            let Some((lender, n)) = self.lent_slot(p) else {
                continue;
            };
            // A direct borrower becomes the owner. Retargeting drops its line, but a
            // chain back to the lender would turn into a cycle.
            if target.is_some_and(|v| {
                v.borrows_slot(n)
                    && !self
                        .borrow_line(&v.id, n)
                        .is_some_and(|src| same_id(&src, &lender))
            }) {
                blocked.push(p.clone());
            } else {
                lent.push((lender, n));
            }
        }
        let message = if blocked.is_empty() {
            None
        } else {
            let lost = self.sets_sharing(&blocked, &blocked, &v.id);
            lost_share_text(&lost, &list_ids(&lost.files))
        };
        (lent, message)
    }

    /// Note TE3: where the sharing sets of `item` go when the type `new` gives it another slot number: the lender, the
    /// old and the new number, and the sets that can take the new one. `None` when the place is not certain.
    pub(super) fn slot_follow(&self, item: &str, new: Option<Subtype>) -> Option<SlotFollow> {
        let kind = slot_kind(new?)?;
        let to = kind.slot_number()?;
        let entries = self.active_entries();
        // A bulk change asks for every file it types: nothing is built where no set shares, and the views are the
        // batch's own, not one build per file.
        if entries.iter().all(|e| e.borrow.is_empty()) {
            return None;
        }
        self.landed_wait().ok()?;
        let index = self.view_index();
        let lv = index.of_member(item)?;
        if lv.is_group() {
            return None;
        }
        let own = own_fills(self, &lv.members);
        let from = own
            .iter()
            .find(|(_, f)| matches!(f, SlotFill::Own { item: i } if i == item))
            .and_then(|(k, _)| k.slot_number())?;
        // As `lent_slot`: the set's first file of that number, unless its own line lends another (NS15).
        if own_in_slot(&own, from)?.1 != item || lv.borrows_slot(from) {
            return None;
        }
        let in_pick = |k: &String| {
            self.batch_once
                .as_ref()
                .is_some_and(|b| b.type_picks.contains(k))
        };
        let slot = |k: &String| {
            self.item(k)
                .and_then(slot_of)
                .and_then(SlotKind::slot_number)
        };
        if to == from
            || lv.borrows_slot(to)
            || lv
                .members
                .iter()
                .any(|k| k != item && (in_pick(k) || slot(k).is_some_and(|n| n == from || n == to)))
        {
            return None;
        }
        let lender = lv.id.clone();
        let candidates: HashMap<_, _> = first_entries(&entries)
            .filter(|e| !same_id(&e.id, &lender) && !e.borrow.contains_key(&to))
            .filter(|e| e.borrow.get(&from).is_some_and(|x| same_id(x, &lender)))
            .map(|e| (fold_id(&e.id), &e.id))
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let sets: Vec<String> = index
            .views
            .iter()
            .filter_map(|v| {
                let id = candidates.get(&fold_id(&v.id))?;
                if v.locks.contains(&from) || v.members.iter().any(in_pick) || !takes_files(v) {
                    return None;
                }
                share_slot_allowed(v, kind).ok()?;
                matches!(
                    self.borrow_destination(v, kind, item, &lender, new),
                    Ok(SlotShown::Empty)
                )
                .then(|| (*id).clone())
            })
            .collect();
        (!sets.is_empty()).then_some(SlotFollow {
            lender,
            from,
            to,
            sets,
        })
    }

    /// Exercise both sides of a landing against an unchanged plan for the allocation counter.
    #[cfg(feature = "test-hooks")]
    pub fn check_landed_shares(&mut self) -> usize {
        let before = self.shares_now();
        let count = before.as_ref().map_or(0, |b| b.shares.len());
        self.note_vanished_shares(before);
        count
    }

    /// Both ends follow the same simultaneous moves as the cards, even while the file is unreadable.
    pub(super) fn map_share_ids(&mut self, to: impl Fn(&str) -> String) {
        let landed = self.landed_shares.iter_mut().flat_map(|b| &mut b.shares);
        for s in landed.chain(&mut self.uncertain_shares) {
            s.set = to(&s.set);
            s.line = to(&s.line);
        }
    }

    /// Before a landing, new share lines can still see the previous plan's items (VA2).
    pub(super) fn shares_landed(&mut self) {
        if self.toml_unusable() || self.sets_doc.as_ref().is_some_and(SetsDoc::read_only) {
            return;
        }
        let now = self.shares_now();
        let before = std::mem::replace(&mut self.landed_shares, now);
        self.note_vanished_shares(before);
    }

    /// Note TE4: the explicit shares that read a file now, for `note_vanished_shares` once a plan has landed.
    fn shares_now(&self) -> Option<ShareSnapshot> {
        let entries = self.active_entries();
        if entries.iter().all(|e| e.borrow.is_empty()) {
            return None;
        }
        let first = share_entries(&entries);
        let mut shares = vec![];
        for v in views(self).iter() {
            let id = fold_id(&v.id);
            let Some(&i) = first.get(&id) else { continue };
            let e = &entries[i];
            for (k, f) in &v.slots {
                let (SlotFill::Borrowed { item, .. }, Some(n)) = (f, k.slot_number()) else {
                    continue;
                };
                let (Some(line), Some(i)) = (e.borrow.get(&n), self.item(item)) else {
                    continue;
                };
                shares.push(SharedNow {
                    set: id.clone(),
                    slot: n,
                    line: line.clone(),
                    item: item.clone(),
                    input: i.input.clone(),
                    name: i.name.clone(),
                });
            }
        }
        Some(ShareSnapshot {
            entries,
            first,
            shares,
        })
    }

    /// Note TE4: names the sets whose share of `before` the landed plan left empty while their line stayed: the file is
    /// gone from disk, or has another slot or none. A file that can't be asked about is not called gone.
    // shortcut: there is no loss message for a file removed between sessions. Only an external change while
    // closed can miss the comparison. The line stays and its card shows a red ? when visible. Problems lists
    // the missing share only for sets in the run. Persist share evidence if a user misses such a loss.
    fn note_vanished_shares(&mut self, before: Option<ShareSnapshot>) {
        let (Some(before), Some(_)) = (before, &self.sets_doc) else {
            self.uncertain_shares.clear();
            return;
        };
        if before.shares.is_empty() && self.uncertain_shares.is_empty() {
            return;
        }
        let entries = self.active_entries();
        let first = if Arc::ptr_eq(&before.entries, &entries) {
            before.first
        } else {
            share_entries(&entries)
        };
        let views = views(self);
        let mut cards = HashMap::with_capacity(views.len());
        for v in views.iter() {
            cards.entry(fold_id(&v.id)).or_insert(v);
        }
        let mut lost = LostShares::default();
        let mut named = HashSet::new();
        let pending = std::mem::take(&mut self.uncertain_shares);
        for s in before.shares.into_iter().chain(pending) {
            let line = first
                .get(&s.set)
                .and_then(|&i| entries[i].borrow.get(&s.slot));
            let Some(v) = cards.get(&s.set) else { continue };
            if !line.is_some_and(|id| id == &s.line || same_id(id, &s.line))
                || v.slots
                    .iter()
                    .any(|(k, f)| k.slot_number() == Some(s.slot) && f.is_filled())
            {
                continue;
            }
            let vanished = match self.item(&s.item) {
                Some(i) if i.unreadable => None,
                Some(i) => Some(slot_of(i).and_then(SlotKind::slot_number) != Some(s.slot)),
                None => s.input.try_exists().ok().map(|exists| !exists),
            };
            match vanished {
                None => {
                    self.uncertain_shares.push(s);
                    continue;
                }
                Some(false) => continue,
                Some(true) => {}
            }
            if named.insert(&v.id) {
                lost.sets.push(v.id.clone());
            }
            lost.files.push(s.name);
            lost.slots += 1;
        }
        lost.files.sort();
        lost.files.dedup();
        if let Some(text) = lost_share_text(&lost, &list_ids(&lost.files)) {
            self.messages.notify(super::messages::Severity::Info, text);
        }
    }

    /// Note PB9: why an edit that decides from the last plan waits: a full plan or a scan-database read is out, or the
    /// last plan failed. An idle project never waits, even with inputs the plan has not settled: no plan is coming.
    pub(super) fn landed_wait(&self) -> Result<(), String> {
        if self.full_plan_pending() {
            return Err(STILL_PLANNING.into());
        }
        if self.plan_failed {
            return Err(PLAN_AGAIN.into());
        }
        Ok(())
    }

    /// Notes NS15, PB9: `landed_wait` for an edit that takes a file out of its set, which rewrites the lines of the sets
    /// sharing it. Which lines those are is known only on a plan of these documents, whatever set the old plan shows the
    /// file in, so every such edit waits while any set in the document has a borrow line; without one there is nothing
    /// to rewrite. The edit asks this before it reads `lent_slot` or `handoff`.
    fn share_wait(&self) -> Result<(), String> {
        self.landed_wait().or_else(|why| {
            let shares = self.active_entries().iter().any(|e| !e.borrow.is_empty());
            if shares {
                Err(why)
            } else {
                Ok(())
            }
        })
    }

    /// `share_wait` for an edit that drops a set's own borrow line. After a failed plan, with none running, it goes
    /// ahead: dropping the line is how the user gets out.
    fn line_wait(&self) -> Result<(), String> {
        if self.plan_failed && !self.full_plan_pending() {
            return Ok(());
        }
        self.share_wait()
    }

    /// `item`'s set and slot number when `item` is the set's first own file there (`own_in_slot`), lent or displaced by
    /// the set's borrow line.
    fn first_own(&self, item: &str) -> Option<(SetView, u8)> {
        let v = self.set_of_item(item)?;
        let own = self.own_fills(&v.key);
        let n = own
            .iter()
            .find(|(_, f)| matches!(f, SlotFill::Own { item: i } if i == item))
            .and_then(|(k, _)| k.slot_number())?;
        let (_, first) = own_in_slot(&own, n)?;
        (first == item).then_some((v, n))
    }

    /// Note JN4 (B2-3, B2-9): call it BEFORE the edit that takes the files `leaving` out of set `except`. The sets
    /// other than `except`, in display order, with an explicit share that resolves to one of `items` (a
    /// `SlotFill::Borrowed` on a slot that is not in `SetView::filled`, so not a record fill; through a chain too), and
    /// the slot would be empty after the edit. A share is not counted when `except` keeps a member (one not in
    /// `leaving`) whose `slot_of` has that slot number (B2-8: the slot stays filled from the lender), nor when the
    /// sharing set has a file of its own in that slot number (it fills the slot again). A set with no card is never
    /// counted (it is out of the run).
    pub(crate) fn sets_sharing(
        &self,
        items: &[String],
        leaving: &[String],
        except: &str,
    ) -> LostShares {
        let views = views(self);
        let kept: BTreeSet<u8> = views
            .iter()
            .find(|v| same_id(&v.id, except))
            .map(|v| {
                v.members
                    .iter()
                    .filter(|k| !leaving.contains(k))
                    .filter_map(|k| self.item(k))
                    .filter_map(slot_of)
                    .filter_map(SlotKind::slot_number)
                    .collect()
            })
            .unwrap_or_default();
        let mut lost = LostShares::default();
        let mut files = BTreeSet::new();
        for v in views.iter().filter(|v| !same_id(&v.id, except)) {
            let mut slots = BTreeSet::new();
            let mut own: Option<BTreeSet<u8>> = None;
            for (k, f) in &v.slots {
                let (SlotFill::Borrowed { item, from }, Some(n)) = (f, k.slot_number()) else {
                    continue;
                };
                if v.filled.contains_key(&n) || kept.contains(&n) || !items.contains(item) {
                    continue;
                }
                // Final review Important 2: the set's own file fills the slot once the shared one is gone.
                if own
                    .get_or_insert_with(|| self.own_slot_numbers(v))
                    .contains(&n)
                {
                    continue;
                }
                // Note NS15: a set on the chain between the sharing set and the file's owner, with its own file in that
                // slot number, lends it instead once the far file is gone.
                if self.chain_keeps(&views, v, n, from, except) {
                    continue;
                }
                slots.insert(n);
                files.insert(item.clone());
            }
            if !slots.is_empty() {
                lost.sets.push(v.id.clone());
                lost.slots += slots.len();
            }
        }
        // By key, so two files of one name in different folders both print.
        lost.files = files
            .iter()
            .filter_map(|k| self.item(k).map(|i| i.name.clone()))
            .collect();
        lost.files.sort();
        lost.keys = files.into_iter().collect();
        lost
    }

    /// Note NS15: whether a set the share of `v` for slot `n` passes through before `owner` (not `except`, whose files
    /// are leaving) holds a file of its own in slot number `n`, which the lender chain falls back to (`lent_file`).
    fn chain_keeps(
        &self,
        views: &[SetView],
        v: &SetView,
        n: u8,
        owner: &str,
        except: &str,
    ) -> bool {
        let entries = self.active_entries();
        let line = |id: &str| entry_of(&entries, id).and_then(|e| e.borrow.get(&n).cloned());
        let mut seen = vec![fold_id(&v.id)];
        let mut cur = line(&v.id);
        while let Some(id) = cur {
            if same_id(&id, owner) || seen.contains(&fold_id(&id)) {
                return false;
            }
            seen.push(fold_id(&id));
            if !same_id(&id, except)
                && views
                    .iter()
                    .find(|s| same_id(&s.id, &id))
                    .is_some_and(|s| self.own_slot_numbers(s).contains(&n))
            {
                return true;
            }
            cur = line(&id);
        }
        false
    }

    /// Note JN4: `pack` is a packed output that `item` is a raw map of, and every other raw map of it is in no set
    /// already, so taking `item` out takes the pack out of its set's slots. Conservative: a raw map with no item, or
    /// one in another set, counts as staying, so the pack is not counted then (t4-r1).
    fn last_raw_map_of(&self, item: &str, pack: &str) -> bool {
        let Some(input) = self.item(item).map(|i| &i.input) else {
            return false;
        };
        let Some(pk) = self
            .item(pack)
            .filter(|p| p.kind == ItemKind::Packed)
            .and_then(|p| p.job.as_ref()?.pack.as_ref())
        else {
            return false;
        };
        pk.sources.iter().any(|s| s.path == *input)
            && pk.sources.iter().all(|s| {
                s.path == *input
                    || self
                        .items
                        .iter()
                        .any(|i| i.input == s.path && self.is_no_set(&i.key))
            })
    }

    /// Note JN5 (B2-6, B2-7, B2-8): where `item` goes instead of no set when it leaves its set together with the
    /// files `leaving` (`[item]` for Remove from set, every member for Delete set); `None` when it stays a no-set
    /// file. Call it before the edit (B2-9).
    pub(crate) fn handoff(&self, item: &str, leaving: &[String]) -> Option<Handoff> {
        if self.is_packed(item) {
            return None;
        }
        let (lender, n) = self.lent_slot(item)?;
        let t = self.item(item)?;
        let kind = slot_of(t)?;
        let views = views(self);
        let kinds_of = |v: &SetView, skip: &[String]| -> Vec<SlotKind> {
            v.members
                .iter()
                .filter(|k| !skip.contains(k))
                .filter_map(|k| self.item(k))
                .filter_map(slot_of)
                .collect()
        };
        // B2-8: the lender keeps a file in slot number `n`, so the slot stays filled from it.
        let lv = views.iter().find(|v| same_id(&v.id, &lender))?;
        if kinds_of(lv, leaving)
            .iter()
            .any(|k| k.slot_number() == Some(n))
        {
            return None;
        }
        let entries = self.active_entries();
        let sharing: Vec<&str> = entries
            .iter()
            .filter(|e| !same_id(&e.id, &lender))
            .filter(|e| e.borrow.get(&n).is_some_and(|f| same_id(f, &lender)))
            .map(|e| e.id.as_str())
            .collect();
        // B2-7: the first in display order that can take it.
        let heir = views.iter().find(|v| {
            if !sharing.iter().any(|s| same_id(s, &v.id)) {
                return false;
            }
            if v.locks.contains(&n) || !takes_files(v) {
                return false;
            }
            let own = kinds_of(v, &[]);
            if own.iter().any(|k| k.slot_number() == Some(n)) {
                return false;
            }
            // B2-7; the slot-number check above already covers it for one handed file.
            slot_conflict(&own, kind).is_none()
        })?;
        Some(Handoff {
            file: item.to_string(),
            name: t.name.clone(),
            lender,
            slot: n,
            heir: heir.id.clone(),
            others: sharing.len() - 1,
        })
    }

    /// Note JN2: the set with engine key `key`'s own fills, before any share: the map `own` gives `entry_view`
    /// (`base_view`'s slots). Empty for no such set.
    fn own_fills(&self, key: &str) -> BTreeMap<SlotKind, SlotFill> {
        self.sets
            .iter()
            .find(|s| s.key == key)
            .map(|s| base_view(self, &self.sets_root(), s).slots)
            .unwrap_or_default()
    }

    /// Note JN5: the slot numbers set `v` fills with a file of its own (`own_fills`, before any share).
    fn own_slot_numbers(&self, v: &SetView) -> BTreeSet<u8> {
        self.own_fills(&v.key)
            .into_iter()
            .filter(|(_, f)| matches!(f, SlotFill::Own { .. }))
            .filter_map(|(k, _)| k.slot_number())
            .collect()
    }

    /// Note JN4 (B2-12): the set that set `v`'s share line for slot `n` names, when `v` has no file of its own in
    /// slot number `n`: the sets sharing that slot from `v` read the file through that line, so dropping it passes
    /// them on there. `None` when `v` owns a file in that slot number or has no such line.
    fn passed_on(&self, v: &SetView, n: u8) -> Result<Option<String>, String> {
        if self.plan_failed {
            self.sets_doc.as_ref().ok_or(CHAIN_WAIT)?;
            let entries = self.active_entries();
            if !first_entries(&entries).any(|e| {
                !same_id(&e.id, &v.id) && e.borrow.get(&n).is_some_and(|id| same_id(id, &v.id))
            }) {
                return Ok(None);
            }
            self.check_chain_plan()?;
        }
        Ok((!self.own_slot_numbers(v).contains(&n))
            .then(|| self.borrow_line(&v.id, n))
            .flatten())
    }

    pub(super) fn document_signatures(&self) -> [u64; 2] {
        [
            self.project.as_ref().map_or(0, |p| p.text_sig()),
            self.sets_doc.as_ref().map_or(0, SetsDoc::text_sig),
        ]
    }

    /// TJ4: only the same documents and inputs can use the landed plan's ownership.
    fn check_chain_plan(&self) -> Result<(), String> {
        let mut req = self.request().ok_or(CHAIN_WAIT)?;
        req.plan_only = true;
        if self.landed_sig != Some(req.sig_without_files())
            || self.landed_docs != Some(self.document_signatures())
        {
            return Err(CHAIN_WAIT.into());
        }
        let found = self
            .session
            .as_ref()
            .ok_or(CHAIN_WAIT)?
            .engine()
            .find_inputs(&req)
            .map_err(|_| CHAIN_WAIT)?;
        let mut files = HashSet::new();
        for item in &self.items {
            if item.kind != ItemKind::Packed {
                files.insert(item.input.as_path());
            }
            files.extend(super::planned_sources(item).map(|(path, _)| path));
        }
        if !found.unreadable().is_empty()
            || files.len() != found.files.len()
            || found
                .files
                .iter()
                .any(|f| !files.contains(f.path.as_path()))
        {
            return Err(CHAIN_WAIT.into());
        }
        Ok(())
    }

    /// The set that set `id`'s own share line for slot `n` names.
    fn borrow_line(&self, id: &str, n: u8) -> Option<String> {
        entry_of(&self.active_entries(), id)?
            .borrow
            .get(&n)
            .cloned()
    }

    pub(super) fn is_packed(&self, item: &str) -> bool {
        self.item(item).is_some_and(|i| i.kind == ItemKind::Packed)
    }

    /// The set ids the engine knows or will know (lower-case): the sets on screen, and the original names of renamed
    /// sets (the rename applies first in the engine, but another set taking that name would make it fail).
    fn taken_ids(&self) -> BTreeSet<String> {
        let mut ids: BTreeSet<String> = set_views(self)
            .into_iter()
            .map(|v| fold_id(&v.id))
            .collect();
        if let Some(d) = &self.sets_doc {
            ids.extend(
                d.entries()
                    .iter()
                    .filter_map(|e| e.renamed_from.as_deref().map(fold_id)),
            );
        }
        ids
    }

    /// The set a texture may be dropped on: it exists and still has files (or is a set the user created).
    fn drop_target(&self, set: &str) -> Result<SetView, String> {
        let target = self.view_of(set).ok_or_else(|| format!("no set {set}"))?;
        if !takes_files(&target) {
            return Err(format!("{}: {NO_FILES_LEFT}", target.id));
        }
        Ok(target)
    }

    /// What fills `slot` of `target` now: `None` when the drop needs no replace. A packed occupant cannot leave (it
    /// follows its raw maps); a borrow of the same set's output is already there (`None`).
    fn occupant(
        &self,
        target: &SetView,
        slot: Option<SlotKind>,
        share_from: Option<&str>,
    ) -> Result<Option<SlotFill>, String> {
        lock_refusal(target, slot)?;
        match slot.and_then(|s| target.slots.get(&s)).cloned() {
            Some(SlotFill::Own { item }) if self.is_packed(&item) => Err(format!(
                "that slot holds a packed map ({item}); move its raw maps out of the set first"
            )),
            Some(SlotFill::Borrowed { from, .. })
                if share_from.is_some_and(|f| same_id(f, &from)) =>
            {
                Ok(None)
            }
            Some(f @ (SlotFill::Own { .. } | SlotFill::Borrowed { .. })) => Ok(Some(f)),
            _ => Ok(None),
        }
    }

    /// A texture dropped on set `set` (spec §3.1, §3.3).
    pub fn drop_on_set(&mut self, item: &str, set: &str) -> DropOutcome {
        if !self.sets_editable() {
            return DropOutcome::Refused(self.sets_refusal());
        }
        let target = match self.drop_target(set) {
            Ok(t) => t,
            Err(e) => return DropOutcome::Refused(e),
        };
        let from = self.set_of_item(item);
        if from.as_ref().is_some_and(|f| f.id == target.id) {
            return DropOutcome::Joined;
        }
        let incoming = self.item(item).and_then(|i| target.incoming(self, i));
        let existing: Vec<SlotKind> = target.slots.keys().copied().collect();
        if let Some(why) = incoming.and_then(|s| slot_conflict(&existing, s)) {
            return DropOutcome::Refused(why);
        }
        if let Err(why) = lock_refusal(&target, incoming) {
            return DropOutcome::Refused(why);
        }
        // Note HH5: a no-set helper can be shared, so it asks too; every other no-set texture moves.
        if from.is_none()
            && self.is_no_set(item)
            && self.item(item).is_some_and(is_shareable_helper)
        {
            return DropOutcome::AskChoice {
                from: "no set".into(),
            };
        }
        // A texture that belongs to a real set asks what to do.
        if let Some(f) = from.as_ref().filter(|f| self.is_real_set(f)) {
            return DropOutcome::AskChoice { from: f.id.clone() };
        }
        self.drop_choice(item, set, DropChoice::Move)
    }

    /// A set the user would lose by moving a texture out of it: more than one member, or one the user touched. An
    /// entry holding only its id (left by a rename back) is no edit.
    pub(super) fn is_real_set(&self, f: &SetView) -> bool {
        let edited = self.sets_doc.as_ref().is_some_and(|d| {
            entry_of(&d.entries(), &f.id).is_some_and(|e| {
                *e != SetEntry {
                    id: e.id.clone(),
                    ..SetEntry::default()
                }
            })
        });
        f.members.len() > 1 || edited || f.created
    }

    /// Note JD1: slot `kind` (an empty `_wet` or `_detail_n`) of set `set` takes `item` from its folder, as a drop
    /// would move it; an undecided `item` is typed for the slot in the same step.
    pub fn move_into_slot(&mut self, item: &str, set: &str, kind: SlotKind) -> Result<(), String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        if matches!(kind, SlotKind::Group(..) | SlotKind::Extra(_)) {
            if self.set_of_item(item).is_some_and(|v| self.is_real_set(&v)) {
                return Err("Drag the file here to choose Move or Duplicate.".into());
            }
            let v = self.drop_target(set)?;
            if self.item(item).and_then(|i| v.incoming(self, i)) != Some(kind) {
                return Err("The slot changed. Choose a matching file again.".into());
            }
            if self.occupant(&v, Some(kind), None)?.is_some() {
                return Err("This slot is filled. Move its file first.".into());
            }
            return match self.drop_choice(item, set, DropChoice::Move) {
                DropOutcome::Joined => Ok(()),
                DropOutcome::Refused(why) => Err(why),
                _ => Err("Check the set and move the file again.".into()),
            };
        }
        let sub = match kind {
            SlotKind::SkinWet => Subtype::SkinWet,
            SlotKind::SkinDetail => Subtype::SkinDetail,
            _ => return Err("only the skin wet and detail slots take a file this way".into()),
        };
        let target = self.drop_target(set)?;
        // The menu lists files for an empty slot only; one filled since then is not replaced from here.
        if self.occupant(&target, Some(kind), None)?.is_some() {
            return Err("the slot is filled; clear it first".into());
        }
        self.share_wait()?;
        self.choice_allowed(item, &target, Some(kind), DropChoice::Move)?;
        let undecided = self.item(item).is_some_and(|i| i.waiting);
        if undecided {
            if let Some(why) = self.toml_read_only_reason() {
                return Err(why);
            }
        }
        let mut out = Ok(());
        self.batch_edit(&format!("Move into {}", target.id), |m| {
            if undecided {
                m.edit_subtype("Assign", item, Some(sub));
            }
            out = m.apply_choice(item, &target, Some(kind), DropChoice::Move, None);
        });
        out
    }

    /// Note JD2: slot `kind` (an empty `_wet` or `_detail_n`) of set `set` borrows `item` from its set, as Share does.
    pub fn borrow_into_slot(
        &mut self,
        item: &str,
        set: &str,
        kind: SlotKind,
    ) -> Result<(), String> {
        // A stale menu entry: the item was re-typed since, so it would fill another slot.
        if self.item(item).and_then(slot_of) != Some(kind) {
            return Err(format!("{item} is no longer a {} map", kind.label()));
        }
        match self.drop_choice(item, set, DropChoice::Share) {
            DropOutcome::Joined => Ok(()),
            DropOutcome::Refused(e) => Err(e),
            _ => Err("the slot is filled; clear it first".into()),
        }
    }

    /// Note JW4: share the source of a displayed borrow. An effective slot command explains its refusal on the card's status line.
    pub fn drop_borrow(
        &mut self,
        item: &str,
        from: &str,
        set: &str,
    ) -> Result<BorrowOutcome, String> {
        self.share_borrow(item, from, set, None)
            .inspect_err(|why| self.status_line.clone_from(why))
    }

    /// Recheck the source, commands and displayed occupant before accepting Replace.
    pub fn replace_borrow(
        &mut self,
        item: &str,
        from: &str,
        set: &str,
        kind: SlotKind,
        existing: &BorrowOccupant,
    ) -> Result<(), String> {
        self.share_borrow(item, from, set, Some((kind, existing)))
            .and_then(|out| match out {
                BorrowOutcome::Joined => Ok(()),
                BorrowOutcome::Refused(why) => Err(why),
                BorrowOutcome::AskReplace { .. } => unreachable!("the occupant was confirmed"),
            })
            .inspect_err(|why| self.status_line.clone_from(why))
    }

    fn share_borrow(
        &mut self,
        item: &str,
        from: &str,
        set: &str,
        confirmed: Option<(SlotKind, &BorrowOccupant)>,
    ) -> Result<BorrowOutcome, String> {
        if !self.sets_editable() {
            return Ok(BorrowOutcome::Refused(self.sets_refusal()));
        }
        self.landed_wait()?;
        if membership_edits(self.sets_doc.as_ref()) != self.landed_membership {
            // No plan of these sets is out, so the next try needs this one.
            self.replan();
            self.landed_wait()?;
            return Err(SHARED_SOURCE_CHANGED.into());
        }
        let target = match self.drop_target(set) {
            Ok(target) => target,
            Err(why) => return Ok(BorrowOutcome::Refused(why)),
        };
        let source = self
            .item(item)
            .and_then(|it| Some((it, slot_of(it)?, self.first_own(item)?.0.id)));
        let Some((it, kind, owner)) = source.filter(|(_, _, owner)| same_id(owner, from)) else {
            return Ok(BorrowOutcome::Refused(SHARED_SOURCE_CHANGED.into()));
        };
        let shown = self.borrow_destination(&target, kind, item, &owner, None)?;
        if confirmed
            .is_some_and(|(approved, existing)| approved != kind || !existing.matches(&shown))
        {
            return Err(DESTINATION_SLOT_CHANGED.into());
        }
        let set = &target.id;
        let name = &it.name;
        if same_id(set, &owner) {
            self.status_line = format!("Nothing to share: {name} is already in {set}.");
            return Ok(BorrowOutcome::Joined);
        }
        if matches!(shown, SlotShown::Borrowed {item: current, from} if current == item && same_id(from, &owner))
        {
            self.status_line = format!("{set} already shares {name} from {owner}.");
            return Ok(BorrowOutcome::Joined);
        }
        let raw = match self.occupant(&target, Some(kind), None) {
            Ok(raw) => raw,
            Err(why) => return Ok(BorrowOutcome::Refused(why)),
        };
        if confirmed.is_none() {
            if let Some(existing) = BorrowOccupant::from_shown(shown) {
                if let Err(why) = self
                    .choice_allowed(item, &target, Some(kind), DropChoice::Share)
                    .and_then(|()| share_keeps_member(&target, raw.as_ref()))
                {
                    return Ok(BorrowOutcome::Refused(why));
                }
                return Ok(BorrowOutcome::AskReplace { kind, existing });
            }
        }
        Ok(
            match self.apply_choice(item, &target, Some(kind), DropChoice::Share, raw) {
                Ok(()) => BorrowOutcome::Joined,
                Err(why) => BorrowOutcome::Refused(why),
            },
        )
    }

    /// Note JW4: even an empty card can have a link or clear that lending an albedo would activate.
    fn borrow_destination<'a>(
        &self,
        target: &'a SetView,
        kind: SlotKind,
        item: &str,
        from: &str,
        pick: Option<Subtype>,
    ) -> Result<SlotShown<'a>, String> {
        if target.is_group() {
            return Err(GROUP_SLOTS.into());
        }
        let shown = slot_shown(target, kind);
        let Some(n) = kind.game_slot() else {
            return Ok(shown);
        };
        let Some(path) = slot_string(&target.settings, n) else {
            return Ok(shown);
        };
        let reason = |v: &SetView| {
            let row = v.linked.get(&n).and_then(|l| l.row).unwrap_or(kind);
            let slot = v.slot_text(row);
            let set = &target.id;
            if path.is_empty() {
                format!("{set}'s {slot} is cleared: use Use this file or Unlink first.")
            } else {
                format!("{set}'s {slot} is linked to {path}: Unlink it first.")
            }
        };
        if super::pbr_export::writes_entry(self, target) {
            return Err(reason(target));
        }
        let mut result = target.clone();
        if let Some(SlotFill::Own { item }) = result.slots.insert(
            kind,
            SlotFill::Borrowed {
                item: item.into(),
                from: from.into(),
            },
        ) {
            result.members.retain(|key| key != &item);
        }
        finish_view(
            self,
            &mut result,
            pick.filter(|_| kind == SlotKind::Diffuse),
        );
        if !super::pbr_export::writes_entry(self, &result) {
            return Ok(shown);
        }
        // Only a manual drop needs the projected link's row for its refusal text.
        if path.is_empty() || pick.is_some() {
            return Err(reason(&result));
        }
        // Resolve the projected link against every lender's outputs, in normal display order.
        let mut all = set_views(self);
        let Some(i) = all.iter().position(|v| same_id(&v.id, &target.id)) else {
            return Ok(shown);
        };
        all[i] = result;
        link_slots(self, &mut all);
        Err(reason(&all[i]))
    }

    /// Note JW6: why the dialog cannot offer this answer. A choice that would ask Replace is usable.
    pub fn choice_refused(&self, item: &str, set: &str, choice: DropChoice) -> Option<String> {
        self.drop_precheck(item, set, choice, None).err()
    }

    /// The answer to `AskChoice` (or a plain move). Any choice that would put a finished texture into a slot the set
    /// already fills asks to replace first (spec §3.1); answer that with `drop_replace` and the same choice.
    pub fn drop_choice(&mut self, item: &str, set: &str, choice: DropChoice) -> DropOutcome {
        let result = match self.drop_precheck(item, set, choice, None) {
            Err(e) => return DropOutcome::Refused(e),
            Ok(DropPlan::ShareHelper(target)) => self.share_helper(item, &target),
            Ok(DropPlan::Slot {
                slot: Some(kind),
                existing: Some(existing),
                ..
            }) => return DropOutcome::AskReplace { kind, existing },
            Ok(DropPlan::Slot { target, slot, .. }) => {
                self.apply_choice(item, &target, slot, choice, None)
            }
        };
        match result {
            Ok(()) => DropOutcome::Joined,
            Err(e) => DropOutcome::Refused(e),
        }
    }

    /// Note JW6: the dialog and the edit check the same destination before any write.
    fn drop_precheck(
        &self,
        item: &str,
        set: &str,
        choice: DropChoice,
        approved: Option<(SlotKind, &SlotFill)>,
    ) -> Result<DropPlan, String> {
        #[cfg(feature = "test-hooks")]
        DROP_PRECHECKS.with(|n| n.set(n.get() + 1));
        // An Undo can take a duplicate back while its dialog waits: with no item there is no slot to check.
        if self.item(item).is_none() {
            return Err(format!("{item} is gone"));
        }
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        let target = self.drop_target(set).map_err(|why| {
            if approved.is_some() {
                DESTINATION_SLOT_CHANGED.into()
            } else {
                why
            }
        })?;
        let slot = self.item(item).and_then(|i| target.incoming(self, i));
        if approved
            .is_some_and(|(kind, old)| slot != Some(kind) || target.slots.get(&kind) != Some(old))
        {
            return Err(DESTINATION_SLOT_CHANGED.into());
        }
        if choice == DropChoice::Share && self.item(item).is_some_and(is_shareable_helper) {
            self.share_helper_check(item, &target)?;
            return Ok(DropPlan::ShareHelper(target));
        }
        match choice {
            DropChoice::Move => self.share_wait()?,
            // The line it writes names the file's set, and the last plan says which that is.
            DropChoice::Share => self.landed_wait()?,
            // A slot with a borrow line can look empty until its lender's file lands; the line would then cover the copy.
            DropChoice::Duplicate => {
                let n = slot.and_then(SlotKind::slot_number);
                if n.is_some_and(|n| self.borrow_line(&target.id, n).is_some()) {
                    self.landed_wait()?;
                }
            }
        }
        let from = self.set_of_item(item).map(|f| f.id);
        // Asked again here: the file can join `target` while the dialog is open, and a Replace would then take it out.
        if from.as_deref().is_some_and(|f| same_id(f, &target.id)) {
            let name = self.item(item).map_or(item, |i| i.name.as_str());
            return Err(format!("{name} is already in {}", target.id));
        }
        let share_from = (choice == DropChoice::Share)
            .then_some(from.as_deref())
            .flatten();
        let existing = self.occupant(&target, slot, share_from)?;
        self.choice_allowed(item, &target, slot, choice)?;
        if choice == DropChoice::Share {
            share_keeps_member(&target, existing.as_ref())?;
        }
        Ok(DropPlan::Slot {
            target,
            slot,
            existing,
        })
    }

    /// The answer to `AskReplace` for `choice`: the occupant leaves (it becomes a set of its own, or the borrow is
    /// dropped) and `item` comes in by `choice`, as one step. The reason comes back when it is refused.
    pub fn drop_replace(
        &mut self,
        item: &str,
        set: &str,
        choice: DropChoice,
        kind: SlotKind,
        approved: &SlotFill,
    ) -> Result<(), String> {
        self.landed_wait()
            .inspect_err(|why| self.status_line.clone_from(why))?;
        if !approved.is_filled() {
            return Err(self
                .choice_refused(item, set, choice)
                .unwrap_or_else(|| DESTINATION_SLOT_CHANGED.into()));
        }
        let DropPlan::Slot {
            target,
            slot,
            existing: Some(existing),
        } = self.drop_precheck(item, set, choice, Some((kind, approved)))?
        else {
            return Err(DESTINATION_SLOT_CHANGED.into());
        };
        self.apply_choice(item, &target, slot, choice, Some(existing))
    }

    /// Note JW5: the answers the drop dialog offers for `item`, in order: Move, Share, and Duplicate unless the
    /// item is a helper (`ItemKind::Helper`).
    pub fn drop_choices(&self, item: &str) -> Vec<DropChoice> {
        DropChoice::offered(self.item(item).map(|i| i.kind)).to_vec()
    }

    /// Note HH5: true for the helper's own set, where there is no share line to write.
    fn share_helper_check(&self, item: &str, target: &SetView) -> Result<bool, String> {
        // Its own set, or for a no-set file the set its name puts it in, which it rejoins on the way back.
        // shortcut: the automatic set is found by name only (`dir/base`), so a renamed one still gets the line, which
        // the views and the engine ignore once it is a member again; upgrade if that line confuses a user.
        let automatic = auto_id(item);
        let own = match self.set_of_item(item) {
            Some(f) => f.id == target.id,
            None => self.is_no_set(item) && same_id(&automatic, &target.id),
        };
        if own {
            return Ok(true);
        }
        // The engine has nothing to read it into (a share into a memberless set is stale).
        if target.members.is_empty() {
            return Err(format!(
                "{} has no texture of its own; move one in first",
                target.id
            ));
        }
        Ok(false)
    }

    /// Note HH5: `target` reads helper `item` as its own, as one step; nothing is copied or moved.
    fn share_helper(&mut self, item: &str, target: &SetView) -> Result<(), String> {
        if self.share_helper_check(item, target)? {
            return Ok(());
        }
        let name = self.item(item).map_or(item.to_string(), |i| i.name.clone());
        let (id, file) = (target.id.clone(), item.to_string());
        self.edit_docs(
            &format!("Share {name} with {id}"),
            None,
            true,
            move |_, d| d.add_share(&id, &file),
        );
        Ok(())
    }

    /// Note HH: set `set` stops sharing helper `file`, as one step.
    pub fn stop_sharing(&mut self, set: &str, file: &str) -> Result<(), String> {
        let v = self.editable_view(set)?;
        let name = self.item(file).map_or(file.to_string(), |i| i.name.clone());
        if !v.shared_helpers.iter().any(|k| k == file) {
            return Err(format!("{} does not share {name}", v.id));
        }
        let (id, file) = (v.id, file.to_string());
        self.edit_docs(&format!("Stop sharing {name}"), None, true, move |_, d| {
            d.remove_share(&id, &file)
        });
        Ok(())
    }

    /// Why `choice` cannot bring `item` into `target`, if it cannot (whatever the slot holds).
    fn choice_allowed(
        &self,
        item: &str,
        target: &SetView,
        slot: Option<SlotKind>,
        choice: DropChoice,
    ) -> Result<(), String> {
        if choice == DropChoice::Move {
            self.leaves_locked(item)?;
        }
        if let Some(why) = choice.slot_refusal(self.item(item).map(|i| i.kind), slot) {
            return Err(why.into());
        }
        if let (DropChoice::Share, Some(kind)) = (choice, slot) {
            share_slot_allowed(target, kind)?;
        }
        match choice {
            DropChoice::Share if self.set_of_item(item).is_none() => {
                Err("the texture is in no set".into())
            }
            DropChoice::Share => {
                let (v, n) = self.first_own(item).ok_or(SHARED_SOURCE_CHANGED)?;
                // Note NS15: the share would give the file the source set borrows. Not when its line names `target`:
                // the edit drops that line (Note JN3), so the set lends its own file again.
                if self
                    .borrow_line(&v.id, n)
                    .is_some_and(|f| same_id(&f, &target.id))
                {
                    return Ok(());
                }
                if !v.borrows_slot(n) {
                    return Ok(());
                }
                Err(format!(
                    "{} lends the file it borrows for slot {n}, not its own {}",
                    v.id,
                    self.item(item).map_or(item, |i| i.name.as_str())
                ))
            }
            _ => Ok(()),
        }
    }

    /// Bring `item` into `target` by `choice`, first emptying the slot of `existing` (a replace). One step.
    fn apply_choice(
        &mut self,
        item: &str,
        target: &SetView,
        slot: Option<SlotKind>,
        choice: DropChoice,
        existing: Option<SlotFill>,
    ) -> Result<(), String> {
        self.choice_allowed(item, target, slot, choice)?;
        let id = target.id.clone();
        match choice {
            DropChoice::Move => {
                let it = item.to_string();
                let kept = self.keeps_slot(target, slot, existing.as_ref(), item);
                let label = if existing.is_some() {
                    "Replace in"
                } else {
                    "Move into"
                };
                let (lent, lost) = self.move_shares(item, Some(target));
                self.edit_docs(&format!("{label} {id}"), None, true, move |_, s| {
                    clear_slot(s, &id, slot, &existing);
                    s.add_member(&id, &it);
                    // Note JN2 (B2-1): the sets sharing the moved file's slot follow it, in this step (as HF4/HS13 do
                    // for a rename).
                    for (l, n) in &lent {
                        s.retarget_slot_borrows(l, *n, &id);
                    }
                });
                self.note_kept(kept);
                self.note_kept(lost);
                Ok(())
            }
            DropChoice::Share => {
                share_keeps_member(target, existing.as_ref())?;
                let fid = self.set_of_item(item).map(|f| f.id).unwrap_or_default();
                let n = slot.and_then(SlotKind::slot_number).unwrap_or_default();
                self.edit_docs(&format!("Share into {id}"), None, true, move |_, s| {
                    clear_slot(s, &id, slot, &existing);
                    s.set_borrow(&id, n, Some(&fid));
                    // Note JN3 (B2-1b): the slot's sharing sets follow the slot to the new source, so no chain is
                    // written; a set that is the new source owns the file and shares nothing.
                    s.retarget_slot_borrows(&id, n, &fid);
                });
                Ok(())
            }
            DropChoice::Duplicate => {
                let copy = self.duplicate_into(item, target, slot, existing.clone())?;
                self.note_kept(self.keeps_slot(target, slot, existing.as_ref(), &copy));
                Ok(())
            }
        }
    }

    /// Note RU3: after a Replace that empties `slot` of `existing` and brings `new` in, the message naming the other file
    /// of `target` that fills the slot, as the first of its kind by key does (`own_fills`). `None` when that is `new`.
    fn keeps_slot(
        &self,
        target: &SetView,
        slot: Option<SlotKind>,
        existing: Option<&SlotFill>,
        new: &str,
    ) -> Option<String> {
        let (slot, existing) = (slot?, existing?);
        let left = match existing {
            SlotFill::Own { item } => Some(item),
            _ => None,
        };
        let kept = (target.members.iter())
            .filter(|k| Some(*k) != left && k.as_str() < new && !self.is_no_set(k))
            .find(|k| self.item(k).and_then(|i| target.incoming(self, i)) == Some(slot))?;
        Some(format!(
            "{kept} still fills the {} slot of {}, not {new}. Take it out of the set to use the new file.",
            target.slot_label(slot),
            target.id
        ))
    }

    fn note_kept(&mut self, kept: Option<String>) {
        if let Some(text) = kept {
            self.messages.notify(super::messages::Severity::Info, text);
        }
    }

    /// A texture dropped on the empty area: a new set named after its base name (spec §3.1). Returns the new id;
    /// the reason when nothing was done (read-only `sdc-project.toml`, a packed map, which follows its raw maps, or a
    /// texture filling a locked slot).
    pub fn drop_new_set(&mut self, item: &str) -> Result<String, String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        if self.is_packed(item) {
            return Err(PACKED_MOVE.into());
        }
        self.leaves_locked(item)?;
        self.share_wait()?;
        let first = auto_id(item);
        let taken = self.taken_ids();
        let mut id = first.clone();
        let mut n = 2;
        while taken.contains(&fold_id(&id)) {
            id = format!("{first}-{n}");
            n += 1;
        }
        let (i, it) = (id.clone(), item.to_string());
        let (lent, _) = self.move_shares(item, None);
        self.edit_docs(&format!("New set {id}"), None, true, move |_, s| {
            s.create_set(&i);
            s.add_member(&i, &it);
            // Note JN2 (B2-1): the sets sharing the moved file's slot follow it, in this step (as HF4/HS13 do for a
            // rename).
            for (l, n) in &lent {
                s.retarget_slot_borrows(l, *n, &i);
            }
        });
        self.note_new_set(&id);
        Ok(id)
    }

    /// Note RU1: the `[files]` type a copy of `item` gets in the same step, where its name alone doesn't give it: a type
    /// from `[files]` that Tessalith didn't write itself; a rule's, which goes by the source's name; and that of a joined map
    /// (`_wet`, `_detail_n`, `_noise`), which the engine doesn't read as one in every set. `None` for any other, which the recorder
    /// types with the copy's own set (Note RH3), and for a texture that still asks for its type.
    fn copied_type(&self, item: &str, joined: bool) -> Option<Value> {
        use engine::policy::{JobStatus, Need};
        use engine::presets::Provenance;
        let job = self.item(item)?.job.as_ref()?;
        if matches!(&job.status, JobStatus::Unresolved { needs, .. } if needs.contains(&Need::Subtype))
        {
            return None;
        }
        let resolved = || Some(serde_json::json!(job.profile.subtype));
        match job.provenance.get("subtype") {
            Some(Provenance::Rule(_)) => resolved(),
            // The word as it is written: a chosen skin set reads a written `diffuse` as its own type.
            Some(Provenance::ProjectFile) if joined || !self.wrote_type(item) => {
                self.project.as_ref()?.effective_value(item, "subtype")
            }
            _ => joined.then(resolved).flatten(),
        }
    }

    /// Whether Tessalith wrote the `[files]` type of `item`, and nobody changed it since: the recorder, a shader pick or a
    /// step that follows one.
    fn wrote_type(&self, item: &str) -> bool {
        let Some(s) = self.sets_doc.as_ref() else {
            return false;
        };
        let set = self.set_of_item(item);
        let shader = set
            .as_ref()
            .and_then(|v| v.shader.as_ref()?.shader.builtin());
        let (_, stale) = set.map(|v| self.stale_claims(&v.id)).unwrap_or_default();
        let held = self.own_type(item);
        self.untouched_subtype(item, shader)
            || (s.auto_pbr_has(item) && !stale.iter().any(|k| k == item))
            || s.auto_skin().get(item).is_some_and(|r| Some(r.now) == held)
            || held.is_some_and(|st| {
                let word = serde_json::json!(st);
                s.auto_normal_word(item)
                    .is_some_and(|w| word.as_str() == Some(w))
            })
    }

    /// An image `key` as the engine reads it by its name alone.
    fn by_name(&self, key: &str) -> Option<engine::discover::InputFile> {
        let (root, out_root) = (self.root.as_deref()?, self.sets_root.as_deref()?);
        let mut f = [mirrored(root, out_root, key, false)];
        f[0].game_path = engine::discover::game_path(&f[0].path, &f[0].rel);
        engine::discover::canonicalise_outputs(&mut f, &self.suffix_aliases);
        f.into_iter().next()
    }

    /// The key of the output the file `key` writes by its name alone, as `job_key` spells it.
    fn mirror_key(&self, key: &str) -> Option<String> {
        let out_root = self.sets_root.as_deref()?;
        Some(engine::manifest::output_key(
            out_root,
            &self.by_name(key)?.output,
        ))
    }

    /// Note RU2: whether a new file may have the name `key`. Another file must not have it or write its output (`taken`),
    /// and neither document may say anything about it: no `[files]` or `no_set` key names it, `[inputs]` has it on
    /// neither side, and no saved rename gives its set's id to another set (the engine refuses that rename).
    fn name_is_free(&self, root: &Path, key: &str, taken: &HashSet<String>) -> bool {
        let aliased = |(k, a): (&String, &engine::presets::ReadAs)| {
            // As the engine reads the name: without `./`, and only an input extension is one (`gold.v2_n`).
            let to = engine::discover::read_as_name(&a.path, &a.path).unwrap_or_default();
            let cut = match to.rsplit_once('.') {
                Some((s, e)) if engine::discover::is_input_ext(&e.to_ascii_lowercase()) => s,
                _ => &to,
            };
            path_key_matches(k, key) || path_key_matches(cut, key)
        };
        let spoken_for = self.project.as_ref().is_some_and(|p| {
            !p.matching_file_keys(key).is_empty() || p.read_as_all().iter().any(aliased)
        });
        let id = self.by_name(key).and_then(|f| {
            let (sets, _) = engine::group::group_sets_with(&[f], &self.suffix_aliases);
            Some(set_id(self.sets_root.as_deref()?, &sets.first()?.key))
        });
        // Also: a lone detail or wet map would join the set this file makes, and its saved rename would fail.
        let renamed_to = |e: &SetEntry| {
            let (Some(from), Some(id)) = (&e.renamed_from, &id) else {
                return false;
            };
            let stem = from.rsplit('/').next().unwrap_or(from);
            let tail = member_tail(stem, Tails::Skin, &self.suffix_aliases);
            same_id(id, &e.id) || !tail.is_empty() && same_id(id, &from[..from.len() - tail.len()])
        };
        // `add_member` would rewrite the line instead of adding the file to the set.
        let removed = |e: &SetEntry| e.remove.iter().any(|f| names_file(f, key));
        let doc = self.sets_doc.as_ref();
        !root.join(key).exists()
            && !self.mirror_key(key).is_some_and(|o| taken.contains(&o))
            && !spoken_for
            && !self.is_no_set(key)
            && !doc.is_some_and(|d| d.entries().iter().any(|e| renamed_to(e) || removed(e)))
    }

    /// Note RU2: the outputs a new file must not write: each file's own, in the last plan and by its name, also when the
    /// file failed or the plan left it out (two files at one output write none, but a third would join them). A file in no
    /// set, `leaving` (it goes to no set in the same step) and a DDS that isn't converted write none.
    fn outputs_taken(&self, leaving: Option<&str>) -> HashSet<String> {
        let named = DefaultOutputs::new(self);
        let writers = (self.items.iter())
            .filter(|i| match i.status {
                ItemStatus::Failed(_) => true,
                ItemStatus::Skipped(_) if i.kind == ItemKind::Image => true,
                _ => writes_own_output(i),
            })
            .filter(|i| Some(i.key.as_str()) != leaving && !self.is_no_set(&i.key));
        let mut taken: HashSet<String> = writers
            .flat_map(|i| {
                let mirror = (i.kind != ItemKind::Packed)
                    .then(|| named.as_ref()?.key(i, &[]))
                    .flatten();
                [Some(i.job_key.clone()), mirror]
            })
            .flatten()
            .collect();
        // Copies made since the last plan.
        let made = (self.history.undo.iter()).filter_map(|s| s.created_file.as_ref());
        let new = made.filter(|c| self.item(&c.key).is_none());
        taken.extend(new.filter_map(|c| self.mirror_key(&c.key)));
        taken
    }
    /// Copy `item`'s source next to it under set `set`'s base name and move the copy in (spec §3.4); `existing`
    /// first leaves `slot` (a replace). The copy is the kind of map its source is (Note RU1). Returns its key.
    fn duplicate_into(
        &mut self,
        item: &str,
        target: &SetView,
        slot: Option<SlotKind>,
        existing: Option<SlotFill>,
    ) -> Result<String, String> {
        let set = target.id.as_str();
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        if self.is_packed(item) {
            return Err(PACKED_DUPLICATE.into());
        }
        let source = self.item(item).ok_or("no such texture")?;
        // The name it is read as says what it is, the one on disk may not.
        let read = read_name(self, source);
        let src = source.input.clone();
        let root = self.root.clone().ok_or("no folder open")?;
        // The slots whose names count only in the sets of some shaders.
        let joined = matches!(
            slot,
            Some(
                SlotKind::SkinWet
                    | SlotKind::SkinDetail
                    | SlotKind::DetailNormal
                    | SlotKind::ProjectedNoise
            )
        );
        let typed = if matches!(slot, Some(SlotKind::Group(..) | SlotKind::Extra(_))) {
            None
        } else {
            self.copied_type(item, joined)
        };
        // A DDS that isn't converted fills no slot.
        let reencode = self.item(item).is_some_and(|i| i.job.is_some()) && self.reencode_on(item);
        let stem = Path::new(&read)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let ext = src
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tails = if joined { Tails::Skin } else { Tails::Plain };
        let tail = slot
            .and_then(|k| target.group_suffix(k))
            .unwrap_or_else(|| member_tail(&stem, tails, &self.suffix_aliases));
        let mut set_base = set.rsplit('/').next().unwrap_or(set).to_string();
        // `steel_b.png` reads as the backlight map of `steel`: a diffuse then keeps its own name (RU1).
        if !target.is_group()
            && tail.is_empty()
            && !member_tail(&set_base, Tails::Skin, &self.suffix_aliases).is_empty()
            && !split_vocab(&set_base).is_some_and(|(_, v)| v.role == VocabRole::Colour)
        {
            set_base = stem.to_string();
        }
        let dir = src
            .parent()
            .ok_or("the source has no folder")?
            .to_path_buf();
        let inside = dir
            .strip_prefix(&root)
            .map_err(|_| "the copy would be outside the folder".to_string())?;
        let taken = self.outputs_taken(match &existing {
            Some(SlotFill::Own { item }) => Some(item),
            _ => None,
        });
        let name = |b: &str| {
            let rel = inside.join(format!("{b}{tail}.{ext}"));
            rel.to_string_lossy().replace('\\', "/")
        };
        let mut key = name(&set_base);
        let mut n = 2;
        while !self.name_is_free(&root, &key, &taken) {
            key = name(&format!("{set_base}-{n}"));
            n += 1;
        }
        if let Some(SlotKind::Group(_, intended)) = slot {
            let base = Path::new(&key)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            let read = target.group_id().and_then(|id| {
                self.type_mode()
                    .rules?
                    .group_slot(id, &base, &self.suffix_aliases)
            });
            if read != Some(intended) {
                let ending = read
                    .and_then(|i| target.group_suffix(target.group_kind(i)?))
                    .unwrap_or("a different ending");
                let want = if tail.is_empty() {
                    "the bare file"
                } else {
                    tail
                };
                return Err(format!(
                    "{base} would match {ending} instead of {want}. Rename the set first."
                ));
            }
        }
        let dst = dir.join(Path::new(&key).file_name().unwrap_or_default());
        let sha256 = std::fs::File::open(&src)
            .and_then(|input| super::write_copy(input, &dst))
            .map_err(|e| format!("could not copy {}: {e}", src.display()))?;
        let id = set.to_string();
        let pushes = self.history.pushes;
        let member = key.clone();
        self.edit_docs(&format!("Duplicate into {id}"), None, true, move |p, s| {
            clear_slot(s, &id, slot, &existing);
            s.add_member(&id, &member);
            if let Some(v) = &typed {
                p.set_file_value(&member, "subtype", v);
            }
            if reencode {
                p.set_file_value(
                    &member,
                    engine::overrides::REENCODE_FIELD,
                    &Value::Bool(true),
                );
            }
        });
        // The step `edit_docs` pushed (it has no merge key), and only it, carries the file. It can change the project
        // file alone: a set can list the copy's name already.
        let recorded = self.history.pushes != pushes;
        match self.history.undo.last_mut().filter(|_| recorded) {
            Some(last) => {
                last.created_file = Some(CreatedFile {
                    path: dst,
                    source: src,
                    sha256,
                    key: key.clone(),
                    auto: Default::default(),
                });
                Ok(key)
            }
            None => {
                let note = discard_copy(&dst, &sha256);
                Err(match note {
                    Some(note) => format!("the set did not change. {note}"),
                    None => "the set did not change".into(),
                })
            }
        }
    }

    /// Move set `id` to display position `to` (the order decides ownership, so output paths: plan again, P7).
    /// Move set `id` to position `to`; false when nothing moved (trace-debug #55: no step, no dirty document).
    pub fn reorder_set(&mut self, id: &str, to: usize) -> bool {
        if !self.sets_editable() {
            return false;
        }
        let before: Vec<String> = set_views(self).into_iter().map(|v| v.id).collect();
        // Note HF4: the column's order after the groups pull their members together; no visible move, no step.
        let Some(ids) = super::set_groups::moved_order(&before, &self.groups(), id, to) else {
            return false;
        };
        self.edit_docs("Reorder sets", None, true, move |_, s| s.set_order(&ids));
        true
    }

    /// Rename set `id` to `new_id`; refused (returns the reason) when the name is unusable or taken.
    pub fn rename_set(&mut self, id: &str, new_id: &str) -> Result<(), String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        let new_id = new_id.trim().replace('\\', "/");
        let new_id = new_id.trim_matches('/').to_string();
        check_rel_path(&new_id, "set name").map_err(|e| e.0)?;
        let Some(v) = self.view_of(id) else {
            return Err(format!("no set {id}"));
        };
        if same_id(&v.id, &new_id) {
            return Err(format!("the set is already named {}", v.id));
        }
        // The set's own original name is free: renaming back undoes the rename.
        let own_original = self.sets_doc.as_ref().is_some_and(|d| {
            entry_of(&d.entries(), &v.id)
                .and_then(|e| e.renamed_from.as_deref())
                .is_some_and(|f| same_id(f, &new_id))
        });
        let folded = fold_id(&new_id);
        if !own_original && self.taken_ids().contains(&folded) {
            return Err(format!("a set {new_id} already exists"));
        }
        // HS11: Rename precedes moves and deletions. Even an emptied automatic set can block it.
        // A created set sends no Rename, and the engine's automatic ids are already folded.
        if !own_original
            && !v.created
            && self
                .grouped()
                .ok_or(PLAN_AGAIN)?
                .auto
                .iter()
                .any(|(id, _)| *id == folded)
        {
            return Err(format!(
                "{new_id} is still the automatic set of a file; pick another name"
            ));
        }
        let (a, b) = (v.id, new_id);
        let label = format!("Rename {a}");
        self.rename_edit(&label, vec![(a.clone(), b.clone())], vec![], |m| {
            // TA31: the Also export opt-out (`[export] skip`, set ids) follows, in the same step.
            m.edit_docs(&label, None, true, |p, s| {
                s.rename_set(&a, &b);
                p.rename_skip_also(&a, &b);
            });
        });
        Ok(())
    }

    /// Note HF1: the no-set textures among `keys` go back to the sets their names make, as one undo step.
    pub fn back_to_automatic_set(&mut self, keys: &[String]) -> Result<(), String> {
        if let Some(why) = self.sets_read_only_reason() {
            return Err(why);
        }
        let keys: Vec<String> = keys.iter().filter(|k| self.is_no_set(k)).cloned().collect();
        if keys.is_empty() {
            return Ok(());
        }
        self.edit_docs("Back to its automatic set", None, true, move |_, s| {
            for k in &keys {
                s.set_no_set(k, false);
            }
        });
        Ok(())
    }

    /// Note HF1: delete any set. Its textures (not the packed outputs, which follow their raw maps) go to no set and
    /// the automatic set does not come back; an entry with no files just goes. A file other sets share goes to the
    /// first of them that can take it instead (Note JN5). Returns what it did (how many textures went to no set, the
    /// files handed to a sharing set, and the sets left with an empty shared slot), or `None` (nothing done) when
    /// there is no such set, the project file takes no edit, or the edit must wait for the plan (`share_wait`; a toast
    /// says so).
    fn delete_counted(&mut self, id: &str) -> Option<Deleted> {
        if let Some(why) = self.renaming() {
            self.messages.notify(super::messages::Severity::Info, why);
            return None;
        }
        if !self.sets_editable() {
            return None;
        }
        let v = self.view_of(id)?;
        if let Err(why) = self.share_wait() {
            self.messages.notify(super::messages::Severity::Info, why);
            return None;
        }
        let files: Vec<String> = v
            .members
            .iter()
            .filter(|k| !self.is_packed(k))
            .cloned()
            .collect();
        // Note JN5 (B2-6, owner: "Option 1, hand it over"; B2-7, B2-8): a file other sets share goes to the first of
        // them that can take it, in this step; amends HF1.
        let mut handoffs: Vec<Handoff> = files
            .iter()
            .filter_map(|f| self.handoff(f, &v.members))
            .collect();
        handoffs.sort_by_key(|h| h.slot);
        let rest: Vec<String> = v
            .members
            .iter()
            .filter(|k| !handoffs.iter().any(|h| h.file == **k))
            .cloned()
            .collect();
        // Note JN4 (B2-3, B2-9): the sets whose share this edit empties, listed before it; the shares stay (HE3).
        let lost = self.sets_sharing(&rest, &v.members, &v.id);
        let lent: BTreeSet<u8> = v
            .members
            .iter()
            .filter_map(|k| self.lent_slot(k))
            .map(|(_, n)| n)
            .collect();
        let i = id.to_string();
        let moved = files.len() - handoffs.len();
        let handed = handoffs.clone();
        self.edit_docs(&format!("Delete {id}"), None, true, move |_, s| {
            // Note JN4 (B2-11): a share that passed through this set is passed on to the set it shared from, before
            // the entry goes. Only for a slot number this set lends no file of its own in: where it lends one, the
            // sharing sets used that file, and the hand-over below (or the lost sentence) covers them. A hand-over is
            // always a slot number `lent_slot` gives, so the two rewrites never touch the same slot number.
            let through: Vec<(u8, String)> = s
                .entries()
                .iter()
                .find(|e| same_id(&e.id, &i))
                .map(|e| {
                    e.borrow
                        .iter()
                        .filter(|(n, _)| !lent.contains(n))
                        .map(|(n, x)| (*n, x.clone()))
                        .collect()
                })
                .unwrap_or_default();
            for (n, x) in &through {
                s.retarget_slot_borrows(&i, *n, x);
            }
            s.delete_set(&i, &files);
            for h in &handed {
                hand_over(s, h);
            }
        });
        self.prune_collapsed();
        Some(Deleted {
            moved,
            lost,
            handoffs,
        })
    }

    /// `delete_counted`, as done or not.
    pub fn delete_set(&mut self, id: &str) -> bool {
        self.delete_counted(id).is_some()
    }

    /// Note FC5 (supersedes AG13's confirm): the set menu's Delete set: no question, one undo step and a toast
    /// `Deleted set {id} ({n} textures now in no set)` with Undo (Note HF1), followed by where each shared file went
    /// (Note JN5) and the sets left with an empty shared slot (Note JN4).
    pub fn delete_set_with_toast(&mut self, id: &str) {
        let Some(d) = self.delete_counted(id) else {
            return;
        };
        let step = (self.history.undo.len(), self.history.pushes);
        let mut text = match d.moved {
            0 => format!("Deleted set {id}"),
            1 => format!("Deleted set {id} (1 texture now in no set)"),
            n => format!("Deleted set {id} ({n} textures now in no set)"),
        };
        let mut sentences: Vec<String> = d.handoffs.iter().map(handoff_text).collect();
        sentences.extend(lost_share_text(&d.lost, &list_ids(&d.lost.files)));
        if !sentences.is_empty() {
            text = format!("{text}. {}", sentences.join(" "));
        }
        self.messages.notify_with(
            super::messages::Severity::Info,
            text,
            Some(super::messages::ToastAction::UndoDeleteSet(step.0, step.1)),
        );
    }

    /// The Delete set toast's Undo: undoes the step only while it is still the top one (nothing done since).
    pub fn undo_delete_set(&mut self, depth: usize, pushes: u64) {
        if self.history.undo.len() == depth && self.history.pushes == pushes {
            self.undo();
        } else {
            self.messages.notify(
                super::messages::Severity::Info,
                "Not undone: other changes came after the delete; use Undo in the header",
            );
        }
    }

    /// Note HF1 (supersedes DU5): take `item` out of set `id` into no set, whichever way it was in (automatic, moved
    /// in, the only member). Refused for a packed map (it follows its raw maps). A file other sets share goes to the
    /// first of them that can take it, and a toast says where (Note JN5); else, when sets shared the file, a toast
    /// names them (Note JN4).
    pub fn remove_member(&mut self, id: &str, item: &str) -> Result<(), String> {
        let v = self.remove_member_check(id, item)?;
        self.share_wait()?;
        let (i, it) = (v.id.clone(), item.to_string());
        // A packed output of the set leaves it with the last of its raw maps (Note HF1).
        let mut gone = vec![item.to_string()];
        gone.extend(
            v.members
                .iter()
                .filter(|p| self.last_raw_map_of(item, p))
                .cloned(),
        );
        // Note JN5 (B2-6, owner: "Option 1, hand it over"; B2-7, B2-8): a file other sets share goes to the first of
        // them that can take it, in this step; amends HF1.
        let h = self.handoff(item, &[item.to_string()]);
        // Note JN4 (B2-3, B2-9): the sets whose share this edit empties, listed before it; the shares stay (HE3).
        // A handed file is never a pack's last raw map: `handoff` needs a `slot_of`, and a pack's raw map is a
        // `PackedInto` item (`items.rs`), whose own job the engine drops (`pack::plan`), so `gone` is `[item]` then.
        // The assert catches an engine change that breaks this (t5 Minor 2).
        debug_assert!(
            h.is_none() || gone.len() == 1,
            "a handed file is a pack's last raw map"
        );
        let lost = if h.is_some() {
            LostShares::default()
        } else {
            self.sets_sharing(&gone, &gone, &v.id)
        };
        let handed = h.clone();
        // Final review B-M7: the `pbr_fuzz` an explicit PBR pick wrote on the fuzz map, and its `auto_pbr` key, go
        // with it in this step: the pick was this set's (a value changed since is the user's and stays).
        let fuzz_step = self.fuzz_file(item) && super::shared_alpha::safe_subtype_write(self)(item);
        self.edit_docs(&format!("Remove from {i}"), None, true, move |p, s| {
            let mut auto = s.auto_pbr();
            if fuzz_step && auto.contains(&it) {
                if p.file_value(&it, "subtype") == Some(serde_json::json!(Subtype::PbrFuzz)) {
                    p.clear_file_value(&it, "subtype");
                }
                auto.retain(|a| a != &it);
                s.set_auto_pbr(&auto);
            }
            s.remove_member(&i, &it);
            if let Some(h) = &handed {
                hand_over(s, h);
            }
        });
        if let Some(h) = h {
            self.messages
                .notify(super::messages::Severity::Info, handoff_text(&h));
            return Ok(());
        }
        let name = self.item(item).map_or(item, |t| t.name.as_str());
        // By key (t4-r1): another file of the same name is not "it".
        let what = if lost.keys == [item] {
            "it".to_string()
        } else {
            list_ids(&lost.files)
        };
        if let Some(sentence) = lost_share_text(&lost, &what) {
            let text = format!("{name} is in no set now. {sentence}");
            self.messages.notify(super::messages::Severity::Info, text);
        }
        Ok(())
    }

    /// Review E10: why `remove_member(id, item)` would refuse, or `None`.
    pub fn remove_member_refusal(&self, id: &str, item: &str) -> Option<String> {
        self.remove_member_check(id, item).err()
    }

    /// `remove_member_refusal` for a member of `v`, whose view the caller has: a menu asks for each member, each frame.
    pub fn member_stays(&self, v: &SetView, member: &str) -> Option<String> {
        let ask = || {
            self.removes_none(member)?;
            leaves_locked_slot(v, member)
        };
        ask().err()
    }

    /// Why `item` can't be taken out of any set.
    fn removes_none(&self, item: &str) -> Result<(), String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        if self.is_packed(item) {
            return Err(PACKED_REMOVE.into());
        }
        Ok(())
    }

    /// `remove_member`'s refusals, in its order; the set's view when it may go ahead.
    fn remove_member_check(&self, id: &str, item: &str) -> Result<SetView, String> {
        self.removes_none(item)?;
        let Some(v) = self.view_of(id) else {
            return Err(format!("no set {id}"));
        };
        if !v.members.iter().any(|k| k == item) {
            return Err(format!("{item} is not in {}", v.id));
        }
        leaves_locked_slot(&v, item)?;
        Ok(v)
    }

    /// Note HE2: a set line (`add` or `remove`) naming a file that is gone from disk clears itself, with an Info line
    /// in Messages and no undo step of its own (undoing a clear would clear again at once). Run at the end of a full
    /// plan. Guards, so a drive or folder that is briefly away never wipes lines: the file must be editable, the plan
    /// must list items, the root must exist, and the file must really be absent. Borrows and `NoFilesLeft` keep their
    /// chips (Note HE3). One re-plan follows when a line went; it clears nothing more, so it cannot loop.
    pub(super) fn clear_deleted_lines(&mut self) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if !self.sets_editable() || self.items.is_empty() || !root.exists() {
            return;
        }
        let gone: Vec<(String, String)> = views(self)
            .iter()
            .flat_map(|v| {
                v.missing.iter().filter_map(|m| match m {
                    Missing::File(f) if !key_on_disk(&root, f) => Some((v.id.clone(), f.clone())),
                    _ => None,
                })
            })
            .collect();
        let mut cleared = false;
        for (id, f) in gone {
            let Some(doc) = self.sets_doc.as_mut() else {
                return;
            };
            if !doc.drop_entry(&id, &f) {
                continue;
            }
            cleared = true;
            self.messages.log(
                super::messages::Severity::Info,
                format!("{id}: {f} no longer exists, so it was cleared from the set"),
            );
        }
        // Note HF1: a no-set file gone from disk takes its entry with it.
        let gone_no_set: Vec<String> = self
            .sets_doc
            .as_ref()
            .map(|d| d.no_set())
            .unwrap_or_default()
            .into_iter()
            .filter(|k| !key_on_disk(&root, k))
            .collect();
        for k in gone_no_set {
            let Some(doc) = self.sets_doc.as_mut() else {
                return;
            };
            doc.set_no_set(&k, false);
            cleared = true;
            self.messages.log(
                super::messages::Severity::Info,
                format!("{k} no longer exists, so it was cleared from the textures in no set"),
            );
        }
        if cleared {
            // Not `replan_after_edit`: that claims a user edit (it clears the encoding note and the pending type
            // note). The document is marked dirty by `drop_entry`, so the usual save covers it.
            self.replan();
        }
    }

    /// Note DU1-DU2: drop entry `m` of set `id` that matches no file, as one step: a path leaves `add`/`remove`, a
    /// borrow is dropped, and an entry with no files left is deleted (`delete_set`).
    pub fn remove_missing(&mut self, id: &str, m: &Missing) -> Result<(), String> {
        if let Some(why) = self.sets_read_only_reason() {
            return Err(why);
        }
        let id = self.view_of(id).ok_or_else(|| format!("no set {id}"))?.id;
        match m.clone() {
            Missing::NoFilesLeft => {
                // Asked here too: `delete_set` gives its reason as a toast only.
                self.share_wait()?;
                if !self.delete_set(&id) {
                    return Err(format!("{id} could not be deleted"));
                }
            }
            Missing::File(f) => self.edit_docs("Remove from set", None, true, move |_, s| {
                s.drop_entry(&id, &f);
            }),
            // F3a Task 8: a locked slot keeps its borrow, dead or not.
            Missing::Borrow { slot, .. } if self.slot_locked(&id, slot) => {
                return Err(SLOT_LOCKED.into());
            }
            // Note JN6: unlike clearing a share that fills its slot (B2-12, `passed_on`), this passes nothing on: the
            // line filled nothing, so the sets sharing through it showed nothing before and still show nothing.
            Missing::Borrow { slot, .. } => {
                self.line_wait()?;
                self.edit_docs("Remove from set", None, true, move |_, s| {
                    s.set_borrow(&id, slot, None)
                })
            }
        }
        Ok(())
    }

    /// Why the sets take no edit, when they do not (the set edits' disabled reason): `None` exactly when
    /// `sets_editable()`. Every greyed set control shows this, never the banner (Note FN3).
    pub fn sets_read_only_reason(&self) -> Option<String> {
        self.project_read_only_reason()
            .or_else(|| self.renaming().map(String::from))
    }

    /// Why the project settings saved at once take no edit: `None` exactly when `project_editable()`.
    pub(crate) fn project_read_only_reason(&self) -> Option<String> {
        if self.project_editable() {
            return None;
        }
        if let Some(why) = self.toml_read_only_reason() {
            return Some(why);
        }
        Some(match self.sets_doc.as_ref().and_then(|d| d.error()) {
            Some(e) => format!("{READ_ONLY}: {e}"),
            None => READ_ONLY.into(),
        })
    }

    /// The refusal of a set edit that finds `sets_editable()` false.
    pub(super) fn sets_refusal(&self) -> String {
        self.sets_read_only_reason().unwrap_or_default()
    }

    /// Choose set `set`'s shader, or with `None` go back to Auto (M6 spec §7). Plans again.
    pub fn set_shader(&mut self, set: &str, choice: Option<SetShader>) {
        if !self.sets_editable() {
            return;
        }
        // Note NW9: the same pick is no edit, so the sub-type follow-up below must not run either.
        let current = self.sets_doc.as_ref().and_then(|d| {
            d.entries()
                .iter()
                .find(|e| same_id(&e.id, set))
                .and_then(|e| e.shader.clone())
        });
        if current == choice {
            return;
        }
        let id = set.to_string();
        if choice.as_ref().is_some_and(|s| s.builtin().is_none()) {
            let changes = self.release_shader_types(set);
            for key in &changes {
                self.history.normal_followed.remove(key);
            }
            self.edit_docs("Shader", None, true, move |p, d| {
                d.set_shader(&id, choice);
                if changes.is_empty() {
                    return;
                }
                d.edit_lists(|l| {
                    for key in changes {
                        p.clear_file_value(&key, "subtype");
                        l.put_pbr(&key, false);
                        l.put_skin(&key, None);
                        l.put_normal(&key, None);
                    }
                });
            });
            return;
        }
        let shader = choice.as_ref().and_then(SetShader::builtin);
        // Before anything is planned: a claim on a type the user changed since must clear nothing.
        let stale = self.stale_claims(set);
        // Note JS6: the pick's writes for the set's tangent-space normals are resolved once (`normal_plan`), so each key
        // gets one final value; R5's other entries stand.
        let super::normal_follow::NormalPlan {
            retype,
            writes: normals,
            off_auto_pbr,
            marker_off,
        } = self.normal_plan(
            set,
            shader,
            self.untouched_for_shader(set, shader, &stale.1),
        );
        let follow = self.diffuse_follow(set, shader, &stale.1);
        if let Some((item, why)) = follow
            .as_ref()
            .and_then(|f| Some((f.item.clone(), f.off.clone()?)))
        {
            return self.refuse(&item, "subtype", &why);
        }
        // Note FC1 R5: a sub-type the plan recorded on its own and nobody changed takes the chosen shader's type in
        // this step (the CLI never reads the set's shader, so `sdc.toml` must name it). Back to Auto it goes, and the
        // next settled plan records what the plan picks then.
        for k in &marker_off {
            self.history.normal_followed.remove(k);
        }
        let pick = move |p: &mut crate::project::ProjectDoc, d: &mut crate::sets_doc::SetsDoc| {
            d.set_shader(&id, choice);
            d.edit_lists(|l| {
                stale.0.iter().for_each(|k| l.put_skin(k, None));
                stale.1.iter().for_each(|k| l.put_pbr(k, false));
            });
            let before = d.auto_pbr();
            let mut auto = before.clone();
            for (k, new, pbr_step) in &retype {
                match new {
                    Some(v) => p.set_file_value(k, "subtype", v),
                    None => p.clear_file_value(k, "subtype"),
                }
                // Fuzz-9: the PBR step's own writes are listed in `auto_pbr`, so leaving PBR (or the diffuse's
                // Revert, `pbr_follow`) finds them; a value it clears leaves the list.
                if !*pbr_step {
                    continue;
                }
                if new.is_none() {
                    auto.retain(|a| a != k);
                } else if !auto.contains(k) {
                    auto.push(k.clone());
                }
            }
            for (k, st) in &normals {
                match st {
                    Some(st) => p.set_file_value(k, "subtype", &serde_json::json!(st)),
                    None => p.clear_file_value(k, "subtype"),
                }
            }
            auto.retain(|a| !off_auto_pbr.contains(a));
            if auto != before {
                d.set_auto_pbr(&auto);
            }
            super::normal_follow::relist(p, d, &normals);
        };
        let Some(f) = follow else {
            self.edit_docs("Shader", None, true, pick);
            return;
        };
        // The shader and the diffuse's sub-type (with Note DQ's recipe follow) are one step.
        self.batch_edit("Shader", |m| {
            m.edit_docs("Shader", None, true, pick);
            if let Some(to) = f.to {
                m.edit_subtype("Shader", &f.item, Some(to));
            }
            let tables = m.row_tables(&f.item);
            m.edit_docs("Shader", None, true, |p, s| {
                if f.clear {
                    tables.clear(p, &["subtype"]);
                }
                s.edit_lists(|l| {
                    l.put_skin(&f.item, f.record);
                    if f.record.is_none() || f.fuzz_step {
                        l.put_pbr(&f.item, f.fuzz_step);
                    }
                });
            });
        });
    }

    /// Only a matching record proves the previous shader wrote a type. A matching
    /// suggestion alone could just as well be the modder's choice.
    fn release_shader_types(&self, set: &str) -> Vec<String> {
        let (Some(view), Some(d)) = (self.view_of(set), self.sets_doc.as_ref()) else {
            return vec![];
        };
        let previous = d.auto_skin();
        let pbr = d.auto_pbr();
        let stale = self.stale_claims(set).1;
        let safe = super::shared_alpha::safe_subtype_write(self);
        view.members
            .iter()
            .filter_map(|key| {
                let st = self.own_type(key)?;
                let recorded = previous.get(key).is_some_and(|r| r.now == st)
                    || (!super::normal_follow::tangent(st)
                        && d.recorded_type(key) == Some(st.id()))
                    || self.untouched_normal(key).is_some()
                    || (pbr.contains(key) && !stale.contains(key));
                (recorded && safe(key)).then(|| key.clone())
            })
            .collect()
    }
    /// The members of set `set` whose entry of a shader pick (`auto_skin`), and whose claim in `auto_pbr`, no longer
    /// counts, whatever slot the file fills now: `[files]` holds another type than the pick wrote, or one no automatic
    /// step writes there. `pbr_albedo` is a PBR pick's alone, so its claim ends with that pick.
    fn stale_claims(&self, set: &str) -> (Vec<String>, Vec<String>) {
        let (Some(v), Some(s)) = (self.view_of(set), self.sets_doc.as_ref()) else {
            return Default::default();
        };
        let (skin, listed) = (s.auto_skin(), s.auto_pbr());
        let pbr_pick = super::normal_follow::explicit_pick(&v).is_some_and(Shader::is_pbr_family);
        let mut stale = (vec![], vec![]);
        for k in &v.members {
            let held = self.own_type(k);
            let changed = skin.get(k).is_some_and(|r| Some(r.now) != held);
            let writes = match held {
                Some(Subtype::PbrAlbedo) => pbr_pick,
                Some(Subtype::PbrFuzz) => self.fuzz_file(k),
                st => matches!(st, Some(Subtype::PbrNormal | Subtype::PbrEmissive)),
            };
            if changed {
                stale.0.push(k.clone());
            }
            if (changed || !writes) && listed.contains(k) {
                stale.1.push(k.clone());
            }
        }
        stale
    }

    /// Whether set member `key` is a file. A packed output is none, so what follows a dot in its key is no extension and
    /// its name says nothing about a map.
    fn is_file(&self, key: &str) -> bool {
        self.packed_job(key).is_none()
    }

    /// Fuzz-9: member `key` is the set's fuzz map.
    fn fuzz_file(&self, key: &str) -> bool {
        self.is_file(key) && is_fuzz_member(key)
    }

    /// Note FC1 R5: set `set`'s members, its own diffuse left out (`diffuse_follow`), whose recorded sub-type is untouched
    /// under the shader being left and whose pick under `shader` differs (`None`, Auto: the pick without a shader; the
    /// plan re-applies an automatic one); a locked slot's member too, as the engine's shader re-type ignored locks before
    /// FC1 (the lock guards its encoding). Each with the value to write (`None` under Auto, or an untouched `pbr_fuzz`
    /// under Advanced Skin, Note JE2: cleared), and whether it is the PBR step's own (Fuzz-9: it joins `auto_pbr`, or
    /// leaves it when cleared). In a set holding a fuzz map, an explicit PBR-family pick also types the fuzz map
    /// `pbr_fuzz` and the untouched members their PBR counterpart (`pbr_member_type`), and leaving that pick clears what
    /// it wrote. `stale`: the keys in `auto_pbr` that no longer count (`stale_claims`).
    fn untouched_for_shader(
        &self,
        set: &str,
        shader: Option<Shader>,
        stale: &[String],
    ) -> Vec<(String, Option<serde_json::Value>, bool)> {
        let views = views(self);
        let Some(v) = views.iter().find(|v| same_id(&v.id, set)) else {
            return vec![];
        };
        let chosen = super::normal_follow::explicit_pick(v);
        // Between picks the plan can still describe a shader the user has already left.
        let now = chosen.or_else(|| {
            v.shader
                .as_ref()
                .filter(|p| p.provenance != engine::shader::ShaderOrigin::Set)
                .and_then(|p| p.shader.builtin())
        });
        let held = |k: &String| {
            self.project
                .as_ref()
                .and_then(|p| p.file_value(k, "subtype"))
        };
        // Note DW1: a pinned diffuse keeps the set from turning skin, so its `_f` stays `pbr_fuzz`.
        let locked = locked_items(self);
        // Its own one, also where a borrow shows another in the slot.
        let diffuse = if v.is_group() {
            shader_member(self, v, SlotKind::Diffuse).map(|(k, _)| k.clone())
        } else {
            match own_fills(self, &v.members).remove(&SlotKind::Diffuse) {
                Some(SlotFill::Own { item }) => Some(item),
                _ => None,
            }
        };
        let pinned = diffuse.as_ref().is_some_and(|k| locked.contains_key(k));
        let skin = shader == Some(Shader::AdvancedSkin) && self.target == Target::Cs && !pinned;
        let stem = |k: &String| {
            Path::new(k)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        let fuzz_map = |k: &String| self.fuzz_file(k);
        // Fuzz-9: only a set holding a fuzz map takes the PBR step; one with its own `_f` keeps the fuzz map
        // untyped (Fuzz-4 lists it unused).
        let has_fuzz = v.members.iter().any(fuzz_map);
        // F16 (Note JQ53): a kept `_f` counts, a kept DDS too, so no `pbr_fuzz` is written. The GUI refuses an export folder
        // that is or holds the opened folder (HQ3, HQ5) and writes a CS PBR set under `textures\pbr\` (P14), so a kept
        // `x_f.dds` here is hand-made or an in-place `sdc convert`'s; the map is listed unused, as `sdc convert` into the
        // same export folder does. Pinned by `fuzz_follow::a_kept_f_beside_the_fuzz_map_is_the_sets_f_in_the_gui_and_the_cli`.
        let has_f = v.members.iter().filter(|k| self.is_file(k)).any(|k| {
            engine::group::split_suffix_with(&stem(k), &self.suffix_aliases)
                .suffix
                .as_deref()
                == Some("f")
        });
        let pbr_pick = has_fuzz && shader.is_some_and(Shader::is_pbr_family);
        // Final review B-I2: an explicit pick outside the PBR family, from a set read PBR (by Auto or a pick).
        let vanilla = |s: Shader| !s.is_pbr_family() && s != Shader::AdvancedSkin;
        let vanilla_pick =
            has_fuzz && now.is_some_and(Shader::is_pbr_family) && shader.is_some_and(vanilla);
        // Its way back: Auto after a chosen vanilla shader clears the untouched vanilla types `vanilla_pick` (or the
        // recorder under that shader) wrote, so the next settled plan records what Auto reads (FC1 R5's Auto rule);
        // the generic arm below keeps a value equal to the vanilla plan's pick.
        let vanilla_back = has_fuzz && shader.is_none() && chosen.is_some_and(vanilla);
        let auto_pbr: HashSet<String> = self
            .sets_doc
            .as_ref()
            .map(|s| s.auto_pbr().into_iter().filter(|k| !stale.contains(k)))
            .into_iter()
            .flatten()
            .collect();
        let held_type =
            |k: &String| held(k).and_then(|v| serde_json::from_value::<Subtype>(v).ok());
        let pbr_fuzz = serde_json::json!(Subtype::PbrFuzz);
        // Or one whose fuzz map left since: its diffuse is still listed (`DiffuseFollow::fuzz_step`). A set without
        // either, where only `pbr_follow` switched members, is left to it.
        let step_wrote = diffuse
            .as_ref()
            .is_some_and(|k| auto_pbr.contains(k) && held_type(k) == Some(Subtype::PbrAlbedo));
        let leaves_pbr = (has_fuzz || step_wrote)
            && chosen.is_some_and(Shader::is_pbr_family)
            && !shader.is_some_and(Shader::is_pbr_family);
        // Ruling R1: a member in a locked slot keeps its type (the pin guards its encoding), as in `pbr_follow` and
        // DW1.
        v.members
            .iter()
            .filter(|k| Some(*k) != diffuse.as_ref())
            .filter_map(|k| {
                // Fuzz-9: the fuzz map the user has typed nothing on, with no hand role and no `_f` beside it, is
                // the PBR fuzz texture. Fuzz-28: not a kept DDS, whose bytes a type cannot change.
                if pbr_pick
                    && !has_f
                    && !locked.contains_key(k)
                    && fuzz_map(k)
                    && held(k).is_none()
                    && self
                        .project
                        .as_ref()
                        .is_some_and(|p| p.file_value(k, engine::helper::ROLE_FIELD).is_none())
                    && self.item(k).is_some_and(|i| !i.kept_dds())
                {
                    return Some((k.clone(), Some(pbr_fuzz.clone()), true));
                }
                // Leaving the pick: what the step wrote and nobody changed since (an edit drops the key from
                // `auto_pbr`, DU8's rule) goes, under Auto or a shader outside the PBR family. A member in a locked
                // slot keeps it (ruling R1; final review B-M1), and its key stays listed.
                if leaves_pbr && auto_pbr.contains(k) && !locked.contains_key(k) {
                    let wrote = held_type(k).is_some_and(|st| {
                        (st == Subtype::PbrFuzz && fuzz_map(k))
                            || [Subtype::PbrNormal, Subtype::PbrEmissive].contains(&st)
                    });
                    if wrote {
                        return Some((k.clone(), None, true));
                    }
                }
                if !self.untouched_subtype(k, now) {
                    return None;
                }
                // Note JE2: under Advanced Skin an untouched `pbr_fuzz` is the skin fuzz mask, which packs into the
                // `_rfaos` G channel only while no sub-type is written (Note DR2): clear it. shortcut: a set with a
                // `_fuzz`/`_sheen` map keeps its `_f` as `pbr_fuzz` (DR7), so the next plan records it again in a
                // step of its own; check the set's raw maps here if that shows up.
                if skin && held(k) == Some(pbr_fuzz.clone()) {
                    return Some((k.clone(), None, false));
                }
                // Fuzz-9, Fuzz-27: `member_subtype` maps no `glow` under a PBR-family shader,
                // so the untouched members take their PBR counterpart here (the pick is the user's act, and leaving it reverts the type).
                if pbr_pick && !locked.contains_key(k) {
                    if let Some(st) = held_type(k).and_then(pbr_member_type) {
                        return Some((k.clone(), Some(serde_json::json!(st)), true));
                    }
                }
                // Final review B-I2: the mirror for an explicit pick outside the PBR family. `member_subtype` keeps a
                // PBR type under a vanilla shader (JQ16), so an untouched PBR type FC1 recorded while the set was
                // read PBR takes its vanilla counterpart here. Not listed in `auto_pbr`: the value is what the new
                // shader's recorder writes (DU8), and a later PBR pick maps it back through the arm above.
                if vanilla_pick && !locked.contains_key(k) {
                    // `normal_plan` alone takes it back; the arm below would give it Eye's `msn`.
                    if held_type(k) == Some(Subtype::PbrNormal) {
                        return None;
                    }
                    if let Some(st) = held_type(k).and_then(vanilla_member_type) {
                        return Some((k.clone(), Some(serde_json::json!(st)), false));
                    }
                }
                if vanilla_back
                    && !locked.contains_key(k)
                    && held_type(k).is_some_and(|st| pbr_member_type(st).is_some())
                {
                    return Some((k.clone(), None, false));
                }
                let new = self.auto_pick(k, shader).map(|st| serde_json::json!(st));
                (new.is_some() && new != held(k))
                    .then(|| (k.clone(), new.filter(|_| shader.is_some()), false))
            })
            .collect()
    }

    /// Note PW: what choosing `shader` for set `set` does to its own diffuse: the type is the first one the shader's table
    /// reads, whatever is there. Auto (`None`) gives back what the entry in `auto_skin` holds; with none it touches
    /// nothing. A borrowed, a pinned (DU11) and a shared-table diffuse stay. Text of its type that can't be used refuses the
    /// pick (Note PV): the user picked a shader, not a type to put in its place. `stale` as in `untouched_for_shader`.
    fn diffuse_follow(
        &self,
        set: &str,
        shader: Option<Shader>,
        stale: &[String],
    ) -> Option<DiffuseFollow> {
        let views = views(self);
        let v = views.iter().find(|v| same_id(&v.id, set))?;
        let (item, resolved) = shader_member(self, v, SlotKind::Diffuse)?;
        if shader.is_some_and(|s| !s.is_available(self.target))
            || locked_items(self).contains_key(item)
            || self.goes_to_shared(item, "subtype")
        {
            return None;
        }
        let held = self.own_type(item);
        let sets = self.sets_doc.as_ref()?;
        let mut listed = sets.auto_skin().remove(item);
        // Up to 3.6 a PBR pick beside a fuzz map listed the diffuse in `auto_pbr`, and Auto cleared it.
        let claimed = sets.auto_pbr_has(item) && !stale.contains(item);
        if listed.is_none() && held == Some(Subtype::PbrAlbedo) && claimed {
            listed = Some(DiffuseRecord {
                before: Subtype::Diffuse,
                written: false,
                now: Subtype::PbrAlbedo,
            });
        }
        let listed = listed.filter(|r| Some(r.now) == held);
        let to = match shader {
            Some(s) => types_read(s, self.target, SlotKind::Diffuse).next(),
            None => listed.map(|r| r.before),
        };
        let to = to.filter(|_| to != held);
        let clear = shader.is_none() && listed.is_some_and(|r| !r.written);
        let record = shader.and(match (listed, to) {
            (Some(r), to) => Some(DiffuseRecord {
                now: to.unwrap_or(r.now),
                ..r
            }),
            (None, Some(now)) => Some(DiffuseRecord {
                before: held.unwrap_or(resolved),
                written: held.is_some(),
                now,
            }),
            (None, None) => None,
        });
        let off = (to.is_some() || clear).then(|| {
            let stored = record.is_none() || sets.project_is_table();
            self.type_wait(&self.dirty_folded(), item)
                .or((!stored).then_some(NO_RECORD))
                .map(String::from)
                .or_else(|| {
                    let tables = self.row_tables(item);
                    let place = tables.skipped(self.project.as_ref()?, "subtype")?;
                    Some(super::file_tables::unusable(&place))
                })
                .or_else(|| self.type_change_off(item, to, &|| self.view_index()))
        });
        // Asked also where the type stays: the pick can still have an entry to write.
        let unstored = || {
            let place = sets.record_blocked(item, record?)?;
            Some(super::file_tables::unusable_in(&place, "sdc-project.toml"))
        };
        let fuzz = || v.members.iter().any(|k| self.fuzz_file(k));
        let pbr = shader.is_some_and(Shader::is_pbr_family);
        Some(DiffuseFollow {
            item: item.clone(),
            to,
            clear,
            record,
            fuzz_step: pbr && record.is_some() && fuzz(),
            off: off.flatten().or_else(unstored),
        })
    }

    /// F3b D2/D3: rename set `set`'s outputs to `name` (`None` restores the names that mirror the sources). Only a
    /// PBR set on CS takes a name (Note HJ1): it writes its PGPatcher `rename` key, a file name or a whole path
    /// (HJ5; `rename_value`); the outputs and the JSON follow the prefix. Any other set refuses a name; `None` still
    /// clears an old `output_name` (HJ2). A re-plan follows; inside `batch_edit` it joins the batch.
    pub fn set_output_name(&mut self, set: &str, name: Option<&str>) -> Result<(), String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        let Some(v) = self.view_of(set) else {
            return Err(format!("no set {set}"));
        };
        let name = name.map(strip_lead).filter(|n| !n.is_empty());
        let id = v.id.clone();
        if v.is_group() {
            if let Some(n) = name {
                check_output_name(n)?;
            }
            self.edit_docs("Rename outputs", None, true, move |_, d| {
                d.set_output_name(&id, name)
            });
        } else if self.renames_outputs(&v) {
            let value = name
                .map(|n| rename_value(&v, n).map(Value::String))
                .transpose()?;
            self.edit_docs("Rename outputs", None, true, move |_, d| {
                d.set_value(&id, "rename", value);
                d.set_output_name(&id, None);
            });
        } else if name.is_none() {
            // An old `output_name` (HJ2) can still be cleared.
            self.edit_docs("Rename outputs", None, true, move |_, d| {
                d.set_output_name(&id, None)
            });
        } else {
            return Err("output names are for PGPatcher PBR sets".into());
        }
        Ok(())
    }

    /// F3b: set `set`'s `output_name`, if it has one (on a CS PBR set it is ignored; the set editor says so).
    pub fn output_name_of(&self, set: &str) -> Option<String> {
        #[cfg(feature = "test-hooks")]
        super::count_identity_work();
        let entries = self.sets_doc.as_ref()?.entries();
        entry_of(&entries, set)?.output_name.clone()
    }

    /// F3b: remove set `set`'s `output_name` only (its PGPatcher `rename` stays).
    pub fn clear_output_name(&mut self, set: &str) {
        if !self.sets_editable() {
            return;
        }
        let id = set.to_string();
        self.edit_docs("Clear output name", None, true, move |_, d| {
            d.set_output_name(&id, None)
        });
    }

    /// Several keys of one set as one undo step and one plan (the Subsurface tick and Type row write two). One key keeps
    /// `set_json_value`'s merge with the edit before it.
    pub fn set_json_values(&mut self, set: &str, edits: Vec<(String, Option<Value>)>) {
        self.set_and_fill(set, edits, vec![]);
    }

    /// `set_json_values`, with the companion values `fills` in the same step.
    fn set_and_fill(
        &mut self,
        set: &str,
        mut edits: Vec<(String, Option<Value>)>,
        fills: Vec<(String, Option<Value>)>,
    ) {
        if !self.skyrim_active(set) {
            return;
        }
        let own = edits.len();
        edits.extend(fills);
        if let [(k, v)] = edits.as_slice() {
            return self.set_json_value(set, k, v.clone());
        }
        if edits.is_empty() || !self.sets_editable() {
            return;
        }
        let label = format!(
            "Change {}",
            edits
                .iter()
                .map(|(k, _)| k.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        // Note RG: the slot rule reads the plan before the batch, whose own writes then unsettle it. A slot it refuses
        // refuses the whole batch, so none of it is half written.
        let slots = edits.iter().filter(|(k, _)| game_slot_key(k).is_some());
        let paths = slots.filter_map(|(_, v)| v.as_ref()?.as_str().map(strip_lead));
        let paths: Vec<&str> = paths.filter(|p| !p.is_empty()).collect();
        if !paths.is_empty() {
            let follow = |m: &Self, p: &str| m.can_follow(set, m.source_at(p).as_ref());
            let ready = self.slot_write_wait();
            let ready = ready.and_then(|()| paths.iter().try_for_each(|p| follow(self, p)));
            if let Err(why) = ready {
                return self.slot_write_refused(why);
            }
        }
        self.batch_edit(&label, |m| {
            for (i, (k, v)) in edits.into_iter().enumerate() {
                m.write_json_value(set, &k, v, i >= own);
            }
        });
    }

    /// Note NA2: the edits of a TruePBR control (the set editor's card, the JSON editor) as `set_json_values` makes
    /// them, plus the companion values a switch turned on brings (`pgp::settings::enable_fills`): the same undo step.
    /// Only a companion that is unset or zero in the set is filled. Paste, undo and Problems fixes call
    /// `set_json_value(s)` and write only what they hold.
    pub fn set_json_from_control(&mut self, set: &str, mut edits: Vec<(String, Option<Value>)>) {
        // A switch unticked (`Null`) stores an explicit off, which beats the auto value, where removing its key would
        // let the members switch it on again (AJ8).
        if edits.iter().any(|(_, v)| *v == Some(Value::Null)) {
            let view = self.view_of(set);
            for (key, v) in edits.iter_mut().filter(|(_, v)| *v == Some(Value::Null)) {
                let back = view.as_ref().is_some_and(|x| self.comes_back(x, key));
                *v = back.then_some(Value::Bool(false));
            }
        }
        let mut fills = vec![];
        // The card calls this every frame, mostly with no edit: look the set up only for a switch turned on.
        let switched_on = edits.iter().any(|(_, v)| *v == Some(Value::Bool(true)));
        if let Some(v) = switched_on.then(|| self.view_of(set)).flatten() {
            // A texture-set value of the wrong type is left out of the settings, but it stays the user's.
            let mut unreadable: Vec<&str> = v.cs_txst.as_deref().map_or(vec![], |b| {
                super::cs_pbr::PGP_MAP
                    .iter()
                    .filter(|(cs, _)| b.bad.iter().any(|k| k == cs))
                    .map(|&(_, pgp)| pgp)
                    .collect()
            });
            // Note NS13: a companion the TOML holds as a table, a non-finite float or a value a texture-set block hides
            // reads as absent or null, but the setter would replace it: the raw document decides.
            if let Some(doc) = self.sets_doc.as_ref() {
                unreadable.extend(
                    crate::pgp::settings::COMPANIONS
                        .iter()
                        .flat_map(|&(_, keys)| keys.iter().copied())
                        .filter(|k| !doc.fillable(&v.id, k)),
                );
            }
            fills = crate::pgp::settings::enable_fills(&edits, &v.settings, &unreadable);
        }
        self.set_and_fill(set, edits, fills);
    }

    /// Whether the members of `v` would switch `key` on with it removed; for a subsurface mode, either mode.
    fn comes_back(&self, v: &SetView, key: &str) -> bool {
        use crate::pgp::settings::FOLIAGE_KEY;
        let mode = |k: &str| k == "subsurface" || k == FOLIAGE_KEY;
        let mut without = v.settings.clone();
        without.remove(key);
        let hint = super::auto_flags::hint(self, v);
        let auto = super::auto_flags::auto_flags_for(v.json, feature_slots(v), &without, &hint);
        auto.iter()
            .any(|(a, _)| *a == key || (mode(a) && mode(key)))
    }

    /// Note FN5: turn feature `f` of set `set` off as a step of its own, named for what it does, so one undo brings the
    /// feature back.
    pub fn turn_feature_off(&mut self, set: &str, f: crate::pgp::settings::Feature) {
        use crate::pgp::settings::{feature_key, Feature, FOLIAGE_KEY};
        let key = feature_key(f);
        let label = format!("Turn off {}", key.trim_end_matches("_on"));
        self.batch_edit(&label, |m| {
            m.set_json_value(set, key, Some(Value::Bool(false)));
            // Subsurface is either key (Note TA7).
            if f == Feature::Subsurface {
                m.set_json_value(set, FOLIAGE_KEY, None);
            }
        });
    }

    /// A click that turns a match on or off (`matchN` of set `set`) as a step of its own (final wave Group 4): it never
    /// merges with the edit before it, as `set_json_value` does per set and key for typing, so one Undo takes back one
    /// click.
    pub fn toggle_match(&mut self, set: &str, key: &str, v: Option<Value>) {
        self.batch_edit(&format!("Change {key}"), |m| m.set_json_value(set, key, v));
    }

    /// Note RG4: why no path is written in a slot now: which texture it names is known only on the plan of these
    /// documents. A plan that is out of date (or failed) with none running is started here,
    /// or no later try would get through either.
    fn slot_write_wait(&mut self) -> Result<(), String> {
        match self.pick_waits() {
            None => Ok(()),
            Some(PICK_PLANNING) => Err(STILL_PLANNING.into()),
            Some(_) => {
                self.replan();
                Err(PLAN_AGAIN.into())
            }
        }
    }

    /// Note RG3: what a slot follows when `path` is written there: the texture written at that path, when it is one.
    fn source_at(&self, path: &str) -> Option<SlotSource> {
        match sources_at(self, path).as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        }
    }

    /// Note RG4: refused when set `set` can't store that a slot follows `source`: the path alone would go out of date.
    fn can_follow(&self, set: &str, source: Option<&SlotSource>) -> Result<(), String> {
        let can = |d: &crate::sets_doc::SetsDoc| d.can_link(set);
        if source.is_none() || self.sets_doc.as_ref().is_none_or(can) {
            return Ok(());
        }
        Err(NO_SLOT_LINKS.into())
    }

    /// A refused slot write of a caller with no place of its own for the reason.
    fn slot_write_refused(&mut self, why: String) {
        self.status_line.clone_from(&why);
        self.messages
            .notify(super::messages::Severity::Warning, why);
    }

    /// Note RG4: the one write of a game slot's `slotN`: its string (`""` clears, `None` removes it) and the texture it
    /// follows, as one undo step. A `source` of `None` looks the string up: it follows the texture written there when
    /// exactly one is, and stays text otherwise. Writing what the slot already follows is no edit. For a path the caller
    /// has asked `slot_write_wait`. Refused, with nothing written, when the set can't store the texture (`can_follow`).
    fn write_slot(
        &mut self,
        set: &str,
        n: u8,
        path: Option<String>,
        source: Option<SlotSource>,
        merge: Option<String>,
        replan: bool,
    ) -> Result<(), String> {
        if !self.skyrim_active(set) {
            return Err(GROUP_SLOTS.into());
        }
        let named = path.as_deref().filter(|p| !p.is_empty());
        let now = named.and_then(|_| self.view_of(set)).and_then(|v| {
            let whole = v.linked.get(&n).is_none_or(|l| l.broken.is_none());
            let r = v.slot_refs.get(&n).filter(|_| whole)?;
            Some((r.source.clone(), slot_string(&v.settings, n)?.to_string()))
        });
        let kept = |p: &str| {
            now.as_ref().is_some_and(|(s, at)| match &source {
                Some(new) => s.same(new),
                None => slot_path_key(at) == slot_path_key(p),
            })
        };
        if named.is_some_and(kept) {
            return Ok(());
        }
        let source = source.or_else(|| self.source_at(named?));
        self.can_follow(set, source.as_ref())?;
        let id = set.to_string();
        self.edit_docs(&format!("Change slot{n}"), merge, replan, move |_, d| {
            d.set_slot(&id, n, path.as_deref(), source.as_ref())
        });
        // A path can cover or uncover a record's normal, or change a shared roughness's normal: the engine reads both.
        if !replan {
            self.replan_if_unsettled();
        }
        Ok(())
    }

    /// Q116: the × of a key Tessalith does not know.
    pub fn remove_unknown_key(&mut self, set: &str, key: &str) {
        if !self.sets_editable() || !self.skyrim_active(set) {
            return;
        }
        let doc = self.sets_doc.as_ref();
        if !doc.is_some_and(|d| d.can_remove_unknown(set, key)) {
            let why = format!(
                "{key} was not removed: the name stands more than once in sdc-project.toml. Remove it there by hand."
            );
            self.messages
                .notify(super::messages::Severity::Warning, why);
            return;
        }
        let (set, k) = (set.to_string(), key.to_string());
        self.edit_docs(&format!("Change {key}"), None, replans(key), move |_, d| {
            d.remove_unknown(&set, &k)
        });
    }

    /// The card a set is by now, from the id and files it had: the one card that holds its files, whatever its id (a swap
    /// gives an id to another set); with no such card, the card with the id. Never by key, which a plan can give another.
    pub fn set_again(&self, id: &str, files: &[String]) -> Option<super::SetTarget> {
        let views = views(self);
        // A packed output is no file: its key follows its sources' names, so after a swap another set's pack has it.
        let mut holding = views.iter().filter(|v| {
            let packed = |f: &str| self.item(f).is_some_and(|i| i.kind == ItemKind::Packed);
            let mut sources = files.iter().filter(|f| !packed(f));
            sources.any(|f| v.members.contains(f))
        });
        let only = match (holding.next(), holding.next()) {
            (Some(one), None) => Some(one),
            _ => None,
        };
        only.or_else(|| views.iter().find(|v| same_id(&v.id, id)))
            .map(super::SetTarget::view)
    }

    /// A JSON value of set `set`. Material values do not plan; match fields do (P7). A game slot's command goes by the
    /// one rule for it (`write_slot`, Note RG4); what the rule refuses changes nothing, with the reason in Messages.
    pub fn set_json_value(&mut self, set: &str, key: &str, v: Option<Value>) {
        self.write_json_value(set, key, v, false);
    }

    /// `set_json_value`; with `fill`, for a companion value a tick brings along (`SetsDoc::fill_value`).
    fn write_json_value(&mut self, set: &str, key: &str, v: Option<Value>, fill: bool) {
        if !self.skyrim_active(set) {
            return;
        }
        if !self.sets_editable() {
            return;
        }
        // DECISIONS AF6: a locked slot's command is changed by nothing, the JSON editor's x on its pill included.
        let slot = key.strip_prefix("slot").and_then(|n| n.parse::<u8>().ok());
        if slot.is_some_and(|n| self.slot_locked(set, n)) {
            return;
        }
        let replan = replans(key);
        let v = match v {
            Some(Value::String(t)) if is_path_key(key) => Some(Value::from(strip_lead(&t))),
            v => v,
        };
        let merge = super::history::merge_key(v.as_ref(), format!("{set}:{key}"));
        if let (Some(n), None | Some(Value::String(_))) = (game_slot_key(key), &v) {
            let path = v.and_then(|v| v.as_str().map(str::to_string));
            if !self.batch && path.as_ref().is_some_and(|p| !p.is_empty()) {
                if let Err(why) = self.slot_write_wait() {
                    return self.slot_write_refused(why);
                }
            }
            if let Err(why) = self.write_slot(set, n, path, None, merge, false) {
                self.slot_write_refused(why);
            }
            return;
        }
        let (set, k) = (set.to_string(), key.to_string());
        self.edit_docs(&format!("Change {key}"), merge, replan, move |_, d| {
            if fill {
                d.fill_value(&set, &k, v)
            } else {
                d.set_value(&set, &k, v)
            }
        });
    }

    /// A slot command (spec §4.2). A path is checked first; the reason comes back when it is refused. One step each
    /// (no merge: F3a Task 8), refused on a locked slot and, for a path or a link, until the plan is settled (Note RG4;
    /// `is_plan_wait` knows that reason).
    pub fn set_slot_command(
        &mut self,
        set: &str,
        slot: u8,
        cmd: SlotCommand,
    ) -> Result<(), String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        if !self.skyrim_active(set) {
            return Err(GROUP_SLOTS.into());
        }
        if !(1..=8).contains(&slot) {
            return Err(format!("slot{slot}: there are slots 1 to 8"));
        }
        if self.slot_locked(set, slot) {
            return Err(SLOT_LOCKED.into());
        }
        // Before `borrows_slot`: a line can look dead until the plan lands.
        if matches!(cmd, SlotCommand::FromSet | SlotCommand::Clear)
            && self.borrow_line(set, slot).is_some()
        {
            self.line_wait()?;
        } else if matches!(cmd, SlotCommand::Path(_)) {
            // A link asks with the menu's own words (`member_game_path`); a command without a path needs no plan.
            self.slot_write_wait()?;
        }
        // Note HC7: `slotN` alone leaves a borrow in the slot. The plan reads borrows (the bake), so this one re-plans.
        let borrower = self.view_of(set).filter(|v| v.borrows_slot(slot));
        if let (Some(v), SlotCommand::FromSet | SlotCommand::Clear) = (borrower, &cmd) {
            return self.clear_borrow(v, slot);
        }
        let key = format!("slot{slot}");
        // Removing a slot key can uncover a record-derived normal used by the engine.
        let replan = matches!(cmd, SlotCommand::RemoveSlotKey);
        let mut source = None;
        let path = match cmd {
            SlotCommand::FromSet | SlotCommand::RemoveSlotKey => None,
            SlotCommand::Clear => Some(String::new()),
            SlotCommand::Link(item) => {
                let found = member_game_path(self, &item);
                if found.is_err() {
                    // The reason is the menu's; this starts the plan it waits for.
                    let _ = self.slot_write_wait();
                }
                let p = found?;
                source = source_of(self, &item);
                Some(p)
            }
            SlotCommand::Path(p) => {
                let p = strip_lead(&p);
                check_rel_path(p, &key).map_err(|e| e.0)?;
                if !p.to_ascii_lowercase().ends_with(".dds") {
                    return Err(format!("{key}: the path must end in .dds"));
                }
                Some(p.replace('/', "\\"))
            }
        };
        self.write_slot(set, slot, path, source, None, replan)
    }

    /// Item 17 (DECISIONS AG98): files dropped from Explorer on slot card `slot` of set `set`. The first file, when it
    /// is a texture of the open folder that fills that slot, moves in as the Sets column's move does (`drop_choice`
    /// with Move: Replace / Cancel on a filled slot, refused on a locked one). Nothing is ever copied: a file outside
    /// the folder is refused, and Share or Duplicate are not offered.
    pub fn drop_file_on_slot(
        &mut self,
        set: &str,
        slot: SlotKind,
        paths: &[PathBuf],
    ) -> SlotFileDrop {
        let note = (paths.len() > 1).then_some(ONLY_FIRST_FILE);
        let refused = |why: String| SlotFileDrop {
            item: None,
            outcome: DropOutcome::Refused(why),
            note,
        };
        let Some(first) = paths.first() else {
            return refused("nothing was dropped".into());
        };
        let name = first.file_name().map_or_else(
            || first.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        // Explorer's case can differ from the folder walk's: compare without case, `/` for `\`.
        let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
        let rel = self.root.as_deref().and_then(|r| {
            let (r, f) = (norm(r), norm(first));
            f.strip_prefix(&format!("{}/", r.trim_end_matches('/')))
                .map(str::to_string)
        });
        let Some(rel) = rel else {
            return refused(format!(
                "{name} is outside the open folder; files are never copied"
            ));
        };
        let Some(it) = self.items.iter().find(|i| i.key.to_lowercase() == rel) else {
            return refused(format!("{name} is not a texture of the open folder"));
        };
        let key = it.key.clone();
        let target = self.view_of(set);
        let incoming = target.as_ref().and_then(|v| v.incoming(self, it));
        if let Some(group) = target
            .as_ref()
            .filter(|v| v.is_group() && incoming != Some(slot))
        {
            return refused(format!("Choose a file for {}.", group.slot_label(slot)));
        }
        match incoming {
            // Note AO: a card is a PGPatcher slot; slot 7's takes `_cnr` or `_f`.
            Some(k) if k.shares_card(slot) => {}
            Some(k) => {
                return refused(format!(
                    "{name} goes in the {} slot, not {}",
                    k.label(),
                    slot.label()
                ))
            }
            None => {
                return refused(format!(
                    "{name} fills no slot row; drag it onto the set in the Sets column"
                ))
            }
        }
        let outcome = if self.set_of_item(&key).is_some_and(|f| same_id(&f.id, set)) {
            DropOutcome::Joined
        } else if let Some(why) = target.and_then(|t| {
            // The slot 3/7 clash guard `drop_on_set` applies (AG99).
            slot_conflict(&t.slots.keys().copied().collect::<Vec<_>>(), incoming?)
        }) {
            DropOutcome::Refused(why)
        } else {
            self.drop_choice(&key, set, DropChoice::Move)
        };
        SlotFileDrop {
            item: Some(key),
            outcome,
            note,
        }
    }

    /// Item 18 (DECISIONS AG99): move the ticked proposals of `fill_proposals` into set `set` as one step and one
    /// plan, each emptying its slot first. A blocked row (a locked slot, …) is never applied. Returns how many moved.
    pub fn fill_from_names(&mut self, set: &str, ticked: &[String]) -> Result<usize, String> {
        let v = self.editable_view(set)?;
        self.share_wait()?;
        // (item, slot, what fills that slot now, the slot the item lends).
        let moves: Vec<_> = fill_proposals(self, set)
            .into_iter()
            .filter(|r| r.blocked.is_none() && ticked.contains(&r.item))
            .map(|r| {
                let lent = self.lent_slot(&r.item);
                (r.item, r.slot, v.slots.get(&r.slot).cloned(), lent)
            })
            .collect();
        if moves.is_empty() {
            return Err("nothing to fill".into());
        }
        let kept: Vec<_> = (moves.iter())
            .map(|(item, slot, old, _)| self.keeps_slot(&v, Some(*slot), old.as_ref(), item))
            .collect();
        let (id, n) = (v.id, moves.len());
        self.edit_docs(&format!("Fill {id} from names"), None, true, move |_, s| {
            for (item, slot, existing, lent) in &moves {
                clear_slot(s, &id, Some(*slot), existing);
                s.add_member(&id, item);
                // Note JN2 (B2-1): the sets sharing the moved file's slot follow it, in this step (as HF4/HS13 do for
                // a rename).
                if let Some((l, n)) = lent {
                    s.retarget_slot_borrows(l, *n, &id);
                }
            }
        });
        for text in kept {
            self.note_kept(text);
        }
        Ok(n)
    }
}

/// Item 17: what a file drop on a slot card did. `item` is the texture it named, when it is one of the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotFileDrop {
    pub item: Option<String>,
    pub outcome: DropOutcome,
    pub note: Option<&'static str>,
}

/// Item 17: several files dropped on one slot.
pub const ONLY_FIRST_FILE: &str = "only the first file was used";

/// Item 18: one row of the Fill from names dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FillProposal {
    pub item: String,
    /// The file name.
    pub name: String,
    pub slot: SlotKind,
    /// The file name of what fills that slot now.
    pub replaces: Option<String>,
    /// What fills it: two files, or an own and a shared one, can have the same name.
    pub occupant: Option<SlotFill>,
    /// Why the row cannot be ticked: "locked" for a locked slot, else the move's own refusal.
    pub blocked: Option<String>,
}

/// Item 18 (DECISIONS AG99): the textures of set `set`'s folder that are not its members and whose name is the set's
/// base name plus a tail the engine recognises (its §6.1 suffixes and §4.4 vocabulary, through `base_of`), each with
/// the slot its sub-type fills. By item key; a second file for one slot is blocked.
pub fn fill_proposals(m: &AppModel, set: &str) -> Vec<FillProposal> {
    let views = views(m);
    let Some(v) = views.iter().find(|v| same_id(&v.id, set)) else {
        return vec![];
    };
    // The base name of the diffuse's file (a renamed set keeps its files' names), else of the set's id.
    if v.is_group() {
        return vec![];
    }
    let src = match v.slots.get(&SlotKind::Diffuse) {
        Some(SlotFill::Own { item }) => {
            let stem = Path::new(item)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            format!("{}/{}", dir_of(item), base_of(&stem))
        }
        _ => v.id.clone(),
    };
    let (dir, base) = (dir_of(&src), src.rsplit('/').next().unwrap_or(&src));
    let mut cands: Vec<&TextureItem> = m
        .items
        .iter()
        .filter(|i| i.kind != ItemKind::Packed && !v.members.contains(&i.key))
        .filter(|i| dir_of(&i.key).eq_ignore_ascii_case(dir))
        .filter(|i| i.shader_map())
        .filter(|i| {
            let stem = Path::new(&i.key)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            stem.len() > base.len() && base_of(&stem).eq_ignore_ascii_case(base)
        })
        .collect();
    cands.sort_by(|a, b| a.key.cmp(&b.key));
    let name_of = |k: &str| m.item(k).map_or(k.to_string(), |i| i.name.clone());
    // Grows with each accepted row, so a batch cannot add both halves of a slot 3/7 clash (AG99).
    let mut existing: Vec<SlotKind> = v.slots.keys().copied().collect();
    let mut taken = BTreeSet::new();
    cands
        .into_iter()
        .filter_map(|i| {
            let slot = slot_of(i)?;
            let occupant = v.slots.get(&slot).cloned();
            let replaces = occupant.as_ref().and_then(SlotFill::item).map(name_of);
            let blocked = if v.locked(slot) {
                Some("locked".to_string())
            } else if !taken.insert(slot) {
                Some("another file above takes this slot".to_string())
            } else {
                // The move's own checks, as `drop_choice` makes them (a packed occupant, leaving a locked slot, …).
                slot_conflict(&existing, slot).or_else(|| {
                    m.occupant(v, Some(slot), None)
                        .and_then(|_| m.choice_allowed(&i.key, v, Some(slot), DropChoice::Move))
                        .err()
                })
            };
            if blocked.is_none() {
                existing.push(slot);
            }
            Some(FillProposal {
                item: i.key.clone(),
                name: i.name.clone(),
                slot,
                replaces,
                occupant,
                blocked,
            })
        })
        .collect()
}

/// Whether `item` writes an output of its own: it has a job and is neither a raw packing source (packed, or a raw map
/// nothing packs: a DDS one never is) nor a helper. A record-only slot (`_s` backlight, env mask, cubemap) has no
/// `slot_of` but writes a file like any other, so the output key must not depend on the slot.
pub(crate) fn writes_own_output(item: &TextureItem) -> bool {
    use engine::policy::JobStatus;
    let written =
        |j: &engine::policy::ResolvedJob| !matches!(j.status, JobStatus::PackingInput { .. });
    item.job.as_ref().is_some_and(written)
        && !matches!(item.status, ItemStatus::PackedInto(_))
        && item.kind != ItemKind::Helper
}

#[cfg(test)]
thread_local! {
    pub(super) static OWNER_SCANS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The engine key of the output `item` writes: its file, or its set and recipe for a packed output. `None` for an
/// item that writes no output of its own.
pub fn item_output_key(views: &[SetView], item: &TextureItem) -> Option<OutputKey> {
    writes_own_output(item).then_some(())?;
    if item.kind != ItemKind::Packed {
        return Some(OutputKey::File(item.key.clone()));
    }
    // Ruling 3b-F6: the producing set is the one the packed output is a member of, also when a borrow holds the slot
    // its card would fill.
    #[cfg(test)]
    OWNER_SCANS.set(OWNER_SCANS.get() + 1);
    let set = views.iter().find(|v| v.members.contains(&item.key))?;
    member_output_key(set, item)
}

/// The member's source set is already known in the picker and the slot index.
pub(super) fn member_output_key(set: &SetView, item: &TextureItem) -> Option<OutputKey> {
    if item.kind == ItemKind::Packed {
        Some(OutputKey::Packed {
            set: set.id.clone(),
            suffix: recipe_suffix(item)?,
        })
    } else {
        Some(OutputKey::File(item.key.clone()))
    }
}

/// Item key → the id of the first view, in display order, it is a member of: the set `item_output_key` names for a
/// packed output, built once for a loop over every item.
pub(crate) fn packed_owners(views: &[SetView]) -> HashMap<&str, &str> {
    let mut out = HashMap::new();
    for v in views {
        for item in &v.members {
            out.entry(item.as_str()).or_insert(v.id.as_str());
        }
    }
    out
}

/// `item_output_key` with the owners `packed_owners` built.
pub(crate) fn item_output_key_in(
    owners: &HashMap<&str, &str>,
    item: &TextureItem,
) -> Option<OutputKey> {
    writes_own_output(item).then_some(())?;
    if item.kind != ItemKind::Packed {
        return Some(OutputKey::File(item.key.clone()));
    }
    let suffix = recipe_suffix(item)?;
    let set = owners.get(item.key.as_str())?.to_string();
    Some(OutputKey::Packed { set, suffix })
}

/// Remove the copy a Duplicate wrote, only while it still has the bytes written (`remove_if`). The text says why a file
/// stays and where it is, or `None` when there is nothing to tell: it is gone, or was never there.
pub(super) fn discard_copy(dst: &Path, sha256: &str) -> Option<String> {
    use engine::publish::Removed;
    let shown = dst.display();
    match engine::publish::remove_if(dst, sha256) {
        Ok(Removed::Removed | Removed::Absent) => None,
        Ok(Removed::Different) => Some(format!(
            "{shown} changed after it was copied, so it was kept."
        )),
        Ok(Removed::KeptAs(kept)) => Some(format!(
            "{shown} changed after it was copied; it was kept as {}.",
            kept.display()
        )),
        Ok(Removed::Unreadable { kept_at, error }) => Some(format!(
            "{shown} could not be checked ({error}), so it was kept at {}.",
            kept_at.display()
        )),
        Err(e) => Some(format!("the copy at {shown} could not be removed: {e}")),
    }
}

#[cfg(test)]
mod copy_tests {
    use super::*;

    fn hash(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(bytes))
    }

    /// The copy was replaced before it is discarded: the replacement stays, and the user is told it was kept.
    #[test]
    fn discard_copy_keeps_a_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let dst = dir.path().join("copy.png");
        std::fs::write(&dst, b"foreign").unwrap();
        let note = discard_copy(&dst, &hash(b"image")).expect("a note");
        assert_eq!(std::fs::read(&dst).unwrap(), b"foreign");
        assert!(note.contains("copy.png") && note.contains("kept"), "{note}");
    }

    #[test]
    fn discard_copy_removes_its_own_file_and_ignores_an_absent_one() {
        let dir = tempfile::tempdir().unwrap();
        let dst = dir.path().join("copy.png");
        std::fs::write(&dst, b"image").unwrap();
        assert_eq!(discard_copy(&dst, &hash(b"image")), None);
        assert!(!dst.exists());
        assert_eq!(discard_copy(&dst, &hash(b"image")), None);
    }

    /// The name was taken while the replacement was aside: it is kept under a new name, and the note names it.
    #[test]
    fn discard_copy_names_where_a_kept_file_is() {
        let dir = tempfile::tempdir().unwrap();
        let dst = dir.path().join("copy.png");
        std::fs::write(&dst, b"foreign").unwrap();
        let (taken, name) = (dst.clone(), dst.clone());
        let _hook = engine::publish::on_after_aside(&dst, move || {
            std::fs::write(&taken, b"newer").unwrap();
        });
        let note = discard_copy(&name, &hash(b"image")).expect("a note");
        assert_eq!(std::fs::read(&dst).unwrap(), b"newer");
        let kept = dir.path().join("copy.png.kept-1");
        assert_eq!(std::fs::read(&kept).unwrap(), b"foreign");
        assert!(note.contains(&kept.display().to_string()), "{note}");
    }
}

#[cfg(test)]
mod borrowed_normal_tests {
    use super::*;

    /// Note PP: a borrowed packed hair normal answers only a role that names it, so no other shader's missing `_n`.
    #[test]
    fn a_packed_hair_normal_is_no_tangent_space_normal() {
        let taken = Subtype::ALL.map(|st| (st, tangent_space_normal(st)));
        let yes = |st| taken.contains(&(st, true));
        assert!(yes(Subtype::Normal) && yes(Subtype::PbrNormal));
        assert!(!yes(Subtype::HairNormalFlow) && !yes(Subtype::Msn));
    }
}

#[cfg(test)]
mod order_tests {
    use super::*;

    /// `build_views`'s sort as it was before `sort_by_saved_order`: a linear `same_id` lookup per comparison.
    fn linear_sort(views: &mut [SetView], order: &[String]) {
        let pos = |v: &SetView| {
            order
                .iter()
                .position(|o| same_id(o, &v.id))
                .unwrap_or(usize::MAX)
        };
        views.sort_by(|a, b| pos(a).cmp(&pos(b)).then_with(|| a.id.cmp(&b.id)));
    }

    /// Audit §1 item 2 (Note FM7): the folded-map sort gives the order the linear one gave, on a dragged order with
    /// Unicode-folded, back-slashed and slash-wrapped ids, an id listed twice, ids that are not listed, and views
    /// whose ids differ only by case.
    #[test]
    fn the_saved_order_sort_equals_the_linear_one() {
        let names = [
            "Äpfel/Stein",
            "ÄPFEL/stein",
            "äpfel\\Holz",
            "Öl/Fass",
            "landscape/rock01",
            "Landscape/Rock02",
            "armor/Ωmega",
            "armor/ωmega",
            "/trim/lead",
            "zeta",
            "Alpha",
            "alpha",
        ];
        let mut ids: Vec<String> = names.iter().map(|s| (*s).to_string()).collect();
        ids.extend((0..60).map(|i| format!("mod{}/Set{}", i % 7, i * 31 % 17)));
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        for round in 0..20 {
            // A dragged order: some ids (shuffled, some folded differently, one twice), then ids no view has.
            let mut order: Vec<String> = ids.iter().filter(|_| next(3) != 0).cloned().collect();
            for i in (1..order.len()).rev() {
                order.swap(i, next(i + 1));
            }
            if let Some(o) = order.first().cloned() {
                order.push(o.to_uppercase());
            }
            order.extend(["gone/one".to_string(), "Gone\\Two".to_string()]);
            let mut views: Vec<SetView> = ids
                .iter()
                .map(|id| SetView::new(String::new(), id.clone(), vec![]))
                .collect();
            for i in (1..views.len()).rev() {
                views.swap(i, next(i + 1));
            }
            let mut old = views.clone();
            linear_sort(&mut old, &order);
            sort_by_saved_order(&mut views, &order);
            let ids_of = |v: &[SetView]| v.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
            assert_eq!(ids_of(&views), ids_of(&old), "round {round}: {order:?}");
        }
    }
}

#[cfg(test)]
mod badge_tests {
    use super::*;
    use engine::shader::ShaderOrigin;

    fn pbr_set(json: bool) -> SetView {
        let mut v = SetView::new("k".into(), "a/b".into(), vec![]);
        v.json = json;
        v.shader = Some(ShaderPick {
            shader: Shader::Pbr.into(),
            provenance: ShaderOrigin::Set,
            wanted: None,
        });
        v
    }

    #[test]
    fn a_pbr_pick_with_nothing_filled_does_not_blame_the_target() {
        let mut m = super::super::tests::bare_model();
        let v = pbr_set(false);
        m.target = Target::Cs;
        assert_eq!(badge_text(&m, &v), BADGE_PBR_NOTHING_TO_WRITE);
        assert_eq!(kind_text(&m, &v), "PBR, no JSON");
        m.target = Target::Vanilla;
        assert_eq!(badge_text(&m, &v), "PBR set (no JSON on this target)");
        assert_eq!(kind_text(&m, &v), "PBR, no JSON");
    }

    /// A no-albedo PBR set (a JSON set, Note HL5) reads "PBR, no JSON" off Community Shaders and "PBR → JSON" on it.
    #[test]
    fn a_no_albedo_pbr_set_reads_no_json_off_cs() {
        let mut m = super::super::tests::bare_model();
        let v = pbr_set(true);
        m.target = Target::Vanilla;
        assert_eq!(kind_text(&m, &v), "PBR, no JSON");
        assert_eq!(badge_text(&m, &v), "PBR set (no JSON on this target)");
        m.target = Target::Cs;
        assert_eq!(kind_text(&m, &v), "PBR → JSON");
    }
}

#[cfg(test)]
mod lost_share_tests {
    use super::*;

    fn lost(sets: &[&str], files: &[&str], slots: usize) -> LostShares {
        let own = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect();
        LostShares {
            sets: own(sets),
            files: own(files),
            keys: vec![],
            slots,
        }
    }

    /// Note JN4: one set that lost several slots says "those slots" with its id; more than three sets are cut to
    /// three names and "N more".
    #[test]
    fn the_lost_share_sentence_follows_the_counts() {
        let one = lost(&["a/one"], &["x.png", "y"], 2);
        assert_eq!(
            lost_share_text(&one, &list_ids(&one.files)).as_deref(),
            Some("a/one shared x.png and y; those slots are empty now.")
        );
        let five = lost(&["s/1", "s/2", "s/3", "s/4", "s/5"], &["x.png"], 5);
        assert_eq!(
            lost_share_text(&five, "it").as_deref(),
            Some("5 sets shared it; those slots are empty now: s/1, s/2, s/3 and 2 more.")
        );
        assert_eq!(lost_share_text(&lost(&[], &[], 0), "it"), None);
    }
}

#[cfg(test)]
mod items_by_key_tests {
    use super::*;

    /// `key_forms` gives exactly the keys `engine::overrides::path_key_matches` accepts.
    #[test]
    fn forms_match_as_the_engine_matches() {
        let rels = [
            "pbr/iron_n.png",
            "PBR/Ärz_N.PNG",
            "iron_n.png",
            "a/.hidden",
            "a/b.c.png",
            "noext",
            "a/b/",
        ];
        let keys = [
            "pbr/iron_n.png",
            "PBR/IRON_N.PNG",
            "pbr/iron_n",
            "pbr/iron",
            "pbr\\iron_n.png",
            "pbr/ärz_n.png",
            "pbr/ärz_n",
            "iron_n",
            "a/.hidden",
            "a/",
            "a/b.c",
            "a/b",
            "noext",
            "a/b/",
        ];
        for rel in rels {
            let (full, stem) = key_forms(rel);
            for key in keys {
                let k = key.to_lowercase();
                let ours = k == full || stem.as_deref() == Some(k.as_str());
                assert_eq!(
                    ours,
                    engine::overrides::path_key_matches(key, rel),
                    "{key} vs {rel}"
                );
            }
        }
    }

    fn items(keys: &[&str]) -> Vec<TextureItem> {
        keys.iter()
            .map(|k| {
                TextureItem::inert(
                    (*k).to_string(),
                    PathBuf::from(k),
                    (*k).to_string(),
                    ItemKind::Image,
                    ItemStatus::Ready,
                )
            })
            .collect()
    }

    /// Note N2 (G-H17): the first item in plan order that a key matches, by its full form or its stem form, is the one
    /// the old ordered `path_key_matches` scan found: an earlier stem match beats a later exact name, and the later of
    /// two equal matches never wins.
    #[test]
    fn the_index_picks_the_item_the_ordered_scan_picks() {
        let orders: [&[&str]; 3] = [
            &[
                "a/Foo.png",
                "a/foo",
                "a/FOO.dds",
                "b/x.tar.gz",
                "b/x.tar",
                ".hid",
                "\u{e9}/\u{c4}.png",
            ],
            &[
                "a/foo",
                "a/Foo.png",
                "a/FOO.dds",
                "b/x.tar",
                "b/x.tar.gz",
                "\u{e9}/\u{e4}.PNG",
                ".hid",
            ],
            &["a/foo.dds", "a/foo.png", "a/foo", "b/x"],
        ];
        let keys = [
            "a/foo",
            "A/FOO",
            "a/foo.png",
            "a/foo.dds",
            "a/FOO.PNG",
            "b/x.tar",
            "b/x",
            "b/x.tar.gz",
            ".hid",
            "\u{e9}/\u{e4}",
            "\u{c9}/\u{c4}.png",
            "nothing",
            "",
            "a/foo.",
        ];
        let mut found = 0;
        for order in orders {
            let items = items(order);
            let by_key = ItemsByKey::new(&items);
            for k in keys {
                let scan = items.iter().find(|i| path_key_matches(k, &i.key));
                let index = by_key.find(k);
                assert_eq!(
                    index.map(|i| &i.key),
                    scan.map(|i| &i.key),
                    "key {k:?} over {order:?}"
                );
                found += usize::from(scan.is_some());
            }
        }
        assert!(
            found >= 20,
            "{found} keys matched: the fixture overlaps too little"
        );
    }
}
