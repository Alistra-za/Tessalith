//! Runs without the feature `native` too, so ordinary CI looks after the files.
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Both ways: each listed file has its hash, and no file of the two libraries is missing from the list.
#[test]
fn the_vendored_files_are_the_listed_ones() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor");
    let sums = std::fs::read_to_string(root.join("SHA256SUMS")).expect("vendor/SHA256SUMS missing");
    let mut listed = vec![];
    for line in sums.lines() {
        let (hash, rel) = line
            .split_once("  ")
            .expect("format: <sha256>  <relative path>");
        let bytes = std::fs::read(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(
            hex::encode(Sha256::digest(&bytes)),
            hash,
            "hash mismatch: {rel}"
        );
        listed.push(rel.to_string());
    }
    let mut there = vec![];
    let mut todo: Vec<PathBuf> = ["bullet3", "fsmp"].map(|d| root.join(d)).into();
    while let Some(p) = todo.pop() {
        if p.is_dir() {
            todo.extend(std::fs::read_dir(p).unwrap().map(|e| e.unwrap().path()));
        } else {
            let rel = p
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            there.push(rel);
        }
    }
    there.push("apply_spring_change.py".into());
    listed.sort();
    there.sort();
    assert_eq!(listed, there);
}
