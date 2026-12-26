//! The simulation, in the system's own space and in the file's own units, as the engine does it. Fixed steps and a
//! fixed seed: a mesh gives the same picture each time.
use crate::scene::{cross, dot, norm, sub};
use nif::anim::{ctrl_time, sample_f32};
use nif::geom::Mesh;
use nif::graph::Mat3x4;
use nif::keys::KeyData;
use std::sync::Arc;

/// One step, in seconds: the time a drag percentage is for.
pub const STEP: f32 = 1.0 / 30.0;
/// The longest a system is run ahead for its still picture, in seconds.
pub const AHEAD: f32 = 10.0;
/// The most particles of one system, whatever the file allows.
pub const MOST: usize = 5000;
/// The most steps a system runs: nine hours of playing.
const LONGEST: f32 = 1e6;
/// Farther out or larger than this is a broken file; squares of it are still numbers.
const HUGE: f32 = 1e15;
/// Measured: `Strength` 30 pulls with 48 units/s².
const PULL: f32 = 1.6;
/// Measured: the engine doesn't draw a fainter particle.
const FAINTEST: f32 = 0.05;

type V3 = [f32; 3];

/// A number the file gives, and the keys that change it over time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Curve {
    pub value: f32,
    pub keys: Option<Keys>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Keys {
    pub data: Arc<KeyData>,
    pub flags: u16,
    pub frequency: f32,
    pub phase: f32,
    pub start: f32,
    pub stop: f32,
}

impl Curve {
    pub fn at(&self, t: f32) -> f32 {
        let keyed = self.keys.as_ref().and_then(|k| {
            let t = ctrl_time(t, k.frequency, k.phase, k.start, k.stop, k.flags);
            match &*k.data {
                KeyData::Float(g) => sample_f32(g, t),
                KeyData::Bool(g) => {
                    let past = g.keys.iter().rev().find(|k| k.time <= t);
                    past.or(g.keys.first()).map(|k| f32::from(k.value))
                }
                _ => None,
            }
        });
        keyed.filter(|v| v.is_finite()).unwrap_or(self.value)
    }

    fn on(&self, t: f32) -> bool {
        self.at(t) != 0.0
    }
}

impl From<f32> for Curve {
    fn from(value: f32) -> Curve {
        Curve { value, keys: None }
    }
}

/// A value and how far a particle's own may be from it, either way.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spread(pub Curve, pub f32);

/// Where particles are born, in the emitter object's space.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// Width, height and depth.
    Box(V3),
    /// Radius and height.
    Cylinder(f32, f32),
    Sphere(f32),
    /// Triangles, already in the system's space, and the area up to and with each. Particles leave along the normal.
    Mesh(Vec<[V3; 3]>, Vec<f32>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Emitter {
    pub source: Source,
    /// Emitter object to system.
    pub place: Mat3x4,
    /// Particles a second.
    pub rate: Curve,
    /// It emits while all of them are on.
    pub on: Vec<Curve>,
    pub speed: Spread,
    pub declination: Spread,
    pub planar_angle: Spread,
    pub radius: Spread,
    pub life: Spread,
    pub colour: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Decay {
    None,
    Linear,
    Exponential,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Push {
    /// Along `axis`, or towards `at`.
    Gravity {
        axis: Option<V3>,
        at: V3,
        strength: Curve,
        decay: f32,
    },
    Drag {
        axis: V3,
        at: V3,
        percentage: f32,
        range: f32,
        falloff: f32,
    },
    /// Away from `at`: in every direction, across `axis` or along it.
    Bomb {
        axis: V3,
        at: V3,
        speed: f32,
        reach: f32,
        decay: Decay,
        shape: u32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Force {
    pub push: Push,
    pub on: Curve,
}

/// `BSPSysSimpleColorModifier`, over a life of 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colours {
    pub fade_in: f32,
    pub fade_out: f32,
    /// Colour 0 until `first.0`, 1 from `first.1` to `second.0`, 2 from `second.1`.
    pub first: (f32, f32),
    pub second: (f32, f32),
    pub colours: [[f32; 4]; 3],
}

impl Colours {
    pub fn at(&self, t: f32) -> [f32; 4] {
        let part = |from: f32, to: f32| match to > from {
            true => ((t - from) / (to - from)).clamp(0.0, 1.0),
            false => f32::from(t >= to),
        };
        let (a, b) = (
            part(self.first.0, self.first.1),
            part(self.second.0, self.second.1),
        );
        let [c0, c1, c2] = self.colours;
        let mut c: [f32; 4] = std::array::from_fn(|i| {
            let early = c0[i] + (c1[i] - c0[i]) * a;
            early + (c2[i] - early) * b
        });
        let shown = match t {
            t if t < self.fade_in => c0[3] + (c1[3] - c0[3]) * part(0.0, self.fade_in),
            t if t > self.fade_out => c1[3] + (c2[3] - c1[3]) * part(self.fade_out, 1.0),
            _ => c1[3],
        };
        c[3] = shown;
        c
    }
}

/// `BSPSysSubTexModifier`: the atlas frames a particle runs through in its life.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frames {
    pub start: (f32, f32),
    pub end: f32,
    pub loop_start: (f32, f32),
    pub count: (f32, f32),
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spin {
    pub speed: (f32, f32),
    pub angle: (f32, f32),
    pub either_way: bool,
}

/// `Aspect Flags`: a particle's height lies along its way over the screen and grows with its speed there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    pub along_way: bool,
    pub by_speed: bool,
    pub ratio: f32,
    pub ratio_2: f32,
    pub speeds: (f32, f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct System {
    pub seed: u32,
    pub most: usize,
    pub emitter: Emitter,
    pub forces: Vec<Force>,
    pub colours: Option<Colours>,
    pub scales: Vec<f32>,
    pub spin: Spin,
    /// U offset, U scale, V offset, V scale of each atlas frame.
    pub atlas: Vec<[f32; 4]>,
    pub frames: Option<Frames>,
    pub stretch: Stretch,
    /// The moment of the still picture, in seconds.
    pub still: f32,
    /// A mesh whose particles all end starts again after this many seconds.
    pub again: Option<f32>,
}

#[derive(Debug, Clone)]
struct Particle {
    age: f32,
    life: f32,
    at: V3,
    way: V3,
    radius: f32,
    angle: f32,
    spin: f32,
    /// The atlas frame at birth, the frames to run through, and where a loop starts.
    frame: (f32, f32, f32),
}

/// A system at one moment.
#[derive(Debug, Clone)]
pub struct Sim {
    steps: u32,
    random: u32,
    due: f32,
    born: u32,
    live: Vec<Particle>,
}

/// The camera's axes in the system's space; `toward` points at the viewer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Facing {
    pub right: V3,
    pub up: V3,
    pub toward: V3,
}

impl Facing {
    /// World axes seen from a system placed by `world`.
    pub fn new(world: &Mat3x4, right: V3, up: V3, toward: V3) -> Facing {
        let to = |d: V3| {
            norm(std::array::from_fn(|c| {
                (0..3).map(|r| world[r][c] * d[r]).sum()
            }))
        };
        Facing {
            right: to(right),
            up: to(up),
            toward: to(toward),
        }
    }
}

fn add(a: V3, b: V3, k: f32) -> V3 {
    std::array::from_fn(|i| a[i] + b[i] * k)
}

fn placed(m: &Mat3x4, p: V3) -> V3 {
    std::array::from_fn(|r| dot([m[r][0], m[r][1], m[r][2]], p) + m[r][3])
}

/// A direction through `m`, of length 1.
pub(super) fn turned(m: &Mat3x4, d: V3) -> V3 {
    norm(std::array::from_fn(|r| dot([m[r][0], m[r][1], m[r][2]], d)))
}

impl Particle {
    fn usable(&self) -> bool {
        let numbers = self.at.iter().chain(&self.way);
        let mut numbers = numbers.chain([&self.radius, &self.angle, &self.spin]);
        numbers.all(|v| v.abs() < HUGE)
    }
}

impl Sim {
    pub fn new(s: &System) -> Sim {
        Sim {
            steps: 0,
            random: s.seed.wrapping_mul(0x9E37_79B9) | 1,
            // The first particle comes at once.
            due: 1.0,
            born: 0,
            live: vec![],
        }
    }

    pub fn time(&self) -> f32 {
        self.steps as f32 * STEP
    }

    /// Runs on to the last step before `t`, from the start again when it is past it.
    pub fn run_to(&mut self, s: &System, t: f32) {
        let steps = match t.is_finite() {
            true => (t / STEP + 1e-3).clamp(0.0, LONGEST) as u32,
            false => 0,
        };
        if steps < self.steps {
            *self = Sim::new(s);
        }
        while self.steps < steps {
            self.step(s);
        }
    }

    /// 0 to 1.
    fn chance(&mut self) -> f32 {
        // xorshift32
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        (self.random >> 8) as f32 / (1 << 24) as f32
    }

    fn pick(&mut self, v: f32, spread: f32) -> f32 {
        v + spread * (self.chance() * 2.0 - 1.0)
    }

    fn step(&mut self, s: &System) {
        let now = self.time() + STEP / 2.0;
        self.steps += 1;
        for p in &mut self.live {
            p.age += STEP;
        }
        self.live.retain(|p| p.age < p.life);
        for f in s.forces.iter().filter(|f| f.on.on(now)) {
            for p in &mut self.live {
                p.way = f.push.applied(p.at, p.way, now);
            }
        }
        for p in &mut self.live {
            p.at = add(p.at, p.way, STEP);
        }
        self.live.retain(Particle::usable);
        let rate = s.emitter.rate.at(now);
        if rate > 0.0 && s.emitter.on.iter().all(|c| c.on(now)) {
            let rate = rate.min(MOST as f32 / STEP);
            self.due += rate * STEP;
            while self.due >= 1.0 {
                self.due -= 1.0;
                if self.live.len() < s.most {
                    let age = (self.due / rate).clamp(0.0, STEP);
                    self.birth(s, now, age);
                }
            }
        }
        // shortcut: turbulence and colliders are left out; add them when a mesh looks wrong without.
    }

    fn birth(&mut self, s: &System, now: f32, age: f32) {
        let e = &s.emitter;
        let mut spread = |v: &Spread| self.pick(v.0.at(now), v.1);
        let (speed, radius, life) = (spread(&e.speed), spread(&e.radius), spread(&e.life));
        let (down, around) = (spread(&e.declination), spread(&e.planar_angle));
        let (at, away) = match &e.source {
            Source::Mesh(triangles, areas) => {
                let Some(all) = areas.last() else { return };
                let want = self.chance() * all;
                let i = areas.partition_point(|a| *a < want).min(areas.len() - 1);
                let [a, b, c] = triangles[i];
                let (mut u, mut v) = (self.chance(), self.chance());
                if u + v > 1.0 {
                    (u, v) = (1.0 - u, 1.0 - v);
                }
                let (ab, ac) = (sub(b, a), sub(c, a));
                (add(add(a, ab, u), ac, v), norm(cross(ab, ac)))
            }
            source => {
                let at = match *source {
                    Source::Box(size) => size.map(|w| w * (self.chance() - 0.5)),
                    Source::Cylinder(r, h) => {
                        let (r, turn) = (
                            r * self.chance().sqrt(),
                            self.chance() * std::f32::consts::TAU,
                        );
                        [r * turn.cos(), r * turn.sin(), h * (self.chance() - 0.5)]
                    }
                    Source::Sphere(r) => {
                        let (r, turn) = (
                            r * self.chance().cbrt(),
                            self.chance() * std::f32::consts::TAU,
                        );
                        let z = self.chance() * 2.0 - 1.0;
                        let flat = (1.0 - z * z).sqrt();
                        [r * flat * turn.cos(), r * flat * turn.sin(), r * z]
                    }
                    Source::Mesh(..) => [0.0; 3],
                };
                let away = [
                    down.sin() * around.cos(),
                    down.sin() * around.sin(),
                    down.cos(),
                ];
                (placed(&e.place, at), turned(&e.place, away))
            }
        };
        let way = away.map(|d| d * speed);
        let mut spin = self.pick(s.spin.speed.0, s.spin.speed.1);
        if s.spin.either_way && self.chance() < 0.5 {
            spin = -spin;
        }
        let angle = self.pick(s.spin.angle.0, s.spin.angle.1);
        let frame = match s.frames {
            Some(f) => (
                f.start.0 + f.start.1 * self.chance(),
                self.pick(f.count.0, f.count.1).max(0.0),
                f.loop_start.0 + f.loop_start.1 * self.chance(),
            ),
            None => ((self.chance() * s.atlas.len() as f32).floor(), 0.0, 0.0),
        };
        let p = Particle {
            age,
            life,
            at: add(at, way, age),
            way,
            radius,
            angle,
            spin,
            frame,
        };
        if life > age && radius > 0.0 && p.usable() {
            self.born = self.steps;
            self.live.push(p);
        }
    }

    /// The quads as a mesh, `ahead` seconds after the last step. A corner's atlas frame is in its bitangent's X, which
    /// the vertex buffer has where the engine's has the frame.
    pub fn quads(&self, s: &System, ahead: f32, facing: &Facing) -> Mesh {
        let mut m = Mesh::default();
        for p in &self.live {
            let age = p.age + ahead;
            let t = age / p.life;
            let c = s.look(t);
            // What is no number is not faint either.
            let shown = t < 1.0 && c[3] >= FAINTEST;
            if !shown {
                continue;
            }
            let at = add(p.at, p.way, ahead);
            let width = 2.0 * p.radius * s.scale(t);
            let (right, up, height) = s.stretch.of(facing, p.way, p.angle + p.spin * age, width);
            let sides = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)];
            let corners = sides.map(|(x, y)| add(add(at, right, x * width), up, y * height));
            if !corners.iter().flatten().all(|v| v.abs() < HUGE) {
                continue;
            }
            let first = m.positions.len() as u16;
            for ((x, y), corner) in sides.into_iter().zip(corners) {
                m.positions.push(corner);
                m.uvs.push([x + 0.5, 0.5 - y]);
                m.colors
                    .push(c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
                m.bitangents.push([s.frame(p, t), 0.0, 0.0]);
                m.tangents.push([0.0; 3]);
            }
            m.triangles.push([first, first + 1, first + 2]);
            m.triangles.push([first, first + 2, first + 3]);
        }
        m
    }

    /// How much there is to see: the covered area times how solid it is.
    fn seen(&self, s: &System) -> f32 {
        let one = |p: &Particle| {
            let t = p.age / p.life;
            match s.look(t)[3] {
                solid if solid >= FAINTEST => {
                    (p.radius * s.scale(t)).min(HUGE).powi(2) * solid.min(1.0)
                }
                _ => 0.0,
            }
        };
        self.live.iter().map(one).filter(|v| v.is_finite()).sum()
    }
}

impl Push {
    fn applied(&self, at: V3, way: V3, now: f32) -> V3 {
        match self {
            Push::Gravity {
                axis,
                at: from,
                strength,
                decay,
            } => {
                let to = sub(*from, at);
                let (d, far) = match axis {
                    Some(a) => (*a, dot(to, *a).abs()),
                    None => (norm(to), dot(to, to).sqrt()),
                };
                let weaker = match *decay == 0.0 {
                    true => 1.0,
                    false => (-decay.max(0.0) * far).exp(),
                };
                add(way, d, PULL * strength.at(now) * weaker * STEP)
            }
            Push::Drag {
                axis,
                at: from,
                percentage,
                range,
                falloff,
            } => {
                let d = sub(*from, at);
                let far = dot(d, d).sqrt();
                let part = match far {
                    f if f <= *range => 1.0,
                    f if f < *falloff => 1.0 - (f - range) / (falloff - range),
                    _ => 0.0,
                };
                add(
                    way,
                    *axis,
                    -dot(way, *axis) * percentage.clamp(0.0, 1.0) * part,
                )
            }
            Push::Bomb {
                axis,
                at: from,
                speed,
                reach,
                decay,
                shape,
            } => {
                let out = sub(at, *from);
                let along = dot(out, *axis);
                let out = match shape {
                    0 => out,
                    1 => add(out, *axis, -along),
                    _ => axis.map(|a| a * along),
                };
                let far = dot(out, out).sqrt();
                let part = match decay {
                    Decay::Linear if *reach > 0.0 => (1.0 - far / reach).max(0.0),
                    Decay::Exponential if *reach > 0.0 => (-far / reach).exp(),
                    _ => 1.0,
                };
                // shortcut: not measured, read as an acceleration; compare with a capture if a burst looks wrong.
                add(way, norm(out), speed * part * STEP)
            }
        }
    }
}

impl Stretch {
    pub const SQUARE: Stretch = Stretch {
        along_way: false,
        by_speed: false,
        ratio: 1.0,
        ratio_2: 1.0,
        speeds: (0.0, 0.0),
    };

    /// The axes of a quad of `width`, and its height.
    fn of(&self, f: &Facing, way: V3, angle: f32, width: f32) -> (V3, V3, f32) {
        let seen = add(way, f.toward, -dot(way, f.toward));
        let speed = dot(seen, seen).sqrt();
        let (right, up) = match self.along_way && speed > 1e-4 {
            true => {
                let up = norm(seen);
                (cross(up, f.toward), up)
            }
            false => {
                let (s, c) = angle.sin_cos();
                (
                    std::array::from_fn(|i| f.right[i] * c + f.up[i] * s),
                    std::array::from_fn(|i| f.up[i] * c - f.right[i] * s),
                )
            }
        };
        let ratio = match (self.along_way, self.by_speed) {
            (false, false) => 1.0,
            (_, false) => self.ratio,
            _ => {
                let span = self.speeds.1 - self.speeds.0;
                let part = match span > 0.0 {
                    true => ((speed - self.speeds.0) / span).clamp(0.0, 1.0),
                    false => f32::from(speed >= self.speeds.1),
                };
                self.ratio + (self.ratio_2 - self.ratio) * part
            }
        };
        (right, up, width / ratio.max(0.01))
    }
}

impl System {
    fn look(&self, t: f32) -> [f32; 4] {
        match &self.colours {
            Some(c) => c.at(t),
            None => self.emitter.colour,
        }
    }

    pub fn scale(&self, t: f32) -> f32 {
        let Some(last) = self.scales.len().checked_sub(1) else {
            return 1.0;
        };
        let at = t.clamp(0.0, 1.0) * last as f32;
        let i = at as usize;
        let (a, b) = (self.scales[i], self.scales[(i + 1).min(last)]);
        (a + (b - a) * at.fract()).max(0.0)
    }

    fn frame(&self, p: &Particle, t: f32) -> f32 {
        let Some(last) = self.atlas.len().checked_sub(1) else {
            return 0.0;
        };
        let (start, count, loop_start) = p.frame;
        let mut at = start + count * t;
        if let Some(f) = self.frames {
            let over = at - (f.end + 1.0);
            if over >= 0.0 {
                at = loop_start + over.rem_euclid((f.end + 1.0 - loop_start).max(1.0));
            }
        }
        match at.is_finite() {
            true => at.floor().clamp(0.0, last as f32),
            false => 0.0,
        }
    }

    /// The quads `t` seconds after the start; `sim` is the same system at any moment.
    pub fn quads(&self, sim: &mut Sim, t: f32, facing: &Facing) -> Mesh {
        sim.run_to(self, t);
        sim.quads(self, (t - sim.time()).clamp(0.0, STEP), facing)
    }

    /// Seconds since the simulation's start for `played` seconds after the still picture.
    pub fn moment(&self, played: f32) -> f32 {
        let played = if played.is_finite() { played } else { 0.0 };
        let t = self.still + played;
        match self.again {
            Some(d) if d > 0.0 => t.rem_euclid(d),
            _ => t.max(0.0),
        }
    }
}

/// Chooses the still picture of a mesh: the moment at which the most of all its systems is to be seen. False for a
/// system that never shows anything. Costs up to 300 steps a system.
pub fn settle(all: &mut [System]) -> Vec<bool> {
    let steps = (AHEAD / STEP) as usize;
    let mut score = vec![0.0f32; steps];
    let mut ends: Option<f32> = Some(0.0);
    let mut shown = vec![];
    for s in all.iter() {
        let mut sim = Sim::new(s);
        let mut seen = vec![0.0f32; steps];
        let mut last = 0;
        for (i, v) in seen.iter_mut().enumerate() {
            sim.step(s);
            *v = sim.seen(s);
            if !sim.live.is_empty() {
                last = i + 1;
            }
        }
        let most = seen.iter().copied().fold(0.0, f32::max);
        shown.push(most > 0.0);
        if most > 0.0 {
            for (a, v) in score.iter_mut().zip(&seen) {
                *a += v / most;
            }
            // Nothing born and nothing alive for the last second: it is over.
            let over = last + 30 <= steps && sim.born as usize + 30 <= steps;
            // The first moment without any.
            ends = ends
                .filter(|_| over)
                .map(|e| e.max((last + 1) as f32 * STEP));
        }
    }
    let best = score
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(&a.0)))
        .map_or(0, |(i, _)| i + 1);
    for s in all {
        s.still = best as f32 * STEP;
        s.again = ends.filter(|e| *e > 0.0);
    }
    shown
}
