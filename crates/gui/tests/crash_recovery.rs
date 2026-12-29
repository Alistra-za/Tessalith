//! Note AR: a main-thread panic writes unsaved edits to `<file>.recovery` through the real hook; a worker's panic
//! does not; a save removes it (the next open restores it: `recovery.rs`, Note FB5).
//! One test: the panic hook and the snapshot are process-wide.
mod support;
use sdc_gui::crash_log;
use support::*;

fn panic_on(thread: &str) {
    let r = std::thread::Builder::new()
        .name(thread.into())
        .spawn(|| panic!("test panic"))
        .unwrap()
        .join();
    assert!(r.is_err());
}

#[test]
fn a_main_thread_panic_keeps_unsaved_edits_beside_the_untouched_original() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_target(engine::config::Target::Vanilla);
    m.save().unwrap();
    m.set_target(engine::config::Target::Cs);
    assert!(m.is_dirty());
    let path = m.project.as_ref().unwrap().path().to_path_buf();
    let text = m.project.as_ref().unwrap().text();
    let before = std::fs::read(&path).unwrap();
    let rec = crash_log::recovery_path(&path);

    let logs = tempfile::tempdir().unwrap();
    crash_log::install_in(Some(logs.path().to_path_buf()));
    crash_log::set_recovery(m.recovery_snapshot());

    panic_on("worker");
    assert!(
        !rec.exists(),
        "a caught worker panic writes no recovery file"
    );

    panic_on("main");
    assert_eq!(std::fs::read_to_string(&rec).unwrap(), text);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "the original is untouched"
    );
    assert!(
        std::fs::read_dir(logs.path()).unwrap().count() > 0,
        "crash log written"
    );

    // Note FB5: the file is no banner; the next open restores it (`tests/recovery.rs`).
    m.refresh_banner();
    assert!(!m.banner.as_deref().unwrap_or("").contains(".recovery"));

    m.save().unwrap();
    assert!(!rec.exists(), "a save removes the recovery file");

    // Note SH3: another window's recovery with the same text is not this process's.
    crash_log::write_recovery_one(&path, &text).unwrap();
    m.set_target(engine::config::Target::Vanilla);
    m.save().unwrap();
    assert_eq!(std::fs::read_to_string(&rec).unwrap(), text);
}

/// Trace-debug wave 2 #3: an automatic save (the export folder, a JSON hash record) of a document the user never
/// saved does not hold the recovered edits, so it keeps the unrestored `.recovery` file.
#[test]
fn an_automatic_save_keeps_an_unrestored_recovery_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let path = m.sets_doc.as_ref().unwrap().path().to_path_buf();
    // Written as the panic hook writes it (indexed, Note LY), so only the rule under test keeps it.
    let (rec, _) = crash_log::write_recovery_one(&path, "# edits from a crash\n").unwrap();
    assert!(!m.sets_doc.as_ref().unwrap().is_dirty());
    m.set_export_folder(d.path().join("elsewhere"));
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("elsewhere"),
        "the export folder was saved"
    );
    assert_eq!(
        std::fs::read_to_string(&rec).unwrap(),
        "# edits from a crash\n",
        "the recovery file is kept"
    );
}

/// `text` in `file`, a day old, and a crash's newer edits `edits` beside it.
fn crashed(file: &std::path::Path, text: &str, edits: &str) -> std::path::PathBuf {
    use std::time::{Duration, SystemTime};
    std::fs::write(file, text).unwrap();
    let f = std::fs::File::options().write(true).open(file).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(86_400))
        .unwrap();
    crash_log::write_recovery_one(file, edits).unwrap().0
}

fn unopened() -> sdc_gui::model::AppModel {
    sdc_gui::model::AppModel::new(Default::default(), None, session())
}

fn sets_text(m: &sdc_gui::model::AppModel) -> String {
    m.sets_doc.as_ref().unwrap().text()
}

/// Cancel of the first open takes the restored crash edits off Undo with the folder, and their toast goes. The recovery
/// file stays for the next open. Catches a toast whose Undo deletes the files of a folder that is no longer open.
#[test]
fn cancel_of_the_first_open_keeps_the_crash_edits_on_disk() {
    use sdc_gui::model::messages::ToastAction;
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let edits = "target = \"cs\"\n";
    let rec = crashed(&root.join("sdc.toml"), "target = \"vanilla\"\n", edits);
    let offers = |m: &sdc_gui::model::AppModel| {
        let mut toasts = m.messages.toasts().iter();
        toasts.any(|t| t.action == Some(ToastAction::UndoCrashRestore))
    };
    let mut m = unopened();
    m.open_folder(root.clone());
    assert!(m.can_cancel_open() && m.can_undo() && offers(&m), "premise");
    m.cancel_open();
    assert!(m.root.is_none(), "premise");
    assert!(!m.can_undo() && !m.can_redo() && !offers(&m));
    m.undo_crash_restore();
    m.undo();
    assert_eq!(std::fs::read_to_string(&rec).unwrap(), edits);
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(m.undo_label(), Some("Restore crash edits"), "offered again");
    assert!(m.unsaved() && offers(&m));
}

/// A hand edit of a usable `sdc.toml` beside set edits that a crash left: they stay unsaved, and their recovery file stays
/// until they are saved. The reload ends their Undo step, so the toast's Undo changes and deletes nothing.
#[test]
fn a_hand_edit_of_sdc_toml_keeps_restored_set_edits_and_their_recovery() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let toml = root.join("sdc.toml");
    std::fs::write(&toml, "target = \"vanilla\"\n").unwrap();
    let edits = "[project]\njson_name = \"crashed\"\n";
    let sets = root.join("sdc-project.toml");
    let rec = crashed(&sets, "[project]\njson_name = \"saved\"\n", edits);
    let mut m = unopened();
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(sets_text(&m), edits, "premise");
    std::fs::write(&toml, "target = \"cs\"\n").unwrap();
    assert_eq!(m.check_sources(), 1, "the return to the window");
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(m.project.as_ref().unwrap().text(), "target = \"cs\"\n");
    m.undo_crash_restore();
    assert!(!m.can_undo());
    assert_eq!(sets_text(&m), edits);
    assert!(m.unsaved() && rec.exists());
    m.save().unwrap();
    assert_eq!(std::fs::read_to_string(&sets).unwrap(), edits);
    assert!(!rec.exists());
}

/// Set edits restored beside a broken `sdc.toml` are taken back after its repair without a change to the repaired file,
/// also when a type was recorded meanwhile on a texture whose entry had text that can't be used. Catches an Undo step that
/// doesn't know those places and takes the recorded type.
#[test]
fn undo_of_a_restore_leaves_a_repaired_sdc_toml_as_it_is() {
    let d = tempfile::tempdir().unwrap();
    write_auto_decidable(d.path());
    let root = d.path().join("textures");
    let toml = root.join("sdc.toml");
    std::fs::write(&toml, "target = = broken\n").unwrap();
    let saved = PREFS;
    let edits = "[project]\njson_name = \"crashed\"\n";
    let rec = crashed(&root.join("sdc-project.toml"), saved, edits);
    let mut m = unopened();
    m.open_folder(root);
    idle(&mut m);
    assert_eq!(sets_text(&m), edits, "premise");
    let repaired = "[files.\"teeth_n.png\"]\nbogus = 1\n";
    std::fs::write(&toml, repaired).unwrap();
    assert_eq!(m.check_sources(), 1);
    idle(&mut m);
    m.use_default(&["files", "teeth_n.png", "bogus"].map(String::from));
    idle(&mut m);
    let text = |m: &sdc_gui::model::AppModel| m.project.as_ref().unwrap().text();
    assert!(
        text(&m).contains("subtype = \"normal\""),
        "premise: a type is recorded: {}",
        text(&m)
    );
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), repaired, "the step over the restore");
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), repaired, "the restore");
    assert!(!sets_text(&m).contains("crashed") && rec.exists());
    assert!(m.export_without_review());
    m.redo();
    idle(&mut m);
    assert_eq!(text(&m), repaired, "the restore again");
    assert!(sets_text(&m).contains("crashed"));
}

const TOML: &str = "target = \"vanilla\"\n";
const TOML_EDIT: &str = "target = \"cs\"\n";
const SETS: &str = "[project]\njson_name = \"saved\"\n";
const SETS_EDIT: &str = "[project]\njson_name = \"crashed\"\n";

fn set_age(file: &std::path::Path, secs: u64) {
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
    let f = std::fs::File::options().write(true).open(file).unwrap();
    f.set_modified(then).unwrap();
}

/// A folder with both project files a day old.
fn project(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let root = mod_folder(dir);
    let (toml, sets) = (root.join("sdc.toml"), root.join("sdc-project.toml"));
    for (file, text) in [(&toml, TOML), (&sets, SETS)] {
        std::fs::write(file, text).unwrap();
        set_age(file, 86_400);
    }
    (root, toml, sets)
}

/// Both texts written as the panic hook writes them: together.
fn crash_both(toml: &std::path::Path, edit: &str, sets: &std::path::Path, sets_edit: &str) {
    crash_log::write_recovery(&[
        (toml.to_path_buf(), edit.into()),
        (sets.to_path_buf(), sets_edit.into()),
    ]);
}

fn open(root: &std::path::Path) -> sdc_gui::model::AppModel {
    let mut m = unopened();
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root.to_path_buf());
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m
}

/// Both files' texts, as the window holds them.
fn texts(m: &sdc_gui::model::AppModel) -> [String; 2] {
    [m.project.as_ref().unwrap().text(), sets_text(m)]
}

fn warned(m: &sdc_gui::model::AppModel) -> String {
    let warnings = m
        .messages
        .entries()
        .filter(|e| e.severity == sdc_gui::model::messages::Severity::Warning);
    warnings
        .map(|e| e.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// How many files in `root` hold exactly `text`.
fn holding(root: &std::path::Path, text: &str) -> usize {
    let files = std::fs::read_dir(root).unwrap().map(|e| e.unwrap().path());
    files
        .filter(|p| p.is_file() && std::fs::read(p).unwrap() == text.as_bytes())
        .count()
}

#[test]
fn two_recoveries_written_together_come_back_together() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
    let m = open(&root);
    assert_eq!(texts(&m), [TOML_EDIT, SETS_EDIT]);
}

#[cfg(windows)]
#[test]
fn a_recovery_that_cannot_be_read_holds_back_its_partner() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
    let held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(crash_log::recovery_path(&sets))
        .unwrap();
    let m = open(&root);
    assert_eq!(texts(&m), [TOML, SETS]);
    let said = warned(&m);
    assert!(
        said.contains(
            "sdc.toml.recovery holds unsaved edits of sdc.toml that were written together"
        ) && said.contains("the recovery of sdc-project.toml could not be read"),
        "{said}"
    );
    drop((held, m));
    assert_eq!(
        texts(&open(&root)),
        [TOML_EDIT, SETS_EDIT],
        "both, once it can be read"
    );
}

#[test]
fn a_recovery_older_than_its_file_holds_back_its_partner_and_nothing_is_deleted() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
    set_age(&crash_log::recovery_path(&toml), 2 * 86_400);
    let m = open(&root);
    assert_eq!(texts(&m), [TOML, SETS]);
    let said = warned(&m);
    assert!(
        said.contains("sdc-project.toml.recovery and sdc.toml.recovery hold unsaved edits")
            && said.contains("because sdc.toml.recovery is older than sdc.toml"),
        "{said}"
    );
    drop(m);
    let mut again = open(&root);
    assert_eq!(texts(&again), [TOML, SETS], "no half on a second open");
    again.set_target(engine::config::Target::Cs);
    again.save().unwrap();
    assert_eq!(
        holding(&root, TOML_EDIT),
        2,
        "the saved file and the recovery"
    );
    assert_eq!(holding(&root, SETS_EDIT), 1);
}

/// A text written alone, as every recovery of 3.6.0 reads, is judged by itself.
#[test]
fn a_recovery_written_alone_is_judged_alone() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_log::write_recovery_one(&toml, TOML_EDIT).unwrap();
    crash_log::write_recovery_one(&sets, SETS_EDIT).unwrap();
    set_age(&crash_log::recovery_path(&toml), 2 * 86_400);
    let index = std::fs::read_to_string(root.join("sdc-project.toml.recovery.index.json")).unwrap();
    assert!(!index.contains("together"), "3.6.0's index: {index}");
    assert_eq!(texts(&open(&root)), [TOML, SETS_EDIT]);
}

#[test]
fn a_saved_partner_beats_an_unrelated_recovery_without_losing_the_pair() {
    for partner in [SETS, &format!("# same settings\n{SETS}")] {
        let d = tempfile::tempdir().unwrap();
        let (root, toml, sets) = project(d.path());
        crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
        let later = "# later\ntarget = \"cs\"\n";
        if partner == SETS {
            // The second publication fails. No recovery of the saved text exists.
            crash_both(&toml, later, &toml.join("sdc-project.toml"), partner);
        } else {
            crash_both(&toml, later, &sets, partner);
            set_age(&crash_log::recovery_path(&sets), 2 * 86_400);
        }
        let mut m = open(&root);
        assert_eq!(texts(&m), [later, SETS], "{}", warned(&m));
        for (doc, text) in [(&toml, TOML_EDIT), (&sets, SETS_EDIT)] {
            assert_named_and_indexed(&m, doc, text);
        }
        assert_eq!(texts(&open(&root)), [later, SETS]);
        m.undo_crash_restore();
        assert_eq!(texts(&open(&root)), [TOML_EDIT, SETS_EDIT]);
    }
}

/// TR5: a partner no document takes never comes back, so its half is refused once and not on every load.
#[test]
fn an_edit_whose_partner_cannot_be_restored_is_refused_once() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_both(&toml, TOML_EDIT, &sets, "[broken");
    let m = open(&root);
    assert_eq!(texts(&m), [TOML, SETS], "{}", warned(&m));
    let sha = engine::publish::sha256_hex(TOML_EDIT.as_bytes());
    let seen = crash_log::discover(&toml, None, &[]).seen;
    assert!(!seen.iter().any(|s| s.sha256 == sha), "{}", warned(&m));
}

fn assert_named_and_indexed(m: &sdc_gui::model::AppModel, doc: &std::path::Path, text: &str) {
    let seen = crash_log::discover(doc, None, &[]).seen;
    let sha = engine::publish::sha256_hex(text.as_bytes());
    let file = seen
        .iter()
        .find(|s| s.sha256 == sha)
        .unwrap_or_else(|| panic!("not indexed: {text:?}, {}", warned(m)));
    assert_eq!(std::fs::read_to_string(&file.path).unwrap(), text);
    let name = file.path.file_name().unwrap().to_str().unwrap();
    assert!(warned(m).contains(name), "{name}: {}", warned(m));
}

#[test]
fn a_failed_first_write_does_not_hide_an_edit_whose_partner_was_saved() {
    for reverse in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (root, toml, sets) = project(d.path());
        crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
        let (saved, text, failed, other) = if reverse {
            (&toml, TOML_EDIT, &sets, "# later\ntarget = \"cs\"\n")
        } else {
            (
                &sets,
                SETS_EDIT,
                &toml,
                "[project]\njson_name = \"later\"\n",
            )
        };
        set_age(&crash_log::recovery_path(saved), 60);
        std::fs::write(saved, text).unwrap();
        set_age(saved, 30);
        crash_both(&failed.join("missing"), "# missing\n", saved, other);
        let m = open(&root);
        assert_eq!(texts(&m), [TOML_EDIT, SETS_EDIT], "{}", warned(&m));
        assert!(warned(&m).contains("missing"), "{}", warned(&m));
        assert_eq!(holding(&root, other), 1);
        assert_eq!(texts(&open(&root)), [TOML_EDIT, SETS_EDIT]);
    }
}

#[test]
fn two_edits_that_each_need_the_saved_partner_are_offered_separately() {
    for newer_toml in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let (root, toml, sets) = project(d.path());
        crash_both(&toml, TOML_EDIT, &toml.join("missing"), SETS);
        crash_both(&sets.join("missing"), TOML, &sets, SETS_EDIT);
        let (older, text) = if newer_toml {
            (&sets, SETS_EDIT)
        } else {
            (&toml, TOML_EDIT)
        };
        set_age(&crash_log::recovery_path(older), 60);
        let mut m = open(&root);
        let left = [TOML_EDIT, SETS];
        let right = [TOML, SETS_EDIT];
        assert_eq!(texts(&m), if newer_toml { left } else { right });
        assert_named_and_indexed(&m, older, text);
        m.undo_crash_restore();
        assert_eq!(texts(&open(&root)), if newer_toml { right } else { left });
    }
}

#[test]
fn a_held_partner_keeps_the_displaced_edit_available() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_log::write_recovery_one(&sets, SETS_EDIT).unwrap();
    crash_both(&toml, TOML_EDIT, &sets, &format!("# same\n{SETS}"));
    let mut m = open(&root);
    assert_eq!(texts(&m), [TOML_EDIT, SETS]);
    assert_named_and_indexed(&m, &sets, SETS_EDIT);
    m.undo_crash_restore();
    assert_eq!(texts(&open(&root)), [TOML, SETS_EDIT]);
}

#[test]
fn a_standalone_edit_leaves_the_complete_pair_indexed_for_undo() {
    for first in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let (root, toml, sets) = project(d.path());
        crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
        let expected = if first {
            let text = "# alone\ntarget = \"cs\"\n";
            crash_log::write_recovery_one(&toml, text).unwrap();
            [text, SETS]
        } else {
            let text = "[project]\njson_name = \"alone\"\n";
            crash_log::write_recovery_one(&sets, text).unwrap();
            [TOML, text]
        };
        let mut m = open(&root);
        assert_eq!(texts(&m), expected, "{}", warned(&m));
        assert_named_and_indexed(&m, &toml, TOML_EDIT);
        assert_named_and_indexed(&m, &sets, SETS_EDIT);
        m.undo_crash_restore();
        assert_eq!(texts(&open(&root)), [TOML_EDIT, SETS_EDIT]);
    }
}

#[test]
fn an_interrupted_pair_leaves_the_last_complete_pair_to_restore() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
    let orphan = "# later\ntarget = \"cs\"\n";
    crash_both(&toml, orphan, &sets, "[project]\njson_name = \"later\"\n");
    std::fs::remove_file(crash_log::recovery_path(&sets)).unwrap();
    let mut m = open(&root);
    assert_eq!(texts(&m), [TOML_EDIT, SETS_EDIT], "{}", warned(&m));
    assert!(warned(&m).contains("sdc.toml.recovery"), "{}", warned(&m));
    m.save().unwrap();
    assert_eq!(
        std::fs::read_to_string(crash_log::recovery_path(&toml)).unwrap(),
        orphan
    );
}

#[test]
fn of_two_windows_the_later_pair_comes_back() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_both(&toml, "# one\n", &sets, "# one sets\n");
    crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
    assert_eq!(texts(&open(&root)), [TOML_EDIT, SETS_EDIT]);
    assert_eq!(holding(&root, "# one\n"), 1);
    assert_eq!(holding(&root, "# one sets\n"), 1);
}

#[test]
fn a_later_text_written_alone_leaves_the_pairs_other_half_out() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_both(&toml, "# one\n", &sets, SETS_EDIT);
    crash_log::write_recovery_one(&toml, TOML_EDIT).unwrap();
    let m = open(&root);
    assert_eq!(texts(&m), [TOML_EDIT, SETS]);
    let said = warned(&m);
    assert!(said.contains("sdc.toml has newer unsaved edits"), "{said}");
    assert_eq!(holding(&root, "# one\n"), 1);
    assert_eq!(holding(&root, SETS_EDIT), 1);
}

/// A save that wrote `sdc.toml` and not `sdc-project.toml` leaves the second half to come back.
#[test]
fn a_partner_already_in_its_file_does_not_hold_back_the_other() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
    std::fs::write(&toml, TOML_EDIT).unwrap();
    assert_eq!(texts(&open(&root)), [TOML_EDIT, SETS_EDIT]);
}

/// A half that waits for its partner's file to be fixed stays recorded, and both come back after the reload.
#[test]
fn a_read_only_file_holds_back_its_partners_recovery_until_it_is_fixed() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
    std::fs::write(&toml, "target = = broken\n").unwrap();
    set_age(&toml, 86_400);
    let mut m = open(&root);
    assert_eq!(sets_text(&m), SETS);
    let said = warned(&m);
    assert!(
        said.contains("sdc-project.toml.recovery and sdc.toml.recovery hold unsaved edits")
            && said.contains("because sdc.toml is read-only"),
        "{said}"
    );
    std::fs::write(&toml, TOML).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(texts(&m), [TOML_EDIT, SETS_EDIT]);
}

/// The two texts a crash leaves after **Clear input alias**: an empty `sdc.toml` is the removal, not nothing.
#[test]
fn a_cleared_input_alias_comes_back_with_its_sets_entry() {
    const ROCK: &str = "landscape/rock01.png";
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let mut m = open(&root);
    assert!(rename_inputs(
        &mut m,
        &[(ROCK, "landscape/steel_rock01.png")]
    ));
    idle(&mut m);
    m.set_json_value(
        "landscape/steel_rock01",
        "specular_level",
        Some(serde_json::json!(0.5)),
    );
    idle(&mut m);
    m.save().unwrap();
    let saved = texts(&m);
    assert!(m.clear_input_alias(&[ROCK.to_string()]));
    idle(&mut m);
    let cleared = texts(&m);
    assert_eq!(
        cleared[0].trim(),
        "",
        "premise: nothing is left in sdc.toml"
    );
    assert_ne!(cleared[1], saved[1], "premise: the entry moved");
    crash_log::write_recovery(&m.recovery_snapshot());
    drop(m);
    let mut m = open(&root);
    assert_eq!(texts(&m), cleared);
    m.undo();
    idle(&mut m);
    assert_eq!(texts(&m), saved);
}

/// A write that stops between the two files leaves what was recorded before it: a pair, or a text on its own.
#[test]
fn a_write_that_stops_between_the_two_files_keeps_the_earlier_records() {
    for together in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let (root, toml, sets) = project(d.path());
        if together {
            crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
        } else {
            crash_log::write_recovery_one(&toml, TOML_EDIT).unwrap();
        }
        // Below a file, so it can't be written.
        let nowhere = toml.join("sdc-project.toml");
        crash_both(&toml, TOML_EDIT, &nowhere, "# other\n");
        let sets_now = if together { SETS_EDIT } else { SETS };
        assert_eq!(texts(&open(&root)), [TOML_EDIT, sets_now], "{together}");
    }
}

/// Note NP2: the hold on a recovery that waits for a partner that can't be read is kept for the reopen.
#[cfg(windows)]
#[test]
fn a_repaired_file_whose_partner_is_locked_keeps_both_for_the_reopen() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
    std::fs::write(&toml, "target = = broken\n").unwrap();
    set_age(&toml, 86_400);
    let mut m = open(&root);
    std::fs::write(&toml, TOML).unwrap();
    let held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(crash_log::recovery_path(&sets))
        .unwrap();
    m.reload_documents();
    idle(&mut m);
    assert_eq!(texts(&m), [TOML, SETS]);
    drop(held);
    m.open_folder(root);
    idle(&mut m);
    assert_eq!(texts(&m), [TOML_EDIT, SETS_EDIT]);
}

/// A half with nothing to restore stays while its partner waits, or the partner would be refused once it can come.
#[test]
fn a_recovery_with_nothing_to_restore_stays_while_its_partner_waits() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    let commented = format!("# a comment\n{SETS}");
    crash_both(&toml, TOML_EDIT, &sets, &commented);
    std::fs::write(&toml, "target = = broken\n").unwrap();
    set_age(&toml, 86_400);
    let mut m = open(&root);
    assert_eq!(holding(&root, &commented), 1, "{}", warned(&m));
    std::fs::write(&toml, TOML).unwrap();
    m.reload_documents();
    idle(&mut m);
    assert_eq!(texts(&m), [TOML_EDIT, SETS], "{}", warned(&m));
}

/// The same while the partner is restored: both come back again on the next open without a save.
#[test]
fn a_recovery_with_nothing_to_restore_stays_beside_a_restored_partner() {
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    let commented = format!("# a comment\n{SETS}");
    crash_both(&toml, TOML_EDIT, &sets, &commented);
    for _ in 0..2 {
        let m = open(&root);
        assert_eq!(texts(&m), [TOML_EDIT, SETS], "{}", warned(&m));
        assert_eq!(warned(&m), "");
        assert_eq!(holding(&root, &commented), 1);
    }
}

const PREFS: &str =
    "[project]\njson_name = \"saved\"\nexport_without_review = true\nexport_folder = \"C:/out\"\n";

/// **Save** after one more edit, and what the sets file then holds.
fn saved_sets(m: &mut sdc_gui::model::AppModel, sets: &std::path::Path) -> String {
    m.set_json_name("after");
    m.save().unwrap();
    std::fs::read_to_string(sets).unwrap()
}

#[test]
fn a_restore_step_keeps_live_records_in_both_directions() {
    let d = tempfile::tempdir().unwrap();
    let (root, _, sets) = project(d.path());
    let records = |hash: &str| {
        format!("last_json_sha256 = \"{hash}\"\n[project.pgp_json_sha256]\n\"C:/out/pbr.json\" = \"{hash}\"\n")
    };
    let saved = format!("{SETS}{}", records("first"));
    let edits = format!("{SETS_EDIT}{}", records("second"));
    crashed(&sets, &saved, &edits);
    let mut m = open(&root);
    assert_eq!(sets_text(&m), edits);
    m.undo();
    idle(&mut m);
    let check = |text: &str, name: &str, hash: &str| {
        let doc: toml::Table = toml::from_str(text).unwrap();
        let project = &doc["project"];
        assert_eq!(project["json_name"].as_str(), Some(name));
        assert_eq!(project["last_json_sha256"].as_str(), Some(hash));
        assert_eq!(
            project["pgp_json_sha256"]["C:/out/pbr.json"].as_str(),
            Some(hash)
        );
    };
    check(&sets_text(&m), "saved", "second");
    assert!(m.unsaved());

    // An export while undone can leave the original hash in the document again.
    m.sets_doc.as_mut().unwrap().restore(&saved);
    m.redo();
    idle(&mut m);
    m.save().unwrap();
    check(&std::fs::read_to_string(sets).unwrap(), "crashed", "first");
}

#[test]
fn a_restore_step_leaves_even_a_repeat_pick_alone() {
    let d = tempfile::tempdir().unwrap();
    let (root, _, sets) = project(d.path());
    let edits = format!("{PREFS}target_mod = \"C:/restored\"\n");
    crashed(&sets, SETS_EDIT, &edits);
    let mut m = open(&root);
    m.set_export_without_review(true);
    m.set_target_mod(Some("C:/restored".into())).unwrap();
    m.set_export_folder("C:/out".into());
    idle(&mut m);
    m.undo();
    idle(&mut m);
    m.save().unwrap();
    let saved = std::fs::read_to_string(sets).unwrap();
    for key in [
        "crashed",
        "export_without_review = true",
        "C:/restored",
        "C:/out",
    ] {
        assert!(saved.contains(key), "{saved}");
    }
}

#[test]
fn a_restore_step_cannot_reattach_a_change_outside_the_picker() {
    let d = tempfile::tempdir().unwrap();
    let (root, _, sets) = project(d.path());
    crashed(&sets, PREFS, SETS_EDIT);
    let mut m = open(&root);
    m.sets_doc.as_mut().unwrap().set_export_without_review(true);
    m.undo();
    idle(&mut m);
    m.sets_doc
        .as_mut()
        .unwrap()
        .set_export_without_review(false);
    m.redo();
    idle(&mut m);
    m.undo();
    idle(&mut m);
    assert!(!m.export_without_review());
}

#[test]
fn a_restore_step_returns_with_its_history_after_cancel_open() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let (root, _, sets) = project(a.path());
    let (other, toml, _) = project(b.path());
    crashed(&sets, PREFS, SETS_EDIT);
    crashed(&toml, TOML, TOML_EDIT);
    let mut m = open(&root);
    m.save().unwrap();
    assert!(!m.unsaved());
    m.open_folder(other);
    assert!(m.can_cancel_open() && m.can_undo());
    m.cancel_open();
    idle(&mut m);
    assert_eq!(m.root.as_ref(), Some(&root));
    assert_eq!(m.undo_label(), Some("Restore crash edits"));
    m.undo();
    idle(&mut m);
    assert_eq!(sets_text(&m), PREFS);
}

#[test]
fn a_restore_step_waits_for_the_running_export_in_both_directions() {
    let d = tempfile::tempdir().unwrap();
    let (root, _, sets) = project(d.path());
    std::fs::write(&sets, PREFS).unwrap();
    set_age(&sets, 86_400);
    let (path, _) = crash_log::write_recovery_one(&sets, SETS_EDIT).unwrap();
    let mut m = open(&root);
    m.export.running = Some(Default::default());
    m.undo_crash_restore();
    m.undo();
    assert_eq!(sets_text(&m), SETS_EDIT);
    assert!(path.is_file());
    m.export.running = None;
    m.undo();
    idle(&mut m);
    assert_eq!(sets_text(&m), PREFS);
    m.export.running = Some(Default::default());
    m.redo();
    assert_eq!(sets_text(&m), PREFS);
    m.export.running = None;
    m.redo();
    idle(&mut m);
    assert_eq!(sets_text(&m), SETS_EDIT);
}

#[test]
fn undo_and_redo_of_a_restore_follow_all_three_preferences() {
    let d = tempfile::tempdir().unwrap();
    let (root, _, sets) = project(d.path());
    let saved = format!("{PREFS}target_mod = \"C:/saved\"\n");
    let edits = "[project]\njson_name = \"crashed\"\nexport_folder = \"C:/elsewhere\"\ntarget_mod = \"C:/restored\"\n";
    std::fs::write(&sets, &saved).unwrap();
    set_age(&sets, 86_400);
    let (path, _) = crash_log::write_recovery_one(&sets, edits).unwrap();
    let mut m = open(&root);
    assert_eq!(sets_text(&m), edits);
    m.set_json_name("later");
    m.undo();
    idle(&mut m);
    assert_eq!(sets_text(&m), edits);
    m.undo();
    idle(&mut m);
    assert_eq!(sets_text(&m), saved);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), edits);
    m.redo();
    idle(&mut m);
    assert_eq!(sets_text(&m), edits);
    assert_eq!(std::fs::read_to_string(path).unwrap(), edits);
    m.save().unwrap();
    assert_eq!(std::fs::read_to_string(sets).unwrap(), edits);
}

#[test]
fn a_later_pick_survives_both_directions_of_the_restore_step() {
    let d = tempfile::tempdir().unwrap();
    let (root, _, sets) = project(d.path());
    std::fs::write(&sets, PREFS).unwrap();
    set_age(&sets, 86_400);
    crash_log::write_recovery_one(&sets, SETS_EDIT).unwrap();
    let mut m = open(&root);
    // This pick equals the pre-crash value. Redo must still respect it.
    m.set_export_without_review(true);
    m.undo();
    idle(&mut m);
    assert_eq!(sets_text(&m), PREFS);
    let folder = d.path().join("picked");
    m.set_export_folder(folder.clone());
    idle(&mut m);
    m.redo();
    idle(&mut m);
    assert!(m.export_without_review());
    assert_eq!(m.export_folder_chosen(), Some(folder));
    assert!(sets_text(&m).contains("crashed"));
}

/// The toast's **Undo** gives back the file as it was read, preferences included: an empty recovery, one that lacks
/// them, and one that holds other ones.
#[test]
fn the_toasts_undo_gives_back_the_preferences_of_the_file() {
    let other = "[project]\njson_name = \"crashed\"\nexport_folder = \"C:/elsewhere\"\n";
    for edits in ["", "[project]\njson_name = \"crashed\"\n", other] {
        let d = tempfile::tempdir().unwrap();
        let (root, _, sets) = project(d.path());
        std::fs::write(&sets, PREFS).unwrap();
        set_age(&sets, 86_400);
        crash_log::write_recovery_one(&sets, edits).unwrap();
        let mut m = open(&root);
        assert_ne!(sets_text(&m), PREFS, "premise: restored {edits:?}");
        m.undo_crash_restore();
        idle(&mut m);
        assert_eq!(sets_text(&m), PREFS, "{edits:?}");
        let saved = saved_sets(&mut m, &sets);
        assert_eq!(saved, PREFS.replace("\"saved\"", "\"after\""), "{edits:?}");
    }
}

/// A preference the user picked after the restore stays through the toast's **Undo**.
#[test]
fn the_toasts_undo_keeps_a_preference_picked_after_the_restore() {
    let d = tempfile::tempdir().unwrap();
    let (root, _, sets) = project(d.path());
    crash_log::write_recovery_one(&sets, SETS_EDIT).unwrap();
    let mut m = open(&root);
    m.set_export_without_review(true);
    m.undo_crash_restore();
    idle(&mut m);
    assert!(!sets_text(&m).contains("crashed"), "{}", sets_text(&m));
    let saved = saved_sets(&mut m, &sets);
    assert!(saved.contains("export_without_review = true"), "{saved}");
    assert!(!saved.contains("crashed"), "{saved}");
}

/// The ordinary Undo of an ordinary edit leaves a preference picked after the edit.
#[test]
fn an_ordinary_undo_keeps_a_preference() {
    let d = tempfile::tempdir().unwrap();
    let (root, _, sets) = project(d.path());
    let mut m = open(&root);
    m.set_json_name("edited");
    m.set_export_without_review(true);
    m.undo();
    idle(&mut m);
    assert!(!sets_text(&m).contains("edited"), "{}", sets_text(&m));
    let saved = saved_sets(&mut m, &sets);
    assert!(saved.contains("export_without_review = true"), "{saved}");
}

/// What this load's look did not see is not cleaned up by this load: an index that is free again by then.
#[cfg(windows)]
#[test]
fn an_index_released_before_the_cleanup_keeps_its_recoveries() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    // With the file's own text: the cleanup of `sdc.toml`, which comes first, removes it.
    let (old, _) = crash_log::write_recovery_one(&toml, TOML).unwrap();
    crash_both(&toml, TOML_EDIT, &sets, SETS_EDIT);
    let removed = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| *p != toml && std::fs::read(p).is_ok_and(|b| b == TOML.as_bytes()))
        .expect("the older recovery");
    assert_eq!(old, crash_log::recovery_path(&toml));
    let held = std::sync::Arc::new(std::sync::Mutex::new(Some(
        std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(root.join("sdc-project.toml.recovery.index.json"))
            .unwrap(),
    )));
    let h = held.clone();
    let hook = engine::publish::on_after_aside(&removed, move || {
        h.lock().unwrap().take();
    });
    let m = open(&root);
    assert!(
        held.lock().unwrap().is_none(),
        "premise: released during the cleanup"
    );
    assert_eq!(texts(&m), [TOML, SETS]);
    drop((m, hook));
    assert_eq!(texts(&open(&root)), [TOML_EDIT, SETS_EDIT]);
}

/// The same for a recovery beside a read-only file that another program holds: its partner stays.
#[cfg(windows)]
#[test]
fn a_locked_recovery_beside_a_read_only_file_keeps_its_partner() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let (root, toml, sets) = project(d.path());
    let commented = format!("# a comment\n{SETS}");
    crash_both(&toml, TOML_EDIT, &sets, &commented);
    std::fs::write(&toml, "target = = broken\n").unwrap();
    set_age(&toml, 86_400);
    let held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(crash_log::recovery_path(&toml))
        .unwrap();
    let mut m = open(&root);
    drop(held);
    assert_eq!(holding(&root, &commented), 1, "{}", warned(&m));
    m.reload_documents();
    idle(&mut m);
    std::fs::write(&toml, TOML).unwrap();
    m.reload_documents();
    idle(&mut m);
    assert_eq!(texts(&m), [TOML_EDIT, SETS], "{}", warned(&m));
}
