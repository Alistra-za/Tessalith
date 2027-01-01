//! Hair on a moving skeleton, frame by frame as the plugin does it: no recording needed.
use crate::animation::Animation;
use crate::build::System;
use crate::place::{around, length, matrix, times, Place, Spot, Turn, NO_TURN, V3};
use crate::system::{Frame, Solver, State, World};
use crate::tree::Tree;
use nif::graph::{mul, Mat3x4};
use std::borrow::Cow;
use std::collections::HashSet;

/// The game's, by length and second.
pub const GRAVITY: f32 = -9.8 / 0.01425;

/// Steps shorter than this are dropped.
const SHORTEST: f32 = 1.0 / 300.0;
/// `min-fps` and `maxSubSteps` of the plugin's configs.xml.
const LONGEST: f32 = 1.0 / 60.0;
const MOST: f32 = 4.0;
/// `rotationSpeedLimit`: the player's hair never sees a faster turn, in radians per second.
const FASTEST_TURN: f32 = 10.0;

/// The plugin's wind, with its `windStrength` as it comes, for a weather's wind speed. `from`: 0 ahead of the actor who
/// starts, 90 on the right, in degrees.
pub fn wind(strength: f32, from: f32) -> V3 {
    let (sin, cos) = from.to_radians().sin_cos();
    times([-sin, -cos, 0.0], strength * 2.0 / 0.01425)
}

/// Cuts the game's frames into steps, as `SkyrimPhysicsWorld::doUpdate`.
pub struct Clock {
    average: f32,
    waiting: f32,
}

impl Clock {
    /// `usual`: how long frames have been so far.
    pub fn new(usual: f32) -> Clock {
        Clock {
            average: usual,
            waiting: 0.0,
        }
    }

    /// The time that the skeleton has to get to its new place, and the steps of it. None: too early, wait a frame.
    pub fn frame(&mut self, dt: f32) -> Option<(f32, Vec<f32>)> {
        self.waiting += dt;
        self.average += (dt - self.average) * 0.125;
        let tick = self.average.min(LONGEST);
        if self.waiting * 2.0 <= tick {
            return None;
        }
        let time = self.waiting.min(tick * MOST);
        self.waiting = 0.0;
        let (mut rest, mut steps) = (time, vec![]);
        while rest > tick {
            steps.push(tick);
            rest -= tick;
        }
        if rest > SHORTEST {
            steps.push(rest);
        }
        Some((time, steps))
    }
}

/// The system's bodies in a world of their own.
pub struct Sim<'a> {
    pub system: &'a System,
    /// By bone, for how much of the last frame it touched something, in seconds.
    pub touched: Vec<f32>,
    /// Which way it blows and how hard, as the plugin's `m_windSpeed`.
    pub wind: V3,
    /// For how long it has.
    pub blown: f32,
    /// How much of it gets to the actor. The plugin looks what stands upwind; here it is all, unless somebody says less.
    pub open: f32,
    world: World,
}

impl Sim<'_> {
    pub fn new<'a>(system: &'a System, solver: &Solver) -> Sim<'a> {
        Sim {
            touched: vec![0.0; system.bones.len()],
            wind: [0.0; 3],
            blown: 0.0,
            open: 1.0,
            world: system.world(solver),
            system,
        }
    }

    /// Everything to where the animation has it, at rest. `nodes`: by bone.
    pub fn reset(&mut self, nodes: &[Frame]) {
        for (i, (b, n)) in self.system.bones.iter().zip(nodes).enumerate() {
            let at = n.then(&b.touch.middle);
            self.world.set_state(
                i,
                &State {
                    at,
                    ..State::default()
                },
            );
        }
    }

    /// The bones that follow the skeleton get to `nodes` in `time`; the others move by themselves.
    pub fn frame(&mut self, nodes: &[Frame], time: f32, steps: &[f32]) {
        for (i, (b, n)) in self.system.bones.iter().zip(nodes).enumerate() {
            if b.body.kinematic != 0 {
                self.world.follow(i, &n.then(&b.touch.middle), time);
            }
        }
        // The plugin counts places from the middle of all bodies.
        let now = self.states();
        let middle = std::array::from_fn(|k| {
            let all = now.iter().map(|s| s.at.pos[k]);
            let n = now.len().max(1);
            let sum: f32 = all.clone().sum();
            // Places that are far out add up to no number. In f64 always, every file would move a little differently.
            if sum.is_finite() {
                sum / n as f32
            } else {
                (all.map(f64::from).sum::<f64>() / n as f64) as f32
            }
        });
        self.world.recentre([0.0; 3], middle);
        self.touched.fill(0.0);
        for (i, b) in self
            .system
            .bones
            .iter()
            .enumerate()
            .filter(|(_, b)| b.body.kinematic == 0)
        {
            self.world.set_force(
                i,
                [0.0, 0.0, GRAVITY * b.gravity / b.body.inv_mass],
                [0.0; 3],
            );
        }
        // Once for all steps of a frame, as the plugin does.
        self.blown += time.min(0.1);
        let factor: Vec<f32> = self
            .system
            .bones
            .iter()
            .map(|b| b.wind * self.open)
            .collect();
        let twist: Vec<f32> = self.system.bones.iter().map(|b| b.twist).collect();
        self.world.blow(self.wind, self.blown, &factor, &twist);
        for dt in steps {
            self.world.step(*dt);
            let contacts = self.world.contacts();
            let mut in_touch: Vec<i32> = contacts
                .iter()
                .filter(|c| c.distance <= 0.0)
                .flat_map(|c| [c.a, c.b])
                .collect();
            in_touch.sort();
            in_touch.dedup();
            in_touch
                .iter()
                .for_each(|i| self.touched[*i as usize] += dt);
        }
        for p in &self.system.pieces {
            self.world.limit_springs_of(p.ties.clone(), p.grouped);
        }
        self.world.recentre(middle, [0.0; 3]);
    }

    pub fn states(&self) -> Vec<State> {
        (0..self.system.bones.len())
            .map(|i| self.world.state(i))
            .collect()
    }

    /// Where the bones' nodes are.
    pub fn nodes(&self) -> Vec<Frame> {
        let bones = self.system.bones.iter().zip(self.states());
        bones
            .map(|(b, s)| s.at.then(&b.touch.middle.inverse()))
            .collect()
    }
}

/// What the actor does, after a second of standing. Long hair and cloaks may still be settling then: `Stand` shows how
/// much of a movement that is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Motion {
    Stand,
    /// Off at a run, and a dead stop after two seconds.
    Run,
    /// Half a turn in a quarter of a second.
    Turn,
    /// A full turn in four seconds.
    SlowTurn,
    Jump,
    /// Straight on, so many units a second.
    Ahead(f32),
}

/// What the whole actor does, what its bones do, and the wind in the world.
#[derive(Clone, Copy)]
pub struct Act<'a> {
    pub motion: Motion,
    pub animation: Option<&'a Animation>,
    pub wind: V3,
}

impl From<Motion> for Act<'_> {
    fn from(motion: Motion) -> Self {
        Act {
            motion,
            animation: None,
            wind: [0.0; 3],
        }
    }
}

impl Motion {
    pub const NAMES: [(&'static str, Motion); 5] = [
        ("stand", Motion::Stand),
        ("run", Motion::Run),
        ("turn", Motion::Turn),
        ("slow-turn", Motion::SlowTurn),
        ("jump", Motion::Jump),
    ];

    /// Where the actor is after `time` seconds.
    pub fn at(self, time: f32) -> Frame {
        use std::f32::consts::{PI, TAU};
        let t = (time - STANDS).max(0.0);
        let turn = |a: f32| Frame {
            rot: around([0.0, 0.0, 1.0], a),
            ..Frame::default()
        };
        let mut f = Frame::default();
        match self {
            Motion::Stand => {}
            Motion::Run => {
                let t = t.min(2.0);
                f.pos[1] = ahead(370.0, t);
                f.pos[2] = 2.0 * (TAU * 2.5 * t).sin().abs();
            }
            Motion::Ahead(speed) => f.pos[1] = ahead(speed, t),
            Motion::Turn => return turn(PI * (t / 0.25).min(1.0)),
            Motion::SlowTurn => return turn(TAU * (t / 4.0).min(1.0)),
            Motion::Jump => {
                // Up to 76 units, the game's own height.
                let up = (2.0 * 76.0 * -GRAVITY).sqrt();
                f.pos[2] = (up * t + GRAVITY * t * t / 2.0).max(0.0);
            }
        }
        f
    }
}

/// The actor stands so long before anything begins.
pub const STANDS: f32 = 1.0;

/// How far one gets in `t` seconds at `speed`, which takes a fifth of a second to reach.
fn ahead(speed: f32, t: f32) -> f32 {
    const START: f32 = 0.2;
    speed
        * if t < START {
            t * t / (2.0 * START)
        } else {
            t - START / 2.0
        }
}

extern "C" {
    fn sm_limit_turn(last: *mut Turn, count: i32, turn: *mut Turn, most: f32) -> i32;
}

/// The plugin turns the player's skeleton no faster than its limit, and catches up in the next frames. Each piece does so
/// after the one before it, by what it remembers itself. One that falls behind holds the others back for a frame.
pub struct TurnLimit {
    last: Vec<Turn>,
}

impl TurnLimit {
    pub fn new(pieces: usize, from: Turn) -> TurnLimit {
        TurnLimit {
            last: vec![from; pieces],
        }
    }

    /// Where the skeleton is `time` later when it should be at `to`.
    pub fn limit(&mut self, mut to: Turn, time: f32) -> Turn {
        crate::needs_cpu();
        // SAFETY: `last` has as many turns as it says, and `sm_limit_turn` keeps neither pointer.
        unsafe {
            sm_limit_turn(
                self.last.as_mut_ptr(),
                self.last.len() as i32,
                &mut to,
                FASTEST_TURN * time,
            )
        };
        to
    }
}

pub struct Shot {
    pub time: f32,
    /// The actor, as the hair sees it.
    pub actor: Frame,
    /// The nodes that the animation has moved, in their parents.
    pub pose: Vec<(usize, Spot)>,
    /// By bone, where its node is and where the animation alone would have it.
    pub nodes: Vec<Frame>,
    pub animated: Vec<Frame>,
    /// By bone, in units per second.
    pub speed: Vec<f32>,
    /// By bone, for how much of this frame it touched something, in seconds.
    pub touched: Vec<f32>,
}

/// A run, one frame after another.
pub struct Player<'a> {
    tree: &'a Tree,
    scale: f32,
    act: Act<'a>,
    /// By bone, where the actor who stands has its node.
    resting: Vec<Frame>,
    sim: Sim<'a>,
    clock: Clock,
    limit: TurnLimit,
    dt: f32,
    n: usize,
}

impl<'a> Player<'a> {
    pub fn new(
        tree: &'a Tree,
        system: &'a System,
        scale: f32,
        solver: &Solver,
        act: impl Into<Act<'a>>,
        fps: f32,
    ) -> Player<'a> {
        let act = act.into();
        let mut sim = Sim::new(system, solver);
        sim.wind = act.wind;
        let dt = 1.0 / fps;
        // The plugin makes nothing from a file that gives no bones.
        let pieces = system.pieces.iter().filter(|p| !p.bones.is_empty()).count();
        Player {
            tree,
            scale,
            act,
            resting: own(tree, system, scale),
            sim,
            clock: Clock::new(dt),
            limit: TurnLimit::new(pieces, NO_TURN),
            dt,
            n: 0,
        }
    }

    /// From the next frame on.
    pub fn set_wind(&mut self, wind: V3) {
        self.sim.wind = wind;
    }

    /// The next frame, the first before anything has moved. After an error there is no going on.
    pub fn step(&mut self) -> Result<Shot, String> {
        let (n, dt, sim) = (self.n, self.dt, &mut self.sim);
        let system = sim.system;
        let time = n as f32 * dt;
        let mut actor = self.act.motion.at(time);
        let pose = match self.act.animation {
            Some(a) if time > STANDS => a.at(self.tree, time - STANDS)?,
            _ => vec![],
        };
        let own = if pose.is_empty() {
            self.resting.clone()
        } else {
            own(&self.tree.posed(&pose), system, self.scale)
        };
        let step = if n == 0 { None } else { self.clock.frame(dt) };
        if let Some((took, _)) = &step {
            actor.rot = self.limit.limit(actor.rot, *took);
        }
        let animated: Vec<Frame> = own.iter().map(|f| actor.then(f)).collect();
        match &step {
            _ if n == 0 => sim.reset(&animated),
            Some((took, steps)) => sim.frame(&animated, *took, steps),
            None => {}
        }
        self.n += 1;
        let states = sim.states();
        if let Some(i) = states
            .iter()
            .position(|s| !s.at.pos.iter().chain(&s.at.rot).all(|v| v.is_finite()))
        {
            return Err(format!(
                "{} is nowhere after {time:.2} s: the physics blew up",
                system.bones[i].name
            ));
        }
        // Below 15 frames a second the plugin drops a part of each. What touched in the rest counts for all of it.
        let touched = match &step {
            Some((_, steps)) => sim
                .touched
                .iter()
                .map(|t| t * dt / steps.iter().sum::<f32>().max(SHORTEST))
                .collect(),
            None => vec![0.0; states.len()],
        };
        Ok(Shot {
            time,
            actor,
            pose,
            nodes: sim.nodes(),
            animated,
            speed: states.iter().map(|s| length(s.lin)).collect(),
            touched,
        })
    }
}

/// By bone, where its node is in the actor.
fn own(tree: &Tree, system: &System, scale: f32) -> Vec<Frame> {
    system
        .bones
        .iter()
        .map(|b| tree.place(b.node, scale).rigid())
        .collect()
}

/// One shot a frame, the first before anything has moved.
pub fn drive<'a>(
    tree: &'a Tree,
    system: &'a System,
    scale: f32,
    solver: &Solver,
    act: impl Into<Act<'a>>,
    seconds: f32,
    fps: f32,
) -> Result<Vec<Shot>, String> {
    let mut player = Player::new(tree, system, scale, solver, act, fps);
    (0..=(seconds * fps).round() as usize)
        .map(|_| player.step())
        .collect()
}

fn posed<'a>(tree: &'a Tree, shot: &Shot) -> Cow<'a, Tree> {
    match shot.pose.is_empty() {
        true => Cow::Borrowed(tree),
        false => Cow::Owned(tree.posed(&shot.pose)),
    }
}

/// Every node in the world as animated, but those that physics moves from `nodes`. A body that only follows its node may lag
/// behind it, and the plugin doesn't write such a one back.
pub fn places(
    tree: &Tree,
    system: &System,
    scale: f32,
    shot: &Shot,
    simulated: bool,
) -> Vec<Place> {
    let tree = posed(tree, shot);
    let actor = Place::from(shot.actor);
    let mut at: Vec<Place> = (0..tree.nodes.len())
        .map(|n| actor.then(&tree.place(n, scale)))
        .collect();
    if simulated {
        let moved = system
            .bones
            .iter()
            .zip(&shot.nodes)
            .filter(|(b, _)| b.body.kinematic == 0);
        moved.for_each(|(b, n)| at[b.node].at = *n);
    }
    at
}

/// By tree node, where it is as seen from the node `anchor`, in the mesh's own size. A node that physics doesn't move
/// keeps a stretched turn, as the game keeps it; what the plugin writes has none.
pub fn seen(tree: &Tree, system: &System, scale: f32, shot: &Shot, anchor: usize) -> Vec<Mat3x4> {
    let at = places(tree, system, scale, shot, true);
    // Without a stretch: `inverse` takes only turns that are 1 long.
    let from = Place {
        at: at[anchor].rigid(),
        scale: at[anchor].scale,
    }
    .inverse();
    let sized = |n: &Place| {
        let p = from.then(n);
        let mut m = matrix(&p.rigid());
        let turn = m.iter_mut().flat_map(|row| &mut row[..3]);
        turn.for_each(|v| *v *= p.scale);
        m
    };
    let actor = sized(&Place::from(shot.actor));
    let moved = system.bones.iter().filter(|b| b.body.kinematic == 0);
    let moved: HashSet<usize> = moved.map(|b| b.node).collect();
    let tree = posed(tree, shot);
    let of = |n: usize| {
        if moved.contains(&n) {
            return sized(&at[n]);
        }
        let s = tree.spot(n, scale);
        let row = |i: usize| {
            let [x, y, z] = times(s.turn[i], s.scale);
            [x, y, z, s.pos[i]]
        };
        mul(&actor, &std::array::from_fn(row))
    };
    (0..at.len()).map(of).collect()
}
