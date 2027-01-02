//! Note PX: the messages between `sdc` and the hidden `tessalith.exe`, one JSON value per line on the program's stdin and
//! stdout. Both sides have the same [`PROTOCOL`] or don't talk at all. A field that a type of this module doesn't know is
//! ignored; a message it doesn't know is refused.
use crate::also::{AlsoSummary, Phase, SetNote};
use crate::api::BatchSummary;
use crate::events::{EngineEvent, EventKind};
use crate::inventory::OutputState;
use crate::nif_wire::{NifRequest, NifResult, Row};
use crate::outcome::{FileKind, FileOutcome, FileState, Omission};
use crate::policy::PackedName;
use crate::publish::{NotWritten, NotWrittenReason};
use crate::unmade::Unmade;
use serde::{de::DeserializeOwned, Deserialize, Serialize, Serializer};
use serde_json::Value;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

/// Moves with any change that `sdc` or the program can't read from the other.
pub const PROTOCOL: u32 = 5;
/// The result schema for export and status.
pub const RESULT_SCHEMA: u32 = 1;
/// The longest line the program reads, in bytes with its newline.
pub const MAX_REQUEST: usize = 65_536;

/// From `sdc`. The end of stdin means [`ToProgram::Cancel`] too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToProgram {
    Request { protocol: u32, command: Command },
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Export(Box<ExportRequest>),
    Status(Box<StatusRequest>),
    /// Note OA.
    Nif(Box<NifRequest>),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusRequest {
    /// Named DDS files are independent of the project. An empty folder means DDS files alone.
    pub dds: Vec<PathBuf>,
    pub folder: PathBuf,
    pub files: Vec<PathBuf>,
    pub settings: RunSettings,
    pub flags: RunFlags,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusResult {
    pub schema: u32,
    pub command: String,
    pub exit_code: i32,
    pub message: Option<String>,
    #[serde(serialize_with = "unicode")]
    pub project: PathBuf,
    /// Empty for a failed plan or a request for DDS headers alone.
    pub target: Option<crate::target_file::TargetId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_name: Option<String>,
    pub preset: String,
    pub sets: Vec<SetStatus>,
    /// Textures without a set card, including files waiting for a type.
    pub loose: Vec<TextureStatus>,
    pub blocks: Vec<Issue>,
    pub questions: Vec<Issue>,
    pub problems: Vec<ProblemRow>,
    /// No comparison when the project has no export folder.
    pub outputs: Option<Vec<PlannedFile>>,
    pub choices: Vec<Choice>,
    pub skipped_settings: Vec<String>,
    #[serde(serialize_with = "unicode")]
    pub recovery: Vec<PathBuf>,
    #[serde(serialize_with = "unicode")]
    pub nif_drafts: Vec<PathBuf>,
    pub scan: ScanState,
    pub notes: Vec<String>,
    pub dds: Vec<crate::reports::DdsInfo>,
    pub dds_in_folders: crate::dds_report::DdsFiles,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetStatus {
    pub id: String,
    pub shader: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader_name: Option<String>,
    pub excluded: bool,
    pub textures: Vec<TextureStatus>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextureStatus {
    pub key: String,
    /// A source DDS the project keeps as it is. Failed and waiting DDS inputs still get a verbose row.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept_dds: bool,
    pub subtype: Option<String>,
    pub format: Option<String>,
    pub waits: bool,
    pub suggestion: Option<crate::suggest::Suggestion>,
    pub color_tag: Option<crate::config::ColorTag>,
    pub alpha_policy: Option<crate::config::AlphaPolicy>,
    #[serde(serialize_with = "unicode")]
    pub output: Option<PathBuf>,
    pub warnings: Vec<crate::codes::Warning>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProblemRow {
    pub level: String,
    pub set: Option<String>,
    pub file: Option<String>,
    pub text: String,
    pub codes: Vec<String>,
    pub intended: bool,
}

/// Compress each image on its own, without a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manual {
    pub ignore_suffixes: bool,
}

/// Its paths are absolute. One that is not valid Unicode can't be sent: a stand-in would name another folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExportRequest {
    /// The project folder, or the working directory for a manual run.
    pub folder: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual: Option<Manual>,
    /// Named inputs, or empty for the whole project. All inputs for a manual run.
    pub files: Vec<PathBuf>,
    pub save: bool,
    /// `-o`; `None` for the project's own export folder.
    pub out: Option<PathBuf>,
    pub dry_run: bool,
    pub accept_questions: bool,
    pub overwrite_foreign: bool,
    /// Encode the outputs of an older encode version again, limited by any property groups.
    pub ev: bool,
    pub flags: RunFlags,
    pub settings: RunSettings,
}

/// Settings of one run, above the project's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunSettings {
    pub target: Option<crate::target_file::TargetId>,
    /// An id or the absolute path of a preset file.
    pub preset: Option<String>,
    /// As typed, checked by sdc.
    pub set: Vec<String>,
}

fn if_changed(mode: &crate::api::OnExisting) -> bool {
    *mode == crate::api::OnExisting::IfChanged
}

/// What the flags of one run change. The default changes nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunFlags {
    /// The absolute path to read instead of sdc.toml.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<PathBuf>,
    #[serde(skip_serializing_if = "if_changed")]
    pub on_existing: crate::api::OnExisting,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accept: Option<crate::policy::AcceptSuggestions>,
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub allow: std::collections::BTreeSet<crate::codes::Code>,
    /// Absolute paths, loaded even after reopening for --save.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preset_files: Vec<PathBuf>,
    /// Zero uses all cores.
    pub jobs: usize,
    /// Bytes. Zero uses half of RAM.
    pub mem_budget: u64,
    pub validate: bool,
    /// As typed, before PropertyGroup sorts its words.
    pub property: Vec<String>,
}

/// To `sdc`: `Hello` at once, and one `Result` as the last message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FromProgram {
    Hello {
        protocol: u32,
        version: String,
    },
    Progress {
        phase: RunPhase,
        done: usize,
        total: usize,
    },
    /// Prints the line `--json` prints for the event it was made from. The event also has the one field of a planned job
    /// that the line leaves out and `sdc` reads (`ResolvedJob::named`); the others that are never serialised are empty.
    /// The event and its job are read as the engine's types, which refuse a setting they don't know.
    Event(#[serde(with = "event")] Box<EngineEvent>),
    /// What a NIF command did with one file or picture.
    Nif(Box<Row>),
    Result(Box<CommandResult>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunPhase {
    Opening,
    Checking,
    Converting,
    Finishing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandResult {
    Export(Box<ExportResult>),
    Status(Box<StatusResult>),
    Nif(Box<NifResult>),
    /// There is no command to have a result of, and why: the request can't be read or isn't one. Exit 3.
    NoCommand(String),
}

impl CommandResult {
    /// What the program, and then `sdc`, exits with.
    pub fn exit_code(&self) -> i32 {
        match self {
            CommandResult::Export(r) => r.exit_code,
            CommandResult::Status(r) => r.exit_code,
            CommandResult::Nif(r) => r.exit_code,
            CommandResult::NoCommand(_) => 3,
        }
    }

    pub fn message(&self) -> Option<&str> {
        match self {
            CommandResult::Export(r) => r.message.as_deref(),
            CommandResult::Status(r) => r.message.as_deref(),
            CommandResult::Nif(r) => r.error.as_ref().map(|e| e.text.as_str()),
            CommandResult::NoCommand(why) => Some(why),
        }
    }
}

/// All an export has to say but its events; `sdc export --json` prints it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<crate::target_file::TargetId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_name: Option<String>,
    /// [`RESULT_SCHEMA`].
    pub schema: u32,
    /// `export`.
    pub command: String,
    pub exit_code: i32,
    /// Why there is no export, or how it was cut short.
    pub message: Option<String>,
    #[serde(serialize_with = "unicode")]
    pub project: PathBuf,
    /// The output folders.
    #[serde(serialize_with = "unicode")]
    pub roots: Vec<PathBuf>,
    pub dry_run: bool,
    /// Whether the run validates what it writes.
    pub validated: bool,
    pub run: RunTotals,
    /// What stops the export.
    pub blocks: Vec<Issue>,
    /// What waits for a decision of the user.
    pub questions: Vec<Issue>,
    #[serde(serialize_with = "unicode")]
    pub files: Vec<FileOutcome>,
    pub omissions: Vec<Omission>,
    pub record_failures: Vec<RecordFailure>,
    /// A dry run's files.
    pub planned: Vec<PlannedFile>,
    /// A dry run's PGPatcher entries.
    pub entries: Vec<EntryPreview>,
    /// The automatic choices of this run, which are not saved.
    pub choices: Vec<Choice>,
    /// The settings given on the command line, with the user's spelling.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<String>,
    /// The settings of the two toml files that could not be used.
    pub skipped_settings: Vec<String>,
    pub notes: Vec<String>,
    /// Crash backups that wait for the window.
    #[serde(serialize_with = "unicode")]
    pub recovery: Vec<PathBuf>,
    #[serde(serialize_with = "unicode")]
    pub recovery_unread: Vec<PathBuf>,
    /// Mesh edits that are not written yet.
    #[serde(serialize_with = "unicode")]
    pub nif_drafts: Vec<PathBuf>,
    pub scan: ScanState,
    /// The project's toml files that changed during the run.
    #[serde(serialize_with = "unicode")]
    pub changed_on_disk: Vec<PathBuf>,
}

/// What the engine's part of an export came to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunTotals {
    /// The engine did not start.
    None,
    Plain {
        summary: BatchTotals,
        /// The lines `convert` prints for the plan.
        lines: Vec<String>,
    },
    /// An error in one of its folders is in it.
    Also(AlsoTotals),
    /// An error that left no totals, or a panic.
    Stopped {
        exit_code: i32,
        message: String,
        unmade: Vec<Unmade>,
        /// As in `Plain`, of a run that stopped after its plan.
        lines: Vec<String>,
        /// The totals of an Also export whose folders were done when a panic ended it. `exit_code` above stands.
        also: Option<AlsoTotals>,
    },
}

/// Something to act on before an export can run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    /// The ids of the sets it is about.
    pub sets: Vec<String>,
    pub text: String,
    /// What to do about it: a file and a key, or a flag.
    pub fix: String,
}

/// A file that was written and whose hash could not be recorded, so the next export takes it for someone else's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordFailure {
    #[serde(serialize_with = "unicode")]
    pub path: PathBuf,
    pub why: String,
}

/// A file a dry run says the export would write.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedFile {
    pub kind: FileKind,
    /// `Pbr` for a plain export.
    pub phase: Phase,
    /// The set's id; `None` for a file of several sets, or when no set is known.
    pub set: Option<String>,
    /// The first file it is made from.
    #[serde(serialize_with = "unicode")]
    pub source: Option<PathBuf>,
    /// The output folder it is in.
    #[serde(serialize_with = "unicode")]
    pub root: PathBuf,
    #[serde(serialize_with = "unicode")]
    pub output: PathBuf,
    pub state: OutputState,
}

/// A set's entry in the PGPatcher JSON, or why it has none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntryPreview {
    pub set: String,
    pub entry: Option<Value>,
    pub why: Option<String>,
    /// The export counts the missing entry as a failure; `false` for one left out on purpose, as `Omission::failure` is.
    pub failed: bool,
}

/// An automatic choice for one `[files]` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub key: String,
    pub field: String,
    /// `None`: the run took the setting out.
    pub value: Option<Value>,
}

/// The mesh scan the run read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanState {
    None,
    /// Its database is of another version of Tessalith, so it was not read.
    OtherVersion,
    From {
        /// The database's date, as `EngineEvent::ts` writes one.
        modified: String,
    },
}

/// Both conversions name every field, so one added to `BatchSummary` stops the build here.
macro_rules! batch_totals {
    ($($(#[$attr:meta])* $field:ident: $ty:ty,)*) => {
        /// Every field of a [`BatchSummary`], those that its own JSON leaves out too.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        pub struct BatchTotals {
            $($(#[$attr])* pub $field: $ty,)*
        }

        impl From<BatchSummary> for BatchTotals {
            fn from(s: BatchSummary) -> Self {
                let BatchSummary { $($field),* } = s;
                Self { $($field),* }
            }
        }

        impl From<BatchTotals> for BatchSummary {
            fn from(t: BatchTotals) -> Self {
                let BatchTotals { $($field),* } = t;
                Self { $($field),* }
            }
        }
    };
}

batch_totals! {
    converted: u32,
    copied: u32,
    up_to_date: u32,
    checked: u32,
    checked_failed: u32,
    kept_older_encode: u32,
    kept_lower_target: u32,
    skipped: u32,
    skipped_intentional: u32,
    failed: u32,
    validation_failed: u32,
    #[serde(serialize_with = "unicode")]
    cancelled: Vec<PathBuf>,
    #[serde(serialize_with = "unicode")]
    cancelled_to: Vec<(PathBuf, PathBuf)>,
    #[serde(serialize_with = "unicode")]
    not_written: Vec<NotWritten>,
    unmade: Vec<Unmade>,
    #[serde(serialize_with = "unicode")]
    invalid: Vec<(PathBuf, PathBuf)>,
    ready: u32,
}

/// Every field of an [`AlsoSummary`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlsoTotals {
    pub phases: Vec<(Phase, BatchTotals)>,
    pub copied: u32,
    pub sets: Vec<SetNote>,
    #[serde(serialize_with = "unicode")]
    pub folders: [PathBuf; 3],
    pub notes: Vec<String>,
    pub helper_lines: Vec<String>,
    pub cancelled_after: Option<Phase>,
    pub error: Option<(Phase, String, i32)>,
    pub unmade: Vec<Unmade>,
    pub not_run: Vec<Phase>,
}

/// `$from` with its phases' summaries converted.
macro_rules! also_from {
    ($from:ident, $to:ident) => {
        impl From<$from> for $to {
            fn from(s: $from) -> Self {
                Self {
                    phases: (s.phases.into_iter())
                        .map(|(phase, totals)| (phase, totals.into()))
                        .collect(),
                    copied: s.copied,
                    sets: s.sets,
                    folders: s.folders,
                    notes: s.notes,
                    helper_lines: s.helper_lines,
                    cancelled_after: s.cancelled_after,
                    error: s.error,
                    unmade: s.unmade,
                    not_run: s.not_run,
                }
            }
        }
    };
}

also_from!(AlsoSummary, AlsoTotals);
also_from!(AlsoTotals, AlsoSummary);

/// The event beside what its own JSON can't say: the names of a packed file (Note PY7), without which
/// `pack::plan::key_stem` and `name_path` give another `[files]` key, and the numbers of its channels that are not finite,
/// which are `null` in JSON.
mod event {
    use super::*;
    use crate::pack::ChannelSource;
    use crate::policy::ResolvedJob;
    use serde::Deserializer;

    #[derive(Serialize, Deserialize)]
    struct Sent<E> {
        line: E,
        #[serde(skip_serializing_if = "Option::is_none")]
        named: Option<Named>,
        /// The place among [`defaults`] and the bits of each number that is not finite; `line` has 0 there.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        odd: Vec<(usize, u32)>,
    }

    #[derive(Serialize, Deserialize)]
    struct Named {
        #[serde(serialize_with = "unicode")]
        key: PathBuf,
        #[serde(serialize_with = "unicode")]
        rel: PathBuf,
    }

    /// The constant channels of a packed or derived file, in the order of [`defaults_mut`].
    fn defaults(job: &ResolvedJob) -> impl Iterator<Item = &f32> {
        let derived = job.derive.iter().flat_map(|d| {
            let always = [&d.rough, &d.metal, &d.ao].into_iter();
            always.chain([&d.height, &d.curves, &d.cavity].into_iter().flatten())
        });
        let packed = job.pack.iter().flat_map(|p| &p.channels);
        packed.chain(derived).filter_map(|c| match c {
            ChannelSource::Default { value } => Some(value),
            _ => None,
        })
    }

    fn defaults_mut(job: &mut ResolvedJob) -> impl Iterator<Item = &mut f32> {
        let derived = job.derive.iter_mut().flat_map(|d| {
            let always = [&mut d.rough, &mut d.metal, &mut d.ao].into_iter();
            let some = [&mut d.height, &mut d.curves, &mut d.cavity];
            always.chain(some.into_iter().flatten())
        });
        let packed = job.pack.iter_mut().flat_map(|p| &mut p.channels);
        packed.chain(derived).filter_map(|c| match c {
            ChannelSource::Default { value } => Some(value),
            _ => None,
        })
    }

    pub fn serialize<S: Serializer>(line: &EngineEvent, s: S) -> Result<S::Ok, S::Error> {
        let EventKind::FilePlanned { job } = &line.kind else {
            let (named, odd) = (None, vec![]);
            return Sent { line, named, odd }.serialize(s);
        };
        let named = job.named.clone();
        let named = named.map(|PackedName { key, rel, .. }| Named { key, rel });
        let odd = defaults(job).enumerate().filter(|(_, v)| !v.is_finite());
        let odd: Vec<_> = odd.map(|(i, v)| (i, v.to_bits())).collect();
        if odd.is_empty() {
            return Sent { line, named, odd }.serialize(s);
        }
        let mut line = line.clone();
        if let EventKind::FilePlanned { job } = &mut line.kind {
            defaults_mut(job)
                .filter(|v| !v.is_finite())
                .for_each(|v| *v = 0.0);
        }
        Sent { line, named, odd }.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Box<EngineEvent>, D::Error> {
        let Sent {
            mut line,
            named,
            odd,
        } = Sent::<Box<EngineEvent>>::deserialize(d)?;
        if let EventKind::FilePlanned { job } = &mut line.kind {
            job.named = named.map(|Named { key, rel }| PackedName {
                key,
                rel,
                refused: None,
            });
            for (i, bits) in odd {
                if let Some(v) = defaults_mut(job).nth(i) {
                    *v = f32::from_bits(bits);
                }
            }
        }
        Ok(line)
    }
}

/// `serialize_with` for the paths a result holds: serde refuses one that is not valid Unicode, and a result must not be
/// lost for it. Such a path is sent with U+FFFD for each part that is no character.
pub(crate) fn unicode<T: Lossy, S: Serializer>(paths: &T, s: S) -> Result<S::Ok, S::Error> {
    paths.lossy().serialize(s)
}

pub(crate) trait Lossy {
    fn lossy(&self) -> impl Serialize;
}

impl Lossy for PathBuf {
    fn lossy(&self) -> impl Serialize {
        self.to_string_lossy()
    }
}

impl<T: Lossy> Lossy for Option<T> {
    fn lossy(&self) -> impl Serialize {
        self.as_ref().map(T::lossy)
    }
}

/// Written one by one: a result can name every file of a project.
impl<T: Lossy> Lossy for Vec<T> {
    fn lossy(&self) -> impl Serialize {
        struct Rows<'a, T>(&'a [T]);
        impl<T: Lossy> Serialize for Rows<'_, T> {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_seq(self.0.iter().map(T::lossy))
            }
        }
        Rows(self)
    }
}

impl Lossy for [PathBuf; 3] {
    fn lossy(&self) -> impl Serialize {
        self.each_ref().map(PathBuf::lossy)
    }
}

impl Lossy for (PathBuf, PathBuf) {
    fn lossy(&self) -> impl Serialize {
        (self.0.lossy(), self.1.lossy())
    }
}

impl Lossy for FileOutcome {
    fn lossy(&self) -> impl Serialize {
        #[derive(Serialize)]
        struct Row<'a, P> {
            kind: &'a FileKind,
            set: &'a Option<String>,
            path: P,
            state: &'a FileState,
            why: &'a Option<String>,
        }
        let FileOutcome {
            kind,
            set,
            path,
            state,
            why,
        } = self;
        Row {
            kind,
            set,
            path: path.lossy(),
            state,
            why,
        }
    }
}

/// `BatchSummary`'s own JSON refuses such a path, so the type itself does too.
impl Lossy for NotWritten {
    fn lossy(&self) -> impl Serialize {
        #[derive(Serialize)]
        struct Row<'a, P, L> {
            path: P,
            reason: &'a NotWrittenReason,
            disk_sha256: &'a Option<String>,
            staged_left: L,
        }
        let NotWritten {
            path,
            reason,
            disk_sha256,
            staged_left,
        } = self;
        Row {
            path: path.lossy(),
            reason,
            disk_sha256,
            staged_left: staged_left.lossy(),
        }
    }
}

/// The next message; `None` at the end. An error: a line that is cut, is no `T`, or is longer than `limit` bytes with its
/// newline, past which nothing is read.
pub fn read_frame<T: DeserializeOwned>(
    from: &mut impl BufRead,
    limit: Option<usize>,
) -> io::Result<Option<T>> {
    let limit = limit.map_or(u64::MAX, |n| n as u64);
    let mut line = vec![];
    let read = io::Read::take(from, limit).read_until(b'\n', &mut line)?;
    if read == 0 {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        let (kind, why) = match read as u64 == limit {
            true => (io::ErrorKind::InvalidData, "a message is too long"),
            false => (io::ErrorKind::UnexpectedEof, "a message is cut off"),
        };
        return Err(io::Error::new(kind, why));
    }
    Ok(Some(serde_json::from_slice(&line)?))
}

/// One line, in one write. `InvalidData`: `message` can't be written as JSON, and nothing was sent. That is an event of a
/// file whose name is not valid Unicode, which [`crate::events::JsonLinesSink`] leaves out too.
pub fn write_frame(to: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    to.write_all(&line)?;
    to.flush()
}
