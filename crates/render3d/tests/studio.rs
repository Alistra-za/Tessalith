//! The built-in studio light and the background that is lit by an environment without showing it (Note KJ), on the
//! bundled shaders on WARP.
mod common;

use render3d::hdri::{studio, Environment};
use render3d::scene::{Background, Camera, Scene, AUTO_YAW};
use render3d::{Builtin, ParsedShape, Renderer, ShapeId};
use std::sync::{Arc, OnceLock};

const SIDE: u32 = 128;

fn the_studio() -> Arc<Environment> {
    static S: OnceLock<Arc<Environment>> = OnceLock::new();
    S.get_or_init(|| Arc::new(studio())).clone()
}

/// A ball of polished metal: white albedo, metallic 1, roughness 0.15.
fn ball() -> Renderer {
    let mut m = nif::material::MaterialState::builtin_default();
    m.slsf1 |= 1 << 31; // ZBuffer_Test
    m.slsf2 |= nif::material::SLSF2_TRUE_PBR;
    m.set_slot_raw(0, r"textures\pbr\ball.dds");
    m.set_slot_raw(5, r"textures\pbr\ball_rmaos.dds");
    m.params.specular_strength = 1.0; // the roughness scale of a PBR shape
    let mut r = common::bundled(common::shared_cache(), true, vec![]);
    r.set_features_on(true); // as the app does: Linear Lighting's output is encoded
    let nif = render3d::ParsedNif {
        shapes: vec![ParsedShape {
            id: ShapeId(0),
            name: "ball".into(),
            mesh: Arc::new(render3d::builtin_mesh(Builtin::Sphere)),
            world: common::IDENT,
            material: m,
        }],
        ..Default::default()
    };
    let rep = r.load_parsed(&nif, &|p: &str| match p {
        "textures/pbr/ball.dds" => Some(common::dds_rgba8(1, 1, &[[230, 230, 230, 255]])),
        "textures/pbr/ball_rmaos.dds" => Some(common::dds_rgba8(1, 1, &[[38, 255, 255, 255]])),
        _ => None,
    });
    let bad = [&rep.errors, &rep.compile_errors, &rep.missing_textures];
    assert!(bad.iter().all(|v| v.is_empty()), "{rep:?}");
    r
}

/// Without the sun, so that all there is to see on the metal is what it reflects.
fn scene(background: Background, env_yaw: f32) -> Scene {
    Scene {
        camera: Camera::Auto,
        background,
        sun_brightness: 0.0,
        env_yaw,
        ..Scene::neutral()
    }
}

/// The green of every pixel of the ball away from its rim, row by row.
fn on_the_ball(px: &[u8]) -> Vec<u8> {
    let (c, r) = (SIDE as f32 / 2.0, SIDE as f32 * 0.3);
    (0..SIDE * SIDE)
        .filter(|i| {
            let (x, y) = ((i % SIDE) as f32 - c, (i / SIDE) as f32 - c);
            x * x + y * y < r * r
        })
        .map(|i| px[i as usize * 4 + 1])
        .collect()
}

/// 95th minus 5th percentile.
fn spread(mut v: Vec<u8>) -> i32 {
    v.sort_unstable();
    i32::from(v[v.len() * 95 / 100]) - i32::from(v[v.len() * 5 / 100])
}

#[test]
fn a_metal_ball_reflects_the_studio() {
    let mut r = ball();
    let mut seen = |b: Background| {
        let px = r.render(&scene(b, 0.0), SIDE, SIDE).unwrap();
        assert_eq!(r.deferred_error(), None);
        (spread(on_the_ball(&px)), r.env_builds())
    };
    let (plain, before) = seen(Background::Solid([0.05; 3]));
    let (lit, after) = seen(Background::Lit([0.05; 3], the_studio()));
    assert_eq!(after, before + 1, "the studio is an environment of its own");
    println!("spread: plain {plain}, studio {lit}");
    assert!(lit >= 2 * plain.max(20), "plain {plain}, studio {lit}");
}

#[test]
fn a_lit_background_shows_its_colour_and_not_the_environment() {
    let mut r = ball();
    let corner = |px: Vec<u8>| px[..4].to_vec();
    let colour = [0.2, 0.05, 0.4];
    let mut seen = |b| corner(r.render(&scene(b, 0.0), SIDE, SIDE).unwrap());
    let plain = seen(Background::Solid(colour));
    let lit = seen(Background::Lit(colour, the_studio()));
    assert_eq!(lit, plain);
    assert_ne!(seen(Background::Hdri(the_studio())), plain);
}

#[test]
fn an_environment_lights_the_model_alike_shown_or_not() {
    let mut r = ball();
    let env = common::test_env();
    let mut seen = |b| {
        let px = r.render(&scene(b, 0.7), SIDE, SIDE).unwrap();
        (on_the_ball(&px), r.env_builds())
    };
    let shown = seen(Background::Hdri(env.clone()));
    // Equal in the count too: the same environment is not built again.
    assert_eq!(seen(Background::Lit([0.05; 3], env.clone())), shown);
    assert_ne!(seen(Background::Solid([0.05; 3])).0, shown.0);
}

#[test]
fn a_hidden_shape_has_no_bounds() {
    let mut r = ball();
    assert!(r.bounds_of(|_, name| name == "ball").is_some());
    let mut m = nif::material::MaterialState::builtin_default();
    m.hidden = true;
    r.set_material(ShapeId(0), m, &|_| None).unwrap();
    assert_eq!(r.bounds_of(|_, name| name == "ball"), None);
}

#[test]
fn the_studio_turns_with_the_yaw() {
    let mut r = ball();
    let mut seen = |camera: f32, light: f32| {
        let s = Scene {
            camera: Camera::Orbit {
                target: [0.0; 3],
                yaw: AUTO_YAW + camera,
                pitch: 0.1,
                distance: 150.0,
            },
            ..scene(Background::Lit([0.05; 3], the_studio()), light)
        };
        on_the_ball(&r.render(&s, SIDE, SIDE).unwrap())
    };
    let half = std::f32::consts::PI;
    let front = seen(0.0, 0.0);
    let off = |other: Vec<u8>| {
        let each = front.iter().zip(&other);
        each.map(|(a, b)| u32::from(a.abs_diff(*b))).sum::<u32>() / front.len() as u32
    };
    // The light goes round with the camera: the back looks like the front, but for the cube's texels.
    let (with, without) = (off(seen(half, half)), off(seen(half, 0.0)));
    println!("mean difference: turned {with}, not turned {without}");
    assert!(4 * with < without, "turned {with}, not turned {without}");
}
