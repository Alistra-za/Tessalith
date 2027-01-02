//! Strict, independent target files (Note XE). Only the caller knows the installation folder.

use crate::config::{Format, Subtype, Target};
use crate::presets;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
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
pub enum NewestFormat {
    Bc3,
    Bc5,
    Bc7,
    Bc6h,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Group {
    pub order: usize,
    pub id: Arc<str>,
    pub name: String,
    pub slots: Arc<[Slot]>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Slot {
    /// Empty means the bare file. Keep the declared spelling for export.
    pub suffix: String,
    pub st: Subtype,
    pub required: bool,
    pub recipe: Option<crate::pack::RecipeKind>,
}

impl Slot {
    pub fn ingredients(&self) -> impl Iterator<Item = &'static str> {
        self.st
            .definition()
            .into_iter()
            .flat_map(|d| d.from.iter().filter_map(Option::as_deref))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct TargetRules {
    pub id: TargetId,
    pub name: String,
    pub base: Target,
    pub newest_format: NewestFormat,
    pub groups: Vec<Arc<Group>>,
    pub extras: Arc<[Slot]>,
    pub(crate) endings: Vec<(String, crate::shader_groups::Matches)>,
    pub(crate) group_ids: BTreeMap<Arc<str>, usize>,
    // Window write guard. Even a comment-only edit belongs to a new review.
    source_hash: [u8; 32],
}

impl TargetRules {
    pub fn legacy_only(&self) -> bool {
        self.newest_format == NewestFormat::Bc3
    }

    pub fn allows(&self, format: Format) -> bool {
        use Format::*;
        match format {
            Bc1 | Bc3 | Rgba8 | Rgb8 | R8 => true,
            Bc4 | Bc5 | L16 | Rg8 => !self.legacy_only(),
            Bc7 => matches!(self.newest_format, NewestFormat::Bc7 | NewestFormat::Bc6h),
            Bc6hUf16 | Rgba16f => self.newest_format == NewestFormat::Bc6h,
        }
    }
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

/// One directory snapshot for all the plans of a command, including the comparison
/// with the old project on --save. The window takes a new snapshot per full plan.
#[derive(Debug, Default)]
pub struct CommandTargets {
    files: OnceLock<Targets>,
    pub(crate) window: bool,
    requested: OnceLock<TargetId>,
    pub(crate) type_problems: OnceLock<Vec<TargetProblem>>,
}

impl CommandTargets {
    pub fn type_problems(&self) -> &[TargetProblem] {
        self.type_problems.get().map_or(&[], Vec::as_slice)
    }

    /// A window needs the menu and file problems even for a built-in mode.
    pub fn window() -> Self {
        Self {
            window: true,
            ..Self::default()
        }
    }

    pub fn load(&self, dir: Option<&Path>) -> &Targets {
        self.files.get_or_init(|| Targets::load(dir))
    }

    pub fn loaded(&self) -> Option<&Targets> {
        self.files.get()
    }

    pub fn requested_custom(&self) -> Option<&TargetId> {
        self.requested.get()
    }

    pub(crate) fn choose(
        &self,
        id: &TargetId,
        dir: Option<&Path>,
    ) -> Result<Chosen, TargetProblem> {
        match id.builtin() {
            Some(base) => Ok(Chosen::Builtin(base)),
            None => {
                if self.window {
                    self.requested.get_or_init(|| id.clone());
                }
                self.load(dir).choose(id)
            }
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Targets {
    pub types: Arc<crate::type_file::Types>,
    /// A bad slot prevents a plan. Keep the dependency for the window even then.
    pub unresolved_slots: BTreeMap<String, std::collections::BTreeSet<TargetId>>,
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

#[derive(Debug, Clone)]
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

pub(crate) fn valid_ending(s: &str) -> bool {
    s.len() > 1 && s.starts_with('_') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub(crate) fn paths(dir: &Path) -> io::Result<Vec<PathBuf>> {
    match fs::read_dir(dir) {
        // read_dir follows a junction. Only a missing entry is an empty installation.
        Err(e)
            if e.kind() == io::ErrorKind::NotFound
                && fs::symlink_metadata(dir)
                    .is_err_and(|m| m.kind() == io::ErrorKind::NotFound) =>
        {
            Ok(Vec::new())
        }
        result => result.and_then(|entries| entries.map(|e| e.map(|entry| entry.path())).collect()),
    }
}

pub(crate) fn grouped(mut paths: Vec<PathBuf>) -> BTreeMap<String, Vec<(String, PathBuf)>> {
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
    groups
}

impl Targets {
    /// Read only direct .toml entries. A missing folder is an empty installation.
    pub fn load(folder: Option<&Path>) -> Self {
        let mut targets = Self {
            folder: folder.map(Path::to_owned),
            ..Self::default()
        };
        let Some(dir) = folder else { return targets };
        targets.types = Arc::new(crate::type_file::Types::load(&dir.with_file_name("types")));
        match paths(dir) {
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

    fn load_files(&mut self, paths: Vec<PathBuf>) {
        for (key, files) in grouped(paths) {
            let duplicate = files.len() > 1;
            for (id, file) in files {
                let result = if builtin(&key).is_some() {
                    Err((None, format!("Rename this file. {key} is built in.")))
                } else if duplicate {
                    Err((None, format!("Rename the files named {key}.toml so their names differ by more than case.")))
                } else if file.file_name().and_then(|s| s.to_str()).is_none() {
                    Err((None, "Rename this file using Unicode characters.".into()))
                } else {
                    read(&file, &id, self)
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

pub(crate) type Problem = (Option<usize>, String);

fn read(path: &Path, stem: &str, files: &mut Targets) -> Result<TargetRules, Problem> {
    let id = stem
        .parse()
        .map_err(|e| (None, format!("Rename this file. {e}")))?;
    parse(id, &read_document(path, "target")?, files)
}

pub(crate) fn read_document(path: &Path, kind: &str) -> Result<String, Problem> {
    use std::io::Read;
    const LIMIT: usize = 1024 * 1024;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take((LIMIT + 1) as u64).read_to_end(&mut bytes))
        .map_err(|e| (None, format!("Check that you can read this file ({e}).")))?;
    if bytes.len() > LIMIT {
        return Err((None, format!("Shorten this {kind} file to 1 MB or less.")));
    }
    String::from_utf8(bytes)
        .map_err(|_| (None, "Check the file encoding and save it as UTF-8.".into()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a target file")]
struct Document {
    schema_version: Spanned<i64>,
    name: Spanned<String>,
    based_on: Spanned<String>,
    newest_format: Spanned<String>,
    #[serde(default)]
    group: Vec<GroupFile>,
    #[serde(default)]
    extra: Vec<ExtraFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a [[group]] table")]
struct GroupFile {
    id: Spanned<String>,
    name: Spanned<String>,
    slots: Spanned<Vec<SlotFile>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a slot with suffix and type")]
struct SlotFile {
    suffix: Spanned<String>,
    #[serde(rename = "type")]
    st: Spanned<String>,
    #[serde(default)]
    required: bool,
}

#[derive(Deserialize)]
#[serde(
    deny_unknown_fields,
    expecting = "an [[extra]] table with suffix and type"
)]
struct ExtraFile {
    suffix: Spanned<String>,
    #[serde(rename = "type")]
    st: Spanned<String>,
}

pub(crate) fn line(text: &str, start: usize) -> usize {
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
        format!("Add {field} to this file.")
    } else if message.contains("expected a string") {
        "Use quoted text for name, based_on, newest_format, id, suffix and type.".into()
    } else if message.contains("expected a sequence") {
        "Start each extra with [[extra]] and each group with [[group]]. Put group slots in a list, slots = [{ ... }].".into()
    } else if message.contains("expected a boolean") {
        "Set required to true or false without quotes.".into()
    } else if message.contains("expected i64") {
        "Set schema_version = 1 without quotes.".into()
    } else {
        format!("Fix the TOML here. {message}")
    }
}

fn read_slot(
    source: &str,
    slot: SlotFile,
    rules: &TargetRules,
    types: &crate::type_file::Types,
) -> Result<Slot, Problem> {
    use crate::policy::{availability_with, Availability};
    let at = |span: std::ops::Range<usize>, why| (Some(line(source, span.start)), why);
    let suffix = slot.suffix.get_ref();
    let ty = slot.st.get_ref();
    let st = types.resolve(ty).map_err(|why| at(slot.st.span(), why))?;
    if availability_with(rules.base, st, Some(rules)) != Availability::Available {
        return Err(at(
            slot.st.span(),
            format!(
                "{} cannot use '{ty}'. Choose a type available in this mode.",
                rules.name
            ),
        ));
    }
    let recipe = st
        .definition()
        .filter(|d| d.from.iter().any(Option::is_some))
        .map(|_| crate::pack::RecipeKind::Group {
            suffix: suffix.strip_prefix('_').unwrap_or_default().into(),
            subtype: st,
        });
    Ok(Slot {
        recipe,
        suffix: slot.suffix.into_inner(),
        st,
        required: slot.required,
    })
}

fn read_extras(
    source: &str,
    extras: Vec<ExtraFile>,
    rules: &TargetRules,
    types: &crate::type_file::Types,
) -> Result<Arc<[Slot]>, Problem> {
    let mut used = BTreeMap::new();
    let mut result = Vec::with_capacity(extras.len());
    for extra in extras {
        let suffix = extra.suffix.get_ref();
        let at = |pos, why| (Some(line(source, pos)), why);
        let pos = extra.suffix.span().start;
        if !valid_ending(suffix) {
            return Err(at(pos,"Give the extra a suffix starting with _ followed by letters A-Z, a-z, digits or _.".into()));
        }
        if crate::shader_groups::builtin_ending(suffix) {
            return Err(at(
                pos,
                format!("A built-in map uses '{suffix}'. Choose another suffix for the extra."),
            ));
        }
        if used.insert(suffix.to_ascii_lowercase(), None).is_some() {
            return Err(at(pos,format!("Another extra already uses '{suffix}'. Choose another suffix. Case doesn't count.")));
        }
        let pos = extra.st.span().start;
        let slot = read_slot(
            source,
            SlotFile {
                suffix: extra.suffix,
                st: extra.st,
                required: false,
            },
            rules,
            types,
        )?;
        for from in slot.ingredients() {
            let ty = slot.st.id();
            if crate::shader_groups::builtin_ending(from) {
                return Err(at(pos,format!("A built-in map uses the from ending '{from}' in '{ty}'. Change that ending in {ty}.toml.")));
            }
            if used
                .insert(from.to_owned(), Some(result.len()))
                .is_some_and(|owner| owner != Some(result.len()))
            {
                return Err(at(pos,format!("An extra already uses the from ending '{from}' in '{ty}'. Change one ending or choose another type.")));
            }
        }
        result.push(slot);
    }
    Ok(result.into())
}

fn read_groups(
    source: &str,
    groups: Vec<GroupFile>,
    rules: &mut TargetRules,
    types: &crate::type_file::Types,
) -> Result<Vec<Arc<Group>>, Problem> {
    let at = |span: std::ops::Range<usize>, why| (Some(line(source, span.start)), why);
    let mut result = Vec::with_capacity(groups.len());
    for group in groups {
        let id = group.id.get_ref();
        let crate::shader::SetShader::Group(id) = id
            .parse()
            .map_err(|why: &str| at(group.id.span(), why.to_owned()))?
        else {
            return Err(at(
                group.id.span(),
                format!("A built-in shader uses '{id}'. Choose another group id."),
            ));
        };
        if rules.group_ids.insert(id.clone(), result.len()).is_some() {
            return Err(at(
                group.id.span(),
                format!("Another group uses '{id}'. Choose a different id."),
            ));
        }
        if group.name.get_ref().trim().is_empty() {
            return Err(at(
                group.name.span(),
                format!("Give group '{id}' a name to show in the window."),
            ));
        }
        let mut endings = BTreeMap::new();
        let mut slots = Vec::with_capacity(group.slots.get_ref().len());
        let span = group.slots.span();
        for slot in group.slots.into_inner() {
            let suffix = slot.suffix.get_ref();
            if !suffix.is_empty() && !valid_ending(suffix) {
                let why = "Use suffix = \"\" for the bare file, or put one or more letters A-Z, a-z, digits or _ after the first _.";
                return Err(at(slot.suffix.span(), why.into()));
            }
            if endings
                .insert(suffix.to_ascii_lowercase(), slot.suffix.span())
                .is_some()
            {
                let why = format!("Group '{id}' already uses suffix '{suffix}'. Choose a different ending. Case doesn't count.");
                return Err(at(slot.suffix.span(), why));
            }
            slots.push(read_slot(source, slot, rules, types)?);
        }
        for slot in &slots {
            for from in slot.ingredients() {
                if let Some(line) = endings.get(from) {
                    let ty = slot.st.id();
                    let why=format!("Group '{id}' uses '{from}' for a slot and a from ending in '{ty}'. Change one of the endings.");
                    return Err(at(line.clone(), why));
                }
            }
        }
        if !slots.iter().any(|s| s.required) {
            return Err(at(
                span,
                format!("Give group '{id}' at least one slot with required = true."),
            ));
        }
        result.push(Arc::new(Group {
            order: result.len(),
            id,
            name: group.name.into_inner(),
            slots: slots.into(),
        }));
    }
    Ok(result)
}

fn parse(id: TargetId, source: &str, files: &mut Targets) -> Result<TargetRules, Problem> {
    let types = &files.types;
    use sha2::{Digest, Sha256};
    let text = presets::without_bom(source);
    let raw: Document = toml::from_str(text).map_err(|e| {
        (
            Some(line(text, e.span().map_or(0, |s| s.start))),
            syntax(&e),
        )
    })?;
    let at = |span: std::ops::Range<usize>, reason| (Some(line(text, span.start)), reason);
    for name in raw
        .group
        .iter()
        .flat_map(|g| g.slots.get_ref())
        .map(|s| s.st.get_ref())
        .chain(raw.extra.iter().map(|s| s.st.get_ref()))
    {
        if types.lookup(name).is_none() {
            files
                .unresolved_slots
                .entry(name.clone())
                .or_default()
                .insert(id.clone());
        }
    }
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
            "Give name some text to show in reports.".into(),
        ));
    }
    let base = builtin(&fold(raw.based_on.get_ref())).ok_or_else(|| {
        at(
            raw.based_on.span(),
            "Set based_on to \"cs\" or \"vanilla\".".into(),
        )
    })?;
    let newest_format = match raw.newest_format.get_ref().as_str() {
        "bc3" if base == Target::Cs => return Err(at(
            raw.newest_format.span(),
            "Use bc5, bc7 or bc6h for cs. PBR colour needs an sRGB tag, which requires a DX10 header."
                .into(),
        )),
        "bc3" => NewestFormat::Bc3,
        "bc5" => NewestFormat::Bc5,
        "bc7" => NewestFormat::Bc7,
        "bc6h" => NewestFormat::Bc6h,
        _ => {
            return Err(at(
                raw.newest_format.span(),
                "Set newest_format to \"bc3\", \"bc5\", \"bc7\" or \"bc6h\".".into(),
            ))
        }
    };
    let mut rules = TargetRules {
        id,
        name: raw.name.into_inner(),
        base,
        newest_format,
        groups: Vec::new(),
        extras: Arc::default(),
        group_ids: BTreeMap::new(),
        endings: Default::default(),
        source_hash: Sha256::digest(source).into(),
    };
    rules.groups = read_groups(text, raw.group, &mut rules, types)?;
    rules.extras = read_extras(text, raw.extra, &rules, types)?;
    rules.index_groups();
    Ok(rules)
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
    fn target_files_stop_at_one_mib() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Trial.toml");
        let mut text = include_str!("../../../targets/classic-skyrim.toml").to_owned();
        text.push_str("\n#");
        text.push_str(&"x".repeat(1024 * 1024 - text.len()));
        fs::write(&path, &text).unwrap();
        assert!(read(&path, "Trial", &mut Default::default()).is_ok());
        text.push('x');
        fs::write(&path, &text).unwrap();
        let e = read(&path, "Trial", &mut Default::default()).unwrap_err();
        assert!(e.1.contains("1 MB"), "{e:?}");
    }

    #[test]
    fn both_type_case_twins_are_broken() {
        let mut types = crate::type_file::Types::default();
        types.load_files(vec!["Map.toml".into(), "map.toml".into()]);
        assert_eq!(types.broken.len(), 2);
        assert!(types.broken.iter().all(|e| e.reason.contains("case")));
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
