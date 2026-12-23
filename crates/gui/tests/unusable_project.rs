//! Note PV: an `sdc.toml` that can't be used, on disk or through an edit, plans nothing, saves nothing over the file and
//! deletes no crash recovery.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::Queryable;
use sdc_gui::model::{AppModel, Dialog};
use sdc_gui::settings::GuiSettings;
use sdc_gui::worker::WorkerMsg;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use support::*;

const ROCK: &str = "landscape/rock01.png";
const GOOD: &str = "target = \"vanilla\"\n";

/// The support folder with `text` as its `sdc.toml`, opened with an export folder chosen.
fn open(dir: &Path, text: &str) -> (AppModel, PathBuf) {
    let root = mod_folder(dir);
    let toml = root.join("sdc.toml");
    std::fs::write(&toml, text).unwrap();
    (open_root(dir, root), toml)
}

fn open_root(dir: &Path, root: PathBuf) -> AppModel {
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    idle(&mut m);
    m
}

fn read_only(m: &AppModel) -> bool {
    m.project.as_ref().unwrap().read_only()
}

fn text(m: &AppModel) -> String {
    m.project.as_ref().unwrap().text()
}

/// Catches a plan of the folder without its settings, a stop that forgets the export gate, and one that outlives the
/// repair.
#[test]
fn an_unusable_project_plans_nothing() {
    for (bad, why) in [
        ("target = [\n", "TOML parse error"),
        ("schema_version = 9\n", "schema_version 9"),
        (
            "[files.\"landscape/rock01.png\"]\nbogus_field = 1\n",
            "bogus_field",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, toml) = open(d.path(), bad);
        assert!(m.items.is_empty(), "{bad:?} planned the folder");
        assert!(!m.can_cancel_open(), "the open has ended");
        assert_eq!(m.dialog, None);
        let banner = m.banner.clone().expect("a banner");
        for part in [why, "sdc.toml", "the textures appear once it is fixed"] {
            assert!(banner.contains(part), "{part:?} is not in {banner:?}");
        }
        assert!(m.request().is_none(), "no request stands in for the file");
        assert!(!m.can_export() && m.review_gate().is_err());
        export_through(&mut m);
        assert!(
            matches!(&m.dialog, Some(Dialog::Error(e)) if e.contains(why)),
            "{:?}",
            m.dialog
        );
        m.dialog = None;
        m.header_export_clicked();
        idle(&mut m);
        assert!(!d.path().join("export").exists(), "{bad:?} exported");
        assert_eq!(std::fs::read_to_string(&toml).unwrap(), bad);

        std::fs::write(&toml, GOOD).unwrap();
        m.dialog = None;
        m.request_reload();
        idle(&mut m);
        assert!(!m.items.is_empty(), "repaired, the folder is planned");
        assert_eq!(m.banner, None);
        assert!(!read_only(&m));
        assert_eq!(m.target, engine::config::Target::Vanilla);
    }
}

/// Catches the first folder's textures left on screen under the second folder's name.
#[test]
fn an_unusable_folder_opened_over_another_shows_no_textures() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = open(d.path(), GOOD);
    assert!(!m.items.is_empty(), "premise");
    let other = d.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let other = mod_folder(&other);
    std::fs::write(other.join("sdc.toml"), "schema_version = 9\n").unwrap();
    m.open_folder(other.clone());
    idle(&mut m);
    assert_eq!(m.root.as_deref(), Some(other.as_path()));
    assert!(m.items.is_empty() && !m.can_cancel_open());
    let banner = m.banner.clone().expect("a banner");
    assert!(
        banner.contains("the textures appear once it is fixed"),
        "{banner}"
    );
}

/// Crash edits that no build here can read are restored, shown as the fault, and kept out of `sdc.toml` on every way that
/// saves. Catches a Save of the document as it stands, a Save that drops the recovery file without writing, and an Undo
/// that a read-only document refuses.
#[test]
fn a_fatal_recovery_is_never_saved() {
    const FATAL: &str = "schema_version = 9\ntarget = \"cs\"\n";
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    let toml = root.join("sdc.toml");
    std::fs::write(&toml, GOOD).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&toml)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(86_400))
        .unwrap();
    let (rec, _) = sdc_gui::crash_log::write_recovery_one(&toml, FATAL).unwrap();
    let mut m = open_root(d.path(), root.clone());
    let untouched = |after: &str| {
        assert_eq!(std::fs::read_to_string(&toml).unwrap(), GOOD, "{after}");
        assert_eq!(std::fs::read_to_string(&rec).unwrap(), FATAL, "{after}");
    };
    assert_eq!(text(&m), FATAL, "the crash edits are in the document");
    assert!(read_only(&m) && m.items.is_empty() && m.unsaved());
    let banner = m.banner.clone().expect("a banner");
    assert!(
        banner.contains("schema_version 9") && banner.contains("Undo"),
        "{banner}"
    );
    assert!(m.recovery_snapshot().iter().any(|(_, t)| t == FATAL));

    assert!(m.save().is_err());
    assert!(
        matches!(&m.dialog, Some(Dialog::Error(e)) if e.contains("schema_version 9") && e.contains("Undo")),
        "{:?}",
        m.dialog
    );
    untouched("Save");

    m.dialog = None;
    assert!(!m.request_close());
    assert_eq!(m.dialog, Some(Dialog::CloseUnsaved));
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    h.run();
    // The header has a Save of its own, above the dialog's.
    let button = h
        .query_all_by_label("Save")
        .max_by(|a, b| a.rect().center().y.total_cmp(&b.rect().center().y))
        .expect("the dialog's Save");
    button.click();
    h.run();
    assert!(matches!(h.state().dialog, Some(Dialog::Error(_))));
    let mut m = std::mem::replace(
        h.state_mut(),
        AppModel::new(Default::default(), None, session()),
    );
    untouched("Save in the close dialog");

    let other = d.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    m.dialog = None;
    assert!(!m.request_open(other.clone()));
    m.resolve_open_unsaved(other, true);
    assert_eq!(m.root.as_deref(), Some(root.as_path()), "nothing opened");
    assert_eq!(text(&m), FATAL);
    untouched("Save in the open dialog");

    m.dialog = None;
    export_through(&mut m);
    m.dialog = None;
    m.header_export_clicked();
    m.dialog = None;
    m.write_project_now();
    idle(&mut m);
    assert!(!d.path().join("export").exists());
    untouched("an export");

    m.dialog = None;
    for (step, bad) in [("Undo", false), ("Redo", true), ("Undo", false)] {
        if bad {
            m.redo();
        } else {
            m.undo();
        }
        idle(&mut m);
        assert_eq!(text(&m), if bad { FATAL } else { GOOD }, "{step}");
        assert_eq!(read_only(&m), bad, "{step}");
        assert_eq!(m.banner.is_some(), bad, "{step}: {:?}", m.banner);
        untouched(step);
    }
    assert!(!m.items.is_empty(), "undone, the folder is planned");
}

/// Catches a document emptied by its fault, a plan of the earlier edit that lands over the stopped one, and a step
/// renamed by the refusal.
#[test]
fn an_edit_to_a_refused_value_is_undone() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, toml) = open(d.path(), GOOD);
    let (shown, rev) = (m.items.len(), m.items_rev());
    m.set_field(ROCK, "alpha.threshold", json!(90));
    let edited = text(&m);
    // The first edit's plan is still out.
    m.edit_docs("Set format", None, true, |p, _| {
        p.set_file_value(ROCK, "format", &json!("bc9"))
    });
    assert!(!m.full_plan_pending(), "the running plan is given up");
    idle(&mut m);
    assert!(read_only(&m));
    assert_eq!((m.items.len(), m.items_rev()), (shown, rev), "still shown");
    assert!(text(&m).contains("bc9"), "the text stays in place");
    assert!(m.unsaved());
    assert_eq!(m.dialog, None);
    let banner = m.banner.clone().expect("a banner");
    assert!(
        banner.contains("bc9") && banner.contains("Undo"),
        "{banner}"
    );
    let before = text(&m);
    m.set_field(ROCK, "alpha.threshold", json!(91));
    assert_eq!(text(&m), before, "edits are refused");
    assert_eq!(m.undo_label(), Some("Set format"));
    m.undo();
    idle(&mut m);
    assert!(!read_only(&m));
    assert_eq!(text(&m), edited);
    assert_eq!(m.banner, None);
    assert_eq!(m.redo_label(), Some("Set format"));
    m.save().unwrap();
    assert_eq!(std::fs::read_to_string(&toml).unwrap(), edited);
}

/// A second write of the same step reads `[export]` before the fault is known. Catches it taking the defaults for the
/// table it then rewrites.
#[test]
fn a_refused_edit_keeps_the_export_table() {
    let d = tempfile::tempdir().unwrap();
    let export = "[export]\nskip = [\"a/b\"]\nnames.pbr = \"Mine\"\n";
    let (mut m, _) = open(d.path(), export);
    m.edit_docs("Two writes", None, true, |p, _| {
        p.set_file_value(ROCK, "format", &json!("bc9"));
        p.set_skip_also("landscape/rock01", true);
    });
    assert!(read_only(&m));
    assert!(
        text(&m).contains("Mine") && text(&m).contains("a/b"),
        "{}",
        text(&m)
    );
}

/// Catches a click that outlives the plan it waited for and exports on its own once the edit is undone.
#[test]
fn an_export_waiting_for_the_plan_is_dropped() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = open(d.path(), GOOD);
    m.set_field(ROCK, "alpha.threshold", json!(90));
    m.export_clicked();
    assert!(m.export_queued(), "premise: the click waits");
    m.edit_docs("Set format", None, true, |p, _| {
        p.set_file_value(ROCK, "format", &json!("bc9"))
    });
    assert!(!m.export_queued());
    m.undo();
    idle(&mut m);
    assert!(!m.items.is_empty() && m.review.is_none());
    assert!(!d.path().join("export").exists());
}

/// A document can take a value the engine refuses before any plan looks at it. Catches a Save that trusts the last check.
#[test]
fn a_refused_value_is_not_saved_before_a_plan() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, toml) = open(d.path(), GOOD);
    let p = m.project.as_mut().unwrap();
    p.set_file_value(ROCK, "format", &json!("bc9"));
    for force in [false, true] {
        assert_eq!(p.save(force), Err(sdc_gui::project::SaveError::ReadOnly));
        assert_eq!(std::fs::read_to_string(&toml).unwrap(), GOOD);
    }
    assert!(p.text().contains("bc9") && p.is_dirty());
}

/// Catches a second reading for `[export]`, for the check or for either plan.
#[test]
fn one_edit_reads_the_file_once() {
    use std::fmt::Write as _;
    let d = tempfile::tempdir().unwrap();
    let mut toml = String::from("[export]\nnames.pbr = \"Mine\"\n");
    for i in 0..5_000 {
        let _ = write!(toml, "[files.\"many/t{i}.png\"]\nmips.levels = {}\n", i % 9);
    }
    let (mut m, _) = open(d.path(), &toml);
    assert!(!read_only(&m), "{:?}", m.banner);
    m.hold_plan_results = true;
    let start = sdc_gui::project::config_parses();
    m.set_field(ROCK, "alpha.threshold", json!(90));
    let (mut partial, mut full) = (None, None);
    let end = Instant::now() + Duration::from_secs(120);
    while partial.is_none() || full.is_none() {
        assert!(Instant::now() < end, "the plans did not arrive");
        m.poll();
        for msg in m.take_held() {
            match msg {
                WorkerMsg::Partial { .. } => partial = Some(msg),
                WorkerMsg::Planned { .. } => full = Some(msg),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let partial = partial.unwrap();
    assert!(matches!(&partial, WorkerMsg::Partial { result: Ok(_), .. }));
    m.handle_held(partial);
    assert_eq!(sdc_gui::project::config_parses() - start, 1, "partial plan");
    m.hold_plan_results = false;
    m.handle_held(full.unwrap());
    idle_long(&mut m);
    assert_eq!(sdc_gui::project::config_parses() - start, 1, "full plan");
    let rock = m.item(ROCK).and_then(|i| i.job.as_ref()).unwrap();
    assert_eq!(rock.profile.alpha.threshold, 90);
}
