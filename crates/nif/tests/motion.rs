//! Nodes that move (Note KU): what a clip, or a controller that runs by itself, does to the node tree.
mod builder;
use builder::{scenes, Nif, W};
use nif::graph::{place, read_graph, world, IDENTITY};
use nif::header::Header;
use nif::keys::*;
use nif::model::read_model;
use nif::motion::{clip, free, Motion, Pose};

const NONE: f32 = f32::MIN;
/// Leaves everything alone.
const ALONE: TransformInterp = TransformInterp {
    translation: [NONE; 3],
    rotation: [NONE; 4],
    scale: NONE,
    data: -1,
};
const CLAMP: u32 = 2;
const LOOP: u32 = 0;

fn group<T: Clone>(ty: u32, keys: &[(f32, T)]) -> KeyGroup<T> {
    let key = |(time, value): &(f32, T)| Key {
        time: *time,
        value: value.clone(),
        forward: None,
        backward: None,
        tbc: (ty == 3).then_some([0.0; 3]),
    };
    KeyGroup {
        key_type: (!keys.is_empty()).then_some(ty),
        keys: keys.iter().map(key).collect(),
    }
}

fn data(rotation: Rotation, at: &[(f32, [f32; 3])], scale: &[(f32, f32)]) -> TransformKeys {
    TransformKeys {
        rotation,
        translation: group(1, at),
        scale: group(1, scale),
    }
}

/// Turns about z from 0 to 90 degrees in a second.
fn opens() -> TransformKeys {
    let quarter = std::f32::consts::FRAC_PI_2;
    let z = group(1, &[(0.0, 0.0), (1.0, quarter)]);
    data(Rotation::Xyz([z0(), z0(), z]), &[], &[])
}

fn z0() -> KeyGroup<f32> {
    group(1, &[(0.0, 0.0), (1.0, 0.0)])
}

/// Root (0) with "Door" (1) at (10, 0, 0), scaled by 2, which has "Leaf" (2) and "Smoke" (3), a particle system.
struct Scene {
    n: Nif,
    /// Interpolator, controller, node, controller type.
    tracks: Vec<(i32, i32, i32, i32)>,
}

impl Scene {
    fn new() -> Scene {
        let mut n = Nif::new(100);
        let names = ["Root", "Door", "Leaf", "Smoke"].map(|s| n.string(s));
        n.block("NiNode", scenes::node(names[0], &[], &[1]));
        let at = W::default().i32(names[1]).u32(0).i32(-1).u32(14);
        let at = at.fs(&[10.0, 0.0, 0.0]);
        let at = at.fs(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        let at = at.f(2.0).i32(-1).u32(2).i32(2).i32(3).u32(0);
        n.block("NiNode", at.0);
        n.block("BSTriShape", scenes::bstri_named(names[2], -1, -1));
        n.block("NiParticleSystem", scenes::net(names[3]).0);
        Scene { n, tracks: vec![] }
    }

    fn interp(&mut self, own: TransformInterp, keys: Option<TransformKeys>) -> i32 {
        let data = keys.map(|k| self.n.block("NiTransformData", encode_transform(&k)));
        let data = data.unwrap_or(own.data);
        let own = encode_transform_interp(&TransformInterp { data, ..own });
        self.n.block("NiTransformInterpolator", own)
    }

    fn track(&mut self, interp: i32, controller: i32, node: &str, kind: &str) {
        let (node, kind) = (self.n.string(node), self.n.string(kind));
        self.tracks.push((interp, controller, node, kind));
    }

    fn moves(mut self, node: &str, own: TransformInterp, keys: Option<TransformKeys>) -> Scene {
        let i = self.interp(own, keys);
        self.track(i, -1, node, "NiTransformController");
        self
    }

    /// Shown until 1 s, then hidden.
    fn blinks(mut self, target: i32) -> Scene {
        let bools = KeyData::Bool(group(5, &[(0.0, 1u8), (1.0, 0)]));
        let data = self.n.block("NiBoolData", encode_data(&bools));
        let of = W::default().u8(2).i32(data);
        let interp = self.n.block("NiBoolInterpolator", of.0);
        let c = scenes::ctrl_body(-1, 0x68, target, W::default().i32(-1));
        let c = self.n.block("NiVisController", c);
        self.track(interp, c, "nobody", "NiVisController");
        self
    }

    /// A controller of its own on `target`.
    fn runs(mut self, target: i32, flags: u16, stop: f32, keys: TransformKeys) -> Scene {
        let i = self.interp(ALONE, Some(keys));
        let mut c = scenes::ctrl_body(-1, flags, target, W::default().i32(i));
        c[18..22].copy_from_slice(&stop.to_le_bytes());
        self.n.block("NiTransformController", c);
        self
    }

    /// The tracks as the clip `name`, 0 to 2 s, listed by a manager.
    fn bytes(mut self, name: &str, cycle: u32) -> (Vec<u8>, u32) {
        let name = self.n.string(name);
        let w = W::default().i32(name).u32(self.tracks.len() as u32).u32(1);
        let w = self.tracks.iter().fold(w, |w, (interp, ctrl, node, kind)| {
            let w = w.i32(*interp).i32(*ctrl).u8(0).i32(*node).i32(-1);
            w.i32(*kind).i32(-1).i32(-1)
        });
        let w = w.f(1.0).i32(-1).u32(cycle).f(1.0).f(0.0).f(2.0);
        let s = self
            .n
            .block("NiControllerSequence", w.i32(-1).i32(-1).u16(0).0);
        let list = W::default().u8(0).u32(1).i32(s).i32(-1);
        let of = scenes::ctrl_body(-1, 0x4C, 0, list);
        self.n.block("NiControllerManager", of);
        self.n.roots = vec![0];
        (self.n.bytes(), s as u32)
    }

    fn motion(self, cycle: u32) -> (Vec<u8>, Motion) {
        let (b, s) = self.bytes("Open", cycle);
        let m = clip(&Header::parse(&b).unwrap(), &b, &read_model(&b).unwrap(), s);
        assert_eq!((m.start, m.stop), (0.0, 2.0));
        (b, m)
    }

    fn free(self, name: &str) -> (Vec<u8>, Motion) {
        let (b, _) = self.bytes(name, CLAMP);
        let m = free(&Header::parse(&b).unwrap(), &b, &read_model(&b).unwrap());
        (b, m)
    }
}

fn pose(b: &[u8], m: &Motion, t: f32) -> Pose {
    m.pose(&read_graph(&Header::parse(b).unwrap(), b), t)
}

/// The door's node at each time, with one track on it.
fn door(own: TransformInterp, keys: TransformKeys, cycle: u32, t: f32) -> [[f32; 4]; 3] {
    let (b, m) = Scene::new().moves("Door", own, Some(keys)).motion(cycle);
    assert_eq!(m.left_out, Vec::<String>::new());
    pose(&b, &m, t).graph.local[&1]
}

fn near(got: [[f32; 4]; 3], want: [[f32; 4]; 3]) {
    for (g, w) in got.as_flattened().iter().zip(want.as_flattened()) {
        assert!((g - w).abs() < 1e-4, "{got:?} is not {want:?}");
    }
}

/// The Time slider ends there: a clamped controller waits for its start and runs once.
#[test]
fn a_controller_ends_where_it_has_shown_everything() {
    let of = |flags: u16, phase: f32, freq: f32| {
        let mut s = Scene::new();
        let i = s.interp(ALONE, Some(opens()));
        let mut c = scenes::ctrl_body(-1, flags, 1, W::default().i32(i));
        for (at, v) in [(6, freq), (10, phase), (14, 2.0f32), (18, 4.0)] {
            c[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        s.n.block("NiTransformController", c);
        s.free("Open")
    };
    let (b, m) = of(0x4C, 0.0, 1.0);
    assert_eq!((m.start, m.stop), (0.0, 4.0), "clamped");
    assert_eq!(pose(&b, &m, 1.0), pose(&b, &m, 2.0), "waits");
    assert_eq!(of(0x4C, 1.0, 2.0).1.stop, 1.5, "phase and speed");
    assert_eq!(of(0x4C, 9.0, 1.0).1.stop, 0.0, "over before it starts");
    assert_eq!(of(0x48, 0.0, 2.0).1.stop, 1.0, "a loop");
    let end = |start| nif::anim::cycle_end(1.0, 0.0, start, 1.0, 0x4C);
    assert!(!end(f32::NAN).is_finite() && !end(f32::MIN - f32::MAX).is_finite());
    assert_eq!(of(0x4A, 0.0, 1.0).1.stop, 4.0, "there and back");
}

/// The file says itself which of two nodes with one name a clip means.
#[test]
fn the_palette_says_which_node_a_name_means() {
    let mut s = Scene::new().moves("Door", ALONE, Some(opens()));
    let names = [(b"Door".to_vec(), 2), (b"Leaf".to_vec(), 99)];
    let palette = nif::clips::encode_palette(0, &names).unwrap();
    s.n.block("NiDefaultAVObjectPalette", palette);
    let (_, m) = s.motion(CLAMP);
    assert_eq!(m.tracks.iter().map(|t| t.node).collect::<Vec<_>>(), [2]);
}

/// The door at rest: scaled by 2, at (10, 0, 0).
const REST: [[f32; 4]; 3] = [
    [2.0, 0.0, 0.0, 10.0],
    [0.0, 2.0, 0.0, 0.0],
    [0.0, 0.0, 2.0, 0.0],
];

#[test]
fn the_marker_leaves_a_channel_alone() {
    near(
        door(ALONE, data(Rotation::None, &[], &[]), CLAMP, 1.0),
        REST,
    );
    // Place and size stay, only the turn is the clip's.
    let open = [
        [0.0, -2.0, 0.0, 10.0],
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ];
    near(door(ALONE, opens(), CLAMP, 1.0), open);
}

#[test]
fn a_value_without_keys_is_held() {
    let own = TransformInterp {
        translation: [1.0, 2.0, 3.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: 0.5,
        data: -1,
    };
    let want = [
        [-0.5, 0.0, 0.0, 1.0],
        [0.0, -0.5, 0.0, 2.0],
        [0.0, 0.0, 0.5, 3.0],
    ];
    let (b, m) = Scene::new().moves("Door", own, None).motion(CLAMP);
    near(pose(&b, &m, 0.7).graph.local[&1], want);
    // With keys, the value says nothing.
    let k = data(Rotation::None, &[(0.0, [4.0, 5.0, 6.0])], &[]);
    let [x, y, z] = door(own, k, CLAMP, 1.0).map(|r| r[3]);
    assert_eq!([x, y, z], [4.0, 5.0, 6.0]);
}

#[test]
fn axes_turn_x_then_y_then_z() {
    let quarter = std::f32::consts::FRAC_PI_2;
    let still = |v: f32| group(1, &[(0.0, v)]);
    let k = Rotation::Xyz([still(quarter), KeyGroup::default(), still(quarter)]);
    let m = door(ALONE, data(k, &[], &[]), CLAMP, 0.0);
    // The door is scaled by 2: (0, 1, 0) goes to z.
    assert!((m[2][1] - 2.0).abs() < 1e-5, "{m:?}");
    assert!(m[0][1].abs() < 1e-5 && m[1][1].abs() < 1e-5, "{m:?}");
}

#[test]
fn each_axis_has_its_own_times() {
    let quarter = std::f32::consts::FRAC_PI_2;
    let z = group(1, &[(0.0, 0.0), (0.5, 0.0), (1.0, quarter)]);
    let x = group(1, &[(0.0, quarter), (2.0, quarter)]);
    let m = door(
        ALONE,
        data(Rotation::Xyz([x, z0(), z]), &[], &[]),
        CLAMP,
        0.5,
    );
    assert!((m[2][1] - 2.0).abs() < 1e-5 && (m[0][0] - 2.0).abs() < 1e-5);
}

#[test]
fn quaternions_go_the_short_way() {
    let half = std::f32::consts::FRAC_PI_4;
    let turned = [half.cos(), 0.0, 0.0, half.sin()];
    let at = |q: [f32; 4], ty| {
        let k = group(ty, &[(0.0, [1.0, 0.0, 0.0, 0.0]), (1.0, q)]);
        door(ALONE, data(Rotation::Quat(k), &[], &[]), CLAMP, 0.5)
    };
    // Half way to a quarter turn.
    let s = 2.0 * half.sin();
    let want = [[s, -s, 0.0, 10.0], [s, s, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0]];
    near(at(turned, 1), want);
    near(at(turned.map(|v| -v), 1), want);
    near(at(turned, 2), want);
    near(at(turned, 5), REST);
}

#[test]
fn smooth_keys_follow_hermite() {
    let mut scale = group(2, &[(0.0, 0.0), (2.0, 1.0)]);
    for (k, forward, backward) in [(0, 7.0, 1.0), (1, 0.0, 7.0)] {
        (scale.keys[k].forward, scale.keys[k].backward) = (Some(forward), Some(backward));
    }
    let k = TransformKeys {
        scale,
        ..data(Rotation::None, &[], &[])
    };
    let m = door(ALONE, k, CLAMP, 0.5);
    assert!((m[0][0] - 0.296_875).abs() < 1e-6, "{m:?}");
}

#[test]
fn constant_keys_step_at_the_next_key() {
    let k = |t| {
        let translation = group(5, &[(0.0, [1.0, 0.0, 0.0]), (1.0, [2.0, 0.0, 0.0])]);
        let k = TransformKeys {
            translation,
            ..data(Rotation::None, &[], &[])
        };
        door(ALONE, k, CLAMP, t)[0][3]
    };
    assert_eq!([k(0.99), k(1.0)], [1.0, 2.0]);
}

/// The clip is 2 s long.
#[test]
fn a_clamped_clip_stops_and_a_loop_goes_round() {
    let at = |cycle, t| {
        let k = data(
            Rotation::None,
            &[(0.0, [0.0; 3]), (2.0, [8.0, 0.0, 0.0])],
            &[],
        );
        door(ALONE, k, cycle, t)[0][3]
    };
    assert_eq!([at(CLAMP, 2.5), at(LOOP, 2.5)], [8.0, 2.0]);
}

#[test]
fn a_child_moves_with_its_node() {
    let (b, m) = Scene::new()
        .moves("Door", ALONE, Some(opens()))
        .motion(CLAMP);
    let h = Header::parse(&b).unwrap();
    let p = pose(&b, &m, 1.0);
    let mut leaf = IDENTITY;
    leaf[0][3] = 3.0;
    let at = world(&p.graph, 2, &leaf);
    near([at[0], at[1], at[2]], {
        let mut w = p.graph.local[&1];
        w[1][3] = 6.0;
        w
    });
    assert_eq!(place(&p.graph, &h, &b, 2), Some(p.graph.local[&1]));
    // Mods move shapes themselves.
    let k = data(Rotation::None, &[(0.0, [0.0, 0.0, 9.0])], &[]);
    let (b, m) = Scene::new().moves("Leaf", ALONE, Some(k)).motion(CLAMP);
    let p = pose(&b, &m, 0.0);
    let at = place(&p.graph, &Header::parse(&b).unwrap(), &b, 2).unwrap();
    assert_eq!(at[2][3], 18.0, "scaled by the door's 2");
}

#[test]
fn a_hidden_node_hides_its_children() {
    for (target, gone) in [(1, vec![1, 2, 3]), (3, vec![3])] {
        let (b, m) = Scene::new().blinks(target).motion(CLAMP);
        let hidden = |t| {
            let p = pose(&b, &m, t);
            (0..4).filter(|i| p.hides(*i)).collect::<Vec<u32>>()
        };
        assert_eq!(hidden(0.5), Vec::<u32>::new());
        assert_eq!(hidden(1.0), gone, "from the key on");
        assert_eq!(hidden(1.5), gone);
    }
}

#[test]
fn free_nodes_keep_their_own_time() {
    let shift = |x: f32| {
        data(
            Rotation::None,
            &[(0.0, [0.0; 3]), (4.0, [x, 0.0, 0.0])],
            &[],
        )
    };
    // The door loops after 1 s, the root goes on to 4 s and back.
    let s = Scene::new().runs(1, 0x48, 1.0, shift(4.0));
    let (b, m) = s.runs(0, 0x4A, 4.0, shift(8.0)).free("Open");
    assert_eq!((m.start, m.stop, m.tracks.len()), (0.0, 8.0, 2));
    let p = pose(&b, &m, 5.5);
    let x = [0, 1].map(|n| p.graph.local[&n][0][3]);
    assert_eq!(x, [5.0, 0.5]);
}

/// As materials do: the Active flag (8) is off, or a manager has it (32).
#[test]
fn an_inactive_controller_is_skipped() {
    for flags in [0x44, 0x68] {
        let (_, m) = Scene::new().runs(1, flags, 1.0, opens()).free("Open");
        assert!(m.is_empty() && m.stop == 0.0, "{flags:x}: {m:?}");
    }
}

#[test]
fn a_special_idle_clip_moves_nodes_by_itself() {
    for (name, moves) in [("specialidle", true), ("Open", false)] {
        let (b, m) = Scene::new().moves("Door", ALONE, Some(opens())).free(name);
        assert_eq!(m.is_empty(), !moves);
        assert_eq!(pose(&b, &m, 1.0).graph.local[&1] != REST, moves);
    }
}

#[test]
fn what_isnt_shown_is_told() {
    let mut s = Scene::new();
    let path = s.n.block("NiPathInterpolator", vec![]);
    s.track(path, -1, "Door", "NiTransformController");
    s.track(-1, -1, "Leaf", "BSEffectShaderPropertyFloatController");
    s.track(-1, -1, "Smoke", "NiPSysEmitterCtlr");
    let i = s.interp(ALONE, Some(opens()));
    s.track(i, -1, "Gone", "NiTransformController");
    s.track(-1, -1, "Leaf", "BSLightingShaderPropertyFloatController");
    let even = Rotation::Quat(group(3, &[(0.0, [1.0, 0.0, 0.0, 0.0])]));
    let i = s.interp(ALONE, Some(data(even, &[], &[])));
    s.track(i, -1, "Root", "NiTransformController");
    let (_, m) = s.motion(CLAMP);
    assert_eq!(
        m.left_out,
        [
            "Door: follows a path, which isn't shown",
            "Gone: no such node in the mesh",
            "Leaf: its effect shader changes, which isn't shown",
            "Root: turns evenly from key to key, without its tangents",
            "Smoke: its particles don't follow the clip",
        ]
    );
    assert_eq!(m.tracks.len(), 1);
}

#[test]
fn odd_numbers_never_reach_a_matrix() {
    let nan = data(
        Rotation::Xyz([z0(), z0(), group(1, &[(0.0, f32::NAN)])]),
        &[(0.0, [1.0, 2.0, 3.0])],
        &[],
    );
    let (b, m) = Scene::new().moves("Door", ALONE, Some(nan)).motion(CLAMP);
    assert_eq!(
        m.left_out,
        ["Door: the keys of its rotation hold no numbers"]
    );
    let mut want = REST;
    (want[0][3], want[1][3], want[2][3]) = (1.0, 2.0, 3.0);
    near(pose(&b, &m, 1.0).graph.local[&1], want);
    // A quaternion of no length turns nothing; the place still counts.
    let none = Rotation::Quat(group(1, &[(0.0, [0.0; 4])]));
    let k = data(none, &[(0.0, [1.0, 2.0, 3.0])], &[]);
    near(door(ALONE, k, CLAMP, 0.0), want);
    // Between the smallest and the largest float lies no number: the node stays.
    let far = data(
        Rotation::None,
        &[(0.0, [f32::MIN; 3]), (1.0, [f32::MAX; 3])],
        &[],
    );
    near(door(ALONE, far, CLAMP, 0.5), REST);
    // Falling and equal times and scale 0.
    let falls = data(
        Rotation::Quat(group(1, &[(1.0, [0.0; 4]), (0.0, [0.0; 4])])),
        &[(1.0, [f32::MAX; 3]), (0.0, [f32::MIN; 3]), (0.0, [0.0; 3])],
        &[(0.0, 0.0), (0.0, 0.0)],
    );
    for t in [-1.0, 0.0, 0.5, 1.0, 3.0, f32::NAN] {
        let m = door(ALONE, falls.clone(), CLAMP, t);
        assert!(m.as_flattened().iter().all(|v| v.is_finite()), "{m:?}");
    }
}

#[test]
fn transform_data_comes_back() {
    let smooth = |v: f32| {
        let mut g = group(2, &[(0.0, v), (1.0, -v)]);
        g.keys[0].forward = Some(0.5);
        (g.keys[0].backward, g.keys[1].forward) = (Some(-0.0), Some(2.0));
        g.keys[1].backward = Some(3.0);
        g
    };
    let quats = |ty| {
        group(
            ty,
            &[(0.0, [1.0, 0.0, 0.0, 0.0]), (1.0, [0.0, 1.0, 0.0, 0.0])],
        )
    };
    let all = [
        opens(),
        data(Rotation::None, &[], &[]),
        data(Rotation::Quat(quats(1)), &[(0.0, [1.0; 3])], &[(0.0, 1.0)]),
        data(Rotation::Quat(quats(3)), &[], &[]),
        data(
            Rotation::Xyz([smooth(1.0), KeyGroup::default(), group(3, &[(0.0, 1.0)])]),
            &[],
            &[],
        ),
    ];
    let of = |body: Vec<u8>| {
        let mut n = Nif::new(100);
        n.block("NiTransformData", body);
        let b = n.bytes();
        read_transform(&Header::parse(&b).unwrap(), &b, 0)
    };
    for k in all {
        let body = encode_transform(&k);
        assert_eq!(of(body.clone()).as_ref(), Ok(&k));
        assert!(of([&body[..], &[0]].concat()).is_err());
        assert!(of(body[..body.len() - 1].to_vec()).is_err());
    }
    // Quadratic quaternions have no tangents, in the file either: 4 + 4 + 2 * 20, and two empty channels.
    let k = data(Rotation::Quat(quats(2)), &[], &[]);
    let body = encode_transform(&k);
    assert_eq!((body.len(), of(body)), (56, Ok(k)));
    // A count of four thousand million.
    assert!(of(vec![0xFF; 64]).is_err());
}

/// Every vanilla file: transform data gives its own bytes back, and every pose is made of numbers.
#[test]
#[ignore = "needs SDC_MESHES, a folder of meshes"]
fn transform_blocks_come_back() {
    let mut dirs = vec![std::path::PathBuf::from(
        std::env::var("SDC_MESHES").unwrap(),
    )];
    let (mut blocks, mut interps, mut clips, mut closed) = (0, 0, 0, 0);
    let mut lines = std::collections::BTreeMap::<String, usize>::new();
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
                continue;
            }
            if p.extension().is_none_or(|x| !x.eq_ignore_ascii_case("nif")) {
                continue;
            }
            let b = std::fs::read(&p).unwrap();
            let (Ok(h), Ok(model)) = (Header::parse(&b), read_model(&b)) else {
                continue;
            };
            for i in 0..h.sizes.len() {
                let body = &b[h.offsets()[i]..][..h.sizes[i] as usize];
                if h.kind(i) == b"NiTransformData" {
                    let k = read_transform(&h, &b, i).unwrap();
                    assert_eq!(encode_transform(&k), body, "{} {i}", p.display());
                    blocks += 1;
                }
                if h.kind(i) == b"NiTransformInterpolator" {
                    let k = read_transform_interp(&h, &b, i).unwrap();
                    assert_eq!(encode_transform_interp(&k), body, "{} {i}", p.display());
                    interps += 1;
                }
            }
            let rest = read_graph(&h, &b);
            let mut all = vec![(String::new(), free(&h, &b, &model))];
            for s in &model.sequences {
                let name = s.name.as_deref().unwrap_or_default().to_string();
                all.push((name, clip(&h, &b, &model, s.block)));
            }
            for (name, m) in all {
                clips += usize::from(!name.is_empty());
                for t in [m.start, (m.start + m.stop) / 2.0, m.stop] {
                    let pose = m.pose(&rest, t);
                    for (node, m) in &pose.graph.local {
                        // Some files have nodes whose own place is no number.
                        let fine = m.as_flattened().iter().all(|v| v.is_finite());
                        let own = rest.local.get(node).map(|m| format!("{m:?}"));
                        assert!(fine || own == Some(format!("{m:?}")), "{}", p.display());
                    }
                }
                // A door starts to open where it stands.
                if name == "Open" && p.to_string_lossy().contains("door") {
                    let start = m.pose(&rest, m.start);
                    let same = m.tracks.iter().all(|t| {
                        let (a, b) = (&start.graph.local[&t.node], &rest.local[&t.node]);
                        let pairs = a.as_flattened().iter().zip(b.as_flattened());
                        pairs.into_iter().all(|(a, b)| (a - b).abs() < 0.01)
                    });
                    closed += usize::from(same);
                }
                for l in m.left_out {
                    let what = l.split_once(": ").unwrap().1.to_string();
                    *lines.entry(what).or_default() += 1;
                }
            }
        }
    }
    println!("{blocks} data, {interps} interpolators, {clips} clips, {closed} doors start closed");
    println!("{lines:#?}");
}
