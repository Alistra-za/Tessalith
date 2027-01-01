//! Item 9 (Task 12, DECISIONS AG96-AG97): the settings panel's "Used by N meshes" list. One read of the scan database
//! per selected texture, on a worker thread and tagged with a generation, so a stale answer is dropped.
use super::AppModel;
use crate::worker::{spawn_guarded, spawn_or_send, WorkerMsg};
use engine::config::AlphaPolicy;
use engine::shader::{mesh_alpha_policy, MeshAlpha};
use modscan::store::{Store, KIND_BSA};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The list shows this many NIF copies (grouped into rows), then "and N more meshes, not listed".
pub const USED_BY_CAP: usize = 200;

/// The header's words: "Used by 1 mesh", "Used by 3 meshes" (`n` counts NIF copies before the cap).
pub fn header_line(n: usize) -> String {
    match n {
        1 => "Used by 1 mesh".to_string(),
        n => format!("Used by {n} meshes"),
    }
}

/// The amber tag on a copy whose shapes decided the texture's alpha meaning (AG96).
pub const DECIDED_ALPHA: &str = "decided the alpha";
/// Its hover.
pub const DECIDED_ALPHA_HOVER: &str =
    "This mesh's alpha settings decided what this texture's alpha means.";

/// The line under a NIF path: where the copy comes from and how it ranks.
pub fn user_line(mod_name: &str, priority: i32, bsa: bool) -> String {
    if bsa {
        format!("{mod_name} · BSA load rank {priority}")
    } else {
        format!("{mod_name} · MO2 priority {priority}")
    }
}

/// The line after the rows when `n` copies are past the cap.
pub fn more_line(n: usize) -> String {
    match n {
        1 => "and 1 more mesh, not listed".to_string(),
        n => format!("and {n} more meshes, not listed"),
    }
}

/// A display group: the copies of one NIF in one mod name (the same mod name with other roots makes several copies).
/// Each copy keeps its own facts, its priority among them, in [`MeshUser::copies`]; the group has none of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MeshUser {
    pub nif: String,
    pub mod_name: String,
    /// Any copy's shapes carry the alpha evidence that decided the texture's alpha meaning (AG96).
    pub decided_alpha: bool,
    /// Every listed copy of this NIF in this mod name, in list order.
    pub copies: Vec<MeshCopy>,
}

/// One copy in the scan database (one `nif_copy` row) and the shapes of it that use the texture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MeshCopy {
    pub copy_id: i64,
    pub priority: i32,
    pub bsa: bool,
    pub decided_alpha: bool,
    /// The mod whose copy of this NIF wins instead (it need not use this texture); `None` for the winner, or when
    /// the scan names no winner.
    pub overridden_by: Option<String>,
    /// The root of that winning origin: two origins of one name in other roots differ only by it.
    pub overridden_root: Option<String>,
    /// The (block number, name) of each shape using the texture, once each, in block order.
    pub shapes: Vec<(u32, Option<String>)>,
}

/// The answer for one texture: winner first, at most `USED_BY_CAP` copies grouped into rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsedBy {
    /// The item key it was read for.
    pub item: String,
    /// The scan-database path asked for (`<mesh_key>.dds`).
    pub tex: String,
    /// The texture's alpha meaning came from the meshes when it was asked, so the copies that decided it are marked.
    pub alpha: bool,
    pub rows: Vec<MeshUser>,
    /// Distinct matching copies, before the cap.
    pub total_copies: usize,
    /// Copies past the cap.
    pub more: usize,
    pub error: Option<String>,
    /// The scan database it was read from: a copy id is local to its store.
    pub store: std::path::PathBuf,
}

/// A click on one shape of one copy: the scan database the copy id belongs to, the copy, the block and the shape's
/// name (when it has one). The app brings Meshes forward for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshPick {
    pub store: std::path::PathBuf,
    pub copy_id: i64,
    pub block: u32,
    pub shape: Option<String>,
}

#[derive(Debug, Default)]
pub struct UsedByState {
    /// The last answer that landed (kept on screen while a newer read runs).
    pub current: Option<Arc<UsedBy>>,
    /// A finished scan made `current` old: the next ask reads again.
    pub stale: bool,
    pub generation: u64,
    /// The item key of the read in flight.
    pub pending: Option<String>,
    /// What the read in flight reads (its answer without rows), so a read that panics labels its error with it.
    pub pending_read: Option<UsedBy>,
    /// The texture asked for last and since when: its read starts once it has stayed [`USED_BY_SETTLE`] (AG128).
    pub wanted: Option<(String, Instant)>,
    /// When a draw last asked (`used_by_for`): the wait above keeps frames coming only while something still asks.
    pub asked_at: Option<Instant>,
}

/// How long a selection must stay before its read starts, so holding Up or Down starts one read, not one per step.
pub const USED_BY_SETTLE: Duration = Duration::from_millis(150);
/// A wanted read keeps frames coming this long after the last draw asked for it.
const ASK_TTL: Duration = Duration::from_millis(500);

/// Every NIF copy of enabled origins whose shapes use `tex`, winner first (loose before BSA, then MO2 priority, the
/// order `modscan::resolve` picks winners by). `alpha`: the texture's alpha meaning came from the meshes
/// (`mesh:alpha`), so the copies whose slot-0 source shapes gave that answer are marked (AG96).
pub fn read_users(db: &Path, item: &str, tex: &str, alpha: bool) -> UsedBy {
    let mut out = UsedBy {
        item: item.into(),
        tex: tex.into(),
        alpha,
        store: db.to_path_buf(),
        ..UsedBy::default()
    };
    match query(db, tex) {
        Ok(rows) => (out.rows, out.total_copies, out.more) = users(rows, alpha),
        Err(e) => out.error = Some(format!("Scan database: {e}")),
    }
    out
}

/// One shape row of one copy: the copy, its NIF and origin, the shape, the winning copy's origin, and whether it is
/// a slot-0 source lighting shape with its alpha (the shapes `meshes::mesh_evidence` counts).
struct ShapeRow {
    copy_id: i64,
    nif: String,
    mod_name: String,
    kind: i32,
    priority: i32,
    block: u32,
    shape_name: Option<String>,
    /// The origin of the path's winning copy, when that is another copy.
    overridden_by: Option<String>,
    overridden_root: Option<String>,
    alpha: Option<MeshAlpha>,
}

fn query(db: &Path, tex: &str) -> Result<Vec<ShapeRow>, String> {
    let store = Store::open_read_only(db).map_err(|e| e.to_string())?;
    let rows = store
        .texture_use_rows(tex)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|r| {
            // The slot-0 source lighting shapes of `Store::slot0_source_shapes`: slot 0 of a lighting shape, not
            // TruePBR (SLSF2 bit 23), not derived.
            let source =
                r.slot == 0 && r.shader_kind == 1 && r.slsf2 & (1 << 23) == 0 && !r.derived;
            let flags = r.alpha_flags.unwrap_or(0);
            let threshold = r.alpha_threshold.unwrap_or(0);
            let winner = r.winner_copy_id;
            let own = winner == Some(r.copy_id);
            ShapeRow {
                copy_id: r.copy_id,
                nif: r.nif,
                mod_name: r.origin_name,
                kind: r.origin_kind,
                priority: r.origin_priority,
                block: r.block,
                shape_name: r.shape_name,
                overridden_by: if own { None } else { r.winner_origin_name },
                overridden_root: if own { None } else { r.winner_origin_root },
                alpha: source.then(|| MeshAlpha {
                    blend: flags & 1 != 0,
                    test: flags & (1 << 9) != 0,
                    threshold: threshold.clamp(0, 255) as u8,
                }),
            }
        })
        .collect();
    Ok(rows)
}

/// One entry per copy, sorted and capped, then grouped by (NIF, mod name). The decided mark follows
/// `mesh_alpha_policy` over every row, before the cap: blend comes from every blending shape, the cutout threshold
/// from the shapes testing at the largest one; "remove" singles none out. Returns the rows, the distinct copies
/// before the cap and the copies past it.
fn users(rows: Vec<ShapeRow>, alpha: bool) -> (Vec<MeshUser>, usize, usize) {
    let shapes: Vec<MeshAlpha> = rows.iter().filter_map(|r| r.alpha).collect();
    let policy = alpha.then(|| mesh_alpha_policy(&shapes)).flatten();
    let range = engine::config::ALPHA_THRESHOLD;
    let thr = |a: &MeshAlpha| Some(a.threshold.clamp(*range.start(), *range.end()));
    let decides = |a: &MeshAlpha| match policy {
        Some((AlphaPolicy::Blend, _)) => a.blend,
        Some((AlphaPolicy::Cutout, t)) => a.test && thr(a) == t,
        Some((AlphaPolicy::CutoutBlend, t)) => a.blend || (a.test && thr(a) == t),
        _ => false,
    };
    // By copy first: a block matched by several slots is kept once.
    let mut by: std::collections::BTreeMap<i64, (String, String, MeshCopy)> = Default::default();
    let mut blocks: std::collections::BTreeMap<
        i64,
        std::collections::BTreeMap<u32, Option<String>>,
    > = Default::default();
    for r in rows {
        let (_, _, c) = by.entry(r.copy_id).or_insert_with(|| {
            (
                r.nif.clone(),
                r.mod_name.clone(),
                MeshCopy {
                    copy_id: r.copy_id,
                    priority: r.priority,
                    bsa: r.kind == KIND_BSA,
                    decided_alpha: false,
                    overridden_by: r.overridden_by.clone(),
                    overridden_root: r.overridden_root.clone(),
                    shapes: vec![],
                },
            )
        });
        c.decided_alpha |= r.alpha.as_ref().is_some_and(decides);
        blocks
            .entry(r.copy_id)
            .or_default()
            .insert(r.block, r.shape_name);
    }
    let mut copies: Vec<(String, String, MeshCopy)> = by.into_values().collect();
    for (_, _, c) in &mut copies {
        c.shapes = blocks
            .remove(&c.copy_id)
            .unwrap_or_default()
            .into_iter()
            .collect();
    }
    copies.sort_by(|(an, am, a), (bn, bm, b)| {
        (a.bsa, std::cmp::Reverse(a.priority), an, am, a.copy_id).cmp(&(
            b.bsa,
            std::cmp::Reverse(b.priority),
            bn,
            bm,
            b.copy_id,
        ))
    });
    let total = copies.len();
    copies.truncate(USED_BY_CAP);
    let more = total - copies.len();
    // Group the listed copies by (NIF, mod name), in first-seen order.
    let mut rows: Vec<MeshUser> = vec![];
    for (nif, mod_name, c) in copies {
        match rows
            .iter_mut()
            .find(|u| u.nif == nif && u.mod_name == mod_name)
        {
            Some(u) => {
                u.decided_alpha |= c.decided_alpha;
                u.copies.push(c);
            }
            None => rows.push(MeshUser {
                nif,
                mod_name,
                decided_alpha: c.decided_alpha,
                copies: vec![c],
            }),
        }
    }
    (rows, total, more)
}

impl AppModel {
    /// The "Used by N meshes" list of texture `key`: `None` hides it (no scan database, or the texture has no job).
    /// Otherwise the answer held for this texture and this database (kept while a newer read runs), or `Some(None)`
    /// while none is held. The first ask for a texture, a database or a finished scan starts the read. While a
    /// scan is unsettled no read starts: the held answer is returned, and `None` when there is none.
    pub fn used_by_for(&mut self, key: &str) -> Option<Option<Arc<UsedBy>>> {
        let db = self.scan_db.clone().filter(|d| self.stat_is_file(d))?;
        let j = self.item(key)?.job.as_ref()?;
        if j.shader
            .as_ref()
            .is_some_and(|p| p.shader.builtin().is_none())
        {
            return None;
        }
        let stem = j.output.file_stem()?.to_string_lossy().into_owned();
        let tex = format!("{}.dds", engine::shader::mesh_key(&j.game_path, &stem));
        let alpha = j
            .provenance
            .get("alpha.policy")
            .is_some_and(|p| p.to_string() == "mesh:alpha");
        let st = &self.used_by;
        // An answer read from another database is not this one's: its copy ids are local to its store.
        let have = st
            .current
            .clone()
            .filter(|c| c.item == key && c.store == db);
        let same = |c: &Arc<UsedBy>| c.tex == tex && c.alpha == alpha;
        // Wave 2 #6: no read of a store a running or cancelled scan left empty; a list already read for this path and
        // alpha meaning stays.
        if self.scan_store_unsettled {
            return have.filter(same).map(Some);
        }
        // A plan can give the texture another path or alpha meaning; the old list stays until the new one lands.
        let fresh = !st.stale && have.as_ref().is_some_and(same);
        if !fresh && st.pending.as_deref() != Some(key) {
            let now = Instant::now();
            let st = &mut self.used_by;
            st.asked_at = Some(now);
            if st.wanted.as_ref().map(|w| w.0.as_str()) != Some(key) {
                // A new texture: a read still in flight is for an older one and is dropped when it lands.
                st.wanted = Some((key.to_string(), now));
                st.generation += 1;
                st.pending = None;
            }
            if st
                .wanted
                .as_ref()
                .is_some_and(|w| now.duration_since(w.1) < USED_BY_SETTLE)
            {
                return Some(have);
            }
            self.used_by.pending = Some(key.to_string());
            self.used_by.pending_read = Some(UsedBy {
                item: key.to_string(),
                tex: tex.clone(),
                alpha,
                store: db.clone(),
                ..UsedBy::default()
            });
            let (generation, item) = (self.used_by.generation, key.to_string());
            spawn_guarded(self.tx.clone(), "used-by", move |tx| {
                let u = read_users(&db, &item, &tex, alpha);
                let _ = tx.send(WorkerMsg::UsedBy {
                    generation,
                    result: u,
                });
            });
        }
        Some(have)
    }

    /// A read of generation `generation` ended; an older one (another texture was asked for since) is dropped. So is one
    /// that lands on an unsettled store: it can have read the origins a scan's start disabled.
    pub fn used_by_landed(&mut self, generation: u64, result: UsedBy) {
        if generation != self.used_by.generation {
            return;
        }
        self.used_by.pending = None;
        self.used_by.pending_read = None;
        if self.scan_store_unsettled {
            return;
        }
        self.used_by.stale = false;
        self.used_by.current = Some(Arc::new(result));
    }

    /// A read is waiting for the selection to settle or is in flight: the app keeps frames coming.
    pub fn used_by_pending(&self) -> bool {
        let st = &self.used_by;
        // Until the wanted texture is read or being read, so a settle cannot be missed; but only while a draw still
        // asks for it, so a texture nobody shows any more (another folder, a set selected) stops the frames.
        // Note AN: a locked slot's hover list being read counts too.
        st.pending.is_some()
            || !self.original.pending.is_empty()
            || st.wanted.as_ref().is_some_and(|(k, _)| {
                st.current.as_ref().is_none_or(|c| &c.item != k)
                    && st.asked_at.is_some_and(|t| t.elapsed() < ASK_TTL)
            })
    }

    /// AG128: a read that panicked shows its error in the list instead of staying "reading" for good.
    pub(super) fn used_by_panicked(&mut self, message: &str) {
        let st = &mut self.used_by;
        let Some(item) = st.pending.take() else {
            return;
        };
        st.stale = false;
        st.current = Some(Arc::new(UsedBy {
            item,
            error: Some(format!("Reading the scan database failed: {message}")),
            ..st.pending_read.take().unwrap_or_default()
        }));
    }

    /// A finished scan: the list is read again on the next ask (the old one stays on screen until then).
    pub(super) fn used_by_scan_changed(&mut self) {
        self.used_by.stale = true;
        self.used_by.generation += 1;
        self.used_by.pending = None;
        self.original_scan_changed();
    }
}

/// Note AN: the textures the scanned meshes that use `tex` as their diffuse have in slot `n` (1-based), at most
/// eight, sorted. These are what a PGPatcher lock on that slot keeps. Only lighting shapes of enabled, non-derived
/// copies count (trace-debug #42).
pub fn slot_textures(db: &Path, tex: &str, n: u8) -> Result<Vec<String>, String> {
    if !(1..=9).contains(&n) {
        return Ok(vec![]);
    }
    let store = Store::open_read_only(db).map_err(|e| e.to_string())?;
    store.slot_textures(tex, n).map_err(|e| e.to_string())
}

/// Note AN: the hover list of PGPatcher-locked slots, one worker read per (diffuse scan path, slot). A finished scan
/// clears it and drops reads in flight (their generation is old).
#[derive(Debug, Default)]
pub struct OriginalState {
    pub done: std::collections::BTreeMap<(String, u8), Arc<Vec<String>>>,
    pub pending: std::collections::BTreeSet<(String, u8)>,
    pub generation: u64,
}

impl AppModel {
    /// The scan database and the scan path of set `set`'s diffuse; `None` without either.
    fn original_source(&self, set: &str) -> Option<(std::path::PathBuf, String)> {
        let db = self.scan_db.clone().filter(|d| self.stat_is_file(d))?;
        let v = super::sets::views(self)
            .iter()
            .find(|v| engine::sets::same_id(&v.id, set))
            .cloned()?;
        let diffuse = v
            .slots
            .get(&super::sets::SlotKind::Diffuse)?
            .item()?
            .to_string();

        let j = self.item(&diffuse)?.job.as_ref()?;
        let stem = j.output.file_stem()?.to_string_lossy().into_owned();
        Some((
            db,
            format!("{}.dds", engine::shader::mesh_key(&j.game_path, &stem)),
        ))
    }

    /// Note AN: [`slot_textures`] of set `set`'s diffuse in slot `n`: `None` without a scan database or a diffuse
    /// with a job, `Some(None)` until [`AppModel::ask_original_textures`]'s read lands.
    pub fn original_textures(&self, set: &str, n: u8) -> Option<Option<Arc<Vec<String>>>> {
        let (_, tex) = self.original_source(set)?;
        Some(self.original.done.get(&(tex, n)).cloned())
    }

    /// Start the read of [`AppModel::original_textures`] on a worker, unless it is done or running.
    pub fn ask_original_textures(&mut self, set: &str, n: u8) {
        // T43: a store a running or cancelled scan left empty would cache a false "no mesh".
        if self.scan_store_unsettled {
            return;
        }
        let Some((db, tex)) = self.original_source(set) else {
            return;
        };
        let key = (tex, n);
        let st = &mut self.original;
        if st.done.contains_key(&key) || !st.pending.insert(key.clone()) {
            return;
        }
        let generation = st.generation;
        let failed = key.clone();
        let refused = move |why| WorkerMsg::OriginalTextures {
            generation,
            key: failed,
            result: Err(why),
        };
        spawn_or_send(self.tx.clone(), "original-textures", refused, move |tx| {
            let result = slot_textures(&db, &key.0, key.1);
            let _ = tx.send(WorkerMsg::OriginalTextures {
                generation,
                key,
                result,
            });
        });
    }

    pub(super) fn original_landed(
        &mut self,
        generation: u64,
        key: (String, u8),
        result: Result<Vec<String>, String>,
    ) {
        let st = &mut self.original;
        if generation != st.generation {
            return;
        }
        st.pending.remove(&key);
        if self.scan_store_unsettled {
            return;
        }
        let list = result.unwrap_or_else(|e| vec![format!("Scan database: {e}")]);
        st.done.insert(key, Arc::new(list));
    }

    /// A read that panicked: its error is the answer, so a read that keeps panicking is not started every frame (a
    /// finished scan clears it, like any answer).
    pub(super) fn original_panicked(&mut self, message: &str) {
        let st = &mut self.original;
        let error = Arc::new(vec![format!("Reading the scan database failed: {message}")]);
        for key in std::mem::take(&mut st.pending) {
            st.done.insert(key, error.clone());
        }
    }

    /// A finished scan or another folder: every list is read again.
    pub(super) fn original_scan_changed(&mut self) {
        let st = &mut self.original;
        st.done.clear();
        st.pending.clear();
        st.generation += 1;
    }
}
