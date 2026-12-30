//! `shape`: the arrays of an npz as a shape of a mesh (Notes QC, QD).
use super::blocks::change_sparing;
use super::npz::{Data, Npz};
use super::out::usage;
use super::rows::{Done, Row, ShapeRequest, Usage, WriteTo};
use super::Lookup;
use nif::arrays::Mat4;
use nif::blocks::{Note, Refused};
use nif::put_shape::{put, Arrays, Target, Weights};
use nif::text::{label, win1252};
use std::path::Path;

/// Values of one array: more than a shape holds, so that too many vertices are told as such.
const MOST: usize = 1 << 20;
/// Weights: each of 65,535 vertices on each of 256 bones.
const MOST_WEIGHTS: usize = 65_535 * 256;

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
                "{}: not used; a shape takes _v, _t, _uv, _n, _c, _tan and _bit, and for a skin _W, _bones, _skin2bone, _root2skin and _part",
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
    if there("W") != there("bones") {
        let [has, lacks] = if there("W") {
            ["W", "bones"]
        } else {
            ["bones", "W"]
        };
        return Err(format!("{}: missing beside {}", of(lacks), of(has)));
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
    let mut taken = vec!["v", "t", "uv", "n", "c", "tan", "bit", "world", "tex"];
    if there("W") {
        taken.extend(["W", "bones", "skin2bone", "root2skin", "part"]);
    }
    // `x_low_v` is of the shape x_low, not of x.
    let of_longer = |n: &str| {
        shapes
            .iter()
            .any(|s| s.len() > key.len() && n.strip_prefix(s).is_some_and(|r| r.starts_with('_')))
    };
    let unused = npz.names.iter().filter(|n| {
        let rest = n.strip_prefix(key).and_then(|r| r.strip_prefix('_'));
        rest.is_some_and(|r| !taken.contains(&r)) && !of_longer(n)
    });
    let unused: Vec<String> = unused.cloned().collect();
    let world = matrix(&npz, &of("world"))?;
    let arrays = Arrays {
        positions: floats(&npz, &of("v"))?,
        uvs: floats(&npz, &of("uv"))?,
        normals: floats(&npz, &of("n"))?,
        tangents: floats(&npz, &of("tan"))?,
        bitangents: floats(&npz, &of("bit"))?,
        colors: floats(&npz, &of("c"))?,
        triangles: t,
        world,
        skin: if there("W") {
            Some(weights(&npz, key)?)
        } else {
            None
        },
        part: if there("W") {
            part(&npz, &of("part"))?
        } else {
            vec![]
        },
        key: key.to_string(),
    };
    Ok((arrays, unused))
}

/// The arrays of a skin, which `_W` and `_bones` begin.
fn weights(npz: &Npz, key: &str) -> Result<Weights, String> {
    let of = |k: &str| format!("{key}_{k}");
    let get = |name: &str, most| npz.get(name, most).map_err(|e| format!("the npz: {e}"));
    let Some(bones) = get(&of("bones"), MOST)? else {
        return Err(format!("the npz has no {}", of("bones")));
    };
    let bones = match bones.data {
        Data::Text(v) if bones.shape.len() == 1 => v,
        Data::Text(_) => return Err(wrong(&of("bones"), &bones.shape, "[bones]")),
        _ => return Err(format!("{}: its type must be text", of("bones"))),
    };
    let name = of("W");
    let Some(w) = get(&name, MOST_WEIGHTS)? else {
        return Err(format!("the npz has no {name}"));
    };
    let weights = match w.data {
        Data::F32(v) if w.shape.len() == 2 && w.shape[1] == bones.len() => v,
        Data::F32(_) => {
            let wanted = format!("[vertices, {}]", bones.len());
            return Err(wrong(&name, &w.shape, &wanted));
        }
        _ => return Err(format!("{name}: its type must be float32")),
    };
    let name = of("skin2bone");
    let skin2bone = match get(&name, MOST)? {
        None => vec![],
        Some(a) => match a.data {
            Data::F32(v) if a.shape.len() == 3 && a.shape[1..] == [4, 4] => {
                let each = v.as_chunks::<16>().0.iter();
                each.map(|m| std::array::from_fn(|r| std::array::from_fn(|c| m[4 * r + c])))
                    .collect()
            }
            Data::F32(_) => return Err(wrong(&name, &a.shape, "[bones, 4, 4]")),
            _ => return Err(format!("{name}: its type must be float32")),
        },
    };
    let bones = bones.iter().map(|b| win1252(b));
    Ok(Weights {
        bones: bones.collect::<Result<_, _>>()?,
        weights,
        skin2bone,
        root2skin: matrix(npz, &of("root2skin"))?,
    })
}

/// The body part of each triangle; none when the npz doesn't have them.
fn part(npz: &Npz, name: &str) -> Result<Vec<i32>, String> {
    let Some(a) = npz.get(name, MOST).map_err(|e| format!("the npz: {e}"))? else {
        return Ok(vec![]);
    };
    match a.data {
        Data::I32(v) if a.shape.len() == 1 => Ok(v),
        Data::I32(_) => Err(wrong(name, &a.shape, "[triangles]")),
        _ => Err(format!("{name}: its type must be int32")),
    }
}

/// A 4 x 4 matrix; none when the npz doesn't have it.
fn matrix(npz: &Npz, name: &str) -> Result<Option<Mat4>, String> {
    let rows = floats::<4>(npz, name)?;
    match Mat4::try_from(rows) {
        Ok(m) => Ok(Some(m)),
        Err(r) if r.is_empty() => Ok(None),
        Err(_) => Err(format!("{name}: it is no 4 x 4 matrix")),
    }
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

    /// The files below `root`, in a mixed order that is the same every run (FNV of the path).
    fn mixed(root: &Path) -> Vec<std::path::PathBuf> {
        let sources = Sources::new(&Lookup::default()).unwrap();
        let (files, _) = collect(&[root.to_path_buf()], true, &sources).unwrap();
        let mut paths: Vec<_> = files.into_iter().map(|f| f.path).collect();
        paths.sort_by_key(|p| {
            let text = p.to_string_lossy().into_owned();
            text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
            })
        });
        paths
    }
    /// The first 2,000 meshes below `SDC_MESHES` with a static shape, in a mixed order: every such shape goes out and
    /// back in, and only normals and tangents may move, by rounding.
    #[test]
    #[ignore = "needs SDC_MESHES"]
    fn real_static_shapes_go_back_as_they_were() {
        let root = std::path::PathBuf::from(std::env::var("SDC_MESHES").unwrap());
        let paths = mixed(&root);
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

    /// How one skinned shape came back.
    #[derive(Default)]
    struct Skins {
        shapes: usize,
        /// The most that weights, binds (with the whole skin's) and normals, tangents, bitangents moved.
        largest: [f32; 3],
        /// Shapes whose partitions list their triangles in another order, or are another number.
        reordered: usize,
        repartitioned: usize,
        changed: Vec<String>,
        refused: BTreeMap<String, (usize, String)>,
        errors: Vec<String>,
        notes: BTreeMap<String, (usize, String)>,
    }

    fn partitions(b: &[u8], shape: u32) -> usize {
        let h = Header::parse(b).unwrap();
        let data = block(&h, b, shape);
        // The skin's number is the first ref behind the sphere; its partitions are its second.
        let extra = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        let at = 72 + 4 * extra + 16;
        let skin = u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let skin = block(&h, b, skin);
        let part = u32::from_le_bytes(skin[4..8].try_into().unwrap());
        let p = nif::geom::skin_partition::read_skin_partition(&h, b, part as usize);
        p.unwrap().partitions.len()
    }

    fn apart(a: &[f32], b: &[f32]) -> f32 {
        if a.len() != b.len() {
            return f32::INFINITY;
        }
        a.iter()
            .zip(b)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max)
    }

    /// Triangles with their body part, in an order of their own.
    fn drawn(a: &ShapeArrays) -> Vec<([i32; 3], i32)> {
        let part = |i: usize| a.part.get(i).copied().unwrap_or(-1);
        let mut out: Vec<_> = (0..a.triangles.len())
            .map(|i| (a.triangles[i], part(i)))
            .collect();
        out.sort_unstable();
        out
    }

    fn skinned_one(path: &Path, sum: &Mutex<Skins>) -> Result<(), String> {
        let b = std::fs::read(path).map_err(|e| e.to_string())?;
        let h = Header::parse(&b).map_err(|e| e.to_string())?;
        if h.bsver != 100 {
            return Ok(());
        }
        let Ok((npz, shapes, ..)) = export::arrays(&b, npz_most()) else {
            return Ok(());
        };
        for s in shapes {
            // FaceGen heads are refused by their kind.
            if h.kind(s.block as usize) != b"BSTriShape" {
                continue;
            }
            let old = all(&b, s.block);
            let Some(was) = &old.skin else { continue };
            let what = format!("{} {}", path.display(), s.name);
            {
                let mut sum = sum.lock().unwrap();
                if sum.shapes >= 2000 {
                    return Ok(());
                }
                sum.shapes += 1;
                if sum.shapes.is_multiple_of(200) {
                    eprintln!("... {} shapes", sum.shapes);
                }
            }
            let at = format!("#{}", s.block);
            let made = arrays(&npz, Some(&s.name)).and_then(|(a, _)| {
                put(&b, &a, &Target::Replace(at.as_bytes())).map_err(|e| e.to_string())
            });
            let c = match made {
                Ok(c) => c,
                Err(e) => {
                    let mut sum = sum.lock().unwrap();
                    let e = e.replace(&s.name, "<shape>");
                    sum.refused.entry(kind(&e)).or_insert((0, what)).0 += 1;
                    continue;
                }
            };
            let new = all(&c.bytes, s.block);
            let added = super::super::blocks::more_errors(&b, &c.bytes)?;
            let now = new.skin.as_ref().ok_or("the skin is gone")?;
            let (parts, made_parts) = (partitions(&b, s.block), partitions(&c.bytes, s.block));
            let mut sum = sum.lock().unwrap();
            let binds = |s: &nif::arrays::SkinArrays| {
                let mut all = s.skin2bone.as_flattened().as_flattened().to_vec();
                all.extend(s.root2skin.as_flattened());
                all
            };
            let frame = |a: &ShapeArrays| {
                let all = [&a.normals, &a.tangents, &a.bitangents];
                all.map(|v| v.as_flattened().to_vec()).concat()
            };
            for (i, (d, most)) in [
                (apart(&was.weights, &now.weights), 0.002),
                (apart(&binds(was), &binds(now)), 1e-4),
                (apart(&frame(&old), &frame(&new)), 0.01),
            ]
            .into_iter()
            .enumerate()
            {
                if d > most {
                    let of = ["weights", "binds", "normals or tangents"][i];
                    sum.changed.push(format!("{what}: {of} differ by {d}"));
                } else {
                    sum.largest[i] = sum.largest[i].max(d);
                }
            }
            for (same, name) in [
                (old.positions == new.positions, "positions"),
                (old.uvs == new.uvs, "uvs"),
                (old.colors == new.colors, "colours"),
                (drawn(&old) == drawn(&new), "triangles or body parts"),
                (was.bones == now.bones, "bones"),
                (old.world == new.world, "world"),
            ] {
                if !same {
                    sum.changed.push(format!("{what}: {name}"));
                }
            }
            sum.reordered += usize::from(old.triangles != new.triangles);
            sum.repartitioned += usize::from(parts != made_parts);
            if let Some(f) = added.first() {
                sum.errors.push(format!("{what}: {}", f.text));
            }
            for n in &c.notes {
                if let nif::blocks::Note::Told(t) = n {
                    if !t.contains("(it had") {
                        sum.notes.entry(kind(t)).or_insert((0, what.clone())).0 += 1;
                    }
                }
            }
        }
        Ok(())
    }

    /// The first 2,000 skinned shapes of the armour, clothes and bodies below `SDC_MESHES`, in a mixed order: each goes
    /// out and back in, and only rounding may move.
    #[test]
    #[ignore = "needs SDC_MESHES"]
    fn real_skinned_shapes_go_back_as_they_were() {
        let root = std::path::PathBuf::from(std::env::var("SDC_MESHES").unwrap());
        let (paths, sum) = (mixed(&root), Mutex::new(Skins::default()));
        let worn = |p: &&std::path::PathBuf| {
            let text = p.to_string_lossy().to_lowercase();
            ["armor", "clothes", "actors\\character"]
                .iter()
                .any(|w| text.contains(w))
        };
        let next = Mutex::new(paths.iter().filter(worn));
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| loop {
                    if sum.lock().unwrap().shapes >= 2000 {
                        return;
                    }
                    let Some(p) = next.lock().unwrap().next() else {
                        return;
                    };
                    if let Err(e) = super::super::guarded(|| skinned_one(p, &sum)) {
                        let mut sum = sum.lock().unwrap();
                        sum.errors.push(format!("{}: {e}", p.display()));
                    }
                });
            }
        });
        let sum = sum.into_inner().unwrap();
        println!("{} skinned shapes", sum.shapes);
        println!("largest weights/binds/frame: {:?}", sum.largest);
        println!(
            "triangles in another order: {}, another number of partitions: {}",
            sum.reordered, sum.repartitioned
        );
        for (name, all) in [("refused", &sum.refused), ("notes", &sum.notes)] {
            println!("{name}: {}", all.values().map(|v| v.0).sum::<usize>());
            all.iter()
                .for_each(|(k, v)| println!("  {} x {k} (first: {})", v.0, v.1));
        }
        let changed = sum.changed.iter().take(20).collect::<Vec<_>>();
        println!("changed {}: {changed:?}", sum.changed.len());
        let errors = sum.errors.iter().take(20).collect::<Vec<_>>();
        println!("new errors {}: {errors:?}", sum.errors.len());
        assert!(sum.shapes > 0 && sum.changed.is_empty() && sum.errors.is_empty());
    }
}
