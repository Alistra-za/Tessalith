//! Triangles as a `bhkCompressedMeshShapeData` (Note KX): chunks of up to 255 corners in steps of 0.001 units, and big
//! triangles beside them. Every value that all of the game's files share is theirs.
use super::mesh::MeshTriangle;
use super::mesh::{BIG_FOURTH, TRANSFORM};
use super::mopp::Fault;
use super::Triangle;
use std::collections::{BTreeMap, BTreeSet, HashMap};

type P = [f64; 3];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tri {
    /// Havok units.
    pub corners: Triangle,
    /// The value, not its number in a list.
    pub material: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub data: Vec<u8>,
    /// The source's number for each triangle, in the order they are read back.
    pub order: Vec<u32>,
    pub chunks: usize,
}

/// The most the game's own meshes have, but for the big corners, which are named by 16 bits.
pub const MOST: usize = 30_000;
const MOST_CORNERS: usize = 255;
/// The game's longest chunk has 647.
const MOST_INDICES: usize = 645;
const MOST_BIG_CORNERS: usize = 65_535;
const MOST_CHUNKS: usize = 16_382;
/// A chunk's corner is 16 bits of these.
const WIDEST: f64 = 65.5;
const STEP: f64 = 0.001;
/// A big triangle that is lower has no area to speak of: the numbers of a slanted line seldom give exactly none. The
/// game's lowest is 0.00137 units high.
const LOWEST: f64 = 0.001;
/// The same in a chunk, in steps; the game's lowest is 0.108.
const LOWEST_STEPS: f64 = 0.1;
/// Two flat neighbours, or none.
const FLAT: u16 = 15;

struct Chunk {
    at: [f32; 3],
    /// The value.
    material: u32,
    corners: Vec<[u16; 3]>,
    indices: Vec<u16>,
    /// The source's number of each triangle.
    of: Vec<u32>,
}

fn wide(p: &[f32; 3]) -> P {
    p.map(f64::from)
}
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn normal(t: &Triangle) -> P {
    let [a, b, c] = t.each_ref().map(wide);
    cross(sub(b, a), sub(c, a))
}

/// The smallest height of a triangle.
fn height(t: &Triangle) -> f64 {
    let [a, b, c] = t.each_ref().map(wide);
    let sides = [sub(b, a), sub(c, b), sub(a, c)].map(|e| dot(e, e).sqrt());
    let long = sides.into_iter().fold(0.0, f64::max);
    let n = normal(t);
    match long > 0.0 {
        true => dot(n, n).sqrt() / long,
        false => 0.0,
    }
}

/// The bounds of some triangles.
fn bounds<'a>(all: impl Iterator<Item = &'a Triangle>) -> (P, P) {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in all.flatten() {
        for a in 0..3 {
            lo[a] = lo[a].min(f64::from(p[a]));
            hi[a] = hi[a].max(f64::from(p[a]));
        }
    }
    (lo, hi)
}

fn longest(lo: P, hi: P) -> (usize, f64) {
    let side = |a: &usize| hi[*a] - lo[*a];
    let a = (0..3).max_by(|a, b| side(a).total_cmp(&side(b)));
    let a = a.unwrap_or(0);
    (a, side(&a))
}

pub fn build(tris: &[Tri], layer: u8) -> Result<Built, String> {
    let numbers = tris.iter().flat_map(|t| t.corners).flatten();
    if !numbers.into_iter().all(f32::is_finite) {
        return Err("a corner is no number".into());
    }
    let (mut big, mut by) = (vec![], BTreeMap::<u32, Vec<u32>>::new());
    for (i, t) in tris.iter().enumerate() {
        let (lo, hi) = bounds([&t.corners].into_iter());
        let of = by.entry(t.material).or_default();
        if longest(lo, hi).1 <= WIDEST {
            of.push(i as u32);
        } else if height(&t.corners) > LOWEST {
            big.push(i as u32);
        }
    }
    // Those that surely stay, so that the right limit is named, before any work.
    let sure = tris.iter().filter(|t| height(&t.corners) > 0.002).count();
    let too_many = |n: usize| {
        Err(format!(
            "{n} triangles are more than the {MOST} a mesh can have"
        ))
    };
    if sure > MOST {
        return too_many(sure);
    }
    let mut chunks = vec![];
    for (material, list) in by {
        split(tris, list, material, &mut chunks);
    }
    if chunks.len() > MOST_CHUNKS {
        let n = chunks.len();
        return Err(format!(
            "it needs {n} chunks, more than the {MOST_CHUNKS} a mesh can have"
        ));
    }
    let mut order = big.clone();
    order.extend(chunks.iter().flat_map(|c| &c.of));
    if order.is_empty() {
        return Err("it has no triangle with an area".into());
    }
    if order.len() > MOST {
        return too_many(order.len());
    }
    let used = big.iter().map(|i| tris[*i as usize].material);
    let used: BTreeSet<u32> = used.chain(chunks.iter().map(|c| c.material)).collect();
    let materials: Vec<u32> = used.into_iter().collect();
    let number = |m: u32| materials.binary_search(&m).unwrap_or(0) as u32;
    let welds = welding(tris, &order);

    let (mut big_corners, mut known) = (vec![], HashMap::new());
    let mut big_ones = vec![];
    for i in &big {
        big_ones.push(tris[*i as usize].corners.map(|p| {
            *known.entry(p.map(f32::to_bits)).or_insert_with(|| {
                big_corners.push(p);
                big_corners.len() - 1
            })
        }));
    }
    if big_corners.len() > MOST_BIG_CORNERS {
        return Err(format!(
            "its long triangles have {} corners, more than the {MOST_BIG_CORNERS} a mesh can have",
            big_corners.len()
        ));
    }

    let mut out = Out(vec![]);
    for v in [17, 18, 0x3FFFF, 0x1FFFF] {
        out.u32(v);
    }
    out.f32s(&[STEP as f32]);
    // The bounds come when the corners are known as they are read.
    let at = out.0.len();
    out.f32s(&[0.0; 8]);
    out.0.extend([0, 1]); // welding, and materials by a number in the list
    out.0.extend([0; 12]); // no materials of 32, 16 and 8 bits
    out.u32(materials.len() as u32);
    for m in &materials {
        out.u32(*m);
        out.u32(u32::from(layer));
    }
    out.u32(0); // named materials
    out.u32(1);
    out.f32s(&TRANSFORM);
    out.u32(big_corners.len() as u32);
    for p in &big_corners {
        out.f32s(&[p[0], p[1], p[2], BIG_FOURTH]);
    }
    out.u32(big_ones.len() as u32);
    for (corners, i) in big_ones.iter().zip(&big) {
        for c in corners {
            out.u16(*c as u16);
        }
        out.u32(number(tris[*i as usize].material));
        out.u16(welds.get(i).copied().unwrap_or(0));
    }
    out.u32(chunks.len() as u32);
    for c in &chunks {
        out.f32s(&[c.at[0], c.at[1], c.at[2], 0.0]);
        out.u32(number(c.material));
        out.u16(0xFFFF); // stands for no other
        out.u16(0); // the one transform
        out.u32(3 * c.corners.len() as u32);
        c.corners.iter().flatten().for_each(|v| out.u16(*v));
        out.u32(c.indices.len() as u32);
        c.indices.iter().for_each(|v| out.u16(*v));
        out.u32(0); // strips
        out.u32(c.indices.len() as u32);
        for i in &c.of {
            // Each belongs to the first index of a triangle.
            out.u16(welds.get(i).copied().unwrap_or(0));
            out.u16(0);
            out.u16(0);
        }
    }
    out.u32(0); // convex pieces
    let mut data = out.0;
    let read = super::mesh::triangles(&data, usize::MAX)?.unwrap_or_default();
    let (lo, hi) = bounds(read.iter().map(|t| &t.corners));
    for (k, v) in [lo, hi].into_iter().enumerate() {
        for (a, v) in v.into_iter().enumerate() {
            let at = at + 16 * k + 4 * a;
            data[at..at + 4].copy_from_slice(&(v as f32).to_le_bytes());
        }
    }
    Ok(Built {
        data,
        order,
        chunks: chunks.len(),
    })
}

struct Out(Vec<u8>);

impl Out {
    fn u16(&mut self, v: u16) {
        self.0.extend(v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn f32s(&mut self, v: &[f32]) {
        v.iter().for_each(|v| self.0.extend(v.to_le_bytes()));
    }
}

/// `list` as one chunk, or its halves along the longest side.
fn split(tris: &[Tri], mut list: Vec<u32>, material: u32, out: &mut Vec<Chunk>) {
    if list.is_empty() {
        return;
    }
    let of = |i: &u32| &tris[*i as usize].corners;
    let (lo, hi) = bounds(list.iter().map(of));
    let (a, side) = longest(lo, hi);
    if side <= WIDEST {
        if let Some(c) = chunk(tris, &list, lo.map(|v| v as f32), material) {
            if !c.of.is_empty() {
                out.push(c);
            }
            return;
        }
    }
    let middle = |i: &u32| of(i).iter().map(|p| f64::from(p[a])).sum::<f64>();
    list.sort_by(|x, y| middle(x).total_cmp(&middle(y)));
    let rest = list.split_off(list.len() / 2);
    split(tris, list, material, out);
    split(tris, rest, material, out);
}

/// None when it has too many corners or indices. Triangles that lose their area in the steps are left out.
fn chunk(tris: &[Tri], list: &[u32], at: [f32; 3], material: u32) -> Option<Chunk> {
    let mut c = Chunk {
        at,
        material,
        corners: vec![],
        indices: vec![],
        of: vec![],
    };
    let mut known = HashMap::new();
    for i in list {
        let step = |p: &[f32; 3]| {
            [0, 1, 2].map(|a| ((f64::from(p[a]) - f64::from(at[a])) / STEP).round() as u16)
        };
        let k = tris[*i as usize].corners.each_ref().map(step);
        if height(&k.map(|p| p.map(f32::from))) < LOWEST_STEPS {
            continue;
        }
        for v in k {
            let n = *known.entry(v).or_insert_with(|| {
                c.corners.push(v);
                c.corners.len() - 1
            });
            c.indices.push(n as u16);
        }
        if c.corners.len() > MOST_CORNERS || c.indices.len() > MOST_INDICES {
            return None;
        }
        c.of.push(*i);
    }
    let lowest = |a: usize| c.corners.iter().all(|v| v[a] > 0);
    if !c.of.is_empty() && (0..3).any(lowest) {
        // The one at the edge was left out. The game's chunks all start at their lowest corner.
        let (lo, _) = bounds(c.of.iter().map(|i| &tris[*i as usize].corners));
        return chunk(tris, &c.of, lo.map(|v| v as f32), material);
    }
    Some(c)
}

/// Three numbers of five bits, one for each edge: 15 and a step for each 12 degrees that the neighbour is bent, up when
/// it falls away. So 95 % of the game's are (evidence 3, 4.2).
fn welding(tris: &[Tri], of: &[u32]) -> HashMap<u32, u16> {
    let corner = |p: [f32; 3]| p.map(|v| (v + 0.0).to_bits());
    let t = |i: u32| &tris[i as usize].corners;
    let mut edges = HashMap::new();
    let mut sorted = of.to_vec();
    sorted.sort_unstable();
    for &i in &sorted {
        let c = t(i).map(corner);
        for k in 0..3 {
            edges.entry((c[k], c[(k + 1) % 3])).or_insert(i);
        }
    }
    let one = |&i: &u32| {
        let (p, n) = (t(i), normal(t(i)));
        let edge = |k: usize| {
            let (a, b) = (p[k], p[(k + 1) % 3]);
            let Some(&other) = edges.get(&(corner(b), corner(a))) else {
                return FLAT;
            };
            let (m, along) = (normal(t(other)), sub(wide(&b), wide(&a)));
            let along = along.map(|v| v / dot(along, along).sqrt());
            let bent = dot(cross(n, m), along).atan2(dot(n, m)).to_degrees();
            // From 0 to 30; a corner case that is no number is flat.
            (15.0 + (bent / 12.0).trunc()).clamp(0.0, 30.0) as u16
        };
        (i, edge(0) | edge(1) << 5 | edge(2) << 10)
    };
    sorted.iter().map(one).collect()
}

/// Whether what was read back is the source: each triangle there once, its corners in their order and its material.
/// Gives how many are left out, which only those without a real area may be.
pub fn same(source: &[Tri], read: &[MeshTriangle], order: &[u32]) -> Result<usize, Fault> {
    let mut seen = vec![false; source.len()];
    if read.len() != order.len() {
        return Err(Fault::Order);
    }
    for (t, i) in read.iter().zip(order) {
        let i = *i as usize;
        let s = source.get(i).ok_or(Fault::Order)?;
        if std::mem::replace(&mut seen[i], true) {
            return Err(Fault::Order);
        }
        let (a, b) = (t.corners.as_flattened(), s.corners.as_flattened());
        for (a, b) in a.iter().zip(b) {
            let by = (a - b).abs();
            // Half a step, and what the numbers of a NIF round.
            if by.is_nan() || by > 0.0006 + b.abs() * f32::EPSILON {
                return Err(Fault::Moved { key: t.key, by });
            }
        }
        if t.material != s.material {
            return Err(Fault::Material(t.key));
        }
    }
    let left = (0..source.len()).filter(|i| !seen[*i]);
    let mut dropped = 0;
    for i in left {
        // The steps flatten nothing above 0.00183. A triangle whose corners are no numbers doesn't come here.
        if height(&source[i].corners) > 0.002 {
            return Err(Fault::Lost(i));
        }
        dropped += 1;
    }
    Ok(dropped)
}

#[cfg(test)]
mod tests {
    use super::super::mesh::triangles;
    use super::*;

    const WOOD: u32 = 500_811_281;
    const STONE: u32 = 3_741_512_247;

    fn t(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> Tri {
        Tri {
            corners: [a, b, c],
            material: WOOD,
        }
    }
    /// A small one at this place.
    fn at(x: f32, y: f32) -> Tri {
        t([x, y, 0.0], [x + 0.5, y, 0.0], [x, y + 0.5, 0.0])
    }
    fn read(b: &Built) -> Vec<MeshTriangle> {
        triangles(&b.data, usize::MAX).unwrap().unwrap()
    }
    /// Builds it, and what is read back is the source.
    fn good(tris: &[Tri]) -> (Built, Vec<MeshTriangle>, usize) {
        let b = build(tris, 1).unwrap();
        let r = read(&b);
        let dropped = same(tris, &r, &b.order).unwrap();
        (b, r, dropped)
    }
    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn one_triangle() {
        let one = [t([3.0, 2.0, 1.0], [4.0, 2.0, 1.0], [3.0, 5.0, 1.5])];
        let (b, r, _) = good(&one);
        assert_eq!((r[0].key, r[0].material, b.chunks), (1 << 18, WOOD, 1));
        // Head 54, three empty lists 12, one material 12, names 4, a transform 36, big ones 8, one chunk.
        assert_eq!(u32_at(&b.data, 126), 1);
        let head: Vec<f32> = (0..4)
            .map(|i| f32::from_bits(u32_at(&b.data, 130 + 4 * i)))
            .collect();
        assert_eq!(head, [3.0, 2.0, 1.0, 0.0], "its lowest corner");
        assert_eq!(u32_at(&b.data, 146), 0, "the number of its material");
        assert_eq!(b.data[150..154], [0xFF, 0xFF, 0, 0]);
        assert_eq!(u32_at(&b.data, 154), 9);
        let corners = [0u16, 0, 0, 1000, 0, 0, 0, 3000, 500];
        let bytes: Vec<u8> = corners.iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(b.data[158..176], bytes);
        assert_eq!(u32_at(&b.data, 176), 3);
        assert_eq!(b.data[180..186], [0, 0, 1, 0, 2, 0]);
        // No strips; a welding number for each index; no convex pieces.
        assert_eq!((u32_at(&b.data, 186), u32_at(&b.data, 190)), (0, 3));
        let flat = (FLAT | FLAT << 5 | FLAT << 10).to_le_bytes();
        assert_eq!(b.data[194..200], [flat[0], flat[1], 0, 0, 0, 0]);
        assert_eq!((u32_at(&b.data, 200), b.data.len()), (0, 204));
        // The bounds of what is read, and the numbers all of the game's have.
        let floats = |at: usize| [0, 1, 2, 3].map(|i| f32::from_bits(u32_at(&b.data, at + 4 * i)));
        assert_eq!(floats(20), [3.0, 2.0, 1.0, 0.0]);
        assert_eq!(floats(36), [4.0, 5.0, 1.5, 0.0]);
        assert_eq!(
            [0, 4, 8, 12].map(|a| u32_at(&b.data, a)),
            [17, 18, 0x3FFFF, 0x1FFFF]
        );
        assert_eq!((b.data[52], b.data[53]), (0, 1));
        assert_eq!((u32_at(&b.data, 70), u32_at(&b.data, 74)), (WOOD, 1));
    }

    #[test]
    fn keys_count_places_not_triangles() {
        let (_, r, _) = good(&[at(0.0, 0.0), at(1.0, 0.0)]);
        assert_eq!(r[1].key, 1 << 18 | 3);
    }

    #[test]
    fn a_chunk_starts_at_its_lowest_corner() {
        // Both lie lower than the rest, and one has a material of its own.
        let sliver = t([-1.0; 3], [0.0, -1.0, -1.0], [-0.5, -0.9997, -1.0]);
        let mut other = sliver;
        other.material = STONE;
        let (b, r, dropped) = good(&[sliver, at(0.0, 0.0), at(3.0, 0.0), other]);
        assert_eq!((r.len(), dropped, b.chunks), (2, 2, 1));
        assert_eq!(u32_at(&b.data, 66), 1, "materials");
        let first = [130, 134, 138].map(|at| f32::from_bits(u32_at(&b.data, at)));
        assert_eq!(first, [0.0; 3]);
    }

    /// No chunk of the game has more than 647 indices.
    #[test]
    fn a_chunk_splits_at_216_triangles() {
        assert_eq!(good(&vec![at(0.0, 0.0); 215]).0.chunks, 1);
        assert_eq!(good(&vec![at(0.0, 0.0); 216]).0.chunks, 2);
    }

    /// Each by itself, with the lengths right, so that nothing else can find it.
    #[test]
    fn what_all_of_the_games_have_is_asked_for() {
        use super::super::mesh::strict;
        let b = build(&[at(0.0, 0.0)], 1).unwrap().data;
        strict(&b, 1).unwrap();
        let with = |at: usize, v: u32, more: usize, to: usize| {
            let mut b = b.clone();
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
            b.splice(to..to, vec![0; more]);
            strict(&b, 1).map(|_| ())
        };
        let end = b.len();
        assert_eq!(with(154, 3 * 255, 2 * (3 * 255 - 9), 176), Ok(()));
        for (what, got) in [
            ("a list of materials", with(54, 1, 4, 58)),
            ("a list of materials", with(58, 1, 4, 62)),
            ("a list of materials", with(62, 1, 4, 66)),
            ("the named materials", with(78, 1, 0, 82)),
            ("the transform", with(98, 0, 0, end)),
            ("the corners of a chunk", with(154, 10, 2, 176)),
            (
                "the corners of a chunk",
                with(154, 3 * 256, 2 * (3 * 256 - 9), 176),
            ),
            ("the welding of a chunk", with(190, 4, 2, 200)),
            ("the end of the mesh", with(200, 1, 0, end)),
            ("the end of the mesh", with(200, 0, 1, end)),
        ] {
            assert_eq!(got, Err(what.to_string()));
        }
        let long = t([0.0; 3], [300.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let mut b = build(&[long], 1).unwrap().data;
        assert_eq!(b[122 + 12..][..4], [0xFF, 0xFF, 0x79, 0x44]);
        b[122 + 12] = 0;
        let e = strict(&b, 1).unwrap_err();
        assert_eq!(e, "a corner of a big triangle");
    }

    #[test]
    fn a_chunk_splits_at_256_corners_and_at_65_5_units() {
        // Three corners each: 85 triangles have 255.
        let row = |n: usize| -> Vec<Tri> {
            (0..n)
                .map(|i| at((i % 10) as f32, (i / 10) as f32))
                .collect()
        };
        assert_eq!(good(&row(85)).0.chunks, 1);
        assert_eq!(good(&row(86)).0.chunks, 2);
        let with = |tip: [f32; 3]| {
            let mut all = row(85);
            all.push(t([0.0; 3], [0.5, 0.0, 0.0], tip));
            good(&all).0.chunks
        };
        assert_eq!(with([1.0, 0.5, 0.0]), 1, "a corner that is there");
        assert_eq!(with([1.0, 0.7, 0.0]), 2, "the 256th");
        assert_eq!(good(&[at(0.0, 0.0), at(65.0, 0.0)]).0.chunks, 1);
        assert_eq!(good(&[at(0.0, 0.0), at(65.01, 0.0)]).0.chunks, 2);
    }

    #[test]
    fn a_long_triangle_is_a_big_one() {
        let long = t([0.0; 3], [300.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let mut wall = at(5.0, 5.0);
        wall.material = STONE;
        let (b, r, _) = good(&[wall, long]);
        assert_eq!((b.order, b.chunks), (vec![1, 0], 1));
        assert_eq!((r[0].key, r[0].material), (0, WOOD));
        assert_eq!((r[1].key, r[1].material), (1 << 18, STONE));
        // Neighbours share their corners.
        let other = t([300.0, 0.0, 0.0], [0.0; 3], [0.0, 0.0, 1.0]);
        let (b, ..) = good(&[long, other]);
        assert_eq!(u32_at(&b.data, 118), 4);
        // Three corners, the number of the material, and that they are bent along their edge.
        let weld = |i: usize| u32_at(&b.data, 122 + 4 * 16 + 4 + 12 * i + 8) >> 16;
        assert_eq!((weld(0) & 31, weld(1) & 31), (8, 8));
    }

    #[test]
    fn what_is_too_much_is_refused() {
        let long = |i: usize| {
            t(
                [i as f32, 0.0, 0.0],
                [i as f32, 70.0, 0.0],
                [i as f32, 0.0, 1.0],
            )
        };
        let far: Vec<Tri> = (0..21_900).map(long).collect();
        let e = build(&far, 1).unwrap_err();
        assert!(e.contains("65700 corners"), "{e}");
        let far: Vec<Tri> = (0..16_383).map(|i| at(66.0 * i as f32, 0.0)).collect();
        let e = build(&far, 1).unwrap_err();
        assert!(e.contains("16383 chunks"), "{e}");
        assert!(build(&far[1..], 1).is_ok());
        // Also when they would need too many chunks.
        let wide: Vec<Tri> = (0..30_001).map(|i| at(66.0 * i as f32, 0.0)).collect();
        for all in [vec![at(0.0, 0.0); 30_001], wide] {
            let e = build(&all, 1).unwrap_err();
            assert!(e.starts_with("30001 triangles"), "{e}");
        }
        let mut most = vec![at(0.0, 0.0); 30_000];
        // One that is left out doesn't count.
        most.push(t([1.0; 3], [1.0; 3], [1.0; 3]));
        assert_eq!(good(&most).2, 1);
        for v in [f32::NAN, f32::INFINITY] {
            let e = build(&[at(0.0, 0.0), at(v, 0.0)], 1).unwrap_err();
            assert_eq!(e, "a corner is no number");
        }
    }

    #[test]
    fn each_material_has_its_chunk() {
        let paint = |i: u32| Tri {
            material: 7 * i,
            ..at(0.0, 0.0)
        };
        let all: Vec<Tri> = (0..300).rev().map(paint).collect();
        let (b, r, _) = good(&all);
        assert_eq!(b.chunks, 300);
        assert_eq!((r[0].material, r[299].material), (0, 7 * 299));
    }

    #[test]
    fn what_has_no_area_is_dropped_and_counted() {
        let point = t([1.0; 3], [1.0; 3], [1.0; 3]);
        let line = t([0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]);
        let long = t([0.0; 3], [100.0, 0.0, 0.0], [200.0, 0.0, 0.0]);
        // Flattened by the steps of 0.001.
        let sliver = t([0.0; 3], [1.0, 0.0, 0.0], [0.5, 0.0003, 0.0]);
        // A line whose steps are a thousandth of one off it: 1000 * 251 - 501 * 501 is -1.
        let needle = t([0.0; 3], [1.0, 0.501, 0.0], [0.501, 0.251, 0.0]);
        assert_eq!(good(&[at(0.0, 0.0), needle]).2, 1);
        // Its numbers are rounded, so that it has an area.
        let slanted = [7000.0f32, 6300.0, 2590.0].map(|v| v / super::super::UNIT);
        let slanted = t([0.0; 3], slanted.map(|v| 0.3 * v), slanted);
        assert_ne!(normal(&slanted.corners), [0.0; 3], "premise");
        let (_, r, dropped) = good(&[point, line, at(0.0, 0.0), long, sliver, slanted]);
        assert_eq!((r.len(), dropped), (1, 5));
        for only in [vec![point, line, long], vec![]] {
            let e = build(&only, 1).unwrap_err();
            assert_eq!(e, "it has no triangle with an area");
        }
    }

    #[test]
    fn a_lost_a_moved_and_a_repainted_triangle_are_found() {
        let all = [at(0.0, 0.0), at(1.0, 0.0), at(0.0, 0.0)];
        let (b, r, _) = good(&all);
        let without = |n: usize| {
            let (mut r, mut o) = (r.clone(), b.order.clone());
            r.remove(n);
            o.remove(n);
            same(&all, &r, &o)
        };
        // One that is there twice is needed twice.
        for (n, i) in b.order.iter().enumerate() {
            assert_eq!(without(n), Err(Fault::Lost(*i as usize)));
        }
        let change = |f: &dyn Fn(&mut MeshTriangle)| {
            let mut r = r.clone();
            f(&mut r[1]);
            same(&all, &r, &b.order).unwrap_err()
        };
        let key = r[1].key;
        let moved = change(&|t| t.corners[2][1] += 0.0007);
        assert!(
            matches!(moved, Fault::Moved { key: k, .. } if k == key),
            "{moved:?}"
        );
        let turned = change(&|t| t.corners.rotate_left(1));
        assert!(matches!(turned, Fault::Moved { .. }), "{turned:?}");
        let none = change(&|t| t.corners[0][0] = f32::NAN);
        assert!(matches!(none, Fault::Moved { .. }), "{none:?}");
        assert_eq!(change(&|t| t.material = STONE), Fault::Material(key));
        for order in [vec![0, 1], vec![0, 0, 1], vec![0, 1, 3]] {
            assert_eq!(same(&all, &r, &order), Err(Fault::Order), "{order:?}");
        }
    }

    /// Edge (0, 1) of a floor, and what is beyond it.
    #[test]
    fn welding_tells_how_far_a_neighbour_is_bent() {
        let floor = t([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let weld = |tip: [f32; 3]| {
            let all = [floor, t([1.0, 0.0, 0.0], [0.0; 3], tip)];
            welding(&all, &[0, 1])[&0]
        };
        assert_eq!(weld([0.5, -1.0, 0.0]), 0x3DEF, "flat");
        assert_eq!(weld([0.5, 0.0, 1.0]), 0x3DE8, "a wall that rises");
        assert_eq!(weld([0.5, 0.0, -1.0]), 0x3DF6, "one that falls away");
        assert_eq!(welding(&[floor], &[0])[&0], 0x3DEF, "none");
        let wall = t([1.0, -0.0, 0.0], [-0.0; 3], [0.5, 0.0, 1.0]);
        assert_eq!(welding(&[floor, wall], &[0, 1])[&0], 0x3DE8, "-0 is 0");
        // The other edges have the higher bits.
        let side = t([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 5.0]);
        let up = welding(&[floor, side], &[0, 1])[&0];
        assert!(
            up & 31 == 15 && up >> 5 & 31 < 15 && up >> 10 == 15,
            "{up:#x}"
        );
        // Neighbours in two chunks.
        let mut wall = t([1.0, 0.0, 0.0], [0.0; 3], [0.5, 0.0, 1.0]);
        wall.material = STONE;
        let (b, ..) = good(&[floor, wall]);
        assert_eq!(b.chunks, 2);
        let floors = 0x3DE8u16.to_le_bytes();
        assert!(b.data.windows(2).any(|w| w == floors));
    }
}
