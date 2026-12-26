//! Note PV: an `sdc.toml` that can't be used, on disk or through an edit, plans nothing, saves nothing over the file and
//! deletes no crash recovery.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use engine::codes::Code;
use sdc_gui::model::bottom::{problems, Fix};
use sdc_gui::model::preview::{EncodedState, SourceState};
use sdc_gui::model::{AppModel, Dialog, StaleKind};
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

/// Opens `root` with `dir/export` chosen for the project, so only the project's fault can stop an export.
fn open_root(dir: &Path, root: PathBuf) -> AppModel {
    let export = dir.join("export");
    let mut sets = sdc_gui::sets_doc::SetsDoc::open(&root);
    sets.set_export_folder(&export);
    sets.save(false).unwrap();
    let settings = GuiSettings {
        export_folder: Some(export.clone()),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    idle(&mut m);
    assert_eq!(m.export_folder_chosen(), Some(export), "premise");
    m
}

/// Presses both Export buttons: each must say `why`, and nothing is written.
#[track_caller]
fn no_export(m: &mut AppModel, why: &str) {
    for press in [export_through, AppModel::header_export_clicked] {
        m.dialog = None;
        press(m);
        assert!(
            matches!(&m.dialog, Some(Dialog::Error(e)) if e.contains(why)),
            "{:?}",
            m.dialog
        );
        assert!(m.export.running.is_none());
    }
    m.dialog = None;
    idle(m);
    assert!(!m.export_folder_chosen().unwrap().exists());
}

/// The same press writes files once the project is usable.
#[track_caller]
fn exports(m: &mut AppModel) {
    export_through(m);
    idle_long(m);
    assert!(m.export_folder_chosen().unwrap().exists(), "{:?}", m.dialog);
}

/// `sdc.toml` as a newer build writes it, read again as on a return to the window.
#[track_caller]
fn break_on_disk(m: &mut AppModel, toml: &Path) {
    std::fs::write(toml, "schema_version = 9\n").unwrap();
    m.reload_documents();
    idle(m);
    assert!(read_only(m) && !m.items.is_empty(), "premise");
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
        ("schema_version = 0\nbogus = 1\n", "schema_version"),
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
        no_export(&mut m, why);
        assert_eq!(std::fs::read_to_string(&toml).unwrap(), bad);

        std::fs::write(&toml, GOOD).unwrap();
        m.dialog = None;
        m.request_reload();
        idle(&mut m);
        assert!(!m.items.is_empty(), "repaired, the folder is planned");
        assert_eq!(m.banner, None);
        assert!(!read_only(&m));
        assert_eq!(m.target, engine::config::Target::Vanilla);
        exports(&mut m);
    }
}

/// Catches the first folder's results left on screen under the second folder's name.
#[test]
fn an_unusable_folder_opened_over_another_shows_no_textures() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = open(d.path(), GOOD);
    assert!(!m.items.is_empty(), "premise");
    let locked = m.root.clone().unwrap().join("landscape/locked");
    let msg = format!(
        "skipped: {}: Access is denied. (os error 5)",
        locked.display()
    );
    m.unreadable = vec![engine::codes::Warning::new(Code::InUnreadable, msg)];
    m.invalidate_views();
    let unreadable = |m: &AppModel| {
        problems(m).iter().any(|p| {
            p.code == Some(Code::InUnreadable) || matches!(p.fix, Some(Fix::OpenFolder(_)))
        })
    };
    assert!(
        unreadable(&m) && !m.output_game_paths().1.is_empty(),
        "premise"
    );
    let other = d.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let other = mod_folder(&other);
    std::fs::write(other.join("sdc.toml"), "schema_version = 9\n").unwrap();
    m.open_folder(other.clone());
    idle(&mut m);
    assert_eq!(m.root.as_deref(), Some(other.as_path()));
    assert!(m.items.is_empty() && !m.can_cancel_open());
    assert!(!unreadable(&m), "the first folder's row");
    assert!(m.output_game_paths().1.is_empty());
    assert_eq!(m.batch_preset, "");
    assert_eq!(
        m.target,
        engine::config::Target::Cs,
        "not the first folder's"
    );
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

    no_export(&mut m, "schema_version 9");
    m.write_project_now();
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
        // The note of the step stands in front, and goes on its own.
        const STOPPED: &str = "Not planned: sdc.toml can't be used";
        assert_eq!(m.status_line.ends_with(STOPPED), bad, "{}", m.status_line);
        m.tick(Instant::now() + Duration::from_secs(60));
        assert_eq!(m.status_line == STOPPED, bad, "{}", m.status_line);
        untouched(step);
    }
    assert!(!m.items.is_empty(), "undone, the folder is planned");
    exports(&mut m);
}

/// The document as a newer build writes it, as one edit.
fn spoil(p: &mut sdc_gui::project::ProjectDoc) {
    let text = format!("schema_version = 9\n{}", p.text());
    p.restore(&text);
}

/// Catches a document emptied by its fault, a plan of the earlier edit that lands over the stopped one, and a step
/// renamed by the refusal.
#[test]
fn an_edit_that_spoils_the_document_is_undone() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, toml) = open(d.path(), GOOD);
    let (shown, rev) = (m.items.len(), m.items_rev());
    m.hold_plan_results = true;
    m.set_field(ROCK, "alpha.threshold", json!(90));
    let edited = text(&m);
    let (partial, full) = held_plans(&mut m);
    // The first edit's plan is still out.
    m.edit_docs("Set format", None, true, |p, _| spoil(p));
    assert!(!m.full_plan_pending(), "the running plan is given up");
    m.hold_plan_results = false;
    for late in [partial, full] {
        m.handle_held(late);
        assert_eq!((m.items.len(), m.items_rev()), (shown, rev), "a late plan");
    }
    idle(&mut m);
    assert!(read_only(&m));
    assert_eq!((m.items.len(), m.items_rev()), (shown, rev), "still shown");
    assert!(text(&m).ends_with(&edited), "the text stays in place");
    assert!(m.unsaved());
    assert_eq!(m.dialog, None);
    let banner = m.banner.clone().expect("a banner");
    assert!(
        banner.contains("schema_version 9") && banner.contains("Undo"),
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
        spoil(p);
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
    m.edit_docs("Set format", None, true, |p, _| spoil(p));
    assert!(!m.export_queued());
    m.undo();
    idle(&mut m);
    assert!(!m.items.is_empty() && m.review.is_none());
    assert!(!d.path().join("export").exists());
}

/// Catches a Save that only the model's own check stops, and an Overwrite that goes through.
#[test]
fn a_refused_document_is_not_saved_before_a_plan() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, toml) = open(d.path(), GOOD);
    let p = m.project.as_mut().unwrap();
    spoil(p);
    for force in [false, true] {
        assert_eq!(p.save(force), Err(sdc_gui::project::SaveError::ReadOnly));
        assert_eq!(std::fs::read_to_string(&toml).unwrap(), GOOD);
    }
    assert!(p.text().ends_with(GOOD) && p.is_dirty());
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
    let tried = engine::config_clean::profiles_tried();
    m.set_field(ROCK, "alpha.threshold", json!(90));
    let (partial, full) = held_plans(&mut m);
    let threshold = |m: &AppModel| {
        let job = m.item(ROCK).and_then(|i| i.job.as_ref()).unwrap();
        job.profile.alpha.threshold
    };
    assert_ne!(threshold(&m), 90, "premise: nothing landed yet");
    m.handle_held(partial);
    assert_eq!(threshold(&m), 90, "the partial plan");
    assert_eq!(sdc_gui::project::config_parses() - start, 1, "partial plan");
    // The partial's own value would hide a full plan without the edit.
    let rock = m.items.iter_mut().find(|i| i.key == ROCK).unwrap();
    rock.job.as_mut().unwrap().profile.alpha.threshold = 1;
    m.hold_plan_results = false;
    m.handle_held(full);
    idle_long(&mut m);
    assert_eq!(sdc_gui::project::config_parses() - start, 1, "full plan");
    assert_eq!(threshold(&m), 90, "the full plan");
    let since = |(chains, values): (usize, usize)| {
        let now = engine::config_clean::profiles_tried();
        (now.0 - chains, now.1 - values)
    };
    // Nine levels and the threshold; the rules and defaults did not change.
    assert_eq!(since(tried), (0, 10), "an edit of one file");
    let tried = engine::config_clean::profiles_tried();
    m.set_target(engine::config::Target::Vanilla);
    idle_long(&mut m);
    assert_eq!(since(tried), (1, 10), "an edit outside [files]");
}

/// The partial and the full plan of the edit just made, parked (`hold_plan_results`), both good.
#[track_caller]
fn held_plans(m: &mut AppModel) -> (WorkerMsg, WorkerMsg) {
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
    let (partial, full) = (partial.unwrap(), full.unwrap());
    assert!(matches!(&partial, WorkerMsg::Partial { result: Ok(_), .. }));
    assert!(matches!(&full, WorkerMsg::Planned { result: Ok(_), .. }));
    (partial, full)
}

/// With the textures of the last plan still shown, no set edit and no setting that is saved at once is taken. Catches a
/// guard that asks only `sdc-project.toml`, and a picker that falls back to the app-wide folder.
#[test]
fn nothing_of_the_project_is_edited_while_sdc_toml_is_unusable() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.save().unwrap();
    let root = m.root.clone().unwrap();
    break_on_disk(&mut m, &root.join("sdc.toml"));
    let sets = root.join("sdc-project.toml");
    let (saved, doc) = (
        std::fs::read_to_string(&sets).unwrap(),
        m.sets_doc.as_ref().unwrap().text(),
    );
    let app_wide = m.settings.export_folder.clone();
    assert!(m
        .set_slot_lock("landscape/rock01", 1, true)
        .is_err_and(|e| e.contains("sdc.toml is read-only")));
    m.set_export_without_review(true);
    m.set_export_folder(d.path().join("elsewhere"));
    assert!(m.set_target_mod(Some(d.path().join("target"))).is_err());
    m.set_also_location(&d.path().join("also"));
    m.set_json_name("other");
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), doc);
    assert_eq!(std::fs::read_to_string(&sets).unwrap(), saved);
    assert_eq!(m.settings.export_folder, app_wide);
    assert!(!m.can_undo() && !m.unsaved());
    let mut h = settings_tab(m);
    for name in ["Export without review", "Choose export folder"] {
        assert!(
            h.get_by_label(name).accesskit_node().is_disabled(),
            "{name}"
        );
    }
    h.run();
}

fn settings_tab(m: AppModel) -> egui_kittest::Harness<'static, AppModel> {
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(
            |ui, m: &mut AppModel| sdc_gui::ui::settings_tab::view(ui, m),
            m,
        );
    h.run();
    h
}

/// Catches an encode that lands or starts from the last plan's job, one asked for meanwhile, and one lost for good.
#[test]
fn a_texture_encode_stops_with_the_plan_and_runs_after_the_repair() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, toml) = open(d.path(), GOOD);
    m.expand(ROCK);
    idle_long(&mut m);
    assert!(matches!(m.preview.source, SourceState::Ready(_)));
    let wait = |m: &mut AppModel| {
        let now = Instant::now();
        m.tick(now);
        m.tick(now + Duration::from_secs(5));
    };
    m.encode_now();
    assert!(matches!(m.preview.encoded, EncodedState::Encoding { .. }));
    std::fs::write(&toml, "schema_version = 9\n").unwrap();
    m.reload_documents();
    let none = |m: &AppModel| matches!(m.preview.encoded, EncodedState::NotEncoded);
    assert!(read_only(&m) && none(&m), "the running encode stops");
    assert!(m.poll_until_stale_drop(StaleKind::Encode, Duration::from_secs(60)));
    wait(&mut m);
    assert!(none(&m), "nor does the queue start it");
    m.set_live(true);
    m.expand("landscape/leaf.png");
    idle_long(&mut m);
    wait(&mut m);
    m.encode_now();
    assert!(none(&m), "a new one waits");
    m.set_source_face(1);
    wait(&mut m);
    assert!(none(&m), "a source read that is due starts no encode");
    std::fs::write(&toml, GOOD).unwrap();
    m.reload_documents();
    wait(&mut m);
    assert!(none(&m), "the plan has not landed");
    idle_long(&mut m);
    wait(&mut m);
    idle_long(&mut m);
    assert!(matches!(m.preview.encoded, EncodedState::Done(_)));
}

/// As above, for the encodes of the 3D set preview.
#[test]
fn a_set_encode_stops_with_the_plan_and_runs_after_the_repair() {
    use sdc_gui::model::set_preview::{EncState, SetPreview, DEFAULT_CAP};
    use sdc_gui::model::sets::SlotKind::Diffuse;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.save().unwrap();
    let toml = m.root.clone().unwrap().join("sdc.toml");
    let good = std::fs::read_to_string(&toml).unwrap();
    m.select_item(ROCK);
    let mut s = SetPreview::new(None, DEFAULT_CAP);
    s.enc.hold_workers(true);
    let mut at = Instant::now();
    let mut poll = |s: &mut SetPreview, m: &AppModel| {
        at += Duration::from_secs(5);
        s.shown = true;
        s.poll_at(m, at);
        s.shown = true;
        s.poll_at(m, at + Duration::from_secs(2));
    };
    poll(&mut s, &m);
    let running = s.enc.token_of(Diffuse);
    assert_ne!(running, 0, "premise");
    break_on_disk(&mut m, &toml);
    m.select_item(ROCK);
    s.enc.inject(
        Diffuse,
        running,
        DEFAULT_CAP,
        Ok((b"DDS late".to_vec(), 1.0)),
    );
    poll(&mut s, &m);
    assert_eq!(s.enc.token_of(Diffuse), 0, "stopped, and none starts");
    assert!(!matches!(
        s.enc.members[&Diffuse].state,
        EncState::Fresh(_) | EncState::Encoding(_)
    ));
    assert!(!s.enc.busy());
    std::fs::write(&toml, good).unwrap();
    m.reload_documents();
    idle(&mut m);
    m.select_item(ROCK);
    poll(&mut s, &m);
    assert_ne!(s.enc.token_of(Diffuse), 0, "it runs again");
}

/// Note PV: what the repair changed or removed starts no job of the old plan. Catches an encode that starts before the
/// panel reads the new plan, and members left by a selection that went with it.
#[test]
fn a_repair_starts_no_job_of_the_old_plan() {
    use sdc_gui::model::set_preview::{SetPreview, DEFAULT_CAP};
    use sdc_gui::model::sets::SlotKind::Diffuse;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_field(ROCK, "resize", json!("half"));
    idle(&mut m);
    m.save().unwrap();
    let toml = m.root.clone().unwrap().join("sdc.toml");
    let half = std::fs::read_to_string(&toml).unwrap();
    m.undo();
    idle(&mut m);
    m.save().unwrap();
    let full = std::fs::read_to_string(&toml).unwrap();
    m.select_item(ROCK);
    m.expand(ROCK);
    let mut s = SetPreview::new(None, DEFAULT_CAP);
    s.enc.hold_workers(true);
    let at = Instant::now();
    let poll = |s: &mut SetPreview, m: &AppModel, at: Instant| {
        s.shown = true;
        s.poll_at(m, at);
    };
    let repair = |m: &mut AppModel, text: &str| {
        std::fs::write(&toml, text).unwrap();
        m.reload_documents();
        idle(m);
    };
    poll(&mut s, &m, at);
    let sig = s.enc.members[&Diffuse].slot.sig.clone();
    assert_ne!(s.enc.token_of(Diffuse), 0, "premise");

    break_on_disk(&mut m, &toml);
    poll(&mut s, &m, at);
    repair(&mut m, &half);
    // Inside the throttle of the last check.
    poll(&mut s, &m, at);
    assert_ne!(s.enc.members[&Diffuse].slot.sig, sig, "the new plan's job");
    assert_eq!(s.enc.token_of(Diffuse), 0, "an edit waits its debounce");
    poll(&mut s, &m, at + Duration::from_secs(5));
    assert_ne!(s.enc.token_of(Diffuse), 0, "then it encodes");

    m.encode_now();
    break_on_disk(&mut m, &toml);
    poll(&mut s, &m, at + Duration::from_secs(5));
    for i in m.items.iter().filter(|i| i.key.contains("/rock01")) {
        // Two items can share an input.
        let _ = std::fs::remove_file(&i.input);
    }
    repair(&mut m, &full);
    assert!(m.item(ROCK).is_none() && m.resolved_selection().target.is_none());
    // Hidden while the plan landed, then shown again.
    s.poll_at(&m, at + Duration::from_secs(6));
    poll(&mut s, &m, at + Duration::from_secs(10));
    assert_eq!(s.enc.token_of(Diffuse), 0, "the set preview");
    assert!(!s.enc.busy());
    let now = Instant::now();
    m.tick(now);
    m.tick(now + Duration::from_secs(5));
    assert!(!m.preview.working() && !m.preview.scheduled(), "2D");
}

/// Catches a missing preset's button, and preset entries that close the menu and change nothing.
#[test]
fn no_preset_is_offered_that_cannot_be_set() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, toml) = open(d.path(), "schema_version = 9\npreset = \"missing\"\n");
    let asks = |m: &AppModel| problems(m).iter().any(|p| p.fix == Some(Fix::ChoosePreset));
    assert!(!asks(&m) && m.skipped_settings().is_empty());
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    let entry = |h: &mut egui_kittest::Harness<'_, AppModel>| {
        h.state_mut().choose_preset = Some(h.ctx.cumulative_pass_nr());
        h.run();
        h.get_by_label_contains("· default")
            .accesskit_node()
            .is_disabled()
    };
    assert!(entry(&mut h), "off, with the reason on hover");
    m = std::mem::replace(
        h.state_mut(),
        AppModel::new(Default::default(), None, session()),
    );
    std::fs::write(&toml, "preset = \"missing\"\n").unwrap();
    m.reload_documents();
    idle(&mut m);
    assert!(asks(&m), "repaired, the row is back");
}

/// Both reloads that read `sdc-project.toml` again read the target mod it names: another one, the first one, or none any
/// more. Catches Map to target listing the files of the mod before under the new one's name.
#[test]
fn a_reload_of_the_project_file_reads_its_target_mod() {
    type Reload = fn(&mut AppModel);
    let ways: [(&str, Reload); 2] = [
        ("Discard and reload", AppModel::reload_documents),
        ("Reload from disk", |m| {
            m.resolve_external_change(sdc_gui::model::DocKind::Project, false)
        }),
    ];
    for (way, reload) in ways {
        let d = tempfile::tempdir().unwrap();
        let (mut m, _) = open(d.path(), GOOD);
        let root = m.root.clone().unwrap();
        let mods = ["first", "second"].map(|name| {
            let dir = d.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("{name}.esp")), "").unwrap();
            dir
        });
        for target in [Some(&mods[0]), Some(&mods[1]), None] {
            // Another window's save.
            let mut other = sdc_gui::sets_doc::SetsDoc::open(&root);
            other.set_target_mod(target.map(PathBuf::as_path));
            other.save(false).unwrap();
            reload(&mut m);
            idle(&mut m);
            let end = Instant::now() + Duration::from_secs(30);
            while m.target().map(|t| &t.root) != target {
                assert!(Instant::now() < end, "{way}: {target:?} is not read");
                m.poll();
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}
