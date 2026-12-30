//! What differs between two NIFs, by the field names scripted edits use (Note KB).
use crate::edit::assign::block_fields;
use crate::header::Header;
use crate::model::read_model;
use crate::net::read_net;
use crate::schema::{changed, is_a, leaves, read, walk_body, File};
use crate::shape_head::ShapeKind;
use crate::stored::{failed_cost, stored, Stored};
use crate::text::lossy;
use crate::NifError;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};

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
    /// The budget ran out: the numbers of the shapes from there on were not compared.
    pub unchecked: bool,
}

/// What to say when [`NifDiff::unchecked`].
pub const UNCHECKED: &str =
    "the files have too much geometry to compare all of it: the numbers of the other shapes were not compared";

/// Fields listed by path at most, and the size of a block that is looked at that way.
const MANY: usize = 32;
const WHOLE: u32 = 1 << 20;

/// Values of one array of a shape that differ. `largest` is the largest difference; none when the arrays are not of
/// one length, and every value counts then, or when a differing value is no finite number. For bone weights, the values
/// are each vertex's weight on each bone.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrayChange {
    pub name: &'static str,
    pub values: usize,
    pub largest: Option<f32>,
}

/// Compares two whole files. Blocks are paired by name, number and place in the tree, and only what is left under one
/// parent by type and order.
pub fn diff(old: &[u8], new: &[u8]) -> Result<NifDiff, NifError> {
    diff_by(old, new, false)
}

/// [`diff`] for a file that was changed without any block getting another number: blocks are paired by number, so
/// that only what was written is told. As [`diff`] when a block of `old` is gone or of another type.
pub fn diff_numbered(old: &[u8], new: &[u8]) -> Result<NifDiff, NifError> {
    diff_by(old, new, true)
}

fn diff_by(old: &[u8], new: &[u8], numbered: bool) -> Result<NifDiff, NifError> {
    let (ho, hn) = (Header::parse(old)?, Header::parse(new)?);
    ho.check_file_length(old)?;
    hn.check_file_length(new)?;
    let (mo, mn) = (read_model(old)?, read_model(new)?);
    let pairs = pair(&ho, old, &hn, new, numbered)?;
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
    let (mut room, mut unchecked) = (MOST, false);
    let failed = (failed_cost(&ho), failed_cost(&hn));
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
                let mut f = match changed((so, &vo), (sn, &vn), MANY) {
                    Some(v) => v
                        .into_iter()
                        .map(|(p, a, b)| (p, Some(a), Some(b)))
                        .collect(),
                    None => field_changes(leaves(so, &vo), leaves(sn, &vn)),
                };
                if !(1..=MANY).contains(&f.len()) {
                    return None;
                }
                // Compared with its refs as the new file numbers them, the old block is shown with its own.
                let file = File {
                    se: ho.bsver == 100,
                    blocks: ho.sizes.len(),
                    strings: ho.strings.len(),
                };
                let raw = walk_body(ho.kind(i), &file, Ok(a), Some(usize::MAX))
                    .ok()?
                    .0;
                let raw: HashMap<_, _> = leaves(&ho.strings, &raw).into_iter().collect();
                for (path, was, _) in &mut f {
                    if let (Some(was), Some(own)) = (was, raw.get(path)) {
                        was.clone_from(own);
                    }
                }
                Some(f)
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
                unchecked = true;
                continue;
            }
            let of = |h: &Header, b: &[u8], i: usize, k| stored(h, b, i as u32, k).ok().flatten();
            let (x, y) = (of(&ho, old, i, ko), of(&hn, new, j, kn));
            let cost = |s: &Option<Stored>, failed| s.as_ref().map_or(failed, Stored::cost);
            room = room.saturating_sub(cost(&x, failed.0) + cost(&y, failed.1));
            let (Some(x), Some(y)) = (x, y) else {
                continue;
            };
            // Another layout stores the same numbers more coarsely, and may list the triangles in another order.
            let other = ho.bsver != hn.bsver || ko != kn;
            if let Some(change) = geometry(&x, &y, (&pairs.old, hn.sizes.len()), other) {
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
        unchecked,
    })
}

/// Vertices and corners looked at in one diff: many shapes can name one block.
const MOST: usize = 20_000_000;

struct Pairs {
    /// The new number of each old block.
    old: Vec<Option<usize>>,
    /// Whether an old block has this new one.
    new: Vec<bool>,
}

/// What pairing looks at, of one file.
struct Looked {
    /// The blocks each block owns, in the order it lists them.
    owned: Vec<Vec<usize>>,
    names: Vec<u32>,
    /// Of a named block: its bytes without its refs and string numbers, and those of the blocks with its geometry.
    content: Vec<u64>,
    /// Of a block the roots reach: the names above it, as a number the two files share.
    path: Vec<Option<u32>>,
    roots: Vec<usize>,
}

/// Of a block's bytes without its refs and string numbers, which differ between files.
fn bare_hash(h: &Header, b: &[u8], i: usize) -> u64 {
    let start = h.offsets()[i];
    let mut body = b[start..start + h.sizes[i] as usize].to_vec();
    if let Ok(links) = crate::schema::links(h, b, i) {
        let refs = links.refs.iter().map(|l| l.at);
        for at in refs.chain(links.strings) {
            if let Some(number) = body.get_mut(at..at + 4) {
                number.fill(0);
            }
        }
    }
    let mut hasher = DefaultHasher::new();
    body.hash(&mut hasher);
    hasher.finish()
}

impl Looked {
    /// No name is copied or hashed once for each block that has it: a small file can give thousands one long name.
    fn of<'a>(
        h: &'a Header,
        b: &[u8],
        ids: &mut HashMap<&'a [u8], u32>,
        paths: &mut HashMap<(u32, u32), u32>,
    ) -> Result<Looked, NifError> {
        let n = h.sizes.len();
        let table: Vec<u32> = (h.strings.iter())
            .map(|s| {
                let next = ids.len() as u32 + 1;
                match s.is_empty() {
                    true => 0,
                    false => *ids.entry(&s[..]).or_insert(next),
                }
            })
            .collect();
        let mut out = Looked {
            owned: vec![vec![]; n],
            names: vec![0; n],
            content: vec![0; n],
            path: vec![None; n],
            roots: vec![],
        };
        for i in 0..n {
            if is_a(h.kind(i), "NiObjectNET") {
                let name = read_net(h, b, i).ok().map(|net| net.name);
                let name = name.and_then(|n| table.get(usize::try_from(n).ok()?));
                out.names[i] = name.copied().unwrap_or(0);
            }
            let links = crate::schema::links(h, b, i).ok();
            if let Some(links) = &links {
                let owns = links.refs.iter().filter(|l| l.owns);
                let to = owns.filter_map(|l| usize::try_from(l.to).ok());
                out.owned[i] = to.filter(|&t| t < n).collect();
            }
        }
        // A shape's numbers can lie in other blocks: its data, or its skin partition. Each block is hashed once.
        let holds = |c: &usize| {
            matches!(
                h.kind(*c),
                b"NiTriShapeData"
                    | b"NiTriStripsData"
                    | b"NiSkinInstance"
                    | b"BSDismemberSkinInstance"
                    | b"NiSkinPartition"
            )
        };
        let mut hashes: HashMap<usize, u64> = HashMap::new();
        let mut hashed = |i: usize| *hashes.entry(i).or_insert_with(|| bare_hash(h, b, i));
        for i in (0..n).filter(|&i| out.names[i] != 0) {
            let mut content = DefaultHasher::new();
            hashed(i).hash(&mut content);
            for &c in out.owned[i].iter().filter(|c| holds(c)) {
                hashed(c).hash(&mut content);
                for &g in out.owned[c].iter().filter(|c| holds(c)) {
                    hashed(g).hash(&mut content);
                }
            }
            out.content[i] = content.finish();
        }
        let roots = h.roots(b)?.into_iter();
        out.roots = roots
            .filter_map(|r| usize::try_from(r).ok())
            .filter(|&r| r < n)
            .collect();
        let mut queue: VecDeque<usize> = out.roots.iter().copied().collect();
        for &r in &out.roots {
            out.path[r] = Some(0);
        }
        while let Some(i) = queue.pop_front() {
            let next = paths.len() as u32 + 1;
            let above = out.path[i].unwrap_or(0);
            let below = *paths.entry((above, out.names[i])).or_insert(next);
            for &c in &out.owned[i] {
                if out.path[c].is_none() {
                    out.path[c] = Some(below);
                    queue.push_back(c);
                }
            }
        }
        Ok(out)
    }
}

impl Pairs {
    fn take(&mut self, queue: &mut VecDeque<(usize, usize)>, i: usize, j: usize) {
        (self.old[i], self.new[j]) = (Some(j), true);
        queue.push_back((i, j));
    }

    /// Pairs what is free in both files by a key, each group in block order. With `unique`, only a key that one free
    /// block of each file has.
    fn by_key<K: Eq + Hash>(
        &mut self,
        queue: &mut VecDeque<(usize, usize)>,
        old: impl Fn(usize) -> Option<K>,
        new: impl Fn(usize) -> Option<K>,
        unique: bool,
    ) {
        let mut free: HashMap<K, VecDeque<usize>> = HashMap::new();
        for j in (0..self.new.len()).filter(|&j| !self.new[j]) {
            if let Some(key) = new(j) {
                free.entry(key).or_default().push_back(j);
            }
        }
        if unique {
            let mut had: HashMap<K, usize> = HashMap::new();
            for i in (0..self.old.len()).filter(|&i| self.old[i].is_none()) {
                if let Some(key) = old(i) {
                    *had.entry(key).or_default() += 1;
                }
            }
            free.retain(|key, v| v.len() == 1 && had.get(key) == Some(&1));
        }
        for i in 0..self.old.len() {
            if self.old[i].is_some() {
                continue;
            }
            let at = old(i).and_then(|key| free.get_mut(&key));
            if let Some(j) = at.and_then(VecDeque::pop_front) {
                self.take(queue, i, j);
            }
        }
    }
}

/// Root to root; then, over the whole file, what a name says is the same block; then what each pair owns; then the
/// rest.
fn pair(
    ho: &Header,
    old: &[u8],
    hn: &Header,
    new: &[u8],
    numbered: bool,
) -> Result<Pairs, NifError> {
    let (mut ids, mut paths) = (HashMap::new(), HashMap::new());
    let o = Looked::of(ho, old, &mut ids, &mut paths)?;
    let n = Looked::of(hn, new, &mut ids, &mut paths)?;
    let (count, new_count) = (ho.sizes.len(), hn.sizes.len());
    let mut p = Pairs {
        old: vec![None; count],
        new: vec![false; new_count],
    };
    let mut queue = VecDeque::new();
    if numbered && (0..count).all(|i| i < new_count && ho.kind(i) == hn.kind(i)) {
        for i in 0..count {
            p.take(&mut queue, i, i);
        }
        return Ok(p);
    }
    for (&i, &j) in o.roots.iter().zip(&n.roots) {
        if p.old[i].is_none() && !p.new[j] {
            p.take(&mut queue, i, j);
        }
    }
    // A named block of the whole file, the surest first.
    fn named<'a>(h: &'a Header, l: &Looked, i: usize) -> Option<(u32, &'a [u8])> {
        (l.names[i] != 0).then(|| (l.names[i], h.kind(i)))
    }
    let (a, b) = (|i| named(ho, &o, i), |j| named(hn, &n, j));
    p.by_key(
        &mut queue,
        |i| a(i).map(|k| (k, o.content[i], i)),
        |j| b(j).map(|k| (k, n.content[j], j)),
        false,
    );
    p.by_key(
        &mut queue,
        |i| a(i).map(|k| (k, o.content[i])),
        |j| b(j).map(|k| (k, n.content[j])),
        false,
    );
    p.by_key(
        &mut queue,
        |i| a(i).map(|k| (k, i)),
        |j| b(j).map(|k| (k, j)),
        false,
    );
    p.by_key(
        &mut queue,
        |i| a(i).zip(o.path[i]),
        |j| b(j).zip(n.path[j]),
        false,
    );
    p.by_key(&mut queue, a, b, true);
    // Of another type: an LE shape and its SE one.
    let name = |l: &Looked, i: usize| (l.names[i] != 0).then_some(l.names[i]);
    p.by_key(
        &mut queue,
        |i| name(&o, i).zip(o.path[i]),
        |j| name(&n, j).zip(n.path[j]),
        false,
    );
    p.by_key(&mut queue, |i| name(&o, i), |j| name(&n, j), true);

    // By name and type, then by name, then by type: each in the order of the list.
    type Key<'k> = fn(u32, &'k [u8]) -> Option<(u32, &'k [u8])>;
    let ways: [Key; 3] = [
        |name, kind| (name != 0).then_some((name, kind)),
        |name, _| (name != 0).then_some((name, &[])),
        |_, kind| Some((0, kind)),
    ];
    let among = |p: &mut Pairs,
                 queue: &mut VecDeque<(usize, usize)>,
                 a: &[usize],
                 b: &[usize],
                 which: std::ops::Range<usize>| {
        for way in &ways[which] {
            let mut free: HashMap<_, VecDeque<usize>> = HashMap::new();
            for &j in b.iter().filter(|&&j| !p.new[j]) {
                if let Some(key) = way(n.names[j], hn.kind(j)) {
                    free.entry(key).or_default().push_back(j);
                }
            }
            for &i in a {
                if p.old[i].is_some() {
                    continue;
                }
                let key = way(o.names[i], ho.kind(i));
                let Some(at) = key.and_then(|k| free.get_mut(&k)) else {
                    continue;
                };
                // A block can stand twice in one list.
                while let Some(j) = at.pop_front() {
                    if !p.new[j] {
                        p.take(queue, i, j);
                        break;
                    }
                }
            }
        }
    };
    let all = (0..count).collect::<Vec<_>>();
    let rest = (0..new_count).collect::<Vec<_>>();
    // What no block owns has no parent to be under.
    let loose = |l: &Looked| {
        let mut held: HashSet<usize> = l.owned.iter().flatten().copied().collect();
        held.extend(&l.roots);
        let all = 0..l.owned.len();
        all.filter(|i| !held.contains(i)).collect::<Vec<_>>()
    };
    let (lost, found) = (loose(&o), loose(&n));
    loop {
        while let Some((i, j)) = queue.pop_front() {
            among(&mut p, &mut queue, &o.owned[i], &n.owned[j], 0..3);
        }
        among(&mut p, &mut queue, &all, &rest, 0..2);
        among(&mut p, &mut queue, &lost, &found, 2..3);
        if queue.is_empty() {
            return Ok(p);
        }
    }
}
/// What differs in the numbers of a shape. With `coarse`, by more than the rounding of a conversion.
fn geometry(x: &Stored, y: &Stored, bones: Bones, coarse: bool) -> Option<Change> {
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
        let mut finite = true;
        for d in a.iter().zip(b).filter_map(off) {
            values += 1;
            finite &= d.is_finite();
            largest = largest.max(d);
        }
        if values > 0 {
            arrays.push(ArrayChange {
                name,
                values,
                largest: finite.then_some(largest),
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
    let (a, b) = by_bone(x, y, bones);
    add("bone weights", &a, &b, 0.004);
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
/// The new number of each old block, and how many blocks the new file has.
type Bones<'a> = (&'a [Option<usize>], usize);

/// The weights of each vertex by its bones, side by side: one value for each bone either file has it on. A bone is its
/// block as the two files are paired, not its name, which may have been changed, nor its place in the skin's list.
fn by_bone(x: &Stored, y: &Stored, (paired, new_blocks): Bones) -> (Vec<f32>, Vec<f32>) {
    // Another number of vertices: nothing to set side by side, and every value counts.
    if x.weights.len() != y.weights.len() {
        let all = |s: &Stored| s.weights.iter().flatten().map(|w| w.1).collect();
        return (all(x), all(y));
    }
    let of = |s: &Stored, block: &dyn Fn(usize) -> usize, v: &[(u16, f32); 4]| {
        v.iter()
            .filter(|w| w.1 != 0.0)
            .map(|&(bone, weight)| {
                let at = s.bones.get(usize::from(bone));
                let at = at.and_then(|&b| usize::try_from(b).ok());
                (at.map_or(usize::MAX, block), weight)
            })
            .collect::<Vec<_>>()
    };
    // An old block without a new one gets a number past the new file's.
    let old_block = |i: usize| paired.get(i).copied().flatten().unwrap_or(new_blocks + i);
    let (mut a, mut b) = (vec![], vec![]);
    for (v, w) in x.weights.iter().zip(&y.weights) {
        let (old, new) = (of(x, &old_block, v), of(y, &|i| i, w));
        let bones: BTreeSet<usize> = old.iter().chain(&new).map(|w| w.0).collect();
        for bone in bones {
            let on =
                |v: &[(usize, f32)]| v.iter().filter(|w| w.0 == bone).map(|w| w.1).sum::<f32>();
            a.push(on(&old));
            b.push(on(&new));
        }
    }
    (a, b)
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
