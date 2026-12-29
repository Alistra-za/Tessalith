//! Note HG: a set mapped to a texture set record (TXST) writes its outputs at the record's paths. Slots here are the
//! record's 1-based lighting slots (`Subtype::txst_slot`, `TxstMap::slots` keys), never `SlotKind` indexes.

use super::items::{ItemKind, ItemStatus, TextureItem};
use super::known_paths::TxstRecord;
use super::pbr_export::writes_entry;
use super::sets::{
    entry_of, feature_slots, first_entries, has_slot_clear, has_slot_link, link_row_kind,
    linked_map_slot, member_output_key, missing_map_slot, projected_slot, recipe_suffix,
    renamed_output, slot_of, slot_string, DefaultOutputs, SetView, SlotFill, SlotKind, SlotLink,
    LAST_GAME_SLOT,
};
use super::target_mod::{FileBase, MeshPath};
use super::xpmf_json::is_landscape;
use super::AppModel;
use crate::pgp::prefix::check_rel_path;
use crate::sets_doc::{PackFamily, SetEntry, SlotSource, TxstMap};
use engine::codes::Code;
use engine::config::{Subtype, Target};
use engine::manifest::output_key;
use engine::sets::{fold_id, same_id, OutputKey};
use engine::shader::Shader;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where an output of the file `item_key` (relative to the input `root`) goes under the export folder so that its game
/// path is `record`, by `engine::discover::game_path`'s rule: the first `textures` folder below the root, else the
/// last one in the root's own path. `None` when `record` is not a `textures/...dds` path that stays inside the export
/// folder, or lies outside the root's own `textures` folder.
///
/// The record's spelling is normalised (agent ruling, Note HG): lower-case, `/`, empty and `.` components dropped,
/// so `textures/s/./a.dds` and `textures/s//a.dds` name the same output as `textures/s/a.dds`; `..` is refused.
// shortcut: containment is by path components only, so a junction the user made inside the export folder is followed
// as it is for every other output; upgrade when the engine's write boundary resolves real paths.
pub fn record_rel(root: &Path, item_key: &str, record: &str) -> Option<PathBuf> {
    let record = record.replace('\\', "/");
    if record.starts_with('/') {
        return None;
    }
    let parts: Vec<String> = record
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .map(str::to_ascii_lowercase)
        .collect();
    let rec = parts.join("/");
    if parts.first().map(String::as_str) != Some("textures")
        || !rec.ends_with(".dds")
        || check_rel_path(&rec, "record path").is_err()
    {
        return None;
    }
    let key = item_key.replace('\\', "/");
    let dirs: Vec<&str> = key.split('/').collect();
    let dirs = &dirs[..dirs.len() - 1];
    let rel = if let Some(i) = dirs.iter().position(|c| c.eq_ignore_ascii_case("textures")) {
        let before = dirs[..i].join("/");
        if before.is_empty() {
            rec
        } else {
            format!("{before}/{rec}")
        }
    } else {
        let comps: Vec<String> = root
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect();
        match comps.iter().rposition(|c| c == "textures") {
            Some(i) => {
                let prefix = format!("{}/", comps[i..].join("/"));
                rec.strip_prefix(&prefix)?.to_string()
            }
            None => rec,
        }
    };
    // The result is checked too: stripping a prefix must never leave a rooted or empty path.
    (!rel.starts_with('/') && check_rel_path(&rel, "record path").is_ok())
        .then(|| PathBuf::from(rel))
}

/// The record slot (1-based) a file fills: none for a raw packing source or a helper, as `slot_of` is; unlike
/// `slot_kind` it covers the env mask, complex material and `msn_specular`.
pub fn record_slot(item: &TextureItem) -> Option<u8> {
    if matches!(item.status, ItemStatus::PackedInto(_)) || item.kind == ItemKind::Helper {
        return None;
    }
    item.job.as_ref()?.profile.subtype.txst_slot()
}

/// Every output of a mapped set that its record names: (set id, output key, path under the export folder). A PBR set
/// on CS is left out (its prefix names its outputs), and so is a record path `record_rel` refuses.
pub fn record_entries(m: &AppModel, views: &[SetView]) -> Vec<(String, OutputKey, PathBuf)> {
    record_outputs(m, views)
        .into_iter()
        .map(|(id, key, rel, _)| (id, key, rel))
        .collect()
}

fn first_by_id<'a, T>(rows: impl Iterator<Item = (&'a str, T)>) -> HashMap<String, T> {
    let mut first = HashMap::with_capacity(rows.size_hint().0);
    for (id, row) in rows {
        first.entry(fold_id(id)).or_insert(row);
    }
    first
}

/// Keep the record's game path beside its installation path through output selection.
pub(super) fn record_outputs(
    m: &AppModel,
    views: &[SetView],
) -> Vec<(String, OutputKey, PathBuf, String)> {
    let (Some(doc), Some(root)) = (m.sets_doc.as_ref(), m.root.as_deref()) else {
        return vec![];
    };
    let mut out = vec![];
    let entries = doc.entries();
    if !entries.iter().any(|e| e.txst.is_some()) {
        return out;
    }
    let by_id = first_by_id(views.iter().map(|v| (v.id.as_str(), v)));
    let defaults = entries
        .iter()
        .any(|e| e.txst.as_ref().is_some_and(TxstMap::is_base))
        .then(|| DefaultOutputs::new(m))
        .flatten();
    // Ruling 3b-F21: the folders once per pass, not per member (`export_rel_in`).
    let mut prefix = None;
    for e in first_entries(&entries) {
        let Some(txst) = &e.txst else { continue };
        let Some(&v) = by_id.get(&fold_id(&e.id)) else {
            continue;
        };
        if m.record_ignored(v) {
            continue;
        }
        let base = txst.base.as_deref().zip(defaults.as_ref());
        // `DefaultOutputs::new` is `None` only without a root or export root; then no output is planned at all.
        if txst.is_base() && base.is_none() {
            continue;
        }
        for key in &v.members {
            let Some(item) = m.item(key) else { continue };
            if let Some((k, game, rel)) = member_write(root, v, item, &txst.slots, base) {
                // Note HQ6: explicit paths are under the export folder.
                let prefix = prefix.get_or_insert_with(|| m.plan_prefix());
                out.push((v.id.clone(), k, super::export_rel_in(prefix, &rel), game));
            }
        }
    }
    out
}

/// R1, the one rule for "this member of set `v`, under a record with `slots`, writes this path": the output key, the
/// record's path as stored, and where it goes under the export folder. `None` when the file keeps its own path: the
/// record names no slot for it, it has no job (a kept DDS), a packing source or a helper, or `record_rel` refuses the
/// path. `record_entries` (the plan) and `record_preview` (the picker) both call it.
///
/// Note HL3: under a base mapping (`base`: the base and the files' default names) a slot the source lacks goes to
/// the base's folder, named by the file's default name with the base's stem (`renamed_output`).
fn member_write(
    root: &Path,
    v: &SetView,
    item: &TextureItem,
    slots: &BTreeMap<u8, String>,
    base: Option<(&str, &DefaultOutputs)>,
) -> Option<(OutputKey, String, PathBuf)> {
    let slot = record_slot(item)?;
    let path = match (slots.get(&slot), base) {
        (Some(p), _) => p.clone(),
        (None, Some((base, defaults))) => {
            let (dir, stem) = base.rsplit_once('/')?;
            let named = renamed_output(&defaults.key(item, &v.members)?, stem, v.tails())?;
            format!("{dir}/{}", named.file_name()?.to_string_lossy())
        }
        (None, None) => return None,
    };
    let rel = record_rel(root, &item.key, &path)?;
    Some((member_output_key(v, item)?, path, rel))
}

/// `record_entries` without the owners: the explicit paths `engine_inputs` sends.
pub fn record_paths(m: &AppModel, views: &[SetView]) -> Vec<(OutputKey, PathBuf)> {
    record_entries(m, views)
        .into_iter()
        .map(|(_, k, p)| (k, p))
        .collect()
}

/// Whether a set holding `slots` is a PGPatcher PBR set on CS, whose mapping is ignored (`record_entries`). `finish_view`
/// has not run yet, so this reads the diffuse's subtype.
fn pbr_on_cs(m: &AppModel, slots: &BTreeMap<SlotKind, SlotFill>) -> bool {
    m.target == Target::Cs
        && slots
            .get(&SlotKind::Diffuse)
            .and_then(SlotFill::item)
            .and_then(|k| m.item(k))
            .and_then(|i| i.job.as_ref())
            .is_some_and(|j| j.profile.subtype == Subtype::PbrAlbedo)
}

/// Where each set's own files are written: game path (`game_key`) → (set id, item key). A
/// file in a slot its set's record names is at the record's path, else at its last plan's `job_key`. The first writer
/// in display order keeps a path two sets write (that is the duplicate row's business).
fn written_index<'a, 'b>(
    m: &AppModel,
    entry: impl Fn(&str) -> Option<&'b SetEntry>,
    sets: impl Iterator<Item = (&'a str, &'a BTreeMap<SlotKind, SlotFill>)>,
) -> HashMap<String, (String, String)> {
    let mut out = HashMap::new();
    for (id, slots) in sets {
        let txst = entry(id)
            .and_then(|e| e.txst.as_ref())
            .filter(|_| !pbr_on_cs(m, slots));
        for item in slots.values().filter_map(|f| match f {
            SlotFill::Own { item } => Some(item),
            _ => None,
        }) {
            let Some(it) = m.item(item) else { continue };
            let rel = txst
                .zip(m.root.as_deref())
                .and_then(|(t, root)| {
                    let path = t.slots.get(&record_slot(it)?)?;
                    record_rel(root, &it.key, path)
                })
                .map(|p| game_key(&p.to_string_lossy()))
                .or_else(|| (!it.job_key.is_empty()).then(|| game_key(&it.job_key)));
            if let Some(rel) = rel {
                out.entry(rel).or_insert((id.to_string(), item.clone()));
            }
        }
    }
    out
}

/// A key to resolve `record_rel` against for set `v`: its first file that is not a packed output (the rule reads the
/// folder it sits in).
fn key_of(m: &AppModel, v: &SetView) -> String {
    v.members
        .iter()
        .find(|k| m.item(k).is_some_and(|i| i.kind != ItemKind::Packed))
        .cloned()
        .unwrap_or_default()
}

/// The path `record` names for set `v`, as `written_index` spells it.
fn record_key(m: &AppModel, v: &SetView, record: &str) -> Option<String> {
    let rel = record_rel(m.root.as_deref()?, &key_of(m, v), record)?;
    Some(game_key(&rel.to_string_lossy()))
}

/// Agent ruling (Note HG): the index compares game paths, as R2 says. `rel` is a path under the export folder; this
/// folds it (`/`, ASCII lower case) and cuts everything before its first `textures` folder, so a host in another mod
/// folder (`mod_a/textures/s/x_n.dds`) matches the consumer's record path resolved under its own
/// (`mod_b/textures/s/x_n.dds`). With no `textures` folder (the root is at or inside it) every rel has the same shape
/// and stays whole.
pub(super) fn game_key(rel: &str) -> String {
    game_rel(&rel.replace('\\', "/")).to_ascii_lowercase()
}

/// `rel` (`/`-separated) from its first `textures` folder, its case kept, or whole when it has none.
pub(super) fn game_rel(rel: &str) -> &str {
    let mut at = 0;
    for part in rel.split('/') {
        if part.eq_ignore_ascii_case("textures") {
            return &rel[at..];
        }
        at += part.len() + 1;
    }
    rel
}

/// Whether a stored `slotN` on set `v` is what keeps a record from filling slot `n`: the set maps a record path for
/// that slot, and `fill_from_records` would fill it without the `slotN`. A frame asks for each such row, so the answers of
/// the last set are kept with the views.
pub(crate) fn record_fill_blocked(m: &AppModel, v: &SetView, n: u8) -> bool {
    let kept = |c: &super::ViewCache| {
        let (id, slots) = c.fill_blocked.as_ref()?;
        (*id == v.id).then(|| slots.clone())
    };
    let keep = |c: &mut super::ViewCache, slots| c.fill_blocked = Some((v.id.clone(), slots));
    super::cached(m, kept, keep, || blocked_fills(m, v)).contains(&n)
}

fn blocked_fills(m: &AppModel, v: &SetView) -> Arc<[u8]> {
    let (Some(t), Some(d)) = (&v.txst, &m.sets_doc) else {
        return [].into();
    };
    if pbr_on_cs(m, &v.slots) {
        return [].into();
    }
    #[cfg(feature = "test-hooks")]
    FILL_LOOKUPS.with(|c| c.set(c.get() + 1));
    let entries = d.entries();
    let Some(e) = entry_of(&entries, &v.id) else {
        return [].into();
    };
    let kept_out = |n: &u8| *n >= 2 && !slot_taken(v, e, *n) && !e.no_fill.contains(n);
    t.slots.keys().copied().filter(kept_out).collect()
}

#[cfg(feature = "test-hooks")]
thread_local! {
    /// The searches of the entries that `record_fill_blocked` made on this thread.
    pub static FILL_LOOKUPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Whether a source other than a `slotN` setting decided slot `n` of `v` (its entry is `e`) before any record: its own
/// file, an explicit borrow, or a pin.
fn slot_taken(v: &SetView, e: &SetEntry, n: u8) -> bool {
    v.slots.keys().any(|k| k.slot_number() == Some(n))
        || e.borrow.contains_key(&n)
        || v.locks.contains(&n)
}

/// Note HG: empty record slots of each mapped set borrow from the set that writes that path, or count as supplied.
/// Runs after `entry_view`, so an explicit borrow, a `slotN` and a pin are already there to win. `own_slots` are the
/// sets' own files by id, as the plan has them (before any borrow).
pub(super) fn fill_from_records<'a>(
    m: &AppModel,
    views: &mut [SetView],
    own_slots: &[(String, BTreeMap<SlotKind, SlotFill>)],
    entry: impl Fn(&str) -> Option<&'a SetEntry>,
) {
    let written = written_index(m, &entry, own_slots.iter().map(|(i, s)| (i.as_str(), s)));
    let hosts = first_by_id(own_slots.iter().map(|(id, slots)| (id.as_str(), slots)));
    let host_slots = |id: &str| hosts.get(&fold_id(id)).copied();
    for v in views.iter_mut() {
        let Some(e) = entry(&v.id) else {
            continue;
        };
        let Some(txst) = &e.txst else { continue };
        if pbr_on_cs(m, &v.slots) {
            continue;
        }
        // Ruling 3b-F13: a `slotN` of any value decides it on every set, a set that writes no entry included, as on
        // main: the decision feeds the engine's `borrowed_normal` input, so encoded bytes follow it.
        let decided = |v: &SetView, n: u8| {
            slot_taken(v, e, n)
                || (n <= LAST_GAME_SLOT && v.settings.contains_key(&format!("slot{n}")))
        };
        for (&n, path) in txst.slots.iter().filter(|(n, _)| **n >= 2) {
            if decided(v, n) {
                continue;
            }
            let writer = record_key(m, v, path)
                .and_then(|k| written.get(&k))
                .filter(|(w, _)| !same_id(w, &v.id));
            if e.no_fill.contains(&n) {
                let host = writer.map_or_else(String::new, |(w, _)| w.clone());
                v.fill_off.insert(n, host);
                continue;
            }
            let kind = writer.and_then(|(w, item)| {
                host_slots(w)?
                    .iter()
                    .find(|(k, f)| {
                        k.slot_number() == Some(n)
                            && matches!(f, SlotFill::Own { item: i } if i == item)
                    })
                    .map(|(k, _)| (*k, w.clone(), item.clone()))
            });
            match kind {
                Some((kind, from, item)) => {
                    v.filled.insert(n, from.clone());
                    v.slots.insert(kind, SlotFill::Borrowed { from, item });
                }
                None => {
                    v.record_supplied.insert(n, path.clone());
                }
            }
        }
        wet_with_the_normal(v, e, &host_slots);
    }
    for v in views.iter_mut() {
        let (filled, supplied) = (&v.filled, &v.record_supplied);
        v.set_warnings.retain(|w| {
            !missing_map_slot(w)
                .is_some_and(|n| filled.contains_key(&n) || supplied.contains_key(&n))
        });
    }
}

/// Review E1: fills `linked` of every set that writes a PGPatcher entry (`writes_entry`: a JSON set whose statics keep
/// the entry, Task 15a) from its non-empty `slotN` strings, and `features` of every such set:
/// each path is resolved to the set and file that write it, and the row it fills is that file's kind when the kind
/// belongs to the slot (a typed path's, or another kind's, is `link_row_kind`). A source is found in the index of every
/// planned output (`written_outputs`), so the opened folder does not matter; the first set in display order that
/// writes a path keeps it. Then each `SHADER-MISSING-MAP` warning of a slot that holds a link is dropped: the JSON
/// names a file for it. Runs after `finish_view` and the short names. Note RG1: a `slotN` that follows a texture
/// (`SetView::slot_refs`) is resolved by that texture, not by its string, and `settings` takes the path it has now.
pub(super) fn link_slots(m: &AppModel, views: &mut [SetView]) {
    let any_link = views.iter().any(|v| has_slot_link(&v.settings));
    if !any_link && !views.iter().any(|v| has_slot_clear(&v.settings)) {
        return;
    }
    if any_link {
        let followed = follow(m, views);
        for (v, found) in views.iter_mut().zip(&followed) {
            for (n, f) in found {
                if let Ok(f) = f {
                    v.settings
                        .insert(format!("slot{n}"), f.path.as_str().into());
                }
            }
        }
        set_links(m, views, &followed);
    }
    set_features(m, views);
}

#[cfg(feature = "test-hooks")]
thread_local! {
    /// Item keys folded on this thread to find a followed file by a key that differs in case.
    pub static KEYS_FOLDED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The texture a `slotN` follows: the view that holds it, its item key and the game path it is written to.
struct Followed {
    view: usize,
    item: String,
    path: String,
}

/// Note RG1, RG2: for each view, its `slot_refs` resolved by identity, or why the export writes no such file. The
/// indexes are built only when some slot follows a texture.
fn follow(m: &AppModel, views: &[SetView]) -> Vec<BTreeMap<u8, Result<Followed, String>>> {
    if views.iter().all(|v| v.slot_refs.is_empty()) {
        return views.iter().map(|_| BTreeMap::new()).collect();
    }
    let roots = super::sets::output_roots(m);
    let mut holder: HashMap<&str, usize> = HashMap::new();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    for (i, v) in views.iter().enumerate() {
        by_id.entry(fold_id(m.doc_id(&v.id))).or_insert(i);
        for k in &v.members {
            holder.entry(k).or_insert(i);
        }
    }
    // A key written by hand can differ in case. One pass over the items serves every slot whose exact key is gone.
    let folded: std::cell::OnceCell<HashMap<String, &TextureItem>> = Default::default();
    let by_fold = || {
        let mut all = HashMap::with_capacity(m.items.len());
        for i in &m.items {
            #[cfg(feature = "test-hooks")]
            KEYS_FOLDED.with(|c| c.set(c.get() + 1));
            all.entry(fold_id(&i.key)).or_insert(i);
        }
        all
    };
    let file = |key: &str| {
        let any_case = || folded.get_or_init(by_fold).get(&fold_id(key)).copied();
        m.item(key).or_else(any_case)
    };
    let of = |source: &SlotSource| -> Result<Followed, String> {
        let (view, it) = match source {
            SlotSource::File(key) => {
                let name = key.rsplit('/').next().unwrap_or(key);
                let it = file(key).ok_or_else(|| format!("{name} is no longer in this project"))?;
                let view = holder
                    .get(it.key.as_str())
                    .ok_or_else(|| format!("{name} is in no set, so it is not exported"))?;
                (*view, it)
            }
            SlotSource::Pack { set, family } => {
                let view = by_id
                    .get(&fold_id(set))
                    .ok_or_else(|| format!("{set} is no longer in this project"))?;
                let pack = views[*view]
                    .members
                    .iter()
                    .filter_map(|k| m.item(k))
                    .find(|i| pack_family(i) == Some(*family));
                let what = match family {
                    PackFamily::Rmaos => "RMAOS",
                    PackFamily::P => "height map (_p)",
                    PackFamily::M => "complex material map (_m)",
                };
                let it = pack.ok_or_else(|| format!("{set} no longer packs its {what}"))?;
                (*view, it)
            }
        };
        let key = member_output_key(&views[view], it);
        let path = super::sets::member_game_path_in(m, &roots, it, key.as_ref())?;
        Ok(Followed {
            view,
            item: it.key.clone(),
            path,
        })
    };
    views
        .iter()
        .map(|v| {
            (v.slot_refs.iter())
                .map(|(n, r)| (*n, of(&r.source)))
                .collect()
        })
        .collect()
}

/// The family of the packed output `it`; `None` for any other item.
fn pack_family(it: &TextureItem) -> Option<PackFamily> {
    (it.kind == ItemKind::Packed)
        .then(|| recipe_suffix(it))
        .flatten()
        .and_then(|s| PackFamily::of_suffix(&s))
}

/// Note RG: what a slot stores to follow `item`: its key, or for a packed output the set that packs it.
pub(super) fn source_of(m: &AppModel, item: &str) -> Option<SlotSource> {
    let it = m.item(item)?;
    if it.kind != ItemKind::Packed {
        return Some(SlotSource::File(it.key.clone()));
    }
    let views = super::sets::views(m);
    let v = views.iter().find(|v| v.members.contains(&it.key))?;
    Some(SlotSource::Pack {
        set: m.doc_id(&v.id).to_string(),
        family: pack_family(it)?,
    })
}

/// Note RG: every texture the plan writes at the game path `path` (`slot_path_key`'s rule), which a typed path follows
/// when it is the only one.
pub(super) fn sources_at(m: &AppModel, path: &str) -> Vec<SlotSource> {
    let want = slot_path_key(path);
    let roots = super::sets::output_roots(m);
    let views = super::sets::views(m);
    let mut items: Vec<&str> = vec![];
    for v in views.iter() {
        for it in v.members.iter().filter_map(|k| m.item(k)) {
            let at = projected_slot(m, &roots, it, member_output_key(v, it).as_ref());
            if at.is_some_and(|p| p.eq_ignore_ascii_case(&want)) && !items.contains(&&*it.key) {
                items.push(&it.key);
            }
        }
    }
    items.iter().filter_map(|k| source_of(m, k)).collect()
}

/// Review E1 (Task 15a): the path PGPatcher puts in a game slot for a `slotN` string, folded for comparison: its
/// explicit-slot rule (`pgpsim` `slots.rs`, `apply_slots`: ASCII lower case, `textures\` put in front unless the
/// string starts with it, `""` clears). So `pbr\a\b_n.dds` and `textures\pbr\a\b_n.dds` name one file, while
/// `other\textures\pbr\a\b_n.dds` names `textures\other\textures\…`. Unlike `game_key` (Note HG's record paths), no
/// part of the path is cut. Applied to the `slotN` string on the lookup side only (ruling 3b-F6): an index key is
/// already a game location.
pub(crate) fn slot_path_key(path: &str) -> String {
    let mut p = path.to_ascii_lowercase();
    if !p.is_empty() && !p.starts_with("textures\\") {
        p.insert_str(0, "textures\\");
    }
    p
}

/// One planned output in the link index (`written_outputs`).
#[derive(Clone, Copy)]
struct Written<'a> {
    from: &'a str,
    short: &'a str,
    item: &'a str,
    /// The output's slot kind (`slot_of`); `None` for an output that fills no slot (a complex `_m`).
    kind: Option<SlotKind>,
    /// The shader of set `from`.
    shader: Option<Shader>,
}

/// Review E1 (Task 15a): every planned output of every set (each member that writes a file of its own, the members
/// after the first of a slot kind and the unslotted outputs included), built in one pass. Rulings 3b-F6 and 3b-F16: a
/// key is the projected game location of the landed plan, folded for lookup. From another set uses the same
/// projection. An output without a game location is in no entry. The first set in display order that
/// writes a path keeps it. The folders are read once per build.
fn written_outputs<'a>(m: &'a AppModel, views: &'a [SetView]) -> HashMap<String, Written<'a>> {
    let mut out = HashMap::new();
    let roots = super::sets::output_roots(m);
    for v in views {
        for item in &v.members {
            let Some(it) = m.item(item) else {
                continue;
            };
            if let Some(p) = projected_slot(m, &roots, it, member_output_key(v, it).as_ref()) {
                out.entry(p.to_ascii_lowercase()).or_insert(Written {
                    from: &v.id,
                    short: &v.short,
                    item,
                    kind: slot_of(it),
                    shader: v.shader.as_ref().map(|p| p.shader),
                });
            }
        }
    }
    out
}

/// `BatchRequest::blue_read_normals` (Note SG): the normals that an XPMF profile or a coat slot reads with its stored
/// blue: every active reader in the project, in the run or not, and every one in a recorded profile or PGPatcher JSON
/// that is on disk now. An old file counts until an export has replaced it, so the scope changes nothing. The value
/// says which file it is where nothing but that file reads the normal. Empty off `cs`.
pub fn blue_read_normals(m: &AppModel) -> BTreeMap<PathBuf, Option<String>> {
    let mut out = BTreeMap::new();
    if m.target != Target::Cs {
        return out;
    }
    let views = super::sets::views(m);
    let entries = m.sets_doc.as_ref().map(|d| d.entries()).unwrap_or_default();
    let blocks: HashMap<String, _> = super::sets::first_entries(&entries)
        .filter_map(|e| Some((fold_id(&e.id), e.xpmf.as_ref()?)))
        .collect();
    let written = std::cell::OnceCell::new();
    for v in views.iter() {
        let mut items: Vec<&str> = vec![];
        if super::pbr_export::writes_entry(m, v) && super::pbr_export::coat_read(m, v) {
            let coat = feature_slots(v)
                .get(&SlotKind::Coat)
                .and_then(SlotFill::item);
            let linked = v.linked.get(&7).and_then(|l| l.item.as_deref());
            items.extend(coat.into_iter().chain(linked));
        }
        let block = blocks.get(&fold_id(&v.id)).filter(|_| is_landscape(v));
        if let Some(block) = block {
            for (key, slot) in [
                ("normalTexture", SlotKind::Normal),
                ("detailNormalTexture", SlotKind::DetailNormal),
            ] {
                match block.get(key) {
                    Some(serde_json::Value::String(path)) => {
                        let path = super::xpmf_json::normal_key(path);
                        let written = written.get_or_init(|| written_outputs(m, &views));
                        items.extend(written.get(&path).map(|w| w.item));
                    }
                    _ => items.extend(v.slots.get(&slot).and_then(SlotFill::item)),
                }
            }
        }
        // Only a `pbr_normal` has a default to keep: another file on the slot must not plan again.
        out.extend(items.into_iter().filter_map(|i| {
            let job = m.item(i)?.job.as_ref()?;
            (job.profile.subtype == Subtype::PbrNormal).then(|| (job.input.clone(), None))
        }));
    }
    if !m.left_profiles.is_empty() || !m.left_jsons.is_empty() {
        // The files an export of the sets that have a block, or an entry, writes anew.
        let folder = m.output_root().join(super::xpmf_json::FOLDER);
        let [root, _] = super::sets::output_roots(m);
        let profiles = blocks
            .keys()
            .filter_map(|id| super::xpmf_json::file_name(id).ok());
        let mut rewritten: Vec<String> = profiles
            .map(|name| super::history::record_key(&folder.join(name)))
            .collect();
        if views.iter().any(|v| super::pbr_export::writes_entry(m, v)) {
            let json = super::pbr_export::pgp_json_path(m, &root);
            rewritten.push(super::history::record_key(&json));
        }
        let written = written.get_or_init(|| written_outputs(m, &views));
        for (path, left) in m.left_profiles.iter().chain(&m.left_jsons) {
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            let again = !left.edited
                && (rewritten.iter()).any(|w| path.to_string_lossy().eq_ignore_ascii_case(w));
            let why = if again {
                format!("{file}, still on disk, reads this normal as it is stored (an export of its set rewrites it, so export once more)")
            } else {
                format!("{file}, on disk, reads this normal as it is stored")
            };
            for name in &left.normals {
                let w = written.get(name);
                let Some(job) = w.and_then(|w| m.item(w.item)?.job.as_ref()) else {
                    continue;
                };
                if job.profile.subtype == Subtype::PbrNormal {
                    out.entry(job.input.clone())
                        .or_insert_with(|| Some(why.clone()));
                }
            }
        }
    }
    out
}

/// Tests: the planned-output index (`written_outputs`) of the current views as (key, set id, item key), sorted.
#[cfg(feature = "test-hooks")]
pub fn written_output_index(m: &AppModel) -> Vec<(String, String, String)> {
    let views = super::sets::views(m);
    let mut out: Vec<_> = written_outputs(m, &views)
        .into_iter()
        .map(|(k, w)| (k, w.from.to_string(), w.item.to_string()))
        .collect();
    out.sort();
    out
}

/// Fills `linked` (see `link_slots`); `followed` is `follow`'s answer for these views.
fn set_links(
    m: &AppModel,
    views: &mut [SetView],
    followed: &[BTreeMap<u8, Result<Followed, String>>],
) {
    let written = std::cell::OnceCell::new();
    let found: Vec<BTreeMap<u8, SlotLink>> = views
        .iter()
        .zip(followed)
        .map(|(v, followed)| {
            // The cheap test first: `writes_entry` reads the set's statics.
            if !has_slot_link(&v.settings) || !writes_entry(m, v) {
                return BTreeMap::new();
            }
            (1..=LAST_GAME_SLOT)
                .filter_map(|n| {
                    let path = slot_string(&v.settings, n).filter(|p| !p.is_empty())?;
                    let mut broken = None;
                    let source = match followed.get(&n) {
                        Some(Ok(f)) => {
                            let from = &views[f.view];
                            m.item(&f.item).map(|it| Written {
                                from: &from.id,
                                short: &from.short,
                                item: &it.key,
                                kind: slot_of(it),
                                shader: from.shader.as_ref().map(|p| p.shader),
                            })
                        }
                        Some(Err(why)) => {
                            broken = Some(why.clone());
                            None
                        }
                        None => written
                            .get_or_init(|| written_outputs(m, views))
                            .get(&slot_path_key(path))
                            .copied(),
                    };
                    let (from, from_short, item, kind) = match source {
                        Some(w) => (
                            Some(w.from.to_string()),
                            Some(w.short.to_string()),
                            Some(w.item.to_string()),
                            w.kind,
                        ),
                        None => (None, None, None, None),
                    };
                    // A link shows on the row of the game slot it sits on: a typed path to another kind's output
                    // is that slot's row, not the source kind's.
                    let row = kind
                        .filter(|k| k.game_slot() == Some(n))
                        .or_else(|| link_row_kind(v, n));
                    let source = source
                        .filter(|w| w.kind.is_some())
                        .and_then(|w| Some((m.item(w.item)?, w.shader)));
                    let title = row.map_or("", |row| v.link_title(row, source));
                    Some((
                        n,
                        SlotLink {
                            path: path.to_string(),
                            from,
                            from_short,
                            item,
                            kind,
                            row,
                            title,
                            broken,
                        },
                    ))
                })
                .collect()
        })
        .collect();
    for (v, linked) in views.iter_mut().zip(found) {
        if linked.is_empty() {
            continue;
        }
        v.set_warnings.retain(|w| {
            !(w.code == Code::ShaderMissingMap
                && w.data["map"]
                    .as_str()
                    .and_then(linked_map_slot)
                    .is_some_and(|n| linked.get(&n).is_some_and(|l| l.row.is_some())))
        });
        v.linked = linked;
    }
}

/// Fills `features` of every set that writes an entry (`writes_entry`): a copy of `slots` that the exported `slotN`
/// values override.
/// A game slot holding a link to a file of the project (a set, an item, and a kind unless the slot follows the file,
/// Note RG7; a typed path that names no set output counts for nothing) loses its own and borrowed fills and gets the
/// file under the row the link fills (`row`), so the feature is the slot's, whatever the file was called in its source set. A cleared game slot (`slotN = ""`) over an
/// own or borrowed file loses that fill and gets none. The fills are dropped from `slots` first and the links'
/// rows inserted after, so a slot's link or clear never touches what another slot's link gives. A link whose texture is
/// gone (`SlotLink::broken`) takes the slot's fills away and gives none. A view's `features`
/// is `None` when no link counts and no game slot is cleared over an own or borrowed file (ledger 240).
fn set_features(m: &AppModel, views: &mut [SetView]) {
    for v in views.iter_mut() {
        let s = &v.settings;
        if !(has_slot_link(s) || has_slot_clear(s)) || !writes_entry(m, v) {
            continue;
        }
        let counts = |n: u8, l: &SlotLink| {
            let kindless = l.row.is_some() && v.slot_refs.contains_key(&n);
            l.from.is_some() && l.item.is_some() && (l.kind.is_some() || kindless)
        };
        let cleared = |n: u8| {
            slot_string(&v.settings, n) == Some("")
                && v.slots.iter().any(|(k, f)| {
                    k.game_slot() == Some(n)
                        && matches!(f, SlotFill::Own { .. } | SlotFill::Borrowed { .. })
                })
        };
        let drops = |n: u8| {
            let link = v.linked.get(&n);
            link.is_some_and(|l| counts(n, l) || l.broken.is_some()) || cleared(n)
        };
        if !(1..=LAST_GAME_SLOT).any(drops) {
            v.features = None;
            continue;
        }
        let mut features = v.slots.clone();
        features.retain(|k, _| !k.game_slot().is_some_and(drops));
        for (_, l) in v.linked.iter().filter(|(n, l)| counts(**n, l)) {
            // shortcut: a link on game slot 5 with no kind of the set on it has no row, so it turns no feature on;
            // upgrade when slot 5 has a feature key.
            if let (Some(row), Some(from), Some(item)) = (l.row, &l.from, &l.item) {
                features.insert(
                    row,
                    SlotFill::Borrowed {
                        from: from.clone(),
                        item: item.clone(),
                    },
                );
            }
        }
        v.features = Some(features);
    }
}

/// R8: a skin set whose normal came from a shared-map set `H` through its record also takes `H`'s `_wet` and
/// `_detail_n`, when `H` has them. Its own, an explicit borrow and a pin win, as for any fill.
fn wet_with_the_normal<'a>(
    v: &mut SetView,
    e: &SetEntry,
    host_slots: &impl Fn(&str) -> Option<&'a BTreeMap<SlotKind, SlotFill>>,
) {
    let Some(host) = v.filled.get(&2).cloned() else {
        return;
    };
    let skin = v
        .shader
        .as_ref()
        .is_some_and(|p| p.shader == Shader::AdvancedSkin)
        && v.slots.contains_key(&SlotKind::Diffuse);
    let Some(hs) = host_slots(&host).filter(|hs| skin && !hs.contains_key(&SlotKind::Diffuse))
    else {
        return;
    };
    for kind in [SlotKind::SkinWet, SlotKind::SkinDetail] {
        let Some(n) = kind.slot_number() else {
            continue;
        };
        let Some(SlotFill::Own { item }) = hs.get(&kind) else {
            continue;
        };
        if v.slots.contains_key(&kind) || e.borrow.contains_key(&n) || v.locks.contains(&n) {
            continue;
        }
        if e.no_fill.contains(&n) {
            v.fill_off.insert(n, host.clone());
            continue;
        }
        v.filled.insert(n, host.clone());
        v.slots.insert(
            kind,
            SlotFill::Borrowed {
                from: host.clone(),
                item: item.clone(),
            },
        );
    }
}

/// R7: the ids of the sets mapped to a record, with no `shader` of their own and members that pass the engine's
/// shared member rule ([`engine::group::shared_member_tails`]), whose record's colour path another set, a skin one,
/// writes. `set_shaders` marks them Advanced skin. The rule reads member names only, so it is the same in every plan;
/// `w.skin` is the last plan's, so this settles through the `EngineInputs` compare.
pub(super) fn record_shared_sets(m: &AppModel, views: &[SetView]) -> Vec<String> {
    let Some(doc) = m.sets_doc.as_ref() else {
        return vec![];
    };
    let entries = doc.entries();
    if !entries.iter().any(|e| e.txst.is_some()) {
        return vec![];
    }
    first_entries(&entries)
        .filter(|e| e.shader.is_none())
        .filter_map(|e| {
            let path = e.txst.as_ref()?.slots.get(&1)?;
            let v = views.iter().find(|v| same_id(&v.id, &e.id))?;
            // The engine's members are its input files, read by their `[inputs]` alias.
            let stems: Vec<String> = v
                .members
                .iter()
                .filter(|k| m.item(k).is_some_and(|i| i.kind != ItemKind::Packed))
                .map(|k| {
                    let rel = m.read_as_of(k).unwrap_or_else(|| k.clone());
                    let stem = Path::new(&rel).file_stem().unwrap_or_default();
                    stem.to_string_lossy().into_owned()
                })
                .collect();
            engine::group::shared_member_tails(&stems, &m.suffix_aliases)?;
            // Until the set is skin the plan may write a hand-added `x_wet` at the record's slot 1, so the writer to
            // find is another set's.
            let others = views
                .iter()
                .filter(|w| !same_id(&w.id, &v.id))
                .map(|w| (w.id.as_str(), &w.slots));
            let written = written_index(m, |id| entry_of(&entries, id), others);
            let (writer, _) = written.get(&record_key(m, v, path)?)?;
            let w = views.iter().find(|w| same_id(&w.id, writer))?;
            w.skin.then(|| e.id.clone())
        })
        .collect()
}

/// Whether two stored FormIDs are one: compared as hex numbers, `0x` optional, in any case. One that doesn't parse
/// matches only its own text.
fn formid_eq(a: &str, b: &str) -> bool {
    let number = |s: &str| {
        let hex = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"));
        u32::from_str_radix(hex.unwrap_or(s), 16).ok()
    };
    match (number(a), number(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a.eq_ignore_ascii_case(b),
    }
}

/// The FormID a mapping stores and the picker shows: the plugin's own `local` without its master digits, `0x`, upper
/// case, no leading zeros (`05000814` is `0x814`). Owner, 2026-11-06. Never from the load-order FormID: a light
/// plugin's `FE4CD814` would keep `4CD`, which moves with the load order.
pub fn formid_text(local: u32) -> String {
    format!("0x{:X}", local & 0x00FF_FFFF)
}

/// The plugin that defines the record whose own copy has `local` in plugin `own`: its master at the index the first
/// two digits hold, or `own` when the index is at or past `masters.len()` (`clamp_local`).
pub fn defining_plugin(local: u32, own: &str, masters: &[String]) -> String {
    masters
        .get((local >> 24) as usize)
        .map_or_else(|| own.to_string(), Clone::clone)
}

/// The records of `list` that contain every word of `query` (case-insensitive, `\` read as `/`) in their EDID, plugin,
/// winning plugin, FormID or colour path.
pub fn filter_records<'a>(list: &'a [TxstRecord], query: &str) -> Vec<&'a TxstRecord> {
    record_hits(list, query)
        .into_iter()
        .map(|i| &list[i])
        .collect()
}

/// [`filter_records`] as indexes into `list`, for a picker that keeps its hits between frames.
pub fn record_hits(list: &[TxstRecord], query: &str) -> Vec<usize> {
    hits(list, query, record_hay)
}

/// [`record_hits`] over the Map to target… rows: a record by the same fields, a mesh path or file base by its base.
pub fn pick_hits(rows: &[TargetPick], query: &str) -> Vec<usize> {
    hits(rows, query, |p| match p {
        TargetPick::Record(r) => record_hay(r),
        TargetPick::Mesh(m) => m.base.clone(),
        TargetPick::Files(f) => f.base.clone(),
    })
}

fn record_hay(r: &TxstRecord) -> String {
    format!(
        "{}\n{}\n{}\n{}\n{}",
        r.edid,
        r.plugin,
        r.winner,
        r.formid,
        r.slots.get(&1).map_or("", String::as_str)
    )
}

fn hits<T>(list: &[T], query: &str, hay: impl Fn(&T) -> String) -> Vec<usize> {
    let q = query.trim().replace('\\', "/").to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    (0..list.len())
        .filter(|&i| {
            let hay = hay(&list[i]).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .collect()
}

impl TxstRecord {
    /// What a mapping stores for this record.
    pub fn to_map(&self) -> TxstMap {
        TxstMap {
            plugin: self.plugin.clone(),
            formid: self.formid.clone(),
            edid: self.edid.clone(),
            slots: self.slots.clone(),
            base: None,
        }
    }
}

/// What a set can be mapped to (Note HL): a target mod's record, mesh path or file base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetPick {
    Record(TxstRecord),
    Mesh(MeshPath),
    Files(FileBase),
}

impl AppModel {
    /// The winning record `map` names, by plugin (ASCII-folded) + FormID (`formid_eq`), not by EDID or by the winning
    /// plugin.
    pub fn record_of(&self, map: &TxstMap) -> Option<&TxstRecord> {
        self.known.records.iter().find(|r| {
            r.plugin.eq_ignore_ascii_case(&map.plugin) && formid_eq(&r.formid, &map.formid)
        })
    }

    /// Whether `v` renames its outputs (Note HJ1): a PGPatcher PBR set on Community Shaders whose prefix names them.
    pub fn renames_outputs(&self, v: &SetView) -> bool {
        v.own_prefix && self.target == Target::Cs
    }

    /// Whether the plan ignores a mapping of `v` (Note HG8i): on Community Shaders its PBR albedo places its files. A PBR
    /// set without one takes a mapping, though it renames its outputs until it has one (Note RL2).
    pub fn record_ignored(&self, v: &SetView) -> bool {
        v.pbr && self.target == Target::Cs
    }

    /// What mapping set `set` to `r` would do, for the picker: each file the set writes (its name) and the record path
    /// it would write (`None`: it keeps its own). It asks `member_write`, the rule `record_entries` plans with, so a
    /// packed output is listed and a kept DDS with no job is not. Raw packing sources and helpers write nothing and
    /// are left out. A path another set also writes is a collision row after mapping, not predicted here.
    pub fn record_preview(&self, set: &str, r: &TxstRecord) -> Vec<(String, Option<String>)> {
        let (Some(v), Some(root)) = (self.view_of(set), self.root.as_deref()) else {
            return vec![];
        };
        let off = self.record_ignored(&v);
        v.members
            .iter()
            .filter_map(|k| self.item(k))
            .filter(|i| {
                !matches!(i.status, ItemStatus::PackedInto(_)) && i.kind != ItemKind::Helper
            })
            .map(|i| {
                let path = member_write(root, &v, i, &r.slots, None)
                    .filter(|_| !off)
                    .map(|(_, p, _)| p);
                (i.name.clone(), path)
            })
            .collect()
    }

    /// "Use new paths": copy the winning record's current paths and EDID into set `set`'s mapping.
    pub fn use_record_paths(&mut self, set: &str) -> Result<(), String> {
        let Some(id) = self.view_of(set).map(|v| v.id) else {
            return Err(format!("no set {set}"));
        };
        let stored = self
            .stored_txst(&id)
            .ok_or_else(|| format!("{id} is not mapped to a texture set record"))?;
        let map = self
            .record_of(&stored)
            .ok_or_else(|| format!("{} isn't in the latest scan", stored.edid))?
            .to_map();
        self.map_record(&id, map)
    }

    /// Map set `id` to a record, mesh path or file base of the target mod; it replaces any other mapping.
    pub fn map_target(&mut self, id: &str, pick: TargetPick) -> Result<(), String> {
        let (base, slots) = match pick {
            TargetPick::Record(r) => return self.map_record(id, r.to_map()),
            TargetPick::Mesh(p) => (p.base, p.slots),
            TargetPick::Files(f) => {
                let slots = self.slots_like(id, &f);
                (f.base, slots)
            }
        };
        let base = Some(base);
        self.map_record(
            id,
            TxstMap {
                base,
                slots,
                ..TxstMap::default()
            },
        )
    }

    /// The slots of `f` as set `id` is mapped to them: where the target has more files for a slot (`_n` and `_msn`), the one
    /// with the ending of the set's own map.
    pub(crate) fn slots_like(&self, id: &str, f: &FileBase) -> BTreeMap<u8, String> {
        let mut slots = f.slots.clone();
        if f.more.is_empty() {
            return slots;
        }
        let (Some(v), Some(defaults)) = (self.view_of(id), DefaultOutputs::new(self)) else {
            return slots;
        };
        for item in v.members.iter().filter_map(|k| self.item(k)) {
            let like = record_slot(item).and_then(|n| {
                let name = defaults.key(item, &v.members)?;
                Some((n, f.like(n, &name)?.clone()))
            });
            slots.extend(like);
        }
        slots
    }

    /// In view order, the written paths each set replaces in the target mod. All empty without a target.
    pub fn target_replaces(&self, views: &[SetView]) -> Vec<Vec<String>> {
        let (Some(t), Some(root)) = (self.target(), self.root.as_deref()) else {
            return vec![vec![]; views.len()];
        };
        // A pending rename can put the document's new mapping on a view with the old id.
        let entries = self
            .sets_doc
            .as_ref()
            .map(|d| d.entries())
            .unwrap_or_default();
        let by_id = first_by_id(entries.iter().map(|e| (e.id.as_str(), e)));
        let defaults = std::cell::OnceCell::new();
        // The key of a file beside the plan's output root is its whole path (Note RL8), and a folder above the export can
        // be named `textures` too.
        let (out, prefix) = (self.output_root(), self.plan_prefix());
        let at = |rel: &str| game_key(&output_key(&out, &prefix.join(rel)));
        views
            .iter()
            .map(|v| {
                let txst = by_id
                    .get(&fold_id(&v.id))
                    .and_then(|e| e.txst.as_ref())
                    .filter(|_| !self.record_ignored(v));
                let base = txst.and_then(|t| t.base.as_deref()).and_then(|path| {
                    Some((
                        path,
                        defaults
                            .get_or_init(|| DefaultOutputs::new(self))
                            .as_ref()?,
                    ))
                });
                let mut out: Vec<String> = v
                    .members
                    .iter()
                    .filter_map(|k| self.item(k))
                    .filter_map(|item| {
                        let mapped = txst.and_then(|t| {
                            member_write(root, v, item, &t.slots, base).map(|(_, _, rel)| rel)
                        });
                        match mapped {
                            Some(rel) => Some(at(&rel.to_string_lossy())),
                            None => (item.job.is_some() && !item.job_key.is_empty())
                                .then(|| at(&item.job_key)),
                        }
                    })
                    .filter(|p| t.textures.contains(p))
                    .collect();
                out.sort();
                out.dedup();
                out
            })
            .collect()
    }

    /// Map set `set` to a texture set record. A re-plan follows; inside `batch_edit` it joins the batch.
    pub fn map_record(&mut self, set: &str, map: TxstMap) -> Result<(), String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        let Some(v) = self.view_of(set) else {
            return Err(format!("no set {set}"));
        };
        let (id, label) = (
            v.id.clone(),
            format!("Map {} to {}", v.id, map.base.as_ref().unwrap_or(&map.edid)),
        );
        // A base the set already has, in other case, is no new mapping (Note HL3).
        let stored = self.stored_txst(&id);
        if let (Some(t), Some(b)) = (&stored, &map.base) {
            let fold = |a: &BTreeMap<u8, String>, b: &BTreeMap<u8, String>| {
                a.len() == b.len()
                    && a.iter()
                        .zip(b)
                        .all(|((n, p), (m, q))| n == m && p.eq_ignore_ascii_case(q))
            };
            if t.base.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(b))
                && fold(&t.slots, &map.slots)
            {
                return Ok(());
            }
        }
        // Another record starts with every fill on: a slot turned off under one record says nothing about another's.
        // The same key (plugin ASCII-folded + FormID; "Use new paths", Change record to its own) keeps them.
        let off = stored.map_or_else(
            || self.stored_no_fill(&id),
            |t| {
                let same = match (&t.base, &map.base) {
                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                    (None, None) => {
                        t.plugin.eq_ignore_ascii_case(&map.plugin)
                            && formid_eq(&t.formid, &map.formid)
                    }
                    _ => false,
                };
                if same {
                    vec![]
                } else {
                    self.stored_no_fill(&id)
                }
            },
        );
        self.edit_docs(&label, None, true, move |_, d| {
            d.set_txst(&id, Some(&map));
            for n in off {
                d.set_no_fill(&id, n, false);
            }
        });
        Ok(())
    }

    fn stored_txst(&self, id: &str) -> Option<TxstMap> {
        entry_of(&self.sets_doc.as_ref()?.entries(), id)?
            .txst
            .clone()
    }

    fn stored_no_fill(&self, id: &str) -> Vec<u8> {
        self.sets_doc
            .as_ref()
            .and_then(|d| entry_of(&d.entries(), id).map(|e| e.no_fill.iter().copied().collect()))
            .unwrap_or_default()
    }

    /// Remove set `set`'s record mapping; its outputs go back to their default names.
    pub fn unmap_record(&mut self, set: &str) -> Result<(), String> {
        if !self.sets_editable() {
            return Err(self.sets_refusal());
        }
        let Some(v) = self.view_of(set) else {
            return Err(format!("no set {set}"));
        };
        let (id, label) = (v.id.clone(), format!("Remove record mapping from {}", v.id));
        let off = self.stored_no_fill(&id);
        // `no_fill` first: `set_txst(None)` removes a table left with only its id, and a later edit would make it again.
        self.edit_docs(&label, None, true, move |_, d| {
            for n in off {
                d.set_no_fill(&id, n, false);
            }
            d.set_txst(&id, None);
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(root: &str, key: &str, record: &str) -> Option<String> {
        record_rel(Path::new(root), key, record).map(|p| p.to_string_lossy().replace('\\', "/"))
    }

    #[test]
    fn the_record_rel_rule() {
        let r = "textures/b/y.dds";
        assert_eq!(rel("C:/p", "textures/a/x.png", r).as_deref(), Some(r));
        assert_eq!(
            rel("C:/p", "mod/textures/a/x.png", r).as_deref(),
            Some("mod/textures/b/y.dds")
        );
        assert_eq!(rel("C:/p", "a/x.png", r).as_deref(), Some(r));
        let at = "C:/d/textures/a";
        assert_eq!(
            rel(at, "x.png", "Textures\\A\\b\\y.dds").as_deref(),
            Some("b/y.dds")
        );
        assert_eq!(rel(at, "x.png", "textures/z/y.dds"), None);
        // Spelling is normalised, not refused.
        for same in [
            "textures/b/./y.dds",
            "textures//b//y.dds",
            "Textures\\B\\.\\y.dds",
        ] {
            assert_eq!(rel("C:/p", "x.png", same).as_deref(), Some(r), "{same}");
        }
        assert_eq!(
            rel("C:/d/textures", "x.png", "textures//y.dds").as_deref(),
            Some("y.dds")
        );
        for bad in [
            "/textures/y.dds",
            "meshes/y.dds",
            "textures/y.png",
            "textures/../y.dds",
            "textures/a:/y.dds",
        ] {
            assert_eq!(rel("C:/p", "x.png", bad), None, "{bad}");
        }
    }

    /// The rule agrees with `engine::discover::game_path`: a file placed at the returned rel under the root reads
    /// back as the record.
    #[test]
    fn the_rule_agrees_with_discover() {
        let record = "textures/a/b/y.dds";
        for (root, key) in [
            ("C:/p", "textures/a/x.png"),
            ("C:/p", "mod/textures/a/x.png"),
            ("C:/d/textures/a", "x.png"),
        ] {
            let rel = record_rel(Path::new(root), key, record).unwrap();
            let abs = Path::new(root).join(&rel);
            assert_eq!(engine::discover::game_path(&abs, &rel), record, "{root}");
        }
    }

    /// Review E1 (Task 15a): `slot_path_key` is PGPatcher's explicit-slot rule (`pgpsim` `slots.rs`, the `slot1`..
    /// `slot8` pass): lower case, `textures\` in front unless the string starts with it, nothing cut.
    #[test]
    fn a_slot_path_is_keyed_by_the_games_rule() {
        let file = r"textures\pbr\arch\wall_n.dds";
        for same in [
            file,
            r"pbr\arch\wall_n.dds",
            r"TEXTURES\PBR\Arch\Wall_N.dds",
        ] {
            assert_eq!(slot_path_key(same), file, "{same}");
        }
        assert_eq!(
            slot_path_key(r"other\textures\pbr\arch\wall_n.dds"),
            r"textures\other\textures\pbr\arch\wall_n.dds"
        );
        assert_eq!(slot_path_key(""), "");
    }

    /// Ruling 3b-F10 (c): `slot_path_key` does not drift from `pgpsim`. For each spelling of `slot4`, the path the
    /// simulated PGPatcher asks the game for (its `exists` callback) and puts in the material is the key.
    #[test]
    fn slot_path_key_is_the_path_pgpsim_looks_up() {
        use std::cell::RefCell;
        let mut source = pgpsim::MaterialState::builtin_default();
        source.set_slot_raw(0, r"textures\arch\wall.dds");
        let default = serde_json::Value::Null;
        for spelling in [
            r"textures\pbr\arch\wall_p.dds",
            r"pbr\arch\wall_p.dds",
            r"TEXTURES\PBR\Arch\Wall_P.dds",
            r"Textures\other\x_p.dds",
            r"other\textures\pbr\arch\wall_p.dds",
            "textures/pbr/arch/wall_p.dds",
            r"\textures\pbr\arch\wall_p.dds",
        ] {
            let seen = RefCell::new(vec![]);
            let exists = |p: &str| {
                seen.borrow_mut().push(p.to_string());
                true
            };
            let entry = serde_json::json!({"match1": r"arch\wall.dds", "slot4": spelling});
            let r = pgpsim::simulate(&pgpsim::SimInput {
                entry: &entry,
                default: &default,
                nif_path: r"meshes\arch\wall.nif",
                source: &source,
                exists: &exists,
            });
            let key = slot_path_key(spelling);
            let pgpsim::SimResult::Patched { material, .. } = r else {
                panic!("{spelling}: {r:?}");
            };
            assert_eq!(
                material.slots[3].raw.to_ascii_lowercase(),
                key,
                "{spelling}"
            );
            assert!(
                seen.borrow().contains(&key),
                "{spelling}: {:?}",
                seen.borrow()
            );
        }
    }
}
