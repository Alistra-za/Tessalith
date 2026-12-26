//! Note FC12: Cancel on an open keeps the previous project, its selection and its undo history (supersedes AG92/AG93's
//! reset); a config error keeps the undo history with the failed edit on top (supersedes BN1's clear); the header's
//! Undo / Redo name the history they act on (CI23, now labelled).
use crate::support;
use engine::config::Target;
use sdc_gui::model::Selection;
use sdc_gui::ui::header::undo_button;
use sdc_gui::ui::meshes::UndoTarget;
use std::time::Duration;
use support::{mod_folder, opened};

#[test]
fn cancel_keeps_the_previous_project() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let first = m.root.clone().unwrap();
    m.set_target(Target::Vanilla);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.save().unwrap();
    let key = m.items[0].key.clone();
    m.select_item(&key);
    let (steps, label) = (m.history.undo.len(), m.undo_label().map(String::from));
    assert!(steps > 0 && label.is_some());

    let od = tempfile::tempdir().unwrap();
    m.open_folder(mod_folder(od.path()));
    assert_eq!(
        m.cancel_open_hover(),
        "Stops opening and goes back to the previous folder, with its selection and undo history. The undo history goes if a project file changed meanwhile."
    );
    m.cancel_open();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.root.as_ref(), Some(&first));
    assert_eq!(m.selection, Selection::Item(key));
    assert_eq!(m.history.undo.len(), steps, "the undo history is kept");
    assert_eq!(m.undo_label().map(String::from), label);
    assert_eq!(m.target, Target::Vanilla);
    // The kept step still undoes.
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.target, Target::Cs);
}

/// Note PV: a file another program replaced while the other folder was opening is not what the old steps were made on.
/// Catches an Undo that puts the old text over it, which the next Save writes without a question.
#[test]
fn cancel_leaves_no_undo_over_a_file_that_changed_meanwhile() {
    for (name, text) in [
        ("sdc.toml", "schema_version = 9\n"),
        ("sdc.toml", "target = \"cs\"\n# another program's\n"),
        ("sdc-project.toml", "# another program's\n"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened(d.path());
        let first = m.root.clone().unwrap();
        m.set_target(Target::Vanilla);
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.save().unwrap();
        let od = tempfile::tempdir().unwrap();
        m.open_folder(mod_folder(od.path()));
        let file = first.join(name);
        std::fs::write(&file, text).unwrap();
        m.cancel_open();
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!(m.root.as_ref(), Some(&first));
        m.undo();
        assert!(m.wait_idle(Duration::from_secs(60)));
        let _ = m.save();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "{name}");
        assert!(!m.can_undo() && !m.can_redo(), "{name}");
    }
}

/// Note PV: hashes that another window recorded in `_sdc/generated.json` meanwhile are in no step. Catches a comparison
/// of the loaded documents, which take them.
#[test]
fn cancel_keeps_the_undo_when_only_the_recorded_hashes_changed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let first = m.root.clone().unwrap();
    m.set_target(Target::Vanilla);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.save().unwrap();
    let od = tempfile::tempdir().unwrap();
    m.open_folder(mod_folder(od.path()));
    let side = first.join("_sdc/generated.json");
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    std::fs::write(&side, r#"{"last_json_sha256":"ab"}"#).unwrap();
    m.cancel_open();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let recorded = |m: &sdc_gui::model::AppModel| {
        let text = m.sets_doc.as_ref().unwrap().text();
        text.contains("last_json_sha256 = \"ab\"")
    };
    assert!(recorded(&m), "premise");
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.target, Target::Cs);
    assert!(recorded(&m), "the record is outside the step");
}

/// Note FC14 (final review, minor): the folder Cancel goes back to finds a crash `.recovery` file, so the re-open pushes
/// its `Restore crash edits` step. That history is kept (it matches the documents), so the toast's Undo takes back the
/// restore, never the older `Mode` step it would otherwise have matched.
#[test]
fn a_crash_restore_on_the_cancel_reopen_keeps_its_history() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_target(Target::Vanilla);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.save().unwrap();
    let toml = m.root.clone().unwrap().join("sdc.toml");
    let saved = std::fs::read_to_string(&toml).unwrap();
    let od = tempfile::tempdir().unwrap();
    m.open_folder(mod_folder(od.path()));
    // Written as the panic hook writes it (indexed, Note LY).
    let (rec, _) =
        sdc_gui::crash_log::write_recovery_one(&toml, &format!("{saved}\n# kept by the crash\n"))
            .unwrap();
    m.cancel_open();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.undo_label(), Some("Restore crash edits"));
    m.undo_crash_restore();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.target, Target::Vanilla, "the Mode step is not undone");
    assert!(!rec.exists(), "the toast's Undo drops the recovery file");
    assert_eq!(m.project.as_ref().unwrap().text(), saved);
}

/// Both folders have crash edits. Cancel goes back to the first, which restores its own: the notice of the cancelled one
/// goes, and the new one takes back the restore of its own folder. Catches a notice left on screen whose Undo deletes the
/// recovery file of another folder.
#[test]
fn cancel_takes_the_restore_notice_of_the_cancelled_folder_away() {
    use sdc_gui::model::messages::ToastAction;
    let notices = |m: &sdc_gui::model::AppModel| -> Vec<u64> {
        let of =
            |t: &&sdc_gui::model::messages::Toast| t.action == Some(ToastAction::UndoCrashRestore);
        m.messages
            .toasts()
            .iter()
            .filter(of)
            .map(|t| t.id)
            .collect()
    };
    let crash = |root: &std::path::Path| {
        let toml = root.join("sdc.toml");
        sdc_gui::crash_log::write_recovery_one(&toml, "target = \"vanilla\"\n")
            .unwrap()
            .0
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.save().unwrap();
    let first = m.root.clone().unwrap();
    let od = tempfile::tempdir().unwrap();
    let other = mod_folder(od.path());
    let theirs = crash(&other);
    m.open_folder(other);
    let cancelled = notices(&m);
    assert_eq!(cancelled.len(), 1, "premise: the other folder restored");
    let own = crash(&first);
    m.cancel_open();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.undo_label(), Some("Restore crash edits"), "premise");
    let left = notices(&m);
    assert!(
        left.len() == 1 && left != cancelled,
        "{cancelled:?}, then {left:?}"
    );
    m.undo_crash_restore();
    assert!(!own.exists() && theirs.exists());
}

/// Fix round 1 (6a): "Don't save" drops the edits and their steps before the open starts, so Cancel brings back no
/// step whose state is gone.
#[test]
fn cancel_after_dont_save_brings_back_no_dropped_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let first = m.root.clone().unwrap();
    m.set_target(Target::Vanilla);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m.can_undo());
    let od = tempfile::tempdir().unwrap();
    m.resolve_open_unsaved(mod_folder(od.path()), false);
    m.cancel_open();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.root.as_ref(), Some(&first));
    assert!(
        !m.can_undo() && !m.can_redo(),
        "the dropped edit's step is gone"
    );
    assert_eq!(m.target, Target::Cs, "the edit was dropped");
}

#[test]
fn a_completed_open_replaces_the_history() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_target(Target::Vanilla);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.save().unwrap();
    let od = tempfile::tempdir().unwrap();
    m.open_folder(mod_folder(od.path()));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(!m.can_undo(), "another folder starts with its own history");
    assert_eq!(m.selection, Selection::None);
}

#[test]
fn a_config_error_keeps_undo() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_target(Target::Vanilla);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let good = m.project.as_ref().unwrap().text();
    m.edit_docs("Set schema", None, true, |p, _| {
        p.restore(&format!("schema_version = 9\n{}", p.text()))
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m.project.as_ref().unwrap().read_only());
    assert_eq!(m.dialog, None);
    assert_eq!(m.undo_label(), Some("Set schema"), "the history is kept");
    // Undo takes the edit back: the document is usable again, as it was before the edit.
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let p = m.project.as_ref().unwrap();
    assert!(!p.read_only());
    assert_eq!(p.text(), good);
    assert_eq!(m.banner, None);
    assert_eq!(m.dialog, None);
    assert_eq!(m.undo_label(), Some("Mode"), "the earlier step is there");
    assert_eq!(m.redo_label(), Some("Set schema"));
}

/// A fault no edit made (put into `sdc.toml` without a step) stops a plain re-plan too, and names no step.
#[test]
fn a_config_error_no_edit_started_blames_no_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_target(Target::Vanilla);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let p = m.project.as_mut().unwrap();
    p.restore(&format!("schema_version = 9\n{}", p.text()));
    m.replan();
    assert!(!m.full_plan_pending(), "nothing is planned");
    assert!(m.project.as_ref().unwrap().read_only());
    assert_eq!(m.undo_label(), Some("Mode"));
}

#[test]
fn undo_label_names_the_nif_history() {
    let nif = UndoTarget {
        can_undo: true,
        can_redo: false,
        undo_label: Some("Set shader type".into()),
        redo_label: None,
    };
    let b = undo_button(Some(&nif), true, Some("Mode"));
    assert_eq!(b.text, "Undo NIF edit");
    // E28: the name says whose history it is and the step.
    assert_eq!(b.name, "Undo (NIF edit history): Set shader type");
    assert!(b.enabled);
    assert!(b.hover.contains("NIF edit history"), "{}", b.hover);
    let r = undo_button(Some(&nif), false, Some("Mode"));
    assert_eq!(r.text, "Redo NIF edit");
    assert_eq!(r.name, "Redo (NIF edit history)");
    assert!(!r.enabled);
    // The Textures history: the plain label, the step and the history on hover.
    let b = undo_button(None, true, Some("Mode"));
    assert_eq!(b.text, "Undo");
    assert_eq!(b.name, "Undo: Mode");
    assert!(b.enabled);
    assert!(b.hover.starts_with("Undo: Mode"), "{}", b.hover);
    assert!(b.hover.contains("Textures history"), "{}", b.hover);
    let r = undo_button(None, false, None);
    assert_eq!((r.text.as_str(), r.enabled), ("Redo", false));
    assert_eq!(r.hover, "Nothing to redo");
    assert_eq!(r.name, "Redo");
    // Long steps stay in the name and hover for either direction.
    let long = UndoTarget {
        undo_label: Some("Set the emissive colour of every shape in the mesh".into()),
        can_redo: true,
        redo_label: Some("Set the emissive colour of every shape in the mesh".into()),
        ..nif
    };
    for (undo, verb) in [(true, "Undo"), (false, "Redo")] {
        let b = undo_button(Some(&long), undo, None);
        let step = "Set the emissive colour of every shape in the mesh";
        assert_eq!(b.text, format!("{verb} NIF edit"));
        assert_eq!(b.name, format!("{verb} (NIF edit history): {step}"));
        assert!(b.hover.starts_with(&format!("{verb} NIF edit: {step}")));
    }
}

fn lone_normal(root: &std::path::Path, rel: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::ImageBuffer::from_pixel(16, 16, image::Rgb([128u8, 128, 255]))
        .save(p)
        .unwrap();
}

/// Backlog T36 (Note FP3): the automatic types a cancelled open dropped (the documents were re-read) are recorded
/// again by the folder's next plan; the restored history must not claim it already wrote them.
#[test]
fn cancel_does_not_keep_the_automatic_types_marked_written() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for k in ["a/x_n.png", "a/y_n.png", "a/z_n.png"] {
        lone_normal(&root, k);
    }
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    assert!(m.needs_write() && !m.unsaved());
    let other = d.path().join("other");
    lone_normal(&other, "b/w_n.png");
    assert!(m.request_open(other));
    m.cancel_open();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let text = m.project.as_ref().unwrap().text();
    assert_eq!(text.matches("subtype = \"normal\"").count(), 3, "{text}");
}
