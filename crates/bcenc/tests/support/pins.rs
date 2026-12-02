//! Pinned output hashes: the reference of the tests that compared `bcenc` with the vendored rgbcx. One JSON file per
//! test function, `<dir>/<test fn>.json`, read at run time (never `include_str!`), holding
//! `{"<key>": {"fnv": "<16 hex>", "bytes": <n>, "blocks": <n>}, ..}` with the keys sorted: FNV-1a 64 over the key's
//! output bytes in order, their count, and the blocks they came from. A key names every input that distinguishes its
//! case (stream, channel, mode, level, weights, radius, cut, mask), never a code path.
//!
//! The mode is `SDC_ACCEPT_PINS`: `1` accepts, unset checks, any other value panics (one that is not valid Unicode
//! too), and accept panics when `CI` is
//! set (`Mode::from_env`, also the mode of the bc3 every-cut schedule and the corpus baselines). Both modes panic at
//! once on a key observed twice, and `finish` checks the observations against the test's expected list (every key with its blocks
//! and bytes, built from the generator parameters) and fails a run that observed no block. Accept then writes the
//! file, and writes nothing on any difference;
//! check refuses a file that holds a key twice, compares every key with the file and fails on a changed hash or count,
//! a key the file lacks ("missing") and a pinned key the run did not observe ("unused"), naming each with both values.
//!
//! Two identical copies (line endings aside): `bcenc/tests/support/pins.rs` and `engine/tests/support/pins.rs`;
//! `engine/tests/pins_harness.rs` fails when they differ, so change both. Each is shared through `#[path]` by its
//! crate's test binaries and unit tests (bcenc's `coverage_pins`, the engine's `encode::test_pins`); bcenc's copy also
//! by its quality example, the engine's by `cli/tests/cli_convert.rs`.
#![allow(
    dead_code,
    reason = "shared by test binaries, unit tests and an example of bcenc, the engine and the CLI; each uses a subset and no item is dead in all"
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fold(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// FNV-1a 64 of `bytes`.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    fold(FNV_OFFSET, bytes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Check,
    Accept,
}

impl Mode {
    /// [`Mode::from_vars`] of `SDC_ACCEPT_PINS` and `CI`.
    pub fn from_env() -> Mode {
        let accept = std::env::var_os("SDC_ACCEPT_PINS");
        let ci = std::env::var_os("CI");
        Mode::from_vars(accept.as_deref(), ci.as_deref())
    }

    /// The mode of `SDC_ACCEPT_PINS` = `accept` and `CI` = `ci`: `1` is `Accept`, unset is `Check`; any other value
    /// panics (one that is not valid Unicode too), and so does `Accept` under a non-empty `CI` (any value, `false` and
    /// one that is not valid Unicode too): CI only checks pins, it never writes them. Every caller reads the mode before
    /// it opens a file, so a refused run touches none.
    pub fn from_vars(accept: Option<&std::ffi::OsStr>, ci: Option<&std::ffi::OsStr>) -> Mode {
        match accept {
            None => Mode::Check,
            Some(v) if v == std::ffi::OsStr::new("1") => match ci {
                Some(c) if !c.is_empty() => panic!(
                    "SDC_ACCEPT_PINS=1 is refused when CI is set (CI={c:?}): CI checks pins, it never accepts them"
                ),
                _ => Mode::Accept,
            },
            Some(v) => panic!("SDC_ACCEPT_PINS must be 1 or unset, got {v:?}"),
        }
    }
}

/// One key the test observes, with its block and byte counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expect {
    pub key: String,
    pub blocks: u64,
    pub bytes: u64,
}

/// [`Expect`] for `blocks` blocks of `block_bytes` bytes each.
pub fn expect(key: impl Into<String>, blocks: u64, block_bytes: u64) -> Expect {
    Expect {
        key: key.into(),
        blocks,
        bytes: blocks * block_bytes,
    }
}

/// `tests/pins/<stem>` of the crate that includes this file.
pub fn test_dir(stem: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/pins")
        .join(stem)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    fnv: u64,
    bytes: u64,
    blocks: u64,
}

impl std::fmt::Display for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "fnv {:016x}, {} bytes, {} blocks",
            self.fnv, self.bytes, self.blocks
        )
    }
}

/// A running FNV state with byte and block counts over one deterministic block range, for long or parallel runs: a
/// worker owns one and hands it back to [`Pins::finish_range`] under the key it was opened with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RangeHash {
    key: String,
    entry: Entry,
}

impl RangeHash {
    pub fn update(&mut self, bytes: &[u8], blocks: u64) {
        self.entry.fnv = fold(self.entry.fnv, bytes);
        self.entry.bytes += bytes.len() as u64;
        self.entry.blocks += blocks;
    }
}

pub struct Pins {
    file: PathBuf,
    mode: Mode,
    /// The pin file's entries in check mode.
    saved: BTreeMap<String, Entry>,
    seen: BTreeMap<String, Entry>,
}

impl Pins {
    /// `<dir>/<test>.json` in the mode [`Mode::from_env`] gives, read before the file is opened.
    pub fn open(dir: &Path, test: &str) -> Pins {
        Self::open_with(dir, test, Mode::from_env())
    }

    /// `<dir>/<test>.json` in `mode`; in check mode the file is read now and a missing one panics, naming it.
    pub fn open_with(dir: &Path, test: &str, mode: Mode) -> Pins {
        let file = dir.join(format!("{test}.json"));
        let saved = match mode {
            Mode::Accept => BTreeMap::new(),
            Mode::Check => read(&file),
        };
        Pins {
            file,
            mode,
            saved,
            seen: BTreeMap::new(),
        }
    }

    /// Records `bytes` (from `blocks` blocks) as the whole of `key`.
    pub fn check(&mut self, key: &str, bytes: &[u8], blocks: u64) {
        let entry = Entry {
            fnv: fnv1a64(bytes),
            bytes: bytes.len() as u64,
            blocks,
        };
        self.record(key, entry);
    }

    /// An empty range for `key`, to be completed with [`Pins::finish_range`].
    pub fn range(&self, key: &str) -> RangeHash {
        RangeHash {
            key: key.to_string(),
            entry: Entry {
                fnv: FNV_OFFSET,
                bytes: 0,
                blocks: 0,
            },
        }
    }

    /// Records `h` as the whole of `key`; `h` must have been opened for `key`.
    pub fn finish_range(&mut self, key: &str, h: RangeHash) {
        assert_eq!(
            h.key,
            key,
            "{}: a range opened for {:?} was finished as {key:?}",
            self.file.display(),
            h.key
        );
        self.record(key, h.entry);
    }

    fn record(&mut self, key: &str, entry: Entry) {
        if self.seen.insert(key.to_string(), entry).is_some() {
            panic!("{}: key {key:?} observed twice", self.file.display());
        }
    }

    /// Checks the observations against `expected`, then writes the file (accept) or compares it (check); panics with
    /// every difference.
    pub fn finish(self, expected: &[Expect]) {
        let mut problems = Vec::new();
        let mut want = BTreeMap::new();
        for e in expected {
            if want.insert(e.key.as_str(), (e.blocks, e.bytes)).is_some() {
                problems.push(format!("{}: expected twice", e.key));
            }
        }
        for (key, &(blocks, bytes)) in &want {
            match self.seen.get(*key) {
                None => problems.push(format!(
                    "{key}: expected {blocks} blocks, {bytes} bytes; never observed"
                )),
                Some(e) if (e.blocks, e.bytes) != (blocks, bytes) => problems.push(format!(
                    "{key}: expected {blocks} blocks, {bytes} bytes; observed {} blocks, {} bytes",
                    e.blocks, e.bytes
                )),
                Some(_) => {}
            }
        }
        for key in self.seen.keys() {
            if !want.contains_key(key.as_str()) {
                problems.push(format!("{key}: observed but not expected"));
            }
        }
        // A run that compared nothing proves nothing, in either mode.
        if self.seen.values().map(|e| e.blocks).sum::<u64>() == 0 {
            problems.push(
                "no block observed: a pinned run must observe at least one block".to_string(),
            );
        }
        match self.mode {
            Mode::Accept => {
                if !problems.is_empty() {
                    panic!(
                        "{}: not written, the observations differ from the expected list:\n  {}",
                        self.file.display(),
                        problems.join("\n  ")
                    );
                }
                write(&self.file, &self.seen);
            }
            Mode::Check => {
                for (key, e) in &self.seen {
                    match self.saved.get(key) {
                        None => problems
                            .push(format!("{key}: missing from the pin file (observed {e})")),
                        Some(s) if s != e => {
                            problems.push(format!("{key}: pinned {s}; observed {e}"))
                        }
                        Some(_) => {}
                    }
                }
                for (key, s) in &self.saved {
                    if !self.seen.contains_key(key) {
                        problems.push(format!("{key}: unused, pinned {s} but not observed"));
                    }
                }
                if !problems.is_empty() {
                    panic!(
                        "{}: the run differs from its pins (accept a deliberate change with SDC_ACCEPT_PINS=1):\n  {}",
                        self.file.display(),
                        problems.join("\n  ")
                    );
                }
            }
        }
    }
}

/// Several keyed streams at once: [`Streams::feed`] appends to a key's [`RangeHash`], opened on first use;
/// [`Streams::finish`] completes every stream and then [`Pins::finish`].
pub struct Streams {
    pins: Pins,
    open: BTreeMap<String, RangeHash>,
}

impl Streams {
    pub fn open(dir: &Path, test: &str) -> Streams {
        Streams {
            pins: Pins::open(dir, test),
            open: BTreeMap::new(),
        }
    }

    pub fn feed(&mut self, key: &str, bytes: &[u8], blocks: u64) {
        match self.open.get_mut(key) {
            Some(h) => h.update(bytes, blocks),
            None => {
                let mut h = self.pins.range(key);
                h.update(bytes, blocks);
                self.open.insert(key.to_string(), h);
            }
        }
    }

    pub fn finish(mut self, expected: &[Expect]) {
        for (key, h) in std::mem::take(&mut self.open) {
            self.pins.finish_range(&key, h);
        }
        self.pins.finish(expected);
    }
}

fn read(file: &Path) -> BTreeMap<String, Entry> {
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| {
        panic!(
            "{}: cannot read the pin file ({e}); a run with SDC_ACCEPT_PINS=1 writes it",
            file.display()
        )
    });
    let value: serde_json::Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: not JSON: {e}", file.display()));
    let Some(map) = value.as_object() else {
        panic!("{}: not a JSON object", file.display());
    };
    // `serde_json::Value` keeps one entry of a repeated key, so the keys are counted on the text.
    let mut seen = std::collections::BTreeSet::new();
    for key in top_level_keys(&text) {
        if !seen.insert(key.clone()) {
            panic!("{}: holds the key {key:?} twice", file.display());
        }
    }
    let bad = |key: &str| -> ! { panic!("{}: malformed entry {key:?}", file.display()) };
    map.iter()
        .map(|(key, v)| {
            let field = |name: &str| v.get(name).unwrap_or_else(|| bad(key));
            let fnv = field("fnv")
                .as_str()
                .filter(|s| s.len() == 16)
                .and_then(|s| u64::from_str_radix(s, 16).ok())
                .unwrap_or_else(|| bad(key));
            let count = |name: &str| field(name).as_u64().unwrap_or_else(|| bad(key));
            let entry = Entry {
                fnv,
                bytes: count("bytes"),
                blocks: count("blocks"),
            };
            (key.clone(), entry)
        })
        .collect()
}

/// The keys of the top-level object of `text`, in order, a repeated one each time. `text` is valid JSON (the caller
/// parsed it first): a string at depth 1 followed by `:` is a key.
fn top_level_keys(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let (mut depth, mut i, mut keys) = (0usize, 0usize, Vec::new());
    while i < b.len() {
        match b[i] {
            b'"' => {
                let start = i;
                i += 1;
                while b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                let mut j = i + 1;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if depth == 1 && j < b.len() && b[j] == b':' {
                    keys.push(serde_json::from_str(&text[start..=i]).expect("a JSON string"));
                }
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    keys
}

/// The pin file, keys sorted, one entry per line, LF line ends.
fn write(file: &Path, entries: &BTreeMap<String, Entry>) {
    let mut text = String::from("{\n");
    for (i, (key, e)) in entries.iter().enumerate() {
        let comma = if i + 1 < entries.len() { "," } else { "" };
        let key = serde_json::to_string(key).expect("key as JSON");
        let _ = writeln!(
            text,
            "  {key}: {{\"fnv\": \"{:016x}\", \"bytes\": {}, \"blocks\": {}}}{comma}",
            e.fnv, e.bytes, e.blocks
        );
    }
    text.push_str("}\n");
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)
            .unwrap_or_else(|e| panic!("cannot create {}: {e}", dir.display()));
    }
    std::fs::write(file, text).unwrap_or_else(|e| panic!("cannot write {}: {e}", file.display()));
}
