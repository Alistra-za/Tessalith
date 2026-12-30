//! Changing, making and removing clips (Note KV).
mod builder;
use builder::scenes::{self, door, managed_clip, moving, Moved, ALONE};
use builder::{Nif, W};
use nif::blocks::{Changed, Note, Refused};
use nif::clipfile::*;
use nif::clips::{read_mttc, read_palette, read_sequence_out, read_text_keys};
use nif::collision::build;
use nif::collision::fit::Fit;
use nif::ctrl::read_manager;
use nif::edit::clips::apply;
use nif::edit::validate::validate;
use nif::graph::IDENTITY;
use nif::header::Header;
use nif::keys::{read_transform, read_transform_interp, Rotation as Turn};
use nif::keys::{Key as FileKey, KeyGroup, TransformInterp, TransformKeys};
use nif::model::read_model;
use nif::nodes::{add_node, NewNode};
use nif::schema::links;
use nif::write::block_diff;

const NO: f32 = f32::MIN;

fn header(b: &[u8]) -> Header {
    Header::parse(b).unwrap()
}

fn export_of(b: &[u8]) -> ClipFile {
    export(&header(b), b, &read_model(b).unwrap()).unwrap()
}

fn file(clips: Vec<Clip>) -> ClipFile {
    ClipFile {
        format: FORMAT.into(),
        clips,
    }
}

fn key<V>(t: f32, v: V) -> Key<V> {
    Key {
        t: Num(t),
        v,
        forward: None,
        backward: None,
        tbc: None,
    }
}

fn keys<V>(kind: u32, keys: Vec<Key<V>>) -> Channel<V> {
    Channel {
        hold: None,
        kind: Some(Kind(kind)),
        keys: Some(keys),
    }
}

fn hold<V>(v: V) -> Channel<V> {
    Channel {
        hold: Some(v),
        kind: None,
        keys: None,
    }
}

/// Linear, from 0 to `v` radians.
fn axis(stop: f32, v: f32) -> Channel<Deg> {
    keys(1, vec![key(0.0, Deg(0.0)), key(stop, Deg(v))])
}

fn turned(stop: f32, v: f32) -> Option<Option<Rotation>> {
    Some(Some(Rotation {
        z: Some(Some(axis(stop, v))),
        ..Rotation::default()
    }))
}

/// `node` turns about z by `v` radians.
fn turns(node: &str, stop: f32, v: f32) -> Track {
    Track {
        node: node.into(),
        rotation: turned(stop, v),
        ..Track::default()
    }
}

fn clip(name: &str, stop: Option<f32>, tracks: Vec<Track>) -> Clip {
    Clip {
        name: name.into(),
        stop: stop.map(Num),
        tracks,
        ..Clip::default()
    }
}

fn group<T: Clone>(kind: u32, keys: &[(f32, T)]) -> KeyGroup<T> {
    let key = |(time, value): &(f32, T)| FileKey {
        time: *time,
        value: value.clone(),
        forward: (kind == 2).then(|| value.clone()),
        backward: (kind == 2).then(|| value.clone()),
        tbc: (kind == 3).then_some([0.1, 0.2, 0.3]),
    };
    KeyGroup {
        key_type: Some(kind),
        keys: keys.iter().map(key).collect(),
    }
}

/// Moves along x.
fn slides(kind: u32, at: &[(f32, f32)]) -> Option<TransformKeys> {
    let at: Vec<_> = at.iter().map(|(t, x)| (*t, [*x, 0.0, 0.0])).collect();
    Some(TransformKeys {
        rotation: Turn::None,
        translation: group(kind, &at),
        scale: KeyGroup::default(),
    })
}

fn one<'a>(node: &'a str, own: TransformInterp, keys: Option<TransformKeys>) -> Vec<Moved<'a>> {
    vec![(node, own, keys)]
}

/// The door slides, held at the size 1.
fn sliding() -> Vec<u8> {
    let own = TransformInterp {
        scale: 1.0,
        ..ALONE
    };
    moving(&[(
        "Open",
        one("Door", own, slides(1, &[(0.0, 0.0), (2.0, 5.0)])),
    )])
}

/// Every reader takes it, and the editor has no word against it.
fn sound(b: &[u8]) {
    let h = header(b);
    h.check_file_length(b).unwrap();
    for i in 0..h.sizes.len() {
        links(&h, b, i).unwrap();
        nif::schema::read(&h, b, i, usize::MAX).unwrap();
    }
    let m = read_model(b).unwrap();
    assert_eq!(m.problems, Vec::<String>::new());
    let said = validate(&m, None);
    assert!(said.is_empty(), "{said:?}");
}

fn done(b: &[u8], clips: Vec<Clip>) -> Changed {
    let c = apply(b, &file(clips)).unwrap();
    sound(&c.bytes);
    c
}

fn refused(b: &[u8], c: Clip) -> String {
    apply(b, &file(vec![c])).unwrap_err().to_string()
}

fn blocks(b: &[u8], kind: &str) -> Vec<usize> {
    let h = header(b);
    let all = 0..h.sizes.len();
    all.filter(|i| h.kind(*i) == kind.as_bytes()).collect()
}

fn told(c: &Changed) -> Vec<String> {
    let of = |n: &'_ Note| match n {
        Note::Told(s) => s.clone(),
        n => panic!("{n:?}"),
    };
    c.notes.iter().map(of).collect()
}

fn node<'a>(name: &'a [u8], under: &'a [u8]) -> NewNode<'a> {
    NewNode {
        kind: "NiNode",
        name,
        under,
        at: [0.0; 3],
        holds: &[],
    }
}

/// The two clips of a door.
fn both() -> Vec<Clip> {
    vec![
        clip("Open", Some(1.0), vec![turns("Door", 1.0, 1.5)]),
        clip("Close", Some(1.0), vec![turns("Door", 1.0, -1.5)]),
    ]
}

#[test]
fn an_export_given_back_changes_nothing() {
    let own = TransformInterp {
        translation: [NO, 3.0, NO],
        rotation: [0.0; 4],
        scale: 7.0,
        data: -1,
    };
    // Things that would be refused in new text: falling times, keys outside the clip, a node that isn't there, a node
    // moved twice, a number that is none, no keys at all.
    let odd = moving(&[
        (
            "Open",
            vec![
                (
                    "Door",
                    own,
                    slides(2, &[(1.0, 1.0), (1.0, 2.0), (0.5, 3.0), (9.0, f32::NAN)]),
                ),
                ("Door", own, slides(77, &[])),
                ("nobody", ALONE, slides(3, &[(0.0, 1.0)])),
            ],
        ),
        ("Open", one("Leaf", own, None)),
        ("", one("", ALONE, None)),
    ]);
    let all = [
        odd,
        sliding(),
        door(&["Open", "Vanish"], false),
        managed_clip(),
        moving(&[]),
    ];
    for b in all {
        let c = apply(&b, &export_of(&b)).unwrap();
        assert!(c.bytes == b, "{:?}", block_diff(&b, &c.bytes));
        assert_eq!((c.added, c.removed, c.notes), (vec![], vec![], vec![]));
        assert!(apply(&b, &file(vec![])).unwrap().bytes == b);
    }
}

#[test]
fn what_is_not_named_stays() {
    let b = sliding();
    let mut c = clip("Open", None, vec![turns("Door", 2.0, 1.0)]);
    let got = done(&b, vec![c.clone()]);
    let (mut want, now) = (export_of(&b), export_of(&got.bytes));
    want.clips[0].tracks[0].rotation = now.clips[0].tracks[0].rotation.clone();
    assert_eq!(now, want);
    assert!(want.clips[0].tracks[0].rotation.as_ref().unwrap().is_some());
    // One axis alone leaves the others.
    let before = now.clips[0].tracks[0].rotation.clone().flatten().unwrap();
    c.tracks[0].rotation = Some(Some(Rotation {
        x: Some(Some(axis(2.0, 0.25))),
        ..Rotation::default()
    }));
    let after = export_of(&done(&got.bytes, vec![c]).bytes);
    let after = after.clips[0].tracks[0].rotation.clone().flatten().unwrap();
    assert_eq!(after.x, Some(Some(axis(2.0, 0.25))));
    assert_eq!((after.y, after.z), (before.y, before.z));
}

/// An axis with a fault of its own doesn't stop a change to another.
#[test]
fn an_axis_that_equals_the_file_is_not_looked_at() {
    let falls = Some(TransformKeys {
        rotation: Turn::Xyz([
            group(1, &[(1.0, 0.5), (0.5, 0.0)]),
            KeyGroup::default(),
            group(1, &[(0.0, 0.0), (1.0, 1.0)]),
        ]),
        translation: KeyGroup::default(),
        scale: KeyGroup::default(),
    });
    let b = moving(&[("Open", one("Door", ALONE, falls))]);
    let mut f = export_of(&b);
    let Some(Some(r)) = &mut f.clips[0].tracks[0].rotation else {
        panic!()
    };
    r.z = Some(Some(axis(2.0, 1.5)));
    assert_eq!(export_of(&done(&b, f.clips.clone()).bytes), f);
}

/// Alduin and 104 other files of the game have clips for materials alone, and no flag.
#[test]
fn clips_for_materials_need_no_animated_flag() {
    let b = scenes::door(&["Vanish"], false);
    let said = nif::edit::clips::check(&header(&b), &b, &read_model(&b).unwrap());
    let said: Vec<_> = said.into_iter().map(|w| w.text).collect();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said.iter().all(|t| t.contains("text key")), "{said:?}");
}

#[test]
fn new_keys_change_one_block() {
    let b = sliding();
    let mut f = export_of(&b);
    let Some(Some(c)) = &mut f.clips[0].tracks[0].translation else {
        panic!()
    };
    c.keys.as_mut().unwrap()[1].v[0] = Num(6.0);
    let got = done(&b, f.clips.clone());
    let diff = block_diff(&b, &got.bytes).unwrap();
    assert_eq!(diff.len(), 1, "{diff:?}");
    assert!(diff[0].contains("NiTransformData"), "{diff:?}");
    assert_eq!((got.added.len(), got.removed.len()), (0, 0));
    assert_eq!(export_of(&got.bytes), f);
}

/// Rz * Ry * Rx.
fn matrix(turn: [f32; 3]) -> [f32; 9] {
    let [x, y, z] = turn.map(f64::from);
    let (sx, cx, sy, cy, sz, cz) = (x.sin(), x.cos(), y.sin(), y.cos(), z.sin(), z.cos());
    [
        cz * cy,
        cz * sy * sx - sz * cx,
        cz * sy * cx + sz * sx,
        sz * cy,
        sz * sy * sx + cz * cx,
        sz * sy * cx - cz * sx,
        -sy,
        cy * sx,
        cy * cx,
    ]
    .map(|v| v as f32)
}

/// Around 90 degrees about y the other two can't be told apart: any pair does that gives the node's turn.
#[test]
fn a_missing_axis_is_right_on_a_node_on_its_side() {
    let quarter = std::f32::consts::FRAC_PI_2;
    for off in [0.0, 1e-7, 3e-7, 1e-6, 3e-6, 1e-5, 1e-3] {
        for y in [quarter - off, off - quarter] {
            let m = matrix([0.5, y, 0.7]);
            let b = scenes::turned(&moving(&[]), 1, m);
            let t = Track {
                node: "Door".into(),
                rotation: Some(Some(Rotation {
                    y: Some(Some(keys(1, vec![key(0.0, Deg(y))]))),
                    ..Rotation::default()
                })),
                ..Track::default()
            };
            let got = export_of(&done(&b, vec![clip("Open", Some(1.0), vec![t])]).bytes);
            let turn = got.clips[0].tracks[0].rotation.clone().flatten().unwrap();
            let [x, z] = [turn.x, turn.z].map(|a| a.flatten().unwrap().keys.unwrap()[0].v.0);
            for (a, b) in matrix([x, y, z]).iter().zip(m) {
                assert!((a - b).abs() < 2e-6, "{off} {y}: {a} is not {b}");
            }
        }
    }
}

/// The game turns by Rz * Ry * Rx, and the node's own turn has all three.
#[test]
fn a_missing_axis_keeps_the_nodes_angle() {
    let [x, y, z] = [0.3f32, -0.4, 0.5];
    let m = matrix([x, y, z]);
    let b = scenes::turned(&moving(&[]), 1, m);
    let got = done(
        &b,
        vec![clip("Open", Some(1.0), vec![turns("Door", 1.0, 0.5)])],
    );
    let turn = export_of(&got.bytes).clips[0].tracks[0]
        .rotation
        .clone()
        .flatten()
        .unwrap();
    for (axis, want) in [(turn.x, x), (turn.y, y)] {
        let axis = axis.flatten().unwrap();
        assert_eq!(axis.kind, Some(Kind(1)));
        let keys = axis.keys.unwrap();
        assert_eq!(keys.iter().map(|k| k.t.0).collect::<Vec<_>>(), [0.0, 1.0]);
        for k in keys {
            assert!((k.v.0 - want).abs() < 1e-6, "{} is not {want}", k.v.0);
        }
    }
    // The pose agrees with the node at rest, but for z.
    let h = header(&got.bytes);
    let s = blocks(&got.bytes, "NiControllerSequence")[0] as u32;
    let motion = nif::motion::clip(&h, &got.bytes, &read_model(&got.bytes).unwrap(), s);
    let rest = nif::graph::read_graph(&h, &got.bytes);
    let now = motion.pose(&rest, 1.0).graph.local[&1];
    for (row, want) in now.iter().zip(m.chunks(3)) {
        for (a, b) in row.iter().zip(want) {
            assert!((a - b).abs() < 1e-5, "{now:?} is not {m:?}");
        }
    }
}

#[test]
fn what_the_design_refuses() {
    let b = sliding();
    let at = |c: Channel<[Num; 3]>| Track {
        node: "Door".into(),
        translation: Some(Some(c)),
        ..Track::default()
    };
    let v = |x: f32| [Num(x), Num(0.0), Num(0.0)];
    let turn = |r: Rotation| Track {
        node: "Door".into(),
        rotation: Some(Some(r)),
        ..Track::default()
    };
    let quats = |kind, list: Vec<Key<[Num; 4]>>| {
        turn(Rotation {
            kind: Some(Kind(kind)),
            keys: Some(list),
            ..Rotation::default()
        })
    };
    let w = [1.0, 0.0, 0.0, 0.0].map(Num);
    let tangents = Key {
        forward: Some(v(0.0)),
        backward: Some(v(0.0)),
        ..key(0.0, v(1.0))
    };
    let cases = [
        (
            at(keys(1, vec![key(1.0, v(0.0)), key(1.0, v(1.0))])),
            "times of keys must rise",
        ),
        (
            at(keys(1, vec![key(1.0, v(0.0)), key(0.5, v(1.0))])),
            "times of keys must rise",
        ),
        (
            at(keys(1, vec![key(0.0, v(0.0)), key(2.5, v(1.0))])),
            "the clip goes from 0 to 2",
        ),
        (
            at(keys(1, vec![key(-0.5, v(0.0))])),
            "the clip goes from 0 to 2",
        ),
        (
            at(keys(1, vec![key(f32::NAN, v(0.0))])),
            "the clip goes from 0 to 2",
        ),
        (
            at(keys(1, vec![key(0.0, v(f32::NAN))])),
            "no number that a node can have",
        ),
        (
            at(keys(1, vec![key(0.0, v(1e20))])),
            "no number that a node can have",
        ),
        (at(hold(v(NO))), "no number that a node can have"),
        (at(keys(2, vec![key(0.0, v(1.0))])), "needs its tangents"),
        (
            at(keys(
                2,
                vec![Key {
                    backward: None,
                    ..tangents.clone()
                }],
            )),
            "needs its tangents",
        ),
        (at(keys(1, vec![tangents])), "only quadratic keys"),
        (
            at(keys(3, vec![key(0.0, v(1.0))])),
            "needs its three numbers",
        ),
        (
            at(keys(
                1,
                vec![Key {
                    tbc: Some([Num(0.0); 3]),
                    ..key(0.0, v(1.0))
                }],
            )),
            "only tbc keys",
        ),
        (
            at(keys(4, vec![key(0.0, v(1.0))])),
            "keys of type 4 can't be written",
        ),
        (at(keys(1, vec![])), "it has no keys"),
        (
            at(Channel {
                kind: None,
                ..keys(1, vec![key(0.0, v(1.0))])
            }),
            "say the type",
        ),
        (
            at(Channel {
                keys: None,
                ..keys(1, vec![])
            }),
            "a type and no keys",
        ),
        (
            at(Channel {
                hold: Some(v(1.0)),
                ..keys(1, vec![key(0.0, v(1.0))])
            }),
            "not both",
        ),
        (quats(1, vec![key(0.0, [Num(0.0); 4])]), "four zeros"),
        (
            turn(Rotation {
                hold: Some([Num(0.0); 4]),
                ..Rotation::default()
            }),
            "four zeros",
        ),
        (turn(Rotation::default()), "it says nothing"),
        (
            quats(
                2,
                vec![Key {
                    forward: Some(w),
                    backward: Some(w),
                    ..key(0.0, w)
                }],
            ),
            "no quaternion",
        ),
        (
            turn(Rotation {
                hold: Some(w),
                z: Some(Some(axis(1.0, 1.0))),
                ..Rotation::default()
            }),
            "axes or quaternions, not both",
        ),
        (
            turn(Rotation {
                z: Some(Some(hold(Deg(1.0)))),
                ..Rotation::default()
            }),
            "an axis can't hold a value",
        ),
        (
            turns("nobody", 2.0, 1.0),
            "there is no node nobody; there are Door, Post, Root",
        ),
        (
            turns("post", 2.0, 1.0),
            "there is no node post; there is Post",
        ),
        (turns("", 2.0, 1.0), "needs the name of a node"),
        (turns("Leaf", 2.0, 1.0), "`node --holds Leaf`"),
        (
            Track {
                node: "Post".into(),
                ..Track::default()
            },
            "needs a channel that moves",
        ),
        (
            Track {
                node: "Post".into(),
                scale: Some(None),
                ..Track::default()
            },
            "needs a channel that moves",
        ),
        (
            Track {
                node: "Post".into(),
                remove: true,
                ..Track::default()
            },
            "no such track to remove",
        ),
        (
            Track {
                node: "Door".into(),
                remove: true,
                ..Track::default()
            },
            "no tracks left",
        ),
    ];
    for (t, want) in cases {
        let got = refused(&b, clip("Open", None, vec![t.clone()]));
        assert!(got.contains(want), "{t:?}: {got}");
    }
    // Text goes to the user with the clip, the node and the time.
    let t = at(keys(1, vec![key(1.0, v(0.0)), key(0.5, v(1.0))]));
    let got = refused(&b, clip("Open", None, vec![t]));
    assert_eq!(
        got,
        "Open: Door, translation, the key at 0.5: the times of keys must rise"
    );

    let twice = vec![turns("Post", 2.0, 1.0), turns("Post", 2.0, 1.0)];
    assert!(refused(&b, clip("Open", None, twice)).contains("with one track"));
    let text = |t: &[(f32, Option<&str>)]| Clip {
        text_keys: Some(
            t.iter()
                .map(|(t, s)| (Num(*t), s.map(Into::into)))
                .collect(),
        ),
        ..clip("Open", None, vec![])
    };
    let clips = [
        (
            Clip {
                remove: true,
                ..clip("Shut", None, vec![])
            },
            "no clip Shut to remove",
        ),
        (
            clip("Shut", None, vec![turns("Door", 1.0, 1.0)]),
            "needs its stop",
        ),
        (clip("Shut", Some(1.0), vec![]), "a clip needs a track"),
        (
            clip("open", Some(1.0), vec![turns("Door", 1.0, 1.0)]),
            "called open already",
        ),
        (
            clip("", Some(1.0), vec![turns("Door", 1.0, 1.0)]),
            "needs a name",
        ),
        (clip("Open", Some(0.0), vec![]), "must stop after it starts"),
        (
            clip("Open", Some(f32::INFINITY), vec![]),
            "must stop after it starts",
        ),
        (
            Clip {
                start: Some(Num(f32::NAN)),
                ..clip("Open", None, vec![])
            },
            "must stop after",
        ),
        (
            Clip {
                cycle: Some(Cycle(3)),
                ..clip("Open", None, vec![])
            },
            "one of loop, reverse",
        ),
        (text(&[(3.0, Some("end"))]), "outside of the clip"),
        (
            text(&[(1.0, Some("a")), (0.5, Some("b"))]),
            "before the one above it",
        ),
        (text(&[(1.0, None)]), "has no text"),
        (text(&[(1.0, Some("\u{4e00}"))]), "\u{4e00}"),
    ];
    for (c, want) in clips {
        let got = refused(&b, c.clone());
        assert!(got.contains(want), "{c:?}: {got}");
    }
    let other = ClipFile {
        format: "x".into(),
        clips: vec![],
    };
    let got = apply(&b, &other).unwrap_err().to_string();
    assert!(got.contains(FORMAT), "{got}");
    let le = scenes::two(83);
    assert_eq!(apply(&le, &file(vec![])), Err(Refused::Le));
}

#[test]
fn two_clips_of_one_name_go_by_order() {
    let at = |x| one("Door", ALONE, slides(1, &[(0.0, x)]));
    let b = moving(&[("Open", at(1.0)), ("Open", at(2.0))]);
    let second = clip("Open", Some(3.0), vec![]);
    let got = export_of(&done_twice(&b, vec![clip("Open", None, vec![]), second]).bytes);
    let stops: Vec<_> = got.clips.iter().map(|c| c.stop.unwrap().0).collect();
    assert_eq!(stops, [2.0, 3.0]);
    let gone = Clip {
        remove: true,
        ..clip("Open", None, vec![])
    };
    let left = export_of(&done(&b, vec![gone]).bytes);
    let mut want = export_of(&b);
    want.clips.remove(0);
    assert_eq!(left, want, "the first goes");
}

/// `done` without the check, for a file that has a fault of its own.
fn done_twice(b: &[u8], clips: Vec<Clip>) -> Changed {
    apply(b, &file(clips)).unwrap()
}

#[test]
fn a_shared_block_is_copied() {
    // Interpolator 4 and its keys, 5: both clips name both.
    let slide = slides(1, &[(0.0, 0.0), (2.0, 5.0)]);
    let b = moving(&[
        ("Open", one("Door", ALONE, slide.clone())),
        ("Close", one("Door", ALONE, slide)),
    ]);
    let h = header(&b);
    let interps = blocks(&b, "NiTransformInterpolator");
    let data = blocks(&b, "NiTransformData");
    let change = |shared: &[u8]| {
        let track = Track {
            node: "Door".into(),
            scale: Some(Some(hold(Num(2.0)))),
            translation: Some(Some(keys(1, vec![key(0.0, [Num(9.0); 3])]))),
            ..Track::default()
        };
        let got = done(shared, vec![clip("Open", None, vec![track])]);
        let (old, now) = (export_of(shared), export_of(&got.bytes));
        assert_eq!(now.clips[1], old.clips[1], "the other clip");
        assert_eq!(now.clips[0].tracks[0].scale, Some(Some(hold(Num(2.0)))));
        got
    };
    // The keys alone.
    let mut keyed = b.clone();
    let at = h.offsets()[interps[1]] + 32;
    keyed[at..at + 4].copy_from_slice(&(data[0] as i32).to_le_bytes());
    assert_eq!(change(&keyed).added.len(), 1);
    // The interpolator with them.
    let mut whole = b.clone();
    let s = blocks(&b, "NiControllerSequence")[1];
    let at = h.offsets()[s] + 12;
    whole[at..at + 4].copy_from_slice(&(interps[0] as i32).to_le_bytes());
    assert_eq!(change(&whole).added.len(), 2);
    // Nothing is copied that one clip has alone.
    assert_eq!(change(&b).added.len(), 0);
}

#[test]
fn a_channel_can_be_left_alone_again() {
    let b = sliding();
    let track = |t: Track| {
        clip(
            "Open",
            None,
            vec![Track {
                node: "Door".into(),
                ..t
            }],
        )
    };
    let interp = |b: &[u8]| {
        let i = blocks(b, "NiTransformInterpolator")[0];
        read_transform_interp(&header(b), b, i).unwrap()
    };
    let got = done(
        &b,
        vec![track(Track {
            translation: Some(None),
            ..Track::default()
        })],
    );
    assert_eq!(
        interp(&got.bytes),
        TransformInterp {
            scale: 1.0,
            ..ALONE
        }
    );
    // Keys that nothing names any more go.
    assert_eq!(blocks(&got.bytes, "NiTransformData"), Vec::<usize>::new());
    assert_eq!(got.removed.len(), 1);
    let got = done(
        &b,
        vec![track(Track {
            scale: Some(None),
            ..Track::default()
        })],
    );
    assert_eq!(interp(&got.bytes).scale, NO);
    assert_eq!(blocks(&got.bytes, "NiTransformData").len(), 1);
    // A held quaternion gets the length 1.
    let turn = Rotation {
        hold: Some([0.0, 0.0, 0.0, 2.0].map(Num)),
        ..Rotation::default()
    };
    let got = done(
        &b,
        vec![track(Track {
            rotation: Some(Some(turn)),
            ..Track::default()
        })],
    );
    assert_eq!(interp(&got.bytes).rotation, [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn times_of_a_clip_change() {
    let b = sliding();
    let first = Clip {
        text_keys: Some(vec![(Num(0.5), Some("Sound: Creak".into()))]),
        cycle: Some(Cycle(0)),
        ..clip("Open", None, vec![])
    };
    let got = done(&b, vec![first]);
    let texts = |b: &[u8]| {
        let c = export_of(b).clips.remove(0);
        let all = c.text_keys.unwrap().into_iter();
        all.map(|(t, s)| (t.0, s.unwrap())).collect::<Vec<_>>()
    };
    let want = |a: f32, b: f32| {
        [(a, "start"), (0.5, "Sound: Creak"), (b, "end")].map(|(t, s)| (t, s.to_string()))
    };
    assert_eq!(texts(&got.bytes), want(0.0, 2.0));
    assert_eq!(export_of(&got.bytes).clips[0].cycle, Some(Cycle(0)));
    assert_eq!(told(&got), Vec::<String>::new());
    // The range takes its own two words along, and tells of keys left behind.
    let c = Clip {
        start: Some(Num(0.25)),
        ..clip("Open", Some(1.0), vec![])
    };
    let got = done(&got.bytes, vec![c.clone()]);
    assert_eq!(texts(&got.bytes), want(0.25, 1.0));
    assert_eq!(told(&got), ["Open: Door has keys outside of 0.25 to 1"]);
    let text = blocks(&got.bytes, "NiTextKeyExtraData");
    assert_eq!(text.len(), 1, "no second block");
    // Keys that come with the range are checked against it, and nothing is told.
    let slide = keys(1, vec![key(0.25, [Num(1.0); 3]), key(1.0, [Num(2.0); 3])]);
    let t = Track {
        node: "Door".into(),
        translation: Some(Some(slide)),
        ..Track::default()
    };
    let got = done(
        &b,
        vec![Clip {
            tracks: vec![t],
            ..c
        }],
    );
    assert_eq!(told(&got), Vec::<String>::new());
}

#[test]
fn a_node_twice_is_refused() {
    let twice = |mut b: Vec<u8>| {
        let at = b.windows(4).position(|w| w == b"Post").unwrap();
        b[at..at + 4].copy_from_slice(b"door");
        b
    };
    let new = clip("Open", Some(1.0), vec![turns("Door", 1.0, 1.0)]);
    let got = refused(&twice(moving(&[])), new);
    assert!(got.contains("2 blocks have the name Door"), "{got}");
    // But a track that is there may get other keys.
    let two = twice(sliding());
    let mut t = turns("Door", 2.0, 1.0);
    t.rotation = None;
    t.scale = Some(Some(hold(Num(2.0))));
    done_twice(&two, vec![clip("Open", None, vec![t])]);
}

/// Field by field what `farmhouseanimdoor01.nif` has.
#[test]
fn a_first_clip_makes_all_it_needs() {
    let b = moving(&[]);
    let got = done(&b, both());
    let (d, h) = (&got.bytes, header(&got.bytes));
    let of = |kind: &str| blocks(d, kind);
    let name = |i: i32| h.string(i).map(|s| String::from_utf8_lossy(s).into_owned());
    let [manager] = of("NiControllerManager")[..] else {
        panic!()
    };
    let [list] = of("NiMultiTargetTransformController")[..] else {
        panic!()
    };
    let [palette] = of("NiDefaultAVObjectPalette")[..] else {
        panic!()
    };
    let clips = of("NiControllerSequence");

    let net = read_model(d).unwrap().root_net.unwrap();
    assert_eq!(net.controller, manager as i32);
    let m = read_manager(&h, d, manager).unwrap();
    assert_eq!(
        (m.ctrl.next, m.ctrl.flags, m.ctrl.target),
        (list as i32, 0x4C, 0)
    );
    assert_eq!((m.ctrl.frequency, m.ctrl.phase), (1.0, 0.0));
    assert_eq!((m.ctrl.start, m.ctrl.stop), (f32::MAX, f32::MIN));
    assert_eq!((m.cumulative, m.palette), (0, palette as i32));
    assert_eq!(
        m.sequences,
        clips.iter().map(|c| *c as i32).collect::<Vec<_>>()
    );

    let (base, targets) = read_mttc(&h, d, list).unwrap();
    assert_eq!((base.next, base.flags, base.target), (-1, 0x6C, 0));
    assert_eq!((base.start, base.stop), (f32::MAX, f32::MIN));
    assert_eq!(targets, [1, -1, -1, -1], "a place for each node and shape");
    let (scene, all) = read_palette(&h, d, palette).unwrap();
    assert_eq!(scene, 0);
    let all: Vec<_> = all.iter().map(|(n, i)| (&n[..], *i)).collect();
    assert_eq!(all, [(&b"Door"[..], 1), (b"Leaf", 2), (b"Post", 3)]);

    for (c, (want, angle)) in clips.iter().zip([("Open", 1.5), ("Close", -1.5)]) {
        let s = read_sequence_out(&h, d, *c).unwrap();
        assert_eq!(name(s.name).as_deref(), Some(want));
        assert_eq!((s.start, s.stop, s.cycle), (0.0, 1.0, 2));
        assert_eq!((s.weight, s.freq, s.array_grow_by), (1.0, 1.0, 1));
        assert_eq!(
            (s.manager, name(s.accum_root).as_deref()),
            (manager as i32, Some("Root"))
        );
        let [r] = &s.blocks[..] else { panic!("{s:?}") };
        assert_eq!((r.controller, r.priority), (list as i32, 0));
        assert_eq!(name(r.node).as_deref(), Some("Door"));
        assert_eq!(name(r.ctrl_type).as_deref(), Some("NiTransformController"));
        assert_eq!((r.property, r.ctrl_id, r.interp_id), (-1, -1, -1));
        let i = read_transform_interp(&h, d, r.interp as usize).unwrap();
        assert_eq!(
            i,
            TransformInterp {
                data: i.data,
                ..ALONE
            }
        );
        let k = read_transform(&h, d, i.data as usize).unwrap();
        let Turn::Xyz([.., z]) = &k.rotation else {
            panic!("{k:?}")
        };
        assert_eq!(z.keys[1].value, angle);
        let (_, texts) = read_text_keys(&h, d, s.text_keys as usize).unwrap();
        let texts: Vec<_> = texts.iter().map(|(t, s)| (*t, name(*s).unwrap())).collect();
        assert_eq!(texts, [(0.0, "start".into()), (1.0, "end".into())]);
    }
    assert_eq!(of("BSXFlags").len(), 1);
    // The blocks of the file are where they were.
    assert_eq!(got.removed, vec![]);
    assert_eq!(got.added.len(), h.sizes.len() - header(&b).sizes.len());
    assert_eq!(got.added[0].0 as usize, header(&b).sizes.len());
    assert_eq!(told(&got), Vec::<String>::new());
    // And it plays.
    let motion = nif::motion::clip(&h, d, &read_model(d).unwrap(), clips[0] as u32);
    assert_eq!(
        motion.tracks.iter().map(|t| t.node).collect::<Vec<_>>(),
        [1]
    );
}

fn flags(b: &[u8], block: usize) -> u32 {
    let at = nif::net::read_net(&header(b), b, block).unwrap().end;
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

#[test]
fn a_moved_node_gets_its_flag() {
    let b = moving(&[]);
    let got = done(&b, both());
    assert_eq!([0, 1, 3].map(|i| flags(&got.bytes, i)), [14, 14 | 0x80, 14]);
    // A track that goes leaves it.
    let gone = Track {
        node: "Door".into(),
        remove: true,
        ..Track::default()
    };
    let c = clip("Open", None, vec![gone, turns("Post", 1.0, 1.0)]);
    let got = done(&got.bytes, vec![c]);
    assert_eq!([1, 3].map(|i| flags(&got.bytes, i)), [14 | 0x80; 2]);
}

#[test]
fn two_new_nodes_join_at_once() {
    let b = done(&moving(&[]), vec![both().remove(0)]).bytes;
    // "Post" is known to the palette, the new one is not.
    let new = node(b"Lock", b"Door");
    let b = add_node(&b, &new).unwrap().bytes;
    let both = vec![turns("Post", 1.0, 1.0), turns("Lock", 1.0, 1.0)];
    let got = done(&b, vec![clip("Open", None, both)]);
    let (d, h) = (&got.bytes, header(&got.bytes));
    let list = blocks(d, "NiMultiTargetTransformController")[0];
    let lock = nif::nodes::find(d, b"Lock").unwrap() as i32;
    assert_eq!(read_mttc(&h, d, list).unwrap().1, [1, 3, lock, -1]);
    let (_, all) = read_palette(&h, d, blocks(d, "NiDefaultAVObjectPalette")[0]).unwrap();
    assert_eq!(all.last().unwrap(), &(b"Lock".to_vec(), lock));
    assert_eq!(all.len(), 4);
    let s = read_sequence_out(&h, d, blocks(d, "NiControllerSequence")[0]).unwrap();
    assert!(
        s.blocks.iter().all(|r| r.controller == list as i32),
        "{s:?}"
    );
    // Those keep the clip they had alone; the new ones are told only when another clip lacks them.
    assert_eq!(told(&got), Vec::<String>::new());
}

#[test]
fn a_node_that_one_clip_moves_is_told() {
    let b = done(&moving(&[]), both()).bytes;
    let got = done(&b, vec![clip("Open", None, vec![turns("Post", 1.0, 1.0)])]);
    assert_eq!(
        told(&got),
        ["Post moves in Open, and not in Close: after one of those it stays where it was put"]
    );
}

#[test]
fn removing_the_last_clip_removes_the_manager() {
    let b = moving(&[]);
    let made = done(&b, both()).bytes;
    let gone = |name: &str| Clip {
        remove: true,
        ..clip(name, None, vec![])
    };
    // One of two: the rest stays as it is.
    let one = done(&made, vec![gone("Open")]);
    let left: Vec<_> = export_of(&one.bytes)
        .clips
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(left, ["Close"]);
    assert_eq!(one.removed.len(), 4, "{:?}", one.removed);
    // Both: what the clips brought is gone, but for the flags.
    let none = done(&made, vec![gone("Open"), gone("Close")]);
    let kinds = |b: &[u8]| {
        let h = header(b);
        (0..h.sizes.len())
            .map(|i| String::from_utf8_lossy(h.kind(i)).into_owned())
            .collect::<Vec<_>>()
    };
    let mut want = kinds(&b);
    want.push("BSXFlags".into());
    assert_eq!(kinds(&none.bytes), want);
    let m = read_model(&none.bytes).unwrap();
    assert_eq!(m.root_net.unwrap().controller, -1);
    // Removing and making in one go keeps the manager.
    let mut new = both().remove(0);
    new.name = "Other".into();
    let swap = done(&made, vec![gone("Open"), gone("Close"), new]);
    assert_eq!(blocks(&swap.bytes, "NiControllerManager").len(), 1);
    assert_eq!(export_of(&swap.bytes).clips.len(), 1);
}

#[test]
fn removing_one_track_keeps_the_others() {
    let slide = || slides(1, &[(0.0, 1.0)]);
    let b = moving(&[(
        "Open",
        vec![("Door", ALONE, slide()), ("Post", ALONE, slide())],
    )]);
    let gone = Track {
        node: "Door".into(),
        remove: true,
        ..Track::default()
    };
    let got = done(&b, vec![clip("Open", None, vec![gone])]);
    let mut want = export_of(&b);
    want.clips[0].tracks.remove(0);
    assert_eq!(export_of(&got.bytes), want);
    let kinds: Vec<_> = got.removed.iter().map(|r| r.1.as_str()).collect();
    assert_eq!(kinds, ["NiTransformData", "NiTransformInterpolator"]);
}

/// Root (0) with a controller of its own (2) and "Door" (1).
fn chained() -> Vec<u8> {
    let mut n = Nif::new(100);
    let names = ["Root", "Door"].map(|s| n.string(s));
    let av = |w: W, kids: &[i32]| {
        let w = w.u32(14).fs(&[0.0; 3]);
        let w = w.fs(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]).f(1.0);
        let w = w.i32(-1).u32(kids.len() as u32);
        kids.iter().fold(w, |w, k| w.i32(*k)).u32(0).0
    };
    n.block("NiNode", av(W::default().i32(names[0]).u32(0).i32(2), &[1]));
    n.block("NiNode", av(scenes::net(names[1]), &[]));
    let c = scenes::ctrl_body(-1, 0x48, 0, W::default().i32(-1));
    n.block("NiTransformController", c);
    n.roots = vec![0];
    n.bytes()
}

#[test]
fn an_old_chain_goes_behind_the_target_list() {
    let b = chained();
    let next = |b: &[u8], i: usize| nif::ctrl::read_ctrl(&header(b), b, i).unwrap().next;
    let made = done(&b, both()).bytes;
    let manager = blocks(&made, "NiControllerManager")[0];
    let list = blocks(&made, "NiMultiTargetTransformController")[0];
    let root = |b: &[u8]| read_model(b).unwrap().root_net.unwrap().controller;
    assert_eq!(root(&made), manager as i32);
    assert_eq!(next(&made, manager), list as i32);
    assert_eq!(next(&made, list), 2);
    // And back in front when the clips go.
    let gone = both().into_iter().map(|c| Clip {
        remove: true,
        ..clip(&c.name, None, vec![])
    });
    assert_eq!(root(&done(&made, gone.collect()).bytes), 2);
}

#[test]
fn a_manager_has_to_be_on_a_named_root() {
    // This builder's manager hangs on nothing.
    let b = door(&["Open"], false);
    let new = clip("Close", Some(1.0), vec![turns("Door", 1.0, 1.0)]);
    let got = refused(&b, new.clone());
    assert!(got.contains("isn't on the root"), "{got}");
    let gone = Clip {
        remove: true,
        ..clip("Open", None, vec![])
    };
    assert!(refused(&b, gone).contains("isn't on the root"));
    let mut nameless = moving(&[]);
    let at = header(&nameless).offsets()[0];
    nameless[at..at + 4].copy_from_slice(&(-1i32).to_le_bytes());
    let got = refused(&nameless, new);
    assert!(got.contains("the root needs a name"), "{got}");
}

#[test]
fn material_tracks_that_go_with_a_clip_are_told() {
    let b = managed_clip();
    let f = export_of(&b);
    let c = &f.clips[0];
    assert!(c.other_tracks > 0 && c.tracks.is_empty());
    let gone = Clip {
        remove: true,
        ..clip(&c.name, None, vec![])
    };
    let got = done_twice(&b, vec![gone]);
    let want = format!("had {} tracks for materials", c.other_tracks);
    assert!(told(&got)[0].contains(&want), "{:?}", told(&got));
}

#[test]
fn a_static_body_under_a_moved_node_is_told() {
    let b = moving(&[]);
    let crate_ = build::Source::new(
        "Crate".into(),
        &[
            [-50.0, -50.0, -50.0],
            [50.0, 50.0, 50.0],
            [50.0, -50.0, 0.0],
        ],
        &IDENTITY,
    );
    let with = |for_use| {
        let plan = build::Plan {
            node: 1,
            for_use,
            shapes: vec![(Fit::Box, &crate_, 500_811_281)],
            mesh: vec![],
            mass: None,
            replace: false,
        };
        build::add(&b, &plan).unwrap().bytes
    };
    let still = done(&with(build::Use::Static), both());
    let want = "the collision of Door stands still while Door moves; `collision --node Door --use animated` makes it follow";
    assert_eq!(told(&still), [want]);
    let follows = done(&with(build::Use::Animated), both());
    assert_eq!(told(&follows), Vec::<String>::new());
}

/// `t` with its node.
fn door_track(t: Track) -> Track {
    Track {
        node: "Door".into(),
        ..t
    }
}

fn with_axes(r: Rotation) -> Track {
    door_track(Track {
        rotation: Some(Some(r)),
        ..Track::default()
    })
}

#[test]
fn a_whole_export_tells_of_keys_that_stay_outside() {
    let turn = |z: f32| {
        Turn::Xyz([
            group(1, &[(0.0, 0.0)]),
            KeyGroup::default(),
            group(1, &[(0.0, 0.0), (z, 1.0)]),
        ])
    };
    let quats = Turn::Quat(group(
        1,
        &[(0.0, [1.0, 0.0, 0.0, 0.0]), (2.0, [0.0, 0.0, 0.0, 1.0])],
    ));
    let size = group(1, &[(0.0, 1.0), (2.0, 3.0)]);
    let of = |rotation, scale| {
        let k = TransformKeys {
            rotation,
            translation: KeyGroup::default(),
            scale,
        };
        moving(&[("Open", one("Door", ALONE, Some(k)))])
    };
    let slide = sliding();
    let note = ["Open: Door has keys outside of 0 to 1"];
    let all = [
        slide.clone(),
        of(turn(2.0), KeyGroup::default()),
        of(quats, KeyGroup::default()),
        of(Turn::None, size),
    ];
    for b in &all {
        let mut f = export_of(b);
        f.clips[0].stop = Some(Num(1.0));
        assert_eq!(told(&done(b, f.clips.clone())), note);
        // Nor is a track that goes.
        f.clips[0].tracks[0].remove = true;
        f.clips[0].tracks.push(turns("Post", 1.0, 1.0));
        assert_eq!(told(&done(b, f.clips)), Vec::<String>::new());
    }
    // One axis is put inside, and the one that stays isn't.
    let mut f = export_of(&all[1]);
    f.clips[0].stop = Some(Num(1.0));
    let put = |f: &mut ClipFile, r: Rotation| f.clips[0].tracks = vec![with_axes(r)];
    let axes = |x, z| Rotation {
        x,
        z,
        ..Rotation::default()
    };
    put(&mut f, axes(Some(Some(axis(1.0, 0.5))), None));
    assert_eq!(told(&done(&all[1], f.clips.clone())), note);
    put(&mut f, axes(None, Some(Some(axis(1.0, 0.5)))));
    assert_eq!(told(&done(&all[1], f.clips)), Vec::<String>::new());

    // The n-th track of a name is the n-th.
    let two = moving(&[(
        "Open",
        vec![
            ("Door", ALONE, slides(1, &[(0.0, 1.0)])),
            ("Door", ALONE, slides(1, &[(2.0, 1.0)])),
        ],
    )]);
    let first = Track {
        translation: Some(Some(keys(1, vec![key(0.0, [Num(3.0); 3])]))),
        ..door_track(Track::default())
    };
    let got = done_twice(&two, vec![clip("Open", Some(1.0), vec![first])]);
    assert_eq!(told(&got), note);
}

/// bug-158: a sequence whose text keys don't read doesn't get a new block with only `start` and `end`. A block of the
/// wrong size is refused by the link check already; a link to another kind of block passed it.
#[test]
fn a_clip_whose_text_keys_do_not_read_keeps_its_block() {
    let b = moving(&[("Open", one("Door", ALONE, slides(1, &[(0.0, 1.0)])))]);
    let keyed = Clip {
        text_keys: Some(vec![(Num(0.5), Some("Sound: Creak".into()))]),
        ..clip("Open", None, vec![])
    };
    let mut bad = done(&b, vec![keyed]).bytes;
    let h = header(&bad);
    let text = blocks(&bad, "NiTextKeyExtraData")[0] as i32;
    let seq = blocks(&bad, "NiControllerSequence")[0];
    let body = h.offsets()[seq]..h.offsets()[seq] + h.sizes[seq] as usize;
    let at = body.start
        + bad[body]
            .windows(4)
            .position(|w| w == text.to_le_bytes())
            .unwrap();
    bad[at..at + 4].copy_from_slice(&0i32.to_le_bytes());
    // still read and shown
    assert_eq!(export_of(&bad).clips[0].text_keys, Some(vec![]));
    let retimed = clip("Open", Some(1.0), vec![]);
    let given = Clip {
        text_keys: Some(vec![(Num(0.0), Some("start".into()))]),
        ..clip("Open", None, vec![])
    };
    for c in [retimed, given] {
        let why = refused(&bad, c);
        assert!(
            why.starts_with("Open: its text keys can't be read ("),
            "{why}"
        );
    }
    // a change that leaves the text keys alone is not stricter
    let change = vec![clip("Open", None, vec![turns("Door", 1.0, 0.5)])];
    let changed = apply(&bad, &file(change)).unwrap().bytes;
    let h = header(&changed);
    h.check_file_length(&changed).unwrap();
    for i in 0..h.sizes.len() {
        links(&h, &changed, i).unwrap();
        nif::schema::read(&h, &changed, i, usize::MAX).unwrap();
    }
    // the damage is still told, and nothing else is
    let m = read_model(&changed).unwrap();
    assert_eq!(m.problems, read_model(&bad).unwrap().problems);
    assert_eq!(m.problems.len(), 1, "{:?}", m.problems);
    let said = validate(&m, None);
    assert!(said.is_empty(), "{said:?}");
}

#[test]
fn text_keys_that_stay_outside_are_told() {
    let words = |a: f32, b: f32| {
        let of = |t: f32, s: &str| (Num(t), Some(s.to_string()));
        Some(vec![of(a, "start"), of(1.5, "Sound: Creak"), of(b, "end")])
    };
    let b = moving(&[("Open", one("Door", ALONE, slides(1, &[(0.0, 1.0)])))]);
    let c = Clip {
        text_keys: words(0.0, 2.0),
        ..clip("Open", None, vec![])
    };
    let b = done(&b, vec![c]).bytes;
    let mut f = export_of(&b);
    f.clips[0].stop = Some(Num(1.0));
    let got = done(&b, f.clips);
    let note = ["Open has text keys outside of 0 to 1: Sound: Creak at 1.5"];
    assert_eq!(told(&got), note);
    // The file has that key now, so a sound more isn't refused for it, and nothing new is outside.
    let mut f = export_of(&got.bytes);
    let more = (Num(0.5), Some("Sound: Slam".into()));
    f.clips[0].text_keys.as_mut().unwrap().insert(1, more);
    let again = done(&got.bytes, f.clips.clone());
    assert_eq!(export_of(&again.bytes), f);
    assert_eq!(told(&again), Vec::<String>::new());
    // One that was inside is refused as before.
    let c = Clip {
        text_keys: words(0.0, 1.25),
        ..clip("Open", Some(1.25), vec![])
    };
    assert!(refused(&b, c).contains("Sound: Creak at 1.5 is outside"));
    // A key without text stays one.
    let text = blocks(&b, "NiTextKeyExtraData")[0];
    let mut mute = b.clone();
    let at = header(&b).offsets()[text] + 8 + 8 + 4;
    mute[at..at + 4].copy_from_slice(&(-1i32).to_le_bytes());
    let mut f = export_of(&mute);
    let list = f.clips[0].text_keys.as_mut().unwrap();
    assert_eq!(list[1].1, None);
    list.insert(1, (Num(0.5), Some("Sound: Slam".into())));
    assert_eq!(export_of(&done(&mute, f.clips.clone()).bytes), f);
    let got = told(&done(&mute, vec![clip("Open", Some(1.0), vec![])]));
    assert_eq!(
        got,
        ["Open has text keys outside of 0 to 1: (no text) at 1.5"]
    );
    // Nor do old times that fall stop a new key, and a new one can't fall behind them.
    let at = header(&b).offsets()[text] + 8;
    let mut falls = b.clone();
    falls[at..at + 4].copy_from_slice(&1.75f32.to_le_bytes());
    let mut f = export_of(&falls);
    let list = f.clips[0].text_keys.as_mut().unwrap();
    assert_eq!([list[0].0 .0, list[1].0 .0], [1.75, 1.5]);
    list.insert(2, (Num(1.6), Some("Sound: Slam".into())));
    assert_eq!(export_of(&done(&falls, f.clips.clone()).bytes), f);
    f.clips[0].text_keys.as_mut().unwrap()[2].0 = Num(1.4);
    assert!(refused(&falls, f.clips.remove(0)).contains("before the one above it"));
}

#[test]
fn the_same_text_works_twice() {
    let b = sliding();
    let axis_alone = vec![clip("Open", None, vec![turns("Door", 2.0, 1.0)])];
    let once = done(&b, axis_alone.clone()).bytes;
    assert!(done(&once, axis_alone.clone()).bytes == once);
    let mut both = axis_alone;
    both[0].tracks[0].scale = Some(Some(hold(Num(2.0))));
    let mut want = export_of(&once);
    want.clips[0].tracks[0].scale = Some(Some(hold(Num(2.0))));
    assert_eq!(export_of(&done(&once, both).bytes), want);
    // Naming no axis at all is still an error.
    let empty = with_axes(Rotation::default());
    assert!(refused(&once, clip("Open", None, vec![empty])).contains("it says nothing"));
}

/// Three installed files have such a clip.
#[test]
fn a_clip_without_tracks_stays() {
    let b = moving(&[
        ("mBegin", vec![]),
        ("Open", one("Door", ALONE, slides(1, &[(0.0, 1.0)]))),
    ]);
    let mut f = export_of(&b);
    assert_eq!(apply(&b, &f).unwrap().bytes, b);
    f.clips[1].tracks[0].scale = Some(Some(hold(Num(2.0))));
    assert_eq!(export_of(&done(&b, f.clips.clone()).bytes), f);
}

/// The names and numbers of the palette.
fn palette(b: &[u8]) -> Vec<(String, i32)> {
    let p = blocks(b, "NiDefaultAVObjectPalette")[0];
    let (_, all) = read_palette(&header(b), b, p).unwrap();
    let name = |n: Vec<u8>| String::from_utf8(n).unwrap();
    all.into_iter().map(|(n, i)| (name(n), i)).collect()
}

#[test]
fn a_moved_root_is_in_the_palette() {
    let new = clip("Open", Some(1.0), vec![turns("Root", 1.0, 1.0)]);
    let b = done(&moving(&[]), vec![new]).bytes;
    assert_eq!(palette(&b)[0], ("Root".into(), 0));
    assert_eq!(palette(&b).len(), 4);
}

#[test]
fn the_palette_goes_by_the_name() {
    let b = done(&moving(&[]), vec![both().remove(0)]).bytes;
    let move_post = || vec![clip("Open", None, vec![turns("Post", 1.0, 1.0)])];
    let at = header(&b).offsets()[blocks(&b, "NiDefaultAVObjectPalette")[0]];
    // "Post" is the last: its length, its letters, its number.
    let place = b[at..].windows(4).position(|w| w == b"Post").unwrap() + at;
    let mut dead = b.clone();
    dead[place + 4..place + 8].copy_from_slice(&(-1i32).to_le_bytes());
    let want = [("Door", 1), ("Leaf", 2), ("Post", 3)].map(|(n, i)| (n.to_string(), i));
    assert_eq!(palette(&done(&dead, move_post()).bytes), want);
    let mut old = b.clone();
    old[place..place + 4].copy_from_slice(b"Gate");
    let mut want = want.to_vec();
    want[2].0 = "Gate".into();
    want.push(("Post".into(), 3));
    assert_eq!(palette(&done(&old, move_post()).bytes), want);
}

#[test]
fn only_what_moves_a_node_counts_as_moving_it() {
    let shut = |b: &[u8], t: Track| told(&done(b, vec![clip("Close", None, vec![t])]));
    let gone = Track {
        remove: true,
        ..door_track(Track::default())
    };
    let b = done(&moving(&[]), both()).bytes;
    let b = done(&b, vec![clip("Close", None, vec![turns("Post", 1.0, 1.0)])]).bytes;
    let note =
        ["Door moves in Open, and not in Close: after one of those it stays where it was put"];
    assert_eq!(shut(&b, gone), note);
    // "Post" is only shown and hidden in Open.
    let mut f = both();
    f[0].tracks.push(turns("Post", 1.0, 1.0));
    let mut b = done(&moving(&[]), f).bytes;
    let word = b"NiTransformController";
    let s = read_sequence_out(&header(&b), &b, blocks(&b, "NiControllerSequence")[0]).unwrap();
    let at = header(&b).offsets()[blocks(&b, "NiControllerSequence")[0]] + 12 + 29 + 17;
    assert_eq!(b[at..at + 4], s.blocks[1].ctrl_type.to_le_bytes());
    assert_eq!(header(&b).string(s.blocks[1].ctrl_type), Some(&word[..]));
    // Any other word will do.
    b[at..at + 4].copy_from_slice(&s.blocks[1].node.to_le_bytes());
    let got = shut(&b, turns("Post", 1.0, 1.0));
    assert_eq!(
        got,
        ["Post moves in Close, and not in Open: after one of those it stays where it was put"]
    );
}

#[test]
fn an_axis_without_keys_survives() {
    let k = TransformKeys {
        rotation: Turn::Xyz([
            KeyGroup::default(),
            group(1, &[(0.0, 0.5)]),
            group(1, &[(0.0, 0.0), (1.0, 1.0)]),
        ]),
        translation: KeyGroup::default(),
        scale: KeyGroup::default(),
    };
    // On a turned node, so that an axis that isn't given would show.
    let turn = |b: &[u8]| scenes::turned(b, 1, matrix([0.3, 0.2, 0.1]));
    let old = turn(&moving(&[("Open", one("Door", ALONE, Some(k)))]));
    let mut f = export_of(&old);
    let made = done(&turn(&moving(&[])), f.clips.clone()).bytes;
    assert_eq!(export_of(&made).clips[0].tracks, f.clips[0].tracks);
    // And an axis can lose its keys.
    f.clips[0].tracks[0] = with_axes(Rotation {
        z: Some(None),
        ..Rotation::default()
    });
    let got = export_of(&done(&old, f.clips).bytes);
    let got = got.clips[0].tracks[0].rotation.clone().flatten().unwrap();
    assert_eq!((got.x, got.z), (Some(None), Some(None)));
    assert!(got.y.flatten().is_some());
}

#[test]
fn a_new_clip_tells_of_tracks_it_cant_hold() {
    let mut c = both().remove(0);
    c.other_tracks = 2;
    let got = told(&done(&moving(&[]), vec![c]));
    assert_eq!(
        got,
        ["Open is new and has no tracks for materials, visibility or emitters; the text counts 2, and can't hold them"]
    );
}

#[test]
fn a_track_of_another_kind_is_not_doubled() {
    let mut b = sliding();
    let at = header(&b).offsets()[blocks(&b, "NiControllerSequence")[0]] + 12;
    b[at..at + 4].copy_from_slice(&(-1i32).to_le_bytes());
    let c = clip("Open", None, vec![turns("Door", 2.0, 1.0)]);
    let got = refused(&b, c.clone());
    assert!(
        got.contains("a track of a kind that can't be changed here"),
        "{got}"
    );
    // Nor one that has the name in other letters.
    let b = moving(&[("Open", one("DOOR", ALONE, slides(1, &[(0.0, 1.0)])))]);
    let got = refused(&b, c.clone());
    assert!(
        got.contains("moves it already, under the name DOOR"),
        "{got}"
    );
    let mut c = c;
    c.tracks.push(Track {
        node: "DOOR".into(),
        remove: true,
        ..Track::default()
    });
    done(&b, vec![c]);
}

#[test]
fn quaternion_keys_get_the_length_one() {
    let q = |w: f32| key(0.0, [w, 0.0, 0.0, 0.0].map(Num));
    let t = with_axes(Rotation {
        kind: Some(Kind(1)),
        keys: Some(vec![q(2.0)]),
        ..Rotation::default()
    });
    let b = done(&sliding(), vec![clip("Open", None, vec![t])]).bytes;
    let got = export_of(&b).clips[0].tracks[0]
        .rotation
        .clone()
        .flatten()
        .unwrap();
    assert_eq!(got.keys.unwrap(), [q(1.0)]);
    // An axis beside them starts from the node's angles, not from nothing.
    let b = scenes::turned(&b, 1, matrix([0.3, 0.2, 0.1]));
    let b = done(&b, vec![clip("Open", None, vec![turns("Door", 2.0, 1.0)])]).bytes;
    let got = export_of(&b).clips[0].tracks[0]
        .rotation
        .clone()
        .flatten()
        .unwrap();
    for (axis, want) in [(got.x, 0.3), (got.y, 0.2)] {
        let v = axis.flatten().unwrap().keys.unwrap()[1].v.0;
        assert!((v - want).abs() < 1e-6, "{v}");
    }
}

#[test]
fn a_node_there_twice_has_no_angle_of_its_own() {
    let mut b = sliding();
    let at = b.windows(4).position(|w| w == b"Post").unwrap();
    b[at..at + 4].copy_from_slice(b"door");
    let c = clip("Open", None, vec![turns("Door", 2.0, 1.0)]);
    assert!(refused(&b, c).contains("give all three"));
    let all = Rotation {
        x: Some(Some(axis(2.0, 1.0))),
        y: Some(None),
        z: Some(Some(axis(2.0, 1.0))),
        ..Rotation::default()
    };
    done_twice(&b, vec![clip("Open", None, vec![with_axes(all)])]);
}

#[test]
fn numbers_of_new_blocks_are_those_of_the_result() {
    let made = done(&moving(&[]), both()).bytes;
    let gone = Clip {
        remove: true,
        ..clip("Open", None, vec![])
    };
    let mut new = both().remove(0);
    new.name = "Other".into();
    let got = done(&made, vec![gone, new]);
    assert_eq!((got.added.len(), got.removed.len()), (4, 4));
    let h = header(&got.bytes);
    for (i, kind) in &got.added {
        assert_eq!(h.kind(*i as usize), kind.as_bytes());
    }
    assert_eq!(got.added.last().unwrap().0 as usize, h.sizes.len() - 1);
}

#[test]
fn a_behaviour_file_is_told() {
    let made = done(&moving(&[]), both()).bytes;
    let mut doc = nif::write::NifDoc::open(&made).unwrap();
    let name = doc.string(b"BGED").unwrap();
    let body = W::default().i32(name).i32(name).u8(0).0;
    doc.append(b"BSBehaviorGraphExtraData", body).unwrap();
    let gone = Clip {
        remove: true,
        ..clip("Open", None, vec![])
    };
    let got = apply(&doc.bytes(), &file(vec![gone])).unwrap();
    assert_eq!(
        told(&got),
        ["the mesh has a behaviour file, which may play Open by its name"]
    );
}

/// 50,000 tracks share one name of 5 MB: that neither takes long nor fills the memory.
#[test]
fn a_made_file_is_not_slow() {
    let many = (0..50_000).map(|_| ("Nobody", ALONE, None)).collect();
    let mut b = moving(&[("Open", many)]);
    let at = b.windows(6).position(|w| w == b"Nobody").unwrap();
    b[at - 4..at].copy_from_slice(&5_000_000u32.to_le_bytes());
    b.splice(at..at + 6, vec![b'x'; 5_000_000]);
    let (h, m) = (header(&b), read_model(&b).unwrap());
    let from = std::time::Instant::now();
    nif::edit::clips::check(&h, &b, &m);
    assert!(from.elapsed().as_secs_f32() < 1.0, "{:?}", from.elapsed());
    assert!(export(&h, &b, &m).is_err());
}

#[test]
fn an_empty_place_in_the_list_is_no_clip() {
    let b = done(&moving(&[]), both()).bytes;
    let at = header(&b).offsets()[blocks(&b, "NiControllerManager")[0]] + 26 + 1 + 4;
    let mut gap = b.clone();
    gap[at..at + 4].copy_from_slice(&(-1i32).to_le_bytes());
    assert_eq!(export_of(&gap).clips.len(), 1);
    let c = clip("Close", None, vec![turns("Post", 1.0, 1.0)]);
    let got = done_twice(&gap, vec![c]);
    assert_eq!(export_of(&got.bytes).clips[0].tracks.len(), 2);
}

/// The game has no such file.
#[test]
fn a_manager_among_two_stays() {
    let b = done(&moving(&[]), both()).bytes;
    let h = header(&b);
    let mut doc = nif::write::NifDoc::open(&b).unwrap();
    // A second manager behind the first and its target list, with one clip.
    let own = blocks(&b, "NiControllerSequence")[1];
    let second = h.sizes.len() as i32;
    let mut s = read_sequence_out(&h, &b, own).unwrap();
    (s.name, s.manager) = (doc.string(b"Slam").unwrap(), second);
    let first = blocks(&b, "NiControllerManager")[0];
    let mut m = read_manager(&h, &b, first).unwrap();
    (m.ctrl.next, m.sequences) = (-1, vec![second + 1]);
    let body = nif::clips::encode_manager(&m).unwrap();
    doc.append(b"NiControllerManager", body).unwrap();
    let body = nif::clips::encode_sequence(&s).unwrap();
    doc.append(b"NiControllerSequence", body).unwrap();
    let list = blocks(&b, "NiMultiTargetTransformController")[0] as u32;
    doc.patch(list, 0, &second.to_le_bytes()).unwrap();
    let b = doc.bytes();
    assert_eq!(export_of(&b).clips.len(), 3);
    let gone = Clip {
        remove: true,
        ..clip("Slam", None, vec![])
    };
    assert!(refused(&b, gone).contains("the file has another one"));
    // The one with a clip left can lose the other.
    let gone = Clip {
        remove: true,
        ..clip("Open", None, vec![])
    };
    assert_eq!(export_of(&done_twice(&b, vec![gone]).bytes).clips.len(), 2);
}

#[test]
fn a_palette_that_has_a_name_twice_is_put_right_in_both() {
    let b = done(&moving(&[]), vec![both().remove(0)]).bytes;
    let at = blocks(&b, "NiDefaultAVObjectPalette")[0];
    let (scene, mut all) = read_palette(&header(&b), &b, at).unwrap();
    all[2] = (b"POST".to_vec(), -1);
    all.push((b"Post".to_vec(), 1));
    let mut doc = nif::write::NifDoc::open(&b).unwrap();
    doc.set_block(at as u32, nif::clips::encode_palette(scene, &all).unwrap());
    let c = clip("Open", None, vec![turns("Post", 1.0, 1.0)]);
    let got = palette(&done(&doc.bytes(), vec![c]).bytes);
    assert_eq!(got[2..], [("POST".to_string(), 3), ("Post".to_string(), 3)]);
}

#[test]
fn other_tracks_and_a_new_range_are_told() {
    let b = managed_clip();
    let c = export_of(&b).clips.remove(0);
    let got = done_twice(&b, vec![clip(&c.name, Some(0.5), vec![])]);
    let want = format!(
        "{} has {} tracks for materials, visibility or emitters; their keys keep their times",
        c.name, c.other_tracks
    );
    assert_eq!(told(&got), [want]);
}

#[test]
fn a_held_rotation_beside_axes_is_refused() {
    let b = done(
        &sliding(),
        vec![clip("Open", None, vec![turns("Door", 2.0, 1.0)])],
    )
    .bytes;
    let mut c = export_of(&b).clips.remove(0);
    let Some(Some(r)) = &mut c.tracks[0].rotation else {
        panic!()
    };
    r.hold = Some([1.0, 0.0, 0.0, 0.0].map(Num));
    assert!(refused(&b, c).contains("axes or quaternions, not both"));
}

#[test]
fn a_name_in_other_letters_is_the_same_node() {
    let at = || slides(1, &[(0.0, 1.0)]);
    let b = moving(&[
        ("Open", one("DOOR", ALONE, at())),
        ("Close", one("Post", ALONE, at())),
    ]);
    let c = clip("Close", None, vec![turns("Door", 2.0, 1.0)]);
    assert_eq!(told(&done(&b, vec![c])), Vec::<String>::new());
    // A path of the node, in other letters.
    let mut b = b;
    let at = header(&b).offsets()[blocks(&b, "NiControllerSequence")[0]] + 12;
    b[at..at + 4].copy_from_slice(&(-1i32).to_le_bytes());
    let c = clip("Open", None, vec![turns("Door", 2.0, 1.0)]);
    assert!(refused(&b, c).contains("a track of a kind"));
}

#[test]
fn notes_stay_short() {
    let names: Vec<String> = (0..12)
        .map(|i| format!("{i}{}", "x".repeat(1000)))
        .collect();
    let all = names
        .iter()
        .map(|n| clip(n, Some(1.0), vec![turns("Door", 1.0, 1.0)]));
    let mut b = done(&moving(&[]), all.collect()).bytes;
    let half = names
        .iter()
        .take(6)
        .map(|n| clip(n, None, vec![turns("Post", 1.0, 1.0)]));
    let c = done(&b, half.collect());
    assert_eq!(told(&c).len(), 1);
    let note = &told(&c)[0];
    assert!(note.len() < 3_000, "{}", note.len());
    // Five clips on each side.
    assert_eq!(note.matches(", ").count(), 9);
    b = c.bytes;
    let sounds = (0..12).map(|i| (Num(0.5 + i as f32 / 100.0), Some(format!("Sound: {i}"))));
    let c = Clip {
        text_keys: Some(sounds.collect()),
        ..clip(&names[0], None, vec![])
    };
    let c = done(
        &done(&b, vec![c]).bytes,
        vec![clip(&names[0], Some(0.25), vec![])],
    );
    assert_eq!(told(&c)[0].matches("Sound: ").count(), 5, "{}", told(&c)[0]);
}

/// Each file of the game with clips: its own export changes no byte, and a clip that is taken out and made again from
/// it moves every node as before. `SDC_MESHES` names the folder.
#[test]
#[ignore = "reads the game's meshes"]
fn real_clips_can_be_given_back_and_made_again() {
    let Some(dir) = std::env::var_os("SDC_MESHES") else {
        eprintln!("SDC_MESHES isn't set");
        return;
    };
    let all = walkdir::WalkDir::new(dir)
        .into_iter()
        .map(|e| e.unwrap().into_path());
    let is = |p: &std::path::PathBuf| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif"));
    let all: Vec<_> = all.filter(is).collect();
    let parts: Vec<_> = all.chunks(all.len().div_ceil(12).max(1)).collect();
    let (mut files, mut again, mut left) = (0, 0, std::collections::BTreeMap::new());
    std::thread::scope(|s| {
        let of = |part: &[std::path::PathBuf]| part.iter().filter_map(real).collect::<Vec<_>>();
        let jobs: Vec<_> = parts.iter().map(|p| s.spawn(move || of(p))).collect();
        for why in jobs.into_iter().flat_map(|j| j.join().unwrap()) {
            files += 1;
            match why {
                None => again += 1,
                Some((p, why)) => left.entry(why).or_insert_with(Vec::new).push(p),
            }
        }
    });
    println!("{files} files, {again} made again");
    for (why, p) in &left {
        println!("{} x {why}: {}", p.len(), p[0].display());
    }
    assert!(files > 1000);
}

/// None: no clips. Some(None): made again as it was. Else why the file or its first clip with tracks can't be.
fn real(p: &std::path::PathBuf) -> Option<Option<(std::path::PathBuf, String)>> {
    let b = std::fs::read(p).unwrap();
    if !b.windows(20).any(|w| w == b"NiControllerSequence") {
        return None;
    }
    let f = export_of(&b);
    let why = |s: &str| Some(Some((p.clone(), s.to_string())));
    if header(&b).bsver != 100 {
        return why("for LE");
    }
    let same = apply(&b, &f).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    assert!(same.bytes == b && same.notes.is_empty(), "{}", p.display());
    let Some(c) = f.clips.iter().find(|c| !c.tracks.is_empty()) else {
        return why("only other tracks");
    };
    // It goes to the end of the list under another name, so both can be looked at in one file.
    let mut new = c.clone();
    new.name.push_str(" again");
    for t in &mut new.tracks {
        let still = |t: &Track| {
            t.rotation == Some(None) && t.translation == Some(None) && t.scale == Some(None)
        };
        if still(t) {
            return why("a track that does nothing");
        }
    }
    let got = match apply(&b, &file(vec![new])) {
        Ok(got) => got.bytes,
        Err(e) => {
            let e = e.to_string();
            let e = e.split(": ").last().unwrap().to_string();
            return why(&e.replace(|c: char| c.is_ascii_digit(), "#"));
        }
    };
    let (h, m) = (header(&got), read_model(&got).unwrap());
    let now = export_of(&got);
    let rest = nif::graph::read_graph(&h, &got);
    let of = |name: &str| {
        let s = m
            .sequences
            .iter()
            .find(|s| s.name.as_deref() == Some(name))
            .unwrap();
        nif::motion::clip(&h, &got, &m, s.block)
    };
    let (a, z) = (of(&c.name), of(&format!("{} again", c.name)));
    for i in 0..5 {
        let t = a.start + (a.stop - a.start) * i as f32 / 4.0;
        let (a, z) = (a.pose(&rest, t).graph.local, z.pose(&rest, t).graph.local);
        for (n, a) in &a {
            for (v, w) in a.as_flattened().iter().zip(z[n].as_flattened()) {
                let close = (v - w).abs() <= 1e-4 * v.abs().max(1.0);
                assert!(
                    close || v.is_nan() && w.is_nan(),
                    "{}: {n} at {t}: {v} {w}",
                    p.display()
                );
            }
        }
    }
    assert_eq!(now.clips.len(), f.clips.len() + 1);
    // And without it the file has its clips as before.
    let gone = Clip {
        remove: true,
        ..clip(&format!("{} again", c.name), None, vec![])
    };
    let back = apply(&got, &file(vec![gone])).unwrap();
    assert_eq!(export_of(&back.bytes), f, "{}", p.display());
    assert_eq!(
        header(&back.bytes).sizes.len(),
        header(&b).sizes.len() + usize::from(extra_flags(&b, &back.bytes))
    );
    Some(None)
}

/// The file had no flags for a clip to set.
fn extra_flags(old: &[u8], new: &[u8]) -> bool {
    blocks(new, "BSXFlags").len() > blocks(old, "BSXFlags").len()
}

/// How many of the game's files with clips get each finding. `SDC_MESHES` names the folder.
#[test]
#[ignore = "reads the game's meshes"]
fn real_clips_and_what_check_says() {
    let Some(dir) = std::env::var_os("SDC_MESHES") else {
        eprintln!("SDC_MESHES isn't set");
        return;
    };
    let (mut files, mut kinds) = (0, std::collections::BTreeMap::new());
    for e in walkdir::WalkDir::new(dir) {
        let p = e.unwrap().into_path();
        if p.extension().is_none_or(|x| !x.eq_ignore_ascii_case("nif")) {
            continue;
        }
        let b = std::fs::read(&p).unwrap();
        if !b.windows(20).any(|w| w == b"NiControllerSequence") {
            continue;
        }
        files += 1;
        let said = nif::edit::clips::check(&header(&b), &b, &read_model(&b).unwrap());
        let words = [
            "\"start\"",
            "\"end\"",
            "isn't in the file",
            "target list",
            "palette",
            "BSXFlags",
        ];
        for w in words {
            if let Some(t) = said.iter().find(|s| s.text.contains(w)) {
                let all = kinds.entry(w).or_insert_with(Vec::new);
                all.push(format!("{}: {}", p.display(), t.text));
            }
        }
    }
    println!("{files} files");
    let mut often = false;
    for (w, all) in kinds {
        println!("{} x {w}", all.len());
        all.iter().take(4).for_each(|t| println!("    {t}"));
        // More than one file in a hundred: the game's own way, and no finding.
        often |= all.len() * 100 > files;
    }
    assert!(!often);
}
