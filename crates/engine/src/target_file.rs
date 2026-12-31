//! Strict, independent target files (Note XE). Only the caller knows the installation folder.

use crate::config::{Format, HeaderForm, Subtype, Target};
use crate::dds::{resolve_header, ResolvedHeader};
use crate::policy::allowed_encodings;
use crate::presets::{self, PresetRegistry};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{fs, io, str::FromStr};
use toml::Spanned;

/// A built-in name or one file stem, without the .toml extension.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TargetId(#[serde(deserialize_with = "read_id")] String);

fn read_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    String::deserialize(d)?
        .parse::<TargetId>()
        .map(|id| id.0)
        .map_err(serde::de::Error::custom)
}

impl FromStr for TargetId {
    type Err = &'static str;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        if !presets::plain_name(id) || presets::device_name(id) {
            return Err("Use a plain Windows file name without a path, trailing dot or space.");
        }
        Ok(Self(id.into()))
    }
}

impl TargetId {
    pub fn builtin(&self) -> Option<Target> {
        match self.as_str() {
            "cs" => Some(Target::Cs),
            "vanilla" => Some(Target::Vanilla),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Swap {
    One(Format),
    ByAlpha { opaque: Format, alpha: Format },
}

#[derive(Debug, PartialEq, Eq)]
pub struct TargetRules {
    pub id: TargetId,
    pub name: String,
    pub base: Target,
    pub legacy_only: bool,
    pub allow: BTreeSet<Format>,
    pub replace: BTreeMap<Format, Swap>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenTarget {
    pub file: PathBuf,
    /// Empty on a folder read error.
    pub id: String,
    /// One-based for errors in the text. File names and I/O have no line.
    pub line: Option<usize>,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Targets {
    pub rules: BTreeMap<TargetId, Arc<TargetRules>>,
    pub broken: Vec<BrokenTarget>,
    pub folder: Option<PathBuf>,
}

#[derive(Debug)]
pub enum Chosen {
    Builtin(Target),
    Custom(Arc<TargetRules>),
}

#[derive(Debug)]
pub enum TargetProblem {
    Missing(BrokenTarget),
    Broken(BrokenTarget),
}

impl std::fmt::Display for TargetProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Broken(e) | Self::Missing(e)) = self;
        write!(f, "{}", e.file.display())?;
        if let Some(line) = e.line {
            write!(f, ":{line}")?;
        }
        write!(f, ": {}", e.reason)
    }
}

impl Targets {
    /// Read only direct .toml entries. A missing folder is an empty installation.
    pub fn load(folder: Option<&Path>) -> Self {
        let mut targets = Self {
            folder: folder.map(Path::to_owned),
            ..Self::default()
        };
        let Some(dir) = folder else { return targets };
        let entries = match fs::read_dir(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return targets,
            result => {
                result.and_then(|entries| entries.map(|e| e.map(|entry| entry.path())).collect())
            }
        };
        match entries {
            Ok(paths) => targets.load_files(paths),
            // An incomplete listing cannot rule out another spelling of an id.
            Err(e) => targets.broken.push(BrokenTarget {
                file: dir.into(),
                id: String::new(),
                line: None,
                reason: format!("Check the targets folder and its read permissions ({e})."),
            }),
        }
        targets
    }

    fn load_files(&mut self, mut paths: Vec<PathBuf>) {
        paths.sort();
        let mut groups = BTreeMap::<String, Vec<_>>::new();
        for path in paths {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if !name.to_ascii_lowercase().ends_with(".toml") {
                continue;
            }
            let id = name[..name.len() - 5].to_owned();
            groups
                .entry(id.to_lowercase())
                .or_default()
                .push((id, path));
        }
        for (key, files) in groups {
            let duplicate = files.len() > 1;
            for (id, file) in files {
                let result = if matches!(key.as_str(), "cs" | "vanilla") {
                    Err((None, format!("Rename this file. {key} is built in.")))
                } else if duplicate {
                    Err((None, format!("Rename the files named {key}.toml so their names differ by more than case.")))
                } else if file.file_name().and_then(|s| s.to_str()).is_none() {
                    Err((None, "Rename this file using Unicode characters.".into()))
                } else {
                    read(&file, &id)
                };
                match result {
                    Ok(rules) => {
                        self.rules.insert(rules.id.clone(), Arc::new(rules));
                    }
                    Err((line, reason)) => self.broken.push(BrokenTarget {
                        file,
                        id,
                        line,
                        reason,
                    }),
                }
            }
        }
    }

    /// A broken custom file never selects its base.
    pub fn choose(&self, id: &TargetId) -> Result<Chosen, TargetProblem> {
        if let Some(t) = id.builtin() {
            return Ok(Chosen::Builtin(t));
        }
        if let Some(rules) = self.rules.get(id) {
            return Ok(Chosen::Custom(Arc::clone(rules)));
        }
        if let Some(e) = self
            .broken
            .iter()
            .find(|e| e.id == id.0 || self.folder.as_ref() == Some(&e.file))
        {
            return Err(TargetProblem::Broken(e.clone()));
        }
        let name = format!("{}.toml", id.as_str());
        Err(TargetProblem::Missing(BrokenTarget {
            file: self
                .folder
                .as_deref()
                .unwrap_or(Path::new("targets"))
                .join(&name),
            id: id.0.clone(),
            line: None,
            reason: format!("Install {name} in the targets folder or choose another target."),
        }))
    }
}

type Problem = (Option<usize>, String);

fn read(path: &Path, stem: &str) -> Result<TargetRules, Problem> {
    let id = stem
        .parse()
        .map_err(|e| (None, format!("Rename this file. {e}")))?;
    let text = fs::read_to_string(path).map_err(|e| {
        (
            None,
            format!("Check that you can read this file and save it as UTF-8 ({e})."),
        )
    })?;
    parse(id, &text)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a target file")]
struct Document {
    schema_version: Spanned<i64>,
    name: Spanned<String>,
    based_on: Spanned<String>,
    dx10_header: Spanned<bool>,
    #[serde(deserialize_with = "formats_table")]
    formats: Formats,
}

// Serde's derived struct visitor also accepts positional arrays, bypassing the required keys.
fn formats_table<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Formats, D::Error> {
    struct Table;
    impl<'de> serde::de::Visitor<'de> for Table {
        type Value = Formats;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a [formats] table with an allow list")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<Formats, M::Error> {
            Formats::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(Table)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Formats {
    allow: Spanned<Vec<Spanned<String>>>,
    #[serde(default)]
    replace: BTreeMap<Spanned<String>, Spanned<Replacement>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Split {
    opaque: Spanned<String>,
    alpha: Spanned<String>,
}

enum Replacement {
    One(String),
    Pair(Split),
}

// An untagged enum discards the error and the span of a bad key inside a pair.
impl<'de> Deserialize<'de> for Replacement {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Choice;
        impl<'de> serde::de::Visitor<'de> for Choice {
            type Value = Replacement;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a quoted format or a table with opaque and alpha formats")
            }
            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                Ok(Replacement::One(value.into()))
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> Result<Self::Value, M::Error> {
                Split::deserialize(serde::de::value::MapAccessDeserializer::new(map))
                    .map(Replacement::Pair)
            }
        }
        d.deserialize_any(Choice)
    }
}

fn line(text: &str, start: usize) -> usize {
    1 + text.as_bytes()[..start]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

fn syntax(e: &toml::de::Error) -> String {
    let message = e.message();
    if let Some(field) = message.strip_prefix("unknown field ") {
        format!("Remove or correct {field}.")
    } else if let Some(field) = message.strip_prefix("missing field ") {
        format!("Add {field} to this table.")
    } else if message.contains("expected a string") {
        "Use quoted text for name, based_on and format names.".into()
    } else if message.contains("expected a boolean") {
        "Set dx10_header to true or false without quotes.".into()
    } else if message.contains("expected i64") {
        "Set schema_version = 1 without quotes.".into()
    } else if message.contains("expected a sequence") {
        "Write allow as a list of quoted formats, for example allow = [\"bc7\"].".into()
    } else if message.contains("expected a map") {
        "Put replacements under [formats.replace], one per format.".into()
    } else {
        format!("Fix the TOML here. {message}")
    }
}

fn format_name(value: &str) -> Result<Format, String> {
    Format::ALL
        .into_iter()
        .find(|f| f.id() == value)
        .ok_or_else(|| {
            let options = Format::ALL.map(Format::id).join(", ");
            format!("Replace '{value}' with one of {options}.")
        })
}

fn full_alpha(f: Format) -> bool {
    // BC1's optional one-bit alpha cannot preserve a data or blend channel.
    f.has_alpha() && f != Format::Bc1
}

fn has_legacy_header(f: Format) -> bool {
    resolve_header(f, false, HeaderForm::Legacy) == ResolvedHeader::Legacy
}

fn parse(id: TargetId, text: &str) -> Result<TargetRules, Problem> {
    let raw: Document = toml::from_str(text).map_err(|e| {
        (
            Some(line(text, e.span().map_or(0, |s| s.start))),
            syntax(&e),
        )
    })?;
    let at = |span: std::ops::Range<usize>, reason| (Some(line(text, span.start)), reason);
    if *raw.schema_version.get_ref() != 1 {
        return Err(at(
            raw.schema_version.span(),
            "Use schema_version = 1 or install a version of Tessalith that supports this file."
                .into(),
        ));
    }
    if raw.name.get_ref().trim().is_empty() {
        return Err(at(
            raw.name.span(),
            "Give name some text to show in the target menu.".into(),
        ));
    }
    let base = match raw.based_on.get_ref().as_str() {
        "cs" => Target::Cs,
        "vanilla" => Target::Vanilla,
        _ => {
            return Err(at(
                raw.based_on.span(),
                "Set based_on to \"cs\" or \"vanilla\".".into(),
            ))
        }
    };
    let legacy_only = !raw.dx10_header.get_ref();
    if legacy_only && base == Target::Cs {
        return Err(at(raw.dx10_header.span(), "Set dx10_header = true for cs because PBR colour needs an sRGB tag, or set based_on = \"vanilla\".".into()));
    }
    let formats = raw.formats;
    let allow_span = formats.allow.span();
    let mut allow = BTreeSet::new();
    for item in formats.allow.get_ref() {
        let format = format_name(item.get_ref()).map_err(|e| at(item.span(), e))?;
        if legacy_only && !has_legacy_header(format) {
            return Err(at(item.span(), format!("Remove {} from allow or set dx10_header = true. This format needs a DX10 header.", format.id())));
        }
        allow.insert(format);
    }
    if allow.is_empty() {
        return Err(at(allow_span, "Add at least one format to allow.".into()));
    }
    let mut replace = BTreeMap::new();
    for (key, value) in &formats.replace {
        let from = format_name(key.get_ref()).map_err(|e| at(key.span(), e))?;
        let destination = |name: &str, span: std::ops::Range<usize>| {
            let f = format_name(name).map_err(|e| at(span.clone(), e))?;
            if !allow.contains(&f) {
                return Err(at(
                    span,
                    format!(
                        "Replace {} with a format from allow. It does not include {name}.",
                        from.id()
                    ),
                ));
            }
            Ok(f)
        };
        let swap = match value.get_ref() {
            Replacement::One(name) => Swap::One(destination(name, value.span())?),
            Replacement::Pair(pair) => {
                let opaque = destination(pair.opaque.get_ref(), pair.opaque.span())?;
                let alpha = destination(pair.alpha.get_ref(), pair.alpha.span())?;
                if !full_alpha(alpha) {
                    return Err(at(
                        pair.alpha.span(),
                        format!(
                            "Replace {} in alpha with a format that stores full alpha.",
                            alpha.id()
                        ),
                    ));
                }
                Swap::ByAlpha { opaque, alpha }
            }
        };
        replace.insert(from, swap);
    }
    let rules = TargetRules {
        id,
        name: raw.name.into_inner(),
        base,
        legacy_only,
        allow,
        replace,
    };
    check_presets(&rules, &formats).map_err(|(span, reason)| at(span, reason))?;
    Ok(rules)
}

// No embedded preset sets cubemap.style. Analysis, shader defaults and storage
// changes depend on a particular texture and are outside the preset chain.
fn preset_formats<'a>(
    chain: &'a [&'a presets::PresetFile],
    st: Subtype,
) -> impl Iterator<Item = Format> + 'a {
    let table = PresetRegistry::tables_of(chain, st)
        .filter_map(|t| t.patch.get("format"))
        .last();
    // A rule restricted by path, depth or source alpha can still match some texture.
    let overrides = chain
        .iter()
        .flat_map(|p| &p.rules)
        .filter(move |r| {
            r.subtype.is_none_or(|s| s == st)
                && (r.matcher.subtypes.is_empty() || r.matcher.subtypes.contains(&st))
        })
        .filter_map(|r| r.overrides.get("format"));
    table
        .into_iter()
        .chain(overrides)
        .map(|v| Format::deserialize(v).expect("checked built-in format"))
}

fn check_presets(
    rules: &TargetRules,
    formats: &Formats,
) -> Result<(), (std::ops::Range<usize>, String)> {
    let registry = presets::embedded();
    let chains: Vec<_> = registry
        .selectable()
        .iter()
        .map(|p| registry.chain(&p.id).expect("embedded preset chain"))
        .filter(|chain| {
            chain
                .iter()
                .rev()
                .find_map(|p| p.target)
                .is_none_or(|t| t == rules.base)
        })
        .collect();

    for st in Subtype::ALL {
        let pairs = allowed_encodings(st, rules.base);
        let legal = |f: Format| pairs.iter().any(|&(format, _)| format == f);
        if !rules.allow.iter().copied().any(legal) {
            continue; // No legal output makes this type unavailable (e.g. complex_grass).
        }
        for from in chains.iter().flat_map(|chain| preset_formats(chain, st)) {
            if rules.allow.contains(&from) {
                continue;
            }
            let name = st.id();
            let source = from.id();
            let check = |f: Format, alpha: bool| {
                let fits = |f| legal(f) && (!alpha || full_alpha(f));
                if fits(f) {
                    return Ok(());
                }
                let need = if alpha {
                    " Keep the full alpha channel."
                } else {
                    ""
                };
                let fix = if let Some(choice) = rules.allow.iter().copied().find(|&f| fits(f)) {
                    format!("Try {}.", choice.id())
                } else if let Some(choice) = Format::ALL
                    .into_iter()
                    .find(|&f| fits(f) && (!rules.legacy_only || has_legacy_header(f)))
                {
                    format!("Add {} to allow and use it here.", choice.id())
                } else {
                    format!("Enable dx10_header and add {source} to allow.")
                };
                let value = &formats.replace[source];
                let span = match value.get_ref() {
                    Replacement::One(_) => value.span(),
                    Replacement::Pair(pair) if alpha => pair.alpha.span(),
                    Replacement::Pair(pair) => pair.opaque.span(),
                };
                Err((
                    span,
                    format!("{} cannot replace {source} for {name}.{need} {fix}", f.id()),
                ))
            };
            match rules.replace.get(&from) {
                None => return Err((formats.allow.span(), format!(
                    "A built-in preset uses {source} for {name}. Set {source} under [formats.replace] to a format from allow."
                ))),
                Some(&Swap::One(f)) => check(f, full_alpha(from) && legal(from))?,
                Some(&Swap::ByAlpha { opaque, alpha }) => {
                    check(opaque, false)?;
                    check(alpha, true)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_case_twins_are_broken() {
        // Windows usually cannot create both spellings in one folder.
        let mut t = Targets::default();
        t.load_files(vec!["Trial.toml".into(), "trial.TOML".into()]);
        assert!(t.rules.is_empty());
        assert_eq!(t.broken.len(), 2);
        for e in t.broken {
            assert_eq!(e.line, None);
            assert!(e.reason.contains("Rename") && e.reason.contains("case"));
        }
    }
}
