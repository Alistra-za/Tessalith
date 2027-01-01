use crate::support::{self, flat_fixture, idle};
use engine::codes::Code;
use engine::config::Target;
use sdc_gui::model::AppModel;
use sdc_gui::project::*;
use serde_json::json;

const HAND_WRITTEN: &str = r#"# My mod's settings — keep this comment.
preset = "cs-quality"
target = "cs"  # my target

[defaults]
mips.levels = "full"   # trailing comment

[files."landscape/rock01_n.png"]
format = "bc1"  # BC7 looks worse here

[[rules]]
match = { glob = "**/foliage/**" }
overrides = { alpha = { policy = "cutout" } }
"#;

fn doc_with(text: &str) -> (tempfile::TempDir, ProjectDoc) {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("sdc.toml"), text).unwrap();
    let doc = ProjectDoc::open(d.path());
    (d, doc)
}

#[test]
fn effort_values_survive_an_unrelated_project_save_and_reopen() {
    let (d, mut doc) = doc_with(
        r#"
[files."a.png".encoder]
effort = "ultrafast" # tool-only choice

[files."b.png".encoder]
effort = "basic" # old Fast spelling
bc45_search_radius = "slowest" # old radius spelling
"#,
    );
    assert!(!doc.read_only());
    doc.set_target(Target::Vanilla);
    doc.save(false).unwrap();
    let text = std::fs::read_to_string(d.path().join("sdc.toml")).unwrap();
    for line in [
        r#"effort = "ultrafast" # tool-only choice"#,
        r#"effort = "basic" # old Fast spelling"#,
        r#"bc45_search_radius = "slowest" # old radius spelling"#,
    ] {
        assert!(text.contains(line), "{text}");
    }
    let mut doc = ProjectDoc::open(d.path());
    assert!(!doc.read_only());
    assert_eq!(
        doc.file_value("b.png", "encoder.effort"),
        Some(json!("basic"))
    );
    doc.set_file_value("b.png", "encoder.effort", &json!("fast"));
    doc.save(false).unwrap();
    let doc = ProjectDoc::open(d.path());
    assert_eq!(
        doc.file_value("a.png", "encoder.effort"),
        Some(json!("ultrafast"))
    );
    assert_eq!(
        doc.file_value("b.png", "encoder.effort"),
        Some(json!("fast"))
    );
    assert_eq!(
        doc.file_value("b.png", "encoder.bc45_search_radius"),
        Some(json!("slowest"))
    );
}

#[test]
fn edits_keep_every_hand_written_byte() {
    let (d, mut doc) = doc_with(HAND_WRITTEN);
    doc.set_target(Target::Vanilla);
    doc.set_file_value("landscape/rock01_n.png", "format", &json!("bc7"));
    doc.set_file_value("landscape/rock01_d.png", "alpha.policy", &json!("blend"));
    doc.set_allow(
        "landscape/rock01_n.png",
        &[Code::FmtBc5Normal].into_iter().collect(),
    );
    assert!(doc.is_dirty());
    doc.save(false).unwrap();
    assert!(!doc.is_dirty());
    let text = std::fs::read_to_string(d.path().join("sdc.toml")).unwrap();
    for line in HAND_WRITTEN
        .lines()
        .filter(|l| !l.starts_with("target") && !l.starts_with("format"))
    {
        assert!(text.contains(line), "lost line: {line}");
    }
    assert!(text.contains("target = \"vanilla\"  # my target"), "{text}");
    assert!(
        text.contains("format = \"bc7\"  # BC7 looks worse here"),
        "{text}"
    );
    let cfg = ProjectDoc::open(d.path()).config().unwrap();
    assert_eq!(cfg.target, Some(Target::Vanilla.into()));
    assert_eq!(cfg.files["landscape/rock01_n.png"]["format"], "bc7");
    assert_eq!(
        cfg.files["landscape/rock01_n.png"]["allow"],
        json!(["FMT-BC5-NORMAL"])
    );
    assert_eq!(
        cfg.files["landscape/rock01_d.png"]["alpha"]["policy"],
        "blend"
    );
    assert_eq!(cfg.rules.len(), 1);
}

/// Controller ruling (M6 Task 11): a `[files]` `reencode` opt-in is accepted and survives a GUI edit and save.
#[test]
fn a_reencode_entry_round_trips() {
    let text = "[files.\"landscape/old.dds\"]\nreencode = true\n";
    let (d, mut doc) = doc_with(text);
    assert!(!doc.read_only(), "{:?}", doc.error());
    assert_eq!(
        doc.file_value("landscape/old.dds", "reencode"),
        Some(json!(true))
    );
    doc.set_file_value("landscape/old.dds", "format", &json!("bc7"));
    doc.clear_file_value("landscape/old.dds", "format");
    doc.set_file_value("landscape/rock01.png", "format", &json!("bc1"));
    doc.save(false).unwrap();
    let back = ProjectDoc::open(d.path());
    assert!(!back.read_only(), "{:?}", back.error());
    assert_eq!(
        back.config().unwrap().files["landscape/old.dds"]["reencode"],
        true
    );
}

#[test]
fn awkward_keys_are_quoted_and_read_back() {
    let (d, mut doc) = doc_with("");
    let keys = [
        "a b/c d.png",
        "ü/naïve_n.png",
        "x.y/rock.01_rmaos",
        "[old]{1}*.png",
    ];
    for k in keys {
        doc.set_file_value(k, "alpha.threshold", &json!(90));
    }
    doc.save(false).unwrap();
    let cfg = ProjectDoc::open(d.path()).config().unwrap();
    for k in keys {
        assert_eq!(cfg.files[k]["alpha"]["threshold"], 90, "{k}");
    }
}

#[test]
fn clearing_removes_empty_tables_and_entries() {
    let (_d, mut doc) = doc_with("");
    doc.set_file_value("a.png", "alpha.policy", &json!("blend"));
    doc.set_file_value("a.png", "format", &json!("bc7"));
    doc.clear_file_value("a.png", "alpha.policy");
    assert_eq!(doc.file_value("a.png", "alpha.policy"), None);
    assert_eq!(doc.file_value("a.png", "format"), Some(json!("bc7")));
    assert!(!doc.config().unwrap().files["a.png"]
        .as_object()
        .unwrap()
        .contains_key("alpha"));
    doc.clear_file_value("a.png", "format");
    assert!(doc.file_keys().is_empty());
}

#[test]
fn an_external_change_needs_force_and_an_invalid_file_is_read_only() {
    let (d, mut doc) = doc_with(HAND_WRITTEN);
    doc.set_target(Target::Vanilla);
    std::fs::write(
        d.path().join("sdc.toml"),
        "preset = \"other\"\n# edited elsewhere, longer text\n",
    )
    .unwrap();
    assert!(doc.changed_on_disk());
    assert_eq!(doc.save(false), Err(SaveError::ChangedOnDisk));
    doc.save(true).unwrap();
    assert!(!doc.changed_on_disk());

    let (_d, mut bad) = doc_with("target = [\n");
    assert!(bad.read_only());
    assert!(bad.error().unwrap().contains("sdc.toml"));
    bad.set_target(Target::Cs);
    assert!(!bad.is_dirty());
    assert_eq!(bad.save(true), Err(SaveError::ReadOnly));
}

/// Note PV: a file with settings Tessalith can't use opens, takes an edit and is saved with that text as it was. Catches a
/// refusal, and a Save of the cleaned config.
#[test]
fn a_file_with_unusable_settings_opens_editable_and_keeps_them() {
    for text in [
        "[subtypes.rfaos]\nformat = \"bc7\"\n",
        "[files.\"a.png\"]\ndrop_top_mip = true\n[files.\"b.png\"]\ndrop_top_mip = true\nresize = \"pot-down\"\n",
        "[defaults.packing.fill]\nao = 10\n",
        "files = 5\n",
        "[files]\n\"a.png\" = 5\n",
        "[files.\"a.png\"]\nsubtype = { a = 1 }\nalpha = 5\n",
        "[files.\"a.png\"]\n\"alpha.policy\" = \"data\"\nallow = [\"NOPE\", 3]\n",
        "[files.\"a.png\"]\nalpha.threshold = 300 # out of range\n",
    ] {
        let (d, mut doc) = doc_with(text);
        assert!(!doc.read_only(), "{text}: {:?}", doc.error());
        assert!(!doc.is_dirty(), "{text}");
        doc.set_target(Target::Vanilla);
        doc.save(false).unwrap();
        let saved = std::fs::read_to_string(d.path().join("sdc.toml")).unwrap();
        assert_eq!(saved, format!("target = \"vanilla\"\n{text}").replace(
            "target = \"vanilla\"\nfiles = 5\n",
            "files = 5\ntarget = \"vanilla\"\n",
        ));
        assert!(!ProjectDoc::open(d.path()).read_only(), "{text}");
    }
}

/// Note PV: what can't be used reads as absent, the usable rest of the entry as before. Catches a raw read.
#[test]
fn a_value_that_cannot_be_used_reads_as_absent() {
    let (_d, doc) = doc_with(
        "[files.\"a.png\"]\nformat = \"bc9\"\nalpha.policy = \"blend\"\nalpha.threshold = 300\nmips = 5\nallow = [\"NOPE\", \"DIM-NPOT\"]\n",
    );
    for f in ["format", "alpha.threshold", "mips", "mips.levels"] {
        assert_eq!(doc.file_value("a.png", f), None, "{f}");
    }
    assert_eq!(
        doc.file_value("a.png", "alpha.policy"),
        Some(json!("blend"))
    );
    assert_eq!(doc.file_value("a.png", "allow"), Some(json!(["DIM-NPOT"])));
    let fields: Vec<_> = doc.entry_fields("a.png").into_keys().collect();
    assert_eq!(fields, ["allow", "alpha.policy"]);
}

/// Note PV: `file_value`, `effective_value` and `written` against the engine's own reading, over the kinds of fault in
/// `engine/tests/config_clean.rs`. Catches a question that reads the text, and one that reads the wrong table.
#[test]
fn the_three_questions_agree_with_the_engine() {
    use engine::overrides::FIELD_PATHS;
    use serde_json::Value;
    let at = |v: &Value, field: &str| v.pointer(&format!("/{}", field.replace('.', "/"))).cloned();
    for lines in [
        "mips.levels = 2\nmips.bake_clmp = 0.3",
        "mips = { levels = 2, filter = \"boxy\" }",
        "mips.levels = 2\nmips.bake_clamp = inf",
        "mips = 5\nformat = \"bc7\"",
        "format = \"bc7\"\nalpha.threshold = 300",
        "formt = 1\nalpha.policy = \"data\"\n\"alpha.policy\" = \"cutout\"",
        "alpha.exact_opaque = \"yes\"\nencoder.channel_guard.r = true",
        "resize = \"half\"\nformat = \"bc9\"",
        "format = \"bc7\"\nreencode = \"yes\"",
        "format = \"bc7\"\nsubtype = \"Normal\"",
        "format = \"bc7\"\nsubtype = { a = 1 }",
        "format = \"bc7\"\nallow = \"DIM-NPOT\"",
        "format = \"bc7\"\nallow = [\"DIM-NPOT\", \"DIM-SMAL\"]",
        "format = \"bc7\"\nallow = [3]",
        "validation = 5\nhelper.fills = [\"rmaos.r\", \"nope\"]\nhelper.role = \"opacity\"",
        "helper = 5\npacking.fill.ao = 3",
    ] {
        let (_d, doc) = doc_with(&format!("[files.\"a/b.png\"]\n{lines}\n"));
        assert!(!doc.skipped().is_empty(), "guard: {lines}");
        let read = doc.config().unwrap().files["a/b.png"].clone();
        for f in FIELD_PATHS.iter().copied().chain(["allow"]) {
            let own = doc.file_value("a/b.png", f);
            assert_eq!(own, at(&read, f), "{lines}: {f}");
            assert_eq!(doc.effective_value("A/B.PNG", f), own, "{lines}: {f}");
            assert!(own.is_none() || doc.written("a/b.png", f), "{lines}: {f}");
        }
    }
    let (_d, doc) = doc_with("[files.\"a.png\"]\nmips = 5\nsubtype = { a = 1 }\n");
    for (f, there) in [("mips.levels", true), ("subtype", true), ("format", false)] {
        assert_eq!(doc.written("a.png", f), there, "{f}");
    }

    // The engine finds nothing in the exact entry and reads on; an edit still goes there.
    let (_d, mut doc) = doc_with("[files.\"a.png\"]\nformt = 1\n[files.\"a\"]\nformat = \"bc7\"\n");
    assert_eq!(doc.file_value("a.png", "format"), None);
    assert_eq!(doc.effective_value("a.png", "format"), Some(json!("bc7")));
    doc.set_file_value("a.png", "mips.levels", &json!(2));
    assert!(doc
        .text()
        .starts_with("[files.\"a.png\"]\nformt = 1\nmips.levels = 2\n"));
    // Field by field: the last table that has it, in key order.
    assert_eq!(doc.effective_value("a.png", "format"), Some(json!("bc7")));
    assert_eq!(doc.effective_value("a.png", "mips.levels"), Some(json!(2)));

    assert!(doc.has_skipped(&["files"]) && doc.has_skipped(&["files", "a.png", "formt", "x"]));
    assert!(!doc.has_skipped(&["files", "a"]) && !doc.has_skipped(&["export"]));
}

/// Note PV: each write changes the setting it is for and nothing beside it, byte for byte.
#[test]
fn a_write_leaves_the_text_beside_it_alone() {
    use engine::presets::AlsoTarget;
    type Edit = fn(&mut ProjectDoc);
    const EXPORT: &str = "[export] # mine\n# why\nalso = [\"vanila\"] # typo\nskip = [\"g/a\", 3] # which\n\n[export.names]\npbr = \"Mine\" # shelf\nvanila = \"V\"\n\n[export.legacy]\nbrightnes = 1 # ?\nbrightness = 0.65 # mine\n";
    const ALLOW: &str =
        "[files.\"a.png\"]\nallow = [\n  \"DIM-NPOT\", # ok\n  \"NOPE\", # mine\n  3,\n]\n";
    // One name to TOML, so a setting of its own beside the real one. The first of these files is refused as it stands, the
    // second loads.
    const QUOTED: &str = "[files.\"a.png\"]\nformt = 1\nalpha.policy = \"data\"\n\"alpha.policy\" = \"cutout\" # q\nformat = \"bc7\"\n";
    const LOADS: &str =
        "[files.\"a.png\"]\nalpha.policy = \"data\"\n\"alpha.policy\" = \"cutout\" # q\n";
    let set: Edit = |p| p.set_file_value("a.png", "alpha.policy", &json!("remove"));
    let clear: Edit = |p| p.clear_file_value("a.png", "alpha.policy");
    const RULES: &str = "rules = [{ match = { glob = \"[\" }, overrides = { validation = { mips = \"all\" } } },\n  # Keep this rule for the armour textures\n  { match = {}, overrides = { format = \"bc7\" } }]\n";
    const INNER: &str =
        "[files.\"a.png\"]\nformat = \"bc7\"\ncolor.tag = { \"future.key\" = 1 } # mine\n";
    let preset: Edit = |p| p.set_preset(Some("vanilla-quality"));
    let cases: [(&str, Edit, String); 20] = [
        (
            RULES,
            |p| p.remove_written(&["rules".into(), "0".into()]),
            RULES.replace("{ match = { glob = \"[\" }, overrides = { validation = { mips = \"all\" } } },", ""),
        ),
        // The comments of a table, of tables and inside a list, when one value takes their place.
        (
            "# Why this project needs its own mode\n[preset] # Check with the author\nvalue = \"vanilla-quality\" # old\n",
            preset,
            "# Why this project needs its own mode\n# Check with the author\n# old\npreset = \"vanilla-quality\"\n".into(),
        ),
        (
            "[[preset]] # one\na = 1\n# two\n[[preset]]\n",
            preset,
            "# one\n# two\npreset = \"vanilla-quality\"\n".into(),
        ),
        (
            "preset = [ # which\n  \"vanilla-quality\", # this\n] # beside\n",
            preset,
            "# which\n# this\npreset = \"vanilla-quality\" # beside\n".into(),
        ),
        (
            "preset = [ # which\n  \"vanilla-quality\", # this\n] # beside\n",
            |p| p.remove_written(&["preset".into()]),
            "# beside\n# which\n# this\n".into(),
        ),
        // Nobody asked for the setting with the quoted key to go.
        (INNER, |p| p.clear_file_value("a.png", "color.tag"), INNER.into()),
        (QUOTED, set, QUOTED.replace("\"data\"", "\"remove\"")),
        (LOADS, set, LOADS.replace("\"data\"", "\"remove\"")),
        (
            QUOTED,
            clear,
            QUOTED.replace("\nalpha.policy = \"data\"", ""),
        ),
        (LOADS, clear, LOADS.replace("\nalpha.policy = \"data\"", "")),
        (
            QUOTED,
            |p| p.remove_written(&["files".into(), "a.png".into(), "alpha.policy".into()]),
            QUOTED.replace("\"alpha.policy\" = \"cutout\" # q", "# q"),
        ),
        // Catches a table written again from the parsed config.
        (
            EXPORT,
            |p| {
                let mut c = p.export_config();
                c.names.cm = Some("C".into());
                p.set_export_config(&c);
            },
            EXPORT.replace("vanila = \"V\"\n", "vanila = \"V\"\ncm = \"C\"\n"),
        ),
        (
            EXPORT,
            |p| {
                let mut c = p.export_config();
                c.also = vec![AlsoTarget::Vanilla];
                p.set_export_config(&c);
            },
            EXPORT.replace("vanila\"] # typo", "vanilla\"] # typo"),
        ),
        (
            EXPORT,
            |p| {
                let mut c = p.export_config();
                c.names.pbr = None;
                p.set_export_config(&c);
            },
            EXPORT.replace("pbr = \"Mine\" # shelf\n", "# shelf\n"),
        ),
        // A pick may replace the text of that very setting, a value where the table belongs too.
        (
            "export = 3 # mine\n",
            |p| {
                let mut c = p.export_config();
                c.also = vec![AlsoTarget::Cm];
                p.set_export_config(&c);
            },
            "# mine\n[export]\nalso = [\"cm\"]\n".into(),
        ),
        (EXPORT, |p| p.rename_skip_also("g/a", "g/b"), EXPORT.into()),
        // Catches a list written again from the codes Tessalith knows.
        (
            ALLOW,
            |p| {
                let mut c = p.allow("a.png");
                c.insert(Code::DimSmall);
                p.set_allow("a.png", &c);
            },
            ALLOW.replace("# ok\n", "# ok\n  \"DIM-SMALL\",\n"),
        ),
        (
            ALLOW,
            |p| p.set_allow("a.png", &Default::default()),
            ALLOW.replace("[\n  \"DIM-NPOT\", # ok\n", "[ # ok\n"),
        ),
        // Catches a cleared field that takes the comments of its line and the table of its neighbour.
        (
            "[files.\"a.png\"]\n# why\nformat = \"bc7\" # beside\nformt = \"bc1\"\n",
            |p| p.clear_file_value("a.png", "format"),
            "[files.\"a.png\"]\n# why\n# beside\nformt = \"bc1\"\n".into(),
        ),
        (
            "# above\npreset = \"cs-quality\" # beside\ntargt = \"cs\"\n",
            |p| p.set_preset(None),
            "# above\n# beside\ntargt = \"cs\"\n".into(),
        ),
    ];
    for (text, edit, want) in cases {
        let (_d, mut doc) = doc_with(text);
        edit(&mut doc);
        assert_eq!(doc.text(), want, "from\n{text}");
        // Read back from text, as Undo, Redo and a reopened file do.
        doc.restore(text);
        assert_eq!(doc.text(), text);
        doc.restore(&want);
        assert_eq!(doc.text(), want);
    }
}

/// Note PV: an edit of one face goes to the others field by field and code by code, and never to a face with text that
/// can't be used. Catches a list copied whole, and a write into such a face.
#[test]
fn a_face_copy_moves_single_changes_and_spares_unusable_text() {
    let own = "[files.\"nx.png\"]\nallow = [\"DIM-SMALL\"] # own\n";
    let bad = "[files.\"py.png\"]\nmips.levels = 2\nallow = [\"NOPE\"] # mine\n";
    let (_d, mut doc) = doc_with(&format!(
        "[files.\"px.png\"]\nallow = [\"DIM-NPOT\"]\nmips.levels = 3\n{own}{bad}"
    ));
    let before = doc.entry_fields("px.png");
    doc.set_allow("px.png", &[Code::FmtBc5Normal].into_iter().collect());
    doc.clear_file_value("px.png", "mips.levels");
    doc.set_file_value("px.png", "format", &json!("bc7"));
    let faces = ["nx.png", "py.png"].map(String::from);
    doc.copy_entry_changes("px.png", &before, &faces);
    let text = doc.text();
    assert!(text.ends_with(bad), "{text}");
    assert_eq!(doc.file_value("nx.png", "format"), Some(json!("bc7")));
    let codes = doc.allow("nx.png");
    assert_eq!(codes, [Code::DimSmall, Code::FmtBc5Normal].into(), "{text}");
    assert!(text.contains("# own"), "{text}");
}

/// Spec C12, review C5: Save is bound to the hash of the text it loaded, so an edit that keeps the file's size and
/// mtime is refused; force still writes. Catches the stamp-only check.
#[test]
fn a_same_length_edit_with_restored_mtime_is_seen() {
    let (_d, mut doc) = doc_with(HAND_WRITTEN);
    doc.set_target(Target::Vanilla);
    let path = doc.path().to_path_buf();
    let stamp = engine::policy::SourceStamp::of(&path);
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    let theirs = HAND_WRITTEN.replace("cs-quality", "cs-compact");
    assert_eq!(theirs.len(), HAND_WRITTEN.len());
    std::fs::write(&path, &theirs).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    assert_eq!(
        engine::policy::SourceStamp::of(&path),
        stamp,
        "the edit keeps size and mtime"
    );
    assert_eq!(doc.save(false), Err(SaveError::ChangedOnDisk));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    doc.save(true).unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("target = \"vanilla\""), "{saved}");
}

/// Spec C12: a project file replaced between Save's check and its swap is kept. Catches the check, then
/// `write_atomic`.
#[test]
fn a_project_file_replaced_during_save_is_kept() {
    const DURING: &str = "preset = \"theirs\"\n";
    let (d, mut doc) = doc_with(HAND_WRITTEN);
    doc.set_target(Target::Vanilla);
    let path = doc.path().to_path_buf();
    let q = path.clone();
    let _hook = engine::publish::on_before_swap(&path, move || std::fs::write(&q, DURING).unwrap());
    assert_eq!(doc.save(false), Err(SaveError::ChangedOnDisk));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), DURING);
    assert_eq!(
        std::fs::read_dir(d.path()).unwrap().count(),
        1,
        "no temporary file is left"
    );
}

/// FS-C90: a project file another program holds unreadable is an I/O error that names the reason, not
/// `ChangedOnDisk`, so the External-change dialog never offers an Overwrite that would be refused again.
#[cfg(windows)]
#[test]
fn an_unreadable_project_file_is_an_io_error_not_a_change() {
    use std::os::windows::fs::OpenOptionsExt;
    let (_d, mut doc) = doc_with(HAND_WRITTEN);
    doc.set_target(Target::Vanilla);
    let path = doc.path().to_path_buf();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let saved = doc.save(false);
    let forced = doc.save(true);
    drop(lock);
    for result in [saved, forced] {
        match result {
            Err(SaveError::Io(text)) => assert!(text.contains("could not be read"), "{text}"),
            other => panic!("expected an I/O error, got {other:?}"),
        }
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), HAND_WRITTEN);
}

/// The I/O error a project save must give for a link at its file (FS-C90, FS-C99).
fn assert_link_error(result: Result<(), SaveError>) {
    let reason = engine::publish::NotWrittenReason::Link.to_string();
    match result {
        Err(SaveError::Io(text)) => assert!(text.contains(&reason), "{text}"),
        other => panic!("expected an I/O error with the link reason, got {other:?}"),
    }
}

/// FS-C99, FS-C90: a loaded `sdc.toml` replaced by a dangling junction is the user's link. Save says the file changed
/// (its stamp is gone), and Overwrite gives an I/O error with the link reason, so the External-change dialog cannot
/// loop. A junction needs no privilege, so this never skips (FS-C87). Catches Overwrite judging the link's missing
/// target instead of the entry.
#[cfg(windows)]
#[test]
fn a_project_file_replaced_by_a_dangling_junction_is_an_io_error_on_overwrite() {
    let (d, mut doc) = doc_with(HAND_WRITTEN);
    doc.set_target(Target::Vanilla);
    let (link, target) = (doc.path().to_path_buf(), d.path().join("gone"));
    std::fs::create_dir(&target).unwrap();
    std::fs::remove_file(&link).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&target)
        .output()
        .unwrap();
    assert!(made.status.success(), "mklink /J failed: {made:?}");
    std::fs::remove_dir(&target).unwrap();
    assert_eq!(doc.save(false), Err(SaveError::ChangedOnDisk));
    assert_link_error(doc.save(true));
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
}

/// FS-C99, FS-C90: a dangling file symlink at `sdc.toml` reads as no file, so the document opens empty. Save and
/// Overwrite both give an I/O error with the link reason, never `ChangedOnDisk`. Catches the dangling link observed as
/// absent, then refused as appeared during the export. Skips only on os error 1314 (FS-C52).
#[cfg(windows)]
#[test]
fn a_dangling_file_symlink_at_the_project_file_is_an_io_error() {
    let d = tempfile::tempdir().unwrap();
    let link = d.path().join("sdc.toml");
    if let Err(e) = std::os::windows::fs::symlink_file(d.path().join("gone.toml"), &link) {
        assert_eq!(e.raw_os_error(), Some(1314), "{e}");
        eprintln!("skipped: this account cannot create a symbolic link ({e})");
        return;
    }
    let mut doc = ProjectDoc::open(d.path());
    assert!(!doc.read_only(), "{:?}", doc.error());
    doc.set_target(Target::Vanilla);
    assert_link_error(doc.save(false));
    assert_link_error(doc.save(true));
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
}

#[test]
fn a_missing_file_is_created_on_save() {
    let d = tempfile::tempdir().unwrap();
    let mut doc = ProjectDoc::open(d.path());
    assert!(!doc.read_only());
    doc.set_file_value("a.png", "subtype", &json!("diffuse"));
    doc.save(false).unwrap();
    assert!(d.path().join("sdc.toml").exists());
}

#[test]
fn an_inline_files_table_is_edited_not_a_panic() {
    let (d, mut doc) = doc_with("files = { \"a.png\" = { format = \"bc7\" } }\n");
    doc.set_file_value("a.png", "alpha.policy", &json!("blend"));
    doc.set_file_value("b.png", "format", &json!("bc1"));
    assert_eq!(doc.file_value("a.png", "format"), Some(json!("bc7")));
    assert_eq!(
        doc.file_value("a.png", "alpha.policy"),
        Some(json!("blend"))
    );
    doc.save(false).unwrap();
    let cfg = ProjectDoc::open(d.path()).config().unwrap();
    assert_eq!(cfg.files["a.png"]["alpha"]["policy"], "blend");
    assert_eq!(cfg.files["b.png"]["format"], "bc1");
    doc.clear_file_value("a.png", "alpha.policy");
    doc.clear_file_value("a.png", "format");
    assert_eq!(doc.file_keys(), vec!["b.png".to_string()]);
    doc.remove_file_entry("b.png");
    assert!(doc.file_keys().is_empty());
    assert!(doc.config().unwrap().files.is_empty());
}

#[test]
fn an_inline_entry_under_a_files_table_is_edited() {
    let (_d, mut doc) = doc_with("[files]\n\"a.png\" = { format = \"bc7\" }\n");
    doc.set_file_value("a.png", "subtype", &json!("diffuse"));
    doc.set_file_value("c.png", "format", &json!("bc3"));
    let files = doc.config().unwrap().files;
    assert_eq!(files["a.png"]["format"], "bc7");
    assert_eq!(files["a.png"]["subtype"], "diffuse");
    assert_eq!(files["c.png"]["format"], "bc3");
    doc.clear_file_value("a.png", "format");
    doc.remove_file_entry("c.png");
    let files = doc.config().unwrap().files;
    assert_eq!(files["a.png"], json!({"subtype": "diffuse"}));
    assert!(!files.contains_key("c.png"));
}

#[test]
fn an_inline_sub_table_is_edited_in_place() {
    let (_d, mut doc) = doc_with("[files.\"a.png\"]\nalpha = { policy = \"cutout\" }\n");
    doc.set_file_value("a.png", "alpha.threshold", &json!(90));
    assert_eq!(doc.file_value("a.png", "alpha.threshold"), Some(json!(90)));
    assert_eq!(
        doc.config().unwrap().files["a.png"]["alpha"]["threshold"],
        90
    );
    doc.clear_file_value("a.png", "alpha.policy");
    assert_eq!(doc.file_value("a.png", "alpha.policy"), None);
    let alpha = &doc.config().unwrap().files["a.png"]["alpha"];
    assert_eq!(*alpha, json!({"threshold": 90}));
    doc.clear_file_value("a.png", "alpha.threshold");
    assert!(doc.file_keys().is_empty());
}

#[test]
fn a_hand_written_key_is_found_case_insensitively() {
    let (d, mut doc) = doc_with("[files.\"Landscape/Rock01_N.png\"]\nformat = \"bc7\"\n");
    assert_eq!(
        doc.file_value("landscape/rock01_n.png", "format"),
        Some(json!("bc7"))
    );
    doc.set_file_value("landscape/rock01_n.png", "subtype", &json!("normal"));
    doc.set_allow(
        "landscape/rock01_n.png",
        &[Code::FmtBc5Normal].into_iter().collect(),
    );
    assert_eq!(doc.file_keys(), vec!["Landscape/Rock01_N.png".to_string()]);
    assert_eq!(doc.allow("LANDSCAPE/rock01_n.png").len(), 1);
    doc.save(false).unwrap();
    let files = ProjectDoc::open(d.path()).config().unwrap().files;
    assert_eq!(files.len(), 1);
    assert_eq!(files["Landscape/Rock01_N.png"]["subtype"], "normal");
    doc.remove_file_entry("landscape/ROCK01_N.png");
    assert!(doc.file_keys().is_empty());
}

/// Final review M3: a GUI Also edit keeps an `[export]` key the user wrote, even one equal to the default (a pin, C4);
/// it prunes only default values it would add itself.
#[test]
fn an_explicit_default_valued_export_pin_survives_an_also_edit() {
    let k = engine::derive::recipe::LegacyParams::default().brightness;
    let (_d, mut doc) = doc_with(&format!(
        "[export]\nalso = [\"vanilla\"]\n\n[export.legacy]\nbrightness = {k:?}\n"
    ));
    doc.set_skip_also("textures/pbr/arm/steel", true);
    let t = doc.text();
    assert!(t.contains(&format!("brightness = {k:?}")), "{t}");
    assert!(t.contains("skip"), "{t}");
    assert!(
        !t.contains("ao_strength"),
        "a default the GUI would add is pruned: {t}"
    );
}

/// Trace #29: the engine matches a `[files]` key written without the extension, so the GUI finds it too.
#[test]
fn an_extension_less_hand_written_key_is_found_and_reused() {
    let (d, mut doc) = doc_with("[files.\"Landscape/Rock01_N\"]\nformat = \"bc7\"\n");
    assert_eq!(
        doc.file_value("landscape/rock01_n.png", "format"),
        Some(json!("bc7"))
    );
    doc.set_file_value("landscape/rock01_n.png", "subtype", &json!("normal"));
    assert_eq!(doc.file_keys(), vec!["Landscape/Rock01_N".to_string()]);
    doc.clear_file_value("landscape/rock01_n.png", "format");
    assert_eq!(doc.file_value("landscape/rock01_n.png", "format"), None);
    doc.save(false).unwrap();
    let files = ProjectDoc::open(d.path()).config().unwrap().files;
    assert_eq!(files.len(), 1, "no twin table");
    doc.remove_file_entry("landscape/rock01_n.png");
    assert!(doc.file_keys().is_empty());
}

/// Another program lets `sdc-project.toml` be written but not replaced. Catches a save of a rename that has written the new
/// names to `sdc.toml` when it finds that out, with the settings still under the old ids.
#[cfg(windows)]
#[test]
fn a_rename_is_not_saved_by_half_beside_a_file_that_cannot_be_replaced() {
    use std::os::windows::fs::OpenOptionsExt;
    const READ_WRITE: u32 = 3;
    let d = tempfile::tempdir().unwrap();
    let mut m = flat_fixture(d.path(), &["x.png"], "");
    let step = |m: &mut AppModel, name: &str, shader| {
        m.edit_docs("rename", None, true, |p, s| {
            p.set_read_as("x.png", Some(name));
            s.set_shader("x", Some(shader));
        });
        idle(m);
    };
    step(&mut m, "y.png", engine::shader::Shader::Default.into());
    m.save().unwrap();
    step(&mut m, "z.png", engine::shader::Shader::Pbr.into());
    let files = ["sdc.toml", "sdc-project.toml"].map(|f| d.path().join(f));
    let on_disk = || {
        files
            .each_ref()
            .map(|f| std::fs::read_to_string(f).unwrap())
    };
    let before = on_disk();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(READ_WRITE)
        .open(&files[1])
        .unwrap();
    assert!(m.save().is_err());
    assert_eq!(on_disk(), before);
    drop(held);
    m.dialog = None;
    m.save().unwrap();
    assert!(on_disk()[0].contains("z.png"));
}

/// `files` is one inline table. Catches a redone duplicate whose entry goes to the table's end, behind a type recorded
/// while it was undone, so that a saved project reads as unsaved.
#[test]
fn a_redone_duplicate_stays_clean_in_an_inline_files_table() {
    use sdc_gui::model::sets::DropChoice;
    let d = tempfile::tempdir().unwrap();
    let toml = "files = { \"iron.png\" = { subtype = \"diffuse\" }, \"iron_n.png\" = { subtype = \"normal\" }, \"gold.png\" = { subtype = \"diffuse\" } }\n";
    let files = ["iron.png", "iron_n.png", "gold.png"];
    let mut m = flat_fixture(d.path(), &files, toml);
    m.save().unwrap();
    support::accept_drop(&mut m, "iron_n.png", "gold", DropChoice::Duplicate).unwrap();
    m.save().unwrap();
    idle(&mut m);
    let text = |m: &AppModel| m.project.as_ref().unwrap().text();
    let copy = "\"gold_n.png\" = ";
    assert!(text(&m).contains(copy) && !m.unsaved(), "{}", text(&m));
    m.undo();
    idle(&mut m);
    assert!(!text(&m).contains(copy), "{}", text(&m));
    support::flat_png(d.path(), "zinc_n.png", [128, 128, 255]);
    m.reload_changed();
    idle(&mut m);
    assert!(text(&m).contains("\"zinc_n.png\" = "), "{}", text(&m));
    m.redo();
    idle(&mut m);
    assert!(text(&m).contains(copy), "{}", text(&m));
    assert!(!m.unsaved(), "{}", text(&m));
}

/// Another program holds `sdc.toml` while the window comes back. Catches a read that failed and counts as done, so that
/// the project stays read-only until **Reload**.
#[cfg(windows)]
#[test]
fn a_project_file_held_for_a_moment_is_read_at_the_next_focus() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let mut m = flat_fixture(d.path(), &["a.png"], "# mine\n");
    let path = d.path().join("sdc.toml");
    let new = "# by hand, and longer\n";
    std::fs::write(&path, new).unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    m.check_sources();
    idle(&mut m);
    assert!(m.project.as_ref().unwrap().read_only(), "premise");
    drop(held);
    m.check_sources();
    idle(&mut m);
    let doc = m.project.as_ref().unwrap();
    assert!(!doc.read_only(), "{:?}", doc.error());
    // The recorder puts the type of `a.png` behind it.
    assert!(doc.text().starts_with(new), "{}", doc.text());
}

/// Note RH3: an entry before the duplicate's changes while the duplicate is undone. Catches a redone entry that goes to the
/// end of the inline table in the saved text, or into a comment that reads like the changed entry, so that a saved project
/// reads as unsaved.
#[test]
fn a_redone_duplicate_keeps_its_place_when_an_earlier_entry_changed() {
    use sdc_gui::model::sets::DropChoice;
    let zinc = "\"zinc_n.png\" = { resize = \"half\" }";
    let three = "\"iron.png\" = { subtype = \"diffuse\" }, \"iron_n.png\" = { subtype = \"normal\" }, \"gold.png\" = { subtype = \"diffuse\" }";
    let cases = [
        format!("files = {{ {zinc}, {three} }}\n"),
        format!("files = {{ {three}, {zinc} }}\n"),
        format!("# {zinc}\nfiles = {{ {three}, {zinc} }}\n"),
    ];
    let mut failed = vec![];
    for toml in cases {
        let d = tempfile::tempdir().unwrap();
        let files = ["iron.png", "iron_n.png", "gold.png"];
        let mut m = flat_fixture(d.path(), &files, &toml);
        m.save().unwrap();
        support::accept_drop(&mut m, "iron_n.png", "gold", DropChoice::Duplicate).unwrap();
        m.save().unwrap();
        idle(&mut m);
        let text = |m: &AppModel| m.project.as_ref().unwrap().text();
        let copy = "\"gold_n.png\" = ";
        assert!(text(&m).contains(copy) && !m.unsaved(), "{}", text(&m));
        m.undo();
        idle(&mut m);
        // One file changes its entry, one gets a new entry behind the copy's place.
        for name in ["zinc_n.png", "tin_n.png"] {
            support::flat_png(d.path(), name, [128, 128, 255]);
        }
        m.reload_changed();
        idle(&mut m);
        let tin = "\"tin_n.png\" = ";
        assert!(text(&m).contains(tin), "premise: {}", text(&m));
        m.redo();
        idle(&mut m);
        let redone = text(&m);
        let at = |k: &str| redone.find(k).unwrap_or_else(|| panic!("{k}: {redone}"));
        if at(copy) > at(tin) || m.unsaved() {
            failed.push(redone);
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// **Reset all settings** over entries whose sub-tables stand after all the entries, with a commented type beside a dotted
/// key. Catches a reading of the whole file for each entry, and a walk of the whole document for each.
#[test]
fn a_reset_of_interleaved_tables_reads_the_file_no_more_often() {
    let counts = |n: usize| {
        let d = tempfile::tempdir().unwrap();
        let names: Vec<String> = (0..n).map(|i| format!("t{i}.png")).collect();
        let entries = names.iter().map(|f| {
            format!("# above {f}\n[files.\"{f}\"]\nsubtype = \"diffuse\" # by hand\nencoder.effort = \"fast\"\n\n")
        });
        let subs = names
            .iter()
            .map(|f| format!("# the mips of {f}\n[files.\"{f}\".mips]\nlevels = 1 # one\n\n"));
        let text: String = entries.chain(subs).collect();
        let files: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut m = flat_fixture(d.path(), &files, &text);
        let before = (config_parses(), place_visits());
        m.reset_all_settings(&names);
        let parses = config_parses() - before.0;
        let visits = place_visits() - before.1;
        let left = m.project.as_ref().unwrap().text();
        assert!(!left.contains("levels"), "{left}");
        assert_eq!(left.matches('#').count(), 4 * n, "{left}");
        (parses, visits)
    };
    let (few, many) = (counts(100), counts(200));
    assert_eq!(few.0, many.0, "parses: {few:?} {many:?}");
    assert!(many.1 <= 2 * few.1 + 10, "visits: {few:?} {many:?}");
}

/// **Reset all settings** clears the settings one by one where an unusable one stays. Catches the places of the comments
/// built again for each listed or dotted `mips` setting.
#[test]
fn a_reset_beside_unusable_text_walks_the_document_no_more_often() {
    let reads = |n: usize| {
        let d = tempfile::tempdir().unwrap();
        let names: Vec<String> = (0..n).map(|i| format!("t{i}.png")).collect();
        let entry = |f: &String| {
            format!("[files.\"{f}\"]\nformat = \"bc9\"\nmips.levels = 2 # chosen by hand\n\n")
        };
        let text: String = names.iter().map(entry).collect();
        let files: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut m = flat_fixture(d.path(), &files, &text);
        let before = (config_parses(), place_visits());
        m.reset_all_settings(&names);
        let reads = (config_parses() - before.0, place_visits() - before.1);
        let left = m.project.as_ref().unwrap().text();
        assert!(!left.contains("levels"), "{left}");
        assert_eq!(left.matches("bc9").count(), n, "{left}");
        assert_eq!(left.matches('#').count(), n, "{left}");
        reads
    };
    let (few, many) = (reads(100), reads(200));
    eprintln!("READS {few:?} {many:?}");
    assert_eq!(few.0, many.0, "parses");
    assert!(many.1 <= 2 * few.1 + 10, "{few:?} {many:?}");
}

/// A Save keeps the file's line ends, and the hash it records is that of what it wrote: the next Save sees no change.
#[test]
fn a_save_keeps_windows_line_ends() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("sdc.toml");
    std::fs::write(
        &path,
        "target = \"cs\"\r\n\r\n[files.\"a\"]\r\nsubtype = \"normal\"\r\n",
    )
    .unwrap();
    let mut doc = ProjectDoc::open(d.path());
    doc.set_target(Target::Vanilla);
    doc.save(false).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "target = \"vanilla\"\r\n\r\n[files.\"a\"]\r\nsubtype = \"normal\"\r\n"
    );
    doc.set_target(Target::Cs);
    assert_eq!(doc.save(false), Ok(()));
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("\r\n").count(), text.matches('\n').count());
}

/// Where there was no file, or an empty one, the text is written as it is.
#[test]
fn a_save_of_a_new_or_empty_file_ends_its_last_line() {
    for existing in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("sdc.toml");
        if existing {
            std::fs::write(&path, "").unwrap();
        }
        let mut doc = ProjectDoc::open(d.path());
        doc.set_target(Target::Vanilla);
        doc.save(false).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "target = \"vanilla\"\n",
            "{existing}"
        );
    }
}

/// Note SE2: a mixed file gets the line end that most of its lines have.
#[test]
fn a_save_gives_a_mixed_file_the_line_end_of_most_lines() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("sdc.toml");
    std::fs::write(&path, "# a\r\n# b\ntarget = \"cs\"\r\n").unwrap();
    let mut doc = ProjectDoc::open(d.path());
    doc.set_target(Target::Vanilla);
    doc.save(false).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "# a\r\n# b\r\ntarget = \"vanilla\"\r\n"
    );
}
