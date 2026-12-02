//! Archive fixtures shared by the vfs, CLI and GUI archive tests (Note IL1).
use std::path::Path;

/// One file of a fixture archive. Names are raw bytes, so a test can store `..`, mixed case or 0xE9.
pub struct Rec<'a> {
    pub folder: &'a [u8],
    pub file: &'a [u8],
    pub data: &'a [u8],
    pub lz4: bool,
}

/// A v105 archive: flags 0x3, plus 0x4 when `compressed_default`, plus 0x100 when `embed`. A file whose `lz4`
/// differs from the default gets bit 30. Hashes are written as 0. Records keep the given order: each run of
/// equal consecutive `folder` values is one folder record, and names are emitted in that same order.
pub fn build(recs: &[Rec], compressed_default: bool, embed: bool, file_flags: u16) -> Vec<u8> {
    // (folder, file count) per run of equal consecutive folders
    let mut runs: Vec<(&[u8], usize)> = vec![];
    for r in recs {
        match runs.last_mut() {
            Some((f, n)) if *f == r.folder => *n += 1,
            _ => runs.push((r.folder, 1)),
        }
    }
    let flags: u32 = 0x3 | if compressed_default { 0x4 } else { 0 } | if embed { 0x100 } else { 0 };
    let total_folder_len: usize = runs.iter().map(|(f, _)| f.len() + 1).sum();
    let total_file_len: usize = recs.iter().map(|r| r.file.len() + 1).sum();
    let folder_recs = 24 * runs.len();
    let rec_block: usize =
        runs.iter().map(|(f, _)| 1 + f.len() + 1).sum::<usize>() + 16 * recs.len();
    let mut data_off = 36 + folder_recs + rec_block + total_file_len;
    let mut out = b"BSA\0".to_vec();
    for v in [
        105u32,
        36,
        flags,
        runs.len() as u32,
        recs.len() as u32,
        total_folder_len as u32,
        total_file_len as u32,
    ] {
        out.extend(v.to_le_bytes());
    }
    out.extend(file_flags.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    let mut file_recs_off = 36 + folder_recs;
    for (f, n) in &runs {
        out.extend(0u64.to_le_bytes());
        out.extend((*n as u32).to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(((file_recs_off + total_file_len) as u64).to_le_bytes());
        file_recs_off += 1 + f.len() + 1 + 16 * n;
    }
    let mut blobs = vec![];
    let mut k = 0;
    for (f, n) in &runs {
        out.push((f.len() + 1) as u8);
        out.extend(*f);
        out.push(0);
        for r in &recs[k..k + n] {
            let mut blob = vec![];
            if embed {
                let full = [r.folder, b"\\", r.file].concat();
                blob.push(full.len() as u8);
                blob.extend(full);
            }
            if r.lz4 {
                blob.extend((r.data.len() as u32).to_le_bytes());
                lz4f::compress_frame(r.data, &mut blob).unwrap();
            } else {
                blob.extend(r.data);
            }
            let toggled = if r.lz4 != compressed_default {
                0x4000_0000
            } else {
                0
            };
            out.extend(0u64.to_le_bytes());
            out.extend((blob.len() as u32 | toggled).to_le_bytes());
            out.extend((data_off as u32).to_le_bytes());
            data_off += blob.len();
            blobs.push(blob);
        }
        k += n;
    }
    for r in recs {
        out.extend(r.file);
        out.push(0);
    }
    for b in blobs {
        out.extend(b);
    }
    out
}

/// Incompressible bytes (xorshift).
pub fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut v = Vec::with_capacity(len + 8);
    while v.len() < len {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        v.extend_from_slice(&s.to_le_bytes());
    }
    v.truncate(len);
    v
}

/// Bytes LZ4 shrinks at any length: 64 bytes of noise, repeated.
pub fn compressible(len: usize, seed: u64) -> Vec<u8> {
    noise(64, seed).into_iter().cycle().take(len).collect()
}

/// Whether the LZ4 frame's descriptor (the FLG byte after the magic) has the block-independence bit (0x20).
pub fn frame_is_independent(frame: &[u8]) -> bool {
    assert_eq!(frame[0..4], [0x04, 0x22, 0x4D, 0x18], "LZ4 frame magic");
    frame[4] & 0x20 != 0
}

/// Writes `meshes\a\one.nif`, `meshes\a\two.nif`, `textures\a\one.dds`, `sound\fx\hit.wav`,
/// `sound\voice\x\line.fuz`, `scripts\thing.pex`, `interface\menu.swf` and `readme.txt` (at the root) below `dir`,
/// each with seeded bytes, and returns the seven packable stored names with their bytes.
pub fn mod_folder(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let names = [
        r"meshes\a\one.nif",
        r"meshes\a\two.nif",
        r"textures\a\one.dds",
        r"sound\fx\hit.wav",
        r"sound\voice\x\line.fuz",
        r"scripts\thing.pex",
        r"interface\menu.swf",
    ];
    let files: Vec<(String, Vec<u8>)> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.to_string(), compressible(2000 + 300 * i, 40 + i as u64)))
        .collect();
    for (name, data) in &files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }
    std::fs::write(dir.join("readme.txt"), noise(100, 39)).unwrap();
    files
}

/// The bytes the writer's callback wrote for each file of an archive, by stored name: it skips an embedded name
/// only when archive flag 0x100 is set, and the 4-byte length only for an LZ4 file.
pub fn raw_bodies(archive: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let u32at = |o: usize| u32::from_le_bytes(archive[o..o + 4].try_into().unwrap());
    let flags = u32at(12);
    let (embed, compressed_default) = (flags & 0x100 != 0, flags & 0x4 != 0);
    let nfolders = u32at(16) as usize;
    // Folder blocks (name, then the file records), in record order; then the file names.
    let mut p = 36 + 24 * nfolders;
    let mut recs = Vec::new();
    for i in 0..nfolders {
        let count = u32at(36 + 24 * i + 8) as usize;
        let l = archive[p] as usize;
        let folder = &archive[p + 1..p + l];
        p += 1 + l;
        for _ in 0..count {
            recs.push((folder, u32at(p + 8), u32at(p + 12) as usize));
            p += 16;
        }
    }
    let mut out = Vec::new();
    for (folder, size, off) in recs {
        let end = archive[p..].iter().position(|&c| c == 0).unwrap();
        let name = [folder, b"\\", &archive[p..p + end]].concat();
        p += end + 1;
        let lz4 = compressed_default != (size & 0x4000_0000 != 0);
        let mut data = &archive[off..off + (size & 0x3FFF_FFFF) as usize];
        if embed {
            data = &data[1 + data[0] as usize..];
        }
        if lz4 {
            data = &data[4..];
        }
        out.push((name, data.to_vec()));
    }
    out
}

// Also keeps `mod_folder` and `raw_bodies` in use in every test binary that includes this file.
#[test]
fn mod_folder_and_raw_bodies_agree_with_the_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let files = mod_folder(dir.path());
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            r"meshes\a\one.nif",
            r"meshes\a\two.nif",
            r"textures\a\one.dds",
            r"sound\fx\hit.wav",
            r"sound\voice\x\line.fuz",
            r"scripts\thing.pex",
            r"interface\menu.swf",
        ]
    );
    for (name, data) in &files {
        assert!(
            std::fs::read(dir.path().join(name)).unwrap() == *data,
            "{name}"
        );
    }
    assert!(dir.path().join("readme.txt").is_file());
    let mut lens: Vec<usize> = files.iter().map(|(_, d)| d.len()).collect();
    lens.sort_unstable();
    lens.dedup();
    assert_eq!(lens.len(), 7, "each file has its own length");

    // One LZ4 file and one stored file in each layout: the bodies are the frame and the file, nothing in front.
    let (a, b) = (compressible(3000, 7), noise(500, 8));
    let mut frame = Vec::new();
    lz4f::compress_frame(&a, &mut frame).unwrap();
    for (default, embed, stored_too) in [
        (true, true, false),
        (true, false, true),
        (false, false, true),
    ] {
        let recs = [
            Rec {
                folder: b"meshes\\a",
                file: b"one.nif",
                data: &a,
                lz4: true,
            },
            Rec {
                folder: b"sound\\fx",
                file: b"hit.wav",
                data: &b,
                lz4: !stored_too,
            },
        ];
        let got = raw_bodies(&build(&recs, default, embed, 0));
        let second = if stored_too {
            b.clone()
        } else {
            let mut f = Vec::new();
            lz4f::compress_frame(&b, &mut f).unwrap();
            f
        };
        let want = vec![
            (b"meshes\\a\\one.nif".to_vec(), frame.clone()),
            (b"sound\\fx\\hit.wav".to_vec(), second),
        ];
        assert!(got == want, "default {default}, embedded names {embed}");
    }
}

// Also keeps `frame_is_independent` in use in every test binary that includes this file.
#[test]
fn frame_is_independent_reads_the_descriptor() {
    // Over one 64 KiB block: liblz4 marks a frame of a single block independent whichever call made it.
    let data = compressible(100_000, 1);
    let (mut linked, mut independent) = (Vec::new(), Vec::new());
    lz4f::compress_frame(&data, &mut linked).unwrap();
    lz4f::compress_frame_independent(&data, &mut independent).unwrap();
    assert!(!frame_is_independent(&linked));
    assert!(frame_is_independent(&independent));
}
