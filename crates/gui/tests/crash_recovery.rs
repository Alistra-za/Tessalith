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
    let saved = "[project]\njson_name = \"saved\"\n";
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
    m.redo();
    idle(&mut m);
    assert_eq!(text(&m), repaired, "the restore again");
    assert!(sets_text(&m).contains("crashed"));
}
