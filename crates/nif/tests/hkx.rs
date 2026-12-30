//! Havok's skeletons and clips (Note KZ).
mod builder;
use builder::hkx::{curve, five, floats, six, Block, Pack, REST};
use nif::hkx::{character, clip, rig, skeleton, Bone, Clip, HkxError, Local};

fn near(a: &[f32], b: &[f32], by: f32) {
    let ok = a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= by);
    assert!(ok, "{a:?} is not {b:?}");
}

/// About z, in degrees.
fn about_z(deg: f32) -> [f32; 4] {
    let (s, c) = (deg.to_radians() / 2.0).sin_cos();
    [0.0, 0.0, s, c]
}

fn bones() -> Vec<(&'static str, i16, [f32; 10])> {
    let at = |x: f32| {
        let mut p = REST;
        p[0] = x;
        p
    };
    vec![
        ("Root", -1, REST),
        ("Arm", 0, at(10.0)),
        ("NPC L Hand [LHnd]", 1, at(5.0)),
    ]
}

fn skeletons() -> Vec<u8> {
    let mut p = Pack::default();
    p.skeleton("Anim", &bones());
    p.skeleton("Ragdoll", &[("Ragdoll_Root", -1, REST)]);
    p.bytes()
}

#[test]
fn the_first_skeleton_is_read() {
    let s = skeleton(&skeletons()).unwrap();
    assert_eq!(s.name, "Anim");
    let names: Vec<_> = s.bones.iter().map(|b| (&*b.name, b.parent)).collect();
    let hand = ("NPC L Hand [LHnd]", Some(1));
    assert_eq!(names, [("Root", None), ("Arm", Some(0)), hand]);
    let want = Bone {
        name: "Arm".into(),
        parent: Some(0),
        rest: Local {
            translation: [10.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
        },
    };
    assert_eq!(s.bones[1], want);
}

#[test]
fn each_wrong_file_has_its_reason() {
    let good = skeletons();
    let with = |at: usize, v: u8| {
        let mut b = good.clone();
        b[at] = v;
        skeleton(&b).unwrap_err()
    };
    assert_eq!(skeleton(b"").unwrap_err(), HkxError::NotHkx);
    assert_eq!(skeleton(b"Gamebryo").unwrap_err(), HkxError::NotHkx);
    for xml in [&b"<?xml version"[..], b"\xEF\xBB\xBF\r\n<hkobject"] {
        assert_eq!(skeleton(xml).unwrap_err(), HkxError::Xml);
    }
    assert_eq!(with(16, 4), HkxError::Bits32);
    assert!(matches!(with(12, 11), HkxError::Version(v) if v.contains("version 11")));
    assert!(matches!(with(0x2A, b'4'), HkxError::Version(_)));
    assert!(matches!(with(17, 0), HkxError::Version(v) if v.contains("layout")));
    assert_eq!(clip(&good).unwrap_err(), HkxError::Nothing("clip"));
    let mut p = Pack::default();
    let at = p.plain(1.0, 1, &[REST]);
    p.binding(at, &[], 0);
    let c = p.bytes();
    assert_eq!(skeleton(&c).unwrap_err(), HkxError::Nothing("skeleton"));
    // A class of another signature has its members elsewhere.
    let at = good
        .windows(12)
        .position(|w| w == b"hkaSkeleton\0")
        .unwrap();
    assert!(matches!(with(at - 5, 1), HkxError::Version(v) if v.contains("hkaSkeleton")));
}

#[test]
fn a_parent_after_its_child_or_a_ring_is_an_error() {
    for parents in [[1, -1, 0], [-1, 2, 1], [-1, 1, 0]] {
        let mut all = bones();
        for (b, p) in all.iter_mut().zip(parents) {
            b.1 = p;
        }
        let mut p = Pack::default();
        p.skeleton("Anim", &all);
        let e = skeleton(&p.bytes()).unwrap_err();
        assert!(e.to_string().contains("before its parent"), "{e}");
    }
}

/// Five tracks over four frames in one second: one that has nothing, one that is fixed, one of straight lines, one of
/// curves, and one of turns.
fn block() -> Vec<u8> {
    let mut b = Block::default();
    b.track([0, 0, 0, 0], &[]);
    // 40 bits for the turn: form 1 behind two bits for the translation.
    b.track(
        [1 << 2, 0b101, 0x0F, 0b010],
        &[&floats(&[5.0, 7.0]), &five(about_z(90.0)), &floats(&[2.0])],
    );
    let words = |v: &[u16]| -> Vec<u8> { v.iter().flat_map(|v| v.to_le_bytes()).collect() };
    // Along x from 0 to 10 at the frames 0, 1 and 3; y is fixed.
    let line = curve(3, 1, &[0, 0, 1, 3, 3]);
    let ends = floats(&[0.0, 10.0, 4.0]);
    b.track(
        [1, 0b0001_0010, 0, 0],
        &[&line, &ends, &words(&[0, 65535, 32768])],
    );
    // Along z 0, 9, 9, 0 as one bow; the scale of x from 1 to 3 in bytes.
    let bow = curve(4, 3, &[0, 0, 0, 0, 3, 3, 3, 3]);
    let ends = floats(&[0.0, 9.0]);
    let grow = curve(2, 1, &[0, 0, 3, 3]);
    let size = floats(&[1.0, 3.0]);
    b.track(
        [1, 0b0100_0000, 0, 0b0001_0000],
        &[
            &bow,
            &ends,
            &words(&[0, 65535, 65535, 0]),
            &grow,
            &size,
            &[0, 255],
        ],
    );
    let turns = [curve(2, 1, &[0, 0, 3, 3]), vec![]].concat();
    let turns = [turns, vec![0], six(about_z(0.0)), six(about_z(120.0))].concat();
    b.track([2 << 2, 0, 0xF0, 0], &[&turns]);
    b.bytes()
}

fn one_block() -> Clip {
    let mut p = Pack::default();
    let at = p.spline(1.0, 5, 4, 256, &[block()]);
    p.binding(at, &[], 0);
    clip(&p.bytes()).unwrap()
}

#[test]
fn a_clip_is_where_its_numbers_say() {
    let c = one_block();
    assert_eq!((c.duration, c.frames, c.tracks), (1.0, 4, 5));
    let at = |frame: f32| c.locals(frame / 3.0);
    for t in [-1.0, 0.0, 1.7, 3.0, 9.0] {
        let l = at(t);
        assert_eq!(l[0].translation, [0.0; 3]);
        assert_eq!(
            (l[0].rotation, l[0].scale),
            ([0.0, 0.0, 0.0, 1.0], [1.0; 3])
        );
        assert_eq!(
            (l[1].translation, l[1].scale),
            ([5.0, 0.0, 7.0], [1.0, 2.0, 1.0])
        );
        near(&l[1].rotation, &about_z(90.0), 2e-4);
    }
    // Straight lines between the knots.
    for (t, x) in [
        (0.0, 0.0),
        (0.5, 5.0),
        (1.0, 10.0),
        (2.0, 7.5),
        (3.0, 5.0),
        (7.0, 5.0),
    ] {
        near(&at(t)[2].translation, &[x, 4.0, 0.0], 1e-3);
    }
    // (1-u)^3 a + 3u(1-u)^2 b + 3u^2(1-u) c + u^3 d with u = t / 3.
    for (t, z) in [(0.0, 0.0), (1.0, 6.0), (1.5, 6.75), (3.0, 0.0)] {
        near(&at(t)[3].translation, &[0.0, 0.0, z], 1e-3);
        near(&at(t)[3].scale, &[1.0 + 2.0 * t / 3.0, 1.0, 1.0], 1e-5);
    }
    near(&at(0.0)[4].rotation, &about_z(0.0), 1e-4);
    near(&at(3.0)[4].rotation, &about_z(120.0), 1e-4);
    let half = at(1.5)[4].matrix().unwrap();
    near(&half[0], &[0.5, -(0.75f32.sqrt()), 0.0, 0.0], 1e-3);
}

/// The place that a short turn leaves out, and its sign.
#[test]
fn turns_of_40_and_48_bits() {
    let half = 0.5f32.sqrt();
    let all = [
        [0.9, 0.1, -0.3, 0.3],
        [0.1, -0.9, 0.3, 0.3],
        [0.3, 0.3, 0.9, -0.1],
        [-0.3, 0.1, 0.3, -0.9],
        [half, half, 0.0, 0.0],
    ];
    for q in all {
        let l = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        let q = q.map(|v| v / l);
        for (form, bytes) in [(1, five(q)), (2, six(q)), (5, floats(&q))] {
            let mut b = Block::default();
            b.track([form << 2, 0, 1, 0], &[&bytes]);
            let mut p = Pack::default();
            p.spline(0.0, 1, 1, 256, &[b.bytes()]);
            let got = clip(&p.bytes()).unwrap().locals(0.0)[0].rotation;
            let by = if form == 1 { 4e-4 } else { 5e-5 };
            near(&got, &q, by);
        }
    }
}

/// Blocks share a frame: with 3 frames to a block, the second one starts at frame 2.
#[test]
fn the_second_block_starts_one_frame_early() {
    let walk = |from: f32| {
        let mut b = Block::default();
        let line = curve(2, 1, &[0, 0, 2, 2]);
        let ends = floats(&[from, from + 2.0]);
        b.track([1, 0b0001_0000, 0, 0], &[&line, &ends, &[0, 0, 0xFF, 0xFF]]);
        b.bytes()
    };
    let with = |frames: usize, blocks: &[Vec<u8>]| {
        let mut p = Pack::default();
        p.spline((frames - 1) as f32, 1, frames, 3, blocks);
        clip(&p.bytes())
    };
    let c = with(5, &[walk(0.0), walk(2.0)]).unwrap();
    for t in [0.0, 1.0, 1.9, 2.0, 2.1, 3.5, 4.0] {
        near(&c.locals(t)[0].translation, &[t, 0.0, 0.0], 1e-3);
    }
    // One block too many is never looked at; one too few is an error.
    let c = with(3, &[walk(0.0), walk(9.0)]).unwrap();
    near(&c.locals(2.0)[0].translation, &[2.0, 0.0, 0.0], 1e-3);
    let e = with(6, &[walk(0.0), walk(2.0)]).unwrap_err();
    assert!(e.to_string().contains("blocks that don't fit"), "{e}");
    // Two that start at one place would let a small file ask for much.
    let mut p = Pack::default();
    let at = p.spline(4.0, 1, 5, 3, &[walk(0.0), walk(2.0)]);
    p.array(at + 88, 2, &[0; 8]);
    let e = clip(&p.bytes()).unwrap_err();
    assert!(e.to_string().contains("lie in each other"), "{e}");
}

/// A file can have more than one animation. The second one has other tracks here.
#[test]
fn the_animation_of_the_binding_is_read() {
    let mut p = Pack::default();
    p.plain(1.0, 1, &[REST]);
    let at = p.plain(1.0, 2, &[REST; 2]);
    // One that is said to be at the end of all numbers, before the good one.
    p.lost("hkaAnimationBinding", 0x66ea_c971, 0xFFFF_FFF0);
    p.binding(at, &[], 0);
    assert_eq!(clip(&p.bytes()).unwrap().tracks, 2);
}

#[test]
fn a_clip_names_its_skeleton() {
    let with = |name: Option<&str>| {
        let mut p = Pack::default();
        let at = p.plain(1.0, 1, &[REST]);
        let b = p.binding(at, &[], 0);
        if let Some(name) = name {
            p.string(b + 16, name);
        }
        clip(&p.bytes())
    };
    assert_eq!(with(Some("TailExport01")).unwrap().skeleton, "TailExport01");
    assert_eq!(with(None).unwrap().skeleton, "");
    assert_eq!(with(Some("PairedRoot")).unwrap_err(), HkxError::Paired);
}

/// Most clips of mods have a way over the ground that goes nowhere.
#[test]
fn a_way_over_the_ground_counts_when_it_moves() {
    let clip_of = |make: &dyn Fn(&mut Pack, usize)| {
        let mut p = Pack::default();
        let at = p.plain(1.0, 1, &[REST]);
        make(&mut p, at);
        clip(&p.bytes()).unwrap().ground
    };
    let with = |way: &[[f32; 4]]| {
        clip_of(&|p, at| {
            p.way(at, way);
        })
    };
    assert!(!clip_of(&|_, _| ()));
    let start = [5.0, 0.0, 1.0, 0.5];
    assert!(!with(&[]));
    assert!(!with(&[start; 3]));
    assert!(!with(&[start, [5.05, 0.05, 1.0, 0.5005]]), "noise");
    for axis in 0..4 {
        let mut end = start;
        end[axis] -= if axis == 3 { 0.01 } else { 1.0 };
        assert!(with(&[start, start, end]), "{axis}");
    }
    // One that can't be read may move.
    assert!(with(&[start, [f32::NAN; 4]]));
    assert!(clip_of(&|p, at| {
        let way = p.way(at, &[]);
        p.put(way + 64, &[9]);
    }));
}

/// Two bytes a number in a scale too, and four numbers that lie at a multiple of four behind the head of their curve.
#[test]
fn wide_scales_and_whole_turns() {
    let mut b = Block::default();
    let grow = curve(2, 1, &[0, 0, 3, 3]);
    let wide = [0u16, 32768].map(u16::to_le_bytes).concat();
    b.track(
        [1 << 6, 0, 0, 0b0001_0000],
        &[&grow, &floats(&[1.0, 3.0]), &wide],
    );
    let turns = [floats(&about_z(0.0)), floats(&about_z(90.0))].concat();
    b.track([5 << 2, 0, 0xF0, 0], &[&grow, &turns]);
    let mut p = Pack::default();
    p.spline(1.0, 2, 4, 256, &[b.bytes()]);
    let l = clip(&p.bytes()).unwrap().locals(1.0);
    near(&l[0].scale, &[2.0, 1.0, 1.0], 1e-3);
    near(&l[1].rotation, &about_z(90.0), 1e-6);
}

/// A clip can move numbers beside bones; their bytes lie between.
#[test]
fn what_moves_no_bone_is_stepped_over() {
    let mut b = vec![0, 0b111, 0, 0, 0xFF, 0xFF, 0, 0];
    b.extend(floats(&[1.0, 2.0, 3.0]));
    let mut p = Pack::default();
    let at = p.spline(1.0, 1, 2, 256, &[b]);
    p.put(at + 28, &2u32.to_le_bytes());
    let c = clip(&p.bytes()).unwrap();
    assert_eq!(c.locals(0.0)[0].translation, [1.0, 2.0, 3.0]);
    // A curve starts at once behind the padding.
    let mut b = vec![1, 0b0001_0000, 0, 0, 0xFF, 0, 0, 0];
    b.extend(curve(2, 1, &[0, 0, 1, 1]));
    b.resize(b.len().next_multiple_of(4), 0);
    b.extend(floats(&[4.0, 8.0]));
    b.extend([0, 0, 0xFF, 0xFF]);
    let mut p = Pack::default();
    let at = p.spline(1.0, 1, 2, 256, &[b]);
    p.put(at + 28, &1u32.to_le_bytes());
    let c = clip(&p.bytes()).unwrap();
    assert_eq!(c.locals(1.0)[0].translation, [8.0, 0.0, 0.0]);
}

#[test]
fn each_axis_has_its_own_scale() {
    let place = Local {
        translation: [7.0, 8.0, 9.0],
        rotation: about_z(90.0),
        scale: [1.0, 2.0, 3.0],
    };
    let m = place.matrix().unwrap();
    near(&m[0], &[0.0, -2.0, 0.0, 7.0], 1e-6);
    near(&m[1], &[1.0, 0.0, 0.0, 8.0], 1e-6);
    near(&m[2], &[0.0, 0.0, 3.0, 9.0], 1e-6);
}

#[test]
fn a_clip_without_compression() {
    let at = |x: f32, q: [f32; 4]| [x, 0.0, 0.0, q[0], q[1], q[2], q[3], 1.0, 1.0, 1.0];
    let minus = about_z(90.0).map(|v| -v);
    let places = [REST, at(1.0, about_z(0.0)), REST, at(3.0, minus)];
    let mut p = Pack::default();
    p.plain(2.0, 2, &places);
    let c = clip(&p.bytes()).unwrap();
    assert_eq!((c.frames, c.tracks), (2, 2));
    let l = c.locals(1.0);
    assert_eq!(l[0].translation, [0.0; 3]);
    near(&l[1].translation, &[2.0, 0.0, 0.0], 1e-6);
    // The short way round.
    let half = 0.5f32.sqrt();
    near(&l[1].matrix().unwrap()[0], &[half, -half, 0.0, 2.0], 1e-3);
    let mut p = Pack::default();
    p.plain(2.0, 3, &places);
    assert!(clip(&p.bytes()).is_err());
}

#[test]
fn a_track_table_is_followed() {
    let with = |table: &[i16]| {
        let mut p = Pack::default();
        let at = p.plain(1.0, 2, &[REST; 2]);
        p.binding(at, table, 0);
        clip(&p.bytes())
    };
    let c = with(&[7, 3]).unwrap();
    assert_eq!([c.bone_of(0), c.bone_of(1)], [7, 3]);
    let c = with(&[]).unwrap();
    assert_eq!([c.bone_of(0), c.bone_of(1)], [0, 1]);
    for (table, bones) in [(&[1i16][..], 1), (&[1, -1], 2)] {
        let e = with(table).unwrap_err();
        assert_eq!(e, HkxError::Tracks { tracks: 2, bones });
    }
}

#[test]
fn an_additive_clip_is_refused() {
    let mut p = Pack::default();
    let at = p.plain(1.0, 1, &[REST]);
    p.binding(at, &[], 1);
    assert_eq!(clip(&p.bytes()).unwrap_err(), HkxError::Additive);
}

/// One of the game's clips has such a track.
#[test]
fn garbage_in_a_track_stays_a_number_or_no_place() {
    let mut b = Block::default();
    let line = curve(2, 1, &[0, 0, 3, 3]);
    let ends = floats(&[-2e11, 2e11]);
    b.track([1, 0b0001_0000, 0, 0], &[&line, &ends, &[0, 0, 0xFF, 0xFF]]);
    b.track([1, 0b0000_0001, 0, 0], &[&floats(&[f32::NAN])]);
    let mut p = Pack::default();
    p.spline(1.0, 2, 4, 256, &[b.bytes()]);
    let c = clip(&p.bytes()).unwrap();
    let l = c.locals(0.7);
    assert!(l[0].matrix().unwrap()[0][3].is_finite());
    assert_eq!(l[1].matrix(), None);
    assert!(c.locals(f32::NAN)[0].translation[0].is_finite());
}

/// Whatever the bytes are, there is an answer, and what is read can be asked for any time.
#[test]
fn every_cut_and_every_changed_byte_is_an_error_or_a_file() {
    let mut p = Pack::default();
    let at = p.spline(1.0, 5, 4, 256, &[block()]);
    p.binding(at, &[0, 1, 2, 1, 0], 0);
    p.skeleton("Anim", &bones());
    let b = p.bytes();
    let look = |b: &[u8]| {
        if let Ok(c) = clip(b) {
            for t in [-1.0, 0.0, 0.4, 1.0, 1e9] {
                let l = c.locals(t);
                assert_eq!(l.len(), c.tracks);
                l.iter().for_each(|l| {
                    l.matrix();
                });
            }
        }
        if let Ok(s) = skeleton(b) {
            assert!(s
                .bones
                .iter()
                .enumerate()
                .all(|(i, b)| b.parent.is_none_or(|p| p < i)));
        }
    };
    for n in 0..b.len() {
        look(&b[..n]);
    }
    let mut c = b.clone();
    for i in 0..b.len() {
        for v in [0, 1, 0x7F, 0x80, 0xFF, b[i] ^ 1, b[i].wrapping_add(16)] {
            c[i] = v;
            look(&c);
        }
        c[i] = b[i];
    }
}

/// Every .hkx below `SDC_HKX`: what isn't read, how long that took, and what the clips hold.
#[test]
#[ignore = "reads the files in SDC_HKX"]
fn real_files_are_read() {
    let dir = std::env::var_os("SDC_HKX").unwrap();
    let all = walkdir::WalkDir::new(dir).into_iter().flatten();
    let all: Vec<_> = all
        .map(|e| e.into_path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("hkx")))
        .collect();
    let told = std::sync::Mutex::new(std::collections::BTreeMap::<String, (usize, String)>::new());
    let next = std::sync::Mutex::new(all.iter());
    let start = std::time::Instant::now();
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| loop {
                let Some(p) = next.lock().unwrap().next() else {
                    break;
                };
                let Ok(b) = std::fs::read(p) else { continue };
                let say = |k: String| {
                    let mut t = told.lock().unwrap();
                    t.entry(k).or_insert((0, p.display().to_string())).0 += 1;
                };
                let kind = |e: HkxError| match e {
                    HkxError::Bad { why, .. } => format!("DAMAGED {why}"),
                    HkxError::Tracks { .. } => "TRACKS".into(),
                    e => e.to_string(),
                };
                match skeleton(&b) {
                    Ok(_) => say("skeleton".into()),
                    Err(e) => say(format!("skeleton: {}", kind(e))),
                }
                let c = match clip(&b) {
                    Ok(c) => c,
                    Err(e) => {
                        say(format!("clip: {}", kind(e)));
                        continue;
                    }
                };
                say("clip".into());
                let last = c.frames - 1;
                if c.ground {
                    say("the way over the ground apart".into());
                }
                say(format!("made for {}", c.skeleton));
                let mut worst = 0.0f32;
                for f in 0..=last.min(4000) {
                    let at = |f: f32| c.locals(f * c.duration / last.max(1) as f32);
                    let l = at(f as f32);
                    if let Some(l) = l.iter().find(|l| l.matrix().is_none()) {
                        say(format!("no place: {l:?}"));
                        break;
                    }
                    // Just before a frame it is nearly there, also where one block ends and the next begins.
                    if f > 0 && f % 255 == 0 {
                        for (a, b) in at(f as f32 - 0.01).iter().zip(&l) {
                            let d = (0..3).map(|i| (a.translation[i] - b.translation[i]).abs());
                            worst = d.fold(worst, f32::max);
                        }
                    }
                }
                if worst > 0.5 {
                    say("jumps at a border".into());
                }
                if last >= 256 {
                    say("more than one block".into());
                }
            });
        }
    });
    for (k, (n, p)) in told.into_inner().unwrap() {
        println!("{n:>6} {k}   {p}");
    }
    println!("{} files in {:?}", all.len(), start.elapsed());
}

/// Havok's own code read the same clips: `SDC_HAVOK` has a folder for each with `clip.hkx`, `skel.hkx` and `clip.kf`,
/// which `hkxc convert -v win32` and `hkxcmd exportkf` made of them.
#[test]
#[ignore = "needs SDC_HAVOK"]
fn real_clips_are_as_havok_has_them() {
    use nif::keys::{read_transform, read_transform_interp, Rotation};
    let dir = std::env::var_os("SDC_HAVOK").unwrap();
    for d in std::fs::read_dir(dir).unwrap() {
        let d = d.unwrap().path();
        let read = |n: &str| std::fs::read(d.join(n)).unwrap();
        let (c, s) = (
            clip(&read("clip.hkx")).unwrap(),
            skeleton(&read("skel.hkx")).unwrap(),
        );
        let mut kf = read("clip.kf");
        // It says user version 11, which only the number tells from Skyrim's 12.
        let user = kf.iter().position(|b| *b == b'\n').unwrap() + 6;
        assert_eq!(kf[user], 11);
        kf[user] = 12;
        let h = nif::header::Header::parse(&kf).unwrap();
        let seq = nif::ctrl::read_sequence(&h, &kf, 0).unwrap();
        // Translation, turn, scale.
        let mut worst = [
            (0.0f32, String::new()),
            (0.0, String::new()),
            (0.0, String::new()),
        ];
        let (mut keys, mut bones) = (0, 0);
        for block in &seq.blocks {
            let name = std::str::from_utf8(block.node.as_deref().unwrap()).unwrap();
            let track = (0..c.tracks).find(|t| s.bones[c.bone_of(*t)].name == name);
            let track = track.unwrap_or_else(|| panic!("{name}"));
            let own = |t: f32| c.locals(t)[track];
            let i = read_transform_interp(&h, &kf, block.interp as usize).unwrap();
            let mut tell = |k: usize, off: f32, t: f32| {
                keys += 1;
                if off.is_nan() || off > worst[k].0 {
                    worst[k] = (off, format!("{name} at {t}"));
                }
            };
            let far = |a: [f32; 3], b: [f32; 3]| {
                a.iter()
                    .zip(b)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f32>()
                    .sqrt()
            };
            // How far the numbers are apart, or those of the same turn the other way round: half the angle between them.
            let turned = |[w, x, y, z]: [f32; 4], l: Local| {
                let long = l.rotation.iter().map(|v| v * v).sum::<f32>().sqrt();
                let off = |sign: f32| {
                    let q = [x, y, z, w].into_iter().zip(l.rotation);
                    q.map(|(a, b)| (a - sign * b / long).powi(2))
                        .sum::<f32>()
                        .sqrt()
                };
                off(1.0).min(off(-1.0))
            };
            bones += 1;
            let k = usize::try_from(i.data).ok();
            let k = k.map(|data| read_transform(&h, &kf, data).unwrap());
            let turns = match k.as_ref().map(|k| &k.rotation) {
                Some(Rotation::Quat(g)) => &g.keys[..],
                None | Some(Rotation::None) => &[],
                r => panic!("{r:?}"),
            };
            // The interpolator has the rest pose; it counts where there are no keys.
            let still = own(0.0);
            let moves = k.as_ref().is_some_and(|k| !k.translation.keys.is_empty());
            if !moves && i.translation[0] > -1e30 {
                tell(0, far(i.translation, still.translation), -1.0);
            }
            if turns.is_empty() && i.rotation[0] > -1e30 {
                tell(1, turned(i.rotation, still), -1.0);
            }
            for k in turns {
                tell(1, turned(k.value, own(k.time)), k.time);
            }
            let Some(k) = k else { continue };
            for k in &k.translation.keys {
                tell(0, far(k.value, own(k.time).translation), k.time);
            }
            // A .kf has one number for the three.
            for k in &k.scale.keys {
                let own = own(k.time).scale;
                tell(2, (k.value - own.iter().sum::<f32>() / 3.0).abs(), k.time);
            }
        }
        let from = String::from_utf8(read("from.txt")).unwrap();
        println!(
            "{from}: {} frames, {bones} bones, {keys} keys: {worst:?}",
            c.frames
        );
        assert!(keys > 400 && worst.iter().all(|w| w.0 < 1e-4), "{from}");
    }
}

#[test]
fn a_project_leads_to_its_skeleton_s_name() {
    let mut p = Pack::default();
    p.project(&["Characters\\A.hkx", "Characters\\B.hkx"]);
    let project = p.bytes();
    assert_eq!(character(&project).as_deref(), Ok("Characters\\A.hkx"));
    let mut p = Pack::default();
    p.character("Character Assets\\skeleton.hkx");
    let of = p.bytes();
    assert_eq!(rig(&of).as_deref(), Ok("Character Assets\\skeleton.hkx"));
    // One is not the other, and neither is a skeleton.
    assert_eq!(rig(&project), Err(HkxError::Nothing("character")));
    assert_eq!(character(&of), Err(HkxError::Nothing("project")));
    let mut p = Pack::default();
    p.project(&[]);
    assert_eq!(character(&p.bytes()), Err(HkxError::Nothing("character")));
    // A class of another layout, and a count that reaches past the file.
    let mut p = Pack::default();
    p.object("hkbCharacterStringData", 1, 192);
    assert!(matches!(rig(&p.bytes()), Err(HkxError::Version(_))));
    let mut p = Pack::default();
    let at = p.project(&["A.hkx"]);
    p.put(at + 56, &u32::MAX.to_le_bytes());
    assert!(matches!(character(&p.bytes()), Err(HkxError::Bad { .. })));
}
