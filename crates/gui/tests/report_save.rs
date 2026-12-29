//! Task 16 (Note LY, spec C11): Save report writes the export it was asked for, to the file the Save dialog chose.
//! The picker thread observes the chosen path as the dialog returns; a file that appears or changes after that is
//! never truncated, and a report for an export that was replaced while the dialog was open is refused.
use crate::support;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use engine::publish::{sha256_hex, Observation};
use sdc_gui::model::bottom::BottomTab;
use sdc_gui::model::picker::{self, Picker, PickerBackend, PickerKind, PickerPurpose, PickerSpec};
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use sdc_gui::ui::drawer::DrawerState;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use support::*;

const REFUSED: &str = "The export changed while the Save dialog was open; save the report again";

/// The drawer's Save dialog spec.
fn save_spec() -> PickerSpec {
    PickerSpec {
        kind: PickerKind::Save {
            file_name: "sdc-report.jsonl",
            filters: &[("JSON Lines", &["jsonl"])],
            dir: None,
        },
        ..PickerSpec::folder()
    }
}

/// A Save dialog that stays open until the test answers it.
struct Held(Mutex<Receiver<Option<PathBuf>>>);

impl PickerBackend for Held {
    fn pick(&self, _: &PickerSpec) -> Option<PathBuf> {
        self.0
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(30))
            .ok()
            .flatten()
    }
}

fn held() -> (Arc<Held>, Sender<Option<PathBuf>>) {
    let (tx, rx) = channel();
    (Arc::new(Held(Mutex::new(rx))), tx)
}

fn drawer(m: AppModel) -> Harness<'static, (AppModel, DrawerState)> {
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1100.0, 500.0))
        .build_ui_state(
            |ui, (m, st): &mut (AppModel, DrawerState)| sdc_gui::ui::bottom::draw(ui, m, st, false),
            (m, DrawerState::default()),
        )
}

/// A ready project exported once and idle, with its Files tab shown.
fn exported(dir: &Path) -> AppModel {
    let mut m = ready_project(dir, &["a"]);
    export_through(&mut m);
    assert!(m.wait_idle(Duration::from_secs(120)), "the export settled");
    assert!(m.export.result.is_some(), "the export ended");
    m.show_tab(BottomTab::Files);
    m
}

/// Start another export of `m`, and check it replaced the drawer's export.
fn export_again(m: &mut AppModel) {
    let before = m.drawer_epoch;
    export_through(m);
    assert_ne!(m.drawer_epoch, before, "a second export started");
}

/// Polls until the Save report worker, if one runs, has answered.
fn settle_report(m: &mut AppModel) {
    let end = Instant::now() + Duration::from_secs(30);
    while m.report_saving {
        assert!(Instant::now() < end, "the report write landed");
        m.poll();
        std::thread::yield_now();
    }
}

fn click_save_report(h: &mut Harness<'_, (AppModel, DrawerState)>) {
    h.run();
    h.get_by_label("Save report…").click();
    h.step();
}

#[track_caller]
fn assert_refused(m: &AppModel, report: &Path) {
    assert!(!report.exists(), "nothing is written");
    assert_eq!(m.status_line, REFUSED);
    assert!(
        m.messages.entries().any(|e| e.text == REFUSED),
        "it is logged"
    );
}

/// The export the dialog was opened for is replaced (and still running) when the answer lands: refused. Once the
/// second export ended, a new Save report from the drawer writes (no over-refusal).
#[test]
fn a_report_for_an_old_run_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let report = d.path().join("report.jsonl");
    let m = exported(d.path());
    let (backend, _) = recording_picker(Some(report.clone()));
    m.picker.set_backend(backend);
    let mut h = drawer(m);
    click_save_report(&mut h);
    let m = &mut h.state_mut().0;
    export_again(m);
    wait_picker(m);
    settle_report(m);
    assert_refused(m, &report);

    assert!(
        m.wait_idle(Duration::from_secs(120)),
        "the second export settled"
    );
    click_save_report(&mut h);
    let m = &mut h.state_mut().0;
    wait_picker(m);
    settle_report(m);
    assert!(report.is_file(), "{}", m.status_line);
    assert!(
        m.status_line.starts_with("Saved report: "),
        "{}",
        m.status_line
    );
}

/// The second export started and ended while the dialog was open: no export runs at delivery, and the changed
/// generation alone refuses.
#[test]
fn a_report_is_refused_after_another_export_ran_while_the_dialog_was_open() {
    let d = tempfile::tempdir().unwrap();
    let report = d.path().join("report.jsonl");
    let m = exported(d.path());
    let (backend, answer) = held();
    m.picker.set_backend(backend);
    let mut h = drawer(m);
    click_save_report(&mut h);
    let m = &mut h.state_mut().0;
    assert!(m.picker.busy(), "the dialog is open");
    export_again(m);
    assert!(
        m.wait_idle(Duration::from_secs(120)),
        "the second export settled"
    );
    assert!(m.export.running.is_none());
    answer.send(Some(report.clone())).unwrap();
    wait_picker(m);
    settle_report(m);
    assert_refused(m, &report);
}

/// A Save report result that carries no observation of its path (it did not come from a Save dialog) writes nothing:
/// a look taken later would move the binding past the dialog's answer.
#[test]
fn a_report_without_the_pickers_observation_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let report = d.path().join("report.jsonl");
    let mut m = AppModel::placeholder(GuiSettings::default());
    let (backend, _) = recording_picker(Some(report.clone()));
    m.picker.set_backend(backend);
    let generation = m.drawer_epoch;
    assert!(m.pick(
        &eframe::egui::Context::default(),
        PickerPurpose::SaveReport { generation },
        PickerSpec::folder()
    ));
    wait_picker(&mut m);
    settle_report(&mut m);
    assert!(!report.exists(), "nothing is written");
    assert!(
        m.status_line.starts_with("Could not write the report"),
        "{}",
        m.status_line
    );
}

/// A dialog that lands while an export runs is refused even when no new export started since its click.
#[test]
fn a_report_is_refused_while_an_export_runs() {
    let d = tempfile::tempdir().unwrap();
    let report = d.path().join("report.jsonl");
    let mut m = AppModel::placeholder(GuiSettings::default());
    let (backend, _) = recording_picker(Some(report.clone()));
    m.picker.set_backend(backend);
    m.export.running = Some(Default::default());
    let generation = m.drawer_epoch;
    assert!(m.pick(
        &eframe::egui::Context::default(),
        PickerPurpose::SaveReport { generation },
        save_spec()
    ));
    wait_picker(&mut m);
    settle_report(&mut m);
    assert_refused(&m, &report);
}

#[test]
fn a_report_never_truncates_a_file_that_appeared() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("report.jsonl");
    std::fs::write(&path, b"theirs").unwrap();
    let e = picker::write_report_file(&path, "report", &Observation::Absent).unwrap_err();
    // FS-C78: the status line names the file; the error is the reason and the retry.
    assert_eq!(e, "a file appeared there; save the report again");
    assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
}

/// FS-C78: a refused save names its file once, in the status line and in its toast, then the reason and the retry.
#[test]
fn a_refused_report_names_its_file_once() {
    let d = tempfile::tempdir().unwrap();
    let report = d.path().join("report.jsonl");
    let mut m = AppModel::placeholder(GuiSettings::default());
    let (backend, _) = recording_picker(Some(report.clone()));
    m.picker.set_backend(backend);
    let generation = m.drawer_epoch;
    assert!(m.pick(
        &eframe::egui::Context::default(),
        PickerPurpose::SaveReport { generation },
        save_spec()
    ));
    let end = Instant::now() + Duration::from_secs(10);
    while m.picker.busy() {
        assert!(Instant::now() < end, "the dialog never closed");
        std::thread::sleep(Duration::from_millis(5));
    }
    // The dialog saw no file there; one appears before the answer is delivered.
    std::fs::write(&report, b"theirs").unwrap();
    assert!(m.poll());
    settle_report(&mut m);
    assert_eq!(std::fs::read(&report).unwrap(), b"theirs");
    let name = report.display().to_string();
    let line = m.status_line.clone();
    assert_eq!(line.matches(name.as_str()).count(), 1, "{line}");
    assert!(
        line.starts_with("Could not write the report to ")
            && line.ends_with("; save the report again"),
        "{line}"
    );
    assert!(
        m.messages.toasts().iter().any(|t| t.text == line),
        "the toast says the same"
    );
}

#[test]
fn a_report_never_replaces_a_file_that_changed_after_the_choice() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("report.jsonl");
    std::fs::write(&path, b"new").unwrap();
    let chosen = Observation::Present {
        sha256: sha256_hex(b"old"),
    };
    let e = picker::write_report_file(&path, "report", &chosen).unwrap_err();
    assert_eq!(e, "it changed after you chose it; save the report again");
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
}

/// FS-C77: a refusal that left the engine's staged file in place says where it is, whatever the reason, and keeps
/// the retry of a change.
#[test]
fn a_refusal_names_the_staged_file_it_left() {
    use engine::publish::{NotWritten, NotWrittenReason};
    let d = tempfile::tempdir().unwrap();
    let staged = d.path().join(".sdc-left.tmp");
    for reason in [
        NotWrittenReason::ChangedDuringExport,
        NotWrittenReason::Unreadable("locked".into()),
    ] {
        let nw = NotWritten {
            path: d.path().join("report.jsonl"),
            reason: reason.clone(),
            disk_sha256: None,
            staged_left: Some(staged.clone()),
        };
        let text = picker::report_refusal(&nw);
        assert!(
            text.contains(&staged.display().to_string()),
            "{reason:?}: {text}"
        );
        assert!(!text.contains("report.jsonl"), "{text}");
        if reason == NotWrittenReason::ChangedDuringExport {
            assert!(text.ends_with("; save the report again"), "{text}");
        }
    }
}

/// A junction at `link` to `target`. It needs no privilege, so any failure fails the test (FS-C84, FS-C87).
#[cfg(windows)]
fn make_junction(link: &Path, target: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .expect("cmd runs");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&made.stdout),
        String::from_utf8_lossy(&made.stderr)
    );
    junction_made(made.status.success(), &said);
}

/// What `mklink /J`'s outcome means for a fixture: made, or the test fails, whatever the failure says (FS-C87).
fn junction_made(success: bool, said: &str) {
    assert!(success, "mklink /J failed: {said}");
}

/// FS-C84: a junction fixture that cannot be made (here its folder is missing) fails the test instead of skipping it.
#[cfg(windows)]
#[test]
#[should_panic(expected = "mklink /J failed")]
fn a_junction_fixture_that_fails_fails_its_test() {
    let d = tempfile::tempdir().unwrap();
    make_junction(&d.path().join("missing").join("link"), d.path());
}

/// FS-C87: `mklink /J` needs no privilege, so a failure that talks about privilege fails the test too; nothing in its
/// text makes a junction fixture skip.
#[test]
#[should_panic(expected = "mklink /J failed")]
fn a_junction_failure_never_skips_whatever_it_says() {
    junction_made(
        false,
        "You do not have sufficient privilege to perform this operation.",
    );
}

/// The engine's text for a link, which a Save report at a link is refused with.
fn link_reason() -> String {
    engine::publish::NotWrittenReason::Link.to_string()
}

/// FS-C75: a report saved through a symbolic link is refused with the engine's link reason, even when the link's
/// target already holds the exact report bytes; the link and its target are kept.
#[cfg(windows)]
#[test]
fn a_report_through_a_link_is_refused_even_with_identical_bytes() {
    let d = tempfile::tempdir().unwrap();
    let (target, link) = (d.path().join("theirs.jsonl"), d.path().join("report.jsonl"));
    let mut m = AppModel::placeholder(GuiSettings::default());
    let text = sdc_gui::ui::drawer::report_text(&m, &link);
    std::fs::write(&target, &text).unwrap();
    if let Err(e) = std::os::windows::fs::symlink_file(&target, &link) {
        assert_eq!(e.raw_os_error(), Some(1314), "{e}");
        eprintln!("skipped: this account cannot create a symbolic link ({e})");
        return;
    }
    let (backend, _) = recording_picker(Some(link.clone()));
    m.picker.set_backend(backend);
    let generation = m.drawer_epoch;
    assert!(m.pick(
        &eframe::egui::Context::default(),
        PickerPurpose::SaveReport { generation },
        save_spec()
    ));
    wait_picker(&mut m);
    settle_report(&mut m);
    assert!(m.status_line.ends_with(&link_reason()), "{}", m.status_line);
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), text);
}

/// FS-C75: the picker thread looks at the chosen entry itself: a junction, live or dangling, is observed as a link,
/// never through it (a live one would read as an unreadable folder, a dangling one as absent).
#[cfg(windows)]
#[test]
fn the_picker_thread_observes_a_link_as_a_link() {
    let d = tempfile::tempdir().unwrap();
    let folder = d.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let (live, dangling) = (d.path().join("live.jsonl"), d.path().join("dangling.jsonl"));
    for (link, target) in [(&live, folder.clone()), (&dangling, d.path().join("gone"))] {
        make_junction(link, &target);
    }
    let p = Picker::new();
    for link in [&live, &dangling] {
        let (backend, _) = recording_picker(Some(link.clone()));
        p.set_backend(backend);
        assert!(p.request(
            &eframe::egui::Context::default(),
            PickerPurpose::SaveReport { generation: 0 },
            None,
            save_spec()
        ));
        let end = Instant::now() + Duration::from_secs(10);
        while p.busy() {
            assert!(Instant::now() < end, "the picker never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
        let got = p.take();
        assert_eq!(
            got[0].observed,
            Some(Observation::Unreadable(link_reason())),
            "{}",
            link.display()
        );
    }
}

/// FS-C75: the write checks the entry too, so a junction put at the path after the dialog's look is refused as a
/// link, whatever the look saw, and kept.
#[cfg(windows)]
#[test]
fn a_report_write_refuses_a_link_put_there_after_the_look() {
    let d = tempfile::tempdir().unwrap();
    let folder = d.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("theirs.txt"), b"theirs").unwrap();
    let link = d.path().join("report.jsonl");
    make_junction(&link, &folder);
    let seen = Observation::Present {
        sha256: sha256_hex(b"x"),
    };
    for observed in [Observation::Absent, seen] {
        let e = picker::write_report_file(&link, "report", &observed).unwrap_err();
        assert_eq!(e, link_reason(), "{observed:?}");
    }
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(std::fs::read(folder.join("theirs.txt")).unwrap(), b"theirs");
}

/// FS-C76: a confirmed replacement whose file was deleted afterwards is refused and not recreated, also when the report
/// is byte for byte the file the dialog saw.
#[test]
fn a_confirmed_report_whose_file_was_deleted_is_not_recreated() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("report.jsonl");
    std::fs::write(&path, b"report").unwrap();
    let chosen = Observation::Present {
        sha256: sha256_hex(b"report"),
    };
    std::fs::remove_file(&path).unwrap();
    let e = picker::write_report_file(&path, "report", &chosen).unwrap_err();
    assert_eq!(e, "it changed after you chose it; save the report again");
    assert!(!path.exists());
}

/// Guards against over-refusal: the file the dialog's replace prompt confirmed is replaced.
#[test]
fn a_report_replaces_the_file_the_dialog_confirmed() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("report.jsonl");
    std::fs::write(&path, b"old").unwrap();
    let chosen = Observation::Present {
        sha256: sha256_hex(b"old"),
    };
    picker::write_report_file(&path, "report", &chosen).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"report");
}

#[test]
fn the_picker_thread_observes_the_chosen_path() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("report.jsonl");
    std::fs::write(&path, b"x").unwrap();
    let p = Picker::new();
    let ask = |purpose, spec| {
        let (backend, _) = recording_picker(Some(path.clone()));
        p.set_backend(backend);
        assert!(p.request(&eframe::egui::Context::default(), purpose, None, spec));
        let end = Instant::now() + Duration::from_secs(10);
        while p.busy() {
            assert!(Instant::now() < end, "the picker never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut got = p.take();
        assert_eq!(got.len(), 1);
        got.remove(0)
    };
    let saved = ask(PickerPurpose::SaveReport { generation: 0 }, save_spec());
    assert_eq!(saved.path.as_deref(), Some(path.as_path()));
    assert_eq!(
        saved.observed,
        Some(Observation::Present {
            sha256: sha256_hex(b"x")
        })
    );
    // Only a Save dialog's result carries an observation.
    let opened = ask(PickerPurpose::OpenFolder, PickerSpec::folder());
    assert_eq!(opened.observed, None);
}

/// FS-C81: a probe of the chosen entry that fails, other than "not found", refuses with the probe's error (the picker
/// observes it as `Unreadable`, the write returns it); nothing falls back to a read through the entry. A link refuses
/// with the link reason; a plain or missing entry leaves the decision to its bytes.
#[test]
fn an_entry_whose_type_cannot_be_told_is_refused() {
    use std::io::{Error, ErrorKind};
    let denied = Err(Error::new(
        ErrorKind::PermissionDenied,
        "the probe was denied",
    ));
    assert_eq!(
        picker::entry_refusal(&denied),
        Some("the probe was denied".to_owned())
    );
    assert_eq!(picker::entry_refusal(&Ok(true)), Some(link_reason()));
    assert_eq!(picker::entry_refusal(&Ok(false)), None);
    let missing = Err(Error::from(ErrorKind::NotFound));
    assert_eq!(picker::entry_refusal(&missing), None);
}

/// FS-C83: a confirmed file that is a folder by the write is refused with a reason that leaves the path to the status
/// line, which names it once.
#[test]
fn a_report_refused_as_a_folder_leaves_the_path_to_the_status_line() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("report.jsonl");
    let chosen = Observation::Present {
        sha256: sha256_hex(b"old"),
    };
    std::fs::create_dir(&path).unwrap();
    let e = picker::write_report_file(&path, "report", &chosen).unwrap_err();
    assert!(!e.contains(&path.display().to_string()), "{e}");
    assert!(e.contains("folder"), "{e}");
    assert!(path.is_dir());
}
