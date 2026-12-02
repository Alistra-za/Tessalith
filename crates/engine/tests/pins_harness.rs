//! The pin harness's own tests (`support/pins.rs`, a copy of bcenc's that `the_harness_is_bcenc_s_copy` keeps
//! identical; the other tests are bcenc's `tests/pins_harness.rs`, copied). Each writes its fixtures to its own temp folder and passes its
//! mode to `Pins::open_with`, so none reads `SDC_ACCEPT_PINS`. The FNV-1a 64 values are the published test vectors,
//! not values the harness computed.
#[path = "support/pins.rs"]
mod pins;

use pins::{expect, Mode, Pins};
use std::ffi::OsStr;
use std::path::Path;

/// FNV-1a 64 of "", "a" and "foobar" (the reference vectors of the FNV specification).
const FNV_EMPTY: &str = "cbf29ce484222325";
const FNV_A: &str = "af63dc4c8601ec8c";
const FNV_FOOBAR: &str = "85944171f73967e8";

/// The text of `f`'s panic; panics itself when `f` returns.
fn panic_text(f: impl FnOnce()) -> String {
    let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).expect_err("no panic");
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

/// Writes `t.json` in `dir` with one block of `bytes` under each key, in accept mode.
fn accept(dir: &Path, entries: &[(&str, &[u8])]) {
    let mut p = Pins::open_with(dir, "t", Mode::Accept);
    for (key, bytes) in entries {
        p.check(key, bytes, 1);
    }
    let want: Vec<_> = entries
        .iter()
        .map(|(k, b)| expect(*k, 1, b.len() as u64))
        .collect();
    p.finish(&want);
}

#[test]
fn pins_reject_a_changed_byte() {
    let dir = tempfile::tempdir().expect("temp dir");
    accept(dir.path(), &[("k", b"foobar")]);
    let mut p = Pins::open_with(dir.path(), "t", Mode::Check);
    p.check("k", b"foobaz", 1);
    let text = panic_text(|| p.finish(&[expect("k", 1, 6)]));
    assert!(text.contains("k"), "{text}");
    assert!(
        text.contains(FNV_FOOBAR),
        "the failure gives the pinned hash: {text}"
    );
    assert!(
        text.contains(&format!("{:016x}", pins::fnv1a64(b"foobaz"))),
        "and the observed one: {text}"
    );
}

#[test]
fn pins_reject_a_duplicate_key() {
    for mode in [Mode::Check, Mode::Accept] {
        let dir = tempfile::tempdir().expect("temp dir");
        accept(dir.path(), &[("k", b"a")]);
        let mut p = Pins::open_with(dir.path(), "t", mode);
        p.check("k", b"a", 1);
        let text = panic_text(|| p.check("k", b"a", 1));
        assert!(text.contains("twice"), "{mode:?}: {text}");
    }
}

/// A saved pin file that holds a key twice is refused when it is read, never collapsed to one of its entries (RX-C16).
#[test]
fn pins_reject_a_duplicate_key_in_the_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let e = format!("{{\"fnv\": \"{FNV_A}\", \"bytes\": 1, \"blocks\": 1}}");
    let text = format!("{{\n  \"k\": {e},\n  \"k\": {e}\n}}\n");
    std::fs::write(dir.path().join("t.json"), text).expect("pin file");
    let text = panic_text(|| {
        Pins::open_with(dir.path(), "t", Mode::Check);
    });
    assert!(text.contains("\"k\" twice"), "{text}");
}

#[test]
fn pins_reject_a_duplicate_range_completion() {
    for mode in [Mode::Check, Mode::Accept] {
        let dir = tempfile::tempdir().expect("temp dir");
        accept(dir.path(), &[("k", b"a")]);
        let mut p = Pins::open_with(dir.path(), "t", mode);
        let mut h = p.range("k");
        h.update(b"a", 1);
        p.finish_range("k", h);
        let mut again = p.range("k");
        again.update(b"a", 1);
        let text = panic_text(|| p.finish_range("k", again));
        assert!(text.contains("twice"), "{mode:?}: {text}");
    }
}

#[test]
fn pins_reject_a_missing_key() {
    let dir = tempfile::tempdir().expect("temp dir");
    accept(dir.path(), &[("a", b"a")]);
    let mut p = Pins::open_with(dir.path(), "t", Mode::Check);
    p.check("a", b"a", 1);
    p.check("b", b"a", 1);
    let text = panic_text(|| p.finish(&[expect("a", 1, 1), expect("b", 1, 1)]));
    assert!(
        text.contains("b: missing from the pin file"),
        "a key the file lacks fails and is named: {text}"
    );
}

#[test]
fn pins_reject_an_unused_key() {
    let dir = tempfile::tempdir().expect("temp dir");
    accept(dir.path(), &[("a", b"a"), ("b", b"a")]);
    let mut p = Pins::open_with(dir.path(), "t", Mode::Check);
    p.check("a", b"a", 1);
    let text = panic_text(|| p.finish(&[expect("a", 1, 1)]));
    assert!(
        text.contains("b: unused"),
        "a pinned key the run did not observe fails and is named: {text}"
    );
}

#[test]
fn pins_accept_rejects_a_short_range_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut p = Pins::open_with(dir.path(), "t", Mode::Accept);
    let (mut a, mut b) = (p.range("a"), p.range("b"));
    for i in 0..4u8 {
        a.update(&[i; 8], 1);
        // One of b's four blocks is skipped.
        if i != 2 {
            b.update(&[i; 8], 1);
        }
    }
    p.finish_range("a", a);
    p.finish_range("b", b);
    let text = panic_text(|| p.finish(&[expect("a", 4, 8), expect("b", 4, 8)]));
    assert!(
        text.contains("b: expected 4 blocks, 32 bytes; observed 3 blocks, 24 bytes"),
        "{text}"
    );
    assert!(
        !dir.path().join("t.json").exists(),
        "a rejected accept run writes nothing"
    );
}

#[test]
fn pins_accept_writes_sorted_keys() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut p = Pins::open_with(dir.path(), "t", Mode::Accept);
    p.check("b", b"a", 1);
    p.check("c", b"", 2);
    p.check("a", b"foobar", 3);
    p.finish(&[expect("c", 2, 0), expect("a", 3, 2), expect("b", 1, 1)]);
    let text = std::fs::read_to_string(dir.path().join("t.json")).expect("pin file");
    let want = format!(
        "{{\n  \"a\": {{\"fnv\": \"{FNV_FOOBAR}\", \"bytes\": 6, \"blocks\": 3}},\n  \"b\": {{\"fnv\": \"{FNV_A}\", \"bytes\": 1, \"blocks\": 1}},\n  \"c\": {{\"fnv\": \"{FNV_EMPTY}\", \"bytes\": 0, \"blocks\": 2}}\n}}\n"
    );
    assert_eq!(text, want);
}

/// The shared mode reader (`Pins::open`, the every-cut schedule and the corpus baselines all use it) refuses accept
/// mode when `CI` is set to anything non-empty, and otherwise reads `SDC_ACCEPT_PINS` as before (RX-C1).
#[test]
fn accept_mode_is_refused_under_ci() {
    for ci in ["true", "1", "false"] {
        let text = panic_text(|| {
            Mode::from_vars(Some(OsStr::new("1")), Some(OsStr::new(ci)));
        });
        assert!(text.contains("CI"), "CI={ci}: {text}");
    }
    assert_eq!(Mode::from_vars(Some(OsStr::new("1")), None), Mode::Accept);
    assert_eq!(
        Mode::from_vars(Some(OsStr::new("1")), Some(OsStr::new(""))),
        Mode::Accept
    );
    assert_eq!(Mode::from_vars(None, Some(OsStr::new("true"))), Mode::Check);
    assert_eq!(Mode::from_vars(None, None), Mode::Check);
    let text = panic_text(|| {
        Mode::from_vars(Some(OsStr::new("yes")), None);
    });
    assert!(text.contains("must be 1 or unset"), "{text}");
}

/// A non-empty `CI` that is not valid Unicode is still set: accept mode is refused (RX-C1, fix round 2).
#[test]
fn accept_mode_is_refused_under_a_non_unicode_ci() {
    #[cfg(windows)]
    let ci = {
        use std::os::windows::ffi::OsStringExt as _;
        std::ffi::OsString::from_wide(&[0xD800]) // a lone surrogate
    };
    #[cfg(unix)]
    let ci = {
        use std::os::unix::ffi::OsStrExt as _;
        OsStr::from_bytes(&[0xFF]).to_os_string()
    };
    assert!(ci.to_str().is_none(), "the fixture is not valid Unicode");
    let text = panic_text(|| {
        Mode::from_vars(Some(OsStr::new("1")), Some(&ci));
    });
    assert!(text.contains("refused when CI is set"), "{text}");
}

/// An accept run that observed no block fails and writes nothing (RX-C2).
#[test]
fn pins_reject_an_empty_accept_run() {
    let dir = tempfile::tempdir().expect("temp dir");
    let p = Pins::open_with(dir.path(), "t", Mode::Accept);
    let text = panic_text(|| p.finish(&[]));
    assert!(text.contains("no block observed"), "{text}");
    assert!(
        !dir.path().join("t.json").exists(),
        "an empty accept run writes nothing"
    );
}

/// A check run against a pin file holding no key fails, though nothing differs from it (RX-C2).
#[test]
fn pins_reject_a_check_against_an_empty_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("t.json"), "{}\n").expect("empty pin file");
    let p = Pins::open_with(dir.path(), "t", Mode::Check);
    let text = panic_text(|| p.finish(&[]));
    assert!(text.contains("no block observed"), "{text}");
}

/// The engine's harness is bcenc's, byte for byte apart from line endings, so a fix to one reaches both (RX-C5).
#[test]
fn the_harness_is_bcenc_s_copy() {
    let lf = |s: &str| s.replace("\r\n", "\n");
    assert_eq!(
        lf(include_str!("support/pins.rs")),
        lf(include_str!("../../bcenc/tests/support/pins.rs")),
        "crates/engine/tests/support/pins.rs and crates/bcenc/tests/support/pins.rs differ: change both"
    );
}

#[test]
fn range_hash_equals_check_of_the_concatenation() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut p = Pins::open_with(dir.path(), "t", Mode::Accept);
    p.check("whole", b"foobar", 2);
    let mut h = p.range("parts");
    h.update(b"fo", 1);
    h.update(b"", 0);
    h.update(b"obar", 1);
    p.finish_range("parts", h);
    p.finish(&[expect("whole", 2, 3), expect("parts", 2, 3)]);
    let text = std::fs::read_to_string(dir.path().join("t.json")).expect("pin file");
    let entry = format!("{{\"fnv\": \"{FNV_FOOBAR}\", \"bytes\": 6, \"blocks\": 2}}");
    assert_eq!(
        text,
        format!("{{\n  \"parts\": {entry},\n  \"whole\": {entry}\n}}\n")
    );
}
