//! What may touch what, and that it then does, on a point that falls onto a plate.
use smp_sim::system::{Body, Frame, Solver, State, World};
use smp_sim::touch::{settle, Contact, Mesh, Point, Shared, SkinBone, Touch};

fn mesh(body: i32, points: &[[f32; 3]], triangles: Option<Vec<[u32; 3]>>) -> Mesh {
    let point = |p: &[f32; 3]| Point {
        pos: *p,
        weights: [1.0, 0.0, 0.0, 0.0],
        bones: [0; 4],
    };
    Mesh {
        name: "mesh".into(),
        system: 0,
        shared: Shared::Public,
        disabled: false,
        disable_tag: String::new(),
        disable_priority: 0,
        margin: 0.5,
        penetration: 1.0,
        bones: vec![SkinBone {
            body,
            to_bone: Frame::default(),
            scale: 1.0,
            centre: [0.0; 3],
            radius: 20.0,
            threshold: 0.0,
        }],
        points: points.iter().map(point).collect(),
        triangles,
        tags: vec![],
        can_tags: vec![],
        no_tags: vec![],
        can_bones: vec![],
        no_bones: vec![],
        posed: false,
    }
}

/// Where the point is after two seconds. It starts at 3, and the plate lies at 0.
fn falls(change: impl Fn(&mut Mesh, &mut Mesh)) -> f32 {
    way(change)[119]
}

/// Where it is after each step.
fn way(change: impl Fn(&mut Mesh, &mut Mesh)) -> Vec<f32> {
    let corners = [[-9.0, -9.0, 0.0], [9.0, -9.0, 0.0], [0.0, 9.0, 0.0]];
    let (mut plate, mut point) = (
        mesh(0, &corners, Some(vec![[0, 1, 2]])),
        mesh(1, &[[0.0; 3]], None),
    );
    change(&mut plate, &mut point);
    let still = Body {
        kinematic: 1,
        inv_mass: 0.0,
        inv_inertia: [0.0; 3],
        ..Body::default()
    };
    let mut w = World::with(
        &Solver::default(),
        &[still, Body::default()],
        &[],
        &[Touch::default(); 2],
        &[plate, point],
    );
    let at = |z| State {
        at: Frame {
            pos: [0.0, 0.0, z],
            ..Frame::default()
        },
        ..State::default()
    };
    w.set_state(0, &at(0.0));
    w.set_state(1, &at(3.0));
    let step = |_| {
        w.set_force(1, [0.0, 0.0, -50.0], [0.0; 3]);
        w.step(1.0 / 60.0);
        w.state(1).at.pos[2]
    };
    (0..120).map(step).collect()
}

fn word(w: &str) -> Vec<String> {
    vec![w.into()]
}

#[test]
fn a_point_comes_to_rest_on_a_plate_where_their_margins_meet() {
    let z = falls(|_, _| {});
    assert!((z - 1.0).abs() < 0.1, "{z}");
    let z = falls(|plate, _| plate.margin = 1.0);
    assert!((z - 1.5).abs() < 0.1, "{z}");
}

#[test]
fn it_falls_through_where_the_rules_say_so() {
    let held = |change: &dyn Fn(&mut Mesh, &mut Mesh)| falls(change) > 0.0;
    // Both sides are asked. Tags count without case.
    assert!(held(
        &|a, b| (a.tags, b.can_tags) = (word("Body"), word("body"))
    ));
    assert!(!held(
        &|a, b| (a.tags, b.can_tags) = (word("Body"), word("head"))
    ));
    assert!(!held(
        &|a, b| (a.tags, b.no_tags) = (word("Body"), word("BODY"))
    ));
    assert!(!held(&|a, _| a.can_tags = word("hair")));
    // An empty tag is one too.
    assert!(!held(&|a, _| a.can_tags = word("")));
    assert!(held(&|_, b| b.shared = Shared::Private));
    assert!(!held(&|_, b| (b.shared, b.system) = (Shared::Private, 1)));
    assert!(held(&|_, b| (b.shared, b.system) = (Shared::Internal, 1)));
    assert!(!held(&|a, _| a.shared = Shared::External));
    assert!(!held(&|a, _| a.disabled = true));
    assert!(!held(&|_, b| b.no_bones = vec![0]));
    assert!(held(&|_, b| b.can_bones = vec![0]));
    // Everything it has lies below the threshold.
    assert!(!held(&|_, b| b.bones[0].threshold = 1.0));
}

#[test]
fn one_of_those_with_a_disable_tag_is_left() {
    let one = |tag: &str, priority: i32, tags: &str| Mesh {
        disable_tag: tag.into(),
        disable_priority: priority,
        tags: word(tags),
        ..mesh(0, &[], None)
    };
    let off = |mut m: Vec<Mesh>| {
        settle(&mut m);
        m.iter().map(|m| m.disabled).collect::<Vec<_>>()
    };
    assert_eq!(
        off(vec![
            one("legs", 1, "a"),
            one("Legs", 2, "b"),
            one("", 0, "c")
        ]),
        [true, false, false]
    );
    // Something else is the legs already.
    assert_eq!(
        off(vec![one("legs", 1, "a"), one("", 0, "LEGS")]),
        [true, false]
    );
    // A tag of a mesh that can be switched off itself doesn't count.
    assert_eq!(
        off(vec![one("legs", 1, "a"), one("arms", 1, "legs")]),
        [false, false]
    );
}

/// A ball that hits a wall at 10 units a second and turns at 5 radians a second: how it leaves.
fn hits(touch: Touch) -> (f32, f32) {
    let wall = Body {
        kinematic: 1,
        inv_mass: 0.0,
        inv_inertia: [0.0; 3],
        ..Body::default()
    };
    let mut w = World::with(
        &Solver::default(),
        &[wall, Body::default()],
        &[],
        &[touch; 2],
        &[],
    );
    w.set_state(0, &State::default());
    let mut ball = State::default();
    (ball.at.pos, ball.lin, ball.ang) = ([0.0, 0.0, 1.0], [0.0, 0.0, -10.0], [5.0, 0.0, 0.0]);
    w.set_state(1, &ball);
    w.give_contacts(&[Contact {
        a: 1,
        b: 0,
        normal: [0.0, 0.0, 1.0],
        distance: -0.01,
        friction: 0.0,
        ..Contact::default()
    }]);
    w.step(1.0 / 60.0);
    (w.state(1).lin[2], w.state(1).ang[0])
}

#[test]
fn a_bounce_and_a_rolling_friction_count() {
    let plain = hits(Touch::default());
    let bounce = hits(Touch {
        restitution: 1.0,
        ..Touch::default()
    });
    let rolling = hits(Touch {
        rolling_friction: 1.0,
        ..Touch::default()
    });
    println!("{plain:?} {bounce:?} {rolling:?}");
    assert!(plain.0.abs() < 1.0 && bounce.0 > 8.0);
    assert!(plain.1 > 4.9 && rolling.1 < 4.5);
}

/// What one world leaves behind doesn't reach another, beside it or after it.
#[test]
fn a_second_world_gives_the_same_numbers() {
    let whole = || way(|_, _| {}).into_iter().map(f32::to_bits);
    // These first: the first world of all sets Bullet up.
    let beside: Vec<_> = (0..4)
        .map(|_| std::thread::spawn(move || whole().collect::<Vec<_>>()))
        .collect();
    let after: Vec<u32> = whole().collect();
    for t in beside {
        assert_eq!(t.join().unwrap(), after);
    }
}
