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
