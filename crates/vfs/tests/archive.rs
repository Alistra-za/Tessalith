mod common;

use common::{build, compressible, noise, Rec};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use vfs::archive::{Archive, Facts, Item, Sizes};
use vfs::bsa::Bsa;
use vfs::VfsError;

fn save(bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.bsa");
    std::fs::write(&p, bytes).unwrap();
    (dir, p)
}

fn u32at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn put(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// Byte position of file record `i` (its size field is at +8, its offset at +12), walked from the header.
fn file_record(b: &[u8], i: usize) -> usize {
    let nfolders = u32at(b, 16) as usize;
    let mut pos = 36 + 24 * nfolders;
    let mut seen = 0;
    for k in 0..nfolders {
        let count = u32at(b, 36 + 24 * k + 8) as usize;
        pos += 1 + b[pos] as usize;
        if i < seen + count {
            return pos + 16 * (i - seen);
        }
        pos += 16 * count;
        seen += count;
    }
    panic!("no record {i}");
}

fn corrupt<T: std::fmt::Debug>(r: Result<T, VfsError>, what: &str) {
    assert!(matches!(r, Err(VfsError::Corrupt(_))), "{what}: {r:?}");
}

#[test]
fn lists_stored_names_flags_and_order() {
    let recs = [
        Rec {
            folder: b"Textures\\Armor",
            file: b"Zed.DDS",
            data: b"zed texture",
            lz4: false,
        },
        Rec {
            folder: b"Meshes",
            file: b"b.nif",
            data: b"b mesh bytes, longer",
            lz4: true,
        },
        Rec {
            folder: b"Textures\\Armor",
            file: b"Iron_D.DDS",
            data: b"iron",
            lz4: false,
        },
        Rec {
            folder: b"Meshes",
            file: b"A.NIF",
            data: b"A",
            lz4: false,
        },
    ];
    let bytes = build(&recs, false, false, 0x1FF);
    let (_d, p) = save(&bytes);
    let a = Archive::open(&p).unwrap();
    assert_eq!(a.path(), p);
    assert_eq!(
        a.facts(),
        Facts {
            version: 105,
            archive_flags: 0x3,
            file_flags: 0x1FF,
            folders: 4, // one folder record per run
            files: 4,
            len: bytes.len() as u64,
        }
    );
    assert_eq!(
        a.folders(),
        ["Textures\\Armor", "Meshes", "Textures\\Armor", "Meshes"]
    );
    let item = |folder, name: &str, compressed| Item {
        folder,
        name: name.into(),
        compressed,
    };
    assert_eq!(
        a.items(),
        [
            item(0, "Zed.DDS", false),
            item(1, "b.nif", true),
            item(2, "Iron_D.DDS", false),
            item(3, "A.NIF", false),
        ]
    );
    let names: Vec<String> = (0..4).map(|i| a.stored_name(i)).collect();
    assert_eq!(
        names,
        [
            "Textures\\Armor\\Zed.DDS",
            "Meshes\\b.nif",
            "Textures\\Armor\\Iron_D.DDS",
            "Meshes\\A.NIF"
        ]
    );
    for (i, r) in recs.iter().enumerate() {
        assert_eq!(a.read(i).unwrap(), r.data, "entry {i}");
    }
    // the reader is unchanged
    let bsa = Bsa::open(&p).unwrap();
    assert_eq!(bsa.entries[0].norm, "textures/armor/zed.dds");
}

#[test]
fn non_ascii_name_decodes_windows_1252() {
    let bytes = build(
        &[Rec {
            folder: b"sound\\voice",
            file: b"caf\xE9.fuz",
            data: b"x",
            lz4: false,
        }],
        false,
        false,
        0,
    );
    let (_d, p) = save(&bytes);
    let a = Archive::open(&p).unwrap();
    assert_eq!(a.items()[0].name, "café.fuz");
    assert_eq!(a.stored_name(0), "sound\\voice\\café.fuz");
}

#[test]
fn sizes_cover_the_four_layouts() {
    let data = compressible(1000, 7);
    let mut frame = vec![];
    lz4f::compress_frame(&data, &mut frame).unwrap();
    assert!(frame.len() < 1000, "the fixture compresses");
    for embed in [false, true] {
        for lz4 in [false, true] {
            let what = format!("embed {embed}, lz4 {lz4}");
            let bytes = build(
                &[Rec {
                    folder: b"sound\\fx",
                    file: b"a.wav",
                    data: &data,
                    lz4,
                }],
                lz4,
                embed,
                0,
            );
            let (dir, p) = save(&bytes);
            let e = &Bsa::open(&p).unwrap().entries[0];
            assert_eq!(
                e.offset as usize + e.size as usize,
                bytes.len(),
                "{what}: the last entry ends at the end of the file"
            );
            let a = Archive::open(&p).unwrap();
            // the kept handle answers after the file is renamed: a reopen by path would find nothing. `File::open`
            // shares delete access on Windows, so the rename of the open file is allowed there as on Unix.
            std::fs::rename(&p, dir.path().join("moved.bsa"))
                .unwrap_or_else(|err| panic!("{what}: rename of the open archive: {err}"));
            assert!(!p.exists(), "{what}: the old path is gone");
            let want = Sizes {
                stored: if lz4 { frame.len() as u64 } else { 1000 },
                decoded: 1000,
            };
            assert_eq!(a.sizes(0).unwrap(), want, "{what}");
            assert_eq!(a.read(0).unwrap(), data, "{what}");
        }
    }
}

#[test]
fn the_per_file_bit_is_read_both_ways() {
    let x = noise(300, 1);
    let y = compressible(500, 2);
    for default in [true, false] {
        // the first file differs from the default (bit 30), the second follows it
        let bytes = build(
            &[
                Rec {
                    folder: b"meshes",
                    file: b"x.nif",
                    data: &x,
                    lz4: !default,
                },
                Rec {
                    folder: b"meshes",
                    file: b"y.nif",
                    data: &y,
                    lz4: default,
                },
            ],
            default,
            false,
            0,
        );
        let (_d, p) = save(&bytes);
        let a = Archive::open(&p).unwrap();
        let flags: Vec<bool> = a.items().iter().map(|i| i.compressed).collect();
        assert_eq!(flags, [!default, default], "default {default}");
        // two entries in one folder record: the folder index is not the entry index
        let folders: Vec<u32> = a.items().iter().map(|i| i.folder).collect();
        assert_eq!(folders, [0, 0], "default {default}");
        assert_eq!(a.folders(), ["meshes"], "default {default}");
        assert_eq!(a.read(0).unwrap(), x, "default {default}");
        assert_eq!(a.read(1).unwrap(), y, "default {default}");
        assert_eq!(a.sizes(0).unwrap().decoded, 300, "default {default}");
        assert_eq!(a.sizes(1).unwrap().decoded, 500, "default {default}");
    }
}

#[test]
fn sizes_refuses_what_does_not_fit() {
    let one = |folder: &'static [u8], data: &'static [u8], lz4: bool, embed: bool| {
        build(
            &[Rec {
                folder,
                file: b"x.nif",
                data,
                lz4,
            }],
            lz4,
            embed,
            0,
        )
    };

    // a stored file without embedded names: no read, so only the range check refuses it. The offset sits past the
    // end, then inside the file with the 6 bytes running 3 past it.
    let good = one(b"meshes", b"abcdef", false, false);
    let rec = file_record(&good, 0);
    let len = good.len() as u32;
    for off in [len + 10, len - 3] {
        let mut b = good.clone();
        put(&mut b, rec + 12, off);
        let (_d, p) = save(&b);
        corrupt(
            Archive::open(&p).unwrap().sizes(0),
            &format!("offset {off} of {len}"),
        );
    }

    // "abc\x.nif" is 9 bytes, so the name prefix needs 10 bytes of a 2-byte size field
    let mut b = one(b"abc", b"0123456789abcdef", false, true);
    let rec = file_record(&b, 0);
    assert_eq!(b[u32at(&b, rec + 12) as usize], 9);
    put(&mut b, rec + 8, 2);
    let (_d, p) = save(&b);
    corrupt(
        Archive::open(&p).unwrap().sizes(0),
        "name longer than the entry",
    );

    // an LZ4 file needs 4 bytes for its decoded length
    let mut b = one(b"meshes", b"abcdefgh", true, false);
    let rec = file_record(&b, 0);
    put(&mut b, rec + 8, 3);
    let (_d, p) = save(&b);
    corrupt(Archive::open(&p).unwrap().sizes(0), "LZ4 size field of 3");

    let (_d, p) = save(&one(b"meshes", b"abc", false, false));
    let a = Archive::open(&p).unwrap();
    corrupt(a.sizes(99), "sizes(99)");
    corrupt(a.read(99), "read(99)");
    corrupt(a.sha256(99), "sha256(99)");
}

#[test]
fn sha256_is_of_the_decoded_bytes() {
    let x = noise(700, 3);
    let y = compressible(4000, 4);
    let bytes = build(
        &[
            Rec {
                folder: b"textures",
                file: b"x.dds",
                data: &x,
                lz4: false,
            },
            Rec {
                folder: b"textures",
                file: b"y.dds",
                data: &y,
                lz4: true,
            },
        ],
        false,
        true,
        0x2,
    );
    let (_d, p) = save(&bytes);
    let a = Archive::open(&p).unwrap();
    assert_eq!(a.sha256(0).unwrap(), hex::encode(Sha256::digest(&x)));
    assert_eq!(a.sha256(1).unwrap(), hex::encode(Sha256::digest(&y)));
}

#[test]
fn open_refuses_what_bsa_open_refuses() {
    let (_d, p) = save(b"BSA");
    assert!(matches!(Archive::open(&p), Err(VfsError::NotBsa)));

    let good = build(
        &[Rec {
            folder: b"meshes",
            file: b"a.nif",
            data: b"x",
            lz4: false,
        }],
        false,
        false,
        0,
    );
    let mut b = good.clone();
    put(&mut b, 4, 104);
    let (_d, p) = save(&b);
    assert!(matches!(
        Archive::open(&p),
        Err(VfsError::UnsupportedBsaVersion(104))
    ));

    // the same refusal as the reader, word for word: no file names, and a name table cut short
    let mut no_names = good.clone();
    put(&mut no_names, 12, 0x1);
    let mut short_names = good.clone();
    put(&mut short_names, 28, 0xFFFF_FFFF);
    for b in [no_names, short_names] {
        let (_d, p) = save(&b);
        let want = Bsa::open(&p).err().expect("the reader refuses").to_string();
        let got = Archive::open(&p).err().expect("open refuses").to_string();
        assert_eq!(got, want);
    }
}

/// Every archive of the owner's MO2 instance opens; `SDC_BSA_CENSUS` (census.csv) adds per-archive entry counts.
/// `SDC_ACHERUS=<instance> SDC_BSA_CENSUS=<census.csv> cargo test --release -p vfs --test archive -- --ignored
/// --nocapture census_archives_all_open`
#[test]
#[ignore = "needs SDC_ACHERUS (the MO2 instance)"]
fn census_archives_all_open() {
    let Ok(root) = std::env::var("SDC_ACHERUS") else {
        eprintln!("skipped: SDC_ACHERUS is not set");
        return;
    };
    let root = PathBuf::from(root);
    let stock = bsas_in(&root.join("Stock Game").join("Data"));
    let mut mods = vec![];
    let mut mod_dirs: Vec<PathBuf> = std::fs::read_dir(root.join("mods"))
        .unwrap()
        .map(|d| d.unwrap().path())
        .filter(|d| d.is_dir())
        .collect();
    mod_dirs.sort();
    for d in &mod_dirs {
        mods.extend(bsas_in(d));
    }
    assert_eq!(stock.len(), 17, "stock archives");
    assert!(!mods.is_empty(), "no mod archive");
    let census = std::env::var("SDC_BSA_CENSUS")
        .ok()
        .map(|c| read_census(Path::new(&c)));
    let (mut matched, mut stock_matched, mut entries) = (0usize, 0usize, 0usize);
    let (mut lacking, mut walked) = (vec![], std::collections::HashSet::new());
    let all = stock.iter().map(|p| (p, true));
    for (path, is_stock) in all.chain(mods.iter().map(|p| (p, false))) {
        let a = Archive::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let n = a.items().len();
        entries += n;
        let (mut decoded, mut refused) = (0u64, 0usize);
        for i in 0..n {
            match a.sizes(i) {
                Ok(s) => decoded += s.decoded,
                Err(e) => {
                    assert!(!is_stock, "{}: entry {i}: {e}", path.display());
                    refused += 1;
                }
            }
        }
        let note = if refused > 0 {
            format!(" ({refused} sizes refused)")
        } else {
            String::new()
        };
        eprintln!("{} {n} {decoded}{note}", path.display());
        if let Some(c) = &census {
            let key = below(path, &root);
            let found = c.get(&key);
            walked.insert(key);
            match found {
                Some(&want) => {
                    assert_eq!(n, want, "{}: entries against the census", path.display());
                    matched += 1;
                    stock_matched += usize::from(is_stock);
                }
                None => lacking.push(path.display().to_string()),
            }
        }
    }
    eprintln!("{} archives, {entries} entries", stock.len() + mods.len());
    if let Some(c) = &census {
        eprintln!("census: {} rows, {matched} matched", c.len());
        for l in &lacking {
            eprintln!("not in the census: {l}");
        }
        // the walk takes `mods\*\*.bsa` only (where the game looks); the census also took deeper ones
        let mut deeper: Vec<&String> = c.keys().filter(|k| !walked.contains(*k)).collect();
        deeper.sort();
        for k in deeper {
            eprintln!("in the census, not walked: {k} ({} entries)", c[k]);
        }
        assert_eq!(stock_matched, 17, "stock archives found in the census");
    } else {
        eprintln!("skipped: the census comparison, SDC_BSA_CENSUS is not set");
    }
}

/// The `.bsa` files directly in `dir`, sorted.
fn bsas_in(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("bsa")))
        .collect();
    v.sort();
    v
}

/// `path` below `root`, `\`-separated: the census was taken under another root, so this is the shared key.
fn below(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap()
        .to_string_lossy()
        .replace('/', "\\")
}

/// census.csv: `nfiles` by path below the census's own root (the part before `\Stock Game\Data\`).
fn read_census(csv: &Path) -> HashMap<String, usize> {
    let text = std::fs::read_to_string(csv).unwrap();
    let mut lines = text.lines();
    let head = csv_fields(lines.next().unwrap());
    let col = |name| head.iter().position(|h| h == name).unwrap();
    let (path_col, n_col) = (col("path"), col("nfiles"));
    let rows: Vec<Vec<String>> = lines.filter(|l| !l.is_empty()).map(csv_fields).collect();
    for r in &rows {
        assert_eq!(r.len(), head.len(), "census row {r:?}");
    }
    let marker = "\\Stock Game\\Data\\";
    let root = rows
        .iter()
        .find_map(|r| r[path_col].find(marker).map(|at| &r[path_col][..at + 1]))
        .expect("a stock row in the census");
    rows.iter()
        .map(|r| {
            let rel = r[path_col].strip_prefix(root).expect("one census root");
            (rel.to_string(), r[n_col].parse().unwrap())
        })
        .collect()
}

/// The fields of one CSV line as Python's `csv` writes them: a field holding a comma or a quote is quoted, and a
/// quote inside it is doubled.
fn csv_fields(line: &str) -> Vec<String> {
    let (mut fields, mut cur, mut quoted) = (vec![], String::new(), false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => fields.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    fields.push(cur);
    fields
}

#[test]
fn census_fields_keep_a_quoted_comma() {
    assert_eq!(
        csv_fields(r#"1,"G:\Acherus\mods\Armor, Revised\A ""B"".bsa",105,,0x3"#),
        [
            "1",
            r#"G:\Acherus\mods\Armor, Revised\A "B".bsa"#,
            "105",
            "",
            "0x3"
        ]
    );
}
