use std::collections::HashMap;
use std::io::{Read, Write};
use vfs::bsa::Bsa;
use vfs::bsa_hash::{file_hash, folder_hash};
use vfs::bsa_write::{
    check_name, write_archive, Entry, NameError, Tally, ARCHIVE_FLAGS, FILE_FLAGS_TEXTURES,
    HEADER_LEN,
};

type FileRec = (u64, String, u32, u32);
type FolderRec = (u64, String, u64, Vec<FileRec>);

struct Parsed {
    folders: Vec<FolderRec>,
    embedded: Vec<String>,
}

fn u32at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// A small reader that keeps what `Bsa::open` skips. Data past `b.len()` is not read (the stock test passes the header
/// area only), so embedded names are listed only when the bytes are there.
fn parse(b: &[u8]) -> Parsed {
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
        let name = String::from_utf8(b[p + 1..p + l].to_vec()).unwrap();
        assert_eq!(b[p + l], 0, "folder name NUL");
        p += 1 + l;
        let mut files = Vec::new();
        for _ in 0..count {
            files.push((
                u64at(b, p),
                String::new(),
                u32at(b, p + 8),
                u32at(b, p + 12),
            ));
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
            r.1 = String::from_utf8(b[p..p + end].to_vec()).unwrap();
            p += end + 1;
            seen += 1;
        }
    }
    assert_eq!(seen, names_todo);
    for f in &folders {
        for r in &f.3 {
            let o = r.3 as usize;
            if o < b.len() {
                let l = b[o] as usize;
                embedded.push(String::from_utf8(b[o + 1..o + 1 + l].to_vec()).unwrap());
            }
        }
    }
    Parsed { folders, embedded }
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
        ("textures\\armor\\iron", "cuirass_s.dds", 5000),
        ("textures\\armor\\iron", "gauntlets_d.dds", 40_000),
        ("textures\\armor\\iron", "helmet_d.dds", 60_000),
        ("textures\\armor\\iron", "boots_d.dds", 3000),
        ("textures\\actors\\dog", "dog.dds", 70_000),
        ("textures\\actors\\dog", "dog_n.dds", 250_000),
        ("textures\\actors\\dog", "dog_s.dds", 800),
        ("textures\\actors\\dog", "eyes.dds", 17),
        ("textures\\landscape", "grass01.dds", 100_000),
        ("textures\\landscape", "grass01_n.dds", 2_048),
        ("textures\\landscape", "dirt.dds", 4_321),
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
        entries.push(Entry {
            name: name.clone(),
            frame_len: frame.len() as u32,
            orig_len: data.len() as u32,
        });
        frames.insert(name.clone(), frame);
    }
    (frames, entries)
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
    let mut prev_folder: Option<u64> = None;
    let mut embedded = p.embedded.iter();
    let mut name_order_differs = false;
    let mut prev_name = String::new();
    for (hash, name, offset, files) in &p.folders {
        assert_eq!(*hash, folder_hash(name.as_bytes()), "{name}");
        assert_eq!(*offset, block + file_names_total, "{name}");
        block += name.len() as u64 + 2 + 16 * files.len() as u64;
        if let Some(h) = prev_folder {
            assert!(h < *hash, "folder hashes strictly ascend");
        }
        prev_folder = Some(*hash);
        if name.as_str() < prev_name.as_str() {
            name_order_differs = true;
        }
        prev_name = name.clone();
        let mut prev_file: Option<u64> = None;
        let mut prev_fname = String::new();
        for (fh, fname, _size, off) in files {
            assert_eq!(*fh, file_hash(fname.as_bytes()), "{fname}");
            if let Some(h) = prev_file {
                assert!(h < *fh, "file hashes strictly ascend in {name}");
            }
            prev_file = Some(*fh);
            if fname.as_str() < prev_fname.as_str() {
                name_order_differs = true;
            }
            prev_fname = fname.clone();
            assert!(*off > last_data, "data offsets ascend");
            last_data = *off;
            assert_eq!(embedded.next().unwrap(), &format!("{name}\\{fname}"));
        }
    }
    assert!(embedded.next().is_none());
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
    assert_eq!(u32at(&bytes, 12), ARCHIVE_FLAGS);
    assert_eq!(u32at(&bytes, 12), 0x107);
    assert_eq!(u32at(&bytes, 16) as usize, 3);
    assert_eq!(u32at(&bytes, 20) as usize, tally.file_count());
    assert_eq!(u32at(&bytes, 24) as usize, folder_sum);
    assert_eq!(u32at(&bytes, 28) as usize, file_sum);
    assert_eq!(
        u16::from_le_bytes([bytes[32], bytes[33]]),
        FILE_FLAGS_TEXTURES
    );
    assert_eq!(FILE_FLAGS_TEXTURES, 0x2);
    assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 0);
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
    let e = Entry {
        name: "textures\\a.dds".into(),
        frame_len: 5,
        orig_len: 9,
    };
    let mut t = Tally::default();
    t.add(e.clone()).unwrap();
    assert_eq!(t.len_with(&e), Err(NameError::Duplicate));
    assert_eq!(t.add(e), Err(NameError::Duplicate));
    assert_eq!(t.file_count(), 1);
}

#[test]
fn collision_detected() {
    assert_eq!(file_hash(b"apmplvkomzz.dds"), file_hash(b"accugnhsszz.dds"));
    assert_eq!(file_hash(b"apmplvkomzz.dds"), 0x1847_68F1_610B_FAFA);
    let e = |n: &str| Entry {
        name: n.into(),
        frame_len: 5,
        orig_len: 9,
    };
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
    let mut f = std::fs::File::open(&path).unwrap();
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
    let p = parse(&bytes);
    let mut block = 36 + 24 * nfolders as u64;
    let mut files = 0usize;
    for (hash, name, offset, recs) in &p.folders {
        assert_eq!(*hash, folder_hash(name.as_bytes()), "folder {name}");
        assert_eq!(*offset, block + file_len as u64, "offset of {name}");
        block += name.len() as u64 + 2 + 16 * recs.len() as u64;
        for (fh, fname, _, _) in recs {
            assert_eq!(*fh, file_hash(fname.as_bytes()), "file {name}\\{fname}");
            files += 1;
        }
    }
    eprintln!("{} folders, {files} files", p.folders.len());
    assert_eq!(p.folders.len(), 80);
    assert_eq!(files, 5891);
}
