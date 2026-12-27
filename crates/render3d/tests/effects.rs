//! Shapes with an effect shader (Note KM): the switches and constants the game was captured with, and what they draw.
mod common;

use nif::geom::Mesh;
use nif::material::MaterialState;
use nif::path::TexPath;
use nif::props::{Alpha, Effect, EffectParams};
use render3d::cbuffer::CbWriter;
use render3d::effect;
use render3d::permutation::Stage;
use render3d::scene::{Camera, PointLight, Scene};
use render3d::{ParsedEffect, ParsedNif, ParsedShape, Renderer, ShaderSource, ShapeId};
use std::sync::Arc;

const SIZE: u32 = 64;
const ADD: Option<Alpha> = alpha(4109, 128);
const OVER: Option<Alpha> = alpha(4333, 128);
const MULTIPLY: Option<Alpha> = alpha(4675, 0);

const fn alpha(flags: u16, threshold: u8) -> Option<Alpha> {
    Some(Alpha { flags, threshold })
}

fn tex(p: &str) -> TexPath {
    let mut m = MaterialState::builtin_default();
    m.set_slot_raw(0, p);
    m.slots[0].clone()
}

/// A patch facing the front camera, `y` units behind the origin and `r` wide each way.
fn quad(y: f32, r: f32) -> Mesh {
    Mesh {
        positions: vec![[-r, y, -r], [r, y, -r], [r, y, r], [-r, y, r]],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        normals: vec![[0.0, -1.0, 0.0]; 4],
        triangles: vec![[0, 1, 2], [0, 2, 3], [0, 2, 1], [0, 3, 2]],
        ..Mesh::default()
    }
}

fn fx(slsf1: u32, slsf2: u32, alpha: Option<Alpha>, params: EffectParams) -> ParsedEffect {
    let mut state = MaterialState::builtin_default();
    (state.slsf1, state.slsf2, state.alpha) = (slsf1, slsf2, alpha);
    let mut mesh = quad(-1.0, 1.0);
    if slsf2 & 1 << 5 != 0 {
        mesh.colors = vec![[255; 4]; 4];
        state.has_vertex_colors = true;
    }
    ParsedEffect {
        id: ShapeId(9),
        name: "haze".into(),
        mesh: Arc::new(mesh),
        particles: None,
        world: common::IDENT,
        effect: Arc::new(Effect {
            name: None,
            slsf1,
            slsf2,
            source: tex(r"textures\test\source.dds"),
            greyscale: tex(r"textures\test\palette.dds"),
            params,
        }),
        state,
    }
}

const PLAIN: EffectParams = EffectParams {
    uv_offset: [0.0; 2],
    uv_scale: [1.0; 2],
    texture_clamp_mode: 3,
    lighting_influence: 255,
    env_map_min_lod: 0,
    falloff: [1.0, 1.0, 0.0, 0.0],
    base_color: [1.0; 4],
    base_color_scale: 1.0,
    soft_falloff_depth: 10.0,
};
/// ZBuffer_Test and Own_Emit, as the game's glows have.
const TEST: u32 = 0x8000_0000;
const SOFT: u32 = 1 << 30;

/// Mesh flags of shapes in the owner's game, and the engine's descriptor of their draws in his captures.
#[test]
fn the_switches_are_the_captured_ones() {
    for (name, f1, f2, a, want) in [
        ("BlackreachCrystalL01", 0x8c00_0060, 0x28, ADD, 0x10_0553),
        ("Glow01", 0xc000_0008, 0x20, ADD, 0x4_0443),
        ("EdgeBlood10", 0x8c00_0000, 0x2_0000, MULTIPLY, 0x4842),
        ("Object02", 0x8c00_0008, 0x2_0020, MULTIPLY, 0x4843),
    ] {
        let got = effect::descriptor(&fx(f1, f2, a, PLAIN));
        assert_eq!(got, want, "{name}: {got:x} is not {want:x}");
    }
    // DweSpecialForgeLava03:2 (CS 2.1.5, event 19242): colours in the mesh, no SLSF2 Vertex_Colors, and VC on.
    let mut lava = fx(TEST, 0x11, None, PLAIN);
    Arc::make_mut(&mut lava.mesh).colors = vec![[255; 4]; 4];
    lava.state.has_vertex_colors = true;
    assert_eq!(effect::descriptor(&lava), 0x43, "DweSpecialForgeLava03:2");
    // Not captured, by the shader's names alone: lit by the scene, greyscale to colour.
    let d = effect::descriptor(&fx(TEST | 1 << 4, 1 << 30, OVER, PLAIN));
    assert_eq!(d, 1 << 1 | 1 << 6 | 1 << 16 | 1 << 19);
}

fn writer(e: &ParsedEffect, stage: Stage) -> CbWriters {
    let cache = tempfile::tempdir().unwrap();
    let src = render3d::source::SourceSet::new(ShaderSource::Bundled);
    let s = src.get(std::path::Path::new(effect::SOURCE)).unwrap();
    let target = if stage == Stage::Pixel {
        "ps_5_0"
    } else {
        "vs_5_0"
    };
    let d = effect::defines(e, stage, &["ENABLE_LL"]);
    let c = render3d::compile::compile(&s, &d, target, cache.path()).unwrap();
    CbWriters(c.reflection.cbuffers.iter().map(CbWriter::new).collect())
}

struct CbWriters(Vec<CbWriter>);
impl CbWriters {
    fn written(mut self, e: &ParsedEffect, near: f32, far: f32) -> Self {
        for w in &mut self.0 {
            effect::write(w, e, true);
            effect::write_depth(w, e, near, far);
        }
        self
    }
    fn floats(&self, name: &str) -> Vec<f32> {
        let w = self.0.iter().find(|w| w.has(name)).expect(name);
        let f = w.resolve(name).unwrap();
        let bytes = &w.bytes()[f.off as usize..(f.off + f.size) as usize];
        let four = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        bytes.chunks(4).map(four).collect()
    }
}

fn near(got: &[f32], want: &[f32]) {
    for (g, w) in got.iter().zip(want) {
        assert!(
            (g - w).abs() <= 1e-4 * w.abs().max(1.0),
            "{got:?} is not {want:?}"
        );
    }
}

#[test]
fn the_constants_are_the_captured_ones() {
    let crystal = fx(
        0x8c00_0060,
        0x28,
        ADD,
        EffectParams {
            falloff: [1.0, -4.371139e-8, 0.3, 1.0],
            base_color: [0.21176477, 1.0, 0.7137255, 1.0],
            base_color_scale: 1.21,
            soft_falloff_depth: 100.0,
            ..PLAIN
        },
    );
    let ps = writer(&crystal, Stage::Pixel).written(&crystal, 15.0, 371_648.13);
    near(&ps.floats("BaseColor"), &[0.04464, 1.21, 0.56602, 1.0]);
    near(&ps.floats("PropertyColor"), &[1.0; 4]);
    let vs = writer(&crystal, Stage::Vertex).written(&crystal, 15.0, 371_648.13);
    near(&vs.floats("FalloffData"), &[1.0, 0.0, 0.3, 1.0]);
    near(&vs.floats("TexcoordOffset"), &[0.0, 0.0, 1.0, 1.0]);
    // Glow01 has a soft depth of 10, seen by a camera of 15 to 371648.
    let glow = fx(0xc000_0008, 0x20, ADD, PLAIN);
    let ps = writer(&glow, Stage::Pixel).written(&glow, 15.0, 371_648.13);
    near(&ps.floats("LightingInfluence")[..2], &[1.0, 557_472.2]);
    near(&ps.floats("CameraDataEffect")[1..3], &[15.0, 371_633.13]);
    let vs = writer(&glow, Stage::Vertex).written(&glow, 15.0, 371_648.13);
    near(&vs.floats("SoftMateralVSParams")[..1], &[10.0]);
}

/// A grey wall at the origin with `effects` in front of it.
fn frame(effects: Vec<ParsedEffect>, on: bool) -> Vec<u8> {
    frame_with(vec![], effects, on)
}

fn frame_with(glass: Vec<ParsedShape>, effects: Vec<ParsedEffect>, on: bool) -> Vec<u8> {
    let (mut r, scene, _cache) = loaded(glass, effects, on);
    r.render(&scene, SIZE, SIZE).unwrap()
}

fn loaded(
    glass: Vec<ParsedShape>,
    effects: Vec<ParsedEffect>,
    on: bool,
) -> (Renderer, Scene, tempfile::TempDir) {
    let cache = tempfile::tempdir().unwrap();
    let mut r = Renderer::with_source(ShaderSource::Bundled, cache.path().to_path_buf()).unwrap();
    r.set_features_on(true);
    r.set_deferred(true).unwrap();
    let mut wall = MaterialState::builtin_default();
    wall.slsf1 |= TEST;
    wall.params.specular_strength = 0.0;
    wall.set_slot_raw(0, r"textures\test\wall.dds");
    let nif = ParsedNif {
        shapes: vec![ParsedShape {
            id: ShapeId(1),
            name: "wall".into(),
            mesh: Arc::new(quad(0.0, 2.0)),
            world: common::IDENT,
            material: wall,
        }]
        .into_iter()
        .chain(glass)
        .collect(),
        effects,
        ..Default::default()
    };
    let one = |c: [u8; 4]| Some(common::dds_rgba8(1, 1, &[c]));
    let rep = r.load_parsed(&nif, &|p| match p {
        "textures/test/wall.dds" => one([120, 120, 120, 255]),
        "textures/test/source.dds" => one([200, 200, 200, 255]),
        "textures/test/palette.dds" => one([255, 0, 0, 255]),
        _ => None,
    });
    let clean = rep.errors.is_empty() && rep.compile_errors.is_empty() && rep.warnings.is_empty();
    assert!(clean, "{rep:?}");
    let scene = Scene {
        camera: Camera::Orbit {
            target: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            distance: 6.0,
        },
        dir_light: render3d::scene::DirLight {
            direction: [0.0, -1.0, 0.0],
            color: [1.0; 3],
        },
        effects: on,
        ..Scene::neutral()
    };
    (r, scene, cache)
}

fn middle(px: &[u8]) -> [i32; 3] {
    let i = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
    [0, 1, 2].map(|c| i32::from(px[i + c]))
}

#[test]
fn render_the_blends_and_the_switch() {
    let wall = middle(&frame(vec![], true));
    println!("wall {wall:?}");
    assert!(wall[0] > 40, "the wall is drawn: {wall:?}");
    let dim = EffectParams {
        base_color: [0.5, 0.5, 0.5, 1.0],
        ..PLAIN
    };
    let lit = middle(&frame(vec![fx(TEST, 0, ADD, dim.clone())], true));
    let dark = middle(&frame(vec![fx(TEST, 0, MULTIPLY, dim.clone())], true));
    let red = middle(&frame(vec![fx(TEST | 1 << 4, 0, OVER, PLAIN)], true));
    println!("add {lit:?} multiply {dark:?} palette {red:?}");
    assert!(lit[0] > wall[0] + 10, "additive brightens");
    assert!(dark[0] < wall[0] - 10, "multiply darkens");
    assert!(red[0] > red[1] + 60, "the palette's colour");
    assert!(frame(vec![fx(TEST, 0, ADD, dim)], false) == frame(vec![], false));
}

#[test]
fn render_a_soft_effect_fades_at_a_surface() {
    // One unit in front of the wall: against a soft depth of 0.1 it is whole, against 10 it is nearly gone.
    let at = |soft| {
        let p = EffectParams {
            soft_falloff_depth: soft,
            ..PLAIN
        };
        middle(&frame(vec![fx(TEST | SOFT, 0, ADD, p)], true))[0]
    };
    let wall = middle(&frame(vec![], true))[0];
    let (whole, faint) = (at(0.1), at(10.0));
    println!("wall {wall} whole {whole} faint {faint}");
    assert!(whole > wall + 30 && faint > wall && faint < wall + (whole - wall) / 2);
}

/// The set preview swaps a texture in place, and the features switch builds every shader again.
#[test]
fn render_an_effect_after_a_texture_swap_and_a_features_switch() {
    let (mut r, scene, _cache) = loaded(vec![], vec![fx(TEST, 0, OVER, PLAIN)], true);
    let green = common::dds_rgba8(1, 1, &[[0, 255, 0, 255]]);
    let path = "textures/test/source.dds";
    let touched = r.replace_texture(path, &green, render3d::Variant::Source);
    assert_eq!(touched.unwrap(), [(ShapeId(9), 0)]);
    let swapped = middle(&r.render(&scene, SIZE, SIZE).unwrap());
    assert!(swapped[1] > swapped[0] + 100, "{swapped:?}");
    r.set_features_on(false);
    let off = middle(&r.render(&scene, SIZE, SIZE).unwrap());
    r.set_features_on(true);
    let on = middle(&r.render(&scene, SIZE, SIZE).unwrap());
    println!("swapped {swapped:?} features off {off:?} on {on:?}");
    assert!(off[1] > off[0] + 100, "{off:?}");
    assert_eq!(on, swapped);
}

/// The game darkens every surface alike (`FogNearColor.w`), ours none, so an effect is not darker than its colour.
#[test]
fn render_an_opaque_effect_is_as_bright_as_its_texture() {
    let px = middle(&frame(vec![fx(TEST, 0, None, PLAIN)], true));
    // CS's LEGACY_TEXTURE_GAMMA is 1.8 and the frame is sRGB: 200 is shown as 210.
    assert!((px[0] - 210).abs() <= 1, "{px:?}");
}

/// Switched off while the camera moves, then on again: drawn from where the camera is now.
#[test]
fn render_an_effect_that_was_off_while_the_camera_moved() {
    let soft = || vec![fx(TEST | SOFT, 0, ADD, PLAIN)];
    let (mut r, mut scene, _cache) = loaded(vec![], soft(), true);
    r.render(&scene, SIZE, SIZE).unwrap();
    scene.effects = false;
    scene.camera = Camera::Orbit {
        target: [0.8, 0.0, 0.0],
        yaw: 0.4,
        pitch: 0.2,
        distance: 5.0,
    };
    r.render(&scene, SIZE, SIZE).unwrap();
    scene.effects = true;
    let again = r.render(&scene, SIZE, SIZE).unwrap();
    let (mut fresh, _, _cache) = loaded(vec![], soft(), true);
    assert!(again == fresh.render(&scene, SIZE, SIZE).unwrap());
}

/// A soft depth of 0 is a hard edge, not an effect that is gone.
#[test]
fn render_a_soft_effect_without_a_depth() {
    let p = EffectParams {
        soft_falloff_depth: 0.0,
        ..PLAIN
    };
    let wall = middle(&frame(vec![], true))[0];
    let px = middle(&frame(vec![fx(TEST | SOFT, 0, ADD, p)], true))[0];
    assert!(px > wall + 30, "{px} over {wall}");
}

/// Effects don't show in `Renderer::shapes`: `effect_counts` tells a host when the wait is over.
#[test]
fn an_effect_that_waits_for_its_shader_is_counted() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = Renderer::with_source(ShaderSource::Bundled, cache.path().to_path_buf()).unwrap();
    r.set_features_on(true);
    r.set_async_compile(true);
    let nif = ParsedNif {
        effects: vec![fx(TEST, 0, ADD, PLAIN)],
        ..Default::default()
    };
    let white = common::dds_rgba8(1, 1, &[[255; 4]]);
    let rep = r.load_parsed(&nif, &|_| Some(white.clone()));
    assert_eq!((rep.shapes, rep.pending), (1, 1));
    assert_eq!(r.effect_counts(), (0, 1));
    let jobs = r.take_jobs();
    assert_eq!(jobs.len(), 1);
    for j in jobs {
        assert!(r.apply_compiled(render3d::run_job(j)), "a new frame is due");
    }
    assert_eq!(r.effect_counts(), (1, 0));
    r.set_debug_output(render3d::DebugOutput::Albedo).unwrap();
    r.set_debug_output(render3d::DebugOutput::Lit).unwrap();
    assert!(
        r.take_jobs().is_empty(),
        "a debug view builds no effect again"
    );
    let px = r.render(&Scene::neutral(), SIZE, SIZE).unwrap();
    assert!(middle(&px)[0] > 100, "{:?}", middle(&px));
}

/// The stand-in with an `Effect.hlsl` of its own, and one lit shape beside one effect.
fn with_effect_shader(effect: Option<&str>) -> (tempfile::TempDir, ParsedNif) {
    let dir = tempfile::tempdir().unwrap();
    for e in std::fs::read_dir(common::standin_root()).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), dir.path().join(e.file_name())).unwrap();
    }
    if let Some(source) = effect {
        std::fs::write(dir.path().join("Effect.hlsl"), source).unwrap();
    }
    let nif = ParsedNif {
        shapes: vec![common::plane_shape(1, common::IDENT, [1.0; 3], 0)],
        effects: vec![fx(TEST, 0, ADD, PLAIN)],
        ..Default::default()
    };
    (dir, nif)
}

fn assert_left_out(r: &mut Renderer, late: Vec<String>, why: &str) {
    assert_eq!(r.effect_counts(), (0, 0), "nothing draws and nothing waits");
    assert!(r.take_jobs().is_empty());
    let shapes = r.shapes();
    assert!(
        matches!(shapes[..], [ref s] if s.status == render3d::ShapeStatus::Drawing),
        "the model stays"
    );
    let note = "haze: its effect is not drawn: ";
    let named = late.iter().find(|w| w.starts_with(note));
    assert!(named.is_some_and(|w| w.contains(why)), "{late:?}");
}

/// Note KM5: an effect whose shader doesn't build is left out, whether that is known at once or when its job lands.
#[test]
fn an_effect_whose_shader_does_not_build_is_left_out() {
    for (source, why) in [
        (None, "Effect.hlsl"),
        (
            Some("float4 main() : SV_Target { return nothing; }"),
            "nothing",
        ),
    ] {
        for background in [false, true] {
            let (dir, nif) = with_effect_shader(source);
            let cache = tempfile::tempdir().unwrap();
            let mut r = common::renderer_at(dir.path(), cache.path(), common::FLAT);
            r.set_async_compile(background);
            let rep = r.load_parsed(&nif, &|_| None);
            for j in r.take_jobs() {
                r.apply_compiled(render3d::run_job(j));
            }
            let mut notes = rep.warnings;
            notes.extend(r.take_late_warnings());
            assert_left_out(&mut r, notes, why);
        }
    }
}

/// The same for a mesh that doesn't build, on the bundled shader.
#[test]
fn an_effect_whose_mesh_does_not_build_is_left_out() {
    let mut effect = fx(TEST, 0, ADD, PLAIN);
    Arc::make_mut(&mut effect.mesh).triangles.clear();
    let nif = ParsedNif {
        shapes: vec![common::plane_shape(1, common::IDENT, [1.0; 3], 0)],
        effects: vec![effect],
        ..Default::default()
    };
    let cache = tempfile::tempdir().unwrap();
    let mut r = Renderer::with_source(ShaderSource::Bundled, cache.path().to_path_buf()).unwrap();
    let rep = r.load_parsed(&nif, &|_| None);
    let mut notes = rep.warnings;
    notes.extend(r.take_late_warnings());
    assert_left_out(&mut r, notes, "no triangles");
}

#[test]
fn a_cube_is_refused_for_an_effect_too() {
    let (mut r, scene, _cache) = loaded(vec![], vec![fx(TEST, 0, OVER, PLAIN)], true);
    let before = r.render(&scene, SIZE, SIZE).unwrap();
    let cube = common::dds_cube_rgba8([0, 255, 0, 255]);
    let v = render3d::Variant::Source;
    assert!(r
        .replace_texture("textures/test/source.dds", &cube, v)
        .is_err());
    assert!(before == r.render(&scene, SIZE, SIZE).unwrap());
    let touched = r.replace_texture("", &[], v).unwrap();
    assert!(touched.iter().all(|t| t.0 != ShapeId(9)), "{touched:?}");
}

/// The lich queen helmet's eyes: an ordinary see-through shape in front of a dark effect.
#[test]
fn render_blended_shapes_and_effects_far_to_near() {
    let mut material = MaterialState::builtin_default();
    material.slsf1 |= TEST;
    material.slsf2 = 0;
    material.alpha = OVER;
    material.set_slot_raw(0, r"textures\test\source.dds");
    let glass = |y| ParsedShape {
        id: ShapeId(2),
        name: "glass".into(),
        mesh: Arc::new(quad(y, 1.0)),
        world: common::IDENT,
        material: material.clone(),
    };
    let black = EffectParams {
        base_color: [0.0, 0.0, 0.0, 1.0],
        ..PLAIN
    };
    // The effect is at -1; the camera at -6.
    let at = |y| {
        middle(&frame_with(
            vec![glass(y)],
            vec![fx(TEST, 0, OVER, black.clone())],
            true,
        ))
    };
    let (front, behind) = (at(-2.0), at(-0.5));
    println!("in front {front:?} behind {behind:?}");
    assert!(front[0] > 40, "the glass covers the effect: {front:?}");
    assert!(behind[0] < 10, "the effect covers the glass: {behind:?}");
    // The file's own middle counts, not the vertices': the glass is behind, but says that it is in front.
    let mut told = glass(-0.5);
    let mut mesh = (*told.mesh).clone();
    mesh.centre = Some([0.0, -3.0, 0.0]);
    told.mesh = Arc::new(mesh);
    let px = frame_with(vec![told], vec![fx(TEST, 0, OVER, black.clone())], true);
    assert!(middle(&px)[0] > 40, "{:?}", middle(&px));
}

/// The lich queen helmet's eye smoke. The place of a skin is that of its bones.
#[test]
fn render_a_skinned_effect_like_one_that_is_not() {
    let plain = fx(TEST, 0, ADD, PLAIN);
    let mut skinned = plain.clone();
    let mut mesh = (*skinned.mesh).clone();
    mesh.bone_weights = vec![[1.0, 0.0, 0.0, 0.0]; 4];
    mesh.bone_indices = vec![[0; 4]; 4];
    skinned.mesh = Arc::new(mesh);
    skinned.state.skinned = true;
    let bright = middle(&frame(vec![plain], true));
    assert_eq!(bright, middle(&frame(vec![skinned.clone()], true)));
    skinned.world[0][3] = 100.0;
    let gone = middle(&frame(vec![skinned], true));
    assert_eq!(gone, middle(&frame(vec![], true)));
    assert_ne!(gone, bright);
}

#[test]
fn render_an_effect_behind_the_model_is_hidden() {
    let mut e = fx(TEST, 0, ADD, PLAIN);
    e.mesh = Arc::new(quad(1.0, 1.0));
    assert_eq!(middle(&frame(vec![e], true)), middle(&frame(vec![], true)));
}

/// SLSF2 bit 30: lit by the scene.
const SCENE_LIT: u32 = 1 << 30;

/// The middle of each effect with no sun or ambient: under `light` after a frame without it, then the light off
/// again, which gives back the first picture.
fn under(e: ParsedEffect, light: PointLight) -> (i32, i32) {
    let (mut r, mut scene, _cache) = loaded(vec![], vec![e], true);
    (scene.dir_light.color, scene.ambient6) = ([0.0; 3], [[0.0; 3]; 6]);
    let off = r.render(&scene, SIZE, SIZE).unwrap();
    scene.point_light = light;
    let on = middle(&r.render(&scene, SIZE, SIZE).unwrap())[0];
    scene.point_light = PointLight::OFF;
    assert!(off == r.render(&scene, SIZE, SIZE).unwrap());
    (middle(&off)[0], on)
}

/// One unit in front of the effect, which stands at y = -1.
const LAMP: PointLight = PointLight {
    brightness: 0.5,
    radius: 2.0,
    position: [0.0, -2.0, 0.0],
};

/// `e` in the same world place, its mesh held 4 times smaller, turned a quarter about Z and moved.
fn held_elsewhere(mut e: ParsedEffect) -> ParsedEffect {
    let (s, t) = (4.0, [0.5, 1.0, -0.5]);
    e.world = [
        [0.0, -s, 0.0, t[0]],
        [s, 0.0, 0.0, t[1]],
        [0.0, 0.0, s, t[2]],
    ];
    let mut mesh = (*e.mesh).clone();
    for p in &mut mesh.positions {
        *p = [(p[1] - t[1]) / s, -(p[0] - t[0]) / s, (p[2] - t[2]) / s];
    }
    e.mesh = Arc::new(mesh);
    e
}

fn skinned(mut e: ParsedEffect) -> ParsedEffect {
    let mut mesh = (*e.mesh).clone();
    mesh.bone_weights = vec![[1.0, 0.0, 0.0, 0.0]; 4];
    mesh.bone_indices = vec![[0; 4]; 4];
    e.mesh = Arc::new(mesh);
    e.state.skinned = true;
    e
}

/// No game capture covers a lit effect (Note KM1): the shader's own conventions are what this holds.
#[test]
fn render_the_point_light_reaches_a_lit_effect_wherever_its_mesh_holds_it() {
    let lit = || fx(TEST, SCENE_LIT, None, PLAIN);
    let (off, on) = under(lit(), LAMP);
    println!("off {off} on {on}");
    assert!(on > off + 20 && on < 250, "{off} {on}");
    for other in [held_elsewhere(lit()), skinned(held_elsewhere(lit()))] {
        let got = under(other, LAMP).1;
        assert!((got - on).abs() <= 1, "{got} is not {on}");
    }
    // Beyond the radius nothing arrives.
    let far = PointLight {
        position: [0.0, -5.0, 0.0],
        ..LAMP
    };
    assert_eq!(under(lit(), far), (off, off));
    let (off, on) = under(fx(TEST, 0, None, PLAIN), LAMP);
    assert_eq!(on, off, "an unlit effect");
}
