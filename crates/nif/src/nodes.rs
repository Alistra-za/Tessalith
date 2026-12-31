//! A new file, a new node, the order of a node's children (Note KT), and blocks under another node (Note QB). What
//! moves into a new node or under another one stays where it is in the world.
use crate::blocks::{
    add, all_links, i32_at, moved, name_of, place, reached, Changed, Note, Refused,
};
use crate::geom::av::{read_av_head, AvHead};
use crate::geom::skin_partition::block_cursor;
use crate::graph::{hidden, read_graph, switched_off, NodeGraph, MAX_DEPTH};
use crate::header::Header;
use crate::model::read_model;
use crate::motion::{driven, placed};
use crate::net::{encode_net, read_net};
use crate::rename::user_of;
use crate::schema::{self, is_a, Links};
use crate::text::lossy;
use crate::write::NifDoc;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const KINDS: [&str; 4] = ["BSFadeNode", "NiNode", "NiBillboardNode", "NiSwitchNode"];

/// A node without rotation and with scale 1. Flags and own fields are the ones most of the game's nodes have.
fn body(kind: &str, name: i32, at: [f32; 3], children: &[i32]) -> Vec<u8> {
    let flags: u32 = if kind == "NiSwitchNode" { 14 } else { 0x8000E };
    let mut d = encode_net(name, &[], -1);
    d.extend(flags.to_le_bytes());
    let turn = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let scale = [1.0];
    for v in at.iter().chain(&turn).chain(&scale) {
        d.extend(v.to_le_bytes());
    }
    d.extend((-1i32).to_le_bytes()); // collision object
    d.extend((children.len() as u32).to_le_bytes());
    for c in children {
        d.extend(c.to_le_bytes());
    }
    d.extend(0u32.to_le_bytes()); // effects
    match kind {
        "NiBillboardNode" => d.extend(1u16.to_le_bytes()), // mode
        "NiSwitchNode" => d.extend([3, 0, 0, 0, 0, 0]),    // flags, index
        _ => {}
    }
    d
}

fn known(kind: &str) -> Result<(), Refused> {
    match KINDS.contains(&kind) {
        true => Ok(()),
        false => Err(Refused::NewKind(kind.into())),
    }
}

/// An SE file with one node, its root.
pub fn file(kind: &str, name: &[u8]) -> Result<Vec<u8>, Refused> {
    known(kind)?;
    let mut b = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
    b.extend(0x1402_0007u32.to_le_bytes());
    b.push(1); // little-endian
    for v in [12u32, 0, 100] {
        b.extend(v.to_le_bytes()); // user version, blocks, version of the game
    }
    b.extend([1, 0].repeat(3)); // author and two scripts, empty
    b.extend([0, 0]); // block types
    b.extend([0; 12]); // strings, the longest one, groups
    b.extend([1, 0, 0, 0, 0, 0, 0, 0]); // one root, block 0
    let mut doc = NifDoc::open(&b)?;
    let name = doc.string(name)?;
    doc.append(kind.as_bytes(), body(kind, name, [0.0; 3], &[]))?;
    Ok(doc.bytes())
}

/// Shapes and nodes by name, or `#` and a block number.
pub struct NewNode<'a> {
    pub kind: &'a str,
    pub name: &'a [u8],
    /// Empty: the root.
    pub under: &'a [u8],
    /// From the parent.
    pub at: [f32; 3],
    /// Children of the parent that go into the new node.
    pub holds: &'a [&'a [u8]],
}

/// The block of the node `text` means, by name or `#` and a number; the root for an empty one.
pub fn find(b: &[u8], text: &[u8]) -> Result<u32, Refused> {
    Ok(place(&Header::parse(b)?, b, text)? as u32)
}

/// Where the children of `node` are in the block, and which blocks they are.
fn slots(all: &[Links], node: usize) -> Vec<(usize, i32)> {
    let refs = all[node].refs.iter().filter(|r| r.field == "Children");
    refs.map(|r| (r.at, r.to)).collect()
}

/// The child of `node` that `text` means.
fn child(h: &Header, b: &[u8], all: &[Links], node: usize, text: &[u8]) -> Result<i32, Refused> {
    let of = slots(all, node).into_iter().map(|s| s.1);
    let is_one = |to: &i32| {
        let i = usize::try_from(*to).ok();
        i.is_some_and(|i| i < all.len() && is_a(h.kind(i), "NiAVObject"))
    };
    let of: BTreeSet<i32> = of.filter(is_one).collect();
    let named = |to: &&i32| !text.is_empty() && name_of(h, b, **to as usize) == text;
    let named: Vec<&i32> = of.iter().filter(named).collect();
    match named.as_slice() {
        [one] => return Ok(**one),
        [] => {}
        many => {
            return Err(Refused::Several {
                name: lossy(text),
                found: many.len(),
            })
        }
    }
    let number = of.iter().find(|to| format!("#{to}").as_bytes() == text);
    number.copied().ok_or_else(|| Refused::NotAChild {
        child: lossy(text),
        under: lossy(&name_of(h, b, node)),
    })
}

/// Whether a skin places this shape.
fn skinned(all: &[Links], shape: usize) -> bool {
    let skin = |f: &str| matches!(f, "Skin" | "Skin Instance");
    all[shape].refs.iter().any(|r| skin(r.field) && r.to >= 0)
}

/// `b`, an SE file, with a new node. The children it holds must be children of its parent; their own places change so
/// that nothing in the world moves, and the node takes the place of the first of them.
pub fn add_node(b: &[u8], n: &NewNode) -> Result<Changed, Refused> {
    known(n.kind)?;
    let h = Header::parse(b)?;
    if h.bsver != 100 {
        return Err(Refused::Le);
    }
    let all = all_links(&h, b, false)?;
    let up = place(&h, b, n.under)?;
    let slots = slots(&all, up);
    let held = n.holds.iter().map(|c| child(&h, b, &all, up, c));
    let held: BTreeSet<i32> = held.collect::<Result<_, _>>()?;
    if held.len() > 1 && is_a(h.kind(up), "NiSwitchNode") {
        return Err(Refused::Switch(lossy(&name_of(&h, b, up))));
    }
    let nodes = (0..all.len()).filter(|i| *i != up);
    let shared = nodes.flat_map(|i| all[i].refs.iter().map(move |r| (i, r)));
    let mut shared = shared.filter(|(_, r)| r.field == "Children" && held.contains(&r.to));
    if let Some((i, r)) = shared.next() {
        return Err(Refused::Shared {
            child: lossy(&name_of(&h, b, r.to as usize)),
            other: lossy(&name_of(&h, b, i)),
        });
    }
    let placed = placed(&h, b, &read_model(b)?);
    if let Some((c, by)) = held
        .iter()
        .find_map(|c| Some((c, placed.get(&(*c as u32))?)))
    {
        return Err(Refused::Placed {
            child: lossy(&name_of(&h, b, *c as usize)),
            by: *by,
        });
    }
    // The game takes a name whatever its case.
    let named = |i: usize| name_of(&h, b, i).eq_ignore_ascii_case(n.name);
    let same = |i: &usize| is_a(h.kind(*i), "NiAVObject") && named(*i);
    let same: Vec<usize> = (0..all.len()).filter(same).collect();
    let user = user_of(&h, b, &all, n.name, &same);
    if let Some(by) = user.filter(|_| !same.is_empty()) {
        return Err(Refused::NameInUse {
            name: lossy(n.name),
            by,
        });
    }

    let mut doc = NifDoc::open(b)?;
    let name = doc.string(n.name)?;
    // In the order they had.
    let mut kids: Vec<i32> = vec![];
    for (_, to) in slots.iter().filter(|s| held.contains(&s.1)) {
        if !kids.contains(to) {
            kids.push(*to);
        }
    }
    let new = doc.append(n.kind.as_bytes(), body(n.kind, name, n.at, &kids))?;
    for c in &kids {
        // The translation is behind the flags.
        let at = read_net(&h, b, *c as usize)?.end + 4 - h.offsets()[*c as usize];
        let mut d = doc.block(*c as u32).to_vec();
        for (i, by) in n.at.iter().enumerate() {
            let v = f32::from_bits(i32_at(&d, at + 4 * i) as u32) - by;
            d[at + 4 * i..at + 4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        doc.set_block(*c as u32, d);
    }
    let mut d = doc.block(up as u32).to_vec();
    if held.is_empty() {
        let list = all[up].lists.iter().find(|l| l.field == "Children");
        let list = list.ok_or_else(|| Refused::Under(lossy(n.under)))?;
        d.splice(list.end..list.end, new.to_le_bytes());
        add(&mut d, list.count_at, 1);
    }
    let mut next = new as i32;
    for (at, _) in slots.iter().filter(|s| held.contains(&s.1)) {
        d[*at..at + 4].copy_from_slice(&next.to_le_bytes());
        next = -1;
    }
    doc.set_block(up as u32, d);
    let bytes = doc.bytes();

    let mut notes = moved((&h, b), &bytes, |i| i)?;
    if !same.is_empty() {
        notes.push(Note::NameTwice(lossy(n.name)));
    }
    if let Some(by) = user {
        notes.push(Note::Awaited {
            name: lossy(n.name),
            by,
        });
    }
    // The nearest one from the parent up.
    let g = read_graph(&h, b);
    let above = std::iter::successors(Some(up as u32), |at| g.parent.get(at).copied());
    let mut above = above.take(all.len()).filter_map(|i| {
        let refs = all[i as usize].refs.iter();
        let mut body = refs.filter(|r| r.field == "Collision Object" && r.to >= 0);
        Some((i, body.next()?.to))
    });
    if let Some((node, block)) = above.next().filter(|_| !held.is_empty()) {
        notes.push(Note::Stays {
            node: lossy(&name_of(&h, b, node as usize)),
            block: block as u32,
        });
    }
    let graph = (0..all.len()).find(|i| is_a(h.kind(*i), "BSBehaviorGraphExtraData"));
    if let Some(graph) = graph.filter(|_| n.at != [0.0; 3]) {
        let of = schema::read(&h, b, graph, usize::MAX).unwrap_or_default();
        let file = of.iter().find(|n| n.name == "Behaviour Graph File");
        let file = file.and_then(|n| schema::text(&h.strings, n));
        // It finds a node by its name.
        let by_name = |c: &&i32| {
            let c = **c as usize;
            is_a(h.kind(c), "NiNode") && !name_of(&h, b, c).is_empty()
        };
        let nodes = held.iter().filter(by_name);
        notes.extend(nodes.map(|c| Note::Behaviour {
            file: file.clone().unwrap_or_default(),
            child: lossy(&name_of(&h, b, *c as usize)),
        }));
    }
    let below = reached(&all, held.iter().map(|c| *c as usize), |r| {
        if r.field == "Children" {
            r.to
        } else {
            -1
        }
    });
    let shapes = (0..all.len()).filter(|&i| below[i] && skinned(&all, i));
    notes.extend(shapes.map(|i| Note::Skinned(lossy(&name_of(&h, b, i)))));
    Ok(Changed {
        bytes,
        removed: vec![],
        added: vec![(new, n.kind.into())],
        notes,
    })
}

/// `b` with the children `first` of `node` before its others, in this order. An empty place stays where it is: a switch
/// counts it.
pub fn order(b: &[u8], node: &[u8], first: &[&[u8]]) -> Result<Changed, Refused> {
    let h = Header::parse(b)?;
    let all = all_links(&h, b, false)?;
    let node = place(&h, b, node)?;
    let slots: Vec<(usize, i32)> = slots(&all, node).into_iter().filter(|s| s.1 >= 0).collect();
    let mut rest: Vec<i32> = slots.iter().map(|s| s.1).collect();
    let mut sorted = vec![];
    for text in first {
        let c = child(&h, b, &all, node, text)?;
        if let Some(i) = rest.iter().position(|r| *r == c) {
            sorted.push(rest.remove(i));
        }
    }
    sorted.extend(rest);
    let mut doc = NifDoc::open(b)?;
    for ((at, _), to) in slots.iter().zip(&sorted) {
        doc.patch(node as u32, *at, &to.to_le_bytes())?;
    }
    let bytes = doc.bytes();
    Ok(Changed {
        notes: moved((&h, b), &bytes, |i| i)?,
        bytes,
        ..Changed::default()
    })
}

/// What [`move_nodes`] is asked: nodes and shapes by name, or `#` and a block number.
pub struct Move<'a> {
    pub blocks: &'a [&'a [u8]],
    /// The node they go under.
    pub under: &'a [u8],
    /// Keep the numbers, not the place in the world.
    pub keep_local: bool,
}

/// The node or shape that `text` means.
fn object(h: &Header, b: &[u8], text: &[u8]) -> Result<u32, Refused> {
    let objects = || (0..h.sizes.len()).filter(|&i| is_a(h.kind(i), "NiAVObject"));
    let named: Vec<usize> = objects()
        .filter(|&i| !text.is_empty() && name_of(h, b, i) == text)
        .collect();
    match named.as_slice() {
        [one] => return Ok(*one as u32),
        [] => {}
        many => {
            return Err(Refused::Several {
                name: lossy(text),
                found: many.len(),
            })
        }
    }
    let number = text.strip_prefix(b"#");
    let number = number.and_then(|n| std::str::from_utf8(n).ok()?.parse().ok());
    number
        .and_then(|n: usize| objects().find(|&i| i == n))
        .map(|i| i as u32)
        .ok_or_else(|| Refused::Move(format!("the file has no node or shape {}", lossy(text))))
}

/// `b`, an SE file, with the blocks under another node.
pub fn move_nodes(b: &[u8], m: &Move) -> Result<Changed, Refused> {
    let h = Header::parse(b)?;
    let under = place(&h, b, m.under)? as u32;
    let moves = m.blocks.iter().map(|t| Ok((object(&h, b, t)?, under)));
    let moves = moves.collect::<Result<Vec<_>, Refused>>()?;
    rearrange(b, &moves, m.keep_local, true)
}

type Mat3 = [[f64; 3]; 3];

/// Where something is: `linear` is the turn and `scale` together.
#[derive(Clone, Copy)]
struct World {
    linear: Mat3,
    scale: f64,
    at: [f64; 3],
}

fn times(a: &Mat3, b: &Mat3) -> Mat3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn turned(a: &Mat3, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| (0..3).map(|k| a[i][k] * v[k]).sum())
}

fn determinant(a: &Mat3) -> f64 {
    let [x, y, z] = a;
    x[0] * (y[1] * z[2] - y[2] * z[1]) - x[1] * (y[0] * z[2] - y[2] * z[0])
        + x[2] * (y[0] * z[1] - y[1] * z[0])
}

fn inverse(a: &Mat3) -> Option<Mat3> {
    let d = determinant(a);
    let cofactor = |i: usize, j: usize| {
        let (r, s) = ((i + 1) % 3, (i + 2) % 3);
        let (c, e) = ((j + 1) % 3, (j + 2) % 3);
        a[r][c] * a[s][e] - a[r][e] * a[s][c]
    };
    let out = [0, 1, 2].map(|i| [0, 1, 2].map(|j| cofactor(j, i) / d));
    out.as_flattened()
        .iter()
        .all(|v| v.is_finite())
        .then_some(out)
}

/// The nodes and shapes of a file and what is above each.
struct Tree<'a> {
    h: &'a Header,
    b: &'a [u8],
    /// Block -> every place in a children list that names it: the node, and where in its block.
    held: HashMap<u32, Vec<(u32, usize)>>,
    roots: Vec<i32>,
}

impl Tree<'_> {
    fn label(&self, block: u32) -> String {
        match name_of(self.h, self.b, block as usize) {
            n if n.is_empty() => format!("block {block}"),
            n => lossy(&n),
        }
    }

    fn head(&self, block: u32) -> Option<AvHead> {
        let mut c = block_cursor(self.h, self.b, block as usize).ok()?;
        read_av_head(&mut c).ok()
    }

    /// The one node above `block`.
    fn parent(&self, block: u32) -> Result<Option<u32>, Refused> {
        match self.held.get(&block).map(Vec::as_slice) {
            None => Ok(None),
            Some([(p, _)]) => Ok(Some(*p)),
            Some(_) => Err(Refused::Move(format!(
                "{} is a child in more than one place, so where it is can't be told",
                self.label(block)
            ))),
        }
    }

    /// `block` and the nodes above it, up to the root.
    fn chain(&self, block: u32) -> Result<Vec<u32>, Refused> {
        let mut chain = vec![block];
        let mut seen = BTreeSet::from([block]);
        let mut at = block;
        while let Some(up) = self.parent(at)? {
            if !seen.insert(up) || chain.len() > MAX_DEPTH {
                return Err(Refused::Move(format!(
                    "{} is in a ring of nodes, so where it is can't be told",
                    self.label(block)
                )));
            }
            chain.push(up);
            at = up;
        }
        match self.roots.contains(&(at as i32)) {
            true => Ok(chain),
            false => Err(Refused::Move(format!(
                "no node holds {}, so where it is can't be told",
                self.label(at)
            ))),
        }
    }

    fn world(&self, block: u32) -> Result<World, Refused> {
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let mut w = World {
            linear: identity,
            scale: 1.0,
            at: [0.0; 3],
        };
        for n in self.chain(block)?.into_iter().rev() {
            let lost = || {
                Refused::Move(format!(
                    "the place of {} can't be read or is no number",
                    self.label(n)
                ))
            };
            let head = self.head(n).ok_or_else(lost)?;
            let m = head.transform;
            if !m.as_flattened().iter().all(|v| v.is_finite()) {
                return Err(lost());
            }
            let own = [0, 1, 2].map(|i| [0, 1, 2].map(|j| f64::from(m[i][j])));
            let at = turned(&w.linear, [0, 1, 2].map(|i| f64::from(m[i][3])));
            w.at = [0, 1, 2].map(|i| w.at[i] + at[i]);
            w.linear = times(&w.linear, &own);
            w.scale *= f64::from(head.scale);
        }
        Ok(w)
    }

    /// The translation, rotation and scale that put `child` under `to` where it is now.
    fn local(&self, child: u32, to: u32) -> Result<[f32; 13], Refused> {
        let (of, up) = (self.world(child)?, self.world(to)?);
        let zero = |block| {
            Refused::Move(format!(
                "{} has scale 0 or is below such a node",
                self.label(block)
            ))
        };
        if of.scale == 0.0 {
            return Err(zero(child));
        }
        let back = inverse(&up.linear).filter(|_| up.scale != 0.0);
        let back = back.ok_or_else(|| zero(to))?;
        // The stored scales multiply; taking it from the matrix would round a plain 1 away.
        let scale = of.scale / up.scale;
        let turn = times(&back, &of.linear).map(|r| r.map(|v| v / scale));
        let square = times(&turn, &[0, 1, 2].map(|i| [0, 1, 2].map(|j| turn[j][i])));
        let off = (0..9).any(|k| {
            let want = f64::from(u8::from(k / 3 == k % 3));
            (square[k / 3][k % 3] - want).abs() > 0.01
        });
        if off || determinant(&turn) < 0.0 {
            return Err(Refused::Move(format!(
                "the rotations around {} and {} are skewed or mirrored, so its place can't be told",
                self.label(child),
                self.label(to)
            )));
        }
        let at = turned(&back, [0, 1, 2].map(|i| of.at[i] - up.at[i]));
        let mut out = [0.0f32; 13];
        for i in 0..3 {
            out[i] = at[i] as f32;
            for j in 0..3 {
                out[3 + 3 * i + j] = turn[i][j] as f32;
            }
        }
        out[12] = scale as f32;
        match out.iter().all(|v| v.is_finite()) {
            true => Ok(out),
            false => Err(zero(to)),
        }
    }
}

/// Whether a place, turn and scale in the numbers of the old parent `was` give something else below `is`.
fn reads_otherwise(was: &World, is: &World) -> [bool; 3] {
    // A number that is none counts as different.
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-5 * a.abs().max(1.0);
    let turn = (0..9).all(|k| {
        same(
            was.linear[k / 3][k % 3] / was.scale,
            is.linear[k / 3][k % 3] / is.scale,
        )
    });
    let scale = same(was.scale, is.scale);
    // A distance, however far from the origin it is.
    let place = turn && scale && (0..3).all(|i| (was.at[i] - is.at[i]).abs() <= 1e-4);
    [!place, !turn, !scale]
}

/// The nodes above `block`.
fn above(g: &NodeGraph, block: u32) -> BTreeSet<u32> {
    let up = std::iter::successors(g.parent.get(&block).copied(), |at| {
        g.parent.get(at).copied()
    });
    up.take(MAX_DEPTH).collect()
}

/// The nearest node with collision above `block`, and the collision object.
fn covered(all: &[Links], g: &NodeGraph, block: u32) -> Option<(u32, u32)> {
    let above = std::iter::successors(g.parent.get(&block).copied(), |at| {
        g.parent.get(at).copied()
    });
    let mut above = above.take(MAX_DEPTH).filter_map(|i| {
        let refs = all.get(i as usize)?.refs.iter();
        let mut of = refs.filter(|r| r.field == "Collision Object" && r.to >= 0);
        Some((i, of.next()?.to as u32))
    });
    above.next()
}

/// The nearest node above `block` that turns to the camera.
fn billboard(h: &Header, g: &NodeGraph, block: u32) -> Option<u32> {
    let above = std::iter::successors(g.parent.get(&block).copied(), |at| {
        g.parent.get(at).copied()
    });
    let mut above = above.take(MAX_DEPTH);
    above.find(|&i| is_a(h.kind(i as usize), "NiBillboardNode"))
}

/// Whether a constraint holds the rigid body of the node's collision.
fn constrained(h: &Header, all: &[Links], node: u32) -> bool {
    let named = |from: usize, field: &str| {
        let hit = all.get(from)?.refs.iter().find(|r| r.field == field)?;
        usize::try_from(hit.to).ok()
    };
    let body = named(node as usize, "Collision Object").and_then(|o| named(o, "Body"));
    body.is_some_and(|body| {
        (0..all.len()).any(|i| {
            h.kind(i).windows(10).any(|w| w == b"Constraint")
                && all[i].refs.iter().any(|r| r.to == body as i32)
        })
    })
}

/// `b`, an SE file, with each block of `moves` under the node beside it. All at once: what is above a new parent may
/// move too. `behaviour`: the new parents are not the skeleton's, so a behaviour graph gets a note.
pub fn rearrange(
    b: &[u8],
    moves: &[(u32, u32)],
    keep_local: bool,
    behaviour: bool,
) -> Result<Changed, Refused> {
    let h = Header::parse(b)?;
    if h.bsver != 100 {
        return Err(Refused::Le);
    }
    let all = all_links(&h, b, false)?;
    let mut held: HashMap<u32, Vec<(u32, usize)>> = HashMap::new();
    for i in 0..all.len() {
        for (at, to) in slots(&all, i) {
            if let Some(to) = u32::try_from(to).ok().filter(|&t| (t as usize) < all.len()) {
                held.entry(to).or_default().push((i as u32, at));
            }
        }
    }
    let roots = h.roots(b)?;
    let tree = Tree {
        h: &h,
        b,
        held,
        roots,
    };
    // Block -> new parent, without what has it already.
    let mut to: BTreeMap<u32, u32> = BTreeMap::new();
    let mut order = vec![];
    for &(child, under) in moves {
        if tree.roots.contains(&(child as i32)) {
            return Err(Refused::Move(format!(
                "{} is the root of the file",
                tree.label(child)
            )));
        }
        tree.chain(child)?;
        if tree.parent(child)? != Some(under) && to.insert(child, under).is_none() {
            order.push(child);
        }
    }
    for &child in &order {
        let mut seen = BTreeSet::new();
        let mut at = child;
        while seen.insert(at) {
            let up = match to.get(&at) {
                Some(&up) => up,
                None => match tree.parent(at)? {
                    Some(up) => up,
                    None => break,
                },
            };
            if up == child {
                return Err(Refused::Move(format!(
                    "{} would be below itself",
                    tree.label(child)
                )));
            }
            at = up;
        }
    }

    let switch = |node: u32| is_a(h.kind(node as usize), "NiSwitchNode");
    let graph = (0..all.len()).find(|i| is_a(h.kind(*i), "BSBehaviorGraphExtraData"));
    let graph = graph.filter(|_| behaviour).map(|graph| {
        let of = schema::read(&h, b, graph, usize::MAX).unwrap_or_default();
        let file = of.iter().find(|n| n.name == "Behaviour Graph File");
        let file = file.and_then(|n| schema::text(&h.strings, n));
        file.unwrap_or_default()
    });
    let driven = driven(&h, b, &read_model(b)?);
    let mut doc = NifDoc::open(b)?;
    let mut notes = vec![];
    let mut told = |text: String| notes.push(Note::Told(text));

    // The children lists first: a moved node's own numbers lie before its list, so they stay where they are.
    let parents: BTreeSet<u32> = order
        .iter()
        .flat_map(|c| [tree.held[c][0].0, to[c]])
        .collect();
    for &node in &parents {
        let mut d = doc.block(node).to_vec();
        let new: Vec<u32> = order.iter().copied().filter(|c| to[c] == node).collect();
        let lost = order.iter().filter(|c| tree.held[*c][0].0 == node);
        let mut lost: Vec<usize> = lost.map(|c| tree.held[c][0].1).collect();
        lost.sort_unstable();
        let list = all[node as usize]
            .lists
            .iter()
            .find(|l| l.field == "Children");
        let list = list.ok_or_else(|| Refused::Under(tree.label(node)))?;
        let bytes: Vec<u8> = new.iter().flat_map(|c| (*c as i32).to_le_bytes()).collect();
        d.splice(list.end..list.end, bytes);
        let mut count = new.len() as i32;
        for &at in lost.iter().rev() {
            if switch(node) {
                d[at..at + 4].copy_from_slice(&(-1i32).to_le_bytes());
            } else {
                d.drain(at..at + 4);
                count -= 1;
            }
        }
        add(&mut d, list.count_at, count);
        doc.set_block(node, d);
    }

    let g = read_graph(&h, b);
    for &child in &order {
        let (from, under) = (tree.held[&child][0].0, to[&child]);
        let name = tree.label(child);
        if !keep_local {
            let local = tree.local(child, under)?;
            // The translation is behind the flags.
            let at = read_net(&h, b, child as usize)?.end + 4 - h.offsets()[child as usize];
            let mut d = doc.block(child).to_vec();
            for (i, v) in local.iter().enumerate() {
                d[at + 4 * i..at + 4 * i + 4].copy_from_slice(&v.to_le_bytes());
            }
            doc.set_block(child, d);
        } else {
            let (was, is) = (tree.world(from)?, tree.world(under)?);
            if was.linear != is.linear || was.at != is.at {
                told(format!(
                    "{name}: keeps its numbers, so it is elsewhere in the world now"
                ));
            }
        }
        if switch(from) {
            told(format!(
                "{name}: {} counts its places, so its place there stays empty",
                tree.label(from)
            ));
        }
        if switch(under) {
            told(format!(
                "{name}: {} shows one child, by its number, and this is its last now",
                tree.label(under)
            ));
        }
        if let Some(d) = driven.get(&child).filter(|d| d.sets != [false; 3]) {
            let (was, is) = (tree.world(from)?, tree.world(under)?);
            let otherwise = reads_otherwise(&was, &is);
            if let Some(i) = (0..3).find(|&i| d.sets[i] && otherwise[i]) {
                told(format!(
                    "{name}: a clip or controller (block {}) sets its place, turn or scale, by numbers from its old parent",
                    d.by[i]
                ));
            }
        }
        if constrained(&h, &all, child) {
            told(format!("{name}: a constraint holds its collision"));
        }
        let node = is_a(h.kind(child as usize), "NiNode");
        if let Some(file) = graph.as_ref().filter(|_| node) {
            told(format!(
                "{file} may set the place of {name}, by numbers from its old parent"
            ));
        }
    }
    let bytes = doc.bytes();
    let new = Header::parse(&bytes)?;
    let now = read_graph(&new, &bytes);
    for &child in &order {
        let name = tree.label(child);
        let was = covered(&all, &g, child);
        if let Some((node, block)) = was.filter(|w| covered(&all, &now, child) != Some(*w)) {
            told(format!(
                "{name}: the collision in block {block} stays on {}, which it is no longer below",
                tree.label(node)
            ));
        }
        let gone = |g: &NodeGraph, h: &Header, b: &[u8]| {
            hidden(g, h, b, child) || switched_off(g, h, b, child)
        };
        let is = gone(&now, &new, &bytes);
        if gone(&g, &h, b) != is {
            let what = if is { "isn't" } else { "is" };
            told(format!(
                "{name}: {what} shown now, as the nodes above it have it"
            ));
        }
        let (was, is) = (above(&g, child), above(&now, child));
        for (nodes, other, into) in [(&is, &was, true), (&was, &is, false)] {
            for &node in nodes.difference(other) {
                let Some(d) = driven.get(&node) else { continue };
                let of = tree.label(node);
                if d.moves {
                    told(match into {
                        true => format!("{name}: can move with {of} in a clip or controller"),
                        false => {
                            format!("{name}: can no longer move with {of} in a clip or controller")
                        }
                    });
                }
                if d.shows {
                    told(match into {
                        true => {
                            format!("{name}: can show and hide with {of} in a clip or controller")
                        }
                        false => format!(
                            "{name}: can no longer show and hide with {of} in a clip or controller"
                        ),
                    });
                }
            }
        }
        let (was, is) = (billboard(&h, &g, child), billboard(&new, &now, child));
        match (was, is) {
            (was, Some(on)) if was != Some(on) => told(format!(
                "{name}: turns with {} to the camera in game now",
                tree.label(on)
            )),
            (Some(off), None) => told(format!(
                "{name}: no longer turns with {} to the camera in game",
                tree.label(off)
            )),
            _ => {}
        }
    }
    notes.extend(moved((&h, b), &bytes, |i| i)?);
    Ok(Changed {
        bytes,
        notes,
        ..Changed::default()
    })
}
