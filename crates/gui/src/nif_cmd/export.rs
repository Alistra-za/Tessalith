//! `export`: each NIF as one npz file of arrays; and the way back of `set --npz` for vertex colours and eye data (Note
//! KR).
use super::files::{collect, Input};
use super::npz::{self, Array, Data, Npz};
use super::out::{kept, no_clash, real_output, write};
use super::rows::{Done, ExportShape, Row, SetState, Usage, WriteTo};
use super::sources::Sources;
use super::{guarded, Lookup, Tally};
use engine::api::CancelToken;
use nif::arrays::{shape_arrays, Mat4, ShapeArrays};
use nif::edit::vertex::{self, Channel, Eye, VertexError};
use nif::graph::{is_node, place, read_graph, NodeGraph};
use nif::header::Header;
use nif::model::{read_model, NifModel, ShapeModel};
use nif::net::read_net;
use nif::shape_head::ShapeKind;
use nif::stored::stored;
use nif::text::{label, lossy, LABEL_CAP};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

/// One [`Row::Export`] per file, which becomes `<name>.npz` at the same place below the output folder.
pub fn export(
    inputs: &[PathBuf],
    recursive: bool,
    lookup: &Lookup,
    to: &WriteTo,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    beside("npz", (inputs, recursive), lookup, to, cancel, row, |b| {
        let (bytes, shapes, skipped, notes) = arrays(b, npz::MOST)?;
        let row = |path, out, state| Row::Export {
            path,
            out,
            state,
            shapes,
            skipped,
            notes,
        };
        Ok((Some(bytes), row))
    })
}

/// What `f` makes of each NIF, as a file of the same name with the ending `ext` below the output folder. `f` gives no
/// bytes when there is nothing to write, and a function from input, output and state to the row.
pub(super) fn beside<R: FnOnce(String, String, SetState) -> Row>(
    ext: &str,
    (inputs, recursive): (&[PathBuf], bool),
    lookup: &Lookup,
    to: &WriteTo,
    cancel: &CancelToken,
    row: &mut dyn FnMut(Row),
    f: impl Fn(&[u8]) -> Result<(Option<Vec<u8>>, R), String>,
) -> Result<Done, Usage> {
    let out = real_output(&to.out, inputs)?;
    let sources = Sources::new(lookup)?;
    let (files, failed) = collect(inputs, recursive, &sources)?;
    let named = files.iter().map(|f| Input {
        rel: f.rel.with_extension(ext),
        ..f.clone()
    });
    let named: Vec<Input> = named.collect();
    no_clash(&to.out, &out, &named, &files, &sources)?;
    let mut tally = Tally::default();
    for r in failed {
        tally.count(&r);
        row(r);
    }
    for file in named {
        if cancel.is_cancelled() {
            tally.0.cancelled = true;
            break;
        }
        let path = file.path.display().to_string();
        let done = guarded(|| {
            let dest = out.join(&file.rel);
            let kept = kept(&out, &dest, to.overwrite)?;
            let (bytes, made) = f(&file.read()?)?;
            let state = match bytes {
                Some(bytes) => write(to, &dest, kept, &bytes, false)?,
                None => SetState::Unchanged,
            };
            let shown = to.out.join(&file.rel).display().to_string();
            Ok(made(path.clone(), shown, state))
        });
        let r = done.unwrap_or_else(|why| Row::Failed { path, why });
        tally.0.files += 1;
        tally.count(&r);
        row(r);
    }
    Ok(tally.done())
}

/// The mesh shapes, and what their arrays are called: the name, with its block number when it is empty or not the
/// only one. numpy turns `\\` into `/` itself.
pub(super) fn is_mesh(k: ShapeKind) -> bool {
    use ShapeKind::{BSStripParticleSystem, NiParticleSystem};
    !matches!(k, NiParticleSystem | BSStripParticleSystem)
}

pub(super) fn keys(m: &NifModel) -> Result<Vec<(u32, String)>, String> {
    let shapes = m.shapes.iter().filter(|s| is_mesh(s.kind));
    let name = |n: Option<&str>| n.unwrap_or_default().replace(['\\', '\0'], "/");
    let long = |s: &&ShapeModel| {
        s.name
            .as_ref()
            .is_some_and(|n| n.chars().count() > LABEL_CAP)
    };
    if let Some(s) = shapes.clone().find(long) {
        return Err(format!("block {}: its name is too long", s.block));
    }
    let shapes: Vec<(u32, String)> = shapes.map(|s| (s.block, name(s.name.as_deref()))).collect();
    let mut count: HashMap<&str, usize> = HashMap::new();
    for (_, n) in &shapes {
        *count.entry(n).or_default() += 1;
    }
    let key = |(block, n): &(u32, String)| match n.is_empty() || count[&n[..]] > 1 {
        true => (*block, format!("{n}#{block}")),
        false => (*block, n.clone()),
    };
    let keys: Vec<(u32, String)> = shapes.iter().map(key).collect();
    let mut seen = HashSet::new();
    match keys.iter().find(|k| !seen.insert(&k.1)) {
        Some((_, k)) => Err(format!("two shapes would be called {k}")),
        None => Ok(keys),
    }
}

fn floats(name: String, shape: &[usize], v: Vec<f32>) -> Array {
    let (shape, data) = (shape.to_vec(), Data::F32(v));
    Array { name, shape, data }
}

fn ints(name: String, shape: &[usize], v: Vec<i32>) -> Array {
    let (shape, data) = (shape.to_vec(), Data::I32(v));
    Array { name, shape, data }
}

fn texts(name: String, v: Vec<String>) -> Array {
    let (shape, data) = (vec![v.len()], Data::Text(v));
    Array { name, shape, data }
}

fn text(name: String, v: String) -> Array {
    let (shape, data) = (vec![], Data::Text(vec![v]));
    Array { name, shape, data }
}

fn matrices(name: String, v: &[Mat4]) -> Array {
    floats(name, &[v.len(), 4, 4], v.as_flattened().concat())
}

pub(super) type Exported = (Vec<u8>, Vec<ExportShape>, Vec<String>, Vec<String>);

/// The npz of a NIF, what is in it, and which shapes and nodes aren't and why. A shape that would bring the values of
/// all over `room` is left out: a small file can name one skin many times.
pub(super) fn arrays(b: &[u8], mut room: usize) -> Result<Exported, String> {
    let h = Header::parse(b).map_err(|e| e.to_string())?;
    let m = read_model(b).map_err(|e| e.to_string())?;
    let g = read_graph(&h, b);
    let (mut all, mut shapes, mut notes) = (vec![], vec![], vec![]);
    let (mut skipped, others) = unread(&h, &m, &g);
    for (block, name) in keys(&m)? {
        match shape_arrays(&h, b, &m, &g, block, room) {
            Err(why) => skipped.push(format!("{name}: {why}")),
            Ok(a) if a.values() > room => skipped.push(format!(
                "{name}: too many values for one npz with the others"
            )),
            Ok(a) => {
                room -= a.values();
                notes.extend(amiss(&h, b, &m, block, &name));
                shapes.push(ExportShape {
                    block,
                    vertices: a.positions.len(),
                    triangles: a.triangles.len(),
                    name: name.clone(),
                });
                all.extend(of_shape(&name, a));
            }
        }
    }
    if let Some(why) = skipped.first().filter(|_| shapes.is_empty()) {
        return Err(why.clone());
    }
    skipped.extend(others);
    let names = shapes.iter().map(|s| s.name.clone()).collect();
    let blocks: Vec<i32> = shapes.iter().map(|s| s.block as i32).collect();
    let mut out = vec![
        texts("names".into(), names),
        ints("blocks".into(), &[blocks.len()], blocks),
    ];
    out.extend(all);
    out.extend(nodes(&h, b, &g)?);
    out.push(text("source".into(), hash(b)));
    Ok((npz::write(&out)?, shapes, skipped, notes))
}

/// What the arrays of an exported shape leave out of the file, or pass on as it is.
fn amiss(h: &Header, b: &[u8], m: &NifModel, block: u32, name: &str) -> Vec<String> {
    let kind = m.shape(block).map(|s| s.kind);
    let s = match kind.map(|k| stored(h, b, block, k)) {
        Some(Ok(Some(s))) => s,
        Some(Err(e)) => {
            return vec![format!(
            "{name}: its geometry can't be read in full, so what is left out may not be told: {e}"
        )]
        }
        _ => return vec![],
    };
    let n = s.positions.len();
    let mut out = vec![];
    let past = |t: &[u16; 3]| t.iter().any(|&v| usize::from(v) >= n);
    if let Some(first) = s.triangles.iter().position(past) {
        let count = s.triangles.iter().filter(|t| past(t)).count();
        out.push(format!(
            "{name}: {count} triangles name a vertex past the {n} there are and are left out, the first is triangle {first}"
        ));
    }
    let odd = |p: &[f32; 3]| !p.iter().all(|v| v.is_finite());
    if let Some(first) = s.positions.iter().position(odd) {
        let count = s.positions.iter().filter(|p| odd(p)).count();
        out.push(format!(
            "{name}: {count} vertex positions are no number or not finite, the first vertex {first}"
        ));
    }
    out
}

/// The mesh shapes that the reader left out, and what else is missing.
fn unread(h: &Header, m: &NifModel, g: &NodeGraph) -> (Vec<String>, Vec<String>) {
    let known: HashSet<u32> = m.shapes.iter().map(|s| s.block).collect();
    let (mut shapes, mut nodes) = (vec![], vec![]);
    for i in 0..h.sizes.len() {
        let (kind, n) = (h.kind(i), i as u32);
        if ShapeKind::from_name(kind).is_some_and(is_mesh) && !known.contains(&n) {
            shapes.push(format!("block {i}: a shape that can't be read"));
        }
        if is_node(kind) && !g.local.contains_key(&n) {
            nodes.push(format!(
                "block {i}: a node that can't be read; what is below it has a wrong place"
            ));
        }
    }
    (shapes, nodes)
}

/// An array the shape lacks is left out.
fn of_shape(name: &str, a: ShapeArrays) -> Vec<Array> {
    let n = a.positions.len();
    let key = |k: &str| format!("{name}_{k}");
    let mut out = vec![floats(key("v"), &[n, 3], a.positions.concat())];
    let mut add = |k: &str, wide: usize, v: Vec<f32>| {
        if !v.is_empty() {
            out.push(floats(key(k), &[n, wide], v));
        }
    };
    add("uv", 2, a.uvs.concat());
    add("n", 3, a.normals.concat());
    add("tan", 3, a.tangents.concat());
    add("bit", 3, a.bitangents.concat());
    add("c", 4, a.colors.concat());
    if !a.eye.is_empty() {
        out.push(floats(key("eye"), &[n], a.eye));
    }
    out.push(ints(
        key("t"),
        &[a.triangles.len(), 3],
        a.triangles.concat(),
    ));
    out.push(floats(key("world"), &[4, 4], a.world.concat()));
    if !a.diffuse.is_empty() {
        out.push(text(key("tex"), a.diffuse));
    }
    if let Some(s) = a.skin {
        out.push(floats(key("W"), &[n, s.bones.len()], s.weights));
        out.push(texts(key("bones"), s.bones));
        out.push(matrices(key("skin2bone"), &s.skin2bone));
        out.push(floats(key("root2skin"), &[4, 4], s.root2skin.concat()));
    }
    if !a.part.is_empty() {
        out.push(ints(key("part"), &[a.part.len()], a.part));
    }
    out
}

/// Every node in block order.
fn nodes(h: &Header, b: &[u8], g: &NodeGraph) -> Result<[Array; 3], String> {
    let mut blocks: Vec<u32> = g.local.keys().copied().collect();
    blocks.sort_unstable();
    let name = |i: &u32| {
        let net = read_net(h, b, *i as usize).ok();
        net.and_then(|n| h.string(n.name)).unwrap_or_default()
    };
    // Many can have one long name.
    if blocks.iter().any(|i| name(i).len() > LABEL_CAP) {
        return Err("the name of a node is too long".into());
    }
    let names = blocks.iter().map(|i| lossy(name(i))).collect();
    let parent = |i: &u32| {
        let at = g.parent.get(i).and_then(|p| blocks.binary_search(p).ok());
        at.map_or(-1, |p| p as i32)
    };
    let world = |i: &u32| {
        let [x, y, z] = place(g, h, b, *i).unwrap_or_default();
        [x, y, z, [0.0, 0.0, 0.0, 1.0]]
    };
    let worlds: Vec<Mat4> = blocks.iter().map(world).collect();
    let parents = blocks.iter().map(parent).collect();
    Ok([
        texts("nodes".into(), names),
        ints("nodeparents".into(), &[blocks.len()], parents),
        matrices("nodeworld".into(), &worlds),
    ])
}

fn hash(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// What one shape gets.
#[derive(PartialEq)]
enum Values {
    Colors(Vec<[u8; 4]>),
    /// By their bits: two NaN are one value here.
    Eye(Vec<u32>),
}

/// `b` with the vertex colours and eye data of `npz`, and the notes.
pub(super) fn import(b: &[u8], m: &NifModel, npz: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    let h = Header::parse(b).map_err(|e| e.to_string())?;
    if h.bsver != 100 {
        return Err("a Skyrim LE mesh, whose vertices are left alone".into());
    }
    let keys = keys(m)?;
    let bad = |e: String| format!("the npz: {e}");
    let npz = Npz::open(npz).map_err(bad)?;
    let mut wanted: BTreeMap<u32, [bool; 2]> = BTreeMap::new();
    for n in &npz.names {
        let color = n.strip_suffix("_c").map(|k| (k, 0));
        let Some((key, kind)) = color.or(n.strip_suffix("_eye").map(|k| (k, 1))) else {
            continue;
        };
        let Some((block, _)) = keys.iter().find(|k| k.1 == key) else {
            let has: Vec<&str> = keys.iter().take(10).map(|k| &k.1[..]).collect();
            let has = has.join(", ");
            let (n, key) = (label(n), label(key));
            return Err(format!("{n}: the mesh has no shape {key}; it has {has}"));
        };
        wanted.entry(*block).or_default()[kind] = true;
    }
    let mut notes = vec![];
    let has_source = npz.names.iter().any(|n| n == "source");
    // One that is no hash doesn't fit either.
    let source = npz.get("source", 64).ok().flatten().map(|a| a.data);
    let other = has_source && source != Some(Data::Text(vec![hash(b)]));
    if other {
        notes.push("the NIF changed since the export, or the npz is of another file".into());
    } else if !has_source && wanted.is_empty() {
        let form = "<shape>_c is wanted, or <shape>_eye, beside <shape>_v";
        return Err(format!("the npz has nothing to take: {form}"));
    }
    // Of another file, and nothing in it is of a shape here: that is no success.
    if wanted.is_empty() && other && !fits(&h, b, m, &npz, &keys) {
        return Err(
            "nothing applied: the npz is of another file, and no shape of the same name in this one has its vertices"
                .into(),
        );
    }
    if wanted.is_empty() {
        notes.push("the npz has no vertex colours and no eye data".into());
        return Ok((b.to_vec(), notes));
    }
    let g = read_graph(&h, b);
    let mut values: HashMap<(u32, usize), Values> = HashMap::new();
    let mut changed = vec![];
    let mut room = npz::MOST;
    for (block, kinds) in wanted {
        let Some((_, key)) = keys.iter().find(|k| k.0 == block) else {
            continue;
        };
        let has = shape_arrays(&h, b, m, &g, block, room).map_err(|e| format!("{key}: {e}"))?;
        let n = has.positions.len();
        // What stays in memory of it.
        room = room.saturating_sub(4 * n);
        let one = |kind: &str, shape: &[usize]| -> Result<Vec<f32>, String> {
            let name = format!("{key}_{kind}");
            // A vertex takes 8 bytes or more of the NIF and gives 4 values at most.
            let a = npz.get(&name, b.len()).map_err(bad)?.ok_or_else(|| {
                format!(
                    "the npz has no {name}, which shows that its values belong to these vertices"
                )
            })?;
            match a.data {
                Data::F32(v) if a.shape == shape => Ok(v),
                Data::F32(_) => Err(format!(
                    "{name}: its shape is {:?}, wanted is {shape:?}",
                    a.shape
                )),
                _ => Err(format!("{name}: its type must be float32")),
            }
        };
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        if bits(&one("v", &[n, 3])?) != bits(has.positions.as_flattened()) {
            return Err(format!(
                "{key}_v: not the vertices of the mesh in their order, so the values may belong to others"
            ));
        }
        // "S#12" says which block it was, and a tool may have given the blocks other numbers.
        let named = m.shape(block).and_then(|s| s.name.as_deref());
        let unsure = other && named.unwrap_or_default().len() < key.len();
        let unsure = |same: bool| {
            match unsure && !same {
            true => Err(format!(
                "{key}: the NIF changed since the export, and the name doesn't say which shape this is; export it again"
            )),
            false => Ok(()),
        }
        };
        if kinds[0] {
            let v = one("c", &[n, 4])?;
            let same = bits(&v) == bits(has.colors.as_flattened());
            unsure(same)?;
            if !same && !v.iter().all(|x| (0.0..=1.0).contains(x)) {
                return Err(format!("{key}_c: a value is not from 0 to 1"));
            }
            let byte = |x: &f32| (x * 255.0).round() as u8;
            let v: Vec<u8> = v.iter().map(byte).collect();
            values.insert((block, 0), Values::Colors(v.as_chunks().0.to_vec()));
            if !same {
                changed.push((block, key, 0, has.colors.is_empty()));
            }
        }
        if kinds[1] {
            let v = one("eye", &[n])?;
            let same = bits(&v) == bits(&has.eye);
            unsure(same)?;
            if !same && !v.iter().all(|x| x.is_finite()) {
                return Err(format!("{key}_eye: a value is not a finite number"));
            }
            values.insert((block, 1), Values::Eye(bits(&v)));
            if !same {
                changed.push((block, key, 1, has.eye.is_empty()));
            }
        }
    }
    let mut bytes = b.to_vec();
    for (block, key, kind, new) in changed {
        let own = &values[&(block, kind)];
        let what = match own {
            Values::Colors(v) => Channel::Colors(v.clone()),
            Values::Eye(v) => {
                Channel::Eye(Eye::Each(v.iter().map(|x| f32::from_bits(*x)).collect()))
            }
        };
        // Two shapes with the same vertices need the same values, or the second would undo the first.
        let agrees = |other: u32| values.get(&(other, kind)) == Some(own);
        bytes = vertex::set(&bytes, block, &what, &agrees).map_err(|e| match e {
            VertexError::Lacks(why) | VertexError::Refused(why) => format!("{key}: {why}"),
            VertexError::Shared(other) => {
                let other = keys.iter().find(|k| k.0 == other).map_or("", |k| &k.1);
                format!("{key} and {other} have the same vertices, so both need the same values")
            }
        })?;
        if new {
            let kind = ["vertex colours", "eye data"][kind];
            notes.push(format!("{key}: had no {kind} and has them now"));
        }
    }
    Ok((bytes, notes))
}

/// Whether the npz has the vertices of one of the shapes.
fn fits(h: &Header, b: &[u8], m: &NifModel, npz: &Npz, keys: &[(u32, String)]) -> bool {
    let g = read_graph(h, b);
    keys.iter().any(|(block, key)| {
        let name = format!("{key}_v");
        let theirs = npz.get(&name, b.len()).ok().flatten().map(|a| a.data);
        let Some(Data::F32(v)) = theirs else {
            return false;
        };
        let own = shape_arrays(h, b, m, &g, *block, npz::MOST);
        own.is_ok_and(|a| {
            let own = a.positions.as_flattened().iter().map(|x| x.to_bits());
            own.eq(v.iter().map(|x| x.to_bits()))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Shapes can share a skin, so what they have together is limited.
    #[test]
    fn a_shape_too_many_is_named() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../nif/tests/fixtures/");
        let b = std::fs::read(format!("{dir}TestNifFile_Skinned_SE.nif")).unwrap();
        let of = |room| arrays(&b, room).map(|a| (a.1.len(), a.2));
        let (all, none) = of(npz::MOST).unwrap();
        assert!((all, none.len()) == (2, 0));
        // One has 136 vertices with 14 values, 2 weights, 68 triangles with 4, and more for bones and the texture.
        let (one, left) = of(4500).unwrap();
        assert!(
            one == 1 && left[0].starts_with("cylinder_2: too many"),
            "{left:?}"
        );
        assert!(of(200).unwrap_err().contains("bones are too many"));
        assert!(of(1000).unwrap_err().contains("too many values"));
    }

    /// Every mesh below `SDC_MESHES` goes out and comes back as it was; an LE mesh and one without a shape that can be
    /// exported are told.
    #[test]
    #[ignore = "needs SDC_MESHES"]
    fn real_meshes_come_back_as_they_were() {
        let root = PathBuf::from(std::env::var("SDC_MESHES").unwrap());
        let sources = Sources::new(&Lookup::default()).unwrap();
        let (files, _) = collect(&[root], true, &sources).unwrap();
        let paths: Vec<PathBuf> = files.into_iter().map(|f| f.path).collect();
        let start = std::time::Instant::now();
        let (next, told) = (Mutex::new(paths.iter()), Mutex::new(vec![]));
        // Files, arrays of colours, of eye data, bytes.
        let sum = Mutex::new([0usize; 4]);
        let slow = Mutex::new((0u128, String::new()));
        let one = |p: &PathBuf| -> Result<(), String> {
            let (b, at) = (std::fs::read(p).unwrap(), std::time::Instant::now());
            let (npz, _, skipped, _) = arrays(&b, npz::MOST)?;
            let m = read_model(&b).map_err(|e| e.to_string())?;
            let (back, _) = import(&b, &m, &npz)?;
            let took = (at.elapsed().as_millis(), p.display().to_string());
            let mut slow = slow.lock().unwrap();
            if took > *slow {
                *slow = took;
            }
            let names = Npz::open(&npz).unwrap().names;
            let count = |end: &str| names.iter().filter(|n| n.ends_with(end)).count();
            let add = [1, count("_c"), count("_eye"), npz.len()];
            let mut sum = sum.lock().unwrap();
            (0..4).for_each(|i| sum[i] += add[i]);
            match back == b {
                false => Err("CHANGED".into()),
                true if skipped.is_empty() => Ok(()),
                true => Err(skipped.join("; ")),
            }
        };
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| loop {
                    let Some(p) = next.lock().unwrap().next() else {
                        return;
                    };
                    if let Err(e) = guarded(|| one(p)) {
                        told.lock().unwrap().push(format!("{}: {e}", p.display()));
                    }
                });
            }
        });
        let (sum, told) = (sum.into_inner().unwrap(), told.into_inner().unwrap());
        println!("{} files, {sum:?}, {:?}", paths.len(), start.elapsed());
        println!(
            "slowest: {:?}; told {}:",
            slow.into_inner().unwrap(),
            told.len()
        );
        told.iter().take(40).for_each(|t| println!("{t}"));
        assert!(sum[0] > 0 && !told.iter().any(|t| t.ends_with("CHANGED")));
    }
}
