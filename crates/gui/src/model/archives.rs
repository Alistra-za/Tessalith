//! The Archives view's state (Note IL4): one Skyrim SE archive opened for browsing, and the Create tab's draft. The
//! "archive-open" worker opens it, builds the folder tree and the sorted order, then reads every file's sizes in
//! blocks; the "archive-extract" worker runs one extract (`vfs::archive::extract`) and the "archive-create" worker one
//! create (`vfs::archive::create`). `poll` only drains their channels and the picker.
use super::code_text::counted;
use super::export::Pace;
use super::picker::{PickerKind, PickerPurpose, PickerSpec};
use eframe::egui;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use vfs::archive::{
    check_exclude, create, exclude_key, excluded, extract, game_path, rule_hint, rule_key, Archive,
    CreateError, CreateOptions, CreateReport, ExtractError, ExtractOptions, ExtractReport, Fate,
    ForeignFile, LeftOut, Mode, NotWritten, Overwrite, Progress, RuleHit, RuleKind, Scope, Sizes,
    Survey, Why,
};
use vfs::pack::{
    check_pack_name, default_name, parse_size_in, ArchiveSummary, ForeignWhy, Loose, LooseReason,
    PackError, SizeError, SizeUnit, DEFAULT_MAX_SIZE,
};

/// Files whose sizes go to the page in one message.
const SIZES_BLOCK: usize = 4096;
/// What a reader that ended before the archive landed leaves on the page.
pub const STOPPED: &str = "the archive could not be opened (the reader stopped)";
/// The title of the Open archive… file dialog.
pub const PICK_TITLE: &str = "Open a BSA archive";
/// The title of the extract destination's folder dialog.
pub const EXTRACT_TITLE: &str = "Extract to";
/// What an extract worker that ended without its result leaves.
pub const JOB_STOPPED: &str = "the extract stopped";
/// Why the Extract button is off.
pub const NO_ARCHIVE: &str = "Open an archive first";
pub const FILTER_SHOWS_NOTHING: &str = "The filter shows no files";
pub const FOLDER_HAS_NO_FILES: &str = "This folder has no files";
pub const EMPTY_ARCHIVE: &str = "The archive has no files";
pub const JOB_RUNNING: &str = "An archive job is running";
/// Told for each Mod folder choice thrown away for a job (Note QG3).
pub const CHOICE_DROPPED: &str =
    "an archive job was starting or running, so the folder choice was not used";
pub const OVERWRITE_FIRST: &str = "Overwrite or dismiss the files listed below first.";
/// What a create worker that ended without its result leaves.
pub const CREATE_STOPPED: &str = "the create stopped";
/// Why Create is off (with the name's, the size's and a rule's own errors, and the reasons above).
pub const NO_INPUT: &str = "Choose a folder to pack";
pub const NO_DEST: &str = "Choose where the archives go";
/// A look at a disk that the form waits for.
pub const CHECKING: &str = "Checking the folder…";
/// The Split archives at field's errors, one message per `vfs::pack::SizeError` the field can reach (Note IW3);
/// `FractionalBytes` needs a bare number in bytes, so it shares `SIZE_FORMAT`.
pub const SIZE_EMPTY: &str = "Enter a size in GiB, for example 1.5";
pub const SIZE_FORMAT: &str = "Enter the size as a number in GiB, for example 1.5";
pub const SIZE_NOT_POSITIVE: &str = "Enter a size above 0 GiB, for example 1.5";
pub const SIZE_OVER: &str = "An archive cannot be larger than 2 GiB";
/// The size field's label, and the name its messages call it by.
pub const SIZE_LABEL: &str = "Split archives at";
/// What Browse says for an archive opened in a running Create's destination.
pub const BEING_CREATED: &str =
    "Archives are being created in this folder. Open it when the run is done.";
/// The Leave out a file… answers that add nothing.
pub const OUTSIDE_INPUT: &str = "Only files in the folder being packed can be left out";
/// What a pick of a file directly in the folder says: Create never packs those, so there is nothing to leave out.
pub const ROOT_LEVEL_PICK: &str =
    "Files directly in the folder are never packed; no need to leave this one out.";
/// What a pick that is not a regular file says (a link, a folder, a missing or unreadable path): only a regular file is packed.
pub const NOT_A_FILE_PICK: &str = "Choose a regular file to leave out.";

/// What a picked path is, looked at without following a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeafKind {
    File,
    Link,
    Folder,
    Missing,
}

impl LeafKind {
    fn of(path: &Path) -> LeafKind {
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.is_file() && !unopenable_reparse_point(path, &m) => LeafKind::File,
            Ok(m) if m.is_dir() => LeafKind::Folder,
            Ok(_) => LeafKind::Link,
            Err(_) => LeafKind::Missing,
        }
    }
}

/// Windows calls an AF_UNIX socket a file: a reparse point no open follows, unlike a cloud or dedup file, which Create
/// packs (Note IL6).
#[cfg(windows)]
fn unopenable_reparse_point(path: &Path, m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    m.file_attributes() & REPARSE_POINT != 0 && no_open_follows(path)
}

#[cfg(windows)]
fn no_open_follows(path: &Path) -> bool {
    // ERROR_CANT_ACCESS_FILE, what a socket's open gives; a lock or a denial is not it.
    std::fs::File::open(path).is_err_and(|e| e.raw_os_error() == Some(1920))
}

#[cfg(not(windows))]
fn unopenable_reparse_point(_: &Path, _: &std::fs::Metadata) -> bool {
    false
}

/// A picked file's row when a still-pack pattern matches it.
pub const EXCEPTED: &str = "a still-pack pattern matches this file; it is still left out";

/// The Split archives at field (owner, 2026-12-01: "written as gb with a failure over 2", and 2 means the real maximum
/// less a margin), read by `vfs::pack::parse_size_in` with a bare number in GiB (1 GiB is 1,073,741,824 bytes; Note
/// IW3): a decimal with `.` or `,`, an optional K, M or G after it, rounded to the nearest byte. A value above
/// `DEFAULT_MAX_SIZE` and at most 2 GiB gives `DEFAULT_MAX_SIZE`, so "2", "2.0", " 2 " and "1.99" all give
/// 2,115,271,393, and "1.2" gives 1,288,490,189. Each refusal has its own `SIZE_*` message.
pub fn max_size_from_gb(text: &str) -> Result<u64, String> {
    parse_size_in(text, SizeUnit::GiB).map_err(|e| {
        match e {
            SizeError::Empty => SIZE_EMPTY,
            // A bare number is in GiB here, so a fraction of a byte cannot come back; the arm keeps the match whole.
            SizeError::NotANumber | SizeError::FractionalBytes => SIZE_FORMAT,
            SizeError::NotPositive => SIZE_NOT_POSITIVE,
            SizeError::TooBig => SIZE_OVER,
        }
        .to_owned()
    })
}

/// A size text for a message: a bare number is in GiB (Note IW3), so it gets the unit; one with a typed suffix
/// (`1900M`) is shown as typed.
fn with_unit(text: &str) -> String {
    let t = text.trim();
    if t.ends_with(|c: char| c.is_ascii_digit()) {
        format!("{t} GiB")
    } else {
        t.to_owned()
    }
}

/// The smallest GiB text, with at most 4 decimals, that `max_size_from_gb` accepts and that holds `bytes`; `None` when
/// no value up to 2 does. The cap's own bytes come from the parser, so the recommendation never undershoots.
fn smallest_gb_that_fits(bytes: u64) -> Option<String> {
    const TEN_THOUSANDTHS: u64 = 10_000;
    let start = ((bytes as u128 * TEN_THOUSANDTHS as u128) >> 30) as u64;
    (start..=2 * TEN_THOUSANDTHS).find_map(|n| {
        let text = format!("{}.{:04}", n / TEN_THOUSANDTHS, n % TEN_THOUSANDTHS);
        let text = text.trim_end_matches('0').trim_end_matches('.');
        matches!(max_size_from_gb(text), Ok(b) if b >= bytes).then(|| text.to_owned())
    })
}

/// Create's too-big message in the field's unit. `cap_text` is the Split archives at text the run started with, so a
/// later edit of the field does not change it.
pub fn too_big_text(name: &str, packed: u64, cap_text: &str) -> String {
    let needs = vfs::pack::too_big_needs(name, packed);
    let fit = smallest_gb_that_fits(needs);
    let own = fit
        .clone()
        .unwrap_or_else(|| format!("{:.2}", needs as f64 / (1u64 << 30) as f64));
    let fix = match fit {
        Some(v) => format!("Set \"{SIZE_LABEL}\" to {v} or more, or leave that file out."),
        None => "No archive the game loads can hold it; leave that file out.".to_owned(),
    };
    format!(
        "{name} needs {own} GiB on its own, more than the \"{SIZE_LABEL}\" size ({}). No archive was written. {fix}",
        with_unit(cap_text)
    )
}

pub const KEPT_NAME: &str =
    "Kept the Name you set for the last folder. Change it if this is another mod.";
pub const KEPT_DEST: &str =
    "Kept the Destination you set for the last folder. Change it if this is another mod.";
pub const KEPT_BOTH: &str = "Kept the Name and Destination you set for the last folder. Change them if this is another mod.";

/// Which fields a new folder left alone, and the values they and the other field had then.
#[derive(Debug, Clone, PartialEq)]
struct Kept {
    name: bool,
    dest: bool,
    at_name: String,
    at_dest: Option<PathBuf>,
}

/// The Create tab's fields. `max_size_text` is a number of GiB (`max_size_from_gb`); `exclude_text` and `except_text`
/// hold one rule per line; `exclude_files` holds the picked files' `exclude_key`s, for one run only.
#[derive(Debug, Clone, PartialEq)]
pub struct CreateDraft {
    pub input: Option<PathBuf>,
    pub name: String,
    pub dest: Option<PathBuf>,
    pub max_size_text: String,
    pub mode: Mode,
    pub loader_plugin: bool,
    pub exclude_text: String,
    pub except_text: String,
    pub exclude_files: Vec<String>,
    /// The leave-out box was typed in since a save last took its rules: Create's save keeps them over another
    /// window's, even when they equal the saved ones (Note IQ7). Only the box's own text edit sets it.
    pub exclude_edited: bool,
    /// [`Self::exclude_edited`] for the still-pack box.
    pub except_edited: bool,
}

impl Default for CreateDraft {
    fn default() -> Self {
        CreateDraft {
            input: None,
            name: String::new(),
            dest: None,
            max_size_text: "2".into(),
            mode: Mode::Lz4,
            loader_plugin: false,
            exclude_text: String::new(),
            except_text: String::new(),
            exclude_files: Vec::new(),
            exclude_edited: false,
            except_edited: false,
        }
    }
}

/// A box's rules: each line trimmed, blank lines left out.
pub fn rule_lines(text: &str) -> Vec<String> {
    rule_iter(text).map(String::from).collect()
}

fn rule_iter(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty())
}

/// The folded Options line: the compression, the split size as typed, then the patterns and picked files that are set.
fn options_summary(d: &CreateDraft) -> String {
    let mode = match d.mode {
        Mode::Lz4 => "LZ4",
        Mode::Stored => "Not compressed",
    };
    let mut s = format!("{mode} · split at {}", with_unit(&d.max_size_text));
    let mut part = |n: usize, one: &str, many: &str| {
        let _ = match n {
            0 => Ok(()),
            1 => write!(s, " · 1 {one}"),
            n => write!(s, " · {n} {many}"),
        };
    };
    part(
        rule_iter(&d.exclude_text).count(),
        "leave-out pattern",
        "leave-out patterns",
    );
    part(
        rule_iter(&d.except_text).count(),
        "still-pack pattern",
        "still-pack patterns",
    );
    part(d.exclude_files.len(), "picked file", "picked files");
    s
}

/// What Create writes and where, from the Name and Destination (Note IN15). Create asks for a numbered set's plugin
/// whatever the loader tick says, and keeps one that is not Tessalith's; a textures archive appears only when textures overflow, so the line names no archive as certain.
fn output_line(d: &CreateDraft) -> Option<String> {
    if d.name.is_empty() {
        return None;
    }
    let n = &d.name;
    let dest = d
        .dest
        .as_deref()
        .map_or_else(|| "the destination".to_owned(), |p| p.display().to_string());
    Some(format!(
        "Writes {n}.bsa in {dest}. Past the size limit, more archives follow ({n} - Textures.bsa, {n}1.bsa and so on), with a numbered plugin such as {n}1.esp to load each numbered set."
    ))
}

/// The loader tick's text; `None` until the Name is set.
fn loader_tick(d: &CreateDraft) -> Option<String> {
    let n = &d.name;
    (!n.is_empty()).then(|| {
        format!("Also write {n}.esp so the game loads the archives. A {n}.esp that Tessalith did not write is kept.")
    })
}

struct Spelling {
    dest: PathBuf,
    /// The destination's folder identity when the result landed; `None` when it cannot be resolved.
    dest_id: Option<PathBuf>,
    name: String,
    note: String,
}

impl Spelling {
    /// The Name as the run's first archive spells it (a record from an earlier run can keep another case than the Name
    /// typed), and the archive's file name as the packer reuses it: its extension may be in any case.
    fn of(options: &CreateOptions, r: &CreateReport) -> Option<Spelling> {
        let file = &r.pack.archives.first()?.file_name;
        let path = Path::new(file);
        if !path.extension()?.eq_ignore_ascii_case("bsa") {
            return None;
        }
        let stem = path.file_stem()?.to_str()?;
        let n = options.name.len();
        let spelled = stem
            .get(..n)
            .filter(|s| s.eq_ignore_ascii_case(&options.name))
            .unwrap_or(&options.name);
        Some(Spelling {
            dest: options.dest.clone(),
            dest_id: None,
            name: spelled.to_owned(),
            note: format!(
                "An earlier run in this folder wrote {file}, so Create keeps that spelling."
            ),
        })
    }
}

/// The lines of the Create page's "Will write" column, from the Name and Destination (Note IN18). The base plugin line is
/// shown only while the loader tick is on; the numbered plugins are requested whatever the tick says, and a plugin that
/// Tessalith did not write is kept, so the last line promises no layout.
#[derive(Clone, Debug, PartialEq)]
pub struct WillWrite {
    pub archive: String,
    pub plugin: String,
    pub more: String,
}

fn will_write(d: &CreateDraft) -> Option<WillWrite> {
    if d.name.is_empty() {
        return None;
    }
    let n = &d.name;
    let dest = d
        .dest
        .as_deref()
        .map_or_else(|| "the destination".to_owned(), |p| p.display().to_string());
    Some(WillWrite {
        archive: format!("{n}.bsa in {dest}"),
        plugin: format!("{n}.esp, which loads it. A {n}.esp that Tessalith did not write is kept, with a warning after the run"),
        more: format!("If it grows past the limit, more archives follow: {n} - Textures.bsa for textures, then numbered archives ({n}1.bsa, {n}1 - Textures.bsa and on). Create asks for a plugin for each numbered set, {n}1.esp and on; one that Tessalith did not write is kept, with a warning."),
    })
}

/// What the form's sentences read from a draft: the picked files only by their count, which is all the Options line
/// says of them (review B-05).
struct FormKey {
    name: String,
    dest: Option<PathBuf>,
    max_size_text: String,
    mode: Mode,
    exclude_text: String,
    except_text: String,
    picks: usize,
}

impl FormKey {
    fn of(d: &CreateDraft) -> FormKey {
        FormKey {
            name: d.name.clone(),
            dest: d.dest.clone(),
            max_size_text: d.max_size_text.clone(),
            mode: d.mode,
            exclude_text: d.exclude_text.clone(),
            except_text: d.except_text.clone(),
            picks: d.exclude_files.len(),
        }
    }

    fn is_for(&self, d: &CreateDraft) -> bool {
        self.name == d.name
            && self.dest == d.dest
            && self.max_size_text == d.max_size_text
            && self.mode == d.mode
            && self.exclude_text == d.exclude_text
            && self.except_text == d.except_text
            && self.picks == d.exclude_files.len()
    }
}

/// The Create form's sentences for the draft they were made from (`ArchivesModel::refresh_check`).
struct FormText {
    key: FormKey,
    summary: String,
    output: Option<String>,
    tick: Option<String>,
    will_write: Option<WillWrite>,
}

impl FormText {
    fn new(d: &CreateDraft) -> FormText {
        FormText {
            key: FormKey::of(d),
            summary: options_summary(d),
            output: output_line(d),
            tick: loader_tick(d),
            will_write: will_write(d),
        }
    }
}

/// What the draft's text fields say, kept with the texts it was made from, so a frame reads it without checking again.
#[derive(Default)]
struct DraftCheck {
    name: String,
    size_text: String,
    exclude_text: String,
    except_text: String,
    files: Vec<String>,
    name_error: Option<String>,
    size_error: Option<String>,
    exclude_error: Option<String>,
    except_error: Option<String>,
    /// Per picked file: an Except rule matches it.
    excepted: Vec<bool>,
    /// The lines `check_exclude` accepts, as typed (trimmed): what the survey is given, so one bad line never hides
    /// the others' counts.
    accepted_exclude: Vec<String>,
    accepted_except: Vec<String>,
}

fn accepted_lines(text: &str) -> Vec<String> {
    rule_iter(text)
        .filter(|l| check_exclude(l).is_ok())
        .map(String::from)
        .collect()
}

impl DraftCheck {
    fn new(d: &CreateDraft) -> DraftCheck {
        let first_bad = |text: &str| rule_iter(text).find_map(|l| check_exclude(l).err());
        let accepted_exclude = accepted_lines(&d.exclude_text);
        let accepted_except = accepted_lines(&d.except_text);
        // As `create` keys them: checked, then keyed.
        let except: Vec<String> = accepted_except
            .iter()
            .filter_map(|l| rule_key(l).ok())
            .collect();
        DraftCheck {
            accepted_exclude,
            accepted_except,
            name: d.name.clone(),
            size_text: d.max_size_text.clone(),
            exclude_text: d.exclude_text.clone(),
            except_text: d.except_text.clone(),
            files: d.exclude_files.clone(),
            name_error: check_pack_name(&d.name).err(),
            size_error: max_size_from_gb(&d.max_size_text).err(),
            exclude_error: first_bad(&d.exclude_text),
            except_error: first_bad(&d.except_text),
            // `excluded` with the Except rules as its rules: true when one of them matches.
            excepted: d
                .exclude_files
                .iter()
                .map(|k| excluded(&except, &[], &[], k))
                .collect(),
        }
    }

    /// Made from exactly these texts.
    fn is_for(&self, d: &CreateDraft) -> bool {
        self.name == d.name
            && self.size_text == d.max_size_text
            && self.exclude_text == d.exclude_text
            && self.except_text == d.except_text
            && self.files == d.exclude_files
    }
}

/// An unsuccessful Create result.
#[derive(Debug, Clone)]
pub enum CreateFailure {
    /// Files in the way; nothing was written.
    Foreign(Vec<ForeignFile>),
    Declined(Vec<ForeignFile>),
    Cancelled,
    /// A stopped publication needs its full recovery report.
    Moved(String),
    /// A run that packed nothing: its loose files, rule warnings and left-out counts, as the run made them (the draft
    /// may change while this shows).
    NothingToPack {
        message: String,
        loose: Vec<Loose>,
        warnings: Vec<String>,
        left_out: LeftOut,
    },
    /// Everything else.
    Other {
        message: String,
    },
}

impl CreateFailure {
    /// `From`, except that a too-big file is worded in the field's unit with the text the run started with.
    fn for_run(e: CreateError, cap_text: &str) -> Self {
        match e {
            CreateError::Pack(PackError::TooBig { name, packed, .. }) => CreateFailure::Other {
                message: too_big_text(&name, packed, cap_text),
            },
            e => e.into(),
        }
    }
}

impl From<CreateError> for CreateFailure {
    fn from(e: CreateError) -> Self {
        let message = e.to_string();
        match e {
            CreateError::Foreign(files) => CreateFailure::Foreign(files),
            CreateError::Declined(files) => CreateFailure::Declined(files),
            // `create`'s own word, never the flag: a cancel that came once publishing had started is no cancel.
            CreateError::Pack(PackError::Cancelled) => CreateFailure::Cancelled,
            CreateError::NothingToPack {
                loose,
                warnings,
                left_out,
                ..
            } => {
                let refused = loose
                    .iter()
                    .filter(|l| !matches!(l.reason, LooseReason::Excluded | LooseReason::AtRoot))
                    .count();
                CreateFailure::NothingToPack {
                    message: nothing_to_pack_text(left_out.by_pattern, left_out.picked, refused),
                    loose,
                    warnings,
                    left_out,
                }
            }
            CreateError::Moved { .. } => CreateFailure::Moved(message),
            CreateError::Pack(_) => CreateFailure::Other { message },
        }
    }
}

/// What the Create survey counted for: the folder, the destination, the accepted rule lines and the picked files.
#[derive(Debug, Clone, PartialEq)]
struct SurveyKey {
    input: PathBuf,
    dest: PathBuf,
    exclude: Vec<String>,
    except: Vec<String>,
    files: Vec<String>,
}

impl SurveyKey {
    /// The key of draft `d`, whose text fields `c` was made from.
    fn of(d: &CreateDraft, c: &DraftCheck) -> Option<SurveyKey> {
        Some(SurveyKey {
            input: d.input.clone()?,
            dest: d.dest.clone()?,
            exclude: c.accepted_exclude.clone(),
            except: c.accepted_except.clone(),
            files: d.exclude_files.clone(),
        })
    }

    /// `of(d, c)` equals this key, without building one: a frame asks this.
    fn is_for(&self, d: &CreateDraft, c: &DraftCheck) -> bool {
        d.input.as_ref() == Some(&self.input)
            && d.dest.as_ref() == Some(&self.dest)
            && c.accepted_exclude == self.exclude
            && c.accepted_except == self.except
            && d.exclude_files == self.files
    }
}

/// One line under a rule box: what its rule matches, or why it is refused (Note IM8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRow {
    pub text: String,
    pub warn: bool,
}

fn counting_row(n: usize) -> RuleRow {
    RuleRow {
        text: format!("Counting the files… {}", super::thousands(n)),
        warn: false,
    }
}

/// What the Create tab says the folder holds once its count is ready (Note IN17): the sentence under the Mod folder
/// row, and the one under Output.
#[derive(Debug, Default, PartialEq, Eq)]
struct Outcome {
    folder: Option<RuleRow>,
    output: Option<String>,
}

/// Shown when the folder has no file in any sub-folder.
pub const NOTHING_IN_SUBFOLDERS: &str = "Nothing to pack. This folder has no sub-folders with files - choose the folder that holds meshes, textures and so on.";

/// Why nothing can be packed, from what was left out by patterns and by hand and what cannot be packed; the one
/// sentence the survey and a run that packed nothing both say.
fn nothing_to_pack_text(patterns: usize, hand: usize, refused: usize) -> String {
    if patterns + hand + refused == 0 {
        return NOTHING_IN_SUBFOLDERS.to_owned();
    }
    let mut left = Vec::new();
    if patterns > 0 {
        left.push(format!("{patterns} by patterns"));
    }
    if hand > 0 {
        left.push(format!("{hand} by hand"));
    }
    let mut text = String::from("Nothing to pack: every file ");
    if !left.is_empty() {
        let _ = write!(text, "is left out ({})", left.join(", "));
        if refused > 0 {
            text.push_str(" or ");
        }
    }
    if refused > 0 {
        let _ = write!(text, "cannot be packed ({refused})");
    }
    text.push('.');
    text
}

fn files_text(n: usize) -> String {
    match n {
        1 => "1 file".into(),
        n => format!("{} files", super::thousands(n)),
    }
}

impl Outcome {
    fn of(s: &Survey) -> Outcome {
        let (patterns, hand, refused) = (s.by_pattern, s.picked, s.refused);
        if s.eligible == 0 {
            return Outcome {
                folder: Some(RuleRow {
                    text: nothing_to_pack_text(patterns, hand, refused),
                    warn: true,
                }),
                output: None,
            };
        }
        let mut text = format!("{} can be packed, in ", files_text(s.eligible));
        let names: Vec<&str> = s.top_folders.iter().map(|(n, _)| n.as_str()).collect();
        text.push_str(&names.join(", "));
        let more = s.folder_count.saturating_sub(names.len());
        if more > 0 {
            let _ = write!(text, " and {more} more");
        }
        if s.at_root > 0 {
            let verb = if s.at_root == 1 { "is" } else { "are" };
            let _ = write!(
                text,
                " · {} directly in the folder {verb} not packed",
                files_text(s.at_root)
            );
        }
        let mut out = Vec::new();
        if patterns > 0 {
            out.push(format!(
                "{} left out by your patterns",
                files_text(patterns)
            ));
        }
        if hand > 0 {
            out.push(format!("{hand} left out by hand"));
        }
        if refused > 0 {
            out.push(format!("{refused} cannot be packed (listed after the run)"));
        }
        Outcome {
            folder: Some(RuleRow { text, warn: false }),
            output: (!out.is_empty()).then(|| out.join(" · ")),
        }
    }
}

/// One row per non-blank `text` line, in order: an invalid line shows its error, a valid one its count from `hits`
/// (given in the order of the valid lines) when the survey is ready.
fn rule_rows_of(text: &str, kind: RuleKind, hits: Option<&[RuleHit]>) -> Vec<RuleRow> {
    let mut valid = 0;
    let mut rows = Vec::new();
    for line in rule_iter(text) {
        if let Err(e) = check_exclude(line) {
            rows.push(RuleRow {
                text: e.to_string(),
                warn: true,
            });
            continue;
        }
        let hit = hits.and_then(|h| h.get(valid));
        valid += 1;
        let Some(hit) = hit else { continue };
        let n = hit.files;
        let (text, warn) = match (kind, n) {
            (RuleKind::Exclude, 0) => (with_hint(line, "matched no file", hit), true),
            (RuleKind::Except, 0) => (with_hint(line, "matches no excluded file", hit), true),
            (RuleKind::Exclude, 1) => (format!("{line} - 1 file"), false),
            (RuleKind::Exclude, n) => (format!("{line} - {} files", super::thousands(n)), false),
            (RuleKind::Except, 1) => (format!("{line} - 1 file packed anyway"), false),
            (RuleKind::Except, n) => (
                format!("{line} - {} files packed anyway", super::thousands(n)),
                false,
            ),
        };
        rows.push(RuleRow { text, warn });
    }
    rows
}

fn with_hint(line: &str, what: &str, hit: &RuleHit) -> String {
    match rule_hint(line, hit.folder) {
        Some(h) => format!("{line} - {what}; {h}"),
        None => format!("{line} - {what}"),
    }
}

/// The survey of the current key, as the Create tab shows it.
#[derive(Debug)]
pub enum SurveyShown<'a> {
    /// No count is wanted now (or none for the draft as it stands).
    Off,
    /// Entries seen so far.
    Counting(usize),
    Ready(&'a Survey),
    /// The folder could not be counted; Create is not held back.
    Failed(&'a str),
}

enum SurveyState {
    Counting(usize),
    Ready(Box<Counted>),
    Failed(String),
}

/// A finished count with the sentences it makes, built once when it lands.
struct Counted {
    survey: Survey,
    outcome: Outcome,
}

impl Counted {
    fn new(survey: Survey) -> Box<Counted> {
        Box::new(Counted {
            outcome: Outcome::of(&survey),
            survey,
        })
    }
}

/// The count of one key, kept until the draft no longer matches it.
struct SurveyEntry {
    key: SurveyKey,
    state: SurveyState,
}

enum SurveyMsg {
    Progress(usize),
    Done(Result<Survey, String>),
}

/// The "archive-survey" thread, at most one: its stop flag and its messages.
struct SurveyJob {
    cancel: Arc<AtomicBool>,
    rx: Receiver<SurveyMsg>,
    handle: JoinHandle<()>,
}

/// `<folder> packed`, beside the folder (as the Pack dialog's destination); `None` for a folder with no name.
fn packed_beside(folder: &Path) -> Option<PathBuf> {
    folder.file_name().map(|n| {
        let mut s = n.to_os_string();
        s.push(" packed");
        folder.with_file_name(s)
    })
}

/// A file's relative path in the resolved folder, using the filesystem's spelling.
fn below(folder: &Path, file: &Path) -> Option<PathBuf> {
    let rest = file.strip_prefix(folder).ok()?;
    (!rest.as_os_str().is_empty()).then(|| rest.to_path_buf())
}

#[cfg(test)]
#[test]
fn smallest_gb_never_undershoots() {
    for bytes in [1, 107_374, 300_130, 322_123, 1 << 30, 2_115_271_393] {
        let v = smallest_gb_that_fits(bytes).unwrap_or_else(|| panic!("{bytes} has no fit"));
        assert!(max_size_from_gb(&v).unwrap() >= bytes, "{v} for {bytes}");
        let below = v.parse::<f64>().unwrap() - 0.0001;
        if below > 0.00005 {
            let below = format!("{below:.4}");
            assert!(
                max_size_from_gb(&below).is_ok_and(|b| b < bytes),
                "{below} for {bytes}"
            );
        }
    }
    assert_eq!(smallest_gb_that_fits(322_123).as_deref(), Some("0.0003"));
    assert_eq!(smallest_gb_that_fits(107_374).as_deref(), Some("0.0001"));
    assert_eq!(smallest_gb_that_fits(2_115_271_394), None);
}

#[cfg(test)]
#[test]
fn a_resolved_case_sensitive_sibling_is_outside_the_input() {
    // Resolved paths from a case-sensitive filesystem can differ only in spelling.
    let root = Path::new("mods");
    let input = root.join("Mod");
    let picked = Path::new("meshes").join("a.nif");
    assert_eq!(below(&input, &input.join(&picked)), Some(picked.clone()));
    assert_eq!(
        below(&input, &root.join("mod").join(picked)),
        None,
        "the sibling's path must not become a game key under Mod"
    );
}

/// Whether `a` and `b` are one folder after `canonicalize`; `None` when either cannot be resolved.
fn same_folder(a: &Path, b: &Path) -> Option<bool> {
    Some(std::fs::canonicalize(a).ok()? == std::fs::canonicalize(b).ok()?)
}

/// One archive of a Create result: `<file name>  <size>  <n> files (<a> LZ4, <b> not compressed) · flags … · file flags …`.
pub fn created_text(a: &ArchiveSummary) -> String {
    format!(
        "{}  {}  {} ({} LZ4, {} not compressed) · flags {} · file flags {}",
        a.file_name,
        super::out_size::human(a.bytes),
        counted(a.files, "file", "files"),
        super::thousands(a.lz4),
        super::thousands(a.stored),
        vfs::archive::archive_flags_text(a.archive_flags),
        vfs::archive::file_flags_text(a.file_flags),
    )
}

/// One file in a Create's way: `<path> - <why>`, then its size and local date and time when it is a file.
pub fn foreign_text(f: &ForeignFile) -> String {
    archive_row(format!("{} - {}", f.path.display(), f.why), f, false)
}

fn question_row(f: &ForeignFile) -> String {
    archive_row(format!("{} - {}", f.name, why_text(f)), f, true)
}

/// Why a file is in the way, as Create's question and its declined result say it.
fn why_text(f: &ForeignFile) -> String {
    if matches!(f.why, ForeignWhy::NotOurs) {
        "Tessalith did not write it".into()
    } else {
        f.why.to_string()
    }
}

fn archive_row(mut s: String, f: &ForeignFile, needs_time: bool) -> String {
    let (facts, _) = file_facts(f, needs_time);
    if !facts.is_empty() {
        s.push_str(" · ");
        s.push_str(&facts);
    }
    for record in &f.also_listed_by {
        s.push_str(" · ");
        s.push_str(&peer_line(record));
    }
    s
}

/// `{size} · {date}` of a file that was looked at, and whether the date shows. A file whose time cannot be shown reads
/// `Time unavailable`, and one that was not read shows nothing unless the question needs its time.
fn file_facts(f: &ForeignFile, needs_time: bool) -> (String, bool) {
    let mut s = String::new();
    if let Some(seen) = &f.seen {
        s.push_str(&super::out_size::human(seen.len));
    }
    let modified = f.seen.as_ref().and_then(|seen| seen.modified);
    let time = modified.and_then(local_date_time);
    if let Some(time) = &time {
        if !s.is_empty() {
            s.push_str(" · ");
        }
        s.push_str(time);
    } else if needs_time || modified.is_some() {
        if !s.is_empty() {
            s.push_str(" · ");
        }
        s.push_str("Time unavailable");
    }
    (s, time.is_some())
}

/// `pack-<other>.json also lists it`.
fn peer_line(record: &str) -> String {
    format!("{record} also lists it")
}

/// What Create does to an archive it asks about, in words.
pub const FATE_REPLACED: &str = "will be replaced";
pub const FATE_REPLACED_OR_REMOVED: &str = "will be replaced or removed";

fn question_row_of(f: &ForeignFile) -> QuestionRow {
    QuestionRow {
        name: f.name.clone(),
        facts: file_facts(f, true).0,
        fate: match f.fate {
            Some(Fate::Replaced) => FATE_REPLACED,
            Some(Fate::ReplacedOrRemoved) => FATE_REPLACED_OR_REMOVED,
            None => "",
        },
        reason: why_text(f),
        foreign: matches!(f.why, ForeignWhy::NotOurs | ForeignWhy::Changed),
        peers: f.also_listed_by.iter().map(|r| peer_line(r)).collect(),
    }
}

pub use vfs::fmt::local_date_time;

/// The sizes of the files `range`, read one at a time; `None` once the reader is told to stop.
fn size_block(
    range: std::ops::Range<usize>,
    stopped: &dyn Fn() -> bool,
    read: impl FnMut(usize) -> SizeCell,
) -> Option<Vec<SizeCell>> {
    let mut read = read;
    range.map(|i| (!stopped()).then(|| read(i))).collect()
}

/// One extract as it was asked for; a retry replays this, never the page's current state.
#[derive(Clone)]
pub struct ExtractRequest {
    pub archive: Arc<Archive>,
    pub dest: PathBuf,
    pub scope: Scope,
}

/// One archive of the replace question, formatted when the question lands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionRow {
    pub name: String,
    /// `{size} · {date}`, or what the file's time could not be.
    pub facts: String,
    /// What Create does to the archive (`FATE_REPLACED` or `FATE_REPLACED_OR_REMOVED`).
    pub fate: &'static str,
    /// Why it is in the batch (IL9).
    pub reason: String,
    /// The reason is the foreign mark: Tessalith did not write the bytes there, or they changed.
    pub foreign: bool,
    /// Peer records that also list it, as `pack-<other>.json also lists it`.
    pub peers: Vec<String>,
}

/// The files waiting for the user's replacement decision.
pub struct Question {
    pub files: Vec<ForeignFile>,
    reply: Sender<bool>,
    pub(crate) replace_caption: String,
    pub(crate) can_replace: bool,
    /// `{dest} already holds {n} archive(s)`.
    pub(crate) headline: String,
    pub(crate) rows: Vec<QuestionRow>,
    /// Which question of the page this is: each batch is asked on its own, so each takes the focus again.
    pub(crate) serial: u64,
}

/// The page's archive job.
#[derive(Default)]
pub enum Job {
    #[default]
    Idle,
    /// `progress` is the last count the worker sent (`files_done` 0 until the first batch is written).
    Extracting {
        request: ExtractRequest,
        progress: Progress,
        pace: Pace,
    },
    /// `result` holds the report of a cancelled run too.
    Extracted {
        request: ExtractRequest,
        cancelled: bool,
        result: Result<ExtractReport, String>,
    },
    /// Both keep the options the run was started with: the result's Open and Open folder use their `dest`.
    Creating {
        options: CreateOptions,
        progress: Progress,
        pace: Pace,
        question: Option<Question>,
    },
    Created {
        options: CreateOptions,
        result: Result<CreateReport, CreateFailure>,
    },
}

enum JobMsg {
    Progress(Progress),
    /// The files Create asks about, and where its worker waits for the answer.
    Question(Vec<ForeignFile>, Sender<bool>),
    Done {
        cancelled: bool,
        result: Result<ExtractReport, String>,
    },
    Created(Result<CreateReport, CreateFailure>),
}

/// How a result ended, as the band's mark paints it: green, amber or red.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Done,
    /// Done, with rows not written or warnings.
    Partial,
    /// Failed, or cancelled.
    Failed,
}

/// The toggle of a result whose details are not a list of files.
const SHOW_DETAILS: &str = "Show details";

/// What the result band draws, built once when the result lands.
struct Band {
    mark: Mark,
    headline: String,
    /// The details toggle's text; `None` when the result has no details.
    toggle: Option<String>,
    open: bool,
    /// Extract details lines above the not-written rows: the offer's source and destination, the replaced count.
    lines: Vec<String>,
    /// An extract's Overwrite caption, its "Not written (n)" heading and each row's text, built once for the painting.
    overwrite: Option<String>,
    not_written_heading: String,
    not_written_rows: Vec<String>,
}

impl Band {
    fn new(mark: Mark, headline: String, details: Option<String>, open: bool) -> Band {
        Band {
            mark,
            headline,
            open: open && details.is_some(),
            toggle: details,
            lines: Vec::new(),
            overwrite: None,
            not_written_heading: String::new(),
            not_written_rows: Vec::new(),
        }
    }
}

/// The first line of a result's text: its headline.
fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

/// A text of more than one line has details to show.
fn multi_line(text: &str) -> bool {
    text.lines().nth(1).is_some()
}

fn extract_band(
    request: &ExtractRequest,
    done: usize,
    cancelled: bool,
    result: &Result<ExtractReport, String>,
    offered: usize,
) -> Band {
    let r = match result {
        Ok(r) => r,
        Err(e) => {
            let details = multi_line(e).then(|| SHOW_DETAILS.to_owned());
            return Band::new(Mark::Failed, first_line(e).to_owned(), details, false);
        }
    };
    let not_written = r.not_written.len();
    let (mark, headline) = if cancelled {
        let n = counted(done, "file", "files");
        (Mark::Failed, format!("Cancelled after {n}"))
    } else {
        let mut line = extracted_text(r, &request.dest);
        if r.unchanged != 0 {
            line = format!("{line} · {} already there", super::thousands(r.unchanged));
        }
        if not_written != 0 {
            line = format!("{line} · {} not written", super::thousands(not_written));
        }
        (
            if not_written == 0 {
                Mark::Done
            } else {
                Mark::Partial
            },
            line,
        )
    };
    let details = if not_written != 0 {
        Some(format!("Show {}", counted(not_written, "file", "files")))
    } else {
        (r.replaced != 0).then(|| SHOW_DETAILS.to_owned())
    };
    let mut band = Band::new(mark, headline, details, offered > 0);
    if offered > 0 {
        band.lines
            .push(format!("From {}", request.archive.path().display()));
        band.lines.push(format!("To {}", request.dest.display()));
    }
    if r.replaced != 0 {
        band.lines.push(count_text("Replaced", r.replaced));
    }
    if offered > 0 {
        band.overwrite = Some(overwrite_text(offered));
    }
    if not_written != 0 {
        band.not_written_heading = format!("Not written ({})", super::thousands(not_written));
        band.not_written_rows = r.not_written.iter().map(not_written_text).collect();
    }
    band
}

/// A Create result's band. Its details open at once: on the Create tab they sit in the flow, under the form.
fn create_band(options: &CreateOptions, result: &Result<CreateReport, CreateFailure>) -> Band {
    let details = || Some(SHOW_DETAILS.to_owned());
    match result {
        Ok(r) => {
            let n = counted(r.pack.archives.len(), "archive", "archives");
            let mark = if r.pack.warnings.is_empty() {
                Mark::Done
            } else {
                Mark::Partial
            };
            let headline = format!("Created {n} in {}", options.dest.display());
            Band::new(mark, headline, details(), true)
        }
        Err(CreateFailure::Foreign(_)) => {
            Band::new(Mark::Failed, IN_THE_WAY.into(), details(), true)
        }
        Err(CreateFailure::Declined(_)) => Band::new(
            Mark::Done,
            format!(
                "Nothing was written. You kept the archives in {}.",
                options.dest.display()
            ),
            details(),
            true,
        ),
        Err(CreateFailure::Cancelled) => Band::new(Mark::Failed, "Cancelled".into(), None, false),
        Err(CreateFailure::Moved(message)) => {
            Band::new(Mark::Failed, first_line(message).into(), details(), true)
        }
        Err(CreateFailure::NothingToPack {
            message,
            loose,
            warnings,
            ..
        }) => {
            let body = multi_line(message) || !loose.is_empty() || !warnings.is_empty();
            Band::new(
                Mark::Failed,
                first_line(message).into(),
                body.then(details).flatten(),
                true,
            )
        }
        Err(CreateFailure::Other { message }) => Band::new(
            Mark::Failed,
            first_line(message).into(),
            multi_line(message).then(details).flatten(),
            true,
        ),
    }
}

/// A refused Create's first line: the details list the files in the way.
pub const IN_THE_WAY: &str = "No archives or plugins were written. These files are in the way:";

/// The page's inner tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageTab {
    #[default]
    Browse,
    Create,
}

/// What Browse shows.
#[derive(Default)]
pub enum Browse {
    #[default]
    Empty,
    Opening(PathBuf),
    Open(Box<Opened>),
    Failed {
        path: PathBuf,
        message: String,
    },
}

/// One file's sizes as the page knows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeCell {
    Pending,
    Ready(Sizes),
    Failed,
}

/// One row of the folder tree: a stored folder or a parent it implies.
pub struct FolderRow {
    /// As stored (the first spelling in record order when folders differ only in case).
    pub path: String,
    /// The last part of `path`.
    pub label: String,
    /// Parts above it: 0 for `meshes`, 1 for `meshes\a`.
    pub depth: usize,
    /// Files in this folder and below.
    pub files: usize,
    /// The row as drawn: `meshes · 2 files`.
    pub text: String,
    /// The row's accessible name: the whole path, so two `a` folders differ.
    pub name: String,
}

/// What a folder stored with an empty name is called.
pub const NO_FOLDER: &str = "(no folder)";

fn folder_text(label: &str, files: usize) -> String {
    format!("{label} · {}", counted(files, "file", "files"))
}

/// A column of the file table; a heading sorts by it (Note IN10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    Folder,
    Size,
    Packed,
    Compressed,
}

impl Column {
    pub const ALL: [Column; 5] = [
        Column::Name,
        Column::Folder,
        Column::Size,
        Column::Packed,
        Column::Compressed,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Column::Name => "Name",
            Column::Folder => "Folder",
            Column::Size => "Size",
            Column::Packed => "Packed",
            Column::Compressed => "Compressed",
        }
    }

    /// The heading button's accessible name.
    pub fn sort_name(self) -> &'static str {
        match self {
            Column::Name => "Sort by Name",
            Column::Folder => "Sort by Folder",
            Column::Size => "Sort by Size",
            Column::Packed => "Sort by Packed",
            Column::Compressed => "Sort by Compressed",
        }
    }

    /// A first click sorts the columns that rank (sizes, LZ4) from the top.
    fn starts_descending(self) -> bool {
        matches!(self, Column::Size | Column::Packed | Column::Compressed)
    }
}

/// The five heading texts: the title, with ▲ (ascending) or ▼ after the sorted column's.
fn headings_for((sorted, descending): (Column, bool)) -> [String; 5] {
    Column::ALL.map(|c| match (c == sorted, descending) {
        (false, _) => c.title().to_string(),
        (true, false) => format!("{} ▲", c.title()),
        (true, true) => format!("{} ▼", c.title()),
    })
}

/// An archive on the page, with what the view derives from it.
pub struct Opened {
    pub archive: Arc<Archive>,
    /// Every stored folder and the parents it implies, one per game path, sorted part by part.
    pub tree: Vec<FolderRow>,
    /// By item index.
    pub sizes: Vec<SizeCell>,
    /// Every cell is Ready or Failed, or the worker is gone.
    pub sizes_done: bool,
    /// The selected tree row; `None` is all folders.
    pub folder: Option<usize>,
    pub filter: String,
    /// Item indices.
    pub selected: BTreeSet<usize>,
    facts: String,
    /// The Details label's hover: embedded names (when set), then the two flag fields.
    details: String,
    file_name: String,
    /// The tree's first row, `All folders · 5 files`.
    pub all_text: String,
    /// Every item, sorted by its game path, then by record order.
    order: Vec<usize>,
    /// Per item: its stored name as a game path.
    keys: Vec<String>,
    /// Per item: the tree row of its folder.
    item_row: Vec<usize>,
    /// Per tree row: one past the last row of its subtree.
    subtree_end: Vec<usize>,
    rows: Vec<usize>,
    #[cfg(any(test, feature = "test-hooks"))]
    row_builds: u64,
    /// Tests: how often `reorder` ran.
    #[cfg(feature = "test-hooks")]
    reorders: u64,
    selected_bytes: u64,
    #[cfg(any(test, feature = "test-hooks"))]
    selected_builds: u64,
    /// The footer's two pills, rebuilt by `refresh_pills`.
    files_pill: String,
    selected_pill: String,
    /// Where a Shift+click range starts.
    anchor: Option<usize>,
    /// The keyboard's row, an item id like the selection, so a sort keeps it; a rebuild of the rows clears it.
    cursor: Option<usize>,
    /// The cursor moved by a key since the table last scrolled to it.
    reveal: bool,
    /// The sorted column and whether it runs descending; `(Name, false)` is the archive's name order.
    pub sort: (Column, bool),
    /// Per item: its place in the name order, which breaks every tie.
    rank: Vec<usize>,
    /// By `Column::ALL`, built when the sort changes.
    heads: [String; 5],
    /// A block of sizes landed since the rows were last ordered.
    sizes_landed: bool,
    /// What the one Extract button writes and says, rebuilt when the selection, filter, folder or archive changes.
    extract: ExtractPlan,
    /// `<archive stem> extracted` beside the archive: where Extract writes until a folder is chosen.
    default_dest: PathBuf,
}

/// The Extract button's scope, label and (when it has no scope) why it is off (Note IN8).
struct ExtractPlan {
    scope: Option<Scope>,
    label: String,
    why: &'static str,
}

/// The button's name while no archive is open.
const EXTRACT_IDLE_LABEL: &str = "Extract";

/// `<label> <n>`, `n` with thousands separators.
pub fn count_text(label: &str, n: usize) -> String {
    format!("{label} {}", super::thousands(n))
}

/// `Extracted <n> files (<size>) to <dest>`: `n` counts the written and the replaced files, the size their bytes.
pub fn extracted_text(r: &ExtractReport, dest: &std::path::Path) -> String {
    format!(
        "Extracted {} ({}) to {}",
        counted(r.written + r.replaced, "file", "files"),
        super::out_size::human(r.bytes),
        dest.display()
    )
}

/// The result's Overwrite button.
pub fn overwrite_text(k: usize) -> String {
    format!("Overwrite {}", counted(k, "file", "files"))
}

/// What an `Exists` row whose modified time cannot be read adds: Overwrite cannot check it is still that file.
pub const NOT_OFFERED: &str =
    " (its time cannot be read, so it is not offered here; sdc bsa extract --overwrite replaces it)";

/// One "Not written" row: `<stored name>: <reason>`, the archive's own name first whatever folder it would go to.
pub fn not_written_text(n: &NotWritten) -> String {
    let not_offered = matches!(&n.why, Why::Exists(s) if s.modified.is_none());
    format!(
        "{}: {}{}",
        n.stored,
        n.why,
        if not_offered { NOT_OFFERED } else { "" }
    )
}

impl Opened {
    /// Everything the view needs from `archive` but its sizes; run on the worker. One pass over the items and the
    /// folders, and one sort.
    fn build(archive: Arc<Archive>) -> Opened {
        use std::collections::HashMap;
        let folders = archive.folders();
        let items = archive.items();
        // The tree: every folder and its parents, keyed by game path; the spelling is the first one met.
        let mut nodes: HashMap<String, String> = HashMap::new();
        let folder_keys: Vec<String> = folders.iter().map(|f| game_path(f)).collect();
        for (key, stored) in folder_keys.iter().zip(folders) {
            // `game_path` keeps every byte offset, so a cut of the key is a cut of the stored name.
            let cuts = key.match_indices('\\').map(|(at, _)| at).chain([key.len()]);
            for at in cuts {
                nodes
                    .entry(key[..at].to_string())
                    .or_insert_with(|| stored[..at].to_string());
            }
        }
        let mut keyed: Vec<(String, String)> = nodes.into_iter().collect();
        // Part by part, so `meshes\a\b` stays under `meshes\a` and before `meshes\a2`.
        keyed.sort_by(|a, b| a.0.split('\\').cmp(b.0.split('\\')));
        let row_of: HashMap<&str, usize> = keyed
            .iter()
            .enumerate()
            .map(|(r, (k, _))| (k.as_str(), r))
            .collect();
        let folder_row: Vec<usize> = folder_keys.iter().map(|k| row_of[k.as_str()]).collect();
        let parent: Vec<Option<usize>> = keyed
            .iter()
            .map(|(k, _)| k.rfind('\\').map(|at| row_of[&k[..at]]))
            .collect();
        let item_row: Vec<usize> = items
            .iter()
            .map(|it| folder_row[it.folder as usize])
            .collect();
        let mut files = vec![0usize; keyed.len()];
        for &r in &item_row {
            files[r] += 1;
        }
        // Children sort after their parent, so walking back adds each subtree before its parent is added on.
        for r in (0..keyed.len()).rev() {
            if let Some(p) = parent[r] {
                files[p] += files[r];
            }
        }
        let tree: Vec<FolderRow> = keyed
            .into_iter()
            .zip(files)
            .map(|((key, path), files)| {
                // `game_path` reads `/` as `\`, so a stored `/` is a separator for the label too.
                let mut label = path[path.rfind(['\\', '/']).map_or(0, |at| at + 1)..].to_string();
                if path.is_empty() {
                    label = NO_FOLDER.to_string();
                }
                FolderRow {
                    depth: key.matches('\\').count(),
                    text: folder_text(&label, files),
                    name: folder_text(if path.is_empty() { NO_FOLDER } else { &path }, files),
                    label,
                    path,
                    files,
                }
            })
            .collect();
        // A subtree is the rows after its root that are deeper than it.
        let mut subtree_end = vec![tree.len(); tree.len()];
        let mut open: Vec<usize> = Vec::new();
        for (r, row) in tree.iter().enumerate() {
            while let Some(&top) = open.last().filter(|&&t| tree[t].depth >= row.depth) {
                subtree_end[top] = r;
                open.pop();
            }
            open.push(r);
        }
        let keys: Vec<String> = (0..items.len())
            .map(|i| game_path(&archive.stored_name(i)))
            .collect();
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by(|&a, &b| keys[a].cmp(&keys[b]));
        let mut rank = vec![0usize; order.len()];
        for (at, &i) in order.iter().enumerate() {
            rank[i] = at;
        }
        let facts = facts_text(&archive);
        let details = details_text(&archive);
        let all_text = folder_text("All folders", items.len());
        let mut name = archive
            .path()
            .file_stem()
            .map(|s| s.to_os_string())
            .unwrap_or_default();
        name.push(" extracted");
        let default_dest = archive.path().with_file_name(name);
        let mut opened = Opened {
            sizes: vec![SizeCell::Pending; items.len()],
            sizes_done: items.is_empty(),
            folder: None,
            filter: String::new(),
            selected: BTreeSet::new(),
            facts,
            details,
            file_name: file_name_of(&archive).into_owned(),
            all_text,
            rows: order.clone(),
            #[cfg(any(test, feature = "test-hooks"))]
            row_builds: 1,
            #[cfg(feature = "test-hooks")]
            reorders: 0,
            order,
            keys,
            item_row,
            subtree_end,
            tree,
            selected_bytes: 0,
            #[cfg(any(test, feature = "test-hooks"))]
            selected_builds: 0,
            files_pill: String::new(),
            selected_pill: String::new(),
            anchor: None,
            cursor: None,
            reveal: false,
            sort: (Column::Name, false),
            rank,
            heads: headings_for((Column::Name, false)),
            sizes_landed: false,
            extract: ExtractPlan {
                scope: None,
                label: String::new(),
                why: EMPTY_ARCHIVE,
            },
            default_dest,
            archive,
        };
        opened.refresh_extract();
        opened.refresh_pills();
        opened
    }

    /// The scope rule, first match wins: the selected rows, a non-empty filter's shown rows, the selected tree
    /// folder, else the whole archive. No shown row, no scope.
    fn refresh_extract(&mut self) {
        let shown = self.rows.len();
        let (scope, label, why) = if shown == 0 {
            let why = if !self.filter.is_empty() {
                FILTER_SHOWS_NOTHING
            } else if self.folder.is_some() {
                FOLDER_HAS_NO_FILES
            } else {
                EMPTY_ARCHIVE
            };
            (None, EXTRACT_IDLE_LABEL.to_string(), why)
        } else if !self.selected.is_empty() {
            let items = self.selected.iter().copied().collect();
            let label = format!("Extract {}", counted(self.selected.len(), "file", "files"));
            (Some(Scope::Items(items)), label, "")
        } else if !self.filter.is_empty() {
            let label = format!("Extract {} shown", super::thousands(shown));
            (Some(Scope::Items(self.rows.clone())), label, "")
        } else if let Some(f) = self.folder {
            let row = &self.tree[f];
            let label = format!(
                "Extract {} ({})",
                row.label,
                counted(shown, "file", "files")
            );
            (Some(Scope::Folder(row.path.clone())), label, "")
        } else {
            let label = format!("Extract all {}", counted(shown, "file", "files"));
            (Some(Scope::All), label, "")
        };
        self.extract = ExtractPlan { scope, label, why };
    }

    /// The shown item IDs in the active sort order.
    pub fn rows(&self) -> &[usize] {
        &self.rows
    }

    /// The cursor row's item id.
    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    /// The cursor's place in the rows when a key moved it and the table has not scrolled to it yet; asking clears it.
    pub fn take_reveal(&mut self) -> Option<usize> {
        let cursor = self.cursor.filter(|_| self.reveal)?;
        self.reveal = false;
        self.rows.iter().position(|&r| r == cursor)
    }

    /// The tree row of `item`'s folder.
    pub fn folder_row(&self, item: usize) -> usize {
        self.item_row[item]
    }

    /// The heading text of `c`.
    pub fn heading(&self, c: Column) -> &str {
        &self.heads[c as usize]
    }

    /// How often `rows` was built.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn row_builds(&self) -> u64 {
        self.row_builds
    }

    /// Tests: how often the rows were put in the sort's order.
    #[cfg(feature = "test-hooks")]
    pub fn reorders(&self) -> u64 {
        self.reorders
    }

    /// The decoded size of every selected file whose sizes are known.
    pub fn selected_bytes(&self) -> u64 {
        self.selected_bytes
    }

    /// How often `selected_bytes` was summed over the whole selection.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn selected_builds(&self) -> u64 {
        self.selected_builds
    }

    /// `<n> files · <size> · <LZ4 | not compressed>`; the page's heading is the file name.
    pub fn facts(&self) -> &str {
        &self.facts
    }

    /// The Details hover: `[embedded names · ]flags … · file flags …`.
    pub fn details(&self) -> &str {
        &self.details
    }

    /// The archive's file name, drawn as the page's heading.
    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    /// The footer's first pill: the shown rows, `116 files`.
    pub fn files_pill(&self) -> &str {
        &self.files_pill
    }

    /// The footer's second pill: the selection's count and decoded size together, `3 selected · 243 KiB`.
    pub fn selected_pill(&self) -> &str {
        &self.selected_pill
    }

    /// Rebuilds both pills' text: when the rows, the selection or a size changes, never per frame.
    fn refresh_pills(&mut self) {
        self.files_pill = counted(self.rows.len(), "file", "files");
        self.selected_pill = format!(
            "{} selected · {}",
            super::thousands(self.selected.len()),
            super::out_size::human(self.selected_bytes)
        );
    }

    fn rebuild_rows(&mut self) {
        let under = self.folder.map(|r| r..self.subtree_end[r]);
        let needle = game_path(&self.filter);
        self.rows = self
            .order
            .iter()
            .copied()
            .filter(|&i| {
                under.as_ref().is_none_or(|u| u.contains(&self.item_row[i]))
                    && (needle.is_empty() || self.keys[i].contains(&needle))
            })
            .collect();
        #[cfg(any(test, feature = "test-hooks"))]
        {
            self.row_builds += 1;
        }
        if self.sort != (Column::Name, false) {
            self.reorder();
        }
        self.selected.clear();
        self.anchor = None;
        self.cursor = None;
        self.reveal = false;
        self.sum_selected();
        self.refresh_extract();
    }

    /// Orders `rows` by the active sort and nothing else: the selection and the anchor are item ids and stay. Sizes
    /// that are not known sort last in both directions, and every tie falls back to the name order.
    fn reorder(&mut self) {
        #[cfg(feature = "test-hooks")]
        {
            self.reorders += 1;
        }
        let (column, descending) = self.sort;
        let (rank, item_row, sizes) = (&self.rank, &self.item_row, &self.sizes);
        let items = self.archive.items();
        let known = |i: usize| match sizes[i] {
            SizeCell::Ready(s) if column == Column::Packed => Some(s.stored),
            SizeCell::Ready(s) => Some(s.decoded),
            _ => None,
        };
        self.rows.sort_unstable_by(|&a, &b| {
            let primary = match column {
                Column::Name => rank[a].cmp(&rank[b]),
                Column::Folder => item_row[a].cmp(&item_row[b]),
                Column::Compressed => items[a].compressed.cmp(&items[b].compressed),
                Column::Size | Column::Packed => match (known(a), known(b)) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    (Some(_), None) => return std::cmp::Ordering::Less,
                    (None, Some(_)) => return std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                },
            };
            let primary = if descending {
                primary.reverse()
            } else {
                primary
            };
            primary.then_with(|| rank[a].cmp(&rank[b]))
        });
    }

    /// A click on `c`'s heading: the sorted column reverses, another one sorts in its own first direction.
    fn click_heading(&mut self, c: Column) {
        self.sort = if self.sort.0 == c {
            (c, !self.sort.1)
        } else {
            (c, c.starts_descending())
        };
        self.heads = headings_for(self.sort);
        self.reorder();
        self.refresh_extract();
    }

    /// Sizes landed under a size sort: order the rows once for the whole poll.
    fn sizes_settled(&mut self) {
        let landed = std::mem::take(&mut self.sizes_landed);
        if landed && matches!(self.sort.0, Column::Size | Column::Packed) {
            self.reorder();
            self.refresh_extract();
        }
    }

    fn sum_selected(&mut self) {
        self.selected_bytes = self
            .selected
            .iter()
            .map(|&i| match self.sizes[i] {
                SizeCell::Ready(s) => s.decoded,
                _ => 0,
            })
            .sum();
        #[cfg(any(test, feature = "test-hooks"))]
        {
            self.selected_builds += 1;
        }
        self.refresh_pills();
    }

    fn take_sizes(&mut self, start: usize, cells: Vec<SizeCell>) {
        for (i, cell) in (start..).zip(cells) {
            let Some(slot) = self.sizes.get_mut(i) else {
                break;
            };
            *slot = cell;
            if let SizeCell::Ready(s) = cell {
                self.sizes_landed = true;
                if self.selected.contains(&i) {
                    self.selected_bytes += s.decoded;
                }
            }
        }
        self.refresh_pills();
    }

    /// The reader is gone: what it never sent cannot be read.
    fn sizes_stopped(&mut self) {
        for c in &mut self.sizes {
            if *c == SizeCell::Pending {
                *c = SizeCell::Failed;
            }
        }
        self.sizes_done = true;
    }
}

fn file_name_of(archive: &Archive) -> std::borrow::Cow<'_, str> {
    archive
        .path()
        .file_name()
        .map_or(std::borrow::Cow::Borrowed(""), |n| n.to_string_lossy())
}

fn facts_text(archive: &Archive) -> String {
    let f = archive.facts();
    format!(
        "{} · {} · {}",
        counted(f.files, "file", "files"),
        super::out_size::human(f.len),
        if f.archive_flags & 0x4 != 0 {
            "LZ4"
        } else {
            "not compressed"
        },
    )
}

fn details_text(archive: &Archive) -> String {
    let f = archive.facts();
    format!(
        "{}flags {} · file flags {}",
        if f.archive_flags & 0x100 != 0 {
            "embedded names · "
        } else {
            ""
        },
        vfs::archive::archive_flags_text(f.archive_flags),
        vfs::archive::file_flags_text(f.file_flags),
    )
}

/// The first dropped path that is a file whose name ends in `.bsa` (ASCII case-insensitive).
pub fn dropped_archive(paths: &[PathBuf]) -> Option<&PathBuf> {
    paths.iter().find(|p| {
        p.file_name().is_some_and(|n| {
            let n = n.as_encoded_bytes();
            n.len() >= 4 && n[n.len() - 4..].eq_ignore_ascii_case(b".bsa")
        }) && p.is_file()
    })
}

enum Msg {
    Opened(Box<Opened>),
    Failed(String),
    Sizes { start: usize, cells: Vec<SizeCell> },
    Done,
}

/// One recent archive as the empty page shows it: the file name as the link, its folder beside it.
pub struct RecentRow {
    pub path: PathBuf,
    pub name: String,
    pub folder: String,
    /// The last look at it has answered (`RecentFolders::answered`).
    pub answered: bool,
}

impl RecentRow {
    fn new(path: &Path) -> RecentRow {
        let text = |p: Option<&std::ffi::OsStr>| p.map(|s| s.to_string_lossy().into_owned());
        RecentRow {
            path: path.to_path_buf(),
            name: text(path.file_name()).unwrap_or_else(|| path.to_string_lossy().into_owned()),
            folder: text(path.parent().map(Path::as_os_str)).unwrap_or_default(),
            answered: false,
        }
    }
}

/// What a look leaves to do, on the window's thread.
type Answer = Box<dyn FnOnce(&mut ArchivesModel) + Send>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    Create,
    Pack,
}

/// A Create or Pack that waits until the page holds nothing in its destination.
struct Wait {
    ticket: u64,
    dest: PathBuf,
    /// The look has answered and what it named is let go of; `stamp` is what the page held then.
    cleared: bool,
    /// The destination is there, so it can hold an archive.
    there: bool,
    stamp: (u64, u64),
}

struct PageLooks {
    tx: Sender<Answer>,
    rx: Receiver<Answer>,
}

impl Default for PageLooks {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        PageLooks { tx, rx }
    }
}

/// The Archives view's model, held by `SdcApp` beside the Meshes one.
#[derive(Default)]
pub struct ArchivesModel {
    looks: PageLooks,
    /// The `input_seq` of each Mod folder choice (Choose…, a drop, the link) that waits for a look, oldest first;
    /// Create is off. A drop that turns out to hold no folder takes away only its own.
    input_looks: Vec<u64>,
    /// Moves on every drop.
    drop_seq: u64,
    /// The newest drop that did something: an older one's archive is not opened after it.
    drop_done: u64,
    /// `generation` as the last dropped archive's open left it, so an older drop's open doesn't count as the user's.
    drop_opened: Option<u64>,
    /// A dropped archive brought the Browse tab up: a folder dropped before it is still the Mod folder.
    drop_switched: bool,
    /// When the Open folder look that has not answered was started.
    open_look: Option<Instant>,
    /// A Create or Pack found no thread to check with, for `take_check_failed`.
    check_failed: bool,
    /// The choices that still waited when a run started.
    cut_choices: BTreeSet<u64>,
    /// The Mod folder choices thrown away for a job, for `take_choice_dropped`.
    choice_dropped: u32,
    /// The `draft_id` of each Leave out a file… look that has not answered.
    exclude_looks: Vec<u64>,
    /// Moves on every landed result.
    result_seq: u64,
    /// The Create and the Pack that wait for `release` (Note OP1).
    create_wait: Option<(Wait, CreateOptions, String)>,
    pack_wait: Option<Wait>,
    /// The Pack's wait is over, for `take_pack_released`.
    pack_released: bool,
    /// Moves on every wait, so a cancelled one's answer finds nothing.
    tickets: u64,
    /// Threads joining replaced open workers that have not answered.
    joining: u32,
    /// The Open folder request's answer, for `SdcApp::ui`: the path, and whether it is a folder (`None`: no thread
    /// could be started to look).
    open_folder_answer: Option<(PathBuf, Option<bool>)>,
    /// The UI thread's shared picker (`Picker::default`), so one open file dialog blocks every picker button.
    pub picker: super::picker::Picker,
    pub tab: PageTab,
    pub browse: Browse,
    /// The open worker's messages, each tagged with the open it answers. A new open replaces it, so an older
    /// worker's next send fails and it stops.
    rx: Option<Receiver<(u64, Msg)>>,
    generation: u64,
    pub job: Job,
    /// The window's close request waits on a running job: the page asks Stop and close or Keep going.
    pub close_question: bool,
    /// Open folder: taken by `SdcApp::ui`, which hands it to the shell.
    pub open_folder_request: Option<PathBuf>,
    /// Where Extract writes once a folder is chosen: kept while the app runs, never saved. `extract_dest_shown` is
    /// the destination in force.
    pub extract_dest: Option<PathBuf>,
    /// "Open folder when done": a finished extract asks the shell to open its destination. This session only.
    pub open_when_done: bool,
    /// The shown result's destination was a folder when the result landed: Open folder is drawn only then (Note IY4).
    pub dest_is_folder: bool,
    /// Moves on an open, a job start, `dismiss_result` and a tab switch, so an answer picked before any of them adds
    /// nothing.
    pick_generation: u64,
    /// Counts the questions this page has been asked.
    question_serial: u64,
    /// A modal layer (the palette, the shortcut sheet or a dialog) is open above the page, so the replace question
    /// reads no key.
    modal_above: bool,
    job_rx: Option<Receiver<JobMsg>>,
    /// Joined when the result arrives (its last statement sends it), so a close never cuts the worker short.
    worker: Option<JoinHandle<()>>,
    cancel: Arc<AtomicBool>,
    /// Stop and close (or a close while stopping): the window closes once the job has ended.
    pub(crate) close_after: bool,
    close_ready: bool,
    /// A recovery report cleared a Stop and close: `SdcApp::ui` shows Archives on Create once, from any view.
    show_create: bool,
    /// The kept recovery report has not been drawn on Create yet; while it stands it holds a close (ruling C10).
    report_unseen: bool,
    /// The last `Moved` result's report (where the old archives were kept), kept apart from `job` so a later job does
    /// not drop it (ruling C12): Create shows it until its x, or the result band's, dismisses it.
    kept_report: Option<String>,
    /// The same report once, for `SdcApp::ui` to put in the Messages log.
    recovery_log: Option<String>,
    /// The recent archives the empty page lists, built when the list changes, never per frame.
    pub recent: Vec<RecentRow>,
    /// The archive an open just landed on, until `take_recent_push` takes it.
    recent_push: Option<PathBuf>,
    /// The rows the result's Overwrite offers (`report.approvals()`), counted once when the result lands.
    offered: usize,
    /// Create's question or refusal rows, formatted when they land so frames do no local time conversion.
    foreign_rows: Vec<String>,
    /// A created result's rule warnings, formatted when it lands.
    warning_rows: Vec<String>,
    /// One `created_text` per archive a Create wrote, formatted when the result lands.
    created_rows: Vec<String>,
    /// The shown Create result's `Wrote`, `Removed` and saving lines, formatted when it lands.
    wrote_rows: Vec<String>,
    removed_rows: Vec<String>,
    saving_row: Option<String>,
    /// The Name spelling the last successful Create wrote in its destination, which a rerun there keeps whatever the
    /// case of the new Name (the pack record is compared ASCII case-insensitively).
    spelling: Option<Spelling>,
    /// The draft's destination and its folder identity, resolved by `refresh_check` only while `spelling` is set.
    dest_id: Option<(PathBuf, Option<PathBuf>)>,
    pub(crate) replaced_summary: Option<String>,
    /// The shown result's mark, headline and details, built when it lands (`land_extract`, `land_create`).
    band: Option<Band>,
    /// The Create tab's fields.
    pub create: CreateDraft,
    /// The Create button's click, taken by `SdcApp::ui` (`take_create_request`), which saves the rules first.
    pub create_request: bool,
    /// What the last Leave out a file… answer could not add, shown under the picked files.
    pub exclude_note: Option<String>,
    /// A close brought the recovery report up: the Create tab scrolls to it on its next frame.
    pub(crate) scroll_to_report: bool,
    /// The draft's text fields checked, for the frames (`refresh_check`).
    check: DraftCheck,
    /// The Options summary and the output line, made with `check`.
    form_text: Option<FormText>,
    /// The Create tab's Options section is open. This session only.
    pub options_open: bool,
    /// Moves when another folder is chosen and when a start is accepted: a Leave out a file… answer for an older draft
    /// adds nothing.
    draft_id: u64,
    /// The pick generation a Leave out a file… dialog was opened in.
    exclude_pending: Option<u64>,
    /// The Name and Destination `set_create_input` last filled in; a field still equal to it follows the next folder.
    filled: (String, Option<PathBuf>),
    /// Set when a new folder left a typed Name or Destination alone.
    kept: Option<Kept>,
    /// The open project's own export folder (`set_project_export`).
    pub project_export: Option<PathBuf>,
    /// The last answer to whether `project_export` is a folder, asked again when it changes, when the Create tab comes up, when the page is shown again, when the window regains focus and when the link is used, never per frame.
    project_export_there: bool,
    /// The looks at `project_export` (Note ST1).
    pub export_looks: super::looks::FolderLooks,
    /// The link click that waits for a look: the folder and its choice's `input_seq`.
    use_export: Option<(PathBuf, u64)>,
    /// Moves on every choice of the Mod folder.
    input_seq: u64,
    /// The window a look wakes, set by `SdcApp::ui` and the page.
    pub repaint: egui::Context,
    /// The open worker of the archive on the page, and its stop flag (checked between its blocks of sizes).
    open_worker: Option<JoinHandle<()>>,
    open_stop: Arc<AtomicBool>,
    /// Older open workers, each told to stop; joined before a Create starts.
    stale_open: Vec<JoinHandle<()>>,
    /// The Create survey's count for the current key, and the thread that makes it (Note IM7).
    survey: Option<SurveyEntry>,
    survey_job: Option<SurveyJob>,
    #[cfg(any(test, feature = "test-hooks"))]
    surveys_started: u64,
    /// The rows under the leave-out and still-pack boxes, and the count's status line, built when
    /// the check or the count changes (`rebuild_rows`); `rows_wanted` is `survey_wanted()` as they were built.
    rule_rows: [Vec<RuleRow>; 2],
    rule_status: Option<RuleRow>,
    rows_wanted: bool,
    /// Set by `page_shown(false)`; the default, false, counts as shown.
    page_hidden: bool,
    /// Tests: the next survey worker waits here after its first progress call, waking every 10 ms to check its stop
    /// flag; a stop ends the wait.
    #[cfg(feature = "test-hooks")]
    pub hold_survey: Option<Receiver<()>>,
    /// Tests: the next survey worker sends once, as the last thing before it returns.
    #[cfg(feature = "test-hooks")]
    pub survey_exited: Option<Sender<()>>,
    /// Tests: the next survey worker adds one for each directory entry it takes.
    #[cfg(feature = "test-hooks")]
    pub survey_reads: Option<Arc<std::sync::atomic::AtomicUsize>>,
    /// Tests: the next survey worker panics at once when it runs on this thread (the UI thread's), instead of
    /// blocking it in a hold.
    #[cfg(feature = "test-hooks")]
    pub survey_not_on: Option<std::thread::ThreadId>,
    /// Tests: how many times the rows were built.
    #[cfg(feature = "test-hooks")]
    rows_built: u64,
    /// Tests: each open takes the next receiver, and its worker waits for one unit before each message it sends;
    /// a dropped sender ends the worker there.
    #[cfg(feature = "test-hooks")]
    pub hold_messages: std::collections::VecDeque<Receiver<()>>,
    /// Tests: successful reader joins reported by completed looks.
    #[cfg(feature = "test-hooks")]
    pub readers_joined: usize,
    /// Tests: the next worker ends without sending anything.
    #[cfg(feature = "test-hooks")]
    pub drop_open_worker: bool,
    /// Tests: the extract or create worker sends its first progress, then waits on this (or its dropped sender).
    #[cfg(feature = "test-hooks")]
    pub hold_after_first_file: Option<Receiver<()>>,
    /// Tests: the ask waits here before sending its first question.
    #[cfg(feature = "test-hooks")]
    pub hold_before_question: Option<Receiver<()>>,
    /// Tests: the questions this model's runs ask show no modified time for any file.
    #[cfg(feature = "test-hooks")]
    pub strip_question_times: bool,
    /// Tests: substitute a result after the worker reaches its normal result send.
    #[cfg(feature = "test-hooks")]
    pub create_result_override: Option<CreateError>,
    /// Tests: Leave out a file… takes the picked path to be this kind (a link needs rights some runners lack).
    #[cfg(feature = "test-hooks")]
    pub leaf_kind: Option<LeafKind>,
    /// Tests: every look of the page calls this first, on its thread, and no frame waits for it.
    #[cfg(feature = "test-hooks")]
    pub look_gate: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Tests: how long a close waits for the Open folder look, instead of half a second.
    #[cfg(feature = "test-hooks")]
    pub open_wait: Option<Duration>,
    /// Tests: the look after this many others finds no thread.
    #[cfg(feature = "test-hooks")]
    pub fail_look_in: Option<usize>,
    /// Tests: the next survey worker waits for this lock first and sees no stop flag meanwhile.
    #[cfg(feature = "test-hooks")]
    pub survey_stuck: Option<Arc<std::sync::Mutex<()>>>,
    /// Tests: the next job's worker ends without sending its result.
    #[cfg(feature = "test-hooks")]
    pub drop_result: bool,
    /// Tests: the Open archive… row shows this instead of the open archive's real path (doc shots, so the path reads
    /// the same on every machine).
    #[cfg(feature = "test-hooks")]
    pub shown_archive_path: Option<String>,
}

impl ArchivesModel {
    /// The view as the app first builds it: the Create tab's leave-out and still-pack boxes hold the saved rules.
    pub fn from_settings(s: &crate::settings::ArchivesSettings) -> ArchivesModel {
        let mut model = ArchivesModel::default();
        model.create.exclude_text = s.exclude.join("\n");
        model.create.except_text = s.exclude_except.join("\n");
        model.set_recent(&s.recent);
        model
    }

    /// The empty page's recent archives: the saved list, newest first.
    pub fn set_recent(&mut self, recent: &[PathBuf]) {
        let recent = &recent[..recent.len().min(crate::settings::RECENT_ARCHIVES)];
        if self.recent.len() == recent.len()
            && self.recent.iter().zip(recent).all(|(r, p)| &r.path == p)
        {
            return;
        }
        self.recent = recent.iter().map(|p| RecentRow::new(p)).collect();
    }

    /// Tests: the flag that tells the open worker to stop; a newer open has its own.
    #[cfg(feature = "test-hooks")]
    pub fn open_stop_flag(&self) -> Arc<AtomicBool> {
        self.open_stop.clone()
    }

    /// Tests: the open worker has sent its last message and ended.
    #[cfg(feature = "test-hooks")]
    pub fn open_worker_finished(&self) -> bool {
        self.open_worker.as_ref().is_none_or(|h| h.is_finished())
    }

    /// Note OP1: `work` looks at a disk on its own thread, which is never joined, and `poll` runs what it returns. False
    /// when no thread could be started. Under `test-hooks` with no test gate the answer is taken at once.
    fn look(&mut self, work: impl FnOnce() -> Answer + Send + 'static) -> bool {
        #[cfg(feature = "test-hooks")]
        if let Some(n) = self.fail_look_in.take() {
            match n.checked_sub(1) {
                Some(left) => self.fail_look_in = Some(left),
                None => return false,
            }
        }
        let (tx, ctx) = (self.looks.tx.clone(), self.repaint.clone());
        #[cfg(feature = "test-hooks")]
        let gate = self.look_gate.clone();
        #[cfg(feature = "test-hooks")]
        let held = gate.is_some();
        let started = std::thread::Builder::new()
            .name("archives look".into())
            .spawn(move || {
                #[cfg(feature = "test-hooks")]
                if let Some(gate) = &gate {
                    gate();
                }
                let _ = tx.send(work());
                // Dropped only here, so a test can see that the answer is queued.
                #[cfg(feature = "test-hooks")]
                drop(gate);
                ctx.request_repaint();
            });
        #[cfg(feature = "test-hooks")]
        let started = started.map(|t| {
            if !held {
                let _ = t.join();
                self.take_looks();
            }
        });
        started.is_ok()
    }

    fn take_looks(&mut self) -> bool {
        let mut changed = false;
        while let Ok(answer) = self.looks.rx.try_recv() {
            answer(self);
            changed = true;
        }
        changed
    }

    /// Opens `path` on the "archive-open" thread; a newer open wins. The worker sends the archive (or why it could not
    /// be opened), then every file's sizes in blocks, then "done". While a Create runs, an archive in its destination
    /// is refused (`BEING_CREATED`).
    pub fn open(&mut self, path: PathBuf) {
        self.generation += 1;
        self.pick_generation += 1;
        let generation = self.generation;
        // The older worker's receiver goes, so its next send fails and it stops.
        self.rx = None;
        self.open_stop.store(true, Ordering::Relaxed);
        self.stale_open.retain(|h| !h.is_finished());
        self.stale_open.extend(self.open_worker.take());
        if let Job::Creating { options, .. } = &self.job {
            if let Some(parent) = path.parent().map(Path::to_owned) {
                let dest = options.dest.clone();
                self.browse = Browse::Opening(path.clone());
                let shown = path.clone();
                let started = self.look(move || {
                    let same = same_folder(&parent, &dest) == Some(true);
                    Box::new(move |m: &mut ArchivesModel| {
                        if generation != m.generation {
                            return;
                        }
                        match &m.job {
                            Job::Creating { options, .. } if options.dest != dest => m.open(path),
                            Job::Creating { .. } if same => {
                                m.browse = Browse::Failed {
                                    path,
                                    message: BEING_CREATED.into(),
                                };
                            }
                            _ => m.start_open(path),
                        }
                    })
                });
                if !started {
                    self.browse = Browse::Failed {
                        path: shown,
                        message: "could not start a thread to look at its folder".into(),
                    };
                }
                return;
            }
        }
        self.start_open(path);
    }

    fn start_open(&mut self, path: PathBuf) {
        let generation = self.generation;
        let stop = Arc::new(AtomicBool::new(false));
        self.open_stop = stop.clone();
        #[cfg(feature = "test-hooks")]
        let hold = self.hold_messages.pop_front();
        #[cfg(not(feature = "test-hooks"))]
        let hold: Option<Receiver<()>> = None;
        #[cfg(feature = "test-hooks")]
        let drop_worker = std::mem::take(&mut self.drop_open_worker);
        #[cfg(not(feature = "test-hooks"))]
        let drop_worker = false;
        let (tx, rx) = std::sync::mpsc::channel();
        let p = path.clone();
        let work = move || {
            if drop_worker {
                return;
            }
            // False when the page no longer listens (or a test's hold ended): the worker stops there.
            let send = |msg: Msg| {
                hold.as_ref().is_none_or(|h| h.recv().is_ok()) && tx.send((generation, msg)).is_ok()
            };
            let archive = match Archive::open(&p) {
                Ok(a) => Arc::new(a),
                Err(e) => {
                    send(Msg::Failed(e.to_string()));
                    return;
                }
            };
            let stopped = || stop.load(Ordering::Relaxed);
            if stopped() || !send(Msg::Opened(Box::new(Opened::build(archive.clone())))) {
                return;
            }
            let n = archive.items().len();
            for start in (0..n).step_by(SIZES_BLOCK) {
                if stopped() {
                    return;
                }
                let end = (start + SIZES_BLOCK).min(n);
                let Some(cells) = size_block(start..end, &stopped, |i| match archive.sizes(i) {
                    Ok(s) => SizeCell::Ready(s),
                    Err(_) => SizeCell::Failed,
                }) else {
                    return;
                };
                if !send(Msg::Sizes { start, cells }) {
                    return;
                }
            }
            send(Msg::Done);
        };
        match std::thread::Builder::new()
            .name("archive-open".into())
            .spawn(work)
        {
            Ok(h) => {
                self.open_worker = Some(h);
                self.rx = Some(rx);
                self.browse = Browse::Opening(path);
            }
            Err(e) => {
                self.browse = Browse::Failed {
                    path,
                    message: format!("could not start: {e}"),
                }
            }
        }
    }

    /// The Open archive… file dialog. False when a dialog is open already.
    pub fn pick_archive(&self, ctx: &egui::Context) -> bool {
        let shown = match &self.browse {
            Browse::Empty => None,
            Browse::Opening(p) | Browse::Failed { path: p, .. } => Some(p.as_path()),
            Browse::Open(o) => Some(o.archive.path()),
        };
        let spec = PickerSpec {
            title: Some(PICK_TITLE),
            kind: PickerKind::File {
                filter: ("Skyrim SE archive", &["bsa"]),
            },
            start: None,
            // The folder of the archive on the page, when it still exists (checked on the picker's thread).
            start_candidates: shown
                .and_then(|p| p.parent())
                .map(|p| vec![p.to_path_buf()])
                .unwrap_or_default(),
        };
        self.picker
            .request(ctx, PickerPurpose::ArchiveOpen, None, spec)
    }

    /// Shows `row` of the tree and below (`None`: every folder). A change clears the selection.
    pub fn select_folder(&mut self, row: Option<usize>) {
        let Browse::Open(o) = &mut self.browse else {
            return;
        };
        let row = row.filter(|&r| r < o.tree.len());
        if o.folder != row {
            o.folder = row;
            o.rebuild_rows();
        }
    }

    /// A click on `c`'s heading (Note IN10).
    pub fn sort_by_column(&mut self, c: Column) {
        if let Browse::Open(o) = &mut self.browse {
            o.click_heading(c);
        }
    }

    /// Shows the files whose stored name holds `text`, compared as game paths. Clears the selection.
    pub fn set_filter(&mut self, text: String) {
        let Browse::Open(o) = &mut self.browse else {
            return;
        };
        o.filter = text;
        o.rebuild_rows();
    }

    /// A click on the row of `item`: that row alone; with Ctrl it toggles; with Shift, the rows from the anchor to it.
    /// A row the filter or folder no longer shows selects nothing, so the selection is always a subset of the rows.
    pub fn click_row(&mut self, item: usize, ctrl: bool, shift: bool) {
        let Browse::Open(o) = &mut self.browse else {
            return;
        };
        let at = |i: usize| o.rows.iter().position(|&r| r == i);
        let Some(clicked) = at(item) else {
            return;
        };
        o.cursor = Some(item);
        match (shift, o.anchor.and_then(at)) {
            (true, Some(a)) => {
                o.selected = o.rows[a.min(clicked)..=a.max(clicked)]
                    .iter()
                    .copied()
                    .collect();
            }
            _ if ctrl => {
                if !o.selected.remove(&item) {
                    o.selected.insert(item);
                }
                o.anchor = Some(item);
            }
            _ => {
                o.selected = BTreeSet::from([item]);
                o.anchor = Some(item);
            }
        }
        o.sum_selected();
        o.refresh_extract();
    }

    /// Ctrl+A in the table: every shown row. No shown row changes nothing.
    pub fn select_all_shown(&mut self) {
        let Browse::Open(o) = &mut self.browse else {
            return;
        };
        if o.rows.is_empty() {
            return;
        }
        o.selected = o.rows.iter().copied().collect();
        o.sum_selected();
        o.refresh_extract();
    }

    /// Escape in the table: no row selected. The cursor stays where it is.
    pub fn clear_selection(&mut self) {
        let Browse::Open(o) = &mut self.browse else {
            return;
        };
        o.selected.clear();
        o.anchor = None;
        o.sum_selected();
        o.refresh_extract();
    }

    /// Up, Down, Home and End in the table (`delta` is `isize::MIN` or `isize::MAX` for the ends): the cursor moves
    /// `delta` rows, stopping at the first and last, and selects its row; with `extend`, the rows from the anchor to it.
    /// With no cursor yet, Down lands on the first row and Up on the last.
    pub fn move_cursor(&mut self, delta: isize, extend: bool) {
        let Browse::Open(o) = &mut self.browse else {
            return;
        };
        let Some(last) = o.rows.len().checked_sub(1) else {
            return;
        };
        let at = |i: usize| o.rows.iter().position(|&r| r == i);
        let here = o.cursor.and_then(at);
        let base = here.map_or(if delta < 0 { o.rows.len() as isize } else { -1 }, |p| {
            p as isize
        });
        let to = base.saturating_add(delta).clamp(0, last as isize) as usize;
        let item = o.rows[to];
        if extend {
            let from = o.anchor.and_then(at).or(here).unwrap_or(to);
            o.anchor = Some(o.rows[from]);
            o.selected = o.rows[from.min(to)..=from.max(to)]
                .iter()
                .copied()
                .collect();
        } else {
            o.selected = BTreeSet::from([item]);
            o.anchor = Some(item);
        }
        // Only a move scrolls: a boundary key that leaves the cursor where it is leaves the view where the user put it.
        o.reveal |= o.cursor != Some(item);
        o.cursor = Some(item);
        o.sum_selected();
        o.refresh_extract();
    }

    /// Enter in the table: shows the folder of the cursor row and below. No write; no cursor changes nothing.
    pub fn enter_cursor_folder(&mut self) {
        let Browse::Open(o) = &self.browse else {
            return;
        };
        let Some(item) = o.cursor.filter(|i| o.rows.contains(i)) else {
            return;
        };
        let row = o.folder_row(item);
        self.select_folder(Some(row));
    }

    /// Takes this frame's picker answers and worker messages; true when something changed. Runs every frame.
    pub fn poll(&mut self) -> bool {
        let changed = self.poll_messages();
        // Once per poll, whichever way the loop ended: a last block and `Done` drain together.
        if let Browse::Open(o) = &mut self.browse {
            o.sizes_settled();
        }
        changed
    }

    fn poll_messages(&mut self) -> bool {
        self.export_landed();
        let looked = self.take_looks();
        let mut changed = self.poll_job() || looked;
        // Answers first, so a newly picked folder is never drawn with the old folder's counts.
        changed |= self.take_picks();
        changed |= self.survey_tick();
        let Some(rx) = self.rx.take() else {
            return changed;
        };
        loop {
            match rx.try_recv() {
                Ok((g, msg)) => {
                    changed = true;
                    if g != self.generation {
                        continue;
                    }
                    if let Msg::Done = msg {
                        self.take(msg);
                        return changed;
                    }
                    self.take(msg);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.stopped();
                    return true;
                }
            }
        }
        self.rx = Some(rx);
        changed
    }

    /// Applies the file dialogs' answers that have arrived.
    fn take_picks(&mut self) -> bool {
        let mut changed = false;
        for d in self.picker.take() {
            changed = true;
            match (d.purpose, d.path) {
                (PickerPurpose::ArchiveOpen, Some(p)) => self.open(p),
                (PickerPurpose::ArchiveExtractFolder, Some(p)) => self.extract_dest = Some(p),
                (PickerPurpose::ArchiveCreateInput(g), Some(p)) if self.create_pick_ok(g) => {
                    self.set_create_input(p)
                }
                (PickerPurpose::ArchiveCreateDest(g), Some(p)) if self.create_pick_ok(g) => {
                    self.create.dest = Some(p)
                }
                (PickerPurpose::ArchiveCreateExclude(id), p) => self.exclude_picked(id, p),
                _ => {}
            }
        }
        changed
    }

    /// Shows the running Create's question, formatted once here; false when no Create runs.
    fn land_question(&mut self, files: Vec<ForeignFile>, reply: Sender<bool>) -> bool {
        let Job::Creating {
            question, options, ..
        } = &mut self.job
        else {
            return false;
        };
        self.question_serial += 1;
        let n = counted(files.len(), "archive", "archives");
        *question = Some(Question {
            serial: self.question_serial,
            rows: files.iter().map(question_row_of).collect(),
            can_replace: files.iter().all(|f| file_facts(f, true).1),
            replace_caption: format!("Replace {n}"),
            headline: format!("{} already holds {n}", options.dest.display()),
            files,
            reply,
        });
        true
    }

    /// Tests: a running Create (never started) that asks about `files`, as the worker's question lands.
    #[cfg(feature = "test-hooks")]
    pub fn show_question_for_tests(&mut self, options: CreateOptions, files: Vec<ForeignFile>) {
        let (reply, _answer) = std::sync::mpsc::channel();
        self.job = Job::Creating {
            options,
            progress: Progress::default(),
            pace: Pace::new(Instant::now()),
            question: None,
        };
        self.land_question(files, reply);
    }

    fn take(&mut self, msg: Msg) {
        match (msg, &mut self.browse) {
            (Msg::Opened(o), Browse::Opening(_)) => {
                self.recent_push = Some(o.archive.path().to_path_buf());
                self.browse = Browse::Open(o);
            }
            (Msg::Failed(message), Browse::Opening(path)) => {
                let path = std::mem::take(path);
                self.browse = Browse::Failed { path, message };
            }
            (Msg::Sizes { start, cells }, Browse::Open(o)) => o.take_sizes(start, cells),
            (Msg::Done, Browse::Open(o)) => o.sizes_done = true,
            _ => {}
        }
    }

    /// The worker ended without its last message.
    fn stopped(&mut self) {
        match &mut self.browse {
            Browse::Opening(path) => {
                let path = std::mem::take(path);
                self.browse = Browse::Failed {
                    path,
                    message: STOPPED.into(),
                };
            }
            Browse::Open(o) if !o.sizes_done => o.sizes_stopped(),
            _ => {}
        }
    }

    /// SdcApp::ui says before each frame whether a modal layer is open above the page.
    pub fn set_modal_above(&mut self, above: bool) {
        self.modal_above = above;
    }

    pub fn modal_above(&self) -> bool {
        self.modal_above
    }

    /// A Create waits for the answer to a replace question.
    pub fn asked(&self) -> bool {
        matches!(
            self.job,
            Job::Creating {
                question: Some(_),
                ..
            }
        )
    }

    /// Whether polling needs more frames. A job awaiting a replacement answer resumes on user input.
    pub fn busy(&self) -> bool {
        matches!(
            self.job,
            Job::Extracting { .. } | Job::Creating { question: None, .. }
        ) || self.survey_job.is_some()
            || match &self.browse {
                Browse::Opening(_) => true,
                Browse::Open(o) => !o.sizes_done,
                _ => false,
            }
    }

    /// Shows the page's inner tab `tab`; a switch drops a destination still being picked and stops the survey.
    pub fn set_tab(&mut self, tab: PageTab) {
        if self.tab != tab {
            self.tab = tab;
            self.drop_switched = false;
            self.pick_generation += 1;
            self.cancel_survey();
            if tab == PageTab::Create {
                self.recheck_project_export();
            }
        }
    }

    /// `SdcApp::ui` hands over the open project's own export folder (none without a usable project document) every
    /// frame; a steady frame only compares paths, with no clone and no stat.
    pub fn set_project_export(&mut self, export: Option<&Path>) {
        if self.project_export.as_deref() == export {
            return;
        }
        self.project_export = export.map(Path::to_owned);
        self.recheck_project_export();
    }

    /// The export folder the Create tab offers as the Mod folder: the project's, while it is a folder.
    pub fn project_export_link(&self) -> Option<&Path> {
        self.project_export
            .as_deref()
            .filter(|_| self.project_export_there)
    }

    /// The link under the Mod folder row: chooses the project's export folder as Choose… would.
    /// A folder that has gone since the last look changes nothing and hides the link; an open dialog ignores the
    /// activation, and a closed dialog's undrained Mod folder answer is applied first, being the earlier choice.
    pub fn use_project_export(&mut self) {
        if !self.claim_input_choice() {
            return;
        }
        if let Some(p) = self.project_export.clone() {
            // An earlier click's choice goes with it, or nothing would ever end its wait.
            self.end_link();
            self.use_export = Some((p, self.new_choice()));
        }
        self.recheck_project_export();
    }

    /// A choice of the Mod folder starts to wait.
    fn new_choice(&mut self) -> u64 {
        self.input_seq += 1;
        self.input_looks.push(self.input_seq);
        self.input_seq
    }

    /// Ends `ticket`'s wait; whether it was still waiting.
    fn end_choice(&mut self, ticket: u64) -> bool {
        let before = self.input_looks.len();
        self.input_looks.retain(|&t| t != ticket);
        self.input_looks.len() < before
    }

    /// `ticket`'s choice is made: those made before it no longer wait.
    fn supersede(&mut self, ticket: u64) {
        self.cut_choices.retain(|&t| t > ticket);
        self.input_looks.retain(|&t| t > ticket);
    }

    /// The link click is over with no folder chosen.
    fn end_link(&mut self) {
        if let Some((_, ticket)) = self.use_export.take() {
            self.end_choice(ticket);
        }
    }

    /// A drop on the page. The first `.bsa` file opens in Browse; else, while the Create tab shows, the first folder is
    /// the Mod folder, as Choose… sets it, and nothing while a dialog is open, whose later answer would undo it.
    pub fn drop_folders(&mut self, paths: &[PathBuf]) {
        let paths = paths.to_vec();
        self.drop_seq += 1;
        // Whether it holds a folder is not known yet: on Create the drop counts as a choice from now on.
        let claimed = self.tab == PageTab::Create && self.claim_input_choice();
        let ticket = claimed.then(|| self.new_choice());
        let (seq, generation) = (self.drop_seq, self.generation);
        let started = self.look(move || {
            let archive = dropped_archive(&paths).cloned();
            let folder = match archive {
                Some(_) => None,
                None => paths.into_iter().find(|p| p.is_dir()),
            };
            Box::new(move |m: &mut ArchivesModel| {
                let cut = ticket.is_some_and(|t| m.cut_choices.remove(&t));
                m.choice_dropped += u32::from(cut && folder.is_some());
                let current = ticket.is_some_and(|t| m.end_choice(t));
                if let Some(p) = archive {
                    if seq > m.drop_done
                        && (generation == m.generation || m.drop_opened == Some(m.generation))
                    {
                        let switched = m.drop_switched || m.tab == PageTab::Create;
                        m.set_tab(PageTab::Browse);
                        m.drop_switched = switched;
                        m.open(p);
                        (m.drop_done, m.drop_opened) = (seq, Some(m.generation));
                    }
                } else if let (Some(folder), Some(t), true) = (folder, ticket, current) {
                    if m.tab == PageTab::Create || m.drop_switched {
                        m.drop_done = m.drop_done.max(seq);
                        // A choice thrown away replaces none: each is told.
                        if m.no_job_runs() {
                            m.supersede(t);
                        }
                        m.apply_input(folder, t);
                    }
                }
            })
        });
        if let (false, Some(t)) = (started, ticket) {
            self.end_choice(t);
        }
    }

    /// The Open folder request: a thread asks whether `path` is (still) a folder, `take_open_folder` has the answer.
    pub fn look_open_folder(&mut self, path: PathBuf) {
        self.open_look = Some(Instant::now());
        let asked = path.clone();
        let started = self.look(move || {
            let folder = path.is_dir();
            Box::new(move |m: &mut ArchivesModel| {
                m.open_look = None;
                m.open_folder_answer = Some((path, Some(folder)));
            })
        });
        if !started {
            self.open_look = None;
            self.open_folder_answer = Some((asked, None));
        }
    }

    /// Whether a close should still wait to serve **Open folder** (Note IQ4): at most half a second for its look.
    pub fn open_folder_pending(&self) -> bool {
        let wait = Duration::from_millis(500);
        #[cfg(feature = "test-hooks")]
        let wait = self.open_wait.unwrap_or(wait);
        self.open_folder_request.is_some() || self.open_look.is_some_and(|t| t.elapsed() < wait)
    }

    /// Whether the Pack that asked still waits.
    pub fn pack_waiting(&self) -> bool {
        self.pack_wait.is_some()
    }

    /// True once after a Create or Pack found no thread to check its destination with.
    pub fn take_check_failed(&mut self) -> bool {
        std::mem::take(&mut self.check_failed)
    }

    /// How many Mod folder choices were thrown away for a job since the last call.
    pub fn take_choice_dropped(&mut self) -> u32 {
        std::mem::take(&mut self.choice_dropped)
    }

    pub fn take_open_folder(&mut self) -> Option<(PathBuf, Option<bool>)> {
        self.open_folder_answer.take()
    }

    /// `SdcApp::ui` says each frame whether the Archives view is on screen; a hidden page stops its survey. A model
    /// that nothing tells counts as shown.
    pub fn page_shown(&mut self, shown: bool) {
        let was_hidden = std::mem::replace(&mut self.page_hidden, !shown);
        if !shown && !was_hidden {
            self.cancel_survey();
        }
        if shown && was_hidden {
            self.recheck_project_export();
        }
    }

    /// A drop or the link is made now, so it may claim the Mod folder: not while a dialog is open, whose later answer
    /// would undo it. An answer of a closed one that has not been polled is the earlier choice and is applied first.
    fn claim_input_choice(&mut self) -> bool {
        let free = !self.picker.busy();
        if free {
            self.take_picks();
        }
        free
    }

    /// The export folder may have been made or removed since it was last looked up.
    pub fn recheck_project_export(&mut self) {
        #[cfg(feature = "test-hooks")]
        if self.project_export.is_some() {
            super::hot(super::Hot::ExportDirChecks);
        }
        if let Some(p) = &self.project_export {
            self.export_looks.stale();
            self.export_looks.look_again(&self.repaint, p);
        }
        self.export_landed();
    }

    /// Takes what the export folder's looks have answered, and finishes a link click that waited for it.
    fn export_landed(&mut self) {
        let moved = self
            .use_export
            .as_ref()
            .is_some_and(|(folder, ..)| self.project_export.as_ref() != Some(folder));
        if moved {
            self.end_link();
        }
        let Some(p) = &self.project_export else {
            self.project_export_there = false;
            return;
        };
        let answered = self.export_looks.answered(&self.repaint, p);
        self.project_export_there = self
            .export_looks
            .last(p)
            .flatten()
            .is_some_and(|k| k.is_dir());
        if !answered {
            if self.export_looks.failed(p) {
                self.end_link();
            }
            return;
        }
        let Some((folder, ticket)) = self.use_export.take() else {
            return;
        };
        let cut = self.cut_choices.remove(&ticket);
        self.choice_dropped += u32::from(cut && self.project_export_there);
        if self.end_choice(ticket) && self.project_export_there {
            if self.no_job_runs() {
                self.supersede(ticket);
            }
            self.apply_input(folder, ticket);
        }
    }
    /// Tests: how many times the rows were built.
    #[cfg(feature = "test-hooks")]
    pub fn rows_built(&self) -> u64 {
        self.rows_built
    }

    /// The survey of the draft as it stands now, never one made for an earlier draft.
    pub fn survey_shown(&self) -> SurveyShown<'_> {
        self.survey_shown_for(&self.create)
    }

    /// [`Self::survey_shown`] for draft `d`, which a page that took the draft out of the model reads (Note IN17).
    fn survey_shown_for(&self, d: &CreateDraft) -> SurveyShown<'_> {
        if !self.survey_wanted_for(d) {
            return SurveyShown::Off;
        }
        match &self.survey {
            Some(e) if e.key.is_for(d, &self.check) => match &e.state {
                SurveyState::Counting(n) => SurveyShown::Counting(*n),
                SurveyState::Ready(c) => SurveyShown::Ready(&c.survey),
                SurveyState::Failed(m) => SurveyShown::Failed(m),
            },
            _ => SurveyShown::Counting(0),
        }
    }

    /// The lines under a rule box, one per non-blank line. Counts show only while the survey of the draft is ready.
    pub fn rule_rows(&self, kind: RuleKind) -> &[RuleRow] {
        match kind {
            RuleKind::Exclude => &self.rule_rows[0],
            RuleKind::Except => &self.rule_rows[1],
        }
    }

    /// The count running, or why it failed.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn rule_status(&self) -> Option<&RuleRow> {
        self.rule_status.as_ref()
    }

    /// The sentence under the Mod folder row (the count's status while it runs or after it failed, else what the folder
    /// holds) and the one under Output, for draft `d` (Note IN17).
    pub fn outcome_text(&self, d: &CreateDraft) -> (Option<&RuleRow>, Option<&str>) {
        if matches!(self.survey_shown_for(d), SurveyShown::Ready(_)) {
            if let Some(SurveyEntry {
                state: SurveyState::Ready(c),
                ..
            }) = &self.survey
            {
                return (c.outcome.folder.as_ref(), c.outcome.output.as_deref());
            }
        }
        (self.rule_status.as_ref(), None)
    }

    /// The rows and status are a cache of `check`, the survey and `survey_wanted()`: call this after any of them
    /// changes, and never per frame (a frame reads `rule_rows`).
    fn rebuild_rows(&mut self) {
        #[cfg(feature = "test-hooks")]
        {
            self.rows_built += 1;
        }
        let (exclude, except, status) = {
            let shown = self.survey_shown();
            let hits = |k: RuleKind| match &shown {
                SurveyShown::Ready(s) => Some(match k {
                    RuleKind::Exclude => s.hits.exclude.as_slice(),
                    RuleKind::Except => s.hits.except.as_slice(),
                }),
                _ => None,
            };
            let status = match &shown {
                SurveyShown::Counting(n) => Some(counting_row(*n)),
                SurveyShown::Failed(e) => Some(RuleRow {
                    text: format!("Could not count the files: {e}"),
                    warn: true,
                }),
                _ => None,
            };
            (
                rule_rows_of(
                    &self.check.exclude_text,
                    RuleKind::Exclude,
                    hits(RuleKind::Exclude),
                ),
                rule_rows_of(
                    &self.check.except_text,
                    RuleKind::Except,
                    hits(RuleKind::Except),
                ),
                status,
            )
        };
        self.rule_rows = [exclude, except];
        self.rule_status = status;
        self.rows_wanted = self.survey_wanted();
    }

    /// How many survey threads have started.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn surveys_started(&self) -> u64 {
        self.surveys_started
    }

    /// Tests: the current key's result, as if a survey had finished; a running one is stopped.
    #[cfg(feature = "test-hooks")]
    pub fn set_survey(&mut self, s: Survey) {
        self.refresh_check();
        self.cancel_survey();
        if let Some(key) = SurveyKey::of(&self.create, &self.check) {
            self.survey = Some(SurveyEntry {
                key,
                state: SurveyState::Ready(Counted::new(s)),
            });
        }
        self.rebuild_rows();
    }

    /// A survey is wanted while a folder and a destination are set, the Create tab shows on a shown page and no job
    /// runs: the rules are not needed, as the count also says what the folder holds (Note IN17). Needs the check made
    /// for the draft.
    fn survey_wanted(&self) -> bool {
        self.survey_wanted_for(&self.create)
    }

    fn survey_wanted_for(&self, d: &CreateDraft) -> bool {
        self.tab == PageTab::Create
            && !self.page_hidden
            && self.no_job_runs()
            && d.input.is_some()
            && d.dest.is_some()
            && self.check.is_for(d)
    }

    /// Tells the running survey to stop and forgets its count; the thread is joined by `survey_tick` once it ends.
    fn cancel_survey(&mut self) {
        self.survey = None;
        if let Some(j) = &self.survey_job {
            j.cancel.store(true, Ordering::Relaxed);
        }
        self.rebuild_rows();
    }

    /// Each frame: stops a survey whose key is no longer the draft's, takes the running one's messages, and starts
    /// the current key's once the older thread has exited. True when the count changed.
    fn survey_tick(&mut self) -> bool {
        self.refresh_check();
        let wanted = self.survey_wanted();
        if self
            .survey
            .as_ref()
            .is_some_and(|e| !(wanted && e.key.is_for(&self.create, &self.check)))
        {
            self.cancel_survey();
        }
        let mut changed = false;
        // Progress alone moves the entries-seen number; the rule rows stay.
        let mut progressed = false;
        let mut rebuild = false;
        if let Some(job) = &self.survey_job {
            let mut ended = false;
            loop {
                match job.rx.try_recv() {
                    Ok(msg) => {
                        // A stopped thread's messages show nothing.
                        if job.cancel.load(Ordering::Relaxed) {
                            continue;
                        }
                        let Some(e) = &mut self.survey else {
                            continue;
                        };
                        changed = true;
                        match msg {
                            SurveyMsg::Progress(n) => {
                                e.state = SurveyState::Counting(n);
                                progressed = true;
                            }
                            SurveyMsg::Done(r) => {
                                e.state = match r {
                                    Ok(s) => SurveyState::Ready(Counted::new(s)),
                                    Err(m) => SurveyState::Failed(m),
                                };
                                rebuild = true;
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        ended = true;
                        break;
                    }
                }
            }
            if ended {
                if let Some(job) = self.survey_job.take() {
                    let _ = job.handle.join();
                }
                // A thread that ended without a result leaves its key counting for ever.
                if let Some(e) = &mut self.survey {
                    if matches!(e.state, SurveyState::Counting(_)) {
                        e.state = SurveyState::Failed("the count stopped".into());
                        changed = true;
                        rebuild = true;
                    }
                }
            }
        }
        if wanted && self.survey_job.is_none() && self.survey.is_none() {
            self.start_survey();
            changed = true;
            rebuild = true;
        }
        if rebuild || self.rows_wanted != self.survey_wanted() {
            self.rebuild_rows();
        } else if progressed {
            if let Some(SurveyEntry {
                state: SurveyState::Counting(n),
                ..
            }) = &self.survey
            {
                self.rule_status = Some(counting_row(*n));
            }
        }
        changed
    }

    /// Counts the draft's folder on the "archive-survey" thread, with the rule lines `check_exclude` accepts.
    fn start_survey(&mut self) {
        let Some(key) = SurveyKey::of(&self.create, &self.check) else {
            return;
        };
        let d = &self.create;
        let opts = CreateOptions {
            input: key.input.clone(),
            name: d.name.clone(),
            dest: key.dest.clone(),
            max_size: max_size_from_gb(&d.max_size_text).unwrap_or(DEFAULT_MAX_SIZE),
            mode: d.mode,
            loader_plugin: d.loader_plugin,
            exclude: key.exclude.clone(),
            exclude_except: key.except.clone(),
            exclude_files: key.files.clone(),
        };
        #[cfg(feature = "test-hooks")]
        let hold = self.hold_survey.take();
        #[cfg(not(feature = "test-hooks"))]
        let hold: Option<Receiver<()>> = None;
        #[cfg(feature = "test-hooks")]
        let exited = self.survey_exited.take();
        #[cfg(not(feature = "test-hooks"))]
        let exited: Option<Sender<()>> = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        #[cfg(feature = "test-hooks")]
        let reads = self.survey_reads.take();
        #[cfg(feature = "test-hooks")]
        let not_on = self.survey_not_on.take();
        #[cfg(feature = "test-hooks")]
        let stuck = self.survey_stuck.take();
        let work = move || {
            #[cfg(feature = "test-hooks")]
            if let Some(stuck) = stuck {
                drop(stuck.lock());
            }
            #[cfg(feature = "test-hooks")]
            assert_ne!(
                not_on,
                Some(std::thread::current().id()),
                "the count ran on the UI thread"
            );
            let mut hold = hold;
            let cancelled = || stop.load(Ordering::Relaxed);
            let mut progress = |n| {
                let _ = tx.send(SurveyMsg::Progress(n));
                if let Some(h) = hold.take() {
                    loop {
                        match h.recv_timeout(std::time::Duration::from_millis(10)) {
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                                if !stop.load(Ordering::Relaxed) => {}
                            _ => break,
                        }
                    }
                }
            };
            #[cfg(feature = "test-hooks")]
            let r = match reads {
                Some(reads) => {
                    vfs::pack::survey_with_hooks(&opts, &cancelled, &mut progress, &mut |_| {
                        reads.fetch_add(1, Ordering::Relaxed);
                    })
                }
                None => vfs::archive::survey(&opts, &cancelled, &mut progress),
            };
            #[cfg(not(feature = "test-hooks"))]
            let r = vfs::archive::survey(&opts, &cancelled, &mut progress);
            let _ = tx.send(SurveyMsg::Done(r.map_err(|e| e.to_string())));
            if let Some(x) = exited {
                let _ = x.send(());
            }
        };
        let state = match std::thread::Builder::new()
            .name("archive-survey".into())
            .spawn(work)
        {
            Ok(handle) => {
                #[cfg(any(test, feature = "test-hooks"))]
                {
                    self.surveys_started += 1;
                }
                self.survey_job = Some(SurveyJob { cancel, rx, handle });
                SurveyState::Counting(0)
            }
            Err(_) => SurveyState::Failed("the count could not start".into()),
        };
        self.survey = Some(SurveyEntry { key, state });
    }

    /// Why the Extract button is off, or `None`: no archive, a job or dialog, an Overwrite offer, or no shown file.
    pub fn extract_problem(&self) -> Option<&'static str> {
        let Browse::Open(o) = &self.browse else {
            return Some(NO_ARCHIVE);
        };
        self.job_problem()
            .or_else(|| self.extract_gate())
            .or_else(|| o.extract.scope.is_none().then_some(o.extract.why))
    }

    /// Why no file can be extracted from the open archive as shown, or `None`.
    pub fn extract_no_files(&self) -> Option<&'static str> {
        match &self.browse {
            Browse::Open(o) if o.extract.scope.is_none() => Some(o.extract.why),
            _ => None,
        }
    }

    /// What Extract would write now (the scope rule, Note IN8); `None` with no archive or no shown file.
    pub fn extract_scope(&self) -> Option<Scope> {
        match &self.browse {
            Browse::Open(o) => o.extract.scope.clone(),
            _ => None,
        }
    }

    /// The Extract button's text, built when the selection, filter, folder or archive changed.
    pub fn extract_label(&self) -> &str {
        match &self.browse {
            Browse::Open(o) => &o.extract.label,
            _ => EXTRACT_IDLE_LABEL,
        }
    }

    /// Where Extract writes: the chosen folder, or else `<archive stem> extracted` beside the open archive.
    pub fn extract_dest_ref(&self) -> Option<&std::path::Path> {
        match (&self.extract_dest, &self.browse) {
            (Some(p), _) => Some(p),
            (None, Browse::Open(o)) => Some(&o.default_dest),
            _ => None,
        }
    }

    /// `extract_dest_ref`, owned.
    pub fn extract_dest_shown(&self) -> Option<PathBuf> {
        self.extract_dest_ref().map(PathBuf::from)
    }

    /// The destination button's folder dialog, started at the shown destination when it is a folder (checked on the
    /// picker's thread). False when a dialog is open already.
    pub fn pick_extract_folder(&self, ctx: &egui::Context) -> bool {
        let spec = PickerSpec {
            title: Some(EXTRACT_TITLE),
            start_candidates: self
                .extract_dest_ref()
                .into_iter()
                .flat_map(|p| [Some(p), p.parent()])
                .flatten()
                .map(PathBuf::from)
                .collect(),
            ..PickerSpec::folder()
        };
        self.picker
            .request(ctx, PickerPurpose::ArchiveExtractFolder, None, spec)
    }

    /// `Some(OVERWRITE_FIRST)` while an extract result offers Overwrite rows: the next Extract waits for Overwrite or
    /// the result's dismissal.
    pub fn extract_gate(&self) -> Option<&'static str> {
        (self.offered() > 0).then_some(OVERWRITE_FIRST)
    }

    /// No extract or create runs; a shown result never counts. Every start and every picker answer asks this.
    fn no_job_runs(&self) -> bool {
        !self.job_running() && !self.create_checking()
    }

    /// Why no job can start now: one runs, or a file dialog is open. A shown result does not block a start.
    fn job_problem(&self) -> Option<&'static str> {
        if self.job_running() {
            Some(JOB_RUNNING)
        } else if self.create_checking() {
            Some(CHECKING)
        } else {
            self.picker.off()
        }
    }

    /// A choice for the draft whose look has not answered: Create would run the draft without it.
    fn draft_checking(&self) -> bool {
        !self.input_looks.is_empty() || self.exclude_looks.contains(&self.draft_id)
    }

    /// Why Create is off (the first reason), or `None`. Text only: no file is read.
    pub fn create_problem(&self) -> Option<String> {
        let fresh;
        let check = if self.check.is_for(&self.create) {
            &self.check
        } else {
            fresh = DraftCheck::new(&self.create);
            &fresh
        };
        self.problem_with(check, &self.create).map(str::to_owned)
    }

    /// `create_problem` from the check `refresh_check` last made: what the Create button reads each frame.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn create_off(&self) -> Option<&str> {
        self.problem_with(&self.check, &self.create)
    }

    /// `create_off` for the draft the frame is editing, which the page takes out of `create` while the form draws.
    pub fn create_off_for(&self, d: &CreateDraft) -> Option<&str> {
        self.problem_with(&self.check, d)
    }

    fn problem_with<'a>(&'a self, c: &'a DraftCheck, d: &CreateDraft) -> Option<&'a str> {
        if d.input.is_none() {
            return Some(NO_INPUT);
        }
        if d.dest.is_none() {
            return Some(NO_DEST);
        }
        c.name_error
            .as_deref()
            .or(c.size_error.as_deref())
            .or(c.exclude_error.as_deref())
            .or(c.except_error.as_deref())
            .or_else(|| self.draft_checking().then_some(CHECKING))
            .or_else(|| self.job_problem())
    }

    /// Checks the draft's text fields again when they changed since the last check; the Create tab calls it before it
    /// draws.
    pub fn refresh_check(&mut self) {
        if !self.check.is_for(&self.create) {
            self.check = DraftCheck::new(&self.create);
            self.rebuild_rows();
        }
        if self
            .form_text
            .as_ref()
            .is_none_or(|t| !t.key.is_for(&self.create))
        {
            self.form_text = Some(FormText::new(&self.create));
        }
        if self.spelling.is_some() {
            let dest = self.create.dest.as_ref();
            if self.dest_id.as_ref().map(|(d, _)| d) != dest {
                let dest = dest.cloned();
                self.dest_id = dest.clone().map(|d| (d, None));
                if let Some(d) = dest {
                    self.look(move || {
                        let id = std::fs::canonicalize(&d).ok();
                        Box::new(move |m: &mut ArchivesModel| {
                            if let Some((at, kept)) = &mut m.dest_id {
                                if *at == d {
                                    *kept = id;
                                }
                            }
                        })
                    });
                }
            }
        }
    }

    /// The folded Options line, as of the last `refresh_check`.
    pub fn options_summary(&self) -> &str {
        self.form_text.as_ref().map_or("", |t| &t.summary)
    }

    /// The line that says what Create writes and where for the draft `d` the frame is editing; `None` until the Name is set.
    /// The cached line is used while it is for `d`; on the frame an edit first shows it is made again, so it never names the old Name.
    pub fn output_line_for(&self, d: &CreateDraft) -> Option<std::borrow::Cow<'_, str>> {
        match &self.form_text {
            Some(t) if t.key.name == d.name && t.key.dest == d.dest => {
                t.output.as_deref().map(std::borrow::Cow::Borrowed)
            }
            _ => output_line(d).map(std::borrow::Cow::Owned),
        }
    }

    /// The "Will write" lines for `d`, as `output_line_for`.
    pub fn will_write_for(&self, d: &CreateDraft) -> Option<std::borrow::Cow<'_, WillWrite>> {
        match &self.form_text {
            Some(t) if t.key.name == d.name && t.key.dest == d.dest => {
                t.will_write.as_ref().map(std::borrow::Cow::Borrowed)
            }
            _ => will_write(d).map(std::borrow::Cow::Owned),
        }
    }

    /// The loader tick's text for `d`, as `output_line_for`.
    pub fn loader_tick_for(&self, d: &CreateDraft) -> Option<std::borrow::Cow<'_, str>> {
        match &self.form_text {
            Some(t) if t.key.name == d.name => t.tick.as_deref().map(std::borrow::Cow::Borrowed),
            _ => loader_tick(d).map(std::borrow::Cow::Owned),
        }
    }

    /// Whether the rows under the `kind` box were built for `text`. They are not on the frame an edit first shows:
    /// `refresh_check` rebuilds them at the start of the next one, and the old count must not stand under the new rule.
    pub fn rows_current(&self, kind: RuleKind, text: &str) -> bool {
        match kind {
            RuleKind::Exclude => self.check.exclude_text == text,
            RuleKind::Except => self.check.except_text == text,
        }
    }

    /// The errors under the Name, Split archives at and pattern fields, from the last `refresh_check`.
    pub fn name_error(&self) -> Option<&str> {
        self.check.name_error.as_deref()
    }

    pub fn size_error(&self) -> Option<&str> {
        self.check.size_error.as_deref()
    }

    pub fn exclude_error(&self) -> Option<&str> {
        self.check.exclude_error.as_deref()
    }

    pub fn except_error(&self) -> Option<&str> {
        self.check.except_error.as_deref()
    }

    /// Whether a still-pack pattern matches the picked file at `i` (it is still left out), from the last `refresh_check`.
    pub fn excepted(&self, i: usize) -> bool {
        self.check.excepted.get(i).copied().unwrap_or(false)
    }

    /// A Create-tab folder answer of generation `g` applies only while `g` is current and no job runs.
    fn create_pick_ok(&self, g: u64) -> bool {
        g == self.pick_generation && self.no_job_runs()
    }

    /// The Create tab's Folder Choose…. False when a dialog is open already.
    pub fn pick_create_input(&mut self, ctx: &egui::Context) -> bool {
        let spec = PickerSpec {
            title: Some("Folder to pack"),
            start_candidates: self.create.input.iter().cloned().collect(),
            ..PickerSpec::folder()
        };
        let g = self.pick_generation;
        self.picker
            .request(ctx, PickerPurpose::ArchiveCreateInput(g), None, spec)
    }

    /// The Create tab's Destination Choose…. False when a dialog is open already.
    pub fn pick_create_dest(&mut self, ctx: &egui::Context) -> bool {
        let dest = self.create.dest.as_deref();
        let spec = PickerSpec {
            title: Some("Put the archives in"),
            start_candidates: [dest, dest.and_then(Path::parent)]
                .into_iter()
                .flatten()
                .map(Path::to_owned)
                .collect(),
            ..PickerSpec::folder()
        };
        let g = self.pick_generation;
        self.picker
            .request(ctx, PickerPurpose::ArchiveCreateDest(g), None, spec)
    }

    /// Leave out a file…: one file, opened at the folder to pack. False with no folder chosen, while a job runs, or when a
    /// dialog is open already.
    pub fn pick_create_exclude(&mut self, ctx: &egui::Context) -> bool {
        let Some(input) = self.create.input.clone() else {
            return false;
        };
        if !self.no_job_runs() {
            return false;
        }
        let spec = PickerSpec {
            title: Some("Leave out a file"),
            kind: PickerKind::File {
                filter: ("All files", &["*"]),
            },
            start: None,
            start_candidates: vec![input],
        };
        let asked = self.picker.request(
            ctx,
            PickerPurpose::ArchiveCreateExclude(self.draft_id),
            None,
            spec,
        );
        if asked {
            self.exclude_pending = Some(self.pick_generation);
        }
        asked
    }

    /// Chooses the folder to pack: an empty name becomes `default_name(folder)` and an empty destination
    /// `<folder> packed` beside it, as in the Pack dialog. Choosing a different folder clears its picked files.
    /// Nothing changes while a job runs.
    pub fn set_create_input(&mut self, folder: PathBuf) {
        if !self.no_job_runs() {
            return;
        }
        self.input_seq += 1;
        self.input_looks.clear();
        self.cut_choices.clear();
        self.apply_input(folder, self.input_seq);
    }

    /// The choice `ticket` is made: `folder` becomes the Mod folder, at once or once it has been looked at.
    fn apply_input(&mut self, folder: PathBuf, ticket: u64) {
        if !self.no_job_runs() {
            self.choice_dropped += 1;
            return;
        }
        let old = match &self.create.input {
            Some(old) if *old != folder => old.clone(),
            old => {
                let same = old.is_some();
                return self.choose_input(folder, same);
            }
        };
        // Which folder it is decides what becomes of the picked files, so nothing changes until the answer.
        // Older than every choice still waiting.
        self.input_looks.insert(0, ticket);
        let started = self.look(move || {
            let same = same_folder(&old, &folder) == Some(true);
            Box::new(move |m: &mut ArchivesModel| {
                m.choice_dropped += u32::from(m.cut_choices.remove(&ticket));
                if !m.end_choice(ticket) {
                    return;
                }
                if m.no_job_runs() {
                    m.supersede(ticket);
                    m.choose_input(folder, same);
                } else {
                    m.choice_dropped += 1;
                }
            })
        });
        if !started {
            self.end_choice(ticket);
        }
    }

    fn choose_input(&mut self, folder: PathBuf, same: bool) {
        let d = &mut self.create;
        let had_folder = d.input.is_some();
        if same {
            if d.name.is_empty() {
                d.name = default_name(&folder);
                self.filled.0 = d.name.clone();
            }
            if d.dest.is_none() {
                d.dest = packed_beside(&folder);
                self.filled.1 = d.dest.clone();
            }
            d.input = Some(folder);
            return;
        }
        // Name and Destination follow the folder while they still hold what was filled in for the last one (Note IM).
        let follow_name = d.name.is_empty() || d.name == self.filled.0;
        let follow_dest = d.dest.is_none() || d.dest == self.filled.1;
        if follow_name {
            d.name = default_name(&folder);
        }
        if follow_dest {
            d.dest = packed_beside(&folder);
        }
        self.kept = (had_folder && !(follow_name && follow_dest)).then(|| Kept {
            name: !follow_name,
            dest: !follow_dest,
            at_name: d.name.clone(),
            at_dest: d.dest.clone(),
        });
        self.filled = (
            if follow_name {
                d.name.clone()
            } else {
                self.filled.0.clone()
            },
            if follow_dest {
                d.dest.clone()
            } else {
                self.filled.1.clone()
            },
        );
        d.input = Some(folder);
        d.exclude_files.clear();
        self.exclude_note = None;
        self.draft_id += 1;
    }

    /// The note for a Name or Destination `set_create_input` kept, while `d` still has the values it was made for.
    pub fn kept_note(&self, d: &CreateDraft) -> Option<&'static str> {
        let k = self.kept.as_ref()?;
        if d.name != k.at_name || d.dest != k.at_dest {
            return None;
        }
        Some(match (k.name, k.dest) {
            (true, true) => KEPT_BOTH,
            (true, false) => KEPT_NAME,
            _ => KEPT_DEST,
        })
    }

    /// A Leave out a file… answer: for the current draft and generation, while no job runs, a file below the
    /// folder is added once as its `exclude_key`; another file, or a name `exclude_key` refuses, only leaves a note.
    fn exclude_picked(&mut self, id: u64, path: Option<PathBuf>) {
        let asked = self.exclude_pending.take();
        let Some(path) = path else {
            return;
        };
        if id != self.draft_id || asked != Some(self.pick_generation) || !self.no_job_runs() {
            return;
        }
        let Some(input) = self.create.input.clone() else {
            return;
        };
        #[cfg(feature = "test-hooks")]
        let as_kind = self.leaf_kind;
        self.exclude_looks.push(id);
        let started = self.look(move || {
            // Resolve the containing folder before folding the key. Keep the file name as picked.
            let rel = std::fs::canonicalize(&input).ok().and_then(|input| {
                let parent = std::fs::canonicalize(path.parent()?).ok()?;
                below(&input, &parent.join(path.file_name()?))
            });
            #[cfg(feature = "test-hooks")]
            let kind = as_kind.unwrap_or_else(|| LeafKind::of(&path));
            #[cfg(not(feature = "test-hooks"))]
            let kind = LeafKind::of(&path);
            Box::new(move |m: &mut ArchivesModel| {
                if let Some(at) = m.exclude_looks.iter().position(|&d| d == id) {
                    m.exclude_looks.remove(at);
                }
                if id == m.draft_id && m.no_job_runs() {
                    m.exclude_looked(rel, kind);
                }
            })
        });
        if !started {
            self.exclude_looks.pop();
        }
    }

    fn exclude_looked(&mut self, rel: Option<PathBuf>, kind: LeafKind) {
        let Some(rel) = rel else {
            self.exclude_note = Some(OUTSIDE_INPUT.into());
            return;
        };
        // Create packs nothing that sits directly in the folder, so a pick there would be a rule that never matches.
        if rel.components().count() == 1 {
            self.exclude_note = Some(ROOT_LEVEL_PICK.into());
            return;
        }
        // The walk skips a link, so its name would exclude a regular file that differs only by case.
        if kind != LeafKind::File {
            self.exclude_note = Some(NOT_A_FILE_PICK.into());
            return;
        }
        match exclude_key(&rel.to_string_lossy()) {
            Ok(key) => {
                if !self.create.exclude_files.contains(&key) {
                    self.create.exclude_files.push(key);
                }
                self.exclude_note = None;
            }
            Err(e) => self.exclude_note = Some(e),
        }
    }

    /// A picked file's Remove.
    pub fn remove_picked(&mut self, i: usize) {
        if i < self.create.exclude_files.len() && self.no_job_runs() {
            self.create.exclude_files.remove(i);
        }
    }

    /// The Create button's request, for `SdcApp::ui`: the leave-out and still-pack boxes' rules when the draft passes the
    /// tab's checks (the app saves them, then calls `start_create_with` with the rules the save took), else `None` and
    /// nothing to save.
    pub fn take_create_request(&mut self) -> Option<(Vec<String>, Vec<String>)> {
        if !std::mem::take(&mut self.create_request) || self.create_problem().is_some() {
            return None;
        }
        Some((
            rule_lines(&self.create.exclude_text),
            rule_lines(&self.create.except_text),
        ))
    }

    /// [`Self::start_create_with`] with the boxes' own rules.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn start_create(&mut self) {
        let exclude = rule_lines(&self.create.exclude_text);
        let exclude_except = rule_lines(&self.create.except_text);
        self.start_create_with(exclude, exclude_except);
    }

    /// Lets go of every handle this page holds on an archive in `dest` (or whose folder cannot be resolved), then lets
    /// Pack start (`take_pack_released`): Browse is closed, the open workers a newer open replaced are joined, and an
    /// Extract result of such an archive is dismissed. A publish exclusively opens the copy it displaces, which fails
    /// while this app holds a handle (Note NW1). A running Extract is not cancelled: Pack and Create then end with their
    /// own message. A thread does the looking and the joining, so the answer can come frames later.
    pub fn release_for_pack(&mut self, dest: &Path) {
        self.pack_released = false;
        self.pack_wait = Some(self.new_wait(dest));
        self.ask_release(Who::Pack);
    }

    /// True once when the Pack that asked may start.
    pub fn take_pack_released(&mut self) -> bool {
        std::mem::take(&mut self.pack_released)
    }

    /// The Pack dialog's Cancel while its folder is checked.
    pub fn cancel_pack_release(&mut self) {
        self.pack_wait = None;
        self.pack_released = false;
    }

    /// Whether Create waits for the look at its destination.
    pub fn create_checking(&self) -> bool {
        self.create_wait.is_some()
    }

    /// The page's Cancel while Create's folder is checked.
    pub fn cancel_check(&mut self) {
        self.create_wait = None;
    }

    fn new_wait(&mut self, dest: &Path) -> Wait {
        self.tickets += 1;
        Wait {
            ticket: self.tickets,
            dest: dest.to_path_buf(),
            cleared: false,
            there: false,
            stamp: (0, 0),
        }
    }

    fn wait_of(&mut self, who: Who) -> Option<&mut Wait> {
        match who {
            Who::Create => self.create_wait.as_mut().map(|w| &mut w.0),
            Who::Pack => self.pack_wait.as_mut(),
        }
    }

    /// What the page holds: moves with every open and every landed result.
    fn held(&self) -> (u64, u64) {
        (self.generation, self.result_seq)
    }

    /// Asks a thread which of the page's archives lie in the waiting destination.
    fn ask_release(&mut self, who: Who) {
        let stamp = self.held();
        let shown = match &self.browse {
            Browse::Open(o) => Some(o.archive.path().to_path_buf()),
            Browse::Opening(p) => Some(p.clone()),
            _ => None,
        };
        let extracted = match &self.job {
            Job::Extracted { request, .. } => Some(request.archive.path().to_path_buf()),
            _ => None,
        };
        let Some(wait) = self.wait_of(who) else {
            return;
        };
        wait.cleared = false;
        let (ticket, dest) = (wait.ticket, wait.dest.clone());
        let started = self.look(move || {
            // A folder that is not there holds no archive. One that is there but cannot be compared counts as the
            // archive's (`lies_in`).
            let there = !matches!(dest.try_exists(), Ok(false));
            let lies_in = |p: Option<PathBuf>| {
                there
                    && p.is_some_and(|p| {
                        p.parent()
                            .and_then(|f| same_folder(f, &dest))
                            .unwrap_or(true)
                    })
            };
            let (shown, extracted) = (lies_in(shown), lies_in(extracted));
            Box::new(move |m: &mut ArchivesModel| {
                if m.wait_of(who).is_none_or(|w| w.ticket != ticket) {
                    return;
                }
                // The page holds something else now: look again.
                if stamp != m.held() {
                    return m.ask_release(who);
                }
                if shown {
                    m.close_browse();
                }
                if extracted {
                    m.dismiss_result();
                }
                let now = m.held();
                if let Some(w) = m.wait_of(who) {
                    (w.cleared, w.there, w.stamp) = (true, there, now);
                }
                m.advance_release(who);
            })
        });
        if !started {
            self.drop_wait(who);
        }
    }

    /// Starts what waits once nothing it named is held: replaced open workers are joined first.
    fn advance_release(&mut self, who: Who) {
        let held = self.held();
        let Some(wait) = self.wait_of(who).filter(|w| w.cleared) else {
            return;
        };
        if wait.there {
            if wait.stamp != held {
                return self.ask_release(who);
            }
            if !self.stale_open.is_empty() {
                return self.join_stale(who);
            }
            if self.joining > 0 {
                return;
            }
        }
        match who {
            Who::Create => {
                if let Some((_, options, cap_text)) = self.create_wait.take() {
                    self.run_create(options, cap_text);
                }
            }
            Who::Pack => {
                self.pack_wait = None;
                self.pack_released = true;
            }
        }
    }

    /// Each was told to stop when it was replaced; none may still hold its archive open.
    fn join_stale(&mut self, who: Who) {
        // Shared, so a thread that can't start does not take the handles with it.
        let held = Arc::new(std::sync::Mutex::new(std::mem::take(&mut self.stale_open)));
        let theirs = held.clone();
        self.joining += 1;
        let started = self.look(move || {
            let handles = std::mem::take(&mut *theirs.lock().unwrap_or_else(|e| e.into_inner()));
            #[cfg(feature = "test-hooks")]
            let mut joined = 0;
            for h in handles {
                let _result = h.join();
                #[cfg(feature = "test-hooks")]
                if _result.is_ok() {
                    joined += 1;
                }
            }
            Box::new(move |m: &mut ArchivesModel| {
                #[cfg(feature = "test-hooks")]
                {
                    m.readers_joined += joined;
                }
                m.joining -= 1;
                m.advance_release(Who::Create);
                m.advance_release(Who::Pack);
            })
        });
        if !started {
            self.joining -= 1;
            self.stale_open
                .append(&mut held.lock().unwrap_or_else(|e| e.into_inner()));
            self.drop_wait(who);
        }
    }

    /// No thread to check with: nothing starts.
    fn drop_wait(&mut self, who: Who) {
        self.check_failed = true;
        match who {
            Who::Create => self.create_wait = None,
            Who::Pack => self.pack_wait = None,
        }
    }
    /// Runs the draft with these leave-out and still-pack rules on the "archive-create" thread (the app passes the
    /// lists its save published, Note IQ7). Nothing starts while `create_problem` has a reason. The run starts once the
    /// page holds nothing in the destination (see `release_for_pack`), with the options of this call. The picked files
    /// go with this run.
    pub fn start_create_with(&mut self, exclude: Vec<String>, exclude_except: Vec<String>) {
        if self.create_problem().is_some() {
            return;
        }
        let d = &self.create;
        let (Some(input), Some(dest), Ok(max_size)) = (
            d.input.clone(),
            d.dest.clone(),
            max_size_from_gb(&d.max_size_text),
        ) else {
            return;
        };
        let cap_text = d.max_size_text.trim().to_owned();
        let options = CreateOptions {
            input,
            name: d.name.clone(),
            dest,
            max_size,
            mode: d.mode,
            loader_plugin: d.loader_plugin,
            exclude,
            exclude_except,
            exclude_files: d.exclude_files.clone(),
        };
        let wait = self.new_wait(&options.dest);
        self.create_wait = Some((wait, options, cap_text));
        self.ask_release(Who::Create);
    }

    fn run_create(&mut self, options: CreateOptions, cap_text: String) {
        self.cancel_survey();
        self.create.exclude_files.clear();
        self.exclude_note = None;
        self.kept = None;
        // A choice made while this run waited to start is not for the form it leaves.
        self.cut_choices.extend(self.input_looks.drain(..));
        self.draft_id += 1;
        self.pick_generation += 1;
        self.exclude_pending = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        #[cfg(feature = "test-hooks")]
        let hold = self.hold_after_first_file.take();
        #[cfg(not(feature = "test-hooks"))]
        let hold: Option<Receiver<()>> = None;
        #[cfg(feature = "test-hooks")]
        let hold_before_question = self.hold_before_question.take();
        #[cfg(not(feature = "test-hooks"))]
        let hold_before_question: Option<Receiver<()>> = None;
        #[cfg(feature = "test-hooks")]
        let strip_times = self.strip_question_times;
        #[cfg(not(feature = "test-hooks"))]
        let strip_times = false;
        #[cfg(feature = "test-hooks")]
        let create_result_override = self.create_result_override.take();
        #[cfg(feature = "test-hooks")]
        let drop_result = std::mem::take(&mut self.drop_result);
        #[cfg(not(feature = "test-hooks"))]
        let drop_result = false;
        let (tx, rx) = std::sync::mpsc::channel();
        let opts = options.clone();
        let work = move || {
            let mut hold = hold;
            let mut hold_before_question = hold_before_question;
            let r = create(
                &opts,
                &|| cancel.load(Ordering::Relaxed),
                &mut |p| {
                    // The unbounded channel keeps the worker from waiting for the UI. A failed send
                    // means the receiver was dropped with the job, so there is nothing to notify.
                    let _ = tx.send(JobMsg::Progress(p));
                    if let Some(h) = hold.take() {
                        let _ = h.recv();
                    }
                },
                &mut |files| {
                    if let Some(h) = hold_before_question.take() {
                        let _ = h.recv_timeout(std::time::Duration::from_secs(30));
                    }
                    let (reply, answer) = std::sync::mpsc::channel();
                    let mut files = files.to_vec();
                    if strip_times {
                        for seen in files.iter_mut().filter_map(|f| f.seen.as_mut()) {
                            seen.modified = None;
                        }
                    }
                    tx.send(JobMsg::Question(files, reply)).is_ok()
                        && answer.recv().unwrap_or(false)
                },
            );
            if drop_result {
                return;
            }
            #[cfg(feature = "test-hooks")]
            let r = create_result_override.map_or(r, Err);
            let _ = tx.send(JobMsg::Created(
                r.map_err(|e| CreateFailure::for_run(e, &cap_text)),
            ));
        };
        match std::thread::Builder::new()
            .name("archive-create".into())
            .spawn(work)
        {
            Ok(h) => {
                self.worker = Some(h);
                self.job_rx = Some(rx);
                self.job = Job::Creating {
                    options,
                    progress: Progress::default(),
                    pace: Pace::new(Instant::now()),
                    question: None,
                };
            }
            // As a worker that ends without its result.
            Err(_) => self.land_create(
                options,
                Err(CreateFailure::Other {
                    message: CREATE_STOPPED.into(),
                }),
            ),
        }
    }

    /// Browse shows nothing: the open worker's channel goes (with any archive it sent and `poll` has not taken) and the
    /// worker is told to stop and left for `join_stale`.
    fn close_browse(&mut self) {
        self.browse = Browse::Empty;
        self.generation += 1;
        self.rx = None;
        self.open_stop.store(true, Ordering::Relaxed);
        self.stale_open.extend(self.open_worker.take());
    }

    /// A Create result's Open: `<dest>\<file_name>` of that run, in the Browse tab.
    pub fn open_created(&mut self, file_name: &str) {
        let Job::Created {
            options,
            result: Ok(_),
        } = &self.job
        else {
            return;
        };
        let path = options.dest.join(file_name);
        self.set_tab(PageTab::Browse);
        self.open(path);
    }

    /// The Extract click: the job starts at once, writing to the shown destination. A click drawn with a scope the page
    /// no longer has (a filter or selection edit landed in its frame) writes nothing.
    pub fn request_extract(&mut self, scope: Scope) {
        if self.extract_problem().is_some() || self.extract_scope().as_ref() != Some(&scope) {
            return;
        }
        let (Browse::Open(o), Some(dest)) = (&self.browse, self.extract_dest_shown()) else {
            return;
        };
        let request = ExtractRequest {
            archive: o.archive.clone(),
            dest,
            scope,
        };
        self.start_extract(request, Overwrite::No);
    }

    /// Runs `request` on the "archive-extract" thread. Nothing starts while a job runs.
    pub fn start_extract(&mut self, request: ExtractRequest, overwrite: Overwrite) {
        if !self.no_job_runs() {
            return;
        }
        self.pick_generation += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        #[cfg(feature = "test-hooks")]
        let hold = self.hold_after_first_file.take();
        #[cfg(not(feature = "test-hooks"))]
        let hold: Option<Receiver<()>> = None;
        #[cfg(feature = "test-hooks")]
        let drop_result = std::mem::take(&mut self.drop_result);
        #[cfg(not(feature = "test-hooks"))]
        let drop_result = false;
        let (tx, rx) = std::sync::mpsc::channel();
        let archive = request.archive.clone();
        let opts = ExtractOptions {
            dest: request.dest.clone(),
            scope: request.scope.clone(),
            overwrite,
        };
        let work = move || {
            let mut hold = hold;
            let r = extract(
                &archive,
                &opts,
                &|| cancel.load(Ordering::Relaxed),
                &mut |p| {
                    // Never blocks (unbounded channel); an error only means the page's model is gone.
                    let _ = tx.send(JobMsg::Progress(p));
                    if let Some(h) = hold.take() {
                        let _ = h.recv();
                    }
                },
            );
            if drop_result {
                return;
            }
            // A cancel seen before a batch returns the report so far; one that came during the last batch is not one.
            let (cancelled, result) = match r {
                Ok(report) => (false, Ok(report)),
                Err(ExtractError::Cancelled(report)) => (true, Ok(report)),
                Err(e) => (false, Err(e.to_string())),
            };
            let _ = tx.send(JobMsg::Done { cancelled, result });
        };
        match std::thread::Builder::new()
            .name("archive-extract".into())
            .spawn(work)
        {
            Ok(h) => {
                self.worker = Some(h);
                self.job_rx = Some(rx);
                self.job = Job::Extracting {
                    request,
                    progress: Progress::default(),
                    pace: Pace::new(Instant::now()),
                };
            }
            // As a worker that ends without its result.
            Err(_) => self.land_extract(request, false, Err(JOB_STOPPED.into())),
        }
    }

    /// The result's Overwrite: the same archive and destination again, for exactly the rows `approvals` offers, each
    /// replaced only while it is still the file the result listed.
    pub fn overwrite_listed(&mut self) {
        let Job::Extracted {
            request,
            result: Ok(report),
            ..
        } = &self.job
        else {
            return;
        };
        let (items, approvals) = report.approvals();
        if items.is_empty() {
            return;
        }
        let request = ExtractRequest {
            archive: request.archive.clone(),
            dest: request.dest.clone(),
            scope: Scope::Items(items),
        };
        self.job = Job::Idle;
        self.start_extract(request, Overwrite::Listed(approvals));
    }

    /// Answers the current batch only. A later question requires its own answer.
    pub fn answer_replace(&mut self, replace: bool) {
        let Job::Creating { question, .. } = &mut self.job else {
            return;
        };
        if replace && question.as_ref().is_some_and(|q| !q.can_replace) {
            return;
        }
        if let Some(question) = question.take() {
            let _ = question.reply.send(replace);
        }
    }

    /// Cancel: the job stops before its next batch; the page shows what it wrote.
    pub fn cancel_job(&mut self) {
        if self.job_running() {
            // Create checks cancellation immediately after ask returns, including a dropped reply.
            self.cancel.store(true, Ordering::Relaxed);
            if let Job::Creating { question, .. } = &mut self.job {
                *question = None;
            }
        }
    }

    /// The result's x, for an extract's or a create's (whatever it says); it drops an Overwrite offer with it.
    pub fn dismiss_result(&mut self) {
        if matches!(
            self.job,
            Job::Created {
                result: Err(CreateFailure::Moved(_)),
                ..
            }
        ) {
            self.dismiss_kept_report();
        }
        if matches!(self.job, Job::Extracted { .. } | Job::Created { .. }) {
            self.job = Job::Idle;
            self.band = None;
            self.pick_generation += 1;
        }
    }

    /// Tests: the dismissed band is gone, with its rows and toggle.
    #[cfg(feature = "test-hooks")]
    pub fn band_is_cleared(&self) -> bool {
        self.band.is_none()
    }

    /// The cached rows for the current result that lists files in the way.
    pub fn foreign_rows(&self) -> &[String] {
        match &self.job {
            Job::Created {
                result: Err(CreateFailure::Foreign(_) | CreateFailure::Declined(_)),
                ..
            } => &self.foreign_rows,
            _ => &[],
        }
    }

    /// The result's rule warnings as drawn (`Warning: {w}`), formatted when the result landed.
    pub fn warning_rows(&self) -> &[String] {
        match self.job {
            Job::Created {
                result: Ok(_) | Err(CreateFailure::NothingToPack { .. }),
                ..
            } => &self.warning_rows,
            _ => &[],
        }
    }

    /// The shown Create result's archives as `created_text` lines, in the order the report lists them.
    pub fn created_rows(&self) -> &[String] {
        match self.job {
            Job::Created { result: Ok(_), .. } => &self.created_rows,
            _ => &[],
        }
    }

    pub fn wrote_rows(&self) -> &[String] {
        match self.job {
            Job::Created { result: Ok(_), .. } => &self.wrote_rows,
            _ => &[],
        }
    }

    pub fn removed_rows(&self) -> &[String] {
        match self.job {
            Job::Created { result: Ok(_), .. } => &self.removed_rows,
            _ => &[],
        }
    }

    pub fn saving_row(&self) -> Option<&str> {
        match self.job {
            Job::Created { result: Ok(_), .. } => self.saving_row.as_deref(),
            _ => None,
        }
    }

    /// Said under the Name when it differs only in case from what the last Create wrote in this destination.
    pub fn spelling_note_for(&self, d: &CreateDraft) -> Option<&str> {
        let s = self.spelling.as_ref()?;
        let dest = d.dest.as_deref()?;
        let same_folder = dest == s.dest
            || matches!((&self.dest_id, &s.dest_id), (Some((at, Some(id))), Some(then))
                if at == dest && id == then);
        (same_folder && d.name != s.name && d.name.eq_ignore_ascii_case(&s.name))
            .then_some(s.note.as_str())
    }

    /// How many files the result's Overwrite replaces; 0 hides it.
    pub fn offered(&self) -> usize {
        match self.job {
            Job::Extracted { .. } => self.offered,
            _ => 0,
        }
    }

    pub fn job_running(&self) -> bool {
        matches!(self.job, Job::Extracting { .. } | Job::Creating { .. })
    }

    /// Running with its cancel set: nothing undoes that.
    pub fn job_stopping(&self) -> bool {
        self.job_running() && self.cancel.load(Ordering::Relaxed)
    }

    /// The window's close request: true while a job runs, and then the close waits. The page asks Stop and close or
    /// Keep going; once the job is stopping it asks nothing and the window closes when the job has ended. Also true,
    /// asking nothing, while a recovery report has not been drawn yet: the close then shows it on Create (IQ5, ruling
    /// C10), and once it has been drawn the next close goes through.
    pub fn blocks_close(&mut self) -> bool {
        if !self.job_running() {
            if self.report_unseen() {
                if let (
                    Job::Created {
                        result: Err(CreateFailure::Moved(_)),
                        ..
                    },
                    Some(band),
                ) = (&self.job, &mut self.band)
                {
                    band.open = true;
                }
                self.bring_report();
                return true;
            }
            return false;
        }
        if self.job_stopping() {
            self.close_after = true;
            // A question still up would let Keep going drop the close this request holds.
            self.close_question = false;
        } else {
            self.close_question = true;
        }
        true
    }

    /// Selects Create for the recovery report and asks the page to scroll to it (Note IQ5).
    fn bring_report(&mut self) {
        self.set_tab(PageTab::Create);
        self.show_create = true;
        self.scroll_to_report = true;
    }

    /// The close question's answer. Stop: cancel, and close once the job has ended. Keep going: the window stays.
    pub fn resolve_close(&mut self, stop: bool) {
        self.close_question = false;
        if !stop {
            self.close_after = false;
        } else if self.job_running() {
            self.cancel_job();
            self.close_after = true;
        } else {
            self.close_ready = true;
        }
    }

    /// The archive an open just landed on, once, for `SdcApp::ui` to put at the front of the recent archives.
    pub fn take_recent_push(&mut self) -> Option<PathBuf> {
        self.recent_push.take()
    }

    /// True once after a job that held a close has ended and its thread is joined.
    pub fn take_close_ready(&mut self) -> bool {
        std::mem::take(&mut self.close_ready)
    }

    /// True once after a recovery report took the place of a Stop and close: the window stays, and the report is on
    /// Create, which the app must show whichever view is up (fix-r1 F5).
    pub fn take_show_create(&mut self) -> bool {
        std::mem::take(&mut self.show_create)
    }

    /// A kept recovery report that the Create tab has not drawn yet, whatever job came after it (ruling C12).
    fn report_unseen(&self) -> bool {
        self.report_unseen && self.kept_report.is_some()
    }

    /// The kept recovery report's text was on screen this frame, in the result's details or apart from them, so it has
    /// been seen (ruling C11: only where it is drawn, never from the tab value alone).
    pub fn report_drawn(&mut self) {
        self.report_unseen = false;
    }

    /// A recovery report is kept, so the Create tab shows it (in the band while its result is the shown job).
    pub fn recovery_report_up(&self) -> bool {
        self.kept_report.is_some()
    }

    /// The kept recovery report when a later job has taken the result band's place, for Create to draw apart.
    pub fn kept_report_apart(&self) -> Option<&str> {
        let in_band = matches!(
            self.job,
            Job::Created {
                result: Err(CreateFailure::Moved(_)),
                ..
            }
        );
        self.kept_report.as_deref().filter(|_| !in_band)
    }

    /// The kept recovery report's own x: it is read and gone.
    pub fn dismiss_kept_report(&mut self) {
        self.kept_report = None;
        self.report_unseen = false;
    }

    /// The recovery report, once, for the Messages log (ruling C12).
    pub fn take_recovery_log(&mut self) -> Option<String> {
        self.recovery_log.take()
    }

    /// Tests: the job's worker has returned, so its result (its last send) waits in the channel for the next poll.
    #[cfg(feature = "test-hooks")]
    pub fn job_result_queued(&self) -> bool {
        self.worker.as_ref().is_some_and(|h| h.is_finished())
    }

    /// Drains the job's channel; true when something changed. A worker that ends without its result is
    /// `JOB_STOPPED` or `CREATE_STOPPED`. It runs on both inner tabs, so a tab switch or an open loses no message.
    fn poll_job(&mut self) -> bool {
        let Some(rx) = self.job_rx.take() else {
            return false;
        };
        let mut changed = false;
        loop {
            match rx.try_recv() {
                Ok(JobMsg::Progress(new)) => {
                    changed = true;
                    if let Job::Extracting { progress, pace, .. }
                    | Job::Creating { progress, pace, .. } = &mut self.job
                    {
                        let now = Instant::now();
                        for _ in progress.files_done..new.files_done {
                            pace.finished(now);
                        }
                        *progress = new;
                    }
                }
                Ok(JobMsg::Question(..)) if self.job_stopping() => {}
                Ok(JobMsg::Question(files, reply)) => {
                    changed |= self.land_question(files, reply);
                }
                Ok(JobMsg::Done { cancelled, result }) => {
                    self.job_ended(cancelled, result);
                    return true;
                }
                Ok(JobMsg::Created(result)) => {
                    self.create_ended(result);
                    return true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if matches!(self.job, Job::Creating { .. }) {
                        self.create_ended(Err(CreateFailure::Other {
                            message: CREATE_STOPPED.into(),
                        }));
                    } else {
                        self.job_ended(false, Err(JOB_STOPPED.into()));
                    }
                    return true;
                }
            }
        }
        self.job_rx = Some(rx);
        changed
    }

    fn job_ended(&mut self, cancelled: bool, result: Result<ExtractReport, String>) {
        self.join_worker();
        if let Job::Extracting {
            request, progress, ..
        } = std::mem::take(&mut self.job)
        {
            self.land_extract_done(request, progress.files_done, cancelled, result);
        }
        self.after_job();
    }

    /// `land_extract_done` for a caller without worker progress (a doc shot): the files done are the ones written.
    pub fn land_extract(
        &mut self,
        request: ExtractRequest,
        cancelled: bool,
        result: Result<ExtractReport, String>,
    ) {
        let done = result.as_ref().map_or(0, |r| r.written + r.replaced);
        self.land_extract_done(request, done, cancelled, result);
    }

    /// An extract's result becomes the page's job, with the Overwrite offer, headline, mark and details lines it
    /// implies; the one way a result lands. `done` is the files the run had finished (identical ones included), which
    /// a cancelled headline counts.
    fn land_extract_done(
        &mut self,
        request: ExtractRequest,
        done: usize,
        cancelled: bool,
        result: Result<ExtractReport, String>,
    ) {
        self.offered = result.as_ref().map_or(0, |r| r.approvals().0.len());
        let dest = request.dest.clone();
        if self.open_when_done && result.is_ok() && !cancelled {
            self.open_folder_request = Some(request.dest.clone());
        }
        self.band = Some(extract_band(
            &request,
            done,
            cancelled,
            &result,
            self.offered,
        ));
        self.job = Job::Extracted {
            request,
            cancelled,
            result,
        };
        self.look_at_dest(dest, false);
    }

    /// What a landed result needs to know about its destination: whether it is a folder (Note IY4), and after a Create
    /// that wrote, which folder it is (the spelling note).
    fn look_at_dest(&mut self, dest: PathBuf, spelled: bool) {
        self.dest_is_folder = false;
        self.result_seq += 1;
        let seq = self.result_seq;
        self.look(move || {
            let folder = dest.is_dir();
            let id = spelled.then(|| std::fs::canonicalize(&dest).ok()).flatten();
            Box::new(move |m: &mut ArchivesModel| {
                if seq == m.result_seq {
                    m.dest_is_folder = folder;
                }
                if let (Some(s), Some(id)) = (&mut m.spelling, id) {
                    if s.dest == dest {
                        s.dest_id = Some(id);
                    }
                }
            })
        });
    }

    /// A create's result becomes the page's job, with every string it draws built here, none per frame.
    pub fn land_create(
        &mut self,
        options: CreateOptions,
        result: Result<CreateReport, CreateFailure>,
    ) {
        self.replaced_summary = match &result {
            Ok(report) if !report.replaced.is_empty() => {
                Some(format!("Replaced: {}", report.replaced.join(", ")))
            }
            _ => None,
        };
        self.created_rows = match &result {
            Ok(r) => r.pack.archives.iter().map(created_text).collect(),
            Err(_) => Vec::new(),
        };
        (self.wrote_rows, self.removed_rows, self.saving_row) = match &result {
            Ok(r) => (
                r.pack
                    .plugins
                    .iter()
                    .map(|p| format!("Wrote {p}"))
                    .collect(),
                r.pack
                    .removed
                    .iter()
                    .map(|n| format!("Removed {n}"))
                    .collect(),
                r.saving_line(),
            ),
            Err(_) => (Vec::new(), Vec::new(), None),
        };
        if let Ok(r) = &result {
            self.spelling = Spelling::of(&options, r);
        }
        // Not colour alone: the words say it too.
        self.warning_rows = match &result {
            Ok(r) => r
                .pack
                .warnings
                .iter()
                .map(|w| format!("Warning: {w}"))
                .collect(),
            Err(CreateFailure::NothingToPack { warnings, .. }) => {
                warnings.iter().map(|w| format!("Warning: {w}")).collect()
            }
            Err(_) => Vec::new(),
        };
        self.foreign_rows = match &result {
            Err(CreateFailure::Foreign(files)) => files.iter().map(foreign_text).collect(),
            Err(CreateFailure::Declined(files)) => files.iter().map(question_row).collect(),
            _ => Vec::new(),
        };
        let (dest, spelled) = (options.dest.clone(), result.is_ok());
        self.band = Some(create_band(&options, &result));
        self.job = Job::Created { options, result };
        self.look_at_dest(dest, spelled);
    }

    /// The shown result's mark and headline; `None` while no result shows.
    pub fn result_headline(&self) -> Option<(Mark, &str)> {
        self.shown_band().map(|b| (b.mark, b.headline.as_str()))
    }

    /// The details toggle's text ("Show 3 files", "Show details"); `None` when the result has no details.
    pub fn details_toggle(&self) -> Option<&str> {
        self.shown_band().and_then(|b| b.toggle.as_deref())
    }

    /// The Overwrite offer's source and destination lines, and the replaced count, for an extract result's details.
    pub fn details_lines(&self) -> &[String] {
        self.shown_band().map_or(&[], |b| b.lines.as_slice())
    }

    /// The Overwrite button's caption, built when the result landed.
    pub fn overwrite_caption(&self) -> Option<&str> {
        self.shown_band().and_then(|b| b.overwrite.as_deref())
    }

    /// The "Not written (n)" heading and the rows' texts of an extract result, built when it landed.
    pub fn not_written_text(&self) -> (&str, &[String]) {
        self.shown_band().map_or(("", &[]), |b| {
            (
                b.not_written_heading.as_str(),
                b.not_written_rows.as_slice(),
            )
        })
    }

    pub fn details_open(&self) -> bool {
        self.shown_band().is_some_and(|b| b.open)
    }

    pub fn toggle_details(&mut self) {
        // An offer's source, destination and rows stay in view while Overwrite can act.
        if self.offered() > 0 {
            return;
        }
        if let Some(b) = self.band.as_mut().filter(|b| b.toggle.is_some()) {
            b.open = !b.open;
        }
    }

    fn shown_band(&self) -> Option<&Band> {
        match self.job {
            Job::Extracted { .. } | Job::Created { .. } => self.band.as_ref(),
            _ => None,
        }
    }

    fn create_ended(&mut self, result: Result<CreateReport, CreateFailure>) {
        self.join_worker();
        if let Err(CreateFailure::Moved(text)) = &result {
            self.report_unseen = true;
            self.kept_report = Some(text.clone());
            self.recovery_log = Some(text.clone());
        }
        // A close waiting on the job (a Stop given, or its question still unanswered) gives way to the report.
        if matches!(&result, Err(CreateFailure::Moved(_)))
            && (self.close_after || self.close_question)
        {
            self.close_after = false;
            self.close_question = false;
            self.bring_report();
        }
        if let Job::Creating { options, .. } = std::mem::take(&mut self.job) {
            self.land_create(options, result);
        }
        self.after_job();
    }

    /// The result is the worker's last statement, and a disconnect means it has returned or unwound: the join is
    /// short.
    fn join_worker(&mut self) {
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }

    /// A Stop given earlier, or a close question still unanswered when the job ends by itself, lets the close run
    /// again now (ruling C11): the app's ordinary checks follow, so an unsaved edit still asks.
    fn after_job(&mut self) {
        let asked = std::mem::take(&mut self.close_question);
        if std::mem::take(&mut self.close_after) || asked {
            self.close_ready = true;
        }
    }
}

/// The rules of the Create boxes the user edited (`ArchivesModel::take_create_request`'s lists); `None` for a box left
/// alone. An emptied box is `Some` of no rules.
pub struct CreateRuleEdits {
    pub exclude: Option<Vec<String>>,
    pub exclude_except: Option<Vec<String>>,
}

/// The rules a Create runs with after its save ([`super::AppModel::save_create_rules`]).
pub struct CreateRules {
    pub exclude: Vec<String>,
    pub exclude_except: Vec<String>,
    /// A save took them (or there is no settings file): the boxes' edits are spent.
    pub saved: bool,
}

/// How the warning of a Create that a saved rule stopped begins.
pub const CREATE_REFUSED: &str = "Create did not start";

/// `a`'s rules with `edits` over them, each list as its box would read it (`rule_lines`), or the warning for the
/// first rule Create would refuse (`check_exclude`, as `vfs::pack` checks each rule).
pub(crate) fn create_rules_over(
    a: &mut crate::settings::ArchivesSettings,
    edits: &CreateRuleEdits,
) -> Result<(), String> {
    for (title, list, edit) in [
        ("Leave out", &mut a.exclude, &edits.exclude),
        (
            "But still pack",
            &mut a.exclude_except,
            &edits.exclude_except,
        ),
    ] {
        if let Some(rules) = edit {
            list.clone_from(rules);
        }
        *list = rule_lines(&list.join("\n"));
        if let Some(e) = list.iter().find_map(|r| check_exclude(r).err()) {
            return Err(format!(
                "{CREATE_REFUSED}: gui.toml's \"{title}\" rules, saved outside this window, are refused: {e}. Type \
                 the rules you want in that box, then click Create again."
            ));
        }
    }
    Ok(())
}

impl super::AppModel {
    /// Create's save of its two rule boxes (tC6-r1 I1, m1; Note IQ7). Every merged candidate, the retry's too, takes
    /// the boxes in `edits` as they are, and both lists are checked as Create checks them before anything is
    /// written. `None`: a rule was refused, nothing was written, these settings are as they were and the warning is
    /// shown. Otherwise the rules Create runs with: the published ones; with no settings file, these settings' with
    /// the edits over them; after a failed write (warned as `save_settings` warns), this window's own, edits kept.
    pub fn save_create_rules(&mut self, edits: &CreateRuleEdits) -> Option<CreateRules> {
        let Some(path) = self.settings_path.clone() else {
            let own = self.own_create_rules(edits)?;
            let ran = CreateRules::of(&own, true);
            self.settings.archives = own;
            return Some(ran);
        };
        let outcome = self
            .settings
            .save_merged_finishing(&path, &mut self.settings_base, |s| {
                create_rules_over(&mut s.archives, edits)
            });
        self.create_rules_saved(outcome, edits)
    }

    /// What [`Self::save_create_rules`] does with its save's outcome.
    fn create_rules_saved(
        &mut self,
        outcome: std::io::Result<Result<crate::settings::Saved, (String, crate::settings::Saved)>>,
        edits: &CreateRuleEdits,
    ) -> Option<CreateRules> {
        match outcome {
            Ok(Ok(saved)) => {
                self.settings_error = None;
                for note in saved.notes() {
                    self.messages
                        .notify(super::messages::Severity::Warning, note);
                }
                Some(CreateRules::of(&self.settings.archives, true))
            }
            Ok(Err((why, left))) => {
                for note in left.notes() {
                    self.messages
                        .notify(super::messages::Severity::Warning, note);
                }
                self.messages
                    .notify(super::messages::Severity::Warning, why);
                None
            }
            Err(e) => {
                let text = format!("gui.toml: could not save: {e}");
                if self.settings_error.as_ref() != Some(&text) {
                    self.messages
                        .notify(super::messages::Severity::Warning, text.clone());
                    self.settings_error = Some(text);
                }
                let own = self.own_create_rules(edits)?;
                Some(CreateRules::of(&own, false))
            }
        }
    }

    /// These settings' rules with `edits` over them, or `None` with the warning shown.
    fn own_create_rules(
        &mut self,
        edits: &CreateRuleEdits,
    ) -> Option<crate::settings::ArchivesSettings> {
        let mut own = self.settings.archives.clone();
        match create_rules_over(&mut own, edits) {
            Ok(()) => Some(own),
            Err(why) => {
                self.messages
                    .notify(super::messages::Severity::Warning, why);
                None
            }
        }
    }

    /// Tests: queue an export's end on the worker channel, as the export worker's last send does; the next poll
    /// takes it. Kept here, beside the Archives close work that needs it, so `model/mod.rs` is not touched.
    #[cfg(feature = "test-hooks")]
    pub fn queue_export_done(&self, result: Result<engine::api::BatchSummary, String>) {
        let _ = self.tx.send(crate::worker::WorkerMsg::ExportDone(result));
    }

    /// Tests: wait, with no poll, until the running export's `ExportDone` is on the worker channel, then queue every
    /// message taken back in arrival order, so the next poll takes the end as the app would. False on a timeout.
    #[cfg(feature = "test-hooks")]
    pub fn wait_export_done_queued(&mut self, timeout: std::time::Duration) -> bool {
        let end = Instant::now() + timeout;
        let mut taken = Vec::new();
        let mut done = false;
        while !done {
            match self
                .rx
                .recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                Ok(msg) => {
                    done = matches!(msg, crate::worker::WorkerMsg::ExportDone(_));
                    taken.push(msg);
                }
                Err(_) => break,
            }
        }
        for msg in taken {
            let _ = self.tx.send(msg);
        }
        done
    }
}

impl CreateRules {
    fn of(a: &crate::settings::ArchivesSettings, saved: bool) -> CreateRules {
        CreateRules {
            exclude: a.exclude.clone(),
            exclude_except: a.exclude_except.clone(),
            saved,
        }
    }
}

impl Drop for ArchivesModel {
    fn drop(&mut self) {
        // The survey checks its flag before each entry, so it ends at once, unless a disk doesn't answer: it only
        // reads, so the close leaves it then.
        if let Some(job) = self.survey_job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            let end = Instant::now() + Duration::from_millis(500);
            while !job.handle.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
            if job.handle.is_finished() {
                let _ = job.handle.join();
            }
        }
        if matches!(self.job, Job::Creating { .. }) {
            self.cancel_job();
            // A question still in the channel owns its reply sender too.
            self.job_rx = None;
            self.join_worker();
        }
    }
}

#[cfg(test)]
mod survey_rows_tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn progress_moves_the_status_and_no_rule_row_is_rebuilt() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("Mod");
        let dest = dir.path().join("out");
        std::fs::create_dir_all(input.join("meshes")).unwrap();
        std::fs::create_dir(&dest).unwrap();
        std::fs::write(input.join("meshes").join("a.nif"), b"x").unwrap();
        let (_release, hold) = channel();
        let mut m = ArchivesModel::default();
        m.set_tab(PageTab::Create);
        m.set_create_input(input);
        m.create.dest = Some(dest);
        m.create.exclude_text = "*.psd".into();
        m.hold_survey = Some(hold);
        m.poll();
        assert!(m.survey_job.is_some(), "premise: the count started");
        // Stand in for the worker's messages.
        let (tx, rx) = channel();
        m.survey_job.as_mut().unwrap().rx = rx;
        let built = m.rows_built();
        tx.send(SurveyMsg::Progress(1_500)).unwrap();
        tx.send(SurveyMsg::Progress(2_500)).unwrap();
        assert!(m.poll(), "a progress message is a change");
        assert_eq!(m.rows_built(), built, "progress rebuilt the rows");
        assert_eq!(
            m.rule_status().map(|r| r.text.clone()),
            Some(format!(
                "Counting the files… {}",
                super::super::thousands(2_500)
            ))
        );
        tx.send(SurveyMsg::Done(Ok(Survey::default()))).unwrap();
        m.poll();
        assert_eq!(m.rows_built(), built + 1, "a result rebuilds the rows once");
    }
}

#[cfg(test)]
mod size_block_tests {
    use super::*;

    /// Q107: Pack and Create join a stopped reader on the window's thread, so it reads no file once told to stop.
    #[test]
    fn a_stopped_reader_reads_no_further_file() {
        let read = std::cell::Cell::new(0);
        let cells = size_block(0..SIZES_BLOCK, &|| read.get() >= 3, |_| {
            read.set(read.get() + 1);
            SizeCell::Failed
        });
        assert_eq!((cells, read.get()), (None, 3));
    }
}

#[cfg(test)]
mod saved_notes_tests {
    use super::*;

    /// L205: a save refused on its retry still tells what the first attempt left beside gui.toml.
    #[test]
    fn what_a_refused_save_left_reaches_messages() {
        let session = engine::session::Session::new().expect("an encoder session");
        let mut m = crate::model::AppModel::new(
            crate::settings::GuiSettings::default(),
            None,
            std::sync::Arc::new(session),
        );
        let left = crate::settings::Saved {
            kept: Some("gui.toml.bad".into()),
            staged_left: None,
        };
        let edits = CreateRuleEdits {
            exclude: None,
            exclude_except: None,
        };
        let refused = Ok(Err(("a bad rule".to_owned(), left)));
        assert!(m.create_rules_saved(refused, &edits).is_none());
        let told: Vec<String> = m.messages.entries().map(|e| format!("{e:?}")).collect();
        assert!(told.iter().any(|t| t.contains("gui.toml.bad")), "{told:?}");
        assert!(told.iter().any(|t| t.contains("a bad rule")), "{told:?}");
    }
}

#[cfg(all(test, windows))]
mod leaf_tests {
    use std::os::windows::fs::OpenOptionsExt;

    /// A cloud or dedup file is a reparse point Create packs: another program's lock must not make it a socket.
    #[test]
    fn a_locked_file_is_not_taken_for_a_socket() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("locked");
        std::fs::write(&p, b"x").unwrap();
        let _lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&p)
            .unwrap();
        assert!(std::fs::File::open(&p).is_err(), "premise: locked");
        assert!(!super::no_open_follows(&p));
    }
}

#[cfg(test)]
mod create_rules_tests {
    use super::*;

    /// Note IQ7: a list a box left alone takes from `gui.toml` is saved and run as the box reads it, so a hand-edited
    /// rule with spaces or a blank entry runs as the box shows it. Catches a step that saves and runs the file's raw
    /// list (the blank entry is then refused, and " *.psd " matches no file).
    #[test]
    fn an_untouched_list_is_taken_as_its_box_reads_it() {
        let mut a = crate::settings::ArchivesSettings {
            exclude: vec![" *.psd ".into(), String::new(), "source\\**".into()],
            exclude_except: vec!["keep.psd".into()],
            ..Default::default()
        };
        let edits = CreateRuleEdits {
            exclude: None,
            exclude_except: Some(Vec::new()),
        };
        assert_eq!(create_rules_over(&mut a, &edits), Ok(()));
        assert_eq!(a.exclude, ["*.psd", "source\\**"]);
        assert!(a.exclude_except.is_empty(), "the emptied box's edit");
    }
}

#[cfg(test)]
mod consent_tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    fn queued_question() -> (
        tempfile::TempDir,
        ArchivesModel,
        Vec<ForeignFile>,
        Sender<bool>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("MyMod");
        let dest = dir.path().join("out");
        std::fs::create_dir_all(input.join("meshes")).unwrap();
        std::fs::write(input.join("meshes/a.nif"), b"new archive input").unwrap();
        std::fs::create_dir(&dest).unwrap();
        std::fs::write(dest.join("MyMod.bsa"), b"old archive").unwrap();
        let mut model = ArchivesModel::default();
        model.set_create_input(input);
        model.create.dest = Some(dest);
        model.refresh_check();
        model.start_create();
        let message = model
            .job_rx
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(5));
        let Ok(JobMsg::Question(files, reply)) = message else {
            panic!("the worker must queue its question before any progress");
        };
        (dir, model, files, reply)
    }

    #[test]
    fn dropping_the_model_releases_queued_and_displayed_questions() {
        for displayed in [false, true] {
            let (done, finished) = channel();
            let thread = std::thread::spawn(move || {
                let (_dir, mut model, files, reply) = queued_question();
                // Put the reply sender back in the queue while its worker still waits for the answer.
                let (tx, rx) = channel();
                assert!(tx.send(JobMsg::Question(files, reply)).is_ok());
                model.job_rx = Some(rx);
                if displayed {
                    model.poll();
                    assert!(matches!(
                        model.job,
                        Job::Creating {
                            question: Some(_),
                            ..
                        }
                    ));
                }
                drop(model);
                done.send(()).unwrap();
            });
            assert!(
                finished.recv_timeout(Duration::from_secs(10)).is_ok(),
                "drop stalled with displayed={displayed}"
            );
            thread.join().unwrap();
        }
    }

    /// A Choose… answer that is queued when the link is used: a link that applies discards it, one whose folder has
    /// gone leaves it for the poll.
    #[test]
    fn the_link_discards_a_queued_answer_only_when_it_applies() {
        use crate::model::picker::{PickerBackend, PickerSpec};
        struct Fixed(PathBuf);
        impl PickerBackend for Fixed {
            fn pick(&self, _: &PickerSpec) -> Option<PathBuf> {
                Some(self.0.clone())
            }
        }
        for gone in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (export, answer) = (dir.path().join("export"), dir.path().join("answer"));
            std::fs::create_dir_all(&export).unwrap();
            std::fs::create_dir_all(&answer).unwrap();
            let mut model = ArchivesModel::default();
            model.set_tab(PageTab::Create);
            model.picker.set_backend(Arc::new(Fixed(answer.clone())));
            model.set_project_export(Some(&export));
            assert!(model.pick_create_input(&egui::Context::default()));
            let end = Instant::now() + Duration::from_secs(5);
            while model.picker.busy() {
                assert!(Instant::now() < end, "the picker never closed");
                std::thread::sleep(Duration::from_millis(5));
            }
            if gone {
                std::fs::remove_dir(&export).unwrap();
            }
            model.use_project_export();
            model.poll();
            let want = if gone { &answer } else { &export };
            assert_eq!(
                model.create.input.as_deref(),
                Some(want.as_path()),
                "gone: {gone}"
            );
        }
    }

    #[test]
    fn a_row_without_a_time_cannot_be_approved() {
        let (_dir, mut model, mut files, reply) = queued_question();
        files[0].seen.as_mut().unwrap().modified = None;
        let (tx, rx) = channel();
        assert!(tx.send(JobMsg::Question(files, reply)).is_ok());
        model.job_rx = Some(rx);
        model.poll();
        model.answer_replace(true);
        assert!(
            matches!(
                model.job,
                Job::Creating {
                    question: Some(_),
                    ..
                }
            ),
            "the question must not accept a yes without a displayed time"
        );
        let Job::Creating {
            question: Some(q), ..
        } = &model.job
        else {
            panic!("no question");
        };
        assert!(q.rows[0].facts.contains("Time unavailable"));
        assert!(!q.can_replace);
        assert_eq!(q.replace_caption, "Replace 1 archive");
        assert!(q.headline.ends_with(" already holds 1 archive"));
    }
}
