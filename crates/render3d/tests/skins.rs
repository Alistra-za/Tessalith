//! A skin at rest stands where its skin data puts it (Note KU), as the game's bones would.
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
mod common;

use builder::scenes::skinned_tris;
use nif::geom::Mesh;
use nif::material::MaterialState;
use render3d::scene::{Camera, DirLight, Scene};
use render3d::{parse, ParsedNif, ParsedShape, Renderer, ShaderSource, ShapeId};
use std::sync::Arc;

type M = [[f32; 4]; 3];
const SIZE: u32 = 64;

/// About Z, so that a patch facing the camera turns away from it; then moved.
const TURNED: M = [
    [0.8, -0.6, 0.0, 0.3],
    [0.6, 0.8, 0.0, 0.2],
    [0.0, 0.0, 1.0, -0.4],
];

/// A patch facing the front camera.
fn quad() -> Mesh {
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
        ..Mesh::default()
    }
}

/// Every vertex hangs on another bone, up to the last one there is.
fn boned(mut m: Mesh) -> Mesh {
    m.bone_weights = vec![[0.75, 0.25, 0.0, 0.0]; 4];
    m.bone_indices = vec![[0, 1, 0, 0], [7, 79, 0, 0], [40, 0, 0, 0], [79, 3, 0, 0]];
    m
}

fn part(mesh: Mesh, world: M, skinned: bool) -> ParsedShape {
    let mut material = MaterialState::builtin_default();
    material.slsf1 |= 1 << 31; // Z_Buffer_Test
    material.slsf2 |= 1 << 4; // Double_Sided
    material.set_slot_raw(0, r"textures\test\grey.dds");
    material.skinned = skinned;
    ParsedShape {
        id: ShapeId(1),
        name: "part".into(),
        mesh: Arc::new(mesh),
        world,
        material,
    }
}

fn loaded(shape: ParsedShape, normal: [u8; 4]) -> Renderer {
    let cache = common::shared_cache().to_path_buf();
    let mut r = Renderer::with_source(ShaderSource::Bundled, cache).unwrap();
    r.set_features_on(true);
    r.set_deferred(true).unwrap();
    let nif = ParsedNif {
        shapes: vec![shape],
        ..Default::default()
    };
    let rep = r.load_parsed(&nif, &|p| match p {
        "textures/test/grey.dds" => Some(common::dds_rgba8(1, 1, &[[150, 150, 150, 255]])),
        "textures/test/normal.dds" => Some(common::dds_rgba8(1, 1, &[normal])),
        _ => None,
    });
    let clean = rep.errors.is_empty() && rep.compile_errors.is_empty();
    assert!(clean && rep.shapes == 1, "{rep:?}");
    r
}

fn scene() -> Scene {
    Scene {
        camera: Camera::Orbit {
            target: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            distance: 6.0,
        },
        dir_light: DirLight {
            direction: [0.6, -0.8, 0.0],
            color: [1.0; 3],
        },
        ..Scene::neutral()
    }
}

fn picture(shape: ParsedShape, normal: [u8; 4]) -> Vec<u8> {
    let mut r = loaded(shape, normal);
    r.render(&scene(), SIZE, SIZE).unwrap()
}

/// The largest step between two pictures.
fn apart(a: &[u8], b: &[u8]) -> u8 {
    let steps = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
    steps.max().unwrap()
}

/// The place of the shape is that of a rigid one: its corners, its normals, and the sphere the view is framed by. An
/// edit of the material keeps it.
#[test]
fn a_skin_stands_where_a_rigid_shape_would() {
    let flat = [128, 128, 255, 255];
    let rigid = picture(part(quad(), TURNED, false), flat);
    let mut r = loaded(part(boned(quad()), TURNED, true), flat);
    let skin = r.render(&scene(), SIZE, SIZE).unwrap();
    assert!(apart(&rigid, &skin) <= 1, "{}", apart(&rigid, &skin));
    assert_eq!(
        r.bounds(),
        loaded(part(quad(), TURNED, false), flat).bounds()
    );
    let stored = picture(part(boned(quad()), common::IDENT, true), flat);
    assert!(apart(&stored, &skin) > 20, "the place counts");
    let straight = picture(part(quad(), common::IDENT, false), flat);
    assert!(apart(&stored, &straight) <= 1, "no place, as before");

    let mut dull = r.shapes()[0].material.clone();
    dull.params.glossiness = 5.0;
    let same = r.shapes()[0].material.clone();
    r.set_material(ShapeId(1), dull, &|_| None).unwrap();
    r.set_material(ShapeId(1), same, &|_| None).unwrap();
    assert!(r.render(&scene(), SIZE, SIZE).unwrap() == skin, "edited");
}

/// A model-space normal map (bodies, hands, heads) takes its turn from the bones too.
#[test]
fn a_turned_skin_transform_turns_a_model_space_normal() {
    let byte = |v: f32| ((v + 1.0) * 127.5).round() as u8;
    let msn = |world: M, mesh: Mesh, n: [f32; 3]| {
        let mut s = part(boned(mesh), world, true);
        s.material.slsf1 |= 1 << 12; // Model_Space_Normals
        s.material.set_slot_raw(1, r"textures\test\normal.dds");
        // The maps hold x, z, y.
        picture(s, [byte(n[0]), byte(n[2]), byte(n[1]), 255])
    };
    let turn = |p: &[f32; 3], t: f32| {
        let row = |r: &[f32; 4]| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + t * r[3];
        [row(&TURNED[0]), row(&TURNED[1]), row(&TURNED[2])]
    };
    // The light only grazes this way; turned, it is well lit.
    let grazed = [-0.8, -0.6, 0.0];
    let mut there = quad();
    there.positions.iter_mut().for_each(|p| *p = turn(p, 1.0));
    there.normals.iter_mut().for_each(|n| *n = turn(n, 0.0));
    let by_hand = msn(common::IDENT, there.clone(), turn(&grazed, 0.0));
    let by_place = msn(TURNED, quad(), grazed);
    let step = apart(&by_hand, &by_place);
    assert!(step <= 2, "{step}");
    let unturned = msn(common::IDENT, there, grazed);
    assert!(apart(&unturned, &by_place) > 10, "the turn is to be seen");
}

/// The places a file gives, not the nodes above: the root stands 7 up.
#[test]
fn two_skins_stand_together() {
    let b = skinned_tris(&[[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, -120.0, 2.0]], false);
    let p = parse(&b);
    assert_eq!((p.warnings.len(), p.errors.len()), (0, 0), "{p:?}");
    assert_eq!(p.shapes[0].world, common::IDENT);
    let want = [
        [0.5, 0.0, 0.0, 0.0],
        [0.0, 0.5, 0.0, 0.0],
        [0.0, 0.0, 0.5, 60.0],
    ];
    assert_eq!(p.shapes[1].world, want);
    let fx = parse(&skinned_tris(&[[0.0, 0.0, -120.0, 2.0]], true));
    assert_eq!((fx.effects[0].world, fx.warnings.len()), (want, 0));
}

/// Not by the nodes above it, which say nothing about a skin.
#[test]
fn an_unreadable_skin_keeps_its_stored_place() {
    let note = "Skin: its skin data can't be read";
    for bad in [[0.0, 0.0, 5.0, 0.0], [f32::NAN, 0.0, 5.0, 1.0]] {
        let p = parse(&skinned_tris(&[bad], false));
        assert_eq!(p.shapes[0].world, common::IDENT, "{bad:?}");
        let [line] = &p.warnings[..] else {
            panic!("{:?}", p.warnings);
        };
        assert!(line.starts_with(note), "{line}");
        assert!(p.errors.is_empty(), "the picture is still made");
        let fx = parse(&skinned_tris(&[bad], true));
        assert_eq!(fx.effects[0].world, common::IDENT, "{bad:?}");
        assert_eq!(fx.warnings, p.warnings);
    }
}
