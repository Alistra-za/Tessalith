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
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(transparent)]
#[schemars(transparent)]
pub struct TargetId(#[serde(deserialize_with = "read_id")] String);

// Preserve the text that will be saved, including the case of built-in names.
impl PartialEq for TargetId {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for TargetId {}
impl PartialOrd for TargetId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for TargetId {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}
impl std::hash::Hash for TargetId {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

fn fold(name: &str) -> String {
    name.to_lowercase()
}

fn builtin(key: &str) -> Option<Target> {
    match key {
        "cs" => Some(Target::Cs),
        "vanilla" => Some(Target::Vanilla),
        _ => None,
    }
}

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

impl From<Target> for TargetId {
    fn from(base: Target) -> Self {
        Self(
            match base {
                Target::Cs => "cs",
                Target::Vanilla => "vanilla",
            }
            .into(),
        )
    }
}

impl TargetId {
    /// Built-in names never need a directory listing.
    pub fn resolve(&self, folder: Option<&Path>) -> Result<Chosen, TargetProblem> {
        if let Some(base) = self.builtin() {
            return Ok(Chosen::Builtin(base));
        }
        Targets::load(folder).choose(self)
    }

    pub fn builtin(&self) -> Option<Target> {
        builtin(&self.key())
    }

    pub(crate) fn key(&self) -> String {
        fold(self.as_str())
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chosen {
    Builtin(Target),
    Custom(Arc<TargetRules>),
}

impl Chosen {
    pub fn base(&self) -> Target {
        match self {
            Self::Builtin(t) => *t,
            Self::Custom(r) => r.base,
        }
    }
    pub fn id(&self) -> TargetId {
        match self {
            Self::Builtin(t) => (*t).into(),
            Self::Custom(r) => r.id.clone(),
        }
    }
    pub fn rules(&self) -> Option<&TargetRules> {
        match self {
            Self::Builtin(_) => None,
            Self::Custom(r) => Some(r),
        }
    }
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
            // read_dir follows a junction. Only a missing entry is an empty installation.
            Err(e)
                if e.kind() == io::ErrorKind::NotFound
                    && fs::symlink_metadata(dir)
                        .is_err_and(|m| m.kind() == io::ErrorKind::NotFound) =>
            {
                return targets
            }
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
            groups.entry(fold(&id)).or_default().push((id, path));
        }
        for (key, files) in groups {
            let duplicate = files.len() > 1;
            for (id, file) in files {
                let result = if builtin(&key).is_some() {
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
        let key = id.key();
        if let Some(e) = self
            .broken
            .iter()
            .find(|e| fold(&e.id) == key || self.folder.as_ref() == Some(&e.file))
        {
            return Err(TargetProblem::Broken(e.clone()));
        }
        let names = ["cs", "vanilla"]
            .into_iter()
            .chain(self.rules.keys().map(TargetId::as_str))
            .collect::<Vec<_>>()
            .join(", ");
        let name = format!("{}.toml", id.as_str());
        Err(TargetProblem::Missing(BrokenTarget {
            file: self
                .folder
                .as_deref()
                .unwrap_or(Path::new("targets"))
                .join(&name),
            id: id.0.clone(),
            line: None,
            reason: format!(
                "Install {name} in the targets folder or choose one of these targets: {names}."
            ),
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
    parse(id, presets::without_bom(&text))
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
    let base = builtin(&fold(raw.based_on.get_ref())).ok_or_else(|| {
        at(
            raw.based_on.span(),
            "Set based_on to \"cs\" or \"vanilla\".".into(),
        )
    })?;
    let legacy_only = !raw.dx10_header.get_ref();
    if legacy_only && base == Target::Cs {
        return Err(at(raw.dx10_header.span(), "Set dx10_header = true for cs because PBR colour needs an sRGB tag, or set based_on = \"vanilla\".".into()));
    }
    let formats = raw.formats;
    let allow_span = formats.allow.span();
    let mut allow = BTreeSet::new();
    for item in formats.allow.get_ref() {
        let format = format_name(item.get_ref()).map_err(|e| at(item.span(), e))?;
        if legacy_only && format.is_hdr() {
            return Err(at(item.span(), format!(
                "Remove {} from allow and keep a vanilla format such as rgba8. HDR needs both based_on = \"cs\" and dx10_header = true.", format.id()
            )));
        }
        if legacy_only && !has_legacy_header(format) {
            return Err(at(item.span(), format!("Remove {} from allow or set dx10_header = true. This format needs a DX10 header.", format.id())));
        }
        allow.insert(format);
    }
    if allow.is_empty() {
        return Err(at(allow_span, "Add at least one format to allow.".into()));
    }
    let mut replace = BTreeMap::new();
    let mut bad_alpha = None;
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
                    bad_alpha.get_or_insert(&pair.alpha);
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
    // A used pair can require a single replacement instead (gray). Check unused pairs last.
    check_presets(&rules, &formats).map_err(|(span, reason)| at(span, reason))?;
    if let Some(alpha) = bad_alpha {
        return Err(at(
            alpha.span(),
            format!(
                "Replace {} in alpha with a format that stores full alpha.",
                alpha.get_ref()
            ),
        ));
    }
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

    // One replacement applies to every preset and type that asks for the source.
    // A repair for the first failure must work for the others too.
    let mut types = Vec::new();
    for st in Subtype::ALL {
        let legal: BTreeSet<_> = allowed_encodings(st, rules.base)
            .into_iter()
            .map(|(f, _)| f)
            .collect();
        if rules.allow.is_disjoint(&legal) {
            continue; // No legal output makes this type unavailable (e.g. complex_grass).
        }
        let sources: Vec<_> = chains
            .iter()
            .flat_map(|chain| preset_formats(chain, st))
            .collect();
        types.push((st, legal, sources));
    }
    if types.is_empty() {
        let first = &formats.allow.get_ref()[0]; // Empty lists are refused before the preset check.
        let base = match rules.base {
            Target::Cs => "cs",
            Target::Vanilla => "vanilla",
        };
        return Err((first.span(), format!(
            "No texture type can use {} or any other format listed in allow under {base}. Change allow to include formats supported by {base}.",
            first.get_ref()
        )));
    }

    let repair = |from: Format| {
        let fits = |f: &Format| {
            types
                .iter()
                .filter(|(_, _, sources)| sources.contains(&from))
                .all(|(_, legal, _)| {
                    legal.contains(f)
                        && (!full_alpha(from) || !legal.contains(&from) || full_alpha(*f))
                })
        };
        let source = from.id();
        // A legal encoding may still discard colour or a second data channel.
        use Format::*;
        let order: &[Format] = match from {
            Bc1 => &[Bc1, Bc7, Rgba8, Rgb8, Bc3],
            Bc4 => &[Bc4, R8, L16, Bc7, Rgba8, Bc5, Bc3, Rgb8, Bc1],
            Bc5 => &[Bc5, Rg8, Bc7, Rgba8, Rgb8, Bc3, Bc1],
            Bc6hUf16 => &[Bc6hUf16, Rgba16f, Bc7, Rgba8, Bc3, Rgb8, Bc1],
            Bc7 => &[Bc7, Bc3, Rgba8],
            _ => std::slice::from_ref(&from),
        };
        let Some(choice) = order
            .iter()
            .copied()
            .filter(|&f| !rules.legacy_only || has_legacy_header(f))
            .filter(fits)
            .min_by_key(|f| !rules.allow.contains(f))
        else {
            return format!("Check which types use {source} and change allow to support them.");
        };
        if choice == from {
            return format!("Add {source} to allow instead of replacing it.");
        }
        let edit = format!("{source} = \"{}\"", choice.id());
        if rules.allow.contains(&choice) {
            format!("Use {edit} under [formats.replace].")
        } else {
            format!(
                "Add {} to allow and use {edit} under [formats.replace].",
                choice.id()
            )
        }
    };
    for (st, legal, sources) in &types {
        for &from in sources {
            if rules.allow.contains(&from) {
                continue;
            }
            let name = st.id();
            let source = from.id();
            let needs_alpha = full_alpha(from) && legal.contains(&from);
            let check = |f: Format, alpha: bool| {
                if legal.contains(&f) && (!alpha || full_alpha(f)) {
                    return Ok(());
                }
                let need = if alpha && needs_alpha && !full_alpha(f) {
                    " Keep the full alpha channel."
                } else {
                    ""
                };
                let fix = repair(from);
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
                None => {
                    return Err((
                        formats.allow.span(),
                        format!(
                            "A built-in preset uses {source} for {name}. {}",
                            repair(from)
                        ),
                    ))
                }
                Some(&Swap::One(f)) => check(f, needs_alpha)?,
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
    fn only_the_leading_bom_is_removed_before_toml_and_line_counting() {
        let body = "name = 'A\u{feff}B'\r\n";
        assert_eq!(presets::without_bom(&format!("\u{feff}{body}")), body);
        assert_eq!(presets::without_bom(body), body);
    }

    #[test]
    fn both_case_twins_are_broken() {
        // Windows usually cannot create both spellings in one folder.
        let mut t = Targets::default();
        t.load_files(vec!["Trial.toml".into(), "trial.TOML".into()]);
        assert!(t.rules.is_empty());
        assert_eq!(t.broken.len(), 2);
        assert!(matches!(
            t.choose(&"TRIAL".parse().unwrap()),
            Err(TargetProblem::Broken(e)) if e.reason.contains("case")
        ));
        for e in t.broken {
            assert_eq!(e.line, None);
            assert!(e.reason.contains("Rename") && e.reason.contains("case"));
        }
    }
}
