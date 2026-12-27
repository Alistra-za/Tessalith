use std::path::PathBuf;
use vfs::archive::{safe_rel, Seen, UnsafeName, Why};

fn rel(parts: &[&str]) -> PathBuf {
    parts.iter().collect()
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
