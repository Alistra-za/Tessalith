//! The UI driver's cleanup and writes touch only what the driver itself wrote (file-safety plan, Task 20). The logic
//! lives in `ui_drive/owned.rs`, which the driver includes too.
#[path = "ui_drive/owned.rs"]
mod owned;

use engine::publish::sha256_hex;
use std::path::{Path, PathBuf};

/// `out` with: `01.notes.txt` (not listed), `01.png` (listed, unchanged), `02.png` (listed, then edited) and a listed
/// `..\escape.png` whose real file sits beside `out` and whose recorded hash is right. Returns the folder holding both.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let out = t.path().join("out");
    std::fs::create_dir(&out).unwrap();
    std::fs::write(t.path().join("escape.png"), b"outside").unwrap();
    std::fs::write(out.join("01.notes.txt"), b"my notes").unwrap();
    std::fs::write(out.join("01.png"), b"one").unwrap();
    std::fs::write(out.join("02.png"), b"two").unwrap();
    let listed = serde_json::json!({ "owned": [
        ["01.png", sha256_hex(b"one")],
        ["02.png", sha256_hex(b"two")],
        ["..\\escape.png", sha256_hex(b"outside")],
        ["../escape.png", sha256_hex(b"outside")],
    ]});
    std::fs::write(out.join("run.json"), listed.to_string()).unwrap();
    std::fs::write(out.join("02.png"), b"two, edited by hand").unwrap();
    (t, out)
}

fn listed(m: &owned::Manifest, name: &str) -> bool {
    m.files.iter().any(|(n, _)| n == name)
}

fn read(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap()
}

/// Catches a cleanup by name pattern (`NN.*` would take `01.notes.txt` and the edited `02.png`), one that follows a
/// listed name out of the folder, and one that ignores the recorded hash.
#[test]
fn clear_deletes_only_owned_unchanged_files() {
    let (t, out) = fixture();
    let m = owned::clear(&out);
    assert!(
        !out.join("01.png").exists(),
        "an owned, unchanged file goes"
    );
    assert_eq!(read(&out.join("02.png")), b"two, edited by hand");
    assert_eq!(read(&out.join("01.notes.txt")), b"my notes");
    assert_eq!(read(&t.path().join("escape.png")), b"outside");
    assert!(!listed(&m, "01.png"), "a removed file is no longer listed");
    assert!(listed(&m, "02.png"), "a kept file stays listed");
    assert!(!m.files.iter().any(|(n, _)| n.contains("escape")));
}

/// Catches the frame writer's plain `std::fs::write`, which truncates a kept file.
#[test]
fn write_frame_never_truncates_a_kept_file() {
    let (_t, out) = fixture();
    let mut m = owned::clear(&out);
    let e = owned::write_frame(&out, "02.png", b"new frame", &mut m).unwrap_err();
    assert!(e.contains("02.png"), "{e}");
    assert_eq!(read(&out.join("02.png")), b"two, edited by hand");
    owned::write_frame(&out, "03.png", b"three", &mut m).unwrap();
    assert_eq!(read(&out.join("03.png")), b"three");
    assert!(m.files.contains(&("03.png".into(), sha256_hex(b"three"))));
    owned::write_frame(&out, "03.png", b"three again", &mut m).unwrap();
    assert_eq!(read(&out.join("03.png")), b"three again");
    std::fs::write(out.join("03.png"), b"edited").unwrap();
    assert!(owned::write_frame(&out, "03.png", b"four", &mut m).is_err());
    assert_eq!(read(&out.join("03.png")), b"edited");
}

/// Catches the direct `fs::write` of the script copy.
#[test]
fn the_script_copy_never_truncates_an_edited_steps_file() {
    let t = tempfile::tempdir().unwrap();
    let (inp, out) = (t.path().join("in"), t.path().join("out"));
    std::fs::create_dir(&inp).unwrap();
    std::fs::create_dir(&out).unwrap();
    let script = inp.join("steps.jsonl");
    let text = "{\"op\":\"settle\",\"frames\":2}\n";
    std::fs::write(&script, text).unwrap();
    std::fs::write(out.join("steps.jsonl"), b"my own steps").unwrap();
    let mut m = owned::Manifest::default();
    let e = owned::copy_script(&out, &script, text, &mut m).unwrap_err();
    assert!(e.contains("steps.jsonl"), "{e}");
    assert_eq!(read(&out.join("steps.jsonl")), b"my own steps");
    assert!(!listed(&m, "steps.jsonl"));

    // Listed and unchanged: the copy is ours, so it is replaced.
    std::fs::write(out.join("steps.jsonl"), b"old copy").unwrap();
    m.files
        .push(("steps.jsonl".into(), sha256_hex(b"old copy")));
    owned::copy_script(&out, &script, text, &mut m).unwrap();
    assert_eq!(read(&out.join("steps.jsonl")), text.as_bytes());

    // The script is the copy itself: nothing is written.
    let before = read(&script);
    owned::copy_script(&inp, &script, text, &mut owned::Manifest::default()).unwrap();
    assert_eq!(read(&script), before);
}

/// FS-C116: `--script out/steps.jsonl --out out`. The copy is listed and unchanged, so `clear` removes it, and the
/// copy step must write it again from the text read before: the run ends with the script present and equal.
/// Catches a copy step that treats "both paths gone" as "the same file".
#[test]
fn a_script_read_from_the_out_folder_is_still_there_after_the_run() {
    let t = tempfile::tempdir().unwrap();
    let out = t.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let script = out.join("steps.jsonl");
    let text = "{\"op\":\"settle\",\"frames\":2}\n";
    std::fs::write(&script, text).unwrap();
    let listed = serde_json::json!({ "owned": [["steps.jsonl", sha256_hex(text.as_bytes())]] });
    std::fs::write(out.join("run.json"), listed.to_string()).unwrap();
    let mut m = owned::clear(&out);
    assert!(!script.exists(), "clear removed the listed, unchanged copy");
    owned::copy_script(&out, &script, text, &mut m).unwrap();
    assert_eq!(read(&script), text.as_bytes());
}

/// `run.json` is replaced only when it is the record `clear` read; a foreign or unreadable one is kept.
#[test]
fn run_json_is_replaced_only_when_it_is_the_record_that_was_read() {
    let (_t, out) = fixture();
    let mut m = owned::clear(&out);
    let body = serde_json::json!({ "owned": owned::record(&m) }).to_string();
    owned::write_frame(&out, "run.json", body.as_bytes(), &mut m).unwrap();
    assert_eq!(read(&out.join("run.json")), body.as_bytes());
    let again = owned::clear(&out);
    assert!(listed(&again, "02.png"), "the record round-trips");
    assert!(
        !body.contains("\"run.json\""),
        "a record never lists itself"
    );

    std::fs::write(out.join("run.json"), b"not json at all").unwrap();
    let mut m = owned::clear(&out);
    assert!(owned::write_frame(&out, "run.json", b"{}", &mut m).is_err());
    assert_eq!(read(&out.join("run.json")), b"not json at all");
}
