//! A new file, a new node, and the order of a node's children (Note KT). What a new node holds stays where it is in
//! the world.
use crate::blocks::{
    add, all_links, i32_at, moved, name_of, place, reached, Changed, Note, Refused,
};
use crate::graph::read_graph;
use crate::header::Header;
use crate::model::read_model;
use crate::motion::placed;
use crate::net::{encode_net, read_net};
use crate::rename::user_of;
use crate::schema::{self, is_a, Links};
use crate::text::lossy;
use crate::write::NifDoc;
use std::collections::BTreeSet;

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
    Ok(parent(&Header::parse(b)?, b, text)? as u32)
}

/// The node `text` means; the root for an empty one.
fn parent(h: &Header, b: &[u8], text: &[u8]) -> Result<usize, Refused> {
    let root = h.roots(b)?.first().map(|r| format!("#{r}"));
    match root.filter(|_| text.is_empty()) {
        Some(root) => place(h, b, root.as_bytes()),
        None => place(h, b, text),
    }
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
    let up = parent(&h, b, n.under)?;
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
    let node = parent(&h, b, node)?;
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
