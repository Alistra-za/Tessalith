use crate::support;
use sdc_gui::sets_doc::{HashTable, SetsDoc};
use serde_json::json;

fn doc(text: Option<&str>) -> (tempfile::TempDir, SetsDoc) {
    let d = tempfile::tempdir().unwrap();
    if let Some(t) = text {
        std::fs::write(d.path().join("sdc-project.toml"), t).unwrap();
    }
    let s = SetsDoc::open(d.path());
    (d, s)
}

#[test]
fn a_missing_file_is_an_empty_clean_document() {
    let (_d, s) = doc(None);
    assert!(!s.is_dirty() && !s.read_only());
    assert!(s.entries().is_empty());
    assert_eq!(s.json_name(), None);
}

#[test]
fn entries_read_back_with_their_settings_flattened() {
    let (_d, s) = doc(Some(
        "[project]\njson_name = \"pack\"\norder = [\"b/two\", \"a/one\"]\n\n[defaults]\nspecular_level = 0.04\n\n\
         [[sets]]\nid = \"a/one\"\ncreated = true\nadd = [\"x/y.png\"]\nborrow = { slot6 = \"b/two\" }\n\
         parallax = true\nglint.screen_space_scale = 1.5\nemissive_color = [255, 128, 0]\n",
    ));
    assert_eq!(s.json_name().as_deref(), Some("pack"));
    assert_eq!(s.order(), vec!["b/two".to_string(), "a/one".into()]);
    let e = &s.entries()[0];
    assert_eq!(e.id, "a/one");
    assert!(e.created);
    assert_eq!(e.add, vec!["x/y.png".to_string()]);
    assert_eq!(e.borrow.get(&6).map(String::as_str), Some("b/two"));
    assert_eq!(e.settings["parallax"], json!(true));
    assert_eq!(e.settings["glint.screen_space_scale"], json!(1.5));
    assert_eq!(e.settings["emissive_color"], json!([255, 128, 0]));
    assert!(!e.settings.contains_key("id") && !e.settings.contains_key("add"));
}

#[test]
fn edits_preserve_comments_and_round_trip() {
    let (d, mut s) = doc(Some(
        "# my notes\n[[sets]]\nid = \"a/one\" # keep me\nparallax = true\n",
    ));
    s.set_value("a/one", "displacement_scale", Some(json!(0.4)));
    s.set_value("a/one", "glint.screen_space_scale", Some(json!(1.5)));
    s.set_value("b/two", "hair", Some(json!(true))); // creates an entry
    s.set_value("a/one", "parallax", None); // removes the key
    s.add_member("a/one", "x/y.png");
    s.set_borrow("a/one", 6, Some("b/two"));
    s.set_json_name(Some("pack"));
    assert!(s.is_dirty());
    s.save(false).unwrap();
    let text = std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap();
    assert!(
        text.contains("# my notes") && text.contains("# keep me"),
        "{text}"
    );
    let again = SetsDoc::open(d.path());
    let a = again
        .entries()
        .iter()
        .find(|&e| e.id == "a/one")
        .cloned()
        .unwrap();
    assert_eq!(a.settings["displacement_scale"], json!(0.4));
    assert_eq!(a.settings["glint.screen_space_scale"], json!(1.5));
    assert!(!a.settings.contains_key("parallax"));
    assert_eq!(a.add, vec!["x/y.png".to_string()]);
    assert_eq!(a.borrow.get(&6).map(String::as_str), Some("b/two"));
    assert!(again.entries().iter().any(|e| e.id == "b/two"));
}

#[test]
fn create_rename_delete_and_order() {
    let (_d, mut s) = doc(None);
    s.create_set("mine/one");
    s.create_set("mine/two");
    s.rename_set("mine/one", "mine/uno");
    assert!(s
        .entries()
        .iter()
        .any(|e| e.id == "mine/uno" && e.created && e.renamed_from.is_none()));
    s.set_order(&["mine/two".to_string(), "mine/uno".into()]);
    assert_eq!(s.order(), vec!["mine/two".to_string(), "mine/uno".into()]);
    s.delete_set("mine/two", &[]);
    assert!(!s.entries().iter().any(|e| e.id == "mine/two"));
    assert_eq!(
        s.order(),
        vec!["mine/uno".to_string()],
        "a deleted set leaves the order list"
    );
    // Renaming an automatic set (no entry yet) records where it came from.
    s.rename_set("landscape/rock01", "landscape/boulder");
    let b = s
        .entries()
        .iter()
        .find(|&e| e.id == "landscape/boulder")
        .cloned()
        .unwrap();
    assert_eq!(b.renamed_from.as_deref(), Some("landscape/rock01"));
    assert!(!b.created);
}

/// Note JN2 (B2-1): one slot's borrowers of one lender follow it to `to`, a locked slot too; `to` drops its own
/// borrow of that slot; other slots, other lenders and the lock stay.
#[test]
fn retarget_slot_borrows_moves_one_slot_and_never_makes_a_self_borrow() {
    let (_d, mut s) = doc(Some(
        "[[sets]]\nid = \"a/one\"\nborrow = { slot2 = \"l/end\", slot6 = \"l/end\" }\nlock = [\"slot2\"]\n\n\
         [[sets]]\nid = \"b/two\"\nborrow = { slot2 = \"L/End\" }\n\n\
         [[sets]]\nid = \"c/three\"\nborrow = { slot2 = \"x/other\" }\n",
    ));
    s.retarget_slot_borrows("l/end", 2, "b/two");
    let b = |s: &SetsDoc, id: &str, n: u8| {
        s.entries()
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.borrow.get(&n).cloned())
    };
    assert_eq!(b(&s, "a/one", 2).as_deref(), Some("b/two"));
    assert_eq!(b(&s, "a/one", 6).as_deref(), Some("l/end"));
    assert_eq!(b(&s, "b/two", 2), None);
    assert_eq!(b(&s, "c/three", 2).as_deref(), Some("x/other"));
    assert!(s
        .entries()
        .iter()
        .any(|e| e.id == "a/one" && e.lock.contains(&2)));
}

/// Note JN2 (t2): set ids fold case (Note BF), so a target named in another case than its entry still drops that
/// entry's own line (no self-borrow); the other entry gets the target as given.
#[test]
fn retarget_slot_borrows_matches_the_target_in_any_case() {
    let (_d, mut s) = doc(Some(
        "[[sets]]\nid = \"a/one\"\nborrow = { slot2 = \"l/end\" }\n\n\
         [[sets]]\nid = \"b/two\"\nborrow = { slot2 = \"l/end\" }\n",
    ));
    s.retarget_slot_borrows("l/end", 2, "B/Two");
    let b = |id: &str| {
        s.entries()
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.borrow.get(&2).cloned())
    };
    assert_eq!(b("b/two"), None, "no self-borrow");
    assert_eq!(b("a/one").as_deref(), Some("B/Two"));
}

#[test]
fn a_bad_file_is_read_only_and_never_written() {
    let (d, mut s) = doc(Some("[[sets]\nid = "));
    assert!(s.read_only());
    assert!(s.error().unwrap().contains("sdc-project.toml"));
    s.set_value("a", "hair", Some(json!(true)));
    assert!(!s.is_dirty());
    assert!(s.save(false).is_err());
    assert_eq!(
        std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap(),
        "[[sets]\nid = "
    );
}

#[test]
fn text_and_restore_round_trip_and_mark_dirty() {
    let (_d, mut s) = doc(Some("[[sets]]\nid = \"a/one\"\n"));
    let before = s.text();
    s.set_value("a/one", "hair", Some(json!(true)));
    let after = s.text();
    s.restore(&before);
    assert_eq!(s.text(), before);
    // Note FB3: the text last loaded or saved is the clean state, however it is reached.
    assert!(!s.is_dirty(), "an undo back to the saved text is clean");
    s.restore(&after);
    assert!(s.is_dirty(), "a redo away from it is an unsaved change");
    assert_eq!(s.entries()[0].settings["hair"], json!(true));
}

#[test]
fn an_outside_change_blocks_a_plain_save() {
    let (d, mut s) = doc(Some("[[sets]]\nid = \"a/one\"\n"));
    s.set_value("a/one", "hair", Some(json!(true)));
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(d.path().join("sdc-project.toml"), "# changed elsewhere\n").unwrap();
    assert!(s.changed_on_disk());
    assert_eq!(
        s.save(false),
        Err(sdc_gui::project::SaveError::ChangedOnDisk)
    );
    s.save(true).unwrap();
}

#[test]
fn the_model_opens_saves_and_reports_both_files() {
    use sdc_gui::model::{Dialog, DocKind};
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    let root = m.root.clone().unwrap();
    assert!(!m.is_dirty());
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_value("landscape/rock01", "hair", Some(json!(true)));
    assert!(m.is_dirty());
    m.save().unwrap();
    assert!(root.join("sdc-project.toml").exists());
    // An outside change to sdc-project.toml names that file.
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_value("landscape/rock01", "hair", Some(json!(false)));
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(root.join("sdc-project.toml"), "# elsewhere\n").unwrap();
    assert!(m.save().is_err());
    assert_eq!(m.dialog, Some(Dialog::ExternalChange(DocKind::Project)));
}

#[test]
fn a_clean_sets_doc_is_never_written_or_checked() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened_unchosen(d.path());
    let root = m.root.clone().unwrap();
    m.project
        .as_mut()
        .unwrap()
        .set_target(engine::config::Target::Cs);
    assert!(m.is_dirty());
    m.save().unwrap();
    assert!(
        !root.join("sdc-project.toml").exists(),
        "a clean sets doc creates no file"
    );
    // A file that appears outside the GUI while the doc is clean is not a conflict.
    std::fs::write(root.join("sdc-project.toml"), "# elsewhere\n").unwrap();
    m.project
        .as_mut()
        .unwrap()
        .set_target(engine::config::Target::Cs);
    m.save().unwrap();
    assert!(m.dialog.is_none(), "{:?}", m.dialog);
}

#[test]
fn a_bad_sdc_project_toml_keeps_sdc_toml_working() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    let root = m.root.clone().unwrap();
    std::fs::write(root.join("sdc-project.toml"), "[[sets]\nid = ").unwrap();
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let banner = m.banner.clone().unwrap();
    assert!(banner.contains("sdc-project.toml"), "{banner}");
    // (c) set edits are a no-op
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_value("a", "hair", Some(json!(true)));
    assert!(m.sets_doc.as_ref().unwrap().read_only() && !m.sets_doc.as_ref().unwrap().is_dirty());
    // (b) sdc.toml edits still apply and save
    m.project
        .as_mut()
        .unwrap()
        .set_target(engine::config::Target::Cs);
    assert!(m.is_dirty());
    m.save().unwrap();
    assert!(root.join("sdc.toml").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("sdc-project.toml")).unwrap(),
        "[[sets]\nid = "
    );
    // (d) Reload with the file still bad keeps the banner
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.banner.clone().unwrap().contains("sdc-project.toml"));
    // Fixed: the banner clears.
    std::fs::write(root.join("sdc-project.toml"), "").unwrap();
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.banner.is_none(), "{:?}", m.banner);
}

/// Windows refuses to replace a file with the read-only flag: the save fails, says how to fix it, leaves the file
/// as it was and leaves no temporary file.
#[cfg(windows)]
#[test]
fn a_non_conflict_save_error_names_the_file() {
    use sdc_gui::model::Dialog;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    let root = m.root.clone().unwrap();
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_value("a", "hair", Some(json!(true)));
    m.save().unwrap();
    // A read-only file cannot be replaced (Windows), so the write fails.
    let file = root.join("sdc-project.toml");
    let mut perm = std::fs::metadata(&file).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&file, perm.clone()).unwrap();
    let original = std::fs::read(&file).unwrap();
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_value("a", "hair", Some(json!(false)));
    let saved = m.save();
    #[allow(
        clippy::permissions_set_readonly_false,
        reason = "the test restores write access to its own temp-dir file straight after the refused save, before the asserts, so a failed assert does not leave it read-only"
    )]
    perm.set_readonly(false);
    std::fs::set_permissions(&file, perm).unwrap();
    assert!(saved.is_err());
    // Note FC10 (item 27): a Problems row with `Clear read-only flag`, not a dialog.
    assert_eq!(m.dialog, None::<Dialog>);
    assert_eq!(
        m.status_line, "sdc-project.toml is read-only: not saved",
        "the refusal names the file"
    );
    assert_eq!(
        std::fs::read(&file).unwrap(),
        original,
        "the file is unchanged"
    );
    let tmp: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".sdc-") && n.ends_with(".tmp"))
        .collect();
    assert!(tmp.is_empty(), "{tmp:?}");
}

#[test]
fn a_hand_written_defaults_table_is_ignored_and_left_untouched() {
    let (d, mut s) = doc(Some(
        "[defaults]\nspecular_level = 0.09\nparallax = true\n\n[[sets]]\nid = \"a/one\"\n",
    ));
    assert!(!s.read_only() && s.error().is_none());
    let e = &s.entries()[0];
    assert!(
        e.settings.is_empty(),
        "no default leaks into a set: {:?}",
        e.settings
    );
    s.set_value("a/one", "hair", Some(json!(true)));
    s.save(false).unwrap();
    let text = std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap();
    assert!(
        text.contains("[defaults]\nspecular_level = 0.09\nparallax = true\n"),
        "{text}"
    );
}

#[test]
fn shader_is_reserved_not_a_json_setting() {
    use engine::shader::Shader;
    let d = tempfile::tempdir().unwrap();
    let mut s = sdc_gui::sets_doc::SetsDoc::open(d.path());
    s.set_shader("landscape/leaf", Some(Shader::Hair.into()));
    let e = s
        .entries()
        .iter()
        .find(|&e| e.id == "landscape/leaf")
        .cloned()
        .unwrap();
    assert_eq!(e.shader, Some(Shader::Hair.into()));
    assert!(!e.settings.contains_key("shader"), "{:?}", e.settings);
    assert!(s.text().contains("shader = \"hair\""), "{}", s.text());
    s.set_shader("landscape/leaf", None);
    assert!(!s.text().contains("shader"), "{}", s.text());
}

// Final review M1: clearing a shader of a set with no table changes nothing.
#[test]
fn clearing_the_shader_of_a_set_without_a_table_is_a_no_op() {
    let (_d, mut s) = doc(None);
    let before = s.text();
    s.set_shader("landscape/leaf", None);
    assert_eq!(s.text(), before);
    assert!(!s.is_dirty());
}

#[test]
fn set_shader_is_a_no_op_while_read_only() {
    use engine::shader::Shader;
    let (d, mut s) = doc(Some("[[sets]\nid = "));
    assert!(s.read_only());
    let before = s.text();
    s.set_shader("landscape/leaf", Some(Shader::Hair.into()));
    s.set_shader("landscape/leaf", None);
    assert_eq!(s.text(), before);
    assert!(!s.is_dirty());
    assert_eq!(
        std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap(),
        "[[sets]\nid = "
    );
}

#[test]
fn an_unknown_shader_id_survives_reading_and_a_save() {
    let (d, mut s) = doc(Some(
        "[[sets]]\nid = \"landscape/leaf\"\nshader = \"toon\"\n",
    ));
    assert!(!s.read_only());
    let e = s.entries().iter().next().cloned().unwrap();
    assert_eq!(serde_json::to_value(&e.shader).unwrap(), "toon");
    assert!(!e.settings.contains_key("shader"), "{:?}", e.settings);
    s.set_value("landscape/leaf", "hair", Some(json!(true)));
    s.save(false).unwrap();
    let text = std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap();
    assert!(text.contains("shader = \"toon\""), "{text}");
    assert!(text.contains("hair = true"), "{text}");
}

#[test]
fn an_unknown_shader_holds_export_after_the_target_is_known() {
    let d = tempfile::tempdir().unwrap();
    let project = "# keep\n[[sets]]\nid='textures/a/wall'\nshader = 'toon' # mine\n";
    let root = crate::command_check::small(d.path(), "target='vanilla'", project);
    let m = crate::export_mode::window(&root);
    let reason = m.export_hold().unwrap();
    assert!(
        reason.contains("toon") && reason.contains("vanilla"),
        "{reason}"
    );
    assert_eq!(m.plan_exit_code, Some(2));
    assert_eq!(
        std::fs::read_to_string(root.join("sdc-project.toml")).unwrap(),
        project
    );
}

/// AG100: a file moved back into the set that removed it lifts the remove (an `add` beside it would leave it out).
#[test]
fn moving_a_file_back_lifts_its_own_remove() {
    let (_d, mut s) = doc(None);
    s.add_remove_line("a/wall", "a/wall_n.png");
    assert_eq!(s.entries()[0].remove, vec!["a/wall_n.png".to_string()]);
    s.add_member("a/wall", "a/wall_n.png");
    let e = &s.entries()[0];
    assert!(e.remove.is_empty() && e.add.is_empty(), "{e:?}");
}

/// Trace-debug 2026-10-16 #37: an `add` key without the extension names the file as the engine reads it
/// (`path_key_matches`), so removing that file drops the key instead of refusing or writing a `remove`.
#[test]
fn removing_a_file_moved_in_by_extensionless_key_drops_the_add() {
    let (_d, mut s) = doc(Some(
        "[[sets]]\nid = \"a/new\"\ncreated = true\nadd = [\"a/wall\"]\n",
    ));
    s.remove_member("a/new", "a/wall.png");
    let e = &s.entries()[0];
    assert!(e.add.is_empty() && e.remove.is_empty(), "{e:?}");

    let d = tempfile::tempdir().unwrap();
    let root = support::mod_folder(d.path());
    std::fs::write(
        root.join("sdc-project.toml"),
        "[[sets]]\nid = \"landscape/new\"\ncreated = true\nadd = [\"landscape/odd\"]\n",
    )
    .unwrap();
    let mut m = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..Default::default()
        },
        None,
        support::session(),
    );
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.remove_member("landscape/new", "landscape/odd.png")
        .unwrap();
    let e = m.sets_doc.as_ref().unwrap().entries();
    let e = e.iter().find(|e| e.id == "landscape/new").unwrap();
    assert!(e.add.is_empty() && e.remove.is_empty(), "{e:?}");
}

/// Review M4 (#37, Note BR4): an extension-less `add` key that also names a sibling (`foo` for `foo.png` and
/// `foo.tga`) is not dropped when one of them is removed; the removed file gets its own `remove`, so the sibling
/// stays in the set.
#[test]
fn removing_one_of_two_same_stem_files_keeps_the_shared_add_key() {
    let (d, mut s) = doc(Some(
        "[[sets]]\nid = \"a/new\"\ncreated = true\nadd = [\"a/foo\"]\n",
    ));
    std::fs::create_dir_all(d.path().join("a")).unwrap();
    for f in ["a/foo.png", "a/foo.tga"] {
        std::fs::write(d.path().join(f), b"x").unwrap();
    }
    s.remove_member("a/new", "a/foo.tga");
    let e = &s.entries()[0];
    assert_eq!(e.add, ["a/foo"], "{e:?}");
    // Note HF1: the engine applies the no-set edit after the moves, so only this file leaves.
    assert_eq!(s.no_set(), ["a/foo.tga"]);
}

/// Trace #30 (AG100 gap): a hand-written extension-less `remove` key that also names a sibling cannot be lifted
/// outright. It becomes an exact `remove` for the sibling, so the moved file is back and the sibling stays out.
#[test]
fn moving_a_file_back_splits_a_shared_extensionless_remove() {
    let (d, mut s) = doc(Some(
        "[[sets]]\nid = \"a/new\"\ncreated = true\nremove = [\"a/f\"]\n",
    ));
    std::fs::create_dir_all(d.path().join("a")).unwrap();
    for f in ["a/f.png", "a/f.tga"] {
        std::fs::write(d.path().join(f), b"x").unwrap();
    }
    s.add_member("a/new", "a/f.png");
    let e = &s.entries()[0];
    assert_eq!(e.remove, ["a/f.tga"], "{e:?}");
    assert!(e.add.is_empty(), "{e:?}");
}

/// Fix D2 I1: a folder `a/f/` beside `a/f.png` is no same-stem sibling, so the shared key still goes.
#[test]
fn a_folder_with_the_same_stem_is_no_sibling_when_moving_back() {
    let (d, mut s) = doc(Some(
        "[[sets]]\nid = \"a/new\"\ncreated = true\nremove = [\"a/f\"]\n",
    ));
    std::fs::create_dir_all(d.path().join("a/f")).unwrap();
    for f in ["a/f.png", "a/f.tga"] {
        std::fs::write(d.path().join(f), b"x").unwrap();
    }
    s.add_member("a/new", "a/f.png");
    let e = &s.entries()[0];
    assert_eq!(e.remove, ["a/f.tga"], "{e:?}");
}

/// Fix D2 M1: the expanded `remove` holds image siblings only, sorted, each once.
#[test]
fn the_split_remove_is_sorted_image_only_and_has_no_duplicates() {
    let (d, mut s) = doc(Some(
        "[[sets]]\nid = \"a/new\"\ncreated = true\nremove = [\"a/f\", \"a/f.tga\"]\n",
    ));
    std::fs::create_dir_all(d.path().join("a")).unwrap();
    for f in ["a/f.png", "a/f.tga", "a/f.bmp", "a/f.txt", "a/f.json"] {
        std::fs::write(d.path().join(f), b"x").unwrap();
    }
    s.add_member("a/new", "a/f.png");
    let e = &s.entries()[0];
    assert_eq!(e.remove, ["a/f.bmp", "a/f.tga"], "{e:?}");
}

/// Fix D2 M3: an equal `set_shader` write on a sets document is no edit.
#[test]
fn an_equal_shader_write_leaves_the_sets_document_clean() {
    let (_d, mut s) = doc(None);
    s.set_shader("a/one", Some(engine::shader::Shader::Default.into()));
    assert!(s.is_dirty());
    s.save(false).unwrap();
    s.set_shader("a/one", Some(engine::shader::Shader::Default.into()));
    assert!(!s.is_dirty(), "an equal write");
    s.set_shader("a/one", None);
    assert!(s.is_dirty(), "a change still dirties");
}

/// Note NW9: an equal `set_shader` keeps the line as written, trailing comment included, and the dirty flag.
#[test]
fn an_equal_shader_write_keeps_the_text_byte_identical() {
    let (_d, mut s) = doc(Some("[[sets]]\nid = \"a/one\"\nshader = \"pbr\" # keep\n"));
    let before = s.text();
    s.set_shader("a/one", Some(engine::shader::Shader::Pbr.into()));
    assert_eq!(s.text(), before);
    assert!(!s.is_dirty());
    s.set_shader("a/one", Some(engine::shader::Shader::Parallax.into()));
    assert!(s.text().contains("shader = \"parallax\""), "{}", s.text());
    assert!(s.is_dirty(), "a different shader still writes");
}

/// Final review I1: a `.dds` beside `a/f.png` is a same-stem sibling too (discovery admits DDS inputs).
#[test]
fn a_dds_beside_the_moved_file_stays_removed() {
    let (d, mut s) = doc(Some(
        "[[sets]]\nid = \"a/new\"\ncreated = true\nremove = [\"a/f\"]\n",
    ));
    std::fs::create_dir_all(d.path().join("a")).unwrap();
    for f in ["a/f.png", "a/f.dds"] {
        std::fs::write(d.path().join(f), b"x").unwrap();
    }
    s.add_member("a/new", "a/f.png");
    let e = &s.entries()[0];
    assert_eq!(e.remove, ["a/f.dds"], "{e:?}");
}

/// The same pair through `names_only`: removing the png from another set keeps the shared `add` key for the dds.
#[test]
fn a_shared_add_key_is_kept_when_a_dds_sibling_exists() {
    let (d, mut s) = doc(Some(
        "[[sets]]\nid = \"a/new\"\ncreated = true\nadd = [\"a/foo\"]\n",
    ));
    std::fs::create_dir_all(d.path().join("a")).unwrap();
    for f in ["a/foo.png", "a/foo.dds"] {
        std::fs::write(d.path().join(f), b"x").unwrap();
    }
    s.remove_member("a/new", "a/foo.png");
    let e = &s.entries()[0];
    assert_eq!(e.add, ["a/foo"], "{e:?}");
    assert_eq!(s.no_set(), ["a/foo.png"]);
}

/// Final review M7: an undo or redo back to the saved text is clean even though the JSON hash is put back after the
/// restore (which touches the document).
#[test]
fn restore_keeping_json_sha_back_to_the_saved_text_is_clean() {
    let (_d, mut s) = doc(Some("[[sets]]\nid = \"a/one\"\n"));
    s.set_shader("a/one", Some(engine::shader::Shader::Parallax.into()));
    let step = s.text();
    s.save(false).unwrap();
    s.set_last_json_sha256("aa").unwrap();
    s.save(false).unwrap();
    assert!(!s.is_dirty());
    s.set_shader("a/one", Some(engine::shader::Shader::Pbr.into()));
    assert!(s.is_dirty());
    // The step before the export has no hash; the live one is kept, which gives the saved text again.
    s.restore_keeping_json_sha(&step);
    assert_eq!(s.last_json_sha256().as_deref(), Some("aa"));
    assert!(!s.is_dirty(), "the text equals the saved text");
    // Redo to the edited text is dirty again.
    s.set_shader("a/one", Some(engine::shader::Shader::Pbr.into()));
    assert!(s.is_dirty());
}

/// Undo over a folder picked and an export made since puts both back in the order they were saved in.
#[test]
fn a_kept_folder_goes_back_before_the_kept_records() {
    let (_d, mut s) = doc(Some("[project]\njson_name = \"one\"\n"));
    let step = s.text();
    s.set_export_folder(std::path::Path::new("C:/out"));
    s.set_last_json_sha256("aa").unwrap();
    s.save(false).unwrap();
    s.restore_keeping_json_sha(&step);
    assert!(!s.is_dirty(), "{}", s.text());
}

fn map(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    v.as_object().unwrap().clone()
}

/// XPMF: the `[sets.xpmf]` block keeps every key (unknown ones too); editing and saving round-trips it.
#[test]
fn xpmf_block_round_trips() {
    let (d, mut s) = doc(Some(
        "[[sets]]\nid = \"a/one\"\nparallax = true\n[sets.xpmf]\nname = \"snow\"\neditorIds = [\"*snow*\"]\n\
         shelterFade = 40\nfalloffScale = 0.5\npbr = true\ncomment = \"mine\"\n\n\
         [[sets]]\nid = \"b/two\"\n",
    ));
    let want = map(
        json!({"name": "snow", "editorIds": ["*snow*"], "shelterFade": 40,
        "falloffScale": 0.5, "pbr": true, "comment": "mine"}),
    );
    let e = s.entries();
    assert_eq!(e[0].xpmf.as_ref(), Some(&want));
    assert_eq!(e[1].xpmf, None, "no block, no value");
    assert!(
        !e[0]
            .settings
            .keys()
            .any(|k| k.contains("xpmf") || k == "name"),
        "the block is not a JSON setting"
    );
    assert_eq!(e[0].settings["parallax"], json!(true));
    drop(e);
    let mut edited = want.clone();
    edited.insert("shelterFade".into(), json!(64.5));
    edited.insert("waterFade".into(), json!(true));
    s.set_xpmf("a/one", Some(edited.clone()));
    assert!(s.is_dirty());
    assert_eq!(s.entries()[0].xpmf.as_ref(), Some(&edited));
    s.set_xpmf("a/one", Some(edited.clone()));
    s.save(false).unwrap();
    s.set_xpmf("a/one", Some(edited.clone()));
    assert!(!s.is_dirty(), "an equal write is no edit");
    let back = SetsDoc::open(d.path());
    assert_eq!(back.entries()[0].xpmf.as_ref(), Some(&edited));
    assert_eq!(back.entries()[0].xpmf.as_ref().unwrap()["comment"], "mine");
    assert_eq!(back.entries()[0].settings["parallax"], json!(true));
}

/// XPMF: `None` removes the block; a block that is present but empty is kept as `Some(empty)`.
#[test]
fn xpmf_block_none_removes_it() {
    let (_d, mut s) = doc(Some("[[sets]]\nid = \"a/one\"\n[sets.xpmf]\n"));
    assert_eq!(s.entries()[0].xpmf, Some(serde_json::Map::new()));
    s.set_xpmf("a/one", Some(serde_json::Map::new()));
    assert!(!s.is_dirty(), "the empty block is already there");
    s.set_xpmf("a/one", None);
    assert!(s.is_dirty());
    assert_eq!(s.entries()[0].xpmf, None);
    assert!(!s.text().contains("xpmf"));
    s.save(false).unwrap();
    s.set_xpmf("a/one", None);
    s.set_xpmf("zz/none", None);
    assert!(!s.is_dirty(), "removing an absent block is no edit");
    assert_eq!(s.entries().len(), 1, "and creates no set");
    s.set_xpmf("a/one", Some(serde_json::Map::new()));
    assert_eq!(s.entries()[0].xpmf, Some(serde_json::Map::new()));
}

/// XPMF: the hash record lives in `_sdc/generated.json` table `xpmf` (Note FC11); a read-only document takes it
/// there and is left as it was.
#[test]
fn xpmf_shas_live_in_sidecar() {
    use std::collections::{BTreeMap, BTreeSet};
    let shas = BTreeMap::from([(
        "SKSE/Plugins/XPMF/tessalith_a.json".to_string(),
        "00".to_string(),
    )]);
    let (d, mut s) = doc(Some("[[sets]]\nid = \"a/one\"\n"));
    s.record_table(HashTable::Xpmf, &shas, &BTreeSet::new())
        .unwrap();
    assert_eq!(s.xpmf_shas(), shas);
    let side: serde_json::Value =
        serde_json::from_slice(&std::fs::read(s.sidecar_path()).unwrap()).unwrap();
    assert_eq!(
        side["xpmf_sha256"]["SKSE/Plugins/XPMF/tessalith_a.json"],
        "00"
    );
    // Note FC11 (ruling R9): a writable document also carries the readable `[project]` copy.
    assert!(s.text().contains("xpmf_sha256") && s.text().contains("tessalith_a.json"));
    assert_eq!(
        SetsDoc::open(d.path()).xpmf_shas(),
        shas,
        "read back on open"
    );
    s.record_table(HashTable::Xpmf, &BTreeMap::new(), &BTreeSet::new())
        .unwrap();
    assert!(s.xpmf_shas().is_empty());
    assert!(
        !s.text().contains("xpmf_sha256"),
        "the empty table is removed"
    );

    let (b, mut r) = doc(Some("[[sets]\nbroken"));
    assert!(r.read_only());
    r.set_xpmf("a/one", Some(map(json!({"name": "x"}))));
    r.record_table(HashTable::Xpmf, &shas, &BTreeSet::new())
        .unwrap();
    assert!(!r.is_dirty() && r.entries().is_empty(), "no edit");
    assert_eq!(r.xpmf_shas(), shas);
    assert!(r.sidecar_path().is_file());
    let text = std::fs::read_to_string(b.path().join("sdc-project.toml")).unwrap();
    assert_eq!(text, "[[sets]\nbroken", "the broken file is not touched");
    assert_eq!(
        SetsDoc::open(b.path()).xpmf_shas(),
        shas,
        "the sidecar holds it"
    );
}

/// Advanced skin (final review M8): the `.csskin.json` hash record lives in the sidecar table `cs_skin_sha256` as XPMF's
/// does, reads back on open, survives undo, and a read-only document takes it there and is left as it was.
#[test]
fn cs_skin_shas_live_in_sidecar() {
    use std::collections::{BTreeMap, BTreeSet};
    let shas = BTreeMap::from([("textures/x/a.csskin.json".to_string(), "00".to_string())]);
    let (d, mut s) = doc(Some("[[sets]]\nid = \"a/one\"\n"));
    let before = s.text();
    s.record_table(HashTable::CsSkin, &shas, &BTreeSet::new())
        .unwrap();
    assert_eq!(s.cs_skin_shas(), shas);
    let side: serde_json::Value =
        serde_json::from_slice(&std::fs::read(s.sidecar_path()).unwrap()).unwrap();
    assert_eq!(side["cs_skin_sha256"]["textures/x/a.csskin.json"], "00");
    assert!(s.text().contains("cs_skin_sha256") && s.text().contains("a.csskin.json"));
    assert_eq!(
        SetsDoc::open(d.path()).cs_skin_shas(),
        shas,
        "read back on open"
    );
    // Undo of a later edit keeps the record: it describes the file on disk, which undo does not change.
    s.set_xpmf("a/one", Some(map(json!({"name": "x"}))));
    let edited = s.text();
    s.restore_keeping_json_sha(&before);
    assert_ne!(s.text(), edited, "the edit is undone");
    assert_eq!(s.cs_skin_shas(), shas, "kept across undo");
    assert!(s.text().contains("cs_skin_sha256"), "{}", s.text());
    s.record_table(HashTable::CsSkin, &BTreeMap::new(), &BTreeSet::new())
        .unwrap();
    assert!(s.cs_skin_shas().is_empty());
    assert!(
        !s.text().contains("cs_skin_sha256"),
        "the empty table is removed"
    );

    let (b, mut r) = doc(Some("[[sets]\nbroken"));
    assert!(r.read_only());
    r.record_table(HashTable::CsSkin, &shas, &BTreeSet::new())
        .unwrap();
    assert!(!r.is_dirty() && r.entries().is_empty(), "no edit");
    assert_eq!(r.cs_skin_shas(), shas);
    let text = std::fs::read_to_string(b.path().join("sdc-project.toml")).unwrap();
    assert_eq!(text, "[[sets]\nbroken", "the broken file is not touched");
    assert_eq!(
        SetsDoc::open(b.path()).cs_skin_shas(),
        shas,
        "the sidecar holds it"
    );
}

/// XPMF: a hand-edited block keeps its `#` comment lines and a member the GUI cannot convert (an array of tables)
/// when another key changes; keys absent from the wanted map are removed.
#[test]
fn set_xpmf_updates_the_block_key_by_key() {
    let (_d, mut s) = doc(Some(
        "[[sets]]\nid = \"a/one\"\n[sets.xpmf]\n# why snow\nname = \"snow\" # inline note\nshelterFade = 40\n\
         waterFade = true\n[[sets.xpmf.rows]]\nx = 1\n",
    ));
    assert_eq!(
        s.entries()[0].xpmf,
        Some(map(
            json!({"name": "snow", "shelterFade": 40, "waterFade": true})
        )),
        "the array of tables is not a value"
    );
    s.set_xpmf(
        "a/one",
        Some(map(json!({"name": "snow", "shelterFade": 50}))),
    );
    let t = s.text();
    assert!(
        t.contains("# why snow") && t.contains("# inline note"),
        "{t}"
    );
    assert!(t.contains("[[sets.xpmf.rows]]"), "{t}");
    assert!(!t.contains("waterFade"), "an absent key is removed: {t}");
    assert_eq!(
        s.entries()[0].xpmf,
        Some(map(json!({"name": "snow", "shelterFade": 50})))
    );
}

/// XPMF: a `null` member is not stored; a nested object is written as an inline table and reads back from both an
/// inline and a standard table.
#[test]
fn xpmf_null_is_dropped_and_nested_objects_round_trip() {
    let (d, mut s) = doc(Some("[[sets]]\nid = \"a/one\"\n"));
    let b = map(json!({"name": "n", "falloffBias": null, "extra": {"a": 1, "b": {"c": "x"}}}));
    s.set_xpmf("a/one", Some(b));
    let want = map(json!({"name": "n", "extra": {"a": 1, "b": {"c": "x"}}}));
    assert_eq!(s.entries()[0].xpmf.as_ref(), Some(&want));
    assert!(!s.text().contains("falloffBias"));
    s.save(false).unwrap();
    assert_eq!(
        SetsDoc::open(d.path()).entries()[0].xpmf.as_ref(),
        Some(&want)
    );
    let (_d2, s2) = doc(Some(
        "[[sets]]\nid = \"a/one\"\n[sets.xpmf]\nname = \"n\"\n[sets.xpmf.extra]\na = 1\n[sets.xpmf.extra.b]\nc = \"x\"\n",
    ));
    assert_eq!(s2.entries()[0].xpmf.as_ref(), Some(&want));
}

/// Taking something off a set that has no entry leaves the document as it is: no entry, no new revision.
#[test]
fn a_removal_from_a_set_without_an_entry_writes_nothing() {
    use sdc_gui::model::cs_pbr::Kind;
    type Removal = (&'static str, fn(&mut SetsDoc));
    let removals: [Removal; 14] = [
        ("set_value", |s| s.set_value("a/x", "match2", None)),
        ("set_shader", |s| s.set_shader("a/x", None)),
        ("set_output_name", |s| s.set_output_name("a/x", None)),
        ("set_borrow", |s| s.set_borrow("a/x", 1, None)),
        ("set_lock", |s| s.set_lock("a/x", 1, false)),
        ("set_no_fill", |s| s.set_no_fill("a/x", 1, false)),
        ("set_txst", |s| s.set_txst("a/x", None)),
        ("remove_share", |s| s.remove_share("a/x", "a/x_n.png")),
        ("set_cs_value", |s| {
            s.set_cs_value("a/x", Kind::Txst, "glint", None)
        }),
        ("set_cm_value", |s| s.set_cm_value("a/x", "export", None)),
        ("set_xpmf", |s| s.set_xpmf("a/x", None)),
        ("remove_cs_block", |s| s.remove_cs_block("a/x", Kind::Txst)),
        ("retain_skin", |s| s.retain_skin("a/x", |_| false)),
        ("drop_entry", |s| {
            s.drop_entry("a/x", "a/x_n.png");
        }),
    ];
    let mut wrote = vec![];
    for (name, remove) in removals {
        let (_d, mut s) = doc(None);
        let (text, rev) = (s.text(), s.rev());
        remove(&mut s);
        if s.text() != text || s.rev() != rev || s.is_dirty() {
            wrote.push(name);
        }
    }
    assert!(wrote.is_empty(), "{wrote:?}");
}

/// Note RS3: a value that only `[[…]]` tables or a list can stand for makes the file unusable, as broken TOML does: no edit
/// is taken, the message says how to write it, and a reload after the repair reads it. An empty list has nothing to lose.
#[test]
fn a_list_in_another_form_makes_the_document_read_only() {
    use sdc_gui::model::set_groups::GroupTarget;
    let sets = "write each entry as a [[sets]] table";
    let groups = "write each entry as a [[groups]] table";
    let sections = "write each entry as a [[pgp_sections]] table";
    for (theirs, why) in [
        ("sets = [{ id = \"a/x\" }, 5]\n", sets),
        ("sets = \"later\"\n", sets),
        ("[sets]\nid = \"a/x\" # mine\n", sets),
        ("groups = \"A\" # mine\n", groups),
        ("[groups]\nname = \"A\"\n", groups),
        ("pgp_sections = 5 # mine\n", sections),
        (
            "[project]\nno_set = \"a/b.png\"\n",
            "no_set = [\"a/b.png\"]",
        ),
        ("project = { order = 3 }\n", "order = [\"a/b\"]"),
    ] {
        let theirs = format!("# above\n{theirs}\n[[later]]\nid = 1\n");
        let (d, mut s) = doc(Some(&theirs));
        assert!(s.read_only(), "{theirs}");
        let error = s.error().unwrap().to_string();
        assert!(
            error.contains("sdc-project.toml") && error.contains(why),
            "{error}"
        );
        s.create_set("a/x");
        s.add_member("a/x", "a/in_none.png");
        s.add_section(&[("delete".to_string(), json!(true))].into());
        s.move_to_group(&["a/x".into()], &GroupTarget::New("N".into()));
        s.set_order(&["a/x".into()]);
        s.restore("[[sets]]\nid = \"a/y\"\n");
        assert!(!s.is_dirty(), "{theirs}");
        assert!(s.save(true).is_err(), "{theirs}");
        let file = d.path().join("sdc-project.toml");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);

        std::fs::write(&file, "[[sets]]\nid = \"a/x\"\n").unwrap();
        s.reload();
        assert!(!s.read_only(), "{:?}", s.error());
        assert_eq!(s.entries().len(), 1);
    }

    let empty = "sets = [] # no set\ngroups = [] # no group\npgp_sections = [] # no section\n[project]\norder = [7]\nno_set = []\n";
    let (_d, mut s) = doc(Some(empty));
    assert_eq!((s.error(), s.text().as_str()), (None, empty));
    s.create_set("a/x");
    s.move_to_group(&["a/x".into()], &GroupTarget::New("N".into()));
    s.add_section(&[("delete".to_string(), json!(true))].into());
    let counts = (s.entries().len(), s.groups().len(), s.sections().len());
    assert_eq!(counts, (1, 1, 1));
    for kept in ["# no set\n", "# no group\n", "# no section\n"] {
        assert_eq!(s.text().matches(kept).count(), 1, "{kept}{}", s.text());
    }
}

/// Undo or a crash's text never puts such a form into a document that is in use.
#[test]
fn a_restored_text_in_another_form_is_not_taken() {
    let (_d, mut s) = doc(Some("[[sets]]\nid = \"a/x\"\n"));
    let before = s.text();
    s.restore("sets = \"later\"\n");
    assert_eq!((s.text(), s.is_dirty()), (before, false));
}

/// Note RS3 in the window: with `sets` in another form neither a tick of a set nor a shader pick changes one of the two
/// files, the reason is on screen, and both work again after the repair.
#[test]
fn a_click_on_a_set_of_an_unusable_file_changes_neither_file() {
    use eframe::egui;
    use egui_kittest::{kittest::Queryable, Harness};
    use engine::shader::Shader;
    const ROCK: &str = "landscape/rock01";
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened_plain(d.path());
    m.save().unwrap();
    let root = m.root.clone().unwrap();
    let read = |root: &std::path::Path| {
        ["sdc.toml", "sdc-project.toml"].map(|f| std::fs::read_to_string(root.join(f)).unwrap())
    };
    std::fs::write(root.join("sdc-project.toml"), "sets = \"later\" # mine\n").unwrap();
    let before = read(&root);
    m.reload_documents();
    support::idle(&mut m);
    let views = sdc_gui::model::sets::set_views(&m);
    let key = views.iter().find(|v| v.id == ROCK).unwrap().key.clone();
    m.select_set(&key);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1600.0, 1400.0))
        .build_ui_state(sdc_gui::ui::draw, m);
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    // A tick, a pick, then Save.
    let click = |h: &mut Harness<'_, sdc_gui::model::AppModel>| {
        h.run();
        h.get_by_label("Multilayer (coat)").click();
        h.run();
        let combo = format!("Shader for {ROCK}");
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, &combo)
            .click();
        h.run();
        if let Some(glow) = h.query_by_label(Shader::Glow.label()) {
            glow.click();
        }
        h.run();
        support::idle(h.state_mut());
        h.state_mut().save().unwrap();
        h.run();
    };
    click(&mut h);
    assert_eq!(read(&root), before);
    let why = "write each entry as a [[sets]] table";
    assert!(h.query_all_by_label_contains(why).next().is_some());
    let reason = h.state().sets_read_only_reason().unwrap_or_default();
    assert!(reason.contains(why), "{reason}");
    let shown = h.query_all_by_label(&reason).count();
    h.get_by_role_and_label(
        egui::accesskit::Role::ComboBox,
        &format!("Shader for {ROCK}"),
    )
    .hover();
    h.run_steps(8);
    assert!(
        h.query_all_by_label(&reason).count() > shown,
        "the greyed shader list says why"
    );
    let repaired = format!("[[sets]]\nid = \"{ROCK}\"\nshader = \"pbr\" # mine\n");
    std::fs::write(root.join("sdc-project.toml"), &repaired).unwrap();
    h.state_mut().reload_documents();
    support::idle(h.state_mut());
    click(&mut h);
    let after = read(&root);
    assert!(
        after[1].contains("multilayer = true") && after[1].contains("shader = \"glow\""),
        "{}",
        after[1]
    );
}

/// A filled list of inline tables is one of the unusable forms (Note RS3).
#[test]
fn a_filled_inline_list_makes_the_document_read_only() {
    for name in ["sets", "groups", "pgp_sections"] {
        let (_d, s) = doc(Some(&format!("{name} = [{{ id = \"a/x\" }}]\n")));
        assert!(s.read_only(), "{name}");
    }
}

/// Note RS5: nothing is exported while `sdc-project.toml` can't be used, with an app-wide export folder that would take the
/// place of the project's own neither. The same click exports after the repair.
#[test]
fn an_export_waits_until_the_project_file_can_be_used() {
    use eframe::egui::{self, accesskit::Role};
    use egui_kittest::{kittest::Queryable, Harness};
    use engine::presets::AlsoTarget;
    use sdc_gui::model::AppModel;
    fn files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = vec![];
        for e in std::fs::read_dir(dir).unwrap().map(Result::unwrap) {
            match e.path().is_dir() {
                true => out.extend(files(&e.path())),
                false => out.push(e.path()),
            }
        }
        out.sort();
        out
    }
    let excluded = "[[groups]]\nname = \"A\"\nsets = [\"landscape/rock01\"]\nexcluded = true\n";
    let order = format!("{excluded}[project]\norder = 3\n");
    for (theirs, why) in [
        (order.as_str(), "write it as a list, like order ="),
        ("[[sets]\nbroken", "TOML parse error at line 1"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::pbr_opened_plain(d.path());
        m.save().unwrap();
        let root = m.root.clone().unwrap();
        drop(m);
        std::fs::write(root.join("sdc-project.toml"), theirs).unwrap();
        let settings = sdc_gui::settings::GuiSettings {
            export_folder: Some(d.path().join("app-wide")),
            ..Default::default()
        };
        let mut m = AppModel::new(settings, None, support::session());
        m.open_folder(root.clone());
        support::idle(&mut m);
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(1600.0, 1000.0))
            .build_ui_state(sdc_gui::ui::draw, m);
        // The header's button, then Review's when that opens.
        let export = |h: &mut Harness<'_, AppModel>| {
            h.run();
            let label = support::header_export_label(h);
            h.get_by_role_and_label(Role::Button, &label).click();
            h.run();
            if h.state().review.is_some() {
                h.state_mut().export_from_review();
            }
            support::idle_long(h.state_mut());
            h.run();
        };
        let before = files(d.path());
        export(&mut h);
        assert_eq!(files(d.path()), before, "{theirs}");
        let blocks = sdc_gui::model::pbr_export::export_blocks(h.state());
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        assert!(blocks[0].text.contains(why), "{blocks:?}");
        let review = h.query_all_by_label(&blocks[0].text).count();
        assert_eq!(review, 1, "Review shows the reason");

        // One set alone (its menu, or Export selected), then the Also folders.
        let m = h.state_mut();
        m.close_review();
        let sets = sdc_gui::model::sets::set_views(m);
        let keys = sets.iter().map(|v| v.key.clone()).collect();
        m.export_sets(keys, "Export set".into());
        m.export_from_review();
        support::idle_long(m);
        assert_eq!(files(d.path()), before, "a set: {theirs}");
        m.close_review();
        m.set_also_tick(AlsoTarget::Vanilla, true);
        support::idle_long(m);
        assert!(m.also_runs(), "premise: {}", m.status_line);
        support::export_through(m);
        support::idle_long(m);
        assert_eq!(files(d.path()), before, "Also: {theirs}");
        m.close_review();
        m.set_also_tick(AlsoTarget::Vanilla, false);
        support::idle_long(m);

        let own = d.path().join("own");
        let good = format!(
            "{excluded}[project]\nexport_folder = '{}'\norder = []\n",
            own.display()
        );
        std::fs::write(root.join("sdc-project.toml"), good).unwrap();
        h.run();
        h.get_by_role_and_label(Role::Button, "Reload").click();
        h.run();
        support::idle_long(h.state_mut());
        export(&mut h);
        let written: Vec<String> = files(&own)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(written.iter().any(|f| f == "leaf.dds"), "{written:?}");
        assert!(
            !written.iter().any(|f| f.starts_with("rock01")),
            "{written:?}"
        );
        assert!(!d.path().join("app-wide").exists());
    }
}

/// A list of what Tessalith wrote, and a table of its file hashes, whose value isn't one: no automatic write replaces it.
#[test]
fn a_record_in_another_form_is_never_replaced() {
    let one = [("a.png".to_string(), "normal".to_string())].into();
    let theirs = "[project]\nauto_pbr = 3 # mine\nauto_normal = \"later\"\nauto_data = { a = 1 }\ncs_pbr_sha256 = 7 # mine\n";
    let (d, mut s) = doc(Some(theirs));
    s.set_auto_pbr(&["a.png".into()]);
    s.set_auto_pbr(&[]);
    s.set_auto_normal(&one);
    s.set_auto_normal(&Default::default());
    s.set_auto_data(&["a.png".into()]);
    s.set_auto_data(&[]);
    s.record_table(HashTable::CsPbr, &one, &Default::default())
        .unwrap();
    assert_eq!((s.text().as_str(), s.is_dirty()), (theirs, false));
    // The hash itself is in `_sdc/generated.json`, and an open doesn't bring it into the text either.
    let s = SetsDoc::open(d.path());
    assert_eq!(s.cs_pbr_shas(), one);
    assert_eq!(s.text(), theirs);
}

/// One entry of such a list or table that can't be read stays beside the ones Tessalith writes.
#[test]
fn an_entry_of_a_record_that_cannot_be_read_stays() {
    let (_d, mut s) = doc(Some(
        "[project]\nauto_pbr = [\"a.png\", 7]\nauto_normal = { \"a.png\" = \"normal\", \"b.png\" = 3 }\nauto_data = [\n  7, # odd\n  \"a.png\", # a\n]\ncs_pbr_sha256 = { \"a.json\" = \"1\", \"b.json\" = 3 }\n",
    ));
    assert_eq!(s.auto_normal().len(), 1, "an entry without a word is none");
    s.set_auto_pbr(&["a.png".into(), "c.png".into()]);
    s.set_auto_normal(&[("c.png".to_string(), "normal".to_string())].into());
    s.set_auto_data(&[]);
    s.record_table(HashTable::CsPbr, &Default::default(), &Default::default())
        .unwrap();
    assert_eq!(
        s.text(),
        "[project]\nauto_pbr = [\"a.png\", 7, \"c.png\"]\nauto_normal = { \"c.png\" = \"normal\", \"b.png\" = 3 }\nauto_data = [\n  7, # odd\n   # a\n]\ncs_pbr_sha256 = { \"b.json\" = 3 }\n"
    );
}

/// A value of `[project]` that goes leaves the comments above, beside and in it where it stood.
#[test]
fn a_value_that_goes_from_the_project_table_leaves_its_comments() {
    let value = "# above\nauto_pbr = [ # in\n  \"a.png\", # a\n] # beside\n";
    let kept = "# above\n# in\n# a\n# beside\n";
    for (before, after) in [
        ("[project]\n", "json_name = \"x\" # name\n"),
        ("[project]\n", "\n# next table\n[[groups]]\nname = \"A\"\n"),
        ("[project] # head\njson_name = \"x\" # name\n", ""),
        ("[project]\n", ""),
        ("[[groups]]\nname = \"A\"\n[project]\n", "# the end"),
        (
            "[project]\n",
            "\n[project.auto_skin]\n\"b.png\" = \"\" # b\n",
        ),
    ] {
        let (d, mut s) = doc(Some(&format!("{before}{value}{after}")));
        s.set_auto_pbr(&[]);
        assert_eq!(s.text(), format!("{before}{kept}{after}"));
        s.save(false).unwrap();
        assert_eq!(SetsDoc::open(d.path()).text(), s.text());
    }
    // Without a header of its own, as a table of its own, and between braces.
    for (text, want) in [
        (
            "# above\nproject.auto_pbr = [\"a.png\"] # beside\n[[groups]]\nname = \"A\"\n",
            "# above\n# beside\n[[groups]]\nname = \"A\"\n",
        ),
        (
            "project = { json_name = \"x\", auto_pbr = [\"a.png\"] } # mine\n",
            "project = { json_name = \"x\"} # mine\n",
        ),
    ] {
        let (_d, mut s) = doc(Some(text));
        s.set_auto_pbr(&[]);
        assert_eq!(s.text(), want);
    }
    let (_d, mut s) = doc(Some(
        "[project]\njson_name = \"x\"\n\n# above\n[project.auto_normal] # head\n\"a.png\" = \"normal\" # a\n",
    ));
    s.set_auto_normal(&Default::default());
    let text = s.text();
    for note in ["# above\n", "# head\n", "# a\n"] {
        assert_eq!(text.matches(note).count(), 1, "{text}");
    }
    assert!(!text.contains("auto_normal"), "{text}");
    // The other edits that take a value out.
    type Edit = (&'static str, fn(&mut SetsDoc));
    let edits: [Edit; 4] = [
        ("json_name = \"x\"", |s| s.set_json_name(None)),
        ("target_mod = \"x\"", |s| s.set_target_mod(None)),
        ("export_without_review = true", |s| {
            s.set_export_without_review(false)
        }),
        ("no_set = [\"a.png\"]", |s| s.set_no_set("a.png", false)),
    ];
    for (line, edit) in edits {
        let (_d, mut s) = doc(Some(&format!("[project]\n# above\n{line} # beside\n")));
        edit(&mut s);
        assert_eq!(s.text(), "[project]\n# above\n# beside\n", "{line}");
    }
}

/// Auto takes the last entry out of the table of what shader picks wrote.
#[test]
fn auto_leaves_the_comments_of_the_last_record() {
    use engine::shader::Shader;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("m")).unwrap();
    support::flat_png(&root.join("m"), "rock.png", [120, 90, 90]);
    std::fs::write(
        root.join("sdc.toml"),
        "[files.\"m/rock.png\"]\nsubtype = \"pbr_albedo\"\n",
    )
    .unwrap();
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    m.set_shader("m/rock", Some(Shader::Glow.into()));
    support::idle(&mut m);
    m.save().unwrap();
    let file = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("auto_type = { "), "premise: {text}");
    let noted = text.replace("auto_type = { ", "# why\nauto_type = { # in\n  ");
    std::fs::write(&file, &noted).unwrap();
    m.reload_documents();
    support::idle(&mut m);
    m.set_shader("m/rock", None);
    support::idle(&mut m);
    m.save().unwrap();
    let now = std::fs::read_to_string(&file).unwrap();
    assert!(!now.contains("auto_type"), "{now}");
    assert!(now.contains("# why\n# in\n"), "{now}");
    m.undo();
    support::idle(&mut m);
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), noted, "one Undo");
}

/// Note BM16: a glint edit of the PGPatcher settings reaches a material object that follows the texture set, and no other.
#[test]
fn a_glint_edit_reaches_the_material_object_that_follows() {
    use sdc_gui::model::cs_pbr::{Kind, Template};
    const ID: &str = "landscape/rock01";
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    let file = d.path().join("sdc-project.toml");
    let blocks = |glint: &str, more: &str| {
        format!(
            "[[sets]]\nid = \"{ID}\"\n[sets.cs_txst]\nedids = []\nglintParameters = {{ enabled = true }}\n\
             [sets.cs_mato]\nedids = []\n{glint}{more}"
        )
    };
    let open = |m: &mut sdc_gui::model::AppModel, text: &str| {
        std::fs::write(&file, text).unwrap();
        m.sets_doc = Some(SetsDoc::open(d.path()));
    };
    let glint = |m: &sdc_gui::model::AppModel, kind| {
        let b = m.cs_block(ID, kind).unwrap();
        b.values.get("glintParameters").cloned()
    };
    let same = "glintParameters = { enabled = true } # mine\n";
    open(&mut m, &blocks(same, ""));
    let steps = m.history.undo.len();
    m.set_json_from_control(
        ID,
        vec![("glint.screen_space_scale".into(), Some(json!(2.5)))],
    );
    let want = Some(json!({"enabled": true, "screenSpaceScale": 2.5}));
    assert_eq!(glint(&m, Kind::Txst), want);
    assert_eq!(glint(&m, Kind::Mato), want);
    assert!(m.sets_doc.as_ref().unwrap().text().contains("# mine"));
    assert_eq!(m.history.undo.len(), steps + 1);
    m.set_json_value(ID, "glint.screen_space_scale", None);
    m.set_json_value(ID, "glint_on", None);
    assert_eq!((glint(&m, Kind::Txst), glint(&m, Kind::Mato)), (None, None));
    while m.history.undo.len() > steps {
        m.undo();
    }
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), blocks(same, ""));

    // A template of the texture set writes the same value.
    let t = Template {
        name: "t".into(),
        kind: Kind::Txst,
        edids: vec![],
        values: map(json!({"glintParameters": {"enabled": true, "screenSpaceScale": 4.0}})),
    };
    let s = m.sets_doc.as_mut().unwrap();
    s.apply_cs_template(ID, &t);
    assert_eq!(
        glint(&m, Kind::Mato),
        Some(t.values["glintParameters"].clone())
    );

    // One with a value of its own, one the user took out of the sync, and one whose value can't be used.
    for (own, more) in [
        ("glintParameters = { enabled = false }\n", ""),
        (same, "unsynced = [\"glintParameters\"]\n"),
        ("glintParameters = { enabled = \"yes\" }\n", ""),
    ] {
        let text = blocks(own, more);
        open(&mut m, &text);
        m.set_json_value(ID, "glint.screen_space_scale", Some(json!(2.5)));
        m.sets_doc.as_mut().unwrap().apply_cs_template(ID, &t);
        let now = m.sets_doc.as_ref().unwrap().text();
        let mato = &text[text.find("[sets.cs_mato]").unwrap()..];
        assert!(now.ends_with(mato), "{now}");
    }

    // Neither block has a value that counts, but one of them holds text.
    let odd = "glintParameters = { enabled = \"yes\" }\n";
    let head = format!("[[sets]]\nid = \"{ID}\"\n[sets.cs_txst]\nedids = []\n");
    for (txst, mato) in [("", odd), (odd, "")] {
        let mato = format!("[sets.cs_mato]\nedids = []\n{mato}");
        open(&mut m, &format!("{head}{txst}{mato}"));
        m.set_json_value(ID, "glint.screen_space_scale", Some(json!(2.5)));
        let now = m.sets_doc.as_ref().unwrap().text();
        assert!(now.contains("2.5") && now.ends_with(&mato), "{now}");
    }
}

const ODD_GLINT: &str =
    "[sets.cs_txst]\nedids = []\nglintParameters = 7 # odd\n# scale\nroughnessScale = 0.5 # half\n";

/// Catches a template that drops what Tessalith doesn't know of `glintParameters`, or the comments there, in the block it
/// is applied to and in the material object that follows it.
#[test]
fn a_template_keeps_the_unknown_glint_members_and_comments() {
    use sdc_gui::model::cs_pbr::{Kind, Template};
    let template = |values| Template {
        name: "t".into(),
        kind: Kind::Txst,
        edids: vec![],
        values: map(values),
    };
    let glint = json!({"glintParameters": {"enabled": true, "screenSpaceScale": 4.0}});
    let inline = |g: &str| {
        let txst = format!("[sets.cs_txst]\nedids = []\n# above\nglintParameters = {g} # mine\n");
        let mato = txst.replace("cs_txst", "cs_mato").replace("mine", "theirs");
        format!("[[sets]]\nid = \"a/x\"\n{txst}{mato}")
    };
    let tables = |g: &str| {
        let t = |k: &str| format!("[sets.{k}]\nedids = []\n[sets.{k}.glintParameters]\n{g}");
        format!("[[sets]]\nid = \"a/x\"\n{}{}", t("cs_txst"), t("cs_mato"))
    };
    let named = |s: String| {
        let at = s.find("[sets.cs_mato]").unwrap();
        s.replace("template = \"t\"\n", "").len() < s.len() && s.find("template").unwrap() < at
    };
    for (before, after, values) in [
        (
            inline("{ enabled = true, logMicrofacetDensity = 9.0, future = 7 }"),
            inline("{ enabled = true, future = 7 , screenSpaceScale = 4.0 }"),
            glint.clone(),
        ),
        (
            inline("{ enabled = true, future = 7 }"),
            inline("{ future = 7 }"),
            json!({"specularLevel": 0.5}),
        ),
        (
            tables("# on\nenabled = false # why\n# later\nfuture = 7 # x\n"),
            tables("# on\nenabled = true # why\n# later\nfuture = 7 # x\nscreenSpaceScale = 4.0\n"),
            glint.clone(),
        ),
        (
            tables("# snow\nlogMicrofacetDensity = 9.0 # note\nfuture = 7\n"),
            tables("# snow\n# note\nfuture = 7\nenabled = true\nscreenSpaceScale = 4.0\n"),
            glint.clone(),
        ),
        (
            inline("{ enabled = true }"),
            inline("X").replace("glintParameters = X ", ""),
            json!({"specularLevel": 0.5}),
        ),
        (
            inline("{ enabled = true }")
                .replace("glintParameters = ", "glintParameters.enabled = ")
                .replace("{ enabled = true }", "true"),
            inline("X").replace("glintParameters = X ", ""),
            json!({"specularLevel": 0.5}),
        ),
        (
            format!("[[sets]]\nid = \"a/x\"\n{ODD_GLINT}[sets.cs_mato]\nedids = []\n"),
            format!("[[sets]]\nid = \"a/x\"\n{ODD_GLINT}[sets.cs_mato]\nedids = []\n")
                .replace("= 7", "= { enabled = true, screenSpaceScale = 4.0 }")
                .replace("# scale\nroughnessScale = 0.5 #", "# scale\n#"),
            glint.clone(),
        ),
    ] {
        let (_d, mut s) = doc(Some(&before));
        s.apply_cs_template("a/x", &template(values));
        let now = s.text();
        assert!(named(now.clone()), "{now}");
        let rest = |t: &str| {
            t.lines()
                .filter(|l| !l.starts_with("template") && !l.starts_with("specularLevel"))
                .map(|l| format!("{l}\n"))
                .collect::<String>()
        };
        assert_eq!(rest(&now), after);
    }
}

/// Catches a top-level list that is taken out of a table named `""` instead.
#[test]
fn a_table_without_a_name_keeps_what_it_holds() {
    let theirs = "\"\" = { sets = [\"keep\"], groups = [\"keep\"], pgp_sections = [\"keep\"] }\n";
    let (_d, mut s) = doc(Some(&format!(
        "{theirs}sets = []\ngroups = []\npgp_sections = []\n"
    )));
    s.create_set("a/x");
    s.move_to_group(
        &["a/x".into()],
        &sdc_gui::model::set_groups::GroupTarget::New("G".into()),
    );
    s.add_section(&[("smooth_angle".to_string(), json!(60.0))].into());
    let now = s.text();
    assert!(now.contains(theirs.trim_end()), "{now}");
    assert_eq!(s.entries().len(), 1, "{now}");
    assert_eq!((s.groups().len(), s.sections().len()), (1, 1), "{now}");
    let file = s.path().parent().unwrap().to_path_buf();
    s.save(false).unwrap();
    assert!(!SetsDoc::open(&file).read_only());
}

/// PX16 reads `slot02` as slot 2, so what clears or moves slot 2 finds that spelling too.
#[test]
fn a_zero_padded_slot_name_is_written_as_the_slot_it_reads_as() {
    let text = "[[sets]]\nid = \"a\"\nlock = [\"slot02\"]\nno_fill = [\"slot02\"]\nborrow = { slot02 = \"b\" }\n";
    let (_d, mut s) = doc(Some(text));
    s.set_lock("a", 2, false);
    s.set_no_fill("a", 2, false);
    s.retarget_slot_borrows("b", 2, "c");
    let e = s.entries()[0].clone();
    assert!(e.lock.is_empty() && e.no_fill.is_empty(), "{}", s.text());
    assert_eq!(
        e.borrow.get(&2).map(String::as_str),
        Some("c"),
        "{}",
        s.text()
    );
    s.set_borrow("a", 2, None);
    assert!(s.entries()[0].borrow.is_empty(), "{}", s.text());
}

/// PX16 reads a quoted dotted key as the setting, so Reset and an edit write that key, not only a `glint` table.
#[test]
fn a_quoted_dotted_key_is_reset_and_edited() {
    const KEY: &str = "glint.screen_space_scale";
    let text = "[[sets]]\nid = \"a\"\nglint.density_randomization = 2\n\"glint.screen_space_scale\" = 5 # mine\n";
    let (_d, mut s) = doc(Some(text));
    s.set_value("a", KEY, Some(json!(7)));
    assert_eq!(s.entries()[0].settings[KEY], json!(7), "{}", s.text());
    assert!(
        s.text().contains("\"glint.screen_space_scale\" = 7 # mine"),
        "{}",
        s.text()
    );
    s.set_value("a", KEY, None);
    let settings = s.entries()[0].settings.clone();
    assert!(!settings.contains_key(KEY), "{}", s.text());
    assert_eq!(settings["glint.density_randomization"], json!(2));
}

/// PX16 reads a quoted dotted key only for a PGPatcher setting: skin and CS block fields are read nested.
#[test]
fn a_quoted_key_no_reader_takes_is_left_alone() {
    use sdc_gui::model::cs_pbr::Kind;
    let text = "[[sets]]\nid = \"a\"\n\"skin.Roughness\" = 0.2\nskin.Roughness = 0.5\n\n\
                [sets.cs_txst]\n\"glintParameters.enabled\" = false # mine\nglintParameters = { enabled = false }\n";
    let (d, mut s) = doc(Some(text));
    s.set_value("a", "skin.Roughness", Some(json!(0.7)));
    s.set_cs_value(
        "a",
        Kind::Txst,
        "glintParameters.enabled",
        Some(json!(true)),
    );
    s.save(false).unwrap();
    let again = SetsDoc::open(d.path());
    let e = again.entries()[0].clone();
    assert_eq!(e.skin["Roughness"], json!(0.7), "{}", again.text());
    let glint = &e.cs_txst.unwrap().values["glintParameters"];
    assert_eq!(glint["enabled"], json!(true), "{}", again.text());
    for kept in [
        "\"skin.Roughness\" = 0.2",
        "\"glintParameters.enabled\" = false # mine",
    ] {
        assert!(again.text().contains(kept), "{}", again.text());
    }
}

/// A write of a setting replaces neither a hand-written table at its quoted key nor one at its nested name.
#[test]
fn a_write_replaces_no_table_under_either_spelling() {
    const KEY: &str = "glint.screen_space_scale";
    let quoted = "[[sets]]\nid = \"a\"\n\"glint.screen_space_scale\" = { old = 1 }\n";
    let (_d, s) = doc(Some(quoted));
    assert!(!s.path_open("a", KEY));
    let both = "[[sets]]\nid = \"a\"\n\"glint.screen_space_scale\" = 5\nglint.screen_space_scale = { old = 1 }\n";
    let (_d, mut s) = doc(Some(both));
    assert!(s.path_open("a", KEY));
    s.set_value("a", KEY, Some(json!(7)));
    assert!(
        s.text().contains("screen_space_scale = { old = 1 }"),
        "{}",
        s.text()
    );
    assert_eq!(s.entries()[0].settings[KEY], json!(7), "{}", s.text());
    s.set_value("a", KEY, None);
    assert!(
        s.text().contains("screen_space_scale = { old = 1 }"),
        "Reset: {}",
        s.text()
    );
}

/// A borrow or link line that can't be read is the user's: a rename and a borrow edit go by the last one that can.
#[test]
fn an_unreadable_slot_line_survives_a_rename_and_a_borrow_edit() {
    let line = "{ set = \"a/iron\", pack = \"rmaos\", path = \"p\" }";
    for (good, bad) in [("slot2", "slot02"), ("slot02", "slot2")] {
        for swap in [false, true] {
            let pair = |value: &str| {
                let (g, b) = (
                    format!("{good} = {value}"),
                    format!("{bad} = {{ draft = \"keep\" }}"),
                );
                if swap {
                    format!("{{ {b}, {g} }}")
                } else {
                    format!("{{ {g}, {b} }}")
                }
            };
            let text = format!(
                "[[sets]]\nid = \"x\"\nborrow = {}\nslot_links = {}\n",
                pair("\"a/iron\""),
                pair(line)
            );
            let (_d, mut s) = doc(Some(&text));
            s.rename_set("a/iron", "a/steel");
            let e = s.entries()[0].clone();
            assert_eq!(e.borrow[&2], "a/steel", "{}", s.text());
            assert!(
                format!("{:?}", e.slot_links[&2].source).contains("a/steel"),
                "{}",
                s.text()
            );
            s.set_borrow("x", 2, None);
            assert!(s.entries()[0].borrow.is_empty(), "{}", s.text());
            assert_eq!(
                s.text().matches("draft = \"keep\"").count(),
                2,
                "{}",
                s.text()
            );
            s.set_borrow("x", 2, Some("a/tin"));
            assert_eq!(s.entries()[0].borrow[&2], "a/tin", "{}", s.text());
            assert_eq!(
                s.text().matches("draft = \"keep\"").count(),
                2,
                "{}",
                s.text()
            );
        }
    }
}

/// The block takes a setting over and gives it back: a table the user wrote at the key is never written over.
#[test]
fn a_cs_block_round_trip_writes_over_no_table() {
    use sdc_gui::model::cs_pbr::Kind;
    const KEY: &str = "glint.screen_space_scale";
    const TABLE: &str = "glint.screen_space_scale = { calibration = 3 }";
    for quoted in ["\"glint.screen_space_scale\" = 5\n", ""] {
        let (d, mut s) = doc(Some(&format!("[[sets]]\nid = \"a\"\n{quoted}{TABLE}\n")));
        s.add_cs_block("a", Kind::Txst);
        assert!(s.text().contains("calibration = 3"), "{}", s.text());
        s.set_value("a", KEY, Some(json!(6)));
        assert!(s.text().contains("calibration = 3"), "{}", s.text());
        s.remove_cs_block("a", Kind::Txst);
        s.save(false).unwrap();
        let mut again = SetsDoc::open(d.path());
        assert!(again.text().contains("calibration = 3"), "{}", again.text());
        again.set_value("a", KEY, Some(json!(7)));
        assert!(again.text().contains("calibration = 3"), "{}", again.text());
        assert_eq!(
            again.entries()[0].settings[KEY],
            json!(7),
            "{}",
            again.text()
        );
    }
    // A table under both spellings: there is nowhere to write.
    let text = format!("[[sets]]\nid = \"a\"\n\"{KEY}\" = {{ old = 1 }}\n{TABLE}\n");
    let (_d, mut s) = doc(Some(&text));
    s.set_value("a", KEY, Some(json!(7)));
    assert!(!s.is_dirty(), "{}", s.text());
    assert_eq!(s.text(), text);
}

/// A rename changes the lender a slot link names and nothing else of the line.
#[test]
fn a_rename_keeps_the_rest_of_a_slot_link() {
    let line = "{ set = \"a/iron\", pack = \"rmaos\", path = \"p\", draft = \"own\" }";
    for (good, bad) in [("slot2", "slot02"), ("slot02", "slot2")] {
        let text = format!(
            "[[sets]]\nid = \"x\"\nslot_links = {{ {good} = {line}, {bad} = {{ draft = \"keep\" }} }}\n"
        );
        let (_d, mut s) = doc(Some(&text));
        s.rename_set("a/iron", "a/steel");
        let want = text.replace("a/iron", "a/steel");
        assert!(
            s.text().contains(want.lines().nth(2).unwrap()),
            "{}",
            s.text()
        );
    }
    let text =
        "[[sets]]\nid = \"x\"\n\n[sets.slot_links.slot3]\n# mine\nset = \"a/iron\" # lender\n\
                pack = 'rmaos'\npath = \"p\"\nnote = \"x\"\n";
    let (_d, mut s) = doc(Some(text));
    s.rename_set("a/iron", "a/steel");
    assert!(
        s.text().contains(&text.replace("a/iron", "a/steel")),
        "{}",
        s.text()
    );
}

/// `sdc-project.toml` keeps its Windows line ends through a Save, and the next one sees no change.
#[test]
fn a_save_keeps_windows_line_ends() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("sdc-project.toml");
    std::fs::write(&path, "# mine\r\n[project]\r\ntarget_mod = \"a\"\r\n").unwrap();
    let mut s = SetsDoc::open(d.path());
    for target in ["b", "c"] {
        s.set_target_mod(Some(std::path::Path::new(target)));
        assert_eq!(s.save(false), Ok(()), "{target}");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("# mine\r\n[project]\r\ntarget_mod = \"{target}\"\r\n")
        );
    }
}
