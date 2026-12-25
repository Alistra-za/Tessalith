//! Parallax under the bundled CS shaders, which trace a height map through its height pyramid (t24).
mod common;

use render3d::scene::{Camera, DirLight, Scene};
use render3d::{ParsedNif, ParsedShape, Renderer, ShapeId};

/// Seen from the side, a surface at the top of its height range and one at the bottom show their texture at different
/// places. A trace without its pyramid finds no surface and shows both at the same one.
#[test]
fn render_parallax_follows_the_height_map() {
    let cache = tempfile::tempdir().unwrap();
    let mut r =
        Renderer::with_source(render3d::ShaderSource::Bundled, cache.path().to_path_buf()).unwrap();
    r.set_features_on(true);
    let mut m = nif::material::MaterialState::builtin_default();
    m.slsf2 |= 1 << 23;
    m.params.lighting_effect_2 = 1.0;
    m.params.glossiness = 1.0;
    m.set_slot_raw(0, r"textures\test\stripes.dds");
    m.set_slot_raw(5, r"textures\test\rmaos.dds");
    // Each height has its own path: a load may answer a path it knows from its cache.
    let parsed = |height: u8| ParsedNif {
        shapes: vec![ParsedShape {
            id: ShapeId(0),
            name: "quad".into(),
            mesh: std::sync::Arc::new(render3d::builtin_mesh(render3d::Builtin::Plane)),
            world: common::IDENT,
            material: {
                let mut m = m.clone();
                m.set_slot_raw(3, &format!(r"textures\test\height{height}.dds"));
                m
            },
        }],
        ..Default::default()
    };
    let stripes: Vec<[u8; 4]> = (0..64 * 64)
        .map(|i| match (i % 64 / 4 + i / 64 / 4) % 2 {
            0 => [20, 20, 20, 255],
            _ => [235, 235, 235, 255],
        })
        .collect();
    let scene = Scene {
        camera: Camera::Orbit {
            target: [0.0; 3],
            yaw: render3d::scene::AUTO_YAW + 0.9,
            pitch: 0.5,
            distance: 120.0,
        },
        dir_light: DirLight {
            direction: [0.0, 0.0, 1.0],
            color: [1.0; 3],
        },
        ambient6: [[0.5; 3]; 6],
        ..Scene::neutral()
    };
    let mut draw = |height: u8| {
        let rep = r.load_parsed(&parsed(height), &|p| match p {
            "textures/test/stripes.dds" => Some(common::dds_rgba8(64, 64, &stripes)),
            p if p.starts_with("textures/test/height") => {
                Some(common::dds_rgba8(1, 1, &[[height, height, height, 255]]))
            }
            "textures/test/rmaos.dds" => Some(common::dds_rgba8(1, 1, &[[200, 0, 255, 10]])),
            _ => None,
        });
        assert!(
            rep.errors.is_empty() && rep.compile_errors.is_empty(),
            "{rep:?}"
        );
        r.render(&scene, 128, 128).unwrap()
    };
    let (low, mid, high) = (draw(0), draw(128), draw(255));
    let apart = |a: &[u8], b: &[u8]| {
        a.iter()
            .zip(b)
            .filter(|(a, b)| a.abs_diff(**b) > 40)
            .count()
    };
    println!(
        "low/mid {} mid/high {}",
        apart(&low, &mid),
        apart(&mid, &high)
    );
    assert!(apart(&low, &mid) > 500 && apart(&mid, &high) > 500);
}
