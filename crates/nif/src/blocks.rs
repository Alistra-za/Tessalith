//! Removes a block, or copies one from another file, with what only it uses (Note KC). Both read every block of the
//! file with the layout table and refuse a file with a block it can't read: a ref nobody sees would break the mesh.
use crate::graph::index3d;
use crate::header::Header;
use crate::net::read_net;
use crate::schema::{is_a, links, Link, Links};
use crate::text::lossy;
use crate::write::{NifDoc, WriteError};
use crate::NifError;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changed {
    pub bytes: Vec<u8>,
    /// Block numbers of the source, and types.
    pub removed: Vec<(u32, String)>,
    /// Block numbers of `bytes`, and types.
    pub added: Vec<(u32, String)>,
    pub notes: Vec<Note>,
}

/// What the author must know, though the file is right.
#[derive(Debug, Clone, PartialEq)]
pub enum Note {
    /// A shape's 3D index moved: a plugin's alternate textures name shapes by it.
    Index3d { shape: String, was: u32, now: u32 },
    /// The change brought a name the file has already.
    NameTwice(String),
    /// Block `by` goes by the name of a new node, which the file didn't have.
    Awaited { name: String, by: u32 },
    /// The behaviour `file` may set the place of `child`, which a new node holds now.
    Behaviour { file: String, child: String },
    /// The collision object in `block` is no child, so it stays with `node`.
    Stays { node: String, block: u32 },
    /// A new node holds this shape, which a skin places.
    Skinned(String),
    /// What was made or changed, in words.
    Told(String),
}

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum Refused {
    #[error("{0}")]
    Nif(#[from] NifError),
    /// `into`: in the file that is copied into.
    #[error("block {block} ({kind}) can't be read, so a link in it could break: {why}")]
    RawBlock {
        into: bool,
        block: u32,
        kind: String,
        why: String,
    },
    #[error("there is no block {0}")]
    NoBlock(u32),
    #[error("block {0} is the root of the file")]
    Root(u32),
    #[error("block {by} ({by_kind}) still needs block {block}, in {field}")]
    StillUsed {
        block: u32,
        by: u32,
        by_kind: String,
        field: String,
    },
    #[error("one file is for Skyrim LE and the other for SE")]
    Versions,
    #[error("the file has no node {0}")]
    Under(String),
    #[error("{found} blocks have the name {name:?}; give the number of one, as #12")]
    Several { name: String, found: usize },
    #[error("{child} is no child of {under}")]
    NotAChild { child: String, under: String },
    #[error("{child} is a child of {other} too, and would move there")]
    Shared { child: String, other: String },
    #[error("a clip or controller (block {by}) sets the place of {child}, by numbers that would be wrong in a new node")]
    Placed { child: String, by: u32 },
    #[error("{0} shows one child, by its number: a node can hold only one of them")]
    Switch(String),
    #[error("block {by} goes by the name {name:?}, which the file has already")]
    NameInUse { name: String, by: u32 },
    #[error("{0} is none of the nodes that can be made")]
    NewKind(String),
    #[error("a mesh for Skyrim LE; only one for SE can be changed so")]
    Le,
    #[error("a {0} can't be copied by itself; copy the shape or node that uses it")]
    Kind(String),
    #[error("{path} names {name:?}, and {found} blocks of the other file fit")]
    Target {
        path: String,
        name: String,
        found: usize,
    },
    #[error("block {block} ({kind}) works on block {target}, which would not be copied")]
    Outside {
        block: u32,
        kind: String,
        target: u32,
    },
    /// Why the clips can't be changed so.
    #[error("{0}")]
    Clip(String),
    /// Why this collision can't be made.
    #[error("{0}")]
    Collision(String),
    #[error("{0}")]
    Limit(String),
    /// Why a block can't go under another node.
    #[error("{0}")]
    Move(String),
    /// Why this shape can't be made or changed so.
    #[error("{0}")]
    Shape(String),
}

impl From<WriteError> for Refused {
    fn from(e: WriteError) -> Refused {
        match e {
            WriteError::Nif(e) => Refused::Nif(e),
            e => Refused::Limit(e.to_string()),
        }
    }
}

/// Every block's links, or the first block that can't be read.
pub(crate) fn all_links(h: &Header, b: &[u8], into: bool) -> Result<Vec<Links>, Refused> {
    h.check_file_length(b)?;
    let one = |i| {
        links(h, b, i).map_err(|e| Refused::RawBlock {
            into,
            block: i as u32,
            kind: lossy(h.kind(i)),
            why: e.to_string(),
        })
    };
    (0..h.sizes.len()).map(one).collect()
}

fn block_at(to: i32) -> Option<usize> {
    usize::try_from(to).ok()
}

/// What `from` reaches by the refs that own, itself included. `turn` gives where a ref leads instead.
pub(crate) fn reached(
    all: &[Links],
    from: impl IntoIterator<Item = usize>,
    turn: impl Fn(&Link) -> i32,
) -> Vec<bool> {
    let mut seen = vec![false; all.len()];
    let mut todo: Vec<usize> = from.into_iter().filter(|&i| i < all.len()).collect();
    while let Some(i) = todo.pop() {
        if !std::mem::replace(&mut seen[i], true) {
            let owned = all[i].refs.iter().filter(|r| r.owns);
            todo.extend(
                owned
                    .filter_map(|r| block_at(turn(r)))
                    .filter(|&i| i < all.len()),
            );
        }
    }
    seen
}

/// Whether a block works without what this field names. Not a skin: the shape's vertices are in it, and the game
/// crashes on a skinned shader without one.
fn can_be_empty(kind: &[u8], link: &Link) -> bool {
    let plain = link.path == link.field || link.path.starts_with(&format!("{}[", link.field));
    let field = match link.field {
        "Children" | "Effects" | "Extra Data List" => true,
        "Controller" | "Next Controller" | "Collision Object" => true,
        "Shader Property" | "Alpha Property" => is_a(kind, "NiAVObject"),
        _ => false,
    };
    link.owns && plain && field
}

pub(crate) fn name_of(h: &Header, b: &[u8], block: usize) -> Vec<u8> {
    let name = read_net(h, b, block).ok().and_then(|n| h.string(n.name));
    name.unwrap_or_default().to_vec()
}

/// A shape's name for a message.
fn label(h: &Header, b: &[u8], block: usize) -> String {
    match name_of(h, b, block) {
        n if n.is_empty() => format!("block {block}"),
        n => lossy(&n),
    }
}

/// The shapes whose 3D index differs. `new` gives a block's number in the new file.
pub(crate) fn moved(
    old: (&Header, &[u8]),
    new: &[u8],
    number: impl Fn(u32) -> u32,
) -> Result<Vec<Note>, NifError> {
    let (h, b) = old;
    let now = index3d(&Header::parse(new)?, new);
    let notes = index3d(h, b).into_iter().filter_map(|(block, was)| {
        let now = *now.get(&number(block))?;
        let shape = || label(h, b, block as usize);
        (now != was).then(|| Note::Index3d {
            shape: shape(),
            was,
            now,
        })
    });
    Ok(notes.collect())
}

/// `b` without `block` and what only it used. The places that named it are emptied; one that can't be stops the
/// whole change. A removed controller leaves its place to the next one.
pub fn remove(b: &[u8], block: u32) -> Result<Changed, Refused> {
    let h = Header::parse(b)?;
    let all = all_links(&h, b, false)?;
    let n = block as usize;
    if n >= all.len() {
        return Err(Refused::NoBlock(block));
    }
    let roots = h.roots(b)?;
    if roots.contains(&(block as i32)) {
        return Err(Refused::Root(block));
    }
    let next = all[n].refs.iter().find(|r| r.path == "Next Controller");
    let next = next.map_or(-1, |r| r.to);
    let next = if next == block as i32 { -1 } else { next };
    let turn = |r: &Link| match (r.to == block as i32, r.field) {
        (false, _) => r.to,
        (true, "Controller" | "Next Controller") => next,
        (true, _) => -1,
    };

    let root_blocks = || roots.iter().filter_map(|&r| block_at(r));
    let before = reached(&all, root_blocks(), |r| r.to);
    let below = reached(&all, [n], |r| r.to);
    // What nothing reached before stays, with what it uses.
    let orphans = (0..all.len()).filter(|&i| !before[i] && !below[i]);
    let keep = reached(&all, root_blocks().chain(orphans), turn);

    for i in (0..all.len()).filter(|&i| keep[i]) {
        for r in &all[i].refs {
            let gone = block_at(r.to).filter(|&t| !keep[t]);
            if gone.is_some_and(|t| t != n || !can_be_empty(h.kind(i), r)) {
                return Err(Refused::StillUsed {
                    block: r.to as u32,
                    by: i as u32,
                    by_kind: lossy(h.kind(i)),
                    field: r.path.clone(),
                });
            }
        }
    }

    let mut doc = NifDoc::open(b)?;
    for i in (0..all.len()).filter(|&i| keep[i]) {
        let named = all[i].refs.iter().filter(|r| r.to == block as i32);
        // From the last one, so that an entry taken out moves none that is still to come.
        for r in named.rev() {
            let list = all[i].lists.iter().find(|l| l.field == r.field);
            match list.filter(|_| r.field == "Extra Data List") {
                Some(l) => {
                    let mut d = doc.block(i as u32).to_vec();
                    d.drain(r.at..r.at + 4);
                    add(&mut d, l.count_at, -1);
                    doc.set_block(i as u32, d);
                }
                None => doc.patch(i as u32, r.at, &turn(r).to_le_bytes())?,
            }
        }
    }
    let cut = doc.bytes();
    let ch = Header::parse(&cut)?;
    let refs = all_links(&ch, &cut, false)?;
    let refs: Vec<Vec<usize>> = refs
        .iter()
        .map(|l| l.refs.iter().map(|r| r.at).collect())
        .collect();
    let bytes = drop_blocks(&cut, &ch, &keep, &refs, &roots);

    let number = |old: u32| keep[..old as usize].iter().filter(|k| **k).count() as u32;
    let staying = |old: u32| {
        if keep[old as usize] {
            number(old)
        } else {
            u32::MAX
        }
    };
    let removed = (0..all.len()).filter(|&i| !keep[i]);
    Ok(Changed {
        notes: moved((&h, b), &bytes, staying)?,
        removed: removed.map(|i| (i as u32, lossy(h.kind(i)))).collect(),
        added: vec![],
        bytes,
    })
}

/// Adds `n` to the count at `at`.
pub(crate) fn add(d: &mut [u8], at: usize, n: i32) {
    if let Some(c) = d.get_mut(at..at + 4) {
        let v = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        c.copy_from_slice(&v.wrapping_add_signed(n).to_le_bytes());
    }
}

/// `bytes` without the blocks that were used in the file whose links `old` are, and that nothing uses any more; and
/// which stay. What nothing used before stays, with what it uses.
pub(crate) fn sweep(bytes: Vec<u8>, old: &[Links]) -> Result<(Vec<u8>, Vec<bool>), Refused> {
    let h = Header::parse(&bytes)?;
    let now = all_links(&h, &bytes, false)?;
    let roots = h.roots(&bytes)?;
    let from = || roots.iter().filter_map(|&r| block_at(r));
    let before = reached(old, from(), |r| r.to);
    let orphans = (0..old.len()).filter(|&i| !before[i]);
    let keep = reached(&now, from().chain(orphans), |r| r.to);
    if keep.iter().all(|k| *k) {
        return Ok((bytes, keep));
    }
    for (i, l) in now.iter().enumerate().filter(|(i, _)| keep[*i]) {
        let gone = |to: i32| block_at(to).is_some_and(|t| t < keep.len() && !keep[t]);
        if let Some(r) = l.refs.iter().find(|r| gone(r.to)) {
            return Err(Refused::StillUsed {
                block: r.to as u32,
                by: i as u32,
                by_kind: lossy(h.kind(i)),
                field: r.path.clone(),
            });
        }
    }
    let refs: Vec<Vec<usize>> = now
        .iter()
        .map(|l| l.refs.iter().map(|r| r.at).collect())
        .collect();
    let bytes = drop_blocks(&bytes, &h, &keep, &refs, &roots);
    Ok((bytes, keep))
}

/// `b` with only the blocks of `keep`, their refs (`refs`: offsets in each block) and `roots` renumbered, and unused
/// block types dropped. Leftover strings stay. No kept block may name a dropped one.
pub(crate) fn drop_blocks(
    b: &[u8],
    h: &Header,
    keep: &[bool],
    refs: &[Vec<usize>],
    roots: &[i32],
) -> Vec<u8> {
    let n = keep.len();
    // old index -> new index, kept blocks only
    let mut new = vec![u32::MAX; n];
    let mut next = 0u32;
    for k in (0..n).filter(|&k| keep[k]) {
        new[k] = next;
        next += 1;
    }
    let renum = |r: i32| match block_at(r) {
        Some(i) if i < n => new[i] as i32,
        _ => r,
    };
    // one pass over the kept blocks, one over the types (a hostile header lists up to 65535 types)
    let mut used = vec![false; h.block_types.len()];
    for k in (0..n).filter(|&k| keep[k]) {
        used[h.type_index[k] as usize] = true;
    }
    let mut type_new = vec![0u16; used.len()];
    let mut nt = 0u16;
    for t in (0..used.len()).filter(|&t| used[t]) {
        type_new[t] = nt;
        nt += 1;
    }
    let strings_at =
        h.prefix_end + 2 + h.block_types.iter().map(|t| 4 + t.len()).sum::<usize>() + 6 * n;
    let mut out = b[..h.prefix_end].to_vec();
    out[h.nblocks_at..h.nblocks_at + 4].copy_from_slice(&next.to_le_bytes());
    out.extend(nt.to_le_bytes());
    for t in (0..used.len()).filter(|&t| used[t]) {
        out.extend((h.block_types[t].len() as u32).to_le_bytes());
        out.extend(&h.block_types[t]);
    }
    for k in (0..n).filter(|&k| keep[k]) {
        let raw = h.type_index_raw[k];
        out.extend((type_new[(raw & 0x7FFF) as usize] | (raw & 0x8000)).to_le_bytes());
    }
    for k in (0..n).filter(|&k| keep[k]) {
        out.extend(h.sizes[k].to_le_bytes());
    }
    out.extend_from_slice(&b[strings_at..h.data_start]);
    for k in (0..n).filter(|&k| keep[k]) {
        let mut d = b[h.offsets[k]..h.offsets[k] + h.sizes[k] as usize].to_vec();
        for &at in &refs[k] {
            let r = renum(i32_at(&d, at));
            d[at..at + 4].copy_from_slice(&r.to_le_bytes());
        }
        out.extend(d);
    }
    out.extend((roots.len() as u32).to_le_bytes());
    for r in roots {
        out.extend(renum(*r).to_le_bytes());
    }
    out
}

pub(crate) fn i32_at(d: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(d[at..at + 4].try_into().unwrap())
}

/// The node that `under` means: a name, or `#` and a block number; the root for an empty one.
pub(crate) fn place(h: &Header, b: &[u8], under: &[u8]) -> Result<usize, Refused> {
    let root = h.roots(b)?.first().map(|r| format!("#{r}").into_bytes());
    let under = match &root {
        Some(root) if under.is_empty() => root,
        _ => under,
    };
    let refused = || Refused::Under(lossy(under));
    let nodes = || (0..h.sizes.len()).filter(|&i| is_a(h.kind(i), "NiNode"));
    let named: Vec<usize> = nodes()
        .filter(|&i| !under.is_empty() && name_of(h, b, i) == under)
        .collect();
    match named.as_slice() {
        [one] => return Ok(*one),
        [] => {}
        many => {
            return Err(Refused::Several {
                name: lossy(under),
                found: many.len(),
            })
        }
    }
    let number = under
        .strip_prefix(b"#")
        .and_then(|n| std::str::from_utf8(n).ok()?.parse().ok());
    number
        .and_then(|n: usize| nodes().find(|&i| i == n))
        .ok_or_else(refused)
}

/// `to` with `block` of `from` and all it owns, under the node `under`: a name, or `#` and a block number, or empty for the root. A shape or
/// node goes into the children, extra data into its own list. A pointer out of the copy (a bone) goes to the block of
/// the same name in `to`.
pub fn copy(from: &[u8], block: u32, to: &[u8], under: &[u8]) -> Result<Changed, Refused> {
    let (ha, hb) = (Header::parse(from)?, Header::parse(to)?);
    let (la, lb) = (all_links(&ha, from, false)?, all_links(&hb, to, true)?);
    if ha.bsver != hb.bsver {
        return Err(Refused::Versions);
    }
    let n = block as usize;
    if n >= la.len() {
        return Err(Refused::NoBlock(block));
    }
    let field = match ha.kind(n) {
        k if is_a(k, "NiAVObject") => "Children",
        k if is_a(k, "NiExtraData") => "Extra Data List",
        k => return Err(Refused::Kind(lossy(k))),
    };
    let node = place(&hb, to, under)?;
    let list = lb[node].lists.iter().find(|l| l.field == field);
    let list = list.ok_or_else(|| Refused::Under(lossy(under)))?;

    // In the order of `from`: collision blocks come before the ones that use them.
    let set = reached(&la, [n], |r| r.to);
    let set: Vec<usize> = (0..la.len()).filter(|&i| set[i]).collect();
    let number: BTreeMap<usize, u32> = set.iter().copied().zip(hb.sizes.len() as u32..).collect();
    let root =
        |h: &Header, b: &[u8]| Ok::<_, NifError>(h.roots(b)?.first().copied().and_then(block_at));
    let (root_a, root_b) = (
        root(&ha, from)?,
        root(&hb, to)?.filter(|&r| r < hb.sizes.len()),
    );
    let is_av = |h: &Header, i: usize| is_a(h.kind(i), "NiAVObject");
    let place_of = |i: usize, r: &Link, t: usize| -> Result<i32, Refused> {
        if let Some(i) = number.get(&t) {
            return Ok(*i as i32);
        }
        // These name the block that has them, which a block of the same name does not.
        let works_on = ["NiTimeController", "NiCollisionObject", "NiPSysModifier"];
        if r.path == "Target" && works_on.iter().any(|k| is_a(ha.kind(i), k)) {
            return Err(Refused::Outside {
                block: i as u32,
                kind: lossy(ha.kind(i)),
                target: t as u32,
            });
        }
        let same_root = root_b.filter(|&b| root_a == Some(t) && is_a(hb.kind(b), r.wants));
        if let Some(b) = same_root {
            return Ok(b as i32);
        }
        let name = if is_av(&ha, t) {
            name_of(&ha, from, t)
        } else {
            vec![]
        };
        let fits =
            |&i: &usize| is_av(&hb, i) && is_a(hb.kind(i), r.wants) && name_of(&hb, to, i) == name;
        let found: Vec<usize> = match name.is_empty() {
            true => vec![],
            false => (0..hb.sizes.len()).filter(fits).collect(),
        };
        match found.as_slice() {
            [one] => Ok(*one as i32),
            _ => Err(Refused::Target {
                path: r.path.clone(),
                name: lossy(&name),
                found: found.len(),
            }),
        }
    };

    let mut doc = NifDoc::open(to)?;
    let mut added = vec![];
    for &i in &set {
        let at = ha.offsets[i];
        let mut d = from[at..at + ha.sizes[i] as usize].to_vec();
        for r in &la[i].refs {
            if let Some(t) = block_at(r.to) {
                d[r.at..r.at + 4].copy_from_slice(&place_of(i, r, t)?.to_le_bytes());
            }
        }
        for &s in &la[i].strings {
            if let Some(text) = ha.string(i32_at(&d, s)) {
                let new = doc.string(text)?;
                d[s..s + 4].copy_from_slice(&new.to_le_bytes());
            }
        }
        added.push((doc.append(ha.kind(i), d)?, lossy(ha.kind(i))));
    }
    let mut d = doc.block(node as u32).to_vec();
    let new = number[&n] as i32;
    d.splice(list.end..list.end, new.to_le_bytes());
    add(&mut d, list.count_at, 1);
    doc.set_block(node as u32, d);
    let bytes = doc.bytes();

    let names = |h: &Header, b: &[u8], of: &mut dyn Iterator<Item = usize>| -> Vec<Vec<u8>> {
        let av = of.filter(|&i| is_av(h, i));
        av.map(|i| name_of(h, b, i))
            .filter(|n| !n.is_empty())
            .collect()
    };
    let brought = names(&ha, from, &mut set.iter().copied());
    let had = names(&hb, to, &mut (0..hb.sizes.len()));
    let count = |n: &Vec<u8>| brought.iter().chain(&had).filter(|x| *x == n).count();
    let twice: BTreeSet<&Vec<u8>> = brought.iter().filter(|n| count(n) > 1).collect();
    let mut notes = moved((&hb, to), &bytes, |i| i)?;
    notes.extend(twice.into_iter().map(|n| Note::NameTwice(lossy(n))));
    Ok(Changed {
        bytes,
        removed: vec![],
        added,
        notes,
    })
}
