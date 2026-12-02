use lz4f::{
    compress_entry, compress_frame, compress_frame_independent, decompress_frame, liblz4_version,
    Error,
};

/// xorshift64 bytes, fixed seed: incompressible enough to fill blocks.
fn noise(n: usize, mut s: u64) -> Vec<u8> {
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 24) as u8
        })
        .collect()
}

/// Half noise, half long runs, so blocks hold matches and literals.
fn mixed(n: usize) -> Vec<u8> {
    let mut v = noise(n, 0x9E37_79B9_7F4A_7C15);
    for (i, b) in v.iter_mut().enumerate() {
        if (i / 4096) % 2 == 1 {
            *b = (i / 4096) as u8;
        }
    }
    v
}

fn frame(src: &[u8]) -> Vec<u8> {
    let mut f = Vec::new();
    let n = compress_frame(src, &mut f).unwrap();
    assert_eq!(n, f.len());
    f
}

#[test]
fn version_is_1_11_1() {
    assert_eq!(liblz4_version(), 11101);
}

#[test]
fn large_frame_descriptor_is_linked_64k_no_checksums() {
    let f = frame(&noise(200_000, 0x1234_5678_9ABC_DEF1));
    assert_eq!(f[0..4], [0x04, 0x22, 0x4D, 0x18]);
    assert_eq!(f[4], 0x40);
    assert_eq!(f[5], 0x40);
    assert_eq!(f[f.len() - 4..], [0, 0, 0, 0]);
}

fn independent_frame(src: &[u8]) -> Vec<u8> {
    let mut f = Vec::new();
    let n = compress_frame_independent(src, &mut f).unwrap();
    assert_eq!(n, f.len());
    f
}

#[test]
fn independent_frame_descriptor() {
    // Version 01, block-independent, no checksums (0x60); 64 KiB blocks (0x40).
    let src = noise(200_000, 0x1234_5678_9ABC_DEF1);
    let f = independent_frame(&src);
    assert_eq!(f[0..4], [0x04, 0x22, 0x4D, 0x18]);
    assert_eq!(f[4], 0x60);
    assert_eq!(f[5], 0x40);
    assert_eq!(f[f.len() - 4..], [0, 0, 0, 0]);
    // The linked compressor is unchanged on the same input.
    assert_eq!(frame(&src)[4], 0x40);
}

#[test]
fn compress_entry_follows_packs_rule() {
    let src = mixed(262_145);
    let at_limit = &src[..262_144];
    let mut entry = Vec::new();

    assert_eq!(compress_entry(at_limit, &mut entry).unwrap(), entry.len());
    assert_eq!(entry[4..6], [0x40, 0x40], "at 256 KiB");
    assert!(entry == frame(at_limit), "linked frame bytes at 256 KiB");

    entry.clear();
    assert_eq!(compress_entry(&src, &mut entry).unwrap(), entry.len());
    assert_eq!(entry[4..6], [0x60, 0x40], "one byte over 256 KiB");
    assert!(
        entry == independent_frame(&src),
        "independent frame bytes above 256 KiB"
    );
}

#[test]
fn independent_round_trip_exact() {
    for n in [0usize, 1, 65_536, 65_537, 1_000_000] {
        let src = mixed(n);
        let f = independent_frame(&src);
        assert_eq!(decompress_frame(&f, n).unwrap(), src, "len {n}");
    }
}

#[test]
fn small_frame_is_independent_block() {
    let f = frame(&noise(1000, 7));
    assert_eq!(f[4], 0x60);
    assert_eq!(f[5], 0x40);
}

#[test]
fn round_trip_exact() {
    for n in [0usize, 1, 65_536, 65_537, 1_000_000] {
        let src = mixed(n);
        let f = frame(&src);
        assert_eq!(decompress_frame(&f, n).unwrap(), src, "len {n}");
    }
}

#[test]
fn lying_lengths_are_errors() {
    for n in [1usize, 1000, 200_000] {
        let f = frame(&mixed(n));
        match decompress_frame(&f, n - 1) {
            Err(Error::TooLong(c)) => assert_eq!(c, n, "len {n}"),
            other => panic!("len {n}: expected TooLong, got {other:?}"),
        }
        match decompress_frame(&f, n + 1) {
            Err(Error::TooShort { got, expected }) => {
                assert_eq!((got, expected), (n, n + 1), "len {n}");
            }
            other => panic!("len {n}: expected TooShort, got {other:?}"),
        }
    }
}

#[test]
fn garbage_is_corrupt() {
    let src = mixed(100_000);
    let f = frame(&src);
    let mut bad_hc = f.clone();
    bad_hc[6] ^= 0xFF;
    let half = f[..f.len() / 2].to_vec();
    let no_end = f[..f.len() - 4].to_vec();
    let junk = vec![0xAB; 16];
    let mut trailing = f.clone();
    trailing.extend([0xAB; 5]);
    for (what, data) in [
        ("header checksum", bad_hc),
        ("half frame", half),
        ("no end mark", no_end),
        ("junk", junk),
        ("trailing junk", trailing),
        ("empty", Vec::new()),
    ] {
        match decompress_frame(&data, src.len()) {
            Err(Error::Corrupt(_)) => {}
            other => panic!("{what}: expected Corrupt, got {other:?}"),
        }
    }
}

#[test]
fn concatenated_frames_decode_in_order() {
    let a = mixed(100_000);
    let b = noise(1_000, 99);
    let mut f = frame(&a);
    f.extend(frame(&b));
    let mut want = a;
    want.extend(&b);
    assert_eq!(decompress_frame(&f, 101_000).unwrap(), want);
}

#[test]
fn many_windows() {
    let src = mixed(3_000_000);
    let f = frame(&src);
    assert_eq!(decompress_frame(&f, src.len()).unwrap(), src);
}

#[test]
fn compress_appends() {
    // Both block modes append after what `dst` holds and return the bytes appended. 200 000 bytes: more than one
    // block, so the two modes write different frames.
    let src = mixed(200_000);
    type Compress = fn(&[u8], &mut Vec<u8>) -> Result<usize, Error>;
    for (what, f, flg) in [
        ("linked", compress_frame as Compress, 0x40),
        ("independent", compress_frame_independent as Compress, 0x60),
    ] {
        let mut dst = b"xyz".to_vec();
        let n = f(&src, &mut dst).unwrap();
        assert_eq!(&dst[..3], b"xyz", "{what}");
        assert_eq!(n, dst.len() - 3, "{what}");
        assert_eq!(dst[3 + 4], flg, "{what}");
        assert_eq!(
            decompress_frame(&dst[3..], src.len()).unwrap(),
            src,
            "{what}"
        );
    }
}

/// The HC9 frames equal the sizes ba2 stored for 12 Q1 textures (the CAO/ba2 writer uses the same settings).
#[test]
#[ignore = "needs SDC_RDO_RESEARCH (the RDO study folder)"]
fn matches_ba2_q1_frame_sizes() {
    let Ok(root) = std::env::var("SDC_RDO_RESEARCH") else {
        eprintln!("skipped: SDC_RDO_RESEARCH is not set");
        return;
    };
    let root = std::path::PathBuf::from(root);
    let csv = std::fs::read_to_string(root.join("data").join("probe").join("ba2_q1.csv")).unwrap();
    let mut lines = csv.lines();
    let head: Vec<&str> = lines.next().unwrap().split(',').collect();
    let col = |name: &str| head.iter().position(|h| *h == name).unwrap();
    let (c_entry, c_stored) = (col("entry"), col("stored"));
    let mut seen = std::collections::BTreeSet::new();
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let cells: Vec<&str> = line.split(',').collect();
        let file = cells[c_entry].rsplit('\\').next().unwrap();
        let stored: usize = cells[c_stored].parse().unwrap();
        let path = root
            .join("work")
            .join("q1")
            .join("data")
            .join("textures")
            .join("rdotest")
            .join(file);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let mut dst = Vec::new();
        let n = compress_frame(&bytes, &mut dst).unwrap();
        assert_eq!(n, stored, "{file}");
        seen.insert(file.to_string());
    }
    assert_eq!(seen.len(), 12, "distinct entries matched");
    eprintln!("equal {}/12", seen.len());
}
