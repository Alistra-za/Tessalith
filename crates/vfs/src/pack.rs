//! Pack: puts the `.dds` files under `textures\` of a folder into Skyrim SE BSAs (Note IK). Discovery and the fill
//! live here, the record in `record`, the publish sequence in `publish`. The pipeline asks a `Recipe` wherever a
//! second packer differs (Note IL6).
mod publish;
mod record;

use crate::bsa::MAX_ENTRY;
use crate::bsa_write::{
    check_name, write_archive, Body, Entry, Layout, NameError, Tally, MAX_FILES,
};
pub(crate) use publish::{file_form, new_temp};
use publish::{Dirs, RecordFile, Run, Stale, Target};
use rayon::prelude::*;
use record::{hash_file, tuple_of, Record, Tuple};
use sha2::{Digest, Sha256};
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
    if f >= KIB * KIB * KIB {
        format!("{:.2} GiB", f / (KIB * KIB * KIB))
    } else if f >= KIB * KIB {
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
    #[error("{}: the pack record is not valid ({why}); move or delete it, then pack again", .0.display(), why = .1)]
    BadRecord(PathBuf, String),
    #[error("another Pack is writing to {}", .0.display())]
    Busy(PathBuf),
    /// Publishing had started: `written` lists what was already done, per file. Pack did not replace `path`. When Pack
    /// had moved the file at `path` aside, `kept_at` names that copy (inside `_sdc\displaced\`), which Pack keeps
    /// either way, and `restored` says whether a hard link also put it back at `path`.
    #[error("{} changed while Pack was publishing, so Pack did not replace it.{} {} Pack again to finish",
            path.display(),
            kept_text(kept_at.as_deref(), *restored, path),
            done_text(written))]
    PublishStopped {
        path: PathBuf,
        kept_at: Option<PathBuf>,
        restored: bool,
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
/// when the hard link succeeded).
fn kept_text(kept_at: Option<&Path>, restored: bool, path: &Path) -> String {
    let Some(k) = kept_at else {
        return String::new();
    };
    let back = if restored {
        format!("Pack also put it back at {}.", path.display())
    } else {
        format!("It was not put back at {}.", path.display())
    };
    format!(
        " The file Pack had moved from there is kept at {}. {back}",
        k.display()
    )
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
    let device = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let numbered = |p: &str| {
        device
            .strip_prefix(p)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit() && n != "0")
    };
    ["CON", "PRN", "AUX", "NUL"].contains(&device.as_str()) || numbered("COM") || numbered("LPT")
}

/// A name every archive and plugin name is built from (Note IK2): ASCII, a valid Windows file name, and never one
/// that makes `<name>1.esp` a device name.
pub fn check_pack_name(name: &str) -> Result<(), String> {
    let err = |why: &str| Err(format!("the name {name:?} {why}"));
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
    if is_device_name(name) {
        return err("is a name Windows reserves for a device");
    }
    if name.eq_ignore_ascii_case("COM") || name.eq_ignore_ascii_case("LPT") {
        return err("would make a split archive's plugin a device name (COM1, LPT1)");
    }
    Ok(())
}

/// Bytes, or a number with K, M or G (1024-based, any case).
pub fn parse_size(s: &str) -> Result<u64, String> {
    let t = s.trim();
    let (num, unit) = match t.as_bytes().last() {
        Some(b'k' | b'K') => (&t[..t.len() - 1], 1u64 << 10),
        Some(b'm' | b'M') => (&t[..t.len() - 1], 1 << 20),
        Some(b'g' | b'G') => (&t[..t.len() - 1], 1 << 30),
        _ => (t, 1),
    };
    let too_big = || format!("{s:?} is over the {MAX_MAX_SIZE}-byte limit of an archive");
    if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "{s:?} is not a size: give bytes, or a whole number with K, M or G"
        ));
    }
    let v = num
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(unit))
        .ok_or_else(too_big)?;
    if v == 0 {
        return Err("the size must be more than 0".into());
    }
    if v > MAX_MAX_SIZE {
        return Err(too_big());
    }
    Ok(v)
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

/// Archive `i`'s file name and the plugin that loads it (`None` for the two that load beside `<name>.esp`).
pub fn slot(name: &str, i: usize, keep_main_free: bool) -> (String, Option<String>) {
    let s = (0..i).fold(PACK_FIRST_SLOT, |s, _| pack_next_slot(s, keep_main_free));
    slot_names(name, s)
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

/// What differs between the two packers. Every place the pipeline branches on it: the textures root (the
/// destination check and the loose-copy warning), `classify`, `fill_order`, `compress_one`, and in `Job` the slot
/// sequence, a slot's layout and its file flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recipe {
    /// The `.dds` files under `textures\`, LZ4 in `Layout::TEXTURES` (Note IK).
    Pack,
}

/// One run: the fields of `PackOptions`, and the recipe.
pub(crate) struct Job {
    input: PathBuf,
    name: String,
    dest: PathBuf,
    max_size: u64,
    keep_main_free: bool,
    loader_plugin: bool,
    recipe: Recipe,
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
        }
    }

    /// The slot a run opens first.
    fn first_slot(&self) -> SlotId {
        match self.recipe {
            Recipe::Pack => PACK_FIRST_SLOT,
        }
    }

    /// The slot that opens when a file does not fit the open one.
    fn next_slot(&self, open: SlotId) -> SlotId {
        match self.recipe {
            Recipe::Pack => pack_next_slot(open, self.keep_main_free),
        }
    }

    /// A slot's layout, fixed when it opens so the size count is exact while it fills.
    fn layout(&self, slot: SlotId) -> Layout {
        match (self.recipe, slot) {
            (Recipe::Pack, _) => Layout::TEXTURES,
        }
    }

    /// The header's file flags for the archive of a slot that is closing with `tally`.
    fn file_flags(&self, tally: &Tally) -> u16 {
        match self.recipe {
            Recipe::Pack => tally.layout().file_flags,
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
    pub max_entry: Option<usize>,
    pub max_files: Option<usize>,
    /// The first run id tried (its folder in `_sdc\displaced\` may already exist).
    pub run_id: Option<String>,
}

#[cfg(feature = "fault-inject")]
impl Default for TestHooks {
    fn default() -> Self {
        Self {
            fault: Fault::None,
            max_entry: None,
            max_files: None,
            run_id: None,
        }
    }
}

/// Test parameters `pack` runs with: no fault, the reader's limits, a run id from the clock.
struct Hooks {
    #[cfg(feature = "fault-inject")]
    fault: Fault,
    max_entry: usize,
    max_files: usize,
    run_id: Option<String>,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            #[cfg(feature = "fault-inject")]
            fault: Fault::None,
            max_entry: MAX_ENTRY,
            max_files: MAX_FILES,
            run_id: None,
        }
    }
}

impl Hooks {
    /// The run reached `step`; `sdc` is `<dest>\_sdc`.
    fn at(&mut self, step: Step, sdc: &Path) {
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

/// Packs `opts.input` into `opts.dest`. `cancelled` is polled between files until publishing starts; `progress` is
/// called once per file read.
pub fn pack(
    opts: &PackOptions,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(Progress),
) -> Result<PackReport, PackError> {
    pack_impl(&Job::pack(opts), cancelled, progress, &mut Hooks::default())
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
    let mut h = Hooks {
        fault: hooks.fault,
        ..Hooks::default()
    };
    if let Some(n) = hooks.max_entry {
        h.max_entry = n;
    }
    if let Some(n) = hooks.max_files {
        h.max_files = n;
    }
    h.run_id = hooks.run_id;
    pack_impl(&Job::pack(opts), cancelled, progress, &mut h)
}

fn pack_impl(
    job: &Job,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(Progress),
    hooks: &mut Hooks,
) -> Result<PackReport, PackError> {
    // 1. Everything that can be refused is refused before a file is touched.
    check_pack_name(&job.name).map_err(PackError::Usage)?;
    if !(1..=MAX_MAX_SIZE).contains(&job.max_size) {
        return Err(PackError::Usage(format!(
            "the archive size cap must be 1 to {MAX_MAX_SIZE} bytes"
        )));
    }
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
    if std::fs::metadata(&job.dest).is_ok_and(|m| !m.is_dir()) {
        return Err(PackError::Usage(format!(
            "{} is a file, not a folder",
            job.dest.display()
        )));
    }
    // The one texture root, used here and by the walk.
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
    };
    let dest = resolve(&job.dest).map_err(io_at(&job.dest))?;
    if within(&dest, &root) {
        return Err(PackError::Usage(
            "the destination is inside the textures being packed".into(),
        ));
    }
    let sdc = dest.join(SDC);
    refuse_links(&sdc)?;
    std::fs::create_dir_all(&sdc).map_err(io_at(&sdc))?;
    let dirs = Dirs::new(canon(&dest).map_err(io_at(&dest))?);

    // 2. The lock lives until this function returns; the OS drops it when a killed process ends.
    let lock_path = dirs.sdc.join("pack.lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(io_at(&lock_path))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Err(PackError::Busy(dirs.dest.clone())),
        Err(std::fs::TryLockError::Error(e)) => return Err(io_at(&lock_path)(e)),
    }

    // 3. The record, before any cleanup; its spelling of the name names every output.
    let record_path = dirs
        .sdc
        .join(format!("pack-{}.json", job.name.to_ascii_lowercase()));
    // A link at the record is never read through or replaced (the write re-checks).
    match std::fs::symlink_metadata(&record_path) {
        Ok(m) if is_link(&m) => {
            return Err(PackError::BadRecord(record_path, LINKED_RECORD.into()))
        }
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(io_at(&record_path)(e)),
        _ => {}
    }
    let (record, found) = match std::fs::read(&record_path) {
        Ok(b) => {
            let r = record::validate(&b, &job.name)
                .map_err(|why| PackError::BadRecord(record_path.clone(), why))?;
            (Some(r), Some(b))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (None, None),
        Err(e) => return Err(io_at(&record_path)(e)),
    };
    let base = record
        .as_ref()
        .map_or(job.name.as_str(), |r| r.name.as_str())
        .to_owned();

    // 5. The walk, before any cleanup.
    let same = same_path(&dirs.dest, &input);
    let mut walk = walk(
        job.recipe,
        &input,
        input_is_textures,
        &dirs.dest,
        record.as_ref().filter(|_| same),
        hooks.max_entry,
    )?;
    hooks.at(Step::AfterWalk, &dirs.sdc);
    if walk.files.is_empty() {
        return Err(PackError::NothingToPack {
            input,
            loose: walk.loose,
        });
    }

    // 4. A killed run's staging goes; what it moved aside stays and is reported. Then this run claims its own id.
    for d in [&dirs.tmp, &dirs.displaced] {
        std::fs::create_dir_all(d).map_err(io_at(d))?;
    }
    refuse_links(&dirs.sdc)?;
    let runs = clear_interrupted(&dirs)?;
    let (leftovers, unknown) = leftovers(&dirs.displaced, &runs, &base)?;
    // Declared before every staged file, so it drops after them (it removes its marker and empty folder).
    let run = Run::start(&dirs, hooks.run_id.as_deref()).map_err(io_at(&dirs.displaced))?;

    // 6. Fail fast on a recorded file someone changed.
    if let Some(r) = &record {
        for f in &r.files {
            let path = dirs.dest.join(&f.file);
            if let Some(t) = hash_file(&path).map_err(io_at(&path))? {
                if !f.accepted.contains(&t) {
                    return Err(PackError::Foreign(path));
                }
            }
        }
    }

    // 7-9. Compress in fill order and fill the slots (the first staged file is written below).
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
            return Err(PackError::Cancelled);
        }
        let reads = read_batch(&walk.files, i, &mut carry, BATCH_BYTES, max_entry)?;
        let j = i + reads.len();
        let batch = &walk.files[i..j];
        let bodies: Vec<_> = batch
            .par_iter()
            .zip(reads)
            .map(|(c, data)| compress_one(job.recipe, c, data))
            .collect();
        for (c, body) in batch.iter().zip(bodies) {
            if cancelled() {
                return Err(PackError::Cancelled);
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

    // 10. The final check.
    if fill.packed == 0 {
        return Err(PackError::NothingToPack {
            input,
            loose: walk.loose,
        });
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
        return Err(PackError::Usage(format!(
            "{n} is a name Windows reserves for a device"
        )));
    }
    let summary: Vec<ArchiveSummary> = archives
        .iter()
        .map(|a| ArchiveSummary {
            file_name: a.name.clone(),
            bytes: a.tuple.size,
            files: a.lz4 + a.stored,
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
    let mut targets = Vec::with_capacity(staged.len());
    for (name, temp, new) in staged {
        let path = dirs.dest.join(&name);
        let matched = match hash_file(&path).map_err(io_at(&path))? {
            None => None,
            Some(t) if recorded(&name).is_some_and(|f| f.accepted.contains(&t)) => Some(t),
            Some(_) => return Err(PackError::Foreign(path)),
        };
        targets.push(Target {
            name,
            temp,
            new,
            matched,
        });
    }
    // Stale: recorded files this run does not write; plugins go first, so an interrupted run never leaves a plugin
    // whose archives are gone.
    let mut stale_files: Vec<&record::FileEntry> = record
        .iter()
        .flat_map(|r| &r.files)
        .filter(|f| !targets.iter().any(|t| t.name.eq_ignore_ascii_case(&f.file)))
        .collect();
    stale_files.sort_by_key(|f| !f.file.to_ascii_lowercase().ends_with(".esp"));
    let mut stale = Vec::with_capacity(stale_files.len());
    for f in stale_files {
        let path = dirs.dest.join(&f.file);
        let (keep, present) = match hash_file(&path).map_err(io_at(&path))? {
            None => (f.accepted.clone(), false),
            Some(t) if f.accepted.contains(&t) => (vec![t], true),
            Some(_) => return Err(PackError::Foreign(path)),
        };
        stale.push(Stale {
            name: f.file.clone(),
            keep,
            present,
        });
    }
    if cancelled() {
        return Err(PackError::Cancelled);
    }

    // 11. Publish; cancel is ignored from here on.
    let record_file = RecordFile {
        path: record_path,
        found,
    };
    let removed = publish::publish(&dirs, &run, &base, targets, stale, &record_file, hooks)?;

    // 12. Warnings.
    let mut warnings = Vec::new();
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
        warnings.push(format!(
            "these archives load only beside a plugin named {base}.esp, .esm or .esl"
        ));
    }
    if same {
        warnings.push(format!(
            "the loose copies in {} override the archives in game; remove them from the upload",
            root.display()
        ));
    }
    drop(run);
    drop(lock);
    Ok(PackReport {
        packed_archive_bytes: summary.iter().map(|a| a.bytes).sum(),
        archives: summary,
        plugins,
        removed,
        loose: walk.loose,
        packed_loose_bytes: packed_bytes,
        warnings,
    })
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
}

/// Lists `input`: files to pack (by the recipe's `classify`) and loose files with their reasons. `_sdc` folders and
/// a destination inside the input are skipped silently; `outputs` (the record, when the destination is the input)
/// names Pack's own files at the top.
fn walk(
    recipe: Recipe,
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
        match classify(recipe, &rel, input_is_textures, size.len(), max_entry) {
            Ok(name) => files.push(Candidate {
                path: e.into_path(),
                rel,
                name,
                size: size.len(),
            }),
            Err(reason) => loose.push(Loose { rel, reason }),
        }
    }
    Ok(Walk {
        files: fill_order(recipe, files, &mut loose),
        loose,
    })
}

/// `files` in the recipe's fill order (Pack: by stored name); a second file with the same stored name goes to
/// `loose`.
fn fill_order(recipe: Recipe, mut files: Vec<Candidate>, loose: &mut Vec<Loose>) -> Vec<Candidate> {
    match recipe {
        Recipe::Pack => files.sort_by(|a, b| a.name.cmp(&b.name)),
    }
    let mut kept: Vec<Candidate> = Vec::with_capacity(files.len());
    for c in files {
        if kept.last().is_some_and(|k| k.name == c.name) {
            loose.push(Loose {
                rel: c.rel,
                reason: LooseReason::Name(NameError::Duplicate),
            });
        } else {
            kept.push(c);
        }
    }
    kept
}

/// The stored name of the file at `rel` (relative to the input folder, which is itself `textures` when
/// `input_is_textures`), or why it stays loose. Pack takes the `.dds` files under `textures\`.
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
            let is_dds = rel
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("dds"));
            if !is_dds || !name.starts_with("textures\\") {
                return Err(LooseReason::NotTexture);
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
/// walk).
fn read_capped(c: &Candidate, max_entry: usize) -> Result<Option<Vec<u8>>, PackError> {
    let f = File::open(&c.path).map_err(io_at(&c.path))?;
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
            None => read_capped(&cands[start + reads.len()], max_entry)?,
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

/// The body of one file read by `read_batch`: the bytes the archive stores and how (Pack: one LZ4 frame). `None`
/// passes through (the file stays loose).
fn compress_one(
    recipe: Recipe,
    c: &Candidate,
    data: Option<Vec<u8>>,
) -> Result<Option<(Vec<u8>, Body)>, PackError> {
    let Some(data) = data else {
        return Ok(None);
    };
    match recipe {
        Recipe::Pack => {
            // The length read, which is the length the entry declares, not the size the walk saw.
            let frame = lz4_frame(&data).map_err(|e| PackError::Compress {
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

/// An entry decoding to more than this many bytes is stored as an LZ4 frame of independent 64 KiB blocks, which the
/// Faster Archives mod decodes in parallel; up to it the entry keeps `lz4f::compress_frame` (owner, "Default on cheaper
/// form, 3.3"; Note IK10).
pub(crate) const INDEPENDENT_ABOVE: usize = 256 * 1024;

/// One LZ4 frame of `data` by the IK10 rule: independent blocks above `INDEPENDENT_ABOVE` bytes.
pub(crate) fn lz4_frame(data: &[u8]) -> Result<Vec<u8>, lz4f::Error> {
    let mut frame = Vec::new();
    let compress = if data.len() > INDEPENDENT_ABOVE {
        lz4f::compress_frame_independent
    } else {
        lz4f::compress_frame
    };
    compress(data, &mut frame)?;
    Ok(frame)
}

/// A finished archive in `_sdc\tmp\`: its slot, and how many of its files are LZ4 frames and stored.
struct Archive {
    name: String,
    temp: TempPath,
    tuple: Tuple,
    slot: SlotId,
    lz4: usize,
    stored: usize,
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
                self.slot = self.job.next_slot(self.slot);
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

/// Refuses `_sdc`, `_sdc\tmp` and `_sdc\displaced` when one is a link: a link would send Pack's writes and deletes
/// elsewhere. Checked at the start, before cleanup and before the first staged file.
///
/// shortcut (accepted limit 5): `_sdc` is Pack's private folder while `pack.lock` is held, so a link made there by
/// another program between these checks is out of scope; one present at the start is refused. Upgrade if a user
/// reports another tool re-linking `_sdc` during a pack.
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
        let r = pack_impl(&job, &|| false, &mut |_| {}, &mut hooks).unwrap();
        let files: Vec<usize> = r.archives.iter().map(|a| a.files).collect();
        assert_eq!(files, [3, 3, 1]);
        let names: Vec<&str> = r.archives.iter().map(|a| a.file_name.as_str()).collect();
        assert_eq!(names, ["X - Textures.bsa", "X.bsa", "X1 - Textures.bsa"]);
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
            let reads = read_batch(c, i, &mut carry, budget, MAX_ENTRY).unwrap();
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
        let first = read_batch(&c, 0, &mut carry, 200, MAX_ENTRY).unwrap();
        assert_eq!(first.len(), 1);
        assert!(carry.is_none(), "the second file was read with the first");
        let second = read_batch(&c, 1, &mut carry, 200, MAX_ENTRY).unwrap();
        assert_eq!(second.len(), 1);
        assert!(carry.is_none());
    }

    #[test]
    fn a_read_keeps_no_more_room_than_it_read() {
        // Listed at 1 000 000 bytes by the walk, 100 on disk now.
        let dir = tempfile::tempdir().unwrap();
        let c = cands(dir.path(), &[100], &[1_000_000]);
        let data = read_capped(&c[0], MAX_ENTRY).unwrap().unwrap();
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
        for (len, want) in [(INDEPENDENT_ABOVE, false), (INDEPENDENT_ABOVE + 1, true)] {
            assert_eq!(len, if want { 262_145 } else { 262_144 });
            let data: Vec<u8> = run.iter().copied().cycle().take(len).collect();
            let frame = lz4_frame(&data).unwrap();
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
        assert_eq!(
            names,
            [Path::new(r"Textures\A.dds"), Path::new(r"textures\b.dds")]
        );
        assert_eq!(
            loose,
            [Loose {
                rel: PathBuf::from(r"textures\a.dds"),
                reason: LooseReason::Name(NameError::Duplicate)
            }]
        );
    }
}
