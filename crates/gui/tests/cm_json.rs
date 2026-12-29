//! PGPatcher complex material JSON (complex material design 2026-10-14): the `[sets.cm]` block, the writer, the card
//! predicate, the export and the card's warnings.
use crate::support;
use sdc_gui::sets_doc::{HashTable, SetsDoc};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use support::idle;
pub(crate) use support::projects::cm::fixture;
use support::projects::cm::open;

fn doc(text: &str) -> (tempfile::TempDir, SetsDoc) {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("sdc-project.toml"), text).unwrap();
    let s = SetsDoc::open(d.path());
    (d, s)
}

const DOC: &str = "[[sets]]\nid = \"a/one\"\nhair = true\n\n[sets.cm]\n# mine\nexport = true\nglossiness = 80\n\
specular_color = [1, 0.85, 0.6]\nspecular_strength = \"high\"\nmyNote = \"keep\"\n\n[[sets]]\nid = \"b/two\"\nhair = true\n";

#[test]
fn a_cm_block_reads_back_with_unknown_and_wrong_typed_keys_and_never_reaches_the_settings() {
    let (_d, s) = doc(DOC);
    let e = s.entries();
    let b = e[0].cm.as_ref().expect("the block");
    assert!(b.export);
    assert_eq!(b.values["glossiness"], json!(80));
    assert_eq!(b.values["specular_color"], json!([1, 0.85, 0.6]));
    assert_eq!(b.bad, ["specular_strength"]);
    assert!(!b.values.contains_key("myNote"));
    // RESERVED: nothing of the block is a PGPatcher setting.
    assert_eq!(e[0].settings.keys().collect::<Vec<_>>(), ["hair"]);
    assert!(e[1].cm.is_none());
}

/// Review focus 1.
#[test]
fn a_wrong_typed_export_reads_as_off_and_is_listed() {
    let (_d, s) =
        doc("[[sets]]\nid = \"a/one\"\n\n[sets.cm]\nexport = \"yes\"\nspecular_color = [1, 1]\n");
    let b = s.entries()[0].cm.clone().unwrap();
    assert!(!b.export);
    assert_eq!(b.bad, ["export", "specular_color"]);
}

/// Edits keep comments and unknown keys, and a new `[sets.cm]` is printed under its own set.
#[test]
fn cm_edits_keep_the_file_and_land_in_their_own_set() {
    let (d, mut s) = doc(DOC);
    s.set_cm_value("b/two", "dynamic_cubemap", Some(json!(false)));
    s.set_cm_value("a/one", "glossiness", None);
    s.set_cm_export("a/one", false);
    s.save(false).unwrap();
    let text = std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap();
    for keep in [
        "# mine",
        "myNote = \"keep\"",
        "specular_strength = \"high\"",
    ] {
        assert!(text.contains(keep), "{keep} in {text}");
    }
    let s = SetsDoc::open(d.path());
    let e = s.entries();
    let a = e[0].cm.clone().unwrap();
    assert!(!a.export, "unticked");
    assert!(a.values.contains_key("specular_color"), "values are kept");
    assert!(!a.values.contains_key("glossiness"));
    assert_eq!(
        e[1].cm.clone().unwrap().values["dynamic_cubemap"],
        json!(false)
    );
}

#[test]
fn removing_a_key_from_a_set_without_a_block_changes_nothing() {
    let (_d, mut s) = doc("[[sets]]\nid = \"b/two\"\nhair = true\n");
    s.set_cm_value("b/two", "glossiness", None);
    assert!(!s.is_dirty());
    assert!(s.entries()[0].cm.is_none());
}

/// Review focus 4.
#[test]
fn a_read_only_document_takes_no_cm_edit() {
    let (_d, mut s) = doc("[[sets]\nbroken");
    assert!(s.read_only());
    s.set_cm_value("a/one", "glossiness", Some(json!(1.0)));
    s.set_cm_export("a/one", true);
    s.record_table(
        HashTable::ComplexMaterial,
        &BTreeMap::from([("x.json".to_string(), "00".to_string())]),
        &BTreeSet::new(),
    )
    .unwrap();
    assert!(!s.is_dirty());
    assert!(s.entries().is_empty() || s.entries()[0].cm.is_none());
    // Note FC11: the hash record goes to `_sdc/generated.json`, not into the broken document.
    assert_eq!(s.cm_json_shas().len(), 1);
    assert!(s.sidecar_path().is_file());
}

/// Design §3: the hash record reads back, and an undo (restore) keeps the live record.
#[test]
fn the_hash_record_round_trips_and_survives_undo() {
    let (_d, mut s) = doc(DOC);
    let before = s.text();
    s.set_cm_value("a/one", "glossiness", Some(json!(50.0)));
    let shas = BTreeMap::from([("m/iron_m.json".to_string(), "ab12".to_string())]);
    s.record_table(HashTable::ComplexMaterial, &shas, &BTreeSet::new())
        .unwrap();
    assert_eq!(s.cm_json_shas(), shas);
    assert!(s.text().contains("cm_json_sha256"));
    s.restore_keeping_json_sha(&before);
    assert_eq!(s.cm_json_shas(), shas, "undo keeps the record");
    assert_eq!(
        s.entries()[0].cm.clone().unwrap().values["glossiness"],
        json!(80),
        "undo took the value back"
    );
    s.record_table(
        HashTable::ComplexMaterial,
        &BTreeMap::new(),
        &BTreeSet::new(),
    )
    .unwrap();
    assert!(!s.text().contains("cm_json_sha256"));
}

/// Design §3 RESERVED leak: through the model, `cm` keys never reach the TruePBR JSON or `shows_json_panel`.
#[test]
fn model_edits_are_undoable_and_never_reach_the_pgpatcher_json() {
    use sdc_gui::model::pbr_export::json_entries;
    use sdc_gui::model::sets::{set_views, shows_json_panel};
    use sdc_gui::pgp::writer::{document, to_text};
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    for id in ["landscape/rock01", "landscape/leaf"] {
        m.set_cm_export(id, true);
        m.set_cm_value(id, "glossiness", Some(json!(80.0)));
    }
    let entries: Vec<_> = json_entries(&m).into_iter().map(|(_, e)| e).collect();
    let text = to_text(&document(&entries));
    for leak in ["glossiness", "\"cm", "export"] {
        assert!(!text.contains(leak), "{leak} in {text}");
    }
    let leaf = set_views(&m)
        .into_iter()
        .find(|v| v.id == "landscape/leaf")
        .unwrap();
    assert!(leaf.settings.is_empty());
    assert!(!shows_json_panel(&leaf, m.target));
    assert_eq!(
        m.cm_block("landscape/leaf").unwrap().values["glossiness"],
        json!(80.0)
    );
    m.undo();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(
        !m.cm_block("landscape/leaf")
            .unwrap()
            .values
            .contains_key("glossiness"),
        "one step undone"
    );
}

use engine::config::{Subtype, Target};
use engine::shader::Shader;
use image::{ImageBuffer, Luma};
use sdc_gui::model::cm_json::*;
use sdc_gui::model::history::record_key;
use sdc_gui::model::sets::{set_views, SetView};
use sdc_gui::model::AppModel;
use sdc_gui::pgp::validate::validate_cm;
use serde_json::{Map, Value as Json};
use std::path::Path;
use std::time::Duration;

const IRON_M: &str = "m/iron_m.png";
const BOLT_M: &str = "m/bolt_m.png";

fn obj(v: Json) -> Map<String, Json> {
    v.as_object().unwrap().clone()
}

fn lines(l: &[&str]) -> String {
    l.join("\n")
}

fn view(m: &AppModel, key_end: &str) -> SetView {
    set_views(m)
        .into_iter()
        .find(|v| v.key.ends_with(key_end))
        .unwrap_or_else(|| panic!("no set {key_end}"))
}

fn set_id(m: &AppModel, key_end: &str) -> String {
    view(m, key_end).id
}

fn ok(name: &str, rel: &str) -> (String, Result<String, String>) {
    (name.to_string(), Ok(rel.to_string()))
}

fn rels(m: &AppModel) -> Vec<(String, Result<String, String>)> {
    targets(m).into_iter().map(|t| (t.name, t.rel)).collect()
}

/// Design §9: the golden text of both schema examples: `$schema` first, floats, 2-space indent, final newline.
#[test]
fn the_schema_examples_are_written_with_schema_first_floats_and_a_newline() {
    let schema = format!("  \"$schema\": \"{SCHEMA_URL}\",");
    let ex2 = obj(
        json!({"specular_enabled": true, "specular_color": [1, 0.85, 0.6],
                         "specular_strength": 1.5, "glossiness": 80}),
    );
    assert_eq!(
        to_text(&ex2),
        lines(&[
            "{",
            &schema,
            "  \"glossiness\": 80.0,",
            "  \"specular_color\": [",
            "    1.0,",
            "    0.85,",
            "    0.6",
            "  ],",
            "  \"specular_enabled\": true,",
            "  \"specular_strength\": 1.5",
            "}",
            "",
        ])
    );
    let ex1 = obj(json!({"environment_map_scale": 0.5, "dynamic_cubemap": false}));
    assert_eq!(
        to_text(&ex1),
        lines(&[
            "{",
            &schema,
            "  \"dynamic_cubemap\": false,",
            "  \"environment_map_scale\": 0.5",
            "}",
            "",
        ])
    );
    // Zero keys: the file still exists, `$schema` only (it restates PGPatcher's defaults).
    assert_eq!(
        to_text(&Map::new()),
        format!("{{\n  \"$schema\": \"{SCHEMA_URL}\"\n}}\n")
    );
}

/// Review focus 2: only set, well-typed, known keys; ints become floats; colours above 1 stay.
#[test]
fn to_text_keeps_only_well_typed_keys_as_floats() {
    let v = obj(
        json!({"glossiness": "high", "specular_color": [2, 3.5, 1], "foo": 1, "specular_strength": 1}),
    );
    assert_eq!(
        to_text(&v),
        lines(&[
            "{",
            &format!("  \"$schema\": \"{SCHEMA_URL}\","),
            "  \"specular_color\": [",
            "    2.0,",
            "    3.5,",
            "    1.0",
            "  ],",
            "  \"specular_strength\": 1.0",
            "}",
            "",
        ])
    );
}

#[test]
fn every_written_text_passes_the_schema() {
    let mut all = Map::new();
    for k in &KEYS {
        let one = Map::from_iter([(k.name.to_string(), first_value(k))]);
        let t = to_text(&one);
        assert_eq!(
            validate_cm(&serde_json::from_str(&t).unwrap()),
            Ok(()),
            "{t}"
        );
        all.insert(k.name.to_string(), first_value(k));
    }
    let t = to_text(&all);
    assert_eq!(
        validate_cm(&serde_json::from_str(&t).unwrap()),
        Ok(()),
        "{t}"
    );
}

#[test]
fn two_members_writing_one_file_clash_whatever_the_case() {
    let c = clashes(["m/a_m.json", "M/A_m.JSON", "m/b_m.json"].into_iter());
    assert_eq!(c.into_iter().collect::<Vec<_>>(), ["m/a_m.json"]);
}

/// Design §4 predicate, both targets (D16).
#[test]
fn the_card_shows_for_complex_m_sets_on_both_targets_and_hides_otherwise() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = view(&m, "m/iron");
    assert_eq!(cm_members(&m, &iron), [IRON_M]);
    assert!(shows_card(&m, &iron));
    assert!(
        !shows_card(&m, &view(&m, "m/bolt")),
        "a plain env mask under the Envmap shader"
    );
    let bolt = set_id(&m, "m/bolt");
    m.set_shader(&bolt, Some(Shader::ComplexMaterial));
    idle(&mut m);
    assert_eq!(cm_members(&m, &view(&m, "m/bolt")), [BOLT_M]);
    m.set_shader(&bolt, None);
    idle(&mut m);
    m.set_target(Target::Vanilla);
    idle(&mut m);
    assert_eq!(
        m.item(IRON_M)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .subtype,
        Subtype::ComplexMaterial
    );
    assert!(shows_card(&m, &view(&m, "m/iron")));
    assert!(!shows_card(&m, &view(&m, "m/bolt")));
}

/// Review focus 3: a stored block keeps the card visible; a PBR set without one is hidden.
#[test]
fn a_stored_block_keeps_the_card() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let bolt = set_id(&m, "m/bolt");
    m.set_cm_value(&bolt, "glossiness", Some(json!(80.0)));
    assert!(shows_card(&m, &view(&m, "m/bolt")));
    let d = tempfile::tempdir().unwrap();
    let m = support::pbr_opened(d.path());
    assert!(!shows_card(&m, &view(&m, "landscape/rock01")));
}

/// Design §6 step 2: the JSON follows the output as resolved (`_em`, an `output_name` rename).
#[test]
fn targets_follow_the_resolved_output_name() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let r = rels(&m);
    assert!(r.contains(&ok("iron_m", "m/iron_m.json")), "{r:?}");
    assert!(r.contains(&ok("axe_em", "m/axe_em.json")), "{r:?}");
    let iron = set_id(&m, "m/iron");
    // Note HJ2: a vanilla set holds an `output_name` only from an old project file.
    support::seed_output_name(&mut m, &iron, "steel");
    let r = rels(&m);
    assert!(r.contains(&ok("steel_m", "m/steel_m.json")), "{r:?}");
}

/// Design §6 step 2: a packed complex `_m` (vanilla, complex-material set, Note AZ) gets its JSON next to the packed
/// output.
#[test]
fn a_packed_complex_m_gets_its_json_next_to_the_packed_output() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("src/p");
    std::fs::create_dir_all(&p).unwrap();
    for n in ["steel_metallic.png", "steel_glossiness.png"] {
        ImageBuffer::from_fn(64, 64, |x, _| Luma([(x * 4) as u8]))
            .save(p.join(n))
            .unwrap();
    }
    let mut m = open(d.path(), Target::Vanilla);
    let steel = set_id(&m, "p/steel");
    m.set_shader(&steel, Some(Shader::ComplexMaterial));
    idle(&mut m);
    let r = rels(&m);
    assert!(r.contains(&ok("steel_m", "p/steel_m.json")), "{r:?}");
}

fn target(set: &str, rel: &str) -> CmTarget {
    let name = rel.rsplit('/').next().unwrap().trim_end_matches(".json");
    CmTarget {
        set: set.into(),
        key: format!("{set}_m.png"),
        name: name.into(),
        rel: Ok(rel.into()),
    }
}

/// Review fix round 1. The planner never gives two outputs one path (a case-only rename is dropped, a packed and a
/// plain `steel_m` make one target), so the refusal is driven with hand-made targets and a real document.
#[test]
fn exporting_targets_on_one_path_are_refused_and_the_first_duplicate_entry_decides() {
    let run = |toml: &str| {
        let (_d, s) = doc(toml);
        let entries = s.entries();
        let mut t = vec![
            target("m/iron", "m/iron_m.json"),
            target("m/bolt", "m/IRON_m.json"),
            target("m/axe", "m/axe_em.json"),
        ];
        refuse_clashes(&mut t, |set| exports(&entries, set));
        t.into_iter().map(|t| t.rel.is_ok()).collect::<Vec<_>>()
    };
    let on = |id: &str| format!("[[sets]]\nid = \"{id}\"\n\n[sets.cm]\nexport = true\n\n");
    let off = |id: &str| format!("[[sets]]\nid = \"{id}\"\n\n[sets.cm]\nexport = false\n\n");
    let all = format!("{}{}{}", on("m/iron"), on("m/bolt"), on("m/axe"));
    assert_eq!(
        run(&all),
        [false, false, true],
        "both colliding exports are refused"
    );
    assert_eq!(run(&on("m/iron")), [true, true, true], "only one exports");
    assert_eq!(
        run(&on("m/bolt")),
        [true, true, true],
        "only the other exports"
    );
    let dup = format!("{}{}{}", off("m/iron"), on("m/bolt"), on("m/iron"));
    assert_eq!(
        run(&dup),
        [true, true, true],
        "the first m/iron entry is off"
    );
    let dup = format!("{}{}{}", on("m/iron"), on("m/bolt"), off("m/iron"));
    assert_eq!(
        run(&dup),
        [false, false, true],
        "the first m/iron entry is on"
    );
    let r = {
        let (_d, s) = doc(&all);
        let entries = s.entries();
        let mut t = vec![
            target("m/iron", "m/iron_m.json"),
            target("m/bolt", "m/IRON_m.json"),
        ];
        refuse_clashes(&mut t, |set| exports(&entries, set));
        t[0].rel.clone()
    };
    assert_eq!(
        r,
        Err("iron_m.json is written by two complex _m (names ignore case)".into())
    );
}

use std::path::PathBuf;
use support::export_through;

fn export_and_wait(m: &mut AppModel) {
    export_through(m);
    assert!(
        m.wait_idle(Duration::from_secs(120)),
        "export did not finish"
    );
}

fn out(m: &AppModel, rel: &str) -> PathBuf {
    m.export_root().join(rel)
}

fn notes(m: &AppModel) -> String {
    m.export.notes.join("\n")
}

#[test]
fn nothing_is_written_without_a_ticked_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    m.set_cm_value(&iron, "glossiness", Some(json!(80.0)));
    export_and_wait(&mut m);
    assert!(out(&m, "m/iron_m.dds").is_file(), "{}", notes(&m));
    assert!(!out(&m, "m/iron_m.json").exists());
    assert!(!out(&m, "m/axe_em.json").exists());
    assert!(m.sets_doc.as_ref().unwrap().cm_json_shas().is_empty());
}

/// Design §6/§9: the file sits next to the `_m`, holds only the set keys, and is recorded. A 1.x `<name>.dds.json`
/// is another file and stays (Tessalith deletes no file it no longer writes, Note FM).
#[test]
fn export_writes_the_json_next_to_the_m_and_records_its_hash() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let side = out(&m, "m/iron_m.dds.json");
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    std::fs::write(&side, "{\"sidecar\": true}").unwrap();
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    m.set_cm_value(&iron, "glossiness", Some(json!(80)));
    export_and_wait(&mut m);
    assert!(out(&m, "m/iron_m.dds").is_file(), "{}", notes(&m));
    assert_eq!(
        std::fs::read_to_string(out(&m, "m/iron_m.json")).unwrap(),
        format!("{{\n  \"$schema\": \"{SCHEMA_URL}\",\n  \"glossiness\": 80.0\n}}\n")
    );
    assert_eq!(
        std::fs::read_to_string(&side).unwrap(),
        "{\"sidecar\": true}"
    );
    assert!(!out(&m, "m/axe_em.json").exists(), "axe's set exports none");
    let shas = m.sets_doc.as_ref().unwrap().cm_json_shas();
    assert_eq!(
        shas.keys().collect::<Vec<_>>(),
        [&record_key(&out(&m, "m/iron_m.json"))]
    );
    assert!(
        notes(&m).contains("Complex material JSON written: 1 file"),
        "{}",
        notes(&m)
    );
}

#[test]
fn a_hand_edited_file_is_kept_and_reported() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    export_and_wait(&mut m);
    let f = out(&m, "m/iron_m.json");
    std::fs::write(&f, "{}\n").unwrap();
    m.set_cm_value(&iron, "glossiness", Some(json!(50.0)));
    export_and_wait(&mut m);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "{}\n");
    assert!(
        notes(&m).contains("kept as edited outside Tessalith"),
        "{}",
        notes(&m)
    );
}

/// D7: unticking leaves the file and its record, with a note; sdc never deletes it.
#[test]
fn unticking_leaves_the_file_in_place_with_a_note() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    export_and_wait(&mut m);
    m.set_cm_export(&iron, false);
    export_and_wait(&mut m);
    assert!(out(&m, "m/iron_m.json").is_file());
    assert!(
        notes(&m).contains("complex material export is off for its set"),
        "{}",
        notes(&m)
    );
    assert!(m
        .sets_doc
        .as_ref()
        .unwrap()
        .cm_json_shas()
        .contains_key(&record_key(&out(&m, "m/iron_m.json"))));
}

/// Review focus 3.
#[test]
fn a_set_without_a_complex_m_gets_a_note() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let bolt = set_id(&m, "m/bolt");
    m.set_cm_export(&bolt, true);
    export_and_wait(&mut m);
    assert!(!out(&m, "m/bolt_m.json").exists());
    assert!(
        notes(&m).contains(&format!(
            "set {bolt}: no complex _m; complex material JSON not written"
        )),
        "{}",
        notes(&m)
    );
}

#[test]
fn wrong_typed_keys_are_left_out_with_a_note() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    m.set_cm_value(&iron, "specular_color", Some(json!([1.0, 2.0])));
    let p = prepare(&m).unwrap();
    assert!(
        p.notes.contains(&format!(
            "{iron}: cm.specular_color has the wrong type and was left out"
        )),
        "{:?}",
        p.notes
    );
    assert!(!p.files[0].1.contains("specular_color"));
}

#[test]
fn an_unfinished_export_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    let p = prepare(&m).unwrap();
    assert_eq!(p.files.len(), 1);
    m.export.error = Some("boom".into());
    m.finish_cm_json(Some(p));
    assert!(!out(&m, "m/iron_m.json").exists());
    assert!(notes(&m).contains("Complex material JSON not written: the export did not finish"));
}

#[test]
fn a_member_whose_dds_is_missing_gets_a_note_and_no_json() {
    let d = tempfile::tempdir().unwrap();
    let p = PendingCm {
        root: d.path().to_path_buf(),
        files: vec![("textures/a/x_m.json".into(), to_text(&Map::new()))],
        ..Default::default()
    };
    let mut fin = sdc_gui::model::export::Finishing::default();
    let shas = finish(
        &p,
        &BTreeMap::new(),
        &Default::default(),
        &mut fin,
        &mut vec![],
    );
    let n = fin.notes;
    assert!(shas.is_empty());
    assert!(!d.path().join("textures/a/x_m.json").exists());
    assert!(
        n.iter()
            .any(|x| x.contains("x_m.dds was not exported; JSON not written")),
        "{n:?}"
    );
}

/// A recorded JSON that this run refused to write is not reported as one no set writes any more.
#[test]
fn a_refused_json_is_no_leftover() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("m")).unwrap();
    std::fs::write(d.path().join("m/iron_m.dds"), b"dds").unwrap();
    let mut fin = sdc_gui::model::export::Finishing::default();
    let pending = cm_pending(d.path(), "m/iron_m.json", 1.0);
    let rec = finish(
        &pending,
        &BTreeMap::new(),
        &Default::default(),
        &mut fin,
        &mut vec![],
    );
    let refused = PendingCm {
        files: vec![],
        refused: vec!["m/iron_m.json".into()],
        ..pending
    };
    let mut fin = sdc_gui::model::export::Finishing::default();
    finish(&refused, &rec, &Default::default(), &mut fin, &mut vec![]);
    assert!(fin.notes.is_empty(), "{:?}", fin.notes);
}

/// D16: a Vanilla complex `_m` gets its JSON too.
#[test]
fn a_vanilla_complex_m_writes_its_json() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Vanilla);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    export_and_wait(&mut m);
    assert!(out(&m, "m/iron_m.json").is_file(), "{}", notes(&m));
}

/// Ruling C7, amended by Note FC11 (supersedes P21): the files are written; a read-only `sdc-project.toml` takes no
/// hash record, but `_sdc/generated.json` does (a note says so), so the next export does not ask.
#[test]
fn a_read_only_document_records_the_hash_in_the_sidecar() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    export_and_wait(&mut m);
    let p = prepare(&m).unwrap();
    std::fs::remove_file(out(&m, "m/iron_m.json")).unwrap();
    let (b, broken) = doc("[[sets]\nbroken");
    m.sets_doc = Some(broken);
    m.finish_cm_json(Some(p));
    assert!(out(&m, "m/iron_m.json").is_file(), "{}", notes(&m));
    assert!(
        notes(&m).contains(sdc_gui::model::SIDECAR_ONLY),
        "{}",
        notes(&m)
    );
    assert!(!m.sets_doc.as_ref().unwrap().cm_json_shas().is_empty());
    let text = std::fs::read_to_string(b.path().join("sdc-project.toml")).unwrap();
    assert_eq!(text, "[[sets]\nbroken", "the broken file is not touched");
    let reopened = SetsDoc::open(b.path());
    assert!(!reopened.cm_json_shas().is_empty(), "the sidecar holds it");
}

/// FS-C61: a JSON skipped for its missing `_m` is untouched, even when the file on disk holds the planned text: its old
/// hash is not re-asserted over another instance's removal of the record. Catches a touched set read back from the
/// files on disk instead of taken from the publication outcomes.
#[test]
fn a_json_skipped_for_its_missing_dds_does_not_reassert_its_record() {
    use sdc_gui::sets_doc::HashTable;
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    export_and_wait(&mut m);
    let json = out(&m, "m/iron_m.json");
    let key = sdc_gui::model::history::record_key(&json);
    assert!(
        m.sets_doc
            .as_ref()
            .unwrap()
            .cm_json_shas()
            .contains_key(&key),
        "guard: recorded: {}",
        notes(&m)
    );
    let p = prepare(&m).unwrap();
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    let mut other = SetsDoc::open(side.parent().unwrap().parent().unwrap());
    other
        .record_table(
            HashTable::ComplexMaterial,
            &BTreeMap::new(),
            &Default::default(),
        )
        .unwrap();
    let record = || -> Option<serde_json::Value> {
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&side).unwrap()).unwrap();
        v["cm_json_sha256"].get(&key).cloned()
    };
    assert_eq!(record(), None, "guard: the other instance removed it");
    std::fs::remove_file(json.with_extension("dds")).unwrap();
    assert_eq!(
        std::fs::read_to_string(&json).unwrap(),
        p.files[0].1,
        "guard: the file holds the planned text"
    );
    m.finish_cm_json(Some(p));
    assert!(
        notes(&m).contains("iron_m.dds was not exported; JSON not written"),
        "guard: skipped: {}",
        notes(&m)
    );
    assert_eq!(record(), None, "the removal stands");
}

/// Note FC14 (final review I4): on a read-only document a sidecar that cannot be written (here `_sdc` is a file)
/// records nothing, so the note says the hash was not recorded instead of claiming the sidecar holds it.
#[test]
fn an_unwritable_sidecar_on_a_read_only_document_says_the_hash_was_not_recorded() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    export_and_wait(&mut m);
    let p = prepare(&m).unwrap();
    std::fs::remove_file(out(&m, "m/iron_m.json")).unwrap();
    let (b, broken) = doc("[[sets]\nbroken");
    std::fs::write(b.path().join("_sdc"), b"not a folder").unwrap();
    m.sets_doc = Some(broken);
    m.finish_cm_json(Some(p));
    assert!(out(&m, "m/iron_m.json").is_file(), "{}", notes(&m));
    assert!(
        !notes(&m).contains(sdc_gui::model::SIDECAR_ONLY),
        "{}",
        notes(&m)
    );
    assert!(notes(&m).contains("hash not recorded: "), "{}", notes(&m));
    assert!(SetsDoc::open(b.path()).cm_json_shas().is_empty());
}

/// Fix round 1 (1), amended by Note BV3: a file with exactly the bytes sdc would write is adopted and recorded, so
/// the next change replaces it.
#[test]
fn an_identical_unrecorded_file_is_adopted_and_recorded() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    let mine = prepare(&m).unwrap().files[0].1.clone();
    let f = out(&m, "m/iron_m.json");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, &mine).unwrap();
    export_and_wait(&mut m);
    assert!(
        !notes(&m).contains("kept as edited outside Tessalith"),
        "{}",
        notes(&m)
    );
    assert!(!m.sets_doc.as_ref().unwrap().cm_json_shas().is_empty());
    m.set_cm_value(&iron, "glossiness", Some(json!(50.0)));
    export_and_wait(&mut m);
    assert_ne!(std::fs::read_to_string(&f).unwrap(), mine);
}

/// Fix round 1 (2): something at the path that cannot be read as a file is kept, never treated as absent.
#[test]
fn an_unreadable_file_is_kept() {
    use engine::dds::may_replace;
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("m/x_m.json");
    std::fs::create_dir_all(&dir).unwrap();
    assert!(may_replace(&dir, b"{}", |_| true)
        .unwrap_err()
        .note(&dir)
        .contains("could not be read"));
    assert!(may_replace(&d.path().join("absent.json"), b"{}", |_| false).is_ok());
}

/// Fix round 1 (3): an export with a failed job writes no JSON, even where an older `_m` .dds is on disk.
#[test]
fn a_failed_export_writes_nothing_next_to_a_stale_dds() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    export_and_wait(&mut m);
    assert!(out(&m, "m/iron_m.dds").is_file(), "{}", notes(&m));
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    let p = prepare(&m).unwrap();
    m.export.summary.as_mut().unwrap().failed = 1;
    m.finish_cm_json(Some(p));
    assert!(!out(&m, "m/iron_m.json").exists());
    assert!(notes(&m).contains("Complex material JSON not written: the export did not finish"));
}

/// Fix round 1 (4): of two entries with one id, the first decides (as `exports` and `cm_block`).
#[test]
fn prepare_follows_the_first_entry_of_a_duplicated_id() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    // Note FB1: the replacement document must carry the export folder the jobs were planned under.
    let export = d.path().join("export").to_string_lossy().replace('\\', "/");
    let mut run = |a: &str, b: &str| {
        let toml = format!(
            "[project]\nexport_folder = \"{export}\"\n\n[[sets]]\nid = \"{iron}\"\n\n[sets.cm]\n{a}\n\n[[sets]]\nid = \"{iron}\"\n\n[sets.cm]\n{b}\n"
        );
        let (_t, s) = doc(&toml);
        m.sets_doc = Some(s);
        prepare(&m).unwrap().files
    };
    assert!(run("export = false", "export = true").is_empty());
    let f = run(
        "export = true\nglossiness = 10",
        "export = true\nglossiness = 20",
    );
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(
        f[0].1.contains("10.0") && !f[0].1.contains("20.0"),
        "{}",
        f[0].1
    );
}

use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::codes::{Code, Warning};
use sdc_gui::model::export::{Row, RowState};

fn margin_row(m: &AppModel, key: &str, alpha: f64) -> Row {
    Row {
        also: false,
        job_key: m.item(key).unwrap().job_key.clone(),
        path: String::new(),
        state: RowState::Done { passed: true },
        warnings: vec![Warning::new(Code::ValMComplexMargin, "margin")
            .with_data(json!({"smallest_alpha": alpha, "complex": alpha < 251.0}))],
    }
}

/// `card_warnings` with the targets computed once, as the card does (ruling C5).
fn warns(m: &AppModel, v: &SetView) -> Vec<String> {
    card_warnings(m, v, &targets(m))
}

/// D12/D17 and Review focus 5: the 251–254 line and the 255 line come from the latest export row only; a fractional
/// alpha is rounded.
#[test]
fn the_alpha_lines_follow_the_latest_export_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = view(&m, "m/iron");
    assert!(
        warns(&m, &iron).is_empty(),
        "before an export nothing shows"
    );
    for (a, want) in [
        (
            252.0,
            Some("iron_m: smallest-mip alpha 252. PGPatcher treats it as complex material and applies iron_m.json"),
        ),
        (250.6, Some("iron_m: smallest-mip alpha 251.")),
        (250.0, None),
        (
            255.0,
            Some("PGPatcher likely reads iron_m as an env mask; the JSON will not be applied."),
        ),
    ] {
        m.export.rows = vec![margin_row(&m, IRON_M, a)];
        let w = warns(&m, &iron);
        match want {
            Some(s) => assert!(w.iter().any(|l| l.contains(s)), "{a}: {w:?}"),
            None => assert!(w.is_empty(), "{a}: {w:?}"),
        }
    }
}

/// Design §5: env-mask members warn; a Vanilla complex `_m` does not (D16); a wrong-typed key is listed.
#[test]
fn env_mask_members_and_bad_keys_warn_and_a_vanilla_complex_m_does_not() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let bolt = set_id(&m, "m/bolt");
    m.set_shader(&bolt, Some(Shader::ComplexMaterial));
    idle(&mut m);
    let w = warns(&m, &view(&m, "m/bolt"));
    assert!(
        w.iter()
            .any(|l| l.contains("bolt_m is written as an env mask without alpha")),
        "{w:?}"
    );
    m.set_field(IRON_M, "alpha.policy", json!("remove"));
    idle(&mut m);
    let w = warns(&m, &view(&m, "m/iron"));
    assert!(
        w.iter()
            .any(|l| l.contains("iron_m is written as an env mask")),
        "{w:?}"
    );
    m.clear_field(IRON_M, "alpha.policy");
    idle(&mut m);
    m.set_target(Target::Vanilla);
    idle(&mut m);
    assert_eq!(warns(&m, &view(&m, "m/iron")), Vec::<String>::new());
    let iron = set_id(&m, "m/iron");
    m.set_cm_value(&iron, "glossiness", Some(json!("high")));
    assert_eq!(
        warns(&m, &view(&m, "m/iron")),
        ["glossiness: wrong type in sdc-project.toml; not exported"]
    );
}

/// The card in the set editor: the note, the target path, and one undo step per tick.
#[test]
fn the_card_ticks_export_and_a_key_in_one_undo_step_each() {
    use sdc_gui::ui::cm_card::{EXPORT, NOTE, SECTION};
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let v = view(&m, "m/iron");
    m.select_set(&v.key);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 2400.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    h.get_by_label(SECTION).click();
    h.run();
    use sdc_gui::model::{hot_calls, Hot};
    let before = hot_calls(Hot::CmTargets);
    h.run_steps(2);
    assert_eq!(hot_calls(Hot::CmTargets) - before, 0);
    assert!(h.query_all_by_label_contains(NOTE).next().is_some());
    assert!(h
        .query_all_by_label_contains("m\\iron_m.json")
        .next()
        .is_some());
    h.get_by_label(EXPORT).click();
    h.run();
    assert!(
        hot_calls(Hot::CmTargets) > before,
        "an export tick changes clash checks"
    );
    h.get_by_label("Glossiness").click();
    h.run();
    let m = h.state_mut();
    let b = m.cm_block(&v.id).unwrap();
    assert!(b.export);
    assert_eq!(b.values["glossiness"], json!(80.0));
    m.undo();
    idle(m);
    let b = m.cm_block(&v.id).unwrap();
    assert!(b.export && !b.values.contains_key("glossiness"), "{b:?}");
}

/// Audit leads 24 and 17: a read-only `sdc-project.toml` greys the card with its own reason on hover, never the
/// banner's text (which can hold recovery or startup lines).
#[test]
fn a_read_only_project_greys_the_card_with_its_reason_not_the_banner() {
    use sdc_gui::ui::cm_card::{EXPORT, SECTION};
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let v = view(&m, "m/iron");
    let bad = d.path().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("sdc-project.toml"), "[[sets]\nbroken").unwrap();
    m.sets_doc = Some(SetsDoc::open(&bad));
    const BANNER: &str = "Restored 2 unsaved edits from the last session";
    const WHY: &str = "sdc-project.toml is read-only";
    m.banner = Some(BANNER.into());
    m.select_set(&v.key);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 2400.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    h.get_by_label(SECTION).click();
    h.run();
    assert!(
        h.query_by_label_contains(WHY).is_none(),
        "the reason is not shown before the hover"
    );
    let banners = h.query_all_by_label_contains(BANNER).count();
    let tick = h.get_by_label(EXPORT);
    assert!(tick.accesskit_node().is_disabled());
    tick.hover();
    h.run();
    h.run();
    let tip = h.get_by_label_contains(WHY);
    assert!(
        !tip.accesskit_node()
            .label()
            .unwrap_or_default()
            .contains(BANNER),
        "the tooltip is the reason, not the banner"
    );
    assert_eq!(
        h.query_all_by_label_contains(BANNER).count(),
        banners,
        "the hover adds no banner text"
    );
}

fn cm_pending(root: &Path, rel: &str, strength: f64) -> PendingCm {
    PendingCm {
        root: root.to_path_buf(),
        files: vec![(
            rel.into(),
            to_text(&obj(json!({ "specular_strength": strength }))),
        )],
        ..Default::default()
    }
}

/// Trace-debug 2026-10-16 #8: a case-only rename of the `_m` rewrites sdc's own JSON under the new name and keeps
/// the hash record, on this export and every later one.
#[test]
fn finish_case_only_rename_rewrites_own_json_and_keeps_record() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("m")).unwrap();
    std::fs::write(d.path().join("m/Iron_M.dds"), b"dds").unwrap();
    let mut fin = sdc_gui::model::export::Finishing::default();
    let mut rec = finish(
        &cm_pending(d.path(), "m/Iron_M.json", 1.0),
        &BTreeMap::new(),
        &Default::default(),
        &mut fin,
        &mut vec![],
    );
    std::fs::rename(d.path().join("m/Iron_M.dds"), d.path().join("m/iron_m.dds")).unwrap();
    for strength in [2.0, 3.0] {
        let p = cm_pending(d.path(), "m/iron_m.json", strength);
        let mut fin = sdc_gui::model::export::Finishing::default();
        rec = finish(&p, &rec, &Default::default(), &mut fin, &mut vec![]);
        let n = fin.notes;
        assert!(!n.iter().any(|x| x.contains("edited outside")), "{n:?}");
        assert_eq!(
            rec.keys().collect::<Vec<_>>(),
            [&record_key(&d.path().join("m/iron_m.json"))]
        );
        assert_eq!(
            std::fs::read_to_string(d.path().join("m/iron_m.json")).unwrap(),
            p.files[0].1
        );
        assert_eq!(files_in(&d.path().join("m")), ["iron_m.dds", "iron_m.json"]);
    }
}

/// The negative case: a real hand edit is kept, and its record survives the case-only rename.
#[test]
fn finish_case_only_rename_keeps_a_hand_edit_and_its_record() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("m")).unwrap();
    std::fs::write(d.path().join("m/iron_m.dds"), b"dds").unwrap();
    let mut fin = sdc_gui::model::export::Finishing::default();
    let r1 = finish(
        &cm_pending(d.path(), "m/Iron_M.json", 1.0),
        &BTreeMap::new(),
        &Default::default(),
        &mut fin,
        &mut vec![],
    );
    std::fs::write(d.path().join("m/Iron_M.json"), "{ \"hand\": 1 }\n").unwrap();
    let mut fin = sdc_gui::model::export::Finishing::default();
    let r2 = finish(
        &cm_pending(d.path(), "m/iron_m.json", 2.0),
        &r1,
        &Default::default(),
        &mut fin,
        &mut vec![],
    );
    let n = fin.notes;
    assert!(n.iter().any(|x| x.contains("edited outside")), "{n:?}");
    assert_eq!(r2, r1);
    let kept = d.path().join("m/Iron_M.json");
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "{ \"hand\": 1 }\n");
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// Layout v2 C4: `a_hand_edited_file_is_kept_and_reported` with Review open. The edited complex-material file is
/// listed with its state only, and Review's Export keeps it.
#[test]
fn cs_pbr_and_complex_material_json_show_their_state_only() {
    use sdc_gui::model::review::{DiskState, JsonKind};
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    export_and_wait(&mut m);
    let f = out(&m, "m/iron_m.json");
    std::fs::write(&f, "{}\n").unwrap();
    m.set_cm_value(&iron, "glossiness", Some(json!(50.0)));
    idle(&mut m);
    m.open_review();
    let l = m
        .review_json()
        .into_iter()
        .find(|l| l.kind == JsonKind::ComplexMaterial && l.path == f)
        .unwrap_or_else(|| panic!("{:?}", m.review_json()));
    assert_eq!(l.state, DiskState::Edited);
    m.export_from_review();
    idle(&mut m);
    assert!(m.export.summary.is_some());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "{}\n");
    assert!(
        notes(&m).contains("kept as edited outside Tessalith"),
        "{}",
        notes(&m)
    );
}

/// Layout v2 C4: an edited complex-material file opens no Review; it is kept with a note (and, since spec C9, so is an
/// edited PGPatcher JSON).
#[test]
fn an_edited_complex_material_json_alone_does_not_open_review() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    export_and_wait(&mut m);
    let f = out(&m, "m/iron_m.json");
    std::fs::write(&f, "{}\n").unwrap();
    m.set_cm_value(&iron, "glossiness", Some(json!(50.0)));
    idle(&mut m);
    m.export_clicked();
    assert!(m.review.is_none(), "{:?}", m.review_gate());
}

/// Note GE9: PGPatcher 2.3.1's `disabled` key (the vendored 2.3.1 schema) is read, kept through an edit and written,
/// as a known key; the card draws no control for it (it is not in `KEYS`).
#[test]
fn cm_json_keeps_disabled() {
    let (d, mut s) = doc(
        "[[sets]]\nid = \"a/one\"\n\n[sets.cm]\nexport = true\ndisabled = true\nglossiness = 80\n",
    );
    let b = s.entries()[0].cm.clone().unwrap();
    assert_eq!(b.values["disabled"], json!(true));
    assert!(b.bad.is_empty(), "{:?}", b.bad);
    assert!(KEYS.iter().all(|k| k.name != "disabled"), "no card control");
    s.set_cm_value("a/one", "glossiness", Some(json!(50.0)));
    s.save(false).unwrap();
    let b = SetsDoc::open(d.path()).entries()[0].cm.clone().unwrap();
    assert_eq!(b.values["disabled"], json!(true), "kept through an edit");
    let text = to_text(&b.values);
    let doc: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["disabled"], json!(true), "{text}");
    assert_eq!(validate_cm(&doc), Ok(()));
    assert_eq!(validate_cm(&json!({"disabled": true})), Ok(()));
    assert!(validate_cm(&json!({"disabled": 1})).is_err());
}

/// Note FW1 (T24): feeds the model an Also export's per-phase counts, as the worker's `AlsoFinished` does.
fn also_phases(m: &mut AppModel, phases: &[(engine::also::Phase, u32)]) {
    let phases = phases
        .iter()
        .map(|(p, failed)| {
            let b = engine::api::BatchSummary {
                failed: *failed,
                ..Default::default()
            };
            (*p, b)
        })
        .collect();
    m.also_finished_with(engine::also::AlsoSummary {
        phases,
        copied: 0,
        sets: vec![],
        folders: Default::default(),
        notes: vec![],
        helper_lines: vec![],
        cancelled_after: None,
        error: None,
        unmade: vec![],
        not_run: vec![],
    });
}

/// T24: one failed Vanilla file fails the combined summary, but the PBR folder's `_m.json` is its own phase's.
#[test]
fn a_failed_vanilla_file_does_not_hold_back_the_cm_json() {
    use engine::also::Phase::*;
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    export_and_wait(&mut m);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    let p = prepare(&m).unwrap();
    also_phases(&mut m, &[(Pbr, 0), (Vanilla, 1), (Cm, 0)]);
    m.export.summary.as_mut().unwrap().failed = 1;
    m.finish_cm_json(Some(p));
    assert!(out(&m, "m/iron_m.json").is_file(), "{}", notes(&m));
}

/// T24: a failure in the CM phase itself skips the JSON, and the note names that phase.
#[test]
fn a_failed_cm_phase_skips_the_cm_json_and_names_cm() {
    use engine::also::Phase::*;
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    export_and_wait(&mut m);
    let iron = set_id(&m, "m/iron");
    m.set_cm_export(&iron, true);
    let p = prepare(&m).unwrap();
    also_phases(&mut m, &[(Pbr, 0), (Vanilla, 0), (Cm, 1)]);
    m.export.summary.as_mut().unwrap().failed = 1;
    m.finish_cm_json(Some(p));
    assert!(!out(&m, "m/iron_m.json").exists());
    assert!(
        notes(&m).contains("Complex material JSON not written: the CM phase failed"),
        "{}",
        notes(&m)
    );
}

/// Note FW1: an Also export with no CM phase gates the `_m.json` on the PBR phase, whose folder the file sits in.
#[test]
fn without_a_cm_phase_the_cm_json_follows_the_pbr_phase() {
    use engine::also::Phase::*;
    for (pbr, vanilla, written) in [(1, 0, false), (0, 1, true)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = fixture(d.path(), Target::Cs);
        export_and_wait(&mut m);
        let iron = set_id(&m, "m/iron");
        m.set_cm_export(&iron, true);
        let p = prepare(&m).unwrap();
        also_phases(&mut m, &[(Pbr, pbr), (Vanilla, vanilla)]);
        m.export.summary.as_mut().unwrap().failed = 1;
        m.finish_cm_json(Some(p));
        let n = notes(&m);
        assert_eq!(out(&m, "m/iron_m.json").is_file(), written, "{n}");
        assert_eq!(
            n.contains("Complex material JSON not written: the PBR phase failed"),
            !written,
            "{n}"
        );
    }
}

/// Notes BF, GY5 (G-H04, G-H05): with ids that repeat once folded (other case, non-ASCII), the first entry of an id
/// decides everywhere the views and the Sets filter read the document, and one id makes one view.
#[test]
fn the_views_and_the_no_json_count_follow_the_first_entry_of_a_repeated_id() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), Target::Cs);
    let (bolt, axe) = (set_id(&m, "m/bolt"), set_id(&m, "m/axe"));
    let export = d.path().join("export").to_string_lossy().replace('\\', "/");
    let before = set_views(&m);
    let base = m.set_counts();
    for id in [&bolt, &axe] {
        let v = before.iter().find(|v| &v.id == id).unwrap();
        assert!(
            !sdc_gui::model::sets_filter::writes_json(&m, v),
            "{id}: guard"
        );
    }
    let (upper, lower) = (axe.to_uppercase(), axe.to_lowercase());
    // bolt: a first entry with no cm block, then one that exports: the first decides, so bolt writes none.
    // axe (in two spellings): exports in the first entry, not in the second: it writes one.
    // Ärmor/Z: created twice in two cases, non-ASCII: one view.
    let toml = format!(
        "[project]\nexport_folder = \"{export}\"\n\n\
         [[sets]]\nid = \"{bolt}\"\n\n[[sets]]\nid = \"{bolt}\"\n\n[sets.cm]\nexport = true\n\n\
         [[sets]]\nid = \"{upper}\"\n\n[sets.cm]\nexport = true\n\n[[sets]]\nid = \"{lower}\"\n\n[sets.cm]\nexport = false\n\n\
         [[sets]]\nid = \"Ärmor/Z\"\ncreated = true\nhair = true\n\n[[sets]]\nid = \"ärmor/z\"\ncreated = true\nhair = false\n"
    );
    let (_t, s) = doc(&toml);
    m.sets_doc = Some(s);
    m.invalidate_views();
    let after = set_views(&m);
    let ids: Vec<&str> = after.iter().map(|v| v.id.as_str()).collect();
    assert_eq!(
        ids.iter().filter(|i| i.to_lowercase() == "ärmor/z").count(),
        1,
        "{ids:?}"
    );
    assert_eq!(
        ids.iter()
            .filter(|i| i.to_lowercase() == axe.to_lowercase())
            .count(),
        1,
        "{ids:?}"
    );
    assert_eq!(after.len(), before.len() + 1, "{ids:?}: one new view");
    let by = |id: &str| {
        after
            .iter()
            .find(|v| v.id.eq_ignore_ascii_case(id))
            .unwrap()
    };
    assert!(!sdc_gui::model::sets_filter::writes_json(&m, by(&bolt)));
    assert!(sdc_gui::model::sets_filter::writes_json(&m, by(&axe)));
    // The first entry of the repeated created id decides its settings.
    let z = after
        .iter()
        .find(|v| v.id.to_lowercase() == "ärmor/z")
        .unwrap();
    assert_eq!(
        z.settings.get("hair"),
        Some(&json!(true)),
        "{:?}",
        z.settings
    );
    // Independent count: the keyed sets that write no JSON are those before, less the one that exports now.
    assert_eq!(m.set_counts().no_json, base.no_json - 1);
    m.sets_filter.no_json = true;
    let views = set_views(&m);
    let shown: Vec<&str> = (m.visible_sets().iter())
        .map(|&i| views[i].id.as_str())
        .collect();
    assert_eq!(shown, ["m/bolt", "m/iron"], "of {ids:?}");
}

/// Backlog D33, D30: the CM card's boxes. A visit writes nothing, neither a long value nor one below 0, and `inf` and `nan`
/// are no numbers.
#[test]
fn a_cm_number_box_writes_only_a_typed_number() {
    use sdc_gui::ui::cm_card::SECTION;
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), engine::config::Target::Cs);
    let v = view(&m, "m/iron");
    m.set_cm_value(&v.id, "glossiness", Some(json!(0.123456789)));
    m.set_cm_value(
        &v.id,
        "specular_color",
        Some(json!([-0.5, 1.0, 0.123456789])),
    );
    idle(&mut m);
    m.select_set(&v.key);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 2400.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    h.get_by_label(SECTION).click();
    h.run();
    let now = |h: &egui_kittest::Harness<'_, AppModel>| {
        (
            h.state().history.undo.len(),
            h.state().sets_doc.as_ref().unwrap().rev(),
        )
    };
    let before = now(&h);
    for name in [
        "Glossiness value",
        "Specular color red",
        "Specular color blue",
    ] {
        for text in ["", "inf", "nan"] {
            support::leave_number_box(&mut h, name, text);
            assert_eq!(now(&h), before, "{name} {text:?}");
        }
    }
}

/// D33: a tab of the set editor leaves the number still being typed written, as one step.
#[test]
fn a_tab_of_the_set_editor_takes_the_number_still_being_typed() {
    use eframe::egui::{accesskit::Role, Event, PointerButton, Pos2};
    use sdc_gui::ui::cm_card::SECTION;
    fn button(at: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path(), engine::config::Target::Cs);
    let v = view(&m, "m/iron");
    m.set_cm_value(&v.id, "glossiness", Some(json!(80.0)));
    // Another key, so the typed value is a step of its own (PB9).
    m.set_cm_value(&v.id, "dynamic_cubemap", Some(json!(true)));
    idle(&mut m);
    m.select_set(&v.key);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 2400.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    h.get_by_label(SECTION).click();
    h.run();
    let undo = h.state().history.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Glossiness value")
        .focus();
    h.run_steps(4);
    h.event(Event::Text("42.5".into()));
    h.run_steps(4);
    let at = h.get_by_label("Also export").rect().center();
    h.input_mut().events.push(Event::PointerMoved(at));
    h.run_steps(2);
    h.input_mut().events.push(button(at, true));
    h.input_mut().events.push(button(at, false));
    h.run_steps(8);
    assert!(
        h.query_by_role_and_label(Role::SpinButton, "Glossiness value")
            .is_none(),
        "the tab changed"
    );
    let stored = h.state().cm_block(&v.id).unwrap().values["glossiness"].clone();
    assert_eq!(stored, json!(42.5));
    assert_eq!(h.state().history.undo.len(), undo + 1);
    h.state_mut().undo();
    let back = h.state().cm_block(&v.id).unwrap().values["glossiness"].clone();
    assert_eq!(back, json!(80.0));
}
