use lz4f::{
    compress_entry, compress_frame, compress_frame_independent, decompress_frame, liblz4_version,
    Error,
};
use sha2::Digest;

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

/// Literal runs, 19- to 40-byte copies of earlier bytes and runs with a period under 8: favorDecSpeed shortens
/// matches of 19 to 36 bytes to 18 and skips offsets under 8, so these bytes tell the settings apart.
fn fds_fixture(at_least: usize) -> Vec<u8> {
    let mut v = noise(2048, 0x2545_F491_4F6C_DD1D);
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = |n: u64| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) % n
    };
    while v.len() < at_least {
        for _ in 0..1 + next(8) {
            v.push(next(256) as u8);
        }
        if next(4) == 0 {
            let period = 1 + next(7) as usize;
            let start = v.len() - period;
            for i in 0..20 + next(40) as usize {
                v.push(v[start + i % period]);
            }
        } else {
            let len = 19 + next(22) as usize;
            let from = next((v.len() - len) as u64) as usize;
            for i in 0..len {
                v.push(v[from + i]);
            }
        }
    }
    v
}

#[test]
fn frame_bytes_are_level_10_with_favor_dec_speed() {
    // Level 9 gives 10,907 bytes (d136ffd7...), level 10 without favorDecSpeed 10,910 (81fc9b45...) (Note PO).
    let src = fds_fixture(40_000);
    let f = frame(&src);
    assert_eq!(decompress_frame(&f, src.len()).unwrap(), src);
    assert_eq!(
        (f.len(), hex::encode(sha2::Sha256::digest(&f)).as_str()),
        (
            13_499,
            "f4ea6ea56cda01ccc094334bc5a14c6839da8e64b15311df02472456080db26a"
        )
    );
}

/// `len` bytes of the fixture, five blocks or more, as `compress_entry` stores them: FLG, length and SHA-256.
fn entry_pin(len: usize) -> (u8, usize, String) {
    let src = &fds_fixture(len)[..len];
    let mut f = Vec::new();
    compress_entry(src, &mut f).unwrap();
    assert_eq!(decompress_frame(&f, len).unwrap(), src);
    (f[4], f.len(), hex::encode(sha2::Sha256::digest(&f)))
}

#[test]
fn linked_entry_bytes_are_level_10_with_favor_dec_speed() {
    assert_eq!(
        entry_pin(262_144),
        (
            0x40,
            94_158,
            "bd6f33545a545d9707084158adbd29e979e0410b9d18c57376903e8c88b539f2".into()
        )
    );
}

#[test]
fn independent_entry_bytes_are_level_10_with_favor_dec_speed() {
    assert_eq!(
        entry_pin(262_145),
        (
            0x60,
            114_263,
            "98180bf6715756fa29e537d884778b13fe841e4a1eaf556f9a2e4f095e71506f".into()
        )
    );
}

/// On the 12 Q1 textures of the RDO study, `compress_frame` writes Pack's frame layout: FLG 0x40 (0x60 for one
/// block), BD 0x40 (64 KB blocks), no checksums, an end mark, and an exact round trip. Equal frame sizes with ba2 are
/// not required (Note PO).
#[test]
#[ignore = "needs SDC_RDO_RESEARCH (the RDO study folder)"]
fn q1_frames_have_packs_layout() {
    let Ok(root) = std::env::var("SDC_RDO_RESEARCH") else {
        eprintln!("skipped: SDC_RDO_RESEARCH is not set");
        return;
    };
    let root = std::path::PathBuf::from(root);
    let csv = std::fs::read_to_string(root.join("data").join("probe").join("ba2_q1.csv")).unwrap();
    let mut lines = csv.lines();
    let head: Vec<&str> = lines.next().unwrap().split(',').collect();
    let col = |name: &str| head.iter().position(|h| *h == name).unwrap();
    let c_entry = col("entry");
    let mut seen = std::collections::BTreeSet::new();
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let cells: Vec<&str> = line.split(',').collect();
        let file = cells[c_entry].rsplit('\\').next().unwrap();
        let path = root
            .join("work")
            .join("q1")
            .join("data")
            .join("textures")
            .join("rdotest")
            .join(file);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let f = frame(&bytes);
        assert_eq!(f[0..4], [0x04, 0x22, 0x4D, 0x18], "{file}");
        let flg = if bytes.len() > 65_536 { 0x40 } else { 0x60 };
        assert_eq!(f[4..6], [flg, 0x40], "{file}");
        assert_eq!(f[f.len() - 4..], [0, 0, 0, 0], "{file}");
        assert_eq!(decompress_frame(&f, bytes.len()).unwrap(), bytes, "{file}");
        seen.insert(file.to_string());
    }
    assert_eq!(seen.len(), 12, "distinct entries checked");
    eprintln!("layout {}/12", seen.len());
}
