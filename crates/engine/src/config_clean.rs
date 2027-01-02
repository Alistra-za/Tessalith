//! Takes out of a settings file what Tessalith can't use, and lists it (Note PV). Only for a file the strict parse or
//! [`judge`] refused: a file that loads never comes here, so whatever it holds keeps today's meaning. The strict code
//! judges the cleaned table again, so a fault this walk misses still refuses the file.
use crate::codes::{Code, Warning};
use crate::config::{PresetCategory, Subtype, Target};
use crate::derive::recipe::LegacyParams;
use crate::nearest::{nearest, types};
use crate::overrides::{
    is_selector, to_patch, Scope, CHANNEL_GUARD_A, EXACT_OPAQUE_FIELD, FIELD_PATHS, GUARD_CLASH,
    REENCODE_FIELD, SUBTYPE_FIELD,
};
use crate::presets::{
    alias_fault, chain_doc, check_chain, embedded, finish_profile, merge_json, AlsoTarget,
    ConfigFile, PresetError, PresetFile, Rule, RuleMatch, DEFAULT_PRESET, NON_FINITE, PLANNER_KEYS,
    SUBTYPE_IN_OVERRIDES,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;
use toml::{Table, Value};

/// Whose file is read: a project's `sdc.toml` (or `--config`) or `sdc-project.toml`, the user config, or a preset.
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
    Quoted,
}

/// A row of [`CHOICES`].
#[derive(Debug)]
pub struct Choice {
    pub id: ChoiceId,
    /// Why it isn't skipped with only a warning.
    pub reason: &'static str,
    /// What to write, after the word "write".
    pub write: &'static str,
}

pub static CHOICES: [Choice; 11] = [
    Choice {
        id: ChoiceId::Target,
        reason: "it decides which game the files are written for",
        write: "target = \"cs\" or target = \"vanilla\"",
    },
    Choice {
        id: ChoiceId::Preset,
        reason: "it decides the settings of every file",
        write: "preset = \"<preset id>\"",
    },
    Choice {
        id: ChoiceId::Also,
        reason: "it decides which folders are written",
        write: "also = [\"vanilla\", \"cm\"] (or only one) in [export]",
    },
    Choice {
        id: ChoiceId::Skip,
        reason: "it decides which sets are written",
        write: "skip = [\"<set id>\"] in [export]",
    },
    Choice {
        id: ChoiceId::Names,
        reason: "it decides which folders are written",
        write: "pbr, vanilla or cm = \"<folder name>\" in [export.names]",
    },
    Choice {
        id: ChoiceId::Alias,
        reason: "it decides the name and folder a file is written to",
        write: "as = \"<path>\" in [inputs.\"<file>\"]",
    },
    Choice {
        id: ChoiceId::UserExport,
        reason: "it was meant to decide where files are written",
        write: "it in the project's sdc.toml instead",
    },
    Choice {
        id: ChoiceId::Checks,
        reason: "without it, less may be checked",
        write: "validation.mips = \"all\" or validation.mips = \"smallest\"",
    },
    Choice {
        id: ChoiceId::Fills,
        reason: "it decides which channels of other files are filled",
        write: "helper.fills = [\"<channel>\"] ([] for none)",
    },
    Choice {
        id: ChoiceId::PresetBase,
        reason: "without it, it is another preset",
        write: "base = \"<preset id>\", and target = \"cs\" or \"vanilla\" if it is for one game",
    },
    Choice {
        id: ChoiceId::Quoted,
        reason: "in quotes it can't be told which setting it is",
        write: "it without the quotes",
    },
];

impl ChoiceId {
    pub fn row(self) -> &'static Choice {
        CHOICES
            .iter()
            .find(|c| c.id == self)
            .expect("every id has a row (tests/config_clean.rs)")
    }

    /// A preset that lost it is another preset, or one that checks less, so it isn't loaded.
    pub fn refuses_preset(self) -> bool {
        matches!(
            self,
            ChoiceId::PresetBase | ChoiceId::Checks | ChoiceId::Quoted
        )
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
    /// A fault at `path` of a file with a cleaner of its own (`sdc-project.toml`, Note PX27). `value`: what the key has, when
    /// that is the fault and not the key itself. A key with a dot in it is quoted, so that it can be told from the keys of a
    /// table.
    pub fn at(file: &str, path: Vec<String>, value: Option<&str>, reason: String) -> Skipped {
        let quoted = |key: &String| match key.contains('.') {
            true => format!("\"{key}\""),
            false => key.clone(),
        };
        let within: Vec<String> = path[table_of(&path).1..].iter().map(quoted).collect();
        let mut written = brief(&within.join("."));
        if let Some(value) = value {
            written = format!("{written} = {}", brief(value));
        }
        Skipped {
            origin: Origin::Project,
            file: file.to_string(),
            cause: path.clone(),
            path,
            written,
            reason,
            choice: None,
            settled: false,
        }
    }

    /// The one sentence every surface shows.
    pub fn text(&self) -> String {
        self.text_in(&self.file)
    }

    /// [`Self::text`] with `file` as the file's name.
    pub fn text_in(&self, file: &str) -> String {
        let path: Vec<&str> = self.path.iter().map(String::as_str).collect();
        let whole = match path[..] {
            ["rules", _] => "the whole rule: ",
            ["files" | "inputs", _] => "the whole entry: ",
            ["sets", _] => "the whole set: ",
            ["groups", _] => "the whole group: ",
            _ => "",
        };
        let what = if self.written.is_empty() {
            String::new()
        } else {
            format!("\"{}\": ", self.written)
        };
        let (table, _) = table_of(&self.path);
        one_line(&format!(
            "{file}{table}: skipped {whole}{what}{}",
            self.reason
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
        // The lists of `sdc-project.toml`.
        [t @ ("sets" | "groups" | "pgp_sections"), n, ..] if n.parse::<usize>().is_ok() => {
            (format!(" [[{t}]] #{n}"), 2)
        }
        [t @ ("files" | "inputs"), key, ..] => (format!(" [{t}.\"{key}\"]"), 2),
        [t @ ("subtypes" | "categories"), sub, _, ..]
        | [t @ "export", sub @ ("names" | "legacy"), _, ..] => (format!(" [{t}.{sub}]"), 2),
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
    /// A preset's, which takes no mipmap settings (Note RC).
    PresetDefaults,
    /// A preset's category takes what a type does.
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
                    Place::PresetDefaults => {
                        !per_file && !f.starts_with("packing.fill.") && !f.starts_with("mips.")
                    }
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
            Place::Defaults | Place::PresetDefaults | Place::Subtype => {
                if self != Place::Subtype && path == "packing.fill" {
                    return Some(crate::migrate::PROJECT_FILL.into());
                }
                if self == Place::PresetDefaults && path == "mips" {
                    return Some(crate::migrate::PRESET_MIPS.into());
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
            // `validation_mips` as one key.
            if whole.is_none()
                && key.contains('_')
                && nearest(key, Place::File.fields()) == Some(&format!("{table}.{field}"))
            {
                return true;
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
        _ => holds(&under(key, v)),
    }
}

/// Which of [`LISTED`] are there.
type Listed = [Option<ChoiceId>; LISTED.len()];

/// The settings among [`LISTED`] that `table` has under their right names.
fn listed_in(table: &Table) -> Listed {
    #[cfg(test)]
    LISTINGS.set(LISTINGS.get() + 1);
    LISTED.map(|(name, field, id)| table.get(name)?.get(field).map(|_| id))
}

/// What a file has under the right names, usable or not, before anything is taken out. A misspelt table is compared with
/// this: cleaning can empty the right one, and then it says nothing any more of what the file held.
struct Held {
    export: Vec<String>,
    folder_names: Vec<String>,
    defaults: Listed,
    /// The tables of `[subtypes]`, and those of a preset's `[categories]`.
    subtypes: HashMap<String, Listed>,
    categories: HashMap<String, Listed>,
    /// By lower-cased key, as the engine folds it. Only the entry of the same name covers a lost setting: whether another
    /// one is for the same file can't be told from the names.
    files: HashMap<String, Listed>,
    /// The entries with an `as`, by lower-cased key.
    inputs: HashSet<String>,
}

impl Held {
    fn of(file: &Table, origin: Origin) -> Held {
        let table = |key: &str| file.get(key).and_then(Value::as_table);
        let listed = |v: &Value| v.as_table().map(listed_in).unwrap_or_default();
        let export = table("export");
        let names = export.and_then(|e| e.get("names")?.as_table());
        // These two can hold thousands of entries, and only a misspelt table asks for them.
        let compared = |head: &str| {
            let mut others = file.keys().filter(|key| *key != head);
            let misspelt = others.any(|key| key_meant(origin, key) == Some(head));
            misspelt
                .then(|| table(head))
                .flatten()
                .into_iter()
                .flatten()
        };
        let mut files: HashMap<String, Listed> = HashMap::new();
        for (key, entry) in compared("files") {
            let there = files.entry(key.to_lowercase()).or_default();
            for (have, id) in there.iter_mut().zip(listed(entry)) {
                *have = have.or(id);
            }
        }
        let by_name = |head: &str| -> HashMap<String, Listed> {
            (table(head).into_iter().flatten())
                .map(|(id, t)| (id.clone(), listed(t)))
                .collect()
        };
        Held {
            export: export.map(keys).unwrap_or_default(),
            folder_names: names.map(keys).unwrap_or_default(),
            defaults: table("defaults").map(listed_in).unwrap_or_default(),
            subtypes: by_name("subtypes"),
            categories: by_name("categories"),
            files,
            inputs: compared("inputs")
                .filter(|(_, entry)| entry.get("as").is_some())
                .map(|(key, _)| key.to_lowercase())
                .collect(),
        }
    }
}

/// The choice that `lost`, tables that belong in `[export]`, is where the file's `[export]` doesn't have the same setting.
fn lost_export(lost: &Table, held: &Held) -> Option<ChoiceId> {
    let at = ["export", "names"].map(str::to_string);
    lost.iter()
        .find_map(|(key, v)| match (nearest(key, EXPORT_KEYS), v) {
            (Some("legacy"), _) => holds(v),
            (Some("names"), Value::Table(lost)) => lost.iter().find_map(|(key, v)| {
                unknown_export_key(&at, key, v, &FOLDER_KEYS, &held.folder_names).choice
            }),
            _ => unknown_export_key(&at[..1], key, v, &EXPORT_KEYS, &held.export).choice,
        })
}

/// The choice that `lost`, which belongs in a settings table, is where that has only `there` of the listed settings.
fn lost_settings(lost: &Value, there: Listed) -> Option<ChoiceId> {
    let mut leaves = vec![];
    leaves_of(lost, &mut vec![], &mut leaves);
    leaves.into_iter().fold(None, |found, (path, v)| {
        let whole = path.iter().rev().fold(v.clone(), |v, key| under(key, &v));
        let Some(id) = holds(&whole) else {
            return found;
        };
        // The field that the path names, segment by segment.
        let named = path.iter().try_fold(vec![], |at, key| {
            let field = Place::File.meant(&at, key)?;
            Some(field.split('.').map(str::to_string).collect())
        });
        let exists = there.contains(&Some(id))
            && LISTED.iter().any(|(table, field, listed)| {
                *listed == id
                    && named
                        .as_ref()
                        .is_some_and(|n| n[0] == *table && n.get(1).is_none_or(|f| f == field))
            });
        stronger(found, (!exists).then_some(id))
    })
}

/// The choice that `key = v` below `[subtypes]` or `[categories]` is, where the one of its `names` that `key` means
/// doesn't have the same setting there (`held`).
fn lost_named(
    key: &str,
    v: &Value,
    names: impl Iterator<Item = &'static str>,
    held: &HashMap<String, Listed>,
) -> Option<ChoiceId> {
    match nearest(key, names) {
        Some(id) if v.is_table() => lost_settings(v, held.get(id).copied().unwrap_or_default()),
        _ => holds(&under(key, v)),
    }
}

/// Every category's id.
fn categories() -> impl Iterator<Item = &'static str> {
    PresetCategory::ALL.into_iter().map(PresetCategory::id)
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

/// `v` under `key`.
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
    let chain = embedded().chain(DEFAULT_PRESET)?;
    // A project can be read before an installation is selected. As in check_value,
    // only the shape of each patch matters here, not the installed revision.
    for (_, patch) in c.subtypes.iter().filter(|(st, _)| st.is_custom()) {
        let mut doc = chain_doc(&chain, &[], Subtype::Diffuse);
        merge_json(&mut doc, patch);
        finish_profile(doc, Target::Cs, Subtype::Diffuse)?;
    }
    check_chain(&chain, &[c], Target::Cs)
}

/// The part of [`judge`] that reads `[files]`, which reads nothing else: one profile for each distinct value.
pub fn judge_files(c: &ConfigFile) -> Result<(), PresetError> {
    let (overrides, _) = c.file_entries()?;
    let mut seen = BTreeSet::new();
    for o in &overrides {
        let Scope::Path(key) = &o.scope else { continue };
        let judged = if o.field == SUBTYPE_FIELD {
            let known = o.value.as_str().and_then(Subtype::parse_id);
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

/// The settings of `mips` and of `mips.alpha_filter` in the order serde takes them from a list, which is the one they are
/// declared in (`config::MipSpec`, `config::AlphaFilters`).
const MIP_KEYS: [&str; 13] = [
    "levels",
    "filter",
    "edge",
    "anti_ringing",
    "kaiser_width",
    "normal",
    "normal_base",
    "bake_clamp",
    "variance_bake",
    "coverage",
    "coverage_rank",
    "alpha_filter",
    "coverage_target",
];
const ALPHA_FILTER_KEYS: [&str; 3] = ["cutout", "blend", "cutout_blend"];

/// The names of the settings in `list`, in its order, when it is one written for `field` (`mips` or `mips.alpha_filter`)
/// that is a value of it (Note RC7).
pub fn list_keys(field: &str, list: &serde_json::Value) -> Option<&'static [&'static str]> {
    let keys: &[&str] = match field {
        "mips" => &MIP_KEYS,
        "mips.alpha_filter" => &ALPHA_FILTER_KEYS,
        _ => return None,
    };
    let len = list.as_array()?.len();
    check_value(field, list).ok()?;
    keys.get(..len)
}

/// `list`, written for `field`, as the table it stands for. `None` where [`list_keys`] is.
pub fn named_list(field: &str, list: &serde_json::Value) -> Option<serde_json::Value> {
    let keys = list_keys(field, list)?;
    let named = keys.iter().zip(list.as_array()?).map(|(key, v)| {
        let v = match *key {
            "alpha_filter" => named_list("mips.alpha_filter", v),
            _ => None,
        }
        .unwrap_or_else(|| v.clone());
        (key.to_string(), v)
    });
    Some(serde_json::Value::Object(named.collect()))
}

/// Names the settings of `mips`, and of the `alpha_filter` in it, where they are lists: in a file's table, and in the entry
/// that a re-plan gives.
fn name_mips<V>(
    mips: &mut V,
    alpha_filter: fn(&mut V) -> Option<&mut V>,
    named: fn(&str, &V) -> Option<V>,
) {
    if let Some(table) = named("mips", mips) {
        *mips = table;
    }
    if let Some(filters) = alpha_filter(mips) {
        if let Some(table) = named("mips.alpha_filter", filters) {
            *filters = table;
        }
    }
}

/// [`name_lists`] for the `mips` of a `[files]` entry in JSON.
pub(crate) fn name_json_mips(mips: &mut serde_json::Value) {
    name_mips(mips, |mips| mips.get_mut("alpha_filter"), named_list);
}

/// Gives each mipmap setting in the file `table` its name where `mips` or `mips.alpha_filter` is a list (Note RC7). Every
/// reader of a file runs it first: merging, origins and the editors go by the names.
pub fn name_lists(table: &mut Table) {
    let mut settings: Vec<&mut Value> = vec![];
    for (key, v) in table.iter_mut() {
        match (key.as_str(), v) {
            ("defaults", v) => settings.push(v),
            ("categories" | "subtypes" | "files", Value::Table(t)) => {
                settings.extend(t.iter_mut().map(|(_, v)| v));
            }
            ("rules", Value::Array(rules)) => {
                settings.extend(rules.iter_mut().filter_map(|r| r.get_mut("overrides")));
            }
            _ => {}
        }
    }
    let named = |field: &str, v: &Value| {
        let json = v.is_array().then(|| serde_json::to_value(v).ok())??;
        Value::try_from(named_list(field, &json)?).ok()
    };
    for mips in settings.into_iter().filter_map(|t| t.get_mut("mips")) {
        name_mips(mips, |mips| mips.get_mut("alpha_filter"), named);
    }
}

/// Takes what can't be used out of `table`, a whole settings file, and lists it. `file` names the file in the texts. A
/// table that this emptied goes too; one the user left empty stays. `schema_version`, and a preset's `id` and `version`,
/// are not touched: without them the file can't be read at all.
pub fn clean(table: &mut Table, origin: Origin, file: &str) -> Vec<Skipped> {
    name_lists(table);
    let mut c = Cleaner {
        origin,
        file,
        held: Held::of(table, origin),
        checked: HashMap::new(),
        out: vec![],
    };
    for key in keys(table) {
        if c.is_identity(&key) {
            continue;
        }
        // The names in these are the user's, a type's or a category's.
        let tables = CONFIG_KEYS.into_iter().chain(["suffix_aliases"]);
        let data = matches!(
            nearest(&key, tables),
            Some("files" | "inputs" | "subtypes" | "suffix_aliases")
        ) || key_meant(origin, &key) == Some("categories");
        c.quoted(table, &[], &key, data);
    }
    c.top(table);
    c.out
}

/// [`clean`], then the strict parse.
pub fn typed_config(
    mut table: Table,
    origin: Origin,
    file: &str,
) -> Result<(ConfigFile, Vec<Skipped>), PresetError> {
    crate::presets::check_target(&table).map_err(|e| PresetError::Parse(format!("{file}: {e}")))?;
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

/// Takes a preset's retired `[defaults] mips` (Note RC) out of `table` and nothing else, listed as [`clean`] lists it.
pub fn clean_retired(table: &mut Table, file: &str) -> Vec<Skipped> {
    let Some(Value::Table(defaults)) = table.get_mut("defaults") else {
        return vec![];
    };
    let Some(mips) = defaults.remove("mips") else {
        return vec![];
    };
    if defaults.is_empty() {
        table.remove("defaults");
    }
    let mut alone = Table::from_iter([("defaults".to_string(), under("mips", &mips))]);
    clean(&mut alone, Origin::Preset, file)
}

/// [`clean`] for a preset that `loads` refuses. One that loads without its retired mipmaps loses only those: the strict
/// reading takes some spellings that the cleaner doesn't, such as `channels` written in order.
pub fn clean_preset(
    table: &mut Table,
    file: &str,
    loads: impl FnOnce(&Table) -> bool,
) -> Vec<Skipped> {
    let mut least = table.clone();
    let skipped = clean_retired(&mut least, file);
    if !skipped.is_empty() && loads(&least) {
        *table = least;
        return skipped;
    }
    clean(table, Origin::Preset, file)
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
const PRESET_KEYS: [&str; 12] = [
    "schema_version",
    "id",
    "version",
    "base",
    "target",
    "hidden",
    "description",
    "defaults",
    "categories",
    "subtypes",
    "rules",
    "suffix_aliases",
];
const RULE_KEYS: [&str; 3] = ["match", "subtype", "overrides"];
const MATCH_KEYS: [&str; 8] = [
    "glob",
    "suffix",
    "set_has",
    "alpha",
    "source_alpha",
    "min_bit_depth",
    "subtypes",
    "bc6h_closer",
];
const EXPORT_KEYS: [&str; 4] = ["also", "skip", "names", "legacy"];
const FOLDER_KEYS: [&str; 3] = ["pbr", "vanilla", "cm"];

/// The top-level key of a file of `origin` that `key` means.
fn key_meant(origin: Origin, key: &str) -> Option<&'static str> {
    let known: &[&str] = match origin {
        Origin::Preset => &PRESET_KEYS,
        Origin::Project | Origin::User => &CONFIG_KEYS,
    };
    nearest(key, known.iter().copied())
}

struct Cleaner<'a> {
    origin: Origin,
    file: &'a str,
    held: Held,
    /// Whether a field takes a value, for each pair met so far.
    checked: HashMap<(String, String), bool>,
    out: Vec<Skipped>,
}

impl Cleaner<'_> {
    /// Without a usable value of this top-level key the file can't be read at all, so nothing in it is touched.
    fn is_identity(&self, key: &str) -> bool {
        key == "schema_version"
            || (self.origin == Origin::Preset && matches!(key, "id" | "version"))
    }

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

    /// Takes out every key with a dot in it that stands where the name of a setting belongs, in `table[key]` and that key
    /// itself. `"export.skip" = ...` is one name to TOML, and what it was meant to be is never guessed: it is a choice, and
    /// nothing after this meets one. `data`: the names in `table[key]` are no settings.
    fn quoted(&mut self, table: &mut Table, at: &[String], key: &str, data: bool) {
        let path = child(at, key);
        if key.contains('.') {
            table.remove(key);
            let reason = "it is written as one quoted key".to_string();
            self.skip(Fault::key(path, reason, Some(ChoiceId::Quoted)));
        } else if table
            .get_mut(key)
            .is_some_and(|v| self.quoted_in(v, &path, data))
        {
            table.remove(key);
        }
    }

    /// [`Self::quoted`] for what is in `v`, and whether that emptied it.
    fn quoted_in(&mut self, v: &mut Value, at: &[String], data: bool) -> bool {
        match v {
            Value::Array(a) => {
                for (n, v) in a.iter_mut().enumerate() {
                    self.quoted_in(v, &child(at, &n.to_string()), data);
                }
                false
            }
            Value::Table(t) => {
                let names = keys(t);
                for name in &names {
                    if !data {
                        self.quoted(t, at, name, false);
                    } else if self.quoted_in(&mut t[name], &child(at, name), false) {
                        t.remove(name);
                    }
                }
                !names.is_empty() && t.is_empty()
            }
            _ => false,
        }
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
                _ if self.is_identity(key) => None,
                ("target", Origin::Preset) => wrong(takes::<Target>(value), self.listed("target")),
                ("target", _) => None,
                ("preset", Origin::Project | Origin::User) | ("base", Origin::Preset) => {
                    wrong(value.is_str(), self.listed(key))
                }
                ("hidden", Origin::Preset) => wrong(value.is_bool(), None),
                ("description", Origin::Preset) => wrong(value.is_str(), None),
                ("defaults", origin) => {
                    let place = match origin {
                        Origin::Preset => Place::PresetDefaults,
                        Origin::Project | Origin::User => Place::Defaults,
                    };
                    self.inside(table, &[], key, None, |c, t, at| {
                        c.settings_alone(t, at, place);
                    });
                    continue;
                }
                ("subtypes", _) => {
                    self.inside(table, &[], key, None, |c, t, at| {
                        c.named(t, at, "type", types, |held| &held.subtypes);
                    });
                    continue;
                }
                ("categories", Origin::Preset) => {
                    self.inside(table, &[], key, None, |c, t, at| {
                        c.named(t, at, "category", categories, |held| &held.categories);
                    });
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
                    let meant = key_meant(self.origin, key);
                    let choice = meant
                        .filter(|name| !written.iter().any(|k| k == name))
                        .and_then(|name| self.listed(name));
                    let reason = format!("{UNKNOWN}{}", hint(meant));
                    let inside = self.lost_at_top(key, value);
                    Some(Fault::key(path.clone(), reason, choice).holding(inside))
                }
            };
            if let Some(f) = fault {
                self.skip(f);
                table.remove(key);
            }
        }
    }

    /// The choice that is lost with the unknown `key = v` at the top. A misspelt table is compared with what the file has
    /// under the right name: a setting that is there too is no loss.
    fn lost_at_top(&self, key: &str, v: &Value) -> Option<ChoiceId> {
        let Value::Table(lost) = v else {
            return holds_at_top(key, v);
        };
        let head = key_meant(self.origin, key).unwrap_or_default();
        let choice = match head {
            "export" => lost_export(lost, &self.held),
            "inputs" => {
                let there = |name: &String| self.held.inputs.contains(&name.to_lowercase());
                let gone = !lost.keys().all(there);
                // No entry of `[inputs]` holds a setting, so one in here is never there too.
                gone.then_some(ChoiceId::Alias)
                    .or_else(|| holds_at_top(key, v))
            }
            "defaults" => lost_settings(v, self.held.defaults),
            "subtypes" => lost.iter().fold(None, |id, (key, v)| {
                stronger(id, lost_named(key, v, types(), &self.held.subtypes))
            }),
            "categories" => lost.iter().fold(None, |id, (key, v)| {
                stronger(id, lost_named(key, v, categories(), &self.held.categories))
            }),
            "files" => lost.iter().fold(None, |id, (name, v)| {
                let there = self.held.files.get(&name.to_lowercase());
                stronger(id, lost_settings(v, there.copied().unwrap_or_default()))
            }),
            _ => holds_at_top(key, v),
        };
        match self.origin {
            Origin::User => choice.map(|id| self.listed(head).unwrap_or(id)),
            _ => choice,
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

    /// Cleans a table of settings tables, one under each of `names`. `what` a name is, for the text about an unknown
    /// one.
    fn named<N: Iterator<Item = &'static str>>(
        &mut self,
        table: &mut Table,
        at: &[String],
        what: &str,
        names: fn() -> N,
        held: fn(&Held) -> &HashMap<String, Listed>,
    ) {
        for key in keys(table) {
            if (what == "type" && crate::shader::SetShader::valid_id(&key))
                || names().any(|name| name == key)
            {
                self.inside(table, at, &key, None, |c, t, at| {
                    c.settings_alone(t, at, Place::Subtype);
                });
            } else if let Some(v) = table.remove(&key) {
                let reason = format!("unknown {what}{}", hint(nearest(&key, names())));
                let choice = lost_named(&key, &v, names(), held(&self.held));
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
                    let alias = Some(ChoiceId::Alias);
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
                        && written.iter().any(|k| k == "names")
                        && nearest(key, EXPORT_KEYS) == Some("names");
                    if beside {
                        let lost = Table::from_iter([(key.clone(), v.clone())]);
                        f.choice = lost_export(&lost, &self.held);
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
            // A quoted key can be a lost condition, unless it is among the overrides and another effect is left.
            let effect = rule.get(SUBTYPE_FIELD).or(rule.get("overrides")).is_some();
            let lost = |s: &&mut Skipped| {
                s.path.starts_with(&path)
                    && !(effect && s.path[2..].starts_with(&["overrides".into()]))
            };
            if let Some(quoted) = self.out.iter_mut().find(lost) {
                quoted.path = path;
                continue;
            }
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
            let meant = nearest(&key, RULE_KEYS);
            let reason = format!("{UNKNOWN}{}", hint(meant));
            let choice = table.remove(&key).and_then(|v| {
                if meant != Some("overrides") || !v.is_table() {
                    return holds(&under(&key, &v));
                }
                let there = table.get("overrides").and_then(Value::as_table);
                lost_settings(&v, there.map(listed_in).unwrap_or_default())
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
                let [shared @ .., preset_only] = &MATCH_KEYS;
                let known: &[&str] = if self.origin == Origin::Preset {
                    &MATCH_KEYS
                } else {
                    shared
                };
                conditions.extend(m.iter().filter_map(|(key, v)| {
                    if key == *preset_only && self.origin != Origin::Preset {
                        return Some(Fault::value(
                            child(&at, key),
                            v,
                            crate::presets::PRESET_COMPARISON,
                            None,
                        ));
                    }
                    let bad_glob = || {
                        let e = crate::policy::compile_glob(v.as_str()?).err()?;
                        Some(Fault::value(child(&at, key), v, e, None))
                    };
                    field_fault::<RuleMatch>(known, &at, key, v)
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
        let set = listed_in(table);
        let mut faults = vec![];
        self.fields(table, set, at, &[], place, &mut faults);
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
        set: Listed,
        at: &[String],
        parent: &[String],
        place: Place,
        faults: &mut Vec<Fault>,
    ) {
        for key in keys(table) {
            let here = child(parent, &key);
            let field = here.join(".");
            let cause = [at, &here].concat();
            let known = place.is_field(&field) || place.is_table(&field);
            let Some(value) = table.get_mut(&key) else {
                continue;
            };
            let fault = if let Some(reason) = place.refusal(&field) {
                Some(Fault::key(cause, reason, holds(&nested(&field, value))))
            } else if !known {
                // A setting of `[files]` is no misspelling elsewhere.
                let elsewhere = Place::File.is_field(&field) || Place::File.is_table(&field);
                let meant = place.meant(parent, &key).filter(|_| !elsewhere);
                let reason = format!("{UNKNOWN}{}", hint(meant.as_deref()));
                // By its own name, or else by the one it means. Harmless beside the right key, unless it is that key or
                // the setting is inside.
                let named = holds(&nested(&field, value))
                    .or_else(|| holds(&nested(meant.as_deref()?, value)))
                    .filter(|id| elsewhere || !set.contains(&Some(*id)));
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
            return Subtype::parse_id(typed)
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
    /// The tables looked through for the settings of [`LISTED`] on this thread.
    static LISTINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A setting missing from one of the typed-out lists would be cleaned away as unknown.
    #[test]
    fn the_key_lists_name_every_field_of_their_types() {
        fn fields<T: schemars::JsonSchema>() -> BTreeSet<String> {
            let schema = serde_json::to_value(schemars::schema_for!(T)).unwrap();
            schema["properties"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect()
        }
        let listed =
            |keys: &[&str]| -> BTreeSet<String> { keys.iter().map(|k| k.to_string()).collect() };
        assert_eq!(listed(&CONFIG_KEYS), fields::<ConfigFile>());
        assert_eq!(listed(&PRESET_KEYS), fields::<PresetFile>());
        assert_eq!(listed(&RULE_KEYS), fields::<Rule>());
        assert_eq!(listed(&MATCH_KEYS), fields::<crate::presets::RuleMatch>());
        assert_eq!(
            listed(&EXPORT_KEYS),
            fields::<crate::presets::ExportConfig>()
        );
        assert_eq!(
            listed(&FOLDER_KEYS),
            fields::<crate::presets::FolderNames>()
        );
    }

    /// Note RC7: the names are in serde's order, so a list reads as the named table does.
    #[test]
    fn a_list_names_every_mip_setting_in_order() {
        use crate::config::{AlphaFilters, MipSpec};
        use serde_json::{from_value, json};
        let list = json!([
            5,
            "tent",
            "clamp",
            true,
            4,
            "renormalize",
            "keep",
            0.5,
            true,
            "off",
            "tent",
            ["box", "tent", "kaiser"],
            "sampled"
        ]);
        let named = named_list("mips", &list).unwrap();
        assert_eq!(named.as_object().unwrap().len(), MIP_KEYS.len());
        let spec: MipSpec = from_value(named).unwrap();
        assert_eq!(spec, from_value(list).unwrap());
        let filters = json!(["box", "tent", "kaiser"]);
        let by_name = named_list("mips.alpha_filter", &filters).unwrap();
        let by_name: AlphaFilters = from_value(by_name).unwrap();
        assert_eq!(by_name, from_value(filters).unwrap());
        assert_eq!(by_name, spec.alpha_filter);
        for bad in [json!(["full"]), json!("full"), json!([])] {
            assert_eq!(named_list("mips", &bad), None);
        }
    }

    /// Note RC7: the entry of a fast re-plan reads as in the file, where an empty list of alpha filters says nothing.
    #[test]
    fn a_replanned_entry_names_both_lists() {
        use serde_json::json;
        let read = |mips| crate::presets::file_entry("a/rock.png", &json!({ "mips": mips }));
        for mips in [json!({ "alpha_filter": [] }), json!({ "alpha_filter": {} })] {
            let (overrides, _) = read(mips).unwrap();
            assert_eq!(overrides.len(), 0);
        }
        let bad = read(json!({ "alpha_filter": ["tent"] })).unwrap_err();
        assert!(
            bad.to_string().contains("'mips.alpha_filter.cutout'"),
            "{bad}"
        );
    }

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

    /// Each entry is looked through once to be cleaned, and once more only when a misspelt table is compared with it.
    #[test]
    fn a_misspelt_table_is_compared_without_a_scan_for_each_entry() {
        const N: usize = 10_000;
        // The capitals of one name, or as many names.
        let folded = |i: usize| -> String {
            let letter = |(n, c): (usize, char)| match i >> n & 1 {
                1 => c.to_ascii_uppercase(),
                _ => c,
            };
            "abcdefghijklmn".chars().enumerate().map(letter).collect()
        };
        let distinct = |i: usize| format!("{i}.png");
        let entries = |table: &str, name: &dyn Fn(usize) -> String| -> String {
            (0..N)
                .map(|i| format!("[{table}.\"{}\"]\nvalidation.mips = \"all\"\n", name(i)))
                .collect()
        };
        for name in [&distinct as &dyn Fn(usize) -> String, &folded] {
            let files = entries("files", name);
            for (more, listings) in [
                (entries("filez", name), 2 * N),
                ("bogus = 1\n[inputz]\n".into(), N),
            ] {
                let mut table: Table = toml::from_str(&format!("{more}{files}")).unwrap();
                LISTINGS.set(0);
                let list = clean(&mut table, Origin::Project, "f");
                assert!(!list.is_empty() && list[0].choice.is_none(), "{list:?}");
                assert_eq!(LISTINGS.get(), listings);
            }
        }
    }
}
