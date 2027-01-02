//! Published JSON Schemas (spec §2 `schema/`, §3): generated from the Rust types so they cannot drift.
//!
//! The committed files in `schema/` are exactly [`schema_json`]'s output; `tests/schemas.rs` regenerates them
//! and compares byte for byte, so a type change without a schema update fails CI. Output is deterministic
//! (object keys sorted, LF line endings, one trailing newline). The one exception is [`SchemaKind::Project`]: the GUI
//! reads that file, so its generator is there (`gui::pgp::project_schema`), and this crate includes the committed text.
use crate::config::Profile;
use crate::events::EngineEvent;
use crate::manifest::ManifestRecord;
use crate::presets::{ConfigFile, PresetFile};
use crate::publish::{observe, publish, Claim, NotWritten, Outcome};
use crate::reports::{DdsInfo, DdsValidation};
use serde_json::{Map, Value};
use std::fmt;
use std::path::Path;
use std::str::FromStr;

/// One published schema, or `All` of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaKind {
    All,
    Profile,
    Preset,
    Config,
    /// `sdc-project.toml`, which only the GUI reads.
    Project,
    /// One line of `--json` output of `convert` (and the plan events of `inspect`).
    Event,
    /// One line of `<output_root>/_sdc/manifest.jsonl`.
    Manifest,
    /// One `dds_info` object of `sdc inspect --json`.
    DdsInfo,
    /// One `dds_validation` object of `sdc validate --json`.
    DdsValidation,
}

impl SchemaKind {
    /// Every kind that has a schema file (everything but `All`), in publication order.
    pub const FILES: [SchemaKind; 8] = [
        SchemaKind::Profile,
        SchemaKind::Preset,
        SchemaKind::Config,
        SchemaKind::Project,
        SchemaKind::Event,
        SchemaKind::Manifest,
        SchemaKind::DdsInfo,
        SchemaKind::DdsValidation,
    ];

    /// The name used on the command line and in the file name (`<name>.schema.json`).
    pub fn name(self) -> &'static str {
        match self {
            SchemaKind::All => "all",
            SchemaKind::Profile => "profile",
            SchemaKind::Preset => "preset",
            SchemaKind::Config => "config",
            SchemaKind::Project => "project",
            SchemaKind::Event => "event",
            SchemaKind::Manifest => "manifest",
            SchemaKind::DdsInfo => "dds-info",
            SchemaKind::DdsValidation => "dds-validation",
        }
    }

    /// `<name>.schema.json`.
    pub fn file_name(self) -> String {
        format!("{}.schema.json", self.name())
    }
}

impl fmt::Display for SchemaKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for SchemaKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        std::iter::once(SchemaKind::All)
            .chain(SchemaKind::FILES)
            .find(|k| k.name() == s)
            .ok_or_else(|| format!("unknown schema '{s}'"))
    }
}

/// `v` with every object's keys in sorted order, whatever order or map type the generator used.
fn sorted(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut entries: Vec<(String, Value)> =
                m.into_iter().map(|(k, v)| (k, sorted(v))).collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().collect::<Map<_, _>>())
        }
        Value::Array(a) => Value::Array(a.into_iter().map(sorted).collect()),
        other => other,
    }
}

fn schema_value(kind: SchemaKind) -> Value {
    let schema = match kind {
        SchemaKind::Profile => serde_json::to_value(schemars::schema_for!(Profile)),
        SchemaKind::Preset => serde_json::to_value(preset_schema()),
        SchemaKind::Config => {
            let mut schema = schemars::schema_for!(ConfigFile);
            schema
                .pointer_mut("/$defs/RuleMatch/properties")
                .and_then(Value::as_object_mut)
                .expect("config rule conditions")
                .remove("bc6h_closer");
            serde_json::to_value(schema)
        }
        SchemaKind::Project => {
            serde_json::from_str(include_str!("../../../schema/project.schema.json"))
        }
        SchemaKind::Event => serde_json::to_value(schemars::schema_for!(EngineEvent)),
        SchemaKind::Manifest => serde_json::to_value(schemars::schema_for!(ManifestRecord)),
        SchemaKind::DdsInfo => serde_json::to_value(schemars::schema_for!(DdsInfo)),
        SchemaKind::DdsValidation => serde_json::to_value(schemars::schema_for!(DdsValidation)),
        SchemaKind::All => {
            return Value::Object(
                SchemaKind::FILES
                    .iter()
                    .map(|k| (k.name().to_string(), schema_value(*k)))
                    .collect(),
            )
        }
    };
    sorted(schema.expect("a schema is plain JSON"))
}

/// The preset schema. No settings table in it offers what the engine decides itself, which a preset is refused for.
fn preset_schema() -> schemars::Schema {
    let mut schema = schemars::schema_for!(PresetFile);
    for name in ["PresetDefaults", "PartialProfile", "RuleOverrides"] {
        let settings = schema.pointer_mut(&format!("/$defs/{name}/properties"));
        let settings = settings.and_then(Value::as_object_mut);
        let settings = settings.expect("a table of settings");
        for key in ["target", "category", "subtype"] {
            settings.remove(key);
        }
    }
    schema
}

/// The schema as pretty-printed JSON with a trailing newline. `All` gives one object holding every schema by
/// name; the published files are the individual kinds.
pub fn schema_json(kind: SchemaKind) -> String {
    let mut text = serde_json::to_string_pretty(&schema_value(kind)).expect("a schema serialises");
    text.push('\n');
    text
}

/// What [`write_all`] and [`write_one`] did: the files kept (a schema file has no record, so one that differs from the
/// generated text is not Tessalith's to replace without `overwrite`, P3), and the I/O error that stopped the run, if any.
#[derive(Debug, Default)]
pub struct SchemaWrite {
    pub kept: Vec<NotWritten>,
    pub error: Option<std::io::Error>,
}

/// Writes `kind`'s schema file into `dir` (created if missing) through `publish`: a byte-identical file is adopted, a
/// differing one is kept and returned unless `overwrite`. A folder at the destination is an error naming it.
pub fn write_one(
    dir: &Path,
    kind: SchemaKind,
    overwrite: bool,
) -> std::io::Result<Option<NotWritten>> {
    write_one_with(dir, kind, overwrite, || schema_json(kind))
}

/// `write_one` with the generator passed in, so a test can act while the schema is being generated.
fn write_one_with(
    dir: &Path,
    kind: SchemaKind,
    overwrite: bool,
    generate: impl FnOnce() -> String,
) -> std::io::Result<Option<NotWritten>> {
    std::fs::create_dir_all(dir)?;
    let claim = Claim {
        any: overwrite,
        ..Claim::default()
    };
    // FS-T1/C4: look at the destination before generating, so a file that appears meanwhile is not taken for one that was
    // there to replace.
    let dest = dir.join(kind.file_name());
    let first = observe(&dest);
    match publish(&dest, generate().as_bytes(), &claim, Some(first))? {
        Outcome::Done { .. } => Ok(None),
        Outcome::NotWritten(nw) => Ok(Some(nw)),
    }
}

/// Writes `<name>.schema.json` for every kind into `dir` (created if missing). A refusal is listed and the run goes
/// on; the first I/O error stops it with the list so far kept.
pub fn write_all(dir: &Path, overwrite: bool) -> SchemaWrite {
    let mut done = SchemaWrite::default();
    for kind in SchemaKind::FILES {
        match write_one(dir, kind, overwrite) {
            Ok(kept) => done.kept.extend(kept),
            Err(e) => {
                done.error = Some(e);
                break;
            }
        }
    }
    done
}

/// The `#/$defs/` prefix of the generator's references.
fn defs_prefix(gen: &schemars::SchemaGenerator) -> String {
    let path = &gen.settings().definitions_path;
    format!("#{}/", path.trim_end_matches('/'))
}

/// `Partial<name>`: a copy of definition `name` with every `required` list removed, and every object definition it
/// refers to likewise replaced by its `Partial` copy. A definition without `properties` (an enum) is shared, not
/// copied. Returns the name to refer to.
fn partial_def(defs: &mut Map<String, Value>, prefix: &str, name: &str) -> String {
    let partial = format!("Partial{name}");
    if defs.contains_key(&partial) {
        return partial;
    }
    let Some(mut def) = defs.get(name).cloned() else {
        return name.to_string();
    };
    if def.get("properties").is_none() {
        return name.to_string();
    }
    // Reserve the name first so a self-referential definition terminates.
    defs.insert(partial.clone(), Value::Null);
    fn walk(v: &mut Value, defs: &mut Map<String, Value>, prefix: &str) {
        match v {
            Value::Object(m) => {
                if m.get("required").is_some_and(Value::is_array) {
                    m.remove("required");
                }
                let target = m
                    .get("$ref")
                    .and_then(Value::as_str)
                    .and_then(|r| r.strip_prefix(prefix))
                    .map(str::to_string);
                if let Some(target) = target {
                    let new = partial_def(defs, prefix, &target);
                    m.insert("$ref".into(), Value::String(format!("{prefix}{new}")));
                }
                m.values_mut().for_each(|c| walk(c, defs, prefix));
            }
            Value::Array(a) => a.iter_mut().for_each(|c| walk(c, defs, prefix)),
            _ => {}
        }
    }
    walk(&mut def, defs, prefix);
    defs.insert(partial.clone(), def);
    partial
}

/// A partial `Profile`: the `Profile` schema with every `required` list removed, in the definitions it refers to
/// too (plan M3 carried "partial-Profile schema"). Returned as a `$ref` to the `PartialProfile` definition.
pub fn partial_profile_schema(gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let prefix = defs_prefix(gen);
    // Registers `Profile` and what it refers to in the generator's definitions.
    gen.subschema_for::<Profile>();
    let mut defs = gen.definitions().clone();
    let name = partial_def(&mut defs, &prefix, "Profile");
    // Notes FM44 and NH: planner-written fields are excluded from both definitions in the authoring schemas.
    for def in [name.as_str(), "Profile"] {
        if let Some(Value::Object(props)) = defs.get_mut(def).and_then(|d| d.get_mut("properties"))
        {
            props.remove("resize_reference");
            props.remove("format_requested");
            props.remove("edge_evidence");
            props.remove("source_reread");
            props.remove("type_sha256");
        }
    }
    // Only `edge_evidence` referred to it.
    defs.remove("EdgeEvidence");
    defs.remove("PartialEdgeEvidence");
    // Note LR: a settings table may write the channel guard's A as `encoder.channel_guard.a`; the loader moves it to
    // `alpha.exact_opaque` (`overrides::alias_channel_guard_a`), so a profile has no `a`.
    if let Some(Value::Object(props)) = defs
        .get_mut("PartialChannelGuard")
        .and_then(|d| d.get_mut("properties"))
    {
        props.insert(
            "a".into(),
            serde_json::json!({
                "description": "The channel guard's A: the same setting as `alpha.exact_opaque` (set one of the two).",
                "type": "boolean"
            }),
        );
    }
    *gen.definitions_mut() = defs;
    schemars::json_schema!({ "$ref": format!("{prefix}{name}") })
}

/// `[defaults]`: a partial profile without `packing.fill`, which only a type or a file can set (Note FM16).
pub fn defaults_schema(gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let prefix = defs_prefix(gen);
    partial_profile_schema(gen);
    let defs = gen.definitions_mut();
    let mut packing = defs.get("PartialPackingSpec").cloned().unwrap_or_default();
    if let Some(Value::Object(props)) = packing.get_mut("properties") {
        props.remove("fill");
    }
    defs.insert("DefaultsPackingSpec".into(), packing);
    let mut def = defs.get("PartialProfile").cloned().unwrap_or_default();
    def["properties"]["packing"]["$ref"] = format!("{prefix}DefaultsPackingSpec").into();
    defs.insert("Defaults".into(), def);
    schemars::json_schema!({ "$ref": format!("{prefix}Defaults") })
}

/// A preset's `[defaults]`: as a config's, without `mips`, which a preset sets per category at most (Note RC).
pub fn preset_defaults_schema(gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let prefix = defs_prefix(gen);
    defaults_schema(gen);
    let defs = gen.definitions_mut();
    let mut def = defs.remove("Defaults").unwrap_or_default();
    if let Some(Value::Object(props)) = def.get_mut("properties") {
        props.remove("mips");
    }
    defs.insert("PresetDefaults".into(), def);
    schemars::json_schema!({ "$ref": format!("{prefix}PresetDefaults") })
}

/// Points `props.mips` at `FileMipSpec`, a copy of `PartialMipSpec` without `alpha_filter` (Note NQ5): `[files]`
/// entries and `[[rules]]` overrides refuse that key (it is no `FIELD_PATHS` entry), so their schemas do not offer it.
fn without_alpha_filter(gen: &mut schemars::SchemaGenerator, props: &mut Map<String, Value>) {
    let prefix = defs_prefix(gen);
    let defs = gen.definitions_mut();
    if !defs.contains_key("FileMipSpec") {
        let mut spec = defs.get("PartialMipSpec").cloned().unwrap_or_default();
        if let Some(Value::Object(p)) = spec.get_mut("properties") {
            p.remove("alpha_filter");
        }
        defs.insert("FileMipSpec".into(), spec);
    }
    if let Some(Value::Object(mips)) = props.get_mut("mips") {
        mips.insert("$ref".into(), Value::String(format!("{prefix}FileMipSpec")));
    }
}

/// A rule's `overrides`: a partial profile without `mips.alpha_filter`.
pub fn rule_overrides_schema(gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let prefix = defs_prefix(gen);
    partial_profile_schema(gen);
    let mut def = gen
        .definitions()
        .get("PartialProfile")
        .cloned()
        .unwrap_or_default();
    if let Some(Value::Object(props)) = def.get_mut("properties") {
        without_alpha_filter(gen, props);
    }
    gen.definitions_mut().insert("RuleOverrides".into(), def);
    schemars::json_schema!({ "$ref": format!("{prefix}RuleOverrides") })
}

/// `subtypes`: sub-type id → partial profile.
pub fn subtypes_schema(gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let profile = partial_profile_schema(gen);
    schemars::json_schema!({"type":"object","propertyNames":{"pattern":crate::shader::SetShader::ID_PATTERN},"additionalProperties":profile})
}

/// `categories`: category id → partial profile.
pub fn categories_schema(gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
    partial_profiles_by::<crate::config::PresetCategory>(gen)
}

/// A table with a partial profile under each name of the unit enum `K`, and no other key.
fn partial_profiles_by<K: schemars::JsonSchema>(
    gen: &mut schemars::SchemaGenerator,
) -> schemars::Schema {
    let partial = partial_profile_schema(gen);
    let mut s = gen.subschema_for::<std::collections::BTreeMap<K, Value>>();
    if let Some(Value::Object(props)) = s.ensure_object().get_mut("properties") {
        props
            .values_mut()
            .for_each(|p| *p = partial.as_value().clone());
    }
    s
}

/// `[files]`: key → partial profile plus `allow` (a list of codes). The entry is its own definition because a
/// profile rejects unknown fields; the identity fields `target` and `category` are not settable per file.
pub fn files_table_schema(gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let prefix = defs_prefix(gen);
    partial_profile_schema(gen);
    let mut entry = gen
        .definitions()
        .get("PartialProfile")
        .cloned()
        .unwrap_or_default();
    if let Some(Value::Object(props)) = entry.get_mut("properties") {
        without_alpha_filter(gen, props);
        props.remove("target");
        props.remove("category");
        props.insert(
            "allow".into(),
            serde_json::json!({
                "description": "Codes acknowledged for this file only, e.g. [\"DIM-NPOT\"].",
                "type": "array",
                "items": { "type": "string" }
            }),
        );
        // Audit #17 (Note BC): the per-file selectors the loader accepts (`overrides::is_selector`).
        props.insert(
            crate::overrides::REENCODE_FIELD.into(),
            serde_json::json!({
                "description": "Re-encode this DDS input (DECISIONS S6).",
                "type": "boolean"
            }),
        );
        // Note DY: the helper-texture selectors.
        let roles: Vec<String> = crate::helper::HelperRole::all()
            .iter()
            .map(|r| r.id())
            .collect();
        let targets: Vec<String> = crate::helper::FillTarget::all()
            .iter()
            .map(|t| t.id())
            .collect();
        let read = gen.subschema_for::<crate::helper::HelperRead>();
        props.insert(
            "helper".into(),
            serde_json::json!({
                "description": "Helper texture: a grey map that fills a channel of another output of its set (Note DY).",
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "role": {
                        "description": "What the file is as a helper; `none` converts it on its own.",
                        "type": "string",
                        "enum": roles
                    },
                    "fills": {
                        "description": "The channels it fills; [] = not used.",
                        "type": "array",
                        "items": { "type": "string", "enum": targets }
                    },
                    "read": read.to_value(),
                    "invert": {
                        "description": "Store 1 - x.",
                        "type": "boolean"
                    }
                }
            }),
        );
    }
    gen.definitions_mut().insert("FileEntry".into(), entry);
    schemars::json_schema!({
        "type": "object",
        "additionalProperties": { "$ref": format!("{prefix}FileEntry") }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::publish::NotWrittenReason;

    /// FS-T1/C4: the destination is observed before the schema is generated, so a file another tool creates during
    /// generation is kept even under `overwrite`. Catches an observation taken after generation (it would see the new
    /// file as an existing, replaceable one and write over it).
    #[test]
    fn a_file_that_appears_during_generation_is_kept_even_with_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join(SchemaKind::Profile.file_name());
        let nw = write_one_with(dir.path(), SchemaKind::Profile, true, || {
            std::fs::write(&dest, b"{\"hand\": true}").unwrap();
            schema_json(SchemaKind::Profile)
        })
        .unwrap()
        .expect("kept");
        assert_eq!(nw.reason, NotWrittenReason::AppearedDuringExport);
        assert_eq!(std::fs::read(&dest).unwrap(), b"{\"hand\": true}");
    }
}
