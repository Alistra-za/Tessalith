//! Bodies, joints and settings as plain data, and the world that steps them. Lengths are the game's units, angles
//! radians, rotations quaternions x y z w. The structs are laid out as in `cpp/shim.cpp`.
#![allow(
    clippy::undocumented_unsafe_blocks,
    reason = "one rule for all: `raw` is what `sm_new` gave and lives as long as its `World`, and each index and length is checked or counted from a slice right before the call"
)]
use crate::touch::{Arranged, Contact, Mesh, Point, SkinBone, Touch};
use std::ffi::{c_char, c_int, CString};
use std::ops::Range;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub pos: [f32; 3],
    pub rot: [f32; 4],
}

impl Default for Frame {
    fn default() -> Frame {
        Frame {
            pos: [0.0; 3],
            rot: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    /// 1 when it follows its node instead of the physics.
    pub kinematic: c_int,
    pub inv_mass: f32,
    pub inv_inertia: [f32; 3],
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub angular_factor: [f32; 3],
}

impl Default for Body {
    fn default() -> Body {
        Body {
            kinematic: 0,
            inv_mass: 1.0,
            inv_inertia: [1.0; 3],
            linear_damping: 0.0,
            angular_damping: 0.0,
            angular_factor: [1.0; 3],
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct State {
    pub at: Frame,
    pub lin: [f32; 3],
    pub ang: [f32; 3],
    /// What a kinematic body moves by.
    pub ilin: [f32; 3],
    pub iang: [f32; 3],
    /// Of the coming step, with gravity and wind in it.
    pub force: [f32; 3],
    pub torque: [f32; 3],
}

/// One of a joint's six axes: three along, three around. A lower limit above the upper one is no limit.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    pub lower: f32,
    pub upper: f32,
    pub bounce: f32,
    pub stop_erp: f32,
    pub stop_cfm: f32,
    pub motor_erp: f32,
    pub motor_cfm: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub equilibrium: f32,
    /// Stored as the plugin stores them. Neither its solver nor ours reads them: see README, "Springs".
    pub nh_stiffness: f32,
    pub nh_damping: f32,
    pub servo_target: f32,
    pub target_velocity: f32,
    pub max_motor_force: f32,
    pub spring: c_int,
    pub stiffness_limited: c_int,
    pub damping_limited: c_int,
    pub motor: c_int,
    pub servo: c_int,
}

impl Default for Axis {
    fn default() -> Axis {
        Axis {
            lower: 1.0,
            upper: -1.0,
            bounce: 0.0,
            stop_erp: 0.2,
            stop_cfm: 0.0,
            motor_erp: 0.9,
            motor_cfm: 0.0,
            stiffness: 0.0,
            damping: 0.0,
            equilibrium: 0.0,
            nh_stiffness: 0.0,
            nh_damping: 0.0,
            servo_target: 0.0,
            target_velocity: 0.0,
            max_motor_force: 0.0,
            spring: 1,
            stiffness_limited: 1,
            damping_limited: 1,
            motor: 0,
            servo: 0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Joint {
    pub a: c_int,
    pub b: c_int,
    pub enabled: c_int,
    pub frame_a: Frame,
    pub frame_b: Frame,
    pub axes: [Axis; 6],
}

impl Joint {
    pub fn new(a: usize, b: usize) -> Joint {
        Joint {
            a: a as c_int,
            b: b as c_int,
            enabled: 1,
            frame_a: Frame::default(),
            frame_b: Frame::default(),
            axes: [Axis::default(); 6],
        }
    }
}

/// A rod between two bones' nodes that gives between two lengths.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub a: c_int,
    pub b: c_int,
    pub enabled: c_int,
    pub shortest: f32,
    pub longest: f32,
    pub rest: f32,
    pub stiffness: f32,
    pub damping: f32,
    /// `limit-mode`: turns the push at a limit around, or shortens the spring after each frame when it is too long.
    pub corrective: c_int,
    pub hard: c_int,
    /// Of the solver, for it and what is in its batch. 0 or less: the world's.
    pub rounds: c_int,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cone {
    pub a: c_int,
    pub b: c_int,
    pub enabled: c_int,
    pub frame_a: Frame,
    pub frame_b: Frame,
    pub swing: [f32; 2],
    pub twist: f32,
    pub softness: f32,
    pub bias: f32,
    pub relaxation: f32,
    pub damping: f32,
}

/// A joint of any kind.
#[allow(
    clippy::large_enum_variant,
    reason = "a piece has a few hundred of them, and most are the large one"
)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tie {
    Generic(Joint),
    Spring(Spring),
    Cone(Cone),
}

impl Tie {
    fn parts(&mut self) -> (&mut c_int, &mut c_int, &mut c_int) {
        match self {
            Tie::Generic(j) => (&mut j.a, &mut j.b, &mut j.enabled),
            Tie::Spring(s) => (&mut s.a, &mut s.b, &mut s.enabled),
            Tie::Cone(c) => (&mut c.a, &mut c.b, &mut c.enabled),
        }
    }

    /// Its two bodies.
    pub fn ends(mut self) -> [usize; 2] {
        let (a, b, _) = self.parts();
        [*a as usize, *b as usize]
    }

    /// The same between other bodies.
    pub fn between(mut self, body: impl Fn(usize) -> usize) -> Tie {
        let [x, y] = self.ends();
        let (a, b, _) = self.parts();
        (*a, *b) = (body(x) as c_int, body(y) as c_int);
        self
    }

    pub fn off(mut self) -> Tie {
        *self.parts().2 = 0;
        self
    }

    /// Where it sits on its bodies. A spring has none.
    pub fn frames(&mut self) -> Vec<&mut Frame> {
        match self {
            Tie::Generic(j) => vec![&mut j.frame_a, &mut j.frame_b],
            Tie::Cone(c) => vec![&mut c.frame_a, &mut c.frame_b],
            Tie::Spring(_) => vec![],
        }
    }
}

/// The defaults are the plugin's (`hdtSkyrimPhysicsWorld.cpp`, constructor) with its shipped configuration.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Solver {
    pub iterations: c_int,
    pub split_impulse: c_int,
    pub mode: c_int,
    pub tau: f32,
    pub damping: f32,
    pub friction: f32,
    pub restitution: f32,
    pub erp: f32,
    pub erp2: f32,
    pub global_cfm: f32,
    pub warmstarting: f32,
    pub linear_slop: f32,
    pub max_error_reduction: f32,
    pub sor: f32,
    pub split_impulse_turn_erp: f32,
    pub residual_threshold: f32,
    pub split_threshold: f32,
    pub restitution_velocity_threshold: f32,
}

impl Default for Solver {
    fn default() -> Solver {
        Solver {
            iterations: 16,
            split_impulse: 1,
            mode: 256,
            tau: 0.6,
            damping: 1.0,
            friction: 0.0,
            restitution: 0.0,
            erp: 0.2,
            erp2: 0.15,
            global_cfm: 0.001,
            warmstarting: 0.85,
            linear_slop: 0.0,
            max_error_reduction: 20.0,
            sor: 1.0,
            split_impulse_turn_erp: 0.1,
            residual_threshold: 0.0001,
            split_threshold: -0.01,
            restitution_velocity_threshold: 0.2,
        }
    }
}

#[repr(C)]
struct Raw([u8; 0]);

#[repr(C)]
struct RawMesh {
    system: c_int,
    shared: c_int,
    disabled: c_int,
    per_triangle: c_int,
    posed: c_int,
    margin: f32,
    penetration: f32,
    bones: c_int,
    points: c_int,
    triangles: c_int,
    can_bones: c_int,
    no_bones: c_int,
    bone: *const SkinBone,
    point: *const Point,
    triangle: *const [u32; 3],
    can_bone: *const c_int,
    no_bone: *const c_int,
    tags: *const c_char,
    can_tags: *const c_char,
    no_tags: *const c_char,
}

extern "C" {
    fn sm_new() -> *mut Raw;
    fn sm_free(w: *mut Raw);
    fn sm_set_solver(w: *mut Raw, s: *const Solver);
    fn sm_add_body(w: *mut Raw, s: *const Body);
    fn sm_set_body(w: *mut Raw, at: c_int, s: *const Body);
    fn sm_add_joint(w: *mut Raw, s: *const Joint);
    fn sm_set_joint(w: *mut Raw, at: c_int, s: *const Joint);
    fn sm_add_spring(w: *mut Raw, s: *const Spring);
    fn sm_set_spring(w: *mut Raw, at: c_int, s: *const Spring);
    fn sm_add_cone(w: *mut Raw, s: *const Cone);
    fn sm_set_cone(w: *mut Raw, at: c_int, s: *const Cone);
    fn sm_get_memory(w: *const Raw, out: *mut f32);
    fn sm_set_memory(w: *mut Raw, memory: *const f32);
    fn sm_limit_springs(w: *mut Raw, first: c_int, loose: c_int, end: c_int);
    fn sm_set_touch(w: *mut Raw, at: c_int, s: *const Touch);
    fn sm_add_mesh(w: *mut Raw, s: *const RawMesh);
    fn sm_disable_mesh(w: *mut Raw, at: c_int, disabled: c_int);
    fn sm_can_touch(w: *mut Raw, a: c_int, b: c_int) -> c_int;
    fn sm_get_mesh(
        w: *const Raw,
        at: c_int,
        size: *mut c_int,
        points: *mut Point,
        triangles: *mut [u32; 3],
        touching: *mut u32,
        triangle_groups: *mut [u32; 3],
        point_groups: *mut [u32; 3],
    );
    fn sm_get_places(w: *const Raw, at: c_int, out: *mut [f32; 4]);
    fn sm_set_places(w: *mut Raw, at: c_int, places: *const [f32; 4]);
    fn sm_give_contacts(w: *mut Raw, c: *const Contact, count: c_int);
    fn sm_find_contacts(w: *mut Raw);
    fn sm_count_contacts(w: *const Raw) -> c_int;
    fn sm_get_contacts(w: *const Raw, out: *mut Contact);
    fn sm_set_state(w: *mut Raw, at: c_int, s: *const State);
    fn sm_set_force(w: *mut Raw, at: c_int, force: *const f32, torque: *const f32);
    fn sm_blow(w: *mut Raw, wind: *const f32, time: f32, factor: *const f32, twist: *const f32);
    fn sm_get_state(w: *const Raw, at: c_int, s: *mut State);
    fn sm_recentre(w: *mut Raw, was: *const f32, now: *const f32);
    fn sm_follow(w: *mut Raw, at: c_int, pos: *const f32, rot: *const f32, time: f32);
    fn sm_step(w: *mut Raw, dt: f32);
}

/// Bullet's world. It stays on the thread that made it: Bullet keeps a task scheduler for the whole process.
pub struct World {
    raw: *mut Raw,
    bodies: usize,
    ties: Vec<std::mem::Discriminant<Tie>>,
    /// How many points each mesh has.
    meshes: Vec<usize>,
}

impl Drop for World {
    fn drop(&mut self) {
        unsafe { sm_free(self.raw) }
    }
}

impl World {
    /// Joints are solved in the order they stand here.
    pub fn new(solver: &Solver, bodies: &[Body], joints: &[Joint]) -> World {
        let ties: Vec<Tie> = joints.iter().copied().map(Tie::Generic).collect();
        World::with(solver, bodies, &ties, &[], &[])
    }

    /// `touch`: by body, or empty for the usual.
    pub fn with(
        solver: &Solver,
        bodies: &[Body],
        ties: &[Tie],
        touch: &[Touch],
        meshes: &[Mesh],
    ) -> World {
        assert!(
            crate::runs_here(),
            "physics needs a processor with AVX2 and FMA"
        );
        let mut w = World {
            raw: unsafe { sm_new() },
            bodies: bodies.len(),
            ties: ties.iter().map(std::mem::discriminant).collect(),
            meshes: vec![],
        };
        for b in bodies {
            unsafe { sm_add_body(w.raw, b) }
        }
        for (i, t) in touch.iter().enumerate() {
            unsafe { sm_set_touch(w.raw, w.body(i), t) }
        }
        for m in meshes {
            w.add(m);
        }
        for t in ties {
            let [a, b] = t.ends();
            assert!(a.max(b) < w.bodies, "a joint names a body that isn't there");
            match t {
                Tie::Generic(j) => unsafe { sm_add_joint(w.raw, j) },
                Tie::Spring(s) => unsafe { sm_add_spring(w.raw, s) },
                Tie::Cone(c) => unsafe { sm_add_cone(w.raw, c) },
            }
        }
        unsafe { sm_set_solver(w.raw, solver) }
        w
    }

    fn add(&mut self, m: &Mesh) {
        let bones = m
            .bones
            .iter()
            .map(|b| b.body)
            .chain(m.can_bones.iter().chain(&m.no_bones).copied());
        bones.for_each(|b| {
            assert!(
                usize::try_from(b).is_ok_and(|b| b < self.bodies),
                "{} names a body that isn't there",
                m.name
            )
        });
        let known = |p: &Point| p.bones.iter().all(|b| (*b as usize) < m.bones.len());
        assert!(
            m.points.iter().all(known),
            "a point of {} names a bone it hasn't",
            m.name
        );
        let triangles = m.triangles.as_deref().unwrap_or_default();
        let last = m.points.len() as u32;
        assert!(
            triangles.as_flattened().iter().all(|p| *p < last),
            "a triangle of {} names a point that isn't there",
            m.name
        );
        let words = |w: &[String]| {
            CString::new(w.iter().map(|w| format!("{w}\x01")).collect::<String>())
                .unwrap_or_default()
        };
        let (tags, can_tags, no_tags) = (words(&m.tags), words(&m.can_tags), words(&m.no_tags));
        let raw = RawMesh {
            system: m.system as c_int,
            shared: m.shared as c_int,
            disabled: m.disabled as c_int,
            per_triangle: m.triangles.is_some() as c_int,
            posed: m.posed as c_int,
            margin: m.margin,
            penetration: m.penetration,
            bones: m.bones.len() as c_int,
            points: m.points.len() as c_int,
            triangles: triangles.len() as c_int,
            can_bones: m.can_bones.len() as c_int,
            no_bones: m.no_bones.len() as c_int,
            bone: m.bones.as_ptr(),
            point: m.points.as_ptr(),
            triangle: triangles.as_ptr(),
            can_bone: m.can_bones.as_ptr(),
            no_bone: m.no_bones.as_ptr(),
            tags: tags.as_ptr(),
            can_tags: can_tags.as_ptr(),
            no_tags: no_tags.as_ptr(),
        };
        unsafe { sm_add_mesh(self.raw, &raw) }
        // Points that nothing touches are dropped.
        let size = self.size(self.meshes.len());
        self.meshes.push(size[0]);
    }

    fn size(&self, mesh: usize) -> [usize; 5] {
        let mut size = [0; 5];
        use std::ptr::null_mut;
        let at = mesh as c_int;
        unsafe {
            sm_get_mesh(
                self.raw,
                at,
                size.as_mut_ptr(),
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        }
        size.map(|n| n as usize)
    }

    pub fn arranged(&self, mesh: usize) -> Arranged {
        assert!(mesh < self.meshes.len(), "no mesh {mesh}");
        let mut n = self.size(mesh);
        let mut a = Arranged {
            points: vec![Point::default(); n[0]],
            triangles: vec![[0; 3]; n[1]],
            touching: vec![0; n[2]],
            triangle_groups: vec![[0; 3]; n[3]],
            point_groups: vec![[0; 3]; n[4]],
        };
        let mut size = n.map(|n| n as c_int);
        let (p, t, v) = (
            a.points.as_mut_ptr(),
            a.triangles.as_mut_ptr(),
            a.touching.as_mut_ptr(),
        );
        let (tg, pg) = (a.triangle_groups.as_mut_ptr(), a.point_groups.as_mut_ptr());
        unsafe { sm_get_mesh(self.raw, mesh as c_int, size.as_mut_ptr(), p, t, v, tg, pg) }
        n = size.map(|n| n as usize);
        debug_assert_eq!(n[0], a.points.len());
        a
    }

    pub fn disable(&mut self, mesh: usize, disabled: bool) {
        assert!(mesh < self.meshes.len(), "no mesh {mesh}");
        unsafe { sm_disable_mesh(self.raw, mesh as c_int, disabled as c_int) }
    }

    /// Whether tags, `shared` and the like let two meshes touch.
    pub fn can_touch(&mut self, a: usize, b: usize) -> bool {
        assert!(a.max(b) < self.meshes.len(), "no mesh {}", a.max(b));
        unsafe { sm_can_touch(self.raw, a as c_int, b as c_int) != 0 }
    }

    /// Where the last step had the mesh's points, each with its margin's factor.
    pub fn places(&self, mesh: usize) -> Vec<[f32; 4]> {
        let mut out = vec![[0.0; 4]; self.meshes[mesh]];
        unsafe { sm_get_places(self.raw, mesh as c_int, out.as_mut_ptr()) }
        out
    }

    /// For a mesh that is `posed`.
    pub fn pose(&mut self, mesh: usize, places: &[[f32; 4]]) {
        assert_eq!(
            places.len(),
            self.meshes[mesh],
            "mesh {mesh} has another number of points"
        );
        unsafe { sm_set_places(self.raw, mesh as c_int, places.as_ptr()) }
    }

    /// The coming step takes these instead of looking for its own.
    pub fn give_contacts(&mut self, c: &[Contact]) {
        c.iter()
            .for_each(|c| assert!(self.body(c.a as usize) != self.body(c.b as usize)));
        unsafe { sm_give_contacts(self.raw, c.as_ptr(), c.len() as c_int) }
    }

    pub fn find_contacts(&mut self) {
        unsafe { sm_find_contacts(self.raw) }
    }

    /// Of the last step.
    pub fn contacts(&self) -> Vec<Contact> {
        let mut out = vec![Contact::default(); unsafe { sm_count_contacts(self.raw) } as usize];
        unsafe { sm_get_contacts(self.raw, out.as_mut_ptr()) }
        out
    }

    fn body(&self, i: usize) -> c_int {
        assert!(i < self.bodies, "no body {i}");
        i as c_int
    }

    pub fn set_solver(&mut self, s: &Solver) {
        unsafe { sm_set_solver(self.raw, s) }
    }

    pub fn set_body(&mut self, i: usize, b: &Body) {
        unsafe { sm_set_body(self.raw, self.body(i), b) }
    }

    pub fn set_touch(&mut self, i: usize, t: &Touch) {
        unsafe { sm_set_touch(self.raw, self.body(i), t) }
    }

    /// Its kind and its two bodies stay those it was made with.
    pub fn set_tie(&mut self, i: usize, t: &Tie) {
        assert!(
            self.ties[i] == std::mem::discriminant(t),
            "joint {i} is of another kind"
        );
        match t {
            Tie::Generic(j) => unsafe { sm_set_joint(self.raw, i as c_int, j) },
            Tie::Spring(s) => unsafe { sm_set_spring(self.raw, i as c_int, s) },
            Tie::Cone(c) => unsafe { sm_set_cone(self.raw, i as c_int, c) },
        }
    }

    /// By joint: how far a stiff spring was from its rest in the step before, which its force depends on.
    pub fn memory(&self) -> Vec<f32> {
        let mut out = vec![0.0; self.ties.len()];
        unsafe { sm_get_memory(self.raw, out.as_mut_ptr()) }
        out
    }

    pub fn remember(&mut self, memory: &[f32]) {
        assert_eq!(memory.len(), self.ties.len());
        unsafe { sm_set_memory(self.raw, memory.as_ptr()) }
    }

    /// Pulls bones back whose spring has `limit-mode` hard and is too long, as the plugin does after each frame.
    /// `grouped`: how many of the joints come from a `constraint-group`; they stand first.
    pub fn limit_springs(&mut self, grouped: usize) {
        self.limit_springs_of(0..self.ties.len(), grouped);
    }

    /// The same for the joints of one physics file: the plugin takes each file by itself.
    pub fn limit_springs_of(&mut self, ties: Range<usize>, grouped: usize) {
        assert!(ties.end <= self.ties.len() && grouped <= ties.len());
        let [first, loose, end] = [ties.start, ties.start + grouped, ties.end].map(|n| n as c_int);
        unsafe { sm_limit_springs(self.raw, first, loose, end) }
    }

    /// Place, speeds and force.
    pub fn set_state(&mut self, i: usize, s: &State) {
        unsafe { sm_set_state(self.raw, self.body(i), s) }
        self.set_force(i, s.force, s.torque);
    }

    /// The whole force of the coming step. Bullet keeps it until it is set again.
    pub fn set_force(&mut self, i: usize, force: [f32; 3], torque: [f32; 3]) {
        unsafe { sm_set_force(self.raw, self.body(i), force.as_ptr(), torque.as_ptr()) }
    }

    /// The plugin's wind, on top of the forces that are set. `time`: for how long it has blown, this frame included.
    /// `factor` and `twist`: by body.
    pub fn blow(&mut self, wind: [f32; 3], time: f32, factor: &[f32], twist: &[f32]) {
        assert!(factor.len() == self.bodies && twist.len() == self.bodies);
        unsafe {
            sm_blow(
                self.raw,
                wind.as_ptr(),
                time,
                factor.as_ptr(),
                twist.as_ptr(),
            )
        }
    }

    pub fn state(&self, i: usize) -> State {
        let mut s = State::default();
        unsafe { sm_get_state(self.raw, self.body(i), &mut s) }
        s
    }

    /// Counts places from `now` instead of `was`, with the plugin's own rounding.
    pub fn recentre(&mut self, was: [f32; 3], now: [f32; 3]) {
        unsafe { sm_recentre(self.raw, was.as_ptr(), now.as_ptr()) }
    }

    /// Speeds that take a bone that follows the skeleton to `to` in `time` seconds.
    pub fn follow(&mut self, i: usize, to: &Frame, time: f32) {
        unsafe {
            sm_follow(
                self.raw,
                self.body(i),
                to.pos.as_ptr(),
                to.rot.as_ptr(),
                time,
            )
        }
    }

    pub fn step(&mut self, dt: f32) {
        unsafe { sm_step(self.raw, dt) }
    }
}
