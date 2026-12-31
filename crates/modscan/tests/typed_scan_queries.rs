//! The typed scan queries the GUI reads through (Note IU): each pins its rows and filters on a small store written
//! directly, as `clamp_evidence.rs` does.
use modscan::store::{Slot0Shape, Store, TextureUseRow, TxstSlotRow};

const TEX: &str = "textures/t/a.dds";

/// The shape of a fixture copy: derived or not (with its source copy), shader kind, SLSF2, texture set.
struct Sh {
    derived: bool,
    source: Option<i64>,
    kind: i64,
    slsf2: Option<i64>,
    set: i64,
}

impl Sh {
    fn new(derived: bool, source: Option<i64>, kind: i64, slsf2: Option<i64>, set: i64) -> Sh {
        Sh {
            derived,
            source,
            kind,
            slsf2,
            set,
        }
    }
}

struct Fx {
    _d: tempfile::TempDir,
    s: Store,
}

impl Fx {
    /// Origins: 1 enabled mod, 2 disabled mod, 3 enabled overwrite, 4 enabled data (kind 0).
    fn new() -> Fx {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("scan.db")).unwrap();
        s.conn()
            .execute_batch(
                "INSERT INTO origin(id, kind, name, root, priority, enabled) VALUES (1, 1, 'on', 'r/on', 1, 1);
                 INSERT INTO origin(id, kind, name, root, priority, enabled) VALUES (2, 1, 'off', 'r/off', 2, 0);
                 INSERT INTO origin(id, kind, name, root, priority, enabled) VALUES (3, 2, 'ow', 'r/ow', 3, 1);
                 INSERT INTO origin(id, kind, name, root, priority, enabled) VALUES (4, 0, 'data', 'r/data', 0, 1);",
            )
            .unwrap();
        Fx { _d: d, s }
    }

    fn x(&self, sql: &str) {
        self.s.conn().execute_batch(sql).unwrap();
    }

    fn path(&self, p: &str) -> i64 {
        let c = self.s.conn();
        c.execute("INSERT OR IGNORE INTO path(p) VALUES (?1)", [p])
            .unwrap();
        c.query_row("SELECT id FROM path WHERE p = ?1", [p], |r| r.get(0))
            .unwrap()
    }

    /// Texture set `id` with `texs[i]` in slot i (None leaves it empty); `tex_use` rows as the scan writes them.
    fn texset(&self, id: i64, texs: &[Option<&str>]) {
        let ids: Vec<Option<i64>> = texs.iter().map(|t| t.map(|t| self.path(t))).collect();
        let col = |i: usize| ids.get(i).copied().flatten();
        self.s
            .conn()
            .execute(
                "INSERT INTO texset(id, n, t0, t1, t2, t3, t4, t5, t6, t7, t8) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                rusqlite::params![
                    id,
                    texs.len() as i64,
                    col(0),
                    col(1),
                    col(2),
                    col(3),
                    col(4),
                    col(5),
                    col(6),
                    col(7),
                    col(8)
                ],
            )
            .unwrap();
        for (slot, t) in ids.iter().enumerate() {
            if let Some(t) = t {
                self.x(&format!(
                    "INSERT INTO tex_use(tex_path_id, texset_id, slot) VALUES ({t}, {id}, {slot})"
                ));
            }
        }
    }

    /// Copy `id` of NIF `nif` in `origin`, with one shape at block 0.
    fn copy(&self, id: i64, nif: &str, origin: i64, sh: Sh) {
        let Sh {
            derived,
            source,
            kind,
            slsf2,
            set,
        } = sh;
        let p = self.path(nif);
        let c = self.s.conn();
        c.execute(
            "INSERT INTO nif_copy(id, path_id, origin_id, parse_status, le_mesh, is_derived, source_copy_id) VALUES (?1, ?2, ?3, 0, 0, ?4, ?5)",
            rusqlite::params![id, p, origin, derived, source],
        )
        .unwrap();
        c.execute(
            "INSERT INTO shape(copy_id, block, name, kind, shader_kind, shader_type, slsf2, texset_id, alpha_flags, alpha_threshold) VALUES (?1, 0, ?2, 'BSTriShape', ?3, 5, ?4, ?5, 513, 128)",
            rusqlite::params![id, format!("shape{id}"), kind, slsf2, set],
        )
        .unwrap();
    }

    fn winner(&self, nif: &str, copy: i64) {
        let p = self.path(nif);
        self.x(&format!(
            "INSERT INTO nif_winner(path_id, copy_id, n_copies) VALUES ({p}, {copy}, 1)"
        ));
    }
}

#[test]
fn slot0_source_shapes_keeps_only_source_lighting_shapes_in_slot_0() {
    let f = Fx::new();
    f.texset(1, &[Some(TEX), None, Some("textures/t/n.dds")]);
    // TEX in slot 2 only, so slot 0 does not hold it.
    f.texset(2, &[Some("textures/t/other.dds"), None, Some(TEX)]);
    f.copy(1, "meshes/ok.nif", 1, Sh::new(false, None, 1, None, 1));
    f.copy(
        2,
        "meshes/derived.nif",
        1,
        Sh::new(true, Some(1), 1, Some(0), 1),
    );
    f.copy(3, "meshes/off.nif", 2, Sh::new(false, None, 1, Some(0), 1));
    f.copy(
        4,
        "meshes/effect.nif",
        1,
        Sh::new(false, None, 2, Some(0), 1),
    );
    f.copy(
        5,
        "meshes/pbr.nif",
        1,
        Sh::new(false, None, 1, Some(1 << 23), 1),
    );
    f.copy(
        6,
        "meshes/slot2.nif",
        1,
        Sh::new(false, None, 1, Some(0), 2),
    );
    // Another flag bit does not exclude; the slsf2 NULL of copy 1 reads as 0.
    f.copy(
        7,
        "meshes/flag.nif",
        1,
        Sh::new(false, None, 1, Some(1 << 29), 1),
    );
    let rows = f.s.slot0_source_shapes(TEX).unwrap();
    let ok = f.path("meshes/ok.nif");
    let flag = f.path("meshes/flag.nif");
    let mut want = vec![
        Slot0Shape {
            nif_path_id: ok,
            block: 0,
            shader_type: Some(5),
            alpha_flags: Some(513),
            alpha_threshold: Some(128),
            slsf2: 0,
        },
        Slot0Shape {
            nif_path_id: flag,
            block: 0,
            shader_type: Some(5),
            alpha_flags: Some(513),
            alpha_threshold: Some(128),
            slsf2: 1 << 29,
        },
    ];
    let mut got = rows;
    got.sort_by_key(|r| r.nif_path_id);
    want.sort_by_key(|r| r.nif_path_id);
    assert_eq!(got, want);
    assert!(f
        .s
        .slot0_source_shapes("textures/t/none.dds")
        .unwrap()
        .is_empty());
}

#[test]
fn enabled_scan_roots_are_enabled_mod_and_overwrite_origins() {
    let f = Fx::new();
    let mut got = f.s.enabled_scan_roots().unwrap();
    got.sort();
    assert_eq!(got, vec![(1, "r/on".to_string()), (2, "r/ow".to_string())]);
}

#[test]
fn the_load_order_is_the_latest_runs_with_the_winner_first() {
    let f = Fx::new();
    f.x("INSERT INTO origin(id, kind, name, root, priority, enabled) VALUES
         (5, 4, 'a.bsa', 'r/a.bsa', 0, 1), (6, 4, 'b.bsa', 'r/b.bsa', 7, 1), (7, 4, 'c.bsa', 'r/c.bsa', 9, 0)");
    let (folders, archives) = f.s.load_order().unwrap();
    assert_eq!(
        folders,
        ["r/ow", "r/on", "r/data"].map(std::path::PathBuf::from)
    );
    assert_eq!(
        archives,
        ["r/b.bsa", "r/a.bsa"].map(std::path::PathBuf::from)
    );
}

#[test]
fn winner_and_source_copies_of_a_copy() {
    let f = Fx::new();
    f.texset(1, &[Some(TEX)]);
    f.copy(1, "meshes/a.nif", 1, Sh::new(false, None, 1, None, 1));
    f.copy(2, "meshes/a.nif", 4, Sh::new(true, Some(1), 1, None, 1));
    f.winner("meshes/a.nif", 2);
    f.copy(3, "meshes/b.nif", 1, Sh::new(false, None, 1, None, 1));
    assert_eq!(f.s.winner_copy_of(1).unwrap(), Some(2));
    assert_eq!(f.s.winner_copy_of(2).unwrap(), Some(2));
    assert_eq!(f.s.winner_copy_of(3).unwrap(), None, "no winner row");
    assert_eq!(f.s.winner_copy_of(99).unwrap(), None, "no such copy");
    assert_eq!(f.s.source_copy_of(2).unwrap(), Some(1));
    assert_eq!(f.s.source_copy_of(1).unwrap(), None, "NULL source");
    assert_eq!(f.s.source_copy_of(99).unwrap(), None, "no such copy");
}

#[test]
fn texture_use_rows_name_every_shape_of_enabled_origins_with_the_winner() {
    let f = Fx::new();
    f.texset(1, &[Some(TEX)]);
    f.texset(2, &[Some("textures/t/x.dds"), Some(TEX)]);
    f.copy(1, "meshes/a.nif", 1, Sh::new(false, None, 1, None, 1));
    f.copy(2, "meshes/a.nif", 3, Sh::new(true, Some(1), 2, Some(7), 2));
    f.winner("meshes/a.nif", 2);
    f.copy(3, "meshes/off.nif", 2, Sh::new(false, None, 1, None, 1));
    f.copy(4, "meshes/solo.nif", 1, Sh::new(false, None, 1, None, 1));
    let mut got = f.s.texture_use_rows(TEX).unwrap();
    got.sort_by_key(|r| r.copy_id);
    let row = |nif: &str,
               o: (&str, i32, i32),
               slot,
               kind,
               slsf2,
               derived,
               copy_id,
               w: Option<(i64, &str, &str)>| {
        TextureUseRow {
            nif: nif.into(),
            origin_name: o.0.into(),
            origin_kind: o.1,
            origin_priority: o.2,
            slot,
            shader_kind: kind,
            slsf2,
            derived,
            alpha_flags: Some(513),
            alpha_threshold: Some(128),
            copy_id,
            block: 0,
            shape_name: Some(format!("shape{copy_id}")),
            winner_copy_id: w.map(|w| w.0),
            winner_origin_name: w.map(|w| w.1.to_string()),
            winner_origin_root: w.map(|w| w.2.to_string()),
        }
    };
    let w = Some((2, "ow", "r/ow"));
    assert_eq!(
        got,
        vec![
            row("meshes/a.nif", ("on", 1, 1), 0, 1, 0, false, 1, w),
            row("meshes/a.nif", ("ow", 2, 3), 1, 2, 7, true, 2, w),
            row("meshes/solo.nif", ("on", 1, 1), 0, 1, 0, false, 4, None),
        ]
    );
}

#[test]
fn slot_textures_are_distinct_sorted_capped_and_live_only() {
    let f = Fx::new();
    // Eleven live sets with TEX in slot 0 and a different slot-1 texture each, plus one repeated texture.
    for i in 0..11 {
        let t1 = format!("textures/t/n{:02}.dds", 10 - i);
        f.texset(10 + i, &[Some(TEX), Some(&t1)]);
        f.copy(
            10 + i,
            &format!("meshes/{i}.nif"),
            1,
            Sh::new(false, None, 1, None, 10 + i),
        );
    }
    f.texset(
        30,
        &[
            Some(TEX),
            Some("textures/t/n05.dds"),
            Some("textures/t/extra.dds"),
        ],
    );
    f.copy(30, "meshes/dup.nif", 1, Sh::new(false, None, 1, None, 30));
    // Sets only a derived copy, a disabled origin or an effect shape uses.
    f.texset(31, &[Some(TEX), Some("textures/t/a_derived.dds")]);
    f.copy(31, "meshes/d.nif", 1, Sh::new(true, Some(10), 1, None, 31));
    f.texset(32, &[Some(TEX), Some("textures/t/a_off.dds")]);
    f.copy(32, "meshes/o.nif", 2, Sh::new(false, None, 1, None, 32));
    f.texset(33, &[Some(TEX), Some("textures/t/a_effect.dds")]);
    f.copy(33, "meshes/e.nif", 1, Sh::new(false, None, 2, None, 33));
    // TEX in slot 1 of a set does not count as a slot-0 owner.
    f.texset(
        34,
        &[
            Some("textures/t/z.dds"),
            Some(TEX),
            Some("textures/t/a_slot1.dds"),
        ],
    );
    f.copy(34, "meshes/s.nif", 1, Sh::new(false, None, 1, None, 34));

    let got = f.s.slot_textures(TEX, 2).unwrap();
    let want: Vec<String> = (0..8).map(|i| format!("textures/t/n{i:02}.dds")).collect();
    assert_eq!(got, want, "sorted, distinct, first eight");

    // Slot 3 is filled only by set 30 among the live owners of TEX (the slot-1 owner set 34 is not one).
    assert_eq!(
        f.s.slot_textures(TEX, 3).unwrap(),
        vec!["textures/t/extra.dds".to_string()]
    );
    // Out of range: no rows.
    assert!(f.s.slot_textures(TEX, 0).unwrap().is_empty());
    assert!(f.s.slot_textures(TEX, 10).unwrap().is_empty());
    // Slot 1 is the diffuse itself.
    assert_eq!(f.s.slot_textures(TEX, 1).unwrap(), vec![TEX.to_string()]);
}

#[test]
fn live_lighting_slots_are_distinct_below_16_of_live_sets() {
    let f = Fx::new();
    f.texset(1, &[Some(TEX), Some("textures/t/n.dds")]);
    f.copy(1, "meshes/a.nif", 1, Sh::new(false, None, 1, None, 1));
    f.copy(2, "meshes/b.nif", 1, Sh::new(false, None, 1, None, 1));
    // A second live set holding TEX in slot 0: (TEX, 0) comes from two sets and is one row.
    f.texset(4, &[Some(TEX), Some("textures/t/n2.dds")]);
    f.copy(5, "meshes/c.nif", 1, Sh::new(false, None, 1, None, 4));
    // An effect-only set (greyscale in slot 1) and a derived-only set are not live.
    f.texset(2, &[Some("textures/t/fx.dds"), Some("textures/t/grey.dds")]);
    f.copy(3, "meshes/fx.nif", 1, Sh::new(false, None, 2, None, 2));
    f.texset(3, &[Some("textures/t/dv.dds")]);
    f.copy(4, "meshes/dv.nif", 1, Sh::new(true, Some(1), 1, None, 3));
    // A slot of 16 or more is out.
    f.x(&format!(
        "INSERT INTO tex_use(tex_path_id, texset_id, slot) VALUES ({}, 1, 16)",
        f.path("textures/t/high.dds")
    ));
    let mut got = f.s.live_lighting_slots().unwrap();
    got.sort();
    assert_eq!(
        got,
        vec![
            (TEX.to_string(), 0),
            ("textures/t/n.dds".to_string(), 1),
            ("textures/t/n2.dds".to_string(), 1)
        ]
    );
}

/// A TXST fixture: plugin 1 (`a.esp`, wins) and plugin 2 (`b.esp`), formids 0x100 (won by plugin 1) and 0x200 (won
/// by plugin 2, owner not loaded), and 0x300 in plugin 2 lost to a plugin 1 override.
fn txsts(f: &Fx) {
    f.x(
        "INSERT INTO plugin(id, name, path, mtime, light, flags, masters_json) VALUES (1, 'a.esp', 'a.esp', 0, 0, 0, '[]');
         INSERT INTO plugin(id, name, path, mtime, light, flags, masters_json) VALUES (2, 'b.esp', 'b.esp', 0, 0, 0, '[\"a.esp\"]');
         INSERT INTO rec(formid, local, plugin_id, sig, edid, owner_ok) VALUES (256, 256, 1, 'TXST', 'Beta', 1);
         INSERT INTO rec(formid, local, plugin_id, sig, edid, owner_ok) VALUES (512, 512, 2, 'TXST', 'alpha', 0);
         INSERT INTO rec(formid, local, plugin_id, sig, edid, owner_ok) VALUES (768, 768, 2, 'TXST', 'Gamma', 1);
         INSERT INTO rec(formid, local, plugin_id, sig, edid, owner_ok) VALUES (768, 768, 1, 'TXST', 'Gamma', 1);
         INSERT INTO rec(formid, local, plugin_id, sig, edid, owner_ok) VALUES (1024, 1024, 1, 'STAT', 'Stat', 1);
         INSERT INTO rec(formid, local, plugin_id, sig, edid, owner_ok) VALUES (1280, 1280, 1, 'TXST', 'aardvark', 1);
         INSERT INTO rec_winner(formid, plugin_id, n_overrides) VALUES (1280, 1, 0);
         INSERT INTO rec_winner(formid, plugin_id, n_overrides) VALUES (256, 1, 0);
         INSERT INTO rec_winner(formid, plugin_id, n_overrides) VALUES (512, 2, 0);
         INSERT INTO rec_winner(formid, plugin_id, n_overrides) VALUES (768, 1, 1);
         INSERT INTO rec_winner(formid, plugin_id, n_overrides) VALUES (1024, 1, 0);",
    );
    let ts = |formid: i64, plugin: i64, slot: i64, p: &str| {
        let id = f.path(p);
        f.x(&format!(
            "INSERT INTO txst_slot(formid, local, plugin_id, slot, path_id) VALUES ({formid}, {formid}, {plugin}, {slot}, {id})"
        ));
    };
    ts(256, 1, 0, "textures/t/b0.dds");
    ts(256, 1, 1, "textures/t/b1.dds");
    ts(256, 1, 3, "textures/t/b3.dds");
    ts(256, 1, 8, "textures/t/b8.dds");
    // Owner not loaded: out.
    ts(512, 2, 0, "textures/t/a0.dds");
    ts(512, 2, 1, "textures/t/a1.dds");
    // The loser (plugin 2's copy of 0x300): out; plugin 1's copy wins.
    ts(768, 2, 0, "textures/t/lose0.dds");
    ts(768, 2, 1, "textures/t/lose1.dds");
    // Another winner holding a path another winner holds in the same raw slot: one row in `winning_txst_slots`.
    ts(1280, 1, 0, "textures/t/b0.dds");
    ts(768, 1, 0, "textures/t/g0.dds");
    ts(768, 1, 7, "textures/t/g7.dds");
}

#[test]
fn winning_txst_slots_are_raw_slots_of_winners_with_a_loaded_owner() {
    let f = Fx::new();
    txsts(&f);
    let mut got = f.s.winning_txst_slots().unwrap();
    got.sort();
    let mut want: Vec<(String, i64)> = vec![
        ("textures/t/b0.dds".into(), 0),
        ("textures/t/b1.dds".into(), 1),
        ("textures/t/b3.dds".into(), 3),
        ("textures/t/b8.dds".into(), 8),
        ("textures/t/g0.dds".into(), 0),
        ("textures/t/g7.dds".into(), 7),
    ];
    want.sort();
    assert_eq!(got, want);
}

#[test]
fn winning_txst_supplies_pair_each_diffuse_with_the_other_slots_1_to_7() {
    let f = Fx::new();
    txsts(&f);
    let mut got = f.s.winning_txst_supplies().unwrap();
    got.sort();
    assert_eq!(
        got,
        vec![
            ("textures/t/b0.dds".to_string(), 1),
            ("textures/t/b0.dds".to_string(), 3),
            ("textures/t/g0.dds".to_string(), 7),
        ]
    );
}

#[test]
fn live_lighting_supplies_are_the_filled_slot_mask_of_live_sets() {
    let f = Fx::new();
    // Slots 1 and 3 filled: 2 + 8.
    f.texset(
        1,
        &[
            Some(TEX),
            Some("textures/t/n.dds"),
            None,
            Some("textures/t/m.dds"),
        ],
    );
    f.copy(1, "meshes/a.nif", 1, Sh::new(false, None, 1, None, 1));
    f.texset(2, &[Some("textures/t/fx.dds"), Some("textures/t/grey.dds")]);
    f.copy(2, "meshes/fx.nif", 1, Sh::new(false, None, 2, None, 2));
    assert_eq!(
        f.s.live_lighting_supplies().unwrap(),
        vec![(TEX.to_string(), 10)]
    );
}

#[test]
fn winning_nif_paths_are_the_winner_rows() {
    let f = Fx::new();
    f.texset(1, &[Some(TEX)]);
    f.copy(1, "meshes/a/x.nif", 1, Sh::new(false, None, 1, None, 1));
    f.copy(2, "meshes/b/y.nif", 1, Sh::new(false, None, 1, None, 1));
    f.winner("meshes/a/x.nif", 1);
    assert_eq!(
        f.s.winning_nif_paths().unwrap(),
        vec!["meshes/a/x.nif".to_string()]
    );
}

#[test]
fn winning_txst_records_are_ordered_by_edid_then_slot() {
    let f = Fx::new();
    txsts(&f);
    // A winning, owner-ok record that is not a TXST but has a slot row: `r.sig = 'TXST'` leaves it out.
    let stat = f.path("textures/t/stat0.dds");
    f.x(&format!(
        "INSERT INTO txst_slot(formid, local, plugin_id, slot, path_id) VALUES (1024, 1024, 1, 0, {stat})"
    ));
    let got = f.s.winning_txst_records().unwrap();
    let row = |plugin_id, local, edid: &str, w: &str, m: &str, p: &str, slot| TxstSlotRow {
        plugin_id,
        local,
        edid: Some(edid.into()),
        winner_plugin: w.into(),
        masters_json: m.into(),
        path: p.into(),
        slot,
    };
    // `aardvark` before `Beta` before `Gamma` (NOCASE; BINARY puts `Beta` first); `alpha` (owner not loaded), the
    // STAT with a slot row and the losing copy are out.
    assert_eq!(
        got,
        vec![
            row(1, 1280, "aardvark", "a.esp", "[]", "textures/t/b0.dds", 0),
            row(1, 256, "Beta", "a.esp", "[]", "textures/t/b0.dds", 0),
            row(1, 256, "Beta", "a.esp", "[]", "textures/t/b1.dds", 1),
            row(1, 256, "Beta", "a.esp", "[]", "textures/t/b3.dds", 3),
            row(1, 256, "Beta", "a.esp", "[]", "textures/t/b8.dds", 8),
            row(1, 768, "Gamma", "a.esp", "[]", "textures/t/g0.dds", 0),
            row(1, 768, "Gamma", "a.esp", "[]", "textures/t/g7.dds", 7),
        ]
    );
}
