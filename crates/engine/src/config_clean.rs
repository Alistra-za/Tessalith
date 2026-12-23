//! Takes out of a settings file what Tessalith can't use, and lists it (Note PV). Only for a file the strict parse or
//! [`judge`] refused: a file that loads never comes here, so whatever it holds keeps today's meaning. The strict code
//! judges the cleaned table again, so a fault this walk misses still refuses the file.
use crate::codes::{Code, Warning};
use crate::config::{Subtype, Target};
use crate::derive::recipe::LegacyParams;
use crate::nearest::{nearest, types};
use crate::overrides::{
    is_selector, to_patch, Scope, CHANNEL_GUARD_A, EXACT_OPAQUE_FIELD, FIELD_PATHS, GUARD_CLASH,
    REENCODE_FIELD, SUBTYPE_FIELD,
};
use crate::presets::{
    alias_fault, chain_doc, check_chain, embedded, finish_profile, merge_json, quoted_key,
    AlsoTarget, ConfigFile, PresetError, PresetFile, Rule, RuleMatch, DEFAULT_PRESET, NON_FINITE,
    PLANNER_KEYS, SUBTYPE_IN_OVERRIDES,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;
use toml::{Table, Value};

/// Whose file is read: a project's `sdc.toml` (or `--config`), the user config, or a preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Project,
    User,
    Preset,
}

/// A setting whose loss could make Tessalith write to another place, write other people's files, take another game or
/// preset, or check less. The user decides; it is never skipped with only a warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceId {
    Target,
    Preset,
    Also,
    Skip,
    Names,
    Alias,
    UserExport,
    Checks,
    Fills,
    PresetBase,
}

/// A row of [`CHOICES`].
#[derive(Debug)]
pub struct Choice {
    pub id: ChoiceId,
    /// Why it isn't skipped with only a warning.
    pub reason: &'static str,
    /// What is used until the user decides.
    pub meanwhile: &'static str,
    /// What to write, after the word "write".
    pub write: &'static str,
}

pub static CHOICES: [Choice; 10] = [
    Choice {
        id: ChoiceId::Target,
        reason: "it decides which game the files are written for",
        meanwhile: "the one set elsewhere, or the default",
        write: "target = \"cs\" or target = \"vanilla\"",
    },
    Choice {
        id: ChoiceId::Preset,
        reason: "it decides the settings of every file",
        meanwhile: "the one set elsewhere, or the default",
        write: "preset = \"<preset id>\"",
    },
    Choice {
        id: ChoiceId::Also,
        reason: "it decides which folders are written",
        meanwhile: "a plain export",
        write: "also = [\"vanilla\", \"cm\"] (or only one) in [export]",
    },
    Choice {
        id: ChoiceId::Skip,
        reason: "it decides which sets are written",
        meanwhile: "no set is left out",
        write: "skip = [\"<set id>\"] in [export]",
    },
    Choice {
        id: ChoiceId::Names,
        reason: "it decides which folders are written",
        meanwhile: "the default folder names",
        write: "pbr, vanilla or cm = \"<folder name>\" in [export.names]",
    },
    Choice {
        id: ChoiceId::Alias,
        reason: "it decides the name and folder a file is written to",
        meanwhile: "the file's own name",
        write: "as = \"<path>\" in [inputs.\"<file>\"]",
    },
    Choice {
        id: ChoiceId::UserExport,
        reason: "it was meant to decide where files are written",
        meanwhile: "it is ignored",
        write: "it in the project's sdc.toml instead",
    },
    Choice {
        id: ChoiceId::Checks,
        reason: "without it, less may be checked",
        meanwhile: "the one set elsewhere, or the default",
        write: "validation.mips = \"all\" or validation.mips = \"smallest\"",
    },
    Choice {
        id: ChoiceId::Fills,
        reason: "it decides which channels of other files are filled",
        meanwhile: "the suggested channels",
        write: "helper.fills = [\"<channel>\"] ([] for none)",
    },
    Choice {
        id: ChoiceId::PresetBase,
        reason: "without it, it is another preset",
        meanwhile: "the preset isn't loaded",
        write: "base = \"<preset id>\", and target = \"cs\" or \"vanilla\" if it is for one game",
    },
];

impl ChoiceId {
    pub fn row(self) -> &'static Choice {
        CHOICES
            .iter()
            .find(|c| c.id == self)
            .expect("every id has a row (tests/config_clean.rs)")
    }
}

/// One place taken out of a settings file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Skipped {
    pub origin: Origin,
    /// The file as the text names it.
    pub file: String,
    /// What was taken out: table keys and array positions from the top of the file.
    pub path: Vec<String>,
    /// Where the first fault is: `path`, or a place inside it.
    pub cause: Vec<String>,
    /// The fault as written, within its table; empty when something is missing.
    pub written: String,
    pub reason: String,
    pub choice: Option<ChoiceId>,
    /// The user's decision made the choice harmless. The cleaner never sets it.
    pub settled: bool,
}

impl Skipped {
    /// The one sentence every surface shows.
    pub fn text(&self) -> String {
        let path: Vec<&str> = self.path.iter().map(String::as_str).collect();
        let whole = match path[..] {
            ["rules", _] => "the whole rule: ",
            ["files" | "inputs", _] => "the whole entry: ",
            _ => "",
        };
        let what = if self.written.is_empty() {
            String::new()
        } else {
            format!("\"{}\": ", self.written)
        };
        let (table, _) = table_of(&self.path);
        one_line(&format!(
            "{}{table}: skipped {whole}{what}{}",
            self.file, self.reason
        ))
    }

    /// The entry as an event. The code's own sentence names no setting, so the message is [`Self::text`].
    pub fn warning(&self) -> Warning {
        Warning::new(Code::CfgSkipped, self.text())
            .with_data(serde_json::to_value(self).unwrap_or_default())
    }

    /// For an open choice, what a command that stops on it says: the text and what to write.
    pub fn ask(&self) -> Option<String> {
        let row = self.choice.filter(|_| self.is_open())?.row();
        let text = self.text();
        let lead = if text.ends_with('?') {
            " Write"
        } else {
            "; write"
        };
        Some(format!("{text}{lead} {}, or remove it", row.write))
    }

    /// A choice the user still has to make.
    pub fn is_open(&self) -> bool {
        self.choice.is_some() && !self.settled
    }
}

/// The entry for the `preset = "<id>"` of the settings file `file`, which names a preset that isn't loaded, for `why`.
pub(crate) fn preset_not_loaded(origin: Origin, file: String, id: &str, why: &str) -> Skipped {
    let path = vec!["preset".to_string()];
    Skipped {
        origin,
        file,
        cause: path.clone(),
        path,
        written: format!("preset = {id}"),
        reason: why.lines().map(str::trim).collect::<Vec<_>>().join(" "),
        choice: Some(ChoiceId::Preset),
        settled: false,
    }
}

/// How a text names the table that holds `path` (nothing for the top level and `[defaults]`), and how many of `path`'s
/// segments that name covers.
fn table_of(path: &[String]) -> (String, usize) {
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    match path[..] {
        [] | [_] => (String::new(), 0),
        ["defaults", ..] => (String::new(), 1),
        ["rules", n, ..] => (format!(" [[rules]] #{n}"), 2),
        [t @ ("files" | "inputs"), key, ..] => (format!(" [{t}.\"{key}\"]"), 2),
        [t @ "subtypes", sub, _, ..] | [t @ "export", sub @ ("names" | "legacy"), _, ..] => {
            (format!(" [{t}.{sub}]"), 2)
        }
        [t, ..] => (format!(" [{t}]"), 1),
    }
}

const UNKNOWN: &str = "unknown setting";
const NOT_A_VALUE: &str = "not a value for this setting";

/// `; did you mean "x"?`
fn hint(name: Option<&str>) -> String {
    name.map_or_else(String::new, |n| format!("; did you mean \"{n}\"?"))
}

/// `text` with its control characters escaped: keys and values are quoted from the user's file.
fn one_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() {
            line.extend(c.escape_default());
        } else {
            line.push(c);
        }
    }
    line
}

/// [`one_line`] of the start of `text`.
fn brief(text: &str) -> String {
    match text.char_indices().nth(60) {
        Some((at, _)) => format!("{}...", one_line(&text[..at])),
        None => one_line(text),
    }
}

fn child(at: &[String], key: &str) -> Vec<String> {
    at.iter().cloned().chain([key.to_string()]).collect()
}

fn keys(table: &Table) -> Vec<String> {
    table.keys().cloned().collect()
}

/// Something that can't be used, before it is known how much has to go with it.
struct Fault {
    cause: Vec<String>,
    written: String,
    reason: String,
    choice: Option<ChoiceId>,
}

impl Fault {
    /// `inside` is a choice that is lost with what goes. It comes before a lost mode or preset, which an argument can
    /// settle; any other choice already stops the run.
    fn holding(mut self, inside: Option<ChoiceId>) -> Fault {
        self.choice = match self.choice {
            Some(ChoiceId::Checks | ChoiceId::Fills) => stronger(self.choice, inside),
            None | Some(ChoiceId::Target | ChoiceId::Preset) => inside.or(self.choice),
            other => other,
        };
        self
    }

    /// No setting has the name of the last key of `cause`, which means `meant` if anything.
    fn unknown(
        cause: Vec<String>,
        value: &Value,
        meant: Option<&str>,
        choice: Option<ChoiceId>,
    ) -> Fault {
        let inside = cause.last().and_then(|key| holds(&under(key, value)));
        Fault::key(cause, format!("{UNKNOWN}{}", hint(meant)), choice).holding(inside)
    }

    /// The key itself is at fault.
    fn key(cause: Vec<String>, reason: String, choice: Option<ChoiceId>) -> Fault {
        let written = brief(&cause[table_of(&cause).1..].join("."));
        Fault {
            cause,
            written,
            reason,
            choice,
        }
    }

    /// The key is known, its value is not usable.
    fn value(
        cause: Vec<String>,
        value: &Value,
        reason: impl Into<String>,
        choice: Option<ChoiceId>,
    ) -> Fault {
        let shown = match value {
            Value::String(s) => brief(s),
            v => brief(&v.to_string()),
        };
        let mut f = Fault::key(cause, reason.into(), choice);
        f.written = if f.written.is_empty() {
            shown
        } else {
            format!("{} = {shown}", f.written)
        };
        f.holding(holds(value))
    }

    /// `key` has to be there and isn't.
    fn missing(at: &[String], key: &str, choice: Option<ChoiceId>) -> Fault {
        Fault {
            cause: child(at, key),
            written: String::new(),
            reason: format!("\"{key}\" is missing"),
            choice,
        }
    }
}

const ALPHA_FILTERS: [&str; 3] = [
    "mips.alpha_filter.cutout",
    "mips.alpha_filter.blend",
    "mips.alpha_filter.cutout_blend",
];
const ALLOW: &str = "allow";

/// A kind of settings table. Each accepts its own fields.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Defaults,
    Subtype,
    Rule,
    File,
}

impl Place {
    fn fields(self) -> impl Iterator<Item = &'static str> + Clone {
        FIELD_PATHS
            .iter()
            .copied()
            .chain([CHANNEL_GUARD_A, ALLOW])
            .chain(ALPHA_FILTERS)
            .filter(move |f| {
                let per_file = *f == SUBTYPE_FIELD || *f == ALLOW || is_selector(f);
                match self {
                    Place::Defaults => !per_file && !f.starts_with("packing.fill."),
                    Place::Subtype => !per_file,
                    Place::Rule => !per_file && !ALPHA_FILTERS.contains(f),
                    Place::File => !ALPHA_FILTERS.contains(f),
                }
            })
    }

    fn is_field(self, path: &str) -> bool {
        self.fields().any(|f| f == path)
    }

    /// `path` is a table of fields.
    fn is_table(self, path: &str) -> bool {
        self.fields()
            .any(|f| f.strip_prefix(path).is_some_and(|r| r.starts_with('.')))
    }

    /// Today's sentence for a key that this kind of table refuses by name.
    fn refusal(self, path: &str) -> Option<String> {
        match self {
            Place::Defaults | Place::Subtype => {
                if self == Place::Defaults && path == "packing.fill" {
                    return Some(crate::migrate::PROJECT_FILL.into());
                }
                PLANNER_KEYS
                    .iter()
                    .find(|(key, _)| *key == path)
                    .map(|(_, why)| format!("{why}; remove it"))
            }
            Place::Rule => (path == SUBTYPE_FIELD).then(|| SUBTYPE_IN_OVERRIDES.into()),
            Place::File => None,
        }
    }

    /// The field or table that the unknown `key` in the table `parent` most likely means: a name of its own table
    /// first, then any field.
    fn meant(self, parent: &[String], key: &str) -> Option<String> {
        let prefix: String = parent.iter().map(|p| format!("{p}.")).collect();
        let siblings: BTreeSet<&str> = self
            .fields()
            .filter_map(|f| f.strip_prefix(prefix.as_str())?.split('.').next())
            .collect();
        nearest(key, siblings)
            .map(|s| format!("{prefix}{s}"))
            .or_else(|| nearest(&format!("{prefix}{key}"), self.fields()).map(str::to_string))
    }
}

/// The settings a table can hold that are a choice, the stronger one first: one entry can stand for both, and a preset
/// without its checks isn't loaded.
const LISTED: [(&str, &str, ChoiceId); 2] = [
    ("validation", "mips", ChoiceId::Checks),
    ("helper", "fills", ChoiceId::Fills),
];

/// The choice of an entry that stands for `a` and `b`, each one of [`LISTED`].
fn stronger(a: Option<ChoiceId>, b: Option<ChoiceId>) -> Option<ChoiceId> {
    let ids = LISTED.map(|l| Some(l.2));
    ids.into_iter().find(|id| *id == a || *id == b).flatten()
}

/// The choice that is lost with `v`: `validation.mips` or `helper.fills` anywhere inside, misspelt or not, or something
/// that is no table where one of the two tables belongs.
fn holds(v: &Value) -> Option<ChoiceId> {
    LISTED
        .into_iter()
        .find(|(table, field, _)| has(v, table, field))
        .map(|l| l.2)
}

/// A key is judged whole, and split at its dots only when it is near no name.
fn has(v: &Value, table: &str, field: &str) -> bool {
    let name = |key: &str, prefix: &str| {
        let sibling = |f: &'static str| f.strip_prefix(prefix)?.split('.').next();
        let names: BTreeSet<&str> = Place::File.fields().filter_map(sibling).collect();
        nearest(key, names)
    };
    match v {
        Value::Array(a) => a.iter().any(|v| has(v, table, field)),
        Value::Table(t) => t.iter().any(|(key, inner)| {
            let whole = name(key, "");
            // `validation.mips` or `validation_mips` as one key.
            if whole.is_none()
                && key.contains(['.', '_'])
                && nearest(key, Place::File.fields()) == Some(&format!("{table}.{field}"))
            {
                return true;
            }
            if whole.is_none() && key.contains('.') {
                return has(&nested(key, inner), table, field);
            }
            let is_field = |k: &String| name(k, &format!("{table}.")) == Some(field);
            let lost =
                whole == Some(table) && inner.as_table().is_none_or(|t| t.keys().any(is_field));
            lost || has(inner, table, field)
        }),
        _ => false,
    }
}

/// [`holds`] for `key = v` at the top of a file. The names in `[files]` and `[inputs]` are the user's, so only what is
/// under them is searched.
fn holds_at_top(key: &str, v: &Value) -> Option<ChoiceId> {
    let of_files = |k: &str| matches!(nearest(k, CONFIG_KEYS), Some("files" | "inputs"));
    match v {
        Value::Table(t) if of_files(key) => holds(&Value::Array(t.values().cloned().collect())),
        _ if key.split_once('.').is_some_and(|(k, _)| of_files(k)) => holds(v),
        _ => holds(&under(key, v)),
    }
}

/// The choice that `lost`, tables that belong in `[export]`, is where `[export]` doesn't have the same setting.
fn lost_export(lost: &Value, export: Option<&Table>) -> Option<ChoiceId> {
    let written = |table: Option<&Table>| table.map(keys).unwrap_or_default();
    let at = ["export", "names"].map(str::to_string);
    lost.as_table()?.iter().find_map(|(key, v)| {
        if key.contains('.') {
            return lost_export(&nested(key, v), export);
        }
        match (nearest(key, EXPORT_KEYS), v) {
            (Some("legacy"), _) => holds(v),
            (Some("names"), Value::Table(lost)) => {
                let names = written(export.and_then(|e| e.get("names")?.as_table()));
                lost.iter().find_map(|(key, v)| {
                    unknown_export_key(&at, key, v, &FOLDER_KEYS, &names).choice
                })
            }
            _ => unknown_export_key(&at[..1], key, v, &EXPORT_KEYS, &written(export)).choice,
        }
    })
}

/// The choice that `lost`, which belongs in the settings table `there`, is where `there` doesn't have the same setting.
fn lost_settings(lost: &Value, there: Option<&Table>) -> Option<ChoiceId> {
    let mut leaves = vec![];
    leaves_of(lost, &mut vec![], &mut leaves);
    leaves.into_iter().fold(None, |found, (path, v)| {
        let whole = path.iter().rev().fold(v.clone(), |v, key| under(key, &v));
        let Some(id) = holds(&whole) else {
            return found;
        };
        // The field that the path names, segment by segment.
        let named = path
            .iter()
            .flat_map(|key| key.split('.'))
            .try_fold(vec![], |at, key| {
                let field = Place::File.meant(&at, key)?;
                Some(field.split('.').map(str::to_string).collect())
            });
        let exists = LISTED.iter().any(|(table, field, listed)| {
            *listed == id
                && named
                    .as_ref()
                    .is_some_and(|n| n[0] == *table && n.get(1).is_none_or(|f| f == field))
                && there.is_some_and(|t| lookup(t, &format!("{table}.{field}")).is_some())
        });
        stronger(found, (!exists).then_some(id))
    })
}

/// The choice that `key = v` below `[subtypes]` is, where the type that `key` means doesn't have the same setting there.
fn lost_subtype(key: &str, v: &Value, there: Option<&Table>) -> Option<ChoiceId> {
    match nearest(key, types()) {
        Some(id) if v.is_table() => lost_settings(v, there.and_then(|t| t.get(id)?.as_table())),
        _ => holds(&under(key, v)),
    }
}

/// Every value under `v` that is no table, or an empty one, with its keys.
fn leaves_of<'v>(v: &'v Value, at: &mut Vec<&'v str>, out: &mut Vec<(Vec<&'v str>, &'v Value)>) {
    match v {
        Value::Table(t) if !t.is_empty() => {
            for (key, v) in t {
                at.push(key);
                leaves_of(v, at, out);
                at.pop();
            }
        }
        _ => out.push((at.clone(), v)),
    }
}

/// The choice that `v`, written at `path` below `[files]`, is where `files` doesn't have the same setting. A file's name
/// has dots too, and only what comes after it is a setting.
fn lost_in_files(path: &str, v: &Value, files: Option<&Table>) -> Option<ChoiceId> {
    let after = |name: &str| match path.strip_prefix(name)? {
        "" => Some(""),
        rest => rest.strip_prefix('.'),
    };
    let entry = files
        .into_iter()
        .flatten()
        .filter_map(|(name, entry)| Some((name.len(), after(name)?, entry)))
        .max_by_key(|(len, ..)| *len);
    if let Some((_, rest, entry)) = entry {
        return lost_settings(&at_path(rest, v), entry.as_table());
    }
    // No setting has more than two segments that decide.
    let segments: Vec<&str> = path.split('.').collect();
    let ends = segments.len().saturating_sub(2).max(1)..segments.len();
    holds(v).or_else(|| {
        ends.into_iter()
            .find_map(|i| holds(&nested(&segments[i..].join("."), v)))
    })
}

/// The choice that `v`, written at `path` below `[inputs]`, is where none of `files` is the file it names.
fn lost_alias<'f>(
    path: &str,
    v: &Value,
    mut files: impl Iterator<Item = &'f String>,
) -> Option<ChoiceId> {
    let there = files.any(|file| match path.strip_prefix(file.as_str()) {
        Some("") => true,
        Some(rest) => rest
            .strip_prefix('.')
            .is_some_and(|key| nearest(key, ["as"]).is_some()),
        None => false,
    });
    if there {
        holds(v)
    } else {
        Some(ChoiceId::Alias)
    }
}

/// `v` at `path`, which can be empty.
fn at_path(path: &str, v: &Value) -> Value {
    if path.is_empty() {
        v.clone()
    } else {
        nested(path, v)
    }
}

/// `v` under `key`, whose dots stay.
fn under(key: &str, v: &Value) -> Value {
    Value::Table(Table::from_iter([(key.to_string(), v.clone())]))
}

/// `v` at the dotted `path`, as tables.
fn nested(path: &str, v: &Value) -> Value {
    path.rsplit('.').fold(v.clone(), |v, key| {
        Value::Table(Table::from_iter([(key.to_string(), v)]))
    })
}

fn lookup<'t>(table: &'t Table, path: &str) -> Option<&'t Value> {
    let mut segments = path.split('.');
    let first = table.get(segments.next()?)?;
    segments.try_fold(first, |v, key| v.get(key))
}

/// Takes the value at `path` out, and each table that this emptied.
fn take_out(table: &mut Table, path: &[&str]) {
    match path {
        [] => {}
        [key] => {
            table.remove(*key);
        }
        [key, rest @ ..] => {
            if let Some(Value::Table(t)) = table.get_mut(*key) {
                take_out(t, rest);
                if t.is_empty() {
                    table.remove(*key);
                }
            }
        }
    }
}

/// Whether anything but tables is in `v`.
fn has_a_value(v: &Value) -> bool {
    match v {
        Value::Table(t) => t.values().any(has_a_value),
        _ => true,
    }
}

fn is_finite(v: &Value) -> bool {
    match v {
        Value::Float(f) => f.is_finite(),
        Value::Array(a) => a.iter().all(is_finite),
        Value::Table(t) => t.values().all(is_finite),
        _ => true,
    }
}

fn takes<T: DeserializeOwned>(v: &Value) -> bool {
    v.clone().try_into::<T>().is_ok()
}

/// Whether `T`, whose fields are all optional, takes `key = v`.
fn takes_field<T: DeserializeOwned>(key: &str, v: &Value) -> bool {
    takes::<T>(&nested(key, v))
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static CHAINS_TRIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static VALUE_PROFILES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tests: how many times this thread tried every type's profile ([`judge`]), and how many profiles it built to try one
/// value ([`check_value`]).
#[cfg(feature = "test-hooks")]
pub fn profiles_tried() -> (usize, usize) {
    (
        CHAINS_TRIED.with(std::cell::Cell::get),
        VALUE_PROFILES.with(std::cell::Cell::get),
    )
}

/// Whether a profile can hold `value` in `field`, a [`FIELD_PATHS`] entry that is no selector and not `subtype`, or
/// [`CHANNEL_GUARD_A`]. One type is enough: a value's form does not depend on the type. The error is serde's text.
pub fn check_value(field: &str, value: &serde_json::Value) -> Result<(), String> {
    // From the built-in presets, which are never cleaned, so cleaning a file never waits on itself.
    static SAMPLE: OnceLock<serde_json::Value> = OnceLock::new();
    let sample = SAMPLE.get_or_init(|| {
        let chain = embedded()
            .chain(DEFAULT_PRESET)
            .expect("the default preset is built in");
        chain_doc(&chain, &[], Subtype::Diffuse)
    });
    let field = if field == CHANNEL_GUARD_A {
        EXACT_OPAQUE_FIELD
    } else {
        field
    };
    #[cfg(feature = "test-hooks")]
    VALUE_PROFILES.with(|n| n.set(n.get() + 1));
    let mut doc = sample.clone();
    merge_json(&mut doc, &to_patch(field, value));
    match finish_profile(doc, Target::Cs, Subtype::Diffuse) {
        Ok(_) => Ok(()),
        // Without the variant's own `invalid profile: `: only the value is in question.
        Err(PresetError::Invalid(m)) => Err(m),
        Err(e) => Err(e.to_string()),
    }
}

fn project_only(table: &str) -> String {
    format!("[{table}] is only valid in a project sdc.toml")
}

/// The user config holds no table that only a project may hold.
pub(crate) fn judge_tables(c: &ConfigFile, origin: Origin) -> Result<(), PresetError> {
    let used = [
        ("files", !c.files.is_empty()),
        ("export", c.export.is_some()),
        ("inputs", !c.inputs.is_empty()),
    ];
    match used.into_iter().find(|(_, used)| *used) {
        Some((table, _)) if origin == Origin::User => Err(PresetError::Alias(project_only(table))),
        _ => Ok(()),
    }
}

/// The checks of one config file by itself, without the layers and arguments of a run.
pub fn judge(c: &ConfigFile, origin: Origin) -> Result<(), PresetError> {
    judge_tables(c, origin)?;
    judge_files(c)?;
    #[cfg(feature = "test-hooks")]
    CHAINS_TRIED.with(|n| n.set(n.get() + 1));
    check_chain(&embedded().chain(DEFAULT_PRESET)?, &[c], Target::Cs)
}

/// The part of [`judge`] that reads `[files]`, which reads nothing else: one profile for each distinct value.
pub fn judge_files(c: &ConfigFile) -> Result<(), PresetError> {
    let (overrides, _) = c.file_entries()?;
    let mut seen = BTreeSet::new();
    for o in &overrides {
        let Scope::Path(key) = &o.scope else { continue };
        let judged = if o.field == SUBTYPE_FIELD {
            let known = o.value.as_str().and_then(Subtype::from_id);
            known.map(|_| ()).ok_or_else(|| "unknown type".to_string())
        } else if is_selector(&o.field) || !seen.insert((&o.field, o.value.to_string())) {
            Ok(())
        } else {
            check_value(&o.field, &o.value)
        };
        judged.map_err(|e| {
            PresetError::Parse(format!("[files.\"{key}\"] {}={}: {e}", o.field, o.value))
        })?;
    }
    Ok(())
}

/// Takes what can't be used out of `table`, a whole settings file, and lists it. `file` names the file in the texts. A
/// table that this emptied goes too; one the user left empty stays. `schema_version`, and a preset's `id` and `version`,
/// are not touched: without them the file can't be read at all.
pub fn clean(table: &mut Table, origin: Origin, file: &str) -> Vec<Skipped> {
    let mut c = Cleaner {
        origin,
        file,
        checked: HashMap::new(),
        out: vec![],
    };
    c.top(table);
    c.out
}

/// [`clean`], then the strict parse.
pub fn typed_config(
    mut table: Table,
    origin: Origin,
    file: &str,
) -> Result<(ConfigFile, Vec<Skipped>), PresetError> {
    let skipped = clean(&mut table, origin, file);
    let mut c = ConfigFile::from_table(table, file)?;
    number_rules(&mut c.rules, &skipped);
    Ok((c, skipped))
}

/// [`typed_config`] for a preset file.
pub fn typed_preset(
    mut table: Table,
    file: &str,
) -> Result<(PresetFile, Vec<Skipped>), PresetError> {
    let skipped = clean(&mut table, Origin::Preset, file);
    let mut p = PresetFile::from_table(table, file)?;
    number_rules(&mut p.rules, &skipped);
    Ok((p, skipped))
}

/// Gives each rule behind a dropped one its number in the file.
fn number_rules(rules: &mut [Rule], skipped: &[Skipped]) {
    let gone: BTreeSet<usize> = skipped
        .iter()
        .filter_map(|s| match &s.path[..] {
            [rules, n] if rules == "rules" => n.parse().ok(),
            _ => None,
        })
        .collect();
    let kept = (0..).filter(|n| !gone.contains(n));
    for ((i, rule), n) in rules.iter_mut().enumerate().zip(kept) {
        rule.at = (n != i).then_some(n);
    }
}

const CONFIG_KEYS: [&str; 9] = [
    "schema_version",
    "preset",
    "target",
    "defaults",
    "subtypes",
    "rules",
    "files",
    "inputs",
    "export",
];
const PRESET_KEYS: [&str; 11] = [
    "schema_version",
    "id",
    "version",
    "base",
    "target",
    "hidden",
    "description",
    "defaults",
    "subtypes",
    "rules",
    "suffix_aliases",
];
const RULE_KEYS: [&str; 3] = ["match", "subtype", "overrides"];
const MATCH_KEYS: [&str; 7] = [
    "glob",
    "suffix",
    "set_has",
    "alpha",
    "source_alpha",
    "min_bit_depth",
    "subtypes",
];
const EXPORT_KEYS: [&str; 4] = ["also", "skip", "names", "legacy"];
const FOLDER_KEYS: [&str; 3] = ["pbr", "vanilla", "cm"];

struct Cleaner<'a> {
    origin: Origin,
    file: &'a str,
    /// Whether a field takes a value, for each pair met so far.
    checked: HashMap<(String, String), bool>,
    out: Vec<Skipped>,
}

impl Cleaner<'_> {
    fn list(&mut self, path: Vec<String>, f: Fault) {
        self.out.push(Skipped {
            origin: self.origin,
            file: self.file.to_string(),
            path,
            cause: f.cause,
            written: f.written,
            reason: f.reason,
            choice: f.choice,
            settled: false,
        });
    }

    /// Lists a fault that goes alone.
    fn skip(&mut self, mut f: Fault) {
        if f.reason == NOT_A_VALUE && f.choice.is_none() {
            f.reason.push_str("; using the default");
        }
        self.list(f.cause.clone(), f);
    }

    /// Runs `clean` on the table at `key` and takes the table out when that emptied it. Something that is no table goes
    /// whole, as `choice` or as what it holds.
    fn inside(
        &mut self,
        table: &mut Table,
        at: &[String],
        key: &str,
        choice: Option<ChoiceId>,
        clean: impl FnOnce(&mut Self, &mut Table, &[String]),
    ) {
        let path = child(at, key);
        let gone = match table.get_mut(key) {
            None => false,
            Some(Value::Table(t)) => {
                let had = !t.is_empty();
                clean(self, t, &path);
                had && t.is_empty()
            }
            Some(v) => {
                let choice = choice.or_else(|| holds(v));
                self.skip(Fault::value(path, v, NOT_A_VALUE, choice));
                true
            }
        };
        if gone {
            table.remove(key);
        }
    }

    fn top(&mut self, table: &mut Table) {
        let written = keys(table);
        for key in &written {
            let value = &table[key];
            let path = vec![key.clone()];
            let wrong = |ok: bool, choice| {
                (!ok).then(|| Fault::value(path.clone(), value, NOT_A_VALUE, choice))
            };
            let fault = match (key.as_str(), self.origin) {
                ("schema_version", _) | ("id" | "version", Origin::Preset) => None,
                ("target", _) => wrong(takes::<Target>(value), self.listed("target")),
                ("preset", Origin::Project | Origin::User) | ("base", Origin::Preset) => {
                    wrong(value.is_str(), self.listed(key))
                }
                ("hidden", Origin::Preset) => wrong(value.is_bool(), None),
                ("description", Origin::Preset) => wrong(value.is_str(), None),
                ("defaults", _) => {
                    self.inside(table, &[], key, None, |c, t, at| {
                        c.settings_alone(t, at, Place::Defaults);
                    });
                    continue;
                }
                ("subtypes", _) => {
                    self.inside(table, &[], key, None, Self::subtypes);
                    continue;
                }
                ("rules", _) => {
                    self.rules(table);
                    continue;
                }
                ("suffix_aliases", Origin::Preset) => {
                    self.inside(table, &[], key, None, Self::suffix_aliases);
                    continue;
                }
                ("files" | "inputs" | "export", Origin::User) => {
                    // An empty `[files]` or `[inputs]` loads today.
                    let harmless = key != "export" && value.as_table().is_some_and(Table::is_empty);
                    (!harmless).then(|| {
                        let reason = project_only(key);
                        let choice = self.listed(key).or_else(|| holds_at_top(key, value));
                        Fault::key(path.clone(), reason, choice)
                    })
                }
                ("files", Origin::Project) => {
                    self.inside(table, &[], key, None, |c, t, at| {
                        for file in keys(t) {
                            c.inside(t, at, &file, None, |c, t, at| {
                                c.settings_alone(t, at, Place::File);
                            });
                        }
                    });
                    continue;
                }
                ("inputs", Origin::Project) => {
                    self.inside(table, &[], key, self.listed(key), Self::inputs);
                    continue;
                }
                ("export", Origin::Project) => {
                    self.inside(table, &[], key, self.listed(key), Self::export);
                    continue;
                }
                _ => {
                    let meant = self.key_meant(key);
                    let choice = meant
                        .filter(|name| !written.iter().any(|k| k == name))
                        .and_then(|name| self.listed(name));
                    let reason = format!("{UNKNOWN}{}", hint(meant));
                    let inside = self.lost_at_top(table, key, value);
                    Some(Fault::key(path.clone(), reason, choice).holding(inside))
                }
            };
            if let Some(f) = fault {
                self.skip(f);
                table.remove(key);
            }
        }
    }

    /// The key of this file that `key` means.
    fn key_meant(&self, key: &str) -> Option<&'static str> {
        let known: &[&str] = match self.origin {
            Origin::Preset => &PRESET_KEYS,
            Origin::Project | Origin::User => &CONFIG_KEYS,
        };
        nearest(key, known.iter().copied())
    }

    /// The choice that is lost with the unknown `key = v` at the top. `"export.skip"` or `"defaults.validation.mips"` as
    /// one quoted key names a place, each segment by the name it means, and is no loss where the file has a setting there.
    /// So does each setting of a misspelt table beside the right one.
    fn lost_at_top(&self, table: &Table, key: &str, v: &Value) -> Option<ChoiceId> {
        let quoted = || {
            let (head, rest) = key.split_once('.')?;
            Some((self.key_meant(head)?, Some(rest)))
        };
        let beside = || {
            let head = self.key_meant(key)?;
            (v.is_table() && table.get(head)?.is_table()).then_some((head, None))
        };
        let Some((head, rest)) = quoted().or_else(beside) else {
            return holds_at_top(key, v);
        };
        let there = table.get(head).and_then(Value::as_table);
        let lost = || rest.map_or_else(|| v.clone(), |rest| nested(rest, v));
        let each = || v.as_table().into_iter().flatten();
        match head {
            "export" | "inputs" => {
                let files = || there.into_iter().flat_map(Table::keys);
                let id = match rest {
                    _ if head == "export" => lost_export(&lost(), there),
                    Some(rest) => lost_alias(rest, v, files()),
                    None => each().find_map(|(name, v)| lost_alias(name, v, files())),
                }?;
                match self.origin {
                    Origin::User => self.listed(head),
                    _ => Some(id),
                }
            }
            "defaults" => lost_settings(&lost(), there),
            "subtypes" => match lost() {
                Value::Table(lost) => lost.iter().fold(None, |id, (key, v)| {
                    stronger(id, lost_subtype(key, v, there))
                }),
                lost => holds(&lost),
            },
            "files" => match rest {
                Some(rest) => lost_in_files(rest, v, there),
                None => each().fold(None, |id, (name, v)| {
                    let entry = there.and_then(|t| t.get(name)?.as_table());
                    stronger(id, lost_settings(v, entry))
                }),
            },
            _ => holds_at_top(key, v),
        }
    }

    /// The choice that a top-level key of this file is.
    fn listed(&self, key: &str) -> Option<ChoiceId> {
        match (key, self.origin) {
            ("target" | "base", Origin::Preset) => Some(ChoiceId::PresetBase),
            (_, Origin::Preset) => None,
            ("target", _) => Some(ChoiceId::Target),
            ("preset", _) => Some(ChoiceId::Preset),
            ("export" | "inputs", Origin::User) => Some(ChoiceId::UserExport),
            ("export", Origin::Project) => Some(ChoiceId::Also),
            ("inputs", Origin::Project) => Some(ChoiceId::Alias),
            _ => None,
        }
    }

    fn subtypes(&mut self, table: &mut Table, at: &[String]) {
        for key in keys(table) {
            if Subtype::from_id(&key).is_some() {
                self.inside(table, at, &key, None, |c, t, at| {
                    c.settings_alone(t, at, Place::Subtype);
                });
            } else if let Some(v) = table.remove(&key) {
                let reason = format!("unknown type{}", hint(nearest(&key, types())));
                let choice = lost_subtype(&key, &v, Some(table));
                self.skip(Fault::key(child(at, &key), reason, choice));
            }
        }
    }

    fn suffix_aliases(&mut self, table: &mut Table, at: &[String]) {
        for key in keys(table) {
            let v = &table[&key];
            let reason = match v.as_str() {
                Some(canonical) => alias_fault(&key, canonical),
                None => Some(NOT_A_VALUE.into()),
            };
            if let Some(reason) = reason {
                // With text it is an alias of that name. Anything else can be settings that ended up here.
                let inside = (!v.is_str()).then(|| holds(&under(&key, v))).flatten();
                self.skip(Fault::value(child(at, &key), v, reason, inside));
                table.remove(&key);
            }
        }
    }

    fn inputs(&mut self, table: &mut Table, at: &[String]) {
        for key in keys(table) {
            let path = child(at, &key);
            let whole = match &table[&key] {
                Value::Table(t) => match t.get("as") {
                    Some(Value::String(_)) => None,
                    Some(v) => {
                        let alias = Some(ChoiceId::Alias);
                        Some(Fault::value(child(&path, "as"), v, NOT_A_VALUE, alias))
                    }
                    None => Some(Fault::missing(&path, "as", Some(ChoiceId::Alias))),
                },
                v => {
                    let alias = lost_alias(&key, v, table.keys().filter(|k| **k != key));
                    Some(Fault::value(path.clone(), v, NOT_A_VALUE, alias))
                }
            };
            if let Some(f) = whole {
                self.list(path, f);
                table.remove(&key);
                continue;
            }
            self.inside(table, at, &key, None, |c, t, at| {
                for extra in keys(t).into_iter().filter(|k| k != "as") {
                    c.skip(Fault::unknown(child(at, &extra), &t[&extra], None, None));
                    t.remove(&extra);
                }
            });
        }
    }

    fn export(&mut self, table: &mut Table, at: &[String]) {
        let written = keys(table);
        for key in &written {
            let v = &table[key];
            let fault = match key.as_str() {
                "names" => {
                    self.inside(table, at, key, Some(ChoiceId::Names), Self::folder_names);
                    continue;
                }
                "legacy" => {
                    self.inside(table, at, key, None, Self::legacy);
                    continue;
                }
                "also" => (!takes::<Vec<AlsoTarget>>(v))
                    .then(|| Fault::value(child(at, key), v, NOT_A_VALUE, Some(ChoiceId::Also))),
                "skip" => (!takes::<Vec<String>>(v))
                    .then(|| Fault::value(child(at, key), v, NOT_A_VALUE, Some(ChoiceId::Skip))),
                _ => {
                    let mut f = unknown_export_key(at, key, v, &EXPORT_KEYS, &written);
                    let beside = v.is_table()
                        && table.get("names").is_some_and(Value::is_table)
                        && nearest(key, EXPORT_KEYS) == Some("names");
                    if key.contains('.') || beside {
                        f.choice = lost_export(&nested(key, v), Some(table));
                    }
                    Some(f)
                }
            };
            if let Some(f) = fault {
                self.skip(f);
                table.remove(key);
            }
        }
    }

    fn folder_names(&mut self, table: &mut Table, at: &[String]) {
        let written = keys(table);
        for key in &written {
            let v = &table[key];
            let fault = if FOLDER_KEYS.contains(&key.as_str()) {
                (!v.is_str())
                    .then(|| Fault::value(child(at, key), v, NOT_A_VALUE, Some(ChoiceId::Names)))
            } else {
                Some(unknown_export_key(at, key, v, &FOLDER_KEYS, &written))
            };
            if let Some(f) = fault {
                self.skip(f);
                table.remove(key);
            }
        }
    }

    fn legacy(&mut self, table: &mut Table, at: &[String]) {
        let all = serde_json::to_value(LegacyParams::default()).unwrap_or_default();
        let known: Vec<&str> = all
            .as_object()
            .map(|m| m.keys().map(String::as_str).collect())
            .unwrap_or_default();
        for key in keys(table) {
            if let Some(f) = field_fault::<LegacyParams>(&known, at, &key, &table[&key]) {
                self.skip(f);
                table.remove(&key);
            }
        }
    }

    fn rules(&mut self, table: &mut Table) {
        let at = vec!["rules".to_string()];
        let Some(Value::Array(list)) = table.get_mut("rules") else {
            if let Some(v) = table.remove("rules") {
                self.skip(Fault::value(at, &v, NOT_A_VALUE, holds(&v)));
            }
            return;
        };
        let had = !list.is_empty();
        let mut kept = vec![];
        for (n, mut rule) in std::mem::take(list).into_iter().enumerate() {
            let path = child(&at, &n.to_string());
            let held = holds(&rule);
            let (faults, whole) = self.rule(&mut rule, &path);
            if whole {
                let choice = faults.iter().fold(held, |id, f| stronger(id, f.choice));
                if let Some(mut first) = faults.into_iter().next() {
                    first.choice = choice;
                    self.list(path, first);
                }
            } else {
                faults.into_iter().for_each(|f| self.skip(f));
                kept.push(rule);
            }
        }
        if had && kept.is_empty() {
            table.remove("rules");
        } else {
            *list = kept;
        }
    }

    /// Takes out of a rule what can't be used, and says whether the rest must go too: a rule without one of its
    /// conditions or its type would reach other files, and one that lost its last effect would still count as the first
    /// match. The conditions' faults come first.
    fn rule(&mut self, rule: &mut Value, at: &[String]) -> (Vec<Fault>, bool) {
        let Value::Table(table) = rule else {
            let f = Fault::value(at.to_vec(), rule, NOT_A_VALUE, None);
            return (vec![f], true);
        };
        let (mut conditions, mut others) = (vec![], vec![]);
        for key in keys(table) {
            if RULE_KEYS.contains(&key.as_str()) {
                continue;
            }
            // `"match.glob"` is a lost condition as much as a misspelt `match`.
            let (first, rest) = key.split_once('.').unwrap_or((&key, ""));
            let meant = nearest(&key, RULE_KEYS).or_else(|| nearest(first, RULE_KEYS));
            let exists = match first {
                "match" => MATCH_KEYS.contains(&rest),
                "overrides" => Place::Rule.is_field(rest) || Place::Rule.is_table(rest),
                _ => false,
            };
            let reason = if exists {
                quoted_key(&key)
            } else {
                format!("{UNKNOWN}{}", hint(meant))
            };
            let choice = table.remove(&key).and_then(|v| {
                let settings = nearest(first, RULE_KEYS) == Some("overrides")
                    && (v.is_table() || !rest.is_empty());
                if !settings {
                    return holds(&under(&key, &v));
                }
                let there = table.get("overrides").and_then(Value::as_table);
                lost_settings(&at_path(rest, &v), there)
            });
            let f = Fault::key(child(at, &key), reason, choice);
            match meant {
                Some("match" | "subtype") => conditions.push(f),
                _ => others.push(f),
            }
        }
        match table.get("match") {
            None => conditions.push(Fault::missing(at, "match", None)),
            Some(Value::Table(m)) => {
                let at = child(at, "match");
                conditions.extend(m.iter().filter_map(|(key, v)| {
                    let bad_glob = || {
                        let e = crate::policy::compile_glob(v.as_str()?).err()?;
                        Some(Fault::value(child(&at, key), v, e, None))
                    };
                    field_fault::<RuleMatch>(&MATCH_KEYS, &at, key, v)
                        .or_else(|| (key == "glob").then(bad_glob).flatten())
                }));
            }
            Some(v) => conditions.push(Fault::value(child(at, "match"), v, NOT_A_VALUE, None)),
        }
        if let Some(v) = table.get(SUBTYPE_FIELD) {
            if let Some(reason) = self.value_fault(SUBTYPE_FIELD, v) {
                conditions.push(Fault::value(child(at, SUBTYPE_FIELD), v, reason, None));
            }
        }
        let path = child(at, "overrides");
        let emptied = match table.get_mut("overrides") {
            None => false,
            Some(Value::Table(t)) => {
                let had = !t.is_empty();
                others.extend(self.settings(t, &path, Place::Rule));
                had && t.is_empty()
            }
            Some(v) => {
                others.push(Fault::value(path, v, NOT_A_VALUE, None));
                true
            }
        };
        if emptied {
            table.remove("overrides");
        }
        let has_effect =
            table.contains_key(SUBTYPE_FIELD) || table.get("overrides").is_some_and(has_a_value);
        let whole = !conditions.is_empty() || (!others.is_empty() && !has_effect);
        conditions.extend(others);
        (conditions, whole)
    }

    fn settings_alone(&mut self, table: &mut Table, at: &[String], place: Place) {
        for f in self.settings(table, at, place) {
            self.skip(f);
        }
    }

    /// Cleans the settings table at `at`.
    fn settings(&mut self, table: &mut Table, at: &[String], place: Place) -> Vec<Fault> {
        let set: Vec<ChoiceId> = LISTED
            .into_iter()
            .map(|(t, f, id)| (format!("{t}.{f}"), id))
            .filter(|(path, _)| lookup(table, path).is_some())
            .map(|(_, id)| id)
            .collect();
        let mut faults = vec![];
        self.fields(table, &set, at, &[], place, &mut faults);
        let guard = lookup(table, CHANNEL_GUARD_A);
        if guard.is_some_and(|a| lookup(table, EXACT_OPAQUE_FIELD).is_some_and(|b| a != b)) {
            let path: Vec<&str> = CHANNEL_GUARD_A.split('.').collect();
            take_out(table, &path);
            let cause = path.iter().fold(at.to_vec(), |at, key| child(&at, key));
            faults.push(Fault::key(cause, GUARD_CLASH.into(), None));
        }
        faults
    }

    /// Cleans `table`, which is at `parent` in the settings table at `at` in the file. `set`: the listed settings that
    /// the settings table has under their right names.
    fn fields(
        &mut self,
        table: &mut Table,
        set: &[ChoiceId],
        at: &[String],
        parent: &[String],
        place: Place,
        faults: &mut Vec<Fault>,
    ) {
        for key in keys(table) {
            let here = child(parent, &key);
            let field = here.join(".");
            let cause = [at, &here].concat();
            let quoted = key.contains('.');
            let known = place.is_field(&field) || place.is_table(&field);
            let Some(value) = table.get_mut(&key) else {
                continue;
            };
            let fault = if let Some(reason) = place.refusal(&field) {
                Some(Fault::key(cause, reason, holds(&nested(&field, value))))
            } else if quoted || !known {
                // A setting of `[files]` is no misspelling elsewhere.
                let elsewhere = Place::File.is_field(&field) || Place::File.is_table(&field);
                let meant = place.meant(parent, &key).filter(|_| !elsewhere);
                let reason = if quoted && known {
                    quoted_key(&field)
                } else {
                    format!("{UNKNOWN}{}", hint(meant.as_deref()))
                };
                // By its own name, or else by the one it means. Harmless beside the right key, unless it is that key or
                // the setting is inside.
                let right = elsewhere && !quoted;
                let named = holds(&under(&field, value))
                    .or_else(|| holds(&nested(meant.as_deref()?, value)))
                    .filter(|id| right || !set.contains(id));
                Some(Fault::key(cause, reason, stronger(named, holds(value))))
            } else if field == ALLOW {
                if codes(value, &cause, faults) {
                    table.remove(&key);
                }
                None
            } else if place.is_field(&field) {
                self.value_fault(&field, value)
                    .map(|reason| Fault::value(cause, value, reason, holds(&nested(&field, value))))
            } else if let Value::Table(t) = value {
                let had = !t.is_empty();
                self.fields(t, set, at, &here, place, faults);
                if had && t.is_empty() {
                    table.remove(&key);
                }
                None
            } else {
                let choice = holds(&nested(&field, value));
                Some(Fault::value(cause, value, NOT_A_VALUE, choice))
            };
            if let Some(f) = fault {
                faults.push(f);
                table.remove(&key);
            }
        }
    }

    /// Why `field` can't hold `value`.
    fn value_fault(&mut self, field: &str, value: &Value) -> Option<String> {
        // Before the JSON, where it would be null.
        if !is_finite(value) {
            return Some(NON_FINITE.into());
        }
        if field == SUBTYPE_FIELD {
            let typed = value.as_str().unwrap_or_default();
            return Subtype::from_id(typed)
                .is_none()
                .then(|| format!("{NOT_A_VALUE}{}", hint(nearest(typed, types()))));
        }
        let json = serde_json::to_value(value).unwrap_or_default();
        let ok = *self
            .checked
            .entry((field.to_string(), json.to_string()))
            .or_insert_with(|| {
                #[cfg(test)]
                CHECKS.set(CHECKS.get() + 1);
                if field == REENCODE_FIELD {
                    json.is_boolean()
                } else if is_selector(field) {
                    crate::helper::value_error(field, &json).is_none()
                } else {
                    check_value(field, &json).is_ok()
                }
            });
        (!ok).then(|| NOT_A_VALUE.into())
    }
}

/// An unknown key in `[export]` or `[export.names]`. It is a choice even when it is close to no name, because the whole
/// table decides what is written where; except the retired `zip`, and a misspelling beside the right key.
fn unknown_export_key(
    at: &[String],
    key: &str,
    v: &Value,
    known: &[&'static str],
    written: &[String],
) -> Fault {
    let meant = nearest(key, known.iter().copied());
    let choice = match meant {
        _ if key == "zip" && at.len() == 1 => None,
        Some(name) if written.iter().any(|k| k == name) => None,
        Some("skip") => Some(ChoiceId::Skip),
        Some("names" | "pbr" | "vanilla" | "cm") => Some(ChoiceId::Names),
        _ => Some(ChoiceId::Also),
    };
    Fault::unknown(child(at, key), v, meant, choice)
}

/// The fault of `key = v` in a table that is read as `T`, whose fields are all optional and named by `known`.
fn field_fault<T: DeserializeOwned>(
    known: &[&str],
    at: &[String],
    key: &str,
    v: &Value,
) -> Option<Fault> {
    if !known.contains(&key) {
        let meant = nearest(key, known.iter().copied());
        return Some(Fault::unknown(child(at, key), v, meant, None));
    }
    (!takes_field::<T>(key, v)).then(|| Fault::value(child(at, key), v, NOT_A_VALUE, None))
}

/// Takes the unusable codes out of an `allow` list, one fault each, and says whether the list itself has to go.
fn codes(list: &mut Value, at: &[String], faults: &mut Vec<Fault>) -> bool {
    let Value::Array(items) = list else {
        faults.push(Fault::value(at.to_vec(), list, NOT_A_VALUE, None));
        return true;
    };
    let had = !items.is_empty();
    let mut n = 0;
    items.retain(|item| {
        let reason = match item.as_str() {
            Some(s) if Code::parse(s).is_some() => None,
            Some(s) => {
                let known = Code::ALL.iter().map(|c| c.as_str());
                Some(format!("unknown code{}", hint(nearest(s, known))))
            }
            None => Some("allow codes must be strings".to_string()),
        };
        let ok = reason.is_none();
        if let Some(reason) = reason {
            // The list's own key in the text, the position only in the path.
            let mut f = Fault::value(at.to_vec(), item, reason, None);
            f.cause.push(n.to_string());
            faults.push(f);
        }
        n += 1;
        ok
    });
    had && items.is_empty()
}

#[cfg(test)]
thread_local! {
    /// The values checked on this thread, the remembered ones left out.
    static CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project holds thousands of entries with a few distinct values.
    #[test]
    fn each_distinct_value_is_checked_once() {
        let entries: String = (0..5000)
            .map(|i| {
                let role = ["opacity", "nope"][i % 2];
                format!("[files.\"{i}.png\"]\nformat = \"bc7\"\nreencode = true\nhelper.role = \"{role}\"\n")
            })
            .collect();
        CHECKS.set(0);
        let list = clean(&mut toml::from_str(&entries).unwrap(), Origin::Project, "f");
        assert_eq!((list.len(), CHECKS.get()), (2500, 4));
    }
}
