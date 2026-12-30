//! Pack: puts the `.dds` files under `textures\` of a folder into Skyrim SE BSAs (Note IK); Create: every file in a
//! sub-folder, `<name>.bsa` first (Note IL6). Discovery and the fill live here, the record in `record`, the publish
//! sequence in `publish`. The pipeline asks a `Recipe` wherever the two packers differ.
mod publish;
mod record;

use crate::archive::{
    check_exclude, exclude_key, file_flags, is_texture, rule_key, stored_by_rule, Decision,
    LeftOut, Mode, RuleHits, Seen,
};
use crate::bsa::MAX_ENTRY;
use crate::bsa_write::{
    check_name, write_archive, Body, Entry, Layout, NameError, Tally, MAX_FILES,
};
pub(crate) use publish::{file_form, new_temp};
use publish::{Dirs, RecordFile, Run, Stale, Target};
use rayon::prelude::*;
use record::{
    hash_file, look_and_hash, open_input, tuple_of, FileEntry, Look, Record, Tuple, Writer,
};
pub(crate) use record::{open_entry, Opened};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use tempfile::{NamedTempFile, TempPath};

/// CAO's SSE cap, 1.97 GiB of archive bytes (Note IK4).
pub const DEFAULT_MAX_SIZE: u64 = 2_115_271_393;
/// Data ends below 2^31: bit 31 of a file offset means "secondary archive" on read.
pub const MAX_MAX_SIZE: u64 = 2_147_483_647;
/// A blank light plugin (ESL flag on a `.esp`), so the archives named after it load (Note IK2): a TES4 record of 18
/// bytes, flags 0x200, form version 44, holding HEDR (version 1.7, 0 records, next object id 0x800).
pub const BLANK_PLUGIN: [u8; 42] = [
    b'T', b'E', b'S', b'4', 18, 0, 0, 0, 0x00, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 44, 0, 0, 0,
    b'H', b'E', b'D', b'R', 12, 0, 0x9A, 0x99, 0xD9, 0x3F, 0, 0, 0, 0, 0x00, 0x08, 0, 0,
];

/// Pack's own folder in the destination (and in an export); never read as input.
const SDC: &str = "_sdc";
/// A compress batch holds at most this many files or this much input; a larger file is a batch of its own.
const BATCH_FILES: usize = 64;
const BATCH_BYTES: u64 = 256 << 20;

pub struct PackOptions {
    pub input: PathBuf,
    pub name: String,
    pub dest: PathBuf,
    pub max_size: u64,
    pub keep_main_free: bool,
    pub loader_plugin: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Progress {
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

#[derive(Clone, Debug)]
pub struct ArchiveSummary {
    pub file_name: String,
    pub bytes: u64,
    pub files: usize,
    /// Of `files`, how many are LZ4 frames and how many are stored as they are.
    pub lz4: usize,
    pub stored: usize,
    /// The header's archive flags and file flags.
    pub archive_flags: u32,
    pub file_flags: u16,
}

/// A file left out of the archives, with its path relative to the input folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Loose {
    pub rel: PathBuf,
    pub reason: LooseReason,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum LooseReason {
    #[error("not a .dds under textures\\")]
    NotTexture,
    #[error("{0}")]
    Name(NameError),
    #[error("over 512 MiB")]
    OverReaderLimit,
    /// Create: a file directly in the input folder.
    #[error("not in a folder")]
    AtRoot,
    /// Create: an exclude rule or a picked file keeps it out.
    #[error("excluded")]
    Excluded,
}

#[derive(Clone, Debug, Default)]
pub struct PackReport {
    pub archives: Vec<ArchiveSummary>,
    pub plugins: Vec<String>,
    pub removed: Vec<String>,
    pub loose: Vec<Loose>,
    pub packed_loose_bytes: u64,
    pub packed_archive_bytes: u64,
    pub warnings: Vec<String>,
}

impl PackReport {
    /// How the archives compare with the loose files they hold; `None` when nothing was packed.
    pub fn saving_line(&self) -> Option<String> {
        let (loose, packed) = (self.packed_loose_bytes, self.packed_archive_bytes);
        if loose == 0 {
            return None;
        }
        let (diff, word) = if packed <= loose {
            (loose - packed, "smaller")
        } else {
            (packed - loose, "larger")
        };
        let pct = diff as f64 * 100.0 / loose as f64;
        Some(format!(
            "{} of textures packed into {} of archives ({pct:.0}% {word})",
            size_text(loose),
            size_text(packed)
        ))
    }
}

fn size_text(b: u64) -> String {
    const KIB: f64 = 1024.0;
    let f = b as f64;
    // 1023.95 of a unit prints as "1024.0", so it takes the next one.
    if f >= 1023.95 * KIB * KIB {
        format!("{:.2} GiB", f / (KIB * KIB * KIB))
    } else if f >= 1023.95 * KIB {
        format!("{:.1} MiB", f / (KIB * KIB))
    } else {
        format!("{:.1} KiB", f / KIB)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("{0}")]
    Usage(String),
    #[error("no packable .dds files under textures\\ in {}", input.display())]
    NothingToPack { input: PathBuf, loose: Vec<Loose> },
    #[error("{name} packs to a {packed}-byte archive, over the {cap}-byte cap")]
    TooBig { name: String, packed: u64, cap: u64 },
    #[error("{} is not a file Pack wrote (or was changed since); move or delete it, then pack again", .0.display())]
    Foreign(PathBuf),
    /// Recorded files at Pack's names that Create wrote, or may have (Note OX).
    #[error("{}: Create wrote it, or the pack record does not say that Pack did, so Pack did not replace it; move or delete it, or use another name, then pack again", paths_text(.0))]
    OtherRecipe(Vec<PathBuf>),
    #[error("{}: the pack record is not valid ({why}). Without it Tessalith no longer knows which archives here are Create's, and a Pack under an overlapping name can replace them: move the archives to another folder first, then move or delete the record and pack again", .0.display(), why = .1)]
    BadRecord(PathBuf, String),
    #[error("another Pack is writing to {}", .0.display())]
    Busy(PathBuf),
    /// Publishing had started: `written` lists what was already done, per file. Pack did not replace `path`. When Pack
    /// had moved the file at `path` aside, `kept_at` names that copy (inside `_sdc\displaced\`), which Pack keeps
    /// either way, `restored` says whether a hard link also put it back at `path`, and `not_back` why it did not.
    #[error("{} changed while Pack was publishing, so Pack did not replace it.{} {} Pack again to finish",
            path.display(),
            kept_text(kept_at.as_deref(), *restored, not_back.as_deref(), path, "Pack"),
            done_text(written))]
    PublishStopped {
        path: PathBuf,
        kept_at: Option<PathBuf>,
        restored: bool,
        not_back: Option<String>,
        written: Vec<(String, Op)>,
    },
    /// An I/O error after publishing had started at `path`. `written` lists what was already done, per file (`path`
    /// among them when its new file was installed); `kept_at` names the file Pack had moved from `path`, inside
    /// `_sdc\displaced\`.
    #[error("{}: {source}. {}{} Pack again to finish",
            path.display(),
            done_text(written),
            kept_at.as_ref().map(|k| format!(" The file Pack had moved from there is kept at {}.", k.display())).unwrap_or_default())]
    PublishFailed {
        path: PathBuf,
        kept_at: Option<PathBuf>,
        written: Vec<(String, Op)>,
        source: std::io::Error,
    },
    #[error("{name}: {msg}")]
    Compress { name: String, msg: String },
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cancelled")]
    Cancelled,
}

fn paths_text(paths: &[PathBuf]) -> String {
    let list: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    list.join(", ")
}

/// What publishing had already done to a file when it stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Pack's earlier file at the path was replaced by the new one.
    Replaced,
    /// The new file went to a path where there was none.
    Installed,
    /// A stale file of Pack's was deleted.
    Removed,
}

/// The files publishing had already done, one sentence per kind (`Already replaced: [..]. Already removed: [..].`);
/// a kind with no file is left out.
fn done_text(done: &[(String, Op)]) -> String {
    let parts: Vec<String> = [
        (Op::Replaced, "replaced"),
        (Op::Installed, "installed"),
        (Op::Removed, "removed"),
    ]
    .into_iter()
    .filter_map(|(op, word)| {
        let names: Vec<&str> = done
            .iter()
            .filter(|(_, o)| *o == op)
            .map(|(n, _)| n.as_str())
            .collect();
        (!names.is_empty()).then(|| format!("Already {word}: {names:?}."))
    })
    .collect();
    if parts.is_empty() {
        "Nothing was replaced, installed or removed yet.".into()
    } else {
        parts.join(" ")
    }
}

/// `PublishStopped`'s sentences on the moved-aside copy: where it is kept, and whether it is back at `path` (only
/// when the hard link succeeded, else why it did not). `who` is "Pack" or "Create".
fn kept_text(
    kept_at: Option<&Path>,
    restored: bool,
    not_back: Option<&str>,
    path: &Path,
    who: &str,
) -> String {
    let Some(k) = kept_at else {
        return String::new();
    };
    let back = if restored {
        format!("{who} also put it back at {}.", path.display())
    } else {
        let why = not_back.map(|w| format!(" ({w})")).unwrap_or_default();
        format!("It was not put back at {}{why}.", path.display())
    };
    format!(
        " The file {who} had moved from there is kept at {}. {back}",
        k.display()
    )
}

/// What Create packs (Note IL6): every file in a sub-folder of `input`, into `<name>.bsa` first.
#[derive(Clone)]
pub struct CreateOptions {
    pub input: PathBuf,
    pub name: String,
    pub dest: PathBuf,
    pub max_size: u64,
    pub mode: Mode,
    pub loader_plugin: bool,
    /// Exclude rules (`*.psd`, `source\**`); see `archive::excluded`.
    pub exclude: Vec<String>,
    /// Rules for files packed although an exclude rule matches them.
    pub exclude_except: Vec<String>,
    /// Files picked by hand: exact names below the input, no wildcards. Always left out.
    pub exclude_files: Vec<String>,
}

/// Why a file at one of a run's archive names is in the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForeignWhy {
    /// The record does not list it.
    NotOurs,
    /// The record lists it with other bytes.
    Changed,
    /// A link or a folder.
    NotAFile,
    /// Distinct entries share this ASCII-folded archive name.
    AmbiguousName,
    /// The record accepts its bytes.
    Recorded,
}

impl std::fmt::Display for ForeignWhy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ForeignWhy::NotOurs => "not written by Tessalith",
            ForeignWhy::Changed => "changed since Tessalith wrote it",
            ForeignWhy::Recorded => "Tessalith wrote it",
            ForeignWhy::NotAFile => "a link or a folder, not a file",
            ForeignWhy::AmbiguousName => "multiple entries have this archive name ignoring case",
        })
    }
}

/// What Create does to an archive it asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// The run writes this archive name.
    Replaced,
    /// The run may write this name or, when its input no longer needs it, remove the archive.
    ReplacedOrRemoved,
}

/// An archive name shown in a consent request or refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignFile {
    /// `Some` on a consent row; `None` on a refusal row, which Create never acts on.
    pub fate: Option<Fate>,
    pub name: String,
    pub path: PathBuf,
    /// `None` when the entry is refused without reading it.
    pub seen: Option<Seen>,
    pub why: ForeignWhy,
    /// Validated peer record filenames that claim this archive name.
    pub also_listed_by: Vec<String>,
}

#[derive(Debug)]
pub struct CreateReport {
    pub pack: PackReport,
    pub replaced: Vec<String>,
    /// The eligible files the run's rules and picks left out.
    pub left_out: LeftOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OldState {
    Replaced {
        kept_at: PathBuf,
    },
    PutBack {
        kept_at: PathBuf,
    },
    /// `why` it could not go back, when the name is not simply taken.
    KeptAside {
        kept_at: PathBuf,
        name_taken: bool,
        why: Option<String>,
    },
    InPlace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldFile {
    pub name: String,
    pub live: PathBuf,
    pub state: OldState,
    pub also_listed_by: Vec<String>,
}

impl CreateReport {
    /// "Packed <n> files: <a> on disk, <b> in the archives" ("1 file" for one) in Pack's size units; `None` when nothing was packed.
    pub fn saving_line(&self) -> Option<String> {
        let files: usize = self.pack.archives.iter().map(|a| a.files).sum();
        (files > 0).then(|| {
            format!(
                "Packed {files} {}: {} on disk, {} in the archives",
                if files == 1 { "file" } else { "files" },
                size_text(self.pack.packed_loose_bytes),
                size_text(self.pack.packed_archive_bytes)
            )
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CreateError {
    /// `warnings` are the rule warnings (`RuleHits::unmatched`); `left_out` counts as `CreateReport::left_out` does.
    #[error("{}", nothing_text(input, loose))]
    NothingToPack {
        input: PathBuf,
        loose: Vec<Loose>,
        warnings: Vec<String>,
        left_out: LeftOut,
    },
    #[error("{}", foreign_text(.0))]
    Foreign(Vec<ForeignFile>),
    #[error("{}", declined_text(.0))]
    Declined(Vec<ForeignFile>),
    #[error("{}", moved_text(cause, old, unrepaired, record_name))]
    Moved {
        #[source]
        cause: Box<CreateError>,
        old: Vec<OldFile>,
        unrepaired: Vec<String>,
        record_name: String,
    },
    /// Shared pipeline errors before Create releases its claims, including cancellation.
    #[error("{}", create_text(.0))]
    Pack(#[from] PackError),
}

/// `NothingToPack`'s text. "every eligible file ... is excluded" only when nothing else kept a file out.
fn nothing_text(input: &Path, loose: &[Loose]) -> String {
    use LooseReason::{AtRoot, Excluded, NotTexture};
    let input = input.display();
    let refused = loose
        .iter()
        .any(|l| !matches!(l.reason, Excluded | AtRoot | NotTexture));
    if !loose.iter().any(|l| l.reason == Excluded) {
        let can = if refused { " can be packed" } else { "" };
        return format!("nothing to pack: no file in a sub-folder of {input}{can}");
    }
    let or_refused = if refused { " or cannot be packed" } else { "" };
    format!(
        "nothing to pack: every eligible file in a sub-folder of {input} is excluded{or_refused}"
    )
}

/// "<n> files are in the way:", then "<path>: <why>" per file.
fn foreign_text(files: &[ForeignFile]) -> String {
    use std::fmt::Write as _;
    let mut s = if files.len() == 1 {
        "1 file is in the way:".to_owned()
    } else {
        format!("{} files are in the way:", files.len())
    };
    for f in files {
        let _ = write!(s, "\n{}: {}", f.path.display(), f.why);
    }
    s
}

fn declined_text(files: &[ForeignFile]) -> String {
    let mut text = String::from("Not written: these archives are already there:");
    for file in files {
        use std::fmt::Write as _;
        let _ = write!(text, "\n  {}: {}", file.path.display(), file.why);
        if !file.also_listed_by.is_empty() {
            let _ = write!(text, " (also listed by {})", file.also_listed_by.join(", "));
        }
    }
    text
}

const CREATE_AGAIN: &str = "Run the same create again to finish.";

fn create_text(e: &PackError) -> String {
    let text = create_pack_text(e, true);
    if matches!(
        e,
        PackError::PublishStopped { .. } | PackError::PublishFailed { .. }
    ) {
        format!("{text} {CREATE_AGAIN}")
    } else {
        text
    }
}

/// The cap a file that failed `PackError::TooBig` as `packed` bytes needs so that no slot it could land in refuses it.
/// A higher cap can send a texture to a textures archive, which embeds its name (length byte + path); `packed` already
/// holds that when the failed slot was one, so a texture's figure may be 1 + name bytes high, never low.
pub fn too_big_needs(name: &str, packed: u64) -> u64 {
    if is_texture(name) {
        packed + 1 + name.len() as u64
    } else {
        packed
    }
}

fn create_pack_text(e: &PackError, show_empty: bool) -> String {
    let done = |written: &[_]| {
        if show_empty || !written.is_empty() {
            format!(" {}", done_text(written))
        } else {
            String::new()
        }
    };
    match e {
        PackError::PublishStopped {
            path,
            kept_at,
            restored,
            not_back,
            written,
        } => format!(
            "{} changed while Create was publishing, so Create did not replace it.{}{}",
            path.display(),
            kept_text(
                kept_at.as_deref(),
                *restored,
                not_back.as_deref(),
                path,
                "Create"
            ),
            done(written),
        ),
        PackError::PublishFailed {
            path,
            kept_at,
            written,
            source,
        } => format!(
            "{}: {source}.{}{}",
            path.display(),
            done(written),
            kept_at
                .as_ref()
                .map(|k| format!(
                    " The file Create had moved from there is kept at {}.",
                    k.display()
                ))
                .unwrap_or_default(),
        ),
        PackError::TooBig { name, packed, cap } => format!(
            "{name} needs {} on its own, more than the largest archive allowed ({}). No archive was written. \
             Raise the largest archive size or leave that file out.",
            size_text(too_big_needs(name, *packed)),
            size_text(*cap),
        ),
        e => e.to_string(),
    }
}

fn moved_text(
    cause: &CreateError,
    old: &[OldFile],
    unrepaired: &[String],
    record_name: &str,
) -> String {
    use std::fmt::Write as _;
    let show_empty = old.iter().all(|f| f.state == OldState::InPlace);
    let (mut text, written) = match cause {
        CreateError::Pack(e) => (create_pack_text(e, show_empty), publish_written(e)),
        e => (e.to_string(), &[][..]),
    };
    for file in old {
        let live = file.live.display();
        match &file.state {
            OldState::Replaced { kept_at } => {
                let _ = write!(
                    text,
                    "\nThe new archive was installed at {live}, and the old archive is kept at {}.",
                    kept_at.display()
                );
            }
            OldState::PutBack { kept_at } => {
                let _ = write!(
                    text,
                    "\nThe old archive was put back at {live} and is also kept at {}.",
                    kept_at.display()
                );
            }
            OldState::KeptAside {
                kept_at,
                name_taken,
                why,
            } => {
                let reason = match why {
                    _ if *name_taken => " because the name is already taken".to_owned(),
                    Some(why) => format!(" ({why})"),
                    None => String::new(),
                };
                let _ = write!(
                    text,
                    "\nThe old archive is kept at {} and could not be put back at {live}{reason}.",
                    kept_at.display()
                );
            }
            OldState::InPlace => {
                let _ = write!(text, "\nThe old archive was left in place at {live}.");
            }
        }
    }
    if !unrepaired.is_empty() {
        let _ = write!(
            text,
            "\nArchives possibly still recorded although not installed: {}.",
            unrepaired.join(", ")
        );
    }
    let mut unrecorded_live = false;
    for file in old {
        let name = &file.name;
        if !was_installed(written, name) && !unrepaired.iter().any(|n| n.eq_ignore_ascii_case(name))
        {
            let _ = write!(text, "\n{name} is no longer recorded in {record_name}.");
            unrecorded_live |= matches!(file.state, OldState::PutBack { .. } | OldState::InPlace);
        }
        for record in &file.also_listed_by {
            let _ = write!(text, "\n{record} still lists it ({name}).");
        }
    }
    if unrecorded_live {
        text.push_str("\nA retry asks about unrecorded archives it writes.");
    }
    let _ = write!(text, "\n{CREATE_AGAIN}");
    text
}

fn io_at(path: &Path) -> impl FnOnce(io::Error) -> PackError + '_ {
    move |source| PackError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// The input folder's own name, the default archive name.
pub fn default_name(input: &Path) -> String {
    let abs = std::path::absolute(input).unwrap_or_else(|_| input.to_path_buf());
    abs.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Whether Windows reserves `name` for a device: `CON`, `PRN`, `AUX`, `NUL`, `COM1-9`, `LPT1-9`, any case, any
/// extension (the rule of the GUI's `check_file_name`; `vfs` cannot depend on the GUI).
fn is_device_name(name: &str) -> bool {
    let device = name.split('.').next().unwrap_or_default().trim_end();
    // Allocation-free: the Pack dialog checks the name each frame.
    let numbered = |p: &str| {
        device.len() == 4
            && device.as_bytes()[..3].eq_ignore_ascii_case(p.as_bytes())
            && matches!(device.as_bytes()[3], b'1'..=b'9')
    };
    ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|d| device.eq_ignore_ascii_case(d))
        || numbered("COM")
        || numbered("LPT")
}

/// shortcut: a split pack of a long name still fails: at 240 from `<name>1 - Textures.bsa`, at 239 from `<name>10`, at 238 from `<name>100`; lower it if anyone meets that.
const MAX_NAME: usize = 255 - " - Textures.bsa".len();

/// A name every archive and plugin name is built from (Notes IK2, IY1): ASCII, a valid Windows file name, never one
/// that makes `<name>1.esp` a device name, and not one ending in `.bsa`, `.ba2` or ` - Textures`.
pub fn check_pack_name(name: &str) -> Result<(), String> {
    // A control character is escaped so a rejected name cannot split the message; a backslash stays as typed.
    // Built only on the error path: a valid name allocates nothing (the Pack dialog calls this each frame).
    let err = |why: &str| {
        let mut shown = String::new();
        for c in name.chars() {
            if c.is_control() {
                shown.extend(c.escape_default());
            } else {
                shown.push(c);
            }
        }
        Err(format!("the name \"{shown}\" {why}"))
    };
    if name.is_empty() {
        return Err("the name is empty".into());
    }
    if !name.is_ascii() {
        return err("is not ASCII (archive names are matched in ASCII only)");
    }
    if name
        .chars()
        .any(|c| "<>:\"/\\|?*".contains(c) || c.is_ascii_control())
    {
        return err("contains a character Windows does not allow in names");
    }
    if name.ends_with(['.', ' ']) {
        return err("must not end in a dot or a space");
    }
    // Tessalith adds `.bsa`, ` - Textures.bsa` and `1.esp` itself (Note IY1); the name is ASCII here, so slicing is safe.
    let tail = |n: usize| name.len().checked_sub(n).map(|at| &name[at..]);
    // Windows stops a file name at 255, and the name gets " - Textures.bsa".
    if name.len() > MAX_NAME {
        return err(
            "is longer than 240 characters, too long for the files Tessalith names after it",
        );
    }
    if let Some(ext) =
        tail(4).filter(|t| t.eq_ignore_ascii_case(".bsa") || t.eq_ignore_ascii_case(".ba2"))
    {
        return err(&format!(
            "ends in \"{ext}\": leave the extension out, Tessalith adds it"
        ));
    }
    if tail(11).is_some_and(|t| t.eq_ignore_ascii_case(" - Textures")) {
        return err("ends in \" - Textures\", which Tessalith adds to the textures archive's name");
    }
    if is_device_name(name) {
        return err("is a name Windows reserves for a device");
    }
    if name.eq_ignore_ascii_case("COM") || name.eq_ignore_ascii_case("LPT") {
        return err("would make a split archive's plugin a device name (COM1, LPT1)");
    }
    Ok(())
}

/// What a number with no K, M or G after it counts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeUnit {
    Bytes,
    GiB,
}

/// Why a size text is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeError {
    Empty,
    NotANumber,
    NotPositive,
    TooBig,
    FractionalBytes,
}

impl SizeError {
    /// The CLI and Pack dialog wording: lower case, the input quoted as typed (no escaping; name errors escape control characters and leave only backslashes plain).
    pub fn message(&self, text: &str, bare: SizeUnit) -> String {
        let unit = match bare {
            SizeUnit::Bytes => "bytes",
            SizeUnit::GiB => "GiB",
        };
        match self {
            SizeError::Empty => {
                format!("\"{text}\" is empty: give {unit}, or a number with K, M or G")
            }
            SizeError::NotANumber => {
                format!("\"{text}\" is not a size: give {unit}, or a number with K, M or G")
            }
            SizeError::NotPositive => format!("\"{text}\" is not a size: it must be more than 0"),
            SizeError::TooBig => format!("\"{text}\" is over the 2 GiB limit of an archive"),
            SizeError::FractionalBytes => {
                format!("\"{text}\" is a fraction of a byte: give whole bytes, or add K, M or G")
            }
        }
    }
}

/// Reads a size: a decimal with `.` or one `,` (digits after it, at most 30), then optionally K, M or G (any case,
/// then `B` or `iB`, spaces before it allowed). A bare number is in `bare`. Integer arithmetic on every digit,
/// rounded to the nearest byte (halves up). A result above `DEFAULT_MAX_SIZE` and at most 2 GiB is
/// `DEFAULT_MAX_SIZE` (so `2G` and a Create field's `2` agree); above 2 GiB is `TooBig`. No allocation (Pack calls
/// it each frame). Note IW3.
pub fn parse_size_in(s: &str, bare: SizeUnit) -> Result<u64, SizeError> {
    let t = s.trim().as_bytes();
    let n = t.len();
    if n == 0 {
        return Err(SizeError::Empty);
    }
    let ci = |i: usize, c: u8| t[i].eq_ignore_ascii_case(&c);
    let body = if n >= 2 && ci(n - 2, b'i') && ci(n - 1, b'b') {
        n - 2
    } else if ci(n - 1, b'b') {
        n - 1
    } else {
        n
    };
    // `shift` is the unit as a power of two: K 10, M 20, G 30.
    let (end, shift, suffixed) = match body.checked_sub(1).map(|i| t[i].to_ascii_lowercase()) {
        Some(b'k') => (body - 1, 10u32, true),
        Some(b'm') => (body - 1, 20, true),
        Some(b'g') => (body - 1, 30, true),
        _ => (n, if bare == SizeUnit::GiB { 30 } else { 0 }, false),
    };
    // `end` follows an ASCII suffix or is `n`, so it is a char boundary; Unicode spaces (NBSP) before the suffix pass.
    let num = s.trim()[..end].trim_end().as_bytes();
    let (negative, num) = match num {
        [b'-', rest @ ..] => (true, rest),
        _ => (false, num),
    };
    let (int, frac, sep) = match num.iter().position(|&c| c == b'.' || c == b',') {
        Some(i) => (&num[..i], &num[i + 1..], true),
        None => (num, &num[..0], false),
    };
    let digits = |d: &[u8]| d.iter().all(u8::is_ascii_digit);
    // A trailing separator (`1.`) is no number; 30 decimals keep every sum below in a u128.
    if !digits(int)
        || !digits(frac)
        || int.len() + frac.len() == 0
        || (sep && frac.is_empty())
        || frac.len() > 30
    {
        return Err(SizeError::NotANumber);
    }
    let int = &int[int.iter().position(|&c| c != b'0').unwrap_or(int.len())..];
    let frac = &frac[..frac.iter().rposition(|&c| c != b'0').map_or(0, |i| i + 1)];
    if negative || int.is_empty() && frac.is_empty() {
        return Err(SizeError::NotPositive);
    }
    if bare == SizeUnit::Bytes && !suffixed && !frac.is_empty() {
        return Err(SizeError::FractionalBytes);
    }
    if int.len() > 12 {
        return Err(SizeError::TooBig);
    }
    let acc = |d: &[u8]| d.iter().fold(0u128, |a, &c| a * 10 + u128::from(c - b'0'));
    // frac / 10^k * 2^shift, rounded half up: both sides divided by 2^min(k, shift) so nothing overflows.
    let k = frac.len() as u32;
    let from_frac = if k == 0 {
        0
    } else {
        let m = k.min(shift);
        let num = acc(frac) << (shift - m);
        let den = 10u128.pow(k) >> m;
        (2 * num + den) / (2 * den)
    };
    match (acc(int) << shift) + from_frac {
        0 => Err(SizeError::NotPositive),
        b if b > MAX_MAX_SIZE as u128 + 1 => Err(SizeError::TooBig),
        b => Ok((b as u64).min(DEFAULT_MAX_SIZE)),
    }
}

/// Bytes, or a number with K, M or G (1024-based, any case): the CLI and Pack dialog's reading.
pub fn parse_size(s: &str) -> Result<u64, String> {
    parse_size_in(s, SizeUnit::Bytes).map_err(|e| e.message(s, SizeUnit::Bytes))
}

/// Which archive a slot is. `k == 0` is the unnumbered pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SlotId {
    pub k: usize,
    pub textures: bool,
}

/// A slot's archive file name, and the plugin that loads it when it needs one of its own (`k > 0`).
pub(crate) fn slot_names(base: &str, slot: SlotId) -> (String, Option<String>) {
    let stem = if slot.k == 0 {
        base.to_owned()
    } else {
        format!("{base}{}", slot.k)
    };
    let archive = if slot.textures {
        format!("{stem} - Textures.bsa")
    } else {
        format!("{stem}.bsa")
    };
    (archive, (slot.k > 0).then(|| format!("{stem}.esp")))
}

/// Pack's first slot, `<name> - Textures.bsa`.
const PACK_FIRST_SLOT: SlotId = SlotId {
    k: 0,
    textures: true,
};

/// Pack's slot after `open`: each `k`'s textures archive, then its main one; `keep_main_free` skips `<name>.bsa`.
fn pack_next_slot(open: SlotId, keep_main_free: bool) -> SlotId {
    match open {
        SlotId {
            k: 0,
            textures: true,
        } if keep_main_free => SlotId {
            k: 1,
            textures: true,
        },
        SlotId { k, textures: true } => SlotId { k, textures: false },
        SlotId { k, textures: false } => SlotId {
            k: k + 1,
            textures: true,
        },
    }
}

/// What differs between the two packers. Every place the pipeline branches on it: the destination check and the
/// loose-copy warning, `classify`, `fill_order`, the read (`read_capped`), `compress_one`, in `Job` the slot
/// sequence, a slot's layout and its file flags, and in `pack_impl` how a file at an output name the record does not
/// accept is handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recipe {
    /// The `.dds` files under `textures\`, LZ4 in `Layout::TEXTURES` (Note IK).
    Pack,
    /// Every file in a sub-folder, `<name>.bsa` first (Note IL6).
    Create(Mode),
}

impl Recipe {
    fn writer(self) -> Writer {
        match self {
            Recipe::Pack => Writer::Pack,
            Recipe::Create(_) => Writer::Create,
        }
    }
}

/// Create's exclude rules, exceptions and picked files, each already checked and keyed (`archive::exclude_key`), and
/// the rules as given, for the run's warnings. Empty for Pack.
#[derive(Default)]
struct Excludes {
    rules: Vec<String>,
    except: Vec<String>,
    files: HashSet<String>,
    given_rules: Vec<String>,
    given_except: Vec<String>,
}

/// One run: the fields of `PackOptions` or `CreateOptions`, and the recipe.
pub(crate) struct Job {
    input: PathBuf,
    name: String,
    dest: PathBuf,
    max_size: u64,
    keep_main_free: bool,
    loader_plugin: bool,
    recipe: Recipe,
    excludes: Excludes,
    /// Pack: the archives the caller agreed to replace although Create may have written them, each as it was shown.
    approved: Vec<(String, Seen)>,
}

impl Job {
    fn pack(o: &PackOptions) -> Job {
        Job {
            input: o.input.clone(),
            name: o.name.clone(),
            dest: o.dest.clone(),
            max_size: o.max_size,
            keep_main_free: o.keep_main_free,
            loader_plugin: o.loader_plugin,
            recipe: Recipe::Pack,
            excludes: Excludes::default(),
            approved: Vec::new(),
        }
    }

    /// Create's job; a rule or a picked name that cannot be keyed is `Usage`, before anything is touched.
    fn create(o: &CreateOptions) -> Result<Job, PackError> {
        let rules = |list: &[String]| -> Result<Vec<String>, PackError> {
            list.iter()
                .map(|r| {
                    check_exclude(r).map_err(PackError::Usage)?;
                    rule_key(r).map_err(PackError::Usage)
                })
                .collect()
        };
        let files = o
            .exclude_files
            .iter()
            .map(|f| exclude_key(f).map_err(|e| PackError::Usage(format!("the picked file {e}"))))
            .collect::<Result<_, _>>()?;
        Ok(Job {
            input: o.input.clone(),
            name: o.name.clone(),
            dest: o.dest.clone(),
            max_size: o.max_size,
            keep_main_free: false,
            loader_plugin: o.loader_plugin,
            recipe: Recipe::Create(o.mode),
            approved: Vec::new(),
            excludes: Excludes {
                rules: rules(&o.exclude)?,
                except: rules(&o.exclude_except)?,
                files,
                given_rules: o.exclude.clone(),
                given_except: o.exclude_except.clone(),
            },
        })
    }

    /// The slot a run opens first.
    fn first_slot(&self) -> SlotId {
        match self.recipe {
            Recipe::Pack => PACK_FIRST_SLOT,
            Recipe::Create(_) => SlotId {
                k: 0,
                textures: false,
            },
        }
    }

    /// The slot that opens when a file does not fit the open one. Create's: a texture that misses a main archive opens
    /// that `k`'s textures archive; any other file, or a texture that misses a textures archive, opens main `k + 1`.
    fn next_slot(&self, open: SlotId, texture: bool) -> SlotId {
        match self.recipe {
            Recipe::Pack => pack_next_slot(open, self.keep_main_free),
            Recipe::Create(_) if texture && !open.textures => SlotId {
                k: open.k,
                textures: true,
            },
            Recipe::Create(_) => SlotId {
                k: open.k + 1,
                textures: false,
            },
        }
    }

    /// A slot's layout, fixed when it opens so the size count is exact while it fills. Create's main archives never
    /// embed names; its textures archives are Pack's layout in LZ4 mode.
    fn layout(&self, slot: SlotId) -> Layout {
        match (self.recipe, slot) {
            (Recipe::Pack, _) => Layout::TEXTURES,
            (Recipe::Create(Mode::Lz4), SlotId { textures: true, .. }) => Layout::TEXTURES,
            (Recipe::Create(mode), _) => Layout {
                compressed_default: mode == Mode::Lz4,
                embed_names: false,
                file_flags: 0,
            },
        }
    }

    /// The header's file flags for the archive of a slot that is closing with `tally`.
    fn file_flags(&self, tally: &Tally) -> u16 {
        match self.recipe {
            Recipe::Pack => tally.layout().file_flags,
            Recipe::Create(_) => file_flags(tally.entries().iter().map(|e| e.name.as_str())),
        }
    }
}

mod step {
    /// A point in a run where a test can pause or stop it (`pack_with_hooks`). Public only with `fault-inject`.
    #[doc(hidden)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Step {
        /// After the walk, before any file is read.
        AfterWalk,
        /// After the provisional record.
        A,
        BeforeTarget(usize),
        AfterDisplaceTarget(usize),
        /// The new file is at the target; its displaced copy is not deleted yet.
        AfterInstallTarget(usize),
        AfterTarget(usize),
        BeforeStale(usize),
        AfterDisplaceStale(usize),
        AfterStale(usize),
        /// After the final record.
        D,
    }
}
#[cfg(feature = "fault-inject")]
pub use step::Step;
#[cfg(not(feature = "fault-inject"))]
pub(crate) use step::Step;

#[cfg(feature = "fault-inject")]
pub enum Fault {
    None,
    /// Writes `<dest>\_sdc\reached-<step>`, then `std::process::abort()` (no unwinding, no destructors).
    Abort(Step),
    Pause(Step, Box<dyn FnMut() + Send>),
}

#[cfg(feature = "fault-inject")]
pub struct TestHooks {
    pub fault: Fault,
    /// Additional directory entries backed by files elsewhere, for case-sensitive listing fixtures.
    pub extra_entries: Vec<(PathBuf, PathBuf)>,
    /// A file identity looked up at the first path is the one at the second path (`None`: the lookup fails), for
    /// fixtures of two names of one file, such as a Windows short name.
    pub identity_as: Vec<(PathBuf, Option<PathBuf>)>,
    pub max_entry: Option<usize>,
    pub max_files: Option<usize>,
    /// The first run id tried (its folder in `_sdc\displaced\` may already exist).
    pub run_id: Option<String>,
    pub hide_modified: bool,
    pub before_let_go: Option<Box<dyn FnMut() + Send>>,
    pub after_let_go: Option<Box<dyn FnMut() + Send>>,
    pub before_move: Option<Box<BeforeArchiveMove>>,
    pub after_move: Option<Box<AfterArchiveMove>>,
    pub after_publish: Option<Box<dyn FnMut() + Send>>,
    pub fail_delete: bool,
    /// `pack_approved`'s archives, for a `pack_with_hooks` run.
    pub approved: Vec<(String, Seen)>,
}

#[cfg(feature = "fault-inject")]
impl Default for TestHooks {
    fn default() -> Self {
        Self {
            fault: Fault::None,
            extra_entries: Vec::new(),
            identity_as: Vec::new(),
            max_entry: None,
            max_files: None,
            run_id: None,
            hide_modified: false,
            before_let_go: None,
            after_let_go: None,
            before_move: None,
            after_move: None,
            after_publish: None,
            fail_delete: false,
            approved: Vec::new(),
        }
    }
}

#[cfg(feature = "fault-inject")]
type BeforeArchiveMove = dyn FnMut(&str) -> bool + Send;
#[cfg(feature = "fault-inject")]
type AfterArchiveMove = dyn FnMut(&str) + Send;

#[cfg(feature = "fault-inject")]
#[derive(Default)]
struct CreateHooks {
    hide_modified: bool,
    before_let_go: Option<Box<dyn FnMut() + Send>>,
    after_let_go: Option<Box<dyn FnMut() + Send>>,
    before_move: Option<Box<BeforeArchiveMove>>,
    after_move: Option<Box<AfterArchiveMove>>,
    after_publish: Option<Box<dyn FnMut() + Send>>,
    fail_delete: bool,
}

/// Test parameters `pack` runs with: no fault, the reader's limits, a run id from the clock.
struct Hooks {
    #[cfg(feature = "fault-inject")]
    fault: Fault,
    #[cfg(feature = "fault-inject")]
    extra_entries: Vec<(PathBuf, PathBuf)>,
    lookup: record::Lookup,
    #[cfg(feature = "fault-inject")]
    create: CreateHooks,
    max_entry: usize,
    max_files: usize,
    run_id: Option<String>,
    provisional_written: bool,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            #[cfg(feature = "fault-inject")]
            fault: Fault::None,
            #[cfg(feature = "fault-inject")]
            extra_entries: Vec::new(),
            lookup: record::Lookup::default(),
            #[cfg(feature = "fault-inject")]
            create: CreateHooks::default(),
            max_entry: MAX_ENTRY,
            max_files: MAX_FILES,
            run_id: None,
            provisional_written: false,
        }
    }
}

impl Hooks {
    fn entries<'a>(
        &'a self,
        dir: &'a Path,
    ) -> io::Result<impl Iterator<Item = io::Result<PathBuf>> + 'a> {
        let entries = std::fs::read_dir(dir)?.map(|entry| entry.map(|entry| entry.path()));
        #[cfg(feature = "fault-inject")]
        let entries = entries.chain(
            self.extra_entries
                .iter()
                .filter(move |(parent, _)| parent == dir)
                .map(|(_, path)| Ok(path.clone())),
        );
        Ok(entries)
    }

    fn adjust_seen(&self, _seen: &mut Seen) {
        #[cfg(feature = "fault-inject")]
        if self.create.hide_modified {
            _seen.modified = None;
        }
    }

    fn before_let_go(&mut self) {
        #[cfg(feature = "fault-inject")]
        if let Some(hook) = &mut self.create.before_let_go {
            hook();
        }
    }

    fn after_let_go(&mut self) {
        #[cfg(feature = "fault-inject")]
        if let Some(hook) = &mut self.create.after_let_go {
            hook();
        }
    }

    fn before_move(&mut self, _name: &str) -> bool {
        #[cfg(feature = "fault-inject")]
        if let Some(hook) = &mut self.create.before_move {
            return hook(_name);
        }
        true
    }

    fn after_move(&mut self, _name: &str) {
        #[cfg(feature = "fault-inject")]
        if let Some(hook) = &mut self.create.after_move {
            hook(_name);
        }
    }

    fn after_publish(&mut self) {
        #[cfg(feature = "fault-inject")]
        if let Some(hook) = &mut self.create.after_publish {
            hook();
        }
    }

    fn delete_old(&self, held: publish::Held) -> io::Result<()> {
        #[cfg(feature = "fault-inject")]
        if self.create.fail_delete {
            return Err(io::Error::other("injected archive delete failure"));
        }
        held.delete()
    }

    /// The run reached `step`; `sdc` is `<dest>\_sdc`.
    fn at(&mut self, step: Step, sdc: &Path) {
        // The bytes alone cannot identify who installed a record that appeared during this run.
        if step == Step::A {
            self.provisional_written = true;
        }
        #[cfg(feature = "fault-inject")]
        match &mut self.fault {
            Fault::Abort(s) if *s == step => {
                let _ = std::fs::write(sdc.join(format!("reached-{step:?}")), b"");
                std::process::abort();
            }
            Fault::Pause(s, f) if *s == step => f(),
            _ => {}
        }
        #[cfg(not(feature = "fault-inject"))]
        let _ = (step, sdc);
    }
}

#[cfg(feature = "fault-inject")]
impl From<TestHooks> for Hooks {
    fn from(hooks: TestHooks) -> Hooks {
        let mut h = Hooks {
            fault: hooks.fault,
            extra_entries: hooks.extra_entries,
            lookup: record::Lookup {
                identity_as: hooks.identity_as,
            },
            create: CreateHooks {
                hide_modified: hooks.hide_modified,
                before_let_go: hooks.before_let_go,
                after_let_go: hooks.after_let_go,
                before_move: hooks.before_move,
                after_move: hooks.after_move,
                after_publish: hooks.after_publish,
                fail_delete: hooks.fail_delete,
            },
            ..Hooks::default()
        };
        if let Some(n) = hooks.max_entry {
            h.max_entry = n;
        }
        if let Some(n) = hooks.max_files {
            h.max_files = n;
        }
        h.run_id = hooks.run_id;
        h
    }
}

/// Errors from the shared pipeline and from Create's own steps: consent, recovery and an empty run.
#[derive(Debug)]
enum Stop {
    Pack(PackError),
    Create(CreateError),
}

impl From<CreateError> for Stop {
    fn from(e: CreateError) -> Self {
        Self::Create(e)
    }
}

impl From<PackError> for Stop {
    fn from(e: PackError) -> Stop {
        Stop::Pack(e)
    }
}

fn pack_result(r: Result<CreateReport, Stop>) -> Result<PackReport, PackError> {
    r.map(|r| r.pack).map_err(|s| match s {
        Stop::Pack(e) => e,
        Stop::Create(_) => unreachable!("only a Create run makes a Create error"),
    })
}

fn create_result(r: Result<CreateReport, Stop>) -> Result<CreateReport, CreateError> {
    match r {
        Ok(report) => Ok(report),
        Err(Stop::Create(e)) => Err(e),
        Err(Stop::Pack(e)) => Err(CreateError::Pack(e)),
    }
}

/// Packs `opts.input` into `opts.dest`. `cancelled` is polled between files until publishing starts; `progress` is
/// called once per file read.
pub fn pack(
    opts: &PackOptions,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(Progress),
) -> Result<PackReport, PackError> {
    pack_approved(opts, &[], cancelled, progress)
}

/// `pack` that may replace the recorded archives in `approved` although Create may have written them: the ones a
/// person agreed to replace, each with the size and date shown. One that may be Create's and differs under the lock is
/// refused again; another Pack's written in between is replaced (the window's shortcut).
pub fn pack_approved(
    opts: &PackOptions,
    approved: &[(String, Seen)],
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(Progress),
) -> Result<PackReport, PackError> {
    let mut job = Job::pack(opts);
    job.approved = approved.to_vec();
    pack_result(pack_impl(
        &job,
        cancelled,
        progress,
        None,
        &mut Hooks::default(),
    ))
}

/// `pack` with a fault and smaller reader limits, for tests.
#[cfg(feature = "fault-inject")]
#[doc(hidden)]
pub fn pack_with_hooks(
    opts: &PackOptions,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(Progress),
    hooks: TestHooks,
) -> Result<PackReport, PackError> {
    let mut job = Job::pack(opts);
    job.approved.clone_from(&hooks.approved);
    pack_result(pack_impl(
        &job,
        cancelled,
        progress,
        None,
        &mut hooks.into(),
    ))
}

/// Packs every file in a sub-folder of `opts.input` into `opts.dest`, `<name>.bsa` first (Note IL6). `cancelled` is
/// polled between files until publishing starts; `progress` is called once per file read.
/// `ask` gets up to two batches of existing archives. An empty batch never calls it.
pub fn create(
    opts: &CreateOptions,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(Progress),
    ask: &mut dyn FnMut(&[ForeignFile]) -> bool,
) -> Result<CreateReport, CreateError> {
    let job = Job::create(opts)?;
    create_result(pack_impl(
        &job,
        cancelled,
        progress,
        Some(ask),
        &mut Hooks::default(),
    ))
}

/// `create` with a fault and smaller reader limits, for tests.
#[cfg(feature = "fault-inject")]
#[doc(hidden)]
pub fn create_with_hooks(
    opts: &CreateOptions,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(Progress),
    ask: &mut dyn FnMut(&[ForeignFile]) -> bool,
    hooks: TestHooks,
) -> Result<CreateReport, CreateError> {
    let job = Job::create(opts)?;
    create_result(pack_impl(
        &job,
        cancelled,
        progress,
        Some(ask),
        &mut hooks.into(),
    ))
}

fn pack_impl(
    job: &Job,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(Progress),
    mut ask: Option<&mut Ask<'_>>,
    hooks: &mut Hooks,
) -> Result<CreateReport, Stop> {
    check_pack_name(&job.name).map_err(PackError::Usage)?;
    if !(1..=MAX_MAX_SIZE).contains(&job.max_size) {
        return Err(PackError::Usage(format!(
            "the archive size cap must be 1 to {MAX_MAX_SIZE} bytes"
        ))
        .into());
    }
    let input = match std::fs::metadata(&job.input) {
        Ok(m) if m.is_dir() => canon(&job.input).map_err(io_at(&job.input))?,
        Ok(_) => {
            return Err(PackError::Usage(format!("{} is not a folder", job.input.display())).into())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(PackError::Usage(format!("{} does not exist", job.input.display())).into())
        }
        Err(e) => return Err(io_at(&job.input)(e).into()),
    };
    if std::fs::metadata(&job.dest).is_ok_and(|m| !m.is_dir()) {
        return Err(
            PackError::Usage(format!("{} is a file, not a folder", job.dest.display())).into(),
        );
    }
    // Pack: the one texture root, used here, by the walk and by the loose-copy warning. Create: the input, which the
    // destination may be but not lie inside.
    let (input_is_textures, root) = match job.recipe {
        Recipe::Pack => {
            let named = input
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("textures"));
            let root = if named {
                input.clone()
            } else {
                input.join("textures")
            };
            (named, root)
        }
        Recipe::Create(_) => (false, input.clone()),
    };
    let dest = resolve(&job.dest).map_err(io_at(&job.dest))?;
    match job.recipe {
        Recipe::Pack if within(&dest, &root) => {
            return Err(PackError::Usage(
                "the destination is inside the textures being packed".into(),
            )
            .into());
        }
        Recipe::Create(_) if within(&dest, &root) && !same_path(&dest, &root) => {
            return Err(PackError::Usage(
                "the destination is inside the folder being packed".into(),
            )
            .into());
        }
        _ => {}
    }
    let sdc = dest.join(SDC);
    // A fresh destination has no record, so a run with nothing to pack stops before it makes a folder, `_sdc` or lock
    // (Note IY2). The result is dropped: the real walk below runs after the inventory, as ever.
    // shortcut: a first run into a new destination walks its input twice; upgrade if the walk shows in Create timings.
    if matches!(std::fs::symlink_metadata(&sdc), Err(e) if e.kind() == io::ErrorKind::NotFound) {
        let early = walk(job, &input, input_is_textures, &dest, None, hooks.max_entry)?;
        if early.files.is_empty() {
            return Err(nothing_to_pack(job.recipe, input, early));
        }
    }
    refuse_links(&sdc)?;
    std::fs::create_dir_all(&sdc).map_err(io_at(&sdc))?;
    let dirs = Dirs::new(canon(&dest).map_err(io_at(&dest))?);

    // The lock lives until this function returns; the OS drops it when a killed process ends.
    let lock_path = dirs.sdc.join("pack.lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(io_at(&lock_path))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Err(PackError::Busy(dirs.dest.clone()).into())
        }
        Err(std::fs::TryLockError::Error(e)) => return Err(io_at(&lock_path)(e).into()),
    }

    // The record's spelling of the base determines the output names.
    let record_path = dirs
        .sdc
        .join(format!("pack-{}.json", job.name.to_ascii_lowercase()));
    // A link at the record is never read through or replaced (the write re-checks).
    match std::fs::symlink_metadata(&record_path) {
        Ok(m) if is_link(&m) => {
            return Err(PackError::BadRecord(record_path, LINKED_RECORD.into()).into())
        }
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(io_at(&record_path)(e).into()),
        _ => {}
    }
    let (record, found, own_record) = match std::fs::File::open(&record_path) {
        Ok(mut file) => {
            let id = record::file_id(&file).map_err(io_at(&record_path))?;
            let mut b = Vec::new();
            file.read_to_end(&mut b).map_err(io_at(&record_path))?;
            let r = record::validate(&b, &job.name)
                .map_err(|why| PackError::BadRecord(record_path.clone(), why))?;
            (Some(r), Some(b), Some(id))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (None, None, None),
        Err(e) => return Err(io_at(&record_path)(e).into()),
    };
    let base = record
        .as_ref()
        .map_or(job.name.as_str(), |r| r.name.as_str())
        .to_owned();

    let mut archive_check = if ask.is_some() {
        Some(ArchiveCheck::start(
            &dirs,
            &base,
            record.as_ref(),
            own_record,
            hooks,
        )?)
    } else {
        None
    };

    // The walk can rule out an empty Create without requesting consent.
    let same = same_path(&dirs.dest, &input);
    let mut walk = walk(
        job,
        &input,
        input_is_textures,
        &dirs.dest,
        record.as_ref().filter(|_| same),
        hooks.max_entry,
    )?;
    if let (Some(check), Some(ask), false) = (
        &mut archive_check,
        ask.as_deref_mut(),
        walk.files.is_empty(),
    ) {
        check.ask_first(&base, ask, cancelled, hooks)?;
    }
    hooks.at(Step::AfterWalk, &dirs.sdc);
    if walk.files.is_empty() {
        return Err(nothing_to_pack(job.recipe, input, walk));
    }

    // Only earlier runs' markers can authorize cleanup before this run claims its staging names.
    for d in [&dirs.tmp, &dirs.displaced] {
        std::fs::create_dir_all(d).map_err(io_at(d))?;
    }
    refuse_links(&dirs.sdc)?;
    let runs = clear_interrupted(&dirs)?;
    let (leftovers, unknown) = leftovers(&dirs.displaced, &runs, &base)?;
    // Declared before every staged file, so it drops after them (it removes its marker and empty folder).
    let run = Run::start(&dirs, hooks.run_id.as_deref()).map_err(io_at(&dirs.displaced))?;

    // Pack can preflight every recorded file because it needs no consent for an accepted file.
    if let (Recipe::Pack, Some(r)) = (job.recipe, &record) {
        for f in r.files.iter().filter(|f| f.writer == Some(Writer::Pack)) {
            let path = dirs.dest.join(&f.file);
            if let Some(t) = hash_file(&path).map_err(io_at(&path))? {
                if !f.accepted.contains(&t) {
                    return Err(PackError::Foreign(path).into());
                }
            }
        }
        let claims = || {
            record::other_claims(
                hooks.entries(&dirs.sdc),
                own_record,
                &dirs.dest,
                hooks.lookup.clone(),
            )
        };
        refuse_read_only_ahead(&dirs.dest, &base, r, Some(&job.approved), claims)?;
    }

    refuse_links(&dirs.sdc)?;
    let first = job.first_slot();
    let mut fill = Fill {
        job,
        tmp: &dirs.tmp,
        prefix: &run.prefix,
        base: &base,
        max_files: hooks.max_files,
        slot: first,
        tally: Tally::new(job.layout(first)),
        spool: None,
        done: Vec::new(),
        packed: 0,
        packed_bytes: 0,
    };
    let mut done = Progress {
        files_total: walk.files.len(),
        bytes_total: walk.files.iter().map(|c| c.size).sum(),
        ..Progress::default()
    };
    let max_entry = hooks.max_entry;
    let mut carry = None;
    let mut i = 0;
    while i < walk.files.len() {
        if cancelled() {
            return Err(PackError::Cancelled.into());
        }
        let reads = read_batch(
            job.recipe,
            &walk.files,
            i,
            &mut carry,
            BATCH_BYTES,
            max_entry,
        )?;
        let j = i + reads.len();
        let batch = &walk.files[i..j];
        let bodies: Vec<_> = batch
            .par_iter()
            .zip(reads)
            .map(|(c, data)| compress_one(job.recipe, c, data))
            .collect();
        for (c, body) in batch.iter().zip(bodies) {
            if cancelled() {
                return Err(PackError::Cancelled.into());
            }
            match body? {
                Some((bytes, body)) => fill.push(c, &bytes, body, &mut walk.loose)?,
                None => walk.loose.push(Loose {
                    rel: c.rel.clone(),
                    reason: LooseReason::OverReaderLimit,
                }),
            }
            done.files_done += 1;
            done.bytes_done += c.size;
            progress(done);
        }
        i = j;
    }
    if !fill.tally.is_empty() {
        fill.close()?;
    }

    if fill.packed == 0 {
        return Err(nothing_to_pack(job.recipe, input, walk));
    }
    let packed_bytes = fill.packed_bytes;
    let mut archives = fill.done;
    let mut plugins: Vec<String> = Vec::new();
    if job.loader_plugin {
        plugins.push(format!("{base}.esp"));
    }
    for a in &archives {
        if let (_, Some(p)) = slot_names(&base, a.slot) {
            if !plugins.contains(&p) {
                plugins.push(p);
            }
        }
    }
    // A slot the record already lists keeps the record's exact spelling of its file.
    let recorded = |n: &str| record.as_ref().and_then(|r| r.get(n));
    let spelled = |n: &mut String| {
        if let Some(f) = recorded(n) {
            n.clone_from(&f.file);
        }
    };
    archives.iter_mut().for_each(|a| spelled(&mut a.name));
    plugins.iter_mut().for_each(spelled);
    let record_name = record_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(n) = archives
        .iter()
        .map(|a| &a.name)
        .chain(&plugins)
        .chain([&record_name])
        .find(|n| is_device_name(n))
    {
        return Err(
            PackError::Usage(format!("{n} is a name Windows reserves for a device")).into(),
        );
    }
    // A user's plugin may already load these archives, so preserve it without asking.
    let mut looked: Vec<Option<Tuple>> = Vec::new();
    let mut kept: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    if let Recipe::Create(_) = job.recipe {
        let accepts =
            |name: &str, t: &Tuple| recorded(name).is_some_and(|f| f.accepted.contains(t));
        // The plugin that loads a slot's archives: `<base>.esp` for `k == 0`, `<base><k>.esp` above.
        let loader = |slot: SlotId| slot_names(&base, slot).1.unwrap_or(format!("{base}.esp"));
        let mut written = Vec::with_capacity(plugins.len());
        for p in plugins {
            let path = dirs.dest.join(&p);
            match look_and_hash(&path).map_err(io_at(&path))? {
                Look::Nothing => looked.push(None),
                Look::File(t) if accepts(&p, &t) => looked.push(Some(t)),
                Look::File(..) | Look::LinkOrFolder => {
                    let loads: Vec<&str> = archives
                        .iter()
                        .filter(|a| loader(a.slot).eq_ignore_ascii_case(&p))
                        .map(|a| a.name.as_str())
                        .collect();
                    notes.push(format!(
                        "{p} is already there and was kept; it has to load {}",
                        loads.join(", ")
                    ));
                    kept.push(p);
                    continue;
                }
            }
            written.push(p);
        }
        plugins = written;
    }
    let summary: Vec<ArchiveSummary> = archives
        .iter()
        .map(|a| ArchiveSummary {
            file_name: a.name.clone(),
            bytes: a.tuple.size,
            files: a.lz4 + a.stored,
            lz4: a.lz4,
            stored: a.stored,
            archive_flags: a.archive_flags,
            file_flags: a.file_flags,
        })
        .collect();
    let mut staged: Vec<(String, TempPath, Tuple)> = archives
        .into_iter()
        .map(|a| (a.name, a.temp, a.tuple))
        .collect();
    let plugin_tuple = tuple_of(&BLANK_PLUGIN);
    for p in &plugins {
        let mut t = publish::new_temp(&dirs.tmp, &run.prefix).map_err(io_at(&dirs.tmp))?;
        t.write_all(&BLANK_PLUGIN).map_err(io_at(t.path()))?;
        t.as_file().sync_all().map_err(io_at(t.path()))?;
        staged.push((p.clone(), t.into_temp_path(), plugin_tuple.clone()));
    }
    let mut looked = looked.into_iter();
    let mut targets = Vec::with_capacity(staged.len());
    let me = job.recipe.writer();
    let mut others = Vec::new();
    // Pack reads the peers once, for the archives it writes and for its stale files.
    let pack_claims = (job.recipe == Recipe::Pack).then(|| {
        record::other_claims(
            hooks.entries(&dirs.sdc),
            own_record,
            &dirs.dest,
            hooks.lookup.clone(),
        )
    });
    for (name, temp, new) in staged {
        let path = dirs.dest.join(&name);
        let matched = match job.recipe {
            Recipe::Pack => match hash_file(&path).map_err(io_at(&path))? {
                None => None,
                Some(t) if recorded(&name).is_some_and(|f| f.accepted.contains(&t)) => Some(t),
                Some(_) => return Err(PackError::Foreign(path).into()),
            },
            Recipe::Create(_) if is_archive(&name) => None,
            Recipe::Create(_) => looked.next().flatten(),
        };
        let mut writer = recorded(&name).and_then(|f| writer_of(f, || matched.clone()));
        // Where Pack's own record lists the very bytes it is about to write, replacing them costs no one a file, so no
        // peer is asked (Note QE1).
        let same_again = writer == Some(me) && matched.as_ref() == Some(&new);
        // Another base can write this name too (`X1` and `X`'s second archive), with the same bytes.
        // shortcut: a second name of another base's archive (a hard link, an 8.3 name) is not followed here, only for
        // stale files; ask the identity lookup here too if such a folder is met.
        if let (Some(claims), Some(t), true, false) =
            (&pack_claims, &matched, is_archive(&name), same_again)
        {
            match claims.peer_writer(&name, || Some(t.clone())) {
                Some(Some(Writer::Create)) => writer = Some(Writer::Create),
                Some(None) if writer == Some(me) => writer = None,
                _ => {}
            }
        }
        let shared = matched.is_some() && writer != Some(me);
        // Create asks about every archive it replaces; Pack has no question, so it refuses (Note OX).
        if shared
            && job.recipe == Recipe::Pack
            && is_archive(&name)
            && !is_approved(&job.approved, &name, &path)
        {
            if writer.is_none() && textures_only(&path) {
                notes.push(format!(
                    "{name} was replaced; the pack record does not say whether Pack or Create wrote it"
                ));
            } else {
                others.push(path);
            }
        }
        targets.push(Target {
            name,
            temp,
            new,
            matched,
            shared,
            was: writer.filter(|_| shared),
        });
    }
    if !others.is_empty() {
        return Err(PackError::OtherRecipe(others).into());
    }
    // Recorded files that this run neither writes nor may remove stay recorded while they are there (Note OX).
    let mut carried: Vec<FileEntry> = Vec::new();
    for f in record.iter().flat_map(|r| &r.files) {
        if f.writer == Some(me)
            || targets.iter().any(|t| t.name.eq_ignore_ascii_case(&f.file))
            || is_gone(&dirs.dest.join(&f.file))
        {
            continue;
        }
        // A plugin Create found changed has its own note already.
        if kept.iter().any(|k| k.eq_ignore_ascii_case(&f.file)) {
            carried.push(f.clone());
            continue;
        }
        notes.push(match f.writer {
            None => format!(
                "{} was kept: the pack record does not say whether Pack or Create wrote it",
                f.file
            ),
            // Not "wrote it": the file is not read here, and may have changed since.
            Some(Writer::Pack) => {
                format!("{} was kept: the pack record lists it as Pack's", f.file)
            }
            Some(Writer::Create) => {
                format!("{} was kept: the pack record lists it as Create's", f.file)
            }
        });
        carried.push(f.clone());
    }
    // Create moves the approved archives before publish can remove stale plugins, so an interruption
    // can leave a stale loader live after its archives have moved aside.
    let mut stale_files: Vec<&record::FileEntry> = record
        .iter()
        .flat_map(|r| &r.files)
        .filter(|f| f.writer == Some(me))
        .filter(|f| !targets.iter().any(|t| t.name.eq_ignore_ascii_case(&f.file)))
        .filter(|f| !kept.iter().any(|k| k.eq_ignore_ascii_case(&f.file)))
        .filter(|f| archive_check.is_none() || !is_archive(&f.file))
        .collect();
    if !stale_files.is_empty() {
        // Drop overlapping claims before even looking at those paths, so publication cannot move or claim them.
        let claims = archive_check
            .as_ref()
            .map(|c| &c.claims)
            .or(pack_claims.as_ref())
            .expect("Create has its check, Pack its scan");
        // These names are looked at and removed at this spelling, so protection compares it.
        stale_files.retain(|f| {
            let Some(kept) = claims.protect(&f.file) else {
                return true;
            };
            // Create says why a live stale loader stays (Note IQ11); Pack's report is unchanged.
            let live = std::fs::symlink_metadata(dirs.dest.join(&f.file))
                .map_or_else(|e| e.kind() != io::ErrorKind::NotFound, |_| true);
            if archive_check.is_some() && live {
                notes.push(kept_live(&f.file, &kept));
            }
            false
        });
    }
    stale_files.sort_by_key(|f| !f.file.to_ascii_lowercase().ends_with(".esp"));
    let mut stale = Vec::with_capacity(stale_files.len());
    for f in stale_files {
        let path = dirs.dest.join(&f.file);
        let (keep, present) = match job.recipe {
            Recipe::Pack => match hash_file(&path).map_err(io_at(&path))? {
                None => (f.accepted.clone(), false),
                Some(t) if f.accepted.contains(&t) => (vec![t], true),
                Some(_) => return Err(PackError::Foreign(path).into()),
            },
            // A changed one is kept, and the next record no longer lists it.
            Recipe::Create(_) => match look_and_hash(&path).map_err(io_at(&path))? {
                Look::Nothing => (f.accepted.clone(), false),
                Look::File(t) if f.accepted.contains(&t) => (vec![t], true),
                Look::File(..) | Look::LinkOrFolder => {
                    notes.push(format!(
                        "{} is no longer written and was changed by something else; it was kept",
                        f.file
                    ));
                    continue;
                }
            },
        };
        stale.push(Stale {
            name: f.file.clone(),
            keep,
            present,
        });
    }
    // Create's names go into its first record, before a file moves, and stay: an entry it lets go of, or one a failed
    // run drops, would otherwise leave another base name no word of who wrote the file (Note OX5).
    let mut created = record.as_ref().map_or_else(Vec::new, |r| r.created.clone());
    if me == Writer::Create {
        let listed = record.iter().flat_map(|r| &r.files);
        created.extend(
            listed
                .filter(|f| f.writer != Some(Writer::Pack))
                .map(|f| &f.file)
                .chain(targets.iter().map(|t| &t.name))
                .filter(|n| is_archive(n))
                .cloned(),
        );
    }
    let mut record_file = RecordFile {
        path: record_path,
        found,
        by: me,
        carried: Vec::new(),
        created,
    };
    let published = if let (Some(check), Some(ask)) = (&archive_check, ask) {
        let names: Vec<_> = summary.iter().map(|a| a.file_name.clone()).collect();
        let held = check.check(&names, ask, cancelled, hooks, &mut notes)?;
        // What the run writes, and every held archive, which moves aside at the spelling it has there.
        let taken: Vec<&str> = targets
            .iter()
            .map(|t| t.name.as_str())
            .chain(held.iter().map(|h| h.row.name.as_str()))
            .collect();
        keep_needed_plugins(
            &dirs.dest,
            hooks,
            record.as_ref(),
            &taken,
            &mut stale,
            &mut carried,
            &mut notes,
        )?;
        refuse_unmovable(&dirs.dest, &targets, &stale)?;
        let recorded: Vec<String> = names
            .iter()
            .chain(&plugins)
            .chain(carried.iter().map(|f| &f.file))
            .cloned()
            .collect();
        record_file.carried = carried;
        let published = CreatePublish {
            dirs: &dirs,
            run: &run,
            base: &base,
            record: record_file,
        }
        .replace(record.as_ref(), held, targets, stale, hooks, &mut notes)?;
        check.warn_after_success(&recorded, hooks, &mut notes);
        published
    } else {
        if cancelled() {
            return Err(PackError::Cancelled.into());
        }
        let taken: Vec<String> = targets
            .iter()
            .map(|t| t.name.clone())
            .chain(
                stale
                    .iter()
                    .filter(|s| s.present && is_archive(&s.name))
                    .map(|s| s.name.clone()),
            )
            .collect();
        let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
        keep_needed_plugins(
            &dirs.dest,
            hooks,
            record.as_ref(),
            &taken,
            &mut stale,
            &mut carried,
            &mut notes,
        )?;
        refuse_unmovable(&dirs.dest, &targets, &stale)?;
        record_file.carried = carried;
        // shortcut: Pack can omit unrecorded names without scanning for warnings. Upgrade its report
        // if Pack needs to tell users about unrecorded archives it left live.
        Published {
            removed: publish::publish(&dirs, &run, &base, targets, stale, &record_file, hooks)?,
            ..Published::default()
        }
    };

    // Rule warnings lead: the person acts on them before rerunning. Pack has none.
    let mut warnings = walk
        .hits
        .as_ref()
        .map_or_else(Vec::new, RuleHits::unmatched);
    for (folder, names) in &leftovers {
        warnings.push(format!(
            "kept by an interrupted Pack in {}: {}; check them before deleting",
            folder.display(),
            names.join(", ")
        ));
    }
    if !unknown.is_empty() {
        let list: Vec<String> = unknown.iter().map(|p| p.display().to_string()).collect();
        warnings.push(format!(
            "in {}, not Pack's, so Pack left them alone: {}",
            dirs.displaced.display(),
            list.join(", ")
        ));
    }
    let has_plugin = |dir: &Path| {
        ["esp", "esm", "esl"]
            .iter()
            .any(|e| dir.join(format!("{base}.{e}")).is_file())
    };
    if !job.loader_plugin && !has_plugin(&input) && !has_plugin(&dirs.dest) {
        warnings.push(match job.recipe {
            Recipe::Create(_) => format!("The game loads these archives only if a plugin named {base}.esp (or .esm, .esl) is active."),
            Recipe::Pack => format!("these archives load only beside a plugin named {base}.esp, .esm or .esl"),
        });
    }
    // Loose files win over archives beside the folder that holds `textures\`, which may be above the input.
    let above = matches!(job.recipe, Recipe::Pack)
        && input_is_textures
        && input.parent().is_some_and(|p| same_path(&dirs.dest, p));
    if same || above {
        let mut warning = format!(
            "the loose copies of packed files in {} override the archives in game. Remove only those copies from the upload.",
            root.display()
        );
        if matches!(job.recipe, Recipe::Create(_)) {
            warning.push_str(" Ship files you picked to exclude, files excluded by rules, and unpackable files loose.");
        }
        warnings.push(warning);
    }
    warnings.extend(notes);
    drop(run);
    drop(lock);
    Ok(CreateReport {
        pack: PackReport {
            packed_archive_bytes: summary.iter().map(|a| a.bytes).sum(),
            archives: summary,
            plugins,
            removed: published.removed,
            loose: walk.loose,
            packed_loose_bytes: packed_bytes,
            warnings,
        },
        replaced: published.replaced,
        left_out: walk.left_out,
    })
}

/// The empty-run error: Pack's as it always was; Create's with the rule warnings and the left-out counts.
fn nothing_to_pack(recipe: Recipe, input: PathBuf, walk: Walk) -> Stop {
    match recipe {
        Recipe::Pack => PackError::NothingToPack {
            input,
            loose: walk.loose,
        }
        .into(),
        Recipe::Create(_) => CreateError::NothingToPack {
            input,
            loose: walk.loose,
            warnings: walk
                .hits
                .as_ref()
                .map_or_else(Vec::new, RuleHits::unmatched),
            left_out: walk.left_out,
        }
        .into(),
    }
}

/// Whether the file at `path` has the size and date `seen` (shortcut: as Create's consent, an edit that keeps both is
/// covered; upgrade to a content identity if users need to distinguish those edits).
fn is_still(path: &Path, seen: &Seen) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.len() == seen.len && m.modified().ok() == seen.modified)
}

fn is_gone(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

/// Whether the archive at `path` can be read and holds nothing but `.dds` files under `textures\`, as Pack writes.
/// The names are the stored ones: `Bsa`'s are trimmed, and ` textures\a.dds` is no file of Pack's.
fn textures_only(path: &Path) -> bool {
    crate::bsa::open_with_raw(path).is_ok_and(|(_, raw)| {
        raw.names.iter().zip(&raw.folder_of).all(|(file, &folder)| {
            let stored = [&raw.folders[folder as usize][..], b"\\", file].concat();
            String::from_utf8(stored).is_ok_and(|mut name| {
                name.make_ascii_lowercase();
                is_pack_input(Path::new(&name), &name) && check_name(&name).is_ok()
            })
        })
    })
}

/// Refuses, before anything is compressed or asked, a read-only archive Pack is sure to replace or remove: the first
/// textures archive, which every run writes, and any that Pack wrote and no other record keeps. A run passes what it
/// may replace unasked (`approved`): an archive it would refuse for its writer is left to that refusal.
fn refuse_read_only_ahead<C: std::borrow::Borrow<record::OtherClaims>>(
    dest: &Path,
    base: &str,
    record: &Record,
    approved: Option<&[(String, Seen)]>,
    claims: impl FnOnce() -> C,
) -> Result<(), PackError> {
    let locked: Vec<&FileEntry> = record
        .files
        .iter()
        .filter(|f| is_archive(&f.file))
        .filter(|f| refuse_read_only(&dest.join(&f.file)).is_err())
        .collect();
    if locked.is_empty() {
        return Ok(());
    }
    let claims = claims();
    let first = slot_names(base, PACK_FIRST_SLOT).0;
    for f in locked {
        let path = dest.join(&f.file);
        let refused_for_its_writer = approved.is_some_and(|approved| {
            !is_approved(approved, &f.file, &path) && written_by(dest, f, claims.borrow()).1
        });
        if refused_for_its_writer {
            continue;
        }
        if f.file.eq_ignore_ascii_case(&first)
            || (f.writer == Some(Writer::Pack) && claims.borrow().protect(&f.file).is_none())
        {
            refuse_read_only(&path)?;
        }
    }
    Ok(())
}

/// A read-only file can be moved aside but not deleted, and one another program holds can't be moved or checked: either
/// would stop publishing part way. Looks at what the run will replace or remove; nothing has changed yet.
fn refuse_unmovable(dest: &Path, targets: &[Target], stale: &[Stale]) -> Result<(), PackError> {
    let replaced = targets
        .iter()
        .filter(|t| t.matched.is_some())
        .map(|t| &t.name);
    let removed = stale.iter().filter(|s| s.present).map(|s| &s.name);
    for name in replaced.chain(removed) {
        let path = dest.join(name);
        refuse_read_only(&path)?;
        // Opened as publishing will, and let go at once.
        match publish::hold(&path).map_err(io_at(&path))? {
            publish::Hold::InUse => {
                let why = io::Error::other("the file is open in another program");
                return Err(io_at(&path)(why));
            }
            publish::Hold::NotAFile => {
                return Err(PackError::Usage(format!(
                    "{} is a link or a folder, not a file; move it away first",
                    path.display()
                )));
            }
            publish::Hold::File { .. } | publish::Hold::Missing => {}
        }
    }
    Ok(())
}

/// A loader plugin stays while an archive it loads stays and this run does not write it, whoever wrote either. The
/// archive is looked for in the folder's listing: in a case-sensitive folder it may stay under other capitals.
fn keep_needed_plugins(
    dest: &Path,
    hooks: &Hooks,
    record: Option<&Record>,
    taken: &[&str],
    stale: &mut Vec<Stale>,
    carried: &mut Vec<FileEntry>,
    notes: &mut Vec<String>,
) -> Result<(), PackError> {
    // Only a stale plugin needs the listing, which a destination may refuse.
    if !stale
        .iter()
        .any(|s| s.present && s.name.to_ascii_lowercase().ends_with(".esp"))
    {
        return Ok(());
    }
    let mut names = Vec::new();
    for entry in hooks.entries(dest).map_err(io_at(dest))? {
        let path = entry.map_err(io_at(dest))?;
        if let Some(n) = path.file_name().and_then(|n| n.to_str()) {
            names.push(n.to_owned());
        }
    }
    // Whether the run takes the entry `name` by writing or removing `file`: that very spelling, or, where the folder
    // doesn't tell case apart, the one entry that spelling opens.
    let takes = |file: &str, name: &str| {
        file == name
            || file.eq_ignore_ascii_case(name)
                && !names.iter().any(|n| n == file)
                && !is_gone(&dest.join(file))
    };
    stale.retain(|s| {
        let Some(stem) = s
            .name
            .to_ascii_lowercase()
            .strip_suffix(".esp")
            .map(str::len)
        else {
            return true;
        };
        let stem = &s.name[..stem];
        let loads = [format!("{stem}.bsa"), format!("{stem} - Textures.bsa")];
        let needs = names.iter().find(|name| {
            loads.iter().any(|a| name.eq_ignore_ascii_case(a))
                && !taken.iter().any(|t| takes(t, name))
        });
        let (true, Some(archive)) = (s.present, needs) else {
            return true;
        };
        notes.push(format!(
            "{} is no longer written and was kept ({archive} needs it)",
            s.name
        ));
        carried.extend(record.and_then(|r| r.get(&s.name)).cloned());
        false
    });
    Ok(())
}

/// Who wrote a listed file, by its own record: a stopped replacement leaves the old file still its first writer's.
/// `on_disk` is asked only then.
fn writer_of(f: &FileEntry, on_disk: impl FnOnce() -> Option<Tuple>) -> Option<Writer> {
    f.writer.or_else(|| {
        f.before
            .filter(|_| on_disk().as_ref() == f.accepted.first())
    })
}

type Ask<'a> = dyn FnMut(&[ForeignFile]) -> bool + 'a;

fn is_archive(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("bsa"))
}

fn archive_inventory(
    dest: &Path,
    base: &str,
    hooks: &Hooks,
) -> Result<Vec<(PathBuf, bool)>, PackError> {
    let mut inventory = Vec::new();
    for entry in hooks.entries(dest).map_err(io_at(dest))? {
        let path = entry.map_err(io_at(dest))?;
        if !path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| is_archive(n) && record::owned(base, n))
        {
            continue;
        }
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io_at(&path)(e)),
        };
        inventory.push((path, meta.is_file() && !is_link(&meta)));
    }
    Ok(inventory)
}

type ArchiveInventory = HashMap<String, Vec<(PathBuf, bool)>>;

fn folded_inventory(dest: &Path, base: &str, hooks: &Hooks) -> Result<ArchiveInventory, PackError> {
    let mut inventory = ArchiveInventory::new();
    for (path, regular) in archive_inventory(dest, base, hooks)? {
        inventory
            .entry(archive_name(&path).to_ascii_lowercase())
            .or_default()
            .push((path, regular));
    }
    Ok(inventory)
}

struct ArchiveCheck<'a> {
    dirs: &'a Dirs,
    base: &'a str,
    record: Option<&'a Record>,
    claims: record::OtherClaims,
    inventory: ArchiveInventory,
    first: HashMap<String, ForeignFile>,
}

impl<'a> ArchiveCheck<'a> {
    fn start(
        dirs: &'a Dirs,
        base: &'a str,
        record: Option<&'a Record>,
        own: Option<record::FileId>,
        hooks: &Hooks,
    ) -> Result<Self, PackError> {
        Ok(Self {
            dirs,
            base,
            record,
            inventory: folded_inventory(&dirs.dest, base, hooks)?,
            claims: record::other_claims(
                hooks.entries(&dirs.sdc),
                own,
                &dirs.dest,
                hooks.lookup.clone(),
            ),
            first: HashMap::new(),
        })
    }

    /// Protection of the stale archive `name`, judged at the entries `inventories` hold under its folded name: the
    /// paths a question, hold or move acts on, whose spelling can differ from the record's (Note IQ10).
    fn kept(&self, name: &str, inventories: &[&ArchiveInventory]) -> Option<record::Kept> {
        let key = name.to_ascii_lowercase();
        let mut paths: Vec<PathBuf> = inventories
            .iter()
            .filter_map(|inventory| inventory.get(&key))
            .flatten()
            .map(|(path, _)| path.clone())
            .collect();
        if paths.is_empty() {
            paths.push(self.dirs.dest.join(name));
        }
        self.claims.protect_at(name, &paths)
    }

    fn row(&self, path: PathBuf, seen: Option<Seen>, why: ForeignWhy) -> ForeignFile {
        let name = archive_name(&path).to_owned();
        // A peer can name this very file under another spelling (Note IQ10).
        let also_listed_by = match self.claims.protect_at(&name, std::slice::from_ref(&path)) {
            Some(record::Kept::Listed(records)) => records,
            _ => Vec::new(),
        };
        ForeignFile {
            fate: None,
            also_listed_by,
            name,
            path,
            seen,
            why,
        }
    }

    fn refuse_conflicts<'n>(
        &self,
        inventory: &ArchiveInventory,
        names: impl Iterator<Item = &'n str>,
    ) -> Result<(), CreateError> {
        let mut refusals: Vec<_> = names
            .filter_map(|name| inventory.get(&name.to_ascii_lowercase()))
            .filter(|entries| entries.len() > 1)
            .flatten()
            .map(|(path, _)| self.row(path.clone(), None, ForeignWhy::AmbiguousName))
            .collect();
        if refusals.is_empty() {
            return Ok(());
        }
        refusals.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Err(CreateError::Foreign(refusals))
    }

    /// Why `name`, open as `file` and `len` bytes long, is asked about. The file is read only when the record has that
    /// name with that size: nothing else can be Tessalith's, and an archive can hold 2 GiB.
    fn reason(&self, name: &str, file: &File, len: u64) -> io::Result<ForeignWhy> {
        Ok(match self.record.and_then(|r| r.get(name)) {
            None => ForeignWhy::NotOurs,
            Some(f) if f.accepted.iter().all(|t| t.size != len) => ForeignWhy::Changed,
            Some(f) if f.accepted.contains(&record::hash_read(file)?) => ForeignWhy::Recorded,
            Some(_) => ForeignWhy::Changed,
        })
    }

    fn ask_first(
        &mut self,
        base: &str,
        ask: &mut Ask<'_>,
        cancelled: &(dyn Fn() -> bool + Sync),
        hooks: &Hooks,
    ) -> Result<(), CreateError> {
        let main = format!("{base}.bsa");
        let recorded = self
            .record
            .iter()
            .flat_map(|r| &r.files)
            .filter(|f| f.writer == Some(Writer::Create) && is_archive(&f.file));
        let mut names: Vec<&str> = recorded.map(|f| f.file.as_str()).collect();
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&main)) {
            names.push(&main);
        }
        // Only the main slot is certain before the fill. A recorded slot a peer keeps may be stale, so it is neither
        // asked about nor checked for two spellings here; `check` refuses its twins once the run writes it (Note IQ12).
        let names: Vec<(&str, bool)> = names
            .into_iter()
            .map(|name| {
                let kept = !name.eq_ignore_ascii_case(&main)
                    && self.kept(name, &[&self.inventory]).is_some();
                (name, kept)
            })
            .collect();
        // Two spellings at any other slot name of this base refuse before the first question: the fill may reach that
        // slot after the question, and a No would hide them (Note IQ13).
        let kept: HashSet<String> = names
            .iter()
            .filter(|(_, kept)| *kept)
            .map(|(name, _)| name.to_ascii_lowercase())
            .collect();
        let mut twins: Vec<_> = self
            .inventory
            .iter()
            .filter(|(key, entries)| entries.len() > 1 && !kept.contains(*key))
            .flat_map(|(_, entries)| entries)
            .map(|(path, _)| self.row(path.clone(), None, ForeignWhy::AmbiguousName))
            .collect();
        if !twins.is_empty() {
            // The other refusal already in sight comes in the same list (Note IQ14): a link or folder at the main
            // name, which every run writes.
            if let Some([(path, false)]) = self
                .inventory
                .get(&main.to_ascii_lowercase())
                .map(Vec::as_slice)
            {
                twins.push(self.row(path.clone(), None, ForeignWhy::NotAFile));
            }
            twins.sort_unstable_by(|a, b| a.path.cmp(&b.path));
            twins.dedup_by(|a, b| a.path == b.path);
            return Err(CreateError::Foreign(twins));
        }
        let mut rows = Vec::new();
        for (name, kept) in names {
            if cancelled() {
                return Err(PackError::Cancelled.into());
            }
            let key = name.to_ascii_lowercase();
            let Some([(path, true)]) = self.inventory.get(&key).map(Vec::as_slice) else {
                continue;
            };
            if kept {
                continue;
            }
            if let Opened::File(file, meta) = record::open_entry(path).map_err(io_at(path))? {
                let mut seen = Seen {
                    len: meta.len(),
                    modified: meta.modified().ok(),
                };
                refuse_read_only(path)?;
                let why = self.reason(name, &file, seen.len).map_err(io_at(path))?;
                hooks.adjust_seen(&mut seen);
                let comparable = seen.modified.is_some();
                let mut row = self.row(path.clone(), Some(seen), why);
                row.fate = Some(if name.eq_ignore_ascii_case(&main) {
                    Fate::Replaced
                } else {
                    Fate::ReplacedOrRemoved
                });
                if comparable {
                    rows.push(row.clone());
                }
                self.first.insert(key, row);
            }
        }
        ask_archives(ask, cancelled, &rows)
    }

    fn check(
        &self,
        names: &[String],
        ask: &mut Ask<'_>,
        cancelled: &(dyn Fn() -> bool + Sync),
        hooks: &Hooks,
        warnings: &mut Vec<String>,
    ) -> Result<Vec<HeldArchive>, CreateError> {
        let wrote: HashSet<_> = names.iter().map(|s| s.to_ascii_lowercase()).collect();
        let current = folded_inventory(&self.dirs.dest, self.base, hooks)?;
        let stale: Vec<(&String, Option<record::Kept>)> = self
            .record
            .iter()
            .flat_map(|r| &r.files)
            .filter(|f| f.writer == Some(Writer::Create))
            .map(|f| &f.file)
            .filter(|name| is_archive(name) && !wrote.contains(&name.to_ascii_lowercase()))
            .map(|name| (name, self.kept(name, &[&self.inventory, &current])))
            .collect();
        // Every written name takes the twin check; a stale name only when nothing keeps it live (Note IQ12).
        let relevant = || {
            names
                .iter()
                .chain(
                    stale
                        .iter()
                        .filter(|(_, kept)| kept.is_none())
                        .map(|(name, _)| *name),
                )
                .map(String::as_str)
        };
        self.refuse_conflicts(&self.inventory, relevant())?;
        self.refuse_conflicts(&current, relevant())?;
        let mut approved = Vec::new();
        let mut late = Vec::new();
        let mut refusals = Vec::new();
        for (name, written, kept) in names.iter().map(|name| (name, true, None)).chain(
            stale
                .iter()
                .map(|(name, kept)| (*name, false, kept.as_ref())),
        ) {
            if cancelled() {
                return Err(PackError::Cancelled.into());
            }
            if let Some(kept) = kept {
                warnings.push(kept_live(name, kept));
                continue;
            }
            let key = name.to_ascii_lowercase();
            let initial = self.inventory.get(&key).and_then(|entries| entries.first());
            let path = current
                .get(&key)
                .and_then(|entries| entries.first())
                .or(initial)
                .map_or_else(|| self.dirs.dest.join(name), |(path, _)| path.clone());
            let was_regular =
                initial.is_some_and(|(initial_path, regular)| *regular && *initial_path == path);
            let (file, meta) = match record::open_entry(&path).map_err(io_at(&path))? {
                Opened::Nothing => continue,
                Opened::LinkOrFolder if written => {
                    refusals.push(self.row(path, None, ForeignWhy::NotAFile));
                    continue;
                }
                Opened::LinkOrFolder => {
                    warn_kept_stale(warnings, name);
                    continue;
                }
                Opened::File(file, meta) => (file, meta),
            };
            let mut seen = Seen {
                len: meta.len(),
                modified: meta.modified().ok(),
            };
            hooks.adjust_seen(&mut seen);
            if seen.modified.is_none() {
                refusals.push(self.row(path, Some(seen), ForeignWhy::Changed));
                continue;
            }
            let first = self.first.get(&key);
            if !was_regular {
                if written {
                    refusals.push(self.row(path, Some(seen), ForeignWhy::NotOurs));
                } else {
                    warn_kept_stale(warnings, name);
                }
            } else if first.is_some_and(|row| row.seen.as_ref() != Some(&seen)) {
                refusals.push(self.row(path, Some(seen), ForeignWhy::Changed));
            } else if let Some(row) = first {
                approved.push((row.clone(), written));
            } else if written {
                let why = self.reason(name, &file, seen.len).map_err(io_at(&path))?;
                let mut row = self.row(path, Some(seen), why);
                row.fate = Some(Fate::Replaced);
                late.push(row.clone());
                approved.push((row, true));
            } else {
                warn_kept_stale(warnings, name);
            }
        }
        if !refusals.is_empty() {
            return Err(CreateError::Foreign(refusals));
        }
        // Again for every file that would move: found while packing, or made read-only since the first question.
        for (row, _) in &approved {
            refuse_read_only(&row.path)?;
        }
        ask_archives(ask, cancelled, &late)?;
        if !late.is_empty() {
            let current = folded_inventory(&self.dirs.dest, self.base, hooks)?;
            self.refuse_conflicts(&current, relevant())?;
        }
        let first_written = names
            .iter()
            .filter_map(|name| self.first.get(&name.to_ascii_lowercase()));
        for row in first_written.chain(&late) {
            if !row.also_listed_by.is_empty()
                && row
                    .seen
                    .as_ref()
                    .is_some_and(|seen| seen.modified.is_some())
            {
                warnings.push(format!(
                    "{} also listed by {}",
                    row.name,
                    row.also_listed_by.join(", ")
                ));
            }
        }
        let mut held = Vec::new();
        for (row, written) in approved {
            if cancelled() {
                return Err(PackError::Cancelled.into());
            }
            match publish::hold(&row.path).map_err(io_at(&row.path))? {
                publish::Hold::Missing => {}
                publish::Hold::NotAFile => {
                    return Err(CreateError::Foreign(vec![self.row(
                        row.path,
                        None,
                        ForeignWhy::NotAFile,
                    )]));
                }
                publish::Hold::InUse => {
                    let error = io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "the archive is open in another program",
                    );
                    return Err(io_at(&row.path)(error).into());
                }
                publish::Hold::File {
                    held: handle,
                    mut seen,
                } => {
                    hooks.adjust_seen(&mut seen);
                    // shortcut: consent tracks size and time, so an edit that preserves both is covered.
                    // Upgrade the question to a content identity if users need to distinguish those edits.
                    if seen.modified.is_none() || row.seen.as_ref() != Some(&seen) {
                        return Err(CreateError::Foreign(vec![self.row(
                            row.path,
                            Some(seen),
                            ForeignWhy::Changed,
                        )]));
                    }
                    held.push(HeldArchive {
                        row,
                        handle,
                        written,
                    });
                }
            }
        }
        if cancelled() {
            return Err(PackError::Cancelled.into());
        }
        Ok(held)
    }

    /// The plugins beside the archive `name` that load it and that no record lists.
    fn unrecorded_plugins_of(&self, name: &str, written: &[String]) -> Vec<String> {
        let Some(mut stem) = name
            .len()
            .checked_sub(".bsa".len())
            .and_then(|end| name.get(..end))
        else {
            return Vec::new();
        };
        if let Some(cut) = stem.len().checked_sub(" - Textures".len()) {
            if stem
                .get(cut..)
                .is_some_and(|s| s.eq_ignore_ascii_case(" - Textures"))
            {
                stem = &stem[..cut];
            }
        }
        ["esp", "esm", "esl"]
            .iter()
            .map(|e| format!("{stem}.{e}"))
            .filter(|plugin| {
                let path = self.dirs.dest.join(plugin);
                path.is_file()
                    && !written.iter().any(|p| p.eq_ignore_ascii_case(plugin))
                    && self
                        .claims
                        .protect_at(plugin, std::slice::from_ref(&path))
                        .is_none()
            })
            .collect()
    }

    /// `recorded` is what this run's record lists.
    fn warn_after_success(&self, recorded: &[String], hooks: &Hooks, warnings: &mut Vec<String>) {
        for record in &self.claims.unreadable {
            warnings.push(format!("could not check ownership in {record}"));
        }
        if !self.claims.complete {
            warnings.push("could not check all other pack records".into());
            return;
        }
        let mut entries = match archive_inventory(&self.dirs.dest, self.base, hooks) {
            Ok(entries) => entries,
            Err(e) => {
                warnings.push(format!("could not list unrecorded archives: {e}"));
                return;
            }
        };
        entries.sort_unstable();
        for (path, regular) in entries {
            let name = archive_name(&path);
            if regular
                && !recorded.iter().any(|n| n.eq_ignore_ascii_case(name))
                && self
                    .claims
                    .protect_at(name, std::slice::from_ref(&path))
                    .is_none()
            {
                let plugins = self.unrecorded_plugins_of(name, recorded);
                let loads = match plugins.len() {
                    0 => "the game still loads it beside an active plugin of its name".to_owned(),
                    1 => format!(
                        "{} lies beside it, unrecorded too, and the game loads the archive when that plugin is active",
                        plugins[0]
                    ),
                    _ => format!(
                        "{} lie beside it, unrecorded too, and the game loads the archive when one of them is active",
                        plugins.join(", ")
                    ),
                };
                warnings.push(format!(
                    "{name} is here and is not recorded as Tessalith's; {loads}"
                ));
            }
        }
    }
}

/// A read-only file can be moved aside but not deleted.
fn refuse_read_only(path: &Path) -> Result<(), PackError> {
    if std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
        return Err(PackError::Usage(format!(
            "{} is read-only, so it cannot be replaced or removed; clear its Read-only attribute first",
            path.display()
        )));
    }
    Ok(())
}

fn archive_name(path: &Path) -> &str {
    path.file_name()
        .and_then(|n| n.to_str())
        .expect("an archive path has a UTF-8 file name")
}

/// The warning for a stale output that another record claims or whose ownership is uncertain (Note IL6).
fn kept_live(name: &str, kept: &record::Kept) -> String {
    format!(
        "{name} is no longer written and was kept ({})",
        kept.reason()
    )
}

fn warn_kept_stale(warnings: &mut Vec<String>, name: &str) {
    warnings.push(format!(
        "{name} is no longer written and was changed by something else; it was kept"
    ));
}

fn ask_archives(
    ask: &mut Ask<'_>,
    cancelled: &(dyn Fn() -> bool + Sync),
    rows: &[ForeignFile],
) -> Result<(), CreateError> {
    if !rows.is_empty() {
        let yes = ask(rows);
        if cancelled() {
            return Err(PackError::Cancelled.into());
        }
        if !yes {
            return Err(CreateError::Declined(rows.to_vec()));
        }
    }
    Ok(())
}

struct HeldArchive {
    row: ForeignFile,
    handle: publish::Held,
    written: bool,
}

#[derive(Default)]
struct Published {
    removed: Vec<String>,
    replaced: Vec<String>,
}

struct DisplacedArchive {
    archive: HeldArchive,
    kept_at: PathBuf,
}

struct CreatePublish<'a> {
    dirs: &'a Dirs,
    run: &'a Run,
    base: &'a str,
    record: RecordFile,
}

impl CreatePublish<'_> {
    fn replace(
        mut self,
        record: Option<&Record>,
        held: Vec<HeldArchive>,
        targets: Vec<Target>,
        stale: Vec<Stale>,
        hooks: &mut Hooks,
        warnings: &mut Vec<String>,
    ) -> Result<Published, CreateError> {
        hooks.before_let_go();
        if let Some(record) = record {
            let plugins = record
                .files
                .iter()
                .filter(|f| !is_archive(&f.file) || self.record.carried.contains(f))
                .cloned()
                .collect();
            let trimmed =
                Record::new(&record.name, plugins, self.record.created.clone()).to_bytes();
            // An absent archive must lose its claim too: someone can put its old bytes back at any time.
            publish::write_record(
                self.dirs,
                self.run,
                &self.record.path,
                &trimmed,
                self.record.found.as_deref(),
                &[],
            )?;
            self.record.found = Some(trimmed);
        }
        hooks.after_let_go();

        let names: Vec<String> = targets
            .iter()
            .filter(|t| is_archive(&t.name))
            .map(|t| t.name.clone())
            .collect();
        let mut moved = Vec::with_capacity(held.len());
        let mut remaining = held.into_iter();
        while let Some(HeldArchive {
            row,
            handle,
            written,
        }) = remaining.next()
        {
            let kept_at = self.run.dir.join(&row.name);
            let moved_handle = if hooks.before_move(&row.name) {
                handle.move_to(&kept_at)
            } else {
                Err((handle, io::Error::other("injected archive move failure")))
            };
            match moved_handle {
                Ok(handle) => {
                    moved.push(DisplacedArchive {
                        archive: HeldArchive {
                            row,
                            handle,
                            written,
                        },
                        kept_at,
                    });
                    hooks.after_move(&moved.last().expect("just moved").archive.row.name);
                }
                Err((handle, e)) => {
                    let cause = io_at(&row.path)(e);
                    let in_place = std::iter::once(HeldArchive {
                        row,
                        handle,
                        written,
                    })
                    .chain(remaining);
                    return Err(self.recover(cause, moved, in_place, &names, None));
                }
            }
        }

        // shortcut: if a kill or failed repair leaves the provisional record, it may accept a planted
        // copy of a new archive. Upgrade if the publisher can record claims only after installing files.
        // shortcut: stale loaders can be live while their old archives are aside. Upgrade if publishing
        // can coordinate their removal with the held archive moves without weakening recovery.
        let provisional = create_provisional(self.base, &targets, &stale, &self.record);
        let removed = match publish::publish(
            self.dirs,
            self.run,
            self.base,
            targets,
            stale,
            &self.record,
            hooks,
        ) {
            Ok(removed) => removed,
            Err(cause) => {
                return Err(self.recover(
                    cause,
                    moved,
                    std::iter::empty(),
                    &names,
                    hooks.provisional_written.then_some(&provisional),
                ))
            }
        };
        hooks.after_publish();
        let mut result = Published {
            removed,
            ..Published::default()
        };
        for DisplacedArchive { archive, kept_at } in moved {
            if archive.written {
                result.replaced.push(archive.row.name);
            } else {
                result.removed.push(archive.row.name);
            }
            if let Err(e) = hooks.delete_old(archive.handle) {
                warnings.push(format!(
                    "could not delete the old archive at {}: {e}",
                    kept_at.display()
                ));
            }
        }
        Ok(result)
    }

    fn recover(
        &self,
        cause: PackError,
        moved: Vec<DisplacedArchive>,
        in_place: impl Iterator<Item = HeldArchive>,
        names: &[String],
        provisional: Option<&Record>,
    ) -> CreateError {
        let written = publish_written(&cause);
        let mut unrepaired: Vec<_> = names
            .iter()
            .filter(|n| !was_installed(written, n))
            .cloned()
            .collect();

        let paths: Vec<_> = moved
            .into_iter()
            .map(|DisplacedArchive { archive, kept_at }| (archive.row, kept_at))
            .collect();
        let in_place: Vec<_> = in_place.map(|archive| archive.row).collect();
        let mut old = Vec::with_capacity(paths.len() + in_place.len());
        for (row, kept_at) in paths {
            // A completed install can disappear before a later target fails.
            let state = if was_installed(written, &row.name)
                && std::fs::symlink_metadata(&row.path).is_ok()
            {
                OldState::Replaced { kept_at }
            } else {
                match publish::restore(&kept_at, &row.path) {
                    Ok(()) => OldState::PutBack { kept_at },
                    Err(e) => {
                        let name_taken = e.kind() == io::ErrorKind::AlreadyExists;
                        OldState::KeptAside {
                            kept_at,
                            name_taken,
                            why: (!name_taken).then(|| e.to_string()),
                        }
                    }
                }
            };
            old.push(OldFile {
                name: row.name,
                live: row.path,
                state,
                also_listed_by: row.also_listed_by,
            });
        }
        old.extend(in_place.into_iter().map(|row| OldFile {
            name: row.name,
            live: row.path,
            state: OldState::InPlace,
            also_listed_by: row.also_listed_by,
        }));

        if !unrepaired.is_empty() && self.repair_record(&cause, provisional, &unrepaired) {
            unrepaired.clear();
        }
        CreateError::Moved {
            cause: Box::new(cause.into()),
            old,
            unrepaired,
            record_name: self
                .record
                .path
                .file_name()
                .expect("the record has a file name")
                .to_string_lossy()
                .into_owned(),
        }
    }

    fn repair_record(
        &self,
        cause: &PackError,
        provisional: Option<&Record>,
        names: &[String],
    ) -> bool {
        let mut bytes = Vec::new();
        match record::open_entry(&self.record.path) {
            Ok(Opened::Nothing) => return self.record.found.is_none() && provisional.is_none(),
            Ok(Opened::File(mut file, _)) => {
                if file.read_to_end(&mut bytes).is_err() {
                    return false;
                }
            }
            _ => return false,
        }
        if self.record.found.as_deref() == Some(bytes.as_slice()) {
            return true;
        }
        let Some(provisional) = provisional else {
            return false;
        };
        let Ok(mut found) = record::validate(&bytes, self.base) else {
            return false;
        };
        if bytes != found.to_bytes() {
            return false;
        }
        if found != *provisional {
            // Publish can withdraw only the entry that blocked its progress.
            let stopped_at = match cause {
                PackError::PublishStopped { path, .. }
                | PackError::PublishFailed {
                    path,
                    kept_at: Some(_),
                    ..
                } => path,
                _ => return false,
            };
            let Some(name) = stopped_at.file_name().and_then(|n| n.to_str()) else {
                return false;
            };
            let mut withdrawn = provisional.clone();
            withdrawn.files.retain(|f| f.file != name);
            if found != withdrawn {
                return false;
            }
        }
        let count = found.files.len();
        found
            .files
            .retain(|f| !names.iter().any(|n| n.eq_ignore_ascii_case(&f.file)));
        found.files.len() == count
            || publish::write_record(
                self.dirs,
                self.run,
                &self.record.path,
                &found.to_bytes(),
                Some(&bytes),
                publish_written(cause),
            )
            .is_ok()
    }
}

fn was_installed(written: &[(String, Op)], name: &str) -> bool {
    written
        .iter()
        .any(|(n, op)| *op != Op::Removed && n.eq_ignore_ascii_case(name))
}

fn publish_written(error: &PackError) -> &[(String, Op)] {
    match error {
        PackError::PublishStopped { written, .. } | PackError::PublishFailed { written, .. } => {
            written
        }
        _ => &[],
    }
}

// The provisional record publish writes. Rule 10 permits repair only from bytes this run could have written, so
// recovery builds it here too.
fn create_provisional(
    base: &str,
    targets: &[Target],
    stale: &[Stale],
    record: &RecordFile,
) -> Record {
    let entries = targets
        .iter()
        .map(|t| {
            let mut accepted: Vec<_> = t.matched.iter().cloned().collect();
            if !accepted.contains(&t.new) {
                accepted.push(t.new.clone());
            }
            FileEntry {
                file: t.name.clone(),
                // Until the swap, the file may still be the other recipe's.
                writer: (!t.shared).then_some(record.by),
                before: t.was,
                accepted,
                pending_removal: false,
            }
        })
        .chain(stale.iter().map(|s| FileEntry {
            file: s.name.clone(),
            writer: Some(record.by),
            before: None,
            accepted: s.keep.clone(),
            pending_removal: true,
        }))
        .chain(record.carried.iter().cloned());
    Record::new(base, entries.collect(), record.created.clone())
}

/// A file to pack: where it is, its path relative to the input, its stored name and its size at the walk.
struct Candidate {
    path: PathBuf,
    rel: PathBuf,
    name: String,
    size: u64,
}

struct Walk {
    /// In fill order (`fill_order`).
    files: Vec<Candidate>,
    loose: Vec<Loose>,
    /// Create's rule counts over the files `classify` accepted; `None` for Pack, which has no rules.
    hits: Option<RuleHits>,
    left_out: LeftOut,
}

/// Lists `input`: files to pack (by the recipe's `classify`, then Create's exclude rules, counted in `hits` and
/// `left_out`) and loose files with their reasons. `_sdc` folders and a destination inside the input are skipped
/// silently, and so are links and sockets: the walk does not go into a linked folder or junction, and neither is
/// ever a candidate. `outputs` (the record, when the destination is the input) names Pack's own files at the top.
fn walk(
    job: &Job,
    input: &Path,
    input_is_textures: bool,
    dest: &Path,
    outputs: Option<&Record>,
    max_entry: usize,
) -> Result<Walk, PackError> {
    let skip_dest = !same_path(dest, input) && within(dest, input);
    let dest_key = path_key(dest);
    let mut files = Vec::new();
    let mut loose = Vec::new();
    let x = &job.excludes;
    let mut hits = matches!(job.recipe, Recipe::Create(_))
        .then(|| RuleHits::new(&x.given_rules, &x.given_except));
    let mut left_out = LeftOut::default();
    let entries = walkdir::WalkDir::new(input)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            !(e.depth() > 0
                && e.file_type().is_dir()
                && (e.file_name().eq_ignore_ascii_case(SDC)
                    || skip_dest && path_key(e.path()) == dest_key))
        });
    for e in entries {
        let e = e.map_err(|err| PackError::Io {
            path: err.path().unwrap_or(input).to_path_buf(),
            source: err.into(),
        })?;
        if !e.file_type().is_file() {
            continue;
        }
        if e.depth() == 1
            && outputs.is_some_and(|r| r.get(&e.file_name().to_string_lossy()).is_some())
        {
            continue;
        }
        let rel = e
            .path()
            .strip_prefix(input)
            .unwrap_or(e.path())
            .to_path_buf();
        let size = e.metadata().map_err(|err| PackError::Io {
            path: e.path().to_path_buf(),
            source: err.into(),
        })?;
        if record::is_socket(e.path(), &size) {
            continue;
        }
        match classify(job.recipe, &rel, input_is_textures, size.len(), max_entry) {
            // A stored name is already its own exclude key (`\`-joined, ASCII-lowercased, checked by `check_name`);
            // the rules run after the walk-time refusals and before any read. Pack runs none.
            Ok(name) => match hits.as_mut().map_or(Decision::Keep, |h| {
                h.decide(&x.rules, &x.except, &x.files, &name)
            }) {
                Decision::Keep => files.push(Candidate {
                    path: e.into_path(),
                    rel,
                    name,
                    size: size.len(),
                }),
                out => {
                    if out == Decision::Picked {
                        left_out.picked += 1;
                    } else {
                        left_out.by_pattern += 1;
                    }
                    loose.push(Loose {
                        rel,
                        reason: LooseReason::Excluded,
                    })
                }
            },
            Err(reason) => loose.push(Loose { rel, reason }),
        }
    }
    Ok(Walk {
        files: fill_order(job.recipe, files, &mut loose),
        loose,
        hits,
        left_out,
    })
}

/// What Create would do with each regular file of its folder, counted only (Note IM5). Advisory: a run never reads
/// it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Survey {
    /// Handed to packing; a file the archive layout later refuses is still counted.
    pub eligible: usize,
    /// Regular files directly in the input, Tessalith's earlier outputs included when the destination is the input.
    pub at_root: usize,
    /// Left out by Exclude rules (not saved by an Except rule).
    pub by_pattern: usize,
    /// Left out because they were picked.
    pub picked: usize,
    /// Left loose for their name, the reader limit or a duplicate stored name.
    pub refused: usize,
    /// The three top-level folders holding the most eligible files (count descending, then name ascending), each named
    /// as first spelled; a folder is one per ASCII-lowercase first part of the stored name.
    pub top_folders: Vec<(String, usize)>,
    /// How many top-level folders hold an eligible file.
    pub folder_count: usize,
    pub hits: RuleHits,
}

/// Create's walk, counted only: its own `ReadDir` stack, no sort, no candidate list, no read, no lock, no record, no
/// write. `cancelled` is called before each entry is read; `progress` gets the entries seen, every 256 and once at
/// the end. A bad rule is `Usage`, as in a run.
pub fn survey(
    opts: &CreateOptions,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(usize),
) -> Result<Survey, PackError> {
    survey_impl(opts, cancelled, progress, &mut |_| {})
}

/// `survey` that shows `read` each entry as it is taken from its folder, for tests.
#[cfg(feature = "fault-inject")]
#[doc(hidden)]
pub fn survey_with_hooks(
    opts: &CreateOptions,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(usize),
    read: &mut dyn FnMut(&std::fs::DirEntry),
) -> Result<Survey, PackError> {
    survey_impl(opts, cancelled, progress, read)
}

/// The next entry of `folder`, shown to `read` in the same step that takes it, so a test sees every entry the survey
/// takes, wherever a cancel check sits after it.
fn next_entry(
    folder: &mut std::fs::ReadDir,
    read: &mut dyn FnMut(&std::fs::DirEntry),
) -> Option<io::Result<std::fs::DirEntry>> {
    let e = folder.next();
    if let Some(Ok(e)) = &e {
        read(e);
    }
    e
}

/// `walk`'s skips and decisions for Create, on an explicit stack of open folders: `walkdir` reads the rest of its
/// oldest open folder into memory once more than 10 are open, which a cancel cannot interrupt (Note IM5). Unlike a
/// run, it neither refuses a destination inside the input (it skips it, as `walk` does) nor reads the record, so
/// earlier outputs at the top of the input count in `at_root`.
fn survey_impl(
    opts: &CreateOptions,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(usize),
    read: &mut dyn FnMut(&std::fs::DirEntry),
) -> Result<Survey, PackError> {
    let job = Job::create(opts)?;
    let input = match std::fs::metadata(&job.input) {
        Ok(m) if m.is_dir() => canon(&job.input).map_err(io_at(&job.input))?,
        Ok(_) => {
            return Err(PackError::Usage(format!(
                "{} is not a folder",
                job.input.display()
            )))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(PackError::Usage(format!(
                "{} does not exist",
                job.input.display()
            )))
        }
        Err(e) => return Err(io_at(&job.input)(e)),
    };
    let dest = resolve(&job.dest).map_err(io_at(&job.dest))?;
    let skip_dest = !same_path(&dest, &input) && within(&dest, &input);
    let dest_key = path_key(&dest);
    let x = &job.excludes;
    let mut s = Survey {
        hits: RuleHits::new(&x.given_rules, &x.given_except),
        ..Survey::default()
    };
    let mut names = HashSet::new();
    // One counter per top-level folder, keyed by the stored name's first part: its first spelling and its count.
    let mut folders: HashMap<String, (String, usize)> = HashMap::new();
    let mut seen = 0usize;
    let first = std::fs::read_dir(&input).map_err(io_at(&input))?;
    let mut open = vec![(input.clone(), first)];
    while let Some((at, folder)) = open.last_mut() {
        if cancelled() {
            return Err(PackError::Cancelled);
        }
        let Some(e) = next_entry(folder, read) else {
            open.pop();
            continue;
        };
        let e = e.map_err(io_at(at))?;
        let path = e.path();
        seen += 1;
        if seen.is_multiple_of(256) {
            progress(seen);
        }
        // Not followed: a link or junction is neither a folder nor a file here.
        let kind = e.file_type().map_err(io_at(&path))?;
        if kind.is_dir() {
            if !(e.file_name().eq_ignore_ascii_case(SDC)
                || skip_dest && path_key(&path) == dest_key)
            {
                let folder = std::fs::read_dir(&path).map_err(io_at(&path))?;
                open.push((path, folder));
            }
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        let meta = e.metadata().map_err(io_at(&path))?;
        if record::is_socket(&path, &meta) {
            continue;
        }
        let size = meta.len();
        let rel = path.strip_prefix(&input).unwrap_or(&path);
        match classify(job.recipe, rel, false, size, MAX_ENTRY) {
            Ok(name) => match s.hits.decide(&x.rules, &x.except, &x.files, &name) {
                Decision::Keep if names.contains(&name) => s.refused += 1,
                Decision::Keep => {
                    // `classify` gave Create's name at least two parts, so the first part ends at a `\`.
                    let top = &name[..name.find('\\').unwrap_or(name.len())];
                    match folders.get_mut(top) {
                        Some(f) => f.1 += 1,
                        None => {
                            let spelt = rel.components().next().map_or_else(String::new, |c| {
                                c.as_os_str().to_string_lossy().into_owned()
                            });
                            folders.insert(top.to_owned(), (spelt, 1));
                        }
                    }
                    names.insert(name);
                    s.eligible += 1;
                }
                Decision::Picked => s.picked += 1,
                Decision::Pattern => s.by_pattern += 1,
            },
            Err(LooseReason::AtRoot) => s.at_root += 1,
            Err(_) => s.refused += 1,
        }
    }
    if seen == 0 || !seen.is_multiple_of(256) {
        progress(seen);
    }
    // A tree of very many top-level folders must stay cancellable after the walk, and a stop raised by the last
    // progress call must not return a count.
    s.folder_count = folders.len();
    // (count, key, spelling), best first.
    let mut top: Vec<(usize, &str, &str)> = Vec::with_capacity(4);
    for (i, (key, (spelt, n))) in folders.iter().enumerate() {
        if i % 1024 == 0 && cancelled() {
            return Err(PackError::Cancelled);
        }
        let rank = (std::cmp::Reverse(*n), key.as_str());
        let at = top.partition_point(|t| (std::cmp::Reverse(t.0), t.1) < rank);
        if at < 3 {
            top.insert(at, (*n, key, spelt));
            top.truncate(3);
        }
    }
    s.top_folders = top
        .into_iter()
        .map(|(n, _, spelt)| (spelt.to_owned(), n))
        .collect();
    if cancelled() {
        return Err(PackError::Cancelled);
    }
    Ok(s)
}

/// `files` in the recipe's fill order (Pack: by stored name; Create: the files that are not textures by stored name,
/// then the textures); a second file with the same stored name goes to `loose`.
fn fill_order(recipe: Recipe, mut files: Vec<Candidate>, loose: &mut Vec<Loose>) -> Vec<Candidate> {
    match recipe {
        Recipe::Pack => files.sort_by(|a, b| a.name.cmp(&b.name)),
        Recipe::Create(_) => files
            .sort_by(|a, b| (is_texture(&a.name), &a.name).cmp(&(is_texture(&b.name), &b.name))),
    }
    let mut kept: Vec<Candidate> = Vec::with_capacity(files.len());
    for c in files {
        match kept.last().filter(|k| k.name == c.name) {
            Some(k) => loose.push(Loose {
                rel: c.rel,
                reason: LooseReason::Name(NameError::Duplicate(k.rel.display().to_string())),
            }),
            None => kept.push(c),
        }
    }
    kept
}

/// The files Pack stores: a `.dds` (by `rel`'s extension) whose lowercased stored `name` is under `textures\`.
fn is_pack_input(rel: &Path, name: &str) -> bool {
    let is_dds = rel
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dds"));
    is_dds && name.starts_with("textures\\")
}

/// The stored name of the file at `rel` (relative to the input folder, which is itself `textures` when
/// `input_is_textures`), or why it stays loose. Pack takes the `.dds` files under `textures\`; Create every file in a
/// sub-folder (a file directly in the input is `AtRoot`).
fn classify(
    recipe: Recipe,
    rel: &Path,
    input_is_textures: bool,
    size: u64,
    max_entry: usize,
) -> Result<String, LooseReason> {
    let mut name = String::from(if input_is_textures { "textures" } else { "" });
    for c in rel.components() {
        if !name.is_empty() {
            name.push('\\');
        }
        name.push_str(&c.as_os_str().to_string_lossy());
    }
    name.make_ascii_lowercase();
    match recipe {
        Recipe::Pack => {
            if !is_pack_input(rel, &name) {
                return Err(LooseReason::NotTexture);
            }
        }
        Recipe::Create(_) => {
            if rel.components().nth(1).is_none() {
                return Err(LooseReason::AtRoot);
            }
        }
    }
    check_name(&name).map_err(LooseReason::Name)?;
    if size > max_entry as u64 {
        return Err(LooseReason::OverReaderLimit);
    }
    Ok(name)
}

/// Reads one file, at most `max_entry + 1` bytes; `None` when it is longer than the reader takes (it grew after the
/// walk). Create checks the entry itself and refuses one that is no longer a regular file.
fn read_capped(
    recipe: Recipe,
    c: &Candidate,
    max_entry: usize,
) -> Result<Option<Vec<u8>>, PackError> {
    let f = match recipe {
        Recipe::Pack => File::open(&c.path).map_err(io_at(&c.path))?,
        Recipe::Create(_) => match open_input(&c.path).map_err(io_at(&c.path))? {
            Opened::File(f, _) => f,
            Opened::Nothing => {
                return Err(io_at(&c.path)(io::Error::new(
                    io::ErrorKind::NotFound,
                    "the file is gone since the folder was listed",
                )))
            }
            Opened::LinkOrFolder => {
                return Err(io_at(&c.path)(io::Error::other(
                    "no longer a regular file (a link or a folder is there now)",
                )))
            }
        },
    };
    let limit = max_entry as u64 + 1;
    let mut data = Vec::with_capacity(c.size.min(limit) as usize);
    f.take(limit)
        .read_to_end(&mut data)
        .map_err(io_at(&c.path))?;
    if data.len() > max_entry {
        return Ok(None);
    }
    // A file that shrank since the walk keeps no room beyond what was read.
    data.shrink_to_fit();
    Ok(Some(data))
}

/// Reads the next compress batch from `cands[start..]`: at most `BATCH_FILES` files and `budget` bytes, a larger file
/// alone. Returns one read per file (`None`: over `max_entry`); a read that would overflow the batch is kept in
/// `carry` for the next one.
fn read_batch(
    recipe: Recipe,
    cands: &[Candidate],
    start: usize,
    carry: &mut Option<Option<Vec<u8>>>,
    budget: u64,
    max_entry: usize,
) -> Result<Vec<Option<Vec<u8>>>, PackError> {
    let mut reads = Vec::new();
    let mut bytes = 0u64;
    // Counted at the length read, not the size the walk saw (a file may have grown since).
    while start + reads.len() < cands.len() && reads.len() < BATCH_FILES {
        let data = match carry.take() {
            Some(d) => d,
            None => read_capped(recipe, &cands[start + reads.len()], max_entry)?,
        };
        let n = data.as_ref().map_or(0, |d| d.len() as u64);
        if !reads.is_empty() && bytes + n > budget {
            *carry = Some(data);
            break;
        }
        bytes += n;
        reads.push(data);
        // Full, or one file over the budget alone: done before reading the next.
        if bytes >= budget {
            break;
        }
    }
    Ok(reads)
}

/// The body of one file read by `read_batch`: the bytes the archive stores and how (Pack: one LZ4 frame; Create: the
/// file as it is in `Mode::Stored` or under a folder `stored_by_rule` names, else one LZ4 frame). `None` passes
/// through (the file stays loose).
fn compress_one(
    recipe: Recipe,
    c: &Candidate,
    data: Option<Vec<u8>>,
) -> Result<Option<(Vec<u8>, Body)>, PackError> {
    let Some(data) = data else {
        return Ok(None);
    };
    match recipe {
        Recipe::Create(mode) if mode == Mode::Stored || stored_by_rule(&c.name) => {
            // At most the reader limit (512 MiB), so the length fits.
            let len = data.len() as u32;
            Ok(Some((data, Body::Stored { len })))
        }
        Recipe::Pack | Recipe::Create(_) => {
            // The length read, which is the length the entry declares, not the size the walk saw.
            let mut frame = Vec::new();
            lz4f::compress_entry(&data, &mut frame).map_err(|e| PackError::Compress {
                name: c.name.clone(),
                msg: e.to_string(),
            })?;
            let frame_len = u32::try_from(frame.len()).map_err(|_| PackError::Compress {
                name: c.name.clone(),
                msg: "frame of 4 GiB or more".into(),
            })?;
            let body = Body::Lz4 {
                frame_len,
                orig_len: data.len() as u32,
            };
            Ok(Some((frame, body)))
        }
    }
}

/// A finished archive in `_sdc\tmp\`: its slot, how many of its files are LZ4 frames and stored, and its header's
/// flags.
struct Archive {
    name: String,
    temp: TempPath,
    tuple: Tuple,
    slot: SlotId,
    lz4: usize,
    stored: usize,
    archive_flags: u32,
    file_flags: u16,
}

/// The current slot's bodies, appended in fill order to a temp file, with each entry's (offset, length).
struct Spool {
    file: NamedTempFile,
    at: Vec<(u64, u32)>,
    len: u64,
}

struct Fill<'a> {
    job: &'a Job,
    tmp: &'a Path,
    prefix: &'a str,
    base: &'a str,
    max_files: usize,
    /// The open slot; `tally` holds its files, in the slot's layout.
    slot: SlotId,
    tally: Tally,
    spool: Option<Spool>,
    done: Vec<Archive>,
    packed: usize,
    packed_bytes: u64,
}

impl Fill<'_> {
    /// Adds one file's body (`bytes`, as `body` describes them) to the open slot. When it does not fit, the slot
    /// closes and the file is tried again against a fresh tally of the next slot, in that slot's layout.
    fn push(
        &mut self,
        c: &Candidate,
        bytes: &[u8],
        body: Body,
        loose: &mut Vec<Loose>,
    ) -> Result<(), PackError> {
        let (written, decoded) = match body {
            Body::Lz4 {
                frame_len,
                orig_len,
            } => (frame_len, orig_len),
            Body::Stored { len } => (len, len),
        };
        let entry = Entry {
            name: c.name.clone(),
            body,
        };
        let max_size = self.job.max_size;
        loop {
            let len = match self.tally.len_with(&entry) {
                Ok(len) => len,
                Err(e) => {
                    loose.push(Loose {
                        rel: c.rel.clone(),
                        reason: LooseReason::Name(e),
                    });
                    return Ok(());
                }
            };
            let full = self.tally.file_count() >= self.max_files;
            if (len > max_size || full) && !self.tally.is_empty() {
                self.close()?;
                self.slot = self.job.next_slot(self.slot, is_texture(&c.name));
                self.tally = Tally::new(self.job.layout(self.slot));
                continue;
            }
            if len > max_size {
                return Err(PackError::TooBig {
                    name: c.name.clone(),
                    packed: len,
                    cap: max_size,
                });
            }
            let spool = match &mut self.spool {
                Some(s) => s,
                None => self.spool.insert(Spool {
                    file: publish::new_temp(self.tmp, self.prefix).map_err(io_at(self.tmp))?,
                    at: Vec::new(),
                    len: 0,
                }),
            };
            spool
                .file
                .as_file()
                .write_all(bytes)
                .map_err(io_at(spool.file.path()))?;
            spool.at.push((spool.len, written));
            spool.len += u64::from(written);
            self.tally.add(entry).map_err(|e| PackError::Io {
                path: c.path.clone(),
                source: io::Error::other(e),
            })?;
            self.packed += 1;
            self.packed_bytes += u64::from(decoded);
            return Ok(());
        }
    }

    /// Writes the open slot's archive to a temp file from its spool, with the slot's file flags set now that its
    /// files are known. The caller opens the next slot.
    fn close(&mut self) -> Result<(), PackError> {
        let mut tally = std::mem::take(&mut self.tally);
        let Some(spool) = self.spool.take() else {
            return Ok(());
        };
        tally.set_file_flags(self.job.file_flags(&tally));
        let (name, _) = slot_names(self.base, self.slot);
        let temp = publish::new_temp(self.tmp, self.prefix).map_err(io_at(self.tmp))?;
        let (predicted, hash, len) = {
            let mut out = HashWriter {
                inner: BufWriter::with_capacity(1 << 20, temp.as_file()),
                hash: Sha256::new(),
                len: 0,
            };
            let src = spool.file.as_file();
            let predicted = write_archive(&mut out, &tally, |i, w| {
                let (off, len) = spool.at[i];
                let mut r = src;
                r.seek(SeekFrom::Start(off))?;
                let n = io::copy(&mut r.take(u64::from(len)), w)?;
                if n != u64::from(len) {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "the spool is shorter than its frames",
                    ));
                }
                Ok(())
            })
            .and_then(|n| out.flush().map(|_| n))
            .map_err(io_at(temp.path()))?;
            (predicted, out.hash, out.len)
        };
        temp.as_file().sync_all().map_err(io_at(temp.path()))?;
        drop(spool);
        if len != predicted || len != tally.len() || len > self.job.max_size {
            return Err(io_at(temp.path())(io::Error::other(format!(
                "archive of {len} bytes, predicted {predicted} (cap {})",
                self.job.max_size
            ))));
        }
        let lz4 = tally
            .entries()
            .iter()
            .filter(|e| matches!(e.body, Body::Lz4 { .. }))
            .count();
        self.done.push(Archive {
            name,
            temp: temp.into_temp_path(),
            tuple: Tuple {
                sha256: hex::encode(hash.finalize()),
                size: len,
            },
            slot: self.slot,
            lz4,
            stored: tally.file_count() - lz4,
            archive_flags: tally.layout().archive_flags(),
            file_flags: tally.layout().file_flags,
        });
        Ok(())
    }
}

/// Counts and hashes what passes through, so an archive's tuple needs no second read.
struct HashWriter<W> {
    inner: W,
    hash: Sha256,
    len: u64,
}

impl<W: Write> Write for HashWriter<W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(b)?;
        self.hash.update(&b[..n]);
        self.len += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Deletes the staging of killed runs: for each marker `_sdc\run-<id>` (written by that run under the lock before it
/// staged anything; only a name with Pack's id form holding exactly Pack's marker text counts), the files
/// `_sdc\tmp\.sdc-pack-<id>.*.tmp` whose id is that whole id, then its folder `displaced\<id>\` when it is a real,
/// empty folder, then the marker. A run folder that still holds files keeps its marker, and its id is returned, so
/// the files stay known as Pack's. Other files in `_sdc` and `tmp\`, and every other entry in `displaced\` (an
/// author's folder, a folder with no marker), stay; files are never deleted from `displaced\`.
fn clear_interrupted(dirs: &Dirs) -> Result<Vec<String>, PackError> {
    let entries = |dir: &Path| -> Result<Vec<std::fs::DirEntry>, PackError> {
        std::fs::read_dir(dir)
            .map_err(io_at(dir))?
            .map(|e| e.map_err(io_at(dir)))
            .collect()
    };
    let remove = |p: &Path| match std::fs::remove_file(p) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_at(p)(e)),
        _ => Ok(()),
    };
    let is_file = |e: &std::fs::DirEntry| e.file_type().is_ok_and(|t| t.is_file());
    let staged = entries(&dirs.tmp)?;
    let mut kept = Vec::new();
    for marker in entries(&dirs.sdc)? {
        let name = marker.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|n| n.strip_prefix("run-"))
            .filter(|id| publish::is_run_id(id))
        else {
            continue;
        };
        let want = publish::marker_text(id);
        let pack_wrote = is_file(&marker)
            && marker
                .metadata()
                .is_ok_and(|m| m.len() == want.len() as u64)
            && std::fs::read(marker.path()).is_ok_and(|b| b == want.as_bytes());
        if !pack_wrote {
            continue;
        }
        for t in &staged {
            let n = t.file_name();
            // The whole id must match: a marker for `1-abc` never claims `1-abc-1`'s staging.
            let ours = n.to_str().and_then(publish::staged_run_id) == Some(id);
            if ours && is_file(t) {
                remove(&t.path())?;
            }
        }
        // Its folder goes only when it is a real folder with nothing in it (`remove_dir` fails otherwise).
        let folder = dirs.displaced.join(id);
        let gone = match std::fs::symlink_metadata(&folder) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => true,
            Ok(m) if m.is_dir() && !is_link(&m) => match std::fs::remove_dir(&folder) {
                Ok(()) => true,
                Err(e) => e.kind() == io::ErrorKind::NotFound,
            },
            _ => false,
        };
        if gone {
            remove(&marker.path())?;
        } else {
            kept.push(id.to_owned());
        }
    }
    Ok(kept)
}

/// What a verified run's folder in `displaced\` holds that Pack could have moved there: the folder and those names.
type KeptCopies = (PathBuf, Vec<String>);

/// What is in `displaced\`. Pack's copies: in the folder of a verified run (`runs`), the entries named as a file Pack
/// writes for the pack `base` (`record::owned`, which every recorded target and stale name is), one list per folder.
/// Everything else (any other entry in such a folder, any entry outside one, the entries of any other folder) is not
/// Pack's.
fn leftovers(
    displaced: &Path,
    runs: &[String],
    base: &str,
) -> Result<(Vec<KeptCopies>, Vec<PathBuf>), PackError> {
    let (mut kept, mut unknown) = (Vec::new(), Vec::new());
    for e in std::fs::read_dir(displaced).map_err(io_at(displaced))? {
        let e = e.map_err(io_at(displaced))?;
        if e.file_type().map_err(io_at(&e.path()))?.is_dir() {
            let ours = e
                .file_name()
                .to_str()
                .is_some_and(|n| runs.iter().any(|r| r == n));
            let dir = e.path();
            let mut copies = Vec::new();
            for f in std::fs::read_dir(&dir).map_err(io_at(&dir))? {
                let f = f.map_err(io_at(&dir))?;
                let name = f.file_name().to_str().map(str::to_owned);
                match name {
                    Some(n) if ours && record::owned(base, &n) => copies.push(n),
                    _ => unknown.push(f.path()),
                }
            }
            if !copies.is_empty() {
                copies.sort();
                kept.push((dir, copies));
            }
        } else {
            unknown.push(e.path());
        }
    }
    kept.sort();
    unknown.sort();
    Ok((kept, unknown))
}

// shortcut: re-linking `_sdc` between checks is out of scope (accepted limit 5),
// upgrade if a user reports another tool doing this during a pack.
/// Refuses `_sdc`, `_sdc\tmp` and `_sdc\displaced` when one is a link: a link would send Pack's writes and deletes
/// elsewhere. Checked at the start, before cleanup and before the first staged file.
fn refuse_links(sdc: &Path) -> Result<(), PackError> {
    for p in [sdc.to_path_buf(), sdc.join("tmp"), sdc.join("displaced")] {
        match std::fs::symlink_metadata(&p) {
            Ok(m) if is_link(&m) => {
                return Err(PackError::Usage(format!(
                    "{} is a link (a symlink or junction); Pack writes only into a real folder",
                    p.display()
                )))
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(io_at(&p)(e)),
            _ => {}
        }
    }
    Ok(())
}

/// Who a record says wrote a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrittenBy {
    Pack,
    Create,
    Unrecorded,
    /// Another pack record that could name the file can't be read, so it may be Create's.
    Unchecked,
}

/// One file of a pack record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recorded {
    pub file: String,
    pub by: WrittenBy,
    /// An archive `pack` replaces only when told to (Note OX).
    pub asks: bool,
}

/// Whether the person agreed to replace the archive `name`, and it is still as it was shown.
fn is_approved(approved: &[(String, Seen)], name: &str, path: &Path) -> bool {
    approved
        .iter()
        .any(|(a, seen)| a.eq_ignore_ascii_case(name) && is_still(path, seen))
}

/// Who wrote the listed file `f`, as the records tell it, and whether it is an archive Pack replaces only when told to.
fn written_by(dest: &Path, f: &FileEntry, claims: &record::OtherClaims) -> (WrittenBy, bool) {
    let disk = || hash_file(&dest.join(&f.file)).ok().flatten();
    let mut by = match writer_of(f, disk) {
        Some(Writer::Pack) => WrittenBy::Pack,
        Some(Writer::Create) => WrittenBy::Create,
        None => WrittenBy::Unrecorded,
    };
    if is_archive(&f.file) {
        match claims.peer_writer(&f.file, disk) {
            Some(Some(Writer::Create)) if by != WrittenBy::Create && claims.unchecked(&f.file) => {
                by = WrittenBy::Unchecked;
            }
            Some(Some(Writer::Create)) => by = WrittenBy::Create,
            Some(None) if by == WrittenBy::Pack => by = WrittenBy::Unrecorded,
            _ => {}
        }
    }
    let asks = is_archive(&f.file)
        && match by {
            WrittenBy::Pack => false,
            WrittenBy::Create | WrittenBy::Unchecked => true,
            WrittenBy::Unrecorded => !textures_only(&dest.join(&f.file)),
        };
    (by, asks)
}

/// The files `<dest>\_sdc\pack-<name>.json` lists, read and checked as [`pack`] does it, for a question asked before
/// packing: `None` without a record, and the error [`pack`] will end in for one that is a link, unreadable or not
/// valid. A link at `_sdc` itself is the caller's to check.
pub fn recorded_files(dest: &Path, name: &str) -> Result<Option<Vec<Recorded>>, PackError> {
    let path = dest
        .join("_sdc")
        .join(format!("pack-{}.json", name.to_ascii_lowercase()));
    let bad = |why: String| PackError::BadRecord(path.clone(), why);
    let mut bytes = Vec::new();
    let own;
    match record::open_entry(&path).map_err(io_at(&path))? {
        record::Opened::Nothing => return Ok(None),
        record::Opened::LinkOrFolder => {
            let link = std::fs::symlink_metadata(&path).is_ok_and(|m| is_link(&m));
            return Err(bad(match link {
                true => LINKED_RECORD.into(),
                false => "it is a folder".into(),
            }));
        }
        record::Opened::File(mut file, _) => {
            own = record::file_id(&file).ok();
            file.read_to_end(&mut bytes).map_err(io_at(&path))?;
        }
    }
    let record = record::validate(&bytes, name).map_err(bad)?;
    let claims = record::other_claims(
        std::fs::read_dir(dest.join(SDC)).map(|d| d.map(|e| e.map(|e| e.path()))),
        own,
        dest,
        record::Lookup::default(),
    );
    refuse_read_only_ahead(dest, &record.name, &record, None, || &claims)?;
    let files = record.files.into_iter().map(|f| {
        let (by, asks) = written_by(dest, &f, &claims);
        Recorded {
            file: f.file,
            by,
            asks,
        }
    });
    Ok(Some(files.collect()))
}

/// Why a record that is a link is refused (`BadRecord`).
const LINKED_RECORD: &str =
    "it is a link (a symlink or junction); Pack reads and replaces only a real file";

/// Whether `m` (from `symlink_metadata`) is a link: on Windows any reparse point, a junction included.
#[cfg(windows)]
pub(crate) fn is_link(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
pub(crate) fn is_link(m: &std::fs::Metadata) -> bool {
    m.file_type().is_symlink()
}

/// `p` canonicalised, in the plain form (see `plain`).
fn canon(p: &Path) -> io::Result<PathBuf> {
    Ok(plain(std::fs::canonicalize(p)?))
}

/// `p` made absolute through its nearest existing ancestor (canonicalised), with the rest appended: a destination
/// that does not exist yet still compares against the texture root.
fn resolve(p: &Path) -> io::Result<PathBuf> {
    let abs = std::path::absolute(p)?;
    let mut base = abs.as_path();
    let mut rest = Vec::new();
    loop {
        match std::fs::canonicalize(base) {
            Ok(c) => {
                let mut out = plain(c);
                for r in rest.iter().rev() {
                    out.push(r);
                }
                return Ok(out);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let (Some(name), Some(parent)) = (base.file_name(), base.parent()) else {
                    return Err(e);
                };
                rest.push(name.to_os_string());
                base = parent;
            }
            Err(e) => return Err(e),
        }
    }
}

/// `\\?\C:\x` as `C:\x` and `\\?\UNC\s\share\x` as `\\s\share\x`, so messages name the path the user knows; std adds
/// the long form itself where it needs it, and `publish` adds it for the tempfile calls. A path with a component the
/// plain form would change (a trailing dot or space, a device name) stays verbatim.
#[cfg(windows)]
fn plain(p: PathBuf) -> PathBuf {
    use std::path::Prefix;
    let mut parts = p.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return p;
    };
    let rest = parts.as_path();
    let odd = rest.components().any(|c| match c {
        Component::Normal(n) => {
            let s = n.to_string_lossy();
            s.ends_with(['.', ' ']) || is_device_name(&s)
        }
        _ => false,
    });
    if odd {
        return p;
    }
    let mut out = match prefix.kind() {
        Prefix::VerbatimDisk(d) => std::ffi::OsString::from(format!("{}:", d as char)),
        Prefix::VerbatimUNC(server, share) => {
            let mut s = std::ffi::OsString::from(r"\\");
            s.push(server);
            s.push(r"\");
            s.push(share);
            s
        }
        _ => return p,
    };
    out.push(rest.as_os_str());
    out.into()
}

#[cfg(not(windows))]
fn plain(p: PathBuf) -> PathBuf {
    p
}

/// `p`'s components in one form for comparing: a verbatim prefix as its ordinary one (`\\?\C:` as `c:`, `\\?\UNC\s\x`
/// as `\\s\x`), every component ASCII-lowercased. A verbatim path with a trailing-dot component compares as the
/// folder it names.
fn path_key(p: &Path) -> Vec<String> {
    use std::path::Prefix;
    p.components()
        .map(|c| {
            let mut s = match c {
                Component::Prefix(pre) => match pre.kind() {
                    Prefix::Disk(d) | Prefix::VerbatimDisk(d) => format!("{}:", d as char),
                    Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => format!(
                        r"\\{}\{}",
                        server.to_string_lossy(),
                        share.to_string_lossy()
                    ),
                    _ => c.as_os_str().to_string_lossy().into_owned(),
                },
                _ => c.as_os_str().to_string_lossy().into_owned(),
            };
            s.make_ascii_lowercase();
            s
        })
        .collect()
}

/// Whether `p` is `root` or inside it (see `path_key`).
fn within(p: &Path, root: &Path) -> bool {
    path_key(p).starts_with(&path_key(root))
}

fn same_path(a: &Path, b: &Path) -> bool {
    within(a, b) && within(b, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn over_reader_limit_by_one_byte_stays_loose() {
        let rel = Path::new(r"textures\a\b.dds");
        let classify = |rel, input_is_textures, size| {
            classify(Recipe::Pack, rel, input_is_textures, size, MAX_ENTRY)
        };
        assert_eq!(
            classify(rel, false, MAX_ENTRY as u64 + 1),
            Err(LooseReason::OverReaderLimit)
        );
        assert_eq!(
            classify(rel, false, MAX_ENTRY as u64),
            Ok(r"textures\a\b.dds".to_string())
        );
        // An input folder that is itself `textures` gets the prefix; names fold to ASCII lowercase.
        assert_eq!(
            classify(Path::new(r"Armor\Iron.DDS"), true, 10),
            Ok(r"textures\armor\iron.dds".to_string())
        );
        assert_eq!(
            classify(Path::new(r"meshes\a.dds"), false, 10),
            Err(LooseReason::NotTexture)
        );
    }

    #[test]
    fn file_count_limit_rolls_over() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        let tex = input.join("textures").join("f");
        std::fs::create_dir_all(&tex).unwrap();
        for i in 0..7 {
            std::fs::write(tex.join(format!("{i}.dds")), vec![i as u8; 100]).unwrap();
        }
        let opts = PackOptions {
            input,
            name: "X".into(),
            dest: dir.path().join("out"),
            max_size: DEFAULT_MAX_SIZE,
            keep_main_free: false,
            loader_plugin: false,
        };
        let mut hooks = Hooks {
            max_files: 3,
            ..Hooks::default()
        };
        let job = Job::pack(&opts);
        assert_eq!(job.recipe, Recipe::Pack);
        let r = pack_result(pack_impl(&job, &|| false, &mut |_| {}, None, &mut hooks)).unwrap();
        let files: Vec<usize> = r.archives.iter().map(|a| a.files).collect();
        assert_eq!(files, [3, 3, 1]);
        let names: Vec<&str> = r.archives.iter().map(|a| a.file_name.as_str()).collect();
        assert_eq!(names, ["X - Textures.bsa", "X.bsa", "X1 - Textures.bsa"]);
    }

    #[test]
    fn pack_walk_keeps_no_rule_accounting_and_create_does() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        std::fs::create_dir_all(input.join("textures")).unwrap();
        // Two parts, not one name with a `\` in it, which is what Unix would make of `textures\a.dds`.
        std::fs::write(input.join("textures").join("a.dds"), [1u8; 10]).unwrap();
        let opts = PackOptions {
            input: input.clone(),
            name: "X".into(),
            dest: dir.path().join("out"),
            max_size: DEFAULT_MAX_SIZE,
            keep_main_free: false,
            loader_plugin: false,
        };
        let mut job = Job::pack(&opts);
        let w = walk(&job, &input, false, &opts.dest, None, MAX_ENTRY).unwrap();
        assert_eq!(w.files.len(), 1);
        assert!(w.hits.is_none());
        job.recipe = Recipe::Create(Mode::Lz4);
        let w = walk(&job, &input, false, &opts.dest, None, MAX_ENTRY).unwrap();
        assert_eq!(w.files.len(), 1);
        assert!(w.hits.is_some());
    }

    /// Files of `on_disk` bytes each, listed with `walked` as their size at the walk.
    fn cands(dir: &Path, on_disk: &[usize], walked: &[u64]) -> Vec<Candidate> {
        on_disk
            .iter()
            .zip(walked)
            .enumerate()
            .map(|(i, (&n, &w))| {
                let path = dir.join(format!("{i}.dds"));
                std::fs::write(&path, vec![i as u8; n]).unwrap();
                Candidate {
                    path,
                    rel: PathBuf::from(format!(r"textures\{i}.dds")),
                    name: format!(r"textures\{i}.dds"),
                    size: w,
                }
            })
            .collect()
    }

    /// The batches `read_batch` makes, as index lists, with the read lengths checked.
    fn batches(c: &[Candidate], budget: u64) -> Vec<Vec<usize>> {
        let (mut out, mut carry, mut i) = (Vec::new(), None, 0);
        while i < c.len() {
            let reads = read_batch(Recipe::Pack, c, i, &mut carry, budget, MAX_ENTRY).unwrap();
            assert!(!reads.is_empty());
            for (k, r) in reads.iter().enumerate() {
                let want = std::fs::metadata(&c[i + k].path).unwrap().len();
                assert_eq!(r.as_ref().unwrap().len() as u64, want);
            }
            out.push((i..i + reads.len()).collect());
            i += reads.len();
        }
        assert!(carry.is_none());
        out
    }

    #[test]
    fn batches_follow_the_bytes_read() {
        let dir = tempfile::tempdir().unwrap();
        let c = cands(dir.path(), &[100, 100, 100], &[100, 100, 100]);
        assert_eq!(batches(&c, 200), [vec![0, 1], vec![2]], "200 bytes fit 200");
        assert_eq!(batches(&c, 199), [vec![0], vec![1], vec![2]]);
        // A file over the budget is a batch of its own, first or after others.
        let c = cands(dir.path(), &[300, 100], &[300, 100]);
        assert_eq!(batches(&c, 200), [vec![0], vec![1]]);
        let c = cands(dir.path(), &[100, 300, 50], &[100, 300, 50]);
        assert_eq!(batches(&c, 200), [vec![0], vec![1], vec![2]]);
        // Files that grew after the walk count at the size read, not the size listed.
        let c = cands(dir.path(), &[100, 100, 100], &[10, 10, 10]);
        assert_eq!(batches(&c, 150), [vec![0], vec![1], vec![2]]);
        // At most BATCH_FILES files.
        let n = BATCH_FILES + 6;
        let c = cands(dir.path(), &vec![1; n], &vec![1; n]);
        let sizes: Vec<usize> = batches(&c, BATCH_BYTES).iter().map(Vec::len).collect();
        assert_eq!(sizes, [BATCH_FILES, 6]);
    }

    #[test]
    fn an_oversized_file_is_returned_before_the_next_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let c = cands(dir.path(), &[300, 300, 10], &[300, 300, 10]);
        let mut carry = None;
        let first = read_batch(Recipe::Pack, &c, 0, &mut carry, 200, MAX_ENTRY).unwrap();
        assert_eq!(first.len(), 1);
        assert!(carry.is_none(), "the second file was read with the first");
        let second = read_batch(Recipe::Pack, &c, 1, &mut carry, 200, MAX_ENTRY).unwrap();
        assert_eq!(second.len(), 1);
        assert!(carry.is_none());
    }

    #[test]
    fn a_read_keeps_no_more_room_than_it_read() {
        // Listed at 1 000 000 bytes by the walk, 100 on disk now.
        let dir = tempfile::tempdir().unwrap();
        let c = cands(dir.path(), &[100], &[1_000_000]);
        let data = read_capped(Recipe::Pack, &c[0], MAX_ENTRY)
            .unwrap()
            .unwrap();
        assert_eq!(data.len(), 100);
        assert!(data.capacity() < 1000, "capacity {}", data.capacity());
    }

    #[test]
    fn lz4_frame_switches_at_the_limit() {
        // A 1000-byte pseudo-random run repeated: it compresses, so a frame of either kind holds several blocks.
        let mut s = 0x9E37_79B9_7F4A_7C15u64;
        let run: Vec<u8> = (0..1000)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                s as u8
            })
            .collect();
        // The descriptor's FLG byte (after the 4-byte magic) carries block independence as bit 0x20.
        // (`common::frame_is_independent` is the same check; a unit test cannot reach `tests/common`.)
        let independent = |f: &[u8]| {
            assert_eq!(f[0..4], [0x04, 0x22, 0x4D, 0x18], "LZ4 frame magic");
            f[4] & 0x20 != 0
        };
        for (len, want) in [
            (lz4f::INDEPENDENT_ABOVE, false),
            (lz4f::INDEPENDENT_ABOVE + 1, true),
        ] {
            assert_eq!(len, if want { 262_145 } else { 262_144 });
            let data: Vec<u8> = run.iter().copied().cycle().take(len).collect();
            let mut frame = Vec::new();
            lz4f::compress_entry(&data, &mut frame).unwrap();
            assert_eq!(
                independent(&frame),
                want,
                "{len} bytes: FLG {:#04x}",
                frame[4]
            );
            assert!(
                frame.len() < len / 4,
                "{len} bytes stored in {}",
                frame.len()
            );
            assert_eq!(lz4f::decompress_frame(&frame, len).unwrap(), data, "{len}");
        }
    }

    #[test]
    fn slot_names_are_the_literal_names() {
        let names = |k, textures| slot_names("X", SlotId { k, textures });
        let o = |a: &str, p: Option<&str>| (a.to_string(), p.map(str::to_string));
        assert_eq!(names(0, false), o("X.bsa", None));
        assert_eq!(names(0, true), o("X - Textures.bsa", None));
        assert_eq!(names(1, false), o("X1.bsa", Some("X1.esp")));
        assert_eq!(names(1, true), o("X1 - Textures.bsa", Some("X1.esp")));
        assert_eq!(names(2, false), o("X2.bsa", Some("X2.esp")));
        assert_eq!(names(2, true), o("X2 - Textures.bsa", Some("X2.esp")));
    }

    #[test]
    fn a_failed_or_stopped_publish_says_run_the_same_create_again() {
        let path = PathBuf::from(r"C:\out\X.bsa");
        let kept = PathBuf::from(r"C:\out\_sdc\displaced\1-a\X.bsa");
        let written = vec![("X1.bsa".to_string(), Op::Installed)];
        let failed = PackError::PublishFailed {
            path: path.clone(),
            kept_at: Some(kept.clone()),
            written: written.clone(),
            source: io::Error::other("held"),
        };
        let stopped = PackError::PublishStopped {
            path: path.clone(),
            kept_at: Some(kept.clone()),
            restored: true,
            not_back: None,
            written,
        };
        for e in [failed, stopped] {
            let text = CreateError::Pack(e).to_string();
            assert!(
                text.ends_with("Run the same create again to finish."),
                "{text}"
            );
            assert!(!text.contains("Pack"), "{text}");
            assert!(text.contains(r#"Already installed: ["X1.bsa"]."#), "{text}");
            assert!(text.contains(&kept.display().to_string()), "{text}");
        }
        // Every other error keeps Pack's text.
        assert_eq!(
            CreateError::Pack(PackError::Cancelled).to_string(),
            "cancelled"
        );
    }

    #[test]
    fn sizes_just_below_a_unit_take_the_unit() {
        assert_eq!(size_text((1 << 20) - 1), "1.0 MiB");
        assert_eq!(size_text((1 << 30) - 1), "1.00 GiB");
        assert_eq!(size_text(1000 << 10), "1000.0 KiB");
    }

    #[test]
    fn nothing_to_pack_says_excluded_only_of_what_was_excluded() {
        let loose = |reason| Loose {
            rel: PathBuf::from(r"a\b.dds"),
            reason,
        };
        let text = |l: &[Loose]| nothing_text(Path::new("Mod"), l);
        let excluded = loose(LooseReason::Excluded);
        let root = loose(LooseReason::AtRoot);
        assert!(text(&[excluded.clone(), root]).ends_with("Mod is excluded"));
        // Refused alone: the file is there.
        let refused = text(&[loose(LooseReason::Name(NameError::NotAscii))]);
        assert!(refused.ends_with("Mod can be packed"), "{refused}");
        let mixed = text(&[excluded, loose(LooseReason::OverReaderLimit)]);
        assert!(
            mixed.ends_with("is excluded or cannot be packed"),
            "{mixed}"
        );
    }

    #[test]
    fn a_second_file_with_one_stored_name_stays_loose() {
        let c = |rel: &str, name: &str| Candidate {
            path: PathBuf::from(rel),
            rel: PathBuf::from(rel),
            name: name.into(),
            size: 1,
        };
        let mut loose = Vec::new();
        let kept = fill_order(
            Recipe::Pack,
            vec![
                c(r"textures\b.dds", r"textures\b.dds"),
                c(r"Textures\A.dds", r"textures\a.dds"),
                c(r"textures\a.dds", r"textures\a.dds"),
            ],
            &mut loose,
        );
        let names: Vec<&Path> = kept.iter().map(|k| k.rel.as_path()).collect();
        // L169: the line names the file that was packed.
        let why = loose[0].reason.to_string();
        assert!(why.contains(r"Textures\A.dds"), "{why}");
        assert_eq!(
            names,
            [Path::new(r"Textures\A.dds"), Path::new(r"textures\b.dds")]
        );
        assert_eq!(
            loose,
            [Loose {
                rel: PathBuf::from(r"textures\a.dds"),
                reason: LooseReason::Name(NameError::Duplicate(r"Textures\A.dds".into()))
            }]
        );
    }

    /// Q184: the network-share forms, which no run on a local disk reaches.
    #[test]
    #[cfg(windows)]
    fn network_share_paths_are_shown_and_compared_in_one_form() {
        for (from, shown) in [
            (r"\\?\UNC\server\share\x", r"\\server\share\x"),
            (r"\\?\C:\x", r"C:\x"),
            (r"\\server\share\x", r"\\server\share\x"),
            // A part the plain form would change keeps the verbatim one.
            (r"\\?\UNC\server\share\x.", r"\\?\UNC\server\share\x."),
        ] {
            assert_eq!(plain(from.into()).as_os_str(), shown, "{from}");
        }
        let key = |p| path_key(Path::new(p));
        assert_eq!(key(r"\\?\UNC\Server\Share\X"), key(r"\\server\share\x"));
        assert_eq!(key(r"\\server\share\x")[0], r"\\server\share");
        assert_ne!(key(r"\\server\share\x"), key(r"\\server\other\x"));
    }

    #[test]
    fn slots_default_and_keep_main_free() {
        let first = |keep_main_free| {
            std::iter::successors(Some(PACK_FIRST_SLOT), move |&s| {
                Some(pack_next_slot(s, keep_main_free))
            })
            .take(6)
            .map(|s| slot_names("Mod", s))
            .collect::<Vec<_>>()
        };
        let o = |a: &str, p: Option<&str>| (a.to_string(), p.map(str::to_string));
        assert_eq!(
            first(false),
            [
                o("Mod - Textures.bsa", None),
                o("Mod.bsa", None),
                o("Mod1 - Textures.bsa", Some("Mod1.esp")),
                o("Mod1.bsa", Some("Mod1.esp")),
                o("Mod2 - Textures.bsa", Some("Mod2.esp")),
                o("Mod2.bsa", Some("Mod2.esp")),
            ]
        );
        assert_eq!(
            first(true),
            [
                o("Mod - Textures.bsa", None),
                o("Mod1 - Textures.bsa", Some("Mod1.esp")),
                o("Mod1.bsa", Some("Mod1.esp")),
                o("Mod2 - Textures.bsa", Some("Mod2.esp")),
                o("Mod2.bsa", Some("Mod2.esp")),
                o("Mod3 - Textures.bsa", Some("Mod3.esp")),
            ]
        );
    }
}
