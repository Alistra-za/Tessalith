//! Geometry from arrays into an SE mesh, as a new shape or in place of one (Notes QC, QD). Sdc works out what the arrays
//! don't say: the vertex layout, the tangents, the bounding sphere and the copy for particles, and for a skinned shape
//! the skin (`put_skin`).
use crate::arrays::{int, Block, Mat4};
use crate::blocks::{add, all_links, moved, name_of, place, reached, Changed, Note, Refused};
use crate::edit::vertex::describe;
use crate::geom::{read_shape, usable};
use crate::graph::{place as world_of, read_graph};
use crate::header::Header;
use crate::model::{read_model, NifModel, ShapeModel};
use crate::net::{encode_net, read_net};
use crate::props::decode_effect;
use crate::put_skin;
use crate::schema::{self, is_a};
use crate::text::lossy;
use crate::vertices::{self, numbers, particle_copy, Three, Vertices};
use crate::write::NifDoc;
use std::collections::BTreeMap;

/// The arrays of one shape, named as `export` writes them. Each list but `triangles` is empty or one per vertex.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arrays {
    /// What the errors and notes call them: `<key>_v` and so on.
    pub key: String,
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub normals: Vec<[f32; 3]>,
    /// Along the V of the UVs, as `export` names them.
    pub tangents: Vec<[f32; 3]>,
    pub bitangents: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 4]>,
    pub triangles: Vec<[i32; 3]>,
    /// Shape to root; never applied.
    pub world: Option<Mat4>,
    pub skin: Option<Weights>,
    /// The body part of each triangle, -1 for not said; empty for none.
    pub part: Vec<i32>,
}

/// The weights of a skinned shape, as `export` writes them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Weights {
    /// Names as the file stores them, in the order of the weights' columns.
    pub bones: Vec<Vec<u8>>,
    /// Vertices x bones.
    pub weights: Vec<f32>,
    /// From the space of the vertices to that of each bone; empty: as the replaced shape has them.
    pub skin2bone: Vec<Mat4>,
    pub root2skin: Option<Mat4>,
}

/// Shapes and nodes by name, or `#` and a block number.
#[derive(Debug, Clone, Copy)]
pub enum Target<'a> {
    /// This shape gets the arrays; all else of it stays.
    Replace(&'a [u8]),
    /// A new shape `name` with copies of the shader, texture set and alpha of `shape`, under `under` (empty: the node
    /// that holds `shape`).
    Like {
        shape: &'a [u8],
        under: &'a [u8],
        name: &'a [u8],
    },
}

const POSITION: u64 = 0x1;
const UV: u64 = 0x2;
const NORMAL: u64 = 0x8;
const TANGENT: u64 = 0x10;
const COLOR: u64 = 0x20;
const SKIN: u64 = 0x40;
/// A second UV set, landscape, eye and instance data: none of them can be written here.
const OTHERS: u64 = 0x4 | 0x80 | 0x100 | 0x200;
const MODEL_SPACE: u32 = 1 << 12;
/// The largest half float.
const HALF: f32 = 65504.0;
/// NiObjectNET is followed by flags, transform and collision.
const AV: usize = 4 + 52 + 4;

pub(crate) fn refuse<T>(why: String) -> Result<T, Refused> {
    Err(Refused::Shape(why))
}

pub(crate) fn told(why: String) -> Note {
    Note::Told(why)
}

pub(crate) fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The one mesh shape that `text` means.
fn shape<'a>(h: &Header, m: &'a NifModel, text: &[u8]) -> Result<&'a ShapeModel, Refused> {
    let name = lossy(text);
    let named: Vec<&ShapeModel> = m
        .shapes
        .iter()
        .filter(|s| !text.is_empty() && s.name.as_deref() == Some(&name[..]))
        .collect();
    let number: Option<u32> = name.strip_prefix('#').and_then(|n| n.parse().ok());
    let found = match named.as_slice() {
        [one] => Some(*one),
        [] => number.and_then(|n| m.shapes.iter().find(|s| s.block == n)),
        many => {
            return Err(Refused::Several {
                name,
                found: many.len(),
            })
        }
    };
    let Some(found) = found else {
        return refuse(format!("the file has no shape {name}"));
    };
    let block = found.block as usize;
    let kind = h.kind(block);
    let why = match kind {
        b"BSTriShape" => return Ok(found),
        b"BSSubIndexTriShape" => "has segments, which can't be made",
        b"BSDynamicTriShape" => "is a head part (FaceGen), which can't be changed so",
        _ => {
            let kind = lossy(kind);
            return refuse(format!(
                "{name} is a {kind}, and only a BSTriShape can be changed so"
            ));
        }
    };
    refuse(format!("{name} {why}"))
}

/// What the shader of the shape needs of the vertices.
#[derive(Default)]
struct Needs {
    lit: bool,
    model_space: bool,
    textured: bool,
}

fn needs(h: &Header, b: &[u8], m: &NifModel, shader: Option<u32>) -> Needs {
    let Some(shader) = shader else {
        return Needs::default();
    };
    if let Some(l) = m.lighting.get(&shader) {
        let set = l.texture_set.and_then(|s| m.texsets.get(&s));
        return Needs {
            lit: true,
            model_space: l.lighting.slsf1 & MODEL_SPACE != 0,
            textured: set.is_some_and(|s| s.raw.slots.iter().any(|p| !p.is_empty())),
        };
    }
    let effect = decode_effect(h, b, shader as usize);
    Needs {
        textured: effect.is_ok_and(|e| !e.source.raw.is_empty() || !e.greyscale.raw.is_empty()),
        ..Needs::default()
    }
}

/// The arrays as they go into a file.
struct Checked {
    normals: Vec<Three>,
    tangents: Vec<Three>,
    bitangents: Vec<Three>,
    triangles: Vec<[u16; 3]>,
}

pub(crate) fn dot(a: Three, b: Three) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The first row that `ok` doesn't take.
fn rows<const N: usize>(
    key: &str,
    what: &str,
    v: &[[f32; N]],
    ok: impl Fn(f32) -> bool,
    why: &str,
) -> Result<(), Refused> {
    match v.iter().position(|row| !row.iter().all(|x| ok(*x))) {
        Some(i) => refuse(format!("{key}_{what}: row {i} {why}")),
        None => Ok(()),
    }
}

/// Those that `wrong` says are made 1 long. How many.
fn unit(v: &mut [Three], wrong: impl Fn(Three) -> bool) -> usize {
    let mut changed = 0;
    for x in v {
        if wrong(*x) {
            let long = dot(*x, *x).sqrt();
            *x = x.map(|c| c / long);
            changed += 1;
        }
    }
    changed
}

/// Refuses what can't be a mesh, by the name of the array and the first bad row.
fn check(a: &Arrays, notes: &mut Vec<Note>) -> Result<Checked, Refused> {
    let key = &a.key[..];
    let n = a.positions.len();
    for (what, len, one) in [("v", n, "vertices"), ("t", a.triangles.len(), "triangles")] {
        if len == 0 {
            return refuse(format!("{key}_{what}: no rows"));
        }
        if len > usize::from(u16::MAX) {
            return refuse(format!(
                "{key}_{what}: {len} {one}, and a shape holds at most 65535"
            ));
        }
    }
    for (what, len) in [
        ("uv", a.uvs.len()),
        ("n", a.normals.len()),
        ("tan", a.tangents.len()),
        ("bit", a.bitangents.len()),
        ("c", a.colors.len()),
    ] {
        if len != 0 && len != n {
            return refuse(format!("{key}_{what}: {len} rows for {n} vertices"));
        }
    }
    if a.tangents.is_empty() != a.bitangents.is_empty() {
        let [there, missing] = match a.tangents.is_empty() {
            true => ["bit", "tan"],
            false => ["tan", "bit"],
        };
        return refuse(format!("{key}_{missing}: missing beside {key}_{there}"));
    }
    let number = "is no finite number up to 1e18";
    rows(key, "v", &a.positions, usable, number)?;
    rows(key, "uv", &a.uvs, f32::is_finite, "is no finite number")?;
    let half = |x: f32| x.abs() <= HALF;
    let past = "is past 65504, which a half float can't hold";
    rows(key, "uv", &a.uvs, half, past)?;
    rows(key, "n", &a.normals, usable, number)?;
    let frame = "is no finite number up to 1e18; without _tan and _bit they are calculated";
    rows(key, "tan", &a.tangents, usable, frame)?;
    rows(key, "bit", &a.bitangents, usable, frame)?;
    let share = |x: f32| (0.0..=1.0).contains(&x);
    rows(key, "c", &a.colors, share, "has a value not from 0 to 1")?;
    // None of the game's normals is shorter than half.
    if let Some(i) = a.normals.iter().position(|x| dot(*x, *x) < 0.25) {
        return refuse(format!("{key}_n: row {i} has no direction"));
    }

    let mut triangles = Vec::with_capacity(a.triangles.len());
    for (i, t) in a.triangles.iter().enumerate() {
        let corner = |v: i32| u16::try_from(v).ok().filter(|v| usize::from(*v) < n);
        match t.map(corner) {
            [Some(x), Some(y), Some(z)] => triangles.push([x, y, z]),
            _ => {
                let bad = t.iter().find(|v| corner(**v).is_none()).unwrap_or(&0);
                return refuse(format!("{key}_t: row {i} names vertex {bad} of {n}"));
            }
        }
    }

    let (mut used, mut flat, mut away) = (vec![false; n], 0, 0);
    for t in &triangles {
        let [x, y, z] = t.map(usize::from);
        [x, y, z].iter().for_each(|i| used[*i] = true);
        let p = |i: usize| a.positions[i].map(f64::from);
        let (p0, p1, p2) = (p(x), p(y), p(z));
        let e = [0, 1, 2].map(|i| p1[i] - p0[i]);
        let f = [0, 1, 2].map(|i| p2[i] - p0[i]);
        let face = [
            e[1] * f[2] - e[2] * f[1],
            e[2] * f[0] - e[0] * f[2],
            e[0] * f[1] - e[1] * f[0],
        ];
        if face == [0.0; 3] {
            flat += 1;
        } else if let (Some(i), Some(j), Some(k)) =
            (a.normals.get(x), a.normals.get(y), a.normals.get(z))
        {
            let towards: f64 = (0..3)
                .map(|c| face[c] * f64::from(i[c] + j[c] + k[c]))
                .sum();
            away += usize::from(towards < 0.0);
        }
    }
    if flat > 0 {
        let what = count(flat, "triangle has", "triangles have");
        notes.push(told(format!("{what} no area")));
    }
    let unused = used.iter().filter(|u| !**u).count();
    if unused > 0 {
        let what = count(unused, "vertex is", "vertices are");
        notes.push(told(format!("{what} in no triangle")));
    }
    // None of the game's shapes has most of them so.
    if away * 2 > triangles.len() {
        notes.push(told(format!(
            "{away} of {} triangles face away from their normals: the game draws the side where the corners of {key}_t run counterclockwise",
            triangles.len()
        )));
    }

    let (mut normals, mut tangents, mut bitangents) =
        (a.normals.clone(), a.tangents.clone(), a.bitangents.clone());
    // Longer or shorter than a byte's step can explain. The game's own tangents are short, long or nothing where the
    // UVs have no area, so of them only what a byte can't hold is touched.
    let off = |x: Three| !(0.98..=1.02).contains(&dot(x, x).sqrt());
    let past = |x: Three| x.iter().any(|c| c.abs() > 1.005);
    for (what, changed) in [
        ("n", unit(&mut normals, off)),
        ("tan", unit(&mut tangents, past)),
        ("bit", unit(&mut bitangents, past)),
    ] {
        if changed > 0 {
            let are = if changed == 1 {
                "is no unit vector and is"
            } else {
                "are no unit vectors and are"
            };
            notes.push(told(format!("{key}_{what}: {changed} {are} made one")));
        }
    }
    Ok(Checked {
        normals,
        tangents,
        bitangents,
        triangles,
    })
}

/// The middle of the box and the farthest vertex from it, as the game's meshes have it.
pub(crate) fn sphere(positions: &[Three]) -> [f32; 4] {
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in positions {
        for i in 0..3 {
            (low[i], high[i]) = (low[i].min(p[i]), high[i].max(p[i]));
        }
    }
    let mid = [0, 1, 2].map(|i| low[i] * 0.5 + high[i] * 0.5);
    let far = positions.iter().map(|p| {
        let d = [0, 1, 2].map(|i| f64::from(p[i]) - f64::from(mid[i]));
        d.iter().map(|d| d * d).sum::<f64>()
    });
    [
        mid[0],
        mid[1],
        mid[2],
        far.fold(0.0, f64::max).sqrt() as f32,
    ]
}

/// The skin to make: after `old`, with the numbers that its data and partitions have.
struct Hung<'a> {
    h: &'a Header,
    b: &'a [u8],
    old: &'a put_skin::Old,
    weights: &'a Weights,
    replaced: bool,
    at: [u32; 2],
}

/// Instance, data and partitions.
type SkinBlocks = Option<[Vec<u8>; 3]>;

/// What a shape block has from its bounding sphere on, and the three blocks of its skin. `refs` are skin, shader and
/// alpha.
fn geometry(
    a: &Arrays,
    had: u64,
    needs: &Needs,
    refs: &[u8],
    emitter: bool,
    skin: Option<Hung>,
    notes: &mut Vec<Note>,
) -> Result<(Vec<u8>, SkinBlocks), Refused> {
    let key = &a.key[..];
    let mut c = check(a, notes)?;
    let lit = needs.lit && !needs.model_space;
    if needs.textured && a.uvs.is_empty() {
        return refuse(format!("{key}_uv: missing, and the shader has textures"));
    }
    if lit && a.normals.is_empty() {
        return refuse(format!(
            "{key}_n: missing, and the normal map isn't in model space"
        ));
    }
    // The copy for particles has them also when the records don't, as the converter's.
    let bumps = c.normals.clone();
    if needs.lit && needs.model_space && !c.normals.is_empty() {
        (c.normals, c.tangents, c.bitangents) = Default::default();
        notes.push(told(
            "normals and tangents are left out: the normal map is in model space, and the game's files have none then"
                .into(),
        ));
    }
    if c.normals.is_empty() && !c.tangents.is_empty() {
        (c.tangents, c.bitangents) = Default::default();
        notes.push(told("tangents without normals are left out".into()));
    }
    let wanted = lit || had & TANGENT != 0;
    if wanted && c.tangents.is_empty() && !c.normals.is_empty() && !a.uvs.is_empty() {
        (c.tangents, c.bitangents) =
            vertices::tangents(&a.positions, &c.normals, &a.uvs, &c.triangles);
    }
    for (channel, gone, what) in [
        (
            NORMAL,
            c.normals.is_empty() && !needs.model_space,
            "normals",
        ),
        (COLOR, a.colors.is_empty(), "vertex colours"),
        (UV, a.uvs.is_empty(), "UVs"),
    ] {
        if had & channel != 0 && gone {
            notes.push(told(format!(
                "the shape had {what}, and the arrays have none"
            )));
        }
    }
    // SE stores UVs as half floats.
    let moved = |v: &f32| (half::f16::from_f32(*v).to_f32() - v).abs();
    let coarse = a.uvs.as_flattened().iter().map(moved).fold(0.0, f32::max);
    if coarse >= 1.0 / 256.0 {
        notes.push(told(format!(
            "{key}_uv: texture places move by up to {coarse:.4} of the texture, because SE stores them coarser"
        )));
    }

    let plan = match &skin {
        Some(s) => Some(put_skin::plan(
            s.h,
            s.b,
            a,
            s.weights,
            (s.old, s.replaced),
            &c.triangles,
            notes,
        )?),
        None => None,
    };
    let flags = [
        (SKIN, plan.is_some()),
        (UV, !a.uvs.is_empty()),
        (NORMAL, !c.normals.is_empty()),
        (TANGENT, !c.tangents.is_empty()),
        (COLOR, !a.colors.is_empty()),
    ];
    let flags = flags
        .iter()
        .fold(POSITION, |all, (f, on)| all | if *on { *f } else { 0 });
    let desc = describe(0, flags);
    let lists = Vertices {
        positions: &a.positions,
        uvs: &a.uvs,
        normals: &c.normals,
        tangents: &c.tangents,
        bitangents: &c.bitangents,
        colors: &a.colors,
        add: 0.5,
        hung: plan.as_ref().map(|p| &p.hung[..]),
        ..Vertices::default()
    };
    let records = lists.records(desc as usize % 16 * 4);
    if let (Some(plan), Some(s)) = (&plan, &skin) {
        // As the game's: the shape itself has an empty sphere, no vertices or triangles and no copy for particles.
        let mut out = vec![0; 16];
        out.extend(refs);
        out.extend(desc.to_le_bytes());
        out.extend([0; 12]);
        let blocks = put_skin::blocks(plan, &a.positions, &c.triangles, &records, desc, s.at);
        return Ok((out, Some(blocks)));
    }
    let triangles = numbers(&c.triangles);
    let mut out: Vec<u8> = sphere(&a.positions)
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    out.extend(refs);
    out.extend(desc.to_le_bytes());
    out.extend((c.triangles.len() as u16).to_le_bytes());
    out.extend((a.positions.len() as u16).to_le_bytes());
    out.extend(((records.len() + triangles.len()) as u32).to_le_bytes());
    out.extend(records);
    out.extend(triangles);
    if emitter {
        let far = |x: f32| x.abs() <= HALF;
        let why = "is past 65504, and particles start from a copy in half floats";
        rows(key, "v", &a.positions, far, why)?;
        out.extend(particle_copy(&a.positions, &bumps, &c.triangles));
    } else {
        out.extend([0; 4]);
    }
    Ok((out, None))
}

fn near(a: &[[f32; 4]; 3], b: &[[f32; 4]; 3]) -> bool {
    let mut all = a.as_flattened().iter().zip(b.as_flattened());
    all.all(|(a, b)| (a - b).abs() <= 1e-3)
}

/// Where a place is, in words: `0, 9.5, 0.25, turned, scaled 2`.
fn stands(place: &[[f32; 4]; 3]) -> String {
    let short = |v: f32| (v * 100.0).round() / 100.0 + 0.0; // no -0
    let [x, y, z] = place.map(|row| short(row[3]));
    let mut out = format!("{x}, {y}, {z}");
    let row = [place[0][0], place[0][1], place[0][2]];
    let scale = dot(row, row).sqrt();
    let turned =
        (0..3).any(|i| (0..3).any(|j| (place[i][j] / scale - f32::from(i == j)).abs() > 1e-3));
    if turned {
        out += ", turned";
    }
    if (scale - 1.0).abs() > 1e-3 {
        out = format!("{out}, scaled {}", short(scale));
    }
    out
}

/// The world place in the arrays is left alone. Told when it is another than `place`, from which `_v` counts, and
/// without one when `place` isn't the root's.
fn world(
    a: &Arrays,
    place: Option<[[f32; 4]; 3]>,
    root: Option<[[f32; 4]; 3]>,
    whose: &str,
    notes: &mut Vec<Note>,
) {
    let Some(place) = place else { return };
    let own = root.is_some_and(|root| !near(&place, &root));
    let at = match own {
        true => format!(", which stands at {}", stands(&place)),
        false => String::new(),
    };
    let key = &a.key;
    match a.world {
        Some([x, y, z, _]) if !near(&[x, y, z], &place) => notes.push(told(format!(
            "{key}_world isn't applied: {key}_v counts from {whose}{at}"
        ))),
        None if own => notes.push(told(format!("{key}_v counts from {whose}{at}"))),
        _ => {}
    }
}

/// `b`, an SE file, with the arrays in it.
pub fn put(b: &[u8], a: &Arrays, target: &Target) -> Result<Changed, Refused> {
    let h = Header::parse(b)?;
    if h.bsver != 100 {
        return Err(Refused::Le);
    }
    h.check_file_length(b)?;
    let m = read_model(b)?;
    let (Target::Replace(text) | Target::Like { shape: text, .. }) = *target;
    let of = shape(&h, &m, text)?;
    let i = of.block as usize;
    let name = lossy(&name_of(&h, b, i));
    let s = Block::read(&h, b, of.block.into(), 0).or_else(refuse)?;
    let key = &a.key;
    let skinned = int(&s.fields, "Skin").is_some_and(|s| s >= 0);
    match (skinned, &a.skin) {
        (true, None) => {
            return refuse(format!(
                "{name} is skinned, and the arrays have no weights ({key}_W and {key}_bones)"
            ))
        }
        (false, Some(_)) => {
            return refuse(format!(
                "{key}_W: weights, and {name} has no skin; a skinned shape is made from one with --like"
            ))
        }
        _ => {}
    }
    let desc = s.fields.iter().find(|f| f.name == "Vertex Desc");
    let had = match desc.map(|f| &f.value) {
        Some(schema::Value::Bitfield { raw, .. }) => raw >> 44,
        _ => return refuse(format!("{name}: its vertex layout can't be read")),
    };

    if had & OTHERS != 0 {
        return refuse(format!(
            "{name} has eye, landscape or other vertex data that can't be made here"
        ));
    }
    let sphere_at = read_net(&h, b, i)?.end - h.offsets[i] + AV;
    let refs = s.bytes.get(sphere_at + 16..sphere_at + 28);
    let Some(refs) = refs else {
        return refuse(format!("{name}: its block ends early"));
    };
    let needs = needs(&h, b, &m, of.shader);
    let g = read_graph(&h, b);
    let root = h.roots(b)?.first().and_then(|r| u32::try_from(*r).ok());
    let root = root.and_then(|r| world_of(&g, &h, b, r));
    let mut notes = vec![];
    let old = read_shape(&h, b, i).ok();
    let skin = match (&a.skin, &old) {
        (None, _) => None,
        (Some(w), Some(mesh)) => Some((put_skin::old(&h, b, of.block, mesh)?, w)),
        (Some(_), None) => return refuse(format!("{name}: its geometry can't be read")),
    };
    let now = format!(
        "{} and {}",
        count(a.positions.len(), "vertex", "vertices"),
        count(a.triangles.len(), "triangle", "triangles")
    );

    let (bytes, added) = match *target {
        Target::Replace(_) => {
            let emits = |e: usize| {
                let links = schema::links(&h, b, e).ok();
                links.is_some_and(|l| {
                    let mut meshes = l.refs.iter().filter(|r| r.field == "Emitter Meshes");
                    meshes.any(|r| r.to == of.block as i32)
                })
            };
            let emitter = int(&s.fields, "Particle Data Size").is_some_and(|n| n > 0)
                || (0..h.sizes.len()).any(|e| h.kind(e) == b"NiPSysMeshEmitter" && emits(e));
            // A skinned shape is placed by its bones.
            if skin.is_none() {
                let place = world_of(&g, &h, b, of.block);
                world(a, place, root, "the shape", &mut notes);
            }
            let hung = match &skin {
                None => None,
                Some((from, weights)) => {
                    put_skin::alone(&h, b, &name, from)?;
                    Some(Hung {
                        h: &h,
                        b,
                        old: from,
                        weights,
                        replaced: true,
                        at: [from.blocks[1], from.blocks[2]],
                    })
                }
            };
            let mut body = s.bytes[..sphere_at].to_vec();
            let (rest, blocks) = geometry(a, had, &needs, refs, emitter, hung, &mut notes)?;
            body.extend(rest);
            // A skinned shape counts nothing of its own.
            let counted = |field: &str| int(&s.fields, field).and_then(|n| usize::try_from(n).ok());
            let (vertices, triangles) = match (&skin, &old) {
                (Some(_), Some(old)) => (old.positions.len(), old.triangles.len()),
                _ => (
                    counted("Num Vertices").unwrap_or(0),
                    counted("Num Triangles").unwrap_or(0),
                ),
            };
            notes.push(told(format!(
                "{name}: {now} (it had {vertices} and {triangles})"
            )));
            let same = old.as_ref().is_some_and(|old| {
                let corners = a.triangles.iter().map(|t| t.map(|v| v as u16));
                old.positions == a.positions && old.triangles.iter().copied().eq(corners)
            });
            if !same {
                notes.push(told(
                    "the vertices are others now: .tri and BodySlide files made for the old ones no longer fit".into(),
                ));
            }
            let mut doc = NifDoc::open(b)?;
            doc.set_block(of.block, body);
            if let (Some((from, _)), Some(blocks)) = (&skin, blocks) {
                for (at, block) in from.blocks.into_iter().zip(blocks) {
                    doc.set_block(at, block);
                }
            }
            (doc.bytes(), vec![])
        }
        Target::Like {
            under, name: new, ..
        } => {
            if new.is_empty() {
                return refuse("name the new shape".into());
            }
            let all = all_links(&h, b, false)?;
            let parent = match under.is_empty() {
                false => place(&h, b, under)?,
                true => match g.parent.get(&of.block) {
                    Some(p) => *p as usize,
                    None => return refuse(format!("{name} has no node above it; name one")),
                },
            };
            let list = all[parent].lists.iter().find(|l| l.field == "Children");
            let list = list.ok_or_else(|| Refused::Under(lossy(under)))?;

            let props = [of.shader, of.alpha].into_iter().flatten();
            let set = reached(&all, props.map(|p| p as usize), |r| r.to);
            let set: Vec<usize> = (0..all.len()).filter(|&i| set[i]).collect();
            if set.iter().any(|&i| is_a(h.kind(i), "NiAVObject")) {
                return refuse(format!(
                    "the shader or alpha of {name} uses a node or shape, so it can't be copied"
                ));
            }
            let first = h.sizes.len() as u32;
            let number: BTreeMap<usize, u32> = set.iter().copied().zip(first..).collect();
            let mut doc = NifDoc::open(b)?;
            let mut added = vec![];
            for &i in &set {
                let at = h.offsets[i];
                let mut d = b[at..at + h.sizes[i] as usize].to_vec();
                for r in &all[i].refs {
                    let to = usize::try_from(r.to).ok().and_then(|t| number.get(&t));
                    if let Some(to) = to {
                        d[r.at..r.at + 4].copy_from_slice(&(*to as i32).to_le_bytes());
                    }
                }
                added.push((doc.append(h.kind(i), d)?, lossy(h.kind(i))));
            }
            let link = |p: Option<u32>| {
                p.and_then(|p| number.get(&(p as usize)))
                    .map_or(-1, |p| *p as i32)
            };
            // The skin data, the partitions and the instance come next.
            let next = first + set.len() as u32;
            let skin_at = if skin.is_some() { next as i32 + 2 } else { -1 };
            let refs = [skin_at, link(of.shader), link(of.alpha)].map(i32::to_le_bytes);
            if h.kind(parent) == b"NiSwitchNode" {
                notes.push(told(
                    "the new shape is under a switch node, which shows one of its children at a time".into(),
                ));
            }
            if skin.is_none() {
                let place = world_of(&g, &h, b, parent as u32);
                let whose = "the node that holds the new shape";
                world(a, place, root, whose, &mut notes);
            }
            let mut body = encode_net(doc.string(new)?, &[], -1);
            body.extend(0x8000Eu32.to_le_bytes()); // the flags most of the game's static shapes have
            let place = [
                0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0f32,
            ];
            body.extend(place.iter().flat_map(|v| v.to_le_bytes()));
            body.extend((-1i32).to_le_bytes()); // collision
            let hung = skin.as_ref().map(|(from, weights)| Hung {
                h: &h,
                b,
                old: from,
                weights,
                replaced: false,
                at: [next, next + 1],
            });
            let (rest, blocks) =
                geometry(a, had, &needs, refs.as_flattened(), false, hung, &mut notes)?;
            body.extend(rest);
            if let (Some((from, _)), Some([instance, data, partition])) = (&skin, blocks) {
                let kind = h.kind(from.blocks[0] as usize);
                for (kind, block) in [
                    (&b"NiSkinData"[..], data),
                    (b"NiSkinPartition", partition),
                    (kind, instance),
                ] {
                    added.push((doc.append(kind, block)?, lossy(kind)));
                }
            }
            let shape = doc.append(b"BSTriShape", body)?;
            added.push((shape, "BSTriShape".into()));
            let mut d = doc.block(parent as u32).to_vec();
            d.splice(list.end..list.end, shape.to_le_bytes());
            add(&mut d, list.count_at, 1);
            doc.set_block(parent as u32, d);
            notes.push(told(format!("{}: {now}", lossy(new))));
            // The game takes a name whatever its case.
            let same = |i: usize| {
                is_a(h.kind(i), "NiAVObject") && name_of(&h, b, i).eq_ignore_ascii_case(new)
            };
            if (0..h.sizes.len()).any(same) {
                notes.push(Note::NameTwice(lossy(new)));
            }
            (doc.bytes(), added)
        }
    };
    if (0..h.sizes.len()).any(|i| h.kind(i).ends_with(b"CollisionObject")) && bytes != b {
        notes.push(told("the collision is as it was".into()));
    }
    notes.extend(moved((&h, b), &bytes, |i| i)?);
    Ok(Changed {
        bytes,
        removed: vec![],
        added,
        notes,
    })
}
