//! Task 6 (item 7; DECISIONS AG40-AG44): file pickers run off the UI thread through one service. Every test uses a
//! fake backend; no real dialog opens.
use crate::support;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::meshes::{MeshesModel, ScanTarget};
use sdc_gui::model::picker::{
    Picker, PickerBackend, PickerKind, PickerPurpose, PickerSpec, BUSY_HOVER, LOOKING_HOVER,
};
use sdc_gui::model::AppModel;
use sdc_gui::settings::{GuiSettings, MeshesSettings};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use support::*;

/// A dialog that stays open until the test answers it.
struct Fake {
    answers: Mutex<Receiver<Option<PathBuf>>>,
    /// The `start` of every spec the dialog was asked with.
    starts: Mutex<Vec<Option<PathBuf>>>,
    opened: Condvar,
}

fn fake() -> (Arc<Fake>, Sender<Option<PathBuf>>) {
    let (tx, rx) = channel();
    (
        Arc::new(Fake {
            answers: Mutex::new(rx),
            starts: Mutex::new(vec![]),
            opened: Condvar::new(),
        }),
        tx,
    )
}

impl PickerBackend for Fake {
    fn pick(&self, spec: &PickerSpec) -> Option<PathBuf> {
        self.starts.lock().unwrap().push(spec.start.clone());
        self.opened.notify_all();
        self.answers
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(30))
            .ok()
            .flatten()
    }

    /// The start folder is asserted, so a loaded machine gets time to answer.
    fn look_limit(&self) -> Duration {
        Duration::from_secs(30)
    }
}

/// Waits until the fake dialog is up: the look for its start folder is over.
fn wait_dialog(f: &Fake) {
    let (starts, limit) = (f.starts.lock().unwrap(), Duration::from_secs(30));
    let waited = f.opened.wait_timeout_while(starts, limit, |s| s.is_empty());
    assert!(!waited.unwrap().1.timed_out(), "the dialog never opened");
}

fn wait_closed(p: &Picker) {
    let end = Instant::now() + Duration::from_secs(10);
    while p.busy() {
        assert!(Instant::now() < end, "the picker never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Open `purpose` on `p`, answer it with `path`, and wait for the dialog thread to finish. Save report asks with a
/// Save dialog, as the drawer does, so its result carries the observation of the chosen path.
pub(crate) fn ask(
    p: &Picker,
    purpose: PickerPurpose,
    scope: Option<PathBuf>,
    path: Option<PathBuf>,
) {
    let (f, tx) = fake();
    p.set_backend(f);
    let spec = match purpose {
        PickerPurpose::SaveReport { .. } => PickerSpec {
            kind: PickerKind::Save {
                file_name: "sdc-report.jsonl",
                filters: &[],
                dir: None,
            },
            ..PickerSpec::folder()
        },
        _ => PickerSpec::folder(),
    };
    assert!(p.request(&egui::Context::default(), purpose, scope, spec));
    tx.send(path).unwrap();
    wait_closed(p);
}

use eframe::egui;

fn model() -> AppModel {
    AppModel::placeholder(GuiSettings::default())
}

fn harness(model: AppModel) -> Harness<'static, AppModel> {
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_step_dt(0.25)
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(sdc_gui::ui::draw, model)
}

fn settle(h: &mut Harness<'static, AppModel>) {
    assert!(h.state_mut().wait_idle(Duration::from_secs(120)));
    h.run();
}

#[test]
fn also_location_save_report_and_target_mod_start_in_the_project() {
    use egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let root = m.root.clone().unwrap();
    let target = d.path().join("target");
    std::fs::create_dir(&target).unwrap();
    m.set_target_mod(Some(target)).unwrap();
    let (backend, specs) = recording_picker(None);
    m.picker.set_backend(backend);
    m.open_review();
    m.review.as_mut().unwrap().options_open = true;
    let mut h = harness(m);
    // Stacked Review puts the Also chooser below the blocker and undecided rows.
    h.set_size(egui::vec2(1100.0, 900.0));
    settle(&mut h);
    let chooser = "Choose where the Also folders go…";
    h.get_by_role_and_label(Role::Button, chooser)
        .scroll_to_me();
    h.run();
    let footer = support::panel(&h.ctx, "review-footer");
    assert!(
        h.query_by_role_and_label(Role::Button, chooser)
            .is_some_and(|n| n.rect().bottom() <= footer.top()),
        "the Also folder chooser must be visible above the Review footer"
    );
    h.get_by_role_and_label(Role::Button, chooser).click();
    h.step();
    wait_picker(h.state_mut());
    h.state_mut().close_review();
    h.state_mut()
        .show_tab(sdc_gui::model::bottom::BottomTab::Files);
    h.run();
    h.get_by_role_and_label(Role::Button, "Save report…")
        .click();
    h.step();
    wait_picker(h.state_mut());
    h.state_mut().collapse_bottom();
    h.run();
    h.query_all_by_label("landscape/rock01")
        .next()
        .expect("the set card")
        .click_secondary();
    h.run();
    h.get_by_label("Map to target…").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Choose…").click();
    h.step();
    wait_picker(h.state_mut());

    let specs = specs.lock().unwrap();
    let [also, report, target] = specs.as_slice() else {
        panic!("{specs:?}")
    };
    for folder in [also, target] {
        assert!(matches!(folder.kind, PickerKind::Folder));
        assert_eq!(folder.start.as_ref(), Some(&root));
    }
    let PickerKind::Save {
        file_name,
        filters,
        dir,
    } = &report.kind
    else {
        panic!("{report:?}")
    };
    assert_eq!(dir.as_ref(), Some(&root));
    assert_eq!(*file_name, "sdc-report.jsonl");
    assert_eq!(
        *filters,
        &[("JSON Lines", &["jsonl"][..]), ("Markdown", &["md"][..])]
    );
}

#[test]
fn picking_an_export_folder_records_it_as_the_last_one() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_unchosen(d.path());
    let settings = d.path().join("gui.toml");
    m.settings_path = Some(settings.clone());
    let out = d.path().join("picked");
    std::fs::create_dir(&out).unwrap();
    let ctx = egui::Context::default();
    let pick = |m: &mut AppModel, answer| {
        m.picker.set_backend(recording_picker(answer).0);
        assert!(m.pick_export_folder(&ctx));
        wait_picker(m);
    };
    pick(&mut m, Some(out.clone()));
    assert_eq!(m.export_folder_chosen().as_ref(), Some(&out));
    assert_eq!(m.settings.last_export_folder.as_ref(), Some(&out));
    assert_eq!(
        GuiSettings::load(&settings).0.last_export_folder.as_ref(),
        Some(&out)
    );
    choose_export(&mut m, d.path().join("programmatic"));
    pick(&mut m, None);
    assert_eq!(m.settings.last_export_folder.as_ref(), Some(&out));
    assert_eq!(
        m.export_folder_chosen(),
        Some(d.path().join("programmatic"))
    );

    let mut m = AppModel::new(GuiSettings::default(), Some(settings.clone()), session());
    pick(&mut m, Some(out.clone()));
    let (saved, error) = GuiSettings::load(&settings);
    assert_eq!(error, None);
    assert_eq!(saved.export_folder.as_ref(), Some(&out));
    assert_eq!(saved.last_export_folder, Some(out));
}

#[test]
fn reselecting_the_last_export_folder_keeps_the_pick_and_unrelated_disk_edits() {
    let d = tempfile::tempdir().unwrap();
    let settings = d.path().join("gui.toml");
    let picked = d.path().join("picked");
    let other = d.path().join("other-instance-destination");
    std::fs::create_dir(&picked).unwrap();
    std::fs::create_dir(&other).unwrap();
    let original = GuiSettings {
        last_export_folder: Some(picked.clone()),
        ..GuiSettings::default()
    };
    original.save(&settings).unwrap();
    let mut m = AppModel::new(original.clone(), Some(settings.clone()), session());
    GuiSettings {
        last_export_folder: Some(other),
        analysis_cache_mb: Some(913),
        ..original
    }
    .save(&settings)
    .unwrap();

    m.picker
        .set_backend(recording_picker(Some(picked.clone())).0);
    assert!(m.pick_export_folder(&egui::Context::default()));
    wait_picker(&mut m);

    let (saved, error) = GuiSettings::load(&settings);
    assert_eq!(error, None);
    for state in [&m.settings, &saved] {
        assert_eq!(state.last_export_folder.as_ref(), Some(&picked));
        assert_eq!(state.analysis_cache_mb, Some(913));
    }
}

#[test]
fn a_second_picker_is_refused_while_one_is_open() {
    let m = model();
    let (f, tx) = fake();
    m.picker.set_backend(f);
    let ctx = egui::Context::default();
    assert!(m.pick(&ctx, PickerPurpose::ExportFolder, PickerSpec::folder()));
    assert!(m.picker.busy());
    // Any purpose, from any model that shares the picker, is refused.
    assert!(!m.pick(&ctx, PickerPurpose::OpenFolder, PickerSpec::folder()));
    let meshes = MeshesModel::empty();
    assert!(!meshes
        .picker
        .request(&ctx, PickerPurpose::ScanFolder, None, PickerSpec::folder()));
    tx.send(None).unwrap();
    wait_closed(&m.picker);
    // Free again.
    let (f, tx) = fake();
    m.picker.set_backend(f);
    assert!(m.pick(&ctx, PickerPurpose::ExportFolder, PickerSpec::folder()));
    tx.send(None).unwrap();
    wait_closed(&m.picker);
}

#[test]
fn cancel_does_nothing_and_clears_busy() {
    let mut m = model();
    ask(&m.picker, PickerPurpose::ExportFolder, None, None);
    assert!(!m.picker.busy());
    assert!(m.poll(), "the landed result is drained");
    assert_eq!(m.settings.export_folder, None);
    assert!(m.dialog.is_none());
}

#[test]
fn each_purpose_reaches_its_own_handler() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model();
    let out = d.path().join("elsewhere");
    ask(
        &m.picker,
        PickerPurpose::ExportFolder,
        None,
        Some(out.clone()),
    );
    m.poll();
    assert_eq!(m.settings.export_folder, Some(out));

    let report = d.path().join("r.jsonl");
    ask(
        &m.picker,
        PickerPurpose::SaveReport {
            generation: m.drawer_epoch,
        },
        None,
        Some(report.clone()),
    );
    m.poll();
    settle_report(&mut m);
    assert!(report.is_file(), "the report was written");

    let mut m = opened(&d.path().join("a"));
    let b = mod_folder(&d.path().join("b"));
    ask(
        &m.picker,
        PickerPurpose::OpenFolder,
        m.root.clone(),
        Some(b.clone()),
    );
    m.poll();
    m.open_wanted();
    assert_eq!(m.root, Some(b));

    // The meshes model takes the scan pickers; the app model leaves them alone.
    let mut meshes = MeshesModel::new(None, MeshesSettings::default());
    let scan = d.path().join("scan");
    ask(
        &meshes.picker,
        PickerPurpose::ScanFolder,
        None,
        Some(scan.clone()),
    );
    assert!(!m.poll() || m.settings.export_folder.is_some());
    meshes.poll();
    assert!(matches!(&meshes.target, Some(ScanTarget::Folder(f)) if *f == scan));
    ask(
        &meshes.picker,
        PickerPurpose::ChooseMo2,
        None,
        Some(d.path().join("no-mo2-here")),
    );
    meshes.poll();
    assert!(meshes.error.is_some(), "an MO2 instance was tried");
}

#[test]
fn an_open_folder_pick_is_never_stale_but_an_export_folder_pick_is() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(&d.path().join("a"));
    let c = mod_folder(&d.path().join("c"));
    // The picker opens while folder A is open ...
    let (f, tx) = fake();
    m.picker.set_backend(f);
    assert!(m.pick(
        &egui::Context::default(),
        PickerPurpose::OpenFolder,
        PickerSpec::folder()
    ));
    // ... another folder replaces it before the user answers ...
    let b = mod_folder(&d.path().join("b"));
    m.open_folder(b.clone());
    assert!(m.wait_idle(Duration::from_secs(60)));
    tx.send(Some(c.clone())).unwrap();
    wait_closed(&m.picker);
    m.poll();
    m.open_wanted();
    // ... and the pick still opens: it is the user's latest choice (AG129).
    assert_eq!(m.root, Some(c));
    assert!(!m.status_line.contains("Picker result ignored"));
    assert!(m.wait_idle(Duration::from_secs(60)));

    // An export folder picked for a folder that is gone is still dropped.
    let last = d.path().join("previous");
    m.settings.last_export_folder = Some(last.clone());
    let (f, tx) = fake();
    m.picker.set_backend(f);
    assert!(m.pick(
        &egui::Context::default(),
        PickerPurpose::ExportFolder,
        PickerSpec::folder()
    ));
    m.open_folder(b.clone());
    assert!(m.wait_idle(Duration::from_secs(60)));
    let before = m.settings.export_folder.clone();
    let chosen_before = m.export_folder_chosen();
    tx.send(Some(d.path().join("elsewhere"))).unwrap();
    wait_closed(&m.picker);
    m.poll();
    assert_eq!(m.settings.export_folder, before);
    assert_eq!(m.export_folder_chosen(), chosen_before);
    assert_eq!(m.settings.last_export_folder, Some(last));
    assert!(m.status_line.contains("Picker result ignored"));
    assert!(m
        .messages
        .entries()
        .any(|e| e.text.starts_with("Picker result ignored")));
    assert_eq!(m.messages.toasts().len(), 1, "and it toasts");
}

#[test]
fn the_actions_and_buttons_are_disabled_while_a_dialog_is_open() {
    let m = model();
    let open = sdc_gui::ui::actions::actions()
        .iter()
        .find(|a| a.id == "open")
        .unwrap();
    assert!((open.enabled)(&m));
    let (f, tx) = fake();
    m.picker.set_backend(f);
    assert!(m.pick(
        &egui::Context::default(),
        PickerPurpose::ExportFolder,
        PickerSpec::folder()
    ));
    assert!(
        !(open.enabled)(&m),
        "the Open folder action reports disabled"
    );
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(900.0, 200.0))
        .build_ui_state(
            |ui, m: &mut AppModel| sdc_gui::ui::header::draw(ui, m, None),
            m,
        );
    h.run();
    // R14: Open folder… is the first entry of Open ▾.
    h.get_by_label("Open").click();
    h.run();
    let b = h.get_by_label("Open folder…");
    assert!(b.accesskit_node().is_disabled());
    tx.send(None).unwrap();
    wait_closed(&h.state().picker);
    h.run();
    if h.query_by_label("Open folder…").is_none() {
        h.get_by_label("Open").click();
        h.run();
    }
    assert!(!h
        .get_by_label("Open folder…")
        .accesskit_node()
        .is_disabled());
    assert_eq!(BUSY_HOVER, "A file dialog is already open");
}

#[test]
fn the_export_folder_cannot_change_while_an_export_runs() {
    use egui_kittest::kittest::Queryable;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(&d.path().join("a"));
    m.export.running = Some(Default::default());
    let last = d.path().join("previous");
    m.settings.last_export_folder = Some(last.clone());
    // A dialog opened before the export started lands during it: dropped.
    let before = m.settings.export_folder.clone();
    let chosen_before = m.export_folder_chosen();
    ask(
        &m.picker,
        PickerPurpose::ExportFolder,
        m.root.clone(),
        Some(d.path().join("elsewhere")),
    );
    m.poll();
    assert_eq!(m.settings.export_folder, before);
    assert_eq!(m.export_folder_chosen(), chosen_before);
    assert_eq!(m.settings.last_export_folder, Some(last));
    assert!(m.status_line.contains("an export is running"));
    // Export to ▾'s Choose export folder… is off, with the reason (K7).
    let mut h = harness(m);
    h.run_steps(2);
    h.get_by_label_contains("Export to: ").click();
    h.run_steps(2);
    let b = h.get_by_label("Choose export folder…");
    assert!(b.accesskit_node().is_disabled());
    b.hover();
    // run(), not run_steps: the tooltip waits out its delay.
    h.run();
    h.get_by_label(sdc_gui::ui::header::EXPORT_RUNNING_HOVER);
}

/// Note FI10: the start folder of the Open folder dialog for a model whose recent list is `recent`.
fn open_folder_start(recent: Vec<PathBuf>) -> Option<PathBuf> {
    let m = AppModel::placeholder(GuiSettings {
        recent,
        ..GuiSettings::default()
    });
    let (f, tx) = fake();
    m.picker.set_backend(f.clone());
    assert!(m.pick(
        &egui::Context::default(),
        PickerPurpose::OpenFolder,
        m.open_folder_spec()
    ));
    tx.send(None).unwrap();
    wait_closed(&m.picker);
    let starts = f.starts.lock().unwrap();
    assert_eq!(starts.len(), 1);
    starts[0].clone()
}

#[test]
fn open_folder_starts_in_the_last_projects_parent() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("a");
    let proj = a.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    assert_eq!(open_folder_start(vec![proj]), Some(a));
}

#[test]
fn open_folder_with_no_recent_has_no_start() {
    assert_eq!(open_folder_start(vec![]), None);
    // The last project's parent is gone.
    let d = tempfile::tempdir().unwrap();
    assert_eq!(
        open_folder_start(vec![d.path().join("gone").join("proj")]),
        None
    );
}

/// Note RJ6: the window's thread never looks at the parent, which can be on a share that takes a minute to answer.
#[test]
fn open_folder_leaves_the_look_at_the_recent_parent_to_the_worker() {
    let d = tempfile::tempdir().unwrap();
    let gone = d.path().join("gone");
    let m = AppModel::placeholder(GuiSettings {
        recent: vec![gone.join("proj")],
        ..GuiSettings::default()
    });
    let spec = m.open_folder_spec();
    assert_eq!(spec.start_candidates, [gone]);
    assert_eq!(spec.start, None);
}

/// A dialog whose look at a folder called `slow` answers only when the test drops `hold`.
struct Slow {
    dialog: Arc<Fake>,
    hold: Mutex<Receiver<()>>,
    limit: Duration,
}

impl PickerBackend for Slow {
    fn pick(&self, spec: &PickerSpec) -> Option<PathBuf> {
        self.dialog.pick(spec)
    }

    fn is_dir(&self, path: &Path) -> bool {
        if path.ends_with("slow") {
            let _ = self.hold.lock().unwrap().recv();
        }
        true
    }

    fn look_limit(&self) -> Duration {
        self.limit
    }
}

/// `Slow` on `m`'s picker: the dialog, its answer and the hold.
fn slow(m: &AppModel, limit: Duration) -> (Arc<Fake>, Sender<Option<PathBuf>>, Sender<()>) {
    let (dialog, answer) = fake();
    let (hold, held) = channel();
    m.picker.set_backend(Arc::new(Slow {
        dialog: dialog.clone(),
        hold: Mutex::new(held),
        limit,
    }));
    (dialog, answer, hold)
}

/// Note RQ4: a drive that doesn't answer holds the dialog only up to the limit, and its late answer changes nothing.
/// The export folder's dialog takes the next of its folders that has answered.
#[test]
fn a_start_folder_that_does_not_answer_is_passed_over() {
    let root = Path::new("root");
    let mut m = AppModel::placeholder(GuiSettings {
        recent: vec![root.join("slow").join("proj")],
        ..GuiSettings::default()
    });
    let ctx = egui::Context::default();

    let (dialog, answer, hold) = slow(&m, Duration::from_millis(50));
    assert!(m.pick(&ctx, PickerPurpose::OpenFolder, m.open_folder_spec()));
    wait_dialog(&dialog);
    assert_eq!(*dialog.starts.lock().unwrap(), [None]);
    drop(hold);
    let chosen = root.join("chosen");
    answer.send(Some(chosen.clone())).unwrap();
    wait_closed(&m.picker);
    assert_eq!(dialog.starts.lock().unwrap().len(), 1, "one dialog");
    let taken: Vec<_> = m.picker.take().into_iter().map(|p| p.path).collect();
    assert_eq!(taken, [Some(chosen)], "the user's answer, once");

    m.settings.last_export_folder = Some(root.join("slow"));
    m.settings.recent = vec![root.join("near").join("proj")];
    // The near folder has to answer within the limit, on a loaded machine too.
    let (dialog, answer, _hold) = slow(&m, Duration::from_secs(5));
    assert!(m.pick_export_folder(&ctx));
    wait_dialog(&dialog);
    assert_eq!(*dialog.starts.lock().unwrap(), [Some(root.join("near"))]);
    answer.send(None).unwrap();
    wait_closed(&m.picker);
}

/// Note RQ4: until the dialog opens, the buttons that are off say what Tessalith waits for.
#[test]
fn the_buttons_say_that_the_start_folder_is_looked_for() {
    let slow_dir = Path::new("root").join("slow");
    let m = AppModel::placeholder(GuiSettings {
        recent: vec![slow_dir.join("proj")],
        ..GuiSettings::default()
    });
    let (dialog, answer, hold) = slow(&m, Duration::from_secs(30));
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            instant_tips(ctx);
        })
        .with_size(egui::vec2(900.0, 200.0))
        .build_ui_state(
            |ui, m: &mut AppModel| sdc_gui::ui::no_project_banner(ui, m),
            m,
        );
    h.run();
    let name = "Open a texture folder from the Meshes banner";
    h.get_by_label(name).click();
    h.run();
    h.get_by_label(name).hover();
    h.run();
    assert!(h.get_by_label(name).accesskit_node().is_disabled());
    h.get_by_label(LOOKING_HOVER);
    assert!(h.query_by_label(BUSY_HOVER).is_none());

    drop(hold);
    wait_dialog(&dialog);
    assert_eq!(*dialog.starts.lock().unwrap(), [Some(slow_dir)]);
    h.run();
    h.get_by_label(BUSY_HOVER);
    assert!(h.query_by_label(LOOKING_HOVER).is_none());
    answer.send(None).unwrap();
    wait_closed(&h.state().picker);
    h.run();
    assert!(!h.get_by_label(name).accesskit_node().is_disabled());
}

/// Polls until the Save report worker has answered.
fn settle_report(m: &mut AppModel) {
    let end = std::time::Instant::now() + Duration::from_secs(30);
    while m.report_saving {
        assert!(std::time::Instant::now() < end, "the report write landed");
        m.poll();
        std::thread::yield_now();
    }
}

#[test]
fn save_report_writes_on_a_worker_and_says_so() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model();
    let report = d.path().join("r.md");
    ask(
        &m.picker,
        PickerPurpose::SaveReport {
            generation: m.drawer_epoch,
        },
        None,
        Some(report.clone()),
    );
    m.poll();
    assert!(m.report_saving, "the write runs on a worker");
    settle_report(&mut m);
    assert!(report.is_file());
    assert!(
        m.status_line.starts_with("Saved report: "),
        "{}",
        m.status_line
    );
    assert!(m
        .messages
        .toasts()
        .iter()
        .any(|t| t.text.starts_with("Saved report: ")));
    // A path that cannot be written: the error goes to the status line and a toast, no dialog.
    ask(
        &m.picker,
        PickerPurpose::SaveReport {
            generation: m.drawer_epoch,
        },
        None,
        Some(d.path().to_path_buf()),
    );
    m.poll();
    settle_report(&mut m);
    assert!(
        m.status_line.starts_with("Could not write the report"),
        "{}",
        m.status_line
    );
    assert!(m.dialog.is_none());
}

/// Owner ruling (Note BV6): the export folder is per project. It is saved in that project's sdc-project.toml; another
/// project keeps the app-wide default from gui.toml, which picking no longer changes.
#[test]
fn the_export_folder_is_per_project() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(&d.path().join("a"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let default = m.settings.export_folder.clone();
    let root_a = m.root.clone().unwrap();
    let out_a = d.path().join("out-a");
    m.set_export_folder(out_a.clone());
    assert_eq!(m.export_root(), out_a);
    assert_eq!(m.settings.export_folder, default, "gui.toml is not changed");
    let saved = std::fs::read_to_string(root_a.join("sdc-project.toml")).unwrap();
    assert!(saved.contains("export_folder"), "{saved}");
    assert!(m.wait_idle(Duration::from_secs(60)));

    let root_b = mod_folder(&d.path().join("b"));
    m.open_folder(root_b);
    assert!(m.wait_idle(Duration::from_secs(60)));
    // Note FB1: project b has none, and the gui.toml default is no longer inherited.
    assert_eq!(m.export_folder_chosen(), None);
    assert_eq!(m.export_root(), m.root.clone().unwrap().join("sdc-out"));

    m.open_folder(root_a);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.export_root(), out_a);
}

#[test]
fn a_close_cancels_an_open_picker_answer_even_if_the_window_stays() {
    let d = tempfile::tempdir().unwrap();
    let other = mod_folder(&d.path().join("other"));
    let mut m = opened(&d.path().join("project"));
    let root = m.root.clone();
    m.set_json_name("Edited");
    let (dialog, answer) = fake();
    m.picker.set_backend(dialog.clone());
    assert!(m.picker.request(
        &egui::Context::default(),
        PickerPurpose::OpenFolder,
        None,
        PickerSpec::folder()
    ));
    wait_dialog(&dialog);
    assert!(!m.request_close());
    m.dialog = None;
    answer.send(Some(other.clone())).unwrap();
    wait_closed(&m.picker);
    m.poll();
    m.open_wanted();
    assert_eq!(m.dialog, None);
    assert_eq!(m.root, root);
    assert!(m
        .messages
        .entries()
        .any(|e| e.text.contains(&other.display().to_string())));
}
