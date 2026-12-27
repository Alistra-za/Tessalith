//! `collision`: boxes, balls, capsules and hulls around render shapes, or another use for the collision that is there
//! (Note KW).
use super::blocks::change;
use super::export::{is_mesh, keys};
use super::npz::{Data, Npz, MOST};
use super::out::{usage, WriteTo};
use super::rows::{Done, Row, Usage};
use super::Lookup;
use nif::blocks::{Changed, Note, Refused};
use nif::collision::build::{
    add, change_use, shapes_below, source, too_many, Plan, Source, Use, MOST_SHAPES,
};
use nif::collision::fit::Fit;
use nif::graph::{place, read_graph, Mat3x4};
use nif::header::Header;
use nif::model::read_model;
use nif::schema::material;
use nif::text::label;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct CollisionRequest {
    /// By name, or `#` and a block number; empty for the root.
    pub node: String,
    /// `static`, `clutter`, `weapon` or `animated`.
    pub for_use: String,
    /// `box`, `sphere`, `capsule` or `hull`, and what it goes around: a render shape at or below the node by its name
    /// in an export or `#` and its block number, or `all` for one around each. Or `mesh` for the triangles themselves,
    /// all in one body with no other shape (Note KX). Without any the collision that is there gets the values of
    /// `for_use`.
    pub shapes: Vec<(String, String)>,
    /// Of a hull, at most; 32 when it isn't given.
    pub corners: Option<usize>,
    /// `WOOD`, or `<shape>=WOOD` for one of them.
    pub materials: Vec<String>,
    /// Of what physics moves; 10 when it isn't given.
    pub mass: Option<f32>,
    /// An npz whose `<name>_v` are the shapes instead, each at its `<name>_world` or in the space of the node.
    pub from: Option<PathBuf>,
    /// Take the collision away that the node has.
    pub replace: bool,
}

/// What the request says, without the file.
struct Asked<'a> {
    node: Vec<u8>,
    for_use: Use,
    /// None: its triangles.
    shapes: Vec<(Option<Fit>, &'a str)>,
    /// The one for all, and those for one.
    material: Option<u32>,
    materials: Vec<(&'a str, u32)>,
    npz: Option<Vec<u8>>,
    req: &'a CollisionRequest,
}

/// Those the game's meshes have most, for an error.
const OFTEN: &str =
    "STONE, WOOD, STONE_BROKEN, METAL_SOLID, METAL_HEAVY, ORGANIC, ICE, CLOTH, DIRT, GLASS";

/// `file` with collision on one node. One [`Row::Blocks`].
pub fn collision(
    file: &Path,
    req: &CollisionRequest,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    let asked = asked(req)?;
    change(&[file], None, lookup, to, row, |b| made(&b[0], &asked))
}

fn asked(req: &CollisionRequest) -> Result<Asked<'_>, Usage> {
    let for_use = match &*req.for_use {
        "static" => Use::Static,
        "clutter" => Use::Clutter,
        "weapon" => Use::Weapon,
        "animated" => Use::Animated,
        u => {
            let u = format!("{u}: the use is one of static, clutter, weapon, animated");
            return usage(u);
        }
    };
    let corners = req.corners.unwrap_or(32);
    if !(4..=255).contains(&corners) {
        return usage(format!("{corners}: a hull has 4 to 255 corners"));
    }
    let fit = |(kind, of): &'_ (String, String)| {
        let kind = match &**kind {
            "box" => Some(Fit::Box),
            "sphere" => Some(Fit::Sphere),
            "capsule" => Some(Fit::Capsule),
            "hull" => Some(Fit::Hull { corners }),
            "mesh" => None,
            k => {
                return usage(format!(
                    "{k}: the shape is one of box, sphere, capsule, hull, mesh"
                ))
            }
        };
        Ok((kind, of.len()))
    };
    let mut shapes = vec![];
    for s in &req.shapes {
        let (kind, len) = fit(s)?;
        if len == 0 {
            return usage("say what the shape goes around: a name, or all".into());
        }
        shapes.push((kind, &*s.1));
    }
    let meshes = shapes.iter().filter(|s| s.0.is_none()).count();
    if meshes > 0 && meshes < shapes.len() {
        return usage("a mesh stands alone: name no other shape beside it".into());
    }
    let hull = shapes.iter().any(|s| matches!(s.0, Some(Fit::Hull { .. })));
    if req.corners.is_some() && !hull {
        return usage("the number of corners is for a hull".into());
    }
    if shapes.is_empty() && (req.replace || req.from.is_some() || !req.materials.is_empty()) {
        return usage("name a shape to make: a box, sphere, capsule, hull or mesh".into());
    }
    if req.mass.is_some() && matches!(for_use, Use::Static | Use::Animated) {
        return usage("a mass is only for what physics moves: clutter and weapon".into());
    }
    if let Some(m) = req.mass.filter(|m| !(m.is_finite() && *m > 0.0)) {
        return usage(format!("a mass of {m} isn't more than 0"));
    }
    let (mut all, mut materials) = (None, vec![]);
    for text in &req.materials {
        let (shape, name) = match text.rsplit_once('=') {
            Some((s, n)) => (Some(s), n),
            None => (None, &**text),
        };
        let Some(m) = material(name) else {
            return usage(format!(
                "{name}: no material has this name; used most: {OFTEN}"
            ));
        };
        let twice = match shape {
            Some(s) => {
                let twice = materials.iter().any(|(k, _)| *k == s);
                materials.push((s, m));
                twice
            }
            None => all.replace(m).is_some(),
        };
        if twice {
            return usage(format!("{text}: two materials for the same shape"));
        }
    }
    if !shapes.is_empty() && all.is_none() && materials.is_empty() && !req.replace {
        return usage(format!(
            "give a material, which decides the sounds; used most: {OFTEN}"
        ));
    }
    let npz = match &req.from {
        None => None,
        Some(p) => match std::fs::read(p) {
            Ok(b) => Some(b),
            Err(e) => return usage(format!("{}: {e}", p.display())),
        },
    };
    Ok(Asked {
        node: nif::text::win1252(&req.node).or_else(usage)?,
        for_use,
        shapes,
        material: all,
        materials,
        npz,
        req,
    })
}

fn no<T>(why: String) -> Result<T, Refused> {
    Err(Refused::Collision(why))
}

fn made(b: &[u8], a: &Asked) -> Result<Changed, Refused> {
    let node = nif::nodes::find(b, &a.node)?;
    if a.shapes.is_empty() {
        return change_use(b, node, a.for_use, a.req.mass);
    }
    let h = Header::parse(b)?;
    let g = read_graph(&h, b);
    let m = read_model(b)?;
    let names = keys(&m).or_else(no)?;
    let below = shapes_below(&h, &g, node);
    let mesh = |i: &u32| m.shape(*i).is_some_and(|s| is_mesh(s.kind));
    let below: Vec<u32> = below.into_iter().filter(mesh).collect();
    let own = || names.iter().filter(|k| below.contains(&k.0));

    let npz = match &a.npz {
        None => None,
        Some(z) => Some(Npz::open(z).or_else(|e| no(format!("the npz: {e}")))?),
    };
    let known: Vec<&str> = match &npz {
        None => own().map(|k| &*k.1).collect(),
        Some(z) => z
            .names
            .iter()
            .filter_map(|n| n.strip_suffix("_v"))
            .collect(),
    };
    let find = |text: &str| -> Result<&str, Refused> {
        if let Some(k) = known.iter().find(|k| **k == text) {
            return Ok(k);
        }
        let number = |k: &&(u32, String)| npz.is_none() && format!("#{}", k.0) == text;
        if let Some(k) = own().find(number) {
            return Ok(&k.1);
        }
        let has: Vec<_> = known.iter().take(10).map(|k| label(k)).collect();
        let place = if npz.is_some() {
            "the npz has"
        } else {
            "the node has"
        };
        let has = if has.is_empty() {
            "none".into()
        } else {
            has.join(", ")
        };
        no(format!("there is no shape {}; {place} {has}", label(text)))
    };
    let mut wanted = vec![];
    for (fit, text) in &a.shapes {
        match *text {
            "all" => wanted.extend(known.iter().map(|k| (*fit, *k))),
            text => wanted.push((*fit, find(text)?)),
        }
    }
    if wanted.is_empty() {
        return no("there is no shape to go around: the node has none at or below it".into());
    }
    let fitted = wanted[0].0.is_some();
    if fitted && wanted.len() > MOST_SHAPES {
        return too_many(wanted.len());
    }
    let mut seen = BTreeSet::new();
    for (text, _) in &a.materials {
        let shape = find(text)?;
        // By its name and by its number.
        if !seen.insert(shape) {
            return no(format!("{}: two materials for the same shape", label(text)));
        }
        if !wanted.iter().any(|w| w.1 == shape) {
            return no(format!(
                "{}: a material for a shape that isn't made",
                label(shape)
            ));
        }
    }
    let old = old_material(b, &h, node);
    let material = |shape: &str| {
        let one = a
            .materials
            .iter()
            .find(|(k, _)| find(k).is_ok_and(|k| k == shape));
        let of = one.map(|m| m.1).or(a.material);
        match of.or(old.filter(|_| a.req.replace)) {
            Some(m) => Ok(m),
            None => no(format!(
                "{}: give it a material; used most: {OFTEN}",
                label(shape)
            )),
        }
    };
    let here = place(&g, &h, b, node).ok_or(Refused::NoBlock(node))?;
    let mut sources: BTreeMap<&str, Source> = BTreeMap::new();
    let names_wanted: BTreeSet<&str> = wanted.iter().map(|w| w.1).collect();
    for name in names_wanted {
        let s = match &npz {
            Some(z) => from_npz(z, name, &here, !fitted)?,
            None => {
                let block = own().find(|k| k.1 == name).map(|k| k.0);
                source(b, block.ok_or(Refused::NoBlock(node))?)?
            }
        };
        sources.insert(name, s);
    }
    let (mut shapes, mut mesh) = (vec![], vec![]);
    let mut taken = BTreeSet::new();
    for (fit, name) in &wanted {
        match (fit, sources.get(name)) {
            (Some(fit), Some(s)) => shapes.push((*fit, s, material(name)?)),
            // By `all` and by its name.
            (None, Some(s)) if taken.insert(*name) => mesh.push((s, material(name)?)),
            _ => {}
        }
    }
    let plan = Plan {
        node,
        for_use: a.for_use,
        shapes,
        mesh,
        mass: a.req.mass,
        replace: a.req.replace,
    };
    let mut c = add(b, &plan)?;
    if npz.is_some() {
        let of = sources.values().flat_map(|s| &s.points);
        let seen: Vec<Source> = below.iter().filter_map(|i| source(b, *i).ok()).collect();
        c.notes
            .extend(odd_scale(of, seen.iter().flat_map(|s| &s.points)));
    }
    Ok(c)
}

/// What the old collision is made of, when it is one thing.
fn old_material(b: &[u8], h: &Header, node: u32) -> Option<u32> {
    let bodies = nif::collision::read(h, b);
    let solids = bodies
        .iter()
        .filter(|x| x.node == node)
        .flat_map(|x| &x.solids);
    let of: BTreeSet<u32> = solids.map(|s| s.material).collect();
    of.first().copied().filter(|_| of.len() == 1)
}

fn from_npz(z: &Npz, name: &str, here: &Mat3x4, triangles: bool) -> Result<Source, Refused> {
    let get = |k: &str, most: usize| {
        let key = format!("{name}_{k}");
        z.get(&key, most).or_else(|e| no(format!("the npz: {e}")))
    };
    if z.names
        .iter()
        .any(|n| n.strip_suffix("_bones") == Some(name))
    {
        let e = "is skinned: its bones place it, so a shape around it would be wrong";
        return no(format!("{} {e}", label(name)));
    }
    let bad = |k: &str, form: &str| no(format!("the npz: {}_{k} isn't {form}", label(name)));
    let points = match get("v", MOST)?.map(|a| (a.shape.len(), a.shape.last().copied(), a.data)) {
        Some((2, Some(3), Data::F32(v))) => v.as_chunks::<3>().0.to_vec(),
        _ => return bad("v", "a float array of n x 3"),
    };
    let world = match get("world", 16)? {
        None => *here,
        Some(a) => match (&a.shape[..], a.data) {
            ([4, 4], Data::F32(v)) => [0, 4, 8].map(|r| [v[r], v[r + 1], v[r + 2], v[r + 3]]),
            _ => return bad("world", "a float array of 4 x 4"),
        },
    };
    let mut s = Source::new(label(name).into_owned(), &points, &world);
    if triangles {
        match get("t", MOST)?.map(|a| (a.shape.len(), a.shape.last().copied(), a.data)) {
            Some((2, Some(3), Data::I32(t))) => s.connect(t.as_chunks::<3>().0, &world)?,
            _ => return bad("t", "an int array of n x 3"),
        }
    }
    Ok(s)
}

/// A note when the shapes of an npz are far from the size or the place of what the node shows.
fn odd_scale<'a>(
    of: impl Iterator<Item = &'a [f32; 3]>,
    seen: impl Iterator<Item = &'a [f32; 3]>,
) -> Option<Note> {
    let ends = |v: &mut dyn Iterator<Item = &'a [f32; 3]>| {
        v.fold([[f32::MAX; 3], [f32::MIN; 3]], |[lo, hi], p| {
            [
                [0, 1, 2].map(|i| lo[i].min(p[i])),
                [0, 1, 2].map(|i| hi[i].max(p[i])),
            ]
        })
    };
    let (mut of, mut seen) = (of, seen);
    let (a, b) = (ends(&mut of), ends(&mut seen));
    if b[0][0] > b[1][0] {
        return None;
    }
    let size = (0..3).map(|i| b[1][i] - b[0][i]).fold(0.0, f32::max);
    let mut both = a.as_flattened().iter().zip(b.as_flattened());
    if both.all(|(x, y)| (x - y).abs() <= size / 4.0) {
        return None;
    }
    let text = |[lo, hi]: [[f32; 3]; 2]| {
        let side = |i: usize| format!("{:.1} to {:.1}", lo[i], hi[i]);
        [0, 1, 2].map(side).join(", ")
    };
    Some(Note::Told(format!(
        "the shapes of the npz are at {} and what the node shows at {} (x, y, z in game units): look whether scale and place are right",
        text(a),
        text(b)
    )))
}
