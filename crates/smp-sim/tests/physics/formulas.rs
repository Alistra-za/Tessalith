//! What Bullet must do by known formulas, before any recording is looked at.
use smp_sim::system::{Axis, Body, Joint, Solver, State, World};

const DT: f32 = 1.0 / 60.0;
const G: f32 = -9.8 / 0.01425;

fn still() -> Body {
    Body {
        kinematic: 1,
        inv_mass: 0.0,
        inv_inertia: [0.0; 3],
        ..Body::default()
    }
}

/// An axis that lets go.
fn free() -> Axis {
    Axis {
        spring: 0,
        ..Axis::default()
    }
}

fn at(pos: [f32; 3]) -> State {
    let mut s = State::default();
    s.at.pos = pos;
    s
}

fn near(a: f32, b: f32, by: f32) {
    assert!((a - b).abs() <= by, "{a} is not {b} (within {by})");
}

#[test]
fn a_body_falls_with_damping_first_and_force_second() {
    let body = Body {
        linear_damping: 0.3,
        inv_mass: 0.5,
        ..Body::default()
    };
    let mut w = World::new(&Solver::default(), &[body], &[]);
    let mut s = at([1.0, 2.0, 3.0]);
    s.lin = [10.0, 0.0, -5.0];
    s.force = [0.0, 0.0, 2.0 * G];
    w.set_state(0, &s);
    w.step(DT);
    let slowed = 0.7f32.powf(DT);
    let v = -5.0 * slowed + G * DT;
    let got = w.state(0);
    near(got.lin[0], 10.0 * slowed, 1e-5);
    near(got.lin[2], v, 1e-4);
    near(got.at.pos[2], 3.0 + v * DT, 1e-5);
}

#[test]
fn a_kinematic_body_goes_by_its_interpolation_speeds() {
    let mut w = World::new(&Solver::default(), &[still()], &[]);
    let mut s = at([0.0; 3]);
    s.ilin = [60.0, 0.0, 0.0];
    s.iang = [0.0, 0.0, 6.0];
    s.lin = [999.0; 3];
    w.set_state(0, &s);
    w.step(DT);
    let got = w.state(0);
    near(got.at.pos[0], 1.0, 1e-6);
    near(got.at.rot[2], (0.05f32).sin(), 1e-6);
    near(got.at.rot[3], (0.05f32).cos(), 1e-6);
}

/// A body on a spring along x, `x` from rest, with speed `v`: its speed after one step.
fn sprung(axis: Axis, x: f32, v: f32) -> f32 {
    let mut j = Joint::new(0, 1);
    j.axes = [free(); 6];
    j.axes[0] = axis;
    let solver = Solver {
        iterations: 50,
        residual_threshold: 0.0,
        ..Solver::default()
    };
    let mut w = World::new(&solver, &[still(), Body::default()], &[j]);
    w.set_state(0, &at([0.0; 3]));
    let mut s = at([x, 0.0, 0.0]);
    s.lin = [v, 0.0, 0.0];
    w.set_state(1, &s);
    w.step(DT);
    w.state(1).lin[0]
}

#[test]
fn a_spring_pulls_by_stiffness_and_damping() {
    let spring = Axis {
        stiffness: 40.0,
        damping: 3.0,
        ..Axis::default()
    };
    let (x, v) = (2.0, 1.5);
    near(sprung(spring, x, v), v - (40.0 * x + 3.0 * v) * DT, 1e-4);
}

#[test]
fn a_spring_too_stiff_for_the_step_is_held_back() {
    let spring = Axis {
        stiffness: 1e6,
        ..Axis::default()
    };
    // A quarter of the spring's own frequency: k = m / (16 dt²).
    near(sprung(spring, 2.0, 0.0), -2.0 / (16.0 * DT), 1e-3);
}

/// The plugin stores these two and its solver never reads them (README, "Springs").
#[test]
fn the_non_hookean_values_change_nothing() {
    let plain = Axis {
        lower: -4.0,
        upper: 4.0,
        stiffness: 40.0,
        damping: 3.0,
        ..Axis::default()
    };
    let bent = Axis {
        nh_stiffness: 0.9,
        nh_damping: 0.9,
        ..plain
    };
    assert_eq!(
        sprung(plain, 2.0, 1.5).to_bits(),
        sprung(bent, 2.0, 1.5).to_bits()
    );
}

#[test]
fn a_limit_brings_a_body_back() {
    let limit = Axis {
        lower: -1.0,
        upper: 1.0,
        stop_erp: 0.5,
        spring: 0,
        ..Axis::default()
    };
    near(sprung(limit, 3.0, 0.0), -0.5 * 2.0 / DT, 0.1);
    near(sprung(limit, 0.5, 2.0), 2.0, 1e-5);
}

fn pendulum(steps: usize) -> Vec<State> {
    let locked = Axis {
        lower: 0.0,
        upper: 0.0,
        spring: 0,
        ..Axis::default()
    };
    let mut j = Joint::new(0, 1);
    j.axes = [locked, locked, locked, free(), free(), free()];
    // Ten units above the body's middle.
    j.frame_b.pos = [0.0, 0.0, 10.0];
    let bob = Body {
        // Heavy to turn. With a light one the soft joint lags and the swing takes 1.6 % longer.
        inv_inertia: [0.1; 3],
        ..Body::default()
    };
    let solver = Solver {
        iterations: 50,
        ..Solver::default()
    };
    let mut w = World::new(&solver, &[still(), bob], &[j]);
    w.set_state(0, &at([0.0; 3]));
    let tilt = 0.05f32;
    let mut s = at([-10.0 * tilt.sin(), 0.0, -10.0 * tilt.cos()]);
    s.at.rot = [0.0, (tilt / 2.0).sin(), 0.0, (tilt / 2.0).cos()];
    s.force = [0.0, 0.0, G];
    w.set_state(1, &s);
    (0..steps)
        .map(|_| {
            w.step(1.0 / 600.0);
            w.state(1)
        })
        .collect()
}

#[test]
fn a_pendulum_swings_in_its_time() {
    let x: Vec<f32> = pendulum(6000).iter().map(|s| s.at.pos[0]).collect();
    let ups: Vec<usize> = (1..x.len())
        .filter(|i| x[i - 1] < 0.0 && x[*i] >= 0.0)
        .collect();
    let n = ups.len() - 1;
    let period = (ups[n] - ups[0]) as f32 / n as f32 / 600.0;
    // m l² + I, over m g l.
    let right = std::f32::consts::TAU * ((100.0 + 10.0) / (-G * 10.0)).sqrt();
    near(period / right, 1.0, 0.002);
}

#[test]
fn the_same_input_gives_the_same_bytes() {
    let bits = |s: Vec<State>| -> Vec<u32> {
        let of = |s: &State| {
            s.at.pos
                .iter()
                .chain(&s.at.rot)
                .chain(&s.lin)
                .map(|v| v.to_bits())
                .collect::<Vec<_>>()
        };
        s.iter().flat_map(of).collect()
    };
    assert_eq!(bits(pendulum(500)), bits(pendulum(500)));
}
