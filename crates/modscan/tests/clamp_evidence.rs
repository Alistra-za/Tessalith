//! `Store::clamp_evidence` (Note IT): the clamp mode of the meshes that use a texture, read from `shape.params`.
use modscan::store::{ClampEvidence, Store};
use nif::props::EffectParams;

const TEX: &str = "textures/t/a.dds";

struct Fx {
    _d: tempfile::TempDir,
    s: Store,
    next_copy: i64,
}

impl Fx {
    fn new() -> Fx {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("scan.db")).unwrap();
        let c = s.conn();
        c.execute_batch(
            "INSERT INTO origin(id, kind, name, root, priority, enabled) VALUES (1, 1, 'on', 'on', 1, 1);
             INSERT INTO origin(id, kind, name, root, priority, enabled) VALUES (2, 1, 'off', 'off', 2, 0);
             INSERT INTO origin(id, kind, name, root, priority, enabled) VALUES (3, 1, 'on2', 'on2', 3, 1);",
        )
        .unwrap();
        Fx {
            _d: d,
            s,
            next_copy: 1,
        }
    }

    fn path_id(&self, p: &str) -> i64 {
        let c = self.s.conn();
        c.execute("INSERT OR IGNORE INTO path(p) VALUES (?1)", [p])
            .unwrap();
        c.query_row("SELECT id FROM path WHERE p = ?1", [p], |r| r.get(0))
            .unwrap()
    }

    /// A texture set (id `set`) holding `tex` at `slot`, used as `tex_use` does.
    fn texset(&self, set: i64, tex: &str, slot: i64) {
        let t = self.path_id(tex);
        let c = self.s.conn();
        c.execute("INSERT OR IGNORE INTO texset(id, n) VALUES (?1, 9)", [set])
            .unwrap();
        c.execute(
            "INSERT INTO tex_use(tex_path_id, texset_id, slot) VALUES (?1, ?2, ?3)",
            rusqlite::params![t, set, slot],
        )
        .unwrap();
    }

    /// One NIF copy `nif` in `origin` with one shape at block 0.
    fn shape(
        &mut self,
        nif: &str,
        origin: i64,
        derived: bool,
        kind: i64,
        set: i64,
        params: Option<String>,
    ) {
        let p = self.path_id(nif);
        let id = self.next_copy;
        self.next_copy += 1;
        let c = self.s.conn();
        c.execute(
            "INSERT INTO nif_copy(id, path_id, origin_id, parse_status, le_mesh, is_derived) VALUES (?1, ?2, ?3, 0, 0, ?4)",
            rusqlite::params![id, p, origin, derived],
        )
        .unwrap();
        c.execute(
            "INSERT INTO shape(copy_id, block, kind, shader_kind, shader_type, slsf2, texset_id, params) VALUES (?1, 0, 'BSTriShape', ?2, 0, 0, ?3, ?4)",
            rusqlite::params![id, kind, set, params],
        )
        .unwrap();
    }

    /// A lighting shape of the enabled origin using `TEX` in slot 2 of its own texture set.
    fn lit(&mut self, nif: &str, mode: u32) {
        let set = self.next_copy + 100;
        self.texset(set, TEX, 2);
        self.shape(nif, 1, false, 1, set, Some(lighting_params(mode)));
    }

    fn ev(&self) -> Option<ClampEvidence> {
        self.s.clamp_evidence(TEX).unwrap()
    }
}

/// The `shape.params` JSON of a lighting shape. `LightingParams` carries a trailer that needs no value here, so the
/// object holds the fields the clamp query and a reader of `texture_clamp_mode` look at.
fn lighting_params(mode: u32) -> String {
    serde_json::json!({
        "uv_offset": [0.0, 0.0], "uv_scale": [1.0, 1.0], "emissive_color": [0.0, 0.0, 0.0],
        "emissive_multiple": 1.0, "texture_clamp_mode": mode, "alpha": 1.0,
    })
    .to_string()
}

fn effect_params(mode: u8) -> String {
    serde_json::to_string(&EffectParams {
        uv_offset: [0.0; 2],
        uv_scale: [1.0; 2],
        texture_clamp_mode: mode,
        lighting_influence: 0,
        env_map_min_lod: 0,
        falloff: [0.0; 4],
        base_color: [1.0; 4],
        base_color_scale: 1.0,
        soft_falloff_depth: 0.0,
    })
    .unwrap()
}

fn ev(u: Option<bool>, v: Option<bool>) -> Option<ClampEvidence> {
    Some(ClampEvidence {
        u_wrap: u,
        v_wrap: v,
    })
}

#[test]
fn a_clamp_both_mesh_gives_clamp_on_both_axes() {
    let mut f = Fx::new();
    f.lit("meshes/a.nif", 0);
    assert_eq!(f.ev(), ev(Some(false), Some(false)));
}

#[test]
fn mode_1_is_clamp_u_wrap_v() {
    let mut f = Fx::new();
    f.lit("meshes/a.nif", 1);
    assert_eq!(f.ev(), ev(Some(false), Some(true)));
}

#[test]
fn mode_2_is_wrap_u_clamp_v() {
    let mut f = Fx::new();
    f.lit("meshes/a.nif", 2);
    assert_eq!(f.ev(), ev(Some(true), Some(false)));
}

#[test]
fn mode_3_is_wrap_both() {
    let mut f = Fx::new();
    f.lit("meshes/a.nif", 3);
    assert_eq!(f.ev(), ev(Some(true), Some(true)));
}

#[test]
fn meshes_that_disagree_leave_that_axis_open() {
    let mut f = Fx::new();
    f.lit("meshes/a.nif", 1);
    f.lit("meshes/b.nif", 3);
    assert_eq!(f.ev(), ev(None, Some(true)));
}

#[test]
fn the_same_mesh_in_two_mods_counts_once() {
    let mut f = Fx::new();
    f.texset(1, TEX, 0);
    f.shape("meshes/a.nif", 1, false, 1, 1, Some(lighting_params(3)));
    f.shape("meshes/a.nif", 3, false, 1, 1, Some(lighting_params(3)));
    assert_eq!(f.ev(), ev(Some(true), Some(true)));
}

#[test]
fn derived_copies_and_disabled_origins_do_not_count() {
    let mut f = Fx::new();
    f.texset(1, TEX, 0);
    f.shape("meshes/a.nif", 1, true, 1, 1, Some(lighting_params(0)));
    f.shape("meshes/b.nif", 2, false, 1, 1, Some(lighting_params(0)));
    f.shape("meshes/c.nif", 1, false, 1, 1, Some(lighting_params(3)));
    assert_eq!(f.ev(), ev(Some(true), Some(true)));
}

#[test]
fn an_effect_source_counts_and_its_greyscale_does_not() {
    let mut f = Fx::new();
    f.texset(1, TEX, 0);
    f.shape("meshes/a.nif", 1, false, 2, 1, Some(effect_params(0)));
    assert_eq!(f.ev(), ev(Some(false), Some(false)));

    let mut g = Fx::new();
    g.texset(1, TEX, 1);
    g.shape("meshes/a.nif", 1, false, 2, 1, Some(effect_params(0)));
    assert_eq!(g.ev(), None);
}

#[test]
fn an_out_of_range_mode_is_no_evidence() {
    let mut f = Fx::new();
    f.lit("meshes/a.nif", 7);
    assert_eq!(f.ev(), None);
    f.lit("meshes/b.nif", 3);
    assert_eq!(f.ev(), ev(Some(true), Some(true)));
}

#[test]
fn null_and_unparsable_params_are_no_evidence() {
    let mut f = Fx::new();
    f.texset(1, TEX, 0);
    f.shape("meshes/a.nif", 1, false, 1, 1, None);
    f.shape("meshes/b.nif", 1, false, 1, 1, Some("{not json".into()));
    assert_eq!(f.ev(), None);
    f.shape("meshes/c.nif", 1, false, 1, 1, Some(lighting_params(0)));
    assert_eq!(f.ev(), ev(Some(false), Some(false)));
}

#[test]
fn an_unused_texture_has_no_evidence() {
    let mut f = Fx::new();
    f.lit("meshes/a.nif", 0);
    assert_eq!(f.s.clamp_evidence("textures/t/other.dds").unwrap(), None);
}

#[test]
fn a_truepbr_shape_counts() {
    let mut f = Fx::new();
    f.texset(1, TEX, 0);
    f.shape("meshes/a.nif", 1, false, 1, 1, Some(lighting_params(0)));
    // SLSF2 bit 23: TruePBR.
    f.s.conn()
        .execute("UPDATE shape SET slsf2 = ?1", [1i64 << 23])
        .unwrap();
    assert_eq!(f.ev(), ev(Some(false), Some(false)));
}

#[test]
fn the_batch_form_matches_the_single_form() {
    let mut f = Fx::new();
    // Three textures in lighting slot 0 with modes 0, 1 and 3, one effect source (mode 2), one unused.
    let texs = [
        "textures/t/m0.dds",
        "textures/t/m1.dds",
        "textures/t/m3.dds",
    ];
    for (i, (t, mode)) in texs.iter().zip([0u32, 1, 3]).enumerate() {
        let set = 10 + i as i64;
        f.texset(set, t, 0);
        f.shape(
            &format!("meshes/{i}.nif"),
            1,
            false,
            1,
            set,
            Some(lighting_params(mode)),
        );
    }
    f.texset(20, "textures/t/fx.dds", 0);
    f.shape("meshes/fx.nif", 1, false, 2, 20, Some(effect_params(2)));
    let asked = [
        "textures/t/m0.dds",
        "textures/t/m1.dds",
        "textures/t/m3.dds",
        "textures/t/fx.dds",
        "textures/t/unknown.dds",
    ];
    let many = f.s.clamp_evidence_many(&asked).unwrap();
    assert_eq!(many.len(), 4);
    assert!(!many.contains_key("textures/t/unknown.dds"));
    for t in asked {
        assert_eq!(many.get(t).copied(), f.s.clamp_evidence(t).unwrap(), "{t}");
    }
    assert_eq!(
        many["textures/t/fx.dds"],
        ev(Some(true), Some(false)).unwrap()
    );
}

#[test]
fn keys_fold_ascii_only() {
    let mut f = Fx::new();
    f.texset(1, "textures/a/b.dds", 0);
    f.texset(2, "textures/foo/Ärger.dds", 0);
    f.shape("meshes/a.nif", 1, false, 1, 1, Some(lighting_params(0)));
    f.shape("meshes/b.nif", 1, false, 1, 2, Some(lighting_params(0)));
    let want = ev(Some(false), Some(false));
    assert_eq!(f.s.clamp_evidence("TEXTURES\\A\\B.DDS").unwrap(), want);
    assert_eq!(
        f.s.clamp_evidence("Textures\\Foo\\Ärger.DDS").unwrap(),
        want
    );
    assert_eq!(f.s.clamp_evidence("textures/foo/ärger.dds").unwrap(), None);
    let many =
        f.s.clamp_evidence_many(&["TEXTURES\\A\\B.DDS", "textures/foo/ärger.dds"])
            .unwrap();
    assert_eq!(many.keys().collect::<Vec<_>>(), ["textures/a/b.dds"]);
}
