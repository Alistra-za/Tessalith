//! What differs between two NIFs, by the field names scripted edits use (Note KB).
use crate::edit::assign::block_fields;
use crate::header::Header;
use crate::model::read_model;
use crate::net::read_net;
use crate::schema::{changed, is_a, leaves, read, walk_body, File};
use crate::shape_head::ShapeKind;
use crate::stored::{stored, Stored};
use crate::text::lossy;
use crate::NifError;
use std::collections::{BTreeSet, HashMap, VecDeque};

/// A field with its old and new value; `None` where a file doesn't have it.
pub type FieldChange = (String, Option<String>, Option<String>);

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Added,
    Removed,
    /// The block paired with it had another type.
    Kind {
        was: String,
    },
    /// The fields that differ, by the names scripted edits have for them. Others may differ too. When none of those
    /// does: by their paths in the block.
    Fields(Vec<FieldChange>),
    /// The bytes differ, and which fields do can't be said, or there are too many.
    Bytes {
        was: u32,
        now: u32,
    },
    /// The numbers of a shape, was and now: in its own block, its data block or its skin partition.
    Geometry {
        vertices: [u32; 2],
        triangles: [u32; 2],
        arrays: Vec<ArrayChange>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockChange {
    pub block: u32,
    /// The type in the new file, or in the old one for a removed block.
    pub kind: String,
    pub change: Change,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NifDiff {
    pub blocks: Vec<BlockChange>,
    pub strings_added: Vec<String>,
    pub strings_removed: Vec<String>,
}

/// Fields listed by path at most, and the size of a block that is looked at that way.
const MANY: usize = 32;
const WHOLE: u32 = 1 << 20;

/// Values of one array of a shape that differ. `largest` is the largest difference; none when the arrays are not of
/// one length, and every value counts then.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrayChange {
    pub name: &'static str,
    pub values: usize,
    pub largest: Option<f32>,
}

/// Compares two whole files. Blocks are paired by name and place in the tree, then by type and order, not by number.
pub fn diff(old: &[u8], new: &[u8]) -> Result<NifDiff, NifError> {
    let (ho, hn) = (Header::parse(old)?, Header::parse(new)?);
    ho.check_file_length(old)?;
    hn.check_file_length(new)?;
    let (mo, mn) = (read_model(old)?, read_model(new)?);
    let pairs = pair(&ho, old, &hn, new)?;
    let mut blocks = vec![];
    let mut row = |block: usize, kind: &[u8], change: Change| {
        blocks.push(BlockChange {
            block: block as u32,
            kind: lossy(kind),
            change,
        });
    };
    // The old strings by their numbers in the new file, the others after those.
    let at: HashMap<&[u8], usize> = hn
        .strings
        .iter()
        .enumerate()
        .map(|(i, s)| (&s[..], i))
        .collect();
    let merged: Vec<Vec<u8>> = hn.strings.iter().chain(&ho.strings).cloned().collect();
    let strings = hn.strings.len();
    let number = |i: usize| pairs.old.get(i).copied().flatten();
    for i in (0..ho.sizes.len()).filter(|&i| number(i).is_none()) {
        row(i, ho.kind(i), Change::Removed);
    }
    for j in (0..hn.sizes.len()).filter(|&j| !pairs.new[j]) {
        row(j, hn.kind(j), Change::Added);
    }
    let mut room = MOST;
    for i in 0..ho.sizes.len() {
        let Some(j) = number(i) else { continue };
        let (was, size) = (ho.sizes[i], hn.sizes[j]);
        let body = |h: &Header, i: usize| h.offsets()[i]..h.offsets()[i] + h.sizes[i] as usize;
        let (a, b) = (&old[body(&ho, i)], &new[body(&hn, j)]);
        // The old block with its refs and strings as the new file numbers them.
        let mut own = a.to_vec();
        if let Ok(links) = crate::schema::links(&ho, old, i) {
            let at4 = |own: &[u8], at: usize| {
                let v = own.get(at..at + 4)?.try_into().ok()?;
                usize::try_from(i32::from_le_bytes(v)).ok()
            };
            let put = |own: &mut Vec<u8>, at: usize, v: usize| {
                own[at..at + 4].copy_from_slice(&(v as i32).to_le_bytes());
            };
            for l in &links.refs {
                if let Some(to) = at4(&own, l.at).filter(|&to| to < ho.sizes.len()) {
                    let to = number(to).unwrap_or(hn.sizes.len() + to);
                    put(&mut own, l.at, to);
                }
            }
            for s in links.strings {
                if let Some(v) = at4(&own, s).filter(|&v| v < ho.strings.len()) {
                    // A text can be twice in a table: its own number first.
                    let v = match hn.strings.get(v) == Some(&ho.strings[v]) {
                        true => v,
                        false => at.get(&ho.strings[v][..]).copied().unwrap_or(strings + v),
                    };
                    put(&mut own, s, v);
                }
            }
        }
        if ho.kind(i) != hn.kind(j) {
            let was = lossy(ho.kind(i));
            row(j, hn.kind(j), Change::Kind { was });
        } else if own != b {
            let fields = field_changes(
                block_fields(&ho, old, &mo, i as u32),
                block_fields(&hn, new, &mn, j as u32),
            );
            let any = || {
                if was > WHOLE || size > WHOLE {
                    return None;
                }
                let vo = walk_body(
                    ho.kind(i),
                    &File {
                        se: ho.bsver == 100,
                        blocks: hn.sizes.len() + ho.sizes.len(),
                        strings: merged.len(),
                    },
                    Ok(&own),
                    Some(usize::MAX),
                )
                .ok()?
                .0;
                let vn = read(&hn, new, j, usize::MAX).ok()?;
                let (so, sn) = (&merged[..], &hn.strings[..]);
                let f = match changed((so, &vo), (sn, &vn), MANY) {
                    Some(v) => v
                        .into_iter()
                        .map(|(p, a, b)| (p, Some(a), Some(b)))
                        .collect(),
                    None => field_changes(leaves(so, &vo), leaves(sn, &vn)),
                };
                (1..=MANY).contains(&f.len()).then_some(f)
            };
            let named = (!fields.is_empty()).then_some(fields).or_else(any);
            let change = named.map_or(Change::Bytes { was, now: size }, Change::Fields);
            row(j, hn.kind(j), change);
        }
        let kinds = (
            ShapeKind::from_name(ho.kind(i)),
            ShapeKind::from_name(hn.kind(j)),
        );
        if let (Some(ko), Some(kn)) = kinds {
            if room == 0 {
                continue;
            }
            let of = |h: &Header, b: &[u8], i: usize, k| stored(h, b, i as u32, k).ok().flatten();
            let (Some(x), Some(y)) = (of(&ho, old, i, ko), of(&hn, new, j, kn)) else {
                continue;
            };
            room = room.saturating_sub(x.positions.len() + y.positions.len() + 1);
            // Another layout stores the same numbers more coarsely, and may list the triangles in another order.
            let other = ho.bsver != hn.bsver || ko != kn;
            if let Some(change) = geometry(&x, &y, other) {
                row(j, hn.kind(j), change);
            }
        }
    }
    // Stable, so that a block's fields come before its geometry.
    blocks.sort_by_key(|b| b.block);
    let set = |h: &Header| h.strings.iter().map(|s| lossy(s)).collect::<BTreeSet<_>>();
    let (so, sn) = (set(&ho), set(&hn));
    Ok(NifDiff {
        blocks,
        strings_added: sn.difference(&so).cloned().collect(),
        strings_removed: so.difference(&sn).cloned().collect(),
    })
}

/// Vertices looked at in one diff: many shapes can name one block.
const MOST: usize = 20_000_000;

struct Pairs {
    /// The new number of each old block.
    old: Vec<Option<usize>>,
    /// Whether an old block has this new one.
    new: Vec<bool>,
}

fn name(h: &Header, b: &[u8], i: usize) -> Vec<u8> {
    if !is_a(h.kind(i), "NiObjectNET") {
        return vec![];
    }
    let net = read_net(h, b, i).ok().and_then(|n| h.string(n.name));
    net.map(<[u8]>::to_vec).unwrap_or_default()
}

/// The blocks each block owns, in the order it lists them.
fn owned(h: &Header, b: &[u8]) -> Vec<Vec<usize>> {
    let of = |i| {
        let links = crate::schema::links(h, b, i).map(|l| l.refs);
        let owns = links.into_iter().flatten().filter(|l| l.owns);
        owns.filter_map(|l| usize::try_from(l.to).ok())
            .filter(|&t| t < h.sizes.len())
            .collect()
    };
    (0..h.sizes.len()).map(of).collect()
}

/// Root to root, then what each pair owns, then the rest.
fn pair(ho: &Header, old: &[u8], hn: &Header, new: &[u8]) -> Result<Pairs, NifError> {
    let mut p = Pairs {
        old: vec![None; ho.sizes.len()],
        new: vec![false; hn.sizes.len()],
    };
    let (co, cn) = (owned(ho, old), owned(hn, new));
    let names = |h: &Header, b: &[u8]| {
        (0..h.sizes.len())
            .map(|i| name(h, b, i))
            .collect::<Vec<_>>()
    };
    let (no, nn) = (names(ho, old), names(hn, new));
    let valid = |r: Vec<i32>, n: usize| -> Vec<usize> {
        let r = r.into_iter().filter_map(|r| usize::try_from(r).ok());
        r.filter(|&r| r < n).collect()
    };
    let roots = (
        valid(ho.roots(old)?, ho.sizes.len()),
        valid(hn.roots(new)?, hn.sizes.len()),
    );
    let mut queue = VecDeque::new();
    for (&i, &j) in roots.0.iter().zip(&roots.1) {
        if p.old[i].is_none() && !p.new[j] {
            (p.old[i], p.new[j]) = (Some(j), true);
            queue.push_back((i, j));
        }
    }
    // By name and type, then by name, then by type: each in the order of the list.
    type Key<'a> = fn(&'a [u8], &'a [u8]) -> Option<(&'a [u8], &'a [u8])>;
    let ways: [Key; 3] = [
        |name, kind| (!name.is_empty()).then_some((name, kind)),
        |name, _| (!name.is_empty()).then_some((name, &[])),
        |_, kind| Some((&[], kind)),
    ];
    let among = |p: &mut Pairs, queue: &mut VecDeque<(usize, usize)>, a: &[usize], b: &[usize]| {
        for way in ways {
            let mut free: HashMap<_, VecDeque<usize>> = HashMap::new();
            for &j in b.iter().filter(|&&j| !p.new[j]) {
                if let Some(key) = way(&nn[j], hn.kind(j)) {
                    free.entry(key).or_default().push_back(j);
                }
            }
            for &i in a {
                if p.old[i].is_some() {
                    continue;
                }
                let Some(at) = way(&no[i], ho.kind(i)).and_then(|k| free.get_mut(&k)) else {
                    continue;
                };
                // A block can stand twice in one list.
                while let Some(j) = at.pop_front() {
                    if !p.new[j] {
                        (p.old[i], p.new[j]) = (Some(j), true);
                        queue.push_back((i, j));
                        break;
                    }
                }
            }
        }
    };
    let all = (0..ho.sizes.len()).collect::<Vec<_>>();
    let rest = (0..hn.sizes.len()).collect::<Vec<_>>();
    loop {
        while let Some((i, j)) = queue.pop_front() {
            among(&mut p, &mut queue, &co[i], &cn[j]);
        }
        among(&mut p, &mut queue, &all, &rest);
        if queue.is_empty() {
            return Ok(p);
        }
    }
}

/// What differs in the numbers of a shape. With `coarse`, by more than the rounding of a conversion.
fn geometry(x: &Stored, y: &Stored, coarse: bool) -> Option<Change> {
    let mut arrays = vec![];
    let mut add = |name, a: &[f32], b: &[f32], most: f32| {
        if a.len() != b.len() {
            let values = a.len().max(b.len());
            arrays.push(ArrayChange {
                name,
                values,
                largest: None,
            });
            return;
        }
        let off = |(a, b): (&f32, &f32)| {
            let same = a.to_bits() == b.to_bits() || (coarse && (a - b).abs() <= most);
            (!same).then(|| (a - b).abs())
        };
        let (mut values, mut largest) = (0, 0.0f32);
        for d in a.iter().zip(b).filter_map(off) {
            values += 1;
            largest = largest.max(d);
        }
        if values > 0 {
            arrays.push(ArrayChange {
                name,
                values,
                largest: Some(largest),
            });
        }
    };
    add(
        "positions",
        x.positions.as_flattened(),
        y.positions.as_flattened(),
        0.001,
    );
    // Half floats in SE.
    add("UVs", x.uvs.as_flattened(), y.uvs.as_flattened(), 0.004);
    // A byte each in SE.
    for (name, a, b) in [
        ("normals", &x.normals, &y.normals),
        ("tangents", &x.tangents, &y.tangents),
        ("bitangents", &x.bitangents, &y.bitangents),
    ] {
        add(name, a.as_flattened(), b.as_flattened(), 0.016);
    }
    add(
        "colours",
        x.colors.as_flattened(),
        y.colors.as_flattened(),
        0.005,
    );
    add("eye data", &x.eye, &y.eye, 0.0);
    add("bone weights", &x.weights, &y.weights, 0.004);
    let triangles = |s: &Stored| {
        let mut t = s.triangles.clone();
        if coarse {
            // From its smallest corner on: which way round stays.
            for t in &mut t {
                let least = (0..3).min_by_key(|&i| t[i]).unwrap_or(0);
                t.rotate_left(least);
            }
            t.sort_unstable();
        }
        t
    };
    let (a, b) = (triangles(x), triangles(y));
    if a != b {
        let corners = |t: &[[u16; 3]]| t.as_flattened().to_vec();
        let (a, b) = (corners(&a), corners(&b));
        let values = match a.len() == b.len() {
            true => a.iter().zip(&b).filter(|(a, b)| a != b).count(),
            false => a.len().max(b.len()),
        };
        arrays.push(ArrayChange {
            name: "triangle corners",
            values,
            largest: None,
        });
    }
    let count = |a: usize, b: usize| [a as u32, b as u32];
    let vertices = count(x.positions.len(), y.positions.len());
    let triangles = count(x.triangles.len(), y.triangles.len());
    (!arrays.is_empty()).then_some(Change::Geometry {
        vertices,
        triangles,
        arrays,
    })
}
/// The old block's names in order, then the ones only the new block has.
fn field_changes(old: Vec<(String, String)>, new: Vec<(String, String)>) -> Vec<FieldChange> {
    let index = |v: &[(String, String)]| -> HashMap<String, String> { v.iter().cloned().collect() };
    let (by_old, by_new) = (index(&old), index(&new));
    let changed = old.iter().filter_map(|(n, was)| {
        let now = by_new.get(n).cloned();
        (now.as_ref() != Some(was)).then(|| (n.clone(), Some(was.clone()), now))
    });
    let added = new
        .iter()
        .filter(|(n, _)| !by_old.contains_key(n))
        .map(|(n, now)| (n.clone(), None, Some(now.clone())));
    changed.chain(added).collect()
}
