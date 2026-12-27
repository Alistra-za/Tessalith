mod common;

use render3d::scene::Scene;
use render3d::textures::{default_for_register, register_for_slot};

#[test]
fn slot_register_tables() {
    assert_eq!(register_for_slot(0, false, false, 0), Some(0));
    assert_eq!(register_for_slot(2, false, false, 2), Some(6));
    assert_eq!(register_for_slot(5, false, true, 2), Some(12));
    assert_eq!(register_for_slot(5, false, true, 7), Some(2));
    assert_eq!(register_for_slot(1, false, false, 4), Some(4));
    assert_eq!(register_for_slot(11, false, false, 6), Some(8));
    assert_eq!(register_for_slot(0, true, false, 5), Some(5));
    assert_eq!(register_for_slot(0, true, false, 6), Some(9));
    assert_eq!(register_for_slot(0, true, false, 7), Some(12));
    assert_eq!(default_for_register(1), [128, 128, 255, 255]);
    // Capture-confirmed rows (frame11178, see register_for_slot docs).
    assert_eq!(register_for_slot(4, false, false, 2), Some(12)); // Arch_Head _sk
    assert_eq!(register_for_slot(6, false, false, 7), Some(9)); // Lashes lash_flow
    assert_eq!(register_for_slot(0, true, false, 3), Some(4)); // Moisture m_p
    assert_eq!(register_for_slot(0, true, false, 4), None);
}

fn lit(px: &[u8]) -> usize {
    px.chunks(4)
        .filter(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 30)
        .count()
}

/// Note GT: the bundled CS tree.
#[test]
fn renders_fixture_nonblack_with_defaults() {
    let fp = render3d::ShaderSource::Bundled;
    let cache = tempfile::tempdir().unwrap();
    let mut r = render3d::Renderer::with_source(fp, cache.path().to_path_buf()).unwrap();
    let nif = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Furniture_Col_SE.nif"
    ))
    .unwrap();
    let rep = r.load(&nif, &|_| None);
    assert!(rep.compile_errors.is_empty(), "{:?}", rep.compile_errors);
    assert!(rep.errors.is_empty(), "{:?}", rep.errors);
    assert!(rep.shapes > 0);
    let px = r.render(&Scene::neutral(), 256, 256).unwrap();
    let lit = lit(&px);
    assert!(
        lit > 256 * 256 / 50,
        "object should cover >2% of the frame and be lit, got {lit} px"
    );
}

#[test]
fn missing_textures_use_defaults() {
    let fp = render3d::ShaderSource::Bundled;
    let cache = tempfile::tempdir().unwrap();
    let mut r = render3d::Renderer::with_source(fp, cache.path().to_path_buf()).unwrap();
    let nif = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Skinned_SE.nif"
    ))
    .unwrap();
    let rep = r.load(&nif, &|_| None);
    assert!(!rep.missing_textures.is_empty());
    assert!(rep.compile_errors.is_empty(), "{:?}", rep.compile_errors);
    assert!(rep.shapes > 0, "{rep:?}");
    let px = r.render(&Scene::neutral(), 128, 128).unwrap();
    assert!(lit(&px) > 0, "skinned shape with default textures renders");
}

#[test]
fn le_mesh_is_skipped() {
    let fp = render3d::ShaderSource::Bundled;
    let mut r = render3d::Renderer::with_source(fp, tempfile::tempdir().unwrap().keep()).unwrap();
    let nif = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Animated_LE.nif"
    ))
    .unwrap();
    let rep = r.load(&nif, &|_| None);
    assert!(rep.le_mesh);
    assert_eq!(rep.shapes, 0);
}

/// B8: the display encode brightens the same frame, and the timing is filled in.
#[test]
fn srgb_readback_and_timing() {
    let fp = render3d::ShaderSource::Bundled;
    let cache = tempfile::tempdir().unwrap();
    let mut r = render3d::Renderer::with_source(fp.clone(), cache.path().to_path_buf()).unwrap();
    let nif = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Furniture_Col_SE.nif"
    ))
    .unwrap();
    assert!(r.load(&nif, &|_| None).shapes > 0);
    let linear = r.render(&Scene::neutral(), 128, 128).unwrap();
    r.set_encode_srgb(true);
    let srgb = r.render(&Scene::neutral(), 128, 128).unwrap();
    let sum = |px: &[u8]| px.iter().map(|&v| v as u64).sum::<u64>();
    assert!(sum(&srgb) > sum(&linear));
    let t = r.last_timing();
    assert!(
        t.draw_ms >= 0.0 && t.gpu_ms >= 0.0 && t.readback_ms > 0.0,
        "{t:?}"
    );
}

/// Note GT: `Renderer::new` compiles the CS tree embedded in the exe. No `SDC_CS_SHADERS` and no MO2 variable is
/// read (run it with them unset: the constructor takes no folder), and the furniture's centre is lit.
#[test]
fn render_bundled_tree_draws_with_no_cs() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = render3d::Renderer::new(cache.path().to_path_buf()).unwrap();
    // The shipped renderer compiles the pinned CS under its default settings.
    let defaults = render3d::cs_settings::preview_defines(render3d::cs_settings::defaults(), true);
    assert_eq!(r.features(), defaults.as_slice());
    let nif = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Furniture_Col_SE.nif"
    ))
    .unwrap();
    let rep = r.load(&nif, &|_| None);
    assert!(rep.compile_errors.is_empty(), "{:?}", rep.compile_errors);
    assert!(rep.errors.is_empty(), "{:?}", rep.errors);
    assert!(rep.shapes > 0);
    let px = r.render(&Scene::neutral(), 256, 256).unwrap();
    // The furniture has a gap at the exact centre pixel: the central 64x64 block must be lit, a third of it here.
    let block = (96..160usize)
        .flat_map(|y| (96..160usize).map(move |x| (y * 256 + x) * 4))
        .filter(|&i| px[i..i + 3].iter().map(|&v| v as u32).sum::<u32>() > 30)
        .count();
    assert!(
        block > 64 * 64 / 10,
        "the centre is lit, got {block} of 4096"
    );
    assert!(lit(&px) > 256 * 256 / 50);
}

/// Note OB: a leaf that doesn't sway (vertex alpha 0) is drawn like one that does. Without Tree_Anim the alpha is
/// transparency, and the alpha test drops it.
#[test]
fn render_a_leaf_that_the_wind_leaves_alone() {
    const TREE: u32 = 1 << 29;
    let cache = tempfile::tempdir().unwrap();
    let mut r = render3d::Renderer::new(cache.path().to_path_buf()).unwrap();
    let mut pixels = |slsf2: u32, alpha: u8| {
        let mut leaf =
            common::plane_shape(0, common::IDENT, [0.5; 3], slsf2 | 1 | (1 << 4) | (1 << 5));
        let mut mesh = (*leaf.mesh).clone();
        mesh.colors = vec![[255, 255, 255, alpha]; mesh.positions.len()];
        leaf.mesh = std::sync::Arc::new(mesh);
        leaf.material.has_vertex_colors = true;
        leaf.material.alpha = Some(nif::props::Alpha {
            flags: 4844, // test, greater
            threshold: 128,
        });
        let parsed = render3d::ParsedNif {
            shapes: vec![leaf],
            ..Default::default()
        };
        let rep = r.load_parsed(&parsed, &|_| None);
        assert!(
            rep.errors.is_empty() && rep.compile_errors.is_empty(),
            "{rep:?}"
        );
        r.render(&Scene::neutral(), 128, 128).unwrap()
    };
    let still = pixels(TREE, 0);
    assert!(lit(&still) > 128 * 128 / 50, "{}", lit(&still));
    assert_eq!(still, pixels(TREE, 255), "the preview has no wind");
    let glass = pixels(0, 0);
    assert!(lit(&glass) < lit(&still) / 10, "{}", lit(&glass));
}

/// A card facing +Y, emissive `colour`, at `y`.
fn flat_card(id: u32, colour: [f32; 3], y: f32) -> render3d::ParsedShape {
    let world = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, y], common::IDENT[2]];
    common::plane_shape(id, world, colour, 1)
}

/// Looks at the origin from the +Y side, `pitch` radians above it.
fn front(pitch: f32) -> Scene {
    Scene {
        camera: render3d::scene::Camera::Orbit {
            target: [0.0; 3],
            yaw: std::f32::consts::PI,
            pitch,
            distance: 100.0,
        },
        ..Scene::neutral()
    }
}

fn loaded(
    cache: &std::path::Path,
    shapes: Vec<render3d::ParsedShape>,
    texture: Option<&[u8]>,
) -> (render3d::Renderer, render3d::LoadReport) {
    let mut r = common::renderer(cache, common::FLAT);
    let parsed = render3d::ParsedNif {
        shapes,
        ..Default::default()
    };
    let rep = r.load_parsed(&parsed, &|_| texture.map(<[u8]>::to_vec));
    assert!(
        rep.errors.is_empty() && rep.compile_errors.is_empty(),
        "{rep:?}"
    );
    (r, rep)
}

/// A shape out of reach is left out, so the camera still has a place for the others.
#[test]
fn a_shape_too_far_away_leaves_the_others_drawn() {
    let good = flat_card(0, [1.0, 0.0, 0.0], 0.0);
    let far = flat_card(1, [0.0, 1.0, 0.0], 1e20);
    let cache = tempfile::tempdir().unwrap();
    let (mut r, _) = loaded(cache.path(), vec![good.clone()], None);
    let (bounds, alone) = (r.bounds(), r.render(&front(0.0), 64, 64).unwrap());
    let (mut r, rep) = loaded(cache.path(), vec![good, far], None);
    assert_eq!(r.bounds(), bounds);
    assert_eq!(rep.shapes, 1);
    assert!(
        rep.warnings
            .iter()
            .any(|w| w.starts_with("plane1: not drawn")),
        "{:?}",
        rep.warnings
    );
    assert_eq!(r.render(&front(0.0), 64, 64).unwrap(), alone);
}

/// NIF clamp mode: bit 0 = V wraps, bit 1 = U wraps, as for effects. The texture's quarters are red, green over
/// blue, white, and the card shows it four times each way.
#[test]
fn a_lighting_shape_samples_by_its_clamp_mode() {
    const TEXELS: [[u8; 4]; 4] = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 255, 255],
    ];
    let dds = common::dds_rgba8(2, 2, &TEXELS);
    let card = |mode| {
        let mut s = flat_card(0, [0.0; 3], 0.0);
        s.material.params.uv_scale = [4.0, 4.0];
        s.material.params.texture_clamp_mode = mode;
        s.material.set_slot_raw(0, r"textures\quarters.dds");
        s
    };
    let cache = tempfile::tempdir().unwrap();
    let frame = |mode| {
        let (mut r, _) = loaded(cache.path(), vec![card(mode)], Some(&dds));
        r.render(&front(0.0), 64, 64).unwrap()
    };
    let sums = |px: &[u8]| [0, 1, 2].map(|c| common::channel(px, c));
    let [clamp, v_wraps, u_wraps, wrap] = [0, 1, 2, 3].map(|m| sums(&frame(m)));
    // Clamped both ways the last texel, white, covers most of the card.
    assert!(
        clamp[0] > wrap[0] && clamp[2] > wrap[2],
        "{clamp:?} {wrap:?}"
    );
    // V wraps: the right column, green over white. U wraps: the bottom row, blue beside white.
    assert!(v_wraps[1] > v_wraps[2], "{v_wraps:?}");
    assert!(u_wraps[2] > u_wraps[1], "{u_wraps:?}");

    // An edit changes it too.
    let (mut r, _) = loaded(cache.path(), vec![card(3)], Some(&dds));
    let m = card(0).material;
    r.set_material(render3d::ShapeId(0), m, &|_| Some(dds.clone()))
        .unwrap();
    assert_eq!(r.render(&front(0.0), 64, 64).unwrap(), frame(0));
}

/// A lighting decal is drawn a little nearer, as effect decals are, so the surface it lies on doesn't hide it:
/// blended (flags 0x00ED), alpha-tested only (0x12EC) and with no NiAlphaProperty.
#[test]
fn a_lighting_decal_is_drawn_over_its_surface() {
    let base = flat_card(0, [1.0, 0.0, 0.0], 0.0);
    for alpha in [Some((0x00ED, 0)), Some((0x12EC, 28)), None] {
        let over = |slsf1: u32| {
            // Just behind the surface: what rounding does to a decal in the same plane.
            let mut s = flat_card(1, [0.0, 1.0, 0.0], -0.05);
            s.material.slsf1 |= slsf1;
            s.material.alpha =
                alpha.map(|(flags, threshold)| nif::props::Alpha { flags, threshold });
            s
        };
        let cache = tempfile::tempdir().unwrap();
        let green = |slsf1| {
            let (mut r, _) = loaded(cache.path(), vec![base.clone(), over(slsf1)], None);
            common::channel(&r.render(&front(1.2), 128, 128).unwrap(), 1)
        };
        let (plain, decal, dynamic) = (green(0), green(1 << 26), green(1 << 27));
        assert!(
            decal > plain + 10_000,
            "{alpha:?}: decal {decal}, plain {plain}"
        );
        assert_eq!(dynamic, decal, "{alpha:?}");
    }
}
