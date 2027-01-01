//! A physics file, on a skeleton with its mesh merged in, to bodies, joints and collision meshes:
//! `SkyrimSystemCreator`.
//!
//! The file is read once from top to bottom, because order counts: a default holds for what comes after it.
use crate::limits::{self, BONES, JOINTS, POINTS, SHAPES, TRIANGLES, WRITTEN_BYTES, XML_BYTES};
use crate::pattern::{expand, Shared as Patterns, LINE};
use crate::place::{around, between, length, times, unit, Place, NO_TURN, V3};
use crate::system::{Axis, Body, Cone, Frame, Joint, Solver, Spring, Tie, World};
use crate::touch::{settle, Mesh, Shared, Touch};
use crate::tree::{Part, Tree};
use roxmltree::{Document, Node};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

#[derive(Debug, Clone)]
pub struct Bone {
    /// In the tree.
    pub node: usize,
    pub name: String,
    pub body: Body,
    /// Its `middle` leads from the node to the body's.
    pub touch: Touch,
    /// Of the game's gravity.
    pub gravity: f32,
    /// Of the wind, and how far from the middle it grips.
    pub wind: f32,
    pub twist: f32,
}

/// What one physics file made.
#[derive(Debug, Clone)]
pub struct Piece {
    /// Empty when the actor wears nothing else.
    pub name: String,
    pub bones: Range<usize>,
    pub ties: Range<usize>,
    /// How many of `ties` come from a `constraint-group`. They stand first.
    pub grouped: usize,
}

/// The physics of one piece, or of all that an actor wears.
pub struct System {
    /// Piece by piece, each in the plugin's order.
    pub bones: Vec<Bone>,
    /// In the order the solver takes them.
    pub ties: Vec<Tie>,
    pub pieces: Vec<Piece>,
    /// What touches. Their bones are `bones`.
    pub meshes: Vec<Mesh>,
    /// What the file has and this doesn't do, or skips as the plugin does.
    pub notes: Vec<String>,
}

impl System {
    pub fn world(&self, solver: &Solver) -> World {
        let bodies: Vec<Body> = self.bones.iter().map(|b| b.body).collect();
        let touch: Vec<Touch> = self.bones.iter().map(|b| b.touch).collect();
        World::with(solver, &bodies, &self.ties, &touch, &self.meshes)
    }

    /// Pieces worn together, in the order they were put on. All must be built on one tree. As in the plugin each keeps
    /// its own bodies, also for a bone of the skeleton that several follow, and they share the world.
    pub fn worn(mut pieces: Vec<(String, System)>) -> Result<System, String> {
        if pieces.len() == 1 {
            return Ok(pieces.remove(0).1);
        }
        let mut all = System {
            bones: vec![],
            ties: vec![],
            pieces: vec![],
            meshes: vec![],
            notes: vec![],
        };
        for (n, (name, s)) in pieces.into_iter().enumerate() {
            let (bone, tie) = (all.bones.len(), all.ties.len());
            all.pieces.push(Piece {
                bones: bone..bone + s.bones.len(),
                ties: tie..tie + s.ties.len(),
                grouped: s.pieces[0].grouped,
                name,
            });
            all.bones.extend(s.bones);
            all.ties
                .extend(s.ties.into_iter().map(|t| t.between(|b| b + bone)));
            all.meshes.extend(s.meshes.into_iter().map(|mut m| {
                m.system = n;
                m.bodies().for_each(|b| *b += bone as i32);
                m
            }));
            all.notes.extend(
                s.notes
                    .into_iter()
                    .map(|t| format!("{}: {t}", all.pieces[n].name)),
            );
        }
        settle(&mut all.meshes);
        counted(&all)?;
        let told = all.together();
        all.notes.extend(told);
        Ok(all)
    }

    /// What there is to say about pieces that are worn together.
    fn together(&self) -> Vec<String> {
        let mut told = vec![];
        let full = |m: &Mesh| format!("{}: {}", self.pieces[m.system].name, m.name);
        for (i, m) in self
            .meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| !m.disable_tag.is_empty())
        {
            if m.disabled {
                told.push(format!("{} is switched off by its disable-tag", full(m)));
            }
            let equal = |o: &&Mesh| {
                m.rivals(o) && o.disable_priority == m.disable_priority && o.disabled != m.disabled
            };
            if let Some(o) = self.meshes[i + 1..].iter().find(equal) {
                told.push(format!(
                    "{} and {} have the same disable-tag and priority: which one stays on is chance in the game",
                    full(m),
                    full(o)
                ));
            }
        }
        let mut w = self.world(&Solver::default());
        for (n, b) in self.pieces.iter().enumerate() {
            for (k, a) in self.pieces[..n].iter().enumerate() {
                let own = &self.bones[a.bones.clone()];
                let twice = |o: &&Bone| {
                    own.iter()
                        .any(|b| b.node != o.node && b.name.eq_ignore_ascii_case(&o.name))
                };
                if let Some(o) = self.bones[b.bones.clone()].iter().find(twice) {
                    told.push(format!(
                        "{} and {} both bring a bone {}. Each has its own here, as clothes do in the game. Two head parts would \
                         share the first one's",
                        a.name, b.name, o.name
                    ));
                }
                let of = |piece: usize| {
                    (0..self.meshes.len()).filter(move |i| self.meshes[*i].system == piece)
                };
                let pairs: Vec<(usize, usize)> =
                    of(k).flat_map(|x| of(n).map(move |y| (x, y))).collect();
                // One that names the bones it touches names its own, and has nothing to do with another piece's.
                let choosy = |x: usize| !self.meshes[x].can_bones.is_empty();
                let may = pairs
                    .iter()
                    .filter(|(x, y)| w.can_touch(*x, *y) && !choosy(*x) && !choosy(*y));
                let may: Vec<String> = may
                    .map(|(x, y)| format!("{} with {}", self.meshes[*x].name, self.meshes[*y].name))
                    .collect();
                let what = match (pairs.is_empty(), may.is_empty()) {
                    (true, _) => "can't touch each other: one of them has no collision mesh".into(),
                    (_, true) => {
                        "can't touch each other: tags, shared, a disable-tag, can-collide-with-bone, or nothing that moves".into()
                    }
                    _ => format!("can touch, by tags and shared: {}", may.join(", ")),
                };
                told.push(format!("{} and {} {what}", a.name, b.name));
            }
        }
        told
    }
}

#[derive(Clone)]
struct BoneInfo {
    mass: f32,
    inertia: V3,
    linear_damping: f32,
    angular_damping: f32,
    touch: Touch,
    gravity: f32,
    wind: f32,
    twist: f32,
    angular_factor: V3,
}

impl Default for BoneInfo {
    fn default() -> BoneInfo {
        BoneInfo {
            mass: 0.0,
            inertia: [0.0; 3],
            linear_damping: 0.0,
            angular_damping: 0.0,
            touch: Touch::default(),
            gravity: 1.0,
            wind: 1.0,
            twist: 1.0,
            angular_factor: [1.0; 3],
        }
    }
}

#[derive(Clone, Copy)]
enum Where {
    InA(Frame),
    InB(Frame),
    Between { move_by: f32, turn_by: f32 },
}

#[derive(Clone)]
struct GenericInfo {
    frame: Where,
    swapped: bool,
    axes: [Axis; 6],
}

impl Default for GenericInfo {
    fn default() -> GenericInfo {
        GenericInfo {
            frame: Where::InB(Frame::default()),
            swapped: false,
            axes: [Axis::default(); 6],
        }
    }
}

#[derive(Clone)]
struct SpringInfo {
    shortest: f32,
    longest: f32,
    stiffness: f32,
    damping: f32,
    rest: f32,
    corrective: bool,
    hard: bool,
    rounds: i32,
}

#[derive(Clone)]
struct ConeInfo {
    frame: Where,
    swing: [f32; 2],
    twist: f32,
    softness: f32,
    bias: f32,
    relaxation: f32,
}

impl Default for ConeInfo {
    fn default() -> ConeInfo {
        ConeInfo {
            frame: Where::InB(Frame::default()),
            swing: [0.0; 2],
            twist: 0.0,
            softness: 1.0,
            bias: 0.3,
            relaxation: 1.0,
        }
    }
}

impl Default for SpringInfo {
    fn default() -> SpringInfo {
        SpringInfo {
            shortest: 1.0,
            longest: 1.0,
            stiffness: 0.0,
            damping: 0.0,
            rest: 0.5,
            corrective: false,
            hard: false,
            rounds: 0,
        }
    }
}

/// Values by name. A name nobody gave stands for the running default, which has the empty name.
struct Defaults<T>(HashMap<String, T>);

impl<T: Clone + Default> Defaults<T> {
    fn get(&self, name: &str) -> T {
        let found = self
            .0
            .get(&name.to_ascii_lowercase())
            .or_else(|| self.0.get(""));
        found.cloned().unwrap_or_default()
    }

    fn set(&mut self, name: &str, v: T) {
        self.0.insert(name.to_ascii_lowercase(), v);
    }
}

struct Made {
    bone: Bone,
    /// From the body's middle to the node.
    out: Frame,
    /// Where the plugin has the node when it makes a joint.
    seen: Place,
    /// The file names it. False: a collision shape made it.
    declared: bool,
}

type Res<T> = Result<T, String>;

fn line(e: Node) -> String {
    let own = || e.document().text_pos_at(e.range().start).row.to_string();
    e.attribute(LINE).map_or_else(own, Into::into)
}

fn wrong<T>(e: Node, what: &str) -> Res<T> {
    Err(format!(
        "line {}: <{}> {what}",
        line(e),
        e.tag_name().name()
    ))
}

/// As the plugin: the first comma is a point, a plus may lead, nothing may follow.
fn number(text: &str) -> Option<f32> {
    let t = text
        .trim_matches(|c: char| c.is_ascii_whitespace())
        .replacen(',', ".", 1);
    let t = t.strip_prefix('+').unwrap_or(&t);
    let v: f32 = t
        .parse()
        .ok()
        .filter(|_| t.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.'))?;
    // Too large or too small for a float is no number to the plugin.
    let digits = t.split(['e', 'E']).next().unwrap_or_default();
    (v.is_finite() && (v != 0.0 || !digits.contains(|c| ('1'..='9').contains(&c)))).then_some(v)
}

fn whole(text: &str) -> Option<i32> {
    let t = text.trim_matches(|c: char| c.is_ascii_whitespace());
    let t = t.strip_prefix('+').unwrap_or(t);
    match (t.strip_prefix("0x"), t.strip_prefix('0')) {
        _ if t.starts_with('+') => None,
        (Some(hex), _) => i32::from_str_radix(hex, 16).ok(),
        (_, Some(octal)) if !octal.is_empty() => i32::from_str_radix(octal, 8).ok(),
        _ => t.parse().ok(),
    }
}

/// What stands first inside an element. A comment there is read as the value, as the plugin does.
fn text<'a>(e: Node<'a, '_>) -> &'a str {
    e.first_child()
        .filter(|c| c.is_text() || c.is_comment())
        .and_then(|c| c.text())
        .unwrap_or_default()
}

fn float(e: Node) -> Res<f32> {
    number(text(e)).map_or_else(|| wrong(e, "holds no number"), Ok)
}

fn int(e: Node) -> Res<i32> {
    whole(text(e)).map_or_else(|| wrong(e, "holds no whole number"), Ok)
}

fn attribute<'a>(e: Node<'a, '_>, name: &str) -> Res<&'a str> {
    e.attribute(name)
        .map_or_else(|| wrong(e, &format!("has no {name}")), Ok)
}

const LOST: &str = "the plugin loses its place there, and what follows is dropped or read wrongly";

/// A collision shape. Only read for what would make the plugin give up on the whole file.
fn collider(e: Node) -> Res<()> {
    let kind = attribute(e, "type")?;
    let (floats, vectors): (&[&str], &[&str]) = match kind {
        "ref" => return attribute(e, "name").map(|_| ()),
        "box" => (&["margin"], &["halfExtend"]),
        "sphere" => (&["radius"], &[]),
        "capsule" => (&["radius", "height"], &[]),
        "hull" => (&["margin"], &["point"]),
        "cylinder" => (&["radius", "height", "margin"], &[]),
        "compound" => (&[], &[]),
        _ => return wrong(e, &format!("has the unknown type {kind:?}; {LOST}")),
    };
    for c in e.children().filter(Node::is_element) {
        match c.tag_name().name() {
            name if floats.contains(&name) => drop(float(c)?),
            name if vectors.contains(&name) => drop(vector(c)?),
            "child" if kind == "compound" => {
                for c in c.children().filter(Node::is_element) {
                    match c.tag_name().name() {
                        "transform" => drop(transform(c)?),
                        "shape" => collider(c)?,
                        _ => {}
                    }
                }
            }
            _ if kind == "compound" => {
                return wrong(c, &format!("doesn't belong in a compound; {LOST}"))
            }
            _ => {}
        }
    }
    Ok(())
}

fn flag(e: Node) -> Res<i32> {
    match text(e).trim_matches(|c: char| c.is_ascii_whitespace()) {
        "true" | "1" => Ok(1),
        "false" | "0" => Ok(0),
        _ => wrong(e, "is neither true nor false"),
    }
}

fn part(e: Node, name: &str) -> Res<f32> {
    let v = e.attribute(name).and_then(number);
    v.map_or_else(|| wrong(e, &format!("has no number {name}")), Ok)
}

fn vector(e: Node) -> Res<V3> {
    Ok([part(e, "x")?, part(e, "y")?, part(e, "z")?])
}

/// Bullet's idea of nothing.
fn tiny(v: f32) -> bool {
    v.abs() < f32::EPSILON
}

fn transform(e: Node) -> Res<Frame> {
    let mut f = Frame::default();
    for c in e.children().filter(Node::is_element) {
        match c.tag_name().name() {
            "basis" => {
                let [x, y, z] = vector(c)?;
                let q = [x, y, z, part(c, "w")?];
                f.rot = if tiny(q.iter().map(|v| v * v).sum()) {
                    NO_TURN
                } else {
                    unit(q)
                };
            }
            "basis-axis-angle" => {
                let axis = vector(c)?;
                let angle = part(c, "angle")?;
                let none = length(axis).powi(2) < f32::EPSILON * f32::EPSILON;
                f.rot = if none { NO_TURN } else { around(axis, angle) };
            }
            "origin" => f.pos = vector(c)?,
            // The plugin doesn't skip it, and stops reading the frame at its end.
            _ => return wrong(c, &format!("doesn't belong in a frame; {LOST}")),
        }
    }
    Ok(f)
}

/// Bullet's `btNormalizeAngle`.
fn half_turn(angle: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let a = angle % TAU;
    match a {
        a if a < -PI => a + TAU,
        a if a > PI => a - TAU,
        a => a,
    }
}

struct Maker<'a> {
    tree: &'a Tree,
    part: &'a Part,
    scale: f32,
    made: Vec<Made>,
    /// By tree node.
    at: HashMap<usize, usize>,
    bones: Defaults<BoneInfo>,
    generics: Defaults<GenericInfo>,
    springs: Defaults<SpringInfo>,
    cones: Defaults<ConeInfo>,
    meshes: Vec<Mesh>,
    notes: BTreeMap<String, usize>,
}

impl Maker<'_> {
    fn note(&mut self, what: impl Into<String>) {
        *self.notes.entry(what.into()).or_default() += 1;
    }

    fn unknown(&mut self, e: Node) {
        self.note(format!(
            "<{}> is not known and skipped",
            e.tag_name().name()
        ));
    }

    fn read_bone(&mut self, e: Node, i: &mut BoneInfo) -> Res<()> {
        for c in e.children().filter(Node::is_element) {
            match c.tag_name().name() {
                "mass" => i.mass = float(c)?,
                "inertia" => i.inertia = vector(c)?,
                "centerOfMassTransform" => i.touch.middle = transform(c)?,
                "linearDamping" => i.linear_damping = float(c)?,
                "angularDamping" => i.angular_damping = float(c)?,
                "gravity-factor" => i.gravity = float(c)?.clamp(0.0, 1.0),
                "angular-factor" => i.angular_factor = vector(c)?,
                "friction" => i.touch.friction = float(c)?,
                "rollingFriction" => i.touch.rolling_friction = float(c)?,
                "restitution" => i.touch.restitution = float(c)?,
                "margin-multiplier" => i.touch.margin = float(c)?,
                "wind-factor" => i.wind = float(c)?.max(0.0),
                "wind-twist" => i.twist = float(c)?.max(0.0),
                "world-contact-margin" => drop(float(c)?),
                "world-contact" => match text(c) {
                    "surface" | "floor" => self.note("world-contact is not simulated"),
                    _ => {}
                },
                // Read by the plugin and used for nothing.
                "shape" => collider(c)?,
                "collision-filter" => drop(int(c)?),
                "can-collide-with-bone" | "no-collide-with-bone" => {}
                _ => self.unknown(c),
            }
        }
        Ok(())
    }

    fn read_generic(&mut self, e: Node, g: &mut GenericInfo) -> Res<()> {
        fn all(axes: &mut [Axis], e: Node, set: fn(&mut Axis, f32)) -> Res<()> {
            let v = vector(e)?;
            axes.iter_mut().zip(v).for_each(|(a, v)| set(a, v));
            Ok(())
        }
        fn each(axes: &mut [Axis], e: Node, set: fn(&mut Axis, i32)) -> Res<()> {
            let v = flag(e)?;
            axes.iter_mut().for_each(|a| set(a, v));
            Ok(())
        }
        for c in e.children().filter(Node::is_element) {
            if let Some(f) = self.frame(c)? {
                g.frame = f;
                continue;
            }
            let name = c.tag_name().name();
            let (linear, angular) = g.axes.split_at_mut(3);
            match name {
                "useLinearReferenceFrameA" => g.swapped = flag(c)? != 0,
                "enableLinearSprings" => each(linear, c, |a, v| a.spring = v)?,
                "enableAngularSprings" => each(angular, c, |a, v| a.spring = v)?,
                "linearStiffnessLimited" => each(linear, c, |a, v| a.stiffness_limited = v)?,
                "angularStiffnessLimited" => each(angular, c, |a, v| a.stiffness_limited = v)?,
                "springDampingLimited" => each(&mut g.axes, c, |a, v| a.damping_limited = v)?,
                "linearMotors" => each(linear, c, |a, v| a.motor = v)?,
                "angularMotors" => each(angular, c, |a, v| a.motor = v)?,
                "linearServoMotors" => each(linear, c, |a, v| a.servo = v)?,
                "angularServoMotors" => each(angular, c, |a, v| a.servo = v)?,
                "linearLowerLimit" => all(linear, c, |a, v| a.lower = v)?,
                "angularLowerLimit" => all(angular, c, |a, v| a.lower = v)?,
                "linearUpperLimit" => all(linear, c, |a, v| a.upper = v)?,
                "angularUpperLimit" => all(angular, c, |a, v| a.upper = v)?,
                "linearStiffness" => all(linear, c, |a, v| a.stiffness = v)?,
                "angularStiffness" => all(angular, c, |a, v| a.stiffness = v)?,
                "linearDamping" => all(linear, c, |a, v| a.damping = v)?,
                "angularDamping" => all(angular, c, |a, v| a.damping = v)?,
                "linearEquilibrium" => all(linear, c, |a, v| a.equilibrium = v)?,
                "angularEquilibrium" => all(angular, c, |a, v| a.equilibrium = v)?,
                "linearBounce" => all(linear, c, |a, v| a.bounce = v)?,
                "angularBounce" => all(angular, c, |a, v| a.bounce = v)?,
                "linearNonHookeanStiffness" => all(linear, c, |a, v| a.nh_stiffness = v)?,
                "angularNonHookeanStiffness" => all(angular, c, |a, v| a.nh_stiffness = v)?,
                "linearNonHookeanDamping" => all(linear, c, |a, v| a.nh_damping = v)?,
                "angularNonHookeanDamping" => all(angular, c, |a, v| a.nh_damping = v)?,
                "linearTargetVelocity" => all(linear, c, |a, v| a.target_velocity = v)?,
                "angularTargetVelocity" => all(angular, c, |a, v| a.target_velocity = v)?,
                "linearMaxMotorForce" => all(linear, c, |a, v| a.max_motor_force = v)?,
                "angularMaxMotorForce" => all(angular, c, |a, v| a.max_motor_force = v)?,
                "stopERP" | "stopCFM" | "motorERP" | "motorCFM" => {
                    let v = float(c)?;
                    for a in &mut g.axes {
                        *match name {
                            "stopERP" => &mut a.stop_erp,
                            "stopCFM" => &mut a.stop_cfm,
                            "motorERP" => &mut a.motor_erp,
                            _ => &mut a.motor_cfm,
                        } = v;
                    }
                }
                _ => self.unknown(c),
            }
        }
        Ok(())
    }

    fn read_spring(&mut self, e: Node, s: &mut SpringInfo) -> Res<()> {
        for c in e.children().filter(Node::is_element) {
            match c.tag_name().name() {
                "minDistanceFactor" => s.shortest = float(c)?.max(0.0),
                "maxDistanceFactor" => s.longest = float(c)?.max(0.0),
                "stiffness" => s.stiffness = float(c)?.max(0.0),
                "damping" => s.damping = float(c)?.max(0.0),
                "equilibrium" => s.rest = float(c)?.clamp(0.0, 1.0),
                "limit-mode" => {
                    let mode = text(c);
                    (s.corrective, s.hard) = (mode == "corrective", mode == "hard");
                    if !["default", "corrective", "hard"].contains(&mode) {
                        self.note(format!(
                            "limit-mode {mode:?} is not known, so the plugin takes default"
                        ));
                    }
                }
                "solver-iterations" => s.rounds = int(c)?,
                _ => self.unknown(c),
            }
        }
        Ok(())
    }

    fn frame(&mut self, c: Node) -> Res<Option<Where>> {
        Ok(Some(match c.tag_name().name() {
            "frameInA" => Where::InA(transform(c)?),
            "frameInB" => Where::InB(transform(c)?),
            "frameInLerp" => {
                let (mut move_by, mut turn_by) = (0.0, 0.0);
                for l in c.children().filter(Node::is_element) {
                    match l.tag_name().name() {
                        "translationLerp" => move_by = float(l)?,
                        "rotationLerp" => turn_by = float(l)?,
                        _ => self.unknown(l),
                    }
                }
                Where::Between { move_by, turn_by }
            }
            _ => return Ok(None),
        }))
    }

    fn read_cone(&mut self, e: Node, i: &mut ConeInfo) -> Res<()> {
        for c in e.children().filter(Node::is_element) {
            if let Some(f) = self.frame(c)? {
                i.frame = f;
                continue;
            }
            match c.tag_name().name() {
                "swingSpan1" | "coneLimit" | "limitZ" => i.swing[0] = float(c)?.max(0.0),
                "swingSpan2" | "planeLimit" | "limitY" => i.swing[1] = float(c)?.max(0.0),
                "twistSpan" | "twistLimit" | "limitX" => i.twist = float(c)?.max(0.0),
                "limitSoftness" => i.softness = float(c)?.clamp(0.0, 1.0),
                "biasFactor" => i.bias = float(c)?.clamp(0.0, 1.0),
                "relaxationFactor" => i.relaxation = float(c)?.clamp(0.0, 1.0),
                _ => self.unknown(c),
            }
        }
        Ok(())
    }

    /// `declared`: by its name. Otherwise a collision shape made it, and the plugin leaves some of it out.
    fn make(&mut self, node: usize, i: &BoneInfo, declared: bool) -> usize {
        let mut real = self.tree.place(node, self.scale);
        if real.scale <= 1e-6 {
            self.note(format!(
                "node {} has the size {}; the plugin takes 1",
                self.tree.nodes[node].name, real.scale
            ));
            real.scale = 1.0;
        }
        let s = real.scale;
        let one = |v: f32| if v != 0.0 { 1.0 / v } else { 0.0 };
        let dynamic = i.mass != 0.0;
        let grown = |v: f32, by: i32| if dynamic { v / s.powi(by) } else { v };
        let mut touch = i.touch;
        if !declared {
            (touch.middle, touch.margin) = (Frame::default(), 1.0);
        }
        touch.scale = s;
        let mut out = touch.middle.inverse();
        touch.middle.pos = times(touch.middle.pos, s);
        out.pos = times(out.pos, s);
        let tree = self.tree;
        let n = &tree.nodes[node];
        if tree.spot(node, 1.0).stretched() {
            self.note(format!(
                "node {} is stretched in the mesh; the plugin makes it a plain turn",
                n.name
            ));
        }
        self.at.insert(node, self.made.len());
        self.made.push(Made {
            bone: Bone {
                node,
                name: n.name.clone(),
                body: Body {
                    kinematic: !dynamic as i32,
                    inv_mass: grown(one(i.mass), 3),
                    inv_inertia: i.inertia.map(|v| grown(one(v), 5)),
                    linear_damping: i.linear_damping.clamp(0.0, 1.0),
                    angular_damping: i.angular_damping.clamp(0.0, 1.0),
                    angular_factor: i.angular_factor,
                },
                touch,
                gravity: if declared { i.gravity } else { 1.0 },
                wind: if declared { i.wind } else { 1.0 },
                twist: i.twist,
            },
            out,
            seen: if declared { real } else { Place::default() },
            declared,
        });
        self.made.len() - 1
    }

    /// One the file names. Made from the running default when it wasn't declared.
    fn named(&mut self, name: &str) -> Option<usize> {
        let Some(node) = self.tree.find(self.part, name) else {
            self.note(format!("no node {name}: the plugin skips what needs it"));
            return None;
        };
        if let Some(there) = self.at.get(&node) {
            return Some(*there);
        }
        Some(self.make(node, &self.bones.get(""), true))
    }

    fn bone(&mut self, e: Node) -> Res<()> {
        let Some(name) = e.attribute("name") else {
            return wrong(e, "has no name");
        };
        match self.tree.find(self.part, name) {
            None => self.note(format!("no node {name}: the plugin skips what needs it")),
            Some(n) if self.at.contains_key(&n) => self.note(format!(
                "bone {name} is there already; the first one counts"
            )),
            Some(n) => {
                let mut i = self.bones.get(e.attribute("template").unwrap_or_default());
                self.read_bone(e, &mut i)?;
                self.make(n, &i, true);
            }
        }
        Ok(())
    }

    /// The two bones of a joint, or None when the plugin leaves it out.
    fn ends(&mut self, e: Node) -> Res<Option<(usize, usize)>> {
        let (Some(a), Some(b)) = (e.attribute("bodyA"), e.attribute("bodyB")) else {
            return wrong(e, "names no bodyA or no bodyB");
        };
        let Some(a) = self.named(a) else {
            return Ok(None);
        };
        let Some(b) = self.named(b) else {
            return Ok(None);
        };
        let still = |i: usize| self.made[i].bone.body.kinematic != 0;
        if a == b || still(a) && still(b) {
            self.note(
                "joints of a bone with itself or between two that follow the skeleton are left out",
            );
            return Ok(None);
        }
        for i in [a, b] {
            if self.made[i].declared {
                continue;
            }
            let name = self.made[i].bone.name.clone();
            self.note(format!(
                "a joint hangs on {name}, which a shape made before any <bone> did: in the game its place depends on where \
                 the actor stands. Put the bones before the shapes"
            ));
        }
        Ok(Some((a, b)))
    }

    /// How much a joint grows: by the size of the end that moves.
    fn growth(&self, a: usize, b: usize) -> f32 {
        let (a, b) = (&self.made[a], &self.made[b]);
        let (wa, wb) = (a.bone.body.inv_mass, b.bone.body.inv_mass);
        (a.bone.touch.scale * wa + b.bone.touch.scale * wb) / (wa + wb)
    }

    fn generic(&mut self, e: Node) -> Res<Option<Tie>> {
        let Some((a, b)) = self.ends(e)? else {
            return Ok(None);
        };
        let mut g = self
            .generics
            .get(e.attribute("template").unwrap_or_default());
        self.read_generic(e, &mut g)?;
        let mut j = Joint::new(a, b);
        (j.frame_a, j.frame_b) = self.frames(a, b, g.frame);
        if g.swapped {
            (j.a, j.b) = (j.b, j.a);
            (j.frame_a, j.frame_b) = (j.frame_b, j.frame_a);
        }
        let by = self.growth(a, b);
        j.axes = g.axes;
        for (n, x) in j.axes.iter_mut().enumerate() {
            x.servo_target = x.equilibrium;
            if n < 3 {
                x.lower *= by;
                x.upper *= by;
                x.equilibrium *= by;
                x.stiffness *= by.powi(3);
            } else {
                x.lower = half_turn(x.lower);
                x.upper = half_turn(x.upper);
                x.servo_target = half_turn(x.servo_target);
                x.stiffness *= by.powi(5);
            }
        }
        Ok(Some(Tie::Generic(j)))
    }

    /// Where a joint sits on its two bodies.
    fn frames(&self, a: usize, b: usize, at: Where) -> (Frame, Frame) {
        let (ta, tb) = (self.made[a].seen, self.made[b].seen);
        let (fa, fb) = match at {
            Where::InA(f) => (f, tb.inverse().then(&ta.then(&f.into())).rigid()),
            Where::InB(f) => (ta.inverse().then(&tb.then(&f.into())).rigid(), f),
            Where::Between { move_by, turn_by } => {
                let between = Place::from(Frame {
                    pos: std::array::from_fn(|i| {
                        ta.at.pos[i] + (tb.at.pos[i] - ta.at.pos[i]) * move_by
                    }),
                    rot: between(ta.at.rot, tb.at.rot, turn_by),
                });
                (
                    ta.inverse().then(&between).rigid(),
                    tb.inverse().then(&between).rigid(),
                )
            }
        };
        let own = |i: usize, f: &Frame| {
            let mut f = self.made[i].out.then(f);
            f.pos = times(f.pos, self.made[i].bone.touch.scale);
            f
        };
        (own(a, &fa), own(b, &fb))
    }

    fn spring(&mut self, e: Node) -> Res<Option<Tie>> {
        let Some((a, b)) = self.ends(e)? else {
            return Ok(None);
        };
        let mut s = self
            .springs
            .get(e.attribute("template").unwrap_or_default());
        self.read_spring(e, &mut s)?;
        let (pa, pb) = (self.made[a].seen.at.pos, self.made[b].seen.at.pos);
        let far = length(std::array::from_fn(|i| pa[i] - pb[i]));
        // The distance has the actor's size in it already, and gets it once more: the plugin's own doing.
        let by = self.growth(a, b);
        let (shortest, longest) = (far * s.shortest * by, far * s.longest * by);
        Ok(Some(Tie::Spring(Spring {
            a: a as i32,
            b: b as i32,
            enabled: 1,
            corrective: s.corrective as i32,
            hard: s.hard as i32,
            rounds: if s.rounds > 0 { s.rounds.min(64) } else { -1 },
            shortest,
            longest,
            rest: shortest * s.rest + longest * (1.0 - s.rest),
            stiffness: s.stiffness * by.powi(3),
            damping: s.damping * by.powi(3),
        })))
    }

    fn cone(&mut self, e: Node) -> Res<Option<Tie>> {
        let Some((a, b)) = self.ends(e)? else {
            return Ok(None);
        };
        let mut i = self.cones.get(e.attribute("template").unwrap_or_default());
        self.read_cone(e, &mut i)?;
        let (frame_a, frame_b) = self.frames(a, b, i.frame);
        Ok(Some(Tie::Cone(Cone {
            a: a as i32,
            b: b as i32,
            enabled: 1,
            frame_a,
            frame_b,
            swing: i.swing,
            twist: i.twist,
            softness: i.softness,
            bias: i.bias,
            relaxation: i.relaxation,
            // Bullet's own; the file can't set it.
            damping: 0.01,
        })))
    }

    /// True when `e` was a joint or a joint's default.
    fn tie(&mut self, e: Node, into: &mut Vec<Tie>) -> Res<bool> {
        let (name, extends) = (
            e.attribute("name").unwrap_or_default(),
            e.attribute("extends").unwrap_or_default(),
        );
        match e.tag_name().name() {
            "generic-constraint" => into.extend(self.generic(e)?),
            "stiffspring-constraint" => into.extend(self.spring(e)?),
            "conetwist-constraint" => into.extend(self.cone(e)?),
            "generic-constraint-default" => {
                let mut g = self.generics.get(extends);
                self.read_generic(e, &mut g)?;
                self.generics.set(name, g);
            }
            "stiffspring-constraint-default" => {
                let mut s = self.springs.get(extends);
                self.read_spring(e, &mut s)?;
                self.springs.set(name, s);
            }
            "conetwist-constraint-default" => {
                let mut i = self.cones.get(extends);
                self.read_cone(e, &mut i)?;
                self.cones.set(name, i);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Every bone of the shape's skin gets a body.
    fn shape(&mut self, e: Node) -> Res<()> {
        let Some(name) = e.attribute("name") else {
            return wrong(e, "has no name");
        };
        let Some(shape) = self.part.shape(name) else {
            self.note(format!(
                "the mesh has no skinned shape {name}, so it is skipped: it belongs to another mesh that is worn with this \
                 one, or to another sex or race"
            ));
            return Ok(());
        };
        for n in &shape.nodes {
            if !self.at.contains_key(n) {
                self.make(*n, &self.bones.get(""), false);
            }
        }
        let triangles = e.tag_name().name() == "per-triangle-shape";
        let mut m = Mesh {
            name: name.into(),
            system: 0,
            shared: Shared::Public,
            disabled: false,
            disable_tag: String::new(),
            disable_priority: 0,
            margin: 1.0,
            penetration: 1.0,
            bones: vec![],
            points: vec![],
            triangles: None,
            tags: vec![],
            can_tags: vec![],
            no_tags: vec![],
            can_bones: vec![],
            no_bones: vec![],
            posed: false,
        };
        let mut least = vec![0.0; shape.nodes.len()];
        for c in e.children().filter(Node::is_element) {
            let word = || text(c).to_string();
            match c.tag_name().name() {
                "can-collide-with-bone" => {
                    m.can_bones.extend(self.named(text(c)).map(|b| b as i32))
                }
                "no-collide-with-bone" => m.no_bones.extend(self.named(text(c)).map(|b| b as i32)),
                "margin" => m.margin = float(c)?,
                "penetration" | "prenetration" if triangles => m.penetration = float(c)?,
                "shared" => {
                    m.shared = Shared::named(text(c)).unwrap_or_else(|| {
                        self.note(format!(
                            "{name}: shared is {:?}, which the plugin takes for public",
                            text(c)
                        ));
                        Shared::Public
                    })
                }
                "tag" => m.tags.push(word()),
                "can-collide-with-tag" => m.can_tags.push(word()),
                "no-collide-with-tag" => m.no_tags.push(word()),
                "disable-tag" => m.disable_tag = word(),
                "disable-priority" => m.disable_priority = int(c)?,
                "weight-threshold" => {
                    let bone = self.tree.find(self.part, attribute(c, "bone")?);
                    let v = float(c)?;
                    let of = shape
                        .nodes
                        .iter()
                        .zip(&mut least)
                        .filter(|(n, _)| Some(**n) == bone);
                    of.take(if triangles { usize::MAX } else { 1 })
                        .for_each(|(_, l)| *l = v);
                }
                _ => self.unknown(c),
            }
        }
        if let Ok(s) = &shape.touch {
            if self.meshes.len() == SHAPES {
                return Err(format!("it makes more than {SHAPES} collision shapes"));
            }
            let points: usize = self.meshes.iter().map(|m| m.points.len()).sum();
            if points + s.points.len() > POINTS {
                return Err(format!(
                    "its collision shapes have more than {POINTS} points"
                ));
            }
            let of = |m: &Mesh| m.triangles.as_ref().map_or(0, Vec::len);
            let all: usize = self.meshes.iter().map(of).sum();
            if triangles && all + s.triangles.len() > TRIANGLES {
                return Err(format!(
                    "its collision shapes have more than {TRIANGLES} triangles"
                ));
            }
        }
        match &shape.touch {
            Ok(s) => {
                (m.bones, m.points) = (s.bones.clone(), s.points.clone());
                m.triangles = triangles.then(|| s.triangles.clone());
                for ((b, n), least) in m.bones.iter_mut().zip(&shape.nodes).zip(least) {
                    (b.body, b.threshold) = (self.at[n] as i32, least);
                }
                self.meshes.push(m);
            }
            Err(why) => self.note(format!("{name} touches nothing here: {why}")),
        }
        Ok(())
    }
}

extern "C" {
    /// The plugin sorts with `std::sort`, which leaves equals in an order of its own.
    fn sm_order(depth: *const i32, count: i32, order: *mut i32);
}

/// The file's text, or why the plugin makes no physics from it.
fn decode(xml: &[u8]) -> Result<std::borrow::Cow<'_, str>, String> {
    if xml.starts_with(b"\xff\xfe") || xml.starts_with(b"\xfe\xff") {
        return Err(
            "it is saved as UTF-16. The plugin can load that, smp-sim can't: save it as UTF-8"
                .into(),
        );
    }
    let xml = xml.strip_prefix(b"\xef\xbb\xbf").unwrap_or(xml);
    let start = String::from_utf8_lossy(&xml[..xml.len().min(200)]);
    let declared = start
        .strip_prefix("<?xml")
        .and_then(|s| s.split_once("?>"))
        .and_then(|s| s.0.split_once("encoding"));
    let name = declared
        .and_then(|d| d.1.split(['"', '\'']).nth(1))
        .unwrap_or("utf-8")
        .to_ascii_lowercase();
    // The reader that writes patterns out takes every file as UTF-8, whatever it says.
    if name == "utf-8" || xml.windows(8).any(|w| w == b"<pattern") {
        return std::str::from_utf8(xml).map(Into::into).map_err(|e| {
            let line = 1 + xml[..e.valid_up_to()].iter().filter(|b| **b == b'\n').count();
            format!("line {line} has a letter that isn't UTF-8, so the plugin makes no physics from it. Save the file as UTF-8")
        });
    }
    // One byte a letter: only names and comments can come out wrong.
    if ["iso", "windows-", "latin"]
        .iter()
        .any(|p| name.starts_with(p))
    {
        return Ok(String::from_utf8_lossy(xml));
    }
    Err(format!(
        "it says that it is {name}, which it isn't or the plugin doesn't know, so there is no physics from it"
    ))
}

/// `scale`: the actor's size.
pub fn build(tree: &Tree, part: &Part, xml: &[u8], scale: f32) -> Result<System, String> {
    build_with(tree, part, xml, &[], scale)
}

/// With the patterns that the game has for all files.
pub fn build_with(
    tree: &Tree,
    part: &Part,
    xml: &[u8],
    patterns: &[Patterns],
    scale: f32,
) -> Result<System, String> {
    let system = made_from(tree, part, xml, patterns, scale)?;
    sound(tree, &system, scale)?;
    Ok(system)
}

/// Whether the system is of a size that is taken on; also one that is put together from several files.
fn counted(s: &System) -> Res<()> {
    let points = s.meshes.iter().map(|m| m.points.len()).sum();
    let of = |m: &Mesh| m.triangles.as_ref().map_or(0, Vec::len);
    for (n, most, what) in [
        (s.bones.len(), BONES, "bones"),
        (s.ties.len(), JOINTS, "joints"),
        (s.meshes.len(), SHAPES, "collision shapes"),
        (points, POINTS, "points in collision shapes"),
        (
            s.meshes.iter().map(of).sum(),
            TRIANGLES,
            "triangles in collision shapes",
        ),
    ] {
        if n > most {
            return Err(format!("it makes more than {most} {what}"));
        }
    }
    Ok(())
}

/// Whether the system is of a size that is taken on, and what goes into the C++ is a number: as it stands in the file,
/// and as it is put together there. Forces of the wind and what Bullet works out from these aren't looked at.
fn sound(tree: &Tree, s: &System, scale: f32) -> Res<()> {
    counted(s)?;
    const NO_NUMBER: &str = "gets a value that is no number or too large";
    let finite = |v: &[f32]| v.iter().all(|v| v.is_finite());
    // A turn of no length, or of one too large to square, is none: Bullet divides by it.
    let frame = |f: &Frame| finite(&f.pos) && f.rot.iter().map(|v| v * v).sum::<f32>().is_normal();
    for b in &s.bones {
        let (body, t) = (&b.body, &b.touch);
        let good = frame(&t.middle)
            // Where the body is: the node with the centre of mass.
            && frame(&tree.place(b.node, scale).rigid().then(&t.middle))
            && finite(&body.inv_inertia)
            && finite(&body.angular_factor)
            && finite(&[body.inv_mass, body.linear_damping, body.angular_damping])
            && finite(&[t.friction, t.restitution, t.rolling_friction, t.margin, t.scale])
            && finite(&[b.gravity, b.wind, b.twist])
            // The force of gravity is by the mass.
            && (body.kinematic != 0
                || body.inv_mass.is_normal()
                    && (crate::drive::GRAVITY * b.gravity / body.inv_mass).is_finite());
        if !good {
            return Err(format!("the bone {} {NO_NUMBER}", b.name));
        }
    }
    for t in &s.ties {
        let good = match t {
            Tie::Generic(j) => {
                let of = |a: &Axis| {
                    finite(&[
                        a.lower,
                        a.upper,
                        a.bounce,
                        a.stiffness,
                        a.damping,
                        a.equilibrium,
                    ]) && finite(&[a.stop_erp, a.stop_cfm, a.motor_erp, a.motor_cfm])
                        && finite(&[a.nh_stiffness, a.nh_damping, a.servo_target])
                        && finite(&[a.target_velocity, a.max_motor_force])
                };
                frame(&j.frame_a) && frame(&j.frame_b) && j.axes.iter().all(of)
            }
            Tie::Spring(p) => finite(&[p.shortest, p.longest, p.rest, p.stiffness, p.damping]),
            Tie::Cone(c) => {
                frame(&c.frame_a)
                    && frame(&c.frame_b)
                    && finite(&c.swing)
                    && finite(&[c.twist, c.softness, c.bias, c.relaxation, c.damping])
            }
        };
        if !good {
            let [a, b] = t.ends().map(|i| &s.bones[i].name);
            return Err(format!("the joint of {a} and {b} {NO_NUMBER}"));
        }
    }
    for m in &s.meshes {
        let good = finite(&[m.margin, m.penetration])
            && m.bones.iter().all(|b| {
                // The mesh's margin by the bone's, and the ball by the node's size.
                let t = &s.bones[b.body as usize].touch;
                let margin = t.scale * t.margin * m.margin;
                frame(&b.to_bone)
                    && finite(&b.centre)
                    && finite(&[b.scale, b.radius, b.threshold])
                    && finite(&[margin, margin * m.penetration, t.scale * b.radius])
            });
        if !good {
            return Err(format!("the collision shape {} {NO_NUMBER}", m.name));
        }
    }
    Ok(())
}

fn made_from(
    tree: &Tree,
    part: &Part,
    xml: &[u8],
    patterns: &[Patterns],
    scale: f32,
) -> Result<System, String> {
    let source = decode(xml)?;
    limits::xml(&source, XML_BYTES)?;
    let (written_out, told) = expand(&source, patterns)?;
    if let Some(text) = &written_out {
        let told = |e| format!("with its patterns written out: {e}");
        limits::xml(text, WRITTEN_BYTES).map_err(told)?;
    }
    let after = if written_out.is_some() {
        "with its patterns written out "
    } else {
        ""
    };
    let doc = Document::parse(written_out.as_deref().unwrap_or(&source))
        .map_err(|e| format!("{after}it is no clean XML: {e}. The plugin may still load it if the fault is after </system>"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "system" {
        return Err("it begins with no <system>, so the plugin makes no physics from it".into());
    }
    let mut m = Maker {
        tree,
        part,
        scale,
        made: vec![],
        at: HashMap::new(),
        bones: Defaults(HashMap::new()),
        generics: Defaults(HashMap::new()),
        springs: Defaults(HashMap::new()),
        cones: Defaults(HashMap::new()),
        meshes: vec![],
        notes: told.into_iter().map(|t| (t, 1)).collect(),
    };
    let (mut grouped, mut loose) = (vec![], vec![]);
    for e in root.children().filter(Node::is_element) {
        match e.tag_name().name() {
            "bone" => m.bone(e)?,
            "bone-default" => {
                let mut i = m.bones.get(e.attribute("extends").unwrap_or_default());
                m.read_bone(e, &mut i)?;
                m.bones.set(e.attribute("name").unwrap_or_default(), i);
            }
            "per-vertex-shape" | "per-triangle-shape" => m.shape(e)?,
            "shape" => {
                attribute(e, "name")?;
                collider(e)?;
            }
            "constraint-group" => {
                for c in e.children().filter(Node::is_element) {
                    if !m.tie(c, &mut grouped)? {
                        m.unknown(c);
                    }
                }
            }
            _ => {
                if !m.tie(e, &mut loose)? {
                    m.unknown(e);
                }
            }
        }
    }
    let depth: Vec<i32> = m
        .made
        .iter()
        .map(|b| tree.depth(b.bone.node) as i32)
        .collect();
    let mut order = vec![0; depth.len()];
    crate::needs_cpu();
    // SAFETY: both arrays have `depth.len()` numbers, and `sm_order` keeps neither.
    unsafe { sm_order(depth.as_ptr(), depth.len() as i32, order.as_mut_ptr()) }
    let mut new = vec![0; order.len()];
    order
        .iter()
        .enumerate()
        .for_each(|(to, from)| new[*from as usize] = to);
    let first = grouped.len();
    let ties: Vec<Tie> = [grouped, loose]
        .concat()
        .into_iter()
        .map(|t| t.between(|b| new[b]))
        .collect();
    let mut meshes = m.meshes;
    for m in &mut meshes {
        m.bodies().for_each(|b| *b = new[*b as usize] as i32);
    }
    settle(&mut meshes);
    Ok(System {
        meshes,
        bones: order
            .iter()
            .map(|i| m.made[*i as usize].bone.clone())
            .collect(),
        pieces: vec![Piece {
            name: String::new(),
            bones: 0..order.len(),
            ties: 0..ties.len(),
            grouped: first,
        }],
        ties,
        notes: m
            .notes
            .into_iter()
            .map(|(what, n)| {
                if n > 1 {
                    format!("{what} ({n} times)")
                } else {
                    what
                }
            })
            .collect(),
    })
}
