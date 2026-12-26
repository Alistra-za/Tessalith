//! Shapes moved, hidden and bent after they were loaded (Note KU): the picture is that of a mesh that was made so.
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
mod common;

use nif::geom::Mesh;
use nif::material::MaterialState;
use nif::props::{Alpha, Effect, EffectParams};
use render3d::scene::{Background, Camera, DirLight, Scene};
use render3d::{
    ParsedEffect, ParsedNif, ParsedShape, Place, Renderer, ShaderSource, ShapeId, ShapeStatus,
};
use std::sync::Arc;

type M = [[f32; 4]; 3];
const SIZE: u32 = 96;
const A: ShapeId = ShapeId(1);
const B: ShapeId = ShapeId(2);
const FX: ShapeId = ShapeId(3);

const TURNED: M = [
    [0.8, -0.6, 0.0, 0.3],
    [0.6, 0.8, 0.0, 0.2],
    [0.0, 0.0, 1.0, -0.4],
];

fn moved(x: f32, y: f32, z: f32) -> M {
    let mut m = common::IDENT;
    (m[0][3], m[1][3], m[2][3]) = (x, y, z);
    m
}

/// A patch of 2 x 2 facing the front camera; its left half hangs on bone 0, its right half on bone 1.
fn quad() -> Mesh {
    let half = |b: u8| [b, 0, 0, 0];
    Mesh {
        positions: vec![
            [-1.0, 0.0, -1.0],
            [1.0, 0.0, -1.0],
            [1.0, 0.0, 1.0],
            [-1.0, 0.0, 1.0],
        ],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        normals: vec![[0.0, -1.0, 0.0]; 4],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        bone_weights: vec![[1.0, 0.0, 0.0, 0.0]; 4],
        bone_indices: vec![half(0), half(1), half(1), half(0)],
        ..Mesh::default()
    }
}

fn part(id: ShapeId, world: M, skinned: bool) -> ParsedShape {
    let mut material = MaterialState::builtin_default();
    material.slsf1 |= 1 << 31; // Z_Buffer_Test
    material.slsf2 |= 1 << 4; // Double_Sided
    material.set_slot_raw(0, r"textures\test\grey.dds");
    material.skinned = skinned;
    ParsedShape {
        id,
        name: "part".into(),
        mesh: Arc::new(quad()),
        world,
        material,
    }
}

fn glow(world: M, skinned: bool) -> ParsedEffect {
    let mut state = MaterialState::builtin_default();
    (state.slsf1, state.slsf2) = (1 << 31, 0);
    state.alpha = Some(Alpha {
        flags: 4333,
        threshold: 128,
    });
    state.skinned = skinned;
    let mut white = MaterialState::builtin_default();
    white.set_slot_raw(0, r"textures\test\white.dds");
    ParsedEffect {
        id: FX,
        name: "glow".into(),
        mesh: Arc::new(quad()),
        particles: None,
        world,
        effect: Arc::new(Effect {
            name: None,
            slsf1: state.slsf1,
            slsf2: 0,
            source: white.slots[0].clone(),
            greyscale: MaterialState::builtin_default().slots[0].clone(),
            params: EffectParams {
                uv_offset: [0.0; 2],
                uv_scale: [1.0; 2],
                texture_clamp_mode: 3,
                lighting_influence: 0,
                env_map_min_lod: 0,
                falloff: [1.0, 1.0, 0.0, 0.0],
                base_color: [1.0, 0.0, 0.0, 0.5],
                base_color_scale: 1.0,
                soft_falloff_depth: 10.0,
            },
        }),
        state,
    }
}

fn loaded(shapes: Vec<ParsedShape>, effects: Vec<ParsedEffect>) -> Renderer {
    let cache = common::shared_cache().to_path_buf();
    let mut r = Renderer::with_source(ShaderSource::Bundled, cache).unwrap();
    r.set_features_on(true);
    r.set_deferred(true).unwrap();
    r.set_shadow_sizes(512, 256);
    let nif = ParsedNif {
        shapes,
        effects,
        ..Default::default()
    };
    let rep = r.load_parsed(&nif, &|p| match p {
        "textures/test/grey.dds" => Some(common::dds_rgba8(1, 1, &[[150, 150, 150, 255]])),
        "textures/test/white.dds" => Some(common::dds_rgba8(1, 1, &[[255; 4]])),
        _ => None,
    });
    let clean = rep.errors.is_empty() && rep.compile_errors.is_empty();
    assert!(clean && rep.warnings.is_empty(), "{rep:?}");
    r
}

fn scene_at(target: [f32; 3]) -> Scene {
    Scene {
        camera: Camera::Orbit {
            target,
            yaw: 0.0,
            pitch: 0.2,
            distance: 7.0,
        },
        dir_light: DirLight {
            direction: [0.6, -0.8, 0.0],
            color: [1.0; 3],
        },
        effects: true,
        ..Scene::neutral()
    }
}

fn shot(r: &mut Renderer, scene: &Scene) -> Vec<u8> {
    r.render(scene, SIZE, SIZE).unwrap()
}

fn to(id: ShapeId, world: M) -> Place {
    Place {
        id,
        world,
        hidden: false,
        bones: None,
    }
}

fn bent(id: ShapeId, bones: [M; 2]) -> Place {
    Place {
        bones: Some(Arc::new(bones.to_vec())),
        ..to(id, common::IDENT)
    }
}

/// Where the nodes are at rest, every shape and particle system is where it was loaded.
fn at_rest(b: &[u8]) -> Result<usize, String> {
    let nif = render3d::parse(b);
    let h = nif::header::Header::parse(b).map_err(|e| e.to_string())?;
    let rig = render3d::places::Rig::new(&h, b, &nif);
    let pose = nif::motion::Motion::default().pose(&rig.graph, 0.0);
    let lit = nif
        .shapes
        .iter()
        .map(|s| (s.id, s.world, s.material.hidden));
    let fx = nif.effects.iter().map(|e| (e.id, e.world, false));
    let bodies = nif.collision.iter().map(|c| (c.id, c.world, false));
    let all: Vec<_> = lit.chain(fx).chain(bodies).collect();
    let places = rig.places(&pose);
    assert_eq!(places.len(), all.len());
    for ((id, world, hidden), p) in all.iter().zip(&places) {
        let bits = |m: &M| {
            m.as_flattened()
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>()
        };
        // What the file hides is hidden by its material, which can be asked to show it.
        if p.id != *id || p.hidden || bits(&p.world) != bits(world) {
            return Err(format!("{id:?}: {world:?} {hidden} is not {p:?}"));
        }
    }
    Ok(all.len())
}

#[test]
fn a_mesh_at_rest_stays_where_it_was_loaded() {
    use builder::scenes;
    let mut flame = scenes::flame(true);
    // A particle system with a place of its own.
    let h = nif::header::Header::parse(&flame).unwrap();
    let at = h.offsets[1] + 4 + 4 + 4 + 4;
    flame[at..at + 4].copy_from_slice(&5f32.to_le_bytes());
    assert_eq!(render3d::parse(&flame).effects[0].world[0][3], 5.0);
    for b in [
        flame,
        scenes::door(&["Open"], false),
        scenes::door(&[], true),
    ] {
        assert!(at_rest(&b).unwrap() > 0);
    }
}

/// Every mesh below `SDC_MESHES`.
#[test]
#[ignore = "needs SDC_MESHES"]
fn real_meshes_stay_where_they_were_loaded() {
    let mut dirs = vec![std::path::PathBuf::from(
        std::env::var("SDC_MESHES").unwrap(),
    )];
    let mut files = vec![];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            match e.is_dir() {
                true => dirs.push(e),
                false if e.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif")) => {
                    files.push(e)
                }
                false => (),
            }
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(f) = files.get(i) else { break };
                if let Err(e) = at_rest(&std::fs::read(f).unwrap()) {
                    wrong.lock().unwrap().push(format!("{}: {e}", f.display()));
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    println!("{} files, {} wrong", files.len(), wrong.len());
    assert!(
        files.len() > 1000 && wrong.is_empty(),
        "{:#?}",
        &wrong[..wrong.len().min(10)]
    );
}

/// Near and back, out of the range the loaded place gives, and far away; and there and back again.
#[test]
fn a_moved_shape_is_drawn_there() {
    let still = part(B, moved(-1.5, 1.0, 0.0), false);
    for (to_there, target) in [
        (TURNED, [0.0; 3]),
        (moved(0.0, 20.0, 0.0), [0.0; 3]),
        (moved(0.0, 0.0, 120.0), [0.0, 0.0, 120.0]),
    ] {
        for shadows in [false, true] {
            let scene = Scene {
                shadows,
                ..scene_at(target)
            };
            let mut r = loaded(vec![part(A, common::IDENT, false), still.clone()], vec![]);
            let (before, framed) = (shot(&mut r, &scene), r.bounds());
            r.set_places(&[to(A, to_there)]);
            let there = shot(&mut r, &scene);
            let mut made = loaded(vec![part(A, to_there, false), still.clone()], vec![]);
            assert!(there == shot(&mut made, &scene), "{to_there:?}");
            assert!(there != before, "{to_there:?}");
            assert_eq!(r.bounds(), framed, "the camera stays");
            r.clear_places();
            assert!(shot(&mut r, &scene) == before);
        }
    }
}

/// Each bone holds its own vertices; a skin the places don't bend stands where it was loaded.
#[test]
fn a_bent_bone_bends_the_picture() {
    let scene = scene_at([0.0; 3]);
    let bones = [moved(-0.3, 0.0, 0.5), moved(0.4, 1.0, 0.0)];
    let mut by_hand = part(A, common::IDENT, false);
    let mut mesh = quad();
    for (p, b) in mesh.positions.iter_mut().zip([0, 1, 1, 0]) {
        (0..3).for_each(|c| p[c] += bones[b][c][3]);
    }
    by_hand.mesh = Arc::new(mesh);
    let want = shot(&mut loaded(vec![by_hand], vec![]), &scene);
    let mut r = loaded(vec![part(A, TURNED, true)], vec![]);
    let rest = shot(&mut r, &scene);
    r.set_places(&[bent(A, bones)]);
    let close = |a: &[u8]| a.iter().zip(&want).all(|(a, b)| a.abs_diff(*b) <= 1);
    let got = shot(&mut r, &scene);
    assert!(close(&got) && got != rest);

    // The constants are written anew by an edit of the material, by the settings and by another program.
    let mut m = r.shapes()[0].material.clone();
    let as_it_was = m.clone();
    m.params.glossiness = 5.0;
    r.set_material(A, m, &|_| None).unwrap();
    r.set_material(A, as_it_was, &|_| None).unwrap();
    assert!(shot(&mut r, &scene) == got, "a material edit");
    r.set_features_on(false);
    r.set_features_on(true);
    assert!(shot(&mut r, &scene) == got, "a switch of the features");
    r.set_deferred(false).unwrap();
    r.set_deferred(true).unwrap();
    assert!(shot(&mut r, &scene) == got, "another program");

    r.set_places(&[to(A, TURNED)]);
    assert!(shot(&mut r, &scene) == rest);
}

/// The normals turn with the bone, a model-space normal map's too: bones that agree are a place.
#[test]
fn a_turned_bone_turns_the_light() {
    let scene = scene_at([0.0; 3]);
    for msn in [false, true] {
        let skin = |world: M| {
            let mut s = part(A, world, true);
            s.material.slsf1 |= u32::from(msn) << 12;
            s
        };
        let want = shot(&mut loaded(vec![skin(TURNED)], vec![]), &scene);
        let mut r = loaded(vec![skin(common::IDENT)], vec![]);
        r.set_places(&[bent(A, [TURNED; 2])]);
        assert!(shot(&mut r, &scene) == want, "model-space: {msn}");
    }
}

/// A part that is thrown away takes neither the others nor the camera with it.
#[test]
fn a_part_far_away_leaves_the_others() {
    let scene = scene_at([0.0; 3]);
    let alone = shot(&mut loaded(vec![part(B, TURNED, false)], vec![]), &scene);
    let mut r = loaded(
        vec![part(A, common::IDENT, false), part(B, TURNED, false)],
        vec![],
    );
    for far in [1e4, 1e20, f32::MAX] {
        r.set_places(&[to(A, moved(far, 0.0, 0.0))]);
        assert!(shot(&mut r, &scene) == alone, "{far}");
    }
}

#[test]
fn hidden_stays_hidden_after_a_material_edit() {
    let scene = scene_at([0.0; 3]);
    let there = moved(-1.5, 1.0, 0.0);
    let both = || vec![part(A, common::IDENT, false), part(B, there, false)];
    let mut r = loaded(both(), vec![glow(moved(1.0, -1.0, 0.0), false)]);
    let hide = |id| Place {
        hidden: true,
        ..to(id, common::IDENT)
    };
    r.set_places(&[hide(A), hide(FX)]);
    let alone = shot(&mut loaded(vec![part(B, there, false)], vec![]), &scene);
    assert!(shot(&mut r, &scene) == alone);
    let mut m = r.shapes()[0].material.clone();
    m.params.glossiness = 5.0;
    r.set_material(A, m, &|_| None).unwrap();
    assert_eq!(r.shapes()[0].status, ShapeStatus::Drawing);
    assert!(shot(&mut r, &scene) == alone, "still hidden");
    r.clear_places();
    assert!(shot(&mut r, &scene) != alone);
}

/// The plane of the Gradient background was laid under the mesh as it was loaded.
#[test]
fn the_floor_stays() {
    let scene = Scene {
        background: Background::Gradient,
        ..scene_at([0.0; 3])
    };
    let mut r = loaded(vec![part(A, common::IDENT, false)], vec![]);
    shot(&mut r, &scene);
    let floor = r.last_floor();
    assert!(floor.is_some());
    r.set_places(&[to(A, moved(0.0, 0.0, -0.5))]);
    shot(&mut r, &scene);
    assert_eq!(r.last_floor(), floor);
    // It goes with its mesh.
    let le = ParsedNif {
        le_mesh: true,
        ..Default::default()
    };
    r.load_parsed(&le, &|_| None);
    shot(&mut r, &scene);
    assert_eq!(r.last_floor(), None);
}

/// A track can name a shape, as in mods. And what a node hides at rest is hidden by its material, which **Show only this
/// shape** overrides, so its place doesn't hide it.
#[test]
fn a_pose_moves_a_shape_itself_and_hides_what_showed() {
    let mut b = builder::scenes::door(&["Open"], false);
    let leaf = ShapeId(4);
    let at = |b: &[u8], change: &dyn Fn(&mut nif::motion::Pose)| {
        let h = nif::header::Header::parse(b).unwrap();
        let parsed = render3d::parse(b);
        let rig = render3d::places::Rig::new(&h, b, &parsed);
        let mut pose = nif::motion::Motion::default().pose(&rig.graph, 0.0);
        change(&mut pose);
        let places = rig.places(&pose);
        places.into_iter().find(|p| p.id == leaf).unwrap()
    };
    let rest = at(&b, &|_| ());
    let own = |p: &mut nif::motion::Pose| _ = p.graph.local.insert(leaf.0, moved(0.0, 0.0, 5.0));
    assert_eq!(at(&b, &own).world[2][3], rest.world[2][3] + 5.0);
    let hide = |p: &mut nif::motion::Pose| _ = p.hidden.insert(1);
    assert!(!rest.hidden && at(&b, &hide).hidden);
    let node = nif::header::Header::parse(&b).unwrap().offsets[1];
    // Name, extra data count, controller, then the flags.
    b[node + 12] |= 1;
    assert!(!at(&b, &|_| ()).hidden);
}

/// A see-through shape and an effect change their order when one passes the other; a bent effect counts by its bones.
#[test]
fn an_effect_moves_and_sorts_by_its_new_place() {
    let scene = scene_at([0.0; 3]);
    let glass = |world| {
        let mut s = part(A, world, false);
        s.material.alpha = glow(world, false).state.alpha;
        s.material.params.alpha = 0.5;
        s.material.slsf2 &= !1;
        s
    };
    let (front, back) = (moved(0.0, -1.0, 0.0), moved(0.0, 1.0, 0.0));
    // Further out, so that either one alone still sorts wrongly from there.
    let (before_it, behind_it) = (moved(0.0, -1.5, 0.0), moved(0.0, 1.5, 0.0));
    for skinned in [false, true] {
        let mut made = loaded(vec![glass(back)], vec![glow(front, skinned)]);
        let want = shot(&mut made, &scene);
        let mut r = loaded(vec![glass(before_it)], vec![glow(behind_it, skinned)]);
        let before = shot(&mut r, &scene);
        let effect = match skinned {
            true => bent(FX, [front; 2]),
            false => to(FX, front),
        };
        r.set_places(&[to(A, back), effect]);
        assert!(shot(&mut r, &scene) == want, "skinned: {skinned}");
        assert!(before != want);
    }
}
