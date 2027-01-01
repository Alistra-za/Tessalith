//! Export of PBR sets (M3b spec §6): the checks that block or ask, and the JSON entries. No egui types.
use super::bottom::Fix;
use super::export::{Finishing, Row, RowState};
use super::sets::{
    add_stored_names, engine_inputs, feature_slots, has_slot_clear, has_slot_link,
    item_output_key_in, json_files, json_keeps_fill, output_candidates, packed_owners,
    projected_slot, set_views, slot_kind, slot_string, JsonFile, Missing, SetView, SlotFill,
    SlotKind,
};
use super::txst_map::{record_entries, slot_path_key};
use super::{AppModel, SetTarget, TextureItem};
use crate::pgp::prefix::{
    check_file_name, check_json_path, default_prefix, matches_nothing, output_rel,
    pitfalls_and_keys, subsurface_pitfalls,
};
use crate::pgp::settings::{
    blocked_by, enabled_key, feature_key, feature_on, sub_mode, Feature, Settings, SubMode,
    FEATURE_KEYS, FOLIAGE_KEY,
};
use crate::pgp::validate::validate;
use crate::pgp::writer::{document, live, to_text, EntryInput};
use crate::project::toml_text;
use crate::sets_doc::{intended_line, SetEntry};
use engine::config::{Subtype, Target};
use engine::outcome::{FileKind, FileOutcome, FileState, Omission};
use engine::pack::plan::refused_name;
use engine::sets::{fold_id, same_id, OutputKey};
use engine::sources::Sources;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportIssue {
    pub set_id: String,
    /// The engine key, for selecting the set (empty for a created set with no members, and for project-wide issues).
    pub set_key: String,
    pub text: String,
    /// Note FC3: the Problems row's action (P13 `Fix path`, P26 `Turn {feature} off`).
    pub fix: Option<Fix>,
    /// Note PX: where in `sdc-project.toml` and what to change there, for `sdc export`.
    pub toml: String,
    /// The other set of a clash.
    pub other: Option<String>,
}

fn issue(v: &SetView, text: String, toml: impl std::fmt::Display) -> ExportIssue {
    ExportIssue {
        set_id: v.id.clone(),
        set_key: v.key.clone(),
        text,
        fix: None,
        toml: in_table(&v.id, toml),
        other: None,
    }
}

/// `toml` as a change of the set `id` in `sdc-project.toml`.
pub(super) fn in_table(id: &str, toml: impl std::fmt::Display) -> String {
    let id = toml_text(id);
    format!("in the [[sets]] table with id = {id} (add it if there is none), {toml}")
}

fn general(text: String, toml: &str) -> ExportIssue {
    ExportIssue {
        set_id: String::new(),
        set_key: String::new(),
        text,
        fix: None,
        toml: toml.into(),
        other: None,
    }
}

/// The JSON file name (without `.json`): the project's, else the opened folder's name.
pub fn json_name(m: &AppModel) -> String {
    m.sets_doc
        .as_ref()
        .and_then(|d| d.json_name())
        .filter(|n| !n.trim().is_empty())
        .or_else(|| {
            m.root
                .as_ref()
                .and_then(|r| r.file_name())
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "sdc".into())
}

/// The output path of the texture filling a slot, when it has one.
fn fill_path<'a>(
    item: &str,
    owners: &HashMap<&str, &str>,
    paths: &'a BTreeMap<OutputKey, PathBuf>,
    m: &AppModel,
) -> Option<&'a PathBuf> {
    m.item(item)
        .and_then(|it| item_output_key_in(owners, it))
        .and_then(|k| paths.get(&k))
}

fn same_slot_file(requested: &str, written: &str) -> bool {
    Path::new(&slot_path_key(requested).replace('\\', "/"))
        == Path::new(&written.replace('\\', "/"))
}

/// The final slot paths of a set: a slot whose finished file lives at another set's path points there (a borrowed
/// slot, or the set's own texture when a set earlier in the order owns it, spec §3.3); an explicit `slotN` setting
/// wins.
fn slots_of(
    v: &SetView,
    owners: &HashMap<&str, &str>,
    paths: &BTreeMap<OutputKey, PathBuf>,
    m: &AppModel,
    roots: &[PathBuf; 2],
) -> (BTreeMap<u8, String>, BTreeMap<u8, SlotKind>) {
    let mut out = BTreeMap::new();
    // Two fills can share a slot number. Only the winning fill supplies its string.
    let mut winners = BTreeMap::new();
    for (kind, fill) in &v.slots {
        let (item, borrowed) = match fill {
            SlotFill::Borrowed { item, .. } => (item, true),
            SlotFill::Own { item } => (item, false),
            SlotFill::Empty => continue,
        };
        // A file no explicit path places (Note RL2) is named where it is written: at its game path.
        let json_only = v.json && !v.pbr;
        let Some(it) = m.item(item) else { continue };
        let key = item_output_key_in(owners, it);
        let requested = match key.as_ref().and_then(|k| paths.get(k)) {
            // Note HQ6: an explicit path is under the export folder, as the JSON names it.
            Some(p) => p.clone(),
            None if json_only => match it.job.as_ref() {
                Some(j) => PathBuf::from(&j.game_path).with_extension("dds"),
                None => continue,
            },
            None => continue,
        };
        let requested = requested.to_string_lossy().replace('/', "\\");
        let written = projected_slot(m, roots, it, key.as_ref()).map(|s| s.to_ascii_lowercase());
        let path = match &written {
            Some(game) if !same_slot_file(&requested, game) => game.clone(),
            _ => requested,
        };
        // PGPatcher finds the set's own texture at `<prefix>_<suffix>.dds` without a slot command, `prefix` being the
        // one it fills from by default: a rename moves the files away from it, so each is named (HJ3, IZ1).
        // Its slot 3 default is not known to look for `_sk`, so a skin `_sk` is always named (final review M5): an
        // explicit slot is never wrong. An `_rfaos` is not at the RMAOS slot's own path, so slot 6 is named too.
        let at_own_path = *kind != SlotKind::SkinSk
            && v.pbr
            && default_prefix(&v.settings, v.derived_match.as_deref().unwrap_or("")).is_some_and(
                |pre| path_lower(Path::new(&path)) == path_lower(&output_rel(&pre, kind.suffix())),
            );
        // `game_slot`: the skin `_wet` and `_detail_n` (9, 10) are no PGPatcher slot, even in a borrowing JSON set.
        if let (true, Some(n)) = (borrowed || !at_own_path, kind.game_slot()) {
            out.insert(n, path);
            winners.insert(n, *kind);
        }
    }
    if v.json && !v.pbr {
        // Note HL5: the mesh keeps its own textures; slot 1 and the empty 2 / 6 name the mapping's, else slot 1 is the
        // set's base path (PGPatcher skips a shape whose slot 1 would point at a missing `textures\pbr` copy).
        let stored = |n: u8| {
            v.txst
                .as_ref()
                .and_then(|t| t.slots.get(&n))
                .map(|p| p.replace('/', "\\"))
        };
        out.extend(no_albedo_slot1(v).map(|p| (1, p)));
        for n in [2, 6] {
            if !slot_filled(v, n) {
                out.extend(stored(n).map(|p| (n, p)));
            }
        }
    }
    for n in 1..=8u8 {
        if let Some(Value::String(s)) = v.settings.get(&format!("slot{n}")) {
            out.insert(n, s.clone());
        }
    }
    // Note RG2: the stored string of a link whose texture is gone names no file, and what lies under it is not the pick.
    for (n, _) in v.linked.iter().filter(|(_, l)| l.broken.is_some()) {
        out.remove(n);
        winners.remove(n);
    }
    (out, winners)
}

/// Note HL5: the diffuse path of a no-albedo JSON set whose slot 1 is empty: the mapping's slot 1, else the set's base
/// path. `None` for any other set, and when the set writes `slot1` itself (a link, a typed path or a clear): the JSON
/// names that, so the mesh keeps nothing (review E1, Task 15a). The Problems row (Note HL6) names the same path.
pub(super) fn no_albedo_slot1(v: &SetView) -> Option<String> {
    if !v.json || v.pbr || slot_filled(v, 1) || slot_string(&v.settings, 1).is_some() {
        return None;
    }
    let stored = v
        .txst
        .as_ref()
        .and_then(|t| t.slots.get(&1))
        .map(|p| p.replace('/', "\\"));
    stored.or_else(|| {
        v.derived_match
            .as_ref()
            .map(|d| format!("textures\\{d}.dds"))
    })
}

/// Whether a texture fills game slot `n` of `v`.
fn slot_filled(v: &SetView, n: u8) -> bool {
    v.slots
        .iter()
        .any(|(k, f)| k.game_slot() == Some(n) && f.is_filled())
}

/// Note HL5: a JSON set with no albedo and no texture (own or mapped) for slot 2 or 6 locks it, so PGPatcher keeps
/// the mesh's own; a lock or `slotN` the user set wins. A filled slot `slots_of` could not name (a kept DDS with no
/// job) is locked too, whatever its number: PGPatcher would fill it from its default `<prefix>_<suffix>.dds`
/// (`default_prefix`, under `textures\pbr\`) and skip the shape.
fn lock_empty_slots(v: &SetView, slots: &BTreeMap<u8, String>, s: &mut Settings) {
    if !v.json || v.pbr {
        return;
    }
    for n in 1..=8u8 {
        let Some(key) = crate::pgp::prefix::lock_key(n) else {
            continue;
        };
        let wanted = slot_filled(v, n) || n == 2 || n == 6;
        if wanted && !slots.contains_key(&n) && !s.contains_key(key) {
            s.insert(key.into(), Value::Bool(true));
        }
    }
}

/// Filled slots whose texture has no output path (its owner was dropped as a duplicate, or its prefix is unusable),
/// as (slot number, source set; `None` for the set's own texture). The file would not be where the JSON points
/// (a borrowed slot, or PGPatcher's default `<prefix>_<suffix>.dds`), so Export blocks (unless `slotN` is set).
fn unresolved_slots(
    v: &SetView,
    owners: &HashMap<&str, &str>,
    paths: &BTreeMap<OutputKey, PathBuf>,
    m: &AppModel,
) -> Vec<(u8, Option<String>)> {
    let mut out = vec![];
    for (kind, fill) in &v.slots {
        let (item, from) = match fill {
            SlotFill::Borrowed { item, from } => (item, Some(from.clone())),
            SlotFill::Own { item } => (item, None),
            SlotFill::Empty => continue,
        };
        let Some(n) = kind.game_slot() else {
            continue;
        };
        // Note HL5: a no-albedo set's own texture with no output path (a kept DDS) stays where the mesh has it.
        if v.json && !v.pbr && from.is_none() {
            continue;
        }
        // A `slotN` link or clear the JSON writes in place of the fill names no path of it (3b-F8: `json_keeps_fill`).
        if !json_keeps_fill(v, *kind) {
            continue;
        }
        if fill_path(item, owners, paths, m).is_none() {
            out.push((n, from));
        }
    }
    out
}

/// Why `name` cannot be the JSON file name (a single file name, without `.json`).
fn json_name_problem(name: &str) -> Option<String> {
    file_name_problem("JSON name", name)
}

/// Why `name` cannot be a single Windows file name (without its extension); `what` starts the reason.
pub(crate) fn file_name_problem(what: &str, name: &str) -> Option<String> {
    let bad = |why: &str| Some(format!("{what}: {why} ({name:?})"));
    if name.trim().is_empty() {
        return bad("empty");
    }
    if name.contains("..") {
        return bad("must not contain '..'");
    }
    // Note FW: separators, a trailing dot or space, forbidden characters and device names are `check_file_name`'s.
    check_file_name(name, what).err().map(|e| e.0)
}

/// Whether `v` is written as a PGPatcher JSON entry on this target (CS, a JSON set, and a match that applies).
pub(crate) fn exports_json(m: &AppModel, v: &SetView) -> bool {
    m.target == Target::Cs
        && v.json
        && !matches_nothing(&v.settings, v.derived_match.as_deref().unwrap_or(""))
}

/// Review E1 (Task 15a): whether `v` writes a PGPatcher entry: `exports_json`, and the statics rule keeps the entry
/// (design §5.1, `pgp_entry_wanted`). The one answer the link display, the feature defaults, the missing-map
/// suppression and the cleared state read (`txst_map::link_slots`), and the filter of `written_json_entries`.
pub(crate) fn writes_entry(m: &AppModel, v: &SetView) -> bool {
    exports_json(m, v) && m.pgp_entry_wanted(v)
}

/// Every PBR set's JSON entry, in display order (CS only; empty otherwise). A candidate: it keeps the sets whose
/// entry the statics rule drops, which the 3D preview simulates (`written_json_entries` is what the file holds).
/// Ruling 3b-F9: such a set's stored `slotN` commands change nothing, so its candidate leaves them out.
pub fn json_entries(m: &AppModel) -> Vec<(SetView, EntryInput)> {
    let mut out = Vec::new();
    for_json_entry(m, exports_json, |v, e| out.push((v.clone(), e.input)));
    out
}

pub(super) fn candidate_entry(
    m: &AppModel,
    full: &SetView,
    owners: &HashMap<&str, &str>,
    paths: &BTreeMap<OutputKey, PathBuf>,
    roots: &[PathBuf; 2],
) -> WrittenEntry {
    let bare;
    let commands = has_slot_link(&full.settings) || has_slot_clear(&full.settings);
    let v = if commands && !writes_entry(m, full) {
        bare = SetView {
            settings: without_slot_commands(&full.settings),
            ..full.clone()
        };
        &bare
    } else {
        full
    };
    let (input, winners) = entry_for(v, owners, paths, m, roots);
    WrittenEntry { input, winners }
}

fn entry_for(
    v: &SetView,
    owners: &HashMap<&str, &str>,
    paths: &BTreeMap<OutputKey, PathBuf>,
    m: &AppModel,
    roots: &[PathBuf; 2],
) -> (EntryInput, BTreeMap<u8, SlotKind>) {
    let (slots, winners) = slots_of(v, owners, paths, m, roots);
    let mut settings = crate::model::auto_flags::resolved_for(
        v.json,
        feature_slots(v),
        &v.settings,
        &crate::model::auto_flags::hint(m, v),
    );
    lock_empty_slots(v, &slots, &mut settings);
    let entry = EntryInput {
        settings,
        slots,
        derived_match: v.derived_match.clone().unwrap_or_default(),
        section: false,
    };
    (entry, winners)
}

/// `s` less its string `slot1`-`slot8` (links and clears).
fn without_slot_commands(s: &Settings) -> Settings {
    let mut s = s.clone();
    s.retain(|k, v| !(v.is_string() && (1..=8u8).any(|n| *k == format!("slot{n}"))));
    s
}

/// `json_entries` less the sets whose entry the statics rule drops (design §5.1): what the written file holds.
pub fn written_json_entries(m: &AppModel) -> Vec<(SetView, EntryInput)> {
    let mut out = Vec::new();
    for_json_entry(m, writes_entry, |v, e| out.push((v.clone(), e.input)));
    out
}

pub struct WrittenEntry {
    pub input: EntryInput,
    pub winners: BTreeMap<u8, SlotKind>,
}

/// Every effective entry and its winning fills, including readers outside the run scope.
pub fn entries_by_set(m: &AppModel) -> Arc<BTreeMap<String, WrittenEntry>> {
    super::cached(
        m,
        |c| {
            c.written_entries
                .as_ref()
                .filter(|(rev, _)| *rev == m.evidence_rev)
                .map(|(_, entries)| entries.clone())
        },
        |c, entries| c.written_entries = Some((m.evidence_rev, entries)),
        || {
            let mut entries = BTreeMap::new();
            for_json_entry(m, writes_entry, |v, e| {
                entries.insert(super::bottom::scope_key(v).to_owned(), e);
            });
            Arc::new(entries)
        },
    )
}

pub(super) fn for_json_entry(
    m: &AppModel,
    include: impl Fn(&AppModel, &SetView) -> bool,
    mut visit: impl FnMut(&SetView, WrittenEntry),
) {
    if m.target != Target::Cs {
        return;
    }
    let views = super::sets::views(m);
    let owners = packed_owners(&views);
    let (_, paths) = engine_inputs(m);
    let roots = super::sets::output_roots(m);
    for v in views.iter().filter(|v| include(m, v)) {
        visit(v, candidate_entry(m, v, &owners, &paths, &roots));
    }
}

const NEEDS: [(Feature, SlotKind, &str, &str); 3] = [
    (
        Feature::Emissive,
        SlotKind::Emissive,
        "emissive",
        "emissive texture (_g)",
    ),
    (
        Feature::Parallax,
        SlotKind::Height,
        "parallax",
        "height texture (_p)",
    ),
    (
        Feature::Subsurface,
        SlotKind::Subsurface,
        "subsurface",
        "subsurface texture (_s)",
    ),
];

/// Review E1 (Task 15a): whether the JSON `v` writes fills `s`'s row (`json_files`): a typed path no set writes fills
/// it too, and a cleared one does not.
fn has(v: &SetView, s: SlotKind) -> bool {
    json_files(v).any(|f| f.fills(s))
}

/// Whether the JSON `v` writes would hold own or borrowed files of both kinds `a` and `b` on their one game slot: a
/// `slotN` there names one path, so only fills can clash.
fn clash(v: &SetView, a: SlotKind, b: SlotKind) -> bool {
    json_keeps_fill(v, a) && json_keeps_fill(v, b)
}

/// The "feature is on but its texture is missing" blocks of one PBR set, each with the setting that is on; `has` says
/// whether a slot is filled.
pub fn missing_texture_texts(
    id: &str,
    s: &Settings,
    has: impl Fn(SlotKind) -> bool,
) -> Vec<(String, &'static str)> {
    let mut out = vec![];
    for (f, slot, name, what) in NEEDS {
        // Each missing-map message names the specific switch, including Foliage below.
        if s.get(feature_key(f)) == Some(&Value::Bool(true))
            && blocked_by(s, f).is_none()
            && !has(slot)
        {
            let text = format!("{id}: {name} is on but the set has no {what}");
            out.push((text, feature_key(f)));
        }
    }
    // Foliage reads the same `_s` slot 8 as Standard (AG101).
    if s.get(crate::pgp::settings::FOLIAGE_KEY) == Some(&Value::Bool(true))
        && blocked_by(s, Feature::Subsurface).is_none()
        && !has(SlotKind::Subsurface)
    {
        out.push((
            format!("{id}: subsurface foliage is on but the set has no subsurface texture (_s)"),
            crate::pgp::settings::FOLIAGE_KEY,
        ));
    }
    if feature_on(s, Feature::Multilayer)
        && s.get("coat_normal") == Some(&Value::Bool(true))
        && !has(SlotKind::Coat)
    {
        out.push((
            format!("{id}: coat normal is on but the set has no coat normal texture (_cnr)"),
            "coat_normal",
        ));
    }
    if feature_on(s, Feature::Fuzz)
        && s.get("fuzz.texture") == Some(&Value::Bool(true))
        && !has(SlotKind::Fuzz)
    {
        out.push((
            format!("{id}: fuzz texture is on but the set has no fuzz texture (_f)"),
            "fuzz.texture",
        ));
    }
    out
}

/// What stops Export (spec §6.3). On CS the PBR sets are checked; slot clashes apply to every set. Cached with the
/// set views (audit 7, DECISIONS Note Y7).
pub fn export_blocks(m: &AppModel) -> Arc<Vec<ExportIssue>> {
    super::cached(
        m,
        |c| c.blocks.clone(),
        |c, b| c.blocks = Some(b),
        || Arc::new(build_blocks(m)),
    )
}

/// A write decision refreshes the on-disk overlap check for both scopes. Problems copies the blocker rows,
/// flagged counts them, and the whole-project header caches both counts (3c-167).
pub(super) fn drop_blocks(m: &AppModel) {
    m.blocks_rev.set(m.blocks_rev.get() + 1);
    for cache in [&m.views, &m.whole_views] {
        let mut c = cache.borrow_mut();
        c.blocks = None;
        c.problems = None;
        c.flagged = None;
    }
    m.whole_cache.take();
}

/// The end of a skin value's text, for the window alone.
pub(super) const ON_SKIN_CARD: &str = " Fix it on the skin card.";
pub(super) const READER_FIX: &str = "Make the file readable and try again.";

fn build_blocks(m: &AppModel) -> Vec<ExportIssue> {
    // Note RS5: alone, since the document it leaves is empty and says nothing about the sets.
    if let Some(why) = m.sets_doc.as_ref().and_then(|d| d.error()) {
        let why = why.trim_end();
        let text =
            format!("sdc-project.toml can't be used: {why}\nCorrect the file, then click Reload.");
        // `sdc export` stops before it asks for blocks (`command::check`).
        return vec![general(text, "")];
    }
    let mut out = vec![];
    // Note HL: an export folder picked after the target mod, or a hand-edited `target_mod`, still overlaps it. `sdc export`
    // checks the folders it writes as they resolve on disk, before it reads one (`command::check`).
    let target = m.sets_doc.as_ref().and_then(|d| d.target_mod());
    if m.export_mode.is_none() && target.is_some_and(|t| m.export_overlaps(&t)) {
        out.push(general(super::target_mod::TARGET_IS_EXPORT.into(), ""));
    }
    // Note HF9: a set outside the run gates nothing; the project-wide checks below still block.
    for v in set_views(m).iter().filter(|v| m.view_in_run(v)) {
        // A value CS would reject voids the whole `.csskin.json`; it is not a PGPatcher entry, so it comes first.
        if m.target == Target::Cs && v.skin {
            for (k, why) in super::skin::bad_skin_values(&m.skin_values(&v.id)) {
                out.push(issue(
                    v,
                    format!(
                        "Skin value {k} is {why}; CS would reject the whole material file.{ON_SKIN_CARD}"
                    ),
                    format!("in [sets.skin], correct {k} or remove it"),
                ));
            }
        }
        // Design §5.1: a set whose entry the statics rule drops writes no JSON, so nothing of it blocks.
        if m.target == Target::Cs && !m.pgp_entry_wanted(v) {
            continue;
        }
        out.extend(set_blocks(m, v));
    }
    out.extend(path_collisions(m));
    if m.target == Target::Cs {
        // A reader outside this run counts too, but only a two-channel output in the run can lose blue (TR1).
        let mut unread = m
            .left_profiles
            .iter()
            .chain(&m.left_jsons)
            .filter(|(_, file)| file.stamp.is_none())
            .peekable();
        if unread.peek().is_some()
            && m.primary_items().any(|i| {
                i.job.as_ref().is_some_and(|j| {
                    j.profile.subtype == Subtype::PbrNormal
                        && engine::config::stores_two_channels(j.profile.format)
                })
            })
        {
            for (path, _) in unread {
                out.push(general(format!(
                    "Tessalith can't read {} to check which normal maps need their blue channel. {READER_FIX}",
                    path.display()
                ), ""));
            }
        }
        // A set whose entry the statics rule drops writes nothing, so it cannot block the JSON (design §5.1).
        let entries: Vec<EntryInput> = written_json_entries(m)
            .into_iter()
            .map(|(_, e)| e)
            .collect();
        if !entries.is_empty() {
            // A filled slot with no path is reported only when nothing above already explains it (a dropped
            // duplicate or an unusable prefix is already a block of its own).
            if out.is_empty() {
                let views = set_views(m);
                let owners = packed_owners(&views);
                let (_, paths) = engine_inputs(m);
                for v in views
                    .iter()
                    .filter(|v| v.json && m.pgp_entry_wanted(v) && m.view_in_run(v))
                {
                    for text in unresolved_texts(v, &owners, &paths, m) {
                        out.push(issue(
                            v,
                            text,
                            "take the slot out of [sets.borrow], or name a file for it with slot1 to slot8",
                        ));
                    }
                }
            }
            if let Some(why) = json_name_problem(&json_name(m)) {
                out.push(general(
                    why,
                    "in [project], set json_name to a file name without its .json",
                ));
            }
            if let Err(errs) = validate(&document(&entries).to_value()) {
                out.push(general(
                    format!("PGPatcher JSON does not validate: {}", errs[0]),
                    "correct the key it names, in the [[sets]] or [[pgp_sections]] table that has it",
                ));
            }
        }
    }
    out
}

/// The blocks `unresolved_slots` raises for one set, each starting with its id.
fn unresolved_texts(
    v: &SetView,
    owners: &HashMap<&str, &str>,
    paths: &BTreeMap<OutputKey, PathBuf>,
    m: &AppModel,
) -> Vec<String> {
    unresolved_slots(v, owners, paths, m)
        .into_iter()
        .map(|(n, from)| match from {
            Some(from) => format!(
                "{}: slot{n} borrows from {from}, which has no output path",
                v.id
            ),
            None => format!("{}: slot{n}'s texture has no output path", v.id),
        })
        .collect()
}

/// One set's own blocks: the slot clashes and, for a JSON set on CS, its missing textures, feature clashes and path
/// errors. Export reads them for the sets in the run, and `prepare` for the entries it keeps from outside it (3b-F7).
fn set_blocks(m: &AppModel, v: &SetView) -> Vec<ExportIssue> {
    let mut out = vec![];
    const ONE_OF_TWO: &str =
        "leave one of the two textures out: name its file in remove, or take its slot out of [sets.borrow]";
    if clash(v, SlotKind::Coat, SlotKind::Fuzz) {
        let text = format!("{}: _cnr and _f both use slot 7", v.id);
        out.push(issue(v, text, ONE_OF_TWO));
    }
    if clash(v, SlotKind::Emissive, SlotKind::SkinSk) {
        let text = format!("{}: _g and _sk both use slot 3", v.id);
        out.push(issue(v, text, ONE_OF_TWO));
    }
    if m.target != Target::Cs || !v.json {
        return out;
    }
    let s = &v.settings;
    for (text, key) in missing_texture_texts(&v.id, s, |k| has(v, k)) {
        let toml = format!("set {key} = false, or put the texture beside the set's others");
        out.push(issue(v, text, toml));
    }
    for (f, _) in FEATURE_KEYS {
        if let Some(b) = feature_on(s, f).then(|| blocked_by(s, f)).flatten() {
            if f < b {
                let text = format!(
                    "{}: {} and {} can't both be on",
                    v.id,
                    feature_key(f).trim_end_matches("_on"),
                    feature_key(b).trim_end_matches("_on")
                );
                // P26, owner 2026-11-04 (Note FN5): the row offers to turn off either one.
                let toml = format!("set {} or {}", off_key(m, v, f), off_key(m, v, b));
                out.push(ExportIssue {
                    fix: Some(Fix::FeatureClash(v.id.clone(), f, b)),
                    ..issue(v, text, toml)
                });
            }
        }
    }
    // Note FC3 (P13): every path error starts with its field's key; the row goes to that field when it has a box
    // to focus, else it keeps Go to set.
    if let Some(e) = &v.prefix_error {
        let field = e.split_once(':').map_or(e.as_str(), |(f, _)| f);
        // `rename` has its box in the Advanced group, `match1`-`match8` theirs in the Match row.
        let fix = crate::pgp::prefix::is_path_key(field)
            .then(|| Fix::FixPath(SetTarget::view(v), field.to_string()));
        let toml = format!("correct {field} or remove it");
        out.push(ExportIssue {
            fix,
            ..issue(v, format!("{}: {e}", v.id), toml)
        });
    }
    for n in 1..=8u8 {
        if let Some(Value::String(p)) = s.get(&format!("slot{n}")) {
            if !p.is_empty() {
                if let Err(e) = check_json_path(p, &format!("slot{n}")) {
                    // Slot paths have no focusable box (the JSON editor holds them): the row offers Go to set.
                    let toml = format!("correct slot{n} or remove it");
                    out.push(issue(v, format!("{}: {}", v.id, e.0), toml));
                }
            }
        }
    }
    out
}

/// What turns the feature `f` of `v` off. A Community Shaders block of the set gives the entry its glint and replaces the
/// set's own key (`cs_pbr::overlay`).
fn off_key(m: &AppModel, v: &SetView, f: Feature) -> String {
    if f == Feature::Subsurface && sub_mode(&v.settings) == SubMode::Conflict {
        return format!("subsurface = false and {FOLIAGE_KEY} = false");
    }
    if f == Feature::Glint && m.cs_block(&v.id, super::cs_pbr::Kind::Txst).is_some() {
        return "glintParameters.enabled = false in [sets.cs_txst]".into();
    }
    format!("{} = false", enabled_key(&v.settings, f))
}

fn path_lower(p: &std::path::Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// Every explicit output path: (owner, key, path). Note HG: a record path replaces any other path for its key, and off cs
/// only record paths are explicit.
fn explicit_outputs(m: &AppModel, views: &[SetView]) -> Vec<(String, OutputKey, PathBuf)> {
    let record = record_entries(m, views);
    let mut out = if m.target == Target::Cs {
        let mut all = output_candidates(m, views);
        add_stored_names(m, views, &mut all);
        all
    } else {
        vec![]
    };
    out.retain(|(_, k, _)| !record.iter().any(|(_, r, _)| r == k));
    out.extend(record);
    out
}

/// The items that will write a file and have no path in `explicit`, each with where it goes (`AppModel::export_key`).
fn mirrored_outputs<'a>(
    m: &'a AppModel,
    views: &[SetView],
    explicit: &[(String, OutputKey, PathBuf)],
) -> Vec<(&'a TextureItem, String)> {
    let owned: BTreeSet<&OutputKey> = explicit.iter().map(|(_, k, _)| k).collect();
    let owners = packed_owners(views);
    m.items
        .iter()
        .filter(|it| it.job.is_some() && !it.job_key.is_empty())
        .filter(|it| !item_output_key_in(&owners, it).is_some_and(|k| owned.contains(&k)))
        .map(|it| (it, m.export_key(&it.job_key)))
        .collect()
}

/// Who writes to each path: the set or the texture without a path of its own, and the output.
fn writers(m: &AppModel, views: &[SetView]) -> BTreeMap<String, Vec<(String, OutputKey)>> {
    let explicit = explicit_outputs(m, views);
    let mirrored = mirrored_outputs(m, views, &explicit);
    let mut out: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (owner, k, p) in explicit {
        out.entry(path_lower(&p)).or_default().push((owner, k));
    }
    for (it, at) in mirrored {
        let k = OutputKey::File(it.key.clone());
        out.entry(at).or_default().push((it.key.clone(), k));
    }
    out
}

/// Why `then`, the views as an edit of set `id` would leave them, can't be: two outputs would share a path they don't
/// share today. An output of `id` that follows a file's name is `plan_rename`'s to check.
// shortcut: a pack of a set that writes no PGPatcher prefix has no explicit output, so its new name is not checked; name
// it as the engine would if a refusal is missed there (Export still blocks the clash).
pub(super) fn new_collision(m: &AppModel, id: &str, then: &[SetView]) -> Option<String> {
    let now = writers(m, &set_views(m));
    let own = then.iter().find(|v| v.id == id).map(|v| &v.members);
    writers(m, then).into_iter().find_map(|(path, mut w)| {
        w.retain(|(who, _)| !own.is_some_and(|own| own.contains(who)));
        let old = now.get(&path).map_or(&[][..], Vec::as_slice);
        if w.len() < 2 || w.iter().all(|(_, k)| old.iter().any(|(_, o)| o == k)) {
            return None;
        }
        let there = w.iter().find(|x| x.0 != id && old.contains(x));
        Some(match there {
            Some((who, _)) => format!("{who} already writes {path}"),
            None => format!("{} and {} would both write {path}", w[0].0, w[1].0),
        })
    })
}

const OTHER_PATH: &str =
    "a path of its own in its [[sets]] table: another rename (a file name without .dds), match1 or [sets.txst]";

/// Two outputs on one path. Owned outputs are compared before `engine_inputs` drops the second, so the engine never
/// sees the collision (Review focus 2). An owned output is also compared with the mirrored path of every output that
/// has no explicit path: the engine does not re-check those (Task 10 review, Minor 8).
pub fn path_collisions(m: &AppModel) -> Vec<ExportIssue> {
    let views = set_views(m);
    let candidates = explicit_outputs(m, &views);
    if candidates.is_empty() {
        return vec![];
    }
    let name = |k: &OutputKey| match k {
        OutputKey::File(f) => f.clone(),
        OutputKey::Packed { set, suffix } => format!("{set} ({suffix})"),
    };
    let key_of_set = |id: &str| {
        views
            .iter()
            .find(|v| v.id == id)
            .map(|v| v.key.clone())
            .unwrap_or_default()
    };
    let mut seen: BTreeMap<String, (String, OutputKey)> = BTreeMap::new();
    let mut out = vec![];
    // What moves a path differs by where it comes from: a record path wins over a stored `output_name` (Note HG).
    let mapped: BTreeSet<_> = record_entries(m, &views)
        .into_iter()
        .map(|(_, k, _)| k)
        .collect();
    let stored = if m.target == Target::Cs {
        add_stored_names(m, &views, &mut vec![])
    } else {
        BTreeSet::new()
    };
    let advice = |k: &OutputKey| {
        if mapped.contains(k) {
            "a different record mapping in [sets.txst] or remove that mapping".into()
        } else if stored.contains(k) {
            OTHER_PATH.replace("another rename", "another output_name")
        } else {
            OTHER_PATH.to_string()
        }
    };
    for (owner, k, p) in &candidates {
        match seen.get(&path_lower(p)) {
            Some((first_owner, first)) => out.push(ExportIssue {
                set_id: owner.clone(),
                set_key: key_of_set(owner),
                text: format!(
                    "{first_owner} and {owner} both write {} ({} and {})",
                    p.display(),
                    name(first),
                    name(k)
                ),
                fix: None,
                toml: match (advice(k), advice(first)) {
                    (a, b) if a == b => format!("give {owner} or {first_owner} {a}"),
                    (a, b) => format!("give {owner} {a}, or give {first_owner} {b}"),
                },
                other: Some(first_owner.clone()),
            }),
            None => {
                seen.insert(path_lower(p), (owner.clone(), k.clone()));
            }
        }
    }
    for (it, at) in mirrored_outputs(m, &views, &candidates) {
        if let Some((owner, k)) = seen.get(&at) {
            out.push(ExportIssue {
                set_id: owner.clone(),
                set_key: key_of_set(owner),
                text: format!(
                    "{owner} writes {} ({}), the same file {} is written to (no path of its own)",
                    at,
                    name(k),
                    it.key
                ),
                fix: None,
                toml: format!("give {owner} {}, or rename the file {}", advice(k), it.key),
                other: None,
            });
        }
    }
    out
}

/// What an export asks: the pitfalls of every PBR set, and the slot paths with no file (Note RL6), read from their Problems
/// rows. One the project marks as intended has its answer. Review's Export waits for the second kind alone.
pub fn export_asks(m: &AppModel) -> Vec<ExportIssue> {
    let doc = m.sets_doc.as_ref();
    let open = |a: &&ExportIssue| {
        let mark = super::bottom::pitfall_row((*a).clone()).mark;
        !doc.zip(mark).is_some_and(|(d, mark)| d.is_intended(&mark))
    };
    let mut asks: Vec<ExportIssue> = pitfall_asks(m).iter().filter(open).cloned().collect();
    let entries = doc.map(|_| m.active_entries());
    let links = |e: &'_ SetEntry| -> Vec<(String, u8)> {
        (e.slot_links.keys())
            .map(|n| (fold_id(&e.id), *n))
            .collect()
    };
    let linked: HashSet<_> = entries
        .iter()
        .flat_map(|all| all.iter())
        .flat_map(links)
        .collect();
    let rows = super::bottom::problems(m);
    asks.extend(super::bottom::questions(&rows).map(|p| {
        let mut ask = general(p.text.clone(), "");
        ask.fix.clone_from(&p.fix);
        if let super::bottom::At::Set { key, id } = &p.at {
            (ask.set_key, ask.set_id) = (key.clone(), id.clone());
        }
        if let (Some(Fix::UsePath(id, n, offer, _)), Some(mark)) = (&p.fix, &p.mark) {
            let mut slot = format!("set slot{n} = {}", toml_text(&offer.now));
            // It says nothing while its path is another one, and would count again.
            if linked.contains(&(fold_id(id), *n)) {
                slot = format!("{slot} and remove its line slot{n} from [sets.slot_links]");
            }
            ask.toml = format!(
                "{}; or, when the path is right, add {} to the list intended in [project]",
                in_table(id, slot),
                intended_line(mark)
            );
        }
        ask
    }));
    asks
}

/// The PBR sets' pitfalls. Cached like `export_blocks`, plus `evidence_rev` (the mesh tree flags it reads).
pub(super) fn pitfall_asks(m: &AppModel) -> Arc<Vec<ExportIssue>> {
    let rev = m.evidence_rev;
    super::cached(
        m,
        |c| {
            c.asks
                .as_ref()
                .filter(|(r, _)| *r == rev)
                .map(|(_, a)| a.clone())
        },
        |c, a| c.asks = Some((rev, a)),
        || Arc::new(build_asks(m)),
    )
}

fn build_asks(m: &AppModel) -> Vec<ExportIssue> {
    if m.target != Target::Cs {
        return vec![];
    }
    set_views(m)
        .iter()
        .filter(|v| v.json && m.view_in_run(v))
        .flat_map(|v| {
            let derived = v.derived_match.as_deref().unwrap_or("");
            let tree_anim = crate::model::auto_flags::hint(m, v).tree_anim;
            let subsurface = subsurface_pitfalls(&v.settings, tree_anim).into_iter();
            const MODES: &str = "keep one of subsurface and subsurface_foliage: subsurface_foliage for meshes with \
                                 Tree Anim, subsurface for the others";
            pitfalls_and_keys(&v.settings, derived)
                .into_iter()
                .chain(subsurface.map(|w| (w, MODES.to_string())))
                .map(move |(w, toml)| issue(v, format!("{}: {w}", v.id), toml))
        })
        .collect()
}

/// Run-row identity and the exact path the job writes. Only the latter is a filesystem path.
#[derive(Debug, Clone)]
pub struct JsonDependency {
    pub job_key: String,
    pub output: PathBuf,
    /// A successful row alone cannot vouch for a slot path that has no matching producer.
    pub slot_file: Option<PathBuf>,
    /// The 1-based JSON slot and the game path of its local producer.
    pub slot: Option<(u8, String)>,
    /// Note RG2: why the texture a slot follows is no file of this export; the entry waits, whatever ran.
    pub broken: Option<String>,
    /// A packed output whose recipe is refused (Note PY7), so no run makes it.
    pub refused: bool,
    /// The set names it with this `slotN` of its own, not by a borrow.
    pub command: Option<u8>,
    /// Note SG: the set of a `pbr_normal` that an active coat slot reads here.
    pub needs_blue: Option<String>,
}

/// Whether the DDS at `path` stores two channels, by its header; false when there is none. A file that is there and
/// can't be read is not known to hold blue: the error is why what reads it waits.
pub(super) fn holds_two_channels(path: &Path) -> Result<bool, String> {
    use engine::dds::DdsPixelFormat as F;
    use std::io::Read as _;
    let unread = || format!("{} can't be read now: export again", file_label(path));
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(unread()),
    };
    let len = file.metadata().map_err(|_| unread())?.len();
    let mut head = Vec::new();
    (&mut file)
        .take(148)
        .read_to_end(&mut head)
        .map_err(|_| unread())?;
    let dds = engine::dds::read_dds_header(&head, len).map_err(|_| unread())?;
    Ok(matches!(dds.format, F::Bc5 | F::Rg8))
}

/// The id of the set of `job` when it is a `pbr_normal` (Note SG).
pub(super) fn normal_set(m: &AppModel, job: &engine::policy::ResolvedJob) -> Option<String> {
    let normal = job.profile.subtype == Subtype::PbrNormal;
    normal.then(|| engine::sets::set_id(&m.sets_root(), &job.set_key))
}

/// Whether the entry with settings `s` reads slot 7 as a coat normal, with its stored blue.
fn coat_flags(s: &Settings) -> bool {
    live(s, Feature::Multilayer) && s.get("coat_normal") == Some(&Value::Bool(true))
}

/// [`coat_flags`] of set `v`'s entry, the keys its members switch on included.
pub(super) fn coat_read(m: &AppModel, v: &SetView) -> bool {
    coat_flags(&crate::model::auto_flags::resolved_for(
        v.json,
        feature_slots(v),
        &v.settings,
        &crate::model::auto_flags::hint(m, v),
    ))
}

pub(super) fn pgp_json_path(m: &AppModel, root: &Path) -> PathBuf {
    root.join("PBRNIFPatcher")
        .join(format!("{}.json", json_name(m)))
}

pub(super) fn read_coat_normals(doc: &Value) -> Vec<String> {
    let mut out = vec![];
    coat_paths(doc, &mut out);
    out
}

fn coat_paths(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            if coat_flags(&o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()) {
                out.extend(o.get("slot7").and_then(Value::as_str).map(slot_path_key));
            }
            o.values().for_each(|v| coat_paths(v, out));
        }
        Value::Array(a) => a.iter().for_each(|v| coat_paths(v, out)),
        _ => {}
    }
}

fn dependency(
    m: &AppModel,
    owners: &HashMap<&str, &str>,
    roots: &[PathBuf; 2],
    f: JsonFile<'_>,
    entry: &EntryInput,
    winners: &BTreeMap<u8, SlotKind>,
) -> Option<JsonDependency> {
    let (item, number) = match f {
        JsonFile::Fill(k, fill) => (
            fill.item()?,
            k.game_slot().filter(|n| winners.get(n) == Some(&k)),
        ),
        JsonFile::Linked(n, link) => (link.item.as_deref()?, Some(n)),
        JsonFile::External(_) => return None,
        JsonFile::Broken(n, link) => {
            return Some(JsonDependency {
                job_key: String::new(),
                output: PathBuf::new(),
                slot_file: None,
                slot: None,
                broken: link.broken.as_ref().map(|why| format!("slot {n}: {why}")),
                refused: false,
                command: Some(n),
                needs_blue: None,
            })
        }
    };
    let item = m.item(item)?;
    let job = item.job.as_ref().filter(|_| !item.job_key.is_empty())?;
    let mut slot_file = None;
    let slot = number
        .filter(|&n| entry.written_slot(n).is_some())
        .map(|n| {
            let projected =
                projected_slot(m, roots, item, item_output_key_in(owners, item).as_ref());
            let game = projected.unwrap_or_else(|| {
                // A legacy output outside textures also needs the installed copy the reader opens.
                let game = slot_path_key(&super::sets::written_game_path(job).replace('/', "\\"));
                slot_file = Some(roots[0].join(&game));
                game
            });
            (n, game.to_ascii_lowercase())
        });
    Some(JsonDependency {
        job_key: item.job_key.clone(),
        output: job.output.clone(),
        slot_file,
        slot,
        broken: None,
        refused: engine::pack::plan::refused_name(job).is_some(),
        command: number.filter(|_| matches!(f, JsonFile::Linked(..))),
        needs_blue: (matches!(
            f,
            JsonFile::Fill(SlotKind::Coat, _) | JsonFile::Linked(7, _)
        ) && coat_flags(&entry.settings))
        .then(|| normal_set(m, job))
        .flatten(),
    })
}

/// The packed outputs of refused recipes, each with its set's id, found by that id.
struct RefusedPacks<'a> {
    all: Vec<(String, &'a TextureItem)>,
    /// The places in `all` of each set's, by its folded id.
    of_set: HashMap<String, Vec<usize>>,
}

impl<'a> RefusedPacks<'a> {
    fn new(m: &'a AppModel) -> Self {
        let sets_root = m.sets_root();
        let refused = |i: &&TextureItem| i.job.as_ref().is_some_and(|j| refused_name(j).is_some());
        let all: Vec<(String, &TextureItem)> = (m.items.iter())
            .filter(refused)
            .filter_map(|i| Some((engine::sets::set_id(&sets_root, i.set_key.as_ref()?), i)))
            .collect();
        let mut of_set: HashMap<String, Vec<usize>> = HashMap::new();
        for (n, (set, _)) in all.iter().enumerate() {
            of_set.entry(fold_id(set)).or_default().push(n);
        }
        RefusedPacks { all, of_set }
    }

    /// Those of the sets `ids`, in the order of the items.
    fn of<'s>(
        &'s self,
        ids: impl Iterator<Item = &'s str>,
    ) -> impl Iterator<Item = &'s (String, &'a TextureItem)> {
        let mut at: Vec<usize> = ids
            .filter_map(|id| self.of_set.get(&fold_id(id)))
            .flatten()
            .copied()
            .collect();
        at.sort_unstable();
        at.dedup();
        at.into_iter().map(|n| &self.all[n])
    }
}

/// Note RL6: tells of a set whether every export leaves its entry out, by the dependencies the JSON is written by
/// (`prepare_for`, `json_text`): a link to a texture that is gone, or a refused recipe of its own. One of a set it borrows
/// from is no such case: an export without that set takes the file of an earlier one (`dep_ok`).
pub(super) fn held_entries(m: &AppModel) -> impl Fn(&SetView) -> bool + '_ {
    let refused = RefusedPacks::new(m);
    let refused_job = |item: &str| {
        let job = m.item(item).and_then(|i| i.job.as_ref());
        job.is_some_and(|j| refused_name(j).is_some())
    };
    move |v| {
        let own = refused.of(std::iter::once(v.id.as_str()));
        // A refused pack on a file of its own fills the slot itself (a file moved in with `add`).
        json_files(v).any(|f| match f {
            JsonFile::Broken(..) => true,
            JsonFile::Fill(_, SlotFill::Own { item }) => refused_job(item),
            // Another set's refused output leaves an earlier export's file to take.
            JsonFile::Linked(_, l) => l.item.as_deref().is_some_and(|i| {
                refused_job(i)
                    && refused
                        .of(std::iter::once(v.id.as_str()))
                        .any(|(_, r)| r.key == i)
            }),
            _ => false,
        }) || !refused_dependencies(own, v, &[]).is_empty()
    }
}

/// Each slot `v` borrows without getting a file, with every set along the line: a borrow of a borrow ends at the set
/// whose file is missing.
fn borrowed_line<'a>(views: &'a [SetView], v: &'a SetView) -> Vec<(u8, &'a str)> {
    let mut out: Vec<(u8, &str)> = vec![];
    for m in &v.missing {
        let Missing::Borrow { slot, from, .. } = m else {
            continue;
        };
        let mut at = Some(from.as_str());
        while let Some(set) = at.filter(|set| !out.contains(&(*slot, *set))) {
            out.push((*slot, set));
            let next = views.iter().find(|x| same_id(&x.id, set));
            at = next.and_then(|x| {
                x.missing.iter().find_map(|m| match m {
                    Missing::Borrow { slot: n, from, .. } if n == slot => Some(from.as_str()),
                    _ => None,
                })
            });
        }
    }
    out
}

/// The packed outputs of refused recipes, each with its set's id, that `v`'s entry would name: `v`'s own, or one it
/// borrows, where nothing fills the slot and no `slotN` names it. A shared first source is another set's item, so the slot
/// looks empty, and PGPatcher would find an earlier export's DDS at the set's own path (Note PY7).
fn refused_dependencies<'a, 'i: 'a>(
    refused: impl Iterator<Item = &'a (String, &'i TextureItem)>,
    v: &SetView,
    borrowed: &[(u8, &str)],
) -> Vec<JsonDependency> {
    refused
        .filter_map(|(set, i)| {
            let job = i.job.as_ref()?;
            let kind = slot_kind(job.profile.subtype)?;
            let lent =
                |(slot, from): &(u8, &str)| Some(*slot) == kind.slot_number() && same_id(from, set);
            let named = (same_id(&v.id, set) || borrowed.iter().any(lent))
                && !v.slots.get(&kind).is_some_and(SlotFill::is_filled)
                && slot_string(&v.settings, kind.game_slot()?).is_none();
            named.then(|| JsonDependency {
                job_key: i.job_key.clone(),
                output: job.output.clone(),
                slot_file: None,
                slot: None,
                broken: None,
                refused: true,
                command: None,
                needs_blue: None,
            })
        })
        .collect()
}

/// What an export about to start writes once it has ended: the PGPatcher JSON and the vanilla copies.
#[derive(Debug, Clone)]
pub struct PendingJson {
    /// The folder the JSON's hash records are kept against: the PBR folder while a tick is on (Note CN, re-check
    /// A4), else the export folder, as `PendingCs.root` and `PendingCm.root`.
    pub root: PathBuf,
    pub path: PathBuf,
    /// Set id, the local outputs its entry depends on, and the entry.
    pub entries: Vec<(String, Vec<JsonDependency>, EntryInput)>,
    /// Borrowed-slot copies for vanilla: (owner output, borrower path, owner job key, borrower set), paths absolute
    /// (P4).
    pub copies: Vec<(PathBuf, PathBuf, String, String)>,
    /// Note HF9: a run that leaves sets out accepts an untouched dependency present on disk.
    pub leaves_sets_out: bool,
    /// 3b-F7: entries of sets outside the run that their own checks refuse, as (set id, why); `finish` notes each as
    /// "not in JSON" and writes the rest. Their omissions are the export's from its start: a cancel skips `finish`.
    pub held: Vec<(String, String)>,
    /// The ids of `entries` and `held` outside the run: one left out of the JSON is no failure. For an export only.
    pub outside: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finish {
    /// Written (or already holding these bytes), with the hash of the text, and which of these it was.
    Written(String, FileState),
    /// Kept: not Tessalith's, or not readable (Note LY: a not-written row).
    Refused(engine::publish::NotWritten),
    /// A set in the run was to have its entry, but no file was written: why.
    Failed(String),
    /// No JSON was due.
    Nothing,
}

impl Finish {
    /// What became of the JSON at `path`; `None` when none was due.
    pub(super) fn outcome(&self, path: &Path) -> Option<FileOutcome> {
        let outcome = |state| FileOutcome::new(FileKind::PgPatcher, None, path, state);
        match self {
            Finish::Written(_, state) => Some(outcome(*state)),
            Finish::Refused(nw) => Some(outcome(FileState::Kept).because(nw.reason.to_string())),
            Finish::Failed(why) => Some(outcome(FileState::Failed).because(why)),
            Finish::Nothing => None,
        }
    }
}

/// The JSON and copies of an export that did not end cleanly, each in the gate's `state` for its reason `why`. Delete
/// sections alone are never written (`json_text`), so no JSON was due for them.
pub(super) fn held_back(p: &PendingJson, state: FileState, why: &str) -> Vec<FileOutcome> {
    let copies = p
        .copies
        .iter()
        .map(|(_, dst, _, set)| FileOutcome::new(FileKind::Copy, Some(set), dst, state));
    let due = p.entries.iter().any(|(_, _, e)| !e.section);
    let json = due.then(|| FileOutcome::new(FileKind::PgPatcher, None, &p.path, state));
    copies.chain(json).map(|f| f.because(why)).collect()
}

/// The copies an export outside the cs mode makes of the maps set `v` borrows, each as (the owner's output, the copy, the
/// owner's key).
pub(super) fn borrowed_copies(m: &AppModel, v: &SetView) -> Vec<(PathBuf, PathBuf, String)> {
    let job = |item: &str| m.item(item).and_then(|i| Some((i, i.job.as_ref()?)));
    let Some(SlotFill::Own { item: d }) = v.slots.get(&SlotKind::Diffuse) else {
        return vec![];
    };
    let Some((_, own)) = job(d) else {
        return vec![];
    };
    let stem = own.output.file_stem().unwrap_or_default();
    let stem = stem.to_string_lossy();
    let copy = |(kind, f): (&SlotKind, &SlotFill)| {
        let SlotFill::Borrowed { item, .. } = f else {
            return None;
        };
        let (owner, j) = job(item)?;
        let name = if kind.suffix().is_empty() {
            format!("{stem}.dds")
        } else {
            format!("{stem}_{}.dds", kind.suffix())
        };
        let dst = own.output.with_file_name(name);
        Some((j.output.clone(), dst, owner.job_key.clone()))
    };
    v.slots.iter().filter_map(copy).collect()
}

/// What the export about to start will write afterwards (computed when it starts, so edits made while it runs do
/// not change it).
pub fn prepare(m: &AppModel) -> Option<PendingJson> {
    prepare_for(m, false)
}

/// `prepare` for an export (`for_export`), which gets the outcome data too (Note PX): the set of each copy, and `outside`.
/// Review asks each second and reads neither, so it gets none.
pub(super) fn prepare_for(m: &AppModel, for_export: bool) -> Option<PendingJson> {
    let views = set_views(m);
    if m.target != Target::Cs {
        let mut copies = vec![];
        // Note HF9: copies are per-set files, made only for the sets in the run.
        for v in views.iter().filter(|v| m.in_run(&v.key)) {
            for (src, dst, owner_key) in borrowed_copies(m, v) {
                let set = if for_export {
                    v.id.clone()
                } else {
                    String::new()
                };
                copies.push((src, dst, owner_key, set));
            }
        }
        return (!copies.is_empty()).then(|| PendingJson {
            root: m.output_root(),
            path: PathBuf::new(),
            entries: vec![],
            copies,
            leaves_sets_out: m.leaves_sets_out(),
            held: vec![],
            outside: BTreeSet::new(),
        });
    }
    if m.keep_shared_json() {
        return None;
    }
    // Review E1 (Task 15a): the local files the JSON names (`json_files`): a link that names a set's output is a dep as
    // a borrow is; an own or borrowed file a `slotN` overrides is none (the set still converts its own).
    let roots = super::sets::output_roots(m);
    // 3b-F7, 3b-F12: a set outside the run gates nothing (Note HF9). One with a stored slot command gets its entry
    // only when its own checks pass; one with none is not checked, as on main.
    let (_, paths) = engine_inputs(m);
    let owners = packed_owners(&views);
    let refused = |v: &SetView| -> Option<String> {
        let mut why = set_blocks(m, v).into_iter().map(|i| i.text);
        let text = why
            .next()
            .or_else(|| unresolved_texts(v, &owners, &paths, m).into_iter().next())?;
        let prefix = format!("{}: ", v.id);
        Some(text.strip_prefix(&prefix).unwrap_or(&text).to_string())
    };
    let (mut entries, mut held, mut outside) = (vec![], vec![], BTreeSet::new());
    let refused_packs = RefusedPacks::new(m);
    // Design §5.1: a set with a texture-set block gets its entry only for the statics that use its diffuse.
    for v in views.iter().filter(|v| writes_entry(m, v)) {
        let commands = has_slot_link(&v.settings) || has_slot_clear(&v.settings);
        if for_export && !m.view_in_run(v) {
            outside.insert(v.id.clone());
        }
        match (commands && !m.view_in_run(v))
            .then(|| refused(v))
            .flatten()
        {
            Some(why) => held.push((v.id.clone(), why)),
            None => {
                let (e, winners) = entry_for(v, &owners, &paths, m, &roots);
                let deps = json_files(v)
                    .filter_map(|f| dependency(m, &owners, &roots, f, &e, &winners))
                    .chain({
                        let line = borrowed_line(&views, v);
                        let lenders = line.iter().map(|(_, from)| *from);
                        let ids = std::iter::once(v.id.as_str()).chain(lenders);
                        refused_dependencies(refused_packs.of(ids), v, &line)
                    })
                    .collect();
                entries.push((v.id.clone(), deps, e));
            }
        }
    }
    // GUI tweaks G4: the delete sections go last, so nothing after them changes the shapes they match.
    for (i, s) in m.sections().into_iter().enumerate() {
        if crate::model::sections::written(&s) {
            let e = EntryInput {
                settings: s,
                section: true,
                ..EntryInput::default()
            };
            entries.push((format!("delete section {}", i + 1), vec![], e));
        }
    }
    if entries.is_empty() && held.is_empty() {
        return None;
    }
    let [root, _] = roots;
    Some(PendingJson {
        path: pgp_json_path(m, &root),
        entries,
        copies: vec![],
        root,
        leaves_sets_out: m.leaves_sets_out(),
        held,
        outside,
    })
}

/// Note HF9: a dependency must succeed in this run, or be left untouched with its exact output on disk.
pub(super) fn dep_ok(
    p: &PendingJson,
    rows: &[Row],
    key: &str,
    output: &Path,
    slot_file: Option<&Path>,
) -> Result<(), String> {
    dep_ok_with(p, &Ran::new(rows), key, output, slot_file, &|f| f.is_file())
}

/// The rows of a run by job key, of which upper and lower case are one (ASCII). The first row of a key counts.
pub(super) struct Ran<'a>(HashMap<String, &'a RowState>);

impl<'a> Ran<'a> {
    pub(super) fn new(rows: impl IntoIterator<Item = &'a Row>) -> Self {
        let mut all = HashMap::new();
        // Every dependency is a primary file; an Also folder's row can have the same key.
        for r in rows.into_iter().filter(|r| !r.also) {
            all.entry(folded_key(&r.job_key)).or_insert(&r.state);
        }
        Ran(all)
    }
}

fn folded_key(key: &str) -> String {
    key_look();
    key.to_ascii_lowercase()
}

/// Tests count it.
pub(super) fn key_look() {
    #[cfg(feature = "test-hooks")]
    KEY_LOOKS.with(|n| n.set(n.get() + 1));
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static KEY_LOOKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Omitted entries seen by json_text on this thread and how many it collected for the report.
    pub static OMITTED_ENTRIES: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// Tests: the job keys folded on this thread so far, and the rows of a dry run gone past.
#[cfg(feature = "test-hooks")]
pub fn key_looks() -> u64 {
    KEY_LOOKS.with(std::cell::Cell::get)
}

/// `dep_ok` with `exists` for the files on disk: a dry run counts those the run would make.
fn dep_ok_with(
    p: &PendingJson,
    ran: &Ran,
    key: &str,
    output: &Path,
    slot_file: Option<&Path>,
    exists: &dyn Fn(&Path) -> bool,
) -> Result<(), String> {
    if let Some(state) = ran.0.get(&folded_key(key)) {
        // An intentional skip can supply a dependency only while the file is actually there.
        match state {
            RowState::Skipped(engine::events::SkipKind::OnExistingSkip, _) => {}
            RowState::Done { .. }
            | RowState::Copied(_)
            | RowState::UpToDate
            | RowState::CheckFailed
            | RowState::Kept => {
                if slot_file.is_none() {
                    return Ok(());
                }
            }
            _ => return Err(state.label()),
        }
    } else if !p.leaves_sets_out {
        return Err("not exported".into());
    }
    (exists(output) && slot_file.is_none_or(exists))
        .then_some(())
        .ok_or_else(|| "not exported yet".into())
}

/// Whether the texture `src` may be copied, by the row of its owner `owner_key`; one made outside the run has none.
pub(super) fn copy_ok(
    p: &PendingJson,
    ran: &Ran,
    owner_key: &str,
    src: &Path,
    exists: &dyn Fn(&Path) -> bool,
) -> Result<(), String> {
    match owner_key {
        "" => Ok(()),
        key => dep_ok_with(p, ran, key, src, None, exists),
    }
}

/// Whether the PGPatcher JSON gets the entry `e`, or which of its `deps` keeps it out.
fn entry_ok(
    p: &PendingJson,
    ran: &Ran,
    deps: &[JsonDependency],
    e: &EntryInput,
    exists: &dyn Fn(&Path) -> bool,
) -> Result<(), String> {
    deps.iter().try_for_each(|d| {
        if let Some(why) = &d.broken {
            return Err(why.clone());
        }
        if let Some((n, game)) = &d.slot {
            if !e.written_slot(*n).is_some_and(|s| same_slot_file(s, game)) {
                return Err("not exported yet".into());
            }
        }
        let slot_file = d.slot_file.as_deref();
        dep_ok_with(p, ran, &d.job_key, &d.output, slot_file, exists)?;
        let Some(set) = &d.needs_blue else {
            return Ok(());
        };
        // A requested skip leaves the old header just as a partial export does.
        let row = ran.0.get(&folded_key(&d.job_key));
        let skipped = matches!(
            row,
            Some(RowState::Skipped(
                engine::events::SkipKind::OnExistingSkip,
                _
            ))
        );
        if (row.is_none() || skipped) && holds_two_channels(&d.output)? {
            let file = file_label(&d.output);
            return Err(if skipped {
                format!("{file} is still BC5")
            } else {
                format!("{file} is still BC5: export {set} too")
            });
        }
        Ok(())
    })
}

fn file_label(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The files `deps` ask for.
pub(super) fn files_of(deps: &[JsonDependency]) -> impl Iterator<Item = &Path> {
    deps.iter()
        .flat_map(|d| std::iter::once(&d.output).chain(&d.slot_file))
        .map(PathBuf::as_path)
}

/// What `copy_files` hands `publish` as the file's claim: the export's approval for this exact path, which alone
/// decides, else the record written for it (FS-C31). Review's copy preview asks the same (FS-C51).
pub(super) fn copy_claim<'a>(
    approved: Option<&'a str>,
    recorded: Option<&'a str>,
) -> Option<&'a str> {
    approved.or(recorded)
}

/// The `Claim` `copy_files` publishes under: `copy_claim`'s answer, placed as the approval when there is one (it alone
/// decides) and as the record otherwise, so export and preview share the one rule (FS-C52).
pub(super) fn copy_publish_claim<'a>(
    approved: Option<&'a str>,
    recorded: Option<&'a str>,
) -> engine::publish::Claim<'a> {
    let one = copy_claim(approved, recorded);
    if approved.is_some() {
        engine::publish::Claim {
            approved_sha256: one,
            ..Default::default()
        }
    } else {
        engine::publish::Claim {
            recorded_sha256: one,
            ..Default::default()
        }
    }
}

/// Where Review's copy preview sends a destination (FS-C52): the link check comes before every shortcut, the
/// produced one included. `Refused`: a link there is kept, so no write is listed; `Produced`: this run produces the
/// destination, so its write is the run's; `Asked`: the disk decides.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CopyRoute {
    Refused,
    Produced,
    Asked,
}

pub(super) fn copy_route(produced: bool, link: bool) -> CopyRoute {
    match (produced, link) {
        (true, true) => CopyRoute::Refused,
        (true, false) => CopyRoute::Produced,
        (false, _) => CopyRoute::Asked,
    }
}

/// Whether `copy_files` writes (or adopts) a copy of `owner`'s bytes at a destination holding `current` (`None`:
/// absent; a dangling link reads as absent), under `claim` (`copy_claim`). A new file is written; equal bytes are
/// adopted; other bytes are replaced only when they hash to the claim. A link is never replaced: only equal bytes
/// behind it are adopted (FS-C51, as `publish`, FS-C49).
pub(super) fn copy_may_write(
    link: bool,
    current: Option<&str>,
    owner: &str,
    claim: Option<&str>,
) -> bool {
    match current {
        None => !link,
        Some(c) if c == owner => true,
        Some(c) => !link && claim == Some(c),
    }
}

/// After a successful export, the vanilla borrowed-slot copies (P4, P22). A copy replaces only a file it wrote
/// before (its hash is in `shas`, found by `history::record_for`, FS-C31), one the export's `approvals` name by hash, or
/// one with the same bytes. Any other file is kept, with a note and a `Copy` row in `fin` (Note LY); a destination
/// that appears late is kept the same way. None goes to one of the project's `sources` (Note PX53). `shas` gets the hash
/// of each copy written, and `fin` each copy's outcome; returns the copies written or adopted.
pub fn copy_files(
    p: &PendingJson,
    rows: &[Row],
    shas: &mut std::collections::BTreeMap<String, String>,
    approvals: &super::json_finish::Approvals,
    sources: &Sources,
    fin: &mut Finishing,
) -> Vec<std::path::PathBuf> {
    use super::export::{NotWrittenRow, RowKind};
    use engine::publish::{publish, Outcome};
    let (ran, mut done) = (Ran::new(rows), vec![]);
    for (src, dst, owner_key, set) in &p.copies {
        let outcome = |state| FileOutcome::new(FileKind::Copy, Some(set), dst, state);
        let failed = |fin: &mut Finishing, why: String| {
            fin.notes.push(format!(
                "could not copy {} → {} ({why})",
                src.display(),
                dst.display()
            ));
            fin.files.push(outcome(FileState::Failed).because(why));
        };
        if let Err(why) = copy_ok(p, &ran, owner_key, src, &|f| f.is_file()) {
            failed(fin, why);
            continue;
        }
        let bytes = match std::fs::read(src) {
            Ok(b) => b,
            Err(e) => {
                failed(fin, format!("{e}; not exported?"));
                continue;
            }
        };
        // FS-C31: only the record written for this very file grants; the export's approval for this exact path alone
        // decides (spec C9). `publish` observes the destination once and re-reads it before replacing (cost: one
        // observation and one pre-replace read per borrowed copy on every export).
        let recorded = super::history::record_for(shas, dst);
        if let Some(why) = sources.refuses(dst, |sha| recorded == Some(sha)) {
            failed(fin, why);
            continue;
        }
        if let Some(why) = fin.refuses(dst) {
            failed(fin, why);
            continue;
        }
        let approved = super::json_finish::approved_for(approvals, dst);
        let claim = copy_publish_claim(approved, recorded);
        match publish(dst, &bytes, &claim, None) {
            Ok(Outcome::Done { kind, sha256, .. }) => {
                super::history::put_record(shas, dst, sha256);
                fin.notes
                    .push(format!("copied {} → {}", src.display(), dst.display()));
                fin.add(outcome(kind.into()), &mut done);
            }
            Ok(Outcome::NotWritten(entry)) => {
                fin.files
                    .push(outcome(FileState::Kept).because(entry.reason.to_string()));
                fin.notes
                    .push(super::json_finish::kept_note(dst, &entry.reason));
                fin.refused.push(NotWrittenRow {
                    kind: RowKind::Copy,
                    entry,
                    selected: false,
                });
            }
            Err(e) => failed(fin, e.to_string()),
        }
    }
    done
}

/// [`entry_ok`] of each of `p.entries`, after a run with these rows. `exists`: a file is on disk by then.
pub(super) fn entries_ok(
    p: &PendingJson,
    ran: &Ran,
    exists: &dyn Fn(&Path) -> bool,
) -> Vec<Result<(), String>> {
    let ok = |(_, deps, e): &(_, Vec<_>, _)| entry_ok(p, ran, deps, e, exists);
    p.entries.iter().map(ok).collect()
}

/// The PGPatcher JSON text `finish` writes when `ok` is what became of `p.entries` ([`entries_ok`]), and its entry count.
/// `Err` (with its note) when it writes none: why, or `None` when no set in the run was to have an entry. `omitted` gets
/// each set left out of the text, but not those `held` back: the export has them from its start.
pub(super) fn json_text(
    p: &PendingJson,
    ok: &[Result<(), String>],
    notes: &mut Vec<String>,
    mut omitted: Option<&mut Vec<Omission>>,
) -> Result<(String, usize), Option<String>> {
    let left_out = |id: &str, why: &str| format!("not in JSON: {id} ({why})");
    let not_written = |notes: &mut Vec<String>, why: String| {
        notes.push(format!("PGPatcher JSON not written: {why}"));
        why
    };
    notes.extend(p.held.iter().map(|(id, why)| left_out(id, why)));
    if p.entries.is_empty() {
        return Err(None);
    }
    let mut kept = vec![];
    for ((id, _, e), ok) in p.entries.iter().zip(ok) {
        match ok {
            Ok(()) => {
                for key in crate::pgp::prefix::malformed_colours(&e.settings) {
                    notes.push(format!(
                        "{id}: {key} is not a colour (an array of three numbers), so it is left out of the PGPatcher JSON"
                    ));
                }
                kept.push(e.clone());
            }
            Err(why) => {
                notes.push(left_out(id, why));
                #[cfg(feature = "test-hooks")]
                OMITTED_ENTRIES.with(|counts| {
                    let (seen, collected) = counts.get();
                    counts.set((seen + 1, collected + usize::from(omitted.is_some())));
                });
                if let Some(o) = omitted.as_deref_mut() {
                    o.push(Omission {
                        kind: FileKind::PgPatcher,
                        set: id.clone(),
                        why: why.clone(),
                        failure: !p.outside.contains(id),
                    });
                }
            }
        }
    }
    // DECISIONS AF1: delete sections alone would strip vanilla shapes with no PBR replacement; keep the old JSON.
    if p.entries.iter().all(|(_, _, e)| e.section) {
        not_written(
            notes,
            "there is no PBR set, and delete sections alone are not written".into(),
        );
        return Err(None);
    }
    if kept.iter().all(|e| e.section) {
        let why = not_written(
            notes,
            "no PBR set exported completely (the previous JSON is kept; delete sections alone would remove shapes with no PBR replacement)"
                .into(),
        );
        let in_run = |id: &String, e: &EntryInput| !e.section && !p.outside.contains(id);
        let due = p.entries.iter().any(|(id, _, e)| in_run(id, e));
        return Err(due.then_some(why));
    }
    let doc = document(&kept);
    if let Err(errs) = validate(&doc.to_value()) {
        return Err(Some(not_written(
            notes,
            format!("it does not validate ({})", errs[0]),
        )));
    }
    Ok((to_text(&doc), kept.len()))
}

/// After a successful export: the JSON of the sets that fully exported (spec §6.1, §6.4), published (Note LY, spec
/// C1) when the file is absent, holds these bytes, hashes to `recorded` (the record for this exact path) or to
/// `approved` (an overwrite the user approved, which alone decides). `Written` carries the hash of the text (C3). A
/// case-only rename of the file is settled after the write, as for the guarded JSON (`history::fix_case`, C14).
pub fn finish(
    p: &PendingJson,
    rows: &[Row],
    recorded: Option<&str>,
    approved: Option<&str>,
    fin: &mut Finishing,
) -> Finish {
    use engine::publish::{publish, Claim, Outcome};
    let ok = entries_ok(p, &Ran::new(rows), &|f| f.is_file());
    let omitted = Some(&mut fin.omissions);
    let (text, kept) = match json_text(p, &ok, &mut fin.notes, omitted) {
        Ok(t) => t,
        Err(why) => return why.map_or(Finish::Nothing, Finish::Failed),
    };
    if let Some(why) = fin.refuses(&p.path) {
        fin.notes.push(format!("PGPatcher JSON not written: {why}"));
        return Finish::Failed(why);
    }
    let claim = Claim {
        recorded_sha256: recorded,
        approved_sha256: approved,
        ..Claim::default()
    };
    let twin = super::history::case_twin(&p.path);
    match publish(&p.path, text.as_bytes(), &claim, None) {
        Ok(Outcome::Done { kind, sha256, .. }) => {
            if let Some(old) = twin {
                if let Err(e) = super::history::fix_case(&old, &p.path) {
                    fin.notes.push(format!(
                        "PGPatcher JSON {}: its old spelling was left: {e}",
                        p.path.display()
                    ));
                }
            }
            fin.notes.push(format!(
                "PGPatcher JSON written: {} ({})",
                p.path.display(),
                super::code_text::counted(kept, "entry", "entries")
            ));
            Finish::Written(sha256, kind.into())
        }
        Ok(Outcome::NotWritten(nw)) => {
            fin.notes
                .push(super::json_finish::kept_note(&p.path, &nw.reason));
            Finish::Refused(nw)
        }
        Err(e) => {
            fin.notes.push(format!("PGPatcher JSON not written: {e}"));
            Finish::Failed(e.to_string())
        }
    }
}

/// The note for an export that did not end cleanly: nothing is written then, neither the JSON nor the vanilla
/// copies (audit 08f-3).
pub fn unfinished_note(p: &PendingJson, failed: bool) -> Option<String> {
    let what = if !p.entries.is_empty() {
        "PGPatcher JSON not written"
    } else if !p.copies.is_empty() {
        "borrowed-slot copies not made"
    } else {
        return None;
    };
    let why = if failed { "failed" } else { "was cancelled" };
    Some(format!("{what}: the export {why}"))
}

/// What the PGPatcher JSON editor shows (DECISIONS AG106): the export blocks (errors) and the pitfalls the export
/// asks about (warnings), each on its entry or in the general box. An Advanced skin set (AG90) or any set that is
/// not a TruePBR set has no entry and no line here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JsonIssues {
    /// `(set id, text)` for an entry in the editor.
    pub errors: Vec<(String, String)>,
    pub warnings: Vec<(String, String)>,
    /// Belong to no entry: project-wide blocks, and a TruePBR set that has no entry.
    pub general_errors: Vec<String>,
    pub general_warnings: Vec<String>,
}

impl JsonIssues {
    pub fn error_count(&self) -> usize {
        self.errors.len() + self.general_errors.len()
    }
    pub fn warning_count(&self) -> usize {
        self.warnings.len() + self.general_warnings.len()
    }
}

/// Sorts the blocks and the pitfalls onto `entry_ids` (the sets that have an entry), by set id.
pub fn json_issues(m: &AppModel, entry_ids: &[&str]) -> JsonIssues {
    use std::cell::LazyCell;

    let views = super::sets::views(m);
    let entries = LazyCell::new(|| {
        entry_ids
            .iter()
            .map(|id| fold_id(id))
            .collect::<HashSet<_>>()
    });
    let json = LazyCell::new(|| {
        views
            .iter()
            .filter(|v| v.json)
            .map(|v| fold_id(&v.id))
            .collect::<HashSet<_>>()
    });
    let mut out = JsonIssues::default();
    let mut place = |i: ExportIssue, error: bool| {
        let id = fold_id(&i.set_id);
        if entries.contains(&id) {
            // "<set id>: <message>" shows as the message, under the entry that says whose it is.
            let text = i.text.strip_prefix(&format!("{}: ", i.set_id));
            let text = text.unwrap_or(&i.text).to_string();
            let to = if error {
                &mut out.errors
            } else {
                &mut out.warnings
            };
            to.push((i.set_id, text));
        } else if i.set_id.is_empty() || json.contains(&id) {
            let to = if error {
                &mut out.general_errors
            } else {
                &mut out.general_warnings
            };
            to.push(i.text);
        }
    };
    for i in export_blocks(m).iter().cloned() {
        place(i, true);
    }
    // Only the sets' pitfalls are asked.
    for i in pitfall_asks(m).iter().cloned() {
        place(i, false);
    }
    for i in views.iter().flat_map(broken_links) {
        place(i, false);
    }
    out
}

/// Note RG2: the slots of `v` whose texture is not written. The window never blocks on one, but the file doesn't get the
/// set's entry; a command is stopped (Note PX).
pub(super) fn broken_links(v: &SetView) -> impl Iterator<Item = ExportIssue> + '_ {
    v.linked.iter().filter_map(move |(n, l)| {
        let why = l.broken.as_ref()?;
        Some(issue(
            v,
            format!("{}: left out of the JSON: slot {n}: {why}", v.id),
            format!(
                "remove slot{n} and its line in [sets.slot_links], or name in that line a texture the export writes"
            ),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pgp::prefix::check_file_name;

    /// Note LG, HF9: a dependency whose check in place failed is untouched and on disk, so it is accepted as a
    /// `Done { passed: false }` one is; a queued one is not.
    #[test]
    fn a_dependency_that_failed_its_check_in_place_is_accepted() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("a.dds");
        std::fs::write(&file, b"x").unwrap();
        let p = PendingJson {
            root: d.path().to_path_buf(),
            path: d.path().join("j.json"),
            entries: vec![],
            copies: vec![],
            leaves_sets_out: false,
            held: vec![],
            outside: Default::default(),
        };
        let row = |state| Row {
            also: false,
            job_key: "g/a.dds".into(),
            path: "g/a.png".into(),
            state,
            warnings: vec![],
        };
        let rows = [row(RowState::CheckFailed)];
        assert_eq!(dep_ok(&p, &rows, "g/a.dds", &file, None), Ok(()));
        assert_eq!(dep_ok(&p, &rows, "g/a.dds", &file, Some(&file)), Ok(()));
        let rows = [row(RowState::Queued)];
        assert_eq!(
            dep_ok(&p, &rows, "g/a.dds", &file, None),
            Err("queued".to_string())
        );
    }

    /// A `PendingJson` that only copies `src` to `dst` (no owner row, so the copy is not gated).
    fn copy_only(src: &Path, dst: &Path) -> PendingJson {
        PendingJson {
            root: Default::default(),
            path: PathBuf::new(),
            entries: vec![],
            copies: vec![(
                src.to_path_buf(),
                dst.to_path_buf(),
                String::new(),
                "borrower".into(),
            )],
            leaves_sets_out: false,
            held: vec![],
            outside: Default::default(),
        }
    }

    /// Note LY, FS-C10: a first copy publishes no-clobber. A file that appears at the destination between the check
    /// and the publish is kept and listed, and no record is made for it. Catches `write_atomic` for a first copy,
    /// which replaces the late file.
    #[test]
    fn a_borrowed_copy_that_appears_late_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("owner.dds");
        std::fs::write(&src, b"owner bytes").unwrap();
        let dst = d.path().join("out").join("borrower_n.dds");
        let q = dst.clone();
        let _hook = engine::publish::on_before_swap(&dst, move || {
            std::fs::create_dir_all(q.parent().unwrap()).unwrap();
            std::fs::write(&q, b"late").unwrap();
        });
        let (mut shas, mut fin) = (Default::default(), Finishing::default());
        copy_files(
            &copy_only(&src, &dst),
            &[],
            &mut shas,
            &Default::default(),
            &Default::default(),
            &mut fin,
        );
        let Finishing { notes, refused, .. } = fin;
        assert_eq!(std::fs::read(&dst).unwrap(), b"late", "{notes:?}");
        assert!(shas.is_empty(), "no record for a file kept: {shas:?}");
        assert_eq!(refused.len(), 1, "{notes:?}");
        assert_eq!(refused[0].kind, super::super::export::RowKind::Copy);
        assert_eq!(
            refused[0].entry.reason,
            engine::publish::NotWrittenReason::AppearedDuringExport
        );
        assert_eq!(refused[0].entry.path, dst);
    }

    /// Note SJ: a copy goes through the export's folder guard.
    #[test]
    fn a_copy_the_guard_refuses_is_not_written() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("owner.dds");
        std::fs::write(&src, b"owner bytes").unwrap();
        let dst = d.path().join("borrower_n.dds");
        let (mut shas, mut fin) = (Default::default(), Finishing::default());
        fin.guard = Some(engine::api::FolderGuard::new(|_| Err("barred".into())));
        copy_files(
            &copy_only(&src, &dst),
            &[],
            &mut shas,
            &Default::default(),
            &Default::default(),
            &mut fin,
        );
        assert!(!dst.exists() && shas.is_empty(), "{:?}", fin.notes);
        assert!(
            fin.notes.iter().any(|n| n.contains("barred")),
            "{:?}",
            fin.notes
        );
    }

    /// A copy that cannot be made says where it was going, not only where it came from. Catches a note naming only
    /// the source. A plain file stands where the destination's folder should be.
    #[test]
    fn a_failed_copy_note_names_the_destination() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("owner.dds");
        std::fs::write(&src, b"owner bytes").unwrap();
        std::fs::write(d.path().join("out"), b"a file, not a folder").unwrap();
        let dst = d.path().join("out").join("borrower_n.dds");
        let (mut shas, mut fin) = (Default::default(), Finishing::default());
        copy_files(
            &copy_only(&src, &dst),
            &[],
            &mut shas,
            &Default::default(),
            &Default::default(),
            &mut fin,
        );
        let Finishing { notes, refused, .. } = fin;
        let want = format!("could not copy {} → {} (", src.display(), dst.display());
        assert!(notes.iter().any(|n| n.starts_with(&want)), "{notes:?}");
        assert!(shas.is_empty() && refused.is_empty());
    }

    /// Fix round 1 (minor 1): the two early returns name the destination too, so two borrowers of one owner can be
    /// told apart. Catches an early-return note that names only the source.
    #[test]
    fn an_owner_failure_note_names_each_destination() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("owner.dds");
        let (one, two) = (d.path().join("one_n.dds"), d.path().join("two_n.dds"));
        let mut p = copy_only(&src, &one);
        p.copies
            .push((src.clone(), two.clone(), "o/owner.dds".into(), "two".into()));
        p.copies[0].2 = "o/owner.dds".into();
        let row = |state| Row {
            also: false,
            job_key: "o/owner.dds".into(),
            path: String::new(),
            state,
            warnings: vec![],
        };
        for (rows, why) in [
            (vec![row(RowState::Failed("boom".into()))], "failed"),
            // Done, but the file is not there to read.
            (vec![row(RowState::UpToDate)], "not exported yet"),
        ] {
            let (mut shas, mut fin) = (Default::default(), Finishing::default());
            copy_files(
                &p,
                &rows,
                &mut shas,
                &Default::default(),
                &Default::default(),
                &mut fin,
            );
            let notes = fin.notes;
            for dst in [&one, &two] {
                let want = format!("could not copy {} → {} (", src.display(), dst.display());
                assert!(
                    notes.iter().any(|n| n.starts_with(&want)),
                    "{why}: {notes:?}"
                );
            }
        }
        // The owner exports, then cannot be read (a folder stands at its path).
        std::fs::create_dir(&src).unwrap();
        let rows = [row(RowState::Done { passed: true })];
        let mut fin = Finishing::default();
        copy_files(
            &p,
            &rows,
            &mut Default::default(),
            &Default::default(),
            &Default::default(),
            &mut fin,
        );
        let notes = fin.notes;
        let want = format!("could not copy {} → {} (", src.display(), two.display());
        assert!(notes.iter().any(|n| n.starts_with(&want)), "{notes:?}");
    }

    /// FS-C52: a link at a copy destination the run also produces is refused before the produced shortcut lists it,
    /// and the export publishes under the same claim `copy_claim` gives the preview. Catches a route that lists a
    /// linked produced destination, and a claim that keeps the record beside an approval.
    #[test]
    fn a_link_is_asked_before_the_produced_shortcut_and_the_claims_agree() {
        assert_eq!(copy_route(true, true), CopyRoute::Refused);
        assert_eq!(copy_route(true, false), CopyRoute::Produced);
        assert_eq!(copy_route(false, true), CopyRoute::Asked);
        assert_eq!(copy_route(false, false), CopyRoute::Asked);
        let a = copy_publish_claim(Some("a"), Some("r"));
        assert_eq!((a.approved_sha256, a.recorded_sha256), (Some("a"), None));
        let r = copy_publish_claim(None, Some("r"));
        assert_eq!((r.approved_sha256, r.recorded_sha256), (None, Some("r")));
        let n = copy_publish_claim(None, None);
        assert_eq!((n.approved_sha256, n.recorded_sha256), (None, None));
    }

    /// FS-C51: the copy rule Review's preview shares with `copy_files`. A new file or equal bytes are written or
    /// adopted; other bytes only under the claim (the approval, else the record); a link is never replaced, and a
    /// dangling one (reading as absent) is not a new file. Catches a rule that reads a dangling link as new.
    #[test]
    fn the_copy_rule_grants_by_claim_and_never_through_a_link() {
        assert_eq!(
            copy_claim(Some("a"), Some("r")),
            Some("a"),
            "approval alone decides"
        );
        assert_eq!(copy_claim(None, Some("r")), Some("r"));
        // (link, current, claim) -> grants, owner "o".
        let rows = [
            (false, None, None, true),
            (false, Some("o"), None, true),
            (false, Some("x"), None, false),
            (false, Some("x"), Some("x"), true),
            (false, Some("x"), Some("y"), false),
            (true, None, Some("x"), false),
            (true, Some("o"), None, true),
            (true, Some("x"), Some("x"), false),
        ];
        for (link, current, claim, grants) in rows {
            assert_eq!(
                copy_may_write(link, current, "o", claim),
                grants,
                "{link} {current:?} {claim:?}"
            );
        }
    }

    /// Final fix 5: a filled slot of a no-albedo JSON set that no path names (a kept DDS, no job) is locked, so
    /// PGPatcher keeps the mesh's own; a named one and an explicit lock are left alone.
    #[test]
    fn a_filled_slot_no_path_names_is_locked() {
        let mut v = SetView::new("k".into(), "a/b".into(), vec![]);
        v.json = true;
        v.slots
            .insert(SlotKind::Normal, SlotFill::Own { item: "x".into() });
        v.slots
            .insert(SlotKind::Emissive, SlotFill::Own { item: "y".into() });
        let named: BTreeMap<u8, String> = [(3, "named.dds".to_string())].into();
        let mut s = Settings::new();
        s.insert("lock_parallax".into(), Value::Bool(false));
        lock_empty_slots(&v, &named, &mut s);
        assert_eq!(s.get("lock_normal"), Some(&Value::Bool(true)));
        assert_eq!(s.get("lock_emissive"), None, "named");
        assert_eq!(s.get("lock_rmaos"), Some(&Value::Bool(true)), "empty 6");
        assert_eq!(s.get("lock_parallax"), Some(&Value::Bool(false)), "kept");
        assert_eq!(s.get("lock_cnr"), None, "an empty slot 7 stays as before");
    }

    /// Backlog L8: the JSON-name check and `check_file_name` refuse the same device names, trailing dots and spaces
    /// and separators, with the same wording.
    #[test]
    fn both_file_name_checks_refuse_the_same_names() {
        for bad in [
            "CON", "nul", "Com1", "lpt9.txt", "name.", "name ", "a/b", r"a\b", "a:b",
        ] {
            let a = file_name_problem("x", bad).unwrap_or_else(|| panic!("{bad:?} passes"));
            let b = check_file_name(bad, "x").unwrap_err().0;
            assert_eq!(a, b, "{bad:?}");
        }
        for good in ["textures", "My Pack", "com10", "console"] {
            assert_eq!(file_name_problem("x", good), None, "{good:?}");
            assert!(check_file_name(good, "x").is_ok(), "{good:?}");
        }
    }
}
