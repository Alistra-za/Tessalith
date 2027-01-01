//! Note PX16: the known keys of `sdc-project.toml`, what each takes, and the published schema.
use crate::support;
use engine::config::Subtype;
use engine::shader::Shader;
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::{
    cm_json, cs_pbr, cs_pbr_export, cs_skin_json, sections, sets, skin, xpmf_json,
};
use sdc_gui::pgp::prefix::lock_key;
use sdc_gui::pgp::project_schema::{find, keys, schema, ProjectKey, ValueKind};
use sdc_gui::pgp::schema::{spec, Group, KEYS};
use sdc_gui::pgp::settings::FEATURE_KEYS;
use sdc_gui::pgp::validate::{validate, validate_cm, validate_xpmf};
use sdc_gui::pgp::writer::{document, entry_node, EntryInput};
use sdc_gui::sets_doc::{
    HashTable, IntendedKey, PackFamily, SetEntry, SetsDoc, SlotSource, TxstMap,
};
use serde_json::{json, Map, Value as Json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn key(table: &str, name: &str) -> &'static ProjectKey {
    let mut hits = keys().iter().filter(|k| (k.table, k.name) == (table, name));
    let hit = hits.next().unwrap_or_else(|| panic!("no {table}.{name}"));
    assert!(hits.next().is_none(), "{table}.{name} is listed twice");
    hit
}

/// The schema's part for the key `name` of `table`.
fn part<'a>(root: &'a Json, table: &str, name: &str) -> &'a Json {
    let mut at = root;
    for step in table.split('.').filter(|s| !s.is_empty()).chain([name]) {
        let table = at.get("items").unwrap_or(at);
        at = &table["properties"][step];
    }
    at
}

/// What `v` breaks in `s`. Any keyword that this check doesn't know fails the test, so none passes unseen.
fn faults(s: &Json, v: &Json, at: &str) -> Vec<String> {
    let mut out = vec![];
    let mut must = |ok: bool, what: &str| {
        if !ok {
            out.push(format!("{at}: {what}"));
        }
    };
    let mut inner = vec![];
    for (word, x) in s.as_object().unwrap() {
        match word.as_str() {
            "$schema" | "title" | "description" | "default" | "readOnly" => {}
            "type" => must(
                match x.as_str().unwrap() {
                    "object" => v.is_object(),
                    "array" => v.is_array(),
                    "string" => v.is_string(),
                    "number" => v.is_number(),
                    "boolean" => v.is_boolean(),
                    t => panic!("type {t}"),
                },
                &format!("not {x}"),
            ),
            "pattern" => {
                let re = regex::Regex::new(x.as_str().unwrap()).unwrap();
                must(
                    v.as_str().is_none_or(|s| re.is_match(s)),
                    "does not match the pattern",
                );
            }
            "const" => must(v == x, &format!("not {x}")),
            "enum" => must(x.as_array().unwrap().contains(v), &format!("not in {x}")),
            "minimum" => must(v.as_f64() >= x.as_f64(), "too small"),
            "exclusiveMinimum" => must(v.as_f64() > x.as_f64(), "too small"),
            "maximum" => must(v.as_f64() <= x.as_f64(), "too large"),
            "minItems" | "maxItems" => {
                let n = v.as_array().map(|a| a.len() as u64);
                let limit = x.as_u64().unwrap();
                let ok = |n| {
                    if word == "minItems" {
                        n >= limit
                    } else {
                        n <= limit
                    }
                };
                must(n.is_none_or(ok), word);
            }
            "minProperties" => {
                let n = v.as_object().map(|o| o.len() as u64);
                must(n.is_none_or(|n| n >= x.as_u64().unwrap()), word);
            }
            "required" => {
                for k in x.as_array().unwrap() {
                    must(v.get(k.as_str().unwrap()).is_some(), &format!("no {k}"));
                }
            }
            "anyOf" => {
                let any = x.as_array().unwrap();
                must(any.iter().any(|s| faults(s, v, at).is_empty()), "no anyOf");
            }
            "items" => {
                for (i, v) in v.as_array().into_iter().flatten().enumerate() {
                    inner.extend(faults(x, v, &format!("{at}[{i}]")));
                }
            }
            "properties" => {
                for (k, v) in v.as_object().into_iter().flatten() {
                    if let Some(s) = x.get(k) {
                        inner.extend(faults(s, v, &format!("{at}.{k}")));
                    }
                }
            }
            "additionalProperties" => {
                for (k, v) in v.as_object().into_iter().flatten() {
                    if s.get("properties").is_some_and(|p| p.get(k).is_some()) {
                        continue;
                    }
                    match x {
                        Json::Bool(false) => must(false, &format!("unknown key {k}")),
                        x => inner.extend(faults(x, v, &format!("{at}.{k}"))),
                    }
                }
            }
            _ => panic!("the test's check doesn't know the keyword {word}"),
        }
    }
    out.extend(inner);
    out
}

/// The document's text against the schema.
#[track_caller]
fn assert_validates(what: &str, text: &str) {
    let v: Json = toml::from_str(text).unwrap();
    let said = faults(&schema(), &v, "");
    assert!(said.is_empty(), "{what}: {said:#?}\n{text}");
}

#[test]
fn the_committed_schema_is_the_generators() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/project.schema.json");
    let want = serde_json::to_string_pretty(&schema()).unwrap() + "\n";
    if std::env::var("SDC_WRITE_PROJECT_SCHEMA").is_ok_and(|v| v == "1") {
        std::fs::write(&path, &want).unwrap();
    }
    assert!(
        std::fs::read_to_string(&path).unwrap() == want,
        "schema/project.schema.json is stale: run this test with SDC_WRITE_PROJECT_SCHEMA=1"
    );
    assert!(!want.contains("oneOf"));
}

/// Each source table's names are keys and are in the schema at their place. Catches a table left out of the list (the
/// switches `fuzz_on` and `glint_on` are in no PGPatcher table), a dotted key taken for a name, and a key listed twice.
#[test]
fn every_known_key_is_in_it() {
    let mut want: Vec<(&str, &str)> = vec![];
    for k in KEYS {
        want.push(match k.key.split_once('.') {
            Some(("glint", n)) => ("sets.glint", n),
            Some((_, n)) => ("sets.fuzz", n),
            None => ("sets", k.key),
        });
    }
    want.extend(FEATURE_KEYS.map(|(_, k)| ("sets", k)));
    want.extend(["texture", "match_diffuse", "match_normal"].map(|k| ("sets", k)));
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
        want.extend(cs_pbr::fields(kind).iter().map(|f| (table, f.name)));
        want.extend(["edids", "template", "statics", "unsynced"].map(|k| (table, k)));
        want.extend(cs_pbr::GLINT_FIELDS.iter().map(|f| (glint, f.name)));
        want.push((glint, "enabled"));
    }
    want.extend(cm_json::KEYS.iter().map(|k| ("sets.cm", k.name)));
    want.extend([("sets.cm", "disabled"), ("sets.cm", "export")]);
    want.extend(xpmf_json::FIELDS.iter().map(|f| ("sets.xpmf", f.key)));
    want.extend(skin::FIELDS.iter().map(|f| ("sets.skin", f.key)));
    want.extend(sections::SECTION_KEYS.map(|k| ("pgp_sections", k)));

    let root = schema();
    for (table, name) in want {
        key(table, name);
        assert!(part(&root, table, name).is_object(), "{table}.{name}");
    }
    for k in keys() {
        key(k.table, k.name);
        assert!(part(&root, k.table, k.name).is_object(), "{k:?}");
    }
}

/// A project file with one set, read as the window reads it.
fn entry(set: &Json) -> SetEntry {
    let d = tempfile::tempdir().unwrap();
    let text = toml::to_string(&json!({ "sets": [set] })).unwrap();
    std::fs::write(d.path().join("sdc-project.toml"), text).unwrap();
    let doc = SetsDoc::open(d.path());
    assert!(!doc.read_only(), "{set}");
    let entries = doc.entries();
    entries[0].clone()
}

/// `value` (or nothing) under `k`, through the set's reader and the writer of the file it belongs to: what that file has
/// for the key. `None` where the file lacks it or is refused.
fn written(k: &ProjectKey, value: Option<&Json>) -> Option<Json> {
    let mut set = json!({ "id": "a" });
    let dotted = match k.table {
        "sets.glint" => format!("glint.{}", k.name),
        "sets.fuzz" => format!("fuzz.{}", k.name),
        _ => k.name.to_string(),
    };
    let blocks: Vec<&str> = k.table.split('.').skip(1).collect();
    if matches!(blocks[..], [] | ["glint" | "fuzz"]) {
        // The switch without which nothing of the group is written.
        let switch = match spec(&dotted).map(|s| s.group) {
            _ if dotted == "subsurface_foliage" => None,
            Some(Group::Emissive) => Some("emissive"),
            Some(Group::Parallax) => Some("parallax"),
            Some(Group::Subsurface) => Some("subsurface"),
            Some(Group::Multilayer) => Some("multilayer"),
            Some(Group::Glint) => Some("glint_on"),
            Some(Group::Fuzz) => Some("fuzz_on"),
            _ => None,
        };
        if let Some(s) = switch {
            set[s] = json!(true);
        }
    }
    let mut at = &mut set;
    for b in &blocks {
        at = at
            .as_object_mut()
            .unwrap()
            .entry(*b)
            .or_insert_with(|| json!({}));
    }
    if let Some(v) = value {
        at[k.name] = v.clone();
    }
    let e = entry(&set);
    let read = |text: String| serde_json::from_str::<Json>(&text).unwrap();
    let cs = |kind, b: &Option<cs_pbr::CsBlock>| {
        read(cs_pbr_export::to_text(kind, &b.as_ref().unwrap().values))
    };
    let (doc, ok) = match blocks[..] {
        [] | ["glint" | "fuzz"] => {
            let e = EntryInput {
                settings: e.settings,
                derived_match: "a".into(),
                ..Default::default()
            };
            let ok = validate(&document(std::slice::from_ref(&e)).to_value()).is_ok();
            (entry_node(&e).to_value(), ok)
        }
        ["cs_txst", ..] => (cs(cs_pbr::Kind::Txst, &e.cs_txst), true),
        ["cs_mato", ..] => (cs(cs_pbr::Kind::Mato, &e.cs_mato), true),
        ["cm"] => {
            let doc = read(cm_json::to_text(&e.cm.unwrap().values));
            let ok = validate_cm(&doc).is_ok();
            (doc, ok)
        }
        ["xpmf"] => {
            let mut b = e.xpmf.unwrap();
            for (k, v) in [("name", json!("a")), ("editorIds", json!(["E"]))] {
                b.entry(k).or_insert(v);
            }
            let doc = read(xpmf_json::to_text(&b));
            let ok = validate_xpmf(&doc).is_ok();
            (doc, ok)
        }
        ["skin"] => {
            let ok = skin::bad_skin_values(&e.skin).is_empty();
            let known = |(k, _): &(String, Json)| skin::skin_field(k).is_some();
            let m = cs_skin_json::SkinMaterial {
                parameters: e.skin.into_iter().filter(known).collect(),
                ..Default::default()
            };
            (read(cs_skin_json::material_text(&m)), ok)
        }
        _ => panic!("{k:?}"),
    };
    let found = match (&blocks[..], k.name) {
        ([], "glint_on") => doc.get("glint"),
        ([], "fuzz_on") => doc.get("fuzz"),
        (["skin"], n) => doc.get("parameters").and_then(|p| p.get(n)),
        (["glint" | "fuzz"], n) => doc.get(blocks[0]).and_then(|o| o.get(n)),
        ([_, o], n) => doc.get(o).and_then(|o| o.get(n)),
        (_, n) => doc.get(n),
    };
    // An export leaves an empty `glintParameters` out (`cs_pbr_export::writable`).
    found.filter(|v| ok && **v != json!({})).cloned()
}

/// Whether the key ends up in a JSON file by itself: not `rename` and `slotN` (they name files), nor a container.
fn has_a_writer(k: &ProjectKey) -> bool {
    match &k.value {
        ValueKind::Pgp(s) => s.key != "rename" && s.group != Group::Slots,
        ValueKind::Cs(_) | ValueKind::Cm(_) | ValueKind::Xpmf(_) | ValueKind::Skin(_) => true,
        ValueKind::TableWithAKey(_) => true,
        ValueKind::Bool => k.name.ends_with("_on") || k.table.ends_with("glintParameters"),
        _ => false,
    }
}

fn samples() -> Vec<Json> {
    vec![
        json!(true),
        json!(0.5),
        json!(0.1),
        json!(-3),
        json!("a\\b"),
        json!([0.1, 0.2, 0.3]),
        json!([255, 0, 10]),
        json!([1, 1]),
        json!([1, 0, 1, 1]),
        json!(["x", "y", "z"]),
        json!({ "a": 1 }),
        json!({ "enabled": true }),
        json!({ "file": "a.png", "path": "p" }),
        json!({ "set": "a", "pack": "m", "path": "p" }),
        json!({ "set": "a", "pack": "n", "path": "p" }),
        json!({ "file": "a.png" }),
    ]
}

/// For every key that a JSON file is written from, and every sample: `accepts` takes it exactly when it reaches the file.
/// Catches a rule of the wrong table (a CS colour has exactly three numbers, a PGPatcher one three or more), a range
/// refused where the writer clamps, and one taken where the file is refused.
#[test]
fn accepts_agrees_with_the_writer() {
    let mut wrong = vec![];
    let mut seen = 0;
    for k in keys().iter().filter(|k| has_a_writer(k)) {
        let without = written(k, None);
        let mut said = BTreeSet::new();
        for v in samples() {
            let takes = k.accepts(&v).is_ok();
            let file = written(k, Some(&v));
            let reaches = file.is_some() && file != without;
            if takes != reaches {
                wrong.push(format!("{}.{} = {v}: {takes}, {file:?}", k.table, k.name));
            }
            said.insert(takes);
        }
        assert_eq!(said.len(), 2, "{k:?}: a good and a bad sample");
        seen += 1;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(seen > 130, "{seen} keys");

    // Taken, and left out of the file on purpose.
    let takes = |t: &str, n: &str, v: Json| key(t, n).accepts(&v);
    assert_eq!(takes("sets", "emissive", json!(false)), Ok(()));
    assert_eq!(takes("sets", "emissive_color", json!("mesh")), Ok(()));
    assert_eq!(takes("sets", "emissive_scale", json!("mesh")), Ok(()));
    assert!(takes("sets", "specular_level", json!("mesh")).is_err());
    assert_eq!(takes("sets.xpmf", "maxAngle", json!("")), Ok(()));
    // A container answers for its children, and names the one at fault.
    for (table, name, good, child) in [
        ("sets", "glint", "screen_space_scale", "screen_space_scale"),
        (
            "sets.cs_txst",
            "glintParameters",
            "screenSpaceScale",
            "screenSpaceScale",
        ),
        ("", "sets", "roughness_scale", "roughness_scale"),
        ("sets", "cm", "glossiness", "glossiness"),
    ] {
        let of = |v: Json| {
            if name == "sets" {
                json!([{ "id": "a", good: v }])
            } else {
                json!({ good: v })
            }
        };
        assert_eq!(takes(table, name, of(json!(1.5))), Ok(()));
        let why = takes(table, name, of(json!("x"))).unwrap_err();
        assert_eq!(why, format!("{child}: not a number"), "{name}");
        assert!(takes(table, name, json!(3)).is_err(), "{name}");
    }
}

/// The keys that no JSON value shows: what the reader makes something of is taken, and what it drops without a word is not.
#[test]
fn accepts_goes_by_the_reader_for_the_other_keys() {
    let slots = |n: &str| json!([n]);
    for (name, good, bad) in [
        ("created", json!(true), json!("yes")),
        ("renamed_from", json!("b"), json!(1)),
        ("add", json!(["x.png"]), json!(["x.png", 5])),
        ("remove", json!(["x.png"]), json!("x.png")),
        ("share", json!(["x.png"]), json!([5])),
        ("borrow", json!({ "slot9": "b" }), json!({ "slot9": 5 })),
        ("borrow", json!({ "slot02": "b" }), json!({ "slot02": 5 })),
        ("shader", json!("pbr_grass"), json!("PBR")),
        ("shader", json!("detail-1"), json!("9map")),
        ("lock", slots("slot10"), slots("slot11")),
        ("lock", slots("slot02"), json!("slot2")),
        ("no_fill", slots("slot9"), slots("slot0")),
        ("no_fill", slots("slot10"), slots("slot11")),
        ("output_name", json!("steel"), json!("steel_n")),
        ("output_name", json!("a.b"), json!("a/b")),
        ("txst", json!({ "slot8": "a" }), json!({ "slot8": 1 })),
        ("txst", json!({ "formid": "1" }), json!({ "formid": 1 })),
        ("rename", json!("b"), json!(true)),
        ("slot3", json!("b"), json!(3)),
        (
            "cs_txst",
            json!({ "edids": ["E"] }),
            json!({ "edids": "E" }),
        ),
        (
            "cs_txst",
            json!({ "statics": "never" }),
            json!({ "statics": "Never" }),
        ),
        (
            "cs_mato",
            json!({ "unsynced": ["glintParameters"] }),
            json!({ "unsynced": [1] }),
        ),
        (
            "xpmf",
            json!({ "editorIds": ["E"] }),
            json!({ "editorIds": "E" }),
        ),
        (
            "skin",
            json!({ "Roughness": 0.5 }),
            json!({ "Roughness": "a" }),
        ),
        ("glint", json!({ "screen_space_scale": 2 }), json!(3)),
        ("cm", json!({ "export": true }), json!({ "export": "on" })),
    ] {
        let k = key("sets", name);
        assert_eq!(k.accepts(&good), Ok(()), "{name} = {good}");
        assert!(k.accepts(&bad).is_err(), "{name} = {bad}");
        // Beside the same table with nothing in it, so that a reader which passes over the key inside fails here.
        let mut base = json!({ "id": "a" });
        if good.is_object() {
            base[name] = json!({});
        }
        assert_ne!(
            entry(&json!({ "id": "a", name: good })),
            entry(&base),
            "{name} = {good}"
        );
    }
    // The reader passes over a set without an id and a group without a name, with everything in it.
    let unnamed = |name, v: Json| key("", name).accepts(&v).unwrap_err();
    assert_eq!(unnamed("sets", json!([{ "add": ["x.png"] }])), "no id");
    assert_eq!(unnamed("groups", json!([{ "excluded": true }])), "no name");
    for (table, name, good, bad) in [
        (
            "project",
            "export_folder",
            json!("D:/out"),
            json!(["D:/out"]),
        ),
        ("project", "no_set", json!(["a.png"]), json!("a.png")),
        ("project", "export_without_review", json!(true), json!(1)),
        (
            "project",
            "intended",
            json!([{ "code": "C", "subject": "set:a", "sentence": "s" }]),
            json!([{ "code": "C", "subject": "set:a" }]),
        ),
        (
            "project",
            "auto_type",
            json!({ "a.png": { "now": "diffuse", "inferred": "pbr_albedo" } }),
            json!({ "a.png": { "now": "diffuse" } }),
        ),
        (
            "project",
            "pgp_json_sha256",
            json!({ "a.json": "00" }),
            json!({ "a.json": 0 }),
        ),
        ("groups", "name", json!("g"), json!(1)),
        ("groups", "excluded", json!(true), json!("true")),
        ("pgp_sections", "match1", json!("a"), json!(["a"])),
        ("pgp_sections", "delete", json!(true), json!(false)),
    ] {
        let k = key(table, name);
        assert_eq!(k.accepts(&good), Ok(()), "{name} = {good}");
        assert!(k.accepts(&bad).is_err(), "{name} = {bad}");
    }
}

/// `auto_skin` and `auto_type` take a word exactly when `SetsDoc::auto_skin` makes a record of it: a diffuse's type, and ""
/// in `auto_skin` alone. Catches any text taken, and "" taken in both.
#[test]
fn a_diffuse_record_takes_the_types_its_reader_takes() {
    let recorded = |project: Json| {
        let d = tempfile::tempdir().unwrap();
        let text = toml::to_string(&json!({ "project": project })).unwrap();
        std::fs::write(d.path().join("sdc-project.toml"), text).unwrap();
        SetsDoc::open(d.path()).auto_skin().len() == 1
    };
    let root = schema();
    let mut taken = BTreeSet::new();
    let words = Subtype::ALL.map(Subtype::id);
    for w in words.into_iter().chain(["", "pbr_albedoo", "Diffuse"]) {
        // `auto_type` counts only where `auto_skin` agrees, which holds the skin diffuses.
        let strings = if w == "skin_albedo" {
            json!({ "a.png": "diffuse" })
        } else {
            json!({})
        };
        for (name, value, beside) in [
            ("auto_skin", json!(w), json!({})),
            (
                "auto_type",
                json!({ "before": w, "now": "glow" }),
                json!({}),
            ),
            (
                "auto_type",
                json!({ "before": w, "now": "diffuse" }),
                json!({}),
            ),
            (
                "auto_type",
                json!({ "inferred": w, "now": "diffuse" }),
                json!({}),
            ),
            (
                "auto_type",
                json!({ "before": "diffuse", "now": w }),
                strings,
            ),
            (
                "auto_type",
                json!({ "before": w, "inferred": "diffuse", "now": "diffuse" }),
                json!({}),
            ),
            (
                "auto_type",
                json!({ "before": "diffuse", "inferred": w, "now": "diffuse" }),
                json!({}),
            ),
        ] {
            let table = json!({ "a.png": value });
            let mut project = json!({ "auto_skin": beside });
            project[name] = table.clone();
            let reads = recorded(project);
            let k = key("project", name);
            assert_eq!(k.accepts(&table).is_ok(), reads, "{name} = {table}");
            let said = faults(part(&root, "project", name), &table, "");
            assert_eq!(said.is_empty(), reads, "{name} = {table}: {said:?}");
            if name == "auto_skin" && reads {
                taken.insert(w);
            }
        }
    }
    assert!(taken.contains("") && taken.contains("pbr_albedo") && !taken.contains("normal"));
}

/// Each spelling of a key that a reader takes finds that key: a slot's number in `borrow` and `txst`, and a set's dotted
/// PGPatcher key in quotes. Catches a lookup by the plain name alone, and one that takes `slot02` where the reader doesn't.
#[test]
fn another_spelling_finds_its_key() {
    let found = |table: &str, name: &str| find(table, name).map(|k| (k.table, k.name));
    for k in keys() {
        assert_eq!(found(k.table, k.name), Some((k.table, k.name)));
    }
    let line = json!({ "file": "a.png", "path": "p" });
    for (block, last, good) in [
        ("borrow", 10, json!("b")),
        ("txst", 8, json!("b")),
        ("slot_links", 8, line),
    ] {
        let table = format!("sets.{block}");
        let read = |name: &str| entry(&json!({ "id": "a", block: { name: good } }));
        assert_ne!(read("slot1"), entry(&json!({ "id": "a", block: {} })));
        for n in 1..=last {
            let plain = format!("slot{n}");
            for other in [format!("slot0{n}"), format!("slot+{n}")] {
                assert_eq!(read(&other), read(&plain), "premise: {block}.{other}");
                let k = find(&table, &other).unwrap_or_else(|| panic!("{block}.{other}"));
                assert_eq!((k.table, k.name), (table.as_str(), plain.as_str()));
                let bad = json!({ other: 5 });
                assert!(key("sets", block).accepts(&bad).is_err(), "{block}: {bad}");
            }
        }
    }
    let mut quoted = 0;
    for k in KEYS {
        let Some((block, name)) = k.key.split_once('.') else {
            continue;
        };
        assert_eq!(
            entry(&json!({ "id": "a", k.key: 0.5 })),
            entry(&json!({ "id": "a", block: { name: 0.5 } })),
            "premise: {}",
            k.key
        );
        let table = format!("sets.{block}");
        assert_eq!(found("sets", k.key), Some((table.as_str(), name)));
        quoted += 1;
    }
    assert!(quoted > 4, "{quoted}");
    let set = json!([{ "id": "a", "glint.screen_space_scale": "x" }]);
    assert!(key("", "sets").accepts(&set).is_err());
    // Two spellings in one table: the readers keep the last one they can read.
    let both = |body: &str| {
        let d = tempfile::tempdir().unwrap();
        let text = format!("[[sets]]\nid = \"a\"\n{body}");
        std::fs::write(d.path().join("sdc-project.toml"), text).unwrap();
        SetsDoc::open(d.path()).entries()[0].clone()
    };
    for block in ["borrow", "txst"] {
        for (first, last) in [("slot2", "slot02"), ("slot02", "slot2")] {
            let e = both(&format!(
                "{block} = {{ {first} = \"x\", {last} = \"y\" }}\n"
            ));
            let slots = e.txst.map_or(e.borrow, |t| t.slots);
            assert_eq!(slots, BTreeMap::from([(2, "y".into())]), "{block}: {last}");
            let e = both(&format!("{block} = {{ {first} = \"x\", {last} = 5 }}\n"));
            let slots = e.txst.map_or(e.borrow, |t| t.slots);
            assert_eq!(slots, BTreeMap::from([(2, "x".into())]), "{block}: {last}");
        }
    }
    let link = |file: &str| format!("{{ file = \"{file}\", path = \"p\" }}");
    for (last, kept) in [(link("y"), "y"), ("5".to_string(), "x")] {
        let first = link("x");
        let e = both(&format!(
            "slot_links = {{ slot2 = {first}, slot02 = {last} }}\n"
        ));
        assert_eq!(e.slot_links[&2].source, SlotSource::File(kept.into()));
    }
    let nested = |n: i32| format!("glint = {{ screen_space_scale = {n} }}\n");
    let quoted = |n: i32| format!("\"glint.screen_space_scale\" = {n}\n");
    for body in [nested(1) + &quoted(2), quoted(1) + &nested(2)] {
        let e = both(&body);
        assert_eq!(e.settings["glint.screen_space_scale"], json!(2), "{body}");
    }
    // Not read under these names.
    for (table, name) in [
        ("sets.borrow", "slot0"),
        ("sets.borrow", "slot11"),
        ("sets.txst", "slot9"),
        ("sets.slot_links", "slot9"),
        ("sets", "slot02"),
        ("sets", "match01"),
        ("sets", "skin.Roughness"),
        ("sets.glint", "glint.screen_space_scale"),
        ("sets.cs_txst", "glintParameters.enabled"),
    ] {
        assert_eq!(found(table, name), None, "{table}: {name}");
    }
}

/// Note RG1: a line of `slot_links` counts as a whole or not at all, so the list takes exactly what the reader takes.
#[test]
fn a_slot_link_is_taken_as_its_reader_takes_it() {
    let k = key("sets.slot_links", "slot8");
    assert!(k.stops && !k.written_by_tessalith);
    let mut said = vec![];
    for line in [
        json!({ "file": "a.png", "path": "p" }),
        json!({ "set": "a", "pack": "rmaos", "path": "p" }),
        json!({ "set": "a", "pack": "rfaos", "path": "p" }),
        json!({ "set": "a", "pack": "p", "path": "" }),
        json!({ "set": "a", "pack": "m", "path": "p", "more": 1 }),
        json!({ "file": 5, "set": "a", "pack": "m", "path": "p" }),
        json!({ "file": "a.png", "set": 5, "path": "p" }),
        json!({ "file": "a.png" }),
        json!({ "file": "a.png", "path": 5 }),
        json!({ "path": "p" }),
        json!({ "set": "a", "path": "p" }),
        json!({ "pack": "m", "path": "p" }),
        json!({ "set": "a", "pack": "n", "path": "p" }),
        json!({ "set": "a", "pack": "RMAOS", "path": "p" }),
        json!({}),
        json!("a.png"),
        json!(["a.png", "p"]),
    ] {
        let e = entry(&json!({ "id": "a", "slot_links": { "slot8": line } }));
        let takes = k.accepts(&line).is_ok();
        assert_eq!(e.slot_links.contains_key(&8), takes, "{line}");
        said.push(takes);
    }
    assert_eq!(said.iter().filter(|t| **t).count(), 7, "{said:?}");
}

/// The schema and `accepts` give one answer for each key and sample. Left out are the places where they differ on purpose: an
/// unknown key in a table, and a name's own rules.
#[test]
fn the_schema_and_accepts_agree() {
    let root = schema();
    for k in keys() {
        if matches!(k.value, ValueKind::Table(_) | ValueKind::OutputName) {
            continue;
        }
        let s = part(&root, k.table, k.name);
        for v in samples() {
            let said = faults(s, &v, "");
            let takes = k.accepts(&v);
            assert_eq!(said.is_empty(), takes.is_ok(), "{k:?}\n{v}: {said:?}");
        }
    }
    let lacks = |v: Json| faults(&root, &v, "");
    assert_eq!(lacks(json!({ "sets": [{}] })), [".sets[0]: no \"id\""]);
    assert_eq!(
        lacks(json!({ "groups": [{}] })),
        [".groups[0]: no \"name\""]
    );
}

/// Design 10's list, and what it lacked: `order`, the lists of patterns and the textures of an XPMF profile, the PGPatcher locks and
/// two older matches.
#[test]
fn the_keys_that_stop_an_export() {
    let mut stops: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for k in keys().iter().filter(|k| k.stops) {
        assert!(!k.written_by_tessalith, "{k:?}");
        stops.entry(k.table).or_default().push(k.name);
    }
    let mut want: BTreeMap<&str, Vec<&str>> = BTreeMap::from([
        ("", vec!["project", "sets", "groups", "pgp_sections"]),
        (
            "project",
            vec!["export_folder", "also_location", "json_name", "target_mod", "no_set", "order"],
        ),
        (
            "sets",
            "id created renamed_from add remove share borrow slot_links shader lock no_fill output_name txst cs_txst cs_mato \
             skin cm xpmf path_contains match1 match2 match3 match4 match5 match6 match7 match8 nif_filter rename \
             slot1 slot2 slot3 slot4 slot5 slot6 slot7 slot8 lock_diffuse lock_normal lock_emissive \
             lock_parallax lock_rmaos lock_cnr lock_subsurface texture match_diffuse"
                .split_whitespace()
                .collect(),
        ),
        (
            "sets.borrow",
            "slot1 slot2 slot3 slot4 slot5 slot6 slot7 slot8 slot9 slot10"
                .split(' ')
                .collect(),
        ),
        (
            "sets.txst",
            "plugin formid edid base slot1 slot2 slot3 slot4 slot5 slot6 slot7 slot8"
                .split(' ')
                .collect(),
        ),
        (
            "sets.slot_links",
            "slot1 slot2 slot3 slot4 slot5 slot6 slot7 slot8"
                .split(' ')
                .collect(),
        ),
        ("sets.cs_txst", vec!["edids", "template", "statics"]),
        ("sets.cs_mato", vec!["edids", "template", "statics"]),
        ("sets.cm", vec!["export"]),
        (
            "sets.xpmf",
            "editorIds excludeEditorIds diffuseTexture normalTexture noiseTexture detailNormalTexture \
             neutralizeVertexColorsSkip neutralizeVertexAlphaSkip roofShelterSkip"
                .split_whitespace()
                .collect(),
        ),
        ("groups", vec!["name", "sets", "excluded"]),
        ("pgp_sections", sections::SECTION_KEYS.to_vec()),
    ]);
    for names in stops.values_mut().chain(want.values_mut()) {
        names.sort_unstable();
    }
    assert_eq!(stops, want);
}

/// A PGPatcher lock keeps a path out of the entry, and a value that is no lock lets it in.
#[test]
fn a_lock_decides_whether_a_path_is_written() {
    let slots: BTreeMap<u8, String> = (1..=8).map(|n| (n, format!("t{n}.dds"))).collect();
    let mut locks = 0;
    for n in 1..=8 {
        let Some(lock) = lock_key(n) else { continue };
        let writes = |v: Json| {
            let e = EntryInput {
                settings: BTreeMap::from([(lock.to_string(), v)]),
                slots: slots.clone(),
                derived_match: "a".into(),
                ..Default::default()
            };
            entry_node(&e).to_value().get(format!("slot{n}")).is_some()
        };
        assert!(!writes(json!(true)) && writes(json!("true")), "{lock}");
        let k = key("sets", lock);
        assert!(k.accepts(&json!("true")).is_err() && k.stops, "{lock}");
        locks += 1;
    }
    assert_eq!(locks, 7);
}

/// A set on statics Auto without a scan gets no PGPatcher entry, unless its older match is unusable: then it counts as a
/// set no mesh uses, and the entry is written. An unusable `match_normal` is passed over for the next match.
#[test]
fn an_older_match_decides_whether_an_entry_is_written() {
    const ROCK: &str = "landscape/rock01";
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened_plain(d.path());
    m.add_cs_block(ROCK, cs_pbr::Kind::Txst);
    m.scan_db = None;
    let mut wanted = |name: &str, v: Option<Json>| {
        m.edit_docs("t", None, true, |_, s| s.set_value(ROCK, name, v));
        support::idle(&mut m);
        let views = sets::set_views(&m);
        m.pgp_entry_wanted(views.iter().find(|v| v.id == ROCK).unwrap())
    };
    for (name, decides) in [
        ("texture", true),
        ("match_diffuse", true),
        ("match_normal", false),
    ] {
        assert!(!wanted(name, None), "premise: no scan, no entry");
        assert_eq!(wanted(name, Some(json!(42))), decides, "{name}");
        wanted(name, None);
        assert_eq!(key("sets", name).stops, decides, "{name}");
    }
}

/// A delete section is written as one whatever its `delete` says, so `false` is no value for it.
#[test]
fn a_delete_section_can_not_be_turned_off() {
    let d = tempfile::tempdir().unwrap();
    let text = "[[pgp_sections]]\nmatch1 = \"a\"\ndelete = false\n";
    std::fs::write(d.path().join("sdc-project.toml"), text).unwrap();
    let section = SetsDoc::open(d.path()).sections().remove(0);
    assert!(sections::written(&section));
    let of = |settings, section| EntryInput {
        settings,
        derived_match: "b".into(),
        section,
        ..Default::default()
    };
    let doc = document(&[of(BTreeMap::new(), false), of(section, true)]).to_value();
    assert_eq!(doc["entries"][1]["delete"], json!(true), "{doc}");
    let k = key("pgp_sections", "delete");
    assert!(k.stops && k.accepts(&json!(false)).is_err());
    let said = faults(part(&schema(), k.table, k.name), &json!(false), "");
    assert!(!said.is_empty());
}

/// Clear on a skin set's `_wet` that a record fills writes `no_fill = ["slot9"]`.
#[test]
fn a_cleared_skin_fill_validates() {
    use crate::txst_map::{r, M};
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    m.clear_slot_borrow(M, 9).unwrap();
    support::idle(&mut m);
    let text = m.sets_doc.as_ref().unwrap().text();
    assert!(text.contains("no_fill = [\"slot9\"]"), "{text}");
    assert_validates("Clear", &text);
    let v: Json = toml::from_str(&text).unwrap();
    assert_eq!(key("", "sets").accepts(&v["sets"]), Ok(()));
}

/// Each edit the window makes in the file, by every setter of `SetsDoc`: the text validates, so no key it writes is missing
/// from the list. Catches a `[project]` key or a hash table that only `sets_doc` knows.
#[test]
fn what_the_window_writes_validates() {
    let d = tempfile::tempdir().unwrap();
    let mut s = SetsDoc::open(d.path());
    s.set_export_folder(Path::new("D:/out"));
    s.set_export_without_review(true);
    s.set_target_mod(Some(Path::new("D:/mod")));
    s.set_also_location(Path::new("D:/also"));
    s.set_json_name(Some("pack"));
    s.set_order(&["b".into(), "a".into()]);
    s.set_no_set("x.png", true);
    let mark = |n: &str| IntendedKey {
        code: "C".into(),
        subject: format!("set:{n}"),
        sentence: "s".into(),
    };
    s.set_intended(&mark("a"), true);
    s.set_auto_pbr(&["a.png".into()]);
    s.set_auto_data(&["a_n.png".into()]);
    s.set_auto_recipe("a_rfaos", true);
    s.set_recorded_types(&BTreeMap::from([
        ("a_n.png".into(), "normal".into()),
        ("a_m.png".into(), "envmask".into()),
    ]));
    let shas = BTreeMap::from([("D:/out/a.json".to_string(), "00".to_string())]);
    for t in [
        HashTable::Pgp,
        HashTable::Copy,
        HashTable::CsPbr,
        HashTable::ComplexMaterial,
        HashTable::Xpmf,
        HashTable::CsSkin,
        HashTable::Hair,
    ] {
        s.record_table(t, &shas, &BTreeSet::new()).unwrap();
    }
    s.set_last_json_sha256("00").unwrap();

    s.create_set("a");
    s.create_set("b");
    s.add_member("a", "x/a.png");
    s.remove_member("a", "x/c.png");
    s.add_share("a", "x/d.png");
    s.set_borrow("a", 10, Some("b"));
    let pack = SlotSource::Pack {
        set: "b".into(),
        family: PackFamily::Rmaos,
    };
    let file = SlotSource::File("x/a_f.png".into());
    s.set_slot("a", 8, Some(r"textures\b_rmaos.dds"), Some(&pack));
    s.set_slot("a", 7, Some(r"textures\a_f.dds"), Some(&file));
    s.set_shader("a", Some(Shader::PbrLandscape.into()));
    s.set_lock("a", 9, true);
    s.set_no_fill("a", 2, true);
    s.set_output_name("a", Some("steel"));
    s.set_txst(
        "a",
        Some(&TxstMap {
            plugin: "P.esp".into(),
            formid: "0001".into(),
            edid: "E".into(),
            slots: BTreeMap::from([(1, "textures/a.dds".into())]),
            base: None,
        }),
    );
    s.set_txst(
        "b",
        Some(&TxstMap {
            base: Some("textures/b".into()),
            ..Default::default()
        }),
    );
    s.set_value("a", "fuzz_on", Some(json!(true)));
    s.set_value("a", "fuzz.color", Some(json!([0.1, 0.2, 0.3])));
    s.set_value("a", "emissive_color", Some(json!("mesh")));
    s.set_value("a", "skin.Roughness", Some(json!(0.5)));
    for kind in [cs_pbr::Kind::Txst, cs_pbr::Kind::Mato] {
        let t = cs_pbr::templates().iter().find(|t| t.kind == kind);
        s.apply_cs_template("a", t.unwrap());
        s.set_cs_value("a", kind, "glintParameters.enabled", Some(json!(true)));
        s.set_cs_value("a", kind, "unsynced", Some(json!(["glintParameters"])));
        s.set_cs_value("a", kind, "statics", Some(json!("always")));
    }
    s.set_cm_export("a", true);
    s.set_cm_value("a", "disabled", Some(json!(false)));
    let xpmf: Map<String, Json> = Map::from_iter([
        ("maxAngle".to_string(), json!(90)),
        ("editorIds".to_string(), json!(["*snow*"])),
    ]);
    s.set_xpmf("a", Some(xpmf));
    s.move_to_group(&["a".into()], &GroupTarget::New("g".into()));
    s.set_group_excluded("g", true);
    let section = BTreeMap::from([
        ("delete".to_string(), json!(true)),
        ("match1".to_string(), json!("a")),
    ]);
    s.add_section(&section);

    let text = s.text();
    assert_validates("every setter", &text);
    let v: Json = toml::from_str(&text).unwrap();
    // Each setter left its key: without this, one that wrote nothing would pass.
    let project = v["project"].as_object().unwrap();
    let written_there = keys()
        .iter()
        .filter(|k| k.table == "project" && !["auto_skin", "auto_type"].contains(&k.name));
    for k in written_there {
        assert!(project.contains_key(k.name), "{}", k.name);
    }
    assert_eq!(project.len() + 2, keys_in("project"));
    for table in [
        "borrow",
        "slot_links",
        "txst",
        "cs_txst",
        "cs_mato",
        "cm",
        "xpmf",
        "skin",
    ] {
        assert!(v["sets"][0].get(table).is_some(), "{table}\n{text}");
    }
}

fn keys_in(table: &str) -> usize {
    keys().iter().filter(|k| k.table == table).count()
}

/// The projects that the other tests start from, as the window holds them: each validates, the automatic lists and the
/// records of an export included. Catches a key that a plan or an export writes and the list lacks.
#[test]
fn every_support_fixture_validates() {
    use support::*;
    type Build = fn(&Path) -> sdc_gui::model::AppModel;
    let fixtures: [(&str, Build); 12] = [
        ("auto_project", auto_project),
        ("opened_chosen_decided", opened_chosen_decided),
        ("opened_unchosen", opened_unchosen),
        ("ready_project", |d| ready_project(d, &["wall"])),
        ("seed_output_name", |d| {
            let mut m = opened(d);
            seed_output_name(&mut m, "landscape/rock01", "steel");
            m
        }),
        ("complex_material", |d| {
            let mut m = opened(d);
            complex_material(&mut m, "rock01");
            m
        }),
        ("pbr_opened_plain", pbr_opened_plain),
        ("pbr_clean_exported", |d| pbr_clean_exported(d).0),
        ("key_less_json_sets", key_less_json_sets),
        ("no_albedo_pair", no_albedo_pair),
        ("pbr_wall", |d| pbr_wall(d, 90, [200, 20, 255])),
        ("a shader pick", |d| {
            // Note PW: `auto_type` and `auto_skin`.
            let mut m = pbr_opened(d);
            m.set_shader("landscape/rock01", Some(Shader::AdvancedSkin.into()));
            idle(&mut m);
            m
        }),
    ];
    let mut held = BTreeSet::new();
    for (name, build) in fixtures {
        let d = tempfile::tempdir().unwrap();
        let m = build(d.path());
        let text = m.sets_doc.as_ref().unwrap().text();
        assert_validates(name, &text);
        let v: Json = toml::from_str(&text).unwrap();
        held.extend(
            v["project"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, _)| k.clone()),
        );
    }
    // The fixtures reach the lists that no setter above writes.
    for k in ["auto_skin", "auto_type", "pgp_json_sha256"] {
        assert!(held.contains(k), "{k}: {held:?}");
    }
}
