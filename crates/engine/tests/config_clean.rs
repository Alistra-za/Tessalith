//! What the cleaner takes out of a refused settings file, and what it says about it (Note PV).
use engine::api::{BatchRequest, CancelToken, Engine};
use engine::config::{MipFilter, ResizeMode, Subtype, Target};
use engine::config_clean::{
    clean, judge, typed_config, typed_preset, ChoiceId, Origin, Skipped, CHOICES,
};
use engine::events::{Reporter, VecSink};
use engine::overrides::FIELD_PATHS;
use engine::presets::{
    chain_doc, finish_profile, ConfigFile, PresetFile, PresetRegistry, Provenance,
};
use engine::schemas::{schema_json, SchemaKind};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use toml::Table;

/// Every project text of these tests with something to take out.
static FAULTS: std::sync::LazyLock<BTreeSet<String>> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("config_faults.json")).expect("a list of texts")
});

fn table(text: &str) -> Table {
    toml::from_str(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// `text` cleaned, and the list. Whatever was in it, the strict code takes the rest, and there is nothing left to clean.
fn cleaned(text: &str, origin: Origin) -> (Table, Vec<Skipped>) {
    let mut t = table(text);
    let list = clean(&mut t, origin, "sdc.toml");
    // The GUI's `skipped_settings::every_edit_keeps_the_text_it_is_not_for` runs its edits over that file. A setting of
    // the schema with a value no setting takes is one kind.
    if origin == Origin::Project && !list.is_empty() && !text.ends_with(" = [\"?\"]\n") {
        assert!(
            FAULTS.contains(text),
            "add it to config_faults.json: {}",
            serde_json::to_string(text).unwrap()
        );
    }
    if origin != Origin::Preset {
        let c = ConfigFile::parse(&toml::to_string(&t).unwrap(), "sdc.toml")
            .and_then(|c| judge(&c, origin));
        assert!(c.is_ok(), "{text}\nleft: {t}\n{c:?}");
    }
    let mut again = t.clone();
    assert_eq!(clean(&mut again, origin, "sdc.toml"), [], "{text}");
    assert_eq!(again, t);
    (t, list)
}

fn strictly_refused(text: &str, origin: Origin) -> bool {
    ConfigFile::parse(text, "sdc.toml")
        .and_then(|c| judge(&c, origin))
        .is_err()
}

/// `text` has one fault: it is listed once, at `path` with `says`, and what is left is `without`.
fn one(text: &str, without: &str, path: &[&str], says: &str) {
    assert!(strictly_refused(text, Origin::Project), "loads: {text}");
    let (t, list) = cleaned(text, Origin::Project);
    assert_eq!(list.len(), 1, "{text}: {list:#?}");
    assert_eq!(list[0].path, path, "{text}");
    assert_eq!(list[0].text(), says, "{text}");
    assert_eq!(t, table(without), "{text}");
}

/// Dotted path of each setting that the definition `name` of the config schema offers.
fn offered(schema: &serde_json::Value, name: &str) -> BTreeSet<String> {
    fn walk(s: &serde_json::Value, node: &serde_json::Value, at: &str, out: &mut BTreeSet<String>) {
        let target = node["$ref"]
            .as_str()
            .and_then(|r| s.pointer(r.trim_start_matches('#')));
        match target.unwrap_or(node)["properties"].as_object() {
            Some(props) => {
                for (key, child) in props {
                    let path = if at.is_empty() {
                        key.clone()
                    } else {
                        format!("{at}.{key}")
                    };
                    walk(s, child, &path, out);
                }
            }
            None => {
                out.insert(at.to_string());
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(schema, &schema["$defs"][name], "", &mut out);
    assert!(out.len() > 40, "{name}: {out:?}");
    out
}

/// A value each setting takes, as TOML.
const VALID: [(&str, &str); 84] = [
    ("allow", "[\"DIM-NPOT\"]"),
    ("subtype", "\"glow\""),
    ("reencode", "true"),
    ("color.content", "\"srgb\""),
    ("color.tag", "\"unorm\""),
    ("alpha.policy", "\"cutout\""),
    ("alpha.threshold", "200"),
    ("alpha.compare", "\"ge\""),
    ("alpha.exact_opaque", "true"),
    ("alpha.parallax", "true"),
    ("alpha.exr_straight", "true"),
    ("alpha.keep_hidden_color", "true"),
    ("channels.swizzle", "\"rrr1\""),
    ("channels.flip_green", "true"),
    ("channels.green_convention", "\"opengl\""),
    ("channels.msn_source", "\"swap_gb\""),
    ("channels.reconstruct_z", "true"),
    ("channels.grayscale_source", "\"luma\""),
    ("mips.levels", "2"),
    ("mips.filter", "\"mitchell\""),
    ("mips.edge", "\"auto\""),
    ("mips.anti_ringing", "true"),
    ("mips.kaiser_width", "4"),
    ("mips.normal", "\"renormalize\""),
    ("mips.normal_base", "\"keep\""),
    ("mips.bake_clamp", "0.3"),
    ("mips.variance_bake", "true"),
    ("mips.coverage", "\"off\""),
    ("mips.coverage_rank", "\"tent\""),
    ("mips.coverage_target", "\"sampled\""),
    ("mips.alpha_filter.cutout", "\"mitchell\""),
    ("mips.alpha_filter.blend", "\"kaiser\""),
    ("mips.alpha_filter.cutout_blend", "\"box\""),
    ("format", "\"bc1\""),
    ("header", "\"dx10\""),
    ("resize", "\"half\""),
    ("resize_floor", "256"),
    ("resize_relative_to", "\"slot1\""),
    ("encoder.effort", "\"max\""),
    ("encoder.perceptual", "true"),
    ("encoder.bc7_weights", "\"alpha4\""),
    ("encoder.bc7_flat_tolerance", "\"data\""),
    ("encoder.channel_guard.r", "true"),
    ("encoder.channel_guard.g", "true"),
    ("encoder.channel_guard.b", "true"),
    ("encoder.channel_guard.a", "true"),
    ("encoder.bc1_alpha", "true"),
    ("encoder.bc45_search_radius", "\"max\""),
    ("encoder.bc1_search", "\"fast\""),
    ("encoder.rdo", "\"light\""),
    ("encoder.bc1_weights", "\"channel\""),
    ("validation.mips", "\"smallest\""),
    ("packing.enabled", "false"),
    ("packing.roughness_default", "0.5"),
    ("packing.prefer", "\"raw\""),
    ("packing.recipe", "\"rfaos\""),
    ("packing.fill.roughness", "128"),
    ("packing.fill.metallic", "0"),
    ("packing.fill.ao", "255"),
    ("packing.fill.specular", "10"),
    ("packing.fill.glossiness", "128"),
    ("packing.fill.height", "128"),
    ("packing.fill.opacity", "255"),
    ("packing.fill.fuzz", "0"),
    ("helper.role", "\"opacity\""),
    ("helper.fills", "[\"rmaos.r\"]"),
    ("helper.read", "\"luma\""),
    ("helper.invert", "true"),
    ("cubemap.style", "\"room\""),
    ("cubemap.layout", "\"hcross\""),
    ("cubemap.face_size", "256"),
    ("cubemap.yaw", "90"),
    ("cubemap.mirror", "true"),
    ("cubemap.face_rotate", "[0, 0, 0, 0, 0, 90]"),
    (
        "cubemap.face_flip",
        "[\"none\", \"h\", \"v\", \"none\", \"none\", \"none\"]",
    ),
    ("cubemap.vcross_negz_rotate", "false"),
    ("cubemap.blur", "0.5"),
    ("cubemap.exposure", "0.5"),
    ("cubemap.brightness", "0.1"),
    ("cubemap.contrast", "0.1"),
    ("cubemap.midtones", "1.1"),
    ("cubemap.saturation", "0.9"),
    ("cubemap.tint", "[1, 1, 1]"),
    ("cubemap.highlight_clamp", "4"),
];

/// The published schema is made from the types, so a new profile field that the cleaner doesn't know fails here.
#[test]
fn every_schema_field_has_its_scopes() {
    let schema: serde_json::Value = serde_json::from_str(&schema_json(SchemaKind::Config)).unwrap();
    let [defaults, profile, rule, file] =
        ["Defaults", "PartialProfile", "RuleOverrides", "FileEntry"].map(|n| offered(&schema, n));
    let every: BTreeSet<String> = [&profile, &rule, &file]
        .into_iter()
        .flatten()
        .cloned()
        .chain(FIELD_PATHS.iter().map(|f| f.to_string()))
        .collect();
    // Offered by the schema, refused by the loader: the planner writes these itself.
    let planner = ["target", "category", "subtype"];
    let values: BTreeMap<&str, &str> = VALID.into_iter().collect();
    for (head, offers) in [
        ("[defaults]\n", &defaults),
        ("[subtypes.diffuse]\n", &profile),
        ("[[rules]]\nmatch = {}\n[rules.overrides]\n", &rule),
        ("[files.\"a.png\"]\n", &file),
    ] {
        for field in &every {
            let refused = match head {
                "[files.\"a.png\"]\n" => false,
                _ => planner.contains(&field.as_str()),
            };
            let allowed = offers.contains(field) && !refused;
            // No setting takes this value, so a known field says so and an unknown one says that.
            let (_, list) = cleaned(&format!("{head}{field} = [\"?\"]\n"), Origin::Project);
            assert_eq!(list.len(), 1, "{head}{field}: {list:#?}");
            let known = list[0].reason.starts_with("not a value for this setting")
                || list[0].reason == "unknown code";
            assert_eq!(known, allowed, "{head}{field}: {}", list[0].text());
            if allowed {
                let value = values
                    .get(field.as_str())
                    .unwrap_or_else(|| panic!("no value for {field}: add one to VALID"));
                let text = format!("{head}{field} = {value}\n");
                let (t, list) = cleaned(&text, Origin::Project);
                assert_eq!(list, [], "{text}");
                assert_eq!(t, table(&text));
            }
        }
    }

    // Beside a fault they reach the profile, the guard's A under its other name too.
    let text = "bogus = 1\n[defaults]\nmips.alpha_filter.cutout = \"mitchell\"\n[subtypes.diffuse]\nmips.alpha_filter.blend = \"kaiser\"\nencoder.channel_guard.a = true\n";
    let (c, list) = typed_config(table(text), Origin::Project, "sdc.toml").unwrap();
    assert_eq!(list.len(), 1);
    let registry = PresetRegistry::builtin().unwrap();
    let chain = registry.chain("cs-quality").unwrap();
    let doc = chain_doc(&chain, &[&c], Subtype::Diffuse);
    let p = finish_profile(doc, Target::Cs, Subtype::Diffuse).unwrap();
    assert_eq!(p.mips.alpha_filter.cutout, Some(MipFilter::Mitchell));
    assert_eq!(p.mips.alpha_filter.blend, Some(MipFilter::Kaiser));
    assert!(p.alpha.exact_opaque);
}

/// The same for a preset's own tables (Note RC): `[defaults]` takes no mipmap setting, a category all that a type
/// takes. What the planner writes itself is offered in none.
#[test]
fn a_presets_tables_take_what_its_schema_offers() {
    let schema: serde_json::Value = serde_json::from_str(&schema_json(SchemaKind::Preset)).unwrap();
    for (head, name) in [
        ("[defaults]\n", "PresetDefaults"),
        ("[categories.data]\n", "PartialProfile"),
        (
            "[[rules]]\nmatch = {}\n[rules.overrides]\n",
            "RuleOverrides",
        ),
    ] {
        let offers = offered(&schema, name);
        let untested: Vec<_> = (offers.iter())
            .filter(|f| !VALID.iter().any(|(field, _)| field == f))
            .collect();
        assert!(untested.is_empty(), "{name} offers {untested:?}");
        let mut mips = 0;
        for (field, value) in VALID {
            let (_, list) = cleaned(&format!("{head}{field} = {value}\n"), Origin::Preset);
            assert_eq!(
                list.is_empty(),
                offers.contains(field),
                "{head}{field}: {list:#?}"
            );
            if head == "[defaults]\n" && field.starts_with("mips.") {
                mips += 1;
                assert_eq!(list[0].path, ["defaults", "mips"], "{field}");
                assert_eq!((list.len(), list[0].choice), (1, None), "{field}");
            }
        }
        assert_eq!(mips > 10, name == "PresetDefaults");
    }
}

#[test]
fn each_unusable_part_is_one_entry() {
    // Every kind of settings table, in the three ways to write one.
    for (first, head, label, path) in [
        ("", "defaults", "", vec!["defaults"]),
        (
            "",
            "subtypes.diffuse",
            " [subtypes.diffuse]",
            vec!["subtypes", "diffuse"],
        ),
        (
            "",
            "files.\"a/b.png\"",
            " [files.\"a/b.png\"]",
            vec!["files", "a/b.png"],
        ),
        (
            "[[rules]]\nmatch = {}\n",
            "rules.overrides",
            " [[rules]] #0",
            vec!["rules", "0", "overrides"],
        ),
    ] {
        let without = format!("{first}[{head}.mips]\nlevels = 2\n");
        let within = if first.is_empty() { "" } else { "overrides." };
        for (key, value, says) in [
            (
                "bake_clmp",
                "0.3",
                format!("\"{within}mips.bake_clmp\": unknown setting; did you mean \"mips.bake_clamp\"?"),
            ),
            (
                "filter",
                "\"boxy\"",
                format!("\"{within}mips.filter = boxy\": not a value for this setting; using the default"),
            ),
            (
                "bake_clamp",
                "inf",
                format!("\"{within}mips.bake_clamp = inf\": not a finite number (inf, -inf and nan are refused)"),
            ),
        ] {
            for text in [
                format!("{first}[{head}.mips]\nlevels = 2\n{key} = {value}\n"),
                format!("{first}[{head}]\nmips = {{ levels = 2, {key} = {value} }}\n"),
                format!("{first}[{head}]\nmips.levels = 2\nmips.{key} = {value}\n"),
            ] {
                let (t, list) = cleaned(&text, Origin::Project);
                assert_eq!(list.len(), 1, "{text}: {list:#?}");
                assert_eq!(list[0].path, [&path[..], &["mips", key]].concat(), "{text}");
                assert_eq!(list[0].cause, list[0].path);
                assert_eq!(list[0].text(), format!("sdc.toml{label}: skipped {says}"));
                assert_eq!(t, table(&without), "{text}");
            }
        }
    }
    let file = "[files.\"a.png\"]\nformat = \"bc7\"\n";
    for (text, without, path, says) in [
        // The top level, and tables that are no tables.
        ("bogus = 1\n", "", vec!["bogus"], ": skipped \"bogus\": unknown setting"),
        (
            "[bogus]\na = 1\nb = { c = 2 }\nd = [3]\n",
            "",
            vec!["bogus"],
            ": skipped \"bogus\": unknown setting",
        ),
        (
            "defaults = 5\n",
            "",
            vec!["defaults"],
            ": skipped \"defaults = 5\": not a value for this setting; using the default",
        ),
        (
            "rules = 5\n",
            "",
            vec!["rules"],
            ": skipped \"rules = 5\": not a value for this setting; using the default",
        ),
        (
            "[files]\n\"a.png\" = 5\n",
            "",
            vec!["files", "a.png"],
            " [files.\"a.png\"]: skipped the whole entry: \"5\": not a value for this setting; using the default",
        ),
        (
            "[subtypes.Rmaos]\nformat = \"bc7\"\nresize = \"half\"\n",
            "",
            vec!["subtypes", "Rmaos"],
            " [subtypes]: skipped \"Rmaos\": unknown type; did you mean \"rmaos\"?",
        ),
        (
            "[defaults]\nmips = 5\nformat = \"bc7\"\n",
            "[defaults]\nformat = \"bc7\"\n",
            vec!["defaults", "mips"],
            ": skipped \"mips = 5\": not a value for this setting; using the default",
        ),
        // A number outside its type, and an unknown table with three children.
        (
            "[defaults]\nformat = \"bc7\"\nalpha.threshold = 300\n",
            "[defaults]\nformat = \"bc7\"\n",
            vec!["defaults", "alpha", "threshold"],
            ": skipped \"alpha.threshold = 300\": not a value for this setting; using the default",
        ),
        (
            "[subtypes.normal]\nformat = \"bc7\"\nrnm = { enabled = true, order = [\"bump\"], bump = { mask = true } }\n",
            "[subtypes.normal]\nformat = \"bc7\"\n",
            vec!["subtypes", "normal", "rnm"],
            " [subtypes.normal]: skipped \"rnm\": unknown setting",
        ),
        // Today's sentences.
        (
            "[defaults]\nformat = \"bc7\"\nresize_reference = [2, 2]\n",
            "[defaults]\nformat = \"bc7\"\n",
            vec!["defaults", "resize_reference"],
            ": skipped \"resize_reference\": Tessalith sets it itself, and a hand-written value skews the size checks; remove it",
        ),
        (
            "[subtypes.diffuse]\nformat = \"bc7\"\nsubtype = \"glow\"\n",
            "[subtypes.diffuse]\nformat = \"bc7\"\n",
            vec!["subtypes", "diffuse", "subtype"],
            " [subtypes.diffuse]: skipped \"subtype\": it has no effect there; remove it",
        ),
        (
            "[defaults]\nformat = \"bc7\"\npacking = { enabled = true, fill = { ao = 10, height = 3 } }\n",
            "[defaults]\nformat = \"bc7\"\npacking.enabled = true\n",
            vec!["defaults", "packing", "fill"],
            ": skipped \"packing.fill\": fills are set per set; delete the [defaults] packing.fill line by hand, then set each fill on its packed output's card",
        ),
        (
            "[defaults]\nformat = \"bc7\"\nalpha.policy = \"data\"\n\"alpha.policy\" = \"cutout\"\n",
            "[defaults]\nformat = \"bc7\"\nalpha.policy = \"data\"\n",
            vec!["defaults", "alpha.policy"],
            ": skipped \"alpha.policy\": it is written as one quoted key",
        ),
        // The channel guard's A in its two spellings: they disagree, or only one of them is usable.
        (
            "[defaults]\nalpha.exact_opaque = true\nencoder.channel_guard.a = false\n",
            "[defaults]\nalpha.exact_opaque = true\n",
            vec!["defaults", "encoder", "channel_guard", "a"],
            ": skipped \"encoder.channel_guard.a\": `encoder.channel_guard.a` and `alpha.exact_opaque` are one setting; set one",
        ),
        (
            "[defaults]\nalpha.exact_opaque = \"yes\"\nencoder.channel_guard.a = false\n",
            "[defaults]\nencoder.channel_guard.a = false\n",
            vec!["defaults", "alpha", "exact_opaque"],
            ": skipped \"alpha.exact_opaque = yes\": not a value for this setting; using the default",
        ),
        (
            "[defaults]\nalpha.exact_opaque = true\nencoder.channel_guard.a = 1\n",
            "[defaults]\nalpha.exact_opaque = true\n",
            vec!["defaults", "encoder", "channel_guard", "a"],
            ": skipped \"encoder.channel_guard.a = 1\": not a value for this setting; using the default",
        ),
        // `[files]` only.
        (
            "[files.\"a.png\"]\nresize = \"half\"\nformat = \"bc9\"\n",
            "[files.\"a.png\"]\nresize = \"half\"\n",
            vec!["files", "a.png", "format"],
            " [files.\"a.png\"]: skipped \"format = bc9\": not a value for this setting; using the default",
        ),
        (
            &format!("{file}reencode = \"yes\"\n"),
            file,
            vec!["files", "a.png", "reencode"],
            " [files.\"a.png\"]: skipped \"reencode = yes\": not a value for this setting; using the default",
        ),
        (
            &format!("{file}subtype = \"Normal\"\n"),
            file,
            vec!["files", "a.png", "subtype"],
            " [files.\"a.png\"]: skipped \"subtype = Normal\": not a value for this setting; did you mean \"normal\"?",
        ),
        (
            &format!("{file}allow = \"DIM-NPOT\"\n"),
            file,
            vec!["files", "a.png", "allow"],
            " [files.\"a.png\"]: skipped \"allow = DIM-NPOT\": not a value for this setting; using the default",
        ),
        (
            &format!("{file}allow = [\"DIM-NPOT\", \"DIM-SMAL\"]\n"),
            &format!("{file}allow = [\"DIM-NPOT\"]\n"),
            vec!["files", "a.png", "allow", "1"],
            " [files.\"a.png\"]: skipped \"allow = DIM-SMAL\": unknown code; did you mean \"DIM-SMALL\"?",
        ),
        (
            &format!("{file}allow = [3]\n"),
            file,
            vec!["files", "a.png", "allow", "0"],
            " [files.\"a.png\"]: skipped \"allow = 3\": allow codes must be strings",
        ),
        // The other tables.
        (
            "[inputs.\"a.png\"]\nas = \"b.png\"\nnote = \"x\"\n",
            "[inputs.\"a.png\"]\nas = \"b.png\"\n",
            vec!["inputs", "a.png", "note"],
            " [inputs.\"a.png\"]: skipped \"note\": unknown setting",
        ),
        (
            "[export]\nalso = [\"cm\"]\nzip = true\n",
            "[export]\nalso = [\"cm\"]\n",
            vec!["export", "zip"],
            " [export]: skipped \"zip\": unknown setting",
        ),
        (
            "[export.legacy]\nbrightness = \"high\"\n",
            "",
            vec!["export", "legacy", "brightness"],
            " [export.legacy]: skipped \"brightness = high\": not a value for this setting; using the default",
        ),
    ] {
        one(text, without, &path, &format!("sdc.toml{says}"));
    }

    // Two equal codes are two places, and the list goes with its last code; tables left empty by hand stay.
    let (t, list) = cleaned(
        "[files.\"a.png\"]\nallow = [\"NOPE\", \"NOPE\"]\n[files.\"b.png\"]\nallow = []\nmips = {}\n",
        Origin::Project,
    );
    let paths: Vec<_> = list.iter().map(|s| s.path.join("/")).collect();
    assert_eq!(paths, ["files/a.png/allow/0", "files/a.png/allow/1"]);
    assert_eq!(list[0].text(), list[1].text());
    assert_eq!(t, table("[files.\"b.png\"]\nallow = []\nmips = {}\n"));

    // The user config's `[files]` goes as one entry; an empty one loads today and stays.
    let (t, list) = cleaned(
        "[files.\"a.png\"]\nformat = \"bc7\"\n[files.\"b.png\"]\nbogus = 1\n",
        Origin::User,
    );
    assert!(t.is_empty());
    let texts: Vec<_> = list.iter().map(Skipped::text).collect();
    assert_eq!(
        texts,
        ["sdc.toml: skipped \"files\": [files] is only valid in a project sdc.toml"]
    );
    assert_eq!(cleaned("[files]\n", Origin::User).1, []);

    // A preset's own fields and its suffix aliases.
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1\"\nbase = \"cs-quality\"\n";
    let (t, list) = cleaned(
        &format!("{head}hidden = 1\ndescription = 2\nallow = []\n[suffix_aliases]\nmy_n = \"n\"\nbumpy = \"n\"\nshiny = \"gloss\"\nrough = 3\n"),
        Origin::Preset,
    );
    let texts: Vec<_> = list.iter().map(Skipped::text).collect();
    assert_eq!(
        texts,
        [
            "sdc.toml: skipped \"allow\": unknown setting",
            "sdc.toml: skipped \"description = 2\": not a value for this setting; using the default",
            "sdc.toml: skipped \"hidden = 1\": not a value for this setting; using the default",
            "sdc.toml [suffix_aliases]: skipped \"my_n = n\": suffix alias 'my_n' must be lower-case ASCII letters and digits, without '_'",
            "sdc.toml [suffix_aliases]: skipped \"rough = 3\": not a value for this setting; using the default",
            "sdc.toml [suffix_aliases]: skipped \"shiny = gloss\": suffix alias 'shiny' maps to 'gloss', which is not a canonical suffix",
        ]
    );
    assert_eq!(
        t,
        table(&format!("{head}[suffix_aliases]\nbumpy = \"n\"\n"))
    );

    // Text from the file stays on one line and short; the path is the file's own.
    for (text, origin, path, says) in [
        (
            format!("{head}[suffix_aliases]\nbumpy = \"bad\\nsuffix\"\n"),
            Origin::Preset,
            vec!["suffix_aliases", "bumpy"],
            " [suffix_aliases]: skipped \"bumpy = bad\\nsuffix\": suffix alias 'bumpy' maps to 'bad\\nsuffix', which is not a canonical suffix",
        ),
        (
            "[files.\"a\\n\\u0007.png\"]\n\"b\\tc\" = 1\n".into(),
            Origin::Project,
            vec!["files", "a\n\u{7}.png", "b\tc"],
            " [files.\"a\\n\\u{7}.png\"]: skipped \"b\\tc\": unknown setting",
        ),
    ] {
        let (_, list) = cleaned(&text, origin);
        assert_eq!(list[0].path, path);
        assert_eq!(list[0].text(), format!("sdc.toml{says}"));
    }
    let (_, list) = cleaned(
        &format!("[defaults]\nformat = \"a\\nb{}\"\n", "c".repeat(500)),
        Origin::Project,
    );
    assert!(list[0].written.starts_with("format = a\\nbccc") && list[0].written.len() < 80);
}

/// The three tables that only a project may hold are judged by whose file it is, and an empty `[files]` or `[inputs]`
/// holds nothing.
#[test]
fn the_user_config_is_judged_without_a_projects_tables() {
    let judged = |text: &str, origin| {
        judge(&ConfigFile::parse(text, "c.toml").unwrap(), origin).map_err(|e| e.to_string())
    };
    for (table, text) in [
        ("files", "[files.\"a.png\"]\nformat = \"bc7\"\n"),
        ("export", "[export]\n"),
        ("inputs", "[inputs.\"a.png\"]\nas = \"b.png\"\n"),
    ] {
        assert_eq!(judged(text, Origin::Project), Ok(()));
        assert_eq!(
            judged(text, Origin::User),
            Err(format!("[{table}] is only valid in a project sdc.toml"))
        );
    }
    assert_eq!(judged("[files]\n[inputs]\n", Origin::User), Ok(()));
}

/// A file that can't be read at all is refused, cleaned or not.
#[test]
fn a_version_or_a_preset_without_its_id_is_not_cleaned() {
    for text in [
        "schema_version = 9\nbogus = 1\n",
        "schema_version = 0\n",
        "schema_version = \"1\"\n",
        // A quoted key is taken out everywhere else.
        "[schema_version]\n\"bad.key\" = 1\n",
        "[[schema_version]]\n\"bad.key\" = 1\n",
    ] {
        for origin in [Origin::Project, Origin::User] {
            assert!(typed_config(table(text), origin, "sdc.toml").is_err());
            assert!(
                ConfigFile::read(text, "sdc.toml", origin).is_err(),
                "{text}"
            );
        }
        let mut left = table(text);
        clean(&mut left, Origin::Project, "sdc.toml");
        assert_eq!(left["schema_version"], table(text)["schema_version"]);
    }
    let preset = "[schema_version]\n\"a.b\" = 1\n[id]\n\"a.b\" = 1\n[version]\n\"a.b\" = 1\n";
    let mut left = table(preset);
    assert_eq!(clean(&mut left, Origin::Preset, "p.toml"), []);
    assert_eq!(left, table(preset));
    for text in [
        "id = \"x\"\nversion = \"1\"\n",
        "schema_version = 1\nid = 3\nversion = \"1\"\n",
        "schema_version = 1\nid = \"x\"\n",
    ] {
        assert!(typed_preset(table(text), "p.toml").is_err(), "{text}");
    }
}

/// The path and choice of each entry for `text`.
fn choices(text: &str, origin: Origin) -> Vec<(String, Option<ChoiceId>)> {
    let (_, list) = cleaned(text, origin);
    list.iter().map(|s| (s.path.join("/"), s.choice)).collect()
}

/// A key with a dot in it is one name to TOML. Where the name of a setting belongs it is a choice by itself, whatever it
/// looks like and whatever stands beside it. The strict parse refuses each of these as a
/// config.
#[test]
fn a_quoted_dotted_setting_is_a_choice_and_never_a_guess() {
    use ChoiceId::Quoted;
    use Origin::{Preset, Project, User};
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1\"\n";
    for (origins, text, path) in [
        // The top level, with and without the setting it could mean.
        (&[Project, User][..], "\"export.skip\" = [\"a\"]\n", "export.skip"),
        (&[Project], "\"export.skip\" = [\"a\"]\n[export]\nskip = []\n", "export.skip"),
        (&[Project, User], "\"exprt.skp\" = [\"a\"]\n", "exprt.skp"),
        (&[Project, User], "\"a.b\" = 1\n", "a.b"),
        (&[Project, User], "\"inputs.a.png\" = { as = \"b.png\" }\n", "inputs.a.png"),
        (
            &[Project, User, Preset],
            "\"defaults.validation.mips\" = \"all\"\n[defaults]\nvalidation.mips = \"all\"\n",
            "defaults.validation.mips",
        ),
        (
            &[Project, User, Preset],
            "\"subtypes.validation.mips\" = \"all\"\n",
            "subtypes.validation.mips",
        ),
        (
            &[Project],
            "\"files.wall.png.validation.mips\" = [{ helper.fills = [] }]\n[files.\"wall.png\"]\nvalidation.mips = \"all\"\n",
            "files.wall.png.validation.mips",
        ),
        (
            &[Project, User],
            "\"files.wall.validation_mips.png\" = { resize = \"half\" }\n",
            "files.wall.validation_mips.png",
        ),
        // Every table with settings in it.
        (&[Project], "[export]\nskip = [\"wall\"]\n\"sk.ip\" = [\"wall\"]\n", "export/sk.ip"),
        (&[Project], "[export]\n\"names.pbr\" = \"x\"\nnames.pbr = \"y\"\n", "export/names.pbr"),
        (&[Project], "[export.names]\n\"p.br\" = \"x\"\n", "export/names/p.br"),
        (&[Project], "[export.legacy]\n\"bright.ness\" = 1\n", "export/legacy/bright.ness"),
        (
            &[Project, User, Preset],
            "[defaults]\n\"helper.fills\" = []\n",
            "defaults/helper.fills",
        ),
        (
            &[Project, User, Preset],
            "[defaults]\nalpha.policy = \"data\"\n\"alpha.policy\" = \"cutout\"\n",
            "defaults/alpha.policy",
        ),
        (
            &[Project, User, Preset],
            "[defaults]\nvalidation.\"mi.ps\" = \"all\"\n",
            "defaults/validation/mi.ps",
        ),
        (
            &[Project, User, Preset],
            "[subtypes.normal]\n\"validation.mips\" = \"all\"\n",
            "subtypes/normal/validation.mips",
        ),
        (
            &[Project, User, Preset],
            "[subtypes.Unknown]\n\"valid.ation\".mips = \"all\"\n",
            "subtypes/Unknown/valid.ation",
        ),
        (
            &[Project],
            "[files.\"a.png\"]\nformat = \"bc7\"\n\"helper.fills\" = []\n",
            "files/a.png/helper.fills",
        ),
        (
            &[Project],
            "[inputs.\"a.png\"]\nas = \"b.png\"\n\"a.s\" = \"c.png\"\n",
            "inputs/a.png/a.s",
        ),
        // The entry goes with its only key.
        (&[Project], "[inputs.\"a.png\"]\n\"a.s\" = \"c.png\"\n", "inputs/a.png/a.s"),
        // A rule goes with what can be its condition, and otherwise keeps the rest.
        (
            &[Project, User, Preset],
            "[[rules]]\nmatch = {}\nsubtype = \"glow\"\n\"match.glob\" = \"x\"\n",
            "rules/0",
        ),
        (
            &[Project, User, Preset],
            "[[rules]]\nmatch = { \"gl.ob\" = \"x\" }\nsubtype = \"glow\"\n",
            "rules/0",
        ),
        (
            &[Project, User, Preset],
            "[[rules]]\nmatch = {}\nsubtype = \"glow\"\noverrides.\"mips.filter\" = \"box\"\n",
            "rules/0/overrides/mips.filter",
        ),
        (
            &[Project, User, Preset],
            "[[rules]]\nmatch = {}\noverrides.\"mips.filter\" = \"box\"\n",
            "rules/0",
        ),
    ] {
        for &origin in origins {
            let text = match origin {
                Preset => format!("{head}base = \"cs-quality\"\n{text}"),
                _ => text.to_string(),
            };
            if origin != Preset {
                assert!(strictly_refused(&text, origin), "loads: {text}");
            }
            assert_eq!(
                choices(&text, origin),
                [(path.to_string(), Some(Quoted))],
                "{text}"
            );
        }
    }
    // The names of files, inputs and types are data, and so are those of a preset's aliases.
    let named = "[files.\"validation.mips\"]\nformat = \"bc7\"\n[inputs.\"helper.fills\"]\nas = \"b.png\"\n";
    assert!(!strictly_refused(named, Project));
    let bad = format!("bogus = 1\n{named}");
    assert_eq!(choices(&bad, Project), [("bogus".to_string(), None)]);
    assert_eq!(
        choices("[subtypes.\"a.b\"]\nformat = \"bc7\"\n", Project),
        [("subtypes/a.b".to_string(), None)]
    );
    assert_eq!(
        choices(
            "[suffix_aliases]\n\"validation.mips\" = [\"all\"]\n",
            Preset
        ),
        [("suffix_aliases/validation.mips".to_string(), None)]
    );
    assert_eq!(
        choices(
            "[inputs]\n\"a.png.as\" = \"x\"\n\"a.png\".as = \"y\"\n",
            Project
        ),
        [("inputs/a.png.as".to_string(), Some(ChoiceId::Alias))]
    );
    // What it stands beside is judged as ever.
    assert_eq!(
        choices(
            "[defaults]\n\"a.b\" = 1\nvalidation.mips = \"al\"\n",
            Project
        ),
        [
            ("defaults/a.b".to_string(), Some(Quoted)),
            (
                "defaults/validation/mips".to_string(),
                Some(ChoiceId::Checks)
            ),
        ]
    );
    let (_, list) = cleaned("[export]\nskip = []\n\"sk.ip\" = []\n", Project);
    assert_eq!(
        list[0].ask().unwrap(),
        "sdc.toml [export]: skipped \"sk.ip\": it is written as one quoted key; write it without the quotes, or remove it"
    );
}

/// A misspelt table beside the right one: each setting in it that decides something is a choice where the right table
/// doesn't have it, and a warning where it does.
#[test]
fn a_misspelt_table_beside_the_right_one_is_compared_by_its_settings() {
    use ChoiceId::{Alias, Checks, Fills, Names, Skip, UserExport};
    use Origin::{Preset, Project, User};
    let mips = "validation.mips = \"all\"\n";
    let rule = "[[rules]]\nmatch = {}\n";
    for (origin, wrong, right, there, path, want) in [
        (
            Project,
            "[exprt]\nskip = [\"a\"]\n",
            "[export]\n",
            "skip = []\n",
            "exprt",
            Skip,
        ),
        (
            Project,
            "[exprt]\nalso = [\"cm\"]\nskp = [\"a\"]\n",
            "[export]\nalso = []\n",
            "skip = []\n",
            "exprt",
            Skip,
        ),
        (
            Project,
            "[exprt.nams]\ncm = \"x\"\n",
            "[export.names]\npbr = \"y\"\n",
            "cm = \"z\"\n",
            "exprt",
            Names,
        ),
        (
            Project,
            "[export.nmes]\ncm = \"x\"\n",
            "[export.names]\npbr = \"y\"\n",
            "cm = \"z\"\n",
            "export/nmes",
            Names,
        ),
        (
            User,
            "[exprt]\nskip = [\"a\"]\n",
            "",
            "",
            "exprt",
            UserExport,
        ),
        (
            Project,
            "[input.\"a.png\"]\nas = \"b\"\n",
            "[inputs.\"c.png\"]\nas = \"d\"\n",
            "[inputs.\"a.png\"]\nas = \"e\"\n",
            "input",
            Alias,
        ),
        (
            Project,
            &format!("[defalts]\n{mips}"),
            "[defaults]\nformat = \"bc7\"\n",
            mips,
            "defalts",
            Checks,
        ),
        (
            Project,
            &format!("[subtypse.normal]\n{mips}"),
            &format!("[subtypes.diffuse]\n{mips}"),
            &format!("[subtypes.normal]\n{mips}"),
            "subtypse",
            Checks,
        ),
        (
            Project,
            &format!("[subtypes.Normal]\n{mips}"),
            "[subtypes.normal]\nformat = \"bc7\"\n",
            mips,
            "subtypes/Normal",
            Checks,
        ),
        (
            Preset,
            &format!("[subtypes.Normal]\n{mips}"),
            "[subtypes.normal]\nformat = \"bc7\"\n",
            mips,
            "subtypes/Normal",
            Checks,
        ),
        // Another category's check is no cover for the one the name means.
        (
            Preset,
            &format!("[categories.colr]\n{mips}"),
            &format!("[categories.normal]\n{mips}[categories.color]\nformat = \"bc7\"\n"),
            mips,
            "categories/colr",
            Checks,
        ),
        (
            Preset,
            &format!("[categoriez.color]\n{mips}"),
            &format!("[categories.normal]\n{mips}"),
            &format!("[categories.color]\n{mips}"),
            "categoriez",
            Checks,
        ),
        (
            Project,
            "[filez.\"a.png\"]\nhelper.fills = []\n",
            "[files.\"b.png\"]\nhelper.fills = []\n",
            "[files.\"a.png\"]\nhelper.fills = []\n",
            "filez",
            Fills,
        ),
        // Only the same name in any case is the same entry: a name without its extension can name other files.
        (
            Project,
            "[input.\"WALL.png\"]\nas = \"b\"\n",
            "[inputs.wall]\nas = \"d\"\n",
            "[inputs.\"wall.PNG\"]\nas = \"e\"\n",
            "input",
            Alias,
        ),
        (
            Project,
            "[input.WALL]\nas = \"b\"\n",
            "[inputs.\"wall.png\"]\nas = \"d\"\n",
            "[inputs.wall]\nas = \"e\"\n",
            "input",
            Alias,
        ),
        (
            Project,
            &format!("[filez.\"\u{c4}/A.png\"]\n{mips}"),
            &format!("[files.\"\u{e4}/b.png\"]\n{mips}"),
            &format!("[files.\"\u{e4}/a.PNG\"]\n{mips}"),
            "filez",
            Checks,
        ),
        (
            Project,
            &format!("{rule}overides.{mips}"),
            "overrides.format = \"bc7\"\n",
            &format!("overrides.{mips}"),
            "rules/0/overides",
            Checks,
        ),
        // One setting is there, the other isn't.
        (
            Project,
            &format!("[defalts]\nhelper.fills = []\n{mips}"),
            &format!("[defaults]\n{mips}"),
            "",
            "defalts",
            Fills,
        ),
    ] {
        let list = |text: &str| -> Vec<_> {
            let list = choices(text, origin).into_iter();
            list.filter(|(at, _)| at == path).collect()
        };
        let lost = format!("{wrong}{right}");
        assert_eq!(list(&lost), [(path.to_string(), Some(want))], "{lost}");
        if !there.is_empty() {
            let text = format!("{lost}{there}");
            assert_eq!(list(&text), [(path.to_string(), None)], "{text}");
        }
    }
    // What isn't a table has no settings to compare.
    assert_eq!(
        choices("exprt = 3\n[export]\nalso = []\n", Project),
        [("exprt".to_string(), None)]
    );
}

/// A misspelt name is judged by what the file held under the right one, not by what cleaning left of it. In `[files]` and
/// `[inputs]` that is the entry of the same name, in any case.
#[test]
fn a_misspelt_table_is_judged_by_what_the_file_held() {
    use ChoiceId::*;
    use Origin::{Preset as InPreset, Project, User};
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1\"\n";
    let mips = "validation.mips = \"all\"\n";
    let mut wrong = vec![];
    let mut check = |origin: Origin, text: &str, want: &[(&str, Option<ChoiceId>)]| {
        let text = match origin {
            InPreset => format!("{head}{text}"),
            _ => text.to_string(),
        };
        let got = choices(&text, origin);
        let got: Vec<_> = got.iter().map(|(at, id)| (at.as_str(), *id)).collect();
        if got != want {
            wrong.push(format!("{origin:?}\n{text}got  {got:?}\nwant {want:?}\n"));
        }
    };
    // The right table is emptied with only warnings.
    for (emptied, gone) in [
        ("[export]\nzip = true\n", "export/zip"),
        (
            "[export.legacy]\nbrightnes = 1\n",
            "export/legacy/brightnes",
        ),
    ] {
        for (lost, id) in [
            ("[exprt]\nalso = [\"cm\"]\n", Also),
            ("[exprt]\nskip = [\"a\"]\n", Skip),
            ("[exprt.names]\ncm = \"x\"\n", Names),
        ] {
            check(
                Project,
                &format!("{emptied}{lost}"),
                &[(gone, None), ("exprt", Some(id))],
            );
        }
    }
    for (table, right) in [
        ("defaultz", "defaults"),
        ("subtypez.normal", "subtypes.normal"),
        ("filez.\"a.png\"", "files.\"a.png\""),
    ] {
        let gone = format!(
            "{}/format",
            right.replace('.', "/").replace("\"a/png\"", "a.png")
        );
        let key = table.split('.').next().unwrap();
        for (setting, id) in [(mips, Checks), ("helper.fills = []\n", Fills)] {
            check(
                Project,
                &format!("[{right}]\nformat = \"bc9\"\n[{table}]\n{setting}"),
                &[(&gone, None), (key, Some(id))],
            );
        }
    }
    check(
        InPreset,
        &format!("[defaults]\nformat = \"bc9\"\n[defaultz]\n{mips}"),
        &[("defaults/format", None), ("defaultz", Some(Checks))],
    );
    check(
        Project,
        &format!("[[rules]]\nmatch = {{}}\nsubtype = \"glow\"\noverides.{mips}overrides.format = \"bc9\"\n"),
        &[
            ("rules/0/overides", Some(Checks)),
            ("rules/0/overrides/format", None),
        ],
    );
    // The right one is a choice itself, so the run stops there; the misspelt one asks for what the right one never held.
    check(
        Project,
        "[inputs.\"c.png\"]\nsa = \"d\"\n[inputz.\"a.png\"]\nas = \"b\"\n",
        &[("inputs/c.png", Some(Alias)), ("inputz", Some(Alias))],
    );
    check(
        Project,
        "[export]\nnames = { pbrr = \"y\" }\nnmes = { cm = \"x\" }\n",
        &[
            ("export/names/pbrr", Some(Names)),
            ("export/nmes", Some(Names)),
        ],
    );
    check(
        Project,
        "[export]\nalso = 3\n[exprt]\nskip = [\"a\"]\n",
        &[("export/also", Some(Also)), ("exprt", Some(Skip))],
    );
    // It held the setting, though not a usable one: that text is the choice.
    check(
        Project,
        "[export]\nalso = 3\n[exprt]\nalso = [\"cm\"]\n",
        &[("export/also", Some(Also)), ("exprt", None)],
    );
    check(
        Project,
        &format!("[defaults]\nvalidation.mips = \"al\"\n[defaultz]\n{mips}"),
        &[
            ("defaults/validation/mips", Some(Checks)),
            ("defaultz", None),
        ],
    );
    for origin in [Project, User] {
        check(
            origin,
            "target = \"skyrim\"\ntargt = \"cs\"\n",
            &[("targt", None)],
        );
        check(
            origin,
            "preset = 3\nprezet = \"x\"\n",
            &[("preset", Some(Preset)), ("prezet", None)],
        );
    }
    check(
        InPreset,
        "base = 3\nbse = \"cs-quality\"\n",
        &[("base", Some(PresetBase)), ("bse", None)],
    );
    // The names are all there; what else the entry held isn't, and an alias entry never holds it.
    for (setting, id) in [(mips, Checks), ("helper.fills = []\n", Fills)] {
        check(
            Project,
            &format!("[input.\"a.png\"]\nas = \"b\"\n{setting}[inputs.\"a.png\"]\nas = \"b\"\n"),
            &[("input", Some(id))],
        );
    }
    // Another entry that also names the file covers nothing: the name alone doesn't say which files it is for.
    let fills = "helper.fills = []\n";
    let lost = format!("[filez.\"wall.png\"]\n{mips}{fills}");
    for (stem, own, want) in [(mips, fills, Checks), (fills, mips, Fills)] {
        check(
            Project,
            &format!("[files.wall]\n{stem}[files.\"wall.png\"]\n{own}{lost}"),
            &[("filez", Some(want))],
        );
    }
    check(
        Project,
        &format!("[files.\"WALL.png\"]\n{mips}[files.\"wall.PNG\"]\n{fills}{lost}"),
        &[("filez", None)],
    );
    check(
        Project,
        &format!("[files.\"wall.png\"]\n{mips}{fills}[filez.wall]\n{mips}"),
        &[("filez", Some(Checks))],
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What stands where an alias belongs can hold the checks of the whole preset.
#[test]
fn a_lost_alias_table_does_not_hide_a_choice() {
    for (text, path) in [
        ("[suffix_aliases.zz9]\nvalidation.mips = \"all\"\n", "zz9"),
        (
            "[suffix_aliases.validation]\nmips = \"all\"\n",
            "validation",
        ),
    ] {
        assert_eq!(
            choices(text, Origin::Preset),
            [(format!("suffix_aliases/{path}"), Some(ChoiceId::Checks))],
            "{text}"
        );
    }
    // The name of an alias is the user's.
    assert_eq!(
        choices("[suffix_aliases]\nvalidation = \"nope\"\n", Origin::Preset),
        [("suffix_aliases/validation".to_string(), None)]
    );
}

/// Whatever goes, and wherever, a setting inside it that decides what is checked or filled goes with it. `--target` and
/// `--preset` settle a lost mode or preset, but not what was inside.
#[test]
fn nothing_that_is_dropped_hides_a_choice_inside_it() {
    use ChoiceId::{Checks, Fills};
    let entry = "[inputs.\"a.png\"]\nas = \"b.png\"\n";
    let rule = "[[rules]]\nmatch = {}\nsubtype = \"glow\"\n";
    for (head, dropped, path) in [
        (entry, "@", "inputs/a.png/@"),
        (entry, "x = { @ }", "inputs/a.png/x"),
        ("", "target = { @ }", "target"),
        ("", "preset = { @ }", "preset"),
        ("", "targt = { @ }", "targt"),
        ("[export]\n", "zip = { @ }", "export/zip"),
        ("[export]\nalso = []\n", "alos = { @ }", "export/alos"),
        ("[export.legacy]\n", "@", "export/legacy/@"),
        (
            "[files.\"a.png\"]\n",
            "allow = [{ @ }]",
            "files/a.png/allow/0",
        ),
        ("[files.\"a.png\"]\n", "allow = { @ }", "files/a.png/allow"),
        (rule, "overrides = [{ @ }]", "rules/0/overrides"),
    ] {
        for (setting, key, want) in [
            ("validation.mips = \"all\"", "validation", Checks),
            ("validation_mips = \"all\"", "validation_mips", Checks),
            ("helper.fills = []", "helper", Fills),
        ] {
            let text = format!("{head}{}\n", dropped.replace('@', setting));
            if path == "target" {
                // A target table now refuses the file before any settings can be dropped.
                assert!(ConfigFile::read(&text, "sdc.toml", Origin::Project).is_err());
                continue;
            }
            assert_eq!(
                choices(&text, Origin::Project),
                [(path.replace('@', key), Some(want))],
                "{text}"
            );
        }
    }
    let text = "[subtypes.validation]\nmips = \"all\"\n";
    assert_eq!(
        choices(text, Origin::Project),
        [("subtypes/validation/mips".to_string(), None)]
    );
}

/// The spelling with `_` is the same choice in a table that goes whole as in one that stays.
#[test]
fn an_underscore_in_a_dropped_table_does_not_hide_the_choice() {
    for (text, path) in [
        (
            "[subtypes.Unknown]\nvalidation_mips = \"all\"\n",
            "subtypes/Unknown",
        ),
        ("[filez.\"a.png\"]\nvalidation_mips = \"all\"\n", "filez"),
        (
            "[subtypes.Normal]\nvalidation_mips = \"all\"\n",
            "subtypes/Normal",
        ),
        (
            "[subtypes.Normal]\nvalidation_mips = \"all\"\n[subtypes.normal]\nformat = \"bc7\"\n",
            "subtypes/Normal",
        ),
        (
            "[defalts]\nvalidation_mips = \"all\"\n[defaults]\nformat = \"bc7\"\n",
            "defalts",
        ),
    ] {
        assert_eq!(
            choices(text, Origin::Project),
            [(path.to_string(), Some(ChoiceId::Checks))],
            "{text}"
        );
    }
}

/// The keys of `[files]` and `[inputs]` are the user's file names, whatever they look like.
#[test]
fn a_file_name_is_no_setting() {
    use ChoiceId::{Checks, Fills};
    use Origin::{Preset, Project, User};
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1\"\n";
    for (table, origin) in [
        ("files", User),
        ("filez", User),
        ("filez", Project),
        ("files", Preset),
    ] {
        for (file, setting, want) in [
            ("validation.mips.png", "resize = \"half\"", None),
            ("validation", "mips.levels = 1", None),
            ("helper", "fills.x = 1", None),
            ("validation.mips.png", "helper.fills = []", Some(Fills)),
            ("a.png", "validaton.mips = \"all\"", Some(Checks)),
        ] {
            let head = if origin == Preset { head } else { "" };
            let text = format!("{head}[{table}.\"{file}\"]\n{setting}\n");
            assert_eq!(
                choices(&text, origin),
                [(table.to_string(), want)],
                "{text}"
            );
        }
    }
}

#[test]
fn a_misspelling_beside_the_right_name_is_no_choice_where_neither_is_allowed() {
    use ChoiceId::Fills;
    for (head, at) in [
        ("[defaults]\n", "defaults"),
        ("[subtypes.diffuse]\n", "subtypes/diffuse"),
        (
            "[[rules]]\nmatch = {}\nsubtype = \"glow\"\n[rules.overrides]\n",
            "rules/0/overrides",
        ),
    ] {
        let text = format!("{head}helper.fills = []\nhelpr = {{ fills = [] }}\n");
        assert_eq!(
            choices(&text, Origin::Project),
            [
                (format!("{at}/helper"), Some(Fills)),
                (format!("{at}/helpr"), None)
            ],
            "{text}"
        );
    }
}

#[test]
fn each_choice_is_marked() {
    use ChoiceId::*;
    use Origin::{Preset as InPreset, Project, User};
    let mut met = vec![];
    let mut marks = |text: &str, origin: Origin, want: &[(&str, Option<ChoiceId>)]| {
        let (_, list) = cleaned(text, origin);
        let got: Vec<_> = list.iter().map(|s| (s.path.join("/"), s.choice)).collect();
        let got: Vec<_> = got.iter().map(|(p, c)| (p.as_str(), *c)).collect();
        assert_eq!(got, want, "{origin:?}\n{text}");
        assert!(list.iter().all(|s| s.is_open() == s.choice.is_some()));
        met.extend(list.iter().filter_map(|s| s.choice));
    };
    for origin in [Project, User] {
        marks(
            "target = \"cs\"\npreset = \"vanilla-quality\"\n",
            origin,
            &[],
        );
        marks("target = \"skyrim\"\n", origin, &[]);
        marks("targt = \"cs\"\n", origin, &[("targt", Some(Target))]);
        marks(
            "targt = \"cs\"\ntarget = \"cs\"\n",
            origin,
            &[("targt", None)],
        );
        marks("preset = 3\n", origin, &[("preset", Some(Preset))]);
        marks("prest = \"x\"\n", origin, &[("prest", Some(Preset))]);
        marks(
            "prest = \"x\"\npreset = \"x\"\n",
            origin,
            &[("prest", None)],
        );
    }
    for (text, want) in [
        (
            "[export]\nalso = [\"cm\"]\nskip = [\"a\"]\nnames.cm = \"x\"\n",
            &[][..],
        ),
        ("export = 3\n", &[("export", Some(Also))]),
        ("[exprt]\nalso = [\"cm\"]\n", &[("exprt", Some(Also))]),
        (
            "[exprt]\nalso = [\"cm\"]\n[export]\n",
            &[("exprt", Some(Also))],
        ),
        (
            "[export]\nalso = [\"cm\", \"vanila\"]\n",
            &[("export/also", Some(Also))],
        ),
        ("[export]\nalso = \"cm\"\n", &[("export/also", Some(Also))]),
        (
            "[export]\nalos = [\"cm\"]\n",
            &[("export/alos", Some(Also))],
        ),
        (
            "[export]\nalos = [\"cm\"]\nalso = []\n",
            &[("export/alos", None)],
        ),
        ("[export]\nbogus = 1\n", &[("export/bogus", Some(Also))]),
        ("[export]\nzip = true\n", &[("export/zip", None)]),
        (
            "[export]\nskip = [\"a\", 3]\n",
            &[("export/skip", Some(Skip))],
        ),
        ("[export]\nskp = [\"a\"]\n", &[("export/skp", Some(Skip))]),
        (
            "[export]\nskp = [\"a\"]\nskip = []\n",
            &[("export/skp", None)],
        ),
        (
            "[export]\nnames = \"x\"\n",
            &[("export/names", Some(Names))],
        ),
        (
            "[export]\nnmes = { cm = \"x\" }\n",
            &[("export/nmes", Some(Names))],
        ),
        (
            "[export.names]\npbr = 1\nvanilla = 2\ncm = \"x\"\n",
            &[
                ("export/names/pbr", Some(Names)),
                ("export/names/vanilla", Some(Names)),
            ],
        ),
        (
            "[export.names]\nvanila = \"x\"\n",
            &[("export/names/vanila", Some(Names))],
        ),
        (
            "[export.names]\nvanila = \"x\"\nvanilla = \"y\"\n",
            &[("export/names/vanila", None)],
        ),
        (
            "[export.names]\nbogus = \"x\"\n",
            &[("export/names/bogus", Some(Also))],
        ),
        (
            "[export.legacy]\nbrightnes = 1\n",
            &[("export/legacy/brightnes", None)],
        ),
        ("inputs = 3\n", &[("inputs", Some(Alias))]),
        (
            "[input.\"a.png\"]\nas = \"b.png\"\n",
            &[("input", Some(Alias))],
        ),
        (
            "[input.\"a.png\"]\nas = \"b.png\"\n[inputs.\"c.png\"]\nas = \"d.png\"\n",
            &[("input", Some(Alias))],
        ),
        (
            "[inputs]\n\"a.png\" = \"b.png\"\n",
            &[("inputs/a.png", Some(Alias))],
        ),
        (
            "[inputs.\"a.png\"]\nas = 3\n",
            &[("inputs/a.png", Some(Alias))],
        ),
        (
            "[inputs.\"a.png\"]\nsa = \"b.png\"\n",
            &[("inputs/a.png", Some(Alias))],
        ),
        (
            "[inputs.\"a.png\"]\nas = \"b.png\"\nass = \"c\"\n",
            &[("inputs/a.png/ass", None)],
        ),
    ] {
        marks(text, Project, want);
    }
    for (text, path) in [
        ("[export]\nalso = [\"cm\"]\n", "export"),
        ("[exprt]\nalso = [\"cm\"]\n", "exprt"),
        ("[inputs.\"a.png\"]\nas = \"b.png\"\n", "inputs"),
        ("[input.\"a.png\"]\nas = \"b.png\"\n", "input"),
    ] {
        marks(text, User, &[(path, Some(UserExport))]);
    }

    // `validation.mips` and `helper.fills` in the tables that hold settings.
    for (head, at) in [
        ("[defaults]\n", "defaults"),
        ("[subtypes.diffuse]\n", "subtypes/diffuse"),
        ("[files.\"a.png\"]\n", "files/a.png"),
        (
            "[[rules]]\nmatch = {}\n[rules.overrides]\nformat = \"bc7\"\n",
            "rules/0/overrides",
        ),
    ] {
        for (written, path, want) in [
            (
                "validation.mips = \"none\"",
                "validation/mips",
                Some(Checks),
            ),
            ("validation = 5", "validation", Some(Checks)),
            ("validaton.mips = \"all\"", "validaton", Some(Checks)),
            ("validaton = 5", "validaton", Some(Checks)),
            ("validation.mpis = \"all\"", "validation/mpis", Some(Checks)),
            ("validation_mips = \"all\"", "validation_mips", Some(Checks)),
            (
                "\"validation.mips\" = \"all\"",
                "validation.mips",
                Some(Quoted),
            ),
            ("other.validation.mips = \"all\"", "other", Some(Checks)),
            (
                "validation.min_mip_psnr_db = 20",
                "validation/min_mip_psnr_db",
                None,
            ),
            (
                "validaton.mips = \"all\"\nvalidation.mips = \"all\"",
                "validaton",
                None,
            ),
            ("packing.enabled = 3", "packing/enabled", None),
        ] {
            marks(
                &format!("{head}{written}\n"),
                Project,
                &[(&format!("{at}/{path}"), want)],
            );
        }
    }
    // Outside `[files]` no helper setting is known, and `header` is the nearest name of `helper`.
    for (head, at) in [
        ("[defaults]\n", "defaults"),
        ("[subtypes.diffuse]\n", "subtypes/diffuse"),
        (
            "[[rules]]\nmatch = {}\n[rules.overrides]\nformat = \"bc7\"\n",
            "rules/0/overrides",
        ),
    ] {
        for (written, path, want) in [
            ("helper.fills = []", "helper", Some(Fills)),
            ("helper.fils = []", "helper", Some(Fills)),
            ("helpr.fills = []", "helpr", Some(Fills)),
            ("helper = 5", "helper", Some(Fills)),
            ("\"helper.fills\" = []", "helper.fills", Some(Quoted)),
            ("helper.role = \"opacity\"", "helper", None),
        ] {
            let text = format!("{head}{written}\n");
            marks(&text, Project, &[(&format!("{at}/{path}"), want)]);
            assert!(!cleaned(&text, Project).1[0].reason.contains("header"));
        }
    }
    for (written, path, want) in [
        (
            "helper.fills = [\"rmaos.r\", \"nope\"]",
            "helper/fills",
            Some(Fills),
        ),
        ("helper = 5", "helper", Some(Fills)),
        ("helper.fils = [\"rmaos.r\"]", "helper/fils", Some(Fills)),
        ("helpr.fills = [\"rmaos.r\"]", "helpr", Some(Fills)),
        (
            "helpr.fills = [\"rmaos.r\"]\nhelper.fills = []",
            "helpr",
            None,
        ),
        ("helper.role = \"bump\"", "helper/role", None),
        ("subtype = \"Rmaos\"", "subtype", None),
        ("reencode = 1", "reencode", None),
    ] {
        let at = format!("files/a.png/{path}");
        marks(
            &format!("[files.\"a.png\"]\n{written}\n"),
            Project,
            &[(&at, want)],
        );
    }

    // What goes with the table or rule around it, one entry for the whole.
    let rule = "overrides.validation.mips = \"all\"\noverrides.format = \"bc7\"\n";
    for (text, path, want) in [
        (
            format!("[[ruls]]\nmatch = {{}}\n{rule}"),
            "ruls",
            Some(Checks),
        ),
        (
            "[filez.\"a.png\"]\nvalidation.mips = \"all\"\n".into(),
            "filez",
            Some(Checks),
        ),
        (
            "[filez.\"a.png\"]\nhelper.fills = []\n".into(),
            "filez",
            Some(Fills),
        ),
        (
            "[filez.\"a.png\"]\nformat = \"bc7\"\n".into(),
            "filez",
            None,
        ),
        (
            "[subtypes.Nope]\nvalidation.mips = \"all\"\n".into(),
            "subtypes/Nope",
            Some(Checks),
        ),
        (
            "[subtypes.Nope]\nformat = \"bc7\"\n".into(),
            "subtypes/Nope",
            None,
        ),
        (
            "validation.mips = \"all\"\n".into(),
            "validation",
            Some(Checks),
        ),
        (
            format!("[[rules]]\nmatch.glob = \"[\"\n{rule}"),
            "rules/0",
            Some(Checks),
        ),
        (
            "[[rules]]\nmatch.glob = \"[\"\noverrides.validaton.mips = \"all\"\n".into(),
            "rules/0",
            Some(Checks),
        ),
        // Both listed settings go with one entry: less checking is the stronger choice.
        (
            "[subtypes.Unknown]\nhelper.fills = []\nvalidation.mips = \"all\"\n".into(),
            "subtypes/Unknown",
            Some(Checks),
        ),
        (
            "[[rules]]\nmatch.glob = \"[\"\n[rules.overrides]\nhelper.fills = []\nvalidation.mips = \"all\"\n".into(),
            "rules/0",
            Some(Checks),
        ),
        (
            "[[rules]]\nmatch.glob = \"[\"\n[rules.overrides]\nhelper.fills = []\nvalidation_mips = \"all\"\n".into(),
            "rules/0",
            Some(Checks),
        ),
        (
            "[defaults.validaton]\nmips = \"all\"\nhelper.fills = []\n".into(),
            "defaults/validaton",
            Some(Checks),
        ),
        (
            "[[rules]]\nmatch = {}\nsubtype = \"glow\"\n\"overrides.validation.mips\" = \"all\"\n".into(),
            "rules/0",
            Some(Quoted),
        ),
        (
            "[[rules]]\nmatch.glob = \"[\"\noverrides.packing.fill.ao = 3\n".into(),
            "rules/0",
            None,
        ),
    ] {
        marks(&text, Project, &[(path, want)]);
    }

    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1\"\n";
    for (written, path, want) in [
        ("base = 3", "base", Some(PresetBase)),
        ("bse = \"cs-quality\"", "bse", Some(PresetBase)),
        ("bse = \"x\"\nbase = \"x\"", "bse", None),
        ("target = \"cpm\"", "target", Some(PresetBase)),
        ("targt = \"cs\"", "targt", Some(PresetBase)),
        ("targt = \"cs\"\ntarget = \"cs\"", "targt", None),
        (
            "defaults.validation.mips = 1",
            "defaults/validation/mips",
            Some(Checks),
        ),
        ("exprt = 3", "exprt", None),
        ("bse = { helper.fills = [] }", "bse", Some(PresetBase)),
        (
            "[subtypes.Unknown]\nhelper.fills = []\nvalidation.mips = \"all\"",
            "subtypes/Unknown",
            Some(Checks),
        ),
    ] {
        marks(&format!("{head}{written}\n"), InPreset, &[(path, want)]);
    }

    for c in &CHOICES {
        assert!(met.contains(&c.id), "{:?} was never marked", c.id);
        assert!(std::ptr::eq(c.id.row(), c));
        assert!(![c.reason, c.write].contains(&""));
    }
    assert!(met.iter().all(|id| CHOICES.iter().any(|c| c.id == *id)));

    // The entry as another process gets it, and once the user decided.
    let (_, list) = cleaned("targt = \"cs\"\n", Project);
    assert_eq!(
        list[0].text(),
        "sdc.toml: skipped \"targt\": unknown setting; did you mean \"target\"?"
    );
    let mut s: Skipped = serde_json::from_str(&serde_json::to_string(&list[0]).unwrap()).unwrap();
    assert_eq!(s, list[0]);
    s.settled = true;
    assert!(!s.is_open() && s.choice == Some(Target));
}

/// Three rules, the middle one `rule`; cleaned, it must be the file without that rule.
fn dropped(rule: &str, cause: &[&str], says: &str) {
    let [first, last] = ["glow", "diffuse"].map(|st| {
        format!("[[rules]]\nmatch = {{ suffix = \"zz\" }}\nsubtype = \"{st}\"\noverrides.alpha.threshold = 90\n")
    });
    let text = format!("{first}[[rules]]\n{rule}{last}");
    let without = format!("{first}{last}");
    assert!(strictly_refused(&text, Origin::Project), "loads: {rule}");
    let (t, list) = cleaned(&text, Origin::Project);
    assert_eq!(t, table(&without), "{rule}");
    assert_eq!(list.len(), 1, "{rule}: {list:#?}");
    assert_eq!(list[0].path, ["rules", "1"], "{rule}");
    assert_eq!(list[0].cause, [&["rules", "1"], cause].concat(), "{rule}");
    assert_eq!(
        list[0].text(),
        format!("sdc.toml [[rules]] #1: skipped the whole rule: {says}")
    );

    // The numbers of the kept rules are in memory only.
    let (c, _) = typed_config(table(&text), Origin::Project, "sdc.toml").unwrap();
    assert_eq!(
        c.rules.iter().map(|r| r.at).collect::<Vec<_>>(),
        [None, Some(2)]
    );
    let strict = ConfigFile::parse(&without, "sdc.toml").unwrap();
    assert_eq!(
        serde_json::to_string(&c).unwrap(),
        serde_json::to_string(&strict).unwrap()
    );
    // `PresetRegistry::sha256` hashes this JSON.
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1\"\nbase = \"cs-quality\"\n";
    let (p, _) = typed_preset(table(&format!("{head}{text}")), "p.toml").unwrap();
    let strict: PresetFile = toml::from_str(&format!("{head}{without}")).unwrap();
    assert_eq!(
        serde_json::to_string(&p).unwrap(),
        serde_json::to_string(&strict).unwrap()
    );
}

#[test]
fn a_rule_that_lost_a_condition_is_gone() {
    let good = "overrides.alpha.threshold = 200\n";
    for (rule, cause, says) in [
        (good.to_string(), &["match"][..], "\"match\" is missing"),
        (
            format!("mtch = {{ suffix = \"n\" }}\n{good}"),
            &["mtch"],
            "\"mtch\": unknown setting; did you mean \"match\"?",
        ),
        (
            format!("match = 3\n{good}"),
            &["match"],
            "\"match = 3\": not a value for this setting",
        ),
        (
            format!("match = {{ sufix = \"n\" }}\n{good}"),
            &["match", "sufix"],
            "\"match.sufix\": unknown setting; did you mean \"suffix\"?",
        ),
        (
            // One good condition does not save the rule.
            format!("match = {{ suffix = \"n\", min_bit_depth = 300 }}\n{good}"),
            &["match", "min_bit_depth"],
            "\"match.min_bit_depth = 300\": not a value for this setting",
        ),
        (
            format!("match = {{ subtypes = [\"diffuse\", \"Rmaos\"] }}\n{good}"),
            &["match", "subtypes"],
            "\"match.subtypes = [\"diffuse\", \"Rmaos\"]\": not a value for this setting",
        ),
        (
            format!("match = {{}}\n\"match.glob\" = \"armor/**\"\n{good}"),
            &["match.glob"],
            "\"match.glob\": it is written as one quoted key",
        ),
        (
            format!("match = {{}}\n\"mach.glob\" = \"armor/**\"\n{good}"),
            &["mach.glob"],
            "\"mach.glob\": it is written as one quoted key",
        ),
        (
            format!("match = {{}}\nsubtpe = \"glow\"\n{good}"),
            &["subtpe"],
            "\"subtpe\": unknown setting; did you mean \"subtype\"?",
        ),
        (
            // The condition is named, not the override that comes before it in key order.
            format!("match = {{}}\nsubtype = \"Rmaos\"\noverrides.bogus = 1\n{good}"),
            &["subtype"],
            "\"subtype = Rmaos\": not a value for this setting; did you mean \"rmaos\"?",
        ),
        (
            "match = {}\noverrides.mips = { bake_clmp = 0.3 }\n".into(),
            &["overrides", "mips", "bake_clmp"],
            "\"overrides.mips.bake_clmp\": unknown setting; did you mean \"mips.bake_clamp\"?",
        ),
        (
            "match = {}\noverides.format = \"bc7\"\n".into(),
            &["overides"],
            "\"overides\": unknown setting; did you mean \"overrides\"?",
        ),
        (
            "match = {}\noverrides = { subtype = \"glow\" }\n".into(),
            &["overrides", "subtype"],
            "\"overrides.subtype\": set the type with `subtype =` on the rule, not in overrides",
        ),
    ] {
        dropped(&rule, cause, says);
    }
    let bad_glob = "[[rules]]\nmatch.glob = \"**/[x\"\nsubtype = \"glow\"\n";
    let (t, list) = cleaned(bad_glob, Origin::Project);
    assert!(t.is_empty());
    assert!(
        list[0].text().starts_with(
            "sdc.toml [[rules]] #0: skipped the whole rule: \"match.glob = **/[x\": bad glob '**/[x': "
        ),
        "{}",
        list[0].text()
    );

    // A rule that keeps an effect loses only the unusable override.
    for kept in ["subtype = \"glow\"\n", good] {
        let (t, list) = cleaned(
            &format!("[[rules]]\nmatch = {{}}\n{kept}overrides.format = \"bc9\"\n"),
            Origin::Project,
        );
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].path, ["rules", "0", "overrides", "format"]);
        assert_eq!(t, table(&format!("[[rules]]\nmatch = {{}}\n{kept}")));
    }
}

/// The first matching rule decides the type, so a rule without effect must be gone, and one without its condition must
/// not reach the file. `match = {}` still matches every file, and a rule is reported by its number in the file.
#[test]
fn a_later_rule_decides_and_keeps_its_number() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in");
    std::fs::create_dir(&dir).unwrap();
    image::ImageBuffer::from_fn(64, 64, |x, y| image::Rgb([x as u8 * 3, y as u8 * 3, 90]))
        .save(dir.join("rock.png"))
        .unwrap();
    for broken in [
        "match = { glob = \"[\" }\nsubtype = \"height\"\n",
        "match = { sufix = \"n\" }\nsubtype = \"height\"\n",
        "subtype = \"height\"\n",
        "match = {}\noverrides.mips.bake_clmp = 0.3\n",
    ] {
        let text = format!(
            "[[rules]]\nmatch.suffix = \"zz\"\nsubtype = \"normal\"\n[[rules]]\n{broken}\
             [[rules]]\nmatch = {{}}\nsubtype = \"glow\"\noverrides.alpha.threshold = 90\n"
        );
        let (config, list) = typed_config(table(&text), Origin::Project, "sdc.toml").unwrap();
        assert_eq!(list.len(), 1, "{broken}");
        let mut r = BatchRequest::new(vec![dir.clone()], d.path().join("out"), Target::Cs);
        r.project_config_inline = Some(config);
        let rep = Reporter::new(Arc::new(VecSink::default()), "clean");
        let plan = Engine::new()
            .unwrap()
            .plan(r, &rep, &CancelToken::default())
            .unwrap();
        let job = &plan.jobs[0];
        let third = Provenance::Rule("project#2".into());
        assert_eq!(job.profile.subtype, Subtype::Glow, "{broken}");
        assert_eq!(job.provenance["subtype"], third, "{broken}");
        assert_eq!(job.profile.alpha.threshold, 90);
        assert_eq!(job.provenance["alpha.threshold"], third, "{broken}");
    }
}

/// A condition written as one quoted key is still a condition: without it the rule would reach every file.
#[test]
fn a_rule_with_a_quoted_condition_reaches_no_file() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in");
    for f in ["armor/plate.png", "clutter/cup.png"] {
        let f = dir.join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        image::ImageBuffer::from_fn(64, 64, |x, y| image::Rgb([x as u8 * 3, y as u8 * 3, 90]))
            .save(f)
            .unwrap();
    }
    let resized = |rule: &str| {
        let text = format!("[[rules]]\n{rule}overrides.resize = \"half\"\n");
        let (config, _) = typed_config(table(&text), Origin::Project, "sdc.toml").unwrap();
        let mut r = BatchRequest::new(vec![dir.clone()], d.path().join("out"), Target::Cs);
        r.recursive = true;
        r.project_config_inline = Some(config);
        let rep = Reporter::new(Arc::new(VecSink::default()), "clean");
        let plan = Engine::new()
            .unwrap()
            .plan(r, &rep, &CancelToken::default())
            .unwrap();
        let mut files: Vec<_> = plan
            .jobs
            .iter()
            .map(|j| {
                let name = j.input.file_name().unwrap().to_string_lossy().into_owned();
                (name, j.profile.resize == ResizeMode::Half)
            })
            .collect();
        files.sort();
        files
    };
    let want = |plate, cup| {
        vec![
            ("cup.png".to_string(), cup),
            ("plate.png".to_string(), plate),
        ]
    };
    assert_eq!(resized("match.glob = \"**/armor/**\"\n"), want(true, false));
    assert_eq!(resized("match = {}\n"), want(true, true));
    for lost in [
        "\"match.glob\" = \"**/armor/**\"",
        "\"ma.tch\" = { glob = \"**/armor/**\" }",
    ] {
        assert_eq!(
            resized(&format!("match = {{}}\n{lost}\n")),
            want(false, false),
            "{lost}"
        );
    }
}
