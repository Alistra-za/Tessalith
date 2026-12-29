//! Note FB5 (owner amendment E): a crash's `.recovery` file restores itself on the next open, as an unsaved change
//! with one Undo step and a toast. Only a user's save deletes the file. No banner, except beside a document that
//! is read-only. Every folder here is a temp dir.
use crate::support;
use sdc_gui::crash_log::recovery_path;
use sdc_gui::model::messages::ToastAction;
use sdc_gui::model::{AppModel, Dialog, DocKind};
use sdc_gui::settings::GuiSettings;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use support::*;

const ORIGINAL: &str = "target = \"vanilla\"\n";
const CRASHED: &str = "target = \"cs\"\n";
const TOAST: &str = "Restored unsaved edits from the crash";

fn age(p: &Path, secs: u64) {
    std::fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

/// `sdc.toml` = `doc` (older), `sdc.toml.recovery` = `rec` (newer), then the folder is opened.
fn crashed(dir: &Path, doc: &str, rec: &str) -> (AppModel, PathBuf, PathBuf) {
    let root = mod_folder(dir);
    let file = root.join("sdc.toml");
    std::fs::write(&file, doc).unwrap();
    age(&file, 86_400);
    let rec_file = crash(&file, rec);
    (open(root), file, rec_file)
}

/// Writes `text` as `file`'s crash recovery, as the panic hook does (indexed, Note LY), and returns its path.
fn crash(file: &Path, text: &str) -> PathBuf {
    let (at, _) = sdc_gui::crash_log::write_recovery_one(file, text).expect("written");
    assert_eq!(at, recovery_path(file));
    at
}

fn open(root: PathBuf) -> AppModel {
    let settings = GuiSettings {
        export_folder: Some(root.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    // These pin the recovery file's text; Note FC1's recording of the High types is pinned in auto_accept.rs.
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not finish"
    );
    m
}

fn text(m: &AppModel) -> String {
    m.project.as_ref().unwrap().text()
}

#[test]
fn a_crash_restore_cannot_revive_a_dead_recipe_mark() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc-project.toml");
    let dead = "[project.auto_recipe]\n'pbr/zinc_rfaos' = 'rfaos'\n";
    std::fs::write(
        root.join("sdc.toml"),
        "[files.'pbr/zinc_rfaos']\npacking.recipe = 'rmaos'\n",
    )
    .unwrap();
    std::fs::write(&file, dead).unwrap();
    age(&file, 86_400);
    crash(
        &file,
        &format!("{dead}[[sets]]\nid = 'landscape/restored'\n"),
    );
    let mut m = open(root);
    assert_eq!(m.undo_label(), Some("Restore crash edits"));
    let sets = |m: &AppModel| m.sets_doc.as_ref().unwrap().text();
    let after = sets(&m);
    assert!(
        after.contains("landscape/restored") && !after.contains("zinc_rfaos"),
        "{after}"
    );
    m.undo();
    idle(&mut m);
    let before = sets(&m);
    m.redo();
    idle(&mut m);
    assert_eq!(sets(&m), after);
    assert!(
        !before.contains("zinc_rfaos") && !before.contains("landscape/restored"),
        "{before}"
    );
}

fn restore_toast(m: &AppModel) -> bool {
    m.messages.toasts().iter().any(|t| t.text == TOAST)
}

#[test]
fn recovery_keeps_automatic_types_beside_a_user_sets_edit() {
    let d = tempfile::tempdir().unwrap();
    let (_, mut m) = three_types(d.path());
    m.edit_docs("Rename set", None, false, |_, s| {
        s.rename_set("a/x", "a/new")
    });
    let files = m.recovery_snapshot();
    let (_, types) = files
        .iter()
        .find(|(path, _)| path.ends_with("sdc.toml"))
        .expect("recover the automatic types too");
    assert_eq!(types.matches("subtype = \"normal\"").count(), 3);
    assert!(files
        .iter()
        .any(|(path, text)| path.ends_with("sdc-project.toml") && text.contains("a/new")));
}

#[test]
fn crash_edits_come_back_on_open() {
    let d = tempfile::tempdir().unwrap();
    let (m, file, rec) = crashed(d.path(), ORIGINAL, CRASHED);
    assert_eq!(text(&m), CRASHED);
    assert!(m.is_dirty());
    assert!(restore_toast(&m), "{:?}", m.messages.toasts());
    let t = m
        .messages
        .toasts()
        .iter()
        .find(|t| t.text == TOAST)
        .unwrap();
    assert_eq!(t.action, Some(ToastAction::UndoCrashRestore));
    assert!(
        !m.banner.as_deref().unwrap_or("").contains(".recovery"),
        "{:?}",
        m.banner
    );
    assert!(rec.exists(), "the file stays until the user saves");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        ORIGINAL,
        "the original is untouched"
    );
    assert_eq!(m.undo_label(), Some("Restore crash edits"));
}

#[test]
fn saving_deletes_the_recovery_file() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, file, rec) = crashed(d.path(), ORIGINAL, CRASHED);
    assert!(rec.exists());
    m.save().unwrap();
    assert!(!rec.exists());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), CRASHED);
    assert!(!m.is_dirty());
}

#[test]
fn toast_undo_reverts_and_deletes_the_file() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, rec) = crashed(d.path(), ORIGINAL, CRASHED);
    m.undo_crash_restore();
    assert_eq!(text(&m), ORIGINAL);
    assert!(!m.is_dirty(), "back at the saved text");
    assert!(!rec.exists(), "the user rejected the recovered edits");
    assert!(!m.unsaved(), "undoing a recovered target leaves no edits");
    assert!(m.request_close());
}

#[test]
fn toast_undo_keeps_an_offer_without_a_full_id_once() {
    use engine::publish::test_support::{with_ids, Ids};
    let results = [Ids::Fallback, Ids::Fail].map(|ids| {
        let d = tempfile::tempdir().unwrap();
        let (mut m, file, rec) = crashed(d.path(), ORIGINAL, CRASHED);
        let sha = engine::publish::sha256_hex(CRASHED.as_bytes());
        with_ids(ids, || m.offer_recovery(&rec, &sha));
        with_ids(Ids::Fallback, || m.undo_crash_restore());
        assert_eq!(text(&m), ORIGINAL);
        let named = |m: &AppModel| {
            warnings(m)
                .iter()
                .filter(|w| w.contains(&*rec.to_string_lossy()))
                .count()
        };
        let kept = std::fs::read_to_string(&rec).ok().as_deref() == Some(CRASHED);
        let indexed = file
            .with_file_name("sdc.toml.recovery.index.json")
            .try_exists()
            .unwrap();
        let again = open(file.parent().unwrap().to_owned());
        (
            kept,
            indexed,
            named(&m),
            restore_toast(&again),
            named(&again),
        )
    });
    assert_eq!(results, [(true, false, 1, false, 0); 2]);
}

#[test]
fn save_with_fallback_ids_keeps_the_file_without_repeated_notices() {
    use engine::publish::test_support::{with_ids, Ids};
    for changed in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, file, rec) = crashed(d.path(), "# before\n", CRASHED);
        if changed {
            m.set_target(engine::config::Target::Vanilla);
        }
        with_ids(Ids::Fallback, || {
            m.offer_recovery(&rec, &engine::publish::sha256_hex(CRASHED.as_bytes()));
            m.save().unwrap();
        });
        let saved = if changed { ORIGINAL } else { CRASHED };
        assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);
        assert_eq!(std::fs::read_to_string(&rec).unwrap(), CRASHED);
        for first in [true, false] {
            let again = open(file.parent().unwrap().to_owned());
            assert_eq!(text(&again), saved);
            assert!(!restore_toast(&again));
            let named = warnings(&again)
                .iter()
                .any(|w| w.contains("sdc.toml.recovery"));
            assert_eq!(named, first && changed);
            if changed {
                assert_eq!(std::fs::read_to_string(&rec).unwrap(), CRASHED);
            }
        }
    }
}

#[test]
fn toast_undo_without_an_id_needs_the_offered_text_to_release_it() {
    use engine::publish::test_support::{with_ids, Ids};
    let d = tempfile::tempdir().unwrap();
    let (mut m, file, rec) = crashed(d.path(), ORIGINAL, CRASHED);
    let sha = engine::publish::sha256_hex(CRASHED.as_bytes());
    with_ids(Ids::Fail, || m.offer_recovery(&rec, &sha));
    std::fs::write(&rec, "another edit").unwrap();
    m.undo_crash_restore();
    assert_eq!(std::fs::read_to_string(rec).unwrap(), "another edit");
    let index = file.with_file_name("sdc.toml.recovery.index.json");
    assert!(std::fs::read_to_string(index).unwrap().contains(&sha));
}

#[test]
fn toast_undo_leaves_a_replacement_and_its_record_alone() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, file, rec) = crashed(d.path(), ORIGINAL, CRASHED);
    assert!(engine::publish::rename_noclobber(&rec, &file.with_file_name("aside")).unwrap());
    crash(&file, CRASHED);
    m.undo_crash_restore();
    assert_eq!(std::fs::read_to_string(rec).unwrap(), CRASHED);
    assert!(restore_toast(&open(file.parent().unwrap().to_owned())));
}

#[test]
fn toast_undo_of_sets_only_recovery_leaves_the_files_document_clean() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    std::fs::write(root.join("sdc.toml"), ORIGINAL).unwrap();
    let sets = root.join("sdc-project.toml");
    let renamed = "[[sets]]\nid = \"landscape/new\"\nrenamed_from = \"landscape/rock01\"\n";
    crash(&sets, renamed);
    let mut m = open(root);
    assert_eq!(sets_text(&m), renamed);
    assert!(m.sets_doc.as_ref().unwrap().user_dirty());
    assert!(!m.project.as_ref().unwrap().user_dirty());
    m.undo_crash_restore();
    assert!(!m.unsaved());
    assert!(m.request_close());
}

#[test]
fn recovery_marks_changes_to_type_or_alpha_values() {
    let entry = "[files.'landscape/rock01.png']\n";
    for (saved, recovered, marked) in [
        ("", "subtype = 'diffuse'\n", true),
        ("alpha.policy = 'blend'\n", "", true),
        (
            "alpha.policy = 'blend'\n",
            "alpha = { policy = 'cutout' }\n",
            true,
        ),
        (
            "subtype = 'diffuse'\nalpha.policy = 'blend'\n",
            "alpha = { policy = \"blend\" }\nsubtype = \"diffuse\" # kept\n",
            false,
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let saved = format!("{entry}{saved}");
        let recovered = format!("{entry}{recovered}");
        let (mut m, _, _) = crashed(d.path(), &saved, &recovered);
        assert_eq!(text(&m), recovered);
        m.undo_crash_restore();
        assert_eq!(text(&m), saved);
        assert_eq!(m.unsaved(), marked, "{recovered}");
        assert_eq!(m.request_close(), !marked);
    }
}

const SETS_SAVED: &str = "[project]\njson_name = \"saved\"\n";
const SETS_CRASHED: &str = "[project]\njson_name = \"crashed\"\n";

/// Both documents saved (older) and each with a `.recovery` file (newer); then the folder is opened.
fn crashed_both(dir: &Path, doc: &str, rec: &str, sets_rec: &str) -> (AppModel, PathBuf, PathBuf) {
    let root = mod_folder(dir);
    let sets = root.join("sdc-project.toml");
    std::fs::write(&sets, SETS_SAVED).unwrap();
    age(&sets, 86_400);
    let sets_rec_file = crash(&sets, sets_rec);
    let file = root.join("sdc.toml");
    std::fs::write(&file, doc).unwrap();
    age(&file, 86_400);
    let rec_file = crash(&file, rec);
    (open(root), rec_file, sets_rec_file)
}

fn sets_text(m: &AppModel) -> String {
    m.sets_doc.as_ref().unwrap().text()
}

/// Both documents restore in one Undo step, and the toast's Undo takes both back and deletes both files.
#[test]
fn both_documents_restore_as_one_step_and_the_toast_undo_deletes_both_files() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, rec, sets_rec) = crashed_both(d.path(), ORIGINAL, CRASHED, SETS_CRASHED);
    assert_eq!(
        (text(&m).as_str(), sets_text(&m).as_str()),
        (CRASHED, SETS_CRASHED)
    );
    assert_eq!(m.undo_label(), Some("Restore crash edits"));
    m.undo_crash_restore();
    assert_eq!(
        (text(&m).as_str(), sets_text(&m).as_str()),
        (ORIGINAL, SETS_SAVED)
    );
    assert!(!m.is_dirty());
    assert!(!m.can_undo(), "it was the only step");
    assert!(!rec.exists() && !sets_rec.exists());
}

/// A recovery file that does not parse restores nothing: the toast's Undo must not delete a file whose edits were
/// never applied.
#[test]
fn an_unparseable_recovery_file_survives_the_toast_undo() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, rec, sets_rec) = crashed_both(d.path(), ORIGINAL, CRASHED, "target = = cut off");
    assert_eq!(text(&m), CRASHED, "the valid one is restored");
    assert_eq!(sets_text(&m), SETS_SAVED);
    assert!(restore_toast(&m));
    m.undo_crash_restore();
    assert_eq!(text(&m), ORIGINAL);
    assert!(!rec.exists(), "the restored file goes");
    assert_eq!(
        std::fs::read_to_string(&sets_rec).unwrap(),
        "target = = cut off"
    );
}

/// A read-only `sdc.toml` keeps its file; the sets document still restores.
#[test]
fn a_read_only_project_does_not_stop_the_sets_restore() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, rec, sets_rec) =
        crashed_both(d.path(), "target = = broken\n", CRASHED, SETS_CRASHED);
    assert!(m.project.as_ref().unwrap().read_only());
    assert_eq!(sets_text(&m), SETS_CRASHED);
    assert!(restore_toast(&m));
    assert_eq!(std::fs::read_to_string(&rec).unwrap(), CRASHED, "untouched");
    m.undo_crash_restore();
    assert_eq!(sets_text(&m), SETS_SAVED);
    assert!(!sets_rec.exists());
    assert_eq!(
        std::fs::read_to_string(&rec).unwrap(),
        CRASHED,
        "still untouched"
    );
}

/// Note PV: a Save beside an `sdc.toml` that is broken on disk writes neither file and drops no recovery, on every way
/// that saves; the repaired file is taken with the set edits kept, and then they save. Catches a check that asks only a
/// document with edits of its own.
#[test]
fn a_save_beside_a_broken_sdc_toml_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let broken = "target = = broken\n";
    let (mut m, rec, sets_rec) = crashed_both(d.path(), broken, CRASHED, SETS_CRASHED);
    let root = m.root.clone().unwrap();
    let (toml, sets) = (root.join("sdc.toml"), root.join("sdc-project.toml"));
    let read = |p: &Path| std::fs::read_to_string(p).unwrap();
    let refused = |m: &mut AppModel, way: &str| {
        let Some(Dialog::Error(e)) = m.dialog.take() else {
            panic!("{way}: no error dialog")
        };
        assert!(
            e.contains("Fix sdc.toml") && !e.contains("Undo"),
            "{way}: {e}"
        );
        assert_eq!(
            [read(&toml), read(&sets), read(&rec), read(&sets_rec)],
            [broken, SETS_SAVED, CRASHED, SETS_CRASHED],
            "{way}"
        );
        assert_eq!(sets_text(m), SETS_CRASHED, "{way}");
    };
    assert!(m.save().is_err());
    refused(&mut m, "Save");
    m.resolve_external_change(DocKind::Project, true);
    refused(&mut m, "Overwrite");
    let other = d.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    assert!(!m.request_open(other.clone()));
    m.resolve_open_unsaved(other, true);
    assert_eq!(m.root.as_ref(), Some(&root));
    refused(&mut m, "Save in the open dialog");
    assert!(!m.request_close());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(800.0, 600.0))
        .build_ui_state(
            |ui, m: &mut AppModel| sdc_gui::ui::dialogs::draw(ui.ctx(), m),
            m,
        );
    h.run();
    {
        use egui_kittest::kittest::Queryable;
        h.get_by_label("Save").click();
    }
    h.run();
    let closed = h
        .output()
        .viewport_output
        .values()
        .any(|v| v.commands.contains(&eframe::egui::ViewportCommand::Close));
    assert!(!closed);
    let mut m = std::mem::replace(
        h.state_mut(),
        AppModel::new(Default::default(), None, session()),
    );
    refused(&mut m, "Save in the close dialog");

    std::fs::write(&toml, ORIGINAL).unwrap();
    assert_eq!(m.check_sources(), 1, "the return to the window");
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(sets_text(&m), SETS_CRASHED, "the set edits stay");
    assert!(!m.items.is_empty());
    m.save().unwrap();
    assert_eq!([read(&toml), read(&sets)], [ORIGINAL, SETS_CRASHED]);
    assert!(!sets_rec.exists());
}

/// Note PV: the restored set edits can still be taken back after `sdc.toml` is repaired, by Undo and by the toast, and
/// no step puts the broken text over the repair. Catches a reload that drops the step, or keeps the old text in it.
#[test]
fn a_repair_of_sdc_toml_keeps_the_sets_restore_undoable() {
    for broken in ["target = = broken\n", "schema_version = 9\n"] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, _, sets_rec) = crashed_both(d.path(), broken, CRASHED, SETS_CRASHED);
        let back_to_window = |m: &mut AppModel, toml: &str| {
            std::fs::write(m.root.clone().unwrap().join("sdc.toml"), toml).unwrap();
            assert_eq!(m.check_sources(), 1);
            assert!(m.wait_idle(Duration::from_secs(60)));
        };
        let texts = |m: &AppModel| [text(m), sets_text(m)];
        back_to_window(&mut m, ORIGINAL);
        m.undo();
        assert_eq!(texts(&m), [ORIGINAL, SETS_SAVED], "{broken}: Undo");
        assert!(!m.is_dirty());
        m.redo();
        assert_eq!(texts(&m), [ORIGINAL, SETS_CRASHED], "{broken}: Redo");
        m.undo_crash_restore();
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!(texts(&m), [ORIGINAL, SETS_SAVED], "{broken}: the toast");
        assert!(!m.is_dirty() && !sets_rec.exists());
    }
}

#[test]
fn a_restore_toast_waits_out_a_long_export() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, _) = crashed_both(d.path(), ORIGINAL, CRASHED, SETS_CRASHED);
    m.export.running = Some(Default::default());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .build_ui_state(
            |ui, (m, now): &mut (AppModel, std::time::Instant)| {
                sdc_gui::ui::messages::draw_at(ui.ctx(), m, *now)
            },
            (m, std::time::Instant::now()),
        );
    h.step();
    h.state_mut().1 += Duration::from_secs(60);
    h.step();
    assert!(restore_toast(&h.state().0));
}

/// The toast's own `Undo` button does the same through the drawn toast, and the toast goes.
#[test]
fn the_drawn_toast_has_an_undo_button_that_rejects_the_recovery() {
    use eframe::egui;
    use egui_kittest::kittest::Queryable;
    let d = tempfile::tempdir().unwrap();
    let (mut m, rec, sets_rec) = crashed_both(d.path(), ORIGINAL, CRASHED, SETS_CRASHED);
    m.export.running = Some(Default::default());
    let t0 = std::time::Instant::now();
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(800.0, 600.0))
        .with_step_dt(0.05)
        .build_ui_state(
            move |ui, m: &mut AppModel| sdc_gui::ui::messages::draw_at(ui.ctx(), m, t0),
            m,
        );
    for _ in 0..6 {
        h.step();
    }
    h.get_by_label(TOAST);
    h.get_by_label("Undo the restored crash edits").click();
    for _ in 0..3 {
        h.step();
    }
    assert!(rec.exists() && sets_rec.exists());
    assert_eq!(text(h.state()), CRASHED);
    assert!(
        restore_toast(h.state()),
        "a refused Undo must stay available"
    );
    h.state_mut().export.running = None;
    h.get_by_label("Undo the restored crash edits").click();
    for _ in 0..3 {
        h.step();
    }
    assert_eq!(text(h.state()), ORIGINAL);
    assert_eq!(sets_text(h.state()), SETS_SAVED);
    assert!(!rec.exists() && !sets_rec.exists());
    assert!(h.query_by_label(TOAST).is_none(), "the toast went");
}

#[test]
fn toast_undo_after_another_edit_leaves_everything() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, rec) = crashed(d.path(), ORIGINAL, CRASHED);
    m.set_target(engine::config::Target::Vanilla);
    let after = text(&m);
    m.undo_crash_restore();
    assert_eq!(text(&m), after, "the step on top is not the restore");
    assert!(rec.exists());
    assert!(
        m.messages
            .toasts()
            .iter()
            .any(|t| t.text
                == "The restored edits were already undone or edited since: press Ctrl+Z to undo or Ctrl+Y to redo"),
        "it says why nothing happened and which keys step through the edits"
    );
}

#[test]
fn ctrl_z_reverts_but_keeps_the_file() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, file, rec) = crashed(d.path(), ORIGINAL, CRASHED);
    m.undo();
    assert_eq!(text(&m), ORIGINAL);
    assert!(!m.is_dirty());
    assert!(rec.exists(), "a plain undo keeps the file");
    // The next open restores it again.
    let m = open(file.parent().unwrap().to_path_buf());
    assert_eq!(text(&m), CRASHED);
}

/// Review Focus 2: a recovery with the file's own text restores nothing, shows no toast, and goes quietly.
#[test]
fn empty_or_equal_recovery_files_are_deleted_silently() {
    for (name, rec) in [
        ("equal with CRLF", "target = \"vanilla\"\r\n"),
        ("equal", ORIGINAL),
    ] {
        let d = tempfile::tempdir().unwrap();
        let (m, _, rec_file) = crashed(d.path(), ORIGINAL, rec);
        assert!(!rec_file.exists(), "{name}: deleted");
        assert_eq!(text(&m), ORIGINAL, "{name}");
        assert!(!m.is_dirty(), "{name}");
        assert!(!restore_toast(&m), "{name}: no toast");
        assert!(m.undo_label().is_none(), "{name}: no step");
    }
}

/// Note SY1: an empty text beside another one is an edit, restored like any other, and its file stays.
#[test]
fn an_empty_recovery_beside_a_text_is_restored_and_kept() {
    for (name, rec) in [("empty", ""), ("whitespace", " \r\n\t\n")] {
        let d = tempfile::tempdir().unwrap();
        let (m, _, rec_file) = crashed(d.path(), ORIGINAL, rec);
        assert!(rec_file.exists(), "{name}: kept");
        assert_eq!(text(&m).trim(), "", "{name}");
        assert!(restore_toast(&m), "{name}");
    }
}

/// FS-C105: an empty or equal newest recovery is discarded alone; an older backup with other text, which the user
/// never saw, stays where it is and is offered in the same load, so a Save before the next open cannot delete it
/// unseen. Catches a discard of every candidate.
#[test]
fn an_empty_newest_recovery_leaves_an_older_backup() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, ORIGINAL).unwrap();
    age(&file, 86_400);
    crash(&file, CRASHED);
    let rec = crash(&file, ORIGINAL);
    let holding = |text: &str| {
        std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file() && std::fs::read(p).unwrap() == text.as_bytes())
            .collect::<Vec<_>>()
    };
    let backup = holding(CRASHED);
    assert_eq!(
        backup.len(),
        1,
        "precondition: the first crash's text was moved aside"
    );
    let m = open(root.clone());
    assert_eq!(text(&m), CRASHED, "the older backup is offered now");
    assert!(restore_toast(&m));
    assert!(!rec.exists(), "the empty one is discarded");
    assert_eq!(holding(CRASHED), backup, "the older backup stays");
    // FS-C114: still recorded, so the next discovery offers it too.
    let next = sdc_gui::crash_log::recovery_text_held(&file, None).expect("offered next time");
    assert_eq!((next.text.as_str(), &next.chosen), (CRASHED, &backup[0]));
}

/// Note IO1: a newest recovery that differs from the project only by a retired key is empty once the key is taken out.
/// It is discarded alone (its key joins the load's one line) and the older backup with a real edit is offered in the
/// same load, so a Save before the next open (the migration alone, or an ordinary edit) never deletes it unseen.
#[test]
fn a_newest_sets_recovery_that_differs_only_by_a_retired_key_leaves_the_older_edit() {
    for save in [None, Some(false), Some(true)] {
        let d = tempfile::tempdir().unwrap();
        let root = mod_folder(d.path());
        let file = root.join("sdc-project.toml");
        let disk = "[[sets]]\nid = 'landscape/rock01'\nlock_cubemap = true\n";
        let edit =
            "[[sets]]\nid = 'landscape/rock01'\nlock_cubemap = true\nroughness_scale = 0.5\n";
        let only_key = "[[sets]]\nid = 'landscape/rock01'\ncubemap = 'x_e.dds'\n";
        std::fs::write(&file, disk).unwrap();
        age(&file, 86_400);
        crash(&file, edit);
        let newest = crash(&file, only_key);
        let mut m = open(root.clone());
        let sets = |m: &AppModel| m.sets_doc.as_ref().unwrap().text();
        assert!(!sets(&m).contains("cubemap"), "{}", sets(&m));
        assert!(
            sets(&m).contains("roughness_scale = 0.5"),
            "{save:?}: the older edit is offered in this load: {}",
            sets(&m)
        );
        assert!(restore_toast(&m), "{save:?}");
        assert!(
            !newest.exists(),
            "the empty newest recovery is discarded alone"
        );
        let said: Vec<_> = m
            .messages
            .entries()
            .map(|e| e.text.clone())
            .filter(|t| t.contains("PGPatcher 2.5.0"))
            .collect();
        assert_eq!(
            said,
            ["sdc-project.toml: dropped cubemap, lock_cubemap (removed in PGPatcher 2.5.0)"]
        );
        if let Some(ordinary) = save {
            if ordinary {
                m.edit_docs("an ordinary edit", None, false, |_, s| {
                    s.set_xpmf(
                        "landscape/rock01",
                        Some(
                            serde_json::json!({"shelterFade": 32})
                                .as_object()
                                .cloned()
                                .unwrap(),
                        ),
                    );
                });
            }
            m.save().unwrap();
            let saved = std::fs::read_to_string(&file).unwrap();
            assert!(saved.contains("roughness_scale = 0.5"), "{save:?}: {saved}");
            assert!(!saved.contains("cubemap"), "{save:?}: {saved}");
        }
        drop(m);
        let again = open(root);
        assert!(
            sets(&again).contains("roughness_scale = 0.5"),
            "{save:?}: {}",
            sets(&again)
        );
        assert!(!sets(&again).contains("cubemap"), "{}", sets(&again));
    }
}
/// Note IO4: a newest recovery that cannot be removed (another program holds it) is skipped for this load, so the older
/// edit is still offered and a Save writes it, instead of the search ending on the file it cannot clear.
#[cfg(windows)]
#[test]
fn a_locked_empty_newest_recovery_does_not_hide_the_older_edit() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc-project.toml");
    let disk = "[[sets]]\nid = 'landscape/rock01'\nlock_cubemap = true\n";
    let edit = "[[sets]]\nid = 'landscape/rock01'\nlock_cubemap = true\nroughness_scale = 0.5\n";
    let only_key = "[[sets]]\nid = 'landscape/rock01'\ncubemap = 'x_e.dds'\n";
    std::fs::write(&file, disk).unwrap();
    age(&file, 86_400);
    crash(&file, edit);
    let newest = crash(&file, only_key);
    let held = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (h, aside) = (held.clone(), root.join(".sdc-del-0.tmp"));
    // Read and delete sharing: the move back works, the hash's exclusive open does not (as in `crash_log`'s own test).
    let hook = engine::publish::on_after_aside(&newest, move || {
        let f = std::fs::File::options()
            .read(true)
            .share_mode(1 | 4)
            .open(&aside)
            .unwrap();
        h.lock().unwrap().push(f);
    });
    let mut m = open(root.clone());
    let sets = m.sets_doc.as_ref().unwrap().text();
    assert!(sets.contains("roughness_scale = 0.5"), "{sets}");
    assert!(restore_toast(&m));
    m.save().unwrap();
    drop(hook);
    held.lock().unwrap().clear();
    drop(m);
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains("roughness_scale = 0.5"), "{saved}");
    assert!(!saved.contains("cubemap"), "{saved}");
}

/// Note IO4: after a read-only document is repaired by hand to equal its newest recovery, an older recovery that
/// predates the document is not restored over it (the held age exemption is for the recovery the banner named only).
#[test]
fn a_held_reload_does_not_restore_an_older_recovery_that_predates_the_document() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, "target = = broken\n").unwrap();
    age(&file, 86_400);
    crash(&file, ORIGINAL);
    crash(&file, CRASHED);
    let mut m = open(root);
    assert!(m.project.as_ref().unwrap().read_only());
    std::fs::write(&file, CRASHED).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(text(&m), CRASHED);
    assert!(
        !restore_toast(&m),
        "nothing to restore: the repair is the newest recovery"
    );
}
/// Review Focus 3: a document that does not parse cannot take the edits; the file is not touched, and the banner
/// says where they are. Once the file is fixed and reloaded they come back.
#[test]
fn a_read_only_document_keeps_its_recovery_file() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, file, rec) = crashed(d.path(), "target = = broken\n", CRASHED);
    assert!(m.project.as_ref().unwrap().read_only());
    assert_eq!(std::fs::read_to_string(&rec).unwrap(), CRASHED);
    assert!(!restore_toast(&m));
    let banner = m.banner.clone().unwrap_or_default();
    assert!(
        banner.contains(
            "Unsaved edits from a crash are in sdc.toml.recovery; they come back when sdc.toml is fixed and reloaded."
        ),
        "{banner:?}"
    );
    // The owner fixes the file by hand (so it is newer than the recovery file now) and reloads.
    std::fs::write(&file, ORIGINAL).unwrap();
    m.reload_documents();
    assert_eq!(text(&m), CRASHED);
    assert!(m.is_dirty());
    assert!(restore_toast(&m));
    assert!(
        !m.banner.as_deref().unwrap_or("").contains(".recovery"),
        "{:?}",
        m.banner
    );
}

// ---- Note NP2: the held age exemption covers only the recovery the banner named.

/// The banner line of a read-only `sdc.toml` whose crash edits wait at `sdc.toml.recovery`.
const NAMED: &str =
    "Unsaved edits from a crash are in sdc.toml.recovery; they come back when sdc.toml is fixed and reloaded.";

fn banner(m: &AppModel) -> String {
    m.banner.clone().unwrap_or_default()
}

/// The files in `root` that hold exactly `text`.
fn holding(root: &Path, text: &str) -> Vec<PathBuf> {
    std::fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file() && std::fs::read(p).unwrap() == text.as_bytes())
        .collect()
}

/// Note NP2: the banner named `sdc.toml.recovery`, which is then removed (another window, or the user); the
/// document is fixed by hand and reloaded. An older backup that predates the document is not restored over it.
/// Catches a hold that waives the age test for every recovery of the document, not just the one the banner named.
#[test]
fn a_held_reload_restores_nothing_when_the_named_recovery_is_gone() {
    const OLDER: &str = "target = \"older\"\n";
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, "target = = broken\n").unwrap();
    age(&file, 86_400);
    crash(&file, OLDER);
    let named = crash(&file, CRASHED);
    let stamped = holding(&root, OLDER);
    assert_eq!(
        stamped.len(),
        1,
        "precondition: the first crash's text was moved aside"
    );
    let stamped = stamped[0].clone();
    age(&stamped, 1_000);
    let mut m = open(root);
    assert!(m.project.as_ref().unwrap().read_only(), "precondition");
    assert!(banner(&m).contains(NAMED), "precondition: {:?}", m.banner);
    std::fs::remove_file(&named).unwrap();
    std::fs::write(&file, ORIGINAL).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        text(&m),
        ORIGINAL,
        "a backup older than the fixed document was restored"
    );
    assert!(!restore_toast(&m));
    assert_eq!(
        std::fs::read(&stamped).ok().as_deref(),
        Some(OLDER.as_bytes()),
        "the older backup stays as it was"
    );
}

/// Note NP2: a second crash while the document is read-only rotates the recovery the banner named (A) and writes a
/// new one (B) at the same name, so the refreshed banner reads the same and only the hash tells them apart. The
/// reload after the fix restores B. Catches a hold recorded anywhere but the discovery that draws the banner (the
/// load's own discovery recorded A, and the fix then restores A).
#[test]
fn a_refreshed_banner_moves_the_hold_to_the_recovery_it_names() {
    let a = "target = \"first\"\n";
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, "target = = broken\n").unwrap();
    age(&file, 86_400);
    crash(&file, a);
    let mut m = open(root.clone());
    assert!(m.project.as_ref().unwrap().read_only(), "precondition");
    assert!(banner(&m).contains(NAMED), "precondition: {:?}", m.banner);
    let b_path = crash(&file, CRASHED);
    assert_eq!(
        holding(&root, a).len(),
        1,
        "precondition: the second crash moved A aside"
    );
    m.refresh_banner();
    assert!(banner(&m).contains(NAMED), "precondition: {:?}", m.banner);
    std::fs::write(&file, ORIGINAL).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        text(&m),
        CRASHED,
        "the reload restored a recovery other than the one the banner named"
    );
    assert!(restore_toast(&m));
    assert!(
        b_path.exists(),
        "the named recovery was skipped or deleted before a Save"
    );
    m.save().unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), CRASHED);
}

/// Note NP2: a reload while the document is still broken (now newer than its recovery) keeps the banner and the hold,
/// and the reload after the fix restores the edits. Catches a banner discovery that does not pass the held hash.
#[test]
fn a_still_broken_reload_keeps_the_hold() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, "target = = broken\n").unwrap();
    age(&file, 86_400);
    crash(&file, CRASHED);
    let mut m = open(root);
    assert!(m.project.as_ref().unwrap().read_only(), "precondition");
    assert!(banner(&m).contains(NAMED), "precondition: {:?}", m.banner);
    std::fs::write(&file, "target = = broken\n").unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m.project.as_ref().unwrap().read_only(), "precondition");
    assert!(
        banner(&m).contains(NAMED),
        "a still read-only reload dropped the hold: {:?}",
        m.banner
    );
    std::fs::write(&file, ORIGINAL).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(text(&m), CRASHED);
}

/// Note NP2: another program holds the recovery the banner named while the fixed document is reloaded,
/// so that load cannot read it and warns. The warning's way back, opening the folder again once the file is free,
/// restores those edits. Catches a load that drops the hold although its discovery could not read everything: the
/// file is then older than the fixed document, is not offered, and the next Save deletes it unseen.
#[cfg(windows)]
#[test]
fn a_named_recovery_held_at_the_fixed_reload_comes_back_when_the_folder_is_opened_again() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, "target = = broken\n").unwrap();
    age(&file, 86_400);
    let rec = crash(&file, CRASHED);
    let mut m = open(root.clone());
    assert!(m.project.as_ref().unwrap().read_only(), "precondition");
    assert!(banner(&m).contains(NAMED), "precondition: {:?}", m.banner);
    let held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&rec)
        .unwrap();
    std::fs::write(&file, ORIGINAL).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        text(&m),
        ORIGINAL,
        "precondition: the held file was not read"
    );
    let said = warnings(&m);
    assert!(
        said.iter()
            .any(|t| t.starts_with("sdc.toml.recovery could not be read")),
        "precondition: {said:?}"
    );
    drop(held);
    m.open_folder(root);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        text(&m),
        CRASHED,
        "the warning's way back did not bring back the edits the banner named"
    );
    assert!(restore_toast(&m));
}

/// Note NP2: a banner refresh while another program holds the named recovery draws no line, and the hold
/// stays, so the reload after the fix still restores the edits. Catches a refresh that drops the hold when it finds no
/// line.
#[cfg(windows)]
#[test]
fn a_banner_refresh_that_cannot_read_the_named_recovery_keeps_the_hold() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, "target = = broken\n").unwrap();
    age(&file, 86_400);
    let rec = crash(&file, CRASHED);
    let mut m = open(root);
    assert!(m.project.as_ref().unwrap().read_only(), "precondition");
    assert!(banner(&m).contains(NAMED), "precondition: {:?}", m.banner);
    let held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&rec)
        .unwrap();
    m.refresh_banner();
    drop(held);
    assert!(
        !banner(&m).contains(NAMED),
        "precondition: the refresh could not read the named file: {:?}",
        m.banner
    );
    std::fs::write(&file, ORIGINAL).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        text(&m),
        CRASHED,
        "a refresh that could not read the named file dropped the hold"
    );
}

/// A recovery file older than its document is a stale leftover: it is neither restored nor deleted.
#[test]
fn an_older_recovery_file_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    let rec = crash(&file, CRASHED);
    age(&rec, 1_000);
    std::fs::write(&file, ORIGINAL).unwrap();
    let m = open(root);
    assert_eq!(text(&m), ORIGINAL);
    assert!(rec.exists());
    assert!(!restore_toast(&m));
}

// ---- Note NP1 (owner "Warn + keep"): a recovery the load could not read is kept through Save.

/// `sdc-project.toml` = `disk`, stamped long ago, with two crashes: `edit`, then `disk` again. The newest is Empty
/// (the IO4 loop discards it) and the first moved to a stamped name, `backup`, which another program now holds
/// exclusively through the returned handle. Returns `(file, newest, backup, edit, handle)`.
#[cfg(windows)]
fn held_sets_recovery(root: &Path) -> (PathBuf, PathBuf, PathBuf, String, std::fs::File) {
    let file = root.join("sdc-project.toml");
    let disk = "[[sets]]\nid = 'landscape/rock01'\n";
    let edit = format!("{disk}roughness_scale = 0.5\n");
    let (newest, backup, held) = held_recovery(&file, disk, &edit);
    (file, newest, backup, edit, held)
}

/// `file` = `disk`, stamped long ago, with two crashes: `edit`, then `disk` again. Returns the newest (Empty), the
/// stamped name `edit` moved to, and a handle that holds that file exclusively.
#[cfg(windows)]
fn held_recovery(file: &Path, disk: &str, edit: &str) -> (PathBuf, PathBuf, std::fs::File) {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::write(file, disk).unwrap();
    age(file, 86_400);
    crash(file, edit);
    let newest = crash(file, disk);
    let holding: Vec<PathBuf> = std::fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file() && std::fs::read(p).unwrap() == edit.as_bytes())
        .collect();
    let [backup] = holding.as_slice() else {
        panic!("precondition: the first crash's text was moved aside: {holding:?}");
    };
    let held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(backup)
        .unwrap();
    (newest, backup.clone(), held)
}

/// The Warning entries in Messages.
fn warnings(m: &AppModel) -> Vec<String> {
    m.messages
        .entries()
        .filter(|e| e.severity == sdc_gui::model::messages::Severity::Warning)
        .map(|e| e.text.clone())
        .collect()
}

/// An ordinary sets edit (as in the retired-key test above), so the sets document needs a Save.
fn edit_sets(m: &mut AppModel) {
    m.edit_docs("an edit", None, false, |_, s| {
        s.set_xpmf(
            "landscape/rock01",
            Some(
                serde_json::json!({"shelterFade": 32})
                    .as_object()
                    .cloned()
                    .unwrap(),
            ),
        );
    });
}

/// Catches Save removing a recovery the load could not read: the stamped backup is held during the load, so its edit
/// was never offered; once free, a Save must keep it. The control document's restored recovery is still removed by
/// the same Save, which catches skipping cleanup for every document.
#[cfg(windows)]
#[test]
fn a_recovery_held_by_another_program_during_the_load_survives_a_save() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let (file, newest, backup, edit, held) = held_sets_recovery(&root);
    let control = root.join("sdc.toml");
    std::fs::write(&control, ORIGINAL).unwrap();
    age(&control, 86_400);
    let ctrl = crash(&control, CRASHED);
    let mut m = open(root.clone());
    assert!(!newest.exists(), "precondition: the IO4 loop ran");
    let sets = m.sets_doc.as_ref().unwrap().text();
    assert!(
        !sets.contains("roughness_scale"),
        "precondition: the held file was not read: {sets}"
    );
    assert_eq!(text(&m), CRASHED, "precondition: the control was restored");
    drop(held);
    edit_sets(&mut m);
    m.save().unwrap();
    assert_eq!(
        std::fs::read(&backup).ok().as_deref(),
        Some(edit.as_bytes()),
        "Save removed a recovery the load could not read"
    );
    assert!(
        !ctrl.exists(),
        "the control's restored recovery is removed by Save"
    );
    assert_eq!(std::fs::read_to_string(&control).unwrap(), CRASHED);
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("shelterFade"));
}

/// The index case of the test above, in its own folder: a look at the sets index is denied during the load (Everyone
/// may neither read it nor list its folder, as `engine/tests/api.rs` denies a look), access comes back, and a Save
/// keeps the recovery the index records. Catches an index whose look fails being taken as no index.
#[cfg(windows)]
#[test]
fn a_recovery_whose_index_could_not_be_looked_at_during_the_load_survives_a_save() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let (file, _, backup, edit, held) = held_sets_recovery(&root);
    drop(held);
    let index = PathBuf::from(format!("{}.recovery.index.json", file.display()));
    assert!(index.is_file(), "precondition: {index:?}");
    let icacls = |path: &Path, args: &[&str]| {
        std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    let denied =
        icacls(&index, &["/deny", "*S-1-1-0:(R)"]) && icacls(&root, &["/deny", "*S-1-1-0:(RD)"]);
    let looked = std::fs::symlink_metadata(&index).map(|_| ());
    let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| open(root.clone())));
    // The folder first: icacls cannot change the file's list while its folder denies listing.
    icacls(&root, &["/remove:d", "*S-1-1-0"]);
    icacls(&index, &["/remove:d", "*S-1-1-0"]);
    if !denied {
        eprintln!("skipped: icacls could not deny looking at the index");
        return;
    }
    let e = looked.expect_err("precondition: the denied index cannot be looked at");
    assert_ne!(e.kind(), std::io::ErrorKind::NotFound, "{e}");
    let mut m = opened.expect("the load settles while the index is denied");
    let sets = m.sets_doc.as_ref().unwrap().text();
    assert!(!sets.contains("roughness_scale"), "precondition: {sets}");
    edit_sets(&mut m);
    m.save().unwrap();
    assert_eq!(
        std::fs::read(&backup).ok().as_deref(),
        Some(edit.as_bytes()),
        "Save removed a recovery whose index the load could not look at"
    );
}

/// Catches a load that keeps quiet about what it could not read, and a warning whose way back does not exist for an
/// editable document (Reload): Messages names the held file and says to open the folder again before saving.
#[cfg(windows)]
#[test]
fn a_recovery_held_during_the_load_is_named_in_messages() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let (_, _, backup, _, held) = held_sets_recovery(&root);
    let m = open(root);
    drop(held);
    let name = backup.file_name().unwrap().to_str().unwrap();
    let said = warnings(&m);
    let want = format!(
        "{name} could not be read (another program may have it open), so its crash edits were not restored. Save \
         keeps sdc-project.toml's recovery files this session. To get them back, close that program and open the \
         folder again before you save."
    );
    assert!(said.contains(&want), "{want}: {said:?}");
}

/// Note SH3: the list is held for a whole session, whose Save makes the sets file newer than the recovery, so no later
/// load offers it. No Save may remove it, and the load that finds it says once that it is kept.
#[cfg(windows)]
#[test]
fn a_recovery_a_session_could_not_load_survives_a_later_sessions_save() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let (file, _, backup, edit, held) = held_sets_recovery(&root);
    drop(held);
    let index = PathBuf::from(format!("{}.recovery.index.json", file.display()));
    let held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&index)
        .unwrap();
    let mut m = open(root.clone());
    edit_sets(&mut m);
    m.save().unwrap();
    drop(held);
    drop(m);
    for session in 2..4 {
        let mut m = open(root.clone());
        let said = warnings(&m);
        // A change of each session's own, so its Save writes.
        m.set_json_name(&format!("name{session}"));
        m.save().unwrap();
        assert_eq!(
            std::fs::read(&backup).ok().as_deref(),
            Some(edit.as_bytes()),
            "session {session}: Save removed a recovery that was never loaded"
        );
        let name = backup.file_name().unwrap().to_str().unwrap();
        let told = said.iter().any(|w| w.contains(name));
        assert_eq!(told, session == 2, "{said:?}");
    }
}
/// Every file of `file`'s recovery: the recoveries, their backups and the index.
fn recovery_files(file: &Path) -> Vec<String> {
    let start = format!("{}.recovery", file.file_name().unwrap().to_str().unwrap());
    let mut names: Vec<String> = std::fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&start))
        .collect();
    names.sort();
    names
}

/// The one file beside `file` that holds `text`.
fn file_holding(file: &Path, text: &str) -> PathBuf {
    let found: Vec<PathBuf> = std::fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p != file && std::fs::read(p).is_ok_and(|b| b == text.as_bytes()))
        .collect();
    let [one] = found.as_slice() else {
        panic!("one file holds {text:?}: {found:?}");
    };
    one.clone()
}

/// Note SH3: two windows of one folder. A recovery that appeared after a window's open is not its to remove; the
/// window that restored it removes it. Catches a Save that collects every indexed recovery.
#[test]
fn a_save_leaves_a_recovery_that_appeared_after_the_open() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, ORIGINAL).unwrap();
    age(&file, 86_400);
    let mut first = open(root.clone());
    let rec = crash(&file, CRASHED);
    let mut second = open(root);
    assert_eq!(text(&second), CRASHED, "premise: the second restores it");
    first.set_target(engine::config::Target::Cs);
    first.save().unwrap();
    assert_eq!(
        std::fs::read(&rec).ok().as_deref(),
        Some(CRASHED.as_bytes())
    );
    second.resolve_external_change(DocKind::SdcToml, true);
    assert!(!rec.exists(), "the window that showed it removes it");
}

/// Note SH3: where the index can't be rewritten at the open, a recovery that was not shown stays, and the next open
/// says it again. Neither a Save nor the toast's Undo removes it while its record is still there.
#[cfg(windows)]
#[test]
fn an_index_that_cannot_be_written_keeps_the_recovery_and_warns_again() {
    use std::os::windows::fs::OpenOptionsExt;
    const FIRST: &str = "target = \"vanilla\"\n# first crash\n";
    for undo in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let root = mod_folder(d.path());
        let file = root.join("sdc.toml");
        std::fs::write(&file, ORIGINAL).unwrap();
        age(&file, 86_400);
        crash(&file, FIRST);
        crash(&file, CRASHED);
        let first = file_holding(&file, FIRST);
        let name = first.file_name().unwrap().to_str().unwrap().to_string();
        let index = PathBuf::from(format!("{}.recovery.index.json", file.display()));
        // Readers only: it can't be replaced.
        let held = std::fs::File::options()
            .read(true)
            .share_mode(1)
            .open(&index)
            .unwrap();
        let mut m = open(root.clone());
        assert!(warnings(&m).iter().any(|w| w.contains(&name)), "{name}");
        if undo {
            m.undo_crash_restore();
        } else {
            m.save().unwrap();
        }
        drop(held);
        drop(m);
        let m = open(root);
        if undo {
            // The file is still newer than the document and recorded: it is the one restored now.
            assert_eq!(text(&m), FIRST);
        } else {
            assert!(warnings(&m).iter().any(|w| w.contains(&name)), "again");
        }
        assert_eq!(
            std::fs::read(&first).ok().as_deref(),
            Some(FIRST.as_bytes())
        );
    }
}

#[cfg(windows)]
#[test]
fn save_retries_the_offered_recovery_after_a_lock() {
    let mut left = vec![];
    for locked in ["index", "recovery"] {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let (mut m, file, rec) = crashed(d.path(), ORIGINAL, CRASHED);
        let index = file.with_file_name("sdc.toml.recovery.index.json");
        let held = std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(if locked == "index" { &index } else { &rec })
            .unwrap();
        m.save().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), CRASHED);
        drop(held);
        assert_eq!(std::fs::read_to_string(&rec).unwrap(), CRASHED);
        m.set_target(engine::config::Target::Vanilla);
        m.save().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), ORIGINAL);
        if rec.try_exists().unwrap() || index.try_exists().unwrap() {
            left.push(locked);
        }
    }
    assert!(left.is_empty(), "{left:?}");
}

#[cfg(windows)]
fn retry_rotation(locked: &str, share: u32) {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let (mut m, file, _) = crashed(d.path(), ORIGINAL, CRASHED);
    let newer = crash(&file, "# another crash\n");
    let dated = file_holding(&file, CRASHED);
    let index = file.with_file_name("sdc.toml.recovery.index.json");
    let path = match locked {
        "primary" => &newer,
        "dated" => &dated,
        _ => &index,
    };
    let held = std::fs::File::options()
        .read(true)
        .share_mode(share)
        .open(path)
        .unwrap();
    let moved = |m: &AppModel| {
        warnings(m)
            .iter()
            .filter(|w| w.contains("restored edits moved"))
            .count()
    };
    m.save().unwrap();
    let early = moved(&m);
    drop(held);
    m.set_target(engine::config::Target::Vanilla);
    m.save().unwrap();
    assert_eq!((early, moved(&m)), (0, 1), "{locked}");
    assert_eq!(std::fs::read_to_string(dated).unwrap(), CRASHED);
    assert_eq!(std::fs::read_to_string(newer).unwrap(), "# another crash\n");
    let records = std::fs::read_to_string(index).unwrap();
    assert!(!records.contains(&engine::publish::sha256_hex(CRASHED.as_bytes())));
}

#[cfg(windows)]
#[test]
fn a_rotated_restore_waits_for_the_index_write() {
    retry_rotation("index", 1);
}

#[cfg(windows)]
#[test]
fn a_rotated_restore_waits_for_a_readable_file() {
    for path in ["primary", "dated", "index"] {
        retry_rotation(path, 0);
    }
}

/// The first document's Save must not forget what the load showed for the second.
#[test]
fn a_save_keeps_a_rotated_restore_but_never_offers_it_again() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, _) = crashed_both(d.path(), ORIGINAL, CRASHED, SETS_CRASHED);
    assert_eq!(sets_text(&m), SETS_CRASHED);
    let root = m.root.clone().unwrap();
    let sets = root.join("sdc-project.toml");
    m.set_json_name("later");
    let saved = sets_text(&m);
    assert_ne!(saved, SETS_CRASHED);
    // Another window has saved those very bytes. Save can adopt them without advancing the file's date.
    std::fs::write(&sets, &saved).unwrap();
    age(&sets, 86_400);
    let newer = crash(&sets, "[project]\njson_name = \"other\"\n");
    let dated = file_holding(&sets, SETS_CRASHED);
    std::fs::remove_file(newer).unwrap();
    m.save().unwrap();
    assert_eq!(std::fs::read_to_string(&sets).unwrap(), saved);
    assert_eq!(std::fs::read_to_string(&dated).unwrap(), SETS_CRASHED);
    let reopened = open(root);
    assert_eq!(sets_text(&reopened), saved);
    let name = dated.file_name().unwrap().to_str().unwrap();
    assert_eq!(warnings(&m).iter().filter(|w| w.contains(name)).count(), 1);
    assert!(!warnings(&reopened).iter().any(|w| w.contains(name)));
}

/// Note SH3: of two newer recoveries one is put before the user. Neither the Save nor the toast's Undo removes the
/// other, and the load names it.
#[test]
fn only_the_recovery_that_was_shown_is_removed() {
    const FIRST: &str = "target = \"vanilla\"\n# first crash\n";
    for undo in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let root = mod_folder(d.path());
        let file = root.join("sdc.toml");
        std::fs::write(&file, ORIGINAL).unwrap();
        age(&file, 86_400);
        crash(&file, FIRST);
        let rec = crash(&file, CRASHED);
        let first = file_holding(&file, FIRST);
        let mut m = open(root.clone());
        assert_eq!(text(&m), CRASHED, "premise: the newest is restored");
        let name = first.file_name().unwrap().to_str().unwrap().to_string();
        assert!(warnings(&m).iter().any(|w| w.contains(&name)), "{name}");
        if undo {
            m.undo_crash_restore();
        } else {
            m.save().unwrap();
        }
        assert!(!rec.exists(), "undo {undo}: the shown one goes");
        assert_eq!(
            std::fs::read(&first).ok().as_deref(),
            Some(FIRST.as_bytes())
        );
        drop(m);
        let m = open(root);
        assert!(!warnings(&m).iter().any(|w| w.contains(&name)), "said once");
    }
}

/// Note SH3: what a load showed counts until the next load. Here that one is read-only, so it showed nothing and its
/// banner says the edits come back. Catches a list of shown recoveries that outlives its load.
#[test]
fn a_read_only_reopen_keeps_the_recovery_an_earlier_load_showed() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, file, rec) = crashed(d.path(), ORIGINAL, CRASHED);
    assert_eq!(text(&m), CRASHED, "premise: restored");
    let root = file.parent().unwrap().to_path_buf();
    let other = tempfile::tempdir().unwrap();
    m.open_folder(mod_folder(other.path()));
    assert!(m.wait_idle(Duration::from_secs(60)));
    std::fs::write(&file, "target = = broken\n").unwrap();
    age(&file, 86_400);
    m.open_folder(root);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m.project.as_ref().unwrap().read_only(), "premise");
    std::fs::write(&file, ORIGINAL).unwrap();
    m.check_sources();
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_target(engine::config::Target::Cs);
    m.save().unwrap();
    assert_eq!(
        std::fs::read(&rec).ok().as_deref(),
        Some(CRASHED.as_bytes())
    );
}

/// Note SH3: the right to remove a recovery ends with it. Here the shown one goes, by the toast's Undo, by a Save or
/// is dropped by a Reload, and another window then writes the same text. Catches a path and hash kept after that, also
/// by the toast, whose Undo still stands after a Save.
#[test]
fn a_recovery_written_after_the_shown_one_is_not_removed() {
    let mut lost = vec![];
    for how in ["Undo", "Save", "Reload", "Save, toast Undo"] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, file, rec) = crashed(d.path(), ORIGINAL, CRASHED);
        match how {
            "Undo" => m.undo_crash_restore(),
            "Reload" => m.resolve_external_change(DocKind::SdcToml, false),
            _ => m.save().unwrap(),
        }
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!(rec.exists(), how == "Reload", "{how}: premise");
        if how != "Reload" {
            crash(&file, CRASHED);
        }
        if how == "Save, toast Undo" {
            m.undo_crash_restore();
        } else {
            m.set_target(engine::config::Target::Vanilla);
            m.set_target(engine::config::Target::Cs);
            m.set_field("landscape/rock01.png", "format", serde_json::json!("rgba8"));
            m.save().unwrap();
        }
        if std::fs::read(&rec).ok().as_deref() != Some(CRASHED.as_bytes()) {
            lost.push(how);
        }
    }
    assert_eq!(lost, Vec::<&str>::new());
}
/// Note SH3: random orders of what a window does and of crashes, its own and another one's. After each step every
/// recovery another window wrote that this one has not shown since is still in a file.
#[test]
fn no_order_of_steps_deletes_a_recovery_that_was_not_shown() {
    const TEXTS: [&str; 3] = [
        CRASHED,
        "target = \"cs\"\n# two\n",
        "target = \"vanilla\"\n# three\n",
    ];
    let other = tempfile::tempdir().unwrap();
    let elsewhere = mod_folder(other.path());
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut pick = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for run in 0..80 {
        let d = tempfile::tempdir().unwrap();
        let root = mod_folder(d.path());
        let file = root.join("sdc.toml");
        std::fs::write(&file, ORIGINAL).unwrap();
        age(&file, 86_400);
        let mut m = open(root.clone());
        let mut unseen: std::collections::BTreeSet<&str> = Default::default();
        let mut steps = vec![];
        for _ in 0..14 {
            let step = pick(7);
            steps.push(match step {
                0 => {
                    m.reload_documents();
                    "load".to_string()
                }
                1 => {
                    m.undo_crash_restore();
                    "toast Undo".to_string()
                }
                2 => {
                    let cs = m.project.as_ref().unwrap().text().contains("\"cs\"");
                    m.set_target(if cs {
                        engine::config::Target::Vanilla
                    } else {
                        engine::config::Target::Cs
                    });
                    if m.save().is_err() {
                        m.resolve_external_change(DocKind::SdcToml, true);
                    }
                    "Save".to_string()
                }
                3 => {
                    m.resolve_external_change(DocKind::SdcToml, false);
                    "Reload".to_string()
                }
                4 => {
                    sdc_gui::crash_log::write_recovery(&m.recovery_snapshot());
                    "own crash".to_string()
                }
                5 => {
                    let t = pick(3) as usize;
                    sdc_gui::crash_log::write_recovery_one(&file, TEXTS[t]).unwrap();
                    unseen.insert(TEXTS[t]);
                    format!("other crash {t}")
                }
                _ => {
                    m.open_folder(elsewhere.clone());
                    assert!(m.wait_idle(Duration::from_secs(60)));
                    m.open_folder(root.clone());
                    "other folder and back".to_string()
                }
            });
            assert!(m.wait_idle(Duration::from_secs(60)));
            let shown = m.project.as_ref().unwrap().text();
            let disk = std::fs::read_to_string(&file).unwrap();
            unseen.retain(|t| shown != *t && disk != *t);
            let held: Vec<String> = std::fs::read_dir(&root)
                .unwrap()
                .filter_map(|e| std::fs::read_to_string(e.unwrap().path()).ok())
                .collect();
            for t in &unseen {
                assert!(
                    held.iter().any(|h| h == t),
                    "run {run} lost {t:?}: {steps:?}"
                );
            }
        }
    }
}

/// Note SH3: a recovery with the document's own text goes silently, so a crash, a restore and a Save leave nothing.
#[test]
fn a_crash_restore_and_save_leave_no_recovery_file() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, ORIGINAL).unwrap();
    age(&file, 86_400);
    crash(&file, ORIGINAL);
    crash(&file, CRASHED);
    let mut m = open(root);
    assert_eq!(warnings(&m), Vec::<String>::new());
    m.save().unwrap();
    assert_eq!(recovery_files(&file), Vec::<String>::new());
}

/// Catches an index the load could not read being named as a recovery file, or not at all: the sets index is held
/// during the load, Messages names it with the index wording, and a Save keeps the recovery it records.
#[cfg(windows)]
#[test]
fn a_recovery_index_held_during_the_load_is_named_in_messages() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let (file, _, backup, edit, held) = held_sets_recovery(&root);
    drop(held);
    let index = PathBuf::from(format!("{}.recovery.index.json", file.display()));
    let held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&index)
        .unwrap();
    let mut m = open(root);
    drop(held);
    let said = warnings(&m);
    let want = "sdc-project.toml.recovery.index.json could not be read, so sdc-project.toml's crash edits were not \
                looked for. Save keeps its recovery files this session. If another program has the file open, \
                close it and open the folder again before you save.";
    assert!(said.iter().any(|t| t == want), "{want}: {said:?}");
    edit_sets(&mut m);
    m.save().unwrap();
    assert_eq!(
        std::fs::read(&backup).ok().as_deref(),
        Some(edit.as_bytes()),
        "Save removed a recovery whose index the load could not read"
    );
}

/// Guard (Note NP1): the mark lasts until the next load looks again. Once the held file is free, a reload restores
/// it and a Save removes it as any restored recovery. Catches a mark that outlives the load that set it.
#[cfg(windows)]
#[test]
fn a_reload_after_the_held_recovery_is_free_restores_it_and_save_removes_it() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let (file, _, backup, _, held) = held_sets_recovery(&root);
    let mut m = open(root);
    let sets = m.sets_doc.as_ref().unwrap().text();
    assert!(!sets.contains("roughness_scale"), "precondition: {sets}");
    drop(held);
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let sets = m.sets_doc.as_ref().unwrap().text();
    assert!(
        sets.contains("roughness_scale = 0.5"),
        "the reload restored it: {sets}"
    );
    m.save().unwrap();
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("roughness_scale = 0.5"),
        "Save wrote the restored edit"
    );
    assert!(!backup.exists(), "Save removed the recovery it wrote");
}

/// Guard (Note NP1): the `sdc.toml` twin of the test above: its Overwrite answer keeps a recovery the load could not
/// read.
#[cfg(windows)]
#[test]
fn overwrite_keeps_an_sdc_toml_recovery_the_load_could_not_read() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    let (newest, backup, held) = held_recovery(&file, ORIGINAL, CRASHED);
    let mut m = open(root);
    assert!(!newest.exists(), "precondition: the IO4 loop ran");
    assert_eq!(
        text(&m),
        ORIGINAL,
        "precondition: the held file was not read"
    );
    drop(held);
    m.set_target(engine::config::Target::Cs);
    assert!(m.unsaved(), "precondition: sdc.toml needs a Save");
    std::fs::write(&file, "# external edit\n").unwrap();
    assert_eq!(m.save(), Err(sdc_gui::project::SaveError::ChangedOnDisk));
    m.resolve_external_change(sdc_gui::model::DocKind::SdcToml, true);
    assert_ne!(
        std::fs::read_to_string(&file).unwrap(),
        "# external edit\n",
        "Overwrite wrote sdc.toml"
    );
    assert_eq!(
        std::fs::read(&backup).ok().as_deref(),
        Some(CRASHED.as_bytes()),
        "Overwrite removed a recovery the load could not read"
    );
}

/// Note NP1: a read-only `sdc.toml` is repaired by hand and taken back by the focus check (`check_sources`), which
/// reloads it without looking for recoveries. The crash edits its banner named were never restored, so the next Save
/// keeps them, and no warning is posted (the banner named the file). Catches Save cleaning a document whose last load
/// left its recoveries unexamined.
#[test]
fn a_hand_fixed_read_only_document_keeps_its_recovery_through_a_save() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, file, rec) = crashed(d.path(), "target = = broken\n", CRASHED);
    assert!(m.project.as_ref().unwrap().read_only(), "precondition");
    std::fs::write(&file, ORIGINAL).unwrap();
    m.check_sources();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(
        !m.project.as_ref().unwrap().read_only(),
        "precondition: the focus check reloaded the fixed file"
    );
    assert_eq!(text(&m), ORIGINAL, "precondition: nothing was restored");
    m.set_target(engine::config::Target::Cs);
    assert!(m.unsaved(), "precondition: sdc.toml needs a Save");
    m.save().unwrap();
    assert_ne!(
        std::fs::read_to_string(&file).unwrap(),
        ORIGINAL,
        "precondition: Save wrote sdc.toml"
    );
    assert_eq!(
        std::fs::read(&rec).ok().as_deref(),
        Some(CRASHED.as_bytes()),
        "Save removed the crash edits the banner named, never restored"
    );
    let said = warnings(&m);
    assert!(
        !said.iter().any(|t| t.contains("sdc.toml.recovery")),
        "{said:?}"
    );
}

/// Catches the Overwrite answer removing a recovery the load could not read.
#[cfg(windows)]
#[test]
fn overwrite_keeps_a_recovery_the_load_could_not_read() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let (file, _, backup, edit, held) = held_sets_recovery(&root);
    let mut m = open(root);
    drop(held);
    edit_sets(&mut m);
    std::fs::write(&file, "# external edit\n").unwrap();
    assert_eq!(m.save(), Err(sdc_gui::project::SaveError::ChangedOnDisk));
    m.resolve_external_change(sdc_gui::model::DocKind::Project, true);
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("shelterFade"));
    assert_eq!(
        std::fs::read(&backup).ok().as_deref(),
        Some(edit.as_bytes()),
        "Overwrite removed a recovery the load could not read"
    );
}

// ---- Note FI4: FC1's automatic types alone are not recovery text.

/// Three lone normals opened as the app opens them (High accept): the plan records 3 types and nothing else.
fn three_types(dir: &Path) -> (PathBuf, AppModel) {
    let root = dir.join("textures");
    let r = root.join("a");
    std::fs::create_dir_all(&r).unwrap();
    for n in ["x_n.png", "y_n.png", "z_n.png"] {
        image::RgbImage::from_pixel(16, 16, image::Rgb([128, 128, 255]))
            .save(r.join(n))
            .unwrap();
    }
    let m = opened_as_the_app(root.clone(), dir.join("export"));
    assert!(!m.can_undo());
    (root, m)
}

fn has_toml(files: &[(PathBuf, String)]) -> bool {
    files.iter().any(|(p, _)| p.ends_with("sdc.toml"))
}

#[test]
fn an_automatic_only_state_leaves_no_recovery_text() {
    let d = tempfile::tempdir().unwrap();
    let (_, mut m) = three_types(d.path());
    assert!(m.is_dirty());
    assert!(!has_toml(&m.recovery_snapshot()));
    assert!(m.recovery_changed().is_some_and(|f| !has_toml(&f)));
    m.set_field("a/x_n.png", "format", serde_json::json!("bc7"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let snapshot = m.recovery_snapshot();
    let (_, text) = snapshot
        .iter()
        .find(|(path, _)| path.ends_with("sdc.toml"))
        .unwrap();
    assert!(
        text.contains("format = \"bc7\"") && text.matches("subtype = \"normal\"").count() == 3,
        "{text}"
    );
    // The panic hook's copy is refreshed when the state flips.
    assert!(m.recovery_changed().is_some_and(|f| has_toml(&f)));
}

#[test]
fn an_automatic_only_close_and_reopen_offers_no_restore() {
    let d = tempfile::tempdir().unwrap();
    let (root, mut m) = three_types(d.path());
    // What the panic hook would write in this state.
    sdc_gui::crash_log::write_recovery(&m.recovery_changed().unwrap_or_default());
    assert!(m.request_close());
    let file = root.join("sdc.toml");
    assert!(!recovery_path(&file).exists());
    drop(m);
    let m = opened_as_the_app(root, d.path().join("export"));
    // The automatic baseline needs no recovery step.
    assert!(!restore_toast(&m));
    assert!(!m.can_undo());
}

// ---- Note PX: a crash restore keeps the sidecar's hash records.

/// Catches a restore that puts the crashed document's older tables over the ones the open took from
/// `_sdc/generated.json` (the readable copy; the getters read the sidecar first, so this looks at the text), and one
/// that keeps the live export folder instead of the recovered one.
#[test]
fn crash_edits_keep_the_sidecars_hashes() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc-project.toml");
    let saved =
        "[project]\nexport_folder = 'D:\\before'\ncs_pbr_sha256 = { \"a.json\" = \"old\" }\n";
    let crashed = format!(
        "{}\n[[sets]]\nid = 'landscape/rock01'\nroughness_scale = 0.5\n",
        saved.replace("before", "after")
    );
    std::fs::write(&file, saved).unwrap();
    age(&file, 86_400);
    std::fs::create_dir_all(root.join("_sdc")).unwrap();
    std::fs::write(
        root.join("_sdc/generated.json"),
        r#"{"cs_pbr_sha256":{"a.json":"new","b.json":"b"},"last_json_sha256":"L"}"#,
    )
    .unwrap();
    let rec = crash(&file, &crashed);
    let mut m = open(root);
    assert!(restore_toast(&m));
    let has_hashes = |text: &str| {
        text.contains("\"new\"")
            && text.contains("\"b.json\"")
            && text.contains("last_json_sha256 = \"L\"")
            && !text.contains("\"old\"")
    };
    let restored = sets_text(&m);
    assert!(has_hashes(&restored), "{restored}");
    assert!(restored.contains("roughness_scale = 0.5"), "{restored}");
    assert!(restored.contains("after"), "{restored}");
    assert!(m.sets_doc.as_ref().unwrap().user_dirty());

    m.undo();
    let undone = sets_text(&m);
    assert!(has_hashes(&undone), "{undone}");
    assert!(!undone.contains("roughness_scale"), "{undone}");
    m.redo();
    assert_eq!(sets_text(&m), restored);
    m.save().unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), restored);
    assert!(!m.is_dirty());
    assert!(!rec.exists(), "Save wrote the recovered edits");
}

/// A recovery that differs from the document by its older hash tables alone restores nothing and leaves the document
/// clean. Catches a restore that writes the tables back and leaves the document marked unsaved.
#[test]
fn a_recovery_with_only_older_hashes_restores_nothing() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc-project.toml");
    let saved = "[project]\ncs_pbr_sha256 = { \"a.json\" = \"new\" }\n";
    std::fs::write(&file, saved).unwrap();
    age(&file, 86_400);
    std::fs::create_dir_all(root.join("_sdc")).unwrap();
    std::fs::write(
        root.join("_sdc/generated.json"),
        r#"{"cs_pbr_sha256":{"a.json":"new"}}"#,
    )
    .unwrap();
    crash(&file, &saved.replace("new", "old"));
    let m = open(root);
    assert_eq!(sets_text(&m), saved);
    assert!(!m.is_dirty());
    assert!(!restore_toast(&m));
    assert!(!m.can_undo());
}

/// A newest recovery with nothing to restore once the sidecar's records are in it is discarded alone, and the older
/// backup with a real edit is offered in the same load: a Save removes every indexed recovery, unseen ones included.
/// Catches a comparison made with the crashed document's own older hashes, and one that puts the records into an
/// empty recovery, which is then no longer empty.
#[test]
fn a_newest_sets_recovery_with_only_older_hashes_leaves_the_older_edit() {
    let saved = "[project]\ncs_pbr_sha256 = { \"a.json\" = \"new\" }\n\n[[sets]]\nid = 'landscape/rock01'\n";
    let hashes = saved.replace("new", "old");
    for (name, newest) in [
        ("older hashes", hashes.clone()),
        (
            "and a retired key",
            format!("{hashes}lock_cubemap = true\n"),
        ),
        ("a nan", hashes.clone()),
    ] {
        // A nan is no other number, itself included.
        let nan = if name == "a nan" {
            "coat_strength = nan\nparams = [1.0, { x = nan }]\n"
        } else {
            ""
        };
        let (saved, newest) = (format!("{saved}{nan}"), format!("{newest}{nan}"));
        let hashes = format!("{hashes}{nan}");
        let d = tempfile::tempdir().unwrap();
        let root = mod_folder(d.path());
        let file = root.join("sdc-project.toml");
        std::fs::write(&file, saved).unwrap();
        age(&file, 86_400);
        std::fs::create_dir_all(root.join("_sdc")).unwrap();
        std::fs::write(
            root.join("_sdc/generated.json"),
            r#"{"cs_pbr_sha256":{"a.json":"new"}}"#,
        )
        .unwrap();
        crash(&file, &format!("{hashes}roughness_scale = 0.5\n"));
        let newest = crash(&file, &newest);
        let mut m = open(root.clone());
        assert!(
            sets_text(&m).contains("roughness_scale = 0.5"),
            "{name}: the older edit is offered in this load: {}",
            sets_text(&m)
        );
        assert!(restore_toast(&m), "{name}");
        assert!(!newest.exists(), "{name}: discarded");
        edit_sets(&mut m);
        m.save().unwrap();
        drop(m);
        let again = sets_text(&open(root));
        assert!(again.contains("roughness_scale = 0.5"), "{name}: {again}");
        assert!(again.contains("\"new\""), "{name}: {again}");
        assert!(!again.contains("\"old\""), "{name}: {again}");
    }
}

/// The same recovery beside a real one of `sdc.toml`: the step changes the pair, so nothing puts the sets document's
/// flags back. Catches a sets document marked unsaved for its records alone.
#[test]
fn older_hashes_leave_the_sets_document_clean_beside_a_files_restore() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let (files, sets) = (root.join("sdc.toml"), root.join("sdc-project.toml"));
    let saved = "[project]\ncs_pbr_sha256 = { \"a.json\" = \"new\" }\n";
    std::fs::write(&files, ORIGINAL).unwrap();
    std::fs::write(&sets, saved).unwrap();
    age(&files, 86_400);
    age(&sets, 86_400);
    std::fs::create_dir_all(root.join("_sdc")).unwrap();
    std::fs::write(
        root.join("_sdc/generated.json"),
        r#"{"cs_pbr_sha256":{"a.json":"new"}}"#,
    )
    .unwrap();
    crash(&files, CRASHED);
    crash(&sets, &saved.replace("new", "old"));
    let m = open(root);
    assert_eq!(text(&m), CRASHED);
    assert!(restore_toast(&m));
    assert_eq!(sets_text(&m), saved);
    let doc = m.sets_doc.as_ref().unwrap();
    assert!(!doc.is_dirty() && !doc.user_dirty());
}

/// The hash table of `a_newest_sets_recovery_with_only_older_hashes_leaves_the_older_edit` in every spelling TOML has
/// for it, in the saved document and in the crashed ones.
const SPELLINGS: [(&str, &str); 4] = [
    (
        "standard",
        "[project.cs_pbr_sha256]\n\"a.json\" = \"HASH\"\n",
    ),
    (
        "standard with a note",
        "[project.cs_pbr_sha256]\n# keep this note\n\"a.json\" = \"HASH\"\n",
    ),
    ("dotted", "[project]\ncs_pbr_sha256.\"a.json\" = \"HASH\"\n"),
    (
        "inline",
        "[project]\ncs_pbr_sha256 = { \"a.json\" = \"HASH\" }\n",
    ),
];
const ROCK: &str = "\n[[sets]]\nid = 'landscape/rock01'\n";

/// `sdc-project.toml` = `saved`, a sidecar that records `a.json` as "new", then one crash per text, oldest first.
fn crashed_sets(dir: &Path, saved: &str, crashes: &[&str]) -> (PathBuf, PathBuf) {
    let root = mod_folder(dir);
    let file = root.join("sdc-project.toml");
    std::fs::write(&file, saved).unwrap();
    age(&file, 86_400);
    std::fs::create_dir_all(root.join("_sdc")).unwrap();
    std::fs::write(
        root.join("_sdc/generated.json"),
        r#"{"cs_pbr_sha256":{"a.json":"new"}}"#,
    )
    .unwrap();
    let mut newest = PathBuf::new();
    for text in crashes {
        newest = crash(&file, text);
    }
    (root, newest)
}

/// Catches a comparison of the texts, and one made after the records were written into them: a record that is replaced
/// is spelled inline and loses the comments of its table, one that is equal keeps both.
#[test]
fn older_hashes_are_nothing_to_restore_however_the_table_is_spelled() {
    for (saved_as, saved) in SPELLINGS {
        for (crashed_as, crashed) in SPELLINGS {
            let case = format!("saved {saved_as}, crashed {crashed_as}");
            let d = tempfile::tempdir().unwrap();
            let hashes = format!("{}{ROCK}", crashed.replace("HASH", "old"));
            let (root, newest) = crashed_sets(
                d.path(),
                &format!("{}{ROCK}", saved.replace("HASH", "new")),
                &[&format!("{hashes}roughness_scale = 0.5\n"), &hashes],
            );
            let mut m = open(root.clone());
            assert!(
                sets_text(&m).contains("roughness_scale = 0.5"),
                "{case}: {}",
                sets_text(&m)
            );
            assert!(!newest.exists(), "{case}: discarded");
            edit_sets(&mut m);
            m.save().unwrap();
            drop(m);
            let again = sets_text(&open(root));
            assert!(again.contains("roughness_scale = 0.5"), "{case}: {again}");
            assert!(
                again.contains("\"new\"") && !again.contains("\"old\""),
                "{case}: {again}"
            );
        }
    }
}

/// One character of a value beside the records is an edit. Catches a comparison that drops more than the records.
#[test]
fn one_character_beside_the_hashes_is_offered() {
    for (spelled, table) in SPELLINGS {
        let d = tempfile::tempdir().unwrap();
        let saved = format!("{table}{ROCK}roughness_scale = 0.5\n");
        let (root, newest) = crashed_sets(
            d.path(),
            &saved.replace("HASH", "new"),
            &[&saved.replace("HASH", "old").replace("0.5", "0.6")],
        );
        let m = open(root);
        assert!(restore_toast(&m), "{spelled}: {}", sets_text(&m));
        assert!(newest.exists(), "{spelled}");
        assert!(sets_text(&m).contains("roughness_scale = 0.6"), "{spelled}");
        assert!(!sets_text(&m).contains("\"old\""), "{spelled}");
    }
}

/// The order of the sets is the user's. Catches a comparison that takes them as a map of ids.
#[test]
fn a_reordered_set_is_offered() {
    let d = tempfile::tempdir().unwrap();
    let project = "[project]\ncs_pbr_sha256 = { \"a.json\" = \"new\" }\n";
    let other = "\n[[sets]]\nid = 'landscape/other'\n";
    let crashed = format!("{project}{other}{ROCK}");
    let (root, _) = crashed_sets(d.path(), &format!("{project}{ROCK}{other}"), &[&crashed]);
    let m = open(root);
    assert!(restore_toast(&m));
    assert_eq!(sets_text(&m), crashed);
}

/// The window edits no comment and no empty `[project]` header, so a newest backup that differs by those alone is
/// discarded and the older edit offered. Catches a comparison that counts either.
#[test]
fn a_comment_or_an_empty_header_is_nothing_to_restore() {
    for (name, saved, newest, side) in [
        ("comment line", "# note 1\n", "# note 2\n", "{}"),
        ("header comment", "[project] # a\n", "[project] # b\n", "{}"),
        (
            "no header",
            "",
            "[project.cs_pbr_sha256]\n\"a.json\" = \"old\"\n",
            r#"{"cs_pbr_sha256":{}}"#,
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let (root, rec) = crashed_sets(
            d.path(),
            &format!("{saved}{ROCK}"),
            &[
                &format!("{saved}{ROCK}roughness_scale = 0.5\n"),
                &format!("{newest}{ROCK}"),
            ],
        );
        std::fs::write(root.join("_sdc/generated.json"), side).unwrap();
        let m = open(root);
        assert!(!rec.exists(), "{name}: discarded");
        assert!(
            sets_text(&m).contains("roughness_scale = 0.5"),
            "{name}: {}",
            sets_text(&m)
        );
    }
}

// ---- Note RS3: a crash's text the check refuses.

const REPAIRED: &str = "[[sets]]\nid = \"landscape/rock01\"\n";

/// Catches a Save, an Overwrite or the Save of a later session that deletes crash edits nothing could restore, and a load
/// that says nothing about them.
#[test]
fn a_recovery_that_cannot_be_restored_outlives_every_save() {
    let inline = "sets = [{ id = \"landscape/rock01\", roughness_scale = 0.5 }]\n";
    let cases = [
        ("sdc-project.toml", inline, "\"sets\""),
        ("sdc-project.toml", "[project]\nno_set = 7\n", "\"no_set\""),
        ("sdc-project.toml", "sets = = cut off", "TOML"),
        ("sdc.toml", "target = = cut off", "TOML"),
    ];
    for ((name, crash_text, why), overwrite) in
        cases.into_iter().flat_map(|c| [(c, false), (c, true)])
    {
        let case = format!("{crash_text} {overwrite}");
        let d = tempfile::tempdir().unwrap();
        let root = mod_folder(d.path());
        let sets = root.join("sdc-project.toml");
        std::fs::write(&sets, REPAIRED).unwrap();
        let file = root.join(name);
        std::fs::write(&file, "broken = = 1\n").unwrap();
        age(&file, 86_400);
        let rec = crash(&file, crash_text);
        let mut m = open(root.clone());
        let named = rec.file_name().unwrap().to_string_lossy().into_owned();
        let shown = banner(&m);
        let line = shown.lines().find(|l| l.contains(&named)).unwrap_or("");
        assert!(line.contains(why), "{case}: {shown}");
        assert!(!shown.contains("come back"), "{case}: {shown}");
        let repaired = if file == sets { REPAIRED } else { ORIGINAL };
        std::fs::write(&file, repaired).unwrap();
        m.reload_documents();
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert!(!restore_toast(&m), "{case}");
        let edit = |m: &mut AppModel| {
            if file == sets {
                edit_sets(m);
            } else {
                m.set_target(engine::config::Target::Cs);
            }
        };
        edit(&mut m);
        if overwrite {
            std::fs::write(&file, format!("{repaired}# external\n")).unwrap();
            assert_eq!(m.save(), Err(sdc_gui::project::SaveError::ChangedOnDisk));
            let kind = if file == sets {
                DocKind::Project
            } else {
                DocKind::SdcToml
            };
            m.resolve_external_change(kind, true);
        } else {
            m.save().unwrap();
        }
        assert!(!m.is_dirty(), "{case}");
        let kept = || std::fs::read_to_string(&rec).unwrap_or_default();
        assert_eq!(kept(), crash_text, "{case}");
        let said = warnings(&m);
        let line = |w: &&String| w.starts_with(&named) && w.contains(why);
        assert_eq!(said.iter().filter(line).count(), 1, "{case}: {said:?}");

        drop(m);
        let mut m = open(root.clone());
        m.edit_docs("another edit", None, false, |p, s| {
            p.set_target(engine::config::Target::Vanilla);
            s.set_json_name(Some("later"));
        });
        m.save().unwrap();
        assert_eq!(kept(), crash_text, "{case}: the next session");
    }
}

/// Catches a recovery nothing could restore that hides an older one with edits, which the next Save would delete.
#[test]
fn a_recovery_that_cannot_be_restored_does_not_hide_an_older_one() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc-project.toml");
    std::fs::write(&file, REPAIRED).unwrap();
    age(&file, 86_400);
    crash(&file, &format!("{REPAIRED}roughness_scale = 0.5\n"));
    let newest = crash(
        &file,
        "sets = [{ id = \"landscape/rock01\", created = true }]\n",
    );
    let mut m = open(root);
    assert!(
        sets_text(&m).contains("roughness_scale = 0.5"),
        "{}",
        sets_text(&m)
    );
    assert!(restore_toast(&m));
    m.save().unwrap();
    assert!(newest.exists());
}

/// Catches a protection that rests on the index alone: while another program keeps it from being written, the record stays,
/// and a reload after a save would pass over the file as older than the document. Two of them: catches one that is
/// remembered in the place of the other, and so deleted by the first Save after the index is free.
#[cfg(windows)]
#[test]
fn recoveries_that_stay_recorded_are_kept_by_the_session() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc-project.toml");
    std::fs::write(&file, REPAIRED).unwrap();
    age(&file, 86_400);
    let texts = ["[project]\norder = 7\n", "[project]\norder = 8\n"];
    for text in texts {
        crash(&file, text);
    }
    let kept = || texts.map(|t| holding(&root, t).len());
    assert_eq!(kept(), [1, 1], "guard");
    let index = file.with_file_name("sdc-project.toml.recovery.index.json");
    let held = std::fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&index)
        .unwrap();
    let mut m = open(root.clone());
    edit_sets(&mut m);
    m.save().unwrap();
    assert_eq!(kept(), [1, 1], "the save after the load");
    let again = |m: &mut AppModel, name: &str| {
        m.reload_documents();
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.edit_docs("an edit", None, false, |_, s| s.set_json_name(Some(name)));
        m.save().unwrap();
        assert_eq!(kept(), [1, 1], "the save after the reload {name}");
    };
    again(&mut m, "locked");
    drop(held);
    again(&mut m, "free");
    assert!(!index.exists(), "let go of once the index can be written");
}

/// The toast's Undo removes the recoveries behind the restored one too. Catches one that takes along those that can't be
/// restored while the index can't be written, so that their records are still in it.
#[cfg(windows)]
#[test]
fn the_toast_undo_keeps_the_recoveries_that_cannot_be_restored() {
    use std::os::windows::fs::OpenOptionsExt;
    let lock = |path: &Path, share: u32| {
        let mut o = std::fs::File::options();
        o.read(true).share_mode(share).open(path).unwrap()
    };
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc-project.toml");
    std::fs::write(&file, REPAIRED).unwrap();
    age(&file, 86_400);
    let refused = ["[project]\norder = 7\n", "[project]\norder = 8\n"];
    for text in refused {
        crash(&file, text);
    }
    let newest = crash(&file, &format!("{REPAIRED}roughness_scale = 0.5\n"));
    let index = lock(
        &file.with_file_name("sdc-project.toml.recovery.index.json"),
        1,
    );
    let held = lock(&newest, 0);
    let mut m = open(root.clone());
    let restored = |m: &AppModel| sets_text(m).contains("roughness_scale = 0.5");
    drop(held);
    m.open_folder(root.clone());
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(restored(&m), "guard: the newest is restored");
    m.undo_crash_restore();
    assert!(
        !newest.exists(),
        "guard: the Undo discards what it took back"
    );
    let kept = refused.map(|t| holding(&root, t).len());
    assert_eq!(kept, [1, 1]);
    drop(index);
}

/// Both project files with Windows line ends: a Save keeps them, a restart finds nothing changed and offers nothing,
/// and a crash's text restores and saves the same way.
#[test]
fn windows_line_ends_survive_save_restart_and_recovery() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    let sets = root.join("sdc-project.toml");
    std::fs::write(&file, "target = \"vanilla\"\r\n").unwrap();
    std::fs::write(&sets, "# mine\r\n[project]\r\n").unwrap();
    let read = |p: &Path| std::fs::read_to_string(p).unwrap();
    let toml = |target: &str| format!("target = \"{target}\"\r\n");
    let project = "# mine\r\n[project]\r\ntarget_mod = \"a\"\r\n";

    let mut m = open(root.clone());
    m.edit_docs("t", None, true, |p, s| {
        p.set_target(engine::config::Target::Cs);
        s.set_target_mod(Some(Path::new("a")));
    });
    m.save().unwrap();
    assert_eq!(read(&file), toml("cs"));
    assert_eq!(read(&sets), project);
    assert!(!m.is_dirty());

    let mut m = open(root.clone());
    assert!(!m.is_dirty() && !restore_toast(&m), "{:?}", warnings(&m));
    let rec = crash(&file, "target = \"vanilla\"\n");
    age(&file, 86_400);
    age(&sets, 86_400);
    m = open(root);
    assert!(restore_toast(&m), "{:?}", warnings(&m));
    m.save().unwrap();
    assert_eq!(read(&file), toml("vanilla"));
    assert_eq!(read(&sets), project);
    assert!(!rec.exists());
    m.set_target(engine::config::Target::Cs);
    m.save().unwrap();
    assert_eq!(read(&file), toml("cs"));
}

/// Note SH3: a recovery that holds the document's text is removed, however the file spells that text.
#[test]
fn an_old_recovery_with_the_text_of_a_windows_file_is_removed() {
    let mut left = vec![];
    for doc in [
        "target = \"cs\"\r\n",
        "target = \"cs\"",
        "\u{feff}target = \"cs\"\n",
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = mod_folder(d.path());
        let file = root.join("sdc.toml");
        let rec = crash(&file, "target = \"cs\"\n");
        age(&rec, 1000);
        std::fs::write(&file, doc).unwrap();
        let m = open(root);
        assert!(!m.is_dirty() && !restore_toast(&m), "{doc:?}");
        if rec.exists() {
            left.push(format!("{doc:?}: {:?}", warnings(&m)));
        }
    }
    assert!(left.is_empty(), "{left:#?}");
}

#[test]
fn the_final_comment_is_compared_as_save_writes_it() {
    use sdc_gui::crash_log::{kind_of, Recovery};
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("sdc.toml");
    std::fs::write(&file, "\u{feff}target = \"cs\"\r\n# note").unwrap();
    let changed = "target = \"cs\"\n# notes\n";
    assert_eq!(
        kind_of(&file, changed, None),
        Recovery::Pending(changed.into())
    );
    assert_eq!(
        kind_of(&file, "target = \"cs\"\n# note\n", None),
        Recovery::Empty
    );
}

#[test]
fn only_a_changed_final_comment_is_an_unsaved_edit() {
    for (comment, changed) in [("note", false), ("notes", true)] {
        let d = tempfile::tempdir().unwrap();
        let root = mod_folder(d.path());
        let file = root.join("sdc.toml");
        let rec = crash(&file, &format!("target = \"cs\"\n# {comment}\n"));
        age(&rec, 1000);
        std::fs::write(&file, "target = \"cs\"\n# note").unwrap();
        let m = open(root);
        assert!(!m.is_dirty() && !restore_toast(&m));
        assert_eq!(rec.exists(), changed, "{:?}", warnings(&m));
        assert_eq!(
            warnings(&m)
                .iter()
                .filter(|w| w.contains("sdc.toml.recovery"))
                .count(),
            usize::from(changed)
        );
    }
}

/// One message with their number for a file with many recoveries that can't be read, not one for each.
#[cfg(windows)]
#[test]
fn many_unread_recoveries_of_a_file_are_one_message() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, ORIGINAL).unwrap();
    age(&file, 86_400);
    for i in 0..10 {
        crash(&file, &format!("# edit {i}\n"));
    }
    let held: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| std::fs::read(p).is_ok_and(|b| b.starts_with(b"# edit ")))
        .map(|p| {
            std::fs::File::options()
                .read(true)
                .share_mode(0)
                .open(p)
                .unwrap()
        })
        .collect();
    assert_eq!(held.len(), 10, "premise");
    let names: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("sdc.toml.recovery") && !n.ends_with(".json"))
        .collect();
    let m = open(root);
    let said = warnings(&m);
    let toast: Vec<_> = m
        .messages
        .toasts()
        .iter()
        .map(|t| t.text.as_str())
        .collect();
    assert!(
        toast
            .iter()
            .any(|t| t.contains("see Messages") && !t.contains("sdc.toml.recovery.")),
        "{toast:?}"
    );
    let unread: Vec<_> = said
        .iter()
        .filter(|t| t.contains("could not be read"))
        .collect();
    assert_eq!(unread.len(), 1, "{said:?}");
    assert!(
        unread[0].starts_with("10 recovery files of sdc.toml"),
        "{said:?}"
    );
    assert!(
        names.iter().all(|n| unread[0].contains(n.as_str())),
        "{said:?}"
    );
}

/// A recovery the first look could not read and a second one restored is not reported as left out.
#[cfg(windows)]
#[test]
fn a_recovery_the_second_look_restored_is_not_reported_unread() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, ORIGINAL).unwrap();
    age(&file, 86_400);
    crash(&file, "target = = broken\n");
    let newest = crash(&file, CRASHED);
    let index = root.join("sdc.toml.recovery.index.json");
    let held = std::sync::Arc::new(std::sync::Mutex::new(Some(
        std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(&newest)
            .unwrap(),
    )));
    let h = held.clone();
    // Let go while the older one, which can't be restored, leaves the index.
    let _hook = engine::publish::on_after_publish(&index, move || {
        h.lock().unwrap().take();
    });
    let m = open(root);
    assert_eq!(text(&m), CRASHED, "premise: the second look restored it");
    let said = warnings(&m);
    assert!(
        !said.iter().any(|t| t.contains("could not be read")),
        "{said:?}"
    );
}

/// Note SY1: one with nothing to restore that the load never looked at, older than the file, goes as quietly.
#[test]
fn an_older_recovery_with_nothing_to_restore_goes_without_a_warning() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc-project.toml");
    std::fs::write(&file, ROCK).unwrap();
    let rec = crash(&file, &format!("# a comment\n{ROCK}"));
    age(&rec, 86_400);
    let m = open(root);
    assert!(!rec.exists(), "removed");
    assert!(warnings(&m).is_empty(), "{:?}", warnings(&m));
}

#[test]
fn reloads_that_drop_the_restore_step_dismiss_its_undo_notice() {
    let notices = ["settings", "project", "both", "hand edit"].map(|route| {
        let d = tempfile::tempdir().unwrap();
        let (mut m, _, rec) = crashed_both(d.path(), ORIGINAL, ORIGINAL, SETS_CRASHED);
        assert!(restore_toast(&m));
        match route {
            "settings" => m.resolve_external_change(DocKind::SdcToml, false),
            "project" => m.resolve_external_change(DocKind::Project, false),
            "both" => m.resolve_rename_conflict(false),
            _ => {
                std::fs::write(m.root.as_ref().unwrap().join("sdc.toml"), CRASHED).unwrap();
                assert_eq!(m.check_sources(), 1);
            }
        }
        idle(&mut m);
        assert!(!m.can_undo(), "{route}");
        assert!(rec.exists(), "{route}");
        restore_toast(&m)
    });
    assert_eq!(notices, [false; 4]);
}

#[test]
fn saving_after_a_single_reload_retires_the_other_files_named_alternative() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let file = root.join("sdc.toml");
    std::fs::write(&file, ORIGINAL).unwrap();
    age(&file, 86_400);
    let older = "# older\ntarget = \"cs\"\n";
    crash(&file, older);
    let chosen = crash(&file, CRASHED);
    let index = root.join("sdc.toml.recovery.index.json");
    let mut m = open(root.clone());
    assert_eq!(text(&m), CRASHED);
    assert!(restore_toast(&m));
    m.resolve_external_change(DocKind::Project, false);
    idle(&mut m);
    assert!(!restore_toast(&m) && !m.can_undo());
    assert!(std::fs::read_to_string(&index)
        .unwrap()
        .contains(&engine::publish::sha256_hex(older.as_bytes())));
    m.save().unwrap();
    assert_eq!(std::fs::read_to_string(file).unwrap(), CRASHED);
    assert!(!chosen.exists());
    assert_eq!(holding(&root, older).len(), 1);
    assert!(!index.exists(), "the named alternative stayed indexed");
}

#[cfg(windows)]
#[test]
fn rotation_retry_does_not_claim_a_later_copy_at_the_plain_name() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let (mut m, file, _) = crashed(d.path(), ORIGINAL, CRASHED);
    let newer = crash(&file, "# another crash\n");
    let dated = file_holding(&file, CRASHED);
    let held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&newer)
        .unwrap();
    m.save().unwrap();
    drop(held);
    crash(&file, CRASHED);
    m.set_target(engine::config::Target::Vanilla);
    m.save().unwrap();
    assert_eq!(std::fs::read_to_string(newer).unwrap(), CRASHED);
    assert_eq!(std::fs::read_to_string(dated).unwrap(), CRASHED);
    let index = file.with_file_name("sdc.toml.recovery.index.json");
    assert!(std::fs::read_to_string(index)
        .unwrap()
        .contains(&engine::publish::sha256_hex(CRASHED.as_bytes())));
}
