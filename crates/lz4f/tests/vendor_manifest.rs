use sha2::{Digest, Sha256};
use std::path::Path;

#[test]
fn every_vendored_file_matches_sha256sums() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor");
    let sums = std::fs::read_to_string(root.join("SHA256SUMS")).expect("vendor/SHA256SUMS missing");
    let mut n = 0;
    for line in sums.lines().filter(|l| !l.trim().is_empty()) {
        let (hash, rel) = line
            .split_once("  ")
            .expect("format: <sha256>  <relative path>");
        let bytes = std::fs::read(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(
            hex::encode(Sha256::digest(&bytes)),
            hash,
            "hash mismatch: {rel}"
        );
        n += 1;
    }
    assert_eq!(n, 10, "expected the 10 vendored liblz4 files, found {n}");
}

/// A file added to `vendor/liblz4` without a line in SHA256SUMS would go unchecked.
#[test]
fn every_vendored_file_is_listed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor");
    let sums = std::fs::read_to_string(root.join("SHA256SUMS")).expect("vendor/SHA256SUMS missing");
    let listed: Vec<&str> = sums
        .lines()
        .filter_map(|l| l.split_once("  ").map(|(_, p)| p))
        .collect();
    for e in std::fs::read_dir(root.join("liblz4")).unwrap() {
        let name = e.unwrap().file_name().into_string().unwrap();
        assert!(
            listed.contains(&format!("liblz4/{name}").as_str()),
            "{name} is not in SHA256SUMS"
        );
    }
}
