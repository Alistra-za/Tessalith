mod common;

use common::{build, compressible, noise, Rec};
use std::path::PathBuf;
use vfs::archive::{
    plan_extract, safe_rel, Archive, Claim, NotWritten, Scope, Seen, UnsafeName, Why,
};

fn rel(parts: &[&str]) -> PathBuf {
    parts.iter().collect()
}

fn open(recs: &[(&str, &str)]) -> (tempfile::TempDir, Archive) {
    // Payloads vary so that no two entries share bytes; the plan never reads them.
    let data: Vec<Vec<u8>> = (0..recs.len() as u64)
        .map(|i| {
            if i % 2 == 0 {
                noise(24, i)
            } else {
                compressible(24, i)
            }
        })
        .collect();
    let recs: Vec<Rec> = recs
        .iter()
        .zip(&data)
        .map(|((folder, file), data)| Rec {
            folder: folder.as_bytes(),
            file: file.as_bytes(),
            data,
            lz4: false,
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.bsa");
    std::fs::write(&p, build(&recs, false, false, 0)).unwrap();
    (dir, Archive::open(&p).unwrap())
}

fn claimed(c: &[Claim]) -> Vec<usize> {
    c.iter().map(|c| c.item).collect()
}

fn why(n: &[NotWritten], item: usize) -> &Why {
    &n.iter().find(|n| n.item == item).unwrap().why
}

#[test]
fn safe_rel_refuses_each_unsafe_form() {
    let long = "a".repeat(256);
    // each U+1F600 is two UTF-16 units: 128 of them are 256 units, 127 are 254
    let wide128 = "\u{1F600}".repeat(128);
    let wide127 = "\u{1F600}".repeat(127);
    let dev = |s: &str| UnsafeName::Device(s.to_string());
    let rows: Vec<(&str, &str, Result<PathBuf, UnsafeName>)> = vec![
        ("..\\evil", "a.nif", Err(UnsafeName::Dots)),
        ("a\\..\\b", "a.nif", Err(UnsafeName::Dots)),
        ("a\\.\\b", "a.nif", Err(UnsafeName::Dots)),
        ("C:\\x", "a.nif", Err(UnsafeName::Reserved)),
        ("\\abs", "a.nif", Err(UnsafeName::Rooted)),
        ("/abs", "a.nif", Err(UnsafeName::Rooted)),
        ("a\\\\b", "a.nif", Err(UnsafeName::Empty)),
        ("meshes", "", Err(UnsafeName::Empty)),
        ("meshes", "..\\a.nif", Err(UnsafeName::Separator)),
        ("meshes", "a/b.nif", Err(UnsafeName::Separator)),
        ("meshes", "con.nif", Err(dev("con.nif"))),
        ("aux", "a.nif", Err(dev("aux"))),
        ("meshes", "COM\u{b9}.txt", Err(dev("COM\u{b9}.txt"))),
        ("meshes", "com0.txt", Ok(rel(&["meshes", "com0.txt"]))),
        ("meshes", "x:y.dds", Err(UnsafeName::Reserved)),
        ("meshes", "a.", Err(UnsafeName::Trailing)),
        ("meshes ", "a.nif", Err(UnsafeName::Trailing)),
        ("meshes", "a\x01.nif", Err(UnsafeName::Control)),
        ("meshes", &long, Err(UnsafeName::TooLong)),
        ("meshes", "conin$.txt", Err(dev("conin$.txt"))),
        ("meshes", "CONOUT$", Err(dev("CONOUT$"))),
        ("meshes", &wide128, Err(UnsafeName::TooLong)),
        ("meshes", &wide127, Ok(rel(&["meshes", &wide127]))),
    ];
    for (folder, name, want) in rows {
        assert_eq!(safe_rel(folder, name), want, "{folder:?} {name:?}");
    }
}

#[test]
fn safe_rel_keeps_case_and_non_ascii() {
    assert_eq!(
        safe_rel("Sound\\Voice", "caf\u{e9}.fuz"),
        Ok(rel(&["Sound", "Voice", "caf\u{e9}.fuz"]))
    );
    assert_eq!(
        safe_rel("meshes/armor", "a.nif"),
        Ok(rel(&["meshes", "armor", "a.nif"]))
    );
}

#[test]
fn claims_settle_in_record_order() {
    let (_d, a) = open(&[("Textures", "A.dds"), ("textures", "a.dds")]);
    let (c, n) = plan_extract(&a, &Scope::All).unwrap();
    assert_eq!(claimed(&c), [0]);
    assert_eq!(c[0].rel, rel(&["Textures", "A.dds"]));
    assert_eq!(why(&n, 1), &Why::SamePath("Textures\\A.dds".into()));
    assert_eq!(n[0].rel, Some(rel(&["textures", "a.dds"])));

    let (_d, a) = open(&[("textures", "a.dds"), ("Textures", "A.dds")]);
    let (c, n) = plan_extract(&a, &Scope::All).unwrap();
    assert_eq!(claimed(&c), [0]);
    assert_eq!(why(&n, 1), &Why::SamePath("textures\\a.dds".into()));

    let (_d, a) = open(&[("a", "b"), ("a\\b", "c.nif")]);
    let (c, n) = plan_extract(&a, &Scope::All).unwrap();
    assert_eq!(claimed(&c), [0]);
    match why(&n, 1) {
        Why::Blocked(t) => assert!(t.contains("a\\b is a file"), "{t}"),
        w => panic!("{w:?}"),
    }

    let (_d, a) = open(&[("a\\b", "c.nif"), ("a", "b")]);
    let (c, n) = plan_extract(&a, &Scope::All).unwrap();
    assert_eq!(claimed(&c), [0]);
    match why(&n, 1) {
        Why::Blocked(t) => assert_eq!(t, "a\\b\\c.nif needs a folder where this entry is a file"),
        w => panic!("{w:?}"),
    }
}

#[test]
fn scope_takes_only_what_it_names() {
    let (_d, a) = open(&[
        ("meshes\\armor", "a.nif"),
        ("meshes\\armory", "b.nif"),
        ("Meshes\\Armor\\iron", "c.nif"),
        ("meshes", "d.nif"),
    ]);
    let (c, n) = plan_extract(&a, &Scope::Folder("MESHES/armor".into())).unwrap();
    assert_eq!(claimed(&c), [0, 2]);
    assert!(n.is_empty());

    let (c, n) = plan_extract(&a, &Scope::Items(vec![3, 1, 1])).unwrap();
    assert_eq!(
        c,
        [
            Claim {
                item: 1,
                rel: rel(&["meshes", "armory", "b.nif"])
            },
            Claim {
                item: 3,
                rel: rel(&["meshes", "d.nif"])
            }
        ]
    );
    assert_eq!(n, []);

    // Note IW1: a trailing separator names the same folder, and `armory` stays out.
    for f in ["MESHES/armor/", "meshes\\armor\\"] {
        let (c, _) = plan_extract(&a, &Scope::Folder(f.into())).unwrap();
        assert_eq!(claimed(&c), [0, 2], "{f}");
    }
    // Only separators name nothing; `""` is the GUI's "(no folder)" row and keeps the root-level entries.
    for f in ["/", "\\"] {
        let e = plan_extract(&a, &Scope::Folder(f.into())).unwrap_err();
        assert!(e.contains("no files under"), "{f}: {e}");
    }
    let (_d2, root) = open(&[("", "r.nif"), ("meshes", "d.nif")]);
    // A root entry has no safe place on disk, so it comes back as a refusal: item 0 only, never `meshes`.
    let (c, n) = plan_extract(&root, &Scope::Folder(String::new())).unwrap();
    assert!(c.is_empty());
    assert_eq!(n.iter().map(|n| n.item).collect::<Vec<_>>(), [0]);

    assert!(plan_extract(&a, &Scope::Folder("nope".into())).is_err());
    assert!(plan_extract(&a, &Scope::Items(vec![99])).is_err());
    assert!(plan_extract(&a, &Scope::Items(vec![])).is_err());
}

#[test]
fn an_unsafe_entry_does_not_claim_its_path() {
    let (_d, a) = open(&[("meshes\\..\\x", "a.nif"), ("x", "a.nif")]);
    let (c, n) = plan_extract(&a, &Scope::All).unwrap();
    assert_eq!(claimed(&c), [1]);
    assert_eq!(why(&n, 0), &Why::Unsafe(UnsafeName::Dots));
    assert_eq!(n[0].rel, None);
    assert_eq!(n[0].stored, "meshes\\..\\x\\a.nif");
}

/// Every reason and every unsafe-name text, as the GUI and the CLI print them: no code quotes in words for a modder.
#[test]
fn no_reason_text_holds_a_backtick() {
    let unsafe_names = [
        UnsafeName::Empty,
        UnsafeName::Dots,
        UnsafeName::Rooted,
        UnsafeName::Separator,
        UnsafeName::Reserved,
        UnsafeName::Control,
        UnsafeName::Trailing,
        UnsafeName::Device("CON.dds".into()),
        UnsafeName::TooLong,
    ];
    let seen = Seen {
        len: 1,
        modified: None,
    };
    let mut texts: Vec<String> = unsafe_names
        .iter()
        .flat_map(|u| [u.to_string(), Why::Unsafe(u.clone()).to_string()])
        .collect();
    for why in [
        Why::Exists(seen),
        Why::Appeared,
        Why::SamePath("a\\b".into()),
        Why::Blocked("blocked".into()),
        Why::Corrupt("corrupt".into()),
        Why::Io("io".into()),
    ] {
        texts.push(why.to_string());
    }
    for t in &texts {
        assert!(!t.contains('`'), "{t}");
    }
    assert_eq!(UnsafeName::Dots.to_string(), "a . or .. part");
    assert_eq!(
        UnsafeName::Device("CON.dds".into()).to_string(),
        "CON.dds is a Windows device name"
    );
}

#[test]
fn why_reads_the_agreed_sentences() {
    assert_eq!(
        Why::Unsafe(UnsafeName::Dots).to_string(),
        "the name in the archive is not safe to write (a . or .. part)"
    );
    assert_eq!(
        Why::SamePath("a\\b".into()).to_string(),
        "skipped, the archive holds another file with this name"
    );
    assert_eq!(
        Why::Appeared.to_string(),
        "a file appeared there during this run"
    );
    assert_eq!(Why::Io("boom".into()).to_string(), "boom");
}
