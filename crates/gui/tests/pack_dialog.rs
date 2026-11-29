//! The Pack dialog (Note IK9): the draft, the job on its thread, its summary or failure, the folder pickers and the
//! Files tab's Pack… button. Fixtures are generated payloads in temp folders (bytes, not real DDS; Pack never parses
//! them). The dialog harness draws the dialogs only and does not poll, so each loop turn polls the model itself.
mod support;

use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::export::Pace;
use sdc_gui::model::shell::ShellRequest;
use sdc_gui::model::{AppModel, Dialog, PackState};
use sdc_gui::settings::GuiSettings;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

type H = Harness<'static, AppModel>;

/// 100 KiB noise files: 4 fit 414 720 bytes, so 12 of them make three archives.
const CAP3: &str = "414720";

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut v = Vec::with_capacity(len + 8);
    while v.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.truncate(len);
    v
}

fn add(input: &Path, rel: &str, bytes: &[u8]) {
    let p = input.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// An export folder `Mod` under `dir` holding twelve 100 KiB textures.
fn twelve(dir: &Path) -> PathBuf {
    let input = dir.join("Mod");
    for i in 0..12 {
        add(
            &input,
            &format!(r"textures\l\{i:02}.dds"),
            &noise(102_400, i),
        );
    }
    input
}

/// A model with no project whose export folder is `export`.
fn model(export: &Path) -> AppModel {
    AppModel::placeholder(GuiSettings {
        export_folder: Some(export.to_owned()),
        ..GuiSettings::default()
    })
}

fn harness(m: AppModel) -> H {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(
            |ui, m: &mut AppModel| sdc_gui::ui::dialogs::draw(ui.ctx(), m),
            m,
        );
    // The modal's first frames size and fade it in; a click before they pass lands on the old layout.
    h.run_steps(6);
    h
}

/// Polls and draws until `done` holds, within 30 s.
fn run_until(h: &mut H, what: &str, done: impl Fn(&AppModel) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        h.state_mut().poll();
        h.run_steps(1);
        if done(h.state()) {
            return;
        }
        assert!(Instant::now() < end, "{what} within 30 s");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn is_done(m: &AppModel) -> bool {
    matches!(m.pack_state(), PackState::Done(_))
}

/// The names in `dest` outside `_sdc`, sorted.
fn names(dest: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dest) else {
        return Vec::new();
    };
    let mut v: Vec<String> = rd
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "_sdc")
        .collect();
    v.sort();
    v
}

fn disabled(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::Button, label)
        .accesskit_node()
        .is_disabled()
}

/// Clears the text field `label` in the draft first (`clear`), then types `text` into it through the UI.
fn type_into(h: &mut H, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, label)
        .type_text(text);
    h.run();
}

#[test]
fn pack_writes_archives_and_shows_summary() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    let mut m = model(&input);
    m.open_pack_dialog();
    // The defaults: the export folder, its name, a folder beside it, CAO's cap.
    let draft = m.pack.draft.clone();
    assert_eq!(draft.input, input);
    assert_eq!(draft.name, "Mod");
    assert_eq!(draft.dest, d.path().join("Mod packed"));
    assert_eq!(draft.max_size_text, "2115271393");
    assert!(!draft.keep_main_free && !draft.loader_plugin);
    m.pack.draft.dest = dest.clone();
    m.pack.draft.name.clear();
    m.pack.draft.max_size_text.clear();
    let mut h = harness(m);
    type_into(&mut h, "Name", "X");
    type_into(&mut h, "Max size", CAP3);
    assert_eq!(h.state().pack.draft.name, "X");
    assert_eq!(h.state().pack.draft.max_size_text, CAP3);
    h.get_by_label("Add a loader plugin (X.esp)").click();
    h.run();
    assert!(h.state().pack.draft.loader_plugin);
    assert!(!h.state().pack.draft.keep_main_free);
    h.get_by_role_and_label(Role::Button, "Pack").click();
    h.run_steps(1);
    run_until(&mut h, "the pack", is_done);
    h.run();
    let PackState::Done(Ok(r)) = h.state().pack_state() else {
        panic!("{:?}", h.state().pack_state())
    };
    assert_eq!(r.archives.len(), 3, "{r:?}");
    assert_eq!(
        names(&dest),
        [
            "X - Textures.bsa",
            "X.bsa",
            "X.esp",
            "X1 - Textures.bsa",
            "X1.esp"
        ]
    );
    for shown in ["X - Textures.bsa  ", "X1 - Textures.bsa  ", "Wrote X.esp"] {
        assert_eq!(
            h.query_all_by_label_contains(shown).count(),
            1,
            "{shown} in the summary"
        );
    }
    assert!(
        h.query_by_label_contains("of textures packed into")
            .is_some(),
        "the saving line"
    );
    h.get_by_role_and_label(Role::Button, "Open folder").click();
    h.run();
    assert_eq!(h.state_mut().take_shell(), vec![ShellRequest::Open(dest)]);
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run();
    assert_eq!(h.state().dialog, None);
}

#[test]
fn bad_size_disables_pack() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let mut m = model(&input);
    m.open_pack_dialog();
    let mut h = harness(m);
    h.run();
    assert!(!disabled(&h, "Pack"), "the default draft can pack");
    assert!(h.query_by_label_contains("is not a size").is_none());
    // Note FC5: Enter never starts a write, even on a draft that can pack.
    h.key_press(egui::Key::Enter);
    h.run();
    h.state_mut().poll();
    assert!(matches!(h.state().pack_state(), PackState::Editing));
    h.state_mut().pack.draft.max_size_text = "abc".into();
    h.run();
    assert!(disabled(&h, "Pack"), "a size that does not parse");
    assert_eq!(
        h.query_all_by_label_contains("\"abc\" is not a size")
            .count(),
        1,
        "the parse error under the field"
    );
}

#[test]
fn cancel_while_running_leaves_no_files() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    let mut m = model(&input);
    m.open_pack_dialog();
    m.pack.draft.dest = dest.clone();
    m.pack.draft.name = "X".into();
    let (release, hold) = channel::<()>();
    m.pack.hold_after_first_file = Some(hold);
    let mut h = harness(m);
    h.get_by_role_and_label(Role::Button, "Pack").click();
    h.run_steps(1);
    run_until(
        &mut h,
        "the first progress",
        |m| matches!(m.pack_state(), PackState::Running { progress, .. } if progress.files_done == 1),
    );
    assert!(
        h.query_by_label_contains("Packing 1/12").is_some(),
        "the count"
    );
    // Esc keeps the job: only the button cancels it.
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().dialog, Some(Dialog::Pack), "Esc while running");
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(2);
    h.state_mut().poll();
    assert_eq!(h.state().dialog, Some(Dialog::Pack), "the dialog stays");
    assert!(h.state().pack.running(), "until the job ends");
    release.send(()).unwrap();
    run_until(&mut h, "the cancel", is_done);
    let PackState::Done(Err(f)) = h.state().pack_state() else {
        panic!("{:?}", h.state().pack_state())
    };
    assert_eq!(f.message, "cancelled");
    // Only Pack's lock and its empty work folders may be left.
    assert!(names(&dest).is_empty(), "{:?}", names(&dest));
    let sdc = dest.join("_sdc");
    let mut left: Vec<String> = std::fs::read_dir(&sdc)
        .map(|rd| {
            rd.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    left.sort();
    for n in &left {
        assert!(
            ["pack.lock", "tmp", "displaced"].contains(&n.as_str()),
            "_sdc holds {n} after a cancel: {left:?}"
        );
    }
    for folder in ["tmp", "displaced"] {
        let p = sdc.join(folder);
        if p.exists() {
            let inside: Vec<_> = std::fs::read_dir(&p).unwrap().collect();
            assert!(inside.is_empty(), "_sdc\\{folder} holds {inside:?}");
        }
    }
}

#[test]
fn nothing_to_pack_shows_reasons() {
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("Mod");
    add(&input, "textures\\é.dds", &noise(1024, 1));
    let mut m = model(&input);
    m.open_pack_dialog();
    m.pack.draft.dest = d.path().join("out");
    let mut h = harness(m);
    h.get_by_role_and_label(Role::Button, "Pack").click();
    h.run_steps(1);
    run_until(&mut h, "the pack", is_done);
    h.run();
    let PackState::Done(Err(f)) = h.state().pack_state() else {
        panic!("{:?}", h.state().pack_state())
    };
    assert_eq!(f.loose.len(), 1, "{f:?}");
    assert!(
        h.query_by_label_contains("no packable .dds files")
            .is_some(),
        "the failure"
    );
    assert_eq!(
        h.query_all_by_label("textures\\é.dds (not ASCII)").count(),
        1,
        "the loose file and its reason"
    );
}

/// A failure keeps its own text in the body, in red, and Open folder stays on for a destination that is there.
#[test]
fn a_foreign_file_stops_the_pack_and_open_folder_stays() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    add(&dest, "X - Textures.bsa", b"not Pack's archive");
    let mut m = model(&input);
    m.open_pack_dialog();
    m.pack.draft.dest = dest.clone();
    m.pack.draft.name = "X".into();
    let mut h = harness(m);
    h.get_by_role_and_label(Role::Button, "Pack").click();
    h.run_steps(1);
    run_until(&mut h, "the pack", is_done);
    h.run();
    let PackState::Done(Err(f)) = h.state().pack_state() else {
        panic!("{:?}", h.state().pack_state())
    };
    assert!(f.message.contains("is not a file Pack wrote"), "{f:?}");
    assert_eq!(
        h.query_all_by_label(&format!("Pack stopped: {}", f.message))
            .count(),
        1,
        "the error's own text in the body"
    );
    assert_eq!(
        std::fs::read(dest.join("X - Textures.bsa")).unwrap(),
        b"not Pack's archive"
    );
    assert!(!disabled(&h, "Open folder"));
    h.get_by_role_and_label(Role::Button, "Open folder").click();
    h.run();
    assert_eq!(h.state_mut().take_shell(), vec![ShellRequest::Open(dest)]);
}

#[test]
fn choose_destination_and_input_use_picker() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let (a, b, c) = (d.path().join("a"), d.path().join("b"), d.path().join("c"));
    let mut m = model(&input);
    m.open_pack_dialog();
    let default_dest = m.pack.draft.dest.clone();
    let mut h = harness(m);
    let answer = |h: &mut H, p: &Path| {
        let (backend, _) = support::recording_picker(Some(p.to_owned()));
        h.state().picker.set_backend(backend);
    };
    answer(&mut h, &a);
    h.get_by_label("Choose the destination folder").click();
    h.run();
    support::wait_picker(h.state_mut());
    assert_eq!(h.state().pack.draft.dest, a);
    answer(&mut h, &b);
    h.get_by_label("Choose the folder to pack").click();
    h.run();
    support::wait_picker(h.state_mut());
    assert_eq!(h.state().pack.draft.input, b);
    assert_eq!(h.state().pack.draft.dest, a, "the other field is kept");

    // Late answers: each guard on its own.
    let ctx = egui::Context::default();
    let mut wrong = Vec::new();
    answer(&mut h, &c);
    let m = h.state_mut();
    // 1. The dialog was closed while the picker was open.
    assert!(m.pick_pack_folder(&ctx, false));
    m.dialog = None;
    support::wait_picker(m);
    if m.pack.draft.dest != a {
        wrong.push("an answer after the dialog closed changed the destination");
    }
    // 2. Closed and opened again: the answer belongs to the earlier dialog.
    m.open_pack_dialog();
    assert!(m.pick_pack_folder(&ctx, true));
    m.dialog = None;
    m.open_pack_dialog();
    support::wait_picker(m);
    if m.pack.draft.input != input || m.pack.draft.dest != default_dest {
        wrong.push("an answer from before a reopen changed the reopened dialog");
    }
    // 3. The pack started while the picker was open.
    assert!(m.pick_pack_folder(&ctx, false));
    m.pack.state = PackState::Running {
        progress: Default::default(),
        pace: Pace::new(Instant::now()),
    };
    support::wait_picker(m);
    if m.pack.draft.dest != default_dest {
        wrong.push("an answer while running changed the destination");
    }
    m.pack.state = PackState::Editing;
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn drawer_button_disabled_while_export_runs() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let files_tab = |m: AppModel| {
        Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(1600.0, 600.0))
            .build_ui_state(
                |ui, m: &mut AppModel| {
                    let mut st = sdc_gui::ui::drawer::DrawerState::default();
                    sdc_gui::ui::drawer::files_tab(ui, m, &mut st);
                },
                m,
            )
    };
    // An export folder that is not there yet: off, with export_folder_check's reason.
    let missing = model(&d.path().join("not yet"));
    let why = missing.export_folder_state().folder.unwrap_err();
    let mut h = files_tab(missing);
    h.run();
    assert!(disabled(&h, "Pack…"), "no export folder on disk");
    assert_eq!(
        h.get_by_role_and_label(Role::Button, "Pack…")
            .accesskit_node()
            .description()
            .as_deref(),
        Some(why.as_str())
    );
    // An export is running: off.
    let mut m = model(&input);
    m.export.running = Some(Default::default());
    let mut h = files_tab(m);
    // The progress line asks for repaints while the export runs: steps, not `run()`.
    h.run_steps(3);
    assert!(disabled(&h, "Pack…"), "an export is running");
    // Once it ends, the button opens the dialog.
    h.state_mut().export.running = None;
    h.run();
    assert!(!disabled(&h, "Pack…"));
    h.get_by_role_and_label(Role::Button, "Pack…").click();
    h.run();
    assert_eq!(h.state().dialog, Some(Dialog::Pack));
    assert_eq!(h.state().pack.draft.input, input);
}
