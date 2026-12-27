//! The MATO projected layer (Note GG): eligibility, defines, the captured constants (writer level, no GPU), the
//! unresolved-texture list (WARP stand-in), and `render_projected_*` on the bundled CS.
mod common;

use nif::material::MaterialState;
use render3d::cbuffer::CbWriter;
use render3d::compile::{CbLayout, CbVar, VarKind};
use render3d::material::{perm_material, projected_eligible, write_projected};
use render3d::permutation::{defines, Stage};
use render3d::scene::{Camera, DirLight, Scene};
use render3d::{Glint, ProjectedLayer, Renderer, ShapeId, ShapeStatus};

const DIFFUSE: &str = "textures/effects/projecteddiffuse.dds";
const IDENT: [[f32; 4]; 3] = common::IDENT;

/// The ash draws' layer (mato-capture-results.md).
fn ash() -> ProjectedLayer {
    ProjectedLayer {
        falloff_scale: 0.4,
        falloff_bias: 0.5,
        noise_uv_scale: 20.0,
        material_uv_scale: None,
        detail_uv_scale: None,
        colour: [1.0, 1.0, 1.0],
        base_color_scale: [0.66, 0.63, 0.63],
        roughness: 0.9,
        specular_level: 0.04,
        glint: None,
    }
}

/// The snow draws' layer: projected glint on.
fn snow() -> ProjectedLayer {
    ProjectedLayer {
        falloff_scale: 0.35,
        falloff_bias: 0.4,
        noise_uv_scale: 48.0,
        material_uv_scale: None,
        detail_uv_scale: None,
        colour: [1.0, 1.0, 1.0],
        base_color_scale: [1.0, 1.0, 1.0],
        roughness: 0.5,
        specular_level: 0.04,
        glint: Some(Glint {
            screen_space_scale: 1.0,
            log_microfacet_density: 13.0,
            microfacet_roughness: 1.0,
            density_randomization: 5.0,
        }),
    }
}

fn pbr() -> MaterialState {
    let mut m = MaterialState::builtin_default();
    m.slsf2 |= 1 << 23;
    m
}

#[test]
fn eligible_shapes() {
    assert!(projected_eligible(&pbr()));
    assert!(projected_eligible(&MaterialState::builtin_default()));
    let mut skinned = pbr();
    skinned.skinned = true;
    assert!(!projected_eligible(&skinned));
    // 16 (eye) does not compile with PROJECTED_UV (no TexProj in its VS_OUTPUT arm).
    for t in [3, 4, 5, 11, 14, 16] {
        let mut m = MaterialState::builtin_default();
        m.shader_type = t;
        assert!(!projected_eligible(&m), "type {t}");
    }
    // SLSF2.24: vanilla parallax layers skip; PBR reads it as the coat (TwoLayer) and CS projects onto it (Note GZ1).
    let mut mlp = MaterialState::builtin_default();
    mlp.slsf2 |= 1 << 24;
    assert!(!projected_eligible(&mlp));
    let mut coat = pbr();
    coat.slsf2 |= 1 << 24;
    assert!(projected_eligible(&coat));
    // CS drops the parallax and MLP techniques under TruePBR, so a PBR shape of type 3 or 11 (a coat or fuzz shape
    // keeps type 11 for its MultiLayer floats) gets the layer; FaceGen, sparkle and eye keep their technique.
    for (t, slsf2_24) in [(3, false), (3, true), (11, false), (11, true)] {
        let mut m = pbr();
        m.slsf2 |= u32::from(slsf2_24) << 24;
        let type0 = m.clone();
        m.shader_type = t;
        assert!(projected_eligible(&m), "PBR type {t}");
        for stage in [Stage::Vertex, Stage::Pixel] {
            let with_layer = |m: &MaterialState| {
                let mut pm = perm_material(m);
                pm.projected = true;
                defines(&pm, stage, &[], false)
            };
            // The same program as a type 0 PBR shape with the layer.
            assert_eq!(with_layer(&m), with_layer(&type0), "type {t} {stage:?}");
        }
    }
    for t in [4, 5, 14, 16] {
        let mut m = pbr();
        m.shader_type = t;
        assert!(!projected_eligible(&m), "PBR type {t}");
    }
    // Model-space normals: the PS has no tbnTr for the projection's triplanar weights.
    let mut msn = MaterialState::builtin_default();
    msn.slsf1 |= 1 << 12;
    assert!(!projected_eligible(&msn));
}

fn names(d: &render3d::permutation::Defines) -> Vec<&str> {
    d.0.iter().map(|x| x.0.as_str()).collect()
}

#[test]
fn defines_match_capture() {
    let mut m = pbr();
    m.has_vertex_colors = true;
    let mut pm = perm_material(&m);
    assert!(!pm.projected && !pm.projected_glint);
    // Layer off: the lists before this feature (builtin_default + TruePBR: colours on the mesh, so VS VC without SLSF2.5).
    assert_eq!(
        names(&defines(&pm, Stage::Pixel, &[], true)),
        ["PSHADER", "TRUE_PBR", "DEFERRED"]
    );
    assert_eq!(
        names(&defines(&pm, Stage::Vertex, &[], true)),
        ["VSHADER", "VC", "DEFERRED"]
    );
    // Ash (descriptor 8019): DEFERRED + PROJECTED_UV + TRUE_PBR + VC, no GLINT.
    pm.projected = true;
    let ps = defines(&pm, Stage::Pixel, &[], true);
    for d in ["DEFERRED", "PROJECTED_UV", "TRUE_PBR", "VC"] {
        assert!(names(&ps).contains(&d), "{d}: {ps:?}");
    }
    assert!(!names(&ps).contains(&"GLINT"), "{ps:?}");
    let vs = defines(&pm, Stage::Vertex, &[], true);
    assert!(names(&vs).contains(&"PROJECTED_UV"), "{vs:?}");
    assert!(names(&vs).contains(&"VC"), "{vs:?}");
    assert_eq!(
        names(&ps),
        ["PSHADER", "PROJECTED_UV", "VC", "TRUE_PBR", "DEFERRED"]
    );
    assert_eq!(names(&vs), ["VSHADER", "PROJECTED_UV", "VC", "DEFERRED"]);
    // Snow (18019): also GLINT.
    pm.projected_glint = true;
    assert_eq!(
        names(&defines(&pm, Stage::Pixel, &[], true)),
        [
            "PSHADER",
            "PROJECTED_UV",
            "VC",
            "TRUE_PBR",
            "GLINT",
            "DEFERRED"
        ]
    );
    // R2: no vertex colours, no VC (the VS input layout follows the mesh).
    let mut plain = perm_material(&pbr());
    plain.projected = true;
    for st in [Stage::Vertex, Stage::Pixel] {
        let d = defines(&plain, st, &[], false);
        assert!(names(&d).contains(&"PROJECTED_UV") && !names(&d).contains(&"VC"));
    }
}

/// CS 2 gives the layer its PBR material on an ordinary mesh too, for the techniques whose texture slots it does not
/// need: the pixel shader alone compiles it, always with the glint code.
#[test]
fn an_ordinary_mesh_compiles_the_pbr_layer() {
    let has = |t: u32, slsf2: u32, on: bool, stage: Stage| {
        let mut m = MaterialState::builtin_default();
        m.shader_type = t;
        m.slsf2 |= slsf2;
        let mut p = perm_material(&m);
        p.projected = on;
        let d = defines(&p, stage, &[], true);
        let has = |n: &str| names(&d).contains(&n);
        assert_eq!(has("PBR_MATO"), has("GLINT") && !has("TRUE_PBR"), "{d:?}");
        has("PBR_MATO")
    };
    for t in [0, 1, 2, 12, 13, 15] {
        assert!(has(t, 0, true, Stage::Pixel), "type {t}");
        assert!(!has(t, 0, true, Stage::Vertex), "type {t}");
        assert!(!has(t, 0, false, Stage::Pixel), "type {t}, no layer");
    }
    assert!(!has(6, 0, true, Stage::Pixel), "hair");
    assert!(
        !has(0, 1 << 23, true, Stage::Pixel),
        "a PBR shape has its own"
    );
}

/// Under EXTENDED_MATERIALS a projected type 11 reads its inner layer from t7. No layer reaches that type here, so it
/// compiles without the projection and keeps the layer at t8, as CS does while it has no combined shader.
#[test]
fn a_multilayer_shape_keeps_its_inner_layer() {
    let mut m = MaterialState::builtin_default();
    m.slsf1 |= 1 << 23;
    for (t, want) in [(0, true), (11, false)] {
        m.shader_type = t;
        for stage in [Stage::Pixel, Stage::Vertex] {
            let d = defines(&perm_material(&m), stage, &["EXTENDED_MATERIALS"], true);
            assert_eq!(names(&d).contains(&"PROJECTED_UV"), want, "type {t}: {d:?}");
        }
    }
}

/// CS gives the layer's glint only to a PBR shape without coat, hair or fuzz.
#[test]
fn a_coat_hair_or_fuzz_takes_no_projected_glint() {
    for (bits, want) in [(0, true), (24, false), (27, false), (25, false)] {
        let mut m = pbr();
        if bits != 0 {
            m.slsf2 |= 1 << bits;
        }
        let mut w = writer();
        render3d::material::write_material(
            &mut w,
            &m,
            &render3d::Bound::default(),
            true,
            Some((&snow(), &IDENT, false)),
            false,
        );
        assert_eq!(flags(&w) & (1 << 12) != 0, want, "SLSF2.{bits}");
    }
}

/// A synthetic layout with every field `write_projected` writes, one 16-byte register each (TextureProj: three).
const FIELDS: &[(&str, u32)] = &[
    ("ProjectedUVParams", 16),
    ("ProjectedUVParams2", 16),
    ("ProjectedUVParams3", 16),
    ("MaterialObjectRGBScale", 12),
    ("ParallaxOccData", 16),
    ("SparkleParams", 16),
    ("PBRFlags", 4),
    ("ProjectedColorScale", 12),
    ("ProjectedRoughness", 4),
    ("ProjectedSpecularLevel", 4),
    ("ProjectedGlintEnabled", 4),
    ("ProjectedGlintParameters", 16),
    ("TextureProj", 48),
];

fn offset(name: &str) -> usize {
    let i = FIELDS.iter().position(|f| f.0 == name).unwrap();
    FIELDS[..i]
        .iter()
        .map(|f| f.1.div_ceil(16) as usize * 16)
        .sum()
}

fn writer() -> CbWriter {
    let vars = FIELDS
        .iter()
        .map(|(n, s)| CbVar {
            name: n.to_string(),
            offset: offset(n) as u32,
            size: *s,
            kind: VarKind::Float,
        })
        .collect();
    CbWriter::new(&CbLayout {
        name: "PerGeometry".into(),
        slot: 2,
        size: (offset("TextureProj") + 48) as u32,
        vars,
    })
}

fn floats(w: &CbWriter, name: &str) -> Vec<f32> {
    let (at, n) = (offset(name), FIELDS.iter().find(|f| f.0 == name).unwrap().1);
    w.bytes()[at..at + n as usize]
        .chunks(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

fn flags(w: &CbWriter) -> u32 {
    let at = offset("PBRFlags");
    u32::from_le_bytes(w.bytes()[at..at + 4].try_into().unwrap())
}

#[test]
fn constants_from_layer() {
    let mut w = writer();
    write_projected(&mut w, &ash(), true, &IDENT);
    assert_eq!(floats(&w, "ProjectedUVParams"), [0.4, 0.0, 0.05, 0.5]);
    assert_eq!(floats(&w, "ProjectedUVParams2"), [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(floats(&w, "ProjectedUVParams3"), [0.2, 0.8, 0.0, 1.0]);
    assert_eq!(floats(&w, "MaterialObjectRGBScale"), [0.66, 0.63, 0.63]);
    assert_eq!(floats(&w, "ParallaxOccData"), [0.9, 0.04, 0.0, 0.0]);
    assert_eq!(flags(&w) & (1 << 12), 0);
    assert_eq!(floats(&w, "SparkleParams"), [0.0; 4]);
    assert_eq!(
        floats(&w, "TextureProj"),
        [0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]
    );
    // Not PBR: the PBR-only fields stay as they were.
    let mut v = writer();
    write_projected(&mut v, &ash(), false, &IDENT);
    assert_eq!(floats(&v, "ProjectedUVParams"), [0.4, 0.0, 0.05, 0.5]);
    assert_eq!(floats(&v, "MaterialObjectRGBScale"), [0.0; 3]);
    assert_eq!(floats(&v, "ProjectedColorScale"), [0.66, 0.63, 0.63]);
    assert_eq!(floats(&v, "ProjectedRoughness"), [0.9]);
    assert_eq!(floats(&v, "ProjectedSpecularLevel"), [0.04]);
    assert_eq!(floats(&v, "ProjectedGlintEnabled"), [0.0]);
    let mut g = writer();
    write_projected(&mut g, &snow(), false, &IDENT);
    assert_eq!(floats(&g, "ProjectedGlintEnabled")[0].to_bits(), 1);
    let mut p = writer();
    write_projected(&mut p, &snow(), true, &IDENT);
    assert_eq!(
        floats(&g, "ProjectedGlintParameters"),
        floats(&p, "SparkleParams")
    );
    assert_eq!(floats(&v, "ParallaxOccData"), [0.0; 4]);
}

/// Note IO3: XPMF's `tilesPerNoiseTile`, in f32: with `freq = 1/N`, a tile size W gives `1 / (W * freq)` texture tiles
/// per noise tile, used only when finite and above 0; otherwise the captured 0.2 / 0.8 stay.
#[test]
fn projected_uv_params_3_follow_the_profile_tile_sizes() {
    let uv3 = |l: &ProjectedLayer| {
        let mut w = writer();
        write_projected(&mut w, l, true, &IDENT);
        floats(&w, "ProjectedUVParams3")
    };
    let with = |n: f32, m: Option<f32>, d: Option<f32>| ProjectedLayer {
        noise_uv_scale: n,
        material_uv_scale: m,
        detail_uv_scale: d,
        ..ash()
    };
    // Hand values: 1 / (80 * (1/60)) = 0.75, 1 / (20 * (1/60)) = 3.
    assert_eq!(
        uv3(&with(60.0, Some(80.0), Some(20.0))),
        [0.75, 3.0, 0.0, 1.0]
    );
    assert_eq!(
        uv3(&with(30.0, Some(80.0), Some(20.0))),
        [0.375, 1.5, 0.0, 1.0]
    );
    // The f32 operation order is upstream's `1 / (W * (1 / N))`: N / W would give 0x3f19999a.
    assert_eq!(uv3(&with(48.0, Some(80.0), None))[0].to_bits(), 0x3f19_9999);
    // Each override alone leaves the other at its captured value.
    assert_eq!(uv3(&with(60.0, Some(80.0), None)), [0.75, 0.8, 0.0, 1.0]);
    assert_eq!(uv3(&with(60.0, None, Some(20.0))), [0.2, 3.0, 0.0, 1.0]);
    assert_eq!(uv3(&with(60.0, None, None)), [0.2, 0.8, 0.0, 1.0]);
    // No usable noise frequency (a scale that is not positive) or an unusable result: the captured values.
    assert_eq!(
        uv3(&with(0.0, Some(80.0), Some(20.0))),
        [0.2, 0.8, 0.0, 1.0]
    );
    assert_eq!(
        uv3(&with(-3.0, Some(80.0), Some(20.0))),
        [0.2, 0.8, 0.0, 1.0]
    );
    assert_eq!(
        uv3(&with(60.0, Some(0.0), Some(f32::INFINITY))),
        [0.2, 0.8, 0.0, 1.0]
    );
    assert_eq!(
        uv3(&with(60.0, Some(-1.0), Some(f32::NAN))),
        [0.2, 0.8, 0.0, 1.0]
    );
}

/// Row 2 is the model's row 2, so the VS's `mul(World3x3, TextureProj[2])` is world up for a rotated, scaled
/// static (Note GZ2); rows 0 and 1 stay as captured.
#[test]
fn texture_proj_row_2_is_world_up() {
    // 90° about X (y → z, z → −y), scale 2, translated: the translation never reaches row 2's xyz.
    let model = [
        [2.0, 0.0, 0.0, 5.0],
        [0.0, 0.0, -2.0, 6.0],
        [0.0, 2.0, 0.0, 7.0],
    ];
    let mut w = writer();
    write_projected(&mut w, &ash(), true, &model);
    let t = floats(&w, "TextureProj");
    assert_eq!(t[..8], [0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0]);
    assert_eq!(t[8..], [0.0, 2.0, 0.0, 0.0]);
    let world_dir: Vec<f32> = model
        .iter()
        .map(|r| r[0] * t[8] + r[1] * t[9] + r[2] * t[10])
        .collect();
    assert_eq!(world_dir, [0.0, 0.0, 4.0], "s²·up");
}

#[test]
fn snow_glint_constants() {
    let mut w = writer();
    w.set_u32("PBRFlags", &[4]);
    write_projected(&mut w, &snow(), true, &IDENT);
    assert_eq!(floats(&w, "SparkleParams"), [1.0, 27.0, 1.0, 5.0]);
    assert_eq!(flags(&w), 4 | (1 << 12), "ORed into the material's flags");
    assert_eq!(
        floats(&w, "ProjectedUVParams"),
        [0.35, 0.0, 1.0 / 48.0, 0.4]
    );
    // A vanilla shape gets no glint.
    let mut v = writer();
    write_projected(&mut v, &snow(), false, &IDENT);
    assert_eq!(flags(&v), 0);
    assert_eq!(floats(&v, "SparkleParams"), [0.0; 4]);
}

#[test]
fn zero_noise_scale_is_finite() {
    for scale in [0.0, -3.0] {
        let mut w = writer();
        let l = ProjectedLayer {
            noise_uv_scale: scale,
            ..snow()
        };
        write_projected(&mut w, &l, true, &IDENT);
        assert_eq!(floats(&w, "ProjectedUVParams")[2], 0.0);
        for (n, _) in FIELDS.iter().filter(|f| f.0 != "PBRFlags") {
            assert!(floats(&w, n).iter().all(|x| x.is_finite()), "{n}");
        }
    }
}

/// R1: the paths `set_projected_layer` could not resolve; empty once the layer is off.
#[test]
fn projected_missing_lists_unresolved_paths() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = common::renderer(cache.path(), common::FLAT);
    assert!(r.projected_missing().is_empty());
    let white = common::dds_rgba8(1, 1, &[[255; 4]]);
    let only_diffuse = |p: &str| (p == DIFFUSE).then(|| white.clone());
    r.set_projected_layer(Some(ash()), &only_diffuse);
    assert_eq!(
        r.projected_missing(),
        [
            "textures/effects/projectednormal.dds",
            "textures/effects/projectednormaldetail.dds",
            "textures/effects/projectednoise.dds"
        ]
    );
    // Undecodable bytes count as unresolved: the register shows its fallback either way.
    r.set_projected_layer(None, &|_| None);
    assert!(r.projected_missing().is_empty());
    r.set_projected_layer(Some(ash()), &|_| Some(vec![1, 2, 3]));
    assert_eq!(r.projected_missing().len(), 4);
    r.set_projected_layer(None, &|_| None);
    assert!(r.projected_missing().is_empty());
}

/// Every projected register binds its resolved texture, not the fallback (review I2): the stand-in's
/// STANDIN_PROJECTED returns r = 0.5·t3 + 0.25·t11, g = 0.5·t8, b = 0.5·t10, and a black texture at one path moves
/// only that register's term. The installed CS optimises the t8/t10 samples of a flat quad away, so this is the
/// check for those two.
#[test]
fn projected_registers_bind_resolved_textures() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = common::renderer(
        cache.path(),
        &[common::FLAT, &["STANDIN_PROJECTED"]].concat(),
    );
    let parsed = render3d::ParsedNif {
        shapes: vec![common::plane_shape(0, common::IDENT, [0.0; 3], 0)],
        ..Default::default()
    };
    let rep = r.load_parsed(&parsed, &|_| None);
    assert!(rep.compile_errors.is_empty(), "{rep:?}");
    let frame = |r: &mut Renderer, black: Option<&str>| {
        let dds = common::dds_rgba8(1, 1, &[[0, 0, 0, 255]]);
        r.set_projected_layer(None, &|_| None);
        r.set_projected_layer(Some(ash()), &|p| (Some(p) == black).then(|| dds.clone()));
        assert_eq!(r.shapes()[0].status, ShapeStatus::Drawing);
        centre(&r.render(&Scene::neutral(), 32, 32).unwrap(), 32, 32)
    };
    // Fallbacks: t3 white, t11 mid grey (128), t8/t10 flat normal (r = 128).
    let base = frame(&mut r, None);
    let near = |a: u8, b: f32| (f32::from(a) - b).abs() <= 2.0;
    assert!(
        near(base[0], 255.0 * (0.5 + 0.25 * 128.0 / 255.0))
            && near(base[1], 64.0)
            && near(base[2], 64.0),
        "{base:?}"
    );
    for (path, want) in [
        (DIFFUSE, [255.0 * 0.25 * 128.0 / 255.0, 64.0, 64.0]),
        ("textures/effects/projectednoise.dds", [127.5, 64.0, 64.0]),
        (
            "textures/effects/projectednormal.dds",
            [base[0].into(), 0.0, 64.0],
        ),
        (
            "textures/effects/projectednormaldetail.dds",
            [base[0].into(), 64.0, 0.0],
        ),
    ] {
        let px = frame(&mut r, Some(path));
        assert!(
            (0..3).all(|c| near(px[c], want[c])),
            "{path}: {px:?} want {want:?}"
        );
    }
}

/// With the layer on, an edit that makes it stop or start applying is a permutation (review I3): `classify` alone
/// sees no define change for type 0 ↔ 14 or a vanilla SLSF2.24 toggle. The stand-in reflects t3 only under PROJECTED_UV,
/// so the rebuilt draw's bindings show which program it has.
#[test]
fn eligibility_flip_is_a_permutation() {
    use render3d::{classify, EditKind};
    let cache = tempfile::tempdir().unwrap();
    let mut r = common::renderer(
        cache.path(),
        &[common::FLAT, &["STANDIN_PROJECTED"]].concat(),
    );
    let shape = common::plane_shape(0, common::IDENT, [0.0; 3], 0);
    let plain = shape.material.clone();
    let mut pbr_plain = plain.clone();
    pbr_plain.slsf2 |= 1 << 23;
    let parsed = render3d::ParsedNif {
        shapes: vec![shape],
        ..Default::default()
    };
    r.set_projected_layer(Some(ash()), &|_| None);
    let rep = r.load_parsed(&parsed, &|_| None);
    assert!(rep.compile_errors.is_empty(), "{rep:?}");
    let projected = |r: &mut Renderer| {
        assert_eq!(r.shapes()[0].status, ShapeStatus::Drawing);
        let (ps, ..) = r.draw_diag(ShapeId(0)).unwrap();
        let has = ps.iter().any(|(k, _)| k == "PROJECTED_UV");
        // t3 is in the draw only when its program has PROJECTED_UV; then it holds the white fallback.
        let t3 = r.draw_default_at(ShapeId(0), 3);
        assert_eq!(t3.is_some(), has, "{ps:?}");
        if has {
            assert_eq!(t3.unwrap().1, [255; 4]);
        }
        has
    };
    assert!(projected(&mut r));
    let mut sparkle = plain.clone();
    sparkle.shader_type = 14;
    let mut mlp = plain.clone();
    mlp.slsf2 |= 1 << 24;
    for (from, to) in [(&plain, &sparkle), (&plain, &mlp)] {
        // Without the layer these edits are cbuffer-only.
        assert_eq!(classify(from, to, &[], false), EditKind::Cbuffer);
        assert_eq!(
            r.set_material(ShapeId(0), from.clone(), &|_| None)
                .map(|_| ()),
            Ok(())
        );
        assert!(projected(&mut r));
        assert_eq!(
            r.set_material(ShapeId(0), to.clone(), &|_| None),
            Ok(EditKind::Permutation)
        );
        assert!(!projected(&mut r));
        assert_eq!(
            r.set_material(ShapeId(0), from.clone(), &|_| None),
            Ok(EditKind::Permutation)
        );
        assert!(projected(&mut r));
    }
    // A PBR coat (SLSF2.24) keeps the layer (Note GZ1): the toggle stays a cbuffer edit.
    let mut coat = pbr_plain.clone();
    coat.slsf2 |= 1 << 24;
    assert!(r
        .set_material(ShapeId(0), pbr_plain.clone(), &|_| None)
        .is_ok());
    assert!(projected(&mut r));
    assert_eq!(
        r.set_material(ShapeId(0), coat, &|_| None),
        Ok(EditKind::Cbuffer)
    );
    assert!(projected(&mut r));
}

// ---- render_projected_*: the bundled CS; run alone with --test-threads=1. ----

fn cs_renderer(cache: &std::path::Path) -> Option<Renderer> {
    Some(Renderer::with_source(render3d::ShaderSource::Bundled, cache.to_path_buf()).unwrap())
}

/// The built-in plane turned to face +Z (x, y, z) → (x, −z, y): normals, tangents and bitangents together, so the
/// tangent frame keeps its handedness. Identity world, as a NIF static at the origin.
fn up_quad(id: u32, m: MaterialState) -> render3d::ParsedShape {
    let mut mesh = render3d::builtin_mesh(render3d::Builtin::Plane);
    let rot = |v: &mut [f32; 3]| *v = [v[0], -v[2], v[1]];
    mesh.positions.iter_mut().for_each(rot);
    mesh.normals.iter_mut().for_each(rot);
    mesh.tangents.iter_mut().for_each(rot);
    mesh.bitangents.iter_mut().for_each(rot);
    render3d::ParsedShape {
        id: ShapeId(id),
        name: format!("quad{id}").into(),
        mesh: std::sync::Arc::new(mesh),
        world: common::IDENT,
        material: m,
    }
}

/// Type 0 PBR, mid-grey base colour at slot 0, an RMAOS at slot 5 that matches the ash layer's roughness 0.9 and
/// specular 0.04 (so the layer changes only the colour), depth test and write on. Glossiness is CS's specular-level
/// scale on PBR (`rawRMAOS.w *= PBRParams1.z`, Lighting.hlsl:1439): the vanilla default 80 would make it 3.2 and the
/// diffuse black.
fn grey_pbr() -> MaterialState {
    let mut m = pbr();
    m.params.glossiness = 1.0;
    m.slsf1 |= 1 << 31;
    m.slsf2 |= 1;
    m.set_slot_raw(0, r"textures\test\grey.dds");
    m.set_slot_raw(5, r"textures\test\grey_rmaos.dds");
    m
}

fn grey_textures(p: &str) -> Option<Vec<u8>> {
    match p {
        "textures/test/grey.dds" => Some(common::dds_rgba8(1, 1, &[[128, 128, 128, 255]])),
        "textures/test/grey_rmaos.dds" => Some(common::dds_rgba8(1, 1, &[[230, 0, 255, 10]])),
        _ => None,
    }
}

/// Looking down at the origin from above, white light from above, grey ambient: an unprojected grey quad reads
/// grey, so any red-over-blue comes from the layer.
fn top_scene() -> Scene {
    Scene {
        camera: Camera::Orbit {
            target: [0.0; 3],
            yaw: render3d::scene::AUTO_YAW,
            pitch: 1.3,
            distance: 120.0,
        },
        dir_light: DirLight {
            direction: [0.0, 0.0, 1.0],
            color: [2.0; 3],
        },
        ambient6: [[0.2; 3]; 6],
        ..Scene::neutral()
    }
}

fn centre(px: &[u8], w: u32, h: u32) -> [u8; 4] {
    let at = ((h / 2 * w + w / 2) * 4) as usize;
    px[at..at + 4].try_into().unwrap()
}

#[test]
fn render_projected_tints_up_faces() {
    let cache = tempfile::tempdir().unwrap();
    let Some(mut r) = cs_renderer(cache.path()) else {
        return;
    };
    let parsed = render3d::ParsedNif {
        shapes: vec![up_quad(0, grey_pbr())],
        ..Default::default()
    };
    let rep = r.load_parsed(&parsed, &grey_textures);
    assert!(
        rep.errors.is_empty() && rep.compile_errors.is_empty(),
        "{rep:?}"
    );
    let (w, h) = (128, 128);
    let off = centre(&r.render(&top_scene(), w, h).unwrap(), w, h);
    let white = common::dds_rgba8(1, 1, &[[255; 4]]);
    r.set_projected_layer(Some(ash()), &|p| (p == DIFFUSE).then(|| white.clone()));
    assert_eq!(r.shapes()[0].status, ShapeStatus::Drawing);
    assert_eq!(r.projected_missing().len(), 3);
    let on = centre(&r.render(&top_scene(), w, h).unwrap(), w, h);
    println!("off {off:?} on {on:?}");
    assert!(
        (off[0] as i32 - off[2] as i32).abs() <= 2,
        "grey without the layer: {off:?}"
    );
    assert!(
        on[0] < off[0],
        "darker, toward white × scale (0.66 is a gamma value: 0.40 under the quad's 0.5): {off:?} → {on:?}"
    );
    assert!(on[0] > on[2], "red over blue (0.66 vs 0.63): {on:?}");
    assert_eq!(
        r.draw_cb_floats(ShapeId(0), "MaterialObjectRGBScale"),
        Some(vec![0.66, 0.63, 0.63, -1.0])
    );
    // A load keeps the layer and its textures; the fallbacks are not load-report missing textures (R1 lists them).
    let rep = r.load_parsed(&parsed, &grey_textures);
    assert!(rep.missing_textures.is_empty(), "{rep:?}");
    assert_eq!(centre(&r.render(&top_scene(), w, h).unwrap(), w, h), on);
    // Off again: the old look returns.
    r.set_projected_layer(None, &|_| None);
    assert_eq!(centre(&r.render(&top_scene(), w, h).unwrap(), w, h), off);
    // A resolved non-white diffuse is what the layer shows (review I2): red keeps, green and blue drop.
    let red = common::dds_rgba8(1, 1, &[[255, 64, 64, 255]]);
    r.set_projected_layer(Some(ash()), &|p| (p == DIFFUSE).then(|| red.clone()));
    let on_red = centre(&r.render(&top_scene(), w, h).unwrap(), w, h);
    println!("on_red {on_red:?}");
    assert!(
        on_red[1] + 30 < on[1]
            && on_red[2] + 30 < on[2]
            && (on_red[0] as i32 - on[0] as i32).abs() <= 2,
        "{on:?} → {on_red:?}"
    );
    // A resolved noise texture moves the coverage: with bias 0.9 the grey fallback noise (0.5) gives
    // projWeight 0.1 − 0.4·0.5 < −0.1, so no layer; a black noise map gives 0.1, a full layer.
    let edge = ProjectedLayer {
        falloff_bias: 0.9,
        ..ash()
    };
    r.set_projected_layer(None, &|_| None);
    r.set_projected_layer(Some(edge.clone()), &|p| (p == DIFFUSE).then(|| red.clone()));
    let grey_noise = centre(&r.render(&top_scene(), w, h).unwrap(), w, h);
    let black = common::dds_rgba8(1, 1, &[[0, 0, 0, 255]]);
    r.set_projected_layer(None, &|_| None);
    r.set_projected_layer(Some(edge), &|p| match p {
        DIFFUSE => Some(red.clone()),
        "textures/effects/projectednoise.dds" => Some(black.clone()),
        _ => None,
    });
    let black_noise = centre(&r.render(&top_scene(), w, h).unwrap(), w, h);
    println!("grey noise {grey_noise:?} black noise {black_noise:?}");
    assert!(
        (0..3).all(|c| (grey_noise[c] as i32 - off[c] as i32).abs() <= 1),
        "no coverage with the fallback noise: {off:?} vs {grey_noise:?}"
    );
    assert!(
        (0..3).all(|c| (black_noise[c] as i32 - on_red[c] as i32).abs() <= 1),
        "full coverage with the black noise: {on_red:?} vs {black_noise:?}"
    );
}

/// Note GZ on the bundled CS: a plane turned to face up by its NIF rotation (not its vertices) takes the layer as
/// `up_quad` does (GZ2), and a PBR coat (SLSF2.24) compiles with `PROJECTED_UV` and takes it too (GZ1).
#[test]
fn render_projected_rotated_static_and_coat() {
    let cache = tempfile::tempdir().unwrap();
    let Some(mut r) = cs_renderer(cache.path()) else {
        return;
    };
    let mut turned = up_quad(0, grey_pbr());
    turned.mesh = std::sync::Arc::new(render3d::builtin_mesh(render3d::Builtin::Plane));
    turned.world = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
    ];
    let mut coat = grey_pbr();
    coat.slsf2 |= 1 << 24;
    let white = common::dds_rgba8(1, 1, &[[255; 4]]);
    let (w, h) = (128, 128);
    let mut off_on = |shape: render3d::ParsedShape| {
        r.set_projected_layer(None, &|_| None);
        let parsed = render3d::ParsedNif {
            shapes: vec![shape],
            ..Default::default()
        };
        let rep = r.load_parsed(&parsed, &grey_textures);
        assert!(rep.compile_errors.is_empty(), "{rep:?}");
        let off = centre(&r.render(&top_scene(), w, h).unwrap(), w, h);
        r.set_projected_layer(Some(ash()), &|p| (p == DIFFUSE).then(|| white.clone()));
        assert_eq!(r.shapes()[0].status, ShapeStatus::Drawing);
        let (ps, ..) = r.draw_diag(ShapeId(0)).unwrap();
        assert!(ps.iter().any(|(k, _)| k == "PROJECTED_UV"), "{ps:?}");
        (off, centre(&r.render(&top_scene(), w, h).unwrap(), w, h))
    };
    let (_, up) = off_on(up_quad(0, grey_pbr()));
    let (_, rotated) = off_on(turned);
    println!("up {up:?} rotated {rotated:?}");
    assert!(
        (0..3).all(|c| (up[c] as i32 - rotated[c] as i32).abs() <= 2),
        "{up:?} vs {rotated:?}"
    );
    let mut coat11 = coat.clone();
    coat11.shader_type = 11;
    let (off, on) = off_on(up_quad(0, coat));
    println!("coat off {off:?} on {on:?}");
    assert!(on[0] < off[0] && on[0] > on[2], "{off:?} → {on:?}");
    // A type 11 coat (its MultiLayer floats load only for type 11; Note GZ3) draws the same.
    let (off11, on11) = off_on(up_quad(0, coat11));
    println!("type 11 coat off {off11:?} on {on11:?}");
    assert_eq!((off11, on11), (off, on));
}

/// The layer lies on what faces up now, not on what did when the mesh was loaded (Note KU).
#[test]
fn render_projected_follows_a_shape_that_turns() {
    let cache = tempfile::tempdir().unwrap();
    let Some(mut r) = cs_renderer(cache.path()) else {
        return;
    };
    let mut wall = up_quad(0, grey_pbr());
    wall.mesh = std::sync::Arc::new(render3d::builtin_mesh(render3d::Builtin::Plane));
    wall.world = IDENT;
    let lies = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
    ];
    let red = common::dds_rgba8(1, 1, &[[255, 0, 0, 255]]);
    let mut shot = |world: Option<[[f32; 4]; 3]>, places: &[render3d::Place]| {
        let mut s = wall.clone();
        s.world = world.unwrap_or(IDENT);
        let parsed = render3d::ParsedNif {
            shapes: vec![s],
            ..Default::default()
        };
        r.set_projected_layer(Some(ash()), &|p| (p == DIFFUSE).then(|| red.clone()));
        r.load_parsed(&parsed, &grey_textures);
        r.set_places(places);
        centre(&r.render(&top_scene(), 64, 64).unwrap(), 64, 64)
    };
    let turned = render3d::Place {
        id: ShapeId(0),
        world: lies,
        hidden: false,
        bones: None,
    };
    let want = shot(Some(lies), &[]);
    assert!(want[0] > want[1], "the layer is red: {want:?}");
    assert_eq!(shot(None, &[turned]), want);
}

/// CS 2 decodes the projected diffuse itself unless its format already does: an sRGB file and a plain one with the
/// same bytes draw the same.
#[test]
fn render_projected_srgb_diffuse_is_decoded_once() {
    let cache = tempfile::tempdir().unwrap();
    let Some(mut r) = cs_renderer(cache.path()) else {
        return;
    };
    let parsed = render3d::ParsedNif {
        shapes: vec![up_quad(0, grey_pbr())],
        ..Default::default()
    };
    let rep = r.load_parsed(&parsed, &grey_textures);
    assert!(
        rep.errors.is_empty() && rep.compile_errors.is_empty(),
        "{rep:?}"
    );
    let (w, h) = (128, 128);
    let off = centre(&r.render(&top_scene(), w, h).unwrap(), w, h);
    let mut with = |srgb: bool| {
        let bytes = common::dds_rgba8_dx10(1, 1, &[[188, 188, 188, 255]], srgb);
        r.set_projected_layer(None, &|_| None);
        r.set_projected_layer(Some(ash()), &|p| (p == DIFFUSE).then(|| bytes.clone()));
        centre(&r.render(&top_scene(), w, h).unwrap(), w, h)
    };
    let (a, b) = (with(false), with(true));
    println!("plain {a:?} sRGB {b:?}");
    assert!(
        (0..3).all(|c| (a[c] as i32 - b[c] as i32).abs() <= 1),
        "{a:?} vs {b:?}"
    );
    assert!(a[0] + 20 < off[0], "the layer is drawn: {a:?} vs {off:?}");
}

/// An edit between a type the layer is PBR on and one it isn't changes the program.
#[test]
fn render_projected_type_edit_compiles_the_pbr_layer() {
    let cache = tempfile::tempdir().unwrap();
    let Some(mut r) = cs_renderer(cache.path()) else {
        return;
    };
    let mut m = MaterialState::builtin_default();
    let parsed = render3d::ParsedNif {
        shapes: vec![up_quad(0, m.clone())],
        ..Default::default()
    };
    r.set_projected_layer(Some(ash()), &|_| None);
    r.load_parsed(&parsed, &grey_textures);
    for t in [7, 0, 9, 13] {
        m.shader_type = t;
        assert_eq!(
            r.set_material(ShapeId(0), m.clone(), &|_| None),
            Ok(render3d::EditKind::Permutation),
            "type {t}"
        );
    }
}

/// The layer's roughness reaches an ordinary mesh: a smooth one shines where a rough one does not.
#[test]
fn render_projected_is_pbr_on_an_ordinary_mesh() {
    let cache = tempfile::tempdir().unwrap();
    let Some(mut r) = cs_renderer(cache.path()) else {
        return;
    };
    let mut m = MaterialState::builtin_default();
    m.set_slot_raw(0, r"textures\test\grey.dds");
    m.params.specular_strength = 0.0;
    let mut scene = top_scene();
    scene.dir_light.color = [0.4; 3];
    let parsed = render3d::ParsedNif {
        shapes: vec![up_quad(0, m)],
        ..Default::default()
    };
    let (w, h) = (128, 128);
    let mut with = |roughness: f32| {
        r.set_projected_layer(Some(ProjectedLayer { roughness, ..ash() }), &|_| None);
        let rep = r.load_parsed(&parsed, &grey_textures);
        assert!(
            rep.errors.is_empty() && rep.compile_errors.is_empty(),
            "{rep:?}"
        );
        centre(&r.render(&scene, w, h).unwrap(), w, h)
    };
    let (smooth, rough) = (with(0.3), with(1.0));
    println!("smooth {smooth:?} rough {rough:?}");
    assert!(
        smooth[0] as u32 > rough[0] as u32 + 3,
        "{smooth:?} vs {rough:?}"
    );
}

#[test]
fn render_projected_skips_skinned() {
    let cache = tempfile::tempdir().unwrap();
    let Some(mut r) = cs_renderer(cache.path()) else {
        return;
    };
    let mut parsed = render3d::parse(&common::fixture("TestNifFile_Skinned_SE.nif"));
    let skinned: Vec<ShapeId> = parsed
        .shapes
        .iter()
        .filter(|s| s.material.skinned)
        .map(|s| s.id)
        .collect();
    assert!(!skinned.is_empty());
    parsed.shapes.push(up_quad(9999, grey_pbr()));
    r.set_projected_layer(Some(ash()), &|_| None);
    let rep = r.load_parsed(&parsed, &grey_textures);
    assert!(rep.compile_errors.is_empty(), "{rep:?}");
    for id in &skinned {
        let s = r.shapes().into_iter().find(|s| s.id == *id).unwrap();
        assert_eq!(s.status, ShapeStatus::Drawing, "{}", s.name);
        let (ps, ..) = r.draw_diag(*id).unwrap();
        assert!(!ps.iter().any(|(k, _)| k == "PROJECTED_UV"), "{ps:?}");
    }
    let (ps, ..) = r.draw_diag(ShapeId(9999)).unwrap();
    assert!(ps.iter().any(|(k, _)| k == "PROJECTED_UV"), "{ps:?}");
    r.render(&top_scene(), 64, 64).unwrap();
}

/// A new device gets the layer's textures again, and deferred mode stays on: the next load draws the same picture.
#[test]
fn render_projected_layer_and_deferred_survive_a_new_device() {
    let cache = tempfile::tempdir().unwrap();
    let Some(mut r) = cs_renderer(cache.path()) else {
        return;
    };
    let parsed = render3d::ParsedNif {
        shapes: vec![up_quad(0, grey_pbr())],
        ..Default::default()
    };
    let red = common::dds_rgba8(1, 1, &[[255, 0, 0, 255]]);
    r.set_deferred(true).unwrap();
    r.set_projected_layer(Some(ash()), &|p| (p == DIFFUSE).then(|| red.clone()));
    r.load_parsed(&parsed, &grey_textures);
    let before = r.render(&top_scene(), 64, 64).unwrap();

    r.rebuild_device_on(render3d::device::Gpu::new_warp().unwrap())
        .unwrap();
    let rep = r.load_parsed(&parsed, &grey_textures);
    assert!(rep.compile_errors.is_empty(), "{rep:?}");
    assert_eq!(r.projected_missing().len(), 3);
    let (ps, ..) = r.draw_diag(ShapeId(0)).unwrap();
    for define in ["DEFERRED", "PROJECTED_UV"] {
        assert!(ps.iter().any(|(k, _)| k == define), "{define}: {ps:?}");
    }
    let after = r.render(&top_scene(), 64, 64).unwrap();
    assert!(before == after, "the picture changed with the device");
}

#[test]
fn render_projected_value_edit_is_cbuffer_only() {
    let cache = tempfile::tempdir().unwrap();
    let Some(mut r) = cs_renderer(cache.path()) else {
        return;
    };
    let parsed = render3d::ParsedNif {
        shapes: vec![up_quad(0, grey_pbr())],
        ..Default::default()
    };
    r.set_projected_layer(Some(ash()), &|_| None);
    let rep = r.load_parsed(&parsed, &grey_textures);
    assert!(rep.compile_errors.is_empty(), "{rep:?}");
    r.set_async_compile(true);
    let files = common::cache_files(cache.path());
    r.set_projected_layer(
        Some(ProjectedLayer {
            roughness: 0.3,
            ..ash()
        }),
        &|_| None,
    );
    assert!(r.take_jobs().is_empty(), "no compile");
    assert_eq!(common::cache_files(cache.path()), files);
    assert_eq!(r.shapes()[0].status, ShapeStatus::Drawing);
    assert_eq!(
        r.draw_cb_floats(ShapeId(0), "ParallaxOccData").unwrap()[0],
        0.3
    );
    // Glint on is a permutation (GLINT): a job, the old draw stays on screen.
    r.set_projected_layer(Some(snow()), &|_| None);
    let jobs = r.take_jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(
        r.shapes()[0].status,
        ShapeStatus::Pending {
            showing_previous: true
        }
    );
    // The snow program compiles and draws, with CS's glint noise map at t20 (128×128 RGBA32F, DXGI 2).
    for j in jobs {
        assert!(r.apply_compiled(render3d::run_job(j)));
    }
    assert_eq!(r.shapes()[0].status, ShapeStatus::Drawing);
    let (ps, refl, srvs) = r.draw_diag(ShapeId(0)).unwrap();
    assert!(ps.iter().any(|(k, _)| k == "GLINT"), "{ps:?}");
    assert!(
        refl.unwrap().srvs.iter().any(|s| s.1 == 20),
        "the GLINT PS reads t20"
    );
    assert!(srvs.contains(&(20, 2)), "{srvs:?}");
    assert_eq!(
        r.draw_cb_floats(ShapeId(0), "SparkleParams"),
        Some(vec![1.0, 27.0, 1.0, 5.0])
    );
    let px = r.render(&top_scene(), 64, 64).unwrap();
    assert!(common::covered(&px) > 0, "the snow draw is on screen");
}
