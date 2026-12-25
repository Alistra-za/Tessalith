//! CS's Subsurface Scattering pass on skin (deferred frames).
mod common;

use nif::material::MaterialState;
use nif::props::LightingTrailer;
use render3d::cs_settings;
use render3d::scene::{Camera, DirLight, Scene};
use render3d::{ParsedNif, ParsedShape, Renderer, ShapeId};

const SIZE: u32 = 256;

/// A patch 0.75 units (1 cm) wide of `shader_type`, seen head on, its normal map turned to the light on the left half and
/// away from it on the right.
fn patch(shader_type: u32) -> ParsedNif {
    let mut mesh = render3d::builtin_mesh(render3d::Builtin::Plane);
    let wide = mesh
        .positions
        .iter()
        .map(|p| p[0].abs())
        .fold(0.0, f32::max);
    for p in &mut mesh.positions {
        *p = p.map(|v| v * 0.375 / wide);
    }
    let mut m = MaterialState::builtin_default();
    m.shader_type = shader_type;
    if shader_type == 5 {
        m.params.trailer = LightingTrailer::SkinTint([1.0; 3]);
    }
    m.params.specular_strength = 0.0;
    m.set_slot_raw(0, r"textures\test\white.dds");
    m.set_slot_raw(1, r"textures\test\half.dds");
    ParsedNif {
        shapes: vec![ParsedShape {
            id: ShapeId(0),
            name: "patch".into(),
            mesh: std::sync::Arc::new(mesh),
            world: common::IDENT,
            material: m,
        }],
        ..Default::default()
    }
}

/// The frame of `shader_type`'s patch with the feature on or off.
fn frame(shader_type: u32, on: bool) -> Vec<u8> {
    let cache = tempfile::tempdir().unwrap();
    let mut r =
        Renderer::with_source(render3d::ShaderSource::Bundled, cache.path().to_path_buf()).unwrap();
    let mut s = cs_settings::defaults().clone();
    if !on {
        assert!(s.loaded.remove("SubsurfaceScattering"));
    }
    r.set_settings(s);
    r.set_features_on(true);
    r.set_deferred(true).unwrap();
    // 128 px wide: the left half faces the light (+X in the map), the right half turns away.
    let normals: Vec<[u8; 4]> = (0..128)
        .map(|x| match x < 64 {
            true => [128, 128, 255, 255],
            false => [255, 128, 128, 255],
        })
        .collect();
    let rep = r.load_parsed(&patch(shader_type), &|p| match p {
        "textures/test/white.dds" => Some(common::dds_rgba8(1, 1, &[[200, 200, 200, 255]])),
        "textures/test/half.dds" => Some(common::dds_rgba8(128, 1, &normals)),
        _ => None,
    });
    assert!(
        rep.errors.is_empty() && rep.compile_errors.is_empty(),
        "{rep:?}"
    );
    let camera = Camera::Orbit {
        target: [0.0; 3],
        yaw: render3d::scene::AUTO_YAW,
        pitch: 0.0,
        distance: 1.25,
    };
    // The light is behind the camera.
    let eye = render3d::scene::View::new(&camera, None, SIZE, SIZE).eye;
    let scene = Scene {
        camera,
        dir_light: DirLight {
            direction: eye.map(|v| v / 1.25),
            color: [1.0; 3],
        },
        ambient6: [[0.02; 3]; 6],
        ..Scene::neutral()
    };
    // Another size first: the pass makes its texture anew.
    r.render(&scene, 64, 48).unwrap();
    let px = r.render(&scene, SIZE, SIZE).unwrap();
    if let Ok(dir) = std::env::var("SSS_DUMP") {
        std::fs::write(format!("{dir}/sss_{shader_type}_{on}.bin"), &px).unwrap();
    }
    px
}

/// The mean of 40 rows at column `x`.
fn column(px: &[u8], x: u32) -> [f32; 3] {
    let mut sum = [0.0; 3];
    for y in SIZE / 2 - 20..SIZE / 2 + 20 {
        for (c, s) in sum.iter_mut().enumerate() {
            *s += px[((y * SIZE + x) * 4) as usize + c] as f32 / 40.0;
        }
    }
    sum
}

#[test]
fn render_light_bleeds_into_the_dark_half_of_skin() {
    let (off, on) = (frame(5, false), frame(5, true));
    let level = |x: u32| column(&off, x)[1];
    let mid = (level(SIZE / 2 - 30) + level(SIZE / 2 + 30)) / 2.0;
    let left_lit = level(SIZE / 2 - 30) > mid;
    let edge = (SIZE / 2 - 30..SIZE / 2 + 30)
        .find(|x| (level(*x) > mid) != left_lit)
        .unwrap();
    // CS blurs by a few tenths of a millimetre, some 5 pixels here.
    let dark = if left_lit { edge + 1 } else { edge - 2 };
    let (a, b) = (column(&off, dark), column(&on, dark));
    println!("edge {edge} dark {dark} off {a:?} on {b:?}");
    let gain = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    assert!(gain[0] > 8.0, "light bleeds over the edge: {gain:?}");
    assert!(
        gain[0] > gain[2] + 4.0,
        "red goes further than blue: {gain:?}"
    );
}

#[test]
fn render_other_shapes_are_not_blurred() {
    assert!(frame(0, false) == frame(0, true));
}
