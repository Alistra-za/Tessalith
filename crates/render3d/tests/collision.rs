//! Collision over the picture (Note KW).
mod common;

use nif::collision::{Body, Kind, Solid, Triangle};
use nif::graph::Mat3x4;
use nif::material::MaterialState;
use render3d::scene::{Background, Camera, Scene};
use render3d::{
    DebugOutput, ParsedBody, ParsedNif, ParsedShape, Place, Renderer, ShaderSource, ShapeId,
};
use std::sync::Arc;

const SIZE: u32 = 64;

/// A patch across the camera's view, `y` units behind the origin and `r` wide each way.
fn patch(y: f32, r: f32) -> Vec<Triangle> {
    let [a, b, c, d] = [[-r, y, -r], [r, y, -r], [r, y, r], [-r, y, r]];
    vec![[a, b, c], [a, c, d]]
}

fn moved(x: f32) -> Mat3x4 {
    let mut m = common::IDENT;
    m[0][3] = x;
    m
}

fn body(kind: Kind, triangles: Vec<Triangle>, world: Mat3x4) -> ParsedBody {
    let solid = Solid {
        name: "mesh",
        material: 0,
        triangles,
    };
    let body = Body {
        object: 5,
        node: 0,
        body: 6,
        kind,
        layer: 1,
        solids: vec![solid],
        left_out: vec![],
    };
    ParsedBody {
        id: ShapeId(5),
        world,
        body: Arc::new(body),
    }
}

/// A grey wall at the origin, 1 wide each way.
fn wall() -> ParsedShape {
    let mesh = nif::geom::Mesh {
        positions: vec![
            [-1.0, 0.0, -1.0],
            [1.0, 0.0, -1.0],
            [1.0, 0.0, 1.0],
            [-1.0, 0.0, 1.0],
        ],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        normals: vec![[0.0, -1.0, 0.0]; 4],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        ..Default::default()
    };
    let mut material = MaterialState::builtin_default();
    material.slsf1 |= 1 << 31; // Z_Buffer_Test
    material.slsf2 |= 1 << 4; // Double_Sided
    ParsedShape {
        id: ShapeId(1),
        name: "wall".into(),
        mesh: Arc::new(mesh),
        world: common::IDENT,
        material,
    }
}

fn loaded(shapes: Vec<ParsedShape>, collision: Vec<ParsedBody>, deferred: bool) -> Renderer {
    let cache = common::shared_cache().to_path_buf();
    let mut r = Renderer::with_source(ShaderSource::Bundled, cache).unwrap();
    r.set_features_on(true);
    r.set_deferred(deferred).unwrap();
    let nif = ParsedNif {
        shapes,
        collision,
        ..Default::default()
    };
    let rep = r.load_parsed(&nif, &|_| {
        Some(common::dds_rgba8(1, 1, &[[128, 128, 255, 255]]))
    });
    assert!(
        rep.errors.is_empty() && rep.compile_errors.is_empty(),
        "{rep:?}"
    );
    assert_eq!(rep.collision, nif.collision.len());
    r
}

fn scene(collision: bool) -> Scene {
    Scene {
        camera: Camera::Orbit {
            target: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            distance: 6.0,
        },
        background: Background::rgb([0.0; 3]),
        collision,
        ..Scene::neutral()
    }
}

fn shot(r: &mut Renderer, s: &Scene) -> Vec<u8> {
    r.render(s, SIZE, SIZE).unwrap()
}

fn at(px: &[u8], x: u32, y: u32) -> [i32; 3] {
    let i = ((y * SIZE + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2]].map(i32::from)
}

/// Beside the diagonal of a patch.
const MIDDLE: (u32, u32) = (34, 26);

fn change(r: &mut Renderer, s: &Scene) -> i32 {
    let (x, y) = MIDDLE;
    let on = at(&shot(r, s), x, y);
    let off = Scene {
        collision: false,
        ..s.clone()
    };
    let off = at(&shot(r, &off), x, y);
    (0..3).map(|k| (on[k] - off[k]).abs()).max().unwrap()
}

#[test]
fn it_is_drawn_over_the_model_and_faintly_behind_it() {
    for deferred in [true, false] {
        let of = |y| body(Kind::Fixed, patch(y, 1.0), common::IDENT);
        let front = change(
            &mut loaded(vec![wall()], vec![of(-1.0)], deferred),
            &scene(true),
        );
        let behind = change(
            &mut loaded(vec![wall()], vec![of(1.0)], deferred),
            &scene(true),
        );
        assert!(front > 40, "{front}, deferred {deferred}");
        assert!(
            (4..front / 2).contains(&behind),
            "{behind} of {front}, deferred {deferred}"
        );
        // In the very surface of the model it is in front, all of it.
        let r = &mut loaded(vec![wall()], vec![of(0.0)], deferred);
        let within = change(r, &scene(true));
        assert!((within - front).abs() < 15, "{within} is not {front}");
    }
}

/// Seen aslant, a part of a surface has other depths than the whole.
#[test]
fn a_box_in_the_surface_of_the_model_is_seen_whole() {
    let part = [[-0.83, 0.0, -0.61], [0.71, 0.0, -0.77], [0.13, 0.0, 0.87]];
    let b = body(Kind::Fixed, vec![part], common::IDENT);
    let mut r = loaded(vec![wall()], vec![b.clone()], true);
    let mut s = scene(true);
    s.camera = Camera::Orbit {
        target: [0.0; 3],
        yaw: 1.1,
        pitch: 0.4,
        distance: 3.0,
    };
    let seen = |r: &mut Renderer| {
        let on = shot(r, &s);
        let off = shot(
            r,
            &Scene {
                collision: false,
                ..s.clone()
            },
        );
        let strong = |x: &u32| {
            let (a, b) = (at(&on, x % SIZE, x / SIZE), at(&off, x % SIZE, x / SIZE));
            (0..3).any(|k| (a[k] - b[k]).abs() > 30)
        };
        (0..SIZE * SIZE).filter(strong).count()
    };
    let within = seen(&mut r);
    let mut near = b;
    near.world[1][3] = -0.01;
    let front = seen(&mut loaded(vec![wall()], vec![near], true));
    assert!(
        front > 100 && within.abs_diff(front) * 20 < front,
        "{within} {front}"
    );
}

#[test]
fn switched_off_it_changes_nothing() {
    let b = body(Kind::Physics, patch(-1.0, 1.0), common::IDENT);
    let mut without = loaded(vec![wall()], vec![], true);
    let mut with = loaded(vec![wall()], vec![b], true);
    let bare = shot(&mut without, &scene(false));
    assert!(shot(&mut with, &scene(false)) == bare);
    assert!(shot(&mut with, &scene(true)) != bare);
    // Nothing of it stays in the next picture.
    assert!(shot(&mut with, &scene(false)) == bare);
    assert!(shot(&mut without, &scene(true)) == bare);
}

#[test]
fn it_is_drawn_with_a_debug_output() {
    let b = body(Kind::Trigger, patch(-1.0, 1.0), common::IDENT);
    let mut r = loaded(vec![wall()], vec![b], true);
    r.set_debug_output(DebugOutput::NormalWorld).unwrap();
    assert!(change(&mut r, &scene(true)) > 40);
}

#[test]
fn what_moves_a_body_gives_it_its_colour() {
    let mut seen: Vec<[i32; 3]> = vec![];
    for kind in [Kind::Fixed, Kind::Animated, Kind::Physics, Kind::Trigger] {
        let b = body(kind, patch(-1.0, 1.0), common::IDENT);
        let c = at(
            &shot(&mut loaded(vec![], vec![b], true), &scene(true)),
            MIDDLE.0,
            MIDDLE.1,
        );
        for o in &seen {
            let apart = (0..3).map(|k| (c[k] - o[k]).abs()).max().unwrap();
            assert!(apart > 40, "{kind:?}: {c:?} is close to {o:?}");
        }
        seen.push(c);
    }
}

#[test]
fn collision_alone_is_framed_and_drawn() {
    let b = body(Kind::Animated, patch(0.0, 2.0), moved(300.0));
    let mut r = loaded(vec![], vec![b], true);
    let (c, radius) = r.bounds().unwrap();
    assert_eq!(c, [300.0, 0.0, 0.0]);
    assert!((radius - 8f32.sqrt()).abs() < 1e-3);
    let s = Scene {
        camera: Camera::Auto,
        ..scene(true)
    };
    let px = shot(&mut r, &s);
    assert!(at(&px, 34, 28)[0] > 60, "{:?}", at(&px, 34, 28));
}

/// The model gives the camera its range; what lies far outside it is seen all the same.
#[test]
fn collision_far_from_the_model_is_not_cut() {
    let far = body(Kind::Fixed, patch(900.0, 300.0), common::IDENT);
    let mut r = loaded(vec![wall()], vec![far], true);
    assert!(r.bounds().unwrap().1 < 2.0, "it frames the model");
    let px = shot(&mut r, &scene(true));
    assert!(at(&px, 18, 24)[2] > 60, "{:?}", at(&px, 18, 24));
}

#[test]
fn it_goes_where_it_is_put_and_back() {
    let b = body(Kind::Animated, patch(0.0, 0.5), common::IDENT);
    let mut r = loaded(vec![], vec![b], true);
    let (x, y) = MIDDLE;
    let home = shot(&mut r, &scene(true));
    assert!(at(&home, x, y)[0] > 60);
    r.set_places(&[Place {
        id: ShapeId(5),
        world: moved(1.5),
        hidden: false,
        bones: None,
    }]);
    let away = shot(&mut r, &scene(true));
    assert_eq!(at(&away, x, y), [0; 3]);
    assert_eq!(r.collision_bounds().unwrap().0, [1.5, 0.0, 0.0]);
    r.clear_places();
    assert!(shot(&mut r, &scene(true)) == home);
}

#[test]
fn a_body_no_camera_can_reach_is_left_out() {
    let far = body(Kind::Fixed, patch(0.0, 1.0), moved(f32::NAN));
    let empty = body(Kind::Fixed, vec![], common::IDENT);
    let cache = common::shared_cache().to_path_buf();
    let mut r = Renderer::with_source(ShaderSource::Bundled, cache).unwrap();
    let nif = ParsedNif {
        collision: vec![far, empty],
        ..Default::default()
    };
    assert_eq!(r.load_parsed(&nif, &|_| None).collision, 0);
    assert_eq!(r.bounds(), None);
    shot(&mut r, &scene(true));
}

/// "Furniture" stands at the root; "Constraint" is a body that physics moves.
#[test]
fn a_file_has_its_bodies_where_their_nodes_are() {
    let b = include_bytes!("../../nif/tests/fixtures/TestNifFile_Furniture_Col_SE.nif");
    let nif = render3d::parse(b);
    let h = nif::header::Header::parse(b).unwrap();
    let g = nif::graph::read_graph(&h, b);
    assert!(nif.collision.len() >= 2);
    for c in &nif.collision {
        assert_eq!(c.id.0, c.body.object);
        assert_eq!(c.world, nif::graph::place(&g, &h, b, c.body.node).unwrap());
        assert!(!c.body.solids.is_empty());
    }
}

/// An editor parses at each step of a drag; the places of the nodes are new each time.
#[test]
fn an_edit_beside_the_collision_does_not_read_it_again() {
    let b = include_bytes!("../../nif/tests/fixtures/TestNifFile_Furniture_Col_SE.nif");
    let first = render3d::parse(b);
    let h = nif::header::Header::parse(b).unwrap();
    let mut moved = b.to_vec();
    let node = first.collision[0].body.node as usize;
    // Behind the name, the extra data, the controller and the flags.
    let at = nif::net::read_net(&h, b, node).unwrap().end + 4;
    let x = f32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    moved[at..at + 4].copy_from_slice(&(x + 7.0).to_le_bytes());
    let again = render3d::parse_again(&moved, &first);
    let (old, new) = (&first.collision[0], &again.collision[0]);
    assert!(std::sync::Arc::ptr_eq(&old.body, &new.body));
    assert_ne!(old.world, new.world);
    // A changed layer is read.
    let at = h.offsets()[old.body.body as usize] + 4;
    moved[at] ^= 1;
    let again = render3d::parse_again(&moved, &again);
    assert_eq!(again.collision[0].body.layer, old.body.layer ^ 1);
}
