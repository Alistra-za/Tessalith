//! Every mesh shape of the game through the builder, the compiler and the prover (Note KX). `SDC_MESHES` names the folder.
use super::chunks::{build, same, Tri};
use super::mesh::triangles;
use super::mopp::compile::compile;
use super::mopp::prove::prove;
use super::mopp::{Code, Fault};
use super::{Raw, Triangle};
use crate::header::Header;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// `f` on every NIF, with 12 threads; the counts it gives are added up, and each keeps its first file.
fn each(
    f: impl Fn(&Path, &[u8], &Header) -> Vec<(String, usize)> + Sync,
) -> BTreeMap<String, usize> {
    let root = PathBuf::from(std::env::var("SDC_MESHES").unwrap());
    let (mut dirs, mut files) = (vec![root], vec![]);
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            match e.is_dir() {
                true => dirs.push(e),
                false if e.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif")) => {
                    files.push(e)
                }
                false => {}
            }
        }
    }
    let next = std::sync::Mutex::new(files.iter());
    let told = std::sync::Mutex::new(BTreeMap::<String, (usize, PathBuf)>::new());
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| loop {
                let Some(p) = next.lock().unwrap().next() else {
                    break;
                };
                let b = std::fs::read(p).unwrap();
                let Ok(h) = Header::parse(&b) else { continue };
                for (k, n) in f(p, &b, &h) {
                    told.lock().unwrap().entry(k).or_insert((0, p.clone())).0 += n;
                }
            });
        }
    });
    let told = told.into_inner().unwrap();
    for (k, (n, p)) in &told {
        println!("{n:>9} {k}   {}", p.display());
    }
    told.into_iter().map(|(k, v)| (k, v.0)).collect()
}

fn body<'a>(h: &Header, b: &'a [u8], i: usize) -> &'a [u8] {
    let at = h.offsets()[i];
    &b[at..at + h.sizes[i] as usize]
}

/// Every tree over a mesh: its code, and the data block of the mesh.
fn trees<'a>(h: &Header, b: &'a [u8]) -> Vec<(Code, &'a [u8])> {
    let of = |i: usize| {
        let m = Raw(body(h, b, i));
        let shape = m.i32(0)? as usize;
        if h.kind(shape) != b"bhkCompressedMeshShape" {
            return None;
        }
        let data = Raw(body(h, b, shape)).i32(52)? as usize;
        let [x, y, z, w] = m.f32s(24)?;
        let code = Code {
            origin: [x, y, z],
            w,
            bytes: m.0[41..].to_vec(),
        };
        Some((code, body(h, b, data)))
    };
    let all = 0..h.sizes.len();
    all.filter(|i| h.kind(*i) == b"bhkMoppBvTreeShape")
        .filter_map(of)
        .collect()
}

/// The prover on trees that Havok made: it takes them all, but for seven whose faults were looked at one by one (evidence
/// 3, 5.2): a leaf with a byte of another number, or a needle left out.
#[test]
#[ignore = "needs SDC_MESHES"]
fn the_games_own_trees_are_proven() {
    let told = each(|_, b, h| {
        let mut out = vec![];
        for (code, data) in trees(h, b) {
            let t = triangles(data, usize::MAX).unwrap().unwrap();
            let t: Vec<(u32, Triangle)> = t.iter().map(|t| (t.key, t.corners)).collect();
            out.push((
                match prove(&code, &t) {
                    Ok(_) => "proven".into(),
                    Err(Fault::Missing(_)) => "a leaf is missing".into(),
                    Err(Fault::Unknown(_)) => "a leaf nobody knows".into(),
                    Err(e) => e.to_string(),
                },
                1,
            ));
        }
        out
    });
    assert_eq!(told["proven"], 8181);
    assert_eq!(told.values().sum::<usize>(), 8188);
    assert_eq!(told.len(), 3, "{told:?}");
}

/// The game's triangles in chunks and a tree of our own.
#[test]
#[ignore = "needs SDC_MESHES"]
fn the_games_meshes_can_be_made_again() {
    let told = each(|p, b, h| {
        let mut out = vec![];
        for (theirs, data) in trees(h, b) {
            let t = triangles(data, usize::MAX).unwrap().unwrap();
            let t = t.iter().map(|t| Tri {
                corners: t.corners,
                material: t.material,
            });
            let t: Vec<Tri> = t.collect();
            let built = build(&t, 1).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            let read = triangles(&built.data, usize::MAX).unwrap().unwrap();
            let dropped = same(&t, &read, &built.order);
            let dropped = dropped.unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            let keyed: Vec<(u32, Triangle)> = read.iter().map(|t| (t.key, t.corners)).collect();
            let code = compile(&keyed).unwrap();
            let proof = prove(&code, &keyed);
            let proof = proof.unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            out.extend([
                ("shapes".into(), 1),
                ("triangles".into(), t.len()),
                ("dropped".into(), dropped),
                ("chunks".into(), built.chunks),
                ("bytes of data, ours".into(), built.data.len()),
                ("bytes of data, theirs".into(), data.len()),
                ("bytes of tree, ours".into(), code.bytes.len()),
                ("bytes of tree, theirs".into(), theirs.bytes.len()),
                (format!("depth {:02}", proof.depth), 1),
            ]);
        }
        out
    });
    assert_eq!(told["shapes"], 8188);
    assert_eq!(told["triangles"], 2_712_790);
}

/// The NIF in `SDC_NIF` with nothing but its search trees made new, written below the folder in `SDC_OUT`: it shows in
/// the game whether the engine takes our trees.
#[test]
#[ignore = "needs SDC_NIF and SDC_OUT"]
fn only_the_tree() {
    let from = PathBuf::from(std::env::var("SDC_NIF").unwrap());
    let to = PathBuf::from(std::env::var("SDC_OUT").unwrap()).join(from.file_name().unwrap());
    assert!(!to.exists(), "{} is there already", to.display());
    let b = std::fs::read(&from).unwrap();
    let h = Header::parse(&b).unwrap();
    let is = |i: &usize| h.kind(*i) == b"bhkMoppBvTreeShape";
    let blocks: Vec<usize> = (0..h.sizes.len()).filter(is).collect();
    let trees = trees(&h, &b);
    assert!(!trees.is_empty() && trees.len() == blocks.len());
    let mut doc = crate::write::NifDoc::open(&b).unwrap();
    for (i, (theirs, data)) in blocks.into_iter().zip(trees) {
        let t = triangles(data, usize::MAX).unwrap().unwrap();
        let t: Vec<(u32, Triangle)> = t.iter().map(|t| (t.key, t.corners)).collect();
        let code = compile(&t).unwrap();
        prove(&code, &t).unwrap();
        let shape = Raw(body(&h, &b, i)).i32(0).unwrap();
        doc.set_block(i as u32, super::build::tree(shape as u32, &code));
        let (n, was) = (code.bytes.len(), theirs.bytes.len());
        println!("block {i}: {} triangles, {n} bytes for {was}", t.len());
    }
    let out = doc.bytes();
    let changed = crate::write::block_diff(&b, &out).unwrap();
    assert!(
        changed.iter().all(|c| c.contains("bhkMoppBvTreeShape")),
        "{changed:?}"
    );
    std::fs::write(&to, out).unwrap();
}
