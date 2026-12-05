use engine::codes::Code;
use engine::config::Target;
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
    assert_eq!(cfg.target, Some(Target::Vanilla));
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

/// Note FM: a removed key makes the file read-only with the engine's fix in the error, and the file keeps its bytes.
#[test]
fn a_removed_key_opens_read_only_and_keeps_the_file() {
    let text = "[subtypes.rfaos]\nformat = \"bc7\"\n";
    let (d, mut doc) = doc_with(text);
    assert!(doc.read_only());
    let e = doc.error().unwrap();
    assert!(e.contains("rfaos") && e.contains("skin_rfaos"), "{e}");
    doc.set_target(Target::Cs);
    assert!(!doc.is_dirty());
    assert_eq!(doc.save(true), Err(SaveError::ReadOnly));
    assert_eq!(
        std::fs::read_to_string(d.path().join("sdc.toml")).unwrap(),
        text
    );
}

/// Ruling FR-a: a 1.x project the GUI wrote in bulk names every removed key at once, not one per reload.
#[test]
fn every_removed_key_of_a_1x_project_is_named_at_once() {
    let (_d, doc) = doc_with(
        "[files.\"a.png\"]\ndrop_top_mip = true\n[files.\"b.png\"]\ndrop_top_mip = true\nresize = \"pot-down\"\n",
    );
    assert!(doc.read_only());
    let e = doc.error().unwrap();
    for k in [
        "files.\"a.png\".drop_top_mip",
        "files.\"b.png\".drop_top_mip",
        "files.\"b.png\".resize",
    ] {
        assert!(e.contains(k), "{k}: {e}");
    }
}

/// Note FM16: a project-wide `[defaults]` fill makes the file read-only; the hint says to delete the line by hand.
#[test]
fn a_project_wide_fill_opens_read_only_with_the_hint() {
    let (_d, doc) = doc_with("[defaults.packing.fill]\nao = 10\n");
    assert!(doc.read_only());
    let e = doc.error().unwrap();
    assert!(
        e.contains("defaults.packing.fill") && e.contains("per set"),
        "{e}"
    );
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
