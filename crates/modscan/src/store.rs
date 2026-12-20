//! SQLite scan store (plan 02 §6 with the PGPatcher columns of 05 §5.2). One row per NIF copy and per shape.
use crate::ScanError;
use nif::path::{PathFlags, TexPath};
use nif::scan::{NifScan, Shader, ShapeRow};
use nif::NifError;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `PRAGMA user_version` of the current schema. A store of Tessalith's at another version is dropped and rebuilt (the
/// store is a cache); a database it cannot prove its own is never rebuilt or initialised (Note LY18).
/// 8: shape.index3d (PGPatcher 3D index, GUI suggestions item 6). 9: 2.0 debloat (Note GJ7), the dead tables and
/// columns dropped. 10: ARMA skin textures as `alt_tex` rows (Note GO4), so every plugin is read again.
pub const SCHEMA_VERSION: i64 = 10;

/// `PRAGMA application_id` of a scan database this code wrote ("SDCS"; Note LY18). Not part of the schema version.
pub const SCAN_APP_ID: i32 = 0x5344_4353;

const SCHEMA: &str = r#"
CREATE TABLE path   (id INTEGER PRIMARY KEY, p TEXT NOT NULL UNIQUE);
CREATE TABLE origin (id INTEGER PRIMARY KEY, kind INTEGER NOT NULL, name TEXT NOT NULL, root TEXT NOT NULL,
                     parent_origin INTEGER, priority INTEGER NOT NULL, enabled INTEGER NOT NULL,
                     derived_by INTEGER, derived_state INTEGER, UNIQUE(kind, root));
CREATE TABLE nif_copy (id INTEGER PRIMARY KEY, path_id INTEGER NOT NULL, origin_id INTEGER NOT NULL,
                     size INTEGER, mtime INTEGER, parse_status INTEGER NOT NULL,
                     bsver INTEGER, le_mesh INTEGER NOT NULL DEFAULT 0, is_derived INTEGER NOT NULL DEFAULT 0,
                     source_copy_id INTEGER, problem TEXT,
                     UNIQUE(path_id, origin_id));
CREATE TABLE shape (copy_id INTEGER NOT NULL, block INTEGER NOT NULL, name TEXT, kind TEXT NOT NULL,
                     shader_kind INTEGER NOT NULL, shader_type INTEGER, slsf1 INTEGER, slsf2 INTEGER,
                     texset_id INTEGER, alpha_flags INTEGER, alpha_threshold INTEGER, params TEXT,
                     skinned INTEGER NOT NULL DEFAULT 0, vertex_desc INTEGER, num_vertices INTEGER,
                     num_triangles INTEGER, index3d INTEGER,
                     PRIMARY KEY(copy_id, block)) WITHOUT ROWID;
-- Raw NIF slot strings and PathFlags bits (1 empty, 2 rebased, 4 prefixed, 8 non_dds) for every slot whose raw
-- string is not just the canonical path in another case / with backslashes, or whose flags are not default.
-- Lighting slots are texture-set slots; effect slots are 0 = source, 1 = greyscale.
CREATE TABLE tex_raw (copy_id INTEGER NOT NULL, block INTEGER NOT NULL, slot INTEGER NOT NULL, raw TEXT NOT NULL,
                     flags INTEGER NOT NULL, PRIMARY KEY(copy_id, block, slot)) WITHOUT ROWID;
CREATE TABLE texset (id INTEGER PRIMARY KEY, n INTEGER NOT NULL,
                     t0 INTEGER, t1 INTEGER, t2 INTEGER, t3 INTEGER, t4 INTEGER, t5 INTEGER, t6 INTEGER,
                     t7 INTEGER, t8 INTEGER);
CREATE TABLE tex_use (tex_path_id INTEGER, texset_id INTEGER, slot INTEGER,
                     PRIMARY KEY(tex_path_id, texset_id, slot)) WITHOUT ROWID;
CREATE TABLE nif_winner     (path_id INTEGER PRIMARY KEY, copy_id INTEGER NOT NULL, n_copies INTEGER NOT NULL);
CREATE TABLE nif_winner_src (path_id INTEGER PRIMARY KEY, copy_id INTEGER NOT NULL);
CREATE TABLE tex_winner (path_id INTEGER PRIMARY KEY, origin_id INTEGER NOT NULL, n_copies INTEGER NOT NULL);
CREATE INDEX nif_copy_origin ON nif_copy(origin_id);
-- The texset uniqueness key. SQLite treats NULLs as distinct in UNIQUE, so empty (NULL) slots are folded to 0
-- (path ids start at 1) and INSERT OR IGNORE dedups sets with empty slots too.
CREATE UNIQUE INDEX texset_key ON texset(n, ifnull(t0,0), ifnull(t1,0), ifnull(t2,0), ifnull(t3,0),
                     ifnull(t4,0), ifnull(t5,0), ifnull(t6,0), ifnull(t7,0), ifnull(t8,0));
CREATE INDEX shape_texset ON shape(texset_id);
-- Plugins (esp scanner spec §2.3). `local` = the FormID as the plugin stores it (master index clamped to the
-- plugin): the cache. `formid`/`txst_formid` = load-order FormIDs, set by `resolve_plugins` (NULL until then; the raw
-- local id when the master is not loaded, `rec.owner_ok` = 0). `plugin.lo_index` = load-order position, NULL when
-- not resolved for the current order (written only by `resolve_plugins`).
CREATE TABLE plugin (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, path TEXT NOT NULL,
                     size INTEGER, mtime INTEGER NOT NULL, lo_index INTEGER, light INTEGER NOT NULL,
                     flags INTEGER NOT NULL, masters_json TEXT NOT NULL, error_text TEXT);
-- rec.mato_flags: the MATO DATA flags of that copy (bit 0 single pass, offset 44), NULL when DATA is under 48 bytes.
CREATE TABLE rec (formid INTEGER, local INTEGER NOT NULL, plugin_id INTEGER NOT NULL, sig TEXT NOT NULL, edid TEXT,
                     owner_ok INTEGER NOT NULL DEFAULT 0, txst_flags INTEGER, decal INTEGER, mato_flags INTEGER);
CREATE TABLE rec_winner (formid INTEGER PRIMARY KEY, plugin_id INTEGER NOT NULL, n_overrides INTEGER NOT NULL);
-- txst_slot.slot: the raw TXST index (TX00 = 0 .. TX07 = 7), not a lighting slot. TX02 is the env mask, TX03 the glow; convert with plugin_store::TX_TO_NIF.
CREATE TABLE txst_slot (formid INTEGER, local INTEGER NOT NULL, plugin_id INTEGER NOT NULL, slot INTEGER NOT NULL,
                     path_id INTEGER NOT NULL);
CREATE TABLE model_ref (formid INTEGER, local INTEGER NOT NULL, plugin_id INTEGER NOT NULL, slot INTEGER NOT NULL,
                     path_id INTEGER NOT NULL);
CREATE TABLE alt_tex (formid INTEGER, local INTEGER NOT NULL, plugin_id INTEGER NOT NULL, model_slot INTEGER NOT NULL,
                     shape_name TEXT NOT NULL, txst_formid INTEGER, txst_local INTEGER NOT NULL, idx INTEGER NOT NULL);
CREATE INDEX rec_formid ON rec(formid);
CREATE INDEX rec_plugin ON rec(plugin_id, local);
CREATE INDEX txst_slot_path ON txst_slot(path_id);
CREATE INDEX txst_slot_plugin ON txst_slot(plugin_id, local);
CREATE INDEX model_ref_path ON model_ref(path_id);
CREATE INDEX model_ref_plugin ON model_ref(plugin_id, local);
CREATE INDEX alt_tex_txst ON alt_tex(txst_formid);
CREATE INDEX alt_tex_plugin ON alt_tex(plugin_id, local);
"#;

const SHAPE_COLS: &str = "block, name, kind, shader_kind, shader_type, slsf1, slsf2, texset_id, alpha_flags, \
                          alpha_threshold, params, skinned, vertex_desc, num_vertices, num_triangles, index3d";

const TEMP: &str = r#"
CREATE TEMP TABLE IF NOT EXISTS pending_derived (pid INTEGER PRIMARY KEY, path_id INTEGER NOT NULL,
                     origin_id INTEGER NOT NULL, size INTEGER, mtime INTEGER,
                     parse_status INTEGER NOT NULL, bsver INTEGER, le_mesh INTEGER NOT NULL, problem TEXT,
                     UNIQUE(path_id, origin_id));
CREATE TEMP TABLE IF NOT EXISTS pending_shape (pid INTEGER NOT NULL, block INTEGER NOT NULL, name TEXT, kind TEXT NOT NULL,
                     shader_kind INTEGER NOT NULL, shader_type INTEGER, slsf1 INTEGER, slsf2 INTEGER,
                     texset_id INTEGER, alpha_flags INTEGER, alpha_threshold INTEGER, params TEXT,
                     skinned INTEGER NOT NULL DEFAULT 0, vertex_desc INTEGER, num_vertices INTEGER,
                     num_triangles INTEGER, index3d INTEGER, PRIMARY KEY(pid, block));
CREATE TEMP TABLE IF NOT EXISTS pending_tex_raw (pid INTEGER NOT NULL, block INTEGER NOT NULL, slot INTEGER NOT NULL,
                     raw TEXT NOT NULL, flags INTEGER NOT NULL, PRIMARY KEY(pid, block, slot));
DELETE FROM pending_tex_raw;
DELETE FROM pending_shape;
DELETE FROM pending_derived;
"#;

/// The FROM and WHERE of the shapes of game-winning NIFs that use a texture (a lighting slot, or an effect source);
/// both `sdc uv` queries share it so the list never names a texture the lookup cannot find. A derived winner is
/// read on its source copy.
const WINNING_SHAPES: &str = "FROM path tp
     JOIN tex_use tu ON tu.tex_path_id = tp.id
     JOIN shape s ON s.texset_id = tu.texset_id AND (s.shader_kind = 1 OR tu.slot = 0)
     JOIN nif_copy c ON c.id = s.copy_id
     JOIN origin co ON co.id = c.origin_id AND co.enabled = 1
     JOIN nif_winner w ON w.path_id = c.path_id
     JOIN nif_copy wc ON wc.id = w.copy_id
     JOIN origin wo ON wo.id = wc.origin_id AND wo.enabled = 1
     LEFT JOIN nif_winner_src ws ON ws.path_id = c.path_id
     JOIN path np ON np.id = c.path_id
     WHERE c.id = CASE WHEN wc.is_derived = 1 THEN coalesce(ws.copy_id, wc.source_copy_id, wc.id)
                       ELSE wc.id END";

/// `origin.kind`. 3 was MO2 separators until schema 9 (Note GJ7); BSAs keep 4.
pub const KIND_DATA: i32 = 0;
pub const KIND_MOD: i32 = 1;
pub const KIND_OVERWRITE: i32 = 2;
pub const KIND_BSA: i32 = 4;

/// `nif_copy.parse_status`.
pub const PARSE_OK: i32 = 0;
pub const PARSE_PARTIAL: i32 = 1;
pub const PARSE_NOT_SKYRIM: i32 = 2;
pub const PARSE_FAILED: i32 = 3;

/// `origin.derived_state` (05 §5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DerivedState {
    Ok = 0,
    Incomplete = 1,
    RunningAtScan = 2,
    InOverwrite = 3,
}

/// Where the game gets a texture slot path from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TexResolution {
    Found { origin: String, n_copies: u32 },
    Missing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModRow {
    pub id: i64,
    pub name: String,
    pub kind: i32,
    pub priority: i32,
    pub derived: bool,
    /// NIF copies this origin holds in the latest run.
    pub nifs: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NifRow {
    pub copy_id: i64,
    pub path: String,
    pub wins: bool,
    /// The non-derived copy that beats this one (05 §5.3); for a losing derived copy, the game winner's origin.
    pub overridden_by: Option<String>,
    pub n_copies: u32,
    pub derived: bool,
    pub le_mesh: bool,
    pub problem: Option<String>,
    /// The game winner is a derived copy whose source copy is this copy.
    pub patched_in_game: bool,
}

impl NifRow {
    pub fn status_label(&self) -> &'static str {
        if self.wins {
            "Wins"
        } else if self.patched_in_game {
            "Patched by PGPatcher (in game)"
        } else {
            "Overridden"
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapeView {
    pub block: u32,
    /// Shared with the NIF reader's string table, so many shapes naming one string hold one copy (Note GA1).
    pub name: Option<std::sync::Arc<str>>,
    /// Shape block type, e.g. `BSTriShape`.
    pub kind: String,
    /// 0 none, 1 BSLightingShaderProperty, 2 BSEffectShaderProperty, 3 other shader block.
    pub shader_kind: i32,
    pub shader_type: Option<u32>,
    pub slsf1: Option<u32>,
    pub slsf2: Option<u32>,
    /// Lighting: texture-set slots (count read from the file, at most 9 stored). Effect: [source, greyscale].
    /// `None` = empty slot.
    pub textures: Vec<Option<String>>,
    /// Parallel to `textures`: the raw NIF string and its flags, for slots whose raw string is more than the
    /// canonical path in another case / with backslashes, or whose flags are not default. `None` otherwise.
    pub raw: Vec<Option<RawSlot>>,
    pub alpha_flags: Option<u16>,
    pub alpha_threshold: Option<u8>,
    /// `serde_json` of `LightingParams`/`EffectParams`; `{"shader":"<block type>"}` for other shaders.
    pub params: Option<String>,
    /// The shape has a skin instance.
    pub skinned: bool,
    /// BSTriShape family only (`None` for NiTriShape/NiTriStrips/particles).
    pub vertex_desc: Option<u64>,
    pub num_vertices: Option<u32>,
    pub num_triangles: Option<u32>,
    /// PGPatcher's 3D index of the shape (`nif::graph::index3d`): the number plugins use for its alternate textures.
    /// `None` when no node reaches it.
    pub index3d: Option<u32>,
}

/// A texture slot's raw NIF string (Windows-1252 decoded) and the flags of its canonicalisation.
#[derive(Debug, Clone, PartialEq)]
pub struct RawSlot {
    pub raw: String,
    pub flags: PathFlags,
}

/// What [`Store::nifs_using_texture`] looks for in one texture-set slot (spec §2.4, 01 §1.3). `slot` is 0-based
/// (PGPatcher `slotN` − 1). Values come in PGPatcher form (backslashes, any case); the query lowercases them and turns
/// `\` into `/`, the form `path.p` stores (`canon_texture`: lower case, `/`, `textures/…`, extension kept).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TexKey {
    /// The slot path, without its extension, with a leading `textures/pbr/` read as `textures/` (and on slot 1 a
    /// trailing `_msn`/`_n` dropped), ends with `/` + `stem`, so on whole path components. `stem`: no extension, no
    /// leading `textures\`. `match_diffuse` (slot 0) and `match_normal` (slot 1).
    Suffix { slot: u32, stem: String },
    /// That same shape-side form contains `frag` (`path_contains`, slot 0).
    Contains { slot: u32, frag: String },
    /// The slot path equals `path` (with its extension; `textures\` is added when missing). `matchN`.
    Exact { slot: u32, path: String },
}

/// One Lighting shape of a game-winning NIF whose slot matches a [`TexKey`]. The SQL is a candidate filter: the
/// panel re-checks every shape with `pgpsim::shape_matches` on its raw slot strings.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchRow {
    /// The copy the game loads.
    pub copy_id: i64,
    /// Canonical mesh path (`meshes/…`, lower case, `/`).
    pub nif_path: String,
    /// The mod of the copy to load.
    pub origin: String,
    /// Block, name, skinning and LE flag in the copy to load.
    pub shape_block: u32,
    /// Shared across the rows of one query (Note GA1).
    pub shape_name: Option<Arc<str>>,
    pub le_mesh: bool,
    pub skinned: bool,
    /// The game winner is a PGPatcher output copy.
    pub derived: bool,
    /// The copy to read: the winner, or for a derived winner its source (`nif_winner_src`, else `source_copy_id`).
    /// The simulation applies the patch itself, so a derived copy would be patched twice (02 §5.2).
    pub load_copy_id: i64,
}

/// Slots stored in `texset` (t0..t8). A set with more is truncated and the copy gets a problem.
pub const MAX_SLOTS: usize = 9;

/// Whether `p` needs a `tex_raw` row: anything beyond "same path, other case / backslashes", or any flag except
/// a plain empty slot.
fn keep_raw(p: &TexPath) -> bool {
    let f = &p.flags;
    if f.rebased || f.prefixed || f.non_dds {
        return true;
    }
    p.raw.replace('\\', "/").to_ascii_lowercase() != p.norm
}

/// Slot, SQL condition on `tp.p`, its bound argument, and the exact post-filter.
pub(crate) type TexQuery = (u32, String, String, Box<dyn Fn(&str) -> bool>);

/// PGPatcher's shape-side form of a stored slot path (01 §1.3): extension stripped, a leading `textures/pbr/` read
/// as `textures/`, and on the normal slot a trailing `_msn`/`_n` stripped.
fn pgp_form(norm: &str, normal: bool) -> String {
    let base = match norm.rfind('.') {
        Some(i) if !norm[i..].contains('/') => &norm[..i],
        _ => norm,
    };
    let mut s = match base.strip_prefix("textures/pbr/") {
        Some(rest) => format!("textures/{rest}"),
        None => base.to_string(),
    };
    if normal {
        for suf in ["_msn", "_n"] {
            if let Some(x) = s.strip_suffix(suf) {
                s = x.to_string();
                break;
            }
        }
    }
    s
}

/// `s` for a `LIKE … ESCAPE '\'` pattern: `%` and `_` are literal (stems such as `rock01_d` contain `_`).
fn like_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '%' | '_') {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// Outcome of reading and scanning one copy.
#[derive(Debug, Clone)]
pub enum CopyResult {
    Scanned(NifScan),
    NotSkyrim {
        bsver: u32,
        msg: String,
    },
    /// The bytes were read but are not a valid NIF. Cached: reused while (size, mtime) are unchanged.
    Failed(String),
    /// The bytes could not be read (I/O, locked file, corrupt BSA entry). Stored with NULL size/mtime so the
    /// next scan never reuses the row and reads the file again.
    ReadFailed(String),
}

impl From<Result<NifScan, NifError>> for CopyResult {
    fn from(r: Result<NifScan, NifError>) -> Self {
        match r {
            Ok(mut s) => {
                for r in &s.shapes {
                    if let Shader::Lighting(_, slots) = &r.shader {
                        if slots.len() > MAX_SLOTS {
                            s.problems.push(format!(
                                "block {}: texture set has {} slots; only the first {MAX_SLOTS} are stored",
                                r.block,
                                slots.len()
                            ));
                        }
                    }
                }
                CopyResult::Scanned(s)
            }
            Err(e @ NifError::NotSkyrim { bsver, .. }) => CopyResult::NotSkyrim {
                bsver,
                msg: e.to_string(),
            },
            Err(e) => CopyResult::Failed(e.to_string()),
        }
    }
}

impl CopyResult {
    /// (parse_status, bsver, le_mesh, problem)
    fn record(&self) -> (i32, Option<u32>, bool, Option<String>) {
        match self {
            CopyResult::Scanned(s) if s.problems.is_empty() => {
                (PARSE_OK, Some(s.bsver), s.le_mesh, None)
            }
            CopyResult::Scanned(s) => (
                PARSE_PARTIAL,
                Some(s.bsver),
                s.le_mesh,
                Some(s.problems.join("; ")),
            ),
            CopyResult::NotSkyrim { bsver, msg } => {
                (PARSE_NOT_SKYRIM, Some(*bsver), false, Some(msg.clone()))
            }
            CopyResult::Failed(m) | CopyResult::ReadFailed(m) => {
                (PARSE_FAILED, None, false, Some(m.clone()))
            }
        }
    }
}

/// One parsed copy to write in a chunk transaction.
#[derive(Debug)]
pub struct ChunkItem {
    pub path_id: i64,
    pub origin_id: i64,
    pub size: u64,
    pub mtime: i64,
    /// Derived copies are staged in `pending_derived` until the post-walk PGPatcher check passes.
    pub derived: bool,
    pub result: CopyResult,
}

impl ChunkItem {
    fn read_failed(&self) -> bool {
        matches!(self.result, CopyResult::ReadFailed(_))
    }
    fn stored_size(&self) -> Option<i64> {
        (!self.read_failed()).then_some(self.size as i64)
    }
    fn stored_mtime(&self) -> Option<i64> {
        (!self.read_failed()).then_some(self.mtime)
    }
}

/// What the store already knows about a copy (for reuse by `(size, mtime)`).
#[derive(Debug, Clone)]
pub struct CopyMeta {
    pub id: i64,
    /// `None` after a read failure, so the copy is never reused and is re-read next scan.
    pub size: Option<u64>,
    pub mtime: Option<i64>,
    pub parse_status: i32,
    pub le_mesh: bool,
    pub problem: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OriginSpec {
    pub kind: i32,
    pub name: String,
    pub root: String,
    pub parent: Option<i64>,
    pub priority: i32,
    pub derived_by: Option<i32>,
    pub derived_state: Option<DerivedState>,
}

/// Per-copy result of the derived-layer pass (step 6).
#[derive(Debug, Clone)]
pub struct DeriveRow {
    pub copy_id: i64,
    pub is_derived: bool,
    pub source_copy_id: Option<i64>,
}

/// One copy of a NIF path ([`Store::copies_of_path`]). `derived`: the copy is PGPatcher output (`nif_copy.is_derived`:
/// a whole PGPatcher mod, or a path its diff lists in overwrite).
#[derive(Debug, Clone, PartialEq)]
pub struct PathCopy {
    pub copy_id: i64,
    pub origin: String,
    pub kind: i32,
    pub root: String,
    pub priority: i32,
    pub derived: bool,
}

pub struct Store {
    pub(crate) conn: Connection,
    /// This scan started on an empty store (ruling R3): it runs with `synchronous = OFF`.
    cold: bool,
    /// The running scan's interning map (ruling R6). Ids stay valid only because every write failure ends the scan;
    /// a caller that retries a failed chunk must clear the map.
    pub(crate) intern: Option<Interner>,
}

pub(crate) fn path_id(c: &Connection, p: &str) -> rusqlite::Result<i64> {
    // `last_insert_rowid` is the new id only when the insert changed a row; otherwise the path already existed.
    if c.prepare_cached("INSERT OR IGNORE INTO path(p) VALUES (?1)")?
        .execute([p])?
        == 1
    {
        return Ok(c.last_insert_rowid());
    }
    c.prepare_cached("SELECT id FROM path WHERE p = ?1")?
        .query_row([p], |r| r.get(0))
}

/// Path and texset ids of the running scan (spec §2 step 5, ruling R6): loaded by `begin_scan`, dropped by `end_scan`.
/// A miss goes to SQL, so ids added by another connection stay correct.
#[derive(Default)]
pub(crate) struct Interner {
    paths: HashMap<String, i64>,
    /// `[n, t0..t8]` with empty slots as 0, as the `texset_key` index folds them.
    texsets: HashMap<[i64; MAX_SLOTS + 1], i64>,
}

pub(crate) fn intern_path(
    c: &Connection,
    i: &mut Option<Interner>,
    p: &str,
) -> rusqlite::Result<i64> {
    if let Some(id) = i.as_ref().and_then(|i| i.paths.get(p)) {
        return Ok(*id);
    }
    let id = path_id(c, p)?;
    if let Some(i) = i {
        i.paths.insert(p.to_string(), id);
    }
    Ok(id)
}

fn texset_id(
    c: &Connection,
    i: &mut Option<Interner>,
    slots: &[Option<i64>],
) -> rusqlite::Result<i64> {
    let n = slots.len().min(MAX_SLOTS);
    let mut t = [None::<i64>; MAX_SLOTS];
    t[..n].copy_from_slice(&slots[..n]);
    let mut key = [0i64; MAX_SLOTS + 1];
    key[0] = n as i64;
    for (j, x) in t.iter().enumerate() {
        key[j + 1] = x.unwrap_or(0);
    }
    if let Some(id) = i.as_ref().and_then(|i| i.texsets.get(&key)) {
        return Ok(*id);
    }
    let inserted = c
        .prepare_cached(
            "INSERT OR IGNORE INTO texset(n,t0,t1,t2,t3,t4,t5,t6,t7,t8) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        )?
        .execute(params![n as i64, t[0], t[1], t[2], t[3], t[4], t[5], t[6], t[7], t[8]])?;
    let id: i64 = if inserted == 1 {
        let id = c.last_insert_rowid();
        // A new set gets its tex_use rows; an existing one got them with its insert (tex_use is never deleted).
        let mut tu = c.prepare_cached(
            "INSERT OR IGNORE INTO tex_use(tex_path_id, texset_id, slot) VALUES (?1,?2,?3)",
        )?;
        for (slot, p) in t[..n].iter().enumerate() {
            if let Some(p) = p {
                tu.execute(params![p, id, slot as i64])?;
            }
        }
        id
    } else {
        let k = &key[1..];
        c.prepare_cached(
            "SELECT id FROM texset WHERE n = ?1 AND ifnull(t0,0) = ?2 AND ifnull(t1,0) = ?3 AND ifnull(t2,0) = ?4 \
             AND ifnull(t3,0) = ?5 AND ifnull(t4,0) = ?6 AND ifnull(t5,0) = ?7 AND ifnull(t6,0) = ?8 \
             AND ifnull(t7,0) = ?9 AND ifnull(t8,0) = ?10",
        )?
        .query_row(
            params![n as i64, k[0], k[1], k[2], k[3], k[4], k[5], k[6], k[7], k[8]],
            |r| r.get(0),
        )?
    };
    if let Some(i) = i {
        i.texsets.insert(key, id);
    }
    Ok(id)
}

fn tex_slots(
    c: &Connection,
    i: &mut Option<Interner>,
    paths: &[&TexPath],
) -> rusqlite::Result<Option<i64>> {
    let mut ids = vec![];
    for p in paths {
        ids.push(if p.flags.empty || p.norm.is_empty() {
            None
        } else {
            Some(intern_path(c, i, &p.norm)?)
        });
    }
    if ids.is_empty() {
        return Ok(None);
    }
    texset_id(c, i, &ids).map(Some)
}

/// Shape-family tables: `shape`/`tex_raw` keyed by copy id, or `pending_shape`/`pending_tex_raw` keyed by pid.
#[derive(Clone, Copy)]
struct Tables {
    shape: &'static str,
    raw: &'static str,
    key: &'static str,
}
const LIVE: Tables = Tables {
    shape: "shape",
    raw: "tex_raw",
    key: "copy_id",
};
const PENDING: Tables = Tables {
    shape: "pending_shape",
    raw: "pending_tex_raw",
    key: "pid",
};

/// Writes the shape rows (and raw slot rows) of `scan` under `key`.
fn write_shapes(
    c: &Connection,
    i: &mut Option<Interner>,
    t: Tables,
    key: i64,
    scan: &NifScan,
) -> Result<(), ScanError> {
    let sql = format!(
        "INSERT OR REPLACE INTO {}({}, {SHAPE_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
        t.shape, t.key
    );
    let raw_sql = format!(
        "INSERT OR REPLACE INTO {}({}, block, slot, raw, flags) VALUES (?1,?2,?3,?4,?5)",
        t.raw, t.key
    );
    for s in &scan.shapes {
        let (kind, ty, f1, f2, slots, params) = shader_cols(s);
        let params = params.map_err(json_err)?;
        // No slots at all (`tex_slots` returns None before interning anything) store a NULL texset.
        let texset = tex_slots(c, i, &slots)?;
        let h = &s.head;
        c.prepare_cached(&sql)?.execute(params![
            key,
            s.block as i64,
            h.name,
            format!("{:?}", h.kind),
            kind,
            ty.map(i64::from),
            f1.map(i64::from),
            f2.map(i64::from),
            texset,
            s.alpha.map(|a| a.flags as i64),
            s.alpha.map(|a| a.threshold as i64),
            params,
            h.skinned,
            h.vertex_desc.map(|v| v as i64),
            h.num_vertices.map(i64::from),
            h.num_triangles.map(i64::from),
            scan.index3d.get(&s.block).map(|&i| i64::from(i)),
        ])?;
        for (slot, p) in slots.iter().enumerate() {
            if keep_raw(p) {
                c.prepare_cached(&raw_sql)?.execute(params![
                    key,
                    s.block as i64,
                    slot as i64,
                    p.raw,
                    p.flags.bits() as i64
                ])?;
            }
        }
    }
    Ok(())
}

/// The shader-derived columns of one shape row: `shader_kind`, `shader_type`, `slsf1`, `slsf2`, the slots stored in
/// the texset (at most [`MAX_SLOTS`]; none for no/other shaders) and the `params` JSON (`None` without a shader).
#[allow(
    clippy::type_complexity,
    reason = "one tuple shared by two row builders; a struct would only rename it"
)]
fn shader_cols(
    s: &ShapeRow,
) -> (
    i32,
    Option<u32>,
    Option<u32>,
    Option<u32>,
    Vec<&TexPath>,
    serde_json::Result<Option<String>>,
) {
    match &s.shader {
        Shader::None => (0, None, None, None, vec![], Ok(None)),
        Shader::Lighting(l, ts) => (
            1,
            Some(l.shader_type),
            Some(l.slsf1),
            Some(l.slsf2),
            ts.iter().take(MAX_SLOTS).collect(),
            serde_json::to_string(&l.params).map(Some),
        ),
        Shader::Effect(e) => (
            2,
            None,
            Some(e.slsf1),
            Some(e.slsf2),
            vec![&e.source, &e.greyscale],
            serde_json::to_string(&e.params).map(Some),
        ),
        Shader::Other { kind } => (
            3,
            None,
            None,
            None,
            vec![],
            Ok(Some(serde_json::json!({ "shader": kind }).to_string())),
        ),
    }
}

/// What [`Store::shapes_of`] returns for a copy written from `scan`, without the store: the Meshes edit cards show
/// the rows of edited bytes the way a rescan would (Note GP7). `name` is interned per call; a params JSON error reads
/// as `None` here (the store write fails instead).
pub fn shape_views(scan: &NifScan) -> Vec<ShapeView> {
    let mut names: HashSet<Arc<str>> = HashSet::new();
    scan.shapes
        .iter()
        .map(|s| {
            let (shader_kind, shader_type, slsf1, slsf2, slots, params) = shader_cols(s);
            let h = &s.head;
            ShapeView {
                block: s.block,
                name: h.name.as_ref().map(|n| match names.get(&**n) {
                    Some(a) => a.clone(),
                    None => {
                        names.insert(n.clone());
                        n.clone()
                    }
                }),
                kind: format!("{:?}", h.kind),
                shader_kind,
                shader_type,
                slsf1,
                slsf2,
                textures: slots
                    .iter()
                    .map(|p| (!(p.flags.empty || p.norm.is_empty())).then(|| p.norm.clone()))
                    .collect(),
                raw: slots
                    .iter()
                    .map(|p| {
                        keep_raw(p).then(|| RawSlot {
                            raw: p.raw.clone(),
                            flags: p.flags.clone(),
                        })
                    })
                    .collect(),
                alpha_flags: s.alpha.map(|a| a.flags),
                alpha_threshold: s.alpha.map(|a| a.threshold),
                params: params.ok().flatten(),
                skinned: h.skinned,
                vertex_desc: h.vertex_desc,
                num_vertices: h.num_vertices,
                num_triangles: h.num_triangles,
                index3d: scan.index3d.get(&s.block).copied(),
            }
        })
        .collect()
}

fn delete_shapes(c: &Connection, copy_id: i64) -> rusqlite::Result<()> {
    c.prepare_cached("DELETE FROM shape WHERE copy_id = ?1")?
        .execute([copy_id])?;
    c.prepare_cached("DELETE FROM tex_raw WHERE copy_id = ?1")?
        .execute([copy_id])?;
    Ok(())
}

fn json_err(e: serde_json::Error) -> ScanError {
    ScanError::Io(std::io::Error::other(e))
}

fn upsert_copy_row(
    c: &Connection,
    i: &mut Option<Interner>,
    it: &ChunkItem,
) -> Result<i64, ScanError> {
    let (status, bsver, le, problem) = it.result.record();
    let id: i64 = c
        .prepare_cached(
            "INSERT INTO nif_copy(path_id, origin_id, size, mtime, parse_status, bsver, le_mesh, is_derived, problem)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(path_id, origin_id) DO UPDATE SET size = excluded.size, mtime = excluded.mtime,
               parse_status = excluded.parse_status, bsver = excluded.bsver,
               le_mesh = excluded.le_mesh, is_derived = excluded.is_derived, problem = excluded.problem,
               source_copy_id = NULL
             RETURNING id",
        )?
        .query_row(
            params![
                it.path_id,
                it.origin_id,
                it.stored_size(),
                it.stored_mtime(),
                status,
                bsver.map(i64::from),
                le,
                it.derived,
                problem
            ],
            |r| r.get(0),
        )?;
    delete_shapes(c, id)?;
    if let CopyResult::Scanned(s) = &it.result {
        write_shapes(c, i, LIVE, id, s)?;
    }
    Ok(id)
}

fn stage_derived(
    c: &Connection,
    i: &mut Option<Interner>,
    it: &ChunkItem,
) -> Result<(), ScanError> {
    let (status, bsver, le, problem) = it.result.record();
    let pid: i64 = c
        .prepare_cached(
            "INSERT OR REPLACE INTO pending_derived(path_id, origin_id, size, mtime, parse_status, bsver, le_mesh, problem)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8) RETURNING pid",
        )?
        .query_row(
            params![
                it.path_id,
                it.origin_id,
                it.stored_size(),
                it.stored_mtime(),
                status,
                bsver.map(i64::from),
                le,
                problem
            ],
            |r| r.get(0),
        )?;
    if let CopyResult::Scanned(s) = &it.result {
        write_shapes(c, i, PENDING, pid, s)?;
    }
    Ok(())
}

/// The slot, the SQL condition on `eff` (the stored slot string as an SQL expression, argument `?2`), its argument
/// and the exact post-filter for `key` (spec §2.4 of the PGPatcher plan); `None` when the key is empty (no match).
pub(crate) fn tex_query(key: &TexKey, eff: &str) -> Option<TexQuery> {
    // `pgp_form` minus the extension and `_n`/`_msn` cuts, which only shorten the tail: a superset prefilter.
    let pgp = format!(
        "(CASE WHEN {eff} LIKE 'textures/pbr/%' THEN 'textures/' || substr({eff}, 14) ELSE {eff} END)"
    );
    Some(match key {
        TexKey::Suffix { slot, stem } => {
            let stem = nif::path::canon_mesh(stem);
            if stem.is_empty() {
                return None;
            }
            let pattern = format!("%/{}%", like_escape(&stem));
            let want = format!("/{stem}");
            let normal = *slot == 1;
            (
                *slot,
                format!("{pgp} LIKE ?2 ESCAPE '\\'"),
                pattern,
                Box::new(move |p: &str| pgp_form(p, normal).ends_with(&want)),
            )
        }
        TexKey::Contains { slot, frag } => {
            let frag = nif::path::canon_mesh(frag);
            if frag.is_empty() {
                return None;
            }
            let pattern = format!("%{}%", like_escape(&frag));
            let normal = *slot == 1;
            (
                *slot,
                format!("{pgp} LIKE ?2 ESCAPE '\\'"),
                pattern,
                Box::new(move |p: &str| pgp_form(p, normal).contains(&frag)),
            )
        }
        TexKey::Exact { slot, path } => {
            let p = nif::path::canon_mesh(path);
            let p = if p.starts_with("textures/") {
                p
            } else {
                format!("textures/{p}")
            };
            (*slot, format!("{eff} = ?2"), p, Box::new(|_: &str| true))
        }
    })
}

/// Exclusive `scan.lock` beside the store file, held for a whole scan (audit 17: a second scan's `delete_unseen`
/// would wipe the first one's rows) and while `open` creates a store, moves an unreadable one aside or rebuilds the
/// schema. Windows: the file is held open with share mode 0, so the OS frees it if the process dies. shortcut: no
/// lock off Windows (std `File::try_lock` needs Rust 1.89, workspace is 1.88); this app ships on Windows only.
/// In-memory stores have no file and skip it.
#[allow(dead_code, reason = "held only for its Drop")]
pub(crate) struct ScanLock(#[cfg(windows)] Option<std::fs::File>);

impl ScanLock {
    /// `db` is the database file path (`Connection::path`); retries for `wait`, then `ScanError::Busy`.
    #[cfg(windows)]
    pub(crate) fn take(db: Option<&str>, wait: std::time::Duration) -> Result<ScanLock, ScanError> {
        use std::os::windows::fs::OpenOptionsExt;
        let Some(db) = db.filter(|p| !p.is_empty()) else {
            return Ok(ScanLock(None));
        };
        const ERROR_SHARING_VIOLATION: i32 = 32;
        let end = std::time::Instant::now() + wait;
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(Path::new(db).with_file_name("scan.lock"))
            {
                Ok(f) => return Ok(ScanLock(Some(f))),
                Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => {
                    if std::time::Instant::now() >= end {
                        return Err(ScanError::Busy);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    #[cfg(not(windows))]
    pub(crate) fn take(_: Option<&str>, _: std::time::Duration) -> Result<ScanLock, ScanError> {
        Ok(ScanLock())
    }
}

/// Moving an unreadable database aside failed (on Windows another handle, such as this app's own open store, holds
/// it): tell the user how to get past it.
fn cannot_rebuild(e: &std::io::Error) -> ScanError {
    ScanError::Io(std::io::Error::new(
        e.kind(),
        format!("cannot move the unreadable scan database aside ({e}): restart the app to rebuild the scan database"),
    ))
}

/// The tables and columns (`table(column,…)`, tables by name) of the schemas releases wrote before `application_id`:
/// 8 (1.x) and 10 (2.0 to 3.2.0). A database whose `application_id` is 0 is Tessalith's only when its own list is
/// exactly one of these (Note LY18). `the_current_schema_is_known` keeps `SCHEMA`'s list here.
const KNOWN_SCHEMAS: &[(i64, &str)] = &[
    (
        8,
        "alt_tex(formid,local,plugin_id,model_slot,shape_name,txst_formid,txst_local,idx) \
         model_ref(formid,local,plugin_id,slot,path_id) \
         nif_copy(id,path_id,origin_id,size,mtime,crc32,parse_status,bsver,le_mesh,is_derived,source_copy_id,\
         derive_check,problem) \
         nif_winner(path_id,copy_id,n_copies) \
         nif_winner_src(path_id,copy_id) \
         origin(id,kind,name,root,parent_origin,priority,enabled,derived_by,derived_state) \
         path(id,p) \
         pgp_diff(path_id,crc_orig,crc_patched) \
         placed(plugin_id,base_local,base_formid) \
         plugin(id,name,path,size,mtime,lo_index,light,flags,masters_json,error_text) \
         rec(formid,local,plugin_id,sig,edid,owner_ok,txst_flags,decal,hdpt_flags,mato_flags) \
         rec_inert(formid,reason) \
         rec_winner(formid,plugin_id,n_overrides) \
         shape(copy_id,block,name,kind,shader_kind,shader_type,slsf1,slsf2,texset_id,alpha_flags,alpha_threshold,\
         params,skinned,vertex_desc,num_vertices,num_triangles,index3d) \
         tex_copy(path_id,origin_id,size,mtime) \
         tex_raw(copy_id,block,slot,raw,flags) \
         tex_ref(formid,local,plugin_id,role,path_id) \
         tex_use(tex_path_id,texset_id,slot) \
         tex_winner(path_id,origin_id,n_copies) \
         texset(id,n,t0,t1,t2,t3,t4,t5,t6,t7,t8) \
         txst_ref(formid,local,plugin_id,role,txst_formid,txst_local) \
         txst_slot(formid,local,plugin_id,slot,path_id)",
    ),
    (
        10,
        "alt_tex(formid,local,plugin_id,model_slot,shape_name,txst_formid,txst_local,idx) \
         model_ref(formid,local,plugin_id,slot,path_id) \
         nif_copy(id,path_id,origin_id,size,mtime,parse_status,bsver,le_mesh,is_derived,source_copy_id,problem) \
         nif_winner(path_id,copy_id,n_copies) \
         nif_winner_src(path_id,copy_id) \
         origin(id,kind,name,root,parent_origin,priority,enabled,derived_by,derived_state) \
         path(id,p) \
         plugin(id,name,path,size,mtime,lo_index,light,flags,masters_json,error_text) \
         rec(formid,local,plugin_id,sig,edid,owner_ok,txst_flags,decal,mato_flags) \
         rec_winner(formid,plugin_id,n_overrides) \
         shape(copy_id,block,name,kind,shader_kind,shader_type,slsf1,slsf2,texset_id,alpha_flags,alpha_threshold,\
         params,skinned,vertex_desc,num_vertices,num_triangles,index3d) \
         tex_raw(copy_id,block,slot,raw,flags) \
         tex_use(tex_path_id,texset_id,slot) \
         tex_winner(path_id,origin_id,n_copies) \
         texset(id,n,t0,t1,t2,t3,t4,t5,t6,t7,t8) \
         txst_slot(formid,local,plugin_id,slot,path_id)",
    ),
];

/// `c`'s tables and their columns, in the form of [`KNOWN_SCHEMAS`]. Reads only.
fn table_list(c: &Connection) -> rusqlite::Result<String> {
    let mut st = c.prepare(
        "SELECT m.name, p.name FROM sqlite_master AS m, pragma_table_info(m.name) AS p \
         WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite_%' ORDER BY m.name, p.cid",
    )?;
    let mut rows = st.query([])?;
    let mut out = String::new();
    let mut table: Option<String> = None;
    while let Some(r) = rows.next()? {
        let (t, col): (String, String) = (r.get(0)?, r.get(1)?);
        if table.as_deref() == Some(t.as_str()) {
            out.push(',');
        } else {
            if table.is_some() {
                out.push_str(") ");
            }
            out.push_str(&t);
            out.push('(');
            table = Some(t);
        }
        out.push_str(&col);
    }
    if table.is_some() {
        out.push(')');
    }
    Ok(out)
}

/// Whether `c`'s database is Tessalith's scan store (Note LY18): its `application_id` is [`SCAN_APP_ID`], or it is 0
/// and its tables and columns are exactly a [`KNOWN_SCHEMAS`] entry. Anything else is not. Reads only.
fn is_ours(c: &Connection) -> rusqlite::Result<bool> {
    let id: i32 = c.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    Ok(match id {
        SCAN_APP_ID => true,
        0 => {
            let t = table_list(c)?;
            KNOWN_SCHEMAS.iter().any(|(_, k)| *k == t)
        }
        _ => false,
    })
}

/// `path` with `suffix` appended to its file name (`scan.db` + `-wal`).
fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Something is at `p` (a file, folder or link), or it cannot be told: only a definite "not found" is absent.
fn present(p: &Path) -> bool {
    !matches!(p.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// `path` as a read-only SQLite URI: `file:` + the path with `/` for `\` and `%`, `?`, `#` escaped, + `?mode=ro`.
fn read_only_uri(path: &Path) -> String {
    let s = path.to_string_lossy();
    let mut u = String::from("file:");
    if s.starts_with(['/', '\\']) {
        // An empty authority, so a UNC path keeps its two leading slashes.
        u.push_str("//");
    }
    for ch in s.chars() {
        match ch {
            '\\' => u.push('/'),
            '%' => u.push_str("%25"),
            '?' => u.push_str("%3f"),
            '#' => u.push_str("%23"),
            c => u.push(c),
        }
    }
    u.push_str("?mode=ro");
    u
}

/// The non-mutating ownership probe of an existing database (Note LY18): a read-only connection, which cannot
/// checkpoint or delete a foreign WAL. Closed before it returns.
fn probe(path: &Path) -> Result<bool, ScanError> {
    let c = Connection::open_with_flags(
        read_only_uri(path),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    trace("read-only probe");
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(is_ours(&c)?)
}

/// Seconds since 1970 for bad-set names (a test may set it).
fn bad_stamp() -> String {
    #[cfg(feature = "test-hooks")]
    if let Some(s) = test_hooks::bad_stamp() {
        return s;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |d| d.as_secs()).to_string()
}

/// The `-wal` and `-shm` beside `path` that are there, and whether the `-wal` may hold committed frames: it is there and
/// not provably an empty file (a folder, a link or a size that cannot be read counts as frames).
fn leftovers(path: &Path) -> (Vec<PathBuf>, bool) {
    let left: Vec<PathBuf> = ["-wal", "-shm"]
        .iter()
        .map(|ext| suffixed(path, ext))
        .filter(|p| present(p))
        .collect();
    let wal = suffixed(path, "-wal");
    (left, present(&wal) && !empty_file(&wal))
}

/// `p` is a regular file of 0 bytes (not a folder or a link, and its size could be read).
fn empty_file(p: &Path) -> bool {
    matches!(p.symlink_metadata(), Ok(m) if m.is_file() && m.len() == 0)
}

/// A zero-byte database beside a `-wal` that may hold committed frames is [`ScanError::Interrupted`], decided before
/// any SQLite open: SQLite deletes the WAL of a database with no pages on its first read, read-only included (FS-C124).
fn empty_beside_frames(path: &Path) -> Result<(), ScanError> {
    if empty_file(path) {
        let (left, frames) = leftovers(path);
        if frames {
            return Err(ScanError::Interrupted(left));
        }
    }
    Ok(())
}

/// Moving the leftover `-wal`/`-shm` of an absent database aside failed: tell the user which files and how to get past it.
fn cannot_move_leftovers(left: &[PathBuf], e: &std::io::Error) -> ScanError {
    let names: Vec<String> = left.iter().map(|p| p.display().to_string()).collect();
    ScanError::Io(std::io::Error::new(
        e.kind(),
        format!(
            "cannot move {} aside ({e}): close the program using them, or move them away, then scan again",
            names.join(", ")
        ),
    ))
}

/// Moves `path`'s set to the first free `<path>.bad-<stamp>-<n>` set: `-wal`, `-shm`, then the database, each with
/// [`rename_noclobber`]; a member that is not there is skipped, so this also keeps the leftover sidecars of an absent
/// database. A stem with any member already there is never used.
fn move_set_aside(path: &Path) -> std::io::Result<()> {
    const SET: [&str; 3] = ["-wal", "-shm", ""];
    let stamp = bad_stamp();
    let name = |n: u32, ext: &str| suffixed(path, &format!(".bad-{stamp}-{n}{ext}"));
    let mut n = 1;
    while SET.iter().any(|ext| present(&name(n, ext))) {
        n += 1;
    }
    // shortcut: FS-T1 R5 (spec §3.7), a database another program puts at `path` after the probe found it unreadable
    // is moved aside with the set (kept under the bad-set name, never deleted); closing it needs a handle-based
    // check right before each move.
    for ext in SET {
        let from = suffixed(path, ext);
        if present(&from) && !rename_noclobber(&from, &name(n, ext))? {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("{} was taken meanwhile", name(n, ext).display()),
            ));
        }
    }
    Ok(())
}

/// Moves `from` to `to` unless something is at `to` (`Ok(false)` then): one `MoveFileExW` without
/// `MOVEFILE_REPLACE_EXISTING`.
#[cfg(windows)]
fn rename_noclobber(from: &Path, to: &Path) -> std::io::Result<bool> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
    let (from_w, to_w) = (HSTRING::from(from), HSTRING::from(to));
    // SAFETY: both arguments are NUL-terminated UTF-16 strings that live across the call.
    match unsafe { MoveFileExW(&from_w, &to_w, MOVEFILE_WRITE_THROUGH) } {
        Ok(()) => Ok(true),
        Err(e)
            if e.code() == ERROR_ALREADY_EXISTS.to_hresult()
                || e.code() == ERROR_FILE_EXISTS.to_hresult() =>
        {
            Ok(false)
        }
        // A Win32 error keeps its own code, so the message names it ("used by another process").
        Err(e) if (e.code().0 as u32) >> 16 == 0x8007 => {
            Err(std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
        }
        Err(e) => Err(std::io::Error::other(e)),
    }
}

#[cfg(not(windows))]
fn rename_noclobber(from: &Path, to: &Path) -> std::io::Result<bool> {
    // shortcut: no no-replace move off Windows here, so a file that appears after this check is replaced; this app
    // ships on Windows only.
    if present(to) {
        return Ok(false);
    }
    std::fs::rename(from, to).map(|()| true)
}

/// Seams of `Store::open` for `tests/store_foreign.rs` (Note LY18). Per thread: each test runs `open` on its own.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub mod test_hooks {
    use std::cell::RefCell;
    use std::path::Path;

    type Hook = Box<dyn FnOnce(&Path)>;
    thread_local! {
        static TRACE: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
        static BEFORE_PUBLISH: RefCell<Option<Hook>> = const { RefCell::new(None) };
        static AFTER_PROBE: RefCell<Option<Hook>> = const { RefCell::new(None) };
        static BEFORE_RECOVERY_LOCK: RefCell<Option<Hook>> = const { RefCell::new(None) };
        static BAD_STAMP: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    /// The steps `open` took on this thread since the last call, in order.
    pub fn take_open_trace() -> Vec<&'static str> {
        TRACE.with(|t| std::mem::take(&mut *t.borrow_mut()))
    }

    /// Runs once, with the database path, right before the next new database is published at it.
    pub fn set_before_publish(f: impl FnOnce(&Path) + 'static) {
        BEFORE_PUBLISH.with(|h| *h.borrow_mut() = Some(Box::new(f)));
    }

    /// Runs once, with the database path, between the next read-only probe that finds it Tessalith's and the
    /// writable open (FS-T1 R5).
    pub fn set_after_probe(f: impl FnOnce(&Path) + 'static) {
        AFTER_PROBE.with(|h| *h.borrow_mut() = Some(Box::new(f)));
    }

    /// Runs once, with the database path, between the next open that finds it unreadable and taking the scan lock to
    /// move it aside (another process may act in that gap).
    pub fn set_before_recovery_lock(f: impl FnOnce(&Path) + 'static) {
        BEFORE_RECOVERY_LOCK.with(|h| *h.borrow_mut() = Some(Box::new(f)));
    }

    /// The `<stamp>` of the next bad-set names on this thread, instead of the clock.
    pub fn set_bad_stamp(stamp: &str) {
        BAD_STAMP.with(|s| *s.borrow_mut() = Some(stamp.to_string()));
    }

    pub(super) fn trace(step: &'static str) {
        TRACE.with(|t| t.borrow_mut().push(step));
    }

    pub(super) fn before_publish(db: &Path) {
        if let Some(f) = BEFORE_PUBLISH.with(|h| h.borrow_mut().take()) {
            f(db);
        }
    }

    pub(super) fn after_probe(db: &Path) {
        if let Some(f) = AFTER_PROBE.with(|h| h.borrow_mut().take()) {
            f(db);
        }
    }

    pub(super) fn before_recovery_lock(db: &Path) {
        if let Some(f) = BEFORE_RECOVERY_LOCK.with(|h| h.borrow_mut().take()) {
            f(db);
        }
    }

    pub(super) fn bad_stamp() -> Option<String> {
        BAD_STAMP.with(|s| s.borrow().clone())
    }
}

fn trace(_step: &'static str) {
    #[cfg(feature = "test-hooks")]
    test_hooks::trace(_step);
}

/// How long a writable open waits for a running scan before giving up with `ScanError::Busy`.
const OPEN_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// `%LOCALAPPDATA%\sdc\scan.db`: where the GUI's Meshes scan writes and `sdc uv` reads by default.
pub fn default_path() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|a| std::path::PathBuf::from(a).join("sdc").join("scan.db"))
}

/// The slot-0 source lighting shapes of a texture (DECISIONS S-shader-10, Note U5): non-derived copies of enabled
/// origins, TruePBR shapes (SLSF2 bit 23) left out. `?1` is the texture path.
const SLOT0_SOURCE_SHAPES: &str = "FROM path tp
     JOIN tex_use tu ON tu.tex_path_id = tp.id AND tu.slot = 0
     JOIN shape s ON s.texset_id = tu.texset_id AND s.shader_kind = 1
                  AND (ifnull(s.slsf2, 0) & 8388608) = 0
     JOIN nif_copy c ON c.id = s.copy_id AND c.is_derived = 0
     JOIN origin o ON o.id = c.origin_id AND o.enabled = 1
     WHERE tp.p = ?1";

/// SQL condition on texture set `ts.id`: a lighting shape in a non-derived copy of an enabled origin uses it (the
/// filters of `SLOT0_SOURCE_SHAPES`, without the TruePBR one).
const LIVE_LIGHTING_TEXSET: &str = "EXISTS (SELECT 1 FROM shape s
         JOIN nif_copy c ON c.id = s.copy_id AND c.is_derived = 0
         JOIN origin o ON o.id = c.origin_id AND o.enabled = 1
         WHERE s.texset_id = ts.id AND s.shader_kind = 1)";

/// One slot-0 source lighting shape of [`Store::slot0_source_shapes`] (Note IU).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot0Shape {
    /// `nif_copy.path_id`: the NIF's path, the same for every copy of it.
    pub nif_path_id: i64,
    pub block: i64,
    pub shader_type: Option<i64>,
    pub alpha_flags: Option<i64>,
    pub alpha_threshold: Option<i64>,
    /// `shape.slsf2`, 0 when NULL.
    pub slsf2: i64,
}

/// One shape row of [`Store::texture_use_rows`] (Note IU): a shape of a copy of an enabled origin whose texture set
/// holds the texture, in any slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureUseRow {
    pub nif: String,
    pub origin_name: String,
    pub origin_kind: i32,
    pub origin_priority: i32,
    /// The texture-set slot the texture is in.
    pub slot: i64,
    pub shader_kind: i64,
    /// `shape.slsf2`, 0 when NULL.
    pub slsf2: i64,
    pub derived: bool,
    pub alpha_flags: Option<i64>,
    pub alpha_threshold: Option<i64>,
    pub copy_id: i64,
    pub block: u32,
    pub shape_name: Option<String>,
    /// The path's winning copy (`nif_winner`), when it has one.
    pub winner_copy_id: Option<i64>,
    pub winner_origin_name: Option<String>,
    pub winner_origin_root: Option<String>,
}

/// One slot of a winning TXST of [`Store::winning_txst_records`] (Note IU).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxstSlotRow {
    pub plugin_id: i64,
    pub local: i64,
    pub edid: Option<String>,
    /// The plugin whose copy wins.
    pub winner_plugin: String,
    pub masters_json: String,
    pub path: String,
    /// The raw `TX0n` index (Note HG1).
    pub slot: i64,
}

/// How the meshes that use a texture sample it past its edges, per axis, from their shaders' `texture_clamp_mode`
/// (nif.xml `TexClampMode`: 0 clamp both, 1 clamp U wrap V, 2 wrap U clamp V, 3 wrap both; S is U, T is V).
/// `Some(true)` every counted shape wraps that axis, `Some(false)` every one clamps it, `None` they disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClampEvidence {
    pub u_wrap: Option<bool>,
    pub v_wrap: Option<bool>,
}

/// The counted shapes of [`Store::clamp_evidence`] as (clamp mode, texture path) rows, for `filter` (a condition on
/// `tp`, e.g. `tp.p = ?1`). The mode is read only from valid JSON holding an integer; the outer select keeps 0-3, so
/// NULL, unparsable, non-integer and out-of-range modes give no row.
fn clamp_sql(filter: &str) -> String {
    format!(
        "SELECT mode, p FROM (
            SELECT CASE WHEN json_valid(s.params) THEN
                        CASE WHEN json_type(s.params, '$.texture_clamp_mode') = 'integer'
                             THEN json_extract(s.params, '$.texture_clamp_mode') END
                   END AS mode, tp.p AS p
            FROM path tp
            JOIN tex_use tu ON tu.tex_path_id = tp.id
            JOIN shape s ON s.texset_id = tu.texset_id
                         AND (s.shader_kind = 1 OR (s.shader_kind = 2 AND tu.slot = 0))
            JOIN nif_copy c ON c.id = s.copy_id AND c.is_derived = 0
            JOIN origin o ON o.id = c.origin_id AND o.enabled = 1
            WHERE {filter})
         WHERE mode BETWEEN 0 AND 3"
    )
}

/// A texture key as `path.p` stores it (Note BF1): `\` read as `/`, ASCII-only lower case.
fn fold_key(t: &str) -> String {
    t.replace('\\', "/").to_ascii_lowercase()
}

/// The aggregation both clamp queries share: an axis is `Some` when every counted shape's mode agrees on it.
fn clamp_of(modes: &[i64]) -> Option<ClampEvidence> {
    let axis = |bit: i64| {
        let mut it = modes.iter().map(|m| m & bit != 0);
        let first = it.next()?;
        it.all(|w| w == first).then_some(first)
    };
    // mode 0 clamp both, 1 clamp U wrap V, 2 wrap U clamp V, 3 wrap both
    modes.first()?;
    Some(ClampEvidence {
        u_wrap: axis(2),
        v_wrap: axis(1),
    })
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, ScanError> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        // Ruling R4: the store is a cache; a file SQLite cannot read (power loss during synchronous = OFF, or not a
        // database at all) is moved aside with its sidecars, never deleted (Note LY18), and a new store is built.
        let unreadable = |r: &Result<Store, ScanError>| {
            matches!(r, Err(ScanError::Db(e)) if matches!(
                e.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
            ))
        };
        let r = Self::open_owned(path, false);
        if !unreadable(&r) {
            return r;
        }
        #[cfg(feature = "test-hooks")]
        test_hooks::before_recovery_lock(path);
        let _lock = ScanLock::take(path.to_str(), OPEN_LOCK_WAIT)?;
        // Decided again under the lock, as create and rebuild are (FS-C124): another open may have moved the file
        // aside and built a store meanwhile, and that store is opened, not moved.
        let r = Self::open_owned(path, true);
        if !unreadable(&r) {
            return r;
        }
        move_set_aside(path).map_err(|e| cannot_rebuild(&e))?;
        Self::open_owned(path, true)
    }

    /// `open` without the unreadable-file recovery. Ownership (Note LY18) is decided by the read-only probe, then again
    /// on the writable connection before any pragma; an absent database is built beside `path` and published there.
    /// `locked`: the caller holds the scan lock, so creating and rebuilding do not take it again.
    fn open_owned(path: &Path, locked: bool) -> Result<Store, ScanError> {
        empty_beside_frames(path)?;
        if empty_file(path) && !leftovers(path).0.is_empty() {
            // Beside sidecars without frames a zero-byte file is not opened either (FS-C124): the probe would find
            // it foreign anyway.
            return Err(ScanError::Foreign(path.to_path_buf()));
        }
        if !present(path) {
            let _lock = if locked {
                None
            } else {
                Some(ScanLock::take(path.to_str(), OPEN_LOCK_WAIT)?)
            };
            if !present(path) {
                let (left, frames) = leftovers(path);
                if frames {
                    return Err(ScanError::Interrupted(left));
                }
                if !left.is_empty() {
                    // No committed frames: what a read-only close leaves (`sdc uv`), kept under a new bad-set name.
                    move_set_aside(path).map_err(|e| cannot_move_leftovers(&left, &e))?;
                }
                Self::create(path)?;
            }
        }
        if !probe(path)? {
            return Err(ScanError::Foreign(path.to_path_buf()));
        }
        #[cfg(feature = "test-hooks")]
        test_hooks::after_probe(path);
        // shortcut: FS-T1 R5 (spec §3.7), a database another program swaps in at `path` between the probe and this
        // open is refused by the re-check below before any pragma, but opening and closing it writable may checkpoint
        // its WAL; closing that needs SQLite to open a file by handle.
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        trace("writable open");
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        if !is_ours(&conn)? {
            return Err(ScanError::Foreign(path.to_path_buf()));
        }
        trace("ownership re-check");
        Self::init(conn, locked)
    }

    /// Builds a new store at a fresh `<path>.new-<n>` (schema, version and id in one transaction) and publishes it at
    /// `path` with [`rename_noclobber`], so `path` is never opened with `SQLITE_OPEN_CREATE`. A file that took `path`
    /// meanwhile is moved aside, never opened, and the publish is retried once; a second loss is `Foreign`. Runs under
    /// the scan lock.
    fn create(path: &Path) -> Result<(), ScanError> {
        let mut n = 1;
        let new = loop {
            let new = suffixed(path, &format!(".new-{n}"));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&new)
            {
                Ok(_) => break new,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e.into()),
            }
        };
        let r = Self::publish_new(path, &new);
        if r.is_err() {
            // Created exclusively above and never published, so it is ours (as `write_atomic`'s temp, Note LY16).
            let _ = std::fs::remove_file(&new);
        }
        r
    }

    fn publish_new(path: &Path, new: &Path) -> Result<(), ScanError> {
        {
            let c = Connection::open_with_flags(
                new,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            let tx = c.unchecked_transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.pragma_update(None, "application_id", SCAN_APP_ID)?;
            tx.commit()?;
            c.close().map_err(|(_, e)| e)?;
        }
        for retry in [false, true] {
            #[cfg(feature = "test-hooks")]
            test_hooks::before_publish(path);
            if rename_noclobber(new, path)? {
                return Ok(());
            }
            if !retry {
                move_set_aside(path).map_err(|e| cannot_rebuild(&e))?;
            }
        }
        Err(ScanError::Foreign(path.to_path_buf()))
    }

    /// The pragmas, then the rebuild of another version, on a connection whose database is proven Tessalith's.
    /// `locked`: the caller holds the scan lock already.
    fn init(conn: Connection, locked: bool) -> Result<Store, ScanError> {
        trace("first pragma");
        let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        // Spec §2 step 6: temp tables in memory, a 64 MB page cache, 256 MB of memory-mapped reads.
        conn.execute_batch(
            "PRAGMA temp_store = MEMORY; PRAGMA cache_size = -65536; PRAGMA mmap_size = 268435456;",
        )?;
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let mut _lock = None;
        let mut v = v;
        if v != SCHEMA_VERSION {
            // A running scan owns the schema: wait for it (Busy after a while) and look again under the lock.
            if !locked {
                _lock = Some(ScanLock::take(conn.path(), OPEN_LOCK_WAIT)?);
            }
            v = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        }
        if v == SCHEMA_VERSION {
            // A store 3.2.0 or earlier wrote (proven by its tables) gets the id, so later opens need no table check.
            let id: i32 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
            if id != SCAN_APP_ID {
                conn.pragma_update(None, "application_id", SCAN_APP_ID)?;
            }
        } else {
            // The store is a cache: Tessalith's own store at any other version is dropped and rebuilt.
            let tx = conn.unchecked_transaction()?;
            let tables: Vec<String> = {
                let mut st = tx.prepare(
                    "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
                )?;
                let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
                v
            };
            for t in tables {
                tx.execute_batch(&format!("DROP TABLE IF EXISTS \"{t}\""))?;
            }
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.pragma_update(None, "application_id", SCAN_APP_ID)?;
            tx.commit()?;
        }
        Ok(Store {
            conn,
            cold: false,
            intern: None,
        })
    }

    /// A connection that never writes database content: no folder or file is created, no WAL switch, and another schema version is
    /// [`ScanError::SchemaVersion`] instead of a rebuild (a scan may be writing the database right now). SQLite may still create `-wal`/`-shm` sidecar files next to a
    /// WAL-mode database on a read-only open; the database content is never written. A zero-byte database beside a
    /// `-wal` that may hold committed frames is [`ScanError::Interrupted`] without an open (FS-C124).
    pub fn open_read_only(path: &Path) -> Result<Store, ScanError> {
        empty_beside_frames(path)?;
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if found != SCHEMA_VERSION {
            return Err(ScanError::SchemaVersion {
                found,
                want: SCHEMA_VERSION,
            });
        }
        Ok(Store {
            conn,
            cold: false,
            intern: None,
        })
    }

    /// Start of a scan: staging tables created and emptied; every origin disabled until this run commits.
    /// `origin.enabled = 1` therefore means "part of the latest completed run" and is the filter of every read query.
    /// `scan::run` stages its origins with `upsert_origin_staged` and enables them with `enable_origins` at the end,
    /// so a cancelled or failed run leaves the read lists empty instead of mixing in the previous run's winners.
    /// Rows of disabled origins stay cached (a disabled mod or a Folder scan in between costs no re-parse).
    pub fn begin_scan(&mut self) -> Result<(), ScanError> {
        self.conn.execute_batch(TEMP)?;
        self.conn.execute("UPDATE origin SET enabled = 0", [])?;
        self.cold = !self
            .conn
            .query_row("SELECT EXISTS(SELECT 1 FROM nif_copy)", [], |r| {
                r.get::<_, bool>(0)
            })?;
        if self.cold {
            // Ruling R4: a cold store has nothing to lose to a crash; a power loss is caught by `open`.
            self.conn.pragma_update(None, "synchronous", "OFF")?;
        }
        let mut i = Interner::default();
        {
            let mut st = self.conn.prepare("SELECT p, id FROM path")?;
            for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
                let (p, id) = r?;
                i.paths.insert(p, id);
            }
            let mut st = self.conn.prepare(
                "SELECT id, n, ifnull(t0,0), ifnull(t1,0), ifnull(t2,0), ifnull(t3,0), ifnull(t4,0), ifnull(t5,0), \
                 ifnull(t6,0), ifnull(t7,0), ifnull(t8,0) FROM texset",
            )?;
            for r in st.query_map([], |r| {
                let mut k = [0i64; MAX_SLOTS + 1];
                for (j, v) in k.iter_mut().enumerate() {
                    *v = r.get(j + 1)?;
                }
                Ok((k, r.get::<_, i64>(0)?))
            })? {
                let (k, id) = r?;
                i.texsets.insert(k, id);
            }
        }
        self.intern = Some(i);
        Ok(())
    }

    /// End of every run, whatever its outcome: resets the per-scan `cold` flag.
    pub fn end_scan(&mut self) -> Result<(), ScanError> {
        self.cold = false;
        self.intern = None;
        self.conn.pragma_update(None, "synchronous", "NORMAL")?;
        Ok(())
    }

    /// Upserts an origin and enables it at once.
    #[cfg(feature = "test-hooks")]
    pub fn upsert_origin(&mut self, o: &OriginSpec) -> Result<i64, ScanError> {
        self.upsert_origin_as(o, 1)
    }

    /// Upserts an origin left disabled: part of the run in progress, not yet of the readable data.
    pub fn upsert_origin_staged(&mut self, o: &OriginSpec) -> Result<i64, ScanError> {
        self.upsert_origin_as(o, 0)
    }

    /// The commit point of a scan: the given (staged) origins become the readable run.
    pub fn enable_origins(&mut self, ids: &[i64]) -> Result<(), ScanError> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare("UPDATE origin SET enabled = 1 WHERE id = ?1")?;
            for id in ids {
                st.execute([id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn upsert_origin_as(&mut self, o: &OriginSpec, enabled: i32) -> Result<i64, ScanError> {
        Ok(self.conn.query_row(
            "INSERT INTO origin(kind, name, root, parent_origin, priority, enabled, derived_by, derived_state)
             VALUES (?1,?2,?3,?4,?5,?8,?6,?7)
             ON CONFLICT(kind, root) DO UPDATE SET name = excluded.name, parent_origin = excluded.parent_origin,
               priority = excluded.priority, enabled = excluded.enabled, derived_by = excluded.derived_by,
               derived_state = excluded.derived_state
             RETURNING id",
            params![
                o.kind,
                o.name,
                o.root,
                o.parent,
                o.priority,
                o.derived_by,
                o.derived_state.map(|s| s as i32),
                enabled
            ],
            |r| r.get(0),
        )?)
    }

    pub fn set_derived_state(&mut self, origin_id: i64, s: DerivedState) -> Result<(), ScanError> {
        self.conn.execute(
            "UPDATE origin SET derived_state = ?2 WHERE id = ?1",
            params![origin_id, s as i32],
        )?;
        Ok(())
    }

    /// Interns many paths in one transaction; returns their ids in order.
    pub fn path_ids(&mut self, paths: &[&str]) -> Result<Vec<i64>, ScanError> {
        let tx = self.conn.transaction()?;
        let mut out = Vec::with_capacity(paths.len());
        for p in paths {
            out.push(intern_path(&tx, &mut self.intern, p)?);
        }
        tx.commit()?;
        Ok(out)
    }

    pub fn existing_copies(&self) -> Result<HashMap<(i64, i64), CopyMeta>, ScanError> {
        let mut st = self.conn.prepare(
            "SELECT id, path_id, origin_id, size, mtime, parse_status, le_mesh, problem FROM nif_copy",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?),
                CopyMeta {
                    id: r.get(0)?,
                    size: r.get::<_, Option<i64>>(3)?.map(|s| s as u64),
                    mtime: r.get::<_, Option<i64>>(4)?,
                    parse_status: r.get(5)?,
                    le_mesh: r.get(6)?,
                    problem: r.get(7)?,
                },
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Writes one chunk in one transaction: ordinary copies into `nif_copy`/`shape`, derived ones staged.
    pub fn write_chunk(&mut self, items: &[ChunkItem]) -> Result<(), ScanError> {
        let tx = self.conn.transaction()?;
        for it in items {
            if it.derived {
                stage_derived(&tx, &mut self.intern, it)?;
            } else {
                upsert_copy_row(&tx, &mut self.intern, it)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Moves staged derived copies into `nif_copy`/`shape` (the post-walk PGPatcher check passed).
    pub fn commit_pending(&mut self) -> Result<(), ScanError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "INSERT INTO nif_copy(path_id, origin_id, size, mtime, parse_status, bsver, le_mesh, is_derived, problem)
               SELECT path_id, origin_id, size, mtime, parse_status, bsver, le_mesh, 1, problem
               FROM pending_derived WHERE true
               ON CONFLICT(path_id, origin_id) DO UPDATE SET size = excluded.size, mtime = excluded.mtime,
                 parse_status = excluded.parse_status, bsver = excluded.bsver,
                 le_mesh = excluded.le_mesh, is_derived = 1, problem = excluded.problem,
                 source_copy_id = NULL;
             DELETE FROM shape WHERE copy_id IN (SELECT c.id FROM nif_copy c JOIN pending_derived d
               ON c.path_id = d.path_id AND c.origin_id = d.origin_id);
             DELETE FROM tex_raw WHERE copy_id IN (SELECT c.id FROM nif_copy c JOIN pending_derived d
               ON c.path_id = d.path_id AND c.origin_id = d.origin_id);
             INSERT INTO shape(copy_id, block, name, kind, shader_kind, shader_type, slsf1, slsf2, texset_id,
                 alpha_flags, alpha_threshold, params, skinned, vertex_desc, num_vertices, num_triangles, index3d)
               SELECT c.id, s.block, s.name, s.kind, s.shader_kind, s.shader_type, s.slsf1, s.slsf2, s.texset_id,
                 s.alpha_flags, s.alpha_threshold, s.params, s.skinned, s.vertex_desc, s.num_vertices, s.num_triangles,
                 s.index3d
               FROM pending_shape s JOIN pending_derived d ON d.pid = s.pid
               JOIN nif_copy c ON c.path_id = d.path_id AND c.origin_id = d.origin_id;
             INSERT INTO tex_raw(copy_id, block, slot, raw, flags)
               SELECT c.id, r.block, r.slot, r.raw, r.flags
               FROM pending_tex_raw r JOIN pending_derived d ON d.pid = r.pid
               JOIN nif_copy c ON c.path_id = d.path_id AND c.origin_id = d.origin_id;
             DELETE FROM pending_tex_raw;
             DELETE FROM pending_shape;
             DELETE FROM pending_derived;",
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Tainted run: drop the staged derived copies and keep the previous rows.
    pub fn discard_pending(&mut self) -> Result<(), ScanError> {
        self.conn.execute_batch(
            "DELETE FROM pending_tex_raw; DELETE FROM pending_shape; DELETE FROM pending_derived;",
        )?;
        Ok(())
    }

    /// Writes one copy directly (outside a scan chunk) and returns its id.
    #[cfg(feature = "test-hooks")]
    pub fn upsert_copy(
        &mut self,
        path: &str,
        origin_id: i64,
        size: u64,
        mtime: i64,
        result: CopyResult,
    ) -> Result<i64, ScanError> {
        let tx = self.conn.transaction()?;
        let it = ChunkItem {
            path_id: intern_path(&tx, &mut self.intern, path)?,
            origin_id,
            size,
            mtime,
            derived: false,
            result,
        };
        let id = upsert_copy_row(&tx, &mut self.intern, &it)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn copy_ids(&self) -> Result<HashMap<(i64, i64), i64>, ScanError> {
        let mut st = self
            .conn
            .prepare("SELECT path_id, origin_id, id FROM nif_copy")?;
        let rows = st.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Replaces both winner tables: `game` path_id → (copy_id, n_copies), `source` path_id → copy_id.
    pub fn set_winners(
        &mut self,
        game: &HashMap<i64, (i64, u32)>,
        source: &HashMap<i64, i64>,
    ) -> Result<(), ScanError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch("DELETE FROM nif_winner; DELETE FROM nif_winner_src;")?;
        {
            let mut g = tx.prepare("INSERT INTO nif_winner VALUES (?1,?2,?3)")?;
            for (p, (c, n)) in game {
                g.execute(params![p, c, n])?;
            }
            let mut s = tx.prepare("INSERT INTO nif_winner_src VALUES (?1,?2)")?;
            for (p, c) in source {
                s.execute(params![p, c])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Replaces `tex_winner`: path_id -> (origin_id, n_copies).
    pub fn set_textures(&mut self, winners: &HashMap<i64, (i64, u32)>) -> Result<(), ScanError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch("DELETE FROM tex_winner;")?;
        {
            let mut w = tx.prepare("INSERT INTO tex_winner VALUES (?1,?2,?3)")?;
            for (p, (o, n)) in winners {
                w.execute(params![p, o, n])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The origin supplying the texture the game loads for `norm` (canonical path), or Missing.
    pub fn resolve_texture(&self, norm: &str) -> Result<TexResolution, ScanError> {
        Ok(self
            .conn
            .query_row(
                "SELECT o.name, w.n_copies FROM tex_winner w JOIN path p ON p.id = w.path_id
                 JOIN origin o ON o.id = w.origin_id WHERE p.p = ?1 AND o.enabled = 1",
                [norm],
                |r| {
                    Ok(TexResolution::Found {
                        origin: r.get(0)?,
                        n_copies: r.get(1)?,
                    })
                },
            )
            .optional()?
            .unwrap_or(TexResolution::Missing))
    }

    /// Where the game's copy of texture `norm` lives: (origin kind, origin root). A BSA origin's root is the
    /// archive file; any other root is a folder holding `norm` as a loose file.
    pub fn texture_location(&self, norm: &str) -> Result<Option<(i32, String)>, ScanError> {
        Ok(self
            .conn
            .query_row(
                "SELECT o.kind, o.root FROM tex_winner w JOIN path p ON p.id = w.path_id
                 JOIN origin o ON o.id = w.origin_id WHERE p.p = ?1 AND o.enabled = 1",
                [norm],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// SQLite's `PRAGMA data_version` on this connection: it changes when another connection commits a write (a scan,
    /// an origin disabled elsewhere), never for this connection's own writes. A cache of store answers is valid while
    /// it holds (Note IX).
    pub fn data_version(&self) -> Result<i64, ScanError> {
        Ok(self
            .conn
            .query_row("PRAGMA data_version", [], |r| r.get(0))?)
    }

    /// A NIF copy's (canonical path, origin kind, origin root, LE mesh), for reading its bytes (see
    /// [`Store::texture_location`] for the root).
    pub fn copy_location(
        &self,
        copy_id: i64,
    ) -> Result<Option<(String, i32, String, bool)>, ScanError> {
        Ok(self
            .conn
            .query_row(
                "SELECT p.p, o.kind, o.root, c.le_mesh FROM nif_copy c JOIN path p ON p.id = c.path_id
                 JOIN origin o ON o.id = c.origin_id WHERE c.id = ?1",
                [copy_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?)
    }

    /// Every enabled copy of NIF `path` (canonical): loose ones by priority (highest first), then BSAs by priority.
    pub fn copies_of_path(&self, path: &str) -> Result<Vec<PathCopy>, ScanError> {
        let mut st = self.conn.prepare(&format!(
            "SELECT c.id, o.name, o.kind, o.root, o.priority, c.is_derived
             FROM path p JOIN nif_copy c ON c.path_id = p.id JOIN origin o ON o.id = c.origin_id AND o.enabled = 1
             WHERE p.p = ?1 ORDER BY o.kind = {KIND_BSA}, o.priority DESC, c.id"
        ))?;
        let v = st
            .query_map([path], |r| {
                Ok(PathCopy {
                    copy_id: r.get(0)?,
                    origin: r.get(1)?,
                    kind: r.get(2)?,
                    root: r.get(3)?,
                    priority: r.get(4)?,
                    derived: r.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Game-winning texture paths that contain `filter` (ASCII case-insensitive, `\` read as `/`, no wildcards),
    /// sorted, at most `limit`.
    pub fn texture_paths(&self, filter: &str, limit: usize) -> Result<Vec<String>, ScanError> {
        let pattern = format!(
            "%{}%",
            like_escape(&filter.replace('\\', "/").to_ascii_lowercase())
        );
        let mut st = self.conn.prepare(
            "SELECT p.p FROM tex_winner w JOIN path p ON p.id = w.path_id
             JOIN origin o ON o.id = w.origin_id AND o.enabled = 1
             WHERE p.p LIKE ?1 ESCAPE '\\' ORDER BY p.p LIMIT ?2",
        )?;
        let v = st
            .query_map(params![pattern, limit as i64], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Writes the derived-layer columns for every copy, in one transaction.
    pub fn set_derived(&mut self, rows: &[DeriveRow]) -> Result<(), ScanError> {
        let tx = self.conn.transaction()?;
        {
            let mut u = tx.prepare(
                "UPDATE nif_copy SET is_derived = ?2, source_copy_id = ?3 WHERE id = ?1",
            )?;
            for r in rows {
                u.execute(params![r.copy_id, r.is_derived, r.source_copy_id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Deletes the copies (with their shape and raw rows) of origins enabled in this run that are not in `seen`.
    /// Copies of origins outside this run (disabled mods, another source) are kept as cache.
    pub fn delete_unseen(&mut self, seen: &HashSet<i64>) -> Result<usize, ScanError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS seen_copy (id INTEGER PRIMARY KEY); DELETE FROM seen_copy;
             CREATE TEMP TABLE IF NOT EXISTS gone_copy (id INTEGER PRIMARY KEY); DELETE FROM gone_copy;",
        )?;
        {
            let mut ins = tx.prepare("INSERT OR IGNORE INTO seen_copy VALUES (?1)")?;
            for id in seen {
                ins.execute([id])?;
            }
        }
        let n = tx.execute(
            "INSERT INTO gone_copy SELECT c.id FROM nif_copy c JOIN origin o ON o.id = c.origin_id
             WHERE o.enabled = 1 AND c.id NOT IN (SELECT id FROM seen_copy)",
            [],
        )?;
        tx.execute_batch(
            "DELETE FROM shape WHERE copy_id IN (SELECT id FROM gone_copy);
             DELETE FROM tex_raw WHERE copy_id IN (SELECT id FROM gone_copy);
             DELETE FROM nif_copy WHERE id IN (SELECT id FROM gone_copy);
             DELETE FROM seen_copy; DELETE FROM gone_copy;",
        )?;
        // Audit 2026-10-15 item 17: texsets no shape (live or staged) uses, with their tex_use rows. The interner
        // may hold dropped ids, so it forgets all of them. Orphan `path` rows stay (shortcut: bounded by distinct
        // paths ever seen; drop them if the store size ever matters).
        tx.execute_batch(
            "DELETE FROM tex_use WHERE texset_id NOT IN
               (SELECT texset_id FROM shape WHERE texset_id IS NOT NULL
                UNION SELECT texset_id FROM pending_shape WHERE texset_id IS NOT NULL);
             DELETE FROM texset WHERE id NOT IN
               (SELECT texset_id FROM shape WHERE texset_id IS NOT NULL
                UNION SELECT texset_id FROM pending_shape WHERE texset_id IS NOT NULL);",
        )?;
        if let Some(i) = &mut self.intern {
            i.texsets.clear();
        }
        tx.commit()?;
        Ok(n)
    }

    /// Origins of the latest run: loose ones by priority (highest first), then BSAs by game rank.
    pub fn mods(&self) -> Result<Vec<ModRow>, ScanError> {
        let mut st = self.conn.prepare(
            "SELECT id, name, kind, priority, derived_by IS NOT NULL,
                    (SELECT count(*) FROM nif_copy c WHERE c.origin_id = origin.id)
             FROM origin WHERE enabled = 1
             ORDER BY kind = 4, priority DESC, id",
        )?;
        let v = st
            .query_map([], |r| {
                Ok(ModRow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    priority: r.get(3)?,
                    derived: r.get(4)?,
                    nifs: r.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// NIF copies of `origin_id`, by path. Empty when the origin is not part of the latest run.
    pub fn nifs_of(&self, origin_id: i64) -> Result<Vec<NifRow>, ScanError> {
        let mut st = self
            .conn
            .prepare(&format!("{NIF_ROWS} WHERE c.origin_id = ?1 ORDER BY p.p"))?;
        let v = st
            .query_map([origin_id], |r| nif_row(r).map(|(n, _)| n))?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// The game-winning copy of every mesh path of the latest run, by path, with its origin's name (Note GC).
    pub fn winners(&self) -> Result<Vec<(NifRow, String)>, ScanError> {
        self.nif_rows("w.copy_id = c.id ORDER BY p.p")
    }

    /// Every copy that does not win its path, by path then origin name, each with its own origin's name (Note GC).
    pub fn losers(&self) -> Result<Vec<(NifRow, String)>, ScanError> {
        self.nif_rows("w.copy_id <> c.id ORDER BY p.p, co.name")
    }

    fn nif_rows(&self, tail: &str) -> Result<Vec<(NifRow, String)>, ScanError> {
        let mut st = self.conn.prepare(&format!("{NIF_ROWS} WHERE {tail}"))?;
        let v = st.query_map([], nif_row)?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Shape rows of one copy, by block, with slot paths, raw slot strings and geometry facts.
    pub fn shapes_of(&self, copy_id: i64) -> Result<Vec<ShapeView>, ScanError> {
        let mut st = self.conn.prepare(
            "SELECT s.block, s.name, s.kind, s.shader_kind, s.shader_type, s.slsf1, s.slsf2,
                    s.alpha_flags, s.alpha_threshold, s.params,
                    s.skinned, s.vertex_desc, s.num_vertices, s.num_triangles, s.index3d,
                    t.n, t.t0, t.t1, t.t2, t.t3, t.t4, t.t5, t.t6, t.t7, t.t8
             FROM shape s LEFT JOIN texset t ON t.id = s.texset_id
             WHERE s.copy_id = ?1 ORDER BY s.block",
        )?;
        const T: usize = 15;
        let mut names = HashSet::new();
        let rows: Vec<(ShapeView, Vec<Option<i64>>)> = st
            .query_map([copy_id], |r| {
                let n: Option<i64> = r.get(T)?;
                let mut ids = vec![];
                for i in 0..n.unwrap_or(0).clamp(0, MAX_SLOTS as i64) as usize {
                    ids.push(r.get::<_, Option<i64>>(T + 1 + i)?);
                }
                Ok((
                    ShapeView {
                        block: r.get::<_, i64>(0)? as u32,
                        name: interned(r, 1, &mut names)?,
                        kind: r.get(2)?,
                        shader_kind: r.get(3)?,
                        shader_type: r.get::<_, Option<i64>>(4)?.map(|x| x as u32),
                        slsf1: r.get::<_, Option<i64>>(5)?.map(|x| x as u32),
                        slsf2: r.get::<_, Option<i64>>(6)?.map(|x| x as u32),
                        textures: vec![],
                        raw: vec![],
                        alpha_flags: r.get::<_, Option<i64>>(7)?.map(|x| x as u16),
                        alpha_threshold: r.get::<_, Option<i64>>(8)?.map(|x| x as u8),
                        params: r.get(9)?,
                        skinned: r.get(10)?,
                        vertex_desc: r.get::<_, Option<i64>>(11)?.map(|x| x as u64),
                        num_vertices: r.get::<_, Option<i64>>(12)?.map(|x| x as u32),
                        num_triangles: r.get::<_, Option<i64>>(13)?.map(|x| x as u32),
                        index3d: r.get::<_, Option<i64>>(14)?.map(|x| x as u32),
                    },
                    ids,
                ))
            })?
            .collect::<Result<_, _>>()?;
        let mut raws: HashMap<(u32, usize), RawSlot> = HashMap::new();
        {
            let mut rq = self
                .conn
                .prepare("SELECT block, slot, raw, flags FROM tex_raw WHERE copy_id = ?1")?;
            let it = rq.query_map([copy_id], |r| {
                Ok((
                    (r.get::<_, i64>(0)? as u32, r.get::<_, i64>(1)? as usize),
                    RawSlot {
                        raw: r.get(2)?,
                        flags: PathFlags::from_bits(r.get::<_, i64>(3)? as u8),
                    },
                ))
            })?;
            for x in it {
                let (k, v) = x?;
                raws.insert(k, v);
            }
        }
        let mut pq = self.conn.prepare("SELECT p FROM path WHERE id = ?1")?;
        let mut out = vec![];
        for (mut v, ids) in rows {
            for (slot, id) in ids.into_iter().enumerate() {
                v.textures.push(match id {
                    Some(id) => pq.query_row([id], |r| r.get(0)).optional()?,
                    None => None,
                });
                v.raw.push(raws.remove(&(v.block, slot)));
            }
            out.push(v);
        }
        Ok(out)
    }

    /// Every (NIF path, slot, shader_kind) whose shapes use texture `norm`, across the copies of the latest run's
    /// origins. `shader_kind` (1 lighting, 2 effect) gives the slot its meaning: lighting slots are texture-set
    /// slots 0-8; effect slots are 0 = source, 1 = greyscale. A texset row is only a path tuple and may be shared
    /// by a lighting and an effect shape with the same paths; the meaning always comes from the using shape.
    pub fn users_of_texture(&self, norm: &str) -> Result<Vec<(String, u32, i32)>, ScanError> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT np.p, tu.slot, s.shader_kind FROM path tp
             JOIN tex_use tu ON tu.tex_path_id = tp.id
             JOIN shape s ON s.texset_id = tu.texset_id
             JOIN nif_copy c ON c.id = s.copy_id
             JOIN origin o ON o.id = c.origin_id AND o.enabled = 1
             JOIN path np ON np.id = c.path_id
             WHERE tp.p = ?1 ORDER BY np.p, tu.slot, s.shader_kind",
        )?;
        let v = st
            .query_map([norm], |r| {
                Ok((r.get(0)?, r.get::<_, i64>(1)? as u32, r.get(2)?))
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// The clamp evidence of texture `tex` (a game path as `path.p` holds it, e.g. `textures/foo/bar.dds`), `None`
    /// when no counted shape gives a mode 0-3 for it (Note IT1). Counted: non-derived copies of enabled origins; a
    /// lighting shape using `tex` in any texture-set slot (TruePBR included); an effect shape using it as the
    /// source (slot 0) only. The result is whether every counted shape's mode agrees on each axis. A NULL or
    /// unparsable `params`, a non-integer mode or a mode outside 0-3 is no evidence for that shape.
    /// `tex` is folded as `path.p` is stored (Note BF1): `\` as `/`, ASCII-only lower case.
    pub fn clamp_evidence(&self, tex: &str) -> Result<Option<ClampEvidence>, ScanError> {
        let key = fold_key(tex);
        let mut st = self.conn.prepare(&clamp_sql("tp.p = ?1"))?;
        let modes = st
            .query_map([&key], |r| r.get(0))?
            .collect::<Result<Vec<i64>, _>>()?;
        Ok(clamp_of(&modes))
    }

    /// [`Self::clamp_evidence`] for a list in one read: the keys go in as one JSON array. The map is keyed by the
    /// folded keys (Note BF1); a texture with no evidence is absent.
    pub fn clamp_evidence_many(
        &self,
        texs: &[&str],
    ) -> Result<HashMap<String, ClampEvidence>, ScanError> {
        if texs.is_empty() {
            return Ok(HashMap::new());
        }
        let keys: Vec<String> = texs.iter().map(|t| fold_key(t)).collect();
        let list = serde_json::Value::from(keys).to_string();
        let mut st = self
            .conn
            .prepare(&clamp_sql("tp.p IN (SELECT value FROM json_each(?1))"))?;
        let mut by: HashMap<String, Vec<i64>> = HashMap::new();
        let mut rows = st.query([&list])?;
        while let Some(r) = rows.next()? {
            by.entry(r.get(1)?).or_default().push(r.get(0)?);
        }
        Ok(by
            .into_iter()
            .filter_map(|(p, v)| clamp_of(&v).map(|e| (p, e)))
            .collect())
    }

    /// Every texture path (canonical) that [`Self::winning_shapes_of_texture`] would find a shape for: the texture
    /// is in a lighting slot or is an effect source, on a game-winning copy of an enabled origin. `sdc uv` matches
    /// its pattern against these.
    pub fn used_texture_paths(&self) -> Result<Vec<String>, ScanError> {
        let mut st = self.conn.prepare(&format!(
            "SELECT DISTINCT tp.p {WINNING_SHAPES} ORDER BY tp.p"
        ))?;
        let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// The shapes of game-winning NIFs that use texture `norm` (canonical) in any lighting slot, or as an effect
    /// shape's source (slot 0): (copy to read, canonical NIF path, block). A derived winner is read on its source
    /// copy, as [`Self::nifs_using_canonical_texture`] does. Read the copy's bytes with [`Self::copy_location`].
    pub fn winning_shapes_of_texture(
        &self,
        norm: &str,
    ) -> Result<Vec<(i64, String, u32)>, ScanError> {
        let mut st = self.conn.prepare(&format!(
            "SELECT DISTINCT c.id, np.p, s.block {WINNING_SHAPES} AND tp.p = ?1 ORDER BY np.p, s.block"
        ))?;
        let v = st
            .query_map([norm], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u32))
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Lighting shapes of game-winning NIFs whose slot matches `key` (spec §2.4), best first: non-skinned, fewest
    /// shapes in the NIF, then path and block. At most `limit` rows. A derived winner is matched on its source
    /// copy's shapes. `Suffix`/`Contains` cannot use the path index (a scan of `path`); the caller runs this off the
    /// UI thread.
    pub fn nifs_using_texture(
        &self,
        key: &TexKey,
        limit: usize,
    ) -> Result<Vec<MatchRow>, ScanError> {
        if limit == 0 {
            return Ok(vec![]);
        }
        let Some(q) = tex_query(key, EFF) else {
            return Ok(vec![]);
        };
        self.match_rows(q, limit)
    }

    /// [`Self::nifs_using_texture`] for the shapes whose slot resolves to the file `path` (any spelling; canonical
    /// form as [`nif::path::canon_texture`] gives it), whatever raw string the NIF stores: `Data\Textures\a.dds`,
    /// `a.dds` and `textures\a.dds` all match `textures/a.dds`. Looked up through the `path.p` index, so it is
    /// cheap on any scan size.
    pub fn nifs_using_canonical_texture(
        &self,
        slot: u32,
        path: &str,
        limit: usize,
    ) -> Result<Vec<MatchRow>, ScanError> {
        let norm = nif::path::canon_texture(path.as_bytes()).norm;
        if limit == 0 || norm.is_empty() {
            return Ok(vec![]);
        }
        self.match_rows(
            (slot, CANONICAL.into(), norm, Box::new(|_: &str| true)),
            limit,
        )
    }

    /// `EXPLAIN QUERY PLAN` detail lines of [`Self::nifs_using_canonical_texture`]'s query (tests check the index).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn canonical_query_plan(&self) -> Result<Vec<String>, ScanError> {
        let mut st = self
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {}", match_sql(CANONICAL)))?;
        let v = st
            .query_map(params![0i64, "textures/a.dds"], |r| r.get(3))?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// The shared body of the texture-user queries: rows for `slot` where `cond` holds on `?2`, post-filtered.
    fn match_rows(
        &self,
        (slot, cond, arg, check): TexQuery,
        limit: usize,
    ) -> Result<Vec<MatchRow>, ScanError> {
        let sql = match_sql(&cond);
        let mut st = self.conn.prepare(&sql)?;
        let mut rows = st.query(params![slot as i64, arg])?;
        let mut out = vec![];
        let mut names = HashSet::new();
        while let Some(r) = rows.next()? {
            let tex: String = r.get(9)?;
            if !check(&tex) {
                continue;
            }
            out.push(MatchRow {
                copy_id: r.get(0)?,
                nif_path: r.get(1)?,
                origin: r.get(2)?,
                shape_block: r.get::<_, i64>(3)? as u32,
                shape_name: interned(r, 4, &mut names)?,
                le_mesh: r.get(5)?,
                skinned: r.get(6)?,
                derived: r.get(7)?,
                load_copy_id: r.get(8)?,
            });
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    /// The slot-0 source lighting shapes of texture `tex` (a game path as `path.p` holds it): shapes using it in
    /// slot 0 of a lighting shader, in non-derived copies of enabled origins, TruePBR shapes (SLSF2 bit 23) left
    /// out (Note IU; DECISIONS S-shader-10, Note U5). One row per shape and copy, in the store's order.
    pub fn slot0_source_shapes(&self, tex: &str) -> Result<Vec<Slot0Shape>, ScanError> {
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT c.path_id, s.block, s.shader_type, s.alpha_flags, s.alpha_threshold, ifnull(s.slsf2, 0) {SLOT0_SOURCE_SHAPES}"
        ))?;
        let v = st
            .query_map([tex], |r| {
                Ok(Slot0Shape {
                    nif_path_id: r.get(0)?,
                    block: r.get(1)?,
                    shader_type: r.get(2)?,
                    alpha_flags: r.get(3)?,
                    alpha_threshold: r.get(4)?,
                    slsf2: r.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// The (kind, root) of every enabled origin of kind mod (1) or overwrite (2), in the store's order (Note IU).
    pub fn enabled_scan_roots(&self) -> Result<Vec<(i32, String)>, ScanError> {
        let mut st = self
            .conn
            .prepare("SELECT kind, root FROM origin WHERE enabled = 1 AND kind IN (1, 2)")?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// The game-winning copy (`nif_winner`) of the path of copy `copy_id`, `None` when the copy or a winner is
    /// missing (Note IU).
    pub fn winner_copy_of(&self, copy_id: i64) -> Result<Option<i64>, ScanError> {
        Ok(self
            .conn
            .query_row(
                "SELECT w.copy_id FROM nif_copy c JOIN nif_winner w ON w.path_id = c.path_id WHERE c.id = ?1",
                [copy_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The source copy (`nif_copy.source_copy_id`) of derived copy `copy_id`, `None` when the copy is missing or
    /// has none (Note IU).
    pub fn source_copy_of(&self, copy_id: i64) -> Result<Option<i64>, ScanError> {
        Ok(self
            .conn
            .query_row(
                "SELECT source_copy_id FROM nif_copy WHERE id = ?1",
                [copy_id],
                |r| r.get::<_, Option<i64>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Every shape row of every copy of enabled origins whose texture set holds `tex` in any slot, with the origin
    /// of the path's winning copy (Note IU). Copies of derived and TruePBR shapes are included: the caller decides
    /// which rows count.
    pub fn texture_use_rows(&self, tex: &str) -> Result<Vec<TextureUseRow>, ScanError> {
        let mut st = self.conn.prepare(
            "SELECT np.p, o.name, o.kind, o.priority, tu.slot, s.shader_kind, ifnull(s.slsf2, 0), c.is_derived,
                    s.alpha_flags, s.alpha_threshold, c.id, s.block, s.name, w.copy_id, wo.name, wo.root
             FROM path tp
             JOIN tex_use tu ON tu.tex_path_id = tp.id
             JOIN shape s ON s.texset_id = tu.texset_id
             JOIN nif_copy c ON c.id = s.copy_id
             JOIN origin o ON o.id = c.origin_id AND o.enabled = 1
             JOIN path np ON np.id = c.path_id
             LEFT JOIN nif_winner w ON w.path_id = c.path_id
             LEFT JOIN nif_copy wc ON wc.id = w.copy_id
             LEFT JOIN origin wo ON wo.id = wc.origin_id
             WHERE tp.p = ?1",
        )?;
        let v = st
            .query_map([tex], |r| {
                Ok(TextureUseRow {
                    nif: r.get(0)?,
                    origin_name: r.get(1)?,
                    origin_kind: r.get(2)?,
                    origin_priority: r.get(3)?,
                    slot: r.get(4)?,
                    shader_kind: r.get(5)?,
                    slsf2: r.get(6)?,
                    derived: r.get(7)?,
                    alpha_flags: r.get(8)?,
                    alpha_threshold: r.get(9)?,
                    copy_id: r.get(10)?,
                    block: r.get(11)?,
                    shape_name: r.get(12)?,
                    winner_copy_id: r.get(13)?,
                    winner_origin_name: r.get(14)?,
                    winner_origin_root: r.get(15)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Note IU (Note AN): the textures that live lighting texture sets whose slot 0 is `tex` hold in slot `n`
    /// (1-based, 1-9), distinct, sorted, at most eight. A live set is used by a lighting shape of a non-derived
    /// copy of an enabled origin. `n` outside 1-9 gives no rows and no query.
    pub fn slot_textures(&self, tex: &str, n: u8) -> Result<Vec<String>, ScanError> {
        if !(1..=9).contains(&n) {
            return Ok(vec![]);
        }
        let mut st = self.conn.prepare(&format!(
            "SELECT DISTINCT p2.p FROM path tp
         JOIN tex_use tu ON tu.tex_path_id = tp.id AND tu.slot = 0
         JOIN texset ts ON ts.id = tu.texset_id
         JOIN path p2 ON p2.id = ts.t{}
         WHERE tp.p = ?1 AND {LIVE_LIGHTING_TEXSET} ORDER BY p2.p LIMIT 8",
            n - 1
        ))?;
        let v = st
            .query_map([tex], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// The distinct (texture path, texture-set slot) of live lighting texture sets, slots below 16 (Note IU). Live:
    /// used by a lighting shape of a non-derived copy of an enabled origin, so an effect shape's greyscale does not
    /// count (trace-debug #42).
    pub fn live_lighting_slots(&self) -> Result<Vec<(String, i64)>, ScanError> {
        self.path_slot_rows(&format!(
            "SELECT DISTINCT p.p, tu.slot FROM tex_use tu JOIN path p ON p.id = tu.tex_path_id \
             JOIN texset ts ON ts.id = tu.texset_id WHERE tu.slot < 16 AND {LIVE_LIGHTING_TEXSET}"
        ))
    }

    /// The distinct (texture path, raw `TX0n` index, Note HG1) of the slots of winning TXSTs whose owner is loaded
    /// (`owner_ok = 1`), as `txsts_matching` reads them (Notes IU, HC6).
    pub fn winning_txst_slots(&self) -> Result<Vec<(String, i64)>, ScanError> {
        self.path_slot_rows(
            "SELECT DISTINCT p.p, ts.slot FROM txst_slot ts JOIN path p ON p.id = ts.path_id \
             JOIN rec_winner w ON w.formid = ts.formid AND w.plugin_id = ts.plugin_id \
             JOIN rec r ON r.plugin_id = ts.plugin_id AND r.local = ts.local AND r.owner_ok = 1",
        )
    }

    /// For each diffuse (slot 0) of a live lighting texture set: its path and the bit mask of the other slots 1-7
    /// the set fills (bit N for slot N) (Note IU).
    pub fn live_lighting_supplies(&self) -> Result<Vec<(String, i64)>, ScanError> {
        self.path_slot_rows(&format!(
            "SELECT d.p, (ts.t1 IS NOT NULL) * 2 + (ts.t2 IS NOT NULL) * 4 + (ts.t3 IS NOT NULL) * 8 \
             + (ts.t4 IS NOT NULL) * 16 + (ts.t5 IS NOT NULL) * 32 + (ts.t6 IS NOT NULL) * 64 \
             + (ts.t7 IS NOT NULL) * 128 FROM texset ts JOIN path d ON d.id = ts.t0 WHERE {LIVE_LIGHTING_TEXSET}"
        ))
    }

    /// For each diffuse (raw index 0) of a winning TXST whose owner is loaded: its path and the raw `TX0n` index
    /// (1-7) of each other slot of the same record (Notes IU, HC6).
    pub fn winning_txst_supplies(&self) -> Result<Vec<(String, i64)>, ScanError> {
        self.path_slot_rows(
            "SELECT d.p, o.slot FROM txst_slot d0 JOIN path d ON d.id = d0.path_id \
             JOIN rec_winner w ON w.formid = d0.formid AND w.plugin_id = d0.plugin_id \
             JOIN rec r ON r.plugin_id = d0.plugin_id AND r.local = d0.local AND r.owner_ok = 1 \
             JOIN txst_slot o ON o.plugin_id = d0.plugin_id AND o.local = d0.local \
             WHERE d0.slot = 0 AND o.slot BETWEEN 1 AND 7",
        )
    }

    /// The path of every game-winning NIF (`nif_winner`), in the store's order (Note IU).
    pub fn winning_nif_paths(&self) -> Result<Vec<String>, ScanError> {
        let mut st = self
            .conn
            .prepare("SELECT p.p FROM nif_winner w JOIN path p ON p.id = w.path_id")?;
        let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Every slot of every winning TXST (`rec_winner`, `owner_ok = 1`) that names a path, ordered by EDID
    /// (NOCASE), plugin, local FormID and slot (Note IU).
    pub fn winning_txst_records(&self) -> Result<Vec<TxstSlotRow>, ScanError> {
        let mut st = self.conn.prepare(
            "SELECT r.plugin_id, r.local, r.edid, pl.name, pl.masters_json, p.p, ts.slot FROM rec r \
             JOIN rec_winner w ON w.formid = r.formid AND w.plugin_id = r.plugin_id \
             JOIN plugin pl ON pl.id = r.plugin_id \
             JOIN txst_slot ts ON ts.plugin_id = r.plugin_id AND ts.local = r.local \
             JOIN path p ON p.id = ts.path_id \
             WHERE r.sig = 'TXST' AND r.owner_ok = 1 \
             ORDER BY r.edid COLLATE NOCASE, r.plugin_id, r.local, ts.slot",
        )?;
        let v = st
            .query_map([], |r| {
                Ok(TxstSlotRow {
                    plugin_id: r.get(0)?,
                    local: r.get(1)?,
                    edid: r.get(2)?,
                    winner_plugin: r.get(3)?,
                    masters_json: r.get(4)?,
                    path: r.get(5)?,
                    slot: r.get(6)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// A query of (path, number) rows with no parameters.
    fn path_slot_rows(&self, sql: &str) -> Result<Vec<(String, i64)>, ScanError> {
        let mut st = self.conn.prepare(sql)?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Raw connection for tests and fixtures; product code reads through the typed queries (Note IU).
    pub fn conn(&self) -> &Connection {
        &self.conn
    }
}

/// Text column `i` as a name shared with every equal name in `names`, which lives for one reader call: a NIF
/// that names one long string on many shapes reads back as one copy (Note GA1).
fn interned(
    r: &rusqlite::Row,
    i: usize,
    names: &mut HashSet<Arc<str>>,
) -> rusqlite::Result<Option<Arc<str>>> {
    let s = r.get_ref(i)?.as_str_or_null().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(s.map(|s| match names.get(s) {
        Some(a) => a.clone(),
        None => {
            let a: Arc<str> = s.into();
            names.insert(a.clone());
            a
        }
    }))
}

/// The slot string PGPatcher sees: the raw one when `tex_raw` keeps it, else the canonical path; lower case, `/`.
const EFF: &str = "lower(replace(coalesce(tr.raw, tp.p), char(92), '/'))";
/// [`Store::nifs_using_canonical_texture`]'s condition: the canonical slot path itself (indexed).
const CANONICAL: &str = "tp.p = ?2";

/// The query behind [`Store::nifs_using_texture`]: lighting shapes of the latest winners (a derived winner on its
/// source copy) whose `slot` meets `cond` (argument `?2`); column 9 is the effective slot string.
fn match_sql(cond: &str) -> String {
    let eff = EFF;
    format!(
            "SELECT wc.id, np.p, co.name, s.block, s.name, c.le_mesh, s.skinned, wc.is_derived, c.id, {eff},
                    (SELECT count(*) FROM shape s2 WHERE s2.copy_id = c.id) AS n_shapes
             FROM path tp
             JOIN tex_use tu ON tu.tex_path_id = tp.id AND tu.slot = ?1
             JOIN shape s ON s.texset_id = tu.texset_id AND s.shader_kind = 1
             JOIN nif_copy c ON c.id = s.copy_id
             LEFT JOIN tex_raw tr ON tr.copy_id = c.id AND tr.block = s.block AND tr.slot = ?1
             JOIN origin co ON co.id = c.origin_id AND co.enabled = 1
             JOIN nif_winner w ON w.path_id = c.path_id
             JOIN nif_copy wc ON wc.id = w.copy_id
             JOIN origin wo ON wo.id = wc.origin_id AND wo.enabled = 1
             LEFT JOIN nif_winner_src ws ON ws.path_id = c.path_id
             JOIN path np ON np.id = c.path_id
             WHERE {cond}
               AND c.id = CASE WHEN wc.is_derived = 1 THEN coalesce(ws.copy_id, wc.source_copy_id, wc.id)
                               ELSE wc.id END
             ORDER BY s.skinned, n_shapes, np.p, s.block"
    )
}

/// Columns and joins shared by `nifs_of`, `winners` and `losers`; each adds its own WHERE and ORDER BY.
const NIF_ROWS: &str = "SELECT c.id, p.p, c.is_derived, c.le_mesh, c.problem,
        w.copy_id, w.n_copies, wc.is_derived, wc.source_copy_id, wo.name,
        ws.copy_id, so.name, co.name
 FROM nif_copy c JOIN path p ON p.id = c.path_id
 JOIN origin co ON co.id = c.origin_id AND co.enabled = 1
 LEFT JOIN nif_winner w ON w.path_id = c.path_id
 LEFT JOIN nif_copy wc ON wc.id = w.copy_id
 LEFT JOIN origin wo ON wo.id = wc.origin_id
 LEFT JOIN nif_winner_src ws ON ws.path_id = c.path_id
 LEFT JOIN nif_copy sc ON sc.id = ws.copy_id
 LEFT JOIN origin so ON so.id = sc.origin_id";

/// One `NIF_ROWS` row and the name of the origin that holds the copy.
fn nif_row(r: &rusqlite::Row) -> rusqlite::Result<(NifRow, String)> {
    let id: i64 = r.get(0)?;
    let derived: bool = r.get(2)?;
    let win: Option<i64> = r.get(5)?;
    let n: Option<i64> = r.get(6)?;
    let win_derived: Option<bool> = r.get(7)?;
    let win_source: Option<i64> = r.get(8)?;
    let win_origin: Option<String> = r.get(9)?;
    let src: Option<i64> = r.get(10)?;
    let src_origin: Option<String> = r.get(11)?;
    let wins = win == Some(id);
    let patched_in_game = !wins && win_derived == Some(true) && win_source == Some(id);
    let overridden_by = if wins {
        None
    } else if derived {
        win_origin
    } else if src.is_some() && src != Some(id) {
        src_origin
    } else {
        None
    };
    let row = NifRow {
        copy_id: id,
        path: r.get(1)?,
        wins,
        overridden_by,
        n_copies: n.unwrap_or(0) as u32,
        derived,
        le_mesh: r.get(3)?,
        problem: r.get(4)?,
        patched_in_game,
    };
    Ok((row, r.get(12)?))
}

#[cfg(test)]
mod known_schema_tests {
    use super::*;

    /// A schema bump that forgot `KNOWN_SCHEMAS` would make every store without the id (3.2.0 and earlier) Foreign.
    #[test]
    fn the_current_schema_is_known() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        let want = KNOWN_SCHEMAS
            .iter()
            .find(|(v, _)| *v == SCHEMA_VERSION)
            .map(|(_, t)| *t);
        assert_eq!(Some(table_list(&c).unwrap().as_str()), want);
    }

    #[test]
    fn a_known_table_list_with_one_column_less_is_not_ours() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        assert!(is_ours(&c).unwrap());
        c.execute_batch("ALTER TABLE tex_raw DROP COLUMN flags")
            .unwrap();
        assert!(!is_ours(&c).unwrap());
    }
}
