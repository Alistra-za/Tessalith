//! Whole-list reads of a scan: every winning texture, everything that names one, and what could not be read. Facts as
//! the files state them; what a texture or a mesh is, the caller judges (Note QK). Ask [`Store::scan_outcome`] first:
//! after anything but a finished scan, an absent row says nothing, and `Finished` is not a proof that none is missing
//! ([`ScanOutcome::Finished`]).
use crate::plugin_store::{swap_row, ShapeSwap, SWAP_JOINS};
use crate::plugins::NOT_FOUND;
use crate::store::{Store, KIND_BSA, PARSE_OK, PARSE_PARTIAL};
use crate::ScanError;
use rusqlite::{params, OptionalExtension};
use std::collections::HashMap;

/// A `.dds` the game loads, and where its winning copy lies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WinningTexture {
    /// Canonical: lower case, `/`; under `textures/` but for the one file [`Store::winning_textures`] names.
    pub path: String,
    /// The mod's name, `Data`, `overwrite`, or an archive's file name.
    pub origin: String,
    pub in_archive: bool,
    /// The archive file when `in_archive`, else the folder that holds `path` as a loose file.
    pub root: String,
    /// Copies of this path among the loose folders and archives of the scan.
    pub n_copies: u32,
}

/// One texture in one slot of one shape of a mesh the game loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureUse<'a> {
    pub texture: &'a str,
    /// Lighting (`shader_kind` 1): the texture-set slot 0-8 (0 diffuse, 1 normal, 2 glow / skin, 3 height, 4
    /// environment cube, 5 environment mask, 6 inner layer, 7 backlight / specular, 8 unused; the shader type and
    /// flags decide). Effect (`shader_kind` 2): 0 the source texture, 1 the greyscale palette.
    pub slot: u32,
    /// 1 `BSLightingShaderProperty`, 2 `BSEffectShaderProperty`.
    pub shader_kind: u8,
    /// Lighting only.
    pub shader_type: Option<u32>,
    pub slsf1: Option<u32>,
    pub slsf2: Option<u32>,
    /// `NiAlphaProperty`'s flags and threshold as stored; both `None` without one. The threshold means something only
    /// when the flags test alpha.
    pub alpha_flags: Option<u16>,
    pub alpha_threshold: Option<u8>,
    /// `meshes/…`.
    pub mesh: &'a str,
    /// The shape's block number in the mesh; names can repeat.
    pub shape_block: u32,
    pub shape_name: Option<&'a str>,
    /// The mesh is PGPatcher output.
    pub patched: bool,
    /// The mesh PGPatcher made this one from, when the scan found it. It differs from `mesh` for a duplicate under
    /// `meshes/_pgpatcher_dups/`.
    pub source_mesh: Option<&'a str>,
}

/// A texture a mesh names outside texture sets and effect shaders (sky shaders, `NiSourceTexture`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeshTexture {
    pub texture: String,
    /// The block type that names it.
    pub block_type: String,
    pub mesh: String,
}

/// A winning record that names a mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct MeshRecord {
    pub mesh: String,
    /// The record signature, e.g. `STAT`, `WEAP`, `ARMO`, `ARMA`, `HDPT`, `GRAS`.
    pub sig: String,
    /// Load-order FormID.
    pub formid: u32,
    pub edid: Option<String>,
    /// 0 `MODL`, 2-5 `MOD2`-`MOD5`, 6 `DMDL`. For `via_arma` rows it is the ARMA's slot.
    pub model_slot: u32,
    /// A head part's `PNAM` as stored (`None` for other records, and for a head part without one).
    pub part_type: Option<u32>,
    /// For an armour found through its armature: the ARMA's FormID. The armature has a row of its own too.
    pub via_arma: Option<u32>,
    /// The alternate textures of this model slot. `index` is the 3D index the game re-textures
    /// ([`crate::store::ShapeView::index3d`]), not a block number; `shape_name` is only what the record stores, and a
    /// skin texture ([`ShapeSwap::is_skin`]) has neither.
    pub swaps: Vec<ShapeSwap>,
}

/// A texture a winning record names itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordTexture {
    pub texture: String,
    pub sig: String,
    /// The subrecord, as four characters (WTHR's cloud layers are `00TX`, `10TX`, …). `TX00`..`TX07` for a TXST:
    /// note that `TX02` is the environment mask and `TX03` the glow map (`plugin_store::TX_TO_NIF`).
    pub subrecord: String,
    pub formid: u32,
    pub edid: Option<String>,
    /// A TXST's `DNAM` flags (1 no specular map, 2 facegen textures, 4 model-space normal map).
    pub txst_flags: Option<u16>,
}

/// A winning record that names a TXST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxstLink {
    pub txst_formid: u32,
    pub sig: String,
    /// `NAM0` / `NAM1` (an ARMA's male / female skin), `TNAM` (head part, landscape texture), `FTST` (an NPC's face).
    pub subrecord: String,
    pub formid: u32,
    pub edid: Option<String>,
    /// A head part's `PNAM`.
    pub part_type: Option<u32>,
}

/// A winning mesh whose textures are unknown (`partial` false) or may be incomplete (`partial` true).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadMesh {
    pub mesh: String,
    pub origin: String,
    pub partial: bool,
    pub problem: String,
}

/// How the last scan into a database ended ([`Store::scan_outcome`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanOutcome {
    /// No scan has run, or the database was just built or rebuilt.
    Never,
    /// A scan started and did not finish: still running, cancelled, failed, or PGPatcher ran during it.
    Unfinished,
    /// Finished, and the scan saw no gap. Not a proof that nothing is missing: it does not see a mod folder that
    /// vanishes or cannot be looked at, or is itself a link whose target is gone; read errors while it looks for
    /// archives, plugins, the skin detail file and PGPatcher's Diff (a lower copy then wins without a word); or
    /// PGPatcher starting after the meshes were parsed.
    Finished,
    /// Finished without these inputs: what they hold is missing, and a lower copy may show as the winner.
    Incomplete(Vec<Missing>),
    /// A finished scan of one folder, which has no plugins; with what it could not read.
    Folder(Vec<Missing>),
}

/// Something a finished scan should have read and did not. Files that were read with errors are not here: see
/// [`Store::unread_meshes`] and [`Store::plugin_errors`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub kind: MissingKind,
    /// The archive's or folder's path, or the plugin's name.
    pub name: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingKind {
    /// An archive that could not be opened.
    Archive,
    /// A folder (or a file in it) that could not be walked.
    Folder,
    /// A plugin the profile has active that was not found or not read. A plugin of the left-out folder is not listed.
    Plugin,
    /// A master of an active plugin that is not loaded: records that point into it are not resolved.
    Master,
}

const MISSING_KINDS: [MissingKind; 4] = [
    MissingKind::Archive,
    MissingKind::Folder,
    MissingKind::Plugin,
    MissingKind::Master,
];

const FINISHED: i64 = 1;
const FOLDER: i64 = 2;

/// The shapes of the game-winning copies, ordered by texture; `path.p`'s index gives the order without a sort.
const TEXTURE_USES: &str =
    "SELECT tp.p, tu.slot, s.shader_kind, s.shader_type, s.slsf1, s.slsf2, s.alpha_flags,
        s.alpha_threshold, np.p, s.block, s.name, c.is_derived, sp.p
     FROM path tp
     CROSS JOIN tex_use tu ON tu.tex_path_id = tp.id
     CROSS JOIN shape s ON s.texset_id = tu.texset_id AND s.shader_kind IN (1, 2)
     CROSS JOIN nif_copy c ON c.id = s.copy_id
     CROSS JOIN nif_winner w ON w.path_id = c.path_id AND w.copy_id = c.id
     CROSS JOIN origin o ON o.id = c.origin_id AND o.enabled = 1
     CROSS JOIN path np ON np.id = c.path_id
     LEFT JOIN nif_copy sc ON sc.id = c.source_copy_id AND c.is_derived = 1
     LEFT JOIN path sp ON sp.id = sc.path_id
     ORDER BY tp.p";

const MESH_TEXTURES: &str = "SELECT tp.p, m.kind, np.p
     FROM mesh_tex m
     CROSS JOIN nif_copy c ON c.id = m.copy_id
     CROSS JOIN nif_winner w ON w.path_id = c.path_id AND w.copy_id = c.id
     CROSS JOIN origin o ON o.id = c.origin_id AND o.enabled = 1
     CROSS JOIN path np ON np.id = c.path_id
     CROSS JOIN path tp ON tp.id = m.path_id
     ORDER BY tp.p, np.p, m.block";

/// Models of the winning records, then each winning armour's models through its winning armatures.
const MESH_RECORDS: &str = "SELECT p.p, r.sig, m.formid, r.edid, m.slot, r.part_type, NULL, m.plugin_id, m.local, m.occ
     FROM model_ref m
     CROSS JOIN rec_winner w ON w.formid = m.formid AND w.plugin_id = m.plugin_id
     CROSS JOIN rec r ON r.plugin_id = m.plugin_id AND r.local = m.local AND r.owner_ok = 1
     CROSS JOIN path p ON p.id = m.path_id
     UNION ALL
     SELECT p.p, r.sig, a.formid, r.edid, m.slot, NULL, a.to_formid, m.plugin_id, m.local, m.occ
     FROM rec_ref a
     CROSS JOIN rec_winner w ON w.formid = a.formid AND w.plugin_id = a.plugin_id
     CROSS JOIN rec r ON r.plugin_id = a.plugin_id AND r.local = a.local AND r.owner_ok = 1 AND r.sig = 'ARMO'
     CROSS JOIN rec_winner aw ON aw.formid = a.to_formid
     CROSS JOIN rec ar ON ar.formid = aw.formid AND ar.plugin_id = aw.plugin_id AND ar.owner_ok = 1
                      AND ar.sig = 'ARMA'
     CROSS JOIN model_ref m ON m.plugin_id = ar.plugin_id AND m.local = ar.local
     CROSS JOIN path p ON p.id = m.path_id
     WHERE a.sub = 'MODL'
     ORDER BY 1, 2, 3, 5, 7, 10";

const RECORD_TEXTURES: &str = "SELECT p.p, r.sig, t.sub, t.formid, r.edid, NULL
     FROM rec_tex t
     CROSS JOIN rec_winner w ON w.formid = t.formid AND w.plugin_id = t.plugin_id
     CROSS JOIN rec r ON r.plugin_id = t.plugin_id AND r.local = t.local AND r.owner_ok = 1
     CROSS JOIN path p ON p.id = t.path_id
     UNION ALL
     SELECT p.p, r.sig, 'TX0' || t.slot, t.formid, r.edid, r.txst_flags
     FROM txst_slot t
     CROSS JOIN rec_winner w ON w.formid = t.formid AND w.plugin_id = t.plugin_id
     CROSS JOIN rec r ON r.plugin_id = t.plugin_id AND r.local = t.local AND r.owner_ok = 1
     CROSS JOIN path p ON p.id = t.path_id
     ORDER BY 1, 2, 4, 3";

const TXST_LINKS: &str = "SELECT a.to_formid, r.sig, a.sub, a.formid, r.edid, r.part_type
     FROM rec_ref a
     CROSS JOIN rec_winner w ON w.formid = a.formid AND w.plugin_id = a.plugin_id
     CROSS JOIN rec r ON r.plugin_id = a.plugin_id AND r.local = a.local AND r.owner_ok = 1
     WHERE a.sub <> 'MODL' AND a.to_formid IS NOT NULL
     ORDER BY a.to_formid, r.sig, a.formid, a.sub";

fn swaps_sql() -> String {
    format!(
        "SELECT a.shape_name, a.txst_formid, tr.edid, a.idx, a.plugin_id, a.local, a.occ FROM {SWAP_JOINS}
         ORDER BY a.idx, a.shape_name"
    )
}

fn formid(r: &rusqlite::Row, i: usize) -> rusqlite::Result<u32> {
    Ok(r.get::<_, i64>(i)? as u32)
}

fn number(r: &rusqlite::Row, i: usize) -> rusqlite::Result<Option<u32>> {
    Ok(r.get::<_, Option<i64>>(i)?.map(|n| n as u32))
}

impl Store {
    /// A read transaction for the reads that follow, until dropped; `None` inside one that is already held.
    fn hold(&self) -> Result<Option<rusqlite::Transaction<'_>>, ScanError> {
        Ok(match self.conn.is_autocommit() {
            true => Some(self.conn.unchecked_transaction()?),
            false => None,
        })
    }

    /// Runs `read` so that all it reads is the database as its first read found it, whatever a scan in another
    /// program writes meanwhile. Ask [`Store::scan_outcome`] and read the facts inside one call: two calls apart may
    /// answer for two scans. Anything written inside is rolled back.
    pub fn snapshot<T>(
        &self,
        read: impl FnOnce(&Store) -> Result<T, ScanError>,
    ) -> Result<T, ScanError> {
        let _held = self.hold()?;
        read(self)
    }

    /// How the last scan ended. Ask this before taking an absent row for an absent fact.
    pub fn scan_outcome(&self) -> Result<ScanOutcome, ScanError> {
        let _held = self.hold()?;
        let state: Option<i64> = self
            .conn
            .query_row("SELECT state FROM scan_state", [], |r| r.get(0))
            .optional()?;
        let Some(state) = state else {
            return Ok(ScanOutcome::Never);
        };
        if state != FINISHED && state != FOLDER {
            return Ok(ScanOutcome::Unfinished);
        }
        let mut st = self
            .conn
            .prepare("SELECT kind, name, detail FROM scan_gap ORDER BY kind, name, detail")?;
        let missing: Vec<Missing> = st
            .query_map([], |r| {
                Ok(Missing {
                    kind: MISSING_KINDS[usize::from(r.get::<_, u8>(0)?).min(3)],
                    name: r.get(1)?,
                    detail: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(match (state, missing.is_empty()) {
            (FOLDER, _) => ScanOutcome::Folder(missing),
            (_, true) => ScanOutcome::Finished,
            (_, false) => ScanOutcome::Incomplete(missing),
        })
    }

    pub(crate) fn add_missing(
        &self,
        kind: MissingKind,
        name: &str,
        detail: &str,
    ) -> Result<(), ScanError> {
        self.conn
            .prepare_cached("INSERT INTO scan_gap VALUES (?1,?2,?3)")?
            .execute(params![kind as i64, name, detail])?;
        Ok(())
    }

    /// Takes back the "not found" of a plugin that was left out on purpose. Any other gap of that name is another
    /// folder's copy failing, and stays.
    pub(crate) fn forget_missing_plugin(&self, name: &str) -> Result<(), ScanError> {
        self.conn.execute(
            "DELETE FROM scan_gap WHERE kind = ?1 AND name = ?2 COLLATE NOCASE AND detail = ?3",
            params![MissingKind::Plugin as i64, name, NOT_FOUND],
        )?;
        Ok(())
    }

    /// The last act of a scan that got to its end.
    pub(crate) fn finish_scan(&self, folder: bool) -> Result<(), ScanError> {
        let state = if folder { FOLDER } else { FINISHED };
        self.conn
            .execute("UPDATE scan_state SET state = ?1", [state])?;
        Ok(())
    }

    /// Every winning `.dds` of the latest scan, by path: under `textures/`, and Community Shaders' one file outside it,
    /// `shaders/skin/skin_detail_n.dds`. FaceGen textures are not listed, though a record may name one.
    pub fn winning_textures(&self) -> Result<Vec<WinningTexture>, ScanError> {
        let mut st = self.conn.prepare(
            "SELECT p.p, o.name, o.kind, o.root, w.n_copies FROM path p
             CROSS JOIN tex_winner w ON w.path_id = p.id
             CROSS JOIN origin o ON o.id = w.origin_id AND o.enabled = 1
             WHERE p.p LIKE '%.dds' ORDER BY p.p",
        )?;
        let v = st
            .query_map([], |r| {
                Ok(WinningTexture {
                    path: r.get(0)?,
                    origin: r.get(1)?,
                    in_archive: r.get::<_, i32>(2)? == KIND_BSA,
                    root: r.get(3)?,
                    n_copies: formid(r, 4)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Calls `f` for each slot of each Lighting or effect shape of every mesh the game loads (the winning copy of each
    /// mesh path, PGPatcher's output included and its source meshes not), ordered by texture path. Rows are not
    /// collected. A mesh that couldn't be read gives none: see [`Store::unread_meshes`].
    pub fn texture_uses(&self, mut f: impl FnMut(TextureUse<'_>)) -> Result<(), ScanError> {
        let mut st = self.conn.prepare(TEXTURE_USES)?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let named = |i: usize| -> rusqlite::Result<&str> { Ok(r.get_ref(i)?.as_str()?) };
            let text = |i: usize| -> rusqlite::Result<Option<&str>> {
                Ok(r.get_ref(i)?.as_str_or_null()?)
            };
            f(TextureUse {
                texture: named(0)?,
                slot: formid(r, 1)?,
                shader_kind: r.get(2)?,
                shader_type: number(r, 3)?,
                slsf1: number(r, 4)?,
                slsf2: number(r, 5)?,
                alpha_flags: r.get(6)?,
                alpha_threshold: r.get(7)?,
                mesh: named(8)?,
                shape_block: formid(r, 9)?,
                shape_name: text(10)?,
                patched: r.get(11)?,
                source_mesh: text(12)?,
            });
        }
        Ok(())
    }

    /// The textures the winning meshes name outside texture sets and effect shaders, by texture.
    pub fn mesh_textures(&self) -> Result<Vec<MeshTexture>, ScanError> {
        let mut st = self.conn.prepare(MESH_TEXTURES)?;
        let v = st
            .query_map([], |r| {
                Ok(MeshTexture {
                    texture: r.get(0)?,
                    block_type: r.get(1)?,
                    mesh: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Every winning record that names a mesh, by mesh, signature and FormID; one row per model slot. An armour
    /// (`ARMO`) also has a row for each model of each armature it names (`via_arma`). Ask [`Store::scan_outcome`]
    /// first: empty while the plugins are unread ([`Store::plugins_unread`]), and after a folder scan.
    pub fn mesh_records(&self) -> Result<Vec<MeshRecord>, ScanError> {
        let _held = self.hold()?;
        if self.plugins_unread()? {
            return Ok(vec![]);
        }
        let mut swaps: HashMap<(i64, i64, i64), Vec<ShapeSwap>> = HashMap::new();
        let mut st = self.conn.prepare(&swaps_sql())?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let key = (r.get(4)?, r.get(5)?, r.get(6)?);
            swaps.entry(key).or_default().push(swap_row(r, 0)?);
        }
        let mut st = self.conn.prepare(MESH_RECORDS)?;
        let v = st
            .query_map([], |r| {
                let slot = formid(r, 4)?;
                Ok(MeshRecord {
                    mesh: r.get(0)?,
                    sig: r.get(1)?,
                    formid: formid(r, 2)?,
                    edid: r.get(3)?,
                    model_slot: slot,
                    part_type: number(r, 5)?,
                    via_arma: number(r, 6)?,
                    swaps: swaps
                        .get(&(r.get(7)?, r.get(8)?, r.get(9)?))
                        .cloned()
                        .unwrap_or_default(),
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Every texture the winning records name themselves, TXST slots included, by texture. Paths under `lod` and
    /// `dyndolod` folders and `_lod` files are left out, and `interface` icons: LOD is judged by the folder, by the
    /// caller. Ask [`Store::scan_outcome`] first: empty while the plugins are unread.
    pub fn record_textures(&self) -> Result<Vec<RecordTexture>, ScanError> {
        let _held = self.hold()?;
        if self.plugins_unread()? {
            return Ok(vec![]);
        }
        let mut st = self.conn.prepare(RECORD_TEXTURES)?;
        let v = st
            .query_map([], |r| {
                Ok(RecordTexture {
                    texture: r.get(0)?,
                    sig: r.get(1)?,
                    subrecord: r.get(2)?,
                    formid: formid(r, 3)?,
                    edid: r.get(4)?,
                    txst_flags: r.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Which winning record names which TXST, and through what, by TXST. Alternate textures of models are
    /// [`MeshRecord::swaps`]. Ask [`Store::scan_outcome`] first: empty while the plugins are unread.
    pub fn txst_links(&self) -> Result<Vec<TxstLink>, ScanError> {
        let _held = self.hold()?;
        if self.plugins_unread()? {
            return Ok(vec![]);
        }
        let mut st = self.conn.prepare(TXST_LINKS)?;
        let v = st
            .query_map([], |r| {
                Ok(TxstLink {
                    txst_formid: formid(r, 0)?,
                    sig: r.get(1)?,
                    subrecord: r.get(2)?,
                    formid: formid(r, 3)?,
                    edid: r.get(4)?,
                    part_type: number(r, 5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// The winning meshes that could not be read, or only in part, by path. After a finished scan
    /// ([`Store::scan_outcome`]), a mesh not listed here that gives no [`Store::texture_uses`] and no
    /// [`Store::mesh_textures`] row names no texture the scan takes. That is about the meshes it scans (LOD and FaceGen
    /// ones are not) and the references it reads (a `.tga` outside a texture set or effect shader is dropped).
    pub fn unread_meshes(&self) -> Result<Vec<UnreadMesh>, ScanError> {
        let mut st = self.conn.prepare(
            "SELECT p.p, o.name, c.parse_status = ?1, ifnull(c.problem, '') FROM nif_winner w
             CROSS JOIN nif_copy c ON c.id = w.copy_id
             CROSS JOIN origin o ON o.id = c.origin_id AND o.enabled = 1
             CROSS JOIN path p ON p.id = w.path_id
             WHERE c.parse_status <> ?2 ORDER BY p.p",
        )?;
        let v = st
            .query_map([PARSE_PARTIAL, PARSE_OK], |r| {
                Ok(UnreadMesh {
                    mesh: r.get(0)?,
                    origin: r.get(1)?,
                    partial: r.get(2)?,
                    problem: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// (plugin, errors one per line) of the loaded plugins that were read with errors: their records may be
    /// incomplete. A plugin the scan didn't find is in [`Store::scan_outcome`]. Empty while the plugins are unread.
    pub fn plugin_errors(&self) -> Result<Vec<(String, String)>, ScanError> {
        let _held = self.hold()?;
        if self.plugins_unread()? {
            return Ok(vec![]);
        }
        let mut st = self.conn.prepare(
            "SELECT name, error_text FROM plugin WHERE lo_index IS NOT NULL AND error_text IS NOT NULL
             ORDER BY lo_index",
        )?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// `EXPLAIN QUERY PLAN` detail lines of each whole-list query, by name (tests check the plans).
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn fact_query_plans(&self) -> Result<Vec<(&'static str, Vec<String>)>, ScanError> {
        let swaps = swaps_sql();
        [
            ("texture_uses", TEXTURE_USES),
            ("mesh_textures", MESH_TEXTURES),
            ("mesh_records", MESH_RECORDS),
            ("record_textures", RECORD_TEXTURES),
            ("txst_links", TXST_LINKS),
            ("swaps", &swaps),
        ]
        .into_iter()
        .map(|(name, sql)| {
            let mut st = self.conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let v = st.query_map([], |r| r.get(3))?.collect::<Result<_, _>>()?;
            Ok((name, v))
        })
        .collect()
    }
}
