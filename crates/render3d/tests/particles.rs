//! Particle systems (Note KN) against particles the game drew: frame 330972 of the owner's captures.
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
mod common;

use builder::scenes;
use nif::graph::IDENTITY;
use render3d::particles::*;

fn system() -> System {
    System {
        seed: 7,
        most: 500,
        emitter: Emitter {
            source: Source::Sphere(0.0),
            place: IDENTITY,
            rate: 6.0.into(),
            on: vec![],
            speed: Spread(7.5.into(), 0.0),
            declination: Spread::default(),
            planar_angle: Spread::default(),
            radius: Spread(1.25.into(), 0.0),
            life: Spread((1.0 / 3.0).into(), 0.0),
            colour: [1.0; 4],
        },
        forces: vec![],
        colours: None,
        scales: vec![],
        spin: Spin::default(),
        atlas: vec![],
        frames: None,
        stretch: Stretch::SQUARE,
        still: 0.0,
        again: None,
    }
}

/// Looking along +Y.
const FRONT: Facing = Facing {
    right: [1.0, 0.0, 0.0],
    up: [0.0, 0.0, 1.0],
    toward: [0.0, -1.0, 0.0],
};

struct Quad {
    centre: [f32; 3],
    width: f32,
    height: f32,
    frame: f32,
}

fn quads(s: &System, t: f32) -> Vec<Quad> {
    let m = s.quads(&mut Sim::new(s), t, &FRONT);
    let away = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
    let corners = m.positions.chunks(4).enumerate();
    corners
        .map(|(i, c)| Quad {
            centre: std::array::from_fn(|k| c.iter().map(|p| p[k]).sum::<f32>() / 4.0),
            width: away(c[0], c[1]),
            height: away(c[1], c[2]),
            frame: m.bitangents[i * 4][0],
        })
        .collect()
}

fn near(got: f32, want: f32, by: f32) {
    assert!((got - want).abs() <= by, "{got} is not {want}");
}

/// CandleFlame01: 6 a second that live 1/3 s; the game drew 48 of them for 24 candles.
#[test]
fn a_candle_has_two_flames() {
    let s = system();
    for t in [1.0, 2.5, 7.0] {
        assert_eq!(quads(&s, t).len(), 2);
    }
}

/// CandleFlame01's colours. The game drew (248, 237, 229, 91) at 93 % of a life.
#[test]
fn colours_fade_as_captured() {
    let c = Colours {
        fade_in: 0.2,
        fade_out: 0.8,
        first: (0.0, 0.2),
        second: (0.5, 1.0),
        colours: [
            [0.8078432, 0.86274517, 0.8862746, 0.0],
            [1.0; 4],
            [0.9686275, 0.9176471, 0.882353, 0.0],
        ],
    };
    let got = c.at(0.929).map(|v| (v * 255.0).round());
    for (g, w) in got.iter().zip([248.0, 237.0, 229.0, 91.0]) {
        near(*g, w, 1.0);
    }
    assert_eq!(c.at(0.0)[3], 0.0);
    assert_eq!(c.at(0.3), [1.0; 4]);
    near(c.at(0.1)[3], 0.5, 1e-6);
}

/// CandleFlame01's 20 scales: a flame of radius 1.09 to 1.41 was 0.93 to 1.1 wide at 93 % of its life.
#[test]
fn a_quad_is_twice_its_radius_times_its_scale() {
    let mut s = system();
    s.scales = vec![
        0.7, 0.727969, 0.7622223, 0.7983539, 0.8346835, 0.87015367, 0.90402293, 0.9354207,
        0.96352607, 0.9871403, 1.0045714, 1.013067, 1.0073252, 0.97541213, 0.90812415, 0.8053558,
        0.6695881, 0.50760514, 0.33702618, 0.2,
    ];
    near(s.scale(0.929), 0.397, 0.002);
    assert_eq!((s.scale(0.0), s.scale(1.0), s.scale(2.0)), (0.7, 0.2, 0.2));
    s.scales = vec![0.5];
    let q = &quads(&s, 1.0)[0];
    near(q.width, 1.25, 1e-4);
    near(q.height, 1.25, 1e-4);
}

/// pFXfireWithEmbers: speed 25, gravity 30 upward, one every 1/15 s. Heights the game drew.
#[test]
fn a_flame_rises_as_captured() {
    let mut s = system();
    s.emitter.rate = 15.0.into();
    s.emitter.speed = Spread(25.0.into(), 0.0);
    s.emitter.life = Spread(0.66.into(), 0.0);
    s.forces = vec![Force {
        push: Push::Gravity {
            axis: Some([0.0, 0.0, 1.0]),
            at: [0.0; 3],
            strength: 30.0.into(),
            decay: 0.0,
        },
        on: 1.0.into(),
    }];
    // The youngest first.
    let mut got: Vec<f32> = quads(&s, 5.0).iter().map(|q| q.centre[2]).collect();
    got.reverse();
    let drawn = [
        -7.7, -5.92, -3.76, -1.3, 1.07, 3.96, 6.72, 10.05, 13.61, 16.97,
    ];
    assert_eq!(got.len(), 10);
    for (g, w) in got.iter().zip(drawn) {
        near(g - got[0], w - drawn[0], 1.0);
    }
}

/// smoke07: drag takes 8 % of the speed each 1/30 s, along its axis alone.
#[test]
fn drag_slows_along_its_axis() {
    let mut s = system();
    s.emitter.rate = 1.0.into();
    s.emitter.life = Spread(3.0.into(), 0.0);
    s.emitter.speed = Spread(180.0.into(), 0.0);
    let drag = |axis| Force {
        push: Push::Drag {
            axis,
            at: [0.0; 3],
            percentage: 0.08,
            range: f32::MAX,
            falloff: f32::MAX,
        },
        on: 1.0.into(),
    };
    s.forces = vec![drag([1.0, 0.0, 0.0])];
    near(quads(&s, 2.0)[0].centre[2], 360.0, 7.0);
    s.forces = vec![drag([0.0, 0.0, 1.0])];
    // 6 units a step, 8 % less each time.
    let sum: f32 = (1..60).map(|n| 6.0 * 0.92f32.powi(n)).sum();
    near(quads(&s, 2.0)[0].centre[2], 6.0 + sum, 1.0);
}

/// CandleFlame01: 7.5 up, seen from 37° above, was 1.8 times as high as wide.
#[test]
fn a_flame_is_drawn_out_by_its_speed_on_the_screen() {
    let mut s = system();
    s.stretch = Stretch {
        along_way: true,
        by_speed: true,
        ratio: 1.0,
        ratio_2: 0.42,
        speeds: (0.3, 7.5),
    };
    let q = &quads(&s, 1.0)[0];
    near(q.width / q.height, 0.42, 1e-3);
    let above = Facing {
        right: FRONT.right,
        up: [0.0, 0.608, 0.794],
        toward: [0.0, -0.794, 0.608],
    };
    let m = s.quads(&mut Sim::new(&s), 1.0, &above);
    let (w, h) = (
        m.positions[1][0] - m.positions[0][0],
        (m.positions[2][2] - m.positions[1][2]).hypot(m.positions[2][1] - m.positions[1][1]),
    );
    // 5.95 on the screen: 1 - 0.58 x (5.95 - 0.3) / 7.2.
    near(w.abs() / h, 0.545, 2e-3);
}

#[test]
fn atlas_frames_stay_or_run() {
    let mut s = system();
    s.atlas = vec![[0.0, 0.5, 0.0, 0.5]; 4];
    s.emitter.rate = 60.0.into();
    s.emitter.life = Spread(1.0.into(), 0.0);
    let mut sim = Sim::new(&s);
    let frames = |sim: &mut Sim, t| -> Vec<f32> {
        let m = s.quads(sim, t, &FRONT);
        m.bitangents.iter().step_by(4).map(|b| b[0]).collect()
    };
    let (a, b) = (frames(&mut sim, 0.5), frames(&mut sim, 0.6));
    assert!((0..4).all(|f| a.contains(&(f as f32))), "{a:?}");
    assert_eq!(
        a,
        b[..a.len()],
        "without a modifier a particle keeps its frame"
    );
    let mut s = system();
    s.atlas = vec![[0.0, 0.1, 0.0, 0.1]; 64];
    s.emitter.rate = 0.5.into();
    s.emitter.life = Spread(1.0.into(), 0.0);
    s.frames = Some(Frames {
        start: (0.0, 0.0),
        end: 63.0,
        loop_start: (63.0, 0.0),
        count: (90.0, 0.0),
    });
    assert_eq!(quads(&s, 0.51)[0].frame, 45.0);
    assert_eq!(quads(&s, 0.9)[0].frame, 63.0, "it holds the last one");
}

#[test]
fn the_same_mesh_gives_the_same_picture() {
    let mut s = system();
    s.emitter.source = Source::Box([4.0; 3]);
    s.emitter.speed.1 = 3.0;
    s.emitter.rate = 300.0.into();
    let one = s.quads(&mut Sim::new(&s), 3.0, &FRONT).positions;
    let mut sim = Sim::new(&s);
    for t in [1.0, 5.0, 0.2, 3.0] {
        let m = s.quads(&mut sim, t, &FRONT);
        assert_eq!(m.triangles.len(), m.positions.len() / 2);
        if t == 3.0 {
            assert_eq!(m.positions, one);
        }
    }
    s.most = 10;
    assert_eq!(quads(&s, 3.0).len(), 10);
    // Fainter than 1 in 20 is not drawn.
    s.emitter.colour[3] = 0.049;
    assert!(quads(&s, 3.0).is_empty());
}

/// Read from a file: what the system is, and that it is drawn where its emitter is.
#[test]
fn a_flame_is_read_and_drawn() {
    let p = render3d::parse(&scenes::flame(false));
    assert_eq!(
        (p.warnings.len(), p.errors.len()),
        (0, 0),
        "{:?}",
        p.warnings
    );
    let e = &p.effects[0];
    let s = e.particles.as_ref().unwrap();
    assert_eq!((s.most, s.atlas.len(), s.again), (200, 4, None));
    assert_eq!(s.atlas[1], [0.5, 0.5, 0.0, 0.5]);
    let up: Vec<f32> = e.mesh.positions.iter().map(|p| p[2]).collect();
    let (lo, hi) = up
        .iter()
        .fold((f32::MAX, f32::MIN), |a, z| (a.0.min(*z), a.1.max(*z)));
    // Born at 3 +- 0.5, 14 higher at the end of a life, and 2 more to the edge of a quad.
    near(lo, 1.2, 0.8);
    near(hi, 19.0, 1.0);
    // As the game's own flames: VC TEXCOORD TCINDEX TEXTURE INDEXEDTEX ADD PARTICLES.
    assert_eq!(render3d::effect::descriptor(e), 0x14C7);
}

/// The clip in which it emits is the one shown, and it starts over when it is done.
#[test]
fn a_clip_drives_its_particles() {
    let p = render3d::parse(&scenes::flame(true));
    let s = p.effects[0].particles.as_ref().expect("Burn is found");
    near(s.again.unwrap(), 1.9, 0.1);
    assert!((0.5..1.0).contains(&s.still), "{}", s.still);
}

#[test]
fn particles_move_with_their_time_alone() {
    use render3d::scene::Scene;
    let cache = tempfile::tempdir().unwrap();
    let source = render3d::ShaderSource::Bundled;
    let mut r = render3d::Renderer::with_source(source, cache.path().to_path_buf()).unwrap();
    let p = render3d::parse(&scenes::flame(false));
    r.load_parsed_sync(&p, &|_| None);
    let mut at = |particles, effects| {
        let s = Scene {
            effects,
            particles,
            ..Scene::neutral()
        };
        r.render(&s, 96, 96).unwrap()
    };
    let (still, none) = (at(0.0, true), at(0.0, false));
    let differ = |a: &[u8], b: &[u8]| a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a != b).count();
    assert!(differ(&still, &none) > 300, "{}", differ(&still, &none));
    assert!(differ(&at(0.4, true), &still) > 100);
    assert_eq!(
        differ(&at(0.0, true), &still),
        0,
        "back to the still picture"
    );
}

fn burst(until: f32) -> Curve {
    use nif::keys::{Key, KeyData, KeyGroup, KeyType};
    let key = |time, value| Key {
        time,
        value,
        forward: None,
        backward: None,
        tbc: None,
    };
    Curve {
        value: 0.0,
        keys: Some(Keys {
            data: std::sync::Arc::new(KeyData::Float(KeyGroup {
                key_type: Some(KeyType::Const as u32),
                keys: vec![key(0.0, 30.0), key(until, 0.0)],
            })),
            flags: 2 << 1,
            frequency: 1.0,
            phase: 0.0,
            start: 0.0,
            stop: 5.0,
        }),
    }
}

/// A burst is shown at its best and starts again when it is over; beside steady particles it doesn't.
#[test]
fn a_burst_is_shown_at_its_height_and_again() {
    let mut s = system();
    s.emitter.rate = burst(0.5);
    s.emitter.life = Spread(1.0.into(), 0.0);
    let mut all = [s.clone()];
    assert_eq!(settle(&mut all), [true]);
    let [s] = all;
    assert!((0.4..1.0).contains(&s.still), "{}", s.still);
    let end = s.again.unwrap();
    near(end, 1.5, 0.07);
    // 30 a second for half a second, and the one that comes at once.
    assert_eq!(quads(&s, s.moment(0.0)).len(), 16);
    near(s.moment(end - s.still + 0.1), 0.1, 1e-4);

    let mut all = [s.clone(), system()];
    settle(&mut all);
    assert_eq!(all[0].again, None);
    let mut none = system();
    none.emitter.rate = 0.0.into();
    none.emitter.on = vec![0.0.into()];
    assert_eq!(settle(&mut [none]), [false]);
}

/// Bad numbers must not hang or panic.
#[test]
fn nonsense_draws_nothing_or_little() {
    for v in [f32::NAN, f32::INFINITY, -1.0, 1e30] {
        let mut s = system();
        s.emitter.rate = v.into();
        s.emitter.speed = Spread(v.into(), v);
        s.emitter.life = Spread(v.into(), 0.0);
        s.emitter.radius = Spread(v.into(), v);
        s.scales = vec![v, v];
        s.forces = vec![Force {
            push: Push::Gravity {
                axis: None,
                at: [0.0; 3],
                strength: v.into(),
                decay: v,
            },
            on: 1.0.into(),
        }];
        s.most = 100;
        let mut all = [s];
        settle(&mut all);
        let m = all[0].quads(&mut Sim::new(&all[0]), 1.0, &FRONT);
        assert!(m.positions.len() <= 400);
    }
}
