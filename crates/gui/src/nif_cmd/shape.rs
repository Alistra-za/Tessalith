//! `shape`: the arrays of an npz as a shape of a mesh (Note QC).
use super::blocks::change_sparing;
use super::npz::{Data, Npz};
use super::out::usage;
use super::rows::{Done, Row, ShapeRequest, Usage, WriteTo};
use super::Lookup;
use nif::blocks::{Note, Refused};
use nif::put_shape::{put, Arrays, Target};
use nif::text::{label, win1252};
use std::path::Path;

/// Values of one array: more than a shape holds, so that too many vertices are told as such.
const MOST: usize = 1 << 20;

/// `file` with the shape of `req.from` in it. One [`Row::Blocks`].
pub fn shape(
    file: &Path,
    req: &ShapeRequest,
    lookup: &Lookup,
    to: &WriteTo,
    row: &mut dyn FnMut(Row),
) -> Result<Done, Usage> {
    if req.replace.is_some() == req.like.is_some() {
        return usage("say what the arrays become: --replace or --like".into());
    }
    let npz = std::fs::read(&req.from);
    let npz = npz.or_else(|e| usage(format!("{}: {e}", req.from.display())))?;
    let bytes = |t: Option<&str>| win1252(t.unwrap_or_default()).or_else(usage);
    let replace = bytes(req.replace.as_deref())?;
    let like = bytes(req.like.as_deref())?;
    let under = bytes(Some(&req.under))?;
    let spared = Some((req.from.as_path(), "--from"));
    change_sparing(&[file], spared, None, lookup, to, row, |b| {
        let (arrays, unused) = arrays(&npz, req.name.as_deref()).map_err(Refused::Shape)?;
        // `export` adds the block to a name that two shapes have.
        let new = match arrays.key.rsplit_once('#') {
            Some((name, n)) if n.parse::<u32>().is_ok() => name,
            _ => &arrays.key,
        };
        let new = win1252(new).map_err(Refused::Shape)?;
        let target = match req.replace {
            Some(_) => Target::Replace(&replace),
            None => Target::Like {
                shape: &like,
                under: &under,
                name: &new,
            },
        };
        let mut changed = put(&b[0], &arrays, &target)?;
        if !unused.is_empty() {
            let unused = unused.join(", ");
            changed.notes.push(Note::Told(format!(
                "{}: not used; a shape takes _v, _t, _uv, _n, _c, _tan and _bit",
                label(&unused)
            )));
        }
        Ok(changed)
    })
}

/// The arrays of the shape `name`, or of the only one, and the names of those of it that aren't taken.
fn arrays(npz: &[u8], name: Option<&str>) -> Result<(Arrays, Vec<String>), String> {
    let bad = |e: String| format!("the npz: {e}");
    let npz = Npz::open(npz).map_err(bad)?;
    let shapes: Vec<&str> = npz
        .names
        .iter()
        .filter_map(|n| n.strip_suffix("_v"))
        .collect();
    let has = shapes
        .iter()
        .take(10)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    let has = label(&has);
    let key = match (name, &shapes[..]) {
        (Some(name), _) if shapes.contains(&name) => name,
        (Some(name), _) => return Err(format!("the npz has no {name}_v; it has: {has}")),
        (None, [one]) => one,
        (None, []) => return Err("the npz has no <name>_v array with vertices".into()),
        (None, _) => {
            return Err(format!(
                "the npz has several shapes ({has}); give one with --name"
            ))
        }
    };
    let of = |k: &str| format!("{key}_{k}");
    let there = |k: &str| npz.names.contains(&of(k));
    if let Some(k) = ["W", "bones"].into_iter().find(|k| there(k)) {
        return Err(format!(
            "{}: the arrays are of a skinned shape, and only static ones can be made so far",
            of(k)
        ));
    }
    if there("eye") {
        return Err(format!("{}: eye data can't be made here", of("eye")));
    }
    let get = |k: &str| npz.get(&of(k), MOST).map_err(bad);
    let t = match get("t")? {
        None => {
            return Err(format!(
                "the npz has no {}, the corners of the triangles",
                of("t")
            ))
        }
        Some(a) => match a.data {
            Data::I32(v) if a.shape.len() == 2 && a.shape[1] == 3 => v.as_chunks::<3>().0.to_vec(),
            Data::I32(_) => return Err(wrong(&of("t"), &a.shape, "[triangles, 3]")),
            _ => return Err(format!("{}: its type must be int32", of("t"))),
        },
    };
    // `export` writes the texture's path beside them.
    const TAKEN: [&str; 9] = ["v", "t", "uv", "n", "c", "tan", "bit", "world", "tex"];
    // `x_low_v` is of the shape x_low, not of x.
    let of_longer = |n: &str| {
        shapes
            .iter()
            .any(|s| s.len() > key.len() && n.strip_prefix(s).is_some_and(|r| r.starts_with('_')))
    };
    let unused = npz.names.iter().filter(|n| {
        let rest = n.strip_prefix(key).and_then(|r| r.strip_prefix('_'));
        rest.is_some_and(|r| !TAKEN.contains(&r)) && !of_longer(n)
    });
    let unused: Vec<String> = unused.cloned().collect();
    let world = floats::<4>(&npz, &of("world"))?;
    let world = match <[[f32; 4]; 4]>::try_from(world) {
        Ok(m) => Some(m),
        Err(w) if w.is_empty() => None,
        Err(_) => return Err(format!("{}: it is no 4 x 4 matrix", of("world"))),
    };
    let arrays = Arrays {
        positions: floats(&npz, &of("v"))?,
        uvs: floats(&npz, &of("uv"))?,
        normals: floats(&npz, &of("n"))?,
        tangents: floats(&npz, &of("tan"))?,
        bitangents: floats(&npz, &of("bit"))?,
        colors: floats(&npz, &of("c"))?,
        triangles: t,
        world,
        key: key.to_string(),
    };
    Ok((arrays, unused))
}

fn wrong(name: &str, shape: &[usize], wanted: &str) -> String {
    format!("{name}: its shape is {shape:?}, wanted is {wanted}")
}

/// The rows of a float array of `N` columns; none when the npz doesn't have it.
fn floats<const N: usize>(npz: &Npz, name: &str) -> Result<Vec<[f32; N]>, String> {
    let Some(a) = npz.get(name, MOST).map_err(|e| format!("the npz: {e}"))? else {
        return Ok(vec![]);
    };
    match a.data {
        Data::F32(v) if a.shape.len() == 2 && a.shape[1] == N => Ok(v.as_chunks().0.to_vec()),
        Data::F32(_) => Err(wrong(name, &a.shape, &format!("[rows, {N}]"))),
        _ => Err(format!("{name}: its type must be float32")),
    }
}

#[cfg(test)]
mod tests {
    use super::super::export;
    use super::super::files::collect;
    use super::super::sources::Sources;
    use super::*;
    use nif::arrays::{shape_arrays, ShapeArrays};
    use nif::graph::read_graph;
    use nif::header::Header;
    use nif::model::read_model;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Sum {
        meshes: usize,
        shapes: usize,
        same_block: usize,
        /// Where the other blocks differ.
        elsewhere: BTreeMap<String, usize>,
        /// The largest difference of a bounding sphere, against its radius, and of a half float of a particle copy.
        far: [f32; 2],
        /// Normals, tangents and bitangents: the largest difference.
        largest: [f32; 3],
        /// Positions, UVs, colours or triangles that differ.
        changed: Vec<String>,
        refused: BTreeMap<String, (usize, String)>,
        errors: Vec<String>,
        notes: BTreeMap<String, (usize, String)>,
    }

    fn all(b: &[u8], block: u32) -> ShapeArrays {
        let h = Header::parse(b).unwrap();
        let m = read_model(b).unwrap();
        shape_arrays(&h, b, &m, &read_graph(&h, b), block, npz_most()).unwrap()
    }

    fn npz_most() -> usize {
        super::super::npz::MOST
    }

    fn kind(text: &str) -> String {
        text.chars().filter(|c| !c.is_ascii_digit()).collect()
    }

    fn block<'a>(h: &Header, b: &'a [u8], i: u32) -> &'a [u8] {
        &b[h.offsets[i as usize]..][..h.sizes[i as usize] as usize]
    }

    /// The parts of two blocks of an unskinned shape that differ: the sphere, the layout, or a byte of the records.
    fn differing(was: &[u8], now: &[u8]) -> Vec<String> {
        if was == now {
            return vec![];
        }
        if was.len() != now.len() {
            return vec!["length".into()];
        }
        let desc = |d: &[u8], at: usize| u64::from_le_bytes(d[at..at + 8].try_into().unwrap());
        // Name, extra data, controller, flags, transform, collision; then sphere, three refs, layout.
        let extra = u32::from_le_bytes(was[4..8].try_into().unwrap()) as usize;
        let sphere = 12 + 4 * extra + 60;
        let (layout, records) = (desc(was, sphere + 28), sphere + 44);
        let stride = (layout & 15) as usize * 4;
        let count = u16::from_le_bytes(was[sphere + 38..sphere + 40].try_into().unwrap()) as usize;
        let mut out = std::collections::BTreeSet::new();
        for i in (0..was.len()).filter(|&i| was[i] != now[i]) {
            out.insert(match i {
                i if i < records && i < sphere + 16 => "sphere".to_string(),
                i if i < records => "head".to_string(),
                i if i < records + stride * count => {
                    format!(
                        "record byte {} of layout {:#x}",
                        (i - records) % stride,
                        layout >> 44
                    )
                }
                _ => "behind the records".to_string(),
            });
        }
        out.into_iter().collect()
    }

    fn measured(was: &[u8], now: &[u8]) -> [f32; 2] {
        if was.len() != now.len() {
            return [f32::INFINITY; 2];
        }
        let extra = u32::from_le_bytes(was[4..8].try_into().unwrap()) as usize;
        let at = 72 + 4 * extra;
        let ball = |d: &[u8]| {
            [0, 1, 2, 3].map(|i| f32::from_le_bytes(d[at + 4 * i..][..4].try_into().unwrap()))
        };
        let (a, b) = (ball(was), ball(now));
        let sphere = (0..4).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max) / a[3].max(1.0);
        let two = |d: &[u8], i: usize| u16::from_le_bytes([d[i], d[i + 1]]);
        let count = two(was, at + 38) as usize;
        let stride = (was[at + 28] & 15) as usize * 4;
        let copy = at + 44 + stride * count + 6 * two(was, at + 36) as usize;
        let size = u32::from_le_bytes(was[copy..copy + 4].try_into().unwrap());
        let half = |d: &[u8], i: usize| half::f16::from_bits(two(d, i)).to_f32();
        let mut particles = 0.0f32;
        if size > 0 {
            // Positions, then normals.
            for i in 0..count * 6 {
                let i = copy + 4 + 2 * i;
                particles = particles.max((half(was, i) - half(now, i)).abs());
            }
        }
        [sphere, particles]
    }

    fn one(path: &Path, sum: &Mutex<Sum>) -> Result<(), String> {
        let b = std::fs::read(path).map_err(|e| e.to_string())?;
        let h = Header::parse(&b).map_err(|e| e.to_string())?;
        if h.bsver != 100 {
            return Ok(());
        }
        let Ok((npz, shapes, ..)) = export::arrays(&b, npz_most()) else {
            return Ok(());
        };
        let mut counted = false;
        for s in shapes {
            let old = all(&b, s.block);
            if old.skin.is_some() {
                continue;
            }
            {
                let mut sum = sum.lock().unwrap();
                if sum.meshes >= 2000 && !counted {
                    return Ok(());
                }
                sum.shapes += 1;
                sum.meshes += usize::from(!counted);
                counted = true;
            }
            let at = format!("#{}", s.block);
            let made = arrays(&npz, Some(&s.name)).and_then(|(a, _)| {
                put(&b, &a, &Target::Replace(at.as_bytes())).map_err(|e| e.to_string())
            });
            let what = format!("{} {}", path.display(), s.name);
            let c = match made {
                Ok(c) => c,
                Err(e) => {
                    let mut sum = sum.lock().unwrap();
                    let e = e.replace(&s.name, "<shape>");
                    let n = sum.refused.entry(kind(&e)).or_insert((0, what));
                    n.0 += 1;
                    continue;
                }
            };
            let new = all(&c.bytes, s.block);
            let added = super::super::blocks::more_errors(&b, &c.bytes)?;
            let far = |a: &[[f32; 3]], b: &[[f32; 3]]| match a.len() == b.len() {
                true => a
                    .as_flattened()
                    .iter()
                    .zip(b.as_flattened())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f32::max),
                false => f32::INFINITY,
            };
            let hn = Header::parse(&c.bytes).map_err(|e| e.to_string())?;
            let mut sum = sum.lock().unwrap();
            let (was, now) = (block(&h, &b, s.block), block(&hn, &c.bytes, s.block));
            sum.same_block += usize::from(was == now);
            let by = measured(was, now);
            sum.far = [sum.far[0].max(by[0]), sum.far[1].max(by[1])];
            for part in differing(was, now) {
                *sum.elsewhere.entry(part).or_default() += 1;
            }
            for (i, d) in [
                far(&old.normals, &new.normals),
                far(&old.tangents, &new.tangents),
                far(&old.bitangents, &new.bitangents),
            ]
            .into_iter()
            .enumerate()
            {
                if d > 0.01 {
                    sum.changed.push(format!(
                        "{what}: {} differ by {d}",
                        ["normals", "tangents", "bitangents"][i]
                    ));
                } else {
                    sum.largest[i] = sum.largest[i].max(d);
                }
            }
            for (same, name) in [
                (old.positions == new.positions, "positions"),
                (old.uvs == new.uvs, "uvs"),
                (old.colors == new.colors, "colours"),
                (old.triangles == new.triangles, "triangles"),
                (old.world == new.world, "world"),
            ] {
                if !same {
                    sum.changed.push(format!("{what}: {name}"));
                }
            }
            if let Some(f) = added.first() {
                sum.errors.push(format!("{what}: {}", f.text));
            }
            for n in &c.notes {
                if let nif::blocks::Note::Told(t) = n {
                    if !t.contains(": ") || !t.contains("(it had") {
                        let n = sum.notes.entry(kind(t)).or_insert((0, what.clone()));
                        n.0 += 1;
                    }
                }
            }
        }
        Ok(())
    }

    /// The first 2,000 meshes below `SDC_MESHES` with a static shape, in a mixed order: every such shape goes out and
    /// back in, and only normals and tangents may move, by rounding.
    #[test]
    #[ignore = "needs SDC_MESHES"]
    fn real_static_shapes_go_back_as_they_were() {
        let root = std::path::PathBuf::from(std::env::var("SDC_MESHES").unwrap());
        let sources = Sources::new(&Lookup::default()).unwrap();
        let (files, _) = collect(&[root], true, &sources).unwrap();
        let mut paths: Vec<_> = files.into_iter().map(|f| f.path).collect();
        // FNV of the path: the same mix every run.
        paths.sort_by_key(|p| {
            let text = p.to_string_lossy().into_owned();
            text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
            })
        });
        let (next, sum) = (Mutex::new(paths.iter()), Mutex::new(Sum::default()));
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| loop {
                    if sum.lock().unwrap().meshes >= 2000 {
                        return;
                    }
                    let Some(p) = next.lock().unwrap().next() else {
                        return;
                    };
                    if let Err(e) = super::super::guarded(|| one(p, &sum)) {
                        sum.lock()
                            .unwrap()
                            .errors
                            .push(format!("{}: {e}", p.display()));
                    }
                });
            }
        });
        let sum = sum.into_inner().unwrap();
        println!(
            "{} meshes, {} static shapes, {} blocks byte for byte",
            sum.meshes, sum.shapes, sum.same_block
        );
        println!("largest n/tan/bit: {:?}", sum.largest);
        println!("blocks that differ, by part: {:?}", sum.elsewhere);
        println!(
            "largest sphere (of its radius) and particle copy differences: {:?}",
            sum.far
        );
        for (name, all) in [("refused", &sum.refused), ("notes", &sum.notes)] {
            println!("{name}: {}", all.values().map(|v| v.0).sum::<usize>());
            all.iter()
                .for_each(|(k, v)| println!("  {} x {k} (first: {})", v.0, v.1));
        }
        println!(
            "changed {}: {:?}",
            sum.changed.len(),
            sum.changed.iter().take(20).collect::<Vec<_>>()
        );
        println!(
            "new errors {}: {:?}",
            sum.errors.len(),
            sum.errors.iter().take(20).collect::<Vec<_>>()
        );
        assert!(sum.meshes > 0 && sum.changed.is_empty() && sum.errors.is_empty());
    }
}
