//! The plugin's own stiff springs: what each limit-mode does.
use smp_sim::system::*;

/// Six times over all of them, every other time from the last to the first.
#[test]
fn hard_springs_are_shortened_back_and_forth() {
    let spring = |a: i32| {
        Tie::Spring(Spring {
            a,
            b: a - 1,
            enabled: 1,
            shortest: 1.0,
            longest: 4.0,
            rest: 3.0,
            stiffness: 0.0,
            damping: 0.0,
            corrective: 0,
            hard: 1,
            rounds: -1,
        })
    };
    let held = Body {
        kinematic: 1,
        inv_mass: 0.0,
        inv_inertia: [0.0; 3],
        ..Body::default()
    };
    let bodies = [held, Body::default(), Body::default(), Body::default()];
    let mut w = World::with(
        &Solver::default(),
        &bodies,
        &[1, 2, 3].map(spring),
        &[],
        &[],
    );
    let mut by_hand = [0.0f32, 5.0, 12.0, 30.0];
    for (i, x) in by_hand.iter().enumerate() {
        let mut s = State::default();
        s.at.pos[0] = *x;
        w.set_state(i, &s);
    }
    w.limit_springs(0);
    for pass in 0..6 {
        for k in 0..3 {
            let a = if pass % 2 == 0 { k + 1 } else { 3 - k };
            let over = (by_hand[a] - by_hand[a - 1] - 4.0 * 1.015).max(0.0);
            // The held one stays, two free ones share.
            let share = if a == 1 { 1.0 } else { 0.5 };
            by_hand[a] -= over * share;
            by_hand[a - 1] += over * (1.0 - share);
        }
    }
    for (i, x) in by_hand.iter().enumerate() {
        let ours = w.state(i).at.pos[0];
        println!("{ours} {x}");
        assert!((ours - x).abs() < 1e-3);
    }
}

/// A bone of mass 1 on a spring of 4 to 6 units below a held one, `from` so far away. How far it is after two seconds.
fn hangs(from: f32, weight: f32, change: impl Fn(&mut Spring)) -> f32 {
    let mut s = Spring {
        a: 1,
        b: 0,
        enabled: 1,
        shortest: 4.0,
        longest: 6.0,
        rest: 5.0,
        stiffness: 50.0,
        damping: 0.0,
        corrective: 0,
        hard: 0,
        rounds: -1,
    };
    change(&mut s);
    let held = Body {
        kinematic: 1,
        inv_mass: 0.0,
        inv_inertia: [0.0; 3],
        ..Body::default()
    };
    let mut w = World::with(
        &Solver::default(),
        &[held, Body::default()],
        &[Tie::Spring(s)],
        &[],
        &[],
    );
    w.set_state(0, &State::default());
    let mut below = State::default();
    below.at.pos[2] = -from;
    w.set_state(1, &below);
    for _ in 0..120 {
        w.set_force(1, [0.0, 0.0, -weight], [0.0; 3]);
        w.step(1.0 / 60.0);
        w.limit_springs(0);
    }
    -w.state(1).at.pos[2]
}

/// The plugin's own doing: past its limit a spring of the default mode holds nothing.
#[test]
fn only_corrective_and_hard_hold_a_bone_at_the_limit() {
    let default = hangs(5.0, 100.0, |_| {});
    let corrective = hangs(5.0, 100.0, |s| s.corrective = 1);
    let hard = hangs(5.0, 100.0, |s| s.hard = 1);
    println!("default {default}, corrective {corrective}, hard {hard}");
    assert!(default > 100.0 && (corrective - 6.0).abs() < 0.01 && (hard - 6.09).abs() < 0.01);
}

/// `solver-iterations`: a chain of springs needs many rounds until all of it agrees.
#[test]
fn springs_have_their_own_number_of_rounds() {
    let end = |rounds: i32| {
        let held = Body {
            kinematic: 1,
            inv_mass: 0.0,
            inv_inertia: [0.0; 3],
            ..Body::default()
        };
        let spring = |a: i32| {
            Tie::Spring(Spring {
                a,
                b: a - 1,
                enabled: 1,
                shortest: 4.0,
                longest: 5.0,
                rest: 5.0,
                stiffness: 0.0,
                damping: 0.0,
                corrective: 1,
                hard: 0,
                rounds,
            })
        };
        let bodies = [held, Body::default(), Body::default(), Body::default()];
        let mut w = World::with(
            &Solver::default(),
            &bodies,
            &[1, 2, 3].map(spring),
            &[],
            &[],
        );
        for i in 0..4 {
            let mut s = State::default();
            s.at.pos[2] = i as f32 * -5.0;
            w.set_state(i, &s);
        }
        for _ in 0..30 {
            (1..4).for_each(|i| w.set_force(i, [0.0, 0.0, -100.0], [0.0; 3]));
            w.step(1.0 / 60.0);
        }
        -w.state(3).at.pos[2]
    };
    let [usual, more] = [end(-1), end(64)];
    println!("{usual} {more}");
    assert!((more - 15.0).abs() < (usual - 15.0).abs());
}

/// This too: it pushes away from its rest, to the limit on the side where the bone already is.
#[test]
fn a_stiff_spring_pushes_away_from_its_rest() {
    let ends = [4.9, 5.1].map(|from| hangs(from, 0.0, |s| s.corrective = 1));
    println!("{ends:?}");
    assert!((ends[0] - 4.0).abs() < 0.01 && (ends[1] - 6.0).abs() < 0.01);
}
