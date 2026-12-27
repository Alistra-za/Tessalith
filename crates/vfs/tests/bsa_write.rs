use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use vfs::archive::Archive;
use vfs::bsa::Bsa;
use vfs::bsa_hash::{file_hash, folder_hash};
use vfs::bsa_write::{
    check_name, write_archive, Body, Entry, Layout, NameError, Tally, HEADER_LEN,
};

/// (hash, stored name, size field, offset)
type FileRec = (u64, Vec<u8>, u32, u32);
/// (hash, stored name, offset field, files)
type FolderRec = (u64, Vec<u8>, u64, Vec<FileRec>);

struct Parsed {
    folders: Vec<FolderRec>,
    /// The embedded full paths in record order, read only when archive flag 0x100 is set.
    embedded: Vec<Vec<u8>>,
}

fn u32at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// A small reader that keeps what `Bsa::open` skips, with names as raw bytes (a stock name need not be UTF-8). Data
/// past `b.len()` is not read (the stock tests pass the header area only), so embedded names are listed only when
/// archive flag 0x100 is set and the bytes are there.
fn parse(b: &[u8]) -> Parsed {
    let embed = u32at(b, 12) & 0x100 != 0;
    let nfolders = u32at(b, 16) as usize;
    let mut p = 36 + 24 * nfolders;
    let mut recs = Vec::new();
    for i in 0..nfolders {
        let o = 36 + 24 * i;
        recs.push((u64at(b, o), u32at(b, o + 8) as usize, u64at(b, o + 16)));
    }
    let mut folders = Vec::new();
    let mut names_todo = 0usize;
    for (hash, count, offset) in recs {
        let l = b[p] as usize;
        let name = b[p + 1..p + l].to_vec();
        assert_eq!(b[p + l], 0, "folder name NUL");
        p += 1 + l;
        let mut files = Vec::new();
        for _ in 0..count {
            files.push((u64at(b, p), Vec::new(), u32at(b, p + 8), u32at(b, p + 12)));
            p += 16;
        }
        names_todo += count;
        folders.push((hash, name, offset, files));
    }
    let mut embedded = Vec::new();
    let mut seen = 0usize;
    for f in &mut folders {
        for r in &mut f.3 {
            let end = b[p..].iter().position(|&c| c == 0).unwrap();
            r.1 = b[p..p + end].to_vec();
            p += end + 1;
            seen += 1;
        }
    }
    assert_eq!(seen, names_todo);
    for f in folders.iter().filter(|_| embed) {
        for r in &f.3 {
            let o = r.3 as usize;
            if o < b.len() {
                let l = b[o] as usize;
                embedded.push(b[o + 1..o + 1 + l].to_vec());
            }
        }
    }
    Parsed { folders, embedded }
}

/// The text of a stored name, for messages and for comparing with the fixtures' ASCII names.
fn text(name: &[u8]) -> &str {
    std::str::from_utf8(name).unwrap()
}

/// Each file record as (`<folder>\<file>`, size field, offset), in record order.
fn records(p: &Parsed) -> Vec<(String, u32, u32)> {
    p.folders
        .iter()
        .flat_map(|(_, folder, _, files)| {
            files.iter().map(move |(_, f, size, off)| {
                (format!("{}\\{}", text(folder), text(f)), *size, *off)
            })
        })
        .collect()
}

/// The file's data as stored: `size & !bit 30` bytes at its offset.
fn data_at(b: &[u8], size: u32, off: u32) -> &[u8] {
    let len = (size & !0x4000_0000) as usize;
    &b[off as usize..off as usize + len]
}

fn rng(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn payload(len: usize, seed: u64) -> Vec<u8> {
    let mut s = seed | 1;
    let mut v = Vec::with_capacity(len);
    while v.len() < len {
        let r = rng(&mut s);
        if r & 3 == 0 {
            v.extend((0..16).map(|_| (r >> 8) as u8));
        } else {
            v.extend_from_slice(&r.to_le_bytes());
        }
    }
    v.truncate(len);
    v
}

/// (stored name, payload). Three folders; names chosen so `\` order and hash order differ.
fn fixture() -> Vec<(String, Vec<u8>)> {
    let names = [
        ("textures\\armor\\iron", "cuirass_d.dds", 10usize),
        ("textures\\armor\\iron", "cuirass_n.dds", 1000),
        ("textures\\armor\\iron", "boots_d.dds", 3000),
        ("textures\\actors\\dog", "dog.dds", 70_000),
        ("textures\\actors\\dog", "dog_n.dds", 250_000),
        ("textures\\landscape", "grass01.dds", 100_000),
        ("textures\\landscape", "stone.dds", 6_000),
    ];
    names
        .iter()
        .enumerate()
        .map(|(i, (d, f, n))| (format!("{d}\\{f}"), payload(*n, 0x9E37_79B9 + i as u64)))
        .collect()
}

fn frames_of(items: &[(String, Vec<u8>)]) -> (HashMap<String, Vec<u8>>, Vec<Entry>) {
    let mut frames = HashMap::new();
    let mut entries = Vec::new();
    for (name, data) in items {
        let mut frame = Vec::new();
        lz4f::compress_frame(data, &mut frame).unwrap();
        entries.push(lz4(name, frame.len() as u32, data.len() as u32));
        frames.insert(name.clone(), frame);
    }
    (frames, entries)
}

fn lz4(name: &str, frame_len: u32, orig_len: u32) -> Entry {
    Entry {
        name: name.into(),
        body: Body::Lz4 {
            frame_len,
            orig_len,
        },
    }
}

fn build(items: &[(String, Vec<u8>)], order: &[usize]) -> (Vec<u8>, Tally) {
    let (frames, entries) = frames_of(items);
    let mut tally = Tally::default();
    for &i in order {
        tally.add(entries[i].clone()).unwrap();
    }
    let mut out = Vec::new();
    let n = write_archive(&mut out, &tally, |i, w: &mut Vec<u8>| {
        w.write_all(&frames[&tally.entries()[i].name])
    })
    .unwrap();
    assert_eq!(n, out.len() as u64);
    (out, tally)
}

fn all(items: &[(String, Vec<u8>)]) -> Vec<usize> {
    (0..items.len()).collect()
}

#[test]
fn hash_vectors_match_ba2() {
    assert_eq!(
        folder_hash(b"textures\\armor\\amuletsandrings\\elder council"),
        0x04BC_422C_742C_696C
    );
    assert_eq!(
        folder_hash(b"textures\\architecture\\windhelm"),
        0xC1D9_7EBE_741E_6C6D
    );
    assert_eq!(
        file_hash(b"elder_council_amulet_n.dds"),
        0xDC53_1E2F_6516_DFEE
    );
    assert_eq!(
        file_hash(b"darkbrotherhood__0007469a_1.fuz"),
        0x011F_11B0_641B_5F31
    );
    assert_eq!(file_hash(b"dog.dds"), 0x8ddb_a9c5_6403_efe7);
    // Hand-derived from ba2's rules (tes4/hashing.rs): no extension and a 2-byte stem (no crc, last2 stays 0); the
    // .wav LUT slot (i = 4: first += 0x80, last and last2 unchanged after the u8 truncation); an extension sharing
    // the first four bytes of ".dds" ("make_four" cuts it to ".dds", so the .dds LUT adjustment applies, while the
    // crc still runs over the whole ".ddsx" extension).
    assert_eq!(file_hash(b"ab"), 0x6102_0062);
    assert_eq!(file_hash(b"a.wav"), 0x9733_CF9E_E101_0061);
    assert_eq!(file_hash(b"a.ddsx"), 0x92D3_C7F3_6101_80E1);
    // A folder of 259 bytes keeps its (truncated) length byte 3, so no crc; 260 bytes hashes as ".".
    assert_eq!(folder_hash("a".repeat(259).as_bytes()), 0x6103_6161);
    assert_eq!(folder_hash("a".repeat(260).as_bytes()), 0x2E01_002E);
    assert_eq!(folder_hash("a".repeat(260).as_bytes()), folder_hash(b"."));
    // Folding: ASCII case and `/` fold; trailing and leading separators are trimmed.
    assert_eq!(
        folder_hash(b"Textures/Armor/IRON/"),
        folder_hash(b"textures\\armor\\iron")
    );
    assert_eq!(
        file_hash(b"Textures/Armor/Elder_Council_Amulet_N.DDS"),
        file_hash(b"elder_council_amulet_n.dds")
    );
    // Extension length: 15 bytes (with the dot) hashes, 16 gives 0 (ba2's own pair). An extension outside the LUT
    // adds only crc32(ext) to the stem's folder hash, so the expected value is built from `folder_hash` and a local
    // crc32 instead of `file_hash`'s own path.
    let crc32 = |s: &[u8]| {
        s.iter().fold(0u32, |c, &b| {
            u32::from(b).wrapping_add(c.wrapping_mul(0x1003F))
        })
    };
    // The path is folded first, so the crc runs over the lowercase extension.
    let want = folder_hash(b"test").wrapping_add(u64::from(crc32(b".123456789abcde")) << 32);
    assert_eq!(file_hash(b"test.123456789ABCDE"), want);
    assert_eq!(file_hash(b"test.123456789ABCDEF"), 0);
}

#[test]
fn round_trip_through_vfs() {
    let items = fixture();
    let (frames, entries) = frames_of(&items);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.bsa");
    let mut tally = Tally::default();
    for e in &entries {
        let predicted = tally.len_with(e).unwrap();
        tally.add(e.clone()).unwrap();
        assert_eq!(predicted, tally.len(), "len_with predicts add");
    }
    let mut w = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    let n = write_archive(&mut w, &tally, |i, out| {
        out.write_all(&frames[&tally.entries()[i].name])
    })
    .unwrap();
    w.flush().unwrap();
    drop(w);
    assert_eq!(n, tally.len());
    assert_eq!(n, std::fs::metadata(&path).unwrap().len());
    let bsa = Bsa::open(&path).unwrap();
    assert_eq!(bsa.version, 105);
    assert_eq!(bsa.flags, 0x107);
    assert_eq!(bsa.entries.len(), items.len());
    let want: HashMap<String, &Vec<u8>> = items
        .iter()
        .map(|(n, d)| (n.replace('\\', "/"), d))
        .collect();
    for e in &bsa.entries {
        assert_eq!(&bsa.read(e).unwrap(), want[&e.norm], "{}", e.norm);
    }
}

#[test]
fn lookup_records_are_right() {
    let items = fixture();
    let (bytes, tally) = build(&items, &all(&items));
    let p = parse(&bytes);
    let file_names_total = u32at(&bytes, 28) as u64;
    let nf = p.folders.len();
    let mut block = 36 + 24 * nf as u64;
    let mut last_data = 0u32;
    let mut last_end = 0u64;
    let mut prev_folder: Option<u64> = None;
    let mut embedded = p.embedded.iter();
    let mut name_order_differs = false;
    let mut prev_name = String::new();
    for (hash, name, offset, files) in &p.folders {
        let name = text(name);
        assert_eq!(*hash, folder_hash(name.as_bytes()), "{name}");
        assert_eq!(*offset, block + file_names_total, "{name}");
        block += name.len() as u64 + 2 + 16 * files.len() as u64;
        if let Some(h) = prev_folder {
            assert!(h < *hash, "folder hashes strictly ascend");
        }
        prev_folder = Some(*hash);
        if name < prev_name.as_str() {
            name_order_differs = true;
        }
        prev_name = name.to_owned();
        let mut prev_file: Option<u64> = None;
        let mut prev_fname = String::new();
        for (fh, fname, size, off) in files {
            let fname = text(fname);
            assert_eq!(*fh, file_hash(fname.as_bytes()), "{fname}");
            let full = format!("{name}\\{fname}");
            let entry = tally.entries().iter().find(|e| e.name == full).unwrap();
            let Body::Lz4 { frame_len, .. } = entry.body else {
                panic!("{full} is stored")
            };
            // raw field: no toggle bit, embedded name + original length + frame
            assert_eq!(*size, 1 + full.len() as u32 + 4 + frame_len, "{full}");
            last_end = u64::from(*off) + u64::from(*size);
            if let Some(h) = prev_file {
                assert!(h < *fh, "file hashes strictly ascend in {name}");
            }
            prev_file = Some(*fh);
            if fname < prev_fname.as_str() {
                name_order_differs = true;
            }
            prev_fname = fname.to_owned();
            assert!(*off > last_data, "data offsets ascend");
            last_data = *off;
            assert_eq!(embedded.next().unwrap(), full.as_bytes());
        }
    }
    assert!(embedded.next().is_none());
    assert_eq!(last_end, bytes.len() as u64, "last record ends at EOF");
    assert!(
        name_order_differs,
        "fixture must hold names whose byte order and hash order differ"
    );
    assert_eq!(tally.file_count(), items.len());
}

#[test]
fn header_fields() {
    let items = fixture();
    let (bytes, tally) = build(&items, &all(&items));
    let p = parse(&bytes);
    let folder_sum: usize = p.folders.iter().map(|f| f.1.len() + 1).sum();
    let file_sum: usize = p
        .folders
        .iter()
        .flat_map(|f| f.3.iter())
        .map(|r| r.1.len() + 1)
        .sum();
    assert_eq!(&bytes[0..4], b"BSA\0");
    assert_eq!(u32at(&bytes, 4), 105);
    assert_eq!(u32at(&bytes, 8) as u64, HEADER_LEN);
    assert_eq!(u32at(&bytes, 12), 0x107);
    assert_eq!(u32at(&bytes, 16) as usize, 3);
    assert_eq!(u32at(&bytes, 20) as usize, tally.file_count());
    assert_eq!(u32at(&bytes, 24) as usize, folder_sum);
    assert_eq!(u32at(&bytes, 28) as usize, file_sum);
    assert_eq!(u16::from_le_bytes([bytes[32], bytes[33]]), 0x2);
    assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 0);
    // `Tally::default()` is Pack's layout.
    assert_eq!(tally.layout(), Layout::TEXTURES);
    assert_eq!(Layout::TEXTURES.archive_flags(), 0x107);
}

#[test]
fn deterministic() {
    let items = fixture();
    let fwd = all(&items);
    let mut rev = fwd.clone();
    rev.reverse();
    let (a, _) = build(&items, &fwd);
    let (b, _) = build(&items, &rev);
    assert!(a == b, "archives differ with the order entries were added");
}

#[test]
fn names_checked() {
    assert_eq!(check_name("textures\\a.dds"), Ok(()));
    assert_eq!(check_name("a.dds"), Err(NameError::NoFolder));
    assert_eq!(check_name("textures\\\u{e9}.dds"), Err(NameError::NotAscii));
    let long = |n: usize| format!("textures\\{}.dds", "a".repeat(n - 13));
    assert_eq!(long(256).len(), 256);
    assert_eq!(check_name(&long(256)), Err(NameError::TooLong));
    assert_eq!(long(255).len(), 255);
    assert_eq!(check_name(&long(255)), Ok(()));
    let e = lz4("textures\\a.dds", 5, 9);
    let mut t = Tally::default();
    t.add(e.clone()).unwrap();
    let twice = NameError::Duplicate("textures\\a.dds".into());
    assert_eq!(t.len_with(&e), Err(twice.clone()));
    assert_eq!(t.add(e), Err(twice));
    assert_eq!(t.file_count(), 1);
}

#[test]
fn collision_detected() {
    assert_eq!(file_hash(b"apmplvkomzz.dds"), file_hash(b"accugnhsszz.dds"));
    assert_eq!(file_hash(b"apmplvkomzz.dds"), 0x1847_68F1_610B_FAFA);
    let e = |n: &str| lz4(n, 5, 9);
    let mut t = Tally::default();
    t.add(e("textures\\c\\apmplvkomzz.dds")).unwrap();
    let before = t.len();
    assert_eq!(
        t.len_with(&e("textures\\c\\accugnhsszz.dds")),
        Err(NameError::Collision("textures\\c\\apmplvkomzz.dds".into()))
    );
    assert_eq!(
        t.add(e("textures\\c\\accugnhsszz.dds")),
        Err(NameError::Collision("textures\\c\\apmplvkomzz.dds".into()))
    );
    assert_eq!(t.len(), before, "a refused add changes nothing");
    assert_eq!(t.file_count(), 1);
    t.add(e("textures\\d\\accugnhsszz.dds")).unwrap();
    assert_eq!(t.file_count(), 2);
}

#[test]
fn folder_collision_detected() {
    assert_eq!(folder_hash(b"apmplvkomzz"), folder_hash(b"accugnhsszz"));
    assert_eq!(folder_hash(b"apmplvkomzz"), 0x8A6B_BF2C_610B_7A7A);
    let e = |n: &str| lz4(n, 5, 9);
    let mut t = Tally::default();
    t.add(e("apmplvkomzz\\one.dds")).unwrap();
    let (before, count) = (t.len(), t.file_count());
    let second = e("accugnhsszz\\two.dds");
    let want = Err(NameError::Collision("apmplvkomzz".into()));
    assert_eq!(t.len_with(&second), want);
    assert_eq!(t.add(second), want.map(|_: u64| ()));
    assert_eq!(t.len(), before);
    assert_eq!(t.file_count(), count);
}

#[test]
fn control_characters_refused() {
    assert_eq!(
        check_name("textures\\a\u{0}b.dds"),
        Err(NameError::ControlChar)
    );
    assert_eq!(
        check_name("textures\\a\u{7f}.dds"),
        Err(NameError::ControlChar)
    );
    assert_eq!(
        check_name("textures\\a\tb.dds"),
        Err(NameError::ControlChar)
    );
    let mut t = Tally::default();
    t.add(lz4("textures\\ok.dds", 5, 9)).unwrap();
    let (before, count) = (t.len(), t.file_count());
    let bad = lz4("textures\\a\u{0}b.dds", 5, 9);
    assert_eq!(t.add(bad), Err(NameError::ControlChar));
    assert_eq!(t.len(), before);
    assert_eq!(t.file_count(), count);
}

/// Runs `write_archive` on `t` with a callback that must never run; asserts nothing was written.
fn refused(t: &Tally) -> std::io::Error {
    let mut out = Vec::new();
    let mut called = false;
    let r = write_archive(&mut out, t, |_, _: &mut Vec<u8>| {
        called = true;
        Ok(())
    });
    assert!(!called, "frame callback ran");
    assert!(out.is_empty(), "bytes were written before the refusal");
    let e = r.expect_err("tally should be refused");
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
    e
}

fn synthetic(n: usize, frame_len: u32, orig_len: u32) -> Tally {
    let mut t = Tally::default();
    for i in 0..n {
        t.add(lz4(
            &format!("textures\\big\\f{i}.dds"),
            frame_len,
            orig_len,
        ))
        .unwrap();
    }
    t
}

#[test]
fn an_archive_past_the_offset_cap_is_refused() {
    // Bit 31 of an offset means "secondary archive": the archive must stay at or below 2_147_483_647 bytes.
    // 3 x 1_000_000_000 stored bytes stay under the 2^30 per-entry size limit and pass 2^31 in total.
    let t = synthetic(3, 1_000_000_000, 5);
    assert!(t.len() > 2_147_483_647);
    assert!(refused(&t).to_string().contains("2147483647"));
}

#[test]
fn decoded_length_over_the_reader_limit_is_refused() {
    // Above what `Bsa::read` accepts (512 MiB).
    let t = synthetic(1, 10, 536_870_913);
    assert!(refused(&t).to_string().contains("decoded"));
}

#[test]
fn decoded_length_at_the_reader_limit_is_written() {
    let mut t = Tally::default();
    t.add(lz4("textures\\a.dds", 0, 536_870_912)).unwrap();
    let mut out = Vec::new();
    let n = write_archive(&mut out, &t, |_, _: &mut Vec<u8>| Ok(())).unwrap();
    assert_eq!(n, out.len() as u64);
}

const STORED: Layout = Layout {
    compressed_default: false,
    embed_names: false,
    file_flags: 0x18,
};

fn stored(name: &str, len: u32) -> Entry {
    Entry {
        name: name.into(),
        body: Body::Stored { len },
    }
}

#[test]
fn a_stored_file_over_the_reader_limit_is_refused() {
    // A stored file's decoded length is its length; 536_870_913 bytes stay under the 2^30 size limit.
    let mut t = Tally::new(STORED);
    t.add(stored("meshes\\a.nif", 536_870_913)).unwrap();
    assert!(refused(&t).to_string().contains("decoded"));
    // At the limit it is written (the callback leaves the body out, so only the directory is in `out`).
    let mut t = Tally::new(STORED);
    t.add(stored("meshes\\a.nif", 536_870_912)).unwrap();
    let mut out = Vec::new();
    let n = write_archive(&mut out, &t, |_, _: &mut Vec<u8>| Ok(())).unwrap();
    assert_eq!(n, t.len());
    assert_eq!(n, out.len() as u64 + 536_870_912);
}

/// Three files in two folders, of different lengths.
fn mixed_items() -> Vec<(String, Vec<u8>)> {
    [
        ("meshes\\armor\\iron\\cuirass.nif", 3000usize),
        ("meshes\\armor\\iron\\boots.nif", 70_001),
        ("sound\\fx\\door.wav", 501),
    ]
    .iter()
    .enumerate()
    .map(|(i, (n, len))| (n.to_string(), payload(*len, 0x51ED + i as u64)))
    .collect()
}

/// The entry and the callback's bytes for each item: an LZ4 frame where `as_lz4[i]`, else the file itself.
fn bodies(items: &[(String, Vec<u8>)], as_lz4: &[bool]) -> (Vec<Entry>, HashMap<String, Vec<u8>>) {
    let mut entries = Vec::new();
    let mut out = HashMap::new();
    for ((name, data), &compress) in items.iter().zip(as_lz4) {
        if compress {
            let mut frame = Vec::new();
            lz4f::compress_frame(data, &mut frame).unwrap();
            entries.push(lz4(name, frame.len() as u32, data.len() as u32));
            out.insert(name.clone(), frame);
        } else {
            entries.push(stored(name, data.len() as u32));
            out.insert(name.clone(), data.clone());
        }
    }
    (entries, out)
}

/// Writes `entries` with `layout` to a temp file: the predicted, written and file lengths agree.
fn write_layout(
    layout: Layout,
    entries: &[Entry],
    bodies: &HashMap<String, Vec<u8>>,
) -> (tempfile::TempDir, PathBuf, Vec<u8>) {
    let mut t = Tally::new(layout);
    assert_eq!(t.layout(), layout);
    for e in entries {
        t.add(e.clone()).unwrap();
    }
    let mut out = Vec::new();
    let n = write_archive(&mut out, &t, |i, w: &mut Vec<u8>| {
        w.write_all(&bodies[&t.entries()[i].name])
    })
    .unwrap();
    assert_eq!((n, out.len() as u64), (t.len(), t.len()));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.bsa");
    std::fs::write(&path, &out).unwrap();
    (dir, path, out)
}

/// `Archive` reads every item back with its bytes, and with `compressed` as `as_lz4` says.
fn read_back(path: &Path, items: &[(String, Vec<u8>)], as_lz4: &[bool]) {
    let a = Archive::open(path).unwrap();
    assert_eq!(a.items().len(), items.len());
    for i in 0..a.items().len() {
        let name = a.stored_name(i);
        let k = items.iter().position(|(n, _)| *n == name).unwrap();
        assert_eq!(a.items()[i].compressed, as_lz4[k], "{name}");
        assert!(a.read(i).unwrap() == items[k].1, "{name} reads back");
    }
}

/// The items' indices in record order (folder hash, then file hash).
fn hash_order(items: &[(String, Vec<u8>)]) -> Vec<usize> {
    let key = |n: &str| {
        let (folder, file) = n.rsplit_once('\\').unwrap();
        (folder_hash(folder.as_bytes()), file_hash(file.as_bytes()))
    };
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&i| key(&items[i].0));
    order
}

#[test]
fn stored_archive_round_trip() {
    let items = mixed_items();
    let kinds = [false; 3];
    let (entries, b) = bodies(&items, &kinds);
    let (_dir, path, bytes) = write_layout(STORED, &entries, &b);
    assert_eq!(u32at(&bytes, 12), 0x3, "archive flags");
    assert_eq!(
        u16::from_le_bytes([bytes[32], bytes[33]]),
        0x18,
        "file flags"
    );
    let p = parse(&bytes);
    assert!(p.embedded.is_empty());
    let recs = records(&p);
    assert_eq!(recs.len(), 3);
    for (name, size, off) in recs {
        let data = &items.iter().find(|(n, _)| *n == name).unwrap().1;
        assert_eq!(
            size as usize,
            data.len(),
            "{name}: the file's length, bit 30 clear"
        );
        assert!(
            data_at(&bytes, size, off) == data.as_slice(),
            "{name}: nothing in front"
        );
    }
    read_back(&path, &items, &kinds);
}

#[test]
fn a_stored_file_in_an_lz4_archive_sets_bit_30() {
    let items = mixed_items();
    let order = hash_order(&items);
    // The odd one out comes first in record order, so a wrong offset after it shows in the files that follow.
    let check = |layout: Layout, flags: u32, odd_is_lz4: bool| {
        let mut kinds = [!odd_is_lz4; 3];
        kinds[order[0]] = odd_is_lz4;
        let (entries, b) = bodies(&items, &kinds);
        let (_dir, path, bytes) = write_layout(layout, &entries, &b);
        assert_eq!(u32at(&bytes, 12), flags, "archive flags");
        assert_eq!(
            u16::from_le_bytes([bytes[32], bytes[33]]),
            layout.file_flags
        );
        let recs = records(&parse(&bytes));
        assert_eq!(recs[0].0, items[order[0]].0, "the odd one is first");
        let mut end = recs[0].2;
        for (k, (name, size, off)) in recs.iter().enumerate() {
            assert_eq!(size & 0x4000_0000 != 0, k == 0, "{name}: bit 30");
            assert_eq!(*off, end, "{name}: offsets advance by the data length");
            end = off + (size & !0x4000_0000);
        }
        assert_eq!(end as usize, bytes.len());
        read_back(&path, &items, &kinds);
    };
    check(
        Layout {
            compressed_default: true,
            embed_names: false,
            file_flags: 0x1,
        },
        0x7,
        false,
    );
    check(
        Layout {
            compressed_default: false,
            embed_names: false,
            file_flags: 0,
        },
        0x3,
        true,
    );
}

#[test]
fn an_lz4_archive_without_embedded_names() {
    let items = mixed_items();
    let kinds = [true; 3];
    let (entries, b) = bodies(&items, &kinds);
    let layout = Layout {
        compressed_default: true,
        embed_names: false,
        file_flags: 0x1,
    };
    let (_dir, path, bytes) = write_layout(layout, &entries, &b);
    assert_eq!(u32at(&bytes, 12), 0x7, "archive flags");
    let p = parse(&bytes);
    assert!(p.embedded.is_empty());
    for (name, size, off) in records(&p) {
        let (_, data) = items.iter().find(|(n, _)| *n == name).unwrap();
        let frame = &b[&name];
        assert_eq!(size as usize, 4 + frame.len(), "{name}: 4 plus the frame");
        let stored = data_at(&bytes, size, off);
        assert_eq!(
            u32at(stored, 0) as usize,
            data.len(),
            "{name}: its length first"
        );
        assert!(&stored[4..] == frame.as_slice(), "{name}: then the frame");
    }
    read_back(&path, &items, &kinds);
}

#[test]
fn an_embedded_name_before_a_stored_file_is_refused() {
    let mut t = Tally::new(Layout {
        compressed_default: true,
        embed_names: true,
        file_flags: 0x2,
    });
    t.add(stored("textures\\a\\b.dds", 10)).unwrap();
    let e = refused(&t);
    assert!(
        e.to_string()
            .contains("an embedded name in front of a stored file"),
        "{e}"
    );
}

#[test]
fn set_file_flags_reaches_the_header() {
    let items = mixed_items();
    let kinds = [true, false, true];
    let (entries, b) = bodies(&items, &kinds);
    let layout = Layout {
        compressed_default: true,
        embed_names: false,
        file_flags: 0x1,
    };
    let write = |t: &Tally| {
        let mut out = Vec::new();
        let n = write_archive(&mut out, t, |i, w: &mut Vec<u8>| {
            w.write_all(&b[&t.entries()[i].name])
        })
        .unwrap();
        assert_eq!(n, out.len() as u64);
        out
    };
    let mut plain = Tally::new(layout);
    let mut flagged = Tally::new(layout);
    for e in &entries {
        plain.add(e.clone()).unwrap();
        flagged.add(e.clone()).unwrap();
    }
    flagged.set_file_flags(0x18);
    flagged.set_file_flags(0x19);
    assert_eq!(flagged.layout().file_flags, 0x19);
    assert_eq!(flagged.len(), plain.len(), "the flags change no length");
    let (a, f) = (write(&plain), write(&flagged));
    assert_eq!(u16::from_le_bytes([a[32], a[33]]), 0x1);
    assert_eq!(
        u16::from_le_bytes([f[32], f[33]]),
        0x19,
        "the value set last"
    );
    assert_eq!(f.len(), a.len());
    // Everything else, the archive flags included, is the same.
    assert_eq!(u32at(&f, 12), 0x7);
    assert!(f[..32] == a[..32] && f[34..] == a[34..]);
}

/// The directory area of the archive at `path` (header to the end of the file-name table), which `parse` reads.
fn directory_area(path: &Path) -> Vec<u8> {
    let mut f = std::fs::File::open(path).unwrap();
    let mut head = [0u8; 36];
    f.read_exact(&mut head).unwrap();
    let nfolders = u32at(&head, 16) as usize;
    let nfiles = u32at(&head, 20) as usize;
    let folder_len = u32at(&head, 24) as usize;
    let file_len = u32at(&head, 28) as usize;
    let area = 36 + 24 * nfolders + folder_len + nfolders + 16 * nfiles + file_len;
    let mut bytes = vec![0u8; area];
    bytes[..36].copy_from_slice(&head);
    f.read_exact(&mut bytes[36..]).unwrap();
    bytes
}

#[test]
#[ignore = "needs SDC_ACHERUS (stock Skyrim - Textures0.bsa)"]
fn stock_textures0_hashes_match() {
    let Ok(root) = std::env::var("SDC_ACHERUS") else {
        eprintln!("skipped: SDC_ACHERUS is not set");
        return;
    };
    let path = std::path::Path::new(&root).join("Stock Game/Data/Skyrim - Textures0.bsa");
    if !path.is_file() {
        eprintln!("skipped: {} is not a file", path.display());
        return;
    }
    let bytes = directory_area(&path);
    let nfolders = u32at(&bytes, 16) as usize;
    let file_len = u32at(&bytes, 28) as usize;
    let p = parse(&bytes);
    let mut block = 36 + 24 * nfolders as u64;
    let mut files = 0usize;
    for (hash, name, offset, recs) in &p.folders {
        let name = text(name);
        assert_eq!(*hash, folder_hash(name.as_bytes()), "folder {name}");
        assert_eq!(*offset, block + file_len as u64, "offset of {name}");
        block += name.len() as u64 + 2 + 16 * recs.len() as u64;
        for (fh, fname, _, _) in recs {
            let fname = text(fname);
            assert_eq!(*fh, file_hash(fname.as_bytes()), "file {name}\\{fname}");
            files += 1;
        }
    }
    eprintln!("{} folders, {files} files", p.folders.len());
    assert_eq!(p.folders.len(), 80);
    assert_eq!(files, 5891);
}

#[test]
#[ignore = "needs SDC_ACHERUS (the 17 stock archives)"]
fn stock_hashes_match_in_every_archive() {
    // Create hashes `.nif`, `.wav`, `.fuz` and `.pex` names with `bsa_hash`; the stock archives hold all of them.
    let Ok(root) = std::env::var("SDC_ACHERUS") else {
        eprintln!("skipped: SDC_ACHERUS is not set");
        return;
    };
    let data = Path::new(&root).join("Stock Game/Data");
    if !data.is_dir() {
        eprintln!("skipped: {} is not a folder", data.display());
        return;
    }
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&data)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bsa")))
        .collect();
    paths.sort();
    let mut bad = Vec::new();
    let (mut all_folders, mut all_files) = (0usize, 0usize);
    for path in &paths {
        let archive = path.file_name().unwrap().to_string_lossy().into_owned();
        let p = parse(&directory_area(path));
        let (mut prev_folder, mut files) = (None, 0usize);
        for (hash, name, _, recs) in &p.folders {
            let shown = String::from_utf8_lossy(name);
            if *hash != folder_hash(name) {
                bad.push(format!("{archive}: folder {shown}: hash"));
            }
            if prev_folder.is_some_and(|h| h >= *hash) {
                bad.push(format!(
                    "{archive}: folder {shown}: not above the one before"
                ));
            }
            prev_folder = Some(*hash);
            let mut prev_file = None;
            for (fh, fname, _, _) in recs {
                let fshown = String::from_utf8_lossy(fname);
                if *fh != file_hash(fname) {
                    bad.push(format!("{archive}: file {shown}\\{fshown}: hash"));
                }
                if prev_file.is_some_and(|h| h >= *fh) {
                    bad.push(format!(
                        "{archive}: file {shown}\\{fshown}: not above the one before"
                    ));
                }
                prev_file = Some(*fh);
                files += 1;
            }
        }
        eprintln!("{archive}: {} folders, {files} files", p.folders.len());
        all_folders += p.folders.len();
        all_files += files;
    }
    eprintln!(
        "{} archives: {all_folders} folders, {all_files} files",
        paths.len()
    );
    assert!(bad.is_empty(), "{} mismatches: {bad:#?}", bad.len());
    assert_eq!(paths.len(), 17);
}
