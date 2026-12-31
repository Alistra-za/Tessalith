//! Nodes that move (Note KU): the tracks of a clip, or of the controllers that run by themselves, and where every node
//! is at a time. Pure. Materials are `anim`'s, particles `render3d`'s.
use crate::anim::{at_or_before, ctrl_time, cycle_end, sample_f32, sample_vec3, CONVERT_NAME};
use crate::clips::read_palette;
use crate::ctrl::{body, read_ctrl, read_manager, CtrlBlock, Sequence, BASE_LEN};
use crate::geom::av::{read_av_head, AvHead};
use crate::geom::skin_partition::block_cursor;
use crate::graph::{Mat3x4, NodeGraph, MAX_DEPTH};
use crate::header::Header;
use crate::keys::{
    read_data, read_transform, read_transform_interp, Key, KeyData, KeyGroup, KeyType, Rotation,
    TransformInterp, TransformKeys,
};
use crate::model::NifModel;
use crate::schema::{is_a, links};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::iter::successors;
use std::sync::Arc;

/// When a track runs, as [`ctrl_time`] takes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    pub flags: u16,
    pub freq: f32,
    pub phase: f32,
    pub start: f32,
    pub stop: f32,
}

impl Timing {
    fn at(&self, t: f32) -> f32 {
        ctrl_time(t, self.freq, self.phase, self.start, self.stop, self.flags)
    }

    /// 0 when a time is no number.
    fn end(&self) -> f32 {
        let end = cycle_end(self.freq, self.phase, self.start, self.stop, self.flags);
        Some(end).filter(|e| e.is_finite()).unwrap_or(0.0)
    }
}

/// Moves a node, or a shape: mods have such tracks.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeTrack {
    pub node: u32,
    pub timing: Timing,
    /// What the channels without keys hold.
    pub own: TransformInterp,
    pub keys: Option<Arc<TransformKeys>>,
    /// The node's own transform.
    rest: AvHead,
}

/// Shows and hides a node with all below it, a shape or a particle system.
#[derive(Debug, Clone, PartialEq)]
pub struct VisTrack {
    pub target: u32,
    pub timing: Timing,
    value: Option<bool>,
    keys: Option<Arc<KeyData>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Motion {
    /// The range to show, in seconds.
    pub start: f32,
    pub stop: f32,
    pub tracks: Vec<NodeTrack>,
    pub visible: Vec<VisTrack>,
    /// What isn't shown, one line each.
    pub left_out: Vec<String>,
}

/// Where everything is at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Pose {
    pub graph: NodeGraph,
    pub hidden: BTreeSet<u32>,
}

impl Pose {
    /// Whether the block or a node above it is hidden.
    pub fn hides(&self, block: u32) -> bool {
        up(&self.graph, block).any(|b| self.hidden.contains(&b))
    }
}

/// The block and what is above it.
fn up(g: &NodeGraph, block: u32) -> impl Iterator<Item = u32> + '_ {
    successors(Some(block), |b| g.parent.get(b).copied()).take(MAX_DEPTH + 1)
}

impl Motion {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.visible.is_empty()
    }

    /// `rest` with every track applied at `t`, in order: a later track of the same node wins.
    pub fn pose(&self, rest: &NodeGraph, t: f32) -> Pose {
        let mut graph = rest.clone();
        for tr in &self.tracks {
            if let Some(m) = tr.place(tr.timing.at(t)) {
                graph.local.insert(tr.node, m);
            }
        }
        let mut hidden: BTreeSet<u32> = rest.hidden.iter().copied().collect();
        for tr in &self.visible {
            match tr.shown(tr.timing.at(t)) {
                Some(true) => hidden.remove(&tr.target),
                Some(false) => hidden.insert(tr.target),
                None => false,
            };
        }
        Pose { graph, hidden }
    }
}

impl NodeTrack {
    /// None when it gives no finite place: the node keeps its own.
    fn place(&self, t: f32) -> Option<Mat3x4> {
        let k = self.keys.as_deref();
        let held3 = |v: [f32; 3]| v.iter().all(|x| held(*x)).then_some(v);
        let at = k.and_then(|k| sample_vec3(&k.translation, t));
        let at = at.or_else(|| held3(self.own.translation));
        let size = k.and_then(|k| sample_f32(&k.scale, t));
        let size = size.or_else(|| Some(self.own.scale).filter(|v| held(*v)));
        let turn = k.and_then(|k| turn(&k.rotation, t));
        let q = self.own.rotation;
        let turn = turn.or_else(|| q.iter().all(|x| held(*x)).then(|| matrix(q)).flatten());
        let rest = &self.rest;
        let (r, s) = (turn.unwrap_or(rest.rotation), size.unwrap_or(rest.scale));
        let m = [0, 1, 2].map(|i| {
            let at = at.map_or(rest.transform[i][3], |v| v[i]);
            [r[3 * i] * s, r[3 * i + 1] * s, r[3 * i + 2] * s, at]
        });
        m.as_flattened().iter().all(|v| v.is_finite()).then_some(m)
    }
}

impl VisTrack {
    /// Steps at each key, whatever its type says.
    fn shown(&self, t: f32) -> Option<bool> {
        let Some(KeyData::Bool(g)) = self.keys.as_deref() else {
            return self.value;
        };
        let last = at_or_before(&g.keys, t).unwrap_or(0);
        let key = g.keys.get(last);
        key.map_or(self.value, |k| Some(k.value != 0))
    }
}

/// -FLT_MAX marks a channel that the clip leaves alone; mods have other numbers no place can have.
fn held(v: f32) -> bool {
    v.abs() < 1e15
}

type Turn = [f32; 9];

fn turn(r: &Rotation, t: f32) -> Option<Turn> {
    match r {
        Rotation::None => None,
        Rotation::Quat(g) => quaternion(g, t),
        // An axis without keys is 0.
        Rotation::Xyz(axes) => {
            let [x, y, z] = [0, 1, 2].map(|i| sample_f32(&axes[i], t).unwrap_or(0.0));
            Some(euler(x, y, z))
        }
    }
}

/// X first, then Y, then Z: Rz * Ry * Rx, in radians.
fn euler(x: f32, y: f32, z: f32) -> Turn {
    let ((sx, cx), (sy, cy), (sz, cz)) = (x.sin_cos(), y.sin_cos(), z.sin_cos());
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
}

/// Of `w x y z`; None without a length.
pub(crate) fn matrix(q: [f32; 4]) -> Option<Turn> {
    let long = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    let [w, x, y, z] = q.map(|v| v / long);
    (long > 1e-6 && long.is_finite()).then_some([
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y - w * z),
        2.0 * (x * z + w * y),
        2.0 * (x * y + w * z),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z - w * x),
        2.0 * (x * z - w * y),
        2.0 * (y * z + w * x),
        1.0 - 2.0 * (x * x + y * y),
    ])
}

/// The short way from key to key, evenly; a constant key holds until the next one.
fn quaternion(g: &KeyGroup<[f32; 4]>, t: f32) -> Option<Turn> {
    let (first, last) = (g.keys.first()?, g.keys.last()?);
    let i = at_or_before(&g.keys, t);
    let (a, b) = match i.map(|i| (&g.keys[i], g.keys.get(i + 1))) {
        None => (first, None),
        Some((_, None)) => (last, None),
        Some((a, b)) => (a, b),
    };
    let still = g.key_type == Some(KeyType::Const as u32);
    let Some(b) = b.filter(|b| !still && b.time > a.time) else {
        return matrix(a.value);
    };
    let x = (t - a.time) / (b.time - a.time);
    let dot: f32 = a.value.iter().zip(b.value).map(|(a, b)| a * b).sum();
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    let angle = dot.abs().min(1.0).acos();
    let (p, q) = match angle.sin() {
        s if s > 1e-3 => (((1.0 - x) * angle).sin() / s, (x * angle).sin() / s),
        _ => (1.0 - x, x),
    };
    matrix([0, 1, 2, 3].map(|c| a.value[c] * p + b.value[c] * q * sign))
}

/// Keys, and the names of the channels left out.
type Kept = (Arc<TransformKeys>, Vec<&'static str>);

type Shown = (Option<bool>, i32, Option<Arc<KeyData>>);

/// The key data that was read, by block: a small file can name a large one from many places.
#[derive(Default)]
struct Read {
    transforms: HashMap<i32, Option<Kept>>,
    bools: HashMap<i32, Option<Arc<KeyData>>>,
}

struct File<'a> {
    h: &'a Header,
    b: &'a [u8],
    m: &'a NifModel,
    /// Every node, shape and particle system by its name: the one a palette names, else the first of two.
    names: HashMap<Cow<'a, [u8]>, u32>,
    /// With several managers, the palette block of each.
    own: HashMap<i32, usize>,
    /// What each of those palettes names, which goes before `names`: by block, as managers share one.
    palettes: HashMap<usize, HashMap<Vec<u8>, u32>>,
    read: Read,
    out: Motion,
    left: BTreeSet<String>,
}

fn at_i32(h: &Header, b: &[u8], block: usize, at: usize) -> Option<i32> {
    let d = body(h, b, block).ok()?.get(at..at + 4)?;
    Some(i32::from_le_bytes(d.try_into().ok()?))
}

/// The nodes and shapes that the palette in block `i` names.
fn palette_names<'h>(
    h: &'h Header,
    b: &[u8],
    i: usize,
) -> impl Iterator<Item = (Vec<u8>, u32)> + use<'h> {
    let names = read_palette(h, b, i).map_or(vec![], |p| p.1);
    names.into_iter().filter_map(|(name, to)| {
        let to = usize::try_from(to).ok();
        let to = to.filter(|t| *t < h.sizes.len() && is_a(h.kind(*t), "NiAVObject"))?;
        Some((name, to as u32))
    })
}

impl<'a> File<'a> {
    fn new(h: &'a Header, b: &'a [u8], m: &'a NifModel) -> Self {
        let mut names = HashMap::new();
        let palettes = (0..h.sizes.len()).filter(|i| h.kind(*i) == b"NiDefaultAVObjectPalette");
        for (name, to) in palettes.flat_map(|i| palette_names(h, b, i)) {
            names.entry(name.into()).or_insert(to);
        }
        let managers = (0..h.sizes.len()).filter(|i| h.kind(*i) == b"NiControllerManager");
        let managers: Vec<usize> = managers.collect();
        let mut own = HashMap::new();
        let mut of = HashMap::new();
        // One manager: as the file's names have it.
        for &i in managers.iter().filter(|_| managers.len() > 1) {
            let palette = read_manager(h, b, i).ok().map(|g| g.palette);
            let Some(palette) = palette.and_then(|p| usize::try_from(p).ok()) else {
                continue;
            };
            of.entry(palette).or_insert_with(|| {
                let mut named = HashMap::new();
                for (name, to) in palette_names(h, b, palette) {
                    named.entry(name).or_insert(to);
                }
                named
            });
            own.insert(i as i32, palette);
        }
        for i in (0..h.sizes.len()).filter(|i| is_a(h.kind(*i), "NiAVObject")) {
            let name = at_i32(h, b, i, 0).and_then(|n| h.string(n));
            if let Some(n) = name.filter(|n| !n.is_empty()) {
                names.entry(n.into()).or_insert(i as u32);
            }
        }
        File {
            h,
            b,
            m,
            names,
            own,
            palettes: of,
            read: Read::default(),
            out: Motion::default(),
            left: BTreeSet::new(),
        }
    }

    /// The node that a track of `manager` means by `name`.
    fn named(&self, manager: i32, name: &[u8]) -> Option<u32> {
        let palette = self.own.get(&manager).and_then(|p| self.palettes.get(p));
        let own = palette.and_then(|p| p.get(name));
        own.or_else(|| self.names.get(name)).copied()
    }

    fn kind(&self, block: i32) -> Option<&'a [u8]> {
        let i = usize::try_from(block).ok()?;
        (i < self.h.sizes.len()).then(|| self.h.kind(i))
    }

    fn label(&self, block: u32) -> String {
        let name = at_i32(self.h, self.b, block as usize, 0).and_then(|n| self.h.string(n));
        match name {
            Some(n) => crate::text::label(&String::from_utf8_lossy(n)).into_owned(),
            None => format!("block {block}"),
        }
    }

    fn leave(&mut self, line: String) {
        self.left.insert(line);
    }

    fn head(&self, block: u32) -> Option<AvHead> {
        let mut c = block_cursor(self.h, self.b, block as usize).ok()?;
        read_av_head(&mut c).ok()
    }

    /// The keys of a data block without the channels that hold a number that is none, and which those are.
    fn transform(&mut self, data: i32) -> Option<Kept> {
        let (h, b) = (self.h, self.b);
        let read = || {
            let mut k = read_transform(h, b, usize::try_from(data).ok()?).ok()?;
            let mut bad = vec![];
            let turns = match &k.rotation {
                Rotation::None => true,
                Rotation::Quat(g) => fine(g, |v| v),
                Rotation::Xyz(g) => g.iter().all(|g| fine(g, std::slice::from_ref)),
            };
            if !turns {
                bad.push("rotation");
                k.rotation = Rotation::None;
            }
            if !fine(&k.translation, |v| v) {
                bad.push("translation");
                k.translation.keys.clear();
            }
            if !fine(&k.scale, std::slice::from_ref) {
                bad.push("scale");
                k.scale.keys.clear();
            }
            Some((Arc::new(k), bad))
        };
        self.read
            .transforms
            .entry(data)
            .or_insert_with(read)
            .clone()
    }

    /// Tries interpolator `interp` as one that moves `node`.
    fn moves(&mut self, interp: i32, node: u32, timing: Timing) {
        let Some(kind) = self.kind(interp) else {
            return;
        };
        let what = match kind {
            b"NiTransformInterpolator" => "",
            b"NiPathInterpolator" => "follows a path",
            b"NiLookAtInterpolator" => "turns to another one",
            _ => "is moved by a spline or a blend",
        };
        let name = self.label(node);
        if !what.is_empty() {
            return self.leave(format!("{name}: {what}, which isn't shown"));
        }
        let own = read_transform_interp(self.h, self.b, interp as usize);
        let (Ok(own), Some(rest)) = (own, self.head(node)) else {
            return self.leave(format!("{name}: its motion can't be read"));
        };
        let keys = match own.data >= 0 {
            true => match self.transform(own.data) {
                Some((keys, bad)) => {
                    for b in bad {
                        self.leave(format!("{name}: the keys of its {b} hold no numbers"));
                    }
                    Some(keys)
                }
                None => return self.leave(format!("{name}: its keys can't be read")),
            },
            false => None,
        };
        if let Some(Rotation::Quat(g)) = keys.as_ref().map(|k| &k.rotation) {
            if g.key_type == Some(KeyType::Tbc as u32) {
                self.leave(format!(
                    "{name}: turns evenly from key to key, without its tangents"
                ));
            }
        }
        self.out.tracks.push(NodeTrack {
            node,
            timing,
            own,
            keys,
            rest,
        });
    }

    /// Which of place, turn and scale interpolator `interp` gives. One that can't be read gives all.
    fn sets(&mut self, interp: i32) -> [bool; 3] {
        match self.kind(interp) {
            None => [false; 3],
            // A manager fills it from the clips.
            Some(b"NiBlendTransformInterpolator") => [false; 3],
            Some(b"NiTransformInterpolator") => {
                let Ok(own) = read_transform_interp(self.h, self.b, interp as usize) else {
                    return [true; 3];
                };
                let held = [
                    own.translation.iter().all(|v| held(*v)),
                    own.rotation.iter().all(|v| held(*v)),
                    held(own.scale),
                ];
                let keyed = self.keyed(interp);
                [0, 1, 2].map(|i| held[i] || keyed[i])
            }
            Some(_) => [true; 3],
        }
    }

    /// Which of the three have keys, or bad ones; all when they can't be read.
    fn keyed(&mut self, interp: i32) -> [bool; 3] {
        let data = read_transform_interp(self.h, self.b, interp as usize).map(|own| own.data);
        let Ok(data) = data else {
            return [true; 3];
        };
        if data < 0 {
            return [false; 3];
        }
        let Some((k, bad)) = self.transform(data) else {
            return [true; 3];
        };
        [
            !k.translation.keys.is_empty() || bad.contains(&"translation"),
            !matches!(k.rotation, Rotation::None) || bad.contains(&"rotation"),
            !k.scale.keys.is_empty() || bad.contains(&"scale"),
        ]
    }

    /// Whether interpolator `interp` can take `node` from where it is at rest: keys can, a held value that differs can.
    fn takes_away(&mut self, interp: i32, node: u32) -> bool {
        if self.sets(interp) == [false; 3] {
            return false;
        }
        if self.kind(interp) != Some(b"NiTransformInterpolator") || self.keyed(interp) != [false; 3]
        {
            return true;
        }
        let own = read_transform_interp(self.h, self.b, interp as usize);
        let (Ok(own), Some(rest)) = (own, self.head(node)) else {
            return true;
        };
        let far = |a: f32, b: f32| held(a) && (a - b).abs() > 1e-4;
        let at = (0..3).any(|i| far(own.translation[i], rest.transform[i][3]));
        let q = own.rotation;
        let turn = q.iter().all(|v| held(*v)).then(|| matrix(q)).flatten();
        at || far(own.scale, rest.scale)
            || turn.is_some_and(|r| (0..9).any(|i| (r[i] - rest.rotation[i]).abs() > 1e-4))
    }
    /// The held value, data block and keys of a visibility interpolator; None when it can't be read.
    fn shown_by(&mut self, interp: i32) -> Option<Shown> {
        let of = [&b"NiBoolInterpolator"[..], b"NiBoolTimelineInterpolator"];
        self.kind(interp).filter(|k| of.contains(k))?;
        let d = body(self.h, self.b, interp as usize).ok()?;
        let value = [false, true].get(usize::from(*d.first()?)).copied();
        let data = i32::from_le_bytes(d.get(1..5)?.try_into().ok()?);
        let (h, b) = (self.h, self.b);
        let read = || {
            let k = read_data(h, b, usize::try_from(data).ok()?).ok()?;
            matches!(&k, KeyData::Bool(_)).then(|| Arc::new(k))
        };
        let keys = self.read.bools.entry(data).or_insert_with(read).clone();
        Some((value, data, keys))
    }

    /// Whether the interpolator is read and has neither a held value nor a key.
    fn holds_nothing(&mut self, interp: i32) -> bool {
        let Some((None, data, keys)) = self.shown_by(interp) else {
            return false;
        };
        data < 0 || matches!(keys.as_deref(), Some(KeyData::Bool(g)) if g.keys.is_empty())
    }

    /// Interpolator `interp` shows and hides `target`.
    fn shows(&mut self, interp: i32, target: u32, timing: Timing) {
        let Some((value, _, keys)) = self.shown_by(interp) else {
            let name = self.label(target);
            return self.leave(format!("{name}: when it shows can't be read"));
        };
        self.out.visible.push(VisTrack {
            target,
            timing,
            value,
            keys,
        });
    }

    /// One track of a clip. The materials' tracks are `anim`'s.
    fn track(&mut self, cb: &CtrlBlock, manager: i32, timing: Timing) {
        let named = cb.node.as_deref();
        let node = named.and_then(|n| self.named(manager, n));
        let kind = cb.ctrl_type.as_deref().unwrap_or_default();
        let name = String::from_utf8_lossy(named.unwrap_or_default());
        let name = crate::text::label(&name).into_owned();
        if kind == b"NiTransformController" || kind == b"NiVisController" {
            // A visibility track names its own controller, which knows its target.
            let ctrl = usize::try_from(cb.controller).ok();
            let ctrl = ctrl.filter(|_| self.kind(cb.controller) == Some(b"NiVisController"));
            let own = ctrl.and_then(|c| self.target(read_ctrl(self.h, self.b, c).ok()?.target));
            let Some(node) = own.or(node) else {
                return self.leave(format!("{name}: no such node in the mesh"));
            };
            return match kind == b"NiVisController" {
                true => self.shows(cb.interp, node, timing),
                false => self.moves(cb.interp, node, timing),
            };
        }
        if kind.starts_with(b"BSEffectShaderProperty") {
            self.leave(format!(
                "{name}: its effect shader changes, which isn't shown"
            ));
        } else if kind.windows(4).any(|w| w == b"PSys") {
            self.leave(format!("{name}: its particles don't follow the clip"));
        }
    }

    fn target(&self, block: i32) -> Option<u32> {
        self.kind(block).filter(|k| is_a(k, "NiAVObject"))?;
        u32::try_from(block).ok()
    }

    fn clip(&mut self, s: &Sequence) {
        let timing = Timing {
            flags: 0x08 | ((s.cycle.min(3) as u16) << 1),
            freq: s.frequency,
            phase: 0.0,
            start: s.start,
            stop: s.stop,
        };
        for cb in &s.blocks {
            self.track(cb, s.manager, timing);
        }
    }

    /// Particles come from where their emitter is at rest.
    fn emitters(&mut self) {
        let moved: BTreeSet<u32> = self.out.tracks.iter().map(|t| t.node).collect();
        if moved.is_empty() {
            return;
        }
        let g = crate::graph::read_graph(self.h, self.b);
        for i in (0..self.h.sizes.len()).filter(|i| is_a(self.h.kind(*i), "NiPSysEmitter")) {
            let refs = links(self.h, self.b, i).map_or(vec![], |l| l.refs);
            let from = refs.iter().filter_map(|r| self.target(r.to));
            let hit = from.filter(|b| up(&g, *b).any(|b| moved.contains(&b)));
            if let Some(b) = hit.collect::<Vec<_>>().first() {
                let name = self.label(*b);
                self.leave(format!("{name}: particles come from where it is at rest"));
            }
        }
    }

    fn done(mut self) -> Motion {
        self.emitters();
        self.out.left_out = self.left.into_iter().collect();
        self.out
    }
}

/// Every time, value and tangent is a finite number.
fn fine<T>(g: &KeyGroup<T>, of: impl Fn(&T) -> &[f32]) -> bool {
    let all = |v: &T| of(v).iter().all(|v| v.is_finite());
    let key = |k: &Key<T>| {
        let tangents = k.forward.iter().chain(&k.backward).all(all);
        let tbc = k.tbc.iter().flatten().all(|v| v.is_finite());
        k.time.is_finite() && all(&k.value) && tangents && tbc
    };
    g.keys.iter().all(key)
}

/// The nodes that the clip `sequence` moves, shows and hides; every track has the clip's timing.
pub fn clip(h: &Header, b: &[u8], m: &NifModel, sequence: u32) -> Motion {
    let mut f = File::new(h, b, m);
    if let Some(s) = m.sequences.iter().find(|s| s.block == sequence) {
        f.clip(s);
        (f.out.start, f.out.stop) = (s.start, s.stop);
    }
    f.done()
}

/// Every track of a clip or a controller that moves, shows or hides: the node or shape, its interpolator, the block,
/// and whether it is a visibility track.
fn every_track(f: &mut File) -> Vec<(u32, i32, u32, bool)> {
    let (h, b, m) = (f.h, f.b, f.m);
    let mut out = vec![];
    // Tracks of one name share it, and it can be long: looked up once.
    let mut asked = HashMap::new();
    for s in &m.sequences {
        for cb in &s.blocks {
            let kind = cb.ctrl_type.as_deref();
            let vis = kind == Some(b"NiVisController");
            if !vis && kind != Some(b"NiTransformController") {
                continue;
            }
            let node = cb.node.as_deref().and_then(|n| {
                let seen = asked.entry((s.manager, n.as_ptr()));
                *seen.or_insert_with(|| f.named(s.manager, n))
            });
            let ctrl = usize::try_from(cb.controller).ok();
            let ctrl = ctrl.filter(|_| vis && f.kind(cb.controller) == Some(b"NiVisController"));
            let own = ctrl.and_then(|c| f.target(read_ctrl(h, b, c).ok()?.target));
            if let Some(node) = own.or(node) {
                out.push((node, cb.interp, s.block, vis));
            }
        }
    }
    for i in 0..h.sizes.len() {
        let vis = h.kind(i) == b"NiVisController";
        if !vis && h.kind(i) != b"NiTransformController" {
            continue;
        }
        if let Some(node) = read_ctrl(h, b, i).ok().and_then(|c| f.target(c.target)) {
            out.push((node, at_i32(h, b, i, BASE_LEN).unwrap_or(-1), i as u32, vis));
        }
    }
    out
}

/// The nodes and shapes whose place a clip or a controller sets, each with that block. One that can't be read counts.
pub fn placed(h: &Header, b: &[u8], m: &NifModel) -> BTreeMap<u32, u32> {
    let mut f = File::new(h, b, m);
    let tracks = every_track(&mut f).into_iter();
    let places = tracks.filter(|&(_, interp, _, vis)| !vis && f.sets(interp)[0]);
    places.map(|(node, _, by, _)| (node, by)).collect()
}

/// What clips and controllers do to a node or shape.
#[derive(Debug, Default)]
pub struct Driven {
    /// The last block that sets its place, and turn, and scale: each counts only where `sets` says so.
    pub by: [u32; 3],
    /// Which of the three are set.
    pub sets: [bool; 3],
    /// It can leave where it is at rest, and take what is below with it.
    pub moves: bool,
    /// It is shown and hidden.
    pub shows: bool,
}

/// [`Driven`] of every node and shape that has something. One that can't be read counts.
pub fn driven(h: &Header, b: &[u8], m: &NifModel) -> BTreeMap<u32, Driven> {
    let mut f = File::new(h, b, m);
    let mut out: BTreeMap<u32, Driven> = BTreeMap::new();
    for (node, interp, by, vis) in every_track(&mut f) {
        if vis {
            // No interpolator plays nothing, and a blend is filled by a sequence, whose own track is read.
            let plays = f.kind(interp).is_some_and(|k| !k.starts_with(b"NiBlend"));
            if plays && !f.holds_nothing(interp) {
                out.entry(node).or_default().shows = true;
            }
            continue;
        }
        let sets = f.sets(interp);
        if sets != [false; 3] {
            let moves = f.takes_away(interp, node);
            let d = out.entry(node).or_default();
            d.by = [0, 1, 2].map(|i| if sets[i] { by } else { d.by[i] });
            d.sets = [0, 1, 2].map(|i| d.sets[i] || sets[i]);
            d.moves |= moves;
        }
    }
    out
}
/// The nodes that move without a clip: the active controllers no manager has, and a clip named SpecialIdle, which the
/// game starts by itself (as [`crate::anim::free_tracks_in`] for materials).
pub fn free(h: &Header, b: &[u8], m: &NifModel) -> Motion {
    let mut f = File::new(h, b, m);
    let named = m.sequences.iter().flat_map(|s| &s.blocks);
    let managed: BTreeSet<i32> = named.map(|cb| cb.controller).collect();
    for i in 0..h.sizes.len() {
        let moves = h.kind(i) == b"NiTransformController";
        if !moves && h.kind(i) != b"NiVisController" {
            continue;
        }
        let Ok(c) = read_ctrl(h, b, i) else { continue };
        let (Some(interp), Some(target)) = (at_i32(h, b, i, BASE_LEN), f.target(c.target)) else {
            continue;
        };
        if c.flags & 0x08 == 0 || c.flags & 0x20 != 0 || managed.contains(&(i as i32)) {
            continue;
        }
        let timing = Timing {
            flags: c.flags,
            freq: c.frequency,
            phase: c.phase,
            start: c.start,
            stop: c.stop,
        };
        match moves {
            true => f.moves(interp, target, timing),
            false => f.shows(interp, target, timing),
        }
    }
    let managers = (0..h.sizes.len()).filter(|&i| h.kind(i) == b"NiControllerManager");
    let listed = managers.filter_map(|i| read_manager(h, b, i).ok());
    let listed: BTreeSet<i32> = listed.flat_map(|g| g.sequences).collect();
    for s in &f.m.sequences {
        let named = s.name.as_deref().unwrap_or_default();
        if listed.contains(&(s.block as i32)) && named.eq_ignore_ascii_case(CONVERT_NAME) {
            f.clip(s);
        }
    }
    let all = f.out.tracks.iter().map(|t| t.timing);
    let all = all.chain(f.out.visible.iter().map(|t| t.timing));
    f.out.stop = all.map(|t| t.end()).fold(0.0, f32::max);
    f.done()
}
