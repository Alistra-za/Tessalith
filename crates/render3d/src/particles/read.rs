//! A NIF's particle systems, read with the same block layouts as `sdc nif dump`.
use super::sim::*;
use nif::ctrl::{read_sequence, CtrlBlock, Sequence};
use nif::graph::{world, Mat3x4, NodeGraph, IDENTITY};
use nif::header::Header;
use nif::keys::{read_data, KeyData, KeyGroup};
use nif::schema::{self, Node, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// One particle system block, and why it can't be drawn or what is left out of it.
#[derive(Debug)]
pub struct Found {
    pub block: u32,
    pub world: Mat3x4,
    pub system: Result<System, String>,
    pub left_out: Vec<String>,
}

/// The most controllers or keys of a chain that are followed.
const CHAIN: usize = 256;

/// The most triangles all emitter meshes of one system are read for.
const SURFACE: usize = 200_000;

struct File<'a> {
    h: &'a Header,
    b: &'a [u8],
    graph: &'a NodeGraph,
    /// Many controllers can name one block of keys.
    keys: RefCell<HashMap<u32, Option<Arc<KeyData>>>>,
}

struct Block(Vec<Node>);

impl Block {
    fn node(&self, path: &str) -> Option<&Value> {
        let mut at: &[Node] = &self.0;
        let mut found = None;
        for name in path.split('.') {
            found = at.iter().find(|n| n.name == name).map(|n| &n.value);
            at = match found? {
                Value::Struct(v) => v,
                _ => &[],
            };
        }
        found
    }

    fn list(&self, path: &str) -> &[Node] {
        match self.node(path) {
            Some(Value::Array { items, .. }) => items,
            _ => &[],
        }
    }

    /// 0 for what isn't there or no finite number.
    fn num(&self, path: &str) -> f32 {
        self.node(path).map_or(0.0, number)
    }

    fn bits(&self, path: &str) -> u64 {
        match self.node(path) {
            Some(Value::Uint(v)) => *v,
            Some(Value::Int(v)) => *v as u64,
            Some(Value::Named { raw, .. } | Value::Bitfield { raw, .. }) => *raw,
            _ => 0,
        }
    }

    fn to(&self, path: &str) -> Option<u32> {
        self.node(path).and_then(reference)
    }

    fn string<'h>(&self, h: &'h Header, path: &str) -> Option<&'h [u8]> {
        match self.node(path)? {
            Value::Str(i) => h.string(*i),
            _ => None,
        }
    }

    fn v3(&self, path: &str) -> [f32; 3] {
        ["x", "y", "z"].map(|c| self.num(&format!("{path}.{c}")))
    }

    fn spread(&self, name: &str) -> Spread {
        let v = self.num(&format!("{name} Variation"));
        Spread(self.num(name).into(), v)
    }
}

fn number(v: &Value) -> f32 {
    let n = match v {
        Value::Float(v) => *v,
        Value::Int(v) => *v as f32,
        Value::Uint(v) => *v as f32,
        Value::Named { raw, .. } | Value::Bitfield { raw, .. } => *raw as f32,
        _ => 0.0,
    };
    match n.is_finite() {
        true => n,
        false => 0.0,
    }
}

fn reference(v: &Value) -> Option<u32> {
    match v {
        Value::Ref { to, .. } => u32::try_from(*to).ok(),
        _ => None,
    }
}

fn colour(v: &Value) -> [f32; 4] {
    let Value::Struct(n) = v else {
        return [1.0; 4];
    };
    let part = |c: &str| {
        n.iter()
            .find(|n| n.name == c)
            .map_or(1.0, |n| number(&n.value))
    };
    ["r", "g", "b", "a"].map(part)
}

/// The inverse of an affine transform; `None` for one that flattens.
fn inverse(m: &Mat3x4) -> Option<Mat3x4> {
    let c = |r: usize, k: usize| {
        let (a, b, d, e) = ((r + 1) % 3, (r + 2) % 3, (k + 1) % 3, (k + 2) % 3);
        m[a][d] * m[b][e] - m[a][e] * m[b][d]
    };
    let det: f32 = (0..3).map(|k| m[0][k] * c(0, k)).sum();
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let mut out = [[0.0; 4]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (k, v) in row.iter_mut().take(3).enumerate() {
            *v = c(k, r) / det;
        }
        row[3] = -(0..3).map(|k| row[k] * m[k][3]).sum::<f32>();
    }
    Some(out)
}

fn compose(a: &Mat3x4, b: &Mat3x4) -> Mat3x4 {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            (0..3).map(|k| a[r][k] * b[k][c]).sum::<f32>() + if c == 3 { a[r][3] } else { 0.0 }
        })
    })
}

impl File<'_> {
    fn block(&self, i: u32) -> Result<Block, String> {
        match schema::read(self.h, self.b, i as usize, 1 << 16) {
            Ok(n) => Ok(Block(n)),
            Err(e) => Err(format!("block {i}: {e}")),
        }
    }

    fn kind(&self, i: u32) -> &[u8] {
        match (i as usize) < self.h.sizes.len() {
            true => self.h.kind(i as usize),
            false => b"",
        }
    }

    /// Where a node or a shape is, root to block.
    fn place(&self, i: u32) -> Mat3x4 {
        nif::graph::place(self.graph, self.h, self.b, i).unwrap_or(IDENTITY)
    }

    fn sequences(&self) -> Vec<Sequence> {
        let all = 0..self.h.sizes.len();
        all.filter(|i| self.h.kind(*i) == b"NiControllerSequence")
            .filter_map(|i| read_sequence(self.h, self.b, i).ok())
            .collect()
    }

    /// The value and the keys of an interpolator.
    fn interpolator(&self, i: u32) -> Option<(Option<f32>, Option<Arc<KeyData>>)> {
        let kind = self.kind(i);
        let float = kind == b"NiFloatInterpolator";
        if !float && !matches!(kind, b"NiBoolInterpolator" | b"NiBoolTimelineInterpolator") {
            return None;
        }
        let b = self.block(i).ok()?;
        let v = b.num("Value");
        // f32::MIN and 2 say "no value, read the keys".
        let value = match float {
            true => (v > f32::MIN).then_some(v),
            false => (v < 2.0).then_some(v),
        };
        let keys = b.to("Data").and_then(|d| {
            let read = || read_data(self.h, self.b, d as usize).ok().map(Arc::new);
            let known = (d as usize) < self.h.sizes.len();
            known.then(|| self.keys.borrow_mut().entry(d).or_insert_with(read).clone())?
        });
        Some((value, keys))
    }
}

/// One of the system's controllers, with its interpolators as they run in the mesh or in the clip.
struct Control {
    kind: Vec<u8>,
    modifier: Vec<u8>,
    float: Option<Curve>,
    on: Option<Curve>,
}

struct Driver {
    block: u32,
    kind: Vec<u8>,
    modifier: Vec<u8>,
    managed: bool,
    own: [Option<u32>; 2],
    time: Keys,
}

fn drivers(f: &File, first: Option<u32>) -> Vec<Driver> {
    let mut out: Vec<Driver> = vec![];
    let mut next = first;
    while let Some(i) = next.filter(|i| out.len() < CHAIN && out.iter().all(|d| d.block != *i)) {
        let Ok(b) = f.block(i) else { break };
        next = b.to("Next Controller");
        let flags = b.bits("Flags") as u16;
        out.push(Driver {
            block: i,
            kind: f.kind(i).to_vec(),
            modifier: b.string(f.h, "Modifier Name").unwrap_or(b"").to_vec(),
            managed: flags & 0x20 != 0,
            own: ["Interpolator", "Visibility Interpolator"].map(|n| b.to(n)),
            time: Keys {
                data: Arc::new(KeyData::Bool(KeyGroup {
                    key_type: None,
                    keys: vec![],
                })),
                flags,
                frequency: b.num("Frequency"),
                phase: b.num("Phase"),
                start: b.num("Start Time"),
                stop: b.num("Stop Time"),
            },
        });
    }
    out
}

fn drives(c: &CtrlBlock, d: &Driver, system: &[u8]) -> bool {
    match (u32::try_from(c.controller), c.controller) {
        (Ok(i), _) => i == d.block,
        (_, ..-1) => false,
        _ => {
            let is = |s: &Option<Arc<[u8]>>, want: &[u8]| s.as_deref() == Some(want);
            is(&c.node, system) && is(&c.ctrl_type, &d.kind) && is(&c.ctrl_id, &d.modifier)
        }
    }
}

fn control(f: &File, d: &Driver, system: &[u8], clip: Option<&Sequence>) -> Control {
    let mut c = Control {
        kind: d.kind.clone(),
        modifier: d.modifier.clone(),
        float: None,
        on: None,
    };
    let (sources, time): (Vec<u32>, Keys) = match (d.managed, clip) {
        // Bit 3, Active, is not asked: it is off where the game starts the effect itself, as a hit or a shout.
        (false, _) => (d.own.into_iter().flatten().collect(), d.time.clone()),
        (true, None) => return c,
        (true, Some(s)) => {
            let ours = s.blocks.iter().filter(|b| drives(b, d, system));
            let time = Keys {
                flags: (s.cycle.min(3) as u16) << 1,
                frequency: s.frequency,
                phase: 0.0,
                start: s.start,
                stop: s.stop,
                ..d.time.clone()
            };
            let to = ours.filter_map(|b| u32::try_from(b.interp).ok());
            (to.collect(), time)
        }
    };
    for i in sources {
        let Some((value, data)) = f.interpolator(i) else {
            continue;
        };
        let float = f.kind(i) == b"NiFloatInterpolator";
        let curve = Curve {
            value: value.unwrap_or(if float { 0.0 } else { 1.0 }),
            keys: data.map(|data| Keys {
                data,
                ..time.clone()
            }),
        };
        if value.is_none() && curve.keys.is_none() {
            continue;
        }
        *if float { &mut c.float } else { &mut c.on } = Some(curve);
    }
    c
}

/// Whether it is ever above 0.
fn ever(c: &Curve) -> bool {
    match c.keys.as_ref().map(|k| &*k.data) {
        Some(KeyData::Float(g)) if !g.keys.is_empty() => g.keys.iter().any(|k| k.value > 0.0),
        Some(KeyData::Bool(g)) if !g.keys.is_empty() => g.keys.iter().any(|k| k.value != 0),
        _ => c.value > 0.0,
    }
}

fn emits(c: &Control) -> bool {
    is_rate(&c.kind) && c.float.as_ref().is_some_and(ever) && c.on.as_ref().is_none_or(ever)
}

fn is_rate(kind: &[u8]) -> bool {
    matches!(kind, b"NiPSysEmitterCtlr" | b"BSPSysMultiTargetEmitterCtlr")
}

/// The systems of a file with their still pictures, and which of them show anything.
pub type Settled = Arc<Vec<(System, bool)>>;

/// Every system in `blocks`. The ones a clip drives run as in the clip that makes the most of them emit. `old` is what
/// this gave for the file before an edit: systems that are all the same are not simulated again.
pub fn read_all(
    h: &Header,
    b: &[u8],
    graph: &NodeGraph,
    blocks: &[u32],
    old: &Settled,
) -> (Vec<Found>, Settled) {
    if blocks.is_empty() {
        return Default::default();
    }
    let f = File {
        h,
        b,
        graph,
        keys: RefCell::default(),
    };
    let chains: Vec<(Vec<u8>, Vec<Driver>)> = blocks
        .iter()
        .map(|i| match f.block(*i) {
            Ok(b) => {
                let name = b.string(h, "Name").unwrap_or(b"").to_vec();
                (name, drivers(&f, b.to("Controller")))
            }
            Err(_) => (vec![], vec![]),
        })
        .collect();
    let sequences = match chains.iter().any(|c| c.1.iter().any(|d| d.managed)) {
        true => f.sequences(),
        false => vec![],
    };
    let emitting = |s: &Sequence| {
        let runs = |(name, chain): &&(Vec<u8>, Vec<Driver>)| {
            let managed = chain.iter().filter(|d| d.managed && is_rate(&d.kind));
            managed
                .into_iter()
                .any(|d| emits(&control(&f, d, name, Some(s))))
        };
        chains.iter().filter(runs).count()
    };
    // The first of equals.
    let counted = sequences.iter().rev().map(|s| (emitting(s), s));
    let clip = counted.max_by_key(|c| c.0).filter(|c| c.0 > 0).map(|c| c.1);
    let mut out: Vec<Found> = blocks
        .iter()
        .zip(&chains)
        .map(|(i, (name, chain))| {
            let controls: Vec<Control> = chain.iter().map(|d| control(&f, d, name, clip)).collect();
            let mut left_out = vec![];
            let world = f.place(*i);
            let system = system(&f, *i, &world, &controls, &mut left_out);
            Found {
                block: *i,
                world,
                system,
                left_out,
            }
        })
        .collect();
    let ready = out.iter().filter_map(|x| x.system.as_ref().ok());
    let mut ready: Vec<System> = ready.cloned().collect();
    let same = ready.len() == old.len()
        && ready.iter().zip(old.iter()).all(|(s, (o, _))| {
            let (still, again) = (o.still, o.again);
            *o == System {
                still,
                again,
                ..s.clone()
            }
        });
    let settled = match same {
        true => old.clone(),
        false => {
            let shown = settle(&mut ready);
            Arc::new(ready.into_iter().zip(shown).collect())
        }
    };
    let mut each = settled.iter();
    for x in out.iter_mut().filter(|x| x.system.is_ok()) {
        if let Some((s, shown)) = each.next() {
            x.system = match shown {
                true => Ok(s.clone()),
                false => Err("it shows no particles by itself".into()),
            };
        }
    }
    (out, settled)
}

fn system(
    f: &File,
    i: u32,
    at: &Mat3x4,
    controls: &[Control],
    left_out: &mut Vec<String>,
) -> Result<System, String> {
    if f.kind(i) != b"NiParticleSystem" {
        return Err("strips of particles are not drawn".into());
    }
    let inside = inverse(at).ok_or("its transform has no size")?;
    let b = f.block(i)?;
    let data = f.block(b.to("Data").ok_or("it has no particle data")?)?;
    let object = |b: &Block, name: &str| match b.to(name) {
        Some(o) => compose(&inside, &f.place(o)),
        None => IDENTITY,
    };
    let origin = |m: &Mat3x4| [m[0][3], m[1][3], m[2][3]];
    let of = |modifier: &[u8]| {
        let modifier = modifier.to_vec();
        controls.iter().filter(move |c| c.modifier == modifier)
    };
    let mut emitter = None;
    let mut s = System {
        seed: i,
        most: (data.num("BS Max Vertices") as usize).min(MOST),
        emitter: Emitter {
            source: Source::Sphere(0.0),
            place: IDENTITY,
            rate: 0.0.into(),
            on: vec![],
            speed: Spread::default(),
            declination: Spread::default(),
            planar_angle: Spread::default(),
            radius: Spread::default(),
            life: Spread::default(),
            colour: [1.0; 4],
        },
        forces: vec![],
        colours: None,
        scales: vec![],
        spin: Spin::default(),
        atlas: data
            .list("Subtexture Offsets")
            .iter()
            .take(128)
            .map(|n| match &n.value {
                Value::Struct(v) => {
                    let part = |c: usize| v.get(c).map_or(0.0, |n| number(&n.value));
                    [part(0), part(1), part(2), part(3)]
                }
                _ => [0.0, 1.0, 0.0, 1.0],
            })
            .collect(),
        frames: None,
        stretch: {
            let flags = data.bits("Aspect Flags");
            Stretch {
                along_way: flags & 1 != 0,
                by_speed: flags & 0x100 != 0,
                ratio: data.num("Aspect Ratio"),
                ratio_2: data.num("Speed to Aspect Aspect 2"),
                speeds: (
                    data.num("Speed to Aspect Speed 1"),
                    data.num("Speed to Aspect Speed 2"),
                ),
            }
        },
        still: 0.0,
        again: None,
    };
    for n in b.list("Modifiers") {
        let Some(m) = reference(&n.value) else {
            continue;
        };
        let kind = String::from_utf8_lossy(f.kind(m)).into_owned();
        let b = f.block(m)?;
        let name = b.string(f.h, "Name").unwrap_or(b"").to_vec();
        let on = of(&name)
            .filter(|c| c.kind == b"NiPSysModifierActiveCtlr")
            .find_map(|c| c.on.clone())
            .unwrap_or_else(|| b.num("Active").into());
        let plain = matches!(
            kind.as_str(),
            "BSPSysSimpleColorModifier"
                | "BSPSysScaleModifier"
                | "NiPSysRotationModifier"
                | "BSPSysSubTexModifier"
        );
        if plain && on == Curve::from(0.0) {
            continue;
        }
        let force = |push| Force {
            push,
            on: on.clone(),
        };
        if schema::is_a(kind.as_bytes(), "NiPSysEmitter") {
            if emitter.is_some() {
                left_out.push(format!("a second emitter ({kind})"));
                continue;
            }
            let place = object(&b, "Emitter Object");
            let source = match kind.as_str() {
                "NiPSysBoxEmitter" => {
                    Source::Box([b.num("Width"), b.num("Height"), b.num("Depth")])
                }
                "NiPSysCylinderEmitter" => Source::Cylinder(b.num("Radius"), b.num("Height")),
                "NiPSysSphereEmitter" => Source::Sphere(b.num("Radius")),
                "NiPSysMeshEmitter" => mesh_source(f, &b, &inside)?,
                _ => return Err(format!("{kind} is not supported")),
            };
            let mut e = Emitter {
                source,
                place,
                rate: 0.0.into(),
                on: vec![on],
                speed: b.spread("Speed"),
                declination: b.spread("Declination"),
                planar_angle: b.spread("Planar Angle"),
                radius: Spread(b.num("Initial Radius").into(), b.num("Radius Variation")),
                life: b.spread("Life Span"),
                colour: b.node("Initial Color").map_or([1.0; 4], colour),
            };
            for c in of(&name) {
                if let (true, Some(on)) = (is_rate(&c.kind), &c.on) {
                    e.on.push(on.clone());
                }
                let Some(v) = &c.float else { continue };
                let to = match c.kind.as_slice() {
                    k if is_rate(k) => &mut e.rate,
                    b"NiPSysEmitterSpeedCtlr" => &mut e.speed.0,
                    b"NiPSysEmitterInitialRadiusCtlr" => &mut e.radius.0,
                    b"NiPSysEmitterLifeSpanCtlr" => &mut e.life.0,
                    b"NiPSysEmitterDeclinationCtlr" => &mut e.declination.0,
                    b"NiPSysEmitterPlanarAngleCtlr" => &mut e.planar_angle.0,
                    _ => continue,
                };
                *to = v.clone();
            }
            emitter = Some(e);
            continue;
        }
        match kind.as_str() {
            "NiPSysGravityModifier" => {
                let place = object(&b, "Gravity Object");
                let spherical = b.bits("Force Type") == 1;
                let strength = of(&name)
                    .filter(|c| c.kind == b"NiPSysGravityStrengthCtlr")
                    .find_map(|c| c.float.clone());
                s.forces.push(force(Push::Gravity {
                    axis: (!spherical).then(|| turned(&place, b.v3("Gravity Axis"))),
                    at: origin(&place),
                    strength: strength.unwrap_or_else(|| b.num("Strength").into()),
                    decay: b.num("Decay"),
                }));
            }
            "NiPSysDragModifier" => {
                let place = object(&b, "Drag Object");
                s.forces.push(force(Push::Drag {
                    axis: turned(&place, b.v3("Drag Axis")),
                    at: origin(&place),
                    percentage: b.num("Percentage"),
                    range: b.num("Range"),
                    falloff: b.num("Range Falloff"),
                }));
            }
            "NiPSysBombModifier" => {
                let place = object(&b, "Bomb Object");
                s.forces.push(force(Push::Bomb {
                    axis: turned(&place, b.v3("Bomb Axis")),
                    at: origin(&place),
                    speed: b.num("Delta V"),
                    reach: b.num("Decay"),
                    decay: match b.bits("Decay Type") {
                        1 => Decay::Linear,
                        2 => Decay::Exponential,
                        _ => Decay::None,
                    },
                    shape: b.bits("Symmetry Type") as u32,
                }));
            }
            "BSPSysSimpleColorModifier" => {
                let list = b.list("Colors");
                let c = |i: usize| list.get(i).map_or([1.0; 4], |n| colour(&n.value));
                s.colours = Some(Colours {
                    fade_in: b.num("Fade In Percent"),
                    fade_out: b.num("Fade Out Percent"),
                    first: (b.num("Color 1 End Percent"), b.num("Color 1 Start Percent")),
                    second: (b.num("Color 2 End Percent"), b.num("Color 2 Start Percent")),
                    colours: [c(0), c(1), c(2)],
                });
            }
            "BSPSysScaleModifier" => {
                s.scales = b.list("Scales").iter().map(|n| number(&n.value)).collect();
            }
            "NiPSysRotationModifier" => {
                s.spin = Spin {
                    speed: (b.num("Rotation Speed"), b.num("Rotation Speed Variation")),
                    angle: (b.num("Rotation Angle"), b.num("Rotation Angle Variation")),
                    either_way: b.bits("Random Rot Speed Sign") != 0,
                };
            }
            "BSPSysSubTexModifier" => {
                let pair = |n: &str| (b.num(n), b.num(&format!("{n} Fudge")));
                s.frames = Some(Frames {
                    start: pair("Start Frame"),
                    end: b.num("End Frame"),
                    loop_start: pair("Loop Start Frame"),
                    count: pair("Frame Count"),
                });
            }
            // No effect on a still model seen from near by.
            "NiPSysAgeDeathModifier"
            | "NiPSysSpawnModifier"
            | "NiPSysPositionModifier"
            | "NiPSysBoundUpdateModifier"
            | "BSPSysLODModifier"
            | "BSPSysInheritVelocityModifier"
            | "BSParentVelocityModifier"
            | "BSWindModifier"
            | "BSPSysRecycleBoundModifier" => {}
            _ => left_out.push(kind),
        }
    }
    s.emitter = emitter.ok_or("it has no emitter")?;
    Ok(s)
}

/// The surface of the emitter's meshes. Every one in the game's files emits from its faces, along the normal.
fn mesh_source(f: &File, b: &Block, inside: &Mat3x4) -> Result<Source, String> {
    let (mut triangles, mut areas, mut all) = (vec![], vec![], 0.0f32);
    let mut read = vec![];
    for i in b
        .list("Emitter Meshes")
        .iter()
        .filter_map(|n| reference(&n.value))
    {
        if read.contains(&i) || triangles.len() >= SURFACE {
            continue;
        }
        read.push(i);
        let mesh = nif::geom::read_shape(f.h, f.b, i as usize)
            .map_err(|e| format!("its emitter mesh: {e}"))?;
        let m = compose(inside, &world(f.graph, i, &mesh.transform));
        let at = |k: u16| {
            let p = mesh.positions.get(usize::from(k))?;
            let q: [f32; 3] =
                std::array::from_fn(|r| (0..3).map(|c| m[r][c] * p[c]).sum::<f32>() + m[r][3]);
            q.iter().all(|v| v.abs() < 1e15).then_some(q)
        };
        for t in &mesh.triangles {
            let [Some(a), Some(b), Some(c)] = t.map(at) else {
                continue;
            };
            let n = crate::scene::cross(crate::scene::sub(b, a), crate::scene::sub(c, a));
            let area = crate::scene::dot(n, n).sqrt();
            if area > 0.0 && (all + area).is_finite() && triangles.len() < SURFACE {
                all += area;
                triangles.push([a, b, c]);
                areas.push(all);
            }
        }
    }
    match triangles.is_empty() {
        true => Err("its emitter mesh has no surface".into()),
        false => Ok(Source::Mesh(triangles, areas)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_inverse_undoes_its_transform() {
        let m: Mat3x4 = [
            [0.0, -2.0, 0.0, 5.0],
            [2.0, 0.0, 0.0, -3.0],
            [0.0, 0.0, 2.0, 7.0],
        ];
        let one = compose(&inverse(&m).unwrap(), &m);
        for (r, row) in one.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                assert!((v - IDENTITY[r][c]).abs() < 1e-6, "{one:?}");
            }
        }
        assert!(inverse(&[[0.0; 4]; 3]).is_none());
    }
}
