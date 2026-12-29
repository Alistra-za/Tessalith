//! GUI tweaks G1/G5: the texture and mesh paths the mod scan knows, for the path pickers (the set editor's input
//! name and the PGPatcher JSON editor's match values). Read from the scan database on a worker after a scan and at
//! start; empty without a scan.
use super::sets::{set_views, SlotFill};
use super::txst_map::{defining_plugin, formid_text};
use super::AppModel;
use crate::worker::{spawn_or_send, WorkerMsg};
use modscan::plugin_store::TX_TO_NIF;
use modscan::store::Store;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// What the scan knows. Paths are canonical: lower case, `/`, starting `textures/` or `meshes/`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KnownPaths {
    /// Texture path (with `.dds`) → the lighting slots (0-based bits) any scanned mesh uses it in.
    pub textures: BTreeMap<String, u16>,
    /// Every folder that holds a winning mesh, and its parent folders, without `meshes/` (`architecture/whiterun`).
    pub mesh_dirs: Vec<String>,
    /// Diffuse path (with `.dds`) → the slots (0-based bits, 1..=7) a live mesh's texture set or a winning TXST fills
    /// beside it. A set's missing-map warning is dropped for such a map (Note HE4).
    pub supplies: BTreeMap<String, u16>,
    /// Every winning texture set record (TXST) with a path, ordered by EDID (Note HG): the picker's list.
    pub records: Vec<TxstRecord>,
    /// The scan did not read the plugins ([`Store::plugins_unread`]): no record is known either way.
    pub plugins_unread: bool,
}

/// Said where an empty record list would read as "no record".
pub const PLUGINS_UNREAD: &str = "Records are not known: the latest scan did not read the plugins";

/// A winning texture set record. Keyed by `plugin` + `formid` (Note HG): the plugin that defines it and its own FormID
/// without the master digits, never the load-order one. `edid` is only a label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxstRecord {
    /// The file that defines the record (its master when the winner overrides it).
    pub plugin: String,
    /// The plugin whose copy wins.
    pub winner: String,
    /// `0x814`: see [`super::txst_map::formid_text`].
    pub formid: String,
    pub edid: String,
    /// 1-based lighting slot (the numbering of `borrow` and `lock`, converted from the raw `TX0n` index) → the
    /// scan's path.
    pub slots: BTreeMap<u8, String>,
}

/// Read the known paths from scan database `db`.
pub fn read(db: &Path) -> Result<KnownPaths, String> {
    let store = Store::open_read_only(db).map_err(|e| e.to_string())?;
    let mut textures: BTreeMap<String, u16> = BTreeMap::new();
    // Lighting slots of enabled, non-derived copies only (trace-debug #42): not an effect shape's greyscale; then
    // Note HC6: the slots of each winning TXST whose master is loaded, as `txsts_matching` reads them. The scan
    // stores the raw `TX0n` index (Note HG1).
    for (rows, raw_tx) in [
        (store.live_lighting_slots(), false),
        (store.winning_txst_slots(), true),
    ] {
        for (p, slot) in rows.map_err(|e| e.to_string())? {
            let slot = if raw_tx {
                match tx_to_slot(slot) {
                    Some(s) => i64::from(s) - 1,
                    None => continue,
                }
            } else {
                slot
            };
            if p.starts_with("textures/") {
                *textures.entry(p).or_default() |= 1 << slot;
            }
        }
    }
    // Only the missing-map warnings depend on these; a failing query must not blank the pickers (final review K1).
    let supplies = (|| -> Result<BTreeMap<String, u16>, String> {
        let mut supplies: BTreeMap<String, u16> = BTreeMap::new();
        // A mesh's texture set: bit N when its slot N is filled; then a winning TXST (HC6's conditions on its
        // diffuse row): the other slots of the same record, as the raw TX index (Note HG1), mapped below.
        for (rows, raw_tx) in [
            (store.live_lighting_supplies(), false),
            (store.winning_txst_supplies(), true),
        ] {
            for (p, bits) in rows.map_err(|e| e.to_string())? {
                let bits = if raw_tx {
                    tx_to_slot(bits).map_or(0, |s| 1 << (s - 1))
                } else {
                    bits
                };
                if p.starts_with("textures/") && bits != 0 {
                    *supplies.entry(p).or_default() |= bits as u16;
                }
            }
        }
        Ok(supplies)
    })()
    .unwrap_or_default();
    let mut dirs: BTreeSet<String> = BTreeSet::new();
    for p in store.winning_nif_paths().map_err(|e| e.to_string())? {
        let p = p.strip_prefix("meshes/").unwrap_or(&p);
        let mut cur = p;
        while let Some(i) = cur.rfind('/') {
            cur = &cur[..i];
            if !dirs.insert(cur.to_string()) {
                break;
            }
        }
    }
    // Like `supplies`: the picker's list must not blank the other pickers when its query fails (final review K1).
    let records = read_records(&store).unwrap_or_default();
    Ok(KnownPaths {
        plugins_unread: store.plugins_unread().map_err(|e| e.to_string())?,
        textures,
        mesh_dirs: dirs.into_iter().collect(),
        supplies,
        records,
    })
}

/// The winning TXSTs (HC6's conditions: `rec_winner`, `owner_ok = 1`) that name a path, by EDID. One query; the
/// `txst_slot.slot` column is the raw `TX0n` index (Note HG1), converted by [`tx_to_slot`] here.
fn read_records(store: &Store) -> Result<Vec<TxstRecord>, String> {
    let rows = store.winning_txst_records().map_err(|e| e.to_string())?;
    let mut out: Vec<TxstRecord> = vec![];
    let mut last: Option<(i64, i64)> = None;
    for row in rows {
        let Some(slot) = tx_to_slot(row.slot) else {
            continue;
        };
        if last != Some((row.plugin_id, row.local)) {
            last = Some((row.plugin_id, row.local));
            let local = row.local as u32;
            let masters: Vec<String> = serde_json::from_str(&row.masters_json).unwrap_or_default();
            out.push(TxstRecord {
                plugin: defining_plugin(local, &row.winner_plugin, &masters),
                winner: row.winner_plugin,
                formid: formid_text(local),
                edid: row.edid.unwrap_or_default(),
                slots: BTreeMap::new(),
            });
        }
        if let Some(rec) = out.last_mut() {
            rec.slots.insert(slot, row.path);
        }
    }
    Ok(out)
}

/// The 1-based lighting slot of raw TXST index `tx` (`TX0n`), `None` outside 0..=7. modscan's index is 0-based.
pub(crate) fn tx_to_slot(tx: i64) -> Option<u8> {
    usize::try_from(tx)
        .ok()
        .and_then(|i| TX_TO_NIF.get(i))
        .map(|n| *n as u8 + 1)
}

/// `p` without a `.dds` ending.
pub fn strip_dds(p: &str) -> &str {
    match p.len().checked_sub(4) {
        Some(c) if p.is_char_boundary(c) && p[c..].eq_ignore_ascii_case(".dds") => &p[..c],
        _ => p,
    }
}

/// The first `limit` of `list` that contain every word of `query` (case-insensitive, `\` read as `/`).
pub fn filter<'a>(list: &'a [String], query: &str, limit: usize) -> Vec<&'a str> {
    let mut out = vec![];
    matching(list, query, limit, |i| out.push(list[i].as_str()));
    out
}

/// The positions in `list` that [`filter`] returns (a popup keeps these, not the strings).
pub fn filter_indices(list: &[String], query: &str, limit: usize) -> Vec<usize> {
    let mut out = vec![];
    matching(list, query, limit, |i| out.push(i));
    out
}

/// Calls `hit` with the position of each of the first `limit` names that hold every word of `query`.
fn matching(list: &[String], query: &str, limit: usize, mut hit: impl FnMut(usize)) {
    let q = query.trim().replace('\\', "/").to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let found = list.iter().enumerate().filter(|(_, p)| {
        let l = p.to_lowercase();
        words.iter().all(|w| l.contains(w))
    });
    for (i, _) in found.take(limit) {
        hit(i);
    }
}

impl AppModel {
    /// Read the known paths again from the scan database, on a worker (at start and after a scan).
    pub fn refresh_known_paths(&mut self) {
        self.known_gen += 1;
        self.known_pending = false;
        let Some(db) = self
            .scan_db
            .clone()
            .filter(|d| !matches!(d.try_exists(), Ok(false)))
        else {
            return;
        };
        self.known_pending = true;
        let generation = self.known_gen;
        let refused = move |e| WorkerMsg::KnownPaths {
            generation,
            result: Err(e),
        };
        spawn_or_send(self.tx.clone(), "known-paths", refused, move |tx| {
            let result = std::panic::catch_unwind(|| read(&db))
                .unwrap_or_else(|p| Err(format!("panic: {}", crate::worker::panic_text(&*p))));
            let _ = tx.send(WorkerMsg::KnownPaths { generation, result });
        });
    }

    /// A read that started before the latest scan start or read is dropped: it may hold the old scan's rows (NW10).
    pub(super) fn known_paths_landed(
        &mut self,
        generation: u64,
        result: Result<KnownPaths, String>,
    ) {
        if generation != self.known_gen {
            return;
        }
        self.known_pending = false;
        self.cs_pbr.paths_failed = result.is_err();
        match result {
            Ok(k) => {
                self.scan_db_error = None;
                self.set_known(k);
            }
            Err(e) => self.scan_db_warning(format!(
                "Scan database: reading its texture paths failed: {e}"
            )),
        }
    }

    /// A scan-database read failed: a warning in Messages (the GUI has no console), once per distinct error.
    pub(super) fn scan_db_warning(&mut self, text: String) {
        if self.scan_db_error.as_ref() != Some(&text) {
            self.messages
                .log(super::messages::Severity::Warning, text.clone());
            self.scan_db_error = Some(text);
        }
    }

    /// Texture paths for a picker, without `.dds`: the scan's paths used in lighting slot `slot` (0-based; `None`
    /// for any slot), then this project's own outputs' game paths without their source extension. Sorted, no
    /// duplicates.
    pub fn known_textures(&self, slot: Option<u8>) -> Vec<String> {
        let mut out: BTreeSet<String> = self
            .known
            .textures
            .iter()
            .filter(|(_, bits)| slot.is_none_or(|s| *bits & (1 << s) != 0))
            .map(|(p, _)| strip_dds(p).to_string())
            .collect();
        for v in set_views(self) {
            for (kind, fill) in &v.slots {
                if slot.is_some_and(|s| Some(s + 1) != kind.game_slot()) {
                    continue;
                }
                if let SlotFill::Own { item } = fill {
                    if let Some(j) = self.item(item).and_then(|i| i.job.as_ref()) {
                        if j.game_path.starts_with("textures/") {
                            // Wave 2 #5: an output row has no source extension (`leaf.png` → `leaf`).
                            out.insert(super::input_name::no_ext(&j.game_path).to_string());
                        }
                    }
                }
            }
        }
        out.into_iter().collect()
    }

    /// Mesh folders for a `nif_filter` picker (`architecture/whiterun`).
    pub fn known_mesh_dirs(&self) -> &[String] {
        &self.known.mesh_dirs
    }
}

#[cfg(test)]
mod tests {
    use super::tx_to_slot;
    use modscan::plugin_store::TX_TO_NIF;

    #[test]
    fn tx_to_slot_is_modscans_table_plus_one() {
        for tx in -1..=9_i64 {
            let want = usize::try_from(tx)
                .ok()
                .and_then(|i| TX_TO_NIF.get(i))
                .map(|n| *n as u8 + 1);
            assert_eq!(tx_to_slot(tx), want, "tx {tx}");
        }
        let slots: Vec<_> = (0..8).map(|tx| tx_to_slot(tx).unwrap()).collect();
        assert_eq!(slots, [1, 2, 6, 3, 4, 5, 7, 8]);
    }
}
