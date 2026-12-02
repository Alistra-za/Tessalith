//! Archive fixtures shared by the vfs, CLI and GUI archive tests (Note IL1).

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
