use engine::schemas::*;
use std::path::Path;

fn schema_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema")
}

/// A type change without a schema update fails here: the committed files must be exactly what the types
/// generate, byte for byte (`.gitattributes` pins `schema/*.json` to LF so a Windows checkout matches too).
#[test]
fn committed_schemas_match_the_types() {
    for kind in SchemaKind::FILES {
        let path = schema_dir().join(kind.file_name());
        let committed = std::fs::read(&path).unwrap_or_default();
        assert!(
            committed == schema_json(kind).as_bytes(),
            "schema/{} is stale: run `sdc presets schema all --out schema --overwrite`",
            kind.file_name()
        );
    }
}

#[test]
fn effort_fields_use_flat_canonical_enums() {
    use serde_json::{json, Value};

    for kind in [
        SchemaKind::Profile,
        SchemaKind::Config,
        SchemaKind::Preset,
        SchemaKind::Manifest,
        SchemaKind::Event,
    ] {
        let file = kind.file_name();
        let schema: Value =
            serde_json::from_slice(&std::fs::read(schema_dir().join(&file)).unwrap()).unwrap();
        let defs = &schema["$defs"];
        for (key, name, values) in [
            (
                "effort",
                "Effort",
                json!(["ultrafast", "fast", "default", "max"]),
            ),
            ("bc1_search", "Bc1Search", json!(["fast", "default"])),
            (
                "bc45_search_radius",
                "SearchRadius",
                json!(["fast", "default", "max"]),
            ),
        ] {
            let enumeration = &defs[name];
            assert_eq!(enumeration["type"], "string", "{file} {name}");
            assert_eq!(enumeration["enum"], values, "{file} {name}");
            assert!(enumeration.get("oneOf").is_none(), "{file} {name}");
            let reference = format!("#/$defs/{name}");
            assert_eq!(
                defs["EncoderSpec"]["properties"][key]["$ref"], reference,
                "{file} {key}"
            );
            if matches!(kind, SchemaKind::Config | SchemaKind::Preset) {
                assert_eq!(
                    defs["PartialEncoderSpec"]["properties"][key]["$ref"], reference,
                    "{file} {key}"
                );
            }
        }
    }
}

/// Unit enums already written as `oneOf` in a committed schema: (file, path of the definition). Ruling R4
/// (skill-checks plan): the committed schema stays as it is, and switching these variants' docs to `//` is
/// the owner's call.
const UNIT_ENUMS_AS_ONE_OF: &[(&str, &str)] = &[
    // `Need`: its variants carry `///` docs, so the schema is `oneOf` instead of an `enum` list.
    ("event.schema.json", "$defs/Need"),
    // `RecipeKind`: same.
    ("event.schema.json", "$defs/RecipeKind"),
    // `RecipeStatus`: same.
    ("event.schema.json", "$defs/RecipeStatus"),
    // `SkipKind`: only some variants carry `///` docs, so the undocumented one is an `enum` member.
    ("event.schema.json", "$defs/SkipKind"),
];

/// True when a `oneOf` is a unit enum: every member is a unit variant, and at least one is a string `const`
/// (the `///` trigger). A unit variant is a string `const`, or `type: string` with an `enum` of strings and no
/// `properties` (schemars groups the undocumented variants into one such member).
fn is_unit_enum_one_of(members: &[serde_json::Value]) -> bool {
    let is_const = |m: &serde_json::Value| m.get("const").is_some_and(|c| c.is_string());
    let is_enum_group = |m: &serde_json::Value| {
        m.get("type").and_then(|t| t.as_str()) == Some("string")
            && m.get("properties").is_none()
            && m.get("enum")
                .and_then(|e| e.as_array())
                .is_some_and(|e| !e.is_empty() && e.iter().all(|s| s.is_string()))
    };
    members.iter().any(is_const) && members.iter().all(|m| is_const(m) || is_enum_group(m))
}

/// Collects the path of every `oneOf` that is a unit enum (see `is_unit_enum_one_of`).
fn unit_enum_one_ofs(node: &serde_json::Value, path: &str, out: &mut Vec<String>) {
    match node {
        serde_json::Value::Object(map) => {
            let members = map.get("oneOf").and_then(|m| m.as_array());
            if members.is_some_and(|m| is_unit_enum_one_of(m)) {
                out.push(path.to_string());
            }
            for (k, v) in map {
                unit_enum_one_ofs(v, &format!("{path}/{k}"), out);
            }
        }
        serde_json::Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                unit_enum_one_ofs(v, &format!("{path}/{i}"), out);
            }
        }
        _ => {}
    }
}

/// A `///` doc comment on an enum variant turns the enum's schema into `oneOf` (string `const` members, alone or
/// with one `type: string` `enum` member) instead of a plain `enum` list. Data-carrying enums are `oneOf` by nature
/// and do not match. An allowlist entry whose enum is no longer `oneOf` fails too.
#[test]
fn a_unit_enum_is_never_written_as_one_of_in_a_committed_schema() {
    let (mut failures, mut matched) = (Vec::new(), Vec::new());
    for kind in SchemaKind::FILES {
        let file = kind.file_name();
        let text = std::fs::read_to_string(schema_dir().join(&file)).expect("committed schema");
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut hits = Vec::new();
        unit_enum_one_ofs(&v, "", &mut hits);
        for hit in hits {
            let path = hit.trim_start_matches('/');
            if UNIT_ENUMS_AS_ONE_OF.contains(&(file.as_str(), path)) {
                matched.push((file.clone(), path.to_string()));
            } else {
                failures.push(format!("schema/{file}: `{path}`"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "a unit enum is written as `oneOf` because its variants have `///` docs. Use `//` on the variants, \
         then regenerate with `sdc presets schema all --out schema --overwrite`:\n{}",
        failures.join("\n")
    );
    let stale: Vec<String> = UNIT_ENUMS_AS_ONE_OF
        .iter()
        .filter(|(f, p)| !matched.iter().any(|(mf, mp)| mf == f && mp == p))
        .map(|(f, p)| {
            format!("the unit enum `{p}` in schema/{f} is no longer `oneOf`; delete its entry in UNIT_ENUMS_AS_ONE_OF")
        })
        .collect();
    assert!(stale.is_empty(), "{}", stale.join("\n"));
}

/// The matcher: a `oneOf` of one `const` member and one `enum` member (some variants documented) matches; a
/// `oneOf` of object members with `properties` (a data-carrying enum) does not; a plain `enum` is not a `oneOf`.
#[test]
fn the_unit_enum_matcher_sees_the_mixed_shape_and_not_data_enums() {
    let members = |v: serde_json::Value| v.as_array().unwrap().clone();
    let mixed = members(serde_json::json!([
        {"enum": ["a"], "type": "string"},
        {"const": "b", "description": "doc", "type": "string"}
    ]));
    assert!(is_unit_enum_one_of(&mixed));
    let all_const = members(serde_json::json!([
        {"const": "a", "type": "string"},
        {"const": "b", "type": "string"}
    ]));
    assert!(is_unit_enum_one_of(&all_const));
    let data = members(serde_json::json!([
        {"properties": {"kind": {"const": "a", "type": "string"}}, "type": "object"},
        {"properties": {"kind": {"const": "b", "type": "string"}}, "type": "object"}
    ]));
    assert!(!is_unit_enum_one_of(&data));
    let only_enum = members(serde_json::json!([{"enum": ["a", "b"], "type": "string"}]));
    assert!(!is_unit_enum_one_of(&only_enum));
    let with_data = members(serde_json::json!([
        {"const": "a", "type": "string"},
        {"properties": {"x": {"type": "string"}}, "type": "object"}
    ]));
    assert!(!is_unit_enum_one_of(&with_data));
}

#[test]
fn schema_dir_holds_exactly_the_published_files() {
    let mut found: Vec<String> = std::fs::read_dir(schema_dir())
        .expect("schema/ exists")
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    let mut expected: Vec<String> = SchemaKind::FILES.iter().map(|k| k.file_name()).collect();
    expected.sort();
    assert_eq!(found, expected);
}

#[test]
fn schema_json_is_deterministic_lf_and_newline_terminated() {
    for kind in SchemaKind::FILES {
        let a = schema_json(kind);
        assert_eq!(a, schema_json(kind));
        assert!(a.ends_with("}\n") && !a.contains('\r'), "{kind}");
        let v: serde_json::Value = serde_json::from_str(&a).unwrap();
        assert!(
            v.get("$schema").is_some() || v.get("title").is_some(),
            "{kind}"
        );
    }
}

#[test]
fn write_all_writes_every_file_and_names_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let done = write_all(dir.path(), false);
    assert!(done.kept.is_empty() && done.error.is_none(), "{done:?}");
    for kind in SchemaKind::FILES {
        let text = std::fs::read_to_string(dir.path().join(kind.file_name())).unwrap();
        assert_eq!(text, schema_json(kind));
        assert_eq!(kind.name().parse::<SchemaKind>(), Ok(kind));
        assert_eq!(kind.to_string(), kind.name());
    }
    assert_eq!("all".parse::<SchemaKind>(), Ok(SchemaKind::All));
    assert!("nope".parse::<SchemaKind>().is_err());
}

/// P3, BV3: a second write of the same text keeps nothing; a changed file is kept and listed (its bytes stay) until
/// `overwrite`, and the other files are written either way.
#[test]
fn write_all_keeps_a_changed_file_until_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    assert!(write_all(dir.path(), false).kept.is_empty());
    assert!(write_all(dir.path(), false).kept.is_empty());
    let edited = dir.path().join(SchemaKind::Config.file_name());
    std::fs::write(&edited, b"{\"hand\": true}").unwrap();
    let done = write_all(dir.path(), false);
    assert!(done.error.is_none(), "{done:?}");
    assert_eq!(done.kept.len(), 1, "{done:?}");
    assert_eq!(done.kept[0].path, edited);
    assert_eq!(std::fs::read(&edited).unwrap(), b"{\"hand\": true}");
    let done = write_all(dir.path(), true);
    assert!(done.kept.is_empty() && done.error.is_none(), "{done:?}");
    assert_eq!(
        std::fs::read_to_string(&edited).unwrap(),
        schema_json(SchemaKind::Config)
    );
}

/// The shapes added in review fixes are in the schemas (the verbs' reports are checked against their types in
/// the CLI tests).
#[test]
fn schemas_cover_the_reviewed_fields() {
    let event = schema_json(SchemaKind::Event);
    for needle in ["skipped_intentional", "file_skipped", "batch_done"] {
        assert!(event.contains(needle), "event schema lacks {needle}");
    }
    let manifest = schema_json(SchemaKind::Manifest);
    for needle in ["sources", "bc1_model", "alias_chain"] {
        assert!(manifest.contains(needle), "manifest schema lacks {needle}");
    }
    assert!(schema_json(SchemaKind::Preset).contains("suffix_aliases"));
    let info = schema_json(SchemaKind::DdsInfo);
    assert!(info.contains("dds_info") && info.contains("header_issues"));
    assert!(schema_json(SchemaKind::DdsValidation).contains("dds_validation"));
}

/// Final review Minor 2: `schema_version = 0` is refused by the version check, so the config schema says so.
#[test]
fn config_schema_version_minimum_is_one() {
    let v: serde_json::Value = serde_json::from_str(&schema_json(SchemaKind::Config)).unwrap();
    let sv = &v["properties"]["schema_version"];
    assert_eq!(sv["minimum"], 1, "{sv}");
}

/// Note LR (LR8): a settings table may write the channel guard's A as `encoder.channel_guard.a`, so the partial-profile
/// schema (presets, configs, `[files]`) lists it as a boolean naming `alpha.exact_opaque`; the `Profile` schema has no
/// `a`, since a profile stores A as `alpha.exact_opaque`.
#[test]
fn the_channel_guard_a_is_in_the_partial_schema_only() {
    let guard = |kind: SchemaKind, root: &str| -> serde_json::Value {
        let v: serde_json::Value = serde_json::from_str(&schema_json(kind)).unwrap();
        let defs = &v["$defs"];
        let mut node = defs[root].clone();
        for part in ["encoder", "channel_guard"] {
            let next = node["properties"][part].clone();
            let next = match next["$ref"].as_str() {
                Some(r) => defs[r.trim_start_matches("#/$defs/")].clone(),
                None => next,
            };
            assert!(!next.is_null(), "{kind:?} {root} lacks {part}");
            node = next;
        }
        node["properties"].clone()
    };
    for kind in [SchemaKind::Preset, SchemaKind::Config] {
        let props = guard(kind, "PartialProfile");
        for c in ["r", "g", "b", "a"] {
            assert_eq!(props[c]["type"], "boolean", "{kind:?} {c}: {props}");
        }
        let doc = props["a"]["description"].as_str().unwrap_or_default();
        assert!(doc.contains("alpha.exact_opaque"), "{doc}");
    }
    let v: serde_json::Value = serde_json::from_str(&schema_json(SchemaKind::Profile)).unwrap();
    let props = &v["$defs"]["ChannelGuard"]["properties"];
    assert_eq!(props["g"]["type"], "boolean", "{props}");
    assert!(props.get("a").is_none(), "{props}");
}

/// `[defaults]` takes no `packing.fill` (Note FM16), so an editor doesn't offer one there; the other tables do.
#[test]
fn the_defaults_schema_offers_no_fill() {
    for kind in [SchemaKind::Config, SchemaKind::Preset] {
        let v: serde_json::Value = serde_json::from_str(&schema_json(kind)).unwrap();
        let props = |r: &serde_json::Value| {
            let name = r["$ref"].as_str().unwrap().trim_start_matches("#/$defs/");
            v["$defs"][name]["properties"].clone()
        };
        let defaults = props(&props(&v["properties"]["defaults"])["packing"]);
        assert!(defaults.get("fill").is_none(), "{defaults}");
        assert!(defaults.get("enabled").is_some(), "{defaults}");
        let rmaos = &v["properties"]["subtypes"]["additionalProperties"];
        assert!(props(&props(rmaos)["packing"]).get("fill").is_some());
    }
}

/// Note RC: a preset's `[categories]` has three names, each with a type's settings, and its `[defaults]` takes no
/// `mips`. A config has no categories and takes `mips` for every type.
#[test]
fn only_the_preset_schema_has_categories() {
    let read = |kind| -> serde_json::Value { serde_json::from_str(&schema_json(kind)).unwrap() };
    let (preset, config) = (read(SchemaKind::Preset), read(SchemaKind::Config));
    let defaults = |v: &serde_json::Value| {
        let name = v["properties"]["defaults"]["$ref"].as_str().unwrap();
        v.pointer(name.trim_start_matches('#')).unwrap()["properties"].clone()
    };
    assert!(defaults(&config).get("mips").is_some());
    assert!(defaults(&preset).get("mips").is_none() && defaults(&preset).get("format").is_some());
    assert!(config["properties"].get("categories").is_none());
    let categories = &preset["properties"]["categories"];
    assert_eq!(categories["additionalProperties"], false, "{categories}");
    let names = categories["properties"].as_object().unwrap();
    assert_eq!(
        names.keys().collect::<Vec<_>>(),
        ["color", "data", "normal"]
    );
    for table in names.values() {
        assert_eq!(
            table,
            &preset["properties"]["subtypes"]["additionalProperties"]
        );
    }
}

/// Audit REPORT #17 (Note BC): every settable field (`FIELD_PATHS`, which `[files]` entries accept) is in the
/// config schema's `[files]` entry, including `reencode`; `subtype` is not a `[files]` field.
#[test]
fn the_files_entry_schema_accepts_every_field_path() {
    let v: serde_json::Value = serde_json::from_str(&schema_json(SchemaKind::Config)).unwrap();
    let defs = &v["$defs"];
    let resolve = |s: &serde_json::Value| -> serde_json::Value {
        match s["$ref"].as_str() {
            Some(r) => defs[r.trim_start_matches("#/$defs/")].clone(),
            None => s.clone(),
        }
    };
    for path in engine::overrides::FIELD_PATHS {
        if *path == "subtype" {
            continue;
        }
        let mut node = defs["FileEntry"].clone();
        for part in path.split('.') {
            let next = resolve(&node)["properties"][part].clone();
            assert!(!next.is_null(), "[files] schema lacks {path}");
            node = next;
        }
    }
}

/// Note NQ5: `mips.alpha_filter` is for presets and config tables only, so the `[files]` entry and the `[[rules]]`
/// overrides do not offer it (`file_entry` and the rule check refuse it), while `PartialMipSpec` still does.
#[test]
fn the_files_entry_schema_has_no_alpha_filter() {
    let v: serde_json::Value = serde_json::from_str(&schema_json(SchemaKind::Config)).unwrap();
    let defs = &v["$defs"];
    let resolve = |s: &serde_json::Value| -> serde_json::Value {
        match s["$ref"].as_str() {
            Some(r) => defs[r.trim_start_matches("#/$defs/")].clone(),
            None => s.clone(),
        }
    };
    for root in ["FileEntry", "RuleOverrides"] {
        let mips = resolve(&resolve(&defs[root])["properties"]["mips"]);
        assert!(!mips["properties"].is_null(), "{root} mips: {mips}");
        assert!(
            mips["properties"].get("alpha_filter").is_none(),
            "{root}: {mips}"
        );
        assert!(mips["properties"].get("filter").is_some(), "{root}");
    }
    assert_eq!(
        resolve(&defs["Rule"]["properties"]["overrides"]),
        defs["RuleOverrides"]
    );
    assert!(
        defs["PartialMipSpec"]["properties"]
            .get("alpha_filter")
            .is_some(),
        "{}",
        defs["PartialMipSpec"]
    );
}

/// Notes NR9, SD2: the planner writes these two fields on a resolved profile, so the schemas of what Tessalith writes
/// describe them (their profile object refuses unknown keys), and the schemas of what a user writes don't.
#[test]
fn planner_written_profile_fields_are_in_the_output_schemas_only() {
    use engine::config::{Subtype, Target};
    let mut p = engine::presets::PresetRegistry::builtin()
        .unwrap()
        .base_profile(Target::Cs, Subtype::Diffuse);
    p.source_reread = true;
    p.edge_evidence = Some(engine::edge_evidence::EdgeEvidence {
        u_wrap: Some(true),
        v_wrap: None,
    });
    let written = serde_json::to_value(&p).unwrap();
    for kind in SchemaKind::FILES {
        let schema: serde_json::Value = serde_json::from_str(&schema_json(kind)).unwrap();
        let resolved = matches!(
            kind,
            SchemaKind::Profile | SchemaKind::Event | SchemaKind::Manifest
        );
        for field in ["source_reread", "edge_evidence"] {
            let text = schema.to_string();
            assert_eq!(
                text.contains(&format!("\"{field}\"")),
                resolved,
                "{field} {kind:?}"
            );
        }
        if resolved {
            let def = if kind == SchemaKind::Profile {
                &schema
            } else {
                &schema["$defs"]["Profile"]
            };
            for key in written.as_object().unwrap().keys() {
                assert!(def["properties"][key].is_object(), "{key} {kind:?}");
            }
        }
    }
}
