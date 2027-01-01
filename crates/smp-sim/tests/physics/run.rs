//! A strand of three bones on a head, made here: what `drive` and `Player` do with a system from files.
use crate::builder::{scenes::node, Nif, W};
use nif::nodes::{add_node, file, NewNode};
use smp_sim::build::{build, System};
use smp_sim::drive::{drive, seen, wind, Act, Clock, Motion, Player, Shot, Sim, TurnLimit};
use smp_sim::place::{around, length, times, turns};
use smp_sim::system::{Body, Frame, Solver, World};
use smp_sim::tree::Tree;

const HEAD: &str = "NPC Head [Head]";

/// A NIF of nodes, each below the one before it.
fn nodes(chain: &[(&str, [f32; 3])]) -> Vec<u8> {
    let mut nif = file("NiNode", b"root").unwrap();
    let mut under = "";
    for (name, at) in chain {
        let node = NewNode {
            kind: "NiNode",
            name: name.as_bytes(),
            under: under.as_bytes(),
            at: *at,
            holds: &[],
        };
        nif = add_node(&nif, &node).unwrap().bytes;
        under = name;
    }
    nif
}

/// A second node of a name is a node of its own, but one that the skeleton has is the skeleton's.
#[test]
fn a_block_is_its_own_node() {
    let mut tree = Tree::read(&nodes(&[("NPC", [0.0; 3]), (HEAD, [0.0; 3])]), None).unwrap();
    // Block 0 is the file's root.
    let mesh = nodes(&[
        (HEAD, [0.0; 3]),
        ("Socket", [1.0, 0.0, 0.0]),
        ("socket", [2.0, 0.0, 0.0]),
    ]);
    let part = tree.merge(&mesh).unwrap();
    let [head, one, two] = [1, 2, 3].map(|b| part.node(b).unwrap());
    assert_eq!(part.node(0), None);
    assert_eq!(Some(head), tree.known(HEAD));
    assert_eq!(tree.find(&part, "Socket"), Some(one));
    assert_eq!([one, two].map(|n| tree.nodes[n].local.pos[0]), [1.0, 2.0]);
}

/// The head is as the file stretches it, though a body follows it.
#[test]
fn a_node_that_stands_still_keeps_its_stretch() {
    let (mut tree, system) = strand("").unwrap();
    let head = tree.known(HEAD).unwrap();
    let shots = drive(
        &tree,
        &system,
        1.0,
        &Solver::default(),
        Motion::Stand,
        0.0,
        60.0,
    )
    .unwrap();
    let plain = seen(&tree, &system, 1.0, &shots[0], 0);
    tree.nodes[head].local.turn = [[1.2, 0.0, 0.0], [0.0, 1.2, 0.0], [0.0, 0.0, -1.2]];
    let at = seen(&tree, &system, 1.0, &shots[0], 0);
    let side = |m: &[[f32; 4]; 3]| [0, 1, 2].map(|i| m[i][i]);
    assert_eq!(
        (side(&plain[head]), side(&at[head])),
        ([1.0; 3], [1.2, 1.2, -1.2])
    );
    assert_eq!(at[head][2][3], 120.0);
    let tip = tree.nodes.len() - 1;
    assert_eq!(at[tip], plain[tip]);
}

/// Seen from a stretched node, the others are where they are without the stretch.
#[test]
fn a_stretched_anchor_leaves_the_rest_in_place() {
    let (mut tree, system) = strand("").unwrap();
    let head = tree.known(HEAD).unwrap();
    let shots = drive(
        &tree,
        &system,
        1.0,
        &Solver::default(),
        Motion::Turn,
        1.5,
        60.0,
    )
    .unwrap();
    let shot = shots.last().unwrap();
    let plain = seen(&tree, &system, 1.0, shot, head);
    tree.nodes[head].local.turn = [[1.2, 0.0, 0.0], [0.0, 1.2, 0.0], [0.0, 0.0, 1.2]];
    let at = seen(&tree, &system, 1.0, shot, head);
    assert_eq!(
        [0, 1, 2].map(|i| (at[head][i][i] * 10.0).round()),
        [12.0; 3]
    );
    for (a, b) in at.iter().zip(&plain).skip(head + 1) {
        let off = (0..3)
            .map(|i| (a[i][3] - b[i][3]).abs())
            .fold(0.0, f32::max);
        assert!(off < 1e-3, "{a:?} {b:?}");
    }
}

/// A mesh with a skin in partitions, as the game wants it, through to the world: its shape is there to touch.
#[test]
fn a_skinned_shape_becomes_a_surface() {
    let nif = include_bytes!("../../../nif/tests/fixtures/TestNifFile_Skinned_SE.nif");
    let mut tree = Tree::read(&nodes(&[("NPC", [0.0; 3])]), None).unwrap();
    let part = tree.merge(nif).unwrap();
    let xml = "<system><bone name='BoneA'/><bone name='BoneB'><mass>1</mass><inertia x='1' y='1' z='1'/></bone>
        <per-triangle-shape name='cylinder_1'><margin>3</margin></per-triangle-shape>
        <per-vertex-shape name='cylinder_2'><margin>3</margin></per-vertex-shape></system>";
    let system = build(&tree, &part, xml.as_bytes(), 1.0).unwrap();
    let names: Vec<_> = system.meshes.iter().map(|m| &m.name[..]).collect();
    assert_eq!(names, ["cylinder_1", "cylinder_2"], "{:?}", system.notes);
    for m in &system.meshes {
        assert!(!m.points.is_empty() && m.bones.len() == 2, "{}", m.name);
    }
    assert!(system.meshes[0]
        .triangles
        .as_ref()
        .is_some_and(|t| !t.is_empty()));
    // They stand 4 units apart, less than the two margins.
    let mut world = system.world(&Solver::default());
    world.step(1.0 / 60.0);
    assert!(!world.contacts().is_empty());
    let shots = drive(
        &tree,
        &system,
        1.0,
        &Solver::default(),
        Motion::Stand,
        1.0,
        60.0,
    )
    .unwrap();
    assert!(shots.iter().any(|s| s.touched[1] > 0.0));
}

/// The root is what the file's end says, not the first node that hangs on nothing. Of its entries the first with a name
/// and a text counts, in the order of its list.
#[test]
fn the_physics_file_is_the_one_on_the_root() {
    let named = |entries: &[(&str, Option<&str>)], root: i32| {
        let mut n = Nif::new(100);
        let names = ["loose", "root"].map(|s| n.string(s));
        n.block("NiNode", node(names[0], &[2], &[]));
        let list: Vec<i32> = (3..3 + entries.len() as i32).rev().collect();
        n.block("NiNode", node(names[1], &list, &[]));
        // Written back to front, so that the order of the blocks isn't that of the list.
        let loose = [("HDT Skinned Mesh Physics Object", Some("loose.xml"))];
        for (name, text) in loose.iter().chain(entries.iter().rev()) {
            let name = n.string(name);
            let text = text.map_or(-1, |t| n.string(t));
            n.block("NiStringExtraData", W::default().i32(name).i32(text).0);
        }
        n.roots = vec![root];
        let mut tree = Tree::read(&nodes(&[("NPC", [0.0; 3])]), None).unwrap();
        tree.merge(&n.bytes()).unwrap().physics
    };
    let hdt = "HDT Skinned Mesh Physics Object";
    let all = [
        ("Other", Some("no.xml")),
        (hdt, None),
        (hdt, Some("hair.xml")),
        (hdt, Some("late.xml")),
    ];
    assert_eq!(named(&all, 1).as_deref(), Some("hair.xml"));
    assert_eq!(named(&all, 0).as_deref(), Some("loose.xml"));
    assert_eq!((named(&[], 1), named(&all, -1)), (None, None));
    // An entry is no node.
    assert_eq!(named(&all, 2), None);
}

/// The strand's bones hang below each other, 6 units long each. `more`: what else the physics file says.
fn strand(more: &str) -> Result<(Tree, System), String> {
    let mut tree = Tree::read(
        &nodes(&[("NPC", [0.0; 3]), (HEAD, [0.0, 0.0, 120.0])]),
        None,
    )?;
    let below = [0.0, 0.0, -6.0];
    let hair = nodes(&[
        (HEAD, [0.0, 0.0, 120.0]),
        ("One", [0.0, -5.0, -6.0]),
        ("Two", below),
        ("Three", below),
    ]);
    let part = tree.merge(&hair)?;
    let bone = |n| {
        format!("<bone name='{n}'><mass>1</mass><inertia x='20' y='20' z='20'/><linearDamping>0.6</linearDamping><angularDamping>0.6</angularDamping></bone>")
    };
    let joint = |b, a| {
        format!("<generic-constraint bodyA='{b}' bodyB='{a}'><frameInB><origin x='0' y='0' z='0'/></frameInB>\
        <linearLowerLimit x='0' y='0' z='0'/><linearUpperLimit x='0' y='0' z='0'/>\
        <angularLowerLimit x='-1' y='-1' z='-1'/><angularUpperLimit x='1' y='1' z='1'/></generic-constraint>")
    };
    let xml = format!(
        "<system><bone name='{HEAD}'/>{}{}{}{}{}{}{more}</system>",
        bone("One"),
        bone("Two"),
        bone("Three"),
        joint("One", HEAD),
        joint("Two", "One"),
        joint("Three", "Two")
    );
    build(&tree, &part, xml.as_bytes(), 1.0).map(|s| (tree, s))
}

fn made() -> (Tree, System) {
    let (tree, s) = strand("").unwrap();
    assert!(
        s.notes.is_empty() && s.bones.len() == 4 && s.ties.len() == 3,
        "{:?}",
        s.notes
    );
    (tree, s)
}

fn off(a: [f32; 3], b: [f32; 3]) -> f32 {
    length(std::array::from_fn(|k| a[k] - b[k]))
}

/// The strand swings in each motion but standing, and hangs in the end as it does when nothing ever moved.
#[test]
fn every_motion_comes_to_rest_where_it_hangs() {
    let (tree, s) = made();
    let head = s.bones.iter().position(|b| b.name == HEAD).unwrap();
    let hang = |shot: &Shot, i: usize| shot.nodes[head].inverse().then(&shot.nodes[i]).pos;
    let run = |m| drive(&tree, &s, 1.0, &Solver::default(), m, 14.0, 60.0).unwrap();
    let still = run(Motion::Stand);
    for (name, m) in Motion::NAMES {
        let shots = run(m);
        let far = |(a, b): (&Shot, &Shot)| {
            (0..4)
                .map(|i| off(hang(a, i), hang(b, i)))
                .fold(0.0, f32::max)
        };
        let away: Vec<f32> = shots.iter().zip(&still).map(far).collect();
        let (most, end) = (
            away.iter().copied().fold(0.0, f32::max),
            *away.last().unwrap(),
        );
        println!("{name}: swings {most:.2} units, ends {end:.3} from where it hangs");
        assert!(end < 0.3, "{name}: {end}");
        assert_eq!(m == Motion::Stand, most < 1.0, "{name}: {most}");
        for shot in &shots {
            let head = off(shot.nodes[head].pos, shot.animated[head].pos);
            assert!(
                head < 0.05,
                "{name} at {}: the head is {head} off",
                shot.time
            );
        }
    }
}

#[test]
fn the_actor_moves_as_said() {
    let (tree, s) = made();
    // Half a turn in a quarter of a second is more than the plugin lets through: 10 radians a second.
    let turn = drive(&tree, &s, 1.0, &Solver::default(), Motion::Turn, 2.0, 60.0).unwrap();
    let angle = |n: usize| 2.0 * turn[n].actor.rot[2].abs().atan2(turn[n].actor.rot[3].abs());
    assert!((angle(72) - 2.0).abs() < 0.02 && (angle(80) - std::f32::consts::PI).abs() < 0.01);
    let y = |t: f32| Motion::Run.at(t).pos[1];
    assert!(
        (y(2.0) - 370.0 * 0.9).abs() < 0.1
            && (y(3.0) - 370.0 * 1.9).abs() < 0.1
            && y(5.0) == y(3.0)
    );
    let top = (0..300)
        .map(|n| Motion::Jump.at(n as f32 / 100.0).pos[2])
        .fold(0.0, f32::max);
    assert!((top - 76.0).abs() < 0.1, "{top}");
}

#[test]
fn what_makes_the_plugin_give_up_is_an_error() {
    for bad in [
        "<bone name='NPC'><collision-filter>08</collision-filter></bone>",
        "<bone name='NPC'><shape type='Box'/></bone>",
        "<bone name='NPC'><linearDamping>1e39</linearDamping></bone>",
        "<shape type='sphere'/>",
        "<bone",
    ] {
        assert!(strand(bad).is_err(), "{bad}");
    }
    // A shape that another mesh has is told, and the rest runs.
    let (_, s) = strand("<per-vertex-shape name='Body'/>").unwrap();
    assert!(
        s.notes.iter().any(|n| n.contains("no skinned shape Body")),
        "{:?}",
        s.notes
    );
}

/// Each piece limits a turn after the one before it, by what it remembers itself, so all but one of them hold it back once.
#[test]
fn every_further_piece_holds_a_fast_turn_back_for_a_frame() {
    let up = [0.0, 0.0, 1.0];
    for pieces in [1, 2, 3, 4, 7] {
        let mut stood = vec![0; pieces + 1];
        for start in 0..200 {
            let from = around(up, start as f32 * 0.0314);
            let to = turns(around(up, 3.1), from);
            let mut limit = TurnLimit::new(pieces, from);
            let mut at = from;
            let mut still = 0;
            for _ in 0..15 {
                let next = limit.limit(to, 1.0 / 55.0);
                still += usize::from((0..4).all(|i| (next[i] - at[i]).abs() < 1e-3));
                at = next;
            }
            stood[still] += 1;
        }
        println!(
            "{pieces} pieces: of 200 turns so many stood still for 0, 1, 2 … frames: {stood:?}"
        );
        assert!(stood[pieces - 1] > 100, "{stood:?}");
    }
}

#[test]
fn frames_are_cut_as_the_plugin_does() {
    let steps = |dt: f32, usual: f32| Clock::new(usual).frame(dt).map(|(t, s)| (t, s.len()));
    assert_eq!(steps(1.0 / 60.0, 1.0 / 60.0), Some((1.0 / 60.0, 1)));
    // A long frame: four steps at most, the rest of the time is lost.
    let (t, n) = steps(0.2, 1.0 / 60.0).unwrap();
    assert!((t - 4.0 / 60.0).abs() < 1e-6 && n == 4, "{t} {n}");
    // 30 frames a second: two steps each.
    assert_eq!(steps(1.0 / 30.0, 1.0 / 30.0).unwrap().1, 2);
    // A frame far shorter than usual waits for the next.
    let mut c = Clock::new(1.0 / 60.0);
    assert!(c.frame(0.002).is_none());
    assert!((c.frame(0.01).unwrap().0 - 0.012).abs() < 1e-6);
    // Just long enough not to wait.
    assert!(Clock::new(1.0 / 60.0).frame(0.0095).is_some());
    // An uneven frame moves the usual length by an eighth.
    let (_, s) = Clock::new(0.008).frame(0.012).unwrap();
    assert!(s.len() == 2 && (s[0] - 0.0085).abs() < 1e-6, "{s:?}");
    // A last bit under 1/300 s is left out.
    let (t, s) = Clock::new(1.0 / 60.0).frame(1.0 / 60.0 + 0.002).unwrap();
    assert!(s.len() == 1 && t > s[0]);
}

#[test]
fn frame_by_frame_is_the_whole_run() {
    let (tree, s) = made();
    let solver = Solver::default();
    let whole = drive(&tree, &s, 1.0, &solver, Motion::Run, 2.0, 60.0).unwrap();
    let new = || Player::new(&tree, &s, 1.0, &solver, Motion::Run, 60.0);
    let bits = |f: &[Frame]| -> Vec<u32> {
        f.iter()
            .flat_map(|f| f.pos.iter().chain(&f.rot))
            .map(|v| v.to_bits())
            .collect()
    };
    // Two at once, and one that begins when the others are under way: none knows of another.
    let (mut a, mut b) = (new(), new());
    let mut late = None;
    for (n, w) in whole.iter().enumerate() {
        for p in [&mut a, &mut b] {
            let shot = p.step().unwrap();
            assert!(
                shot.time == w.time && bits(&shot.nodes) == bits(&w.nodes),
                "frame {n}"
            );
        }
        if n >= 60 {
            let shot = late.get_or_insert_with(new).step().unwrap();
            assert!(
                bits(&shot.nodes) == bits(&whole[n - 60].nodes),
                "frame {}",
                n - 60
            );
        }
    }
    // Wind from the next frame on.
    a.set_wind(wind(0.55, 0.0));
    let (a, b) = (a.step().unwrap(), b.step().unwrap());
    assert!(bits(&a.nodes) != bits(&b.nodes));
}

#[test]
fn wind_blows_from_where_it_is_said_to() {
    let near = |a: [f32; 3], b: [f32; 3]| length(std::array::from_fn(|k| a[k] - b[k])) < 0.01;
    assert!(near(wind(1.0, 0.0), [0.0, -140.35, 0.0]) && near(wind(0.5, 90.0), [-70.18, 0.0, 0.0]));
    let mut w = World::new(
        &Solver::default(),
        &[
            Body::default(),
            Body {
                kinematic: 1,
                inv_mass: 0.0,
                ..Body::default()
            },
        ],
        &[],
    );
    let mut force = |factor: f32, twist: f32| {
        w.set_force(0, [0.0; 3], [0.0; 3]);
        w.blow(wind(0.5, 90.0), 3.0, &[factor; 2], &[twist; 2]);
        assert_eq!(w.state(1).force, [0.0; 3]);
        (w.state(0).force, w.state(0).torque)
    };
    let (one, half, twisted) = (force(1.0, 1.0), force(0.5, 1.0), force(1.0, 2.0));
    assert!(one.0[0] < -20.0 && one.0[1].abs() < 20.0, "{one:?}");
    assert!(
        near(times(half.0, 2.0), one.0) && near(times(half.1, 2.0), one.1),
        "{half:?}"
    );
    assert!(
        twisted.0 == one.0 && near(twisted.1, times(one.1, 2.0)) && length(one.1) > 1.0,
        "{twisted:?}"
    );
    assert_eq!(force(0.0, 1.0), ([0.0; 3], [0.0; 3]));
}

/// Time that a slow frame loses is lost for the gusts too, from a tenth of a second on.
#[test]
fn the_gusts_go_by_the_frames_time() {
    let (tree, s) = made();
    let nodes: Vec<Frame> = s
        .bones
        .iter()
        .map(|b| tree.place(b.node, 1.0).rigid())
        .collect();
    let mut sim = Sim::new(&s, &Solver::default());
    sim.wind = wind(0.3, 0.0);
    sim.reset(&nodes);
    sim.frame(&nodes, 0.02, &[0.01, 0.01]);
    sim.frame(&nodes, 0.018, &[1.0 / 60.0]);
    assert!((sim.blown - 0.038).abs() < 1e-6, "{}", sim.blown);
    sim.frame(&nodes, 0.4, &[0.1; 4]);
    assert!((sim.blown - 0.138).abs() < 1e-6, "{}", sim.blown);
}

/// A frame of several steps has one wind for all of them, so what hangs in it doesn't depend on the frame rate.
#[test]
fn wind_is_the_same_at_every_frame_rate() {
    let (tree, s) = made();
    let act = Act {
        motion: Motion::Stand,
        animation: None,
        wind: wind(0.3, 0.0),
    };
    let places = |fps: f32| -> Vec<Frame> {
        let shots = drive(&tree, &s, 1.0, &Solver::default(), act, 4.0, fps).unwrap();
        shots.last().unwrap().nodes.clone()
    };
    let at = places(60.0);
    for fps in [20.0, 30.0, 120.0] {
        let other = places(fps);
        let off = at
            .iter()
            .zip(&other)
            .map(|(a, b)| length(std::array::from_fn(|k| a.pos[k] - b.pos[k])))
            .fold(0.0, f32::max);
        println!("{fps}: {off}");
        assert!(off < 0.3, "{fps}: {off}");
    }
}

/// Each frame's wind is that of its first moment, however many steps it has.
#[test]
fn all_steps_of_a_frame_have_one_wind() {
    let (tree, s) = made();
    let nodes: Vec<Frame> = s
        .bones
        .iter()
        .map(|b| tree.place(b.node, 1.0).rigid())
        .collect();
    let force = |steps: &[f32]| -> Vec<[[f32; 3]; 2]> {
        let mut sim = Sim::new(&s, &Solver::default());
        sim.wind = wind(1.0, 0.0);
        sim.reset(&nodes);
        (0..20).for_each(|_| sim.frame(&nodes, 1.0 / 60.0, &[1.0 / 60.0]));
        sim.frame(&nodes, 4.0 / 60.0, steps);
        sim.states().iter().map(|s| [s.force, s.torque]).collect()
    };
    let one = force(&[1.0 / 60.0]);
    assert!(one.iter().any(|f| f[0][1] < -20.0), "{one:?}");
    assert_eq!(one, force(&[1.0 / 60.0; 4]));
}
