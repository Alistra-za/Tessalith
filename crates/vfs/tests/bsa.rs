mod common;

use vfs::bsa::Bsa;

/// Builds a v105 BSA with the given (folder, file, bytes, compress) entries; flags 0x1|0x2 (+0x4 if all compressed).
fn build(entries: &[(&str, &str, &[u8], bool)], embed_names: bool) -> Vec<u8> {
    let mut folders: Vec<&str> = entries.iter().map(|e| e.0).collect();
    folders.dedup();
    let aflags: u32 = 0x1 | 0x2 | if embed_names { 0x100 } else { 0 };
    let total_folder_len: usize = folders.iter().map(|f| f.len() + 1).sum();
    let total_file_len: usize = entries.iter().map(|e| e.1.len() + 1).sum();
    let header = 36usize;
    let folder_recs = 24 * folders.len();
    let file_rec_block: usize =
        folders.iter().map(|f| 1 + f.len() + 1).sum::<usize>() + 16 * entries.len();
    let names_start = header + folder_recs + file_rec_block;
    let mut data_off = names_start + total_file_len;
    let mut out = vec![];
    out.extend(b"BSA\0");
    for v in [
        105u32,
        36,
        aflags,
        folders.len() as u32,
        entries.len() as u32,
        total_folder_len as u32,
        total_file_len as u32,
    ] {
        out.extend(v.to_le_bytes());
    }
    out.extend(2u16.to_le_bytes()); // file flags: meshes
    out.extend(0u16.to_le_bytes());
    let mut file_recs_off = header + folder_recs;
    for f in &folders {
        let count = entries.iter().filter(|e| e.0 == *f).count() as u32;
        out.extend(0u64.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(((file_recs_off + total_file_len) as u64).to_le_bytes());
        file_recs_off += 1 + f.len() + 1 + 16 * count as usize;
    }
    let mut blobs = vec![];
    for f in &folders {
        out.push((f.len() + 1) as u8);
        out.extend(f.as_bytes());
        out.push(0);
        for (_, name, bytes, comp) in entries.iter().filter(|e| e.0 == *f) {
            let mut blob = vec![];
            if embed_names {
                let full = format!("{f}\\{name}");
                blob.push(full.len() as u8);
                blob.extend(full.as_bytes());
            }
            if *comp {
                blob.extend((bytes.len() as u32).to_le_bytes());
                lz4f::compress_frame(bytes, &mut blob).unwrap();
            } else {
                blob.extend(*bytes);
            }
            let size = blob.len() as u32 | if *comp { 0x4000_0000 } else { 0 };
            out.extend(0u64.to_le_bytes());
            out.extend(size.to_le_bytes());
            out.extend((data_off as u32).to_le_bytes());
            data_off += blob.len();
            blobs.push(blob);
        }
    }
    for e in entries {
        out.extend(e.1.as_bytes());
        out.push(0);
    }
    for b in blobs {
        out.extend(b);
    }
    out
}

#[test]
fn reads_names_and_both_compression_states() {
    let dir = tempfile::tempdir().unwrap();
    for embed in [false, true] {
        let p = dir.path().join(format!("t{embed}.bsa"));
        let bytes = build(
            &[
                ("meshes\\armor\\iron", "cuirass.nif", b"NIFDATA-1", true),
                ("meshes\\armor\\iron", "boots.nif", b"plain", false),
                ("textures\\armor\\iron", "cuirass_d.dds", b"DDS ", true),
            ],
            embed,
        );
        std::fs::write(&p, bytes).unwrap();
        let bsa = Bsa::open(&p).unwrap();
        assert_eq!(bsa.version, 105);
        let names: Vec<_> = bsa.entries.iter().map(|e| e.norm.as_str()).collect();
        assert_eq!(
            names,
            [
                "meshes/armor/iron/cuirass.nif",
                "meshes/armor/iron/boots.nif",
                "textures/armor/iron/cuirass_d.dds"
            ]
        );
        assert_eq!(bsa.read(&bsa.entries[0]).unwrap(), b"NIFDATA-1");
        assert_eq!(bsa.read(&bsa.entries[1]).unwrap(), b"plain");
    }
}

#[test]
fn rejects_non_105_and_garbage() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("old.bsa");
    let mut b = build(&[("meshes", "a.nif", b"x", false)], false);
    b[4..8].copy_from_slice(&104u32.to_le_bytes());
    std::fs::write(&p, &b).unwrap();
    assert!(matches!(
        Bsa::open(&p),
        Err(vfs::VfsError::UnsupportedBsaVersion(104))
    ));
    std::fs::write(&p, b"BTDX....").unwrap();
    assert!(matches!(Bsa::open(&p), Err(vfs::VfsError::NotBsa)));
    std::fs::write(&p, b"BSA\0\x69\0\0\0").unwrap();
    assert!(Bsa::open(&p).is_err());
}

/// Opt-in: `SDC_BSA=C:\...\Skyrim - Meshes0.bsa cargo test -p vfs -- --ignored real_bsa`
#[test]
#[ignore = "needs SDC_BSA (a real Meshes BSA)"]
fn real_bsa() {
    let bsa = Bsa::open(std::path::Path::new(&std::env::var("SDC_BSA").unwrap())).unwrap();
    let nif = bsa
        .entries
        .iter()
        .find(|e| e.norm.ends_with(".nif"))
        .unwrap();
    let bytes = bsa.read(nif).unwrap();
    assert!(nif::scan::scan(&bytes).is_ok(), "{}", nif.norm);
}

/// Timing and checksum of the whole decode path: `SDC_BSA=<a stock SSE archive> cargo test --release -p vfs
/// --test bsa -- --ignored --nocapture stock_archive_reads_every_entry`. The checksum must not change with the decoder.
#[test]
#[ignore = "needs SDC_BSA (a stock SSE archive); timing"]
fn stock_archive_reads_every_entry() {
    use std::hash::{Hash, Hasher};
    let Ok(path) = std::env::var("SDC_BSA") else {
        eprintln!("skipped: SDC_BSA is not set");
        return;
    };
    let bsa = Bsa::open(std::path::Path::new(&path)).unwrap();
    let round = || {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut total = 0u64;
        for e in &bsa.entries {
            let bytes = bsa.read(e).unwrap();
            total += bytes.len() as u64;
            bytes.hash(&mut h);
        }
        total.hash(&mut h);
        (total, h.finish())
    };
    let first = round(); // warm-up: also warms the file cache
    let mut times = vec![];
    for _ in 0..5 {
        let t = std::time::Instant::now();
        let r = round();
        times.push(t.elapsed());
        assert_eq!(r, first, "rounds disagree");
    }
    times.sort();
    eprintln!(
        "entries={} median={:?} bytes={} checksum={:016x}",
        bsa.entries.len(),
        times[2],
        first.0,
        first.1
    );
}

/// A damaged frame, or a header that lies about the decoded size, reads as `Corrupt`, never as wrong bytes. The
/// last case also pins the `take(orig + 1)` cap: the decode stops one byte past the declared size.
#[test]
fn garbled_lz4_frame_is_corrupt() {
    // about 114 KiB: liblz4's default block is 64 KiB, so the frame has more than one block
    let payload: Vec<u8> = (0..6000u32)
        .flat_map(|i| format!("vertex {} normal {};", i % 97, i % 13).into_bytes())
        .collect();
    let (_d, p, good) = hostile(&[("meshes", "a.nif", &payload, true)]);
    // single folder "meshes": the file record is at 68, its offset at +12; no embedded names
    let off = u32::from_le_bytes(good[80..84].try_into().unwrap()) as usize;
    let size = u32::from_le_bytes(good[76..80].try_into().unwrap()) as usize & 0x3FFF_FFFF;
    let frame = off + 4; // after the u32 original size
    assert_eq!(
        good[frame..frame + 4],
        0x184D_2204u32.to_le_bytes(),
        "LZ4 frame magic"
    );
    // FLG bit 0 (dictionary id) and bit 3 (content size) clear: the header checksum is the byte at offset 6
    assert_eq!(good[frame + 4] & 0b1001, 0);
    let half_orig = payload.len() / 2;
    for what in [
        "header checksum byte",
        "frame cut to half",
        "declared size one short",
        "declared size half",
    ] {
        let mut b = good.clone();
        match what {
            "header checksum byte" => b[frame + 6] ^= 0xFF,
            "frame cut to half" => {
                // shrink the entry: the size field and the file end move together
                let half = (size - 4) / 2;
                put(&mut b, 76, (4 + half) as u32 | 0x4000_0000);
                b.truncate(frame + half);
            }
            "declared size one short" => put(&mut b, off, payload.len() as u32 - 1),
            _ => put(&mut b, off, half_orig as u32),
        }
        std::fs::write(&p, &b).unwrap();
        let bsa = Bsa::open(&p).unwrap();
        let Err(vfs::VfsError::Corrupt(msg)) = bsa.read(&bsa.entries[0]) else {
            panic!("{what}: not Corrupt");
        };
        // the payload is liblz4's or the decoder's own text, with no wrapper prefix
        match what {
            "header checksum byte" => assert_eq!(msg, "ERROR_headerChecksum_invalid"),
            "frame cut to half" => assert_eq!(msg, "truncated frame"),
            _ => {}
        }
        if what == "declared size half" {
            // with the cap the decode yields orig + 1 bytes; without it, the whole payload
            assert!(msg.contains(&format!("{} bytes,", half_orig + 1)), "{msg}");
        }
    }
}

fn hostile(
    entries: &[(&str, &str, &[u8], bool)],
) -> (tempfile::TempDir, std::path::PathBuf, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("h.bsa");
    (dir, p, build(entries, false))
}

fn put(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

#[test]
fn hostile_name_table_length_is_an_error() {
    let (_d, p, mut b) = hostile(&[("meshes", "a.nif", b"x", false)]);
    put(&mut b, 28, 0xFFFF_FFFF);
    std::fs::write(&p, &b).unwrap();
    assert!(matches!(Bsa::open(&p), Err(vfs::VfsError::Corrupt(_))));
}

#[test]
fn entry_past_eof_is_an_error() {
    let (_d, p, mut b) = hostile(&[("meshes", "a.nif", b"x", false)]);
    // single folder "meshes": file record at 36+24+1+7 = 68; size at +8, offset at +12
    put(&mut b, 76, 0x3FFF_FFF0);
    std::fs::write(&p, &b).unwrap();
    let bsa = Bsa::open(&p).unwrap();
    assert!(matches!(
        bsa.read(&bsa.entries[0]),
        Err(vfs::VfsError::Corrupt(_))
    ));
}

#[test]
fn huge_declared_decompressed_size_is_an_error() {
    let (_d, p, mut b) = hostile(&[("meshes", "a.nif", b"hello", true)]);
    let off = u32::from_le_bytes(b[80..84].try_into().unwrap()) as usize;
    put(&mut b, off, 0xFFFF_FFF0);
    std::fs::write(&p, &b).unwrap();
    let bsa = Bsa::open(&p).unwrap();
    assert!(matches!(
        bsa.read(&bsa.entries[0]),
        Err(vfs::VfsError::Corrupt(_))
    ));
}

#[test]
fn fewer_names_than_records_is_an_error() {
    let (_d, p, mut b) = hostile(&[
        ("meshes", "a.nif", b"x", false),
        ("meshes", "b.nif", b"y", false),
    ]);
    put(&mut b, 28, 6); // name table "a.nif\0" only
    std::fs::write(&p, &b).unwrap();
    assert!(matches!(Bsa::open(&p), Err(vfs::VfsError::Corrupt(_))));
}

#[test]
fn hostile_folder_count_is_corrupt_before_any_record_read() {
    let mut out = b"BSA\0".to_vec();
    for v in [105u32, 36, 0x3, 1, 1, 2, 2] {
        out.extend(v.to_le_bytes());
    }
    out.extend([0u8; 4]);
    out.extend(0u64.to_le_bytes());
    out.extend(u32::MAX.to_le_bytes()); // folder claims 0xFFFFFFFF files; header says 1
    out.extend([0u8; 12]);
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("hostile.bsa");
    std::fs::write(&p, &out).unwrap(); // ends before the folder name block: any record read would be Io
    assert!(matches!(Bsa::open(&p), Err(vfs::VfsError::Corrupt(_))));
}

/// Audit 2026-10-15 item 18: the archive is opened once; a read no longer goes back to the path.
#[test]
fn read_uses_the_handle_opened_once_and_is_thread_safe() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.bsa");
    std::fs::write(
        &p,
        build(
            &[
                ("meshes", "x.nif", b"XXXXXXXX", true),
                ("meshes", "y.nif", b"yy", false),
            ],
            false,
        ),
    )
    .unwrap();
    let bsa = Bsa::open(&p).unwrap();
    std::fs::rename(&p, dir.path().join("moved.bsa")).unwrap();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                for _ in 0..50 {
                    assert_eq!(bsa.read(&bsa.entries[0]).unwrap(), b"XXXXXXXX");
                    assert_eq!(bsa.read(&bsa.entries[1]).unwrap(), b"yy");
                }
            });
        }
    });
}

/// Item 21 must not change names: an empty folder and padding spaces match the old per-entry join.
#[test]
fn names_match_the_old_join_for_empty_and_padded_names() {
    let dir = tempfile::tempdir().unwrap();
    let cases: [(&str, &str); 4] = [
        ("", "a.nif"),
        (" meshes ", " B.nif "),
        ("Meshes", "c.nif "),
        ("  ", "d.nif"),
    ];
    for (folder, file) in cases {
        let p = dir.path().join("t.bsa");
        std::fs::write(&p, build(&[(folder, file, b"x", false)], false)).unwrap();
        let bsa = Bsa::open(&p).unwrap();
        let old = nif::path::canon_mesh(&format!("{folder}\\{file}"));
        assert_eq!(bsa.entries[0].norm, old, "{folder:?} / {file:?}");
    }
}

/// T79: a name table far longer than its files need was split into a 16-byte slice for each byte.
#[test]
fn a_name_table_longer_than_its_files_need_is_refused() {
    let mut b = b"BSA\0".to_vec();
    // version, folder offset, flags, folders, files, folder names length, file names length, file flags
    for v in [105u32, 36, 3, 0, 0, 0, 4096, 0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.resize(b.len() + 4096, 0);
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("zeros.bsa");
    std::fs::write(&p, b).unwrap();
    let e = vfs::bsa::Bsa::open(&p).err().expect("refused");
    assert!(e.to_string().contains("name table"), "{e}");
}

/// Q99: an archive cut at any byte, or with any byte turned, is read or refused, never a panic; a cut is always
/// refused somewhere.
#[test]
fn a_cut_or_damaged_archive_never_panics() {
    let recs = [
        common::Rec {
            folder: b"meshes\\a",
            file: b"one.nif",
            data: b"stored bytes",
            lz4: false,
        },
        common::Rec {
            folder: b"textures",
            file: b"two.dds",
            data: &common::compressible(200, 1),
            lz4: true,
        },
    ];
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("d.bsa");
    // Whether anything about the archive at `p` was refused.
    let refused = || {
        let Ok(a) = vfs::archive::Archive::open(&p) else {
            return true;
        };
        let mut bad = false;
        for i in 0..a.items().len() {
            bad |= a.sizes(i).is_err();
            bad |= a.read(i).is_err();
        }
        bad
    };
    for embed in [false, true] {
        let whole = common::build(&recs, false, embed, 0x3);
        std::fs::write(&p, &whole).unwrap();
        assert!(!refused(), "embed {embed}");
        for cut in 0..whole.len() {
            std::fs::write(&p, &whole[..cut]).unwrap();
            assert!(refused(), "embed {embed}, cut at {cut}");
        }
        for at in 0..whole.len() {
            let mut damaged = whole.clone();
            damaged[at] ^= 0xFF;
            std::fs::write(&p, &damaged).unwrap();
            refused();
        }
    }
}

/// bug-61: an archive cut anywhere in its header or tables is bad input, never an I/O error.
#[test]
fn a_cut_archive_is_refused_at_every_length() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("cut.bsa");
    let full = build(
        &[
            ("meshes", "a.nif", b"one", false),
            ("textures", "b.dds", b"two", false),
        ],
        false,
    );
    std::fs::write(&p, &full).unwrap();
    let tables = Bsa::open(&p)
        .unwrap()
        .entries
        .iter()
        .map(|e| e.offset)
        .min()
        .unwrap() as usize;
    for len in 0..tables {
        std::fs::write(&p, &full[..len]).unwrap();
        let r = Bsa::open(&p).map(|b| b.entries.len());
        let ok = match &r {
            Err(vfs::VfsError::NotBsa) => len < 4,
            Err(vfs::VfsError::Corrupt(_)) => len >= 4,
            _ => false,
        };
        assert!(ok, "length {len}: {r:?}");
    }
}

/// bug-61: a read that fails for another reason than the file's end stays an I/O error. A lock on part of the file
/// lets the first buffered read through and fails a later one, among the file records.
#[cfg(windows)]
#[test]
fn a_locked_part_of_the_tables_is_an_io_error() {
    use std::os::windows::io::AsRawHandle;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("locked.bsa");
    let names: Vec<String> = (0..600).map(|i| format!("{i:04}.nif")).collect();
    let files: Vec<_> = names
        .iter()
        .map(|n| ("meshes", n.as_str(), &b"x"[..], false))
        .collect();
    std::fs::write(&p, build(&files, false)).unwrap();
    assert_eq!(Bsa::open(&p).unwrap().entries.len(), 600);
    let lock = std::fs::File::open(&p).unwrap();
    // SAFETY: the handle is open for the whole call, which takes no pointer.
    let locked = unsafe {
        windows_sys::Win32::Storage::FileSystem::LockFile(lock.as_raw_handle(), 8192, 0, 1 << 20, 0)
    };
    assert_ne!(locked, 0);
    let r = Bsa::open(&p).map(|b| b.entries.len());
    assert!(matches!(r, Err(vfs::VfsError::Io(_))), "{r:?}");
}
