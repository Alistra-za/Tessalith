//! CS's Subsurface Scattering pass on skin (deferred frames).
mod common;

use nif::material::MaterialState;
use nif::props::LightingTrailer;
use render3d::cs_settings;
use render3d::scene::{Camera, DirLight, Scene};
use render3d::{EditKind, ParsedNif, ParsedShape, Renderer, ShaderSource, ShapeId};
use std::path::Path;

const SIZE: u32 = 256;

const WHITE: &str = r"textures\test\white.dds";
const HALF: &str = r"textures\test\half.dds";

fn material(shader_type: u32) -> MaterialState {
    let mut m = MaterialState::builtin_default();
    m.shader_type = shader_type;
    if shader_type == 5 {
        m.params.trailer = LightingTrailer::SkinTint([1.0; 3]);
    }
    m.params.specular_strength = 0.0;
    m.set_slot_raw(0, WHITE);
    m.set_slot_raw(1, HALF);
    m
}

/// Patches 0.75 units (1 cm) wide, one of each shader type, stacked from the top and touching. Seen head on, the normal
/// map turns them to the light on the left half and away from it on the right.
fn patches(shader_types: &[u32]) -> ParsedNif {
    let mut mesh = render3d::builtin_mesh(render3d::Builtin::Plane);
    let wide = mesh
        .positions
        .iter()
        .map(|p| p[0].abs())
        .fold(0.0, f32::max);
    for p in &mut mesh.positions {
        *p = p.map(|v| v * 0.375 / wide);
    }
    let mesh = std::sync::Arc::new(mesh);
    let top = 0.375 * (shader_types.len() - 1) as f32;
    let shapes = shader_types.iter().enumerate().map(|(i, t)| {
        let mut world = common::IDENT;
        world[2][3] = top - 0.75 * i as f32;
        ParsedShape {
            id: ShapeId(i as u32),
            name: format!("patch {i}").into(),
            mesh: mesh.clone(),
            world,
            material: material(*t),
        }
    });
    ParsedNif {
        shapes: shapes.collect(),
        ..Default::default()
    }
}

/// The patches' textures.
fn textures(p: &str) -> Option<Vec<u8>> {
    // 128 px wide: the left half faces the light (+X in the map), the right half turns away.
    let normals: Vec<[u8; 4]> = (0..128)
        .map(|x| match x < 64 {
            true => [128, 128, 255, 255],
            false => [255, 128, 128, 255],
        })
        .collect();
    match p {
        "textures/test/white.dds" => Some(common::dds_rgba8(1, 1, &[[200, 200, 200, 255]])),
        "textures/test/half.dds" => Some(common::dds_rgba8(128, 1, &normals)),
        _ => None,
    }
}

/// A renderer of `source` with the patches loaded and the feature on or off.
fn renderer(source: ShaderSource, cache: &Path, shader_types: &[u32], on: bool) -> Renderer {
    let mut r = Renderer::with_source(source, cache.to_path_buf()).unwrap();
    let mut s = cs_settings::defaults().clone();
    if !on {
        assert!(s.loaded.remove("SubsurfaceScattering"));
    }
    r.set_settings(s);
    r.set_features_on(true);
    r.set_deferred(true).unwrap();
    let rep = r.load_parsed(&patches(shader_types), &textures);
    assert!(
        rep.errors.is_empty() && rep.compile_errors.is_empty(),
        "{rep:?}"
    );
    r
}

/// The patches seen head on, lit from behind the camera.
fn draw(r: &mut Renderer) -> Vec<u8> {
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
    assert_eq!(r.bound_cs_views(), 0, "nothing stays bound");
    px
}

fn frame(shader_types: &[u32], on: bool) -> Vec<u8> {
    let cache = tempfile::tempdir().unwrap();
    draw(&mut renderer(
        ShaderSource::Bundled,
        cache.path(),
        shader_types,
        on,
    ))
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

/// What the pass adds just past the light edge of one patch of `shader_type`.
fn gain(shader_type: u32) -> [f32; 3] {
    let (off, on) = (frame(&[shader_type], false), frame(&[shader_type], true));
    let level = |x: u32| column(&off, x)[1];
    let mid = (level(SIZE / 2 - 30) + level(SIZE / 2 + 30)) / 2.0;
    let left_lit = level(SIZE / 2 - 30) > mid;
    let edge = (SIZE / 2 - 30..SIZE / 2 + 30)
        .find(|x| (level(*x) > mid) != left_lit)
        .unwrap();
    // CS blurs by a few tenths of a millimetre, some 5 pixels here.
    let dark = if left_lit { edge + 1 } else { edge - 2 };
    let (a, b) = (column(&off, dark), column(&on, dark));
    println!("type {shader_type} edge {edge} off {a:?} on {b:?}");
    [b[0] - a[0], b[1] - a[1], b[2] - a[2]]
}

#[test]
fn render_light_bleeds_into_the_dark_half_of_skin() {
    // Heads (4) and bodies (5).
    for t in [4, 5] {
        let g = gain(t);
        assert!(g[0] > 8.0, "type {t}: light bleeds over the edge: {g:?}");
        assert!(
            g[0] > g[2] + 4.0,
            "type {t}: red goes further than blue: {g:?}"
        );
    }
}

/// The upper patch is skin, the lower one touches it and is not.
#[test]
fn render_only_the_skin_of_a_frame_is_blurred() {
    let (off, on) = (frame(&[5, 0], false), frame(&[5, 0], true));
    let half = off.len() / 2;
    // The patches meet between the two middle rows.
    let rows = (SIZE * 4) as usize;
    assert!(
        off[half + rows..].iter().any(|v| *v > 60 && *v < 255),
        "the lower patch is drawn"
    );
    assert!(off[..half] != on[..half], "the skin is blurred");
    assert!(off[half + rows..] == on[half + rows..], "the rest is not");
}

/// Note KL5: without the pass's shaders skin draws as it does with the feature off.
#[test]
fn render_skin_draws_without_the_pass_when_it_does_not_build() {
    let (cache, shaders) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("shaders/cs");
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        std::fs::create_dir_all(shaders.path().join(dir.strip_prefix(&root).unwrap())).unwrap();
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if !p.ends_with("Burley.hlsli") {
                std::fs::copy(&p, shaders.path().join(p.strip_prefix(&root).unwrap())).unwrap();
            }
        }
    }
    let source = ShaderSource::Folder(shaders.path().to_path_buf());
    let px = draw(&mut renderer(source, cache.path(), &[5], true));
    assert!(px == frame(&[5], false));
}

/// An edit's new material is not on screen before its program is: the skin that still shows stays blurred.
#[test]
fn render_skin_stays_blurred_until_an_edit_lands() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = renderer(ShaderSource::Bundled, cache.path(), &[5], true);
    let before = draw(&mut r);
    r.set_async_compile(true);
    let kind = r.set_material(ShapeId(0), material(0), &textures);
    assert_eq!(kind, Ok(EditKind::Permutation));
    assert!(draw(&mut r) == before);
}
