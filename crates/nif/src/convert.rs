//! A mesh for Skyrim LE as one for SE (Note KY), by the rules the game's own files follow: only shapes, their data,
//! skin partitions and particle systems differ, and block numbers.
use crate::arrays::{field, int, Block};
use crate::blocks::{all_links, sweep};
use crate::edit::vertex::describe;
use crate::geom::skin_partition::{block_cursor, tris, u16s};
use crate::header::Header;
use crate::model::{read_model, NifModel};
use crate::net::read_net;
use crate::schema::{is_a, Links};
use crate::text::{label, lossy};
use crate::write::NifDoc;
use std::collections::{BTreeSet, HashSet};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Options {
    /// Skinned shapes become the kind that hair, brows and heads have.
    pub head_part: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Converted {
    pub bytes: Vec<u8>,
    pub notes: Vec<String>,
}

/// What the game's particle systems have, all of them.
const PARTICLES: u64 = 0x0840_2000_0400_0051;
const POSITION: u64 = 0x1;
const UV: u64 = 0x2;
const NORMAL: u64 = 0x8;
const TANGENT: u64 = 0x10;
const COLOR: u64 = 0x20;
const SKIN: u64 = 0x40;
/// Which eye a vertex is of.
const EYE: u64 = 0x100;
const DYNAMIC: u64 = 0x400;

/// Many shapes can name one data block, and each gets its own copy. The game's largest file has 5.4 MB.
const MOST_BYTES: usize = 256 << 20;

fn half(v: f32) -> [u8; 2] {
    half::f16::from_f32(v).to_le_bytes()
}

/// Cut off, not rounded, as the game's are.
fn unit(v: f32) -> u8 {
    ((v + 1.0) / 2.0 * 255.0) as u8
}

fn share(v: f32) -> u8 {
    (v * 255.0) as u8
}

/// The numbers of an old data block, as stored.
struct Data {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    tangents: Vec<[f32; 3]>,
    bitangents: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    uvs: Vec<[f32; 2]>,
    triangles: Vec<[u16; 3]>,
    sphere: Vec<u8>,
    /// It has a block of further values, which goes with it.
    more: bool,
}

impl Data {
    /// Whether a value is no number.
    fn odd(&self) -> bool {
        let threes = [
            &self.positions,
            &self.normals,
            &self.tangents,
            &self.bitangents,
        ];
        let mut all = threes.iter().flat_map(|v| v.as_flattened());
        all.any(|v| !v.is_finite()) || self.uvs.as_flattened().iter().any(|v| !v.is_finite())
    }
    /// How far a texture place moves, at most.
    fn coarse(&self) -> f32 {
        let moved = |v: &f32| (half::f16::from_f32(*v).to_f32() - v).abs();
        self.uvs
            .as_flattened()
            .iter()
            .map(moved)
            .fold(0.0, f32::max)
    }
}

/// None: it has no vertices.
fn data(h: &Header, b: &[u8], block: i64) -> Result<Option<Data>, String> {
    if block < 0 {
        return Ok(None);
    }
    let d = Block::read(h, b, block, 0)?;
    if h.kind(block as usize) != b"NiTriShapeData" {
        return Err("it is made of strips, which can't be converted".into());
    }
    let positions = d.floats::<3>("Vertices");
    let n = positions.len();
    if n == 0 {
        return match int(&d.fields, "Num Vertices") {
            Some(1..) => Err("its data counts vertices and has none".into()),
            _ => Ok(None),
        };
    }
    let numbers = d.raw(field(&d.fields, "Triangles")).as_chunks().0;
    let numbers: Vec<u16> = numbers.iter().map(|x| u16::from_le_bytes(*x)).collect();
    if let Some(v) = numbers.iter().find(|v| usize::from(**v) >= n) {
        return Err(format!("a triangle names vertex {v} of {n}"));
    }
    Ok(Some(Data {
        normals: d.floats("Normals"),
        tangents: d.floats("Tangents"),
        bitangents: d.floats("Bitangents"),
        colors: d.floats("Vertex Colors"),
        triangles: numbers.as_chunks().0.to_vec(),
        sphere: d.raw(field(&d.fields, "Bounding Sphere")).to_vec(),
        uvs: d.floats("UV Sets"),
        more: int(&d.fields, "Additional Data").is_some_and(|r| r >= 0),
        positions,
    }))
}

/// A partition of an LE file.
pub(crate) struct Part {
    /// From the numbers it counts to its bones.
    head: Vec<u8>,
    pub(crate) bones: Vec<u16>,
    pub(crate) map: Vec<u16>,
    /// Weights to a vertex.
    pub(crate) wide: usize,
    pub(crate) weights: Vec<u8>,
    pub(crate) indices: Vec<u8>,
    /// Numbers of the shape's vertices.
    pub(crate) triangles: Vec<[u16; 3]>,
    /// The level of detail, and whether the buffer is global.
    tail: Vec<u8>,
}

pub(crate) fn parts(h: &Header, b: &[u8], block: usize) -> Result<Vec<Part>, String> {
    let bad = |e: crate::NifError| format!("its skin partition can't be read: {e}");
    let without = |what: &str| format!("its skin partition has no {what}");
    let mut c = block_cursor(h, b, block).map_err(bad)?;
    let mut out = vec![];
    for _ in 0..c.u32().map_err(bad)? {
        let at = c.pos();
        let mut count = || c.u16().map(usize::from).map_err(bad);
        let (vertices, faces, bones) = (count()?, count()?, count()?);
        let (strips, wide) = (count()?, count()?);
        let bones = u16s(&mut c, bones).map_err(bad)?;
        let head = b[at..c.pos()].to_vec();
        if strips > 0 {
            return Err("its skin partition is made of strips, which can't be converted".into());
        }
        if wide > 4 {
            return Err(format!(
                "its vertices hang on {wide} bones, and SE has room for 4"
            ));
        }
        let mapped = c.u8().map_err(bad)? != 0;
        let map = mapped.then(|| u16s(&mut c, vertices)).transpose();
        let map = map.map_err(bad)?;
        let weighed = c.u8().map_err(bad)? != 0;
        if vertices > 0 && !(weighed && wide > 0) {
            return Err(without("weights"));
        }
        let weights = c.take(vertices * wide * 4).map_err(bad)?.to_vec();
        if c.u8().map_err(bad)? == 0 && faces > 0 {
            return Err(without("triangles"));
        }
        let mut triangles = tris(&mut c, faces).map_err(bad)?;
        if c.u8().map_err(bad)? == 0 && vertices > 0 {
            return Err(without("bones"));
        }
        let indices = c.take(vertices * wide).map_err(bad)?.to_vec();
        let map = map.unwrap_or_else(|| (0..=u16::MAX).take(vertices).collect());
        for v in triangles.as_flattened_mut() {
            let of = map.get(usize::from(*v)).copied();
            *v = of.ok_or("a triangle of its skin partition names a vertex that isn't there")?;
        }
        out.push(Part {
            head,
            bones,
            map,
            wide,
            weights,
            indices,
            triangles,
            tail: c.take(2).map_err(bad)?.to_vec(),
        });
    }
    Ok(out)
}

/// The weights and bones of each of `n` vertices as SE stores them: bones by their number in the skin.
fn hung(parts: &[Part], n: usize) -> Result<Vec<[u8; 12]>, String> {
    let mut out: Vec<Option<[u8; 12]>> = vec![None; n];
    for p in parts {
        for (i, v) in p.map.iter().enumerate() {
            let mut record = [0; 12];
            for k in 0..p.wide {
                let at = i * p.wide + k;
                let weight = p.weights.as_chunks().0[at];
                record[2 * k..2 * k + 2].copy_from_slice(&half(f32::from_le_bytes(weight)));
                let bone = p.bones.get(usize::from(p.indices[at]));
                let bone = bone.ok_or("a vertex names a bone that its skin partition lacks")?;
                record[8 + k] = u8::try_from(*bone)
                    .map_err(|_| "its skin has more than 256 bones, and SE has room for no more")?;
            }
            let spot = out.get_mut(usize::from(*v));
            let spot = spot.ok_or("its skin partition names a vertex that isn't there")?;
            // A place without a weight names any bone, and each partition has its own order.
            let pulls = |r: &[u8; 12]| {
                let mut all = [0, 1, 2, 3].map(|k| match [r[2 * k], r[2 * k + 1]] {
                    [0, 0] => None,
                    w => Some((w, r[8 + k])),
                });
                all.sort_unstable();
                all
            };
            if spot.is_some_and(|old| pulls(&old) != pulls(&record)) {
                return Err(format!(
                    "two skin partitions hang vertex {v} on different bones"
                ));
            }
            *spot = Some(record);
        }
    }
    Ok(out.into_iter().map(Option::unwrap_or_default).collect())
}

/// How many triangles of the data no partition has, and how many only face the other way there.
fn lost(data: &[[u16; 3]], parts: &[Part]) -> [usize; 2] {
    // From its smallest corner on: which corner is first says nothing, which way round does.
    let turned = |t: &[u16; 3]| {
        let mut t = *t;
        let least = (0..3).min_by_key(|i| t[*i]).unwrap_or(0);
        t.rotate_left(least);
        t
    };
    let drawn = parts.iter().flat_map(|p| &p.triangles).map(turned);
    let drawn: HashSet<[u16; 3]> = drawn.collect();
    let own: HashSet<[u16; 3]> = data.iter().map(turned).collect();
    let mut out = [0; 2];
    for t in data.iter().map(turned) {
        let [a, b, c] = t;
        // One whose corners are the same has no area, and the game's tools leave it out.
        if a == b || b == c || a == c || drawn.contains(&t) {
            continue;
        }
        // Where the data has both sides, the one that is missing is lost.
        let back = [a, c, b];
        out[usize::from(drawn.contains(&back) && !own.contains(&back))] += 1;
    }
    out
}

type Three = [f32; 3];

/// Along V and along U of the texture, at right angles to the normal and to each other.
fn tangents(d: &Data) -> (Vec<Three>, Vec<Three>) {
    let dot = |a: Three, b: Three| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mix = |a: Three, x: f32, b: Three, y: f32| [0, 1, 2].map(|i| a[i] * x + b[i] * y);
    let unit = |v: Three| match dot(v, v).sqrt() {
        l if l > 0.0 && l.is_finite() => Some(v.map(|x| x / l)),
        _ => None,
    };
    let n = d.positions.len();
    let (mut along_v, mut along_u) = (vec![[0.0; 3]; n], vec![[0.0; 3]; n]);
    for t in &d.triangles {
        let [a, b, c] = t.map(usize::from);
        let side = |to: usize| mix(d.positions[to], 1.0, d.positions[a], -1.0);
        let on = |to: usize| [0, 1].map(|i| d.uvs[to][i] - d.uvs[a][i]);
        let (e, f, [eu, ev], [fu, fv]) = (side(b), side(c), on(b), on(c));
        let way = if eu * fv - fu * ev < 0.0 { -1.0 } else { 1.0 };
        for (sum, dir) in [
            (&mut along_v, mix(f, eu * way, e, -fu * way)),
            (&mut along_u, mix(e, fv * way, f, -ev * way)),
        ] {
            let Some(dir) = unit(dir) else { continue };
            for i in [a, b, c] {
                sum[i] = mix(sum[i], 1.0, dir, 1.0);
            }
        }
    }
    for i in 0..n {
        let up = d.normals[i];
        let flat = |v: Three, off: Three| mix(v, 1.0, off, -dot(v, off));
        let v = unit(flat(along_v[i], up)).unwrap_or([up[1], up[2], up[0]]);
        let u = unit(flat(flat(along_u[i], up), v));
        let cross = [
            up[1] * v[2] - up[2] * v[1],
            up[2] * v[0] - up[0] * v[2],
            up[0] * v[1] - up[1] * v[0],
        ];
        (along_v[i], along_u[i]) = (v, u.unwrap_or(cross));
    }
    (along_v, along_u)
}

/// What is known of the file while its blocks are changed.
struct Work<'a> {
    h: &'a Header,
    b: &'a [u8],
    m: &'a NifModel,
    head_part: bool,
    /// Shapes that particles start from.
    emitters: BTreeSet<usize>,
    /// Below the second child of a switch node.
    switched: BTreeSet<usize>,
    /// Skin partitions that are done.
    parts: BTreeSet<usize>,
    /// What the shapes may still hold.
    room: usize,
    doc: NifDoc<'a>,
    notes: Vec<String>,
}

/// The start of a shape or particle system up to its geometry, and its shader and alpha.
fn frame<'a>(s: &Block<'a>) -> Result<(&'a [u8], [&'a [u8]; 2]), String> {
    let first = field(&s.fields, "Data").ok_or("it has no data")?.at;
    let refs = ["Shader Property", "Alpha Property"].map(|n| s.raw(field(&s.fields, n)));
    Ok((&s.bytes[..first], refs))
}

impl Work<'_> {
    fn particles(&mut self, i: usize) -> Result<(), String> {
        let s = Block::read(self.h, self.b, i as i64, 0)?;
        let (head, refs) = frame(&s)?;
        let at = |n: &str| field(&s.fields, n).map(|f| f.at).ok_or("it is cut off");
        let (far, rest) = (at("Far Begin")?, at("World Space")?);
        let mut d = head.to_vec();
        d.extend([0; 16]);
        d.extend(s.raw(field(&s.fields, "Skin Instance")));
        d.extend(refs.concat());
        d.extend(PARTICLES.to_le_bytes());
        d.extend(&s.bytes[far..rest]);
        d.extend(s.raw(field(&s.fields, "Data")));
        d.extend(&s.bytes[rest..]);
        self.doc.set_block(i as u32, d);
        Ok(())
    }

    fn shape(&mut self, i: usize, name: &str) -> Result<(), String> {
        let s = Block::read(self.h, self.b, i as i64, 0)?;
        let skin = int(&s.fields, "Skin Instance").filter(|s| *s >= 0);
        if self.switched.contains(&i) {
            if skin.is_some() {
                return Err(
                    "it has a skin, and the second child of a switch node stays as it is".into(),
                );
            }
            self.notes.push(format!(
                "{name} stays as it is, as the second child of a switch node does in the game's files"
            ));
            return Ok(());
        }
        match self.h.kind(i) {
            b"NiTriShape" => {}
            b"BSLODTriShape" => self.notes.push(format!(
                "{name} loses its three sizes for the distance, which SE doesn't have"
            )),
            b"NiTriStrips" => return Err("it is made of strips, which can't be converted".into()),
            b"BSSegmentedTriShape" => {
                return Err("it has segments, which can't be converted".into())
            }
            k => return Err(format!("a {} can't be converted", label(&lossy(k)))),
        }
        let (head, refs) = frame(&s)?;
        let mut body = head.to_vec();
        self.doc
            .set_kind(i as u32, b"BSTriShape")
            .map_err(|e| e.to_string())?;
        let block = int(&s.fields, "Data").unwrap_or(-1);
        let Some(mut d) = data(self.h, self.b, block)? else {
            if skin.is_some() {
                return Err("it has a skin and no vertices".into());
            }
            body.extend([0; 16]);
            body.extend((-1i32).to_le_bytes());
            body.extend(refs.concat());
            body.extend([0; 20]);
            self.doc.set_block(i as u32, body);
            return Ok(());
        };
        let n = d.positions.len();

        let shader = self.m.shape(i as u32).and_then(|s| s.shader);
        let lit = shader.and_then(|s| self.m.lighting.get(&s));
        let bumps = d.normals.clone();
        // Model_Space_Normals: none of the game's 4,072 shapes with it has normals, and all others that are lit do.
        let in_model = lit.is_some_and(|l| l.lighting.slsf1 & 1 << 12 != 0);
        if lit.is_some() && !in_model && d.normals.is_empty() {
            self.notes.push(format!(
                "{name} has no normals, though its normal map isn't in model space: light will look wrong on it"
            ));
        }
        if d.odd() {
            self.notes
                .push(format!("{name} has values that are no numbers"));
        }
        let coarse = d.coarse();
        if coarse == f32::INFINITY {
            self.notes.push(format!(
                "{name} has texture places past 65,504, which SE can't store"
            ));
        } else if coarse >= 1.0 / 256.0 {
            self.notes.push(format!(
                "{name}: its texture places move by up to {coarse:.4} of the texture, because SE stores them coarser"
            ));
        }
        if d.more {
            self.notes.push(format!(
                "{name} loses its NiAdditionalGeometryData, which no mesh of the game for SE has"
            ));
        }
        if in_model && !d.normals.is_empty() {
            (d.normals, d.tangents, d.bitangents) = (vec![], vec![], vec![]);
            self.notes.push(format!(
                "{name} loses its normals and tangents: its normal map is in model space, and the game's files have none then"
            ));
        }
        if lit.is_some() && !d.normals.is_empty() && !d.uvs.is_empty() && d.tangents.is_empty() {
            (d.tangents, d.bitangents) = tangents(&d);
            self.notes
                .push(format!("{name} had no tangents; they are calculated"));
        }
        let odd = |v: &f32| !(0.0..=1.0).contains(v);
        if d.colors.as_flattened().iter().any(odd) {
            self.notes.push(format!(
                "{name} has vertex colours outside of 0 to 1, which are cut off"
            ));
        }

        let dynamic = self.head_part && skin.is_some();
        // As all 3,233 of the game's: without it the reflections of both eyes are those of the left one.
        let eye = dynamic && lit.is_some_and(|l| l.lighting.shader_type == 16);
        let hung = match skin {
            None => None,
            Some(skin) => {
                let s = Block::read(self.h, self.b, skin, 0)?;
                let part = int(&s.fields, "Skin Partition").and_then(|p| usize::try_from(p).ok());
                let part = part.ok_or("its skin has no partition")?;
                if !self.parts.insert(part) {
                    return Err("another shape has the same skin partition".into());
                }
                let parts = parts(self.h, self.b, part)?;
                let hung = hung(&parts, n)?;
                let bones = int(&s.fields, "Num Bones").unwrap_or(0);
                if let Some(b) = parts
                    .iter()
                    .flat_map(|p| &p.bones)
                    .find(|b| i64::from(**b) >= bones)
                {
                    return Err(format!("its skin partition names bone {b} of {bones}"));
                }
                let [lost, other] = lost(&d.triangles, &parts);
                if other > 0 {
                    self.notes.push(format!(
                        "{name} has triangles that face the other way in its skin partitions, which SE draws: {other}"
                    ));
                }
                let weights = parts.iter().flat_map(|p| p.weights.as_chunks().0);
                if weights
                    .map(|w| f32::from_le_bytes(*w))
                    .any(|w| !w.is_finite())
                {
                    self.notes
                        .push(format!("{name} has weights that are no numbers"));
                }
                if lost > 0 {
                    self.notes.push(format!(
                        "{name} has triangles in none of its skin partitions, and SE doesn't draw them: {lost}"
                    ));
                }
                if self.emitters.contains(&i) {
                    self.notes.push(format!(
                        "{name} has a skin, and particles start from it: none of the game's emitter meshes has one"
                    ));
                }
                Some((part, hung, parts))
            }
        };
        let flags = [
            (POSITION, !dynamic),
            (UV, !d.uvs.is_empty()),
            (NORMAL, !d.normals.is_empty()),
            (TANGENT, !d.tangents.is_empty()),
            (COLOR, !d.colors.is_empty()),
            (SKIN, hung.is_some()),
            (EYE, eye),
            (DYNAMIC, dynamic),
        ];
        let flags = flags
            .iter()
            .fold(0, |all, (f, on)| all | if *on { *f } else { 0 });
        // A dynamic one has the size of its positions beside.
        let desc = describe(if dynamic { 0x40 } else { 0 }, flags);
        // The copy for particles has at most 12 bytes a vertex more, and the triangles again. The old block is read for
        // each shape that names it, which takes its time.
        let size = n * (desc as usize % 16 * 4 + 16) + 2 * 6 * d.triangles.len();
        let size = size + self.h.sizes[block as usize] as usize;
        let room = self.room.checked_sub(size);
        self.room = room.ok_or("the shapes up to it take more room than a mesh may have here")?;
        let across = |v: usize| d.bitangents.get(v).map_or(0.0, |b| b[0]).to_le_bytes();
        let mut records = Vec::with_capacity(n * (desc as usize % 16 * 4));
        for v in 0..n {
            if !dynamic {
                records.extend(d.positions[v].iter().flat_map(|x| x.to_le_bytes()));
                records.extend(across(v));
            }
            if let Some(uv) = d.uvs.get(v) {
                records.extend(uv.iter().flat_map(|x| half(*x)));
            }
            let side = d.bitangents.get(v).map(|b| b.map(unit));
            if let Some(up) = d.normals.get(v) {
                records.extend(up.map(unit));
                records.push(side.map_or(0, |b| b[1]));
            }
            if let Some(along) = d.tangents.get(v) {
                records.extend(along.map(unit));
                records.push(side.map_or(0, |b| b[2]));
            }
            if let Some(c) = d.colors.get(v) {
                records.extend(c.map(share));
            }
            if let Some((_, hung, _)) = &hung {
                records.extend(hung[v]);
            }
            if eye {
                let right = d.positions[v][0] > 0.0;
                records.extend(if right { 1.0f32 } else { 0.0 }.to_le_bytes());
            }
        }

        let (count, faces) = (n as u16, d.triangles.len() as u16);
        let numbers = |t: &[[u16; 3]]| -> Vec<u8> {
            t.as_flattened()
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect()
        };
        let triangles = numbers(&d.triangles);
        match hung.is_some() && !dynamic {
            true => body.extend([0; 16]),
            false => body.extend(&d.sphere),
        }
        body.extend(skin.map_or(-1, |s| s as i32).to_le_bytes());
        body.extend(refs.concat());
        body.extend(desc.to_le_bytes());
        if let Some((part, _, parts)) = hung {
            body.extend(0u16.to_le_bytes());
            body.extend(if dynamic { count } else { 0 }.to_le_bytes());
            body.extend([0; 8]); // no data of its own, no copy for particles
            let mut p = (parts.len() as u32).to_le_bytes().to_vec();
            p.extend((records.len() as u32).to_le_bytes());
            p.extend((records.len() as u32 / u32::from(count)).to_le_bytes());
            p.extend(desc.to_le_bytes());
            p.extend(records);
            for x in parts {
                let triangles = numbers(&x.triangles);
                p.extend(x.head);
                p.push(1);
                p.extend(x.map.iter().flat_map(|v| v.to_le_bytes()));
                p.push(1);
                p.extend(x.weights);
                p.push(1);
                p.extend(&triangles);
                p.push(1);
                p.extend(x.indices);
                p.extend(x.tail);
                p.extend(desc.to_le_bytes());
                p.extend(triangles);
            }
            self.doc.set_block(part as u32, p);
        } else {
            body.extend(faces.to_le_bytes());
            body.extend(count.to_le_bytes());
            body.extend(((records.len() + triangles.len()) as u32).to_le_bytes());
            body.extend(records);
            body.extend(&triangles);
            if self.emitters.contains(&i) {
                // Not bytes: numbers of 16 bits, but for the normals.
                body.extend((u32::from(count) * 6 + u32::from(faces) * 3).to_le_bytes());
                let halves = |v: &[Three]| -> Vec<u8> {
                    v.as_flattened().iter().flat_map(|x| half(*x)).collect()
                };
                body.extend(halves(&d.positions));
                match bumps.is_empty() {
                    true => body.extend(vec![0; 6 * n]),
                    false => body.extend(halves(&bumps)),
                }
                body.extend(&triangles);
            } else {
                body.extend([0; 4]);
            }
        }
        if dynamic {
            let kind = self.doc.set_kind(i as u32, b"BSDynamicTriShape");
            kind.map_err(|e| e.to_string())?;
            body.extend((n as u32 * 16).to_le_bytes());
            for (v, at) in d.positions.iter().enumerate() {
                body.extend(at.iter().flat_map(|x| x.to_le_bytes()));
                body.extend(across(v));
            }
        }
        self.doc.set_block(i as u32, body);
        Ok(())
    }
}

/// The blocks below the second child of a switch node.
fn switched(h: &Header, all: &[Links]) -> BTreeSet<usize> {
    let children = |i: usize| {
        let of = all[i].refs.iter().filter(|r| r.field == "Children");
        of.map(|r| usize::try_from(r.to).ok())
    };
    let switches = (0..all.len()).filter(|i| h.kind(*i) == b"NiSwitchNode");
    let mut todo: Vec<usize> = switches.filter_map(|i| children(i).nth(1)?).collect();
    let mut out = BTreeSet::new();
    while let Some(i) = todo.pop() {
        if i < all.len() && out.insert(i) {
            todo.extend(children(i).flatten());
        }
    }
    out
}

/// `b` for SE. A file for SE comes back as it is. The error starts with the name of the shape.
pub fn to_se(b: &[u8], o: &Options) -> Result<Converted, String> {
    within(b, o, MOST_BYTES)
}

/// The same for shapes of `room` bytes together.
#[doc(hidden)]
pub fn within(b: &[u8], o: &Options, room: usize) -> Result<Converted, String> {
    let h = Header::parse(b).map_err(|e| e.to_string())?;
    if h.bsver == 100 {
        return Ok(Converted {
            bytes: b.to_vec(),
            notes: vec![],
        });
    }
    let all = all_links(&h, b, false).map_err(|e| e.to_string())?;
    let m = read_model(b).map_err(|e| e.to_string())?;
    let from = (0..all.len()).filter(|i| h.kind(*i) == b"NiPSysMeshEmitter");
    let from = from.flat_map(|i| all[i].refs.iter().filter(|r| r.field == "Emitter Meshes"));
    let emitters = from.filter_map(|r| usize::try_from(r.to).ok()).collect();
    let mut w = Work {
        h: &h,
        b,
        m: &m,
        head_part: o.head_part,
        emitters,
        switched: switched(&h, &all),
        parts: BTreeSet::new(),
        room,
        doc: NifDoc::open(b).map_err(|e| e.to_string())?,
        notes: vec![],
    };
    w.doc.set_bsver(100);
    for i in 0..all.len() {
        let kind = h.kind(i);
        let shape = is_a(kind, "NiTriBasedGeom") || is_a(kind, "BSTriShape");
        if !shape && !is_a(kind, "NiParticleSystem") {
            continue;
        }
        let name = read_net(&h, b, i).ok().and_then(|n| h.string(n.name));
        let name = match name.filter(|n| !n.is_empty()) {
            Some(n) => label(&lossy(n)).into_owned(),
            None => format!("block {i}"),
        };
        let done = if shape {
            w.shape(i, &name)
        } else {
            w.particles(i)
        };
        done.map_err(|e| format!("{name}: {e}"))?;
    }
    let left = |i: &usize| h.kind(*i) == b"NiSkinPartition" && !w.parts.contains(i);
    if let Some(i) = (0..all.len()).find(left) {
        return Err(format!(
            "block {i}: a skin partition that belongs to no shape"
        ));
    }
    let (bytes, _) = sweep(w.doc.bytes(), &all).map_err(|e| e.to_string())?;
    Ok(Converted {
        bytes,
        notes: w.notes,
    })
}
