//! Note PX27: what an export takes out of `sdc-project.toml` because it can't be used, and what stops it.
use crate::support;
use engine::api::CancelToken;
use engine::config_clean::Skipped;
use sdc_gui::model::export_mode::ExportMode;
use sdc_gui::model::pbr_export::export_blocks;
use sdc_gui::model::AppModel;
use sdc_gui::pgp::project_schema::{find, keys, ProjectKey, ValueKind};
use sdc_gui::project_clean::{clean, Cleaned};
use sdc_gui::settings::GuiSettings;
use serde_json::{json, Value as Json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use support::idle_long;

const ROCK: &str = "landscape/rock01";

fn cleaned(text: &str) -> (toml::Table, Cleaned) {
    let mut doc: toml_edit::DocumentMut = text.parse().unwrap_or_else(|e| panic!("{e}\n{text}"));
    let said = clean(&mut doc);
    (toml::from_str(&doc.to_string()).unwrap(), said)
}

fn read(text: &str) -> toml::Table {
    toml::from_str(text).unwrap()
}

/// Each place with its text, without the file's name.
fn said(list: &[Skipped]) -> Vec<(String, String)> {
    let one = |s: &Skipped| {
        let text = s.text();
        let text = text.strip_prefix("sdc-project.toml").unwrap();
        (s.path.join("|"), text.trim_start().to_string())
    };
    list.iter().map(one).collect()
}

/// (the text around the part, the part, its place, what is said). `@` is where the part stands.
type Part = (&'static str, &'static str, &'static str, &'static str);

const PARTS: &[Part] = &[
    // The file and `[project]`, in each spelling of a table.
    (
        "@[[sets]]\nid = \"a\"\n",
        "colour = 1\n",
        "colour",
        r#": skipped "colour": unknown setting"#,
    ),
    (
        "[project]\njson_name = \"x\"\n@",
        "export_without_review = \"yes\"\n",
        "project|export_without_review",
        r#"[project]: skipped "export_without_review = yes": not true or false"#,
    ),
    (
        "project = { intended = [{ code = \"C\", subject = \"s\", sentence = \"t\" }@] }\n",
        ", { code = \"C\" }",
        "project|intended|1",
        r#"[project]: skipped "intended.1 = { code = "C" }": not code, subject and sentence"#,
    ),
    (
        "[project]\nauto_pbr = [\"a.png\"@, \"b.png\"]\n",
        ", 5",
        "project|auto_pbr|1",
        r#"[project]: skipped "auto_pbr.1 = 5": not a text"#,
    ),
    (
        "[[sets]]\nid = \"a\"\ncs_txst.unsynced = [@\"coatColor\"]\n",
        "true, ",
        "sets|0|cs_txst|unsynced|0",
        r#"[[sets]] #0: skipped "cs_txst.unsynced.0 = true": not a text (set a)"#,
    ),
    (
        "project.json_name = \"x\"\n@",
        "project.auto_data = 1979-05-27 # when\n",
        "project|auto_data",
        r#"[project]: skipped "auto_data = 1979-05-27": not a list of texts"#,
    ),
    // One bad record doesn't take the others along.
    (
        "[project]\npgp_json_sha256 = { \"a.json\" = \"00\"@ }\n",
        ", \"b.json\" = 5",
        "project|pgp_json_sha256|b.json",
        r#"[project]: skipped "pgp_json_sha256."b.json" = 5": not a text"#,
    ),
    (
        "[project.auto_skin]\n\"a.png\" = \"\"\n@",
        "\"b.png\" = \"normal\"\n",
        "project|auto_skin|b.png",
        r#"[project]: skipped "auto_skin."b.png" = normal": not a diffuse's type"#,
    ),
    (
        "[project]\nauto_type.\"a.png\" = { now = \"pbr_albedo\", before = \"diffuse\" }\n@",
        "auto_type.\"b.png\" = { now = \"pbr_albedo\" }\n",
        "project|auto_type|b.png",
        r#"[project]: skipped "auto_type."b.png" = { now = "pbr_albedo" }": not now with before or inferred, each a diffuse's type"#,
    ),
    (
        "[project]\njson_name = \"x\"\n@",
        "copy_sha256 = 1979-05-27\n",
        "project|copy_sha256",
        r#"[project]: skipped "copy_sha256 = 1979-05-27": not a table of texts"#,
    ),
    // A set's own keys.
    (
        "[[sets]]\nid = \"b\"\n[[sets]]\nid = \"a\"\n@",
        "vertex_colors = \"bad\"\n",
        "sets|1|vertex_colors",
        r#"[[sets]] #1: skipped "vertex_colors = bad": not true or false (set a)"#,
    ),
    (
        "[[sets]]\nid = \"a\"\n@",
        "vertex_colours = true\n",
        "sets|0|vertex_colours",
        r#"[[sets]] #0: skipped "vertex_colours": unknown setting; did you mean 'vertex_colors'? (set a)"#,
    ),
    (
        "[[sets]]\nid = \"a\"\n@",
        "env_mapping = true\n",
        "sets|0|env_mapping",
        r#"[[sets]] #0: skipped "env_mapping": PGPatcher no longer has it (set a)"#,
    ),
    (
        "[[pgp_sections]]\nmatch1 = \"a\"\n@",
        "pbr = true\n",
        "pgp_sections|0|pbr",
        r#"[[pgp_sections]] #0: skipped "pbr": PGPatcher no longer has it"#,
    ),
    // The tables of a set: a header, inline, dotted, and one dotted key alone.
    (
        "[[sets]]\nid = \"a\"\n[sets.glint]\nscreen_space_scale = 2\n@",
        "log_microfacet_density = []\n",
        "sets|0|glint|log_microfacet_density",
        r#"[[sets]] #0: skipped "glint.log_microfacet_density = []": not a number (set a)"#,
    ),
    (
        "[[sets]]\nid = \"a\"\n@",
        "\"glint.screen_space_scale\" = \"x\"\n",
        "sets|0|glint.screen_space_scale",
        r#"[[sets]] #0: skipped ""glint.screen_space_scale" = x": not a number (set a)"#,
    ),
    (
        "[[sets]]\nid = \"a\"\nfuzz = { weight = 0.5@ }\n",
        ", color = [1, 2]",
        "sets|0|fuzz|color",
        r#"[[sets]] #0: skipped "fuzz.color = [1, 2]": not a list of three numbers (set a)"#,
    ),
    (
        "[[sets]]\nid = \"a\"\n@",
        "glint = 1979-05-27\n",
        "sets|0|glint",
        r#"[[sets]] #0: skipped "glint = 1979-05-27": not a table (set a)"#,
    ),
    (
        "[[sets]]\nid = \"a\"\n[sets.cs_txst]\nedids = [\"E\"]\n[sets.cs_txst.glintParameters]\nenabled = true\n@",
        "screenSpaceScale = \"x\"\n",
        "sets|0|cs_txst|glintParameters|screenSpaceScale",
        r#"[[sets]] #0: skipped "cs_txst.glintParameters.screenSpaceScale = x": not a number (set a)"#,
    ),
    (
        "[[sets]]\nid = \"a\"\n[sets.cs_mato]\nedids = [\"E\"]\n@",
        "[sets.cs_mato.sparkle]\nedids = [\"X\"]\nscale = 1\n",
        "sets|0|cs_mato|sparkle",
        r#"[[sets]] #0: skipped "cs_mato.sparkle": unknown setting (set a)"#,
    ),
    (
        "[[sets]]\nid = \"a\"\ncm.export = true\n@",
        "cm.glossiness = \"x\"\n",
        "sets|0|cm|glossiness",
        r#"[[sets]] #0: skipped "cm.glossiness = x": not a number (set a)"#,
    ),
    (
        "[[sets]]\nid = \"a\"\nxpmf.editorIds = [\"E\"]\n@",
        "xpmf.maxAngle = 200\n",
        "sets|0|xpmf|maxAngle",
        r#"[[sets]] #0: skipped "xpmf.maxAngle = 200": 200, must be at most 180 (set a)"#,
    ),
    (
        "sets = [{ id = \"a\", skin = { Roughness = 0.5@ } }]\n",
        ", Reflectance = 7",
        "sets|0|skin|Reflectance",
        r#"[[sets]] #0: skipped "skin.Reflectance = 7": 7, outside 0 to 0.1 (set a)"#,
    ),
];

/// Every table in every spelling. Catches a table passed over, a place without its position, a fault named twice (a table and
/// the key in it), a comment taken for the value, and one bad record or element that takes the others along.
#[test]
fn each_unusable_part_is_skipped_once() {
    for (around, part, place, text) in PARTS {
        let (doc, what) = cleaned(&around.replace('@', part));
        let text = text
            .strip_prefix(": ")
            .map_or(text.to_string(), |t| format!(": {t}"));
        assert_eq!(said(&what.skipped), [(place.to_string(), text)], "{part}");
        assert_eq!(what.stops, [], "{part}");
        assert_eq!(doc, read(&around.replace('@', "")), "{part}");
    }
    let marks =
        "# mine\n[[project.intended]]\ncode = \"C\" # why\nsubject = \"s\"\nsentence = \"t\"\n";
    let mut doc: toml_edit::DocumentMut = marks.parse().unwrap();
    assert_eq!(clean(&mut doc), Cleaned::default());
    assert_eq!(doc["project"]["intended"].as_array().unwrap().len(), 1);
    assert_eq!(read(&doc.to_string()), read(marks));
    // The writer clamps this one.
    let text = "[[sets]]\nid = \"a\"\nspecular_level = -3\nxpmf.maxAngle = \"\"\nglint = {}\n";
    let (doc, what) = cleaned(text);
    assert_eq!((doc, what), (read(text), Cleaned::default()));
}

/// The readers take a list however it is laid out. Catches an element judged with the line break or the comment before it.
#[test]
fn a_list_over_several_lines_keeps_its_elements() {
    let mark = r#"{ code = "C", subject = "s", sentence = "t" }"#;
    for (head, list, good) in [
        ("[project]\n", "auto_pbr", "\"m/rock01.png\""),
        ("[project]\n", "auto_data", "\"m/rock01.png\""),
        ("[project]\n", "intended", mark),
        (
            "[[sets]]\nid = \"a\"\n",
            "cs_txst.unsynced",
            "\"coatColor\"",
        ),
    ] {
        let text = |bad: &str| {
            format!("{head}{list} = [\n    {good}, # one\n{bad}    # two\n    {good} # its own\n    ,\n]\n")
        };
        let (doc, what) = cleaned(&text(""));
        assert_eq!((doc, what), (read(&text("")), Cleaned::default()), "{list}");
        let (doc, what) = cleaned(&text("    # bad\n    5,\n"));
        assert_eq!(doc, read(&text("")), "{list}");
        let places: Vec<_> = what.skipped.iter().map(|s| s.path.last()).collect();
        assert_eq!(places, [Some(&"1".to_string())], "{list}");
        assert_eq!(what.stops, [], "{list}");
    }
}

/// Two spellings of one key: each text names its own.
#[test]
fn a_key_in_quotes_is_told_from_the_table() {
    let (_, what) = cleaned(
        "[[sets]]\nid = \"a\"\n\"glint.screen_space_scale\" = \"x\"\nglint.screen_space_scale = \"x\"\n",
    );
    let texts: Vec<_> = said(&what.skipped).into_iter().map(|s| s.1).collect();
    assert_eq!(
        texts,
        [
            r#"[[sets]] #0: skipped ""glint.screen_space_scale" = x": not a number (set a)"#,
            r#"[[sets]] #0: skipped "glint.screen_space_scale = x": not a number (set a)"#,
        ]
    );
}

/// The ways to write the one key `name` of a set's block.
fn alone(block: &str, name: &str, value: &str) -> [String; 4] {
    [
        format!("{block}.{name} = {value}\n"),
        format!("{block} = {{ {name} = {value} }}\n"),
        format!("[sets.{block}]\n{name} = {value}\n"),
        format!("{block} = {{ {name}.x = {value} }}\n"),
    ]
}

/// A reader can ask whether a block is there at all, so one whose only key goes stays, empty, in the tree and in the text.
/// Catches a dotted block, and one that only the header of its inner table names: both print nothing when empty.
#[test]
fn an_emptied_block_is_still_there() {
    for (block, name) in [
        ("cs_txst", "roughnessScale"),
        ("cs_mato", "roughness"),
        ("cm", "glossiness"),
        ("xpmf", "maxAngle"),
        ("skin", "Roughness"),
        ("txst", "nothing"),
        ("borrow", "nothing"),
        ("glint", "screen_space_scale"),
    ] {
        let mut texts: Vec<_> = alone(block, name, "\"bad\"").to_vec();
        texts.push(format!("[sets.{block}.nothing]\nx = 1\n"));
        let mut texts: Vec<_> = texts
            .iter()
            .map(|t| format!("[[sets]]\nid = \"a\"\n{t}"))
            .collect();
        texts.push(format!(
            "sets = [{{ id = \"a\", {block}.{name} = \"bad\" }}]\n"
        ));
        for text in texts {
            let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
            let what = clean(&mut doc);
            assert_eq!((what.skipped.len(), what.stops.len()), (1, 0), "{text}");
            let there = doc["sets"][0].get(block).is_some_and(|b| b.is_table_like());
            assert!(there, "{text}");
            let set = json!([{ "id": "a", block: {} }]);
            let read = serde_json::to_value(&read(&doc.to_string())["sets"]).unwrap();
            assert_eq!(read, set, "{text}");
        }
    }
}

/// A set outside a landscape folder is PBR Landscape for its CS PBR block alone, and only then gets its profile; a profile
/// takes the material's EDIDs when its block is there. One bad key, the block's only one, changes neither.
#[test]
fn a_blocks_only_bad_key_changes_no_file() {
    use engine::shader::Shader;
    let d = tempfile::tempdir().unwrap();
    let rocks = d.path().join("textures/rocks");
    support::colour(&rocks.join("r.png"), 90);
    support::flat(&rocks.join("r_n.png"));
    let mut m = support::pbr_ready(d.path());
    m.set_field("rocks/r.png", "subtype", json!("pbr_albedo"));
    m.set_field("rocks/r_n.png", "subtype", json!("pbr_normal"));
    let (root, text) = saved(m);
    assert!(!text.contains("rocks/r"), "guard: {text}");
    let run = |body: &str| {
        let text = format!("{text}\n[[sets]]\nid = \"rocks/r\"\n{body}");
        std::fs::write(root.join("sdc-project.toml"), text).unwrap();
        let mut m = headless(&root);
        assert_eq!(m.project_cleaned.stops, []);
        let views = sdc_gui::model::sets::views(&m);
        let r = views.iter().find(|v| v.id == "rocks/r").unwrap();
        let shader = r.shader.as_ref().map(|p| p.shader);
        let skipped = m.project_cleaned.skipped.len();
        (skipped, shader, planned(&mut m))
    };
    let mut wrong = vec![];
    for (beside, block, name, good, bad) in [
        (
            "xpmf.editorIds = [\"Rock\"]\n",
            "cs_txst",
            "roughnessScale",
            "1.5",
            "\"bad\"",
        ),
        (
            "cs_txst.edids = [\"T\"]\ncs_mato.edids = [\"Rock\"]\n",
            "xpmf",
            "maxAngle",
            "90",
            "200",
        ),
    ] {
        let want = run(&(beside.to_string() + &alone(block, name, good)[0]));
        assert_eq!((want.0, want.1), (0, Some(Shader::PbrLandscape)), "guard");
        let profile = |p: &PathBuf| p.ends_with("tessalith_r.json");
        assert!(want.2.iter().any(profile), "guard: {:#?}", want.2);
        let mut forms = alone(block, name, bad).to_vec();
        if block == "cs_txst" {
            forms.push("cs_txst.glintParameters = {}\n".into());
            forms.push("[sets.cs_txst.glintParameters]\nsparkle = 1\n".into());
        }
        for form in forms {
            let got = run(&(beside.to_string() + &form));
            if got != (1, want.1, want.2.clone()) {
                wrong.push(format!("{form}: {} {:?} {:#?}", got.0, got.1, got.2));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `glintParameters` counts only with a key that is read, so one without goes, told once. Catches an empty one that comes
/// through to the writer, which then complains about it.
#[test]
fn a_glint_without_a_key_goes() {
    let d = tempfile::tempdir().unwrap();
    let (root, text) = saved(support::pbr_ready(d.path()));
    let before = format!("{text}\n[[sets]]\nid = \"{ROCK}\"\n");
    let whole = "cs_txst.glintParameters";
    let empty = "not a table with a known key";
    for (glint, says) in [
        (
            "glintParameters = {}\n",
            format!("{whole} = {{}}\": {empty}"),
        ),
        (
            "[sets.cs_txst.glintParameters]\n",
            format!("{whole}\": {empty}"),
        ),
        (
            "glintParameters = { sparkle = 1 }\n",
            format!("{whole}.sparkle\": unknown setting"),
        ),
        (
            "glintParameters.enabled = \"x\"\n",
            format!("{whole}.enabled = x\": not true or false"),
        ),
    ] {
        let text = format!("{before}[sets.cs_txst]\nedids = [\"T\"]\n{glint}");
        std::fs::write(root.join("sdc-project.toml"), &text).unwrap();
        let m = headless(&root);
        let texts: Vec<_> = said(&m.project_cleaned.skipped)
            .into_iter()
            .map(|s| s.1)
            .collect();
        assert_eq!(texts.len(), 1, "{glint}: {texts:?}");
        assert!(texts[0].contains(&says), "{glint}: {texts:?}");
        let sets = m.sets_doc.as_ref().unwrap();
        let entries = sets.entries();
        let block = entries.last().unwrap().cs_txst.as_ref().unwrap();
        assert!(
            block.values.is_empty() && block.edids == ["T"],
            "{glint}: {block:?}"
        );
        let notes = sdc_gui::model::cs_pbr_export::prepare(&m).unwrap().notes;
        assert!(!notes.iter().any(|n| n.contains("wrong type")), "{notes:?}");
    }
}

/// An inline list becomes tables where it stands, with every comment of its own; an empty one is left as it is.
#[test]
fn an_inline_list_keeps_its_comments_and_its_place() {
    let same = "# Keep these sets together\nsets = [] # none\nproject = { json_name = \"rock\" }\n";
    for (text, want) in [
        (same, same),
        (
            "# Keep these sets together\nsets = [ # two\n  # the rock\n  { id = \"a\" }, # beside a\n  \
             { id = \"b\", add = [\n    \"x.png\", # in a list\n  ] },\n  # the end\n] # after\n\
             groups = [{ name = \"g\", sets = [\"a\"] }]\n\n[project]\njson_name = \"rock\"\n",
            "# Keep these sets together\n# two\n# the rock\n[[sets]]\nid = \"a\"\n\n# beside a\n# the end\n# after\n\
             [[sets]]\nid = \"b\"\nadd = [\n    \"x.png\", # in a list\n  ]\n\n\
             [[groups]]\nname = \"g\"\nsets = [\"a\"]\n\n[project]\njson_name = \"rock\"\n",
        ),
    ] {
        let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
        assert_eq!(clean(&mut doc), Cleaned::default());
        assert_eq!(doc.to_string(), want);
        assert_eq!(read(&doc.to_string()), read(text));
    }
}

/// Catches a search through the whole table for each unusable spelling of a slot.
#[test]
fn many_spellings_of_a_slot_cost_one_look_each() {
    use sdc_gui::model::{hot_calls, Hot};
    let link = "{ file = \"a.png\", path = \"p\" }";
    for (block, good) in [("borrow", "\"a\""), ("txst", "\"a\""), ("slot_links", link)] {
        for last in ["5", good] {
            let bad: Vec<_> = (1..400)
                .map(|n| format!("slot{}2 = 5\n", "0".repeat(n)))
                .collect();
            let bad = bad.concat();
            let text = format!(
                "[[sets]]\nid = \"a\"\nslot2 = \"p\"\n[sets.{block}]\n{bad}slot2 = {last}\n"
            );
            let before = hot_calls(Hot::CleanedValues);
            let (_, what) = cleaned(&text);
            let looks = hot_calls(Hot::CleanedValues) - before;
            let want = if last == "5" { (0, 400) } else { (399, 0) };
            assert_eq!((what.skipped.len(), what.stops.len()), want);
            assert!((400..1_000).contains(&looks), "{looks}");
        }
    }
}

/// The values tried for a key, the ones that turn something on first.
fn samples() -> Vec<Json> {
    vec![
        json!(true),
        json!(0.1),
        json!([0.1, 0.2, 0.3]),
        json!("x"),
        json!(["x", "y"]),
        json!({ "landscape/rock01.png": "diffuse" }),
        json!({ "landscape/rock01.png": { "now": "diffuse", "before": "pbr_albedo" } }),
        json!([{ "code": "C", "subject": "s", "sentence": "s" }]),
        json!({ "file": "landscape/rock01.png", "path": "x" }),
        json!([]),
    ]
}

fn sample(k: &ProjectKey, good: bool) -> Json {
    let mut all = samples().into_iter();
    all.find(|v| k.accepts(v).is_ok() == good)
        .unwrap_or_else(|| panic!("{k:?}: no value, {good}"))
}

fn is_container(k: &ProjectKey) -> bool {
    use ValueKind::{Table, TableWithAKey, Tables};
    matches!(k.value, Table(_) | TableWithAKey(_) | Tables(_))
}

/// `v` for the key `name` of `table` in `doc`, whose first set, group or section is taken.
fn put(doc: &mut Json, table: &str, name: &str, v: Json) {
    let mut at = doc;
    for step in table.split('.').filter(|s| !s.is_empty()) {
        let list = matches!(step, "sets" | "groups" | "pgp_sections");
        let next = at.as_object_mut().unwrap().entry(step);
        at = match list {
            true => &mut next.or_insert_with(|| json!([{}]))[0],
            false => next.or_insert_with(|| json!({})),
        };
    }
    at[name] = v;
}

fn place(table: &str, name: &str) -> Vec<String> {
    let mut path = vec![];
    for step in table.split('.').filter(|s| !s.is_empty()) {
        path.push(step.to_string());
        if matches!(step, "sets" | "groups" | "pgp_sections") {
            path.push("0".into());
        }
    }
    path.push(name.into());
    path
}

fn small() -> Json {
    json!({ "sets": [{ "id": "a" }], "groups": [{ "name": "g" }] })
}

/// Every key of the list, containers included, with a value it can't take, and then misspelt: in the list its `stops` says,
/// once, with its place. What stops stays in the document. Catches a key or a container that nothing walks, and a misspelt
/// one that is only skipped: `set` is too short for a hint, and `match` is as near to `match1` as to `match2`.
#[test]
fn the_stop_settings_stop() {
    let mut stopping = 0;
    for k in keys() {
        let bad = if is_container(k) {
            json!(5)
        } else {
            sample(k, false)
        };
        let mut doc = small();
        if k.table == "sets.slot_links" {
            // A link counts for a slot that has a path.
            put(&mut doc, "sets", k.name, json!("x"));
        }
        put(&mut doc, k.table, k.name, bad);
        let text = toml::to_string(&doc).unwrap();
        let (after, what) = cleaned(&text);
        let (mine, other) = match k.stops {
            true => (&what.stops, &what.skipped),
            false => (&what.skipped, &what.stops),
        };
        assert_eq!(other, &[], "{k:?}");
        let places: Vec<_> = mine.iter().map(|s| s.path.clone()).collect();
        assert_eq!(places, [place(k.table, k.name)], "{text}");
        assert_eq!(after == read(&text), k.stops, "{text}");

        let mut doc = small();
        let typo = format!("{}_", k.name);
        assert!(find(k.table, &typo).is_none());
        put(&mut doc, k.table, &typo, json!(5));
        let (_, what) = cleaned(&toml::to_string(&doc).unwrap());
        assert_eq!(what.stops.len() + what.skipped.len(), 1, "{typo}: {what:?}");
        if k.stops {
            assert_eq!(what.stops.len(), 1, "{}.{typo}", k.table);
            stopping += 1;
        }
    }
    assert!(stopping > 90, "{stopping}");

    for (text, place, says) in [
        (
            "[[sets]]\nid = \"b\"\n[[sets]]\nadd = [\"x.png\"]\n",
            "sets|1",
            r#"[[sets]] #1: skipped the whole set: "id" is missing"#,
        ),
        (
            "[[groups]]\nexcluded = true\nsets = [\"a\"]\n",
            "groups|0",
            r#"[[groups]] #0: skipped the whole group: "name" is missing"#,
        ),
        (
            "[sets]\nid = \"a\"\n",
            "sets",
            r#": skipped "sets": not a list of tables"#,
        ),
        (
            "sets = [{ id = \"a\" }, 5]\n",
            "sets",
            r#": skipped "sets = [{ id = "a" }, 5]": not a list of tables"#,
        ),
        (
            "[[project]]\njson_name = \"x\"\n",
            "project",
            r#": skipped "project": not a table"#,
        ),
        (
            "[project]\norder = [\"a\", 42]\n",
            "project|order",
            r#"[project]: skipped "order = ["a", 42]": not a list of texts"#,
        ),
        (
            "[[sets]]\nid = \"a\"\nad = [\"x.png\"]\n",
            "sets|0|ad",
            r#"[[sets]] #0: skipped "ad": unknown setting; close to id, add (set a)"#,
        ),
        (
            "[[groups]]\nname = \"g\"\nset = [\"a\"]\n",
            "groups|0|set",
            r#"[[groups]] #0: skipped "set": unknown setting; did you mean 'sets'? (group g)"#,
        ),
        (
            "[[pgp_sections]]\nmatch = \"a\"\n",
            "pgp_sections|0|match",
            r#"[[pgp_sections]] #0: skipped "match": unknown setting; close to match1, match2, match3, match4, match5, match6, match7, match8"#,
        ),
        // Above the `[project]` it belongs under, and in quotes.
        (
            "no_set = [\"x.png\"]\n[project]\njson_name = \"x\"\n",
            "no_set",
            r#": skipped "no_set": unknown setting; did you mean 'project.no_set'?"#,
        ),
        (
            "[[sets]]\nid = \"a\"\n\"cm.export\" = false\n",
            "sets|0|cm.export",
            r#"[[sets]] #0: skipped ""cm.export"": unknown setting; did you mean 'cm.export'? (set a)"#,
        ),
    ] {
        let (after, what) = cleaned(text);
        assert_eq!(said(&what.stops), [(place.into(), says.into())], "{text}");
        assert_eq!(what.skipped, [], "{text}");
        assert_eq!(after, read(text), "{text}");
    }
    let (_, what) = cleaned("[[sets]]\nadd = [\"x.png\"]\n");
    assert_eq!(what.stops[0].cause, ["sets", "0", "id"]);
}

/// Of two spellings of one slot the last that can be read counts, as for the reader, so the other one is only left out.
/// Catches a stop although nothing is lost, and a usable spelling taken out with the bad one.
#[test]
fn the_last_spelling_that_can_be_read_wins() {
    for block in ["borrow", "txst"] {
        for (first, last, kept) in [
            ("slot2 = \"a\"", "slot02 = 5", "slot2"),
            ("slot2 = 5", "slot02 = \"a\"", "slot02"),
        ] {
            let text = format!("[[sets]]\nid = \"a\"\n{block} = {{ {first}, {last} }}\n");
            let (after, what) = cleaned(&text);
            assert_eq!((what.skipped.len(), what.stops.len()), (1, 0), "{text}");
            let left = format!("[[sets]]\nid = \"a\"\n{block} = {{ {kept} = \"a\" }}\n");
            assert_eq!(after, read(&left), "{text}");
        }
        let text = format!("[[sets]]\nid = \"a\"\n{block} = {{ slot2 = 4, slot02 = 5 }}\n");
        let (_, what) = cleaned(&text);
        assert_eq!((what.skipped.len(), what.stops.len()), (0, 2), "{text}");
    }
    let good = "{ file = \"a.png\", path = \"p\" }";
    for (first, last, want) in [(good, "5", (1, 0)), ("5", good, (1, 0)), ("5", "6", (0, 2))] {
        let text = format!(
            "[[sets]]\nid = \"a\"\nslot2 = \"p\"\nslot_links = {{ slot2 = {first}, slot02 = {last} }}\n"
        );
        let (_, what) = cleaned(&text);
        assert_eq!((what.skipped.len(), what.stops.len()), want, "{text}");
    }
}

/// Note RG1: a link counts only beside the `slotN` it was stored with. One that can't be read stops the export where it
/// could count, because the path in `slotN` may be out of date; where the reader passes over it whatever it says, it is
/// only left out. Catches a stop for a line nobody reads, and one that is skipped although its texture may have moved.
#[test]
fn a_link_that_cant_be_read_stops_only_where_it_could_count() {
    let slot = "slot8 = \"p\"\n";
    for (slot, line, want) in [
        (slot, "{ file = \"a.png\", path = \"p\" }", (0, 0)),
        (slot, "{ file = \"a.png\", path = \"old\" }", (0, 0)),
        (slot, "{ file = 5, path = \"p\" }", (0, 1)),
        (slot, "{ set = \"a\", pack = \"n\", path = \"p\" }", (0, 1)),
        (slot, "{ file = \"a.png\" }", (0, 1)),
        (slot, "{ file = \"a.png\", path = 5 }", (0, 1)),
        (slot, "\"a.png\"", (0, 1)),
        (slot, "{ file = 5, path = \"old\" }", (1, 0)),
        ("", "{ file = 5, path = \"p\" }", (1, 0)),
        ("", "\"a.png\"", (1, 0)),
        ("slot8 = \"\"\n", "{ file = 5, path = \"p\" }", (1, 0)),
        ("slot7 = \"p\"\n", "5", (1, 0)),
    ] {
        let text = format!("[[sets]]\nid = \"a\"\n{slot}[sets.slot_links]\nslot8 = {line}\n");
        let (after, what) = cleaned(&text);
        assert_eq!((what.skipped.len(), what.stops.len()), want, "{text}");
        for s in what.skipped.iter().chain(&what.stops) {
            assert_eq!(s.path, ["sets", "0", "slot_links", "slot8"], "{text}");
        }
        assert_eq!(after == read(&text), want.0 == 0, "{text}");
    }
    // Each set by its own paths.
    let text = "[[sets]]\nid = \"a\"\nslot8 = \"p\"\n[[sets]]\nid = \"b\"\nslot_links.slot8 = 5\n";
    let (_, what) = cleaned(text);
    assert_eq!((what.skipped.len(), what.stops.len()), (1, 0), "{what:?}");
}

fn export_mode() -> ExportMode {
    ExportMode {
        out: None,
        cancel: CancelToken::default(),
        events: None,
        foreign: false,
        ev: false,
        approvals: Default::default(),
    }
}

fn opened(root: &Path, mode: Option<ExportMode>) -> AppModel {
    let mut m = AppModel::new(GuiSettings::default(), None, support::session());
    m.export_mode = mode;
    m.open_folder(root.to_path_buf());
    idle_long(&mut m);
    m
}

fn headless(root: &Path) -> AppModel {
    opened(root, Some(export_mode()))
}

/// `m` saved: the opened folder and the text of its `sdc-project.toml`.
fn saved(mut m: AppModel) -> (PathBuf, String) {
    idle_long(&mut m);
    m.save().unwrap();
    let root = m.root.clone().unwrap();
    let text = std::fs::read_to_string(root.join("sdc-project.toml")).unwrap();
    (root, text)
}

/// Every file an export of `m` would write, the project's own left out.
fn planned(m: &mut AppModel) -> BTreeSet<PathBuf> {
    m.open_review();
    idle_long(m);
    let root = m.root.clone().unwrap();
    let all = support::listed(&m.review_writes());
    let paths = all.into_iter().map(|l| l.path);
    paths.filter(|p| !p.starts_with(&root)).collect()
}

/// The PGPatcher JSON an export of `m` writes.
fn exported(m: &mut AppModel) -> Json {
    support::export_through(m);
    assert!(m.export.running.is_some(), "{:?}", m.review_gate());
    idle_long(m);
    assert!(m.export_finished() && m.export.error.is_none());
    let text = std::fs::read_to_string(support::pgp_json_path(m)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// F16's case: the window blocks on the value and the export goes on without it, with the JSON of a file that never had it.
/// Catches a cleaning after the entries are cached, and one that doesn't reach the writer.
#[test]
fn vertex_colors_bad_no_longer_blocks() {
    let d = tempfile::tempdir().unwrap();
    let (root, text) = saved(support::pbr_ready(d.path()));
    let project = root.join("sdc-project.toml");
    let set = |more: &str| format!("{text}\n[[sets]]\nid = \"{ROCK}\"\nuv_scale = 2.0\n{more}");
    std::fs::write(&project, set("")).unwrap();
    let mut m = headless(&root);
    assert_eq!(m.project_cleaned, Cleaned::default());
    let want = exported(&mut m);
    assert_eq!(want["entries"][0]["uv_scale"], json!(2.0), "guard: {want}");
    drop(m);

    std::fs::write(&project, set("vertex_colors = \"bad\"\n")).unwrap();
    let blocked = export_blocks(&opened(&root, None));
    let invalid = blocked.iter().any(|b| b.text.contains("does not validate"));
    assert!(invalid, "guard: {blocked:?}");
    let mut m = headless(&root);
    assert_eq!(*export_blocks(&m), []);
    assert_eq!(m.project_cleaned.skipped.len(), 1);
    std::fs::remove_file(support::pgp_json_path(&m)).unwrap();
    assert_eq!(exported(&mut m), want);
}

/// A feature without its texture is the project's to repair, not a value that can't be used.
#[test]
fn a_missing_texture_is_still_a_block() {
    let d = tempfile::tempdir().unwrap();
    let (root, text) = saved(support::pbr_ready(d.path()));
    let set = "vertex_colors = \"bad\"\nparallax = true\n";
    let text = format!("{text}\n[[sets]]\nid = \"{ROCK}\"\n{set}");
    std::fs::write(root.join("sdc-project.toml"), text).unwrap();
    let blocks: Vec<_> = export_blocks(&headless(&root))
        .iter()
        .map(|b| b.text.clone())
        .collect();
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    assert!(
        blocks[0].contains("parallax is on but the set has no"),
        "{blocks:?}"
    );
}

/// Every key that doesn't stop, all at once in a project that writes each kind of file: with values that count, and with
/// values that can't be used. Both exports write the same files. Catches a key that is only skipped although it decides a
/// path or whether a file is written; `the_order_of_the_sets_names_a_shared_file` shows that the list tells them apart.
#[test]
fn no_skipped_key_moves_a_file() {
    let d = tempfile::tempdir().unwrap();
    let arch = d.path().join("textures/arch");
    for name in ["iron", "iron_m", "face", "face_rfaos", "face_wet"] {
        support::colour(&arch.join(format!("{name}.png")), 90);
    }
    let mut m = support::pbr_ready(d.path());
    support::complex_material(&mut m, "arch/iron");
    let (root, text) = saved(m);
    let mut lists = vec![];
    for good in [true, false] {
        let mut doc: Json = toml::from_str(&text).unwrap();
        let loose = || keys().iter().filter(|k| !k.stops && !is_container(k));
        let mut n = 0;
        for k in loose().filter(|k| k.table == "project") {
            put(&mut doc, k.table, k.name, sample(k, good));
            n += 1;
        }
        let mut sets = match doc.get_mut("sets").map(Json::take) {
            Some(Json::Array(sets)) => sets,
            _ => vec![],
        };
        for id in [ROCK, "arch/iron", "arch/face"] {
            let at = sets.iter().position(|s| s["id"] == id);
            let set = at.map_or(json!({ "id": id }), |at| sets.remove(at));
            let mut one = json!({ "sets": [set] });
            put(&mut one, "sets.cm", "export", json!(true));
            if id == ROCK {
                for (table, name, v) in [
                    ("sets.cs_txst", "edids", json!(["TxstE"])),
                    ("sets.cs_txst", "statics", json!("always")),
                    ("sets.cs_mato", "edids", json!(["MatoE"])),
                    ("sets.xpmf", "editorIds", json!(["MatoE"])),
                ] {
                    put(&mut one, table, name, v);
                }
            }
            // An EDID and a profile belong to one set.
            let shared = ["sets.cs", "sets.xpmf"];
            let its =
                |k: &&ProjectKey| id == ROCK || !shared.iter().any(|s| k.table.starts_with(s));
            for k in loose().filter(|k| k.table.starts_with("sets")).filter(its) {
                put(&mut one, k.table, k.name, sample(k, good));
                n += 1;
            }
            sets.push(one["sets"][0].take());
        }
        doc["sets"] = sets.into();
        let project = root.join("sdc-project.toml");
        std::fs::write(project, toml::to_string(&doc).unwrap()).unwrap();
        let mut m = headless(&root);
        assert_eq!(m.project_cleaned.stops, []);
        if good {
            assert_eq!(said(&m.project_cleaned.skipped), []);
        } else {
            assert_eq!(m.project_cleaned.skipped.len(), n);
            assert!(n > 200, "{n}");
        }
        lists.push(planned(&mut m));
    }
    let of = |end: &str| lists[0].iter().any(|p| p.to_string_lossy().ends_with(end));
    for end in [
        "rock01.dds",
        "TxstE.json",
        "MatoE.json",
        "tessalith_rock01.json",
        "iron_m.json",
        ".csskin.json",
        "textures.json",
    ] {
        assert!(of(end), "guard: {end} in {:#?}", lists[0]);
    }
    assert_eq!(lists[0], lists[1]);
}

/// Of two sets that use one normal, the first in `[project] order` names the file, so an `order` that can't be used stops.
#[test]
fn the_order_of_the_sets_names_a_shared_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_ready(d.path());
    m.set_field("landscape/leaf.png", "subtype", json!("pbr_albedo"));
    m.edit_docs("t", None, true, |_, s| {
        s.set_borrow("landscape/leaf", 2, Some(ROCK));
    });
    let (root, text) = saved(m);
    for first in ["leaf", "rock01"] {
        let mut doc: Json = toml::from_str(&text).unwrap();
        let order = |second: Json| json!([format!("landscape/{first}"), second]);
        doc["project"]["order"] = order(json!("x"));
        std::fs::write(
            root.join("sdc-project.toml"),
            toml::to_string(&doc).unwrap(),
        )
        .unwrap();
        let files = planned(&mut headless(&root));
        let names = files.iter().filter_map(|p| p.file_name()?.to_str());
        let normal: Vec<_> = names
            .filter(|n| n.ends_with("_n.dds"))
            .map(str::to_string)
            .collect();
        assert_eq!(normal, [format!("{first}_n.dds")], "{files:#?}");

        doc["project"]["order"] = order(json!(42));
        let (after, what) = cleaned(&toml::to_string(&doc).unwrap());
        assert_eq!(what.stops[0].path, ["project", "order"]);
        assert_eq!(after, read(&toml::to_string(&doc).unwrap()));
    }
}

/// `sets`, `groups` and `pgp_sections` as inline lists count: an excluded group keeps its set out of the run. Catches a list
/// that is only taken as usable: the readers want `[[groups]]`, and the files would be written.
#[test]
fn inline_groups_and_sets_are_read() {
    let d = tempfile::tempdir().unwrap();
    let (root, text) = saved(support::pbr_ready(d.path()));
    let lists = format!(
        "# mine\nsets = [\n  # the rock\n  {{ id = \"{ROCK}\", glint = {{ screen_space_scale = 2 }} }},\n]\n\
         groups = [{{ name = \"g\", excluded = EXCLUDED, sets = [\"{ROCK}\"] }}]\n\
         pgp_sections = [{{ match1 = \"a\\\\b\", delete = true }}]\n"
    );
    let mut files = vec![];
    for excluded in ["false", "true"] {
        let lists = lists.replace("EXCLUDED", excluded);
        std::fs::write(root.join("sdc-project.toml"), format!("{lists}\n{text}")).unwrap();
        let mut m = headless(&root);
        assert_eq!(m.project_cleaned, Cleaned::default());
        let sets = m.sets_doc.as_ref().unwrap();
        assert_eq!(
            sets.entries()[0].settings["glint.screen_space_scale"],
            json!(2)
        );
        assert_eq!(sets.sections().len(), 1);
        assert_eq!(sets.groups()[0].sets, [ROCK]);
        let rock = |p: &PathBuf| p.to_string_lossy().contains("rock01");
        files.push(planned(&mut m).iter().filter(|p| rock(p)).count());
    }
    assert!(files[0] > 0 && files[1] == 0, "{files:?}");
}

/// Catches a cleaned text that is saved, a new date, and a cleaning in the window, where the value stays the user's to repair.
#[test]
fn the_file_and_the_window_are_unchanged() {
    let d = tempfile::tempdir().unwrap();
    let (root, text) = saved(support::pbr_ready(d.path()));
    let project = root.join("sdc-project.toml");
    let text =
        format!("{text}\n[[sets]] # mine\nid = \"{ROCK}\"\nvertex_colors = \"bad\"\nsparkle = 1\n");
    std::fs::write(&project, &text).unwrap();
    let date = || std::fs::metadata(&project).unwrap().modified().unwrap();
    let before = date();
    let mut m = headless(&root);
    assert_eq!(m.project_cleaned.skipped.len(), 2);
    assert!(!m.sets_doc.as_ref().unwrap().text().contains("sparkle"));
    exported(&mut m);
    assert_eq!(std::fs::read_to_string(&project).unwrap(), text);
    assert_eq!(date(), before);
    drop(m);

    let m = opened(&root, None);
    assert_eq!(m.project_cleaned, Cleaned::default());
    let sets = m.sets_doc.as_ref().unwrap();
    assert!(sets.text().contains("vertex_colors = \"bad\"") && !sets.is_dirty());
    assert_eq!(sets.entries()[0].settings["vertex_colors"], json!("bad"));
}
