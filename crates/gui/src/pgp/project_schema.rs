//! The one list of the keys `sdc-project.toml` can hold (Note PX16), what each takes, and the published schema made from it.
//! A key with a table of its own (`RESERVED`, `KEYS`, `FEATURE_KEYS`, the field tables of the CS PBR, complex material,
//! XPMF and skin files) comes from there; `[project]`, `[[groups]]` and the fixed blocks are named here, as `sets_doc` reads
//! them.
use super::schema::{spec, Group, KeyKind, KeySpec, KEYS, NOT_EXPOSED};
use super::settings::{mesh_fallback, rgb_valid, FEATURE_KEYS, MESH_FALLBACK_KEYS, MESH_VALUE};
use crate::model::cm_json::{self, CmKey, CmKind};
use crate::model::cs_pbr::{self, FieldKind, GLINT_FIELDS, UNSYNCED};
use crate::model::sections::SECTION_KEYS;
use crate::model::sets::{check_output_name, LAST_GAME_SLOT, LAST_SLOT};
use crate::model::skin::{self, skin_value_problem, SkinField};
use crate::model::xpmf_json;
use crate::sets_doc::{diffuse_type, slot_no, PackFamily, SlotRef, HASH_KEYS, LAST_SHA, RESERVED};
use engine::config::Subtype;
use engine::shader::SetShader;
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

/// One key of `sdc-project.toml`.
#[derive(Debug, Clone)]
pub struct ProjectKey {
    /// The table that holds the key, named from the top without list positions: "" is the file itself, "sets" one
    /// `[[sets]]` table, "sets.glint" the `glint` in it.
    pub table: &'static str,
    pub name: &'static str,
    pub value: ValueKind,
    /// A record of Tessalith's own, which nobody writes by hand.
    pub written_by_tessalith: bool,
    /// An export can't go on without the key when its value is unusable: a reader takes it for what is in a set, a path, an
    /// exclusion, or whether a file or an entry is written. For a table this is about the table itself, not its keys.
    pub stops: bool,
}

/// What a key takes. The schema and [`ProjectKey::accepts`] both go by this.
#[derive(Debug, Clone)]
pub enum ValueKind {
    /// A table; its keys are the entries of [`keys`] with this `table`.
    Table(&'static str),
    /// A table that is left out unless it holds one of its keys (`glintParameters`).
    TableWithAKey(&'static str),
    /// A list of tables, each with the entries of [`keys`] with this `table`.
    Tables(&'static str),
    Bool,
    /// `true` alone: the reader takes the key for `true` whatever it says.
    True,
    Text,
    /// A text without which the table is not read at all.
    Id,
    Texts,
    /// One of these words.
    Choice(Vec<&'static str>),
    Shader,
    /// A list of `slot1` up to this number.
    Slots(u8),
    /// A file name that can take a map suffix; empty is none.
    OutputName,
    /// Any name → text.
    TextMap,
    /// `auto_skin`: any name → a diffuse's type, or "".
    SkinTypes,
    /// `auto_type`: any name → `now` with `before` or `inferred`, each a diffuse's type.
    TypeRecords,
    /// `intended`: a list of tables with `code`, `subject` and `sentence`.
    Marks,
    /// A line of `slot_links`: the texture a slot follows, and the path it was stored with. Judged as a whole, as it is read.
    SlotLink,
    Pgp(&'static KeySpec),
    Cs(&'static cs_pbr::Field),
    Cm(&'static CmKey),
    Xpmf(&'static xpmf_json::Field),
    Skin(&'static SkinField),
}
use ValueKind as V;

const SLOTS: [&str; LAST_SLOT as usize] = [
    "slot1", "slot2", "slot3", "slot4", "slot5", "slot6", "slot7", "slot8", "slot9", "slot10",
];

/// Every key, table by table.
pub fn keys() -> &'static [ProjectKey] {
    static LIST: OnceLock<Vec<ProjectKey>> = OnceLock::new();
    LIST.get_or_init(list)
}

/// The key that a reader takes `name` in `table` for: by its own name, by another spelling of a slot's number in `borrow`,
/// `txst` and `slot_links` (`slot02`), or as a set's dotted PGPatcher key in quotes (`"glint.screen_space_scale"`). Of two spellings of a
/// slot in one table the last that can be read counts.
pub fn find(table: &str, name: &str) -> Option<&'static ProjectKey> {
    let listed = |table: &str, name: &str| keys_of(table).find(|k| k.name == name);
    listed(table, name).or_else(|| match table {
        "sets.borrow" | "sets.txst" | "sets.slot_links" => {
            let at = usize::from(slot_no(name)?).checked_sub(1)?;
            listed(table, SLOTS.get(at)?)
        }
        "sets" => {
            let (block, name) = spec(name)?.key.split_once('.')?;
            listed(&format!("sets.{block}"), name)
        }
        _ => None,
    })
}

fn keys_of(table: &str) -> impl Iterator<Item = &'static ProjectKey> + '_ {
    keys().iter().filter(move |k| k.table == table)
}

fn list() -> Vec<ProjectKey> {
    let mut out = vec![];
    let mut add = |table, name, value, stops| {
        out.push(ProjectKey {
            table,
            name,
            value,
            written_by_tessalith: false,
            stops,
        });
    };

    add("", "project", V::Table("project"), true);
    for name in ["sets", "groups", "pgp_sections"] {
        add("", name, V::Tables(name), true);
    }

    for name in ["export_folder", "also_location", "json_name", "target_mod"] {
        add("project", name, V::Text, true);
    }
    add("project", "no_set", V::Texts, true);
    add("project", "export_without_review", V::Bool, false);
    // The first set in it that uses a shared normal names that file.
    add("project", "order", V::Texts, true);
    add("project", "intended", V::Marks, false);

    for name in RESERVED {
        let value = match name {
            "id" => V::Id,
            "created" => V::Bool,
            "renamed_from" => V::Text,
            "add" | "remove" | "share" => V::Texts,
            "borrow" => V::Table("sets.borrow"),
            "shader" => V::Shader,
            "lock" | "no_fill" => V::Slots(LAST_SLOT),
            "output_name" => V::OutputName,
            "txst" => V::Table("sets.txst"),
            "cs_txst" => V::Table("sets.cs_txst"),
            "cs_mato" => V::Table("sets.cs_mato"),
            "cm" => V::Table("sets.cm"),
            "xpmf" => V::Table("sets.xpmf"),
            "skin" => V::Table("sets.skin"),
            "slot_links" => V::Table("sets.slot_links"),
            _ => unreachable!("{name} is reserved in [[sets]] but has no kind here"),
        };
        add("sets", name, value, true);
    }
    for k in KEYS {
        let (table, name) = match k.key.split_once('.') {
            Some(("glint", name)) => ("sets.glint", name),
            Some((_, name)) => ("sets.fuzz", name),
            None => ("sets", k.key),
        };
        let value = match k.key {
            "glint" => V::Table("sets.glint"),
            "fuzz" => V::Table("sets.fuzz"),
            _ => V::Pgp(k),
        };
        // A lock keeps a borrowed file's path out of the entry.
        let stops = matches!(k.group, Group::Match | Group::Slots | Group::Locks);
        add(table, name, value, stops);
    }
    for (_, name) in FEATURE_KEYS.iter().filter(|(_, k)| spec(k).is_none()) {
        add("sets", name, V::Bool, false);
    }
    // Older matches, which only the lookup in the mesh scan still reads (`cs_pbr::set_key`). An unusable `texture` or
    // `match_diffuse` hides the set's own match there, and without a match statics Auto writes the entry with no scan. An
    // unusable `match_normal` is passed over. `delete` is a section's.
    for name in NOT_EXPOSED.iter().filter(|k| **k != "delete") {
        add("sets", name, V::Text, *name != "match_normal");
    }

    for name in SLOTS {
        add("sets.borrow", name, V::Text, true);
    }
    for name in ["plugin", "formid", "edid", "base"] {
        add("sets.txst", name, V::Text, true);
    }
    for name in &SLOTS[..usize::from(LAST_GAME_SLOT)] {
        add("sets.txst", name, V::Text, true);
        add("sets.slot_links", name, V::SlotLink, true);
    }
    for (kind, table, glint) in [
        (
            cs_pbr::Kind::Txst,
            "sets.cs_txst",
            "sets.cs_txst.glintParameters",
        ),
        (
            cs_pbr::Kind::Mato,
            "sets.cs_mato",
            "sets.cs_mato.glintParameters",
        ),
    ] {
        add(table, "edids", V::Texts, true);
        add(table, "template", V::Text, true);
        let statics = vec!["auto", "always", "never"];
        add(table, "statics", V::Choice(statics), true);
        add(table, UNSYNCED, V::Texts, false);
        for f in cs_pbr::fields(kind) {
            let value = match f.kind {
                FieldKind::Glint => V::TableWithAKey(glint),
                _ => V::Cs(f),
            };
            add(table, f.name, value, false);
        }
        add(glint, "enabled", V::Bool, false);
        for f in &GLINT_FIELDS {
            add(glint, f.name, V::Cs(f), false);
        }
    }
    add("sets.cm", "export", V::Bool, true);
    for k in cm_json::KEYS.iter().chain(cm_json::key("disabled")) {
        add("sets.cm", k.name, V::Cm(k), false);
    }
    for f in xpmf_json::FIELDS {
        // Without its `editorIds`, or with a texture that isn't on disk, a profile is not written; the other lists say
        // which records and meshes it leaves alone.
        use xpmf_json::FieldKind::{Patterns, Texture};
        let stops = matches!(f.kind, Patterns | Texture);
        add("sets.xpmf", f.key, V::Xpmf(f), stops);
    }
    for f in &skin::FIELDS {
        add("sets.skin", f.key, V::Skin(f), false);
    }

    add("groups", "name", V::Id, true);
    add("groups", "sets", V::Texts, true);
    add("groups", "excluded", V::Bool, true);
    for name in SECTION_KEYS {
        let value = if name == "delete" { V::True } else { V::Text };
        add("pgp_sections", name, value, true);
    }

    let own = [
        ("auto_pbr", V::Texts),
        ("auto_data", V::Texts),
        ("auto_normal", V::TextMap),
        ("auto_suggested", V::TextMap),
        ("auto_recipe", V::TextMap),
        ("auto_skin", V::SkinTypes),
        ("auto_type", V::TypeRecords),
    ];
    let hashes = HASH_KEYS.map(|name| match name {
        LAST_SHA => (name, V::Text),
        _ => (name, V::TextMap),
    });
    let own = own.into_iter().chain(hashes);
    out.extend(own.map(|(name, value)| ProjectKey {
        table: "project",
        name,
        value,
        written_by_tessalith: true,
        stops: false,
    }));
    out
}

fn is(ok: bool, what: &str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!("not {what}"))
    }
}

fn all_texts(v: &Value) -> bool {
    v.as_array().is_some_and(|a| a.iter().all(Value::is_string))
}

/// The types that a record of `auto_skin` and `auto_type` can name.
fn diffuse_types() -> Vec<&'static str> {
    let words = Subtype::ALL.map(Subtype::id);
    words
        .into_iter()
        .filter(|w| diffuse_type(w).is_some())
        .collect()
}

/// `v` as a table that has its `Id`, with every key of `table` it holds taken by that key's own rule. An unknown key is no
/// fault of the table.
fn table_takes(table: &str, v: &Value) -> Result<(), String> {
    let o = v.as_object().ok_or("not a table")?;
    for (name, x) in o {
        if let Some(k) = find(table, name) {
            k.accepts(x).map_err(|why| format!("{name}: {why}"))?;
        }
    }
    let id = keys_of(table).find(|k| matches!(k.value, V::Id));
    match id.filter(|k| !o.contains_key(k.name)) {
        Some(k) => Err(format!("no {}", k.name)),
        None => Ok(()),
    }
}

/// By the rule of `xpmf_json::profile`, which drops an empty value as "XPMF's default" whatever the key takes.
fn xpmf_takes(kind: xpmf_json::FieldKind, v: &Value) -> Result<(), String> {
    use xpmf_json::FieldKind::{Bool, Number, Patterns, Text, Texture};
    if v.is_null() || *v == json!("") || *v == json!([]) {
        return Ok(());
    }
    match kind {
        Bool => is(v.is_boolean(), "true or false"),
        Text | Texture => is(v.is_string(), "a text"),
        Patterns => is(all_texts(v), "a list of texts"),
        Number {
            min,
            max,
            exclusive_min,
        } => {
            let x = v.as_f64().ok_or("not a number")?;
            if x < min || (exclusive_min && x == min) {
                let than = if exclusive_min { "above" } else { "at least" };
                Err(format!("{x}, must be {than} {min}"))
            } else {
                max.filter(|max| x > *max)
                    .map_or(Ok(()), |max| Err(format!("{x}, must be at most {max}")))
            }
        }
    }
}

impl ProjectKey {
    /// Whether the key's writer (its reader, for a key no file is written from) takes `v`, the raw value with everything in
    /// it; else what is wrong, to stand after the value. A PGPatcher number outside its range is taken, because the writer
    /// clamps it. What depends on more than this value (a path that can't be used, two features that exclude each other) is
    /// the export's to block.
    pub fn accepts(&self, v: &Value) -> Result<(), String> {
        match &self.value {
            V::Table(t) => table_takes(t, v),
            V::TableWithAKey(t) => {
                table_takes(t, v)?;
                let held = keys_of(t).any(|k| v.get(k.name).is_some());
                is(held, "a table with a known key")
            }
            V::Tables(t) => {
                let tables = v.as_array().ok_or("not a list of tables")?;
                tables.iter().try_for_each(|x| table_takes(t, x))
            }
            V::Bool => is(v.is_boolean(), "true or false"),
            V::True => is(*v == json!(true), "true"),
            V::Text | V::Id => is(v.is_string(), "a text"),
            V::Texts => is(all_texts(v), "a list of texts"),
            V::Shader => is(v.as_str().is_some_and(SetShader::valid_id), "a shader id"),
            V::Choice(words) => {
                let known = v.as_str().is_some_and(|s| words.contains(&s));
                is(known, &format!("one of {}", words.join(", ")))
            }
            V::Slots(last) => {
                let known = |v: &Value| {
                    v.as_str()
                        .and_then(slot_no)
                        .is_some_and(|n| (1..=*last).contains(&n))
                };
                let ok = v.as_array().is_some_and(|a| a.iter().all(known));
                is(ok, &format!("a list of slot1 to slot{last}"))
            }
            V::OutputName => match v.as_str().ok_or("not a text")? {
                "" => Ok(()),
                name => check_output_name(name),
            },
            V::TextMap => {
                let ok = v
                    .as_object()
                    .is_some_and(|o| o.values().all(Value::is_string));
                is(ok, "a table of texts")
            }
            V::SkinTypes => {
                let known = |x: &Value| {
                    x.as_str()
                        .is_some_and(|w| w.is_empty() || diffuse_type(w).is_some())
                };
                let ok = v.as_object().is_some_and(|o| o.values().all(known));
                is(ok, "a table of diffuse types")
            }
            V::TypeRecords => {
                let typed = |x: Option<&Value>| x?.as_str().and_then(diffuse_type);
                let record = |r: &Value| {
                    let was = r.get("before").or(r.get("inferred"));
                    typed(r.get("now")).is_some() && typed(was).is_some()
                };
                let ok = v.as_object().is_some_and(|o| o.values().all(record));
                is(
                    ok,
                    "a table of now with before or inferred, each a diffuse type",
                )
            }
            V::Marks => {
                let mark = |m: &Value| {
                    let text = |k| m.get(k).is_some_and(Value::is_string);
                    ["code", "subject", "sentence"].into_iter().all(text)
                };
                let ok = v.as_array().is_some_and(|a| a.iter().all(mark));
                is(ok, "a list of code, subject and sentence")
            }
            V::SlotLink => {
                let link = SlotRef::read(|k| v.get(k)?.as_str());
                let what = "a table of path and either file, or set with pack (rmaos, p or m)";
                is(link.is_some(), what)
            }
            V::Pgp(k) if mesh_fallback(k.key, v) => Ok(()),
            V::Pgp(k) => match k.kind {
                KeyKind::OnlyTrue | KeyKind::Tri => is(v.is_boolean(), "true or false"),
                KeyKind::Number(_) => is(v.is_number(), "a number"),
                KeyKind::Text | KeyKind::Slot => is(v.is_string(), "a text"),
                KeyKind::Rgb | KeyKind::Rgba => is(rgb_valid(v), "a list of three numbers"),
                KeyKind::Object => is(v.is_object(), "a table"),
            },
            V::Cs(f) => is(cs_pbr::valid_value(f.kind, v), cs_what(f.kind)),
            V::Cm(k) => {
                let what = match k.kind {
                    CmKind::Bool => "true or false",
                    CmKind::Num => cs_what(FieldKind::Num),
                    CmKind::Rgb => cs_what(FieldKind::Rgb),
                };
                is(cm_json::valid(k.kind, v), what)
            }
            V::Xpmf(f) => xpmf_takes(f.kind, v),
            V::Skin(f) => skin_value_problem(f.key, v).map_or(Ok(()), Err),
        }
    }

    /// The key's schema: what to write. [`Self::accepts`] is wider where a reader or writer lets a thing pass: an unknown key
    /// in a table, `pack = "rfaos"`, an empty XPMF value of any kind, whatever follows a PGPatcher colour's third number, and the other
    /// spellings of [`find`] and of a slot in a list. It is stricter on `output_name`.
    fn schema(&self) -> Value {
        let text = || json!({ "type": "string" });
        let flag = || json!({ "type": "boolean" });
        let number = || json!({ "type": "number" });
        let numbers = |max: Option<u32>| {
            let mut s = json!({ "type": "array", "items": number(), "minItems": 3 });
            if let Some(max) = max {
                s["maxItems"] = max.into();
            }
            s
        };
        let texts = || json!({ "type": "array", "items": text() });
        let mut s = match &self.value {
            V::Table(t) => table_schema(t),
            V::TableWithAKey(t) => {
                let mut s = table_schema(t);
                s["minProperties"] = 1.into();
                s
            }
            V::Tables(t) => json!({ "type": "array", "items": table_schema(t) }),
            V::Bool => flag(),
            V::True => json!({ "const": true }),
            V::Text | V::Id | V::OutputName => text(),
            V::Texts => texts(),
            V::Shader => json!({ "type": "string", "pattern": SetShader::ID_PATTERN }),
            V::Choice(words) => json!({ "type": "string", "enum": words }),
            V::Slots(last) => json!({
                "type": "array",
                "items": { "type": "string", "enum": SLOTS[..usize::from(*last)] },
            }),
            V::TextMap => json!({ "type": "object", "additionalProperties": text() }),
            V::SkinTypes => {
                let mut words = diffuse_types();
                words.push("");
                json!({
                    "type": "object",
                    "additionalProperties": { "type": "string", "enum": words },
                })
            }
            V::TypeRecords => {
                let word = json!({ "type": "string", "enum": diffuse_types() });
                // Beside a `before`, the reader doesn't look at `inferred`.
                json!({
                    "type": "object",
                    "additionalProperties": {
                        "type": "object",
                        "properties": { "now": word, "before": word },
                        "required": ["now"],
                        "anyOf": [
                            { "required": ["before"] },
                            { "required": ["inferred"], "properties": { "inferred": word } },
                        ],
                    },
                })
            }
            V::Marks => json!({
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": { "code": text(), "subject": text(), "sentence": text() },
                    "required": ["code", "subject", "sentence"],
                },
            }),
            // Beside a `file`, the reader doesn't look at `set` and `pack`.
            V::SlotLink => json!({
                "type": "object",
                "properties": { "path": text() },
                "required": ["path"],
                "anyOf": [
                    { "required": ["file"], "properties": { "file": text() } },
                    {
                        "required": ["set", "pack"],
                        "properties": {
                            "set": text(),
                            "pack": { "type": "string", "enum": PackFamily::ALL.map(PackFamily::word) },
                        },
                    },
                ],
            }),
            V::Pgp(k) => {
                let own = match k.kind {
                    KeyKind::OnlyTrue | KeyKind::Tri => flag(),
                    KeyKind::Number(_) => number(),
                    KeyKind::Text | KeyKind::Slot => text(),
                    KeyKind::Rgb | KeyKind::Rgba => numbers(None),
                    KeyKind::Object => json!({ "type": "object" }),
                };
                if MESH_FALLBACK_KEYS.contains(&k.key) {
                    json!({ "anyOf": [own, { "type": "string", "enum": [MESH_VALUE] }] })
                } else {
                    own
                }
            }
            V::Cs(f) => match f.kind {
                FieldKind::Rgb => numbers(Some(3)),
                _ => number(),
            },
            V::Cm(k) => match k.kind {
                CmKind::Bool => flag(),
                CmKind::Num => number(),
                CmKind::Rgb => numbers(Some(3)),
            },
            V::Xpmf(f) => match f.kind {
                xpmf_json::FieldKind::Bool => flag(),
                xpmf_json::FieldKind::Text | xpmf_json::FieldKind::Texture => text(),
                xpmf_json::FieldKind::Patterns => texts(),
                xpmf_json::FieldKind::Number {
                    min,
                    max,
                    exclusive_min,
                } => {
                    let mut s = number();
                    if min.is_finite() {
                        let bound = if exclusive_min {
                            "exclusiveMinimum"
                        } else {
                            "minimum"
                        };
                        s[bound] = min.into();
                    }
                    if let Some(max) = max {
                        s["maximum"] = max.into();
                    }
                    s
                }
            },
            V::Skin(f) => match f.kind {
                skin::Kind::Num { default, lo, hi } => {
                    json!({ "type": "number", "minimum": lo, "maximum": hi, "default": default })
                }
                skin::Kind::Flag { default } => json!({ "type": "boolean", "default": default }),
            },
        };
        if let Some(d) = self.description() {
            s["description"] = d.into();
        }
        if self.written_by_tessalith {
            s["readOnly"] = true.into();
        }
        s
    }

    /// What the key's own table says about it.
    fn description(&self) -> Option<String> {
        if self.written_by_tessalith {
            return Some("Written by Tessalith; do not edit.".into());
        }
        Some(match &self.value {
            V::Pgp(k) => match k.kind {
                KeyKind::Number(r) if !r.note().is_empty() => format!("{} ({})", k.label, r.note()),
                _ => k.label.into(),
            },
            V::Cs(f) => {
                let kind = if self.table == "sets.cs_mato" {
                    cs_pbr::Kind::Mato
                } else {
                    cs_pbr::Kind::Txst
                };
                cs_pbr::field_note(kind, f.name)
                    .unwrap_or_else(|| cs_pbr::field_label(f.name))
                    .into()
            }
            V::Cm(k) => format!("Not set: {}", k.hint),
            V::Xpmf(f) => format!("Not set: {}", f.default?),
            V::SlotLink => {
                "The texture the slot follows. It counts while path is the set's own path for the slot.".into()
            }
            _ => return None,
        })
    }
}

fn cs_what(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::Num => "a number",
        FieldKind::Rgb => "a list of exactly three numbers",
        FieldKind::Glint => "a table",
    }
}

fn table_schema(table: &str) -> Value {
    let properties: Map<String, Value> = keys_of(table)
        .map(|k| (k.name.to_string(), k.schema()))
        .collect();
    let required: Vec<&str> = keys_of(table)
        .filter(|k| matches!(k.value, V::Id))
        .map(|k| k.name)
        .collect();
    let mut s = json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": false,
    });
    if !required.is_empty() {
        s["required"] = required.into();
    }
    s
}

/// The schema of the whole file. `schema/project.schema.json` is this, and `engine::schemas` includes that file.
pub fn schema() -> Value {
    let mut s = table_schema("");
    s["$schema"] = "https://json-schema.org/draft/2020-12/schema".into();
    s["title"] = "sdc-project.toml".into();
    s["description"] =
        "The sets and the JSON settings of a Tessalith project, beside sdc.toml.".into();
    s
}
