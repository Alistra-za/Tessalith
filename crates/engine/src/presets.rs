//! Presets (spec §3.5): versioned bundles of profile defaults plus ordered rules, with single inheritance.
use crate::codes::{Code, Warning};
use crate::config::*;
use crate::config_clean::{
    clean_retired, judge, name_json_mips, name_lists, typed_config, typed_preset, ChoiceId, Origin,
    Skipped,
};
use crate::group::SUFFIXES;
use crate::overrides::{Scope, SetOverride};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

pub const SCHEMA_VERSION: u32 = 1;
pub const BASE_ID: &str = "sdc-base";
pub const DEFAULT_PRESET: &str = "cs-quality";
/// [`PresetRegistry::source`] of an embedded preset.
pub const SOURCE_BUILTIN: &str = "builtin";
/// [`PresetRegistry::source`] of a preset added as text ([`PresetRegistry::add_toml`]).
pub const SOURCE_INLINE: &str = "inline";

pub fn default_preset_for(t: Target) -> &'static str {
    match t {
        Target::Cs => "cs-quality",
        Target::Vanilla => "vanilla-quality",
    }
}

/// `%APPDATA%\sdc\config.toml`, the user config the CLI and the GUI share; `None` when APPDATA is unset.
pub fn user_config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("sdc").join("config.toml"))
}

/// `%APPDATA%\sdc\presets`, the user presets folder (M6 Track D spec §3); `None` when APPDATA is unset.
pub fn user_presets_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("sdc").join("presets"))
}

const BUILTIN: [&str; 8] = [
    include_str!("../../../presets/sdc-base.toml"),
    include_str!("../../../presets/cs-quality.toml"),
    include_str!("../../../presets/vanilla-quality.toml"),
    include_str!("../../../presets/cs-compact.toml"),
    include_str!("../../../presets/cs-standard.toml"),
    include_str!("../../../presets/cs-max.toml"),
    include_str!("../../../presets/vanilla-compact.toml"),
    include_str!("../../../presets/fast-preview.toml"),
];

#[derive(Debug, Clone, thiserror::Error, PartialEq)]
pub enum PresetError {
    #[error("preset parse error: {0}")]
    Parse(String),
    #[error("unknown preset '{0}'")]
    Unknown(String),
    /// [`Self::Unknown`] for an id whose file is there but couldn't be loaded.
    #[error("preset '{id}' was skipped: {}: {reason}", file.display())]
    Refused {
        id: String,
        file: PathBuf,
        reason: String,
    },
    #[error("preset inheritance cycle at '{0}'")]
    Cycle(String),
    #[error("preset schema_version {0} is newer than this sdc supports ({SCHEMA_VERSION})")]
    NewerSchema(u32),
    /// Spec §5 (`ConfigError::NewerSchema`, Note T9): a config file of a newer schema; names the file.
    #[error(
        "{0}: config schema_version {1} is newer than this sdc supports ({cur})",
        cur = crate::migrate::CONFIG_SCHEMA
    )]
    NewerConfigSchema(String, u32),
    #[error("invalid profile: {0}")]
    Invalid(String),
    /// A configuration the registry or the config loader refuses (an invalid or conflicting suffix alias, spec §3.7,
    /// a user preset under the reserved id `sdc-base`, or one table setting `alpha.exact_opaque` and
    /// `encoder.channel_guard.a` to different values, Note LR); the message starts `CFG-INVALID:`. Or a table that only a
    /// project may hold, found in the user config (`config_clean::judge`).
    #[error("{0}")]
    Alias(String),
    /// Presets that aren't loaded without the user's choice (Note PV): for each choice the file and the rest of its line.
    #[error("{}", .0.iter().map(|(file, ask)| format!("{file}{ask}")).collect::<Vec<_>>().join("\n"))]
    NeedsChoice(Vec<(String, String)>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlphaContent {
    None,
    Constant255,
    Varying,
}

/// A rule's `match.source_alpha` (Note NC8): the source's own alpha, never mesh evidence or a resolved policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceAlpha {
    // No alpha channel.
    Absent,
    // An alpha channel at exactly 255 on every texel, none of them non-finite.
    Opaque,
    // No alpha channel, or one analysis classes as constant 255 (near-opaque and stray specks included).
    NotVarying,
}

impl SourceAlpha {
    /// Whether a source with `info` and `analysis` has this alpha. A few field compares, no allocation: it runs per
    /// file and rule on every plan.
    pub fn matches(
        self,
        info: &crate::image::SourceInfo,
        analysis: &crate::analyse::Analysis,
    ) -> bool {
        let a = &analysis.channels[3];
        match self {
            SourceAlpha::Absent => !info.has_alpha,
            // Analysis skips a non-finite sample, and preprocessing writes a kept NaN as 0, so one is never opaque.
            SourceAlpha::Opaque => {
                info.has_alpha && analysis.nonfinite[3] == 0 && a.min == 1.0 && a.max == 1.0
            }
            SourceAlpha::NotVarying => {
                !info.has_alpha || analysis.alpha == AlphaContent::Constant255
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleMatch {
    /// Glob over the game-relative path (lower case, '/'), e.g. "**/armor/**/*_n.png".
    #[serde(default)]
    pub glob: Option<String>,
    /// Recognised suffix without underscore, e.g. "n", "rmaos"; "" = no suffix.
    #[serde(default)]
    pub suffix: Option<String>,
    /// The file's texture set contains a member with this suffix.
    #[serde(default)]
    pub set_has: Option<String>,
    /// The source's alpha content; `none` also matches varying alpha that mesh evidence decided to remove (M6 Track E,
    /// owner O1).
    #[serde(default)]
    pub alpha: Option<AlphaContent>,
    /// The source's own alpha (Note NC8): unlike `alpha`, mesh evidence and a `remove` policy never change it.
    /// Never matched on a packed map before its image is assembled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_alpha: Option<SourceAlpha>,
    /// The source has at least this many bits per channel (Note NC9); a float source counts as its own (16 or 32).
    /// A packed or derived output counts its deepest source. Never matched on a packed map before its image is
    /// assembled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_bit_depth: Option<u8>,
    /// A preset can compare BC6H and BC7 on a sample of a 16-bit or deeper colour source.
    /// True selects BC6H for lower RGB error in sRGB or values above 1. A tie selects BC7.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bc6h_closer: Option<bool>,
    /// M6 Track D (DECISIONS Note T2): the sub-type being resolved is one of these; empty = any. Matched only when the
    /// profile is layered, so a rule that names sub-types here never decides a sub-type.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtypes: Vec<Subtype>,
    /// `glob` reads the path in the game only, never the input-relative one. Set for the built-in base's rules, so a
    /// mod folder named `Sky` above `textures` takes no mips away (Note SD1).
    #[serde(skip)]
    pub game_path_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    #[serde(rename = "match")]
    pub matcher: RuleMatch,
    #[serde(default)]
    pub subtype: Option<Subtype>,
    #[serde(default)]
    #[schemars(schema_with = "crate::schemas::rule_overrides_schema")]
    pub overrides: Value,
    /// The rule's number in its file, when the rules before it are not all here (`config_clean`); `None` = its position.
    #[serde(skip)]
    #[schemars(skip)]
    pub at: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PresetFile {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub target: Option<Target>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    #[schemars(schema_with = "crate::schemas::preset_defaults_schema")]
    pub defaults: Value,
    /// Settings for every type of a category, over all `[defaults]` and under all `[subtypes]` (Note RC): `color` (HDR
    /// skies and cubemaps too), `normal`, `data` (grey and packed maps).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schemars(schema_with = "crate::schemas::categories_schema")]
    pub categories: BTreeMap<PresetCategory, Value>,
    #[serde(default)]
    #[schemars(schema_with = "crate::schemas::subtypes_schema")]
    pub subtypes: BTreeMap<Subtype, Value>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// Exact suffix aliases (spec §3.7, DECISIONS Note G): `alias = "canonical"`, e.g. `rmaosultrahigh = "rmaos"`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub suffix_aliases: BTreeMap<String, String>,
}

impl PresetFile {
    /// The strict reading of a user's preset, which one unusable setting refuses. `label` names the file in errors.
    pub fn from_table(raw: toml::Table, label: &str) -> Result<PresetFile, PresetError> {
        Self::checked(raw, label, false)
    }

    /// The checks of `migrate`, then deserialised. `is_root` as in `migrate_preset`.
    fn checked(
        mut raw: toml::Table,
        label: &str,
        is_root: bool,
    ) -> Result<PresetFile, PresetError> {
        name_lists(&mut raw);
        let checked = crate::migrate::migrate_preset(toml::Value::Table(raw), is_root).map_err(
            |e| match e {
                crate::migrate::MigrateError::Newer { found, .. } => {
                    PresetError::NewerSchema(found)
                }
                e => PresetError::Parse(format!("{label}: {e}")),
            },
        )?;
        let mut p: PresetFile = checked
            .try_into()
            .map_err(|e: toml::de::Error| PresetError::Parse(e.to_string()))?;
        alias_tables(
            &format!("preset '{}' ({label})", p.id),
            &mut p.defaults,
            &mut p.categories,
            &mut p.subtypes,
            p.rules.iter_mut().map(|r| &mut r.overrides),
        )?;
        Ok(p)
    }
}

/// User config (%APPDATA%\sdc\config.toml) and project config (sdc.toml / --config).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
    /// Schema of this file (spec §5); absent = 1. Not written back when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub schema_version: Option<u32>,
    #[serde(default)]
    pub preset: Option<String>,
    /// Target id. Use cs, vanilla or an installed target file name without .toml.
    #[serde(default)]
    pub target: Option<crate::target_file::TargetId>,
    #[schemars(schema_with = "crate::schemas::defaults_schema")]
    #[serde(default)]
    pub defaults: Value,
    #[schemars(schema_with = "crate::schemas::subtypes_schema")]
    #[serde(default)]
    pub subtypes: BTreeMap<Subtype, Value>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// Per-file edits (DECISIONS N2): key relative to the folder holding this `sdc.toml` → partial profile, plus
    /// `allow = [codes]`. Only a project config may hold it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schemars(schema_with = "crate::schemas::files_table_schema")]
    pub files: BTreeMap<String, Value>,
    /// Input aliases (M6 Track F3b): key relative to the folder holding this `sdc.toml` → the path the file is read
    /// as. Only a project config may hold it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, ReadAs>,
    /// Also export as Vanilla / CM (Track A). Only a project config may hold it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export: Option<ExportConfig>,
}

/// A folder `[export] also` writes besides the PBR export (C3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AlsoTarget {
    Vanilla,
    Cm,
}

/// `[export.names]`: the three output folder names; absent = `<project> PBR / Vanilla / CM` (TA10).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct FolderNames {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pbr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vanilla: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cm: Option<String>,
}

/// The `[export]` table of a project `sdc.toml` (Track A, C3, C4, C2): "also export" as Vanilla and/or CM.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ExportConfig {
    /// Folders to write besides the PBR export. Empty = a plain export.
    pub also: Vec<AlsoTarget>,
    /// Set ids (as `--set set:<id>` uses) left out of Vanilla and CM (C2).
    pub skip: Vec<String>,
    pub names: FolderNames,
    /// The recipe settings (C4).
    pub legacy: crate::derive::recipe::LegacyParams,
}

pub(crate) fn plain_name(v: &str) -> bool {
    !v.is_empty()
        && !v.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !v.chars().any(char::is_control)
        && !v.ends_with(['.', ' '])
}

/// Windows reserves these device names with any extension.
pub(crate) fn device_name(v: &str) -> bool {
    let stem = v.split('.').next().unwrap_or_default().trim_end();
    ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|r| stem.eq_ignore_ascii_case(r))
        || (stem.len() == 4
            && stem
                .get(..3)
                .is_some_and(|p| p.eq_ignore_ascii_case("COM") || p.eq_ignore_ascii_case("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

impl ExportConfig {
    /// Every value in range and [`Self::check_names`]. Run by `run_also`, not by planning.
    pub fn check(&self) -> Result<(), String> {
        self.legacy.check()?;
        self.check_names()
    }

    /// The three folder names are usable and distinct.
    pub fn check_names(&self) -> Result<(), String> {
        let n = &self.names;
        for (key, v) in [("pbr", &n.pbr), ("vanilla", &n.vanilla), ("cm", &n.cm)] {
            let Some(v) = v else { continue };
            if !plain_name(v) {
                return Err(format!(
                    "export.names.{key} = {v:?}: must be a folder name (not empty, none of / \\ : * ? \" < > |, not ending in a dot or space)"
                ));
            }
            if device_name(v) {
                return Err(format!(
                    "export.names.{key} = {v:?}: a name Windows reserves for a device"
                ));
            }
        }
        let names = self.folder_names("").map(|s| s.to_lowercase());
        if names[0] == names[1] || names[0] == names[2] || names[1] == names[2] {
            return Err("export.names: two of the three folders would have the same name".into());
        }
        Ok(())
    }

    /// The PBR, Vanilla and CM folder names for `project`.
    pub fn folder_names(&self, project: &str) -> [String; 3] {
        let n = &self.names;
        [
            n.pbr.clone().unwrap_or_else(|| format!("{project} PBR")),
            n.vanilla
                .clone()
                .unwrap_or_else(|| format!("{project} Vanilla")),
            n.cm.clone().unwrap_or_else(|| format!("{project} CM")),
        ]
    }
}

/// One `[inputs."<real path>"]` entry: the file is grouped, named and written as if it were at `as`. The file on
/// disk is never touched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadAs {
    /// The path the file is read as, relative to the folder holding `sdc.toml` (same extension as the file; it may
    /// be left out).
    #[serde(rename = "as")]
    pub path: String,
}

/// What `ConfigFile::file_entries` returns: the `[files]` overrides and the per-file `allow` codes by key.
pub type FileEntries = (Vec<SetOverride>, BTreeMap<String, BTreeSet<Code>>);

pub(crate) fn check_target(table: &toml::Table) -> Result<(), String> {
    if let Some(value) = table.get("target") {
        let id = value
            .as_str()
            .ok_or("Set target to a quoted name such as \"cs\" or \"vanilla\".")?;
        id.parse::<crate::target_file::TargetId>()
            .map_err(|why| format!("Invalid target. {why}"))?;
    }
    Ok(())
}

/// Locate the target only on an error. TOML spans count bytes after the optional BOM.
pub(crate) fn target_location(text: &str, file: &str) -> String {
    #[derive(Deserialize)]
    struct At {
        target: toml::Spanned<toml::Value>,
    }
    let text = without_bom(text);
    match toml::from_str::<At>(text) {
        Ok(at) => format!(
            "{file}:{}",
            1 + text[..at.target.span().start]
                .bytes()
                .filter(|&b| b == b'\n')
                .count()
        ),
        Err(_) => file.into(),
    }
}

/// With no named target the nearest preset wins, then the built-in cs default.
pub fn preset_target(chain: &[&PresetFile]) -> (Target, Provenance) {
    for p in chain.iter().rev() {
        if let Some(target) = p.target {
            let from = if p.id == BASE_ID {
                Provenance::Builtin
            } else {
                Provenance::Preset(p.id.clone())
            };
            return (target, from);
        }
    }
    (Target::Cs, Provenance::Builtin)
}

pub(crate) const PRESET_COMPARISON: &str =
    "bc6h_closer is only available in preset rules. Move this rule to a preset.";

impl ConfigFile {
    /// The strict reading: one setting that can't be used refuses the file.
    pub fn load(path: &Path) -> Result<ConfigFile, PresetError> {
        Self::parse(&config_text(path)?, &path.display().to_string())
    }

    /// A config file's text (`origin` names it in errors), BOM stripped. Strict, as [`Self::load`] is.
    pub fn parse(text: &str, origin: &str) -> Result<ConfigFile, PresetError> {
        let table = config_table(text, origin)?;
        if let Err(reason) = check_target(&table) {
            return Err(PresetError::Parse(format!(
                "{}: {reason}",
                target_location(text, origin)
            )));
        }
        Self::from_table(table, origin)
    }

    /// The text of the config file `file` as [`Self::parse`] and `config_clean::judge` take it. A file they refuse is read
    /// without the settings that can't be used, and those are listed (Note PV). The error is the refusal of a file that
    /// can't be used even so.
    pub fn read(
        text: &str,
        file: &str,
        origin: Origin,
    ) -> Result<(ConfigFile, Vec<Skipped>), PresetError> {
        Self::read_judged(text, file, origin, |c| judge(&c, origin).map(|()| c))
    }

    /// [`Self::read`] with `judged` in place of `judge`, for a caller that keeps what it judged before.
    pub fn read_judged(
        text: &str,
        file: &str,
        origin: Origin,
        judged: impl Fn(ConfigFile) -> Result<ConfigFile, PresetError>,
    ) -> Result<(ConfigFile, Vec<Skipped>), PresetError> {
        match Self::parse(text, file).and_then(&judged) {
            Ok(c) => Ok((c, vec![])),
            Err(refusal) => typed_config(config_table(text, file)?, origin, file)
                .and_then(|(c, skipped)| Ok((judged(c)?, skipped)))
                .map_err(|_| refusal),
        }
    }

    /// The checks of `migrate`, then deserialised.
    pub(crate) fn from_table(
        mut raw: toml::Table,
        origin: &str,
    ) -> Result<ConfigFile, PresetError> {
        name_lists(&mut raw);
        let bad = |m: String| PresetError::Parse(format!("{origin}: {m}"));
        let checked =
            crate::migrate::migrate_config(toml::Value::Table(raw)).map_err(|e| match e {
                crate::migrate::MigrateError::Newer { found, .. } => {
                    PresetError::NewerConfigSchema(origin.to_string(), found)
                }
                e => bad(e.to_string()),
            })?;
        let mut c: ConfigFile = checked
            .try_into()
            .map_err(|e: toml::de::Error| bad(e.to_string()))?;
        if let Some(i) = c.rules.iter().position(|r| r.matcher.bc6h_closer.is_some()) {
            return Err(bad(format!(
                "rules[{i}].match.bc6h_closer: {PRESET_COMPARISON}"
            )));
        }
        // `[files]` entries are rewritten by `file_entry`, which the fast re-plan calls too.
        alias_tables(
            origin,
            &mut c.defaults,
            &mut BTreeMap::new(),
            &mut c.subtypes,
            c.rules.iter_mut().map(|r| &mut r.overrides),
        )?;
        Ok(c)
    }

    /// The `[files]` table as `Scope::Path` overrides (key order, then leaf order) and per-file `allow` codes.
    pub fn file_entries(&self) -> Result<FileEntries, PresetError> {
        let mut overrides = vec![];
        let mut allow = BTreeMap::new();
        for (key, entry) in &self.files {
            let (ovs, codes) = file_entry(key, entry)?;
            overrides.extend(ovs);
            if let Some(codes) = codes {
                allow.insert(key.clone(), codes);
            }
        }
        Ok((overrides, allow))
    }
}

pub(crate) fn config_text(path: &Path) -> Result<String, PresetError> {
    std::fs::read_to_string(path)
        .map_err(|e| PresetError::Parse(format!("{}: {e}", path.display())))
}

pub(crate) fn without_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// A config file's text as TOML, BOM stripped. `origin` names it in the error.
pub(crate) fn config_table(text: &str, origin: &str) -> Result<toml::Table, PresetError> {
    toml::from_str(without_bom(text)).map_err(|e| PresetError::Parse(format!("{origin}: {e}")))
}

/// A skip reason without the `preset parse error: ` lead-in of `PresetError::Parse` and the `<file>: ` that `add_file`
/// and `insert_toml` put in front of it (Note NU3). Text with neither (an io error, an alias clash) comes back whole.
fn bare_reason<'a>(file: &str, reason: &'a str) -> &'a str {
    let mut r = reason
        .strip_prefix("preset parse error: ")
        .unwrap_or(reason);
    let lead = format!("{file}: ");
    while let Some(rest) = r.strip_prefix(lead.as_str()) {
        r = rest;
    }
    r
}

/// `encoder.channel_guard.a` moved to `alpha.exact_opaque` in a file's `[defaults]`, each `[categories]` and
/// `[subtypes]` table and each rule's overrides (`overrides::alias_channel_guard_a`; Note LR, LR8), once at load. `at`
/// names the file in the error.
fn alias_tables<'a>(
    at: &str,
    defaults: &mut Value,
    categories: &mut BTreeMap<PresetCategory, Value>,
    subtypes: &mut BTreeMap<Subtype, Value>,
    rules: impl Iterator<Item = &'a mut Value>,
) -> Result<(), PresetError> {
    let refuse =
        |table: &str, m: String| PresetError::Alias(format!("CFG-INVALID: {at} {table}: {m}"));
    crate::overrides::alias_channel_guard_a(defaults).map_err(|m| refuse("[defaults]", m))?;
    for (c, v) in categories {
        crate::overrides::alias_channel_guard_a(v)
            .map_err(|m| refuse(&format!("[categories.{}]", c.id()), m))?;
    }
    for (st, v) in subtypes {
        crate::overrides::alias_channel_guard_a(v)
            .map_err(|m| refuse(&format!("[subtypes.{}]", st.id()), m))?;
    }
    for (i, v) in rules.enumerate() {
        crate::overrides::alias_channel_guard_a(v)
            .map_err(|m| refuse(&format!("rules[{i}].overrides"), m))?;
    }
    Ok(())
}

pub(crate) const NON_FINITE: &str = "not a finite number (inf, -inf and nan are refused)";

/// A setting written as `"alpha.policy" = ...`.
fn quoted_key(field: &str) -> String {
    format!("'{field}' is written as one quoted key; use a nested table or an unquoted dotted key")
}

/// One `[files]` entry as `Scope::Path` overrides (leaf order) and its `allow` codes, if it lists any.
pub(crate) fn file_entry(
    key: &str,
    entry: &Value,
) -> Result<(Vec<SetOverride>, Option<BTreeSet<Code>>), PresetError> {
    let bad = |m: String| PresetError::Parse(format!("[files.\"{key}\"]: {m}"));
    let mut overrides = vec![];
    let mut allow = None;
    let mut entry = entry.clone();
    crate::overrides::alias_channel_guard_a(&mut entry)
        .map_err(|m| PresetError::Alias(format!("CFG-INVALID: [files.\"{key}\"]: {m}")))?;
    let obj = entry
        .as_object_mut()
        .ok_or_else(|| bad("expected a table".into()))?;
    // A re-plan gives the entry as the document has it.
    if let Some(mips) = obj.get_mut("mips") {
        name_json_mips(mips);
    }
    if let Some(a) = obj.remove("allow") {
        let list = a
            .as_array()
            .ok_or_else(|| bad("allow must be a list of codes".into()))?;
        let mut codes = BTreeSet::new();
        for c in list {
            let s = c
                .as_str()
                .ok_or_else(|| bad(format!("allow codes must be strings, found {c}")))?;
            codes.insert(Code::parse(s).ok_or_else(|| bad(format!("unknown code '{s}'")))?);
        }
        allow = Some(codes);
    }
    // `leaf_paths` skips nulls, which only a non-finite number makes (audit #8, Note BC).
    if crate::overrides::non_finite(&entry) {
        return Err(bad(NON_FINITE.into()));
    }
    let mut paths = vec![];
    leaf_paths(&entry, "", &mut paths);
    for field in paths {
        if !crate::overrides::FIELD_PATHS.contains(&field.as_str()) {
            return Err(bad(format!("unknown field '{field}'")));
        }
        // No such path means the key itself held a dot (`"alpha.policy" = ...`): refuse, never read null.
        let value = field
            .split('.')
            .try_fold(&entry, |v, part| v.get(part))
            .cloned()
            .ok_or_else(|| bad(quoted_key(&field)))?;
        if field == crate::overrides::REENCODE_FIELD && !value.is_boolean() {
            return Err(bad("reencode takes true or false".into()));
        }
        if let Some(e) = crate::helper::value_error(&field, &value) {
            return Err(bad(e));
        }
        overrides.push(SetOverride {
            scope: Scope::Path(key.to_string()),
            field,
            value,
        });
    }
    Ok((overrides, allow))
}

/// Where a resolved field value came from (spec §5.2). Declaration order is precedence order, lowest first.
///
/// Serialises as a string: `builtin`, `preset:<id>`, `category:<category>:<preset id>`, `rule:<source>#<n>` (the `Rule`
/// payload is the `<source>#<n>` part), `analysis:<fact>`, `shader:<id>`, `mesh:alpha`, `suffix:<term>`,
/// `source:<file>`, `default:<value>`, `fill:<code>`, `recipe:<kind>`, and the snake_case variant name for the rest.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, JsonSchema)]
#[schemars(with = "String")]
pub enum Provenance {
    Builtin,
    /// A preset's `[defaults]` or `[subtypes.<type>]` table, by the preset's id.
    Preset(String),
    /// A preset's `[categories.<category>]` table (Note RC). The id comes last: any text can be one.
    PresetCategory(PresetCategory, String),
    UserConfig,
    ProjectConfig,
    Rule(String),
    Analysis,
    /// A named fact derived from the source's analysis, applied at the analysis position. Shown as
    /// `analysis:<fact>`, e.g. `analysis:float-source`.
    AnalysisFact(String),
    /// A member default of the set's shader (M6 spec §5): above built-in profiles, below every explicit layer and
    /// analysis fact. Shown as `shader:<id>`.
    Shader(String),
    /// The alpha policy (and threshold) the meshes that use the colour member give it (M6 Track E, DECISIONS Note
    /// U7): above shader defaults, below every explicit layer and the analysis `remove`. Shown as `mesh:alpha`.
    MeshAlpha,
    /// A fact stated by an exporter vocabulary term, e.g. `_normalgl` (spec §4.4); applied at the analysis
    /// position. Shown as `suffix:<term>`.
    Suffix(String),
    Suggestion,
    /// A value from the project config's `[files]` table (DECISIONS N2): applied after analysis facts, before the
    /// command line. Shown as `project_file`.
    ProjectFile,
    User,
    /// A fallback value stood in: the sub-type replaced by its spec §4.2 fallback (accepted with `--allow CFG-UNAVAILABLE`),
    /// box for an unscoped `mips.filter` the texture cannot use (CFG-FILTER-IGNORED), or tent for Kaiser on an HDR
    /// format whose image has a value above 1 (CFG-FILTER-RANGE).
    Fallback,
    /// A packed channel read from a raw source (spec §6.4, DECISIONS Note M12): `source:<file>:R`,
    /// `source:<file>:luma`, `source:1-<file>:R` when stored inverted.
    Source(String),
    /// A packed channel without a source, at its neutral default: `default:<value>`.
    Default(String),
    /// A packed channel without a source, at the user's fill value: `fill:<code written>`.
    Fill(String),
    /// The sub-type of a packed output, set by its recipe: `recipe:<kind>`.
    Recipe(String),
    /// Decided by the texture set, not by a layer: the sub-type `pbr_fuzz` of a fuzz map the set does not read as the
    /// Advanced Skin mask (Fuzz-1). Shown as `set`. Records from before 3.7 also hold it for `mips.normal`.
    Set,
}

impl Provenance {
    /// The preset whose table (not rule) set the value; `None` for the hidden base, which is `Builtin`.
    pub fn preset_id(&self) -> Option<&str> {
        match self {
            Provenance::Preset(id) | Provenance::PresetCategory(_, id) => Some(id),
            _ => None,
        }
    }
}

impl fmt::Display for Provenance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Provenance::Builtin => f.write_str("builtin"),
            Provenance::Preset(id) => write!(f, "preset:{id}"),
            Provenance::PresetCategory(c, id) => write!(f, "category:{}:{id}", c.id()),
            Provenance::UserConfig => f.write_str("user_config"),
            Provenance::ProjectConfig => f.write_str("project_config"),
            Provenance::Rule(src) => write!(f, "rule:{src}"),
            Provenance::Analysis => f.write_str("analysis"),
            Provenance::AnalysisFact(t) => write!(f, "analysis:{t}"),
            Provenance::Shader(id) => write!(f, "shader:{id}"),
            Provenance::MeshAlpha => f.write_str("mesh:alpha"),
            Provenance::Suffix(t) => write!(f, "suffix:{t}"),
            Provenance::Suggestion => f.write_str("suggestion"),
            Provenance::ProjectFile => f.write_str("project_file"),
            Provenance::User => f.write_str("user"),
            Provenance::Fallback => f.write_str("fallback"),
            Provenance::Source(s) => write!(f, "source:{s}"),
            Provenance::Default(v) => write!(f, "default:{v}"),
            Provenance::Fill(v) => write!(f, "fill:{v}"),
            Provenance::Recipe(k) => write!(f, "recipe:{k}"),
            Provenance::Set => f.write_str("set"),
        }
    }
}

impl std::str::FromStr for Provenance {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        if let Some(id) = s.strip_prefix("preset:") {
            return Ok(Provenance::Preset(id.to_string()));
        }
        if let Some((c, id)) = s.strip_prefix("category:").and_then(|s| s.split_once(':')) {
            let c = PresetCategory::from_id(c).ok_or_else(|| format!("unknown category '{c}'"))?;
            return Ok(Provenance::PresetCategory(c, id.to_string()));
        }
        if let Some(src) = s.strip_prefix("rule:") {
            return Ok(Provenance::Rule(src.to_string()));
        }
        if let Some(t) = s.strip_prefix("analysis:") {
            return Ok(Provenance::AnalysisFact(t.to_string()));
        }
        if let Some(id) = s.strip_prefix("shader:") {
            return Ok(Provenance::Shader(id.to_string()));
        }
        if let Some(t) = s.strip_prefix("suffix:") {
            return Ok(Provenance::Suffix(t.to_string()));
        }
        if let Some(s) = s.strip_prefix("source:") {
            return Ok(Provenance::Source(s.to_string()));
        }
        if let Some(v) = s.strip_prefix("default:") {
            return Ok(Provenance::Default(v.to_string()));
        }
        if let Some(v) = s.strip_prefix("fill:") {
            return Ok(Provenance::Fill(v.to_string()));
        }
        if let Some(k) = s.strip_prefix("recipe:") {
            return Ok(Provenance::Recipe(k.to_string()));
        }
        Ok(match s {
            "builtin" => Provenance::Builtin,
            "user_config" => Provenance::UserConfig,
            "project_config" => Provenance::ProjectConfig,
            "analysis" => Provenance::Analysis,
            "mesh:alpha" => Provenance::MeshAlpha,
            "suggestion" => Provenance::Suggestion,
            "project_file" => Provenance::ProjectFile,
            "user" => Provenance::User,
            "set" => Provenance::Set,
            "fallback" => Provenance::Fallback,
            other => return Err(format!("unknown provenance '{other}'")),
        })
    }
}

impl Serialize for Provenance {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Provenance {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// Deep-merge `patch` into `base`: objects merge key by key, other values replace, and a `null` patch changes
/// nothing: it neither erases a value nor adds an absent key (carried fix 2, DECISIONS Note T10).
pub fn merge_json(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (_, Value::Null) => {}
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                match b.get_mut(k) {
                    Some(slot) => merge_json(slot, v),
                    None => {
                        if let Some(v) = without_nulls(v) {
                            b.insert(k.clone(), v);
                        }
                    }
                }
            }
        }
        (b, p) => {
            if let Some(v) = without_nulls(p) {
                *b = v;
            }
        }
    }
}

/// `v` without its `null` leaves; `None` for `null` itself.
fn without_nulls(v: &Value) -> Option<Value> {
    match v {
        Value::Null => None,
        Value::Object(m) => Some(Value::Object(
            m.iter()
                .filter_map(|(k, x)| Some((k.clone(), without_nulls(x)?)))
                .collect(),
        )),
        _ => Some(v.clone()),
    }
}

/// Audit EC-4 (Note BC): a rule's `overrides.subtype` is overwritten by the decided sub-type, so it would do nothing.
pub(crate) const SUBTYPE_IN_OVERRIDES: &str =
    "set the type with `subtype =` on the rule, not in overrides";

/// Dotted paths of every non-null leaf of `v`.
pub fn leaf_paths(v: &Value, prefix: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, child) in m {
                let p = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                leaf_paths(child, &p, out);
            }
        }
        Value::Null => {}
        _ => out.push(prefix.to_string()),
    }
}

/// Where a preset came from. The kind is kept apart from the label so a file named `builtin` or `inline` stays a file.
#[derive(Debug, Clone, PartialEq)]
enum Source {
    Builtin,
    Inline,
    File {
        /// The path as given (`Path::display`).
        label: String,
        /// The path without links, to know the file under another name.
        real: Option<PathBuf>,
    },
}

impl Source {
    fn label(&self) -> &str {
        match self {
            Source::Builtin => SOURCE_BUILTIN,
            Source::Inline => SOURCE_INLINE,
            Source::File { label, .. } => label,
        }
    }
}

/// Why `alias = "canonical"` is no suffix alias, by itself (spec §3.7): an alias is `[a-z0-9]+`, is neither a §6.1 suffix
/// nor an exporter vocabulary term (§4.4), and maps to a §6.1 suffix.
pub(crate) fn alias_fault(alias: &str, canonical: &str) -> Option<String> {
    let lower = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if alias.is_empty() || !alias.bytes().all(lower) {
        Some(format!(
            "suffix alias '{alias}' must be lower-case ASCII letters and digits, without '_'"
        ))
    } else if SUFFIXES.contains(&alias) {
        Some(format!("suffix alias '{alias}' is a canonical suffix"))
    } else if alias == crate::group::GENERATED {
        Some("suffix alias 'generated' is the generated-file marker".into())
    } else if alias == "orm" {
        Some("suffix alias 'orm' is an exporter vocabulary term: orm is a built-in packing input (AO, roughness, metallic); remove the alias".into())
    } else if crate::group::is_vocabulary(alias) {
        Some(format!(
            "suffix alias '{alias}' is an exporter vocabulary term"
        ))
    } else if crate::group::DETAIL_SPELLINGS.contains(&alias) {
        Some(format!("suffix alias '{alias}' is a detail map name"))
    } else if !SUFFIXES.contains(&canonical) {
        Some(format!(
            "suffix alias '{alias}' maps to '{canonical}', which is not a canonical suffix"
        ))
    } else {
        None
    }
}

/// `{ mips = ... }` of the built-in base's `[defaults]`.
fn builtin_mips() -> &'static Value {
    static MIPS: OnceLock<Value> = OnceLock::new();
    MIPS.get_or_init(|| {
        let base = embedded().get(BASE_ID).expect("the base is built in");
        serde_json::json!({ "mips": base.defaults["mips"] })
    })
}

/// The keys of [`builtin_mips`] that make a difference: a profile without one of the others reads as with it.
fn needed_mips() -> &'static [String] {
    static NEEDED: OnceLock<Vec<String>> = OnceLock::new();
    NEEDED.get_or_init(|| {
        let mips = &builtin_mips()["mips"];
        let read = |v: &Value| serde_json::from_value::<MipSpec>(v.clone()).ok();
        let keys = mips.as_object().into_iter().flat_map(Map::keys);
        keys.filter(|key| {
            let mut less = mips.clone();
            less.as_object_mut().expect("a table").remove(*key);
            read(&less) != read(mips)
        })
        .cloned()
        .collect()
    })
}

/// Which table of a preset a [`PresetTable`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TablePlace {
    Defaults,
    Category(PresetCategory),
    Subtype(Subtype),
}

/// One table of a preset that reaches a type ([`PresetRegistry::tables_of`]).
#[derive(Debug, Clone, Copy)]
pub struct PresetTable<'a> {
    /// The id of the preset that holds it.
    pub preset: &'a str,
    pub place: TablePlace,
    pub patch: &'a Value,
}

/// A general quality choice reaches a file-defined map. Its storage comes from the
/// definition and the tables, rules or overrides that address the map itself.
pub(crate) fn general_settings(st: Subtype, patch: &Value) -> std::borrow::Cow<'_, Value> {
    let mut kept = std::borrow::Cow::Borrowed(patch);
    if st.is_custom() {
        for (section, keys) in [
            ("", &["format", "color", "alpha"][..]),
            (
                "/encoder",
                &["bc1_weights", "bc7_weights", "perceptual", "channel_guard"][..],
            ),
            ("/mips", &["variance_bake"][..]),
        ] {
            if let Some(table) = patch.pointer(section).and_then(Value::as_object) {
                if keys.iter().any(|k| table.contains_key(*k)) {
                    kept.to_mut()
                        .pointer_mut(section)
                        .unwrap()
                        .as_object_mut()
                        .unwrap()
                        .retain(|key, _| !keys.contains(&key.as_str()));
                }
            }
        }
    }
    kept
}

impl PresetTable<'_> {
    pub fn settings(&self, st: Subtype) -> std::borrow::Cow<'_, Value> {
        if self.preset == BASE_ID || matches!(self.place, TablePlace::Subtype(_)) {
            std::borrow::Cow::Borrowed(self.patch)
        } else {
            general_settings(st, self.patch)
        }
    }

    /// The hidden base is `Builtin`.
    pub fn provenance(&self) -> Provenance {
        match self.place {
            _ if self.preset == BASE_ID => Provenance::Builtin,
            TablePlace::Category(c) => Provenance::PresetCategory(c, self.preset.into()),
            TablePlace::Defaults | TablePlace::Subtype(_) => Provenance::Preset(self.preset.into()),
        }
    }
}

/// The built-in presets, read once.
pub(crate) fn embedded() -> &'static PresetRegistry {
    static EMBEDDED: std::sync::OnceLock<PresetRegistry> = std::sync::OnceLock::new();
    EMBEDDED.get_or_init(|| {
        PresetRegistry::builtin().expect("embedded presets are valid (tests/presets.rs)")
    })
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CLEANED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static NO_REAL_PATHS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: a drive whose files can be read but have no path without links, for [`PresetRegistry::add_user`] on this
/// thread.
#[cfg(feature = "test-hooks")]
pub fn set_no_real_paths(on: bool) {
    NO_REAL_PATHS.with(|n| n.set(on));
}

/// The path of `file` without links, when it can be known.
fn real_path(file: &Path) -> Option<PathBuf> {
    #[cfg(feature = "test-hooks")]
    if NO_REAL_PATHS.with(std::cell::Cell::get) {
        return None;
    }
    std::fs::canonicalize(file).ok()
}

/// Tests: how many times this thread read a preset file, and how many times it cleaned a preset.
#[cfg(feature = "test-hooks")]
pub fn files_read() -> (usize, usize) {
    (
        READ.with(std::cell::Cell::get),
        CLEANED.with(std::cell::Cell::get),
    )
}

/// A preset without what can't be used.
#[derive(Debug, Clone)]
struct Cleaned {
    preset: PresetFile,
    /// The choices among them are settled: what is left of them in `asks` stops the run by itself, and the others do
    /// nothing in a preset.
    skipped: Vec<Skipped>,
    /// The file and what to write, for each lost setting without which this is another preset, or one that checks less
    /// (Note PV). With one of these it isn't loaded.
    asks: Vec<(String, String)>,
}

impl Cleaned {
    /// `None` when there is nothing to take out of `raw`, or it can't be used even so.
    fn of(raw: &toml::Table, file: &str) -> Option<Cleaned> {
        #[cfg(feature = "test-hooks")]
        CLEANED.with(|n| n.set(n.get() + 1));
        let (preset, skipped) = typed_preset(raw.clone(), file).ok()?;
        (!skipped.is_empty()).then(|| Cleaned::without(preset, skipped, file))
    }

    /// `raw` read strictly without its retired mipmaps (Note RC). `None` when it has none, or that isn't enough.
    fn retired(raw: &toml::Table, file: &str) -> Option<Cleaned> {
        let mut table = raw.clone();
        let skipped = clean_retired(&mut table, file);
        if skipped.is_empty() {
            return None;
        }
        let preset = PresetFile::from_table(table, file).ok()?;
        Some(Cleaned::without(preset, skipped, file))
    }

    fn without(preset: PresetFile, mut skipped: Vec<Skipped>, file: &str) -> Cleaned {
        let asks = skipped
            .iter()
            .filter(|s| s.choice.is_some_and(ChoiceId::refuses_preset))
            .filter_map(|s| {
                let nameless = Skipped {
                    file: String::new(),
                    ..s.clone()
                };
                Some((file.to_string(), nameless.ask()?))
            })
            .collect();
        for s in &mut skipped {
            s.settled = s.choice.is_some();
        }
        Cleaned {
            preset,
            skipped,
            asks,
        }
    }
}

/// A preset file, read once however often it is tried.
#[derive(Debug)]
struct Reading {
    file: PathBuf,
    real: Option<PathBuf>,
    /// Empty when the file is no TOML.
    raw: toml::Table,
    strict: Result<PresetFile, PresetError>,
    retired: OnceLock<Option<Cleaned>>,
    cleaned: OnceLock<Option<Cleaned>>,
}

impl Reading {
    fn of(file: &Path, real: Option<PathBuf>) -> Reading {
        #[cfg(feature = "test-hooks")]
        READ.with(|n| n.set(n.get() + 1));
        let label = file.display().to_string();
        let named = |m: String| PresetError::Parse(format!("{label}: {m}"));
        let table = config_text(file).and_then(|text| config_table(&text, &label));
        let (raw, strict) = match table {
            Ok(raw) => {
                let strict = PresetFile::from_table(raw.clone(), &label).map_err(|e| match e {
                    PresetError::Parse(m) => named(m),
                    e => e,
                });
                (raw, strict)
            }
            Err(e) => (toml::Table::new(), Err(e)),
        };
        Reading {
            file: file.to_path_buf(),
            real,
            raw,
            strict,
            retired: OnceLock::new(),
            cleaned: OnceLock::new(),
        }
    }

    fn retired(&self) -> Option<&Cleaned> {
        let clean = || Cleaned::retired(&self.raw, &self.file.display().to_string());
        self.retired.get_or_init(clean).as_ref()
    }

    fn cleaned(&self) -> Option<&Cleaned> {
        let clean = || Cleaned::of(&self.raw, &self.file.display().to_string());
        self.cleaned.get_or_init(clean).as_ref()
    }

    fn source(&self) -> Source {
        Source::File {
            label: self.file.display().to_string(),
            real: self.real.clone(),
        }
    }
}

/// A file of the user presets folder that isn't loaded.
#[derive(Debug, Clone)]
pub struct RefusedPreset {
    /// The file, or the folder when it can't be read.
    pub file: PathBuf,
    /// The id the file declares, when it can be read.
    pub id: Option<String>,
    /// Why, without the file's name.
    pub reason: String,
    /// The reason as the error words it.
    error: String,
    /// The choices it waits for, as [`PresetError::NeedsChoice`] holds them.
    asks: Vec<(String, String)>,
    /// The base that it waits for as well, or that is all it waits for.
    needs: Option<String>,
    /// `file` is a preset file, not the folder.
    is_entry: bool,
    /// `None` when there was nothing to read.
    reading: Option<Arc<Reading>>,
}

impl RefusedPreset {
    fn unreadable(file: PathBuf, e: &std::io::Error, is_entry: bool) -> Self {
        RefusedPreset {
            file,
            id: None,
            reason: e.to_string(),
            error: e.to_string(),
            asks: vec![],
            needs: None,
            is_entry,
            reading: None,
        }
    }

    fn new(reading: Arc<Reading>, e: &PresetError) -> Self {
        let error = e.to_string();
        let file = reading.file.clone();
        let reason = match e {
            // "skipped" is said of the file already.
            PresetError::NeedsChoice(asks) => asks
                .iter()
                .map(|(_, a)| a.trim_start_matches([':', ' ']).replacen("skipped ", "", 1))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => bare_reason(&file.display().to_string(), &error).to_string(),
        };
        let text = |key: &str| reading.raw.get(key)?.as_str().map(str::to_string);
        RefusedPreset {
            file,
            id: text("id"),
            reason,
            error,
            asks: match e {
                PresetError::NeedsChoice(asks) => asks.clone(),
                _ => vec![],
            },
            needs: match e {
                PresetError::Unknown(id) => Some(id.clone()),
                PresetError::NeedsChoice(_) => text("base"),
                _ => None,
            },
            is_entry: true,
            reading: Some(reading),
        }
    }

    fn warning(&self) -> Warning {
        let file = self.file.display().to_string();
        Warning::new(
            Code::CfgPresetSkipped,
            format!("user preset {file} skipped: {}", self.error),
        )
        .with_data(serde_json::json!({ "file": file, "reason": self.reason }))
    }

    /// The file says nothing of its id, but it is called `<id>.toml`.
    fn is_called(&self, id: &str) -> bool {
        let stem = self.file.file_stem().filter(|_| self.is_entry);
        self.id.is_none() && stem.is_some_and(|s| s.eq_ignore_ascii_case(id))
    }
}

#[derive(Debug, Clone, Default)]
pub struct PresetRegistry {
    pub(crate) types: std::sync::Arc<crate::type_file::Types>,
    presets: BTreeMap<String, PresetFile>,
    /// Alias → canonical suffix, over every loaded preset.
    aliases: BTreeMap<String, String>,
    /// Alias → id of the preset that declares it.
    alias_owner: BTreeMap<String, String>,
    /// Id → where the preset was loaded from: `builtin`, `inline` or a file path (M6 Track D, Note T7).
    sources: BTreeMap<String, Source>,
    /// Id → the preset's TOML table as in its file, with what was skipped.
    tables: BTreeMap<String, toml::Table>,
    /// Id → what was taken out of the preset; only for one that was cleaned.
    skipped: BTreeMap<String, Vec<Skipped>>,
    /// The folder's files that [`PresetRegistry::add_user`] couldn't load.
    refused: Vec<RefusedPreset>,
}

/// The id selected by --preset <file>, including a refused id so the planner can explain the choice.
pub fn preset_file_id(path: &str) -> Result<Option<String>, String> {
    let mut reg = PresetRegistry::builtin().map_err(|e| format!("--preset {path}: {e}"))?;
    match reg.add_user(None, &[PathBuf::from(path)]) {
        Ok(_) | Err(PresetError::NeedsChoice(_)) => {}
        Err(e) => return Err(format!("--preset {path}: {e}")),
    }
    let loaded = reg.user_presets().first().map(|(id, _)| id.to_string());
    Ok(loaded.or_else(|| reg.refused().first()?.id.clone()))
}

impl PresetRegistry {
    pub fn builtin() -> Result<Self, PresetError> {
        let mut r = PresetRegistry::default();
        for text in BUILTIN {
            r.insert_toml(text, Source::Builtin)?;
        }
        Ok(r)
    }

    /// Load a user preset from text. The internal base id `sdc-base` is reserved: it can be neither replaced nor
    /// extended (`CFG-INVALID`), so the error path of `policy::resolve_file` can always fall back on the built-in base.
    /// An id that is already loaded is refused (Note T7).
    pub fn add_toml(&mut self, text: &str) -> Result<String, PresetError> {
        self.insert_toml(text, Source::Inline)
    }

    fn insert_toml(&mut self, text: &str, source: Source) -> Result<String, PresetError> {
        let text = without_bom(text);
        let raw: toml::Table =
            toml::from_str(text).map_err(|e| PresetError::Parse(e.to_string()))?;
        let id = raw.get("id").and_then(toml::Value::as_str);
        let is_root = source == Source::Builtin && id == Some(BASE_ID);
        let mut p = PresetFile::checked(raw.clone(), source.label(), is_root)?;
        if is_root {
            for r in &mut p.rules {
                r.matcher.game_path_only = true;
            }
        }
        self.insert(p, raw, source)
    }

    /// `p`, read from the table `raw`, when its id is free and its aliases are.
    fn insert(
        &mut self,
        p: PresetFile,
        raw: toml::Table,
        source: Source,
    ) -> Result<String, PresetError> {
        if source != Source::Builtin && p.id == BASE_ID {
            return Err(PresetError::Alias(format!(
                "CFG-INVALID: preset id '{BASE_ID}' from {} is reserved for the built-in base profile, already loaded from {SOURCE_BUILTIN}",
                source.label()
            )));
        }
        if let Some(first) = self.sources.get(&p.id) {
            return Err(PresetError::Alias(format!(
                "CFG-INVALID: preset id '{}' from {} is already loaded from {}",
                p.id,
                source.label(),
                first.label()
            )));
        }
        self.check_aliases(&p)?;
        let id = p.id.clone();
        for (alias, canonical) in &p.suffix_aliases {
            self.aliases.insert(alias.clone(), canonical.clone());
            self.alias_owner.insert(alias.clone(), id.clone());
        }
        self.sources.insert(id.clone(), source);
        self.tables.insert(id.clone(), raw);
        self.presets.insert(id.clone(), p);
        Ok(id)
    }

    /// Spec §3.7: every alias passes [`alias_fault`] and is unique across loaded presets.
    fn check_aliases(&self, p: &PresetFile) -> Result<(), PresetError> {
        let bad = |m: String| PresetError::Alias(format!("CFG-INVALID: preset '{}': {m}", p.id));
        for (alias, canonical) in &p.suffix_aliases {
            if let Some(m) = alias_fault(alias, canonical) {
                return Err(bad(m));
            }
            if let Some(owner) = self.alias_owner.get(alias).filter(|o| **o != p.id) {
                return Err(bad(format!(
                    "suffix alias '{alias}' is already declared by preset '{owner}'"
                )));
            }
        }
        Ok(())
    }

    /// `(canonical suffix, declaring preset id)` for an alias, case-insensitive.
    pub fn alias_for(&self, alias: &str) -> Option<(&str, &str)> {
        let a = alias.to_ascii_lowercase();
        Some((
            self.aliases.get(&a)?.as_str(),
            self.alias_owner.get(&a)?.as_str(),
        ))
    }

    /// Alias → canonical suffix over every loaded preset (input to `group::split_suffix_with`,
    /// `discover::canonicalise_outputs` and `group::group_sets_with`).
    pub fn alias_table(&self) -> &BTreeMap<String, String> {
        &self.aliases
    }

    /// Load a user preset file. The same file already loaded (e.g. from the user folder) is not loaded again
    /// (Note T6); another file under a loaded id is refused (Note T7).
    pub fn add_file(&mut self, path: &Path) -> Result<String, PresetError> {
        let real = std::fs::canonicalize(path).ok();
        match self.loaded_from(real.as_deref()) {
            Some(id) => Ok(id),
            None => self.register(&Reading::of(path, real)),
        }
    }

    /// The preset that was read from the file `real`, under whatever name.
    fn loaded_from(&self, real: Option<&Path>) -> Option<String> {
        let real = real?;
        let from =
            |s: &Source| matches!(s, Source::File { real: Some(r), .. } if r.as_path() == real);
        let mut loaded = self.sources.iter();
        loaded.find(|(_, s)| from(s)).map(|(id, _)| id.clone())
    }

    fn register(&mut self, r: &Reading) -> Result<String, PresetError> {
        match self.loaded_from(r.real.as_deref()) {
            Some(id) => Ok(id),
            None => self.insert(r.strict.clone()?, r.raw.clone(), r.source()),
        }
    }

    fn register_cleaned(&mut self, r: &Reading, c: &Cleaned) -> Result<String, PresetError> {
        let id = self.insert(c.preset.clone(), r.raw.clone(), r.source())?;
        self.skipped.insert(id.clone(), c.skipped.clone());
        Ok(id)
    }

    /// The user presets of a run (Note PV), each step after the one before it, so nothing that loads without the later
    /// ones loses an id or an alias to them:
    /// 1. the folder `dir`, as [`Self::add_dir`] loads it;
    /// 2. `files`, given by themselves. One that [`Self::add_file`] refuses is read without what can't be used; the error
    ///    is that of the first file which can't be loaded even so;
    /// 3. what step 1 refused, in the order of the paths, again and again until nothing more loads: as it is, since its
    ///    base may have come, or without what can't be used.
    ///
    /// A preset without its `base`, its `target` or its checks isn't loaded. The warnings are [`Self::user_warnings`].
    ///
    /// [`PresetError::NeedsChoice`] says what each of `files` lacks, before any other error. Such a file claims no id and
    /// no alias: it is one of [`Self::refused`], so that a caller can find what else needs a choice.
    pub fn add_user(
        &mut self,
        dir: Option<&Path>,
        files: &[PathBuf],
    ) -> Result<Vec<Warning>, PresetError> {
        self.refused = dir.map(|d| self.load_dir(d)).unwrap_or_default();
        // `load_dir` lists them by when they were refused.
        self.refused.sort_by(|a, b| a.file.cmp(&b.file));
        let (mut asks, mut failed) = (vec![], None);
        for f in files {
            let real = real_path(f);
            // Given twice. The folder's own are not cleaned yet, so they ask nothing here.
            let asked = |r: &RefusedPreset| {
                // Where no real path is known, only the same path is the same file.
                !r.asks.is_empty()
                    && r.reading
                        .as_ref()
                        .is_some_and(|r| r.real == real && (real.is_some() || r.file == *f))
            };
            if self.loaded_from(real.as_deref()).is_some() || self.refused.iter().any(asked) {
                continue;
            }
            let r = Arc::new(Reading::of(f, real));
            // What the strict reading accepts asks only when it is used.
            let least = || r.retired().or_else(|| r.cleaned());
            let cleaned = r.strict.is_err().then(least).flatten();
            if let Some(c) = cleaned.filter(|c| !c.asks.is_empty()) {
                asks.extend(c.asks.iter().cloned());
                let e = PresetError::NeedsChoice(c.asks.clone());
                self.refused.push(RefusedPreset::new(r.clone(), &e));
                continue;
            }
            let loaded = match (self.register(&r), cleaned) {
                (Err(_), Some(c)) => self.register_cleaned(&r, c),
                (loaded, _) => loaded,
            };
            if let Err(e) = loaded {
                failed.get_or_insert(e);
            }
        }
        self.admit_refused();
        if !asks.is_empty() {
            return Err(PresetError::NeedsChoice(asks));
        }
        match failed {
            Some(e) => Err(e),
            None => Ok(self.user_warnings()),
        }
    }

    fn admit_refused(&mut self) {
        let mut admitted = true;
        while admitted {
            admitted = false;
            for r in std::mem::take(&mut self.refused) {
                let Some(reading) = r.reading.clone() else {
                    self.refused.push(r);
                    continue;
                };
                match self.admit(&reading) {
                    Ok(()) => admitted = true,
                    Err(e) => self.refused.push(RefusedPreset::new(reading, &e)),
                }
            }
        }
    }

    fn admit(&mut self, r: &Reading) -> Result<(), PresetError> {
        // Given as a file too, and loaded as that: it stays, whatever its check says. One that was cleaned is listed by
        // what it lost.
        if let Some(id) = self.loaded_from(r.real.as_deref()) {
            return match self.skipped.contains_key(&id) {
                true => Ok(()),
                false => self.check_preset(&id),
            };
        }
        let strict = self.register(r).and_then(|id| self.keep_checked(&id));
        let Err(mut refusal) = strict else {
            return Ok(());
        };
        for reading in [Reading::retired, Reading::cleaned] {
            let Some(c) = reading(r) else { continue };
            if !c.asks.is_empty() {
                return Err(PresetError::NeedsChoice(c.asks.clone()));
            }
            let loaded = self.register_cleaned(r, c);
            match loaded.and_then(|id| self.keep_checked(&id)) {
                Ok(()) => return Ok(()),
                Err(e) => refusal = e,
            }
        }
        Err(refusal)
    }

    fn keep_checked(&mut self, id: &str) -> Result<(), PresetError> {
        let checked = self.check_preset(id);
        if checked.is_err() {
            self.remove(id);
        }
        checked
    }

    /// For a command that a preset stops: [`Self::add_file`] loads one with a fault that only its use finds. `chains` are
    /// all that the command uses, as it uses them (ids, root base first; of a chain with a base that isn't loaded, what
    /// there is). One that doesn't pass `passes` is read again without what can't be used: first its own preset, then base
    /// by base down to the root, until it passes. No preset of a chain that passes is touched, though another chain has
    /// it too: it keeps its text and its hash. Nor is a built-in one, which the cleaner's rules aren't for. True when a
    /// preset was cleaned.
    ///
    /// The error is every choice these presets need, and leaves the registry as it was.
    pub fn clean_failing(
        &mut self,
        chains: &[Vec<String>],
        passes: impl Fn(&[&PresetFile]) -> bool,
    ) -> Result<bool, PresetError> {
        let works = |r: &Self, ids: &[String]| {
            let chain: Vec<_> = ids.iter().filter_map(|id| r.get(id)).collect();
            passes(&chain)
        };
        let (working, failing): (Vec<_>, Vec<_>) = chains.iter().partition(|ids| works(self, ids));
        let kept: BTreeSet<&String> = working.into_iter().flatten().collect();
        let (mut next, mut cleaned, mut asks) = (self.clone(), false, vec![]);
        for ids in failing {
            for id in ids.iter().rev() {
                if works(&next, ids) {
                    break;
                }
                if kept.contains(id) {
                    continue;
                }
                let (Some(raw), Some(source)) = (next.tables.get(id), next.sources.get(id)) else {
                    continue;
                };
                if *source == Source::Builtin {
                    continue;
                }
                let Some(c) = Cleaned::of(raw, source.label()) else {
                    continue;
                };
                // It has lost all that already, not just its retired mipmaps.
                if next.skipped.get(id) == Some(&c.skipped) {
                    continue;
                }
                // Its id and its aliases passed the strict reading, so both stay.
                next.presets.insert(id.clone(), c.preset);
                next.skipped.insert(id.clone(), c.skipped);
                asks.extend(c.asks);
                cleaned = true;
            }
        }
        if !asks.is_empty() {
            return Err(PresetError::NeedsChoice(asks));
        }
        if cleaned {
            *self = next;
            self.admit_refused();
        }
        Ok(cleaned)
    }

    /// The presets whose suffix aliases are in use, in id order.
    pub(crate) fn alias_presets(&self) -> BTreeSet<&str> {
        self.alias_owner.values().map(String::as_str).collect()
    }

    /// One CFG-PRESET-SKIPPED for each file that isn't loaded, then one CFG-SKIPPED for each setting that was taken out of
    /// a loaded preset.
    pub fn user_warnings(&self) -> Vec<Warning> {
        self.warnings_without(&[])
    }

    /// [`Self::user_warnings`] without the refused files in `said`, for a caller that says why itself.
    pub fn warnings_without(&self, said: &[&RefusedPreset]) -> Vec<Warning> {
        let is_said = |r: &&RefusedPreset| said.iter().any(|s| s.file == r.file);
        let refused = self.refused.iter().filter(|r| !is_said(r));
        refused
            .map(RefusedPreset::warning)
            .chain(self.skipped().map(Skipped::warning))
            .collect()
    }

    /// What was taken out of the loaded user presets, the hidden ones too.
    pub fn skipped(&self) -> impl Iterator<Item = &Skipped> {
        self.skipped.values().flatten()
    }

    /// The files of the user presets folder that [`Self::add_user`] couldn't load.
    pub fn refused(&self) -> &[RefusedPreset] {
        &self.refused
    }

    /// `e` with the reason of the file, when it is about an id whose file was refused: every choice that this file and the
    /// refused bases below it wait for, or else its own reason.
    pub fn name_refused(&self, e: PresetError) -> PresetError {
        let PresetError::Unknown(id) = e else {
            return e;
        };
        let said = self.said_of(&id);
        let asks: Vec<_> = said.iter().flat_map(|r| r.asks.iter().cloned()).collect();
        match said.first() {
            _ if !asks.is_empty() => PresetError::NeedsChoice(asks),
            Some(r) => PresetError::Refused {
                file: r.file.clone(),
                reason: r.reason.clone(),
                id,
            },
            None => PresetError::Unknown(id),
        }
    }

    /// The refused files that [`Self::name_refused`] speaks of for the missing preset `id`: its own, and each one with a
    /// choice down its bases.
    pub fn said_of(&self, id: &str) -> Vec<&RefusedPreset> {
        let (mut said, mut met, mut next) = (vec![], BTreeSet::new(), Some(id));
        // Refused presets can be based on each other.
        while let Some(id) = next.and_then(|id| self.missing_from(id)) {
            if !met.insert(id) {
                break;
            }
            let refused = self.refused_as(id);
            said.extend(refused.filter(|r| said.is_empty() || !r.asks.is_empty()));
            next = refused.and_then(|r| r.needs.as_deref());
        }
        said
    }

    /// The refused file that `id` means, when no preset has that id: the first that declares it, or else the first that
    /// is called like it and declares none that can be read.
    pub fn refused_as(&self, id: &str) -> Option<&RefusedPreset> {
        if self.presets.contains_key(id) {
            return None;
        }
        let find = |means: &dyn Fn(&RefusedPreset) -> bool| self.refused.iter().find(|r| means(r));
        find(&|r| r.id.as_deref() == Some(id)).or_else(|| find(&|r| r.is_called(id)))
    }

    /// The loaded presets from `id` down its bases, and the first base (or `id`) that isn't loaded.
    pub(crate) fn reach<'a>(&'a self, id: &'a str) -> (Vec<&'a str>, Option<&'a str>) {
        let (mut ids, mut next) = (vec![], Some(id));
        while let Some(id) = next.filter(|id| !ids.contains(id)) {
            let Some(p) = self.presets.get(id) else {
                return (ids, Some(id));
            };
            ids.push(id);
            next = p.base.as_deref();
        }
        (ids, None)
    }

    /// The first id that isn't loaded, from `id` down its bases.
    pub fn missing_from<'a>(&'a self, id: &'a str) -> Option<&'a str> {
        self.reach(id).1
    }

    /// Why each preset that one of `ids` needs isn't loaded, once.
    pub(crate) fn missing_reasons<'a>(
        &'a self,
        ids: impl Iterator<Item = &'a str>,
    ) -> Vec<PresetError> {
        let missing: BTreeSet<&str> = ids.filter_map(|id| self.missing_from(id)).collect();
        let unknown = missing
            .into_iter()
            .map(|id| PresetError::Unknown(id.into()));
        unknown.map(|e| self.name_refused(e)).collect()
    }

    pub fn get(&self, id: &str) -> Option<&PresetFile> {
        self.presets.get(id)
    }

    /// True when `id` was loaded from the embedded list (a user preset can never take a built-in id, Note T7).
    pub fn is_builtin(&self, id: &str) -> bool {
        self.sources.get(id) == Some(&Source::Builtin)
    }

    pub fn selectable(&self) -> Vec<&PresetFile> {
        self.presets.values().filter(|p| !p.hidden).collect()
    }

    /// Where `id` was loaded from: [`SOURCE_BUILTIN`], [`SOURCE_INLINE`] or the file path.
    pub fn source(&self, id: &str) -> Option<&str> {
        self.sources.get(id).map(Source::label)
    }

    /// `(id, source)` of every preset not loaded from the embedded list, in id order.
    pub fn user_presets(&self) -> Vec<(&str, &str)> {
        self.sources
            .iter()
            .filter(|(_, s)| **s != Source::Builtin)
            .map(|(id, s)| (id.as_str(), s.label()))
            .collect()
    }

    /// The preset's TOML table as its file has it, with what was skipped.
    pub fn table(&self, id: &str) -> Option<&toml::Table> {
        self.tables.get(id)
    }

    /// Forget a preset and its aliases (a user folder file that failed its check; the GUI preset creator validates an
    /// edited user preset in a copy without its old self, DECISIONS AM8).
    pub fn remove(&mut self, id: &str) {
        self.presets.remove(id);
        self.sources.remove(id);
        self.tables.remove(id);
        self.skipped.remove(id);
        let owner = &self.alias_owner;
        self.aliases
            .retain(|a, _| owner.get(a).map(String::as_str) != Some(id));
        self.alias_owner.retain(|_, o| o != id);
    }

    /// Spec §3/§4 (the user folder): the chain resolves and passes [`check_chain`] for each target
    /// it allows (its nearest `target`, else both).
    pub fn check_preset(&self, id: &str) -> Result<(), PresetError> {
        self.check_preset_with_types(id, &[])
    }

    /// Validate edits against the installation used to display the preset.
    pub fn check_preset_with_types(
        &self,
        id: &str,
        installed: &[Subtype],
    ) -> Result<(), PresetError> {
        let chain = self.chain(id)?;
        let targets = match chain.iter().rev().find_map(|p| p.target) {
            Some(t) => vec![t],
            None => vec![Target::Cs, Target::Vanilla],
        };
        for t in targets {
            check_chain_for(
                &chain,
                &[],
                t,
                Subtype::ALL.into_iter().chain(installed.iter().copied()),
            )?;
        }
        Ok(())
    }

    /// The user presets folder (spec §3, Note T6): every `*.toml` directly in `dir`, in file-name order. Every file is
    /// loaded first, then each loaded preset must pass [`PresetRegistry::check_preset`], so a preset may base on one
    /// later in the order (Review Focus 2). A file that fails is skipped with CFG-PRESET-SKIPPED, and so is a preset
    /// based on a skipped one. A file refused while a preset skipped later held its id or an alias is tried again.
    /// A missing folder loads nothing.
    pub fn add_dir(&mut self, dir: &Path) -> Vec<Warning> {
        self.load_dir(dir)
            .iter()
            .map(RefusedPreset::warning)
            .collect()
    }

    fn load_dir(&mut self, dir: &Path) -> Vec<RefusedPreset> {
        let rd = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return vec![],
            Err(e) => return vec![RefusedPreset::unreadable(dir.into(), &e, false)],
        };
        let mut out = vec![];
        let mut files: Vec<PathBuf> = vec![];
        for entry in rd {
            let p = match entry {
                Ok(e) => e.path(),
                // The entry's name is unknown, so the warning names the folder.
                Err(e) => {
                    out.push(RefusedPreset::unreadable(dir.into(), &e, false));
                    continue;
                }
            };
            if !p
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("toml"))
            {
                continue;
            }
            // Follows links, like `Path::is_file`, but reports a dangling or unreadable entry.
            match std::fs::metadata(&p) {
                Ok(m) if m.is_file() => files.push(p),
                Ok(_) => {}
                Err(e) => out.push(RefusedPreset::unreadable(p, &e, true)),
            }
        }
        files.sort();
        let mut loaded = vec![];
        let read = |f: PathBuf| Arc::new(Reading::of(&f, std::fs::canonicalize(&f).ok()));
        let mut pending: Vec<_> = files.into_iter().map(read).collect();
        loop {
            let mut refused = vec![];
            for f in pending {
                match self.register(&f) {
                    Ok(id) => loaded.push((id, f)),
                    Err(e) => refused.push((f, e)),
                }
            }
            // Removing a preset can orphan one based on it, so check again until nothing fails.
            let mut removed = false;
            while let Some((i, e)) = loaded
                .iter()
                .enumerate()
                .find_map(|(i, (id, _))| self.check_preset(id).err().map(|e| (i, e)))
            {
                let (id, f) = loaded.remove(i);
                self.remove(&id);
                out.push(RefusedPreset::new(f, &e));
                removed = true;
            }
            // Trace-debug #15 (Note BQ): a removed preset frees its id and aliases, so a file refused for claiming
            // them is tried again. Each pass removes a preset that never comes back, so this ends.
            if !removed || refused.is_empty() {
                out.extend(refused.into_iter().map(|(f, e)| RefusedPreset::new(f, &e)));
                return out;
            }
            pending = refused.into_iter().map(|(f, _)| f).collect();
        }
    }

    /// The inheritance chain, root base first.
    pub fn chain(&self, id: &str) -> Result<Vec<&PresetFile>, PresetError> {
        let mut out: Vec<&PresetFile> = vec![];
        let mut cur = Some(id.to_string());
        while let Some(c) = cur.as_deref() {
            if out.iter().any(|p| p.id == c) {
                return Err(PresetError::Cycle(c.to_owned()));
            }
            let p = self
                .presets
                .get(c)
                .ok_or_else(|| PresetError::Unknown(c.to_owned()))?;
            out.push(p);
            cur.clone_from(&p.base);
        }
        out.reverse();
        Ok(out)
    }

    /// The chain that resolves a file matched by one of `id`'s suffix aliases (spec §3.7): `id`'s own chain, or,
    /// when `id` declares no `base`, the built-in quality preset chain of `target` followed by `id`, so the alias
    /// preset layers on top of the target preset.
    pub fn alias_chain(&self, id: &str, target: Target) -> Result<Vec<&PresetFile>, PresetError> {
        let p = self
            .presets
            .get(id)
            .ok_or_else(|| PresetError::Unknown(id.to_string()))?;
        if p.base.is_some() {
            return self.chain(id);
        }
        let mut chain = self.chain(default_preset_for(target))?;
        if !chain.iter().any(|c| c.id == p.id) {
            chain.push(p);
        }
        Ok(chain)
    }

    /// The `sdc-base` profile of `subtype`, for error paths that need a placeholder profile. Read from this registry,
    /// where `sdc-base` is the built-in base (user presets cannot replace it); a registry without one (e.g.
    /// `PresetRegistry::default()`) falls back on the embedded built-in base. Never fails.
    pub fn base_profile(&self, target: Target, subtype: Subtype) -> Profile {
        self.profile(BASE_ID, target, subtype).unwrap_or_else(|_| {
            embedded()
                .profile(BASE_ID, target, subtype)
                .expect("embedded sdc-base is valid for every sub-type (tests/presets.rs)")
        })
    }

    /// SHA-256 of the preset's canonical JSON form (manifest provenance, spec §3.6).
    pub fn sha256(&self, id: &str) -> Option<String> {
        let p = self.presets.get(id)?;
        let canon = serde_json::to_vec(&serde_json::to_value(p).ok()?).ok()?;
        Some(hex::encode(Sha256::digest(canon)))
    }

    /// The patches of [`PresetRegistry::tables_of`] with where each comes from.
    pub fn layers(
        &self,
        id: &str,
        subtype: Subtype,
    ) -> Result<Vec<(Provenance, Value)>, PresetError> {
        Ok(Self::layers_of(&self.chain(id)?, subtype))
    }

    /// `layers` over an explicit chain (root base first), e.g. one from `alias_chain`.
    pub fn layers_of(chain: &[&PresetFile], subtype: Subtype) -> Vec<(Provenance, Value)> {
        Self::tables_of(chain, subtype)
            .map(|t| (t.provenance(), t.settings(subtype).into_owned()))
            .collect()
    }

    /// The tables of `chain` (root base first) that reach `subtype`, in precedence order, lowest first (Note RC): every
    /// `[defaults]` (base to child), every table of its category (base to child), then every table of its own (base to
    /// child). So a setting for the type at any level beats one for its category at any level, and that a default at
    /// any level. Under a chain without the built-in base lie that base's mipmap defaults, which no preset can set
    /// itself.
    pub fn tables_of<'a: 'c, 'c>(
        chain: &'c [&'a PresetFile],
        subtype: Subtype,
    ) -> impl Iterator<Item = PresetTable<'a>> + 'c {
        let category = PresetCategory::of(subtype);
        let of = |place| {
            move |p: &'c &'a PresetFile| {
                let p: &'a PresetFile = p;
                let patch = match place {
                    TablePlace::Defaults => (!p.defaults.is_null()).then_some(&p.defaults),
                    TablePlace::Category(c) => p.categories.get(&c),
                    TablePlace::Subtype(st) => p.subtypes.get(&st.text_key()),
                }?;
                let preset = &p.id;
                Some(PresetTable {
                    preset,
                    place,
                    patch,
                })
            }
        };
        let alone = chain.first().is_some_and(|root| root.id != BASE_ID);
        let root = alone.then(|| PresetTable {
            preset: BASE_ID,
            place: TablePlace::Defaults,
            patch: builtin_mips(),
        });
        root.into_iter()
            .chain(chain.iter().filter_map(of(TablePlace::Defaults)))
            .chain(chain.iter().filter_map(of(TablePlace::Category(category))))
            .chain(subtype.definition().map(|d| PresetTable {
                preset: BASE_ID,
                place: TablePlace::Subtype(subtype),
                patch: &d.defaults,
            }))
            .chain(chain.iter().filter_map(of(TablePlace::Subtype(subtype))))
    }

    /// [`Self::tables_of`] for a job. The built-in mipmaps under a chain that sets each needed one itself change nothing,
    /// so they are left out: a job copies every table it layers.
    pub(crate) fn job_tables<'a: 'c, 'c>(
        chain: &'c [&'a PresetFile],
        subtype: Subtype,
    ) -> impl Iterator<Item = PresetTable<'a>> + 'c {
        let category = PresetCategory::of(subtype);
        let sets = |key: &str| {
            chain.iter().any(|p| {
                let tables = [
                    p.categories.get(&category),
                    p.subtypes.get(&subtype.text_key()),
                ];
                let mut values = tables.into_iter().flatten().map(|t| &t["mips"][key]);
                values.any(|v| !v.is_null())
            })
        };
        let spare = chain.first().is_some_and(|root| root.id != BASE_ID)
            && needed_mips().iter().all(|key| sets(key));
        Self::tables_of(chain, subtype).skip(usize::from(spare))
    }

    /// Profile from presets alone (no config, rules, analysis or overrides). Used by tests and `presets show`.
    pub fn profile(
        &self,
        id: &str,
        target: Target,
        subtype: Subtype,
    ) -> Result<Profile, PresetError> {
        let mut doc = Value::Object(Map::new());
        for t in Self::tables_of(&self.chain(id)?, subtype) {
            merge_json(&mut doc, &t.settings(subtype));
        }
        finish_profile(doc, target, subtype)
    }
}

/// One sub-type's profile document before identity fields: the chain's layers, then each config's defaults and its
/// `[subtypes]` table for `st`.
pub fn chain_doc(chain: &[&PresetFile], configs: &[&ConfigFile], st: Subtype) -> Value {
    let mut doc = Value::Object(Map::new());
    for t in PresetRegistry::tables_of(chain, st) {
        merge_json(&mut doc, &t.settings(st));
    }
    for c in configs {
        merge_json(&mut doc, &general_settings(st, &c.defaults));
        if let Some(s) = c.subtypes.get(&st.text_key()) {
            merge_json(&mut doc, s);
        }
    }
    doc
}

/// The profile fields a defaults table can't set, and why (backlog T10/T11): `finish_profile` overwrites `subtype`,
/// `target` and `category`, and the planner sets the others in memory.
pub(crate) const PLANNER_KEYS: [(&str, &str); 8] = [
    ("type_sha256", "the type file supplies its hash"),
    ("subtype", "it has no effect there"),
    ("target", "it has no effect there"),
    ("category", "it has no effect there"),
    (
        "resize_reference",
        "Tessalith sets it itself, and a hand-written value skews the size checks",
    ),
    (
        "edge_evidence",
        "Tessalith sets it from the scan; write mips.edge to decide an edge yourself",
    ),
    ("source_reread", "Tessalith sets it from the source file"),
    (
        "format_requested",
        "the planner records it from the resolved format request",
    ),
];

/// Refuses a [`PLANNER_KEYS`] field in `table`, which `at` names.
fn check_planner_keys(at: impl fmt::Display, table: &Value) -> Result<(), PresetError> {
    match PLANNER_KEYS
        .iter()
        .find(|(key, _)| table.get(key).is_some())
    {
        Some((key, why)) => Err(PresetError::Invalid(format!(
            "{at}: '{key}': {why}; remove it"
        ))),
        None => Ok(()),
    }
}

/// The part of [`check_chain`] that `st`'s settings alone need, for a command that reads no other type: every table of
/// `chain` that reaches it, and the profile they give.
pub fn check_type(chain: &[&PresetFile], target: Target, st: Subtype) -> Result<(), PresetError> {
    for t in PresetRegistry::tables_of(chain, st) {
        check_planner_keys(format_args!("preset '{}'", t.preset), t.patch)?;
    }
    finish_profile(chain_doc(chain, &[], st), target, st).map(|_| ())
}

/// Spec §3/§4/§8, audit EC-6 (Note BJ): the checks the batch and the GUI preset creator share. Every rule of `chain` and
/// of `configs` compiles its glob (audit #7), leaves `subtype` out of its overrides (EC-4) and names only known
/// fields; every sub-type's profile ([`chain_doc`]) deserialises under `target`, alone and with each rule applied.
pub fn check_chain(
    chain: &[&PresetFile],
    configs: &[&ConfigFile],
    target: Target,
) -> Result<(), PresetError> {
    check_chain_for(chain, configs, target, Subtype::ALL)
}

pub(crate) fn check_chain_for(
    chain: &[&PresetFile],
    configs: &[&ConfigFile],
    target: Target,
    types: impl IntoIterator<Item = Subtype>,
) -> Result<(), PresetError> {
    let invalid = PresetError::Invalid;
    let none = BTreeMap::new();
    let tables = chain
        .iter()
        .map(|p| {
            let at = format!("preset '{}'", p.id);
            (at, &p.defaults, &p.categories, &p.subtypes)
        })
        .chain(
            configs
                .iter()
                .map(|c| ("config".to_string(), &c.defaults, &none, &c.subtypes)),
        );
    for (at, defaults, categories, subtypes) in tables {
        check_planner_keys(format_args!("{at} [defaults]"), defaults)?;
        for (c, v) in categories {
            check_planner_keys(format_args!("{at} [categories.{}]", c.id()), v)?;
        }
        for (st, v) in subtypes {
            check_planner_keys(format_args!("{at} [subtypes.{}]", st.id()), v)?;
        }
    }
    let rules: Vec<(String, &Rule)> = chain
        .iter()
        .flat_map(|p| {
            p.rules
                .iter()
                .enumerate()
                .map(|(i, r)| (format!("preset '{}' rule #{}", p.id, r.at.unwrap_or(i)), r))
        })
        .chain(configs.iter().flat_map(|c| {
            c.rules
                .iter()
                .enumerate()
                .map(|(i, r)| (format!("config rule #{}", r.at.unwrap_or(i)), r))
        }))
        .collect();
    for (at, r) in &rules {
        if let Some(g) = &r.matcher.glob {
            crate::policy::compile_glob(g).map_err(|e| invalid(format!("{at}: {e}")))?;
        }
        if r.overrides.get("subtype").is_some() {
            return Err(invalid(format!("{at}: {SUBTYPE_IN_OVERRIDES}")));
        }
        let mut paths = vec![];
        leaf_paths(&r.overrides, "", &mut paths);
        if let Some(f) = paths
            .iter()
            .find(|f| !crate::overrides::FIELD_PATHS.contains(&f.as_str()))
        {
            return Err(invalid(format!("{at}: unknown field '{f}'")));
        }
    }
    let id = chain.last().map_or("", |p| p.id.as_str());
    for st in types {
        let doc = chain_doc(chain, configs, st);
        finish_profile(doc.clone(), target, st)
            .map_err(|e| invalid(format!("preset '{id}', {} under {target:?}: {e}", st.id())))?;
        for (at, r) in &rules {
            let mut d = doc.clone();
            merge_json(&mut d, &r.overrides);
            finish_profile(d, target, st)
                .map_err(|e| invalid(format!("{at}, {} under {target:?}: {e}", st.id())))?;
        }
    }
    Ok(())
}

/// Insert identity fields and deserialise; errors name the offending field.
pub fn finish_profile(
    mut doc: Value,
    target: Target,
    subtype: Subtype,
) -> Result<Profile, PresetError> {
    merge_json(
        &mut doc,
        &serde_json::json!({ "target": target, "subtype": subtype, "category": subtype.category() }),
    );
    let mut profile: Profile =
        serde_json::from_value(doc).map_err(|e| PresetError::Invalid(e.to_string()))?;
    // JSON carries only the id. Keep the immutable handle that built these layers.
    profile.subtype = subtype;
    profile.type_sha256 = subtype.definition().map(|d| d.sha256.clone());
    Ok(profile)
}
