//! The Pack dialog (Note IK9): the draft, the job on its thread, its summary or failure, the folder pickers and the
//! Files tab's Pack… button. Fixtures are generated payloads in temp folders (bytes, not real DDS; Pack never parses
//! them). The dialog harness draws the dialogs only and does not poll, so each loop turn polls the model itself.
use crate::support;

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

/// The names in `dir`, sorted; a folder that is not there is empty, any other read error fails the test.
fn listing(dir: &Path) -> Vec<String> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => panic!("{}: {e}", dir.display()),
    };
    let mut v: Vec<String> = rd
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// The names in `dest` outside `_sdc`, sorted.
fn names(dest: &Path) -> Vec<String> {
    let mut v = listing(dest);
    v.retain(|n| n != "_sdc");
    v
}

fn disabled(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::Button, label)
        .accesskit_node()
        .is_disabled()
}

/// The AccessKit description of the button `label` (a disabled button's reason).
fn reason(h: &H, label: &str) -> Option<String> {
    h.get_by_role_and_label(Role::Button, label)
        .accesskit_node()
        .description()
}

/// Polls the model alone (no frames) until `done` holds, within 30 s.
fn poll_until(m: &mut AppModel, what: &str, done: impl Fn(&AppModel) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done(m) {
        assert!(Instant::now() < end, "{what} within 30 s");
        std::thread::sleep(Duration::from_millis(10));
        m.poll();
    }
}

fn first_file(m: &AppModel) -> bool {
    matches!(m.pack_state(), PackState::Running { progress, .. } if progress.files_done == 1)
}

/// A model with the dialog open on the twelve-file fixture, Name `X`, destination `dest`.
fn ready(input: &Path, dest: &Path) -> AppModel {
    let mut m = model(input);
    m.open_pack_dialog();
    dest.clone_into(&mut m.pack.draft.dest);
    m.pack.draft.name = "X".into();
    m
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
    let why = "\"abc\" is not a size: give bytes, or a number with K, M or G";
    assert_eq!(
        h.query_all_by_label(why).count(),
        1,
        "the parse error under the field"
    );
    assert_eq!(reason(&h, "Pack").as_deref(), Some(why), "and on Pack");
}

/// Note NW1 guard: a bare `AppModel` (no app to release the Archives page) starts Pack at the click itself.
#[test]
fn a_bare_model_pack_click_still_starts_pack() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    let mut h = harness(ready(&input, &dest));
    h.run();
    h.get_by_role_and_label(Role::Button, "Pack").click();
    h.run_steps(1);
    assert!(
        !matches!(h.state().pack_state(), PackState::Editing),
        "the click starts Pack with no app frame"
    );
    run_until(&mut h, "the pack", is_done);
}

/// Note FC5: egui turns Enter or Space on a focused button into a click; on Pack that click starts nothing. A
/// pointer click (`pack_writes_archives_and_shows_summary`) and an AccessKit click start it.
#[test]
fn focused_pack_ignores_enter_and_space() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    for key in [egui::Key::Enter, egui::Key::Space] {
        let dest = d.path().join(format!("out-{key:?}"));
        let mut h = harness(ready(&input, &dest));
        h.run();
        h.get_by_role_and_label(Role::Button, "Pack").focus();
        h.run();
        assert!(h.get_by_role_and_label(Role::Button, "Pack").is_focused());
        h.key_press(key);
        h.run();
        h.state_mut().poll();
        assert!(
            matches!(h.state().pack_state(), PackState::Editing),
            "{key:?} on the focused Pack"
        );
        assert!(names(&dest).is_empty(), "{key:?}: nothing written");
    }
    let dest = d.path().join("out-accesskit");
    let mut h = harness(ready(&input, &dest));
    h.run();
    h.get_by_role_and_label(Role::Button, "Pack")
        .click_accesskit();
    h.run_steps(1);
    assert!(
        !matches!(h.state().pack_state(), PackState::Editing),
        "an AccessKit click starts it"
    );
    run_until(&mut h, "the pack", is_done);
    assert_eq!(names(&dest), ["X - Textures.bsa"]);
}

/// Note FC5 decides by the click itself, not by the keys of its frame: a pointer or AccessKit click on the focused
/// Pack starts it even when Space or Enter is pressed in the same frame.
#[test]
fn a_click_with_a_key_in_the_same_frame_starts_pack() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    for (key, accesskit) in [
        (egui::Key::Space, false),
        (egui::Key::Space, true),
        (egui::Key::Enter, true),
        (egui::Key::Enter, false),
    ] {
        let source = if accesskit {
            "an AccessKit"
        } else {
            "a pointer"
        };
        let what = format!("{key:?} with {source} click");
        let dest = d.path().join(format!("out-{key:?}-{accesskit}"));
        let mut h = harness(ready(&input, &dest));
        h.run();
        h.get_by_role_and_label(Role::Button, "Pack").focus();
        h.run();
        assert!(h.get_by_role_and_label(Role::Button, "Pack").is_focused());
        // kittest runs one frame per queued event, so the frame's events go straight into its input: the key press,
        // then the click (the AccessKit one is the single queued event, and `step` adds it to that same input).
        let at = h
            .get_by_role_and_label(Role::Button, "Pack")
            .rect()
            .center();
        let mut events = Vec::new();
        for pressed in [true, false] {
            events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
        }
        if accesskit {
            h.input_mut().events.extend(events);
            h.get_by_role_and_label(Role::Button, "Pack")
                .click_accesskit();
        } else {
            events.push(egui::Event::PointerMoved(at));
            for pressed in [true, false] {
                events.push(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            h.input_mut().events.extend(events);
        }
        h.step();
        assert!(
            !matches!(h.state().pack_state(), PackState::Editing),
            "{what}: it starts"
        );
        run_until(&mut h, "the pack", is_done);
        assert_eq!(names(&dest), ["X - Textures.bsa"], "{what}");
    }
}

/// Busy pickers and a destination that is not there say why their buttons are off, on hover and to AccessKit.
#[test]
fn off_buttons_give_their_reason() {
    use sdc_gui::model::picker::{PickerBackend, PickerSpec, BUSY_HOVER};
    use std::sync::Mutex;
    struct Blocked(
        std::sync::mpsc::Sender<()>,
        Mutex<std::sync::mpsc::Receiver<()>>,
    );
    impl PickerBackend for Blocked {
        fn pick(&self, _: &PickerSpec) -> Option<PathBuf> {
            let _ = self.0.send(());
            let _ = self.1.lock().unwrap().recv();
            None
        }
    }
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let mut h = harness(ready(&input, &d.path().join("out")));
    let (release, wait) = channel();
    let (open, opened) = channel();
    h.state()
        .picker
        .set_backend(std::sync::Arc::new(Blocked(open, Mutex::new(wait))));
    h.get_by_label("Choose the folder to pack").click();
    h.run();
    opened
        .recv_timeout(Duration::from_secs(30))
        .expect("the dialog opens");
    h.run();
    for b in ["Choose the folder to pack", "Choose the destination folder"] {
        assert!(disabled(&h, b), "{b}");
        assert_eq!(reason(&h, b).as_deref(), Some(BUSY_HOVER), "{b}");
    }
    release.send(()).unwrap();
    support::wait_picker(h.state_mut());
    h.run();
    assert!(!disabled(&h, "Choose the folder to pack"));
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
    // A second Cancel could do nothing more: it is off with its reason, and the dialog says Pack is stopping.
    assert!(disabled(&h, "Cancel"), "Cancel once Pack is stopping");
    assert_eq!(
        reason(&h, "Cancel").as_deref(),
        Some("Pack is already stopping")
    );
    assert!(h.query_by_label_contains("Stopping").is_some());
    release.send(()).unwrap();
    run_until(&mut h, "the cancel", is_done);
    let PackState::Done(Err(f)) = h.state().pack_state() else {
        panic!("{:?}", h.state().pack_state())
    };
    assert_eq!(f.message, "cancelled");
    // Only Pack's lock and its empty work folders may be left.
    assert!(names(&dest).is_empty(), "{:?}", names(&dest));
    let sdc = dest.join("_sdc");
    let left = listing(&sdc);
    for n in &left {
        assert!(
            ["pack.lock", "tmp", "displaced"].contains(&n.as_str()),
            "_sdc holds {n} after a cancel: {left:?}"
        );
    }
    for folder in ["tmp", "displaced"] {
        let inside = listing(&sdc.join(folder));
        assert!(inside.is_empty(), "_sdc\\{folder} holds {inside:?}");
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

/// Note RQ2: Pack replaces the archives of an earlier run only after the user said so. Enter keeps them, and an archive
/// that changed while the question was up is asked about again.
#[test]
fn a_second_pack_asks_before_it_replaces_the_archives() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    let bsa = dest.join("X - Textures.bsa");
    let mut h = harness(ready(&input, &dest));
    let click = |h: &mut H, label: &str| {
        h.get_by_role_and_label(Role::Button, label).click();
        h.run_steps(1);
        run_until(h, label, |m| !m.pack.running());
        h.run();
    };
    click(&mut h, "Pack");
    assert!(is_done(h.state()), "the first pack finds nothing to ask");
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run();
    let first = std::fs::read(&bsa).unwrap();

    // Another mod's textures, under the same name into the same folder.
    add(&input, r"textures\l\00.dds", &noise(102_400, 99));
    h.state_mut().open_pack_dialog();
    h.state_mut().pack.draft.dest = dest.clone();
    h.state_mut().pack.draft.name = "x".into();
    h.run();
    click(&mut h, "Pack");
    assert!(std::fs::read(&bsa).unwrap() == first, "nothing yet");
    let row = h.query_all_by_label_contains("X - Textures.bsa").count();
    assert_eq!(row, 1, "the question names the archive");
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(matches!(h.state().pack_state(), PackState::Editing));
    assert_eq!(h.state().pack.draft.name, "x", "the form is as it was");
    assert!(std::fs::read(&bsa).unwrap() == first, "Enter keeps it");

    click(&mut h, "Pack");
    let changed = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let file = std::fs::File::options().write(true).open(&bsa).unwrap();
    file.set_modified(changed).unwrap();
    drop(file);
    click(&mut h, "Replace 1 archive");
    assert!(std::fs::read(&bsa).unwrap() == first, "asked again");
    click(&mut h, "Replace 1 archive");
    assert!(
        matches!(h.state().pack_state(), PackState::Done(Ok(_))),
        "{:?}",
        h.state().pack_state()
    );
    assert!(std::fs::read(&bsa).unwrap() != first, "replaced");
}

/// Packs the draft as it is now. True when it ended in the question, false when it packed.
fn asks(m: &mut AppModel) -> bool {
    m.start_pack();
    poll_until(m, "the pack or its question", |m| !m.pack.running());
    match m.pack_state() {
        PackState::Asking(_) => {
            m.keep_packed();
            true
        }
        PackState::Done(Ok(_)) => {
            m.close_pack_result();
            false
        }
        other => panic!("{other:?}"),
    }
}

/// Note RQ2: with the Name and the Destination at the folder's defaults, the archives there are of the same folder, so
/// packing it again asks nothing.
#[test]
fn packing_the_same_folder_again_with_the_defaults_asks_nothing() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let mut m = model(&input);
    m.open_pack_dialog();
    let bsa = m.pack.draft.dest.join("Mod - Textures.bsa");
    assert!(!asks(&mut m));
    let first = std::fs::read(&bsa).unwrap();
    add(&input, r"textures\l\00.dds", &noise(102_400, 99));
    m.open_pack_dialog();
    assert!(!asks(&mut m));
    assert!(std::fs::read(&bsa).unwrap() != first, "packed again");
}

/// Note RQ2: a Name or a Destination that isn't the folder's default can hold another mod's archives.
#[test]
fn a_name_or_destination_that_is_not_the_default_asks() {
    let d = tempfile::tempdir().unwrap();
    let a = twelve(d.path());
    let b = d.path().join("B");
    add(&b, r"textures\b.dds", &noise(102_400, 50));
    let mut m = model(&a);
    m.open_pack_dialog();
    let (name, dest) = (m.pack.draft.name.clone(), m.pack.draft.dest.clone());
    assert!(!asks(&mut m), "the first pack of mod A");

    // Mod B with mod A's Name and Destination.
    m.settings.export_folder = Some(b);
    m.open_pack_dialog();
    m.pack.draft.name = name;
    m.pack.draft.dest = dest;
    assert!(asks(&mut m), "both are mod A's");

    // Only one of the two is typed: the second pack finds the first one's archives.
    for typed_name in [true, false] {
        m.dialog = None;
        m.open_pack_dialog();
        m.pack.draft.name = "B".into();
        m.pack.draft.dest = d.path().join("B packed");
        if typed_name {
            m.pack.draft.name = "Typed".into();
        } else {
            m.pack.draft.dest = d.path().join("Typed");
        }
        let draft = (m.pack.draft.name.clone(), m.pack.draft.dest.clone());
        assert!(!asks(&mut m), "nothing there yet: {draft:?}");
        m.open_pack_dialog();
        (m.pack.draft.name, m.pack.draft.dest) = draft;
        assert!(asks(&mut m), "typed name: {typed_name}");
    }
}

/// Packs `m`'s draft, which Pack must refuse without a question; its reason.
fn refused(m: &mut AppModel) -> String {
    m.start_pack();
    poll_until(m, "the refusal", |m| !m.pack.running());
    match m.pack_state() {
        PackState::Done(Err(f)) => f.message.clone(),
        other => panic!("{other:?}"),
    }
}

/// Notes IK5, RQ2: a record behind a link isn't read, so nothing is offered from it. Catches a question about archives
/// that a record elsewhere names; Pack refuses the link, and says so.
#[cfg(windows)]
#[test]
fn a_linked_pack_record_is_refused_without_a_question() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let real = d.path().join("real");
    let mut m = ready(&input, &real);
    assert!(!asks(&mut m), "a pack elsewhere writes the record");
    let archive = "X - Textures.bsa";

    let folder = d.path().join("linked folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::copy(real.join(archive), folder.join(archive)).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(folder.join("_sdc"))
        .arg(real.join("_sdc"))
        .output()
        .unwrap();
    assert!(made.status.success(), "mklink /J");
    let why = refused(&mut ready(&input, &folder));
    assert!(why.contains("is a link"), "{why}");

    let file = d.path().join("linked file");
    std::fs::create_dir_all(file.join("_sdc")).unwrap();
    std::fs::copy(real.join(archive), file.join(archive)).unwrap();
    let record = Path::new("_sdc").join("pack-x.json");
    if let Err(e) = std::os::windows::fs::symlink_file(real.join(&record), file.join(&record)) {
        assert_eq!(
            e.raw_os_error(),
            Some(1314),
            "cannot create file symlink: {e}"
        );
        eprintln!("skipped: missing privilege to create a symbolic link ({e})");
    } else {
        let why = refused(&mut ready(&input, &file));
        assert!(why.contains("is a link"), "{why}");
    }
}

/// Note RQ2: a record that names a file outside the destination is refused as a whole; nothing outside is looked at or
/// listed.
#[test]
fn a_pack_record_that_names_a_path_is_refused_without_a_question() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    let mut m = ready(&input, &dest);
    assert!(!asks(&mut m), "the first pack");
    let record = dest.join("_sdc").join("pack-x.json");
    let text = std::fs::read_to_string(&record).unwrap();
    let edited = text.replace("X - Textures.bsa", "../out/X - Textures.bsa");
    assert_ne!(edited, text);
    std::fs::write(&record, edited).unwrap();
    let why = refused(&mut ready(&input, &dest));
    assert!(why.contains("is not a name Pack writes"), "{why}");
}

/// The question about 200 archives draws only the rows in view.
#[test]
fn the_question_builds_only_the_rows_in_view() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    let files: Vec<String> = (1..=200).map(|i| format!("X{i}.bsa")).collect();
    for f in &files {
        add(&dest, f, b"old");
    }
    let listed: Vec<String> = files
        .iter()
        .map(|f| {
            let sha = "a".repeat(64);
            format!(
                r#"{{"file":"{f}","writer":"pack","accepted":[{{"sha256":"{sha}","size":3}}],"pending_removal":false}}"#
            )
        })
        .collect();
    let record = format!(
        r#"{{"version":2,"name":"X","files":[{}]}}"#,
        listed.join(",")
    );
    add(&dest, r"_sdc\pack-x.json", record.as_bytes());
    let mut m = ready(&input, &dest);
    m.start_pack();
    poll_until(&mut m, "the question", |m| !m.pack.running());
    let PackState::Asking(found) = m.pack_state() else {
        panic!("{:?}", m.pack_state())
    };
    assert_eq!(found.len(), 200);
    let h = harness(m);
    let rows = h.query_all_by_label_contains(".bsa").count();
    assert!(
        (1..40).contains(&rows),
        "{rows} rows built for 200 archives"
    );
}

/// A record copied from another pack lists archives Pack can't have written under this name: `vfs` refuses it, so
/// there is nothing to ask.
#[test]
fn a_record_that_lists_another_packs_archive_is_refused_without_a_question() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    add(&dest, "Other - Textures.bsa", b"another pack's");
    add(
        &dest,
        r"_sdc\pack-x.json",
        br#"{"version":1,"name":"X","files":[{"file":"Other - Textures.bsa","accepted":[],"pending_removal":false}]}"#,
    );
    let why = refused(&mut ready(&input, &dest));
    assert!(why.contains("is not a name Pack writes"), "{why}");
}

/// The record of pack `X1` copied to `X`'s: `X1 - Textures.bsa` is a name `X` could write too, as its archive 1, but
/// the record is another pack's, so `vfs` refuses it and there is nothing to approve.
#[test]
fn another_packs_record_with_a_name_this_one_could_write_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    let mut m = ready(&input, &dest);
    m.pack.draft.name = "X1".into();
    assert!(!asks(&mut m), "the first pack");
    let sdc = dest.join("_sdc");
    std::fs::copy(sdc.join("pack-x1.json"), sdc.join("pack-x.json")).unwrap();
    let why = refused(&mut ready(&input, &dest));
    assert!(why.starts_with("Pack will refuse: "), "{why}");
    assert!(why.contains(r#"it is the record of "X1""#), "{why}");
}

/// A cancel that comes before the question lands ends the job; no question comes up after it.
#[test]
fn a_cancel_before_the_question_ends_the_pack() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    let mut m = ready(&input, &dest);
    m.start_pack();
    poll_until(&mut m, "the first pack", is_done);
    m.close_pack_result();
    m.open_pack_dialog();
    dest.clone_into(&mut m.pack.draft.dest);
    m.pack.draft.name = "X".into();
    m.start_pack();
    assert!(!m.request_close(), "a running Pack asks first");
    m.resolve_pack_running(true);
    poll_until(&mut m, "the cancel", |m| !m.pack.running());
    let PackState::Done(Err(f)) = m.pack_state() else {
        panic!("{:?}", m.pack_state())
    };
    assert_eq!(f.message, "cancelled");
    assert!(m.take_close_ready(), "the window closes");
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

/// Q109: the result words an archive's size as Create and `sdc pack` do (`vfs::human`).
#[test]
fn the_result_words_sizes_as_create_does() {
    use vfs::pack::{ArchiveSummary, PackReport};
    let d = tempfile::tempdir().unwrap();
    let mut m = ready(&twelve(d.path()), &d.path().join("out"));
    let archive = |file_name: &str, bytes| ArchiveSummary {
        file_name: file_name.into(),
        bytes,
        files: 1,
        lz4: 1,
        stored: 0,
        archive_flags: 0,
        file_flags: 0,
    };
    m.pack.state = PackState::Done(Ok(PackReport {
        archives: vec![archive("Big.bsa", 3 << 29), archive("Small.bsa", 900)],
        ..PackReport::default()
    }));
    let h = harness(m);
    for row in ["Big.bsa  1.5 GiB", "Small.bsa  900 B"] {
        assert_eq!(h.query_all_by_label_contains(row).count(), 1, "{row}");
    }
}

/// A publish that stopped part way shows Pack's whole message, which says per file what was already done: a removed
/// plugin is listed as removed, never as written.
#[test]
fn a_partial_publish_lists_what_was_done() {
    use vfs::pack::{Op, PackError};
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    let mut m = ready(&input, &dest);
    let e = PackError::PublishStopped {
        path: dest.join("X - Textures1.bsa"),
        kept_at: None,
        restored: false,
        not_back: None,
        written: vec![
            ("X - Textures.bsa".into(), Op::Replaced),
            ("X.esp".into(), Op::Removed),
        ],
    };
    m.pack.state = PackState::Done(Err(e.into()));
    let h = harness(m);
    let PackState::Done(Err(f)) = h.state().pack_state() else {
        unreachable!()
    };
    assert!(
        f.message
            .contains(r#"Already replaced: ["X - Textures.bsa"]. Already removed: ["X.esp"]."#),
        "{f:?}"
    );
    assert!(!f.message.contains("written"), "{f:?}");
    assert_eq!(
        h.query_all_by_label(&format!("Pack stopped: {}", f.message))
            .count(),
        1,
        "the whole message in the body"
    );
}

/// Important 1: the window's close request while Pack runs asks first (`Dialog::PackRunning`), as an export does.
/// Keep packing: no cancel, and the window stays when it ends. Stop: Pack is cancelled, and the window closes only
/// once the job has ended (`take_close_ready`), never while it is held mid-run.
#[test]
fn closing_the_window_waits_for_the_pack() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    for stop in [false, true] {
        let dest = d.path().join(format!("out-{stop}"));
        let mut m = ready(&input, &dest);
        let (release, hold) = channel::<()>();
        m.pack.hold_after_first_file = Some(hold);
        m.start_pack();
        poll_until(&mut m, "the first progress", first_file);
        assert!(
            !m.request_close(),
            "stop={stop}: a running Pack keeps the window"
        );
        assert_eq!(m.dialog, Some(Dialog::PackRunning));
        m.resolve_pack_running(stop);
        assert_eq!(m.dialog, Some(Dialog::Pack), "the Pack dialog shows again");
        m.poll();
        assert!(
            !m.take_close_ready(),
            "stop={stop}: not while the job is held"
        );
        assert!(m.pack.running());
        release.send(()).unwrap();
        poll_until(&mut m, "the end", is_done);
        let PackState::Done(r) = m.pack_state() else {
            unreachable!()
        };
        if stop {
            assert_eq!(r.as_ref().unwrap_err().message, "cancelled");
            assert!(m.take_close_ready(), "the window closes once it has ended");
            assert!(m.request_close(), "and nothing holds it then");
        } else {
            assert!(r.is_ok(), "{r:?}");
            assert!(!m.take_close_ready(), "Keep packing leaves the window open");
            assert_eq!(m.dialog, Some(Dialog::Pack), "with the result");
        }
    }
}

/// Once Pack is stopping (Stop in the close question, or the dialog's Cancel), a close request asks nothing: Keep
/// packing could not undo the cancel. The window waits, the dialog says Pack is stopping, and the window closes once
/// the job has ended.
#[test]
fn a_close_while_stopping_waits_without_asking() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    for by_question in [true, false] {
        let dest = d.path().join(format!("out-{by_question}"));
        let mut m = ready(&input, &dest);
        let (release, hold) = channel::<()>();
        m.pack.hold_after_first_file = Some(hold);
        m.start_pack();
        poll_until(&mut m, "the first progress", first_file);
        if by_question {
            assert!(!m.request_close());
            m.resolve_pack_running(true);
        } else {
            m.cancel_pack();
        }
        assert!(
            !m.request_close(),
            "by_question={by_question}: the window waits for the stopping job"
        );
        assert_eq!(
            m.dialog,
            Some(Dialog::Pack),
            "by_question={by_question}: no Keep packing once the cancel is set"
        );
        let mut h = harness(m);
        assert!(
            h.query_by_label_contains("Stopping").is_some(),
            "by_question={by_question}: the dialog says so"
        );
        assert!(!h.state_mut().take_close_ready(), "not while it is held");
        release.send(()).unwrap();
        run_until(&mut h, "the end", is_done);
        let PackState::Done(r) = h.state().pack_state() else {
            unreachable!()
        };
        assert_eq!(r.as_ref().unwrap_err().message, "cancelled");
        assert!(
            h.state_mut().take_close_ready(),
            "by_question={by_question}: the window closes once it has ended"
        );
    }
}

/// Important 3: a result that lands while the dialog is hidden (another dialog replaced it) comes back on the next
/// Pack…; only Close acknowledges it.
#[test]
fn a_hidden_result_stays_until_closed() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let mut m = ready(&input, &d.path().join("out"));
    let (release, hold) = channel::<()>();
    m.pack.hold_after_first_file = Some(hold);
    m.start_pack();
    poll_until(&mut m, "the first progress", first_file);
    m.dialog = None;
    release.send(()).unwrap();
    poll_until(&mut m, "the end", is_done);
    assert_eq!(m.dialog, None, "still hidden");
    m.open_pack_dialog();
    assert_eq!(m.dialog, Some(Dialog::Pack));
    assert!(
        matches!(m.pack_state(), PackState::Done(Ok(_))),
        "the result is still there: {:?}",
        m.pack_state()
    );
    let mut h = harness(m);
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run();
    assert_eq!(h.state().dialog, None);
    h.state_mut().open_pack_dialog();
    assert!(matches!(h.state().pack_state(), PackState::Editing));
    assert_eq!(
        h.state().pack.draft.name,
        "Mod",
        "a fresh draft after Close"
    );
}

/// Important 4: a report with many archives scrolls inside the dialog, and its footer stays on screen and clickable.
#[test]
fn a_long_report_keeps_the_footer_on_screen() {
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("Mod");
    // 40 incompressible 10 000-byte files and a 12 000-byte cap: one file per archive.
    for i in 0..40 {
        add(
            &input,
            &format!(r"textures\l\{i:02}.dds"),
            &noise(10_000, i),
        );
    }
    for i in 0..60 {
        add(&input, &format!(r"docs\note_{i:02}.txt"), b"loose");
    }
    let mut m = ready(&input, &d.path().join("out"));
    m.pack.draft.max_size_text = "12000".into();
    let mut h = harness(m);
    h.get_by_role_and_label(Role::Button, "Pack").click();
    h.run_steps(1);
    run_until(&mut h, "the pack", is_done);
    h.run();
    let PackState::Done(Ok(r)) = h.state().pack_state() else {
        panic!("{:?}", h.state().pack_state())
    };
    assert_eq!(r.archives.len(), 40, "premise: one row per archive");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));
    let close = h.get_by_role_and_label(Role::Button, "Close").rect();
    assert!(screen.contains_rect(close), "Close at {close:?}");
    let open = h.get_by_role_and_label(Role::Button, "Open folder").rect();
    assert!(screen.contains_rect(open), "Open folder at {open:?}");
    // Still there a few frames on: the body does not keep growing.
    h.run_steps(3);
    assert_eq!(
        h.get_by_role_and_label(Role::Button, "Close").rect(),
        close,
        "the footer stays put"
    );
    assert_eq!(
        h.query_all_by_role(Role::ScrollBar).count(),
        1,
        "the body scrolls"
    );
    // The loose rows are drawn only where they are on screen: none below the archives, a screenful once scrolled.
    let loose_rows = |h: &H| {
        h.query_all_by_label_contains("(not a .dds under textures\\)")
            .count()
    };
    assert_eq!(loose_rows(&h), 0, "off screen below the archives");
    h.get_by_label("Loose: 60 files").scroll_to_me();
    h.run();
    let shown = loose_rows(&h);
    assert!(shown > 0 && shown < 60, "{shown} of 60 loose rows drawn");
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run();
    assert_eq!(h.state().dialog, None, "Close is clickable");
}

/// Important 6: a worker that ends without its result is "the pack stopped"; the UI thread never stats the
/// destination, so Open folder is off with the reason, and later polls keep the failure.
#[test]
fn a_worker_that_ends_without_its_result() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let mut m = ready(&input, &dest);
    m.pack.drop_result = true;
    let mut h = harness(m);
    h.get_by_role_and_label(Role::Button, "Pack").click();
    h.run_steps(1);
    run_until(&mut h, "the end", is_done);
    for _ in 0..3 {
        h.state_mut().poll();
        h.run();
    }
    let PackState::Done(Err(f)) = h.state().pack_state() else {
        panic!("{:?}", h.state().pack_state())
    };
    assert_eq!(f.message, "the pack stopped");
    assert!(disabled(&h, "Open folder"), "the destination is unknown");
    assert_eq!(
        reason(&h, "Open folder").as_deref(),
        Some("Pack stopped before it could check the destination folder")
    );
}

/// A destination inside the textures being packed is refused before Pack creates it, so the worker finds no folder
/// there: Open folder is off and says why.
#[test]
fn open_folder_says_a_missing_destination() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = input.join("textures").join("packed");
    let mut h = harness(ready(&input, &dest));
    h.get_by_role_and_label(Role::Button, "Pack").click();
    h.run_steps(1);
    run_until(&mut h, "the end", is_done);
    h.run();
    let PackState::Done(Err(f)) = h.state().pack_state() else {
        panic!("{:?}", h.state().pack_state())
    };
    assert!(f.message.contains("inside the textures"), "{f:?}");
    assert!(!dest.exists(), "Pack refused before creating it");
    assert!(disabled(&h, "Open folder"), "the destination is not there");
    assert_eq!(
        reason(&h, "Open folder").as_deref(),
        Some("The destination folder is not there")
    );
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
    h.step();
    support::wait_picker(h.state_mut());
    h.run();
    assert_eq!(h.state().pack.draft.dest, a);
    answer(&mut h, &b);
    h.get_by_label("Choose the folder to pack").click();
    h.step();
    support::wait_picker(h.state_mut());
    h.run();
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

/// Note RQ1: a Name and Destination the dialog filled in belong to the folder they were made for; a value the user set
/// stays. Catches a pick that changes the folder alone, which packs mod B over mod A's archives.
#[test]
fn choosing_another_folder_moves_the_default_name_and_destination() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let (b, c) = (d.path().join("B"), d.path().join("C"));
    let mut m = model(&input);
    m.open_pack_dialog();
    let mut h = harness(m);
    let choose = |h: &mut H, p: &Path| {
        let (backend, _) = support::recording_picker(Some(p.to_owned()));
        h.state().picker.set_backend(backend);
        h.get_by_label("Choose the folder to pack").click();
        h.step();
        support::wait_picker(h.state_mut());
        h.run();
    };
    choose(&mut h, &b);
    let draft = &h.state().pack.draft;
    assert_eq!(draft.input, b);
    assert_eq!(draft.name, "B");
    assert_eq!(draft.dest, d.path().join("B packed"));

    h.state_mut().pack.draft.name = "Typed".into();
    choose(&mut h, &c);
    let draft = &h.state().pack.draft;
    assert_eq!(draft.name, "Typed", "a typed name stays");
    assert_eq!(
        draft.dest,
        d.path().join("C packed"),
        "the default beside it still follows"
    );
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
    let ctx = egui::Context::default();
    missing.export_folder_state(&ctx);
    missing.folder_looks.borrow_mut().settle();
    let why = missing.export_folder_state(&ctx).folder.unwrap_err();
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
    h.state().folder_looks.borrow_mut().settle();
    h.run();
    assert!(!disabled(&h, "Pack…"));
    h.get_by_role_and_label(Role::Button, "Pack…").click();
    h.run();
    assert_eq!(h.state().dialog, Some(Dialog::Pack));
    assert_eq!(h.state().pack.draft.input, input);
}

/// NB-17 (bug-212): the window's Pack keeps what Create wrote, and asks before it replaces one of Create's archives.
#[test]
fn packing_over_creates_archives_keeps_them_or_asks() {
    use vfs::archive::{create, CreateOptions, Mode};
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let src = d.path().join("src");
    add(&src, r"meshes\a.nif", &noise(2000, 1));
    add(&src, r"textures\t.dds", &noise(3000, 2));
    let mut m = model(&input);
    m.open_pack_dialog();
    let dest = m.pack.draft.dest.clone();
    let name = m.pack.draft.name.clone();
    let created = |max_size| {
        let o = CreateOptions {
            input: src.clone(),
            name: name.clone(),
            dest: dest.clone(),
            max_size,
            mode: Mode::Lz4,
            loader_plugin: false,
            exclude: Vec::new(),
            exclude_except: Vec::new(),
            exclude_files: Vec::new(),
        };
        create(&o, &|| false, &mut |_| {}, &mut |_| true).unwrap();
    };
    let main = dest.join(format!("{name}.bsa"));
    let textures = dest.join(format!("{name} - Textures.bsa"));

    created(vfs::pack::DEFAULT_MAX_SIZE);
    let meshes = std::fs::read(&main).unwrap();
    assert!(!asks(&mut m), "nothing of Create's is in the way");
    assert!(std::fs::read(&main).unwrap() == meshes, "Create's archive");

    // Create writes a textures archive too: Pack's name, so the window asks.
    std::fs::remove_dir_all(&dest).unwrap();
    created(4000);
    let creates = std::fs::read(&textures).unwrap();
    m.open_pack_dialog();
    assert!(asks(&mut m), "Create wrote it");
    assert!(
        std::fs::read(&textures).unwrap() == creates,
        "Don't replace"
    );
    m.open_pack_dialog();
    m.start_pack();
    poll_until(&mut m, "the question", |m| !m.pack.running());
    m.start_pack();
    poll_until(&mut m, "the replacing pack", is_done);
    assert!(std::fs::read(&textures).unwrap() != creates, "Replace");
}

/// A Create into `dest` under `name`; `max_size` 4000 splits it into `<name>.bsa` and `<name> - Textures.bsa`.
fn create_into(src: &Path, dest: &Path, name: &str, max_size: u64) {
    use vfs::archive::{create, CreateOptions, Mode};
    let o = CreateOptions {
        input: src.to_path_buf(),
        name: name.into(),
        dest: dest.to_path_buf(),
        max_size,
        mode: Mode::Lz4,
        loader_plugin: false,
        exclude: Vec::new(),
        exclude_except: Vec::new(),
        exclude_files: Vec::new(),
    };
    create(&o, &|| false, &mut |_| {}, &mut |_| true).unwrap();
}

fn question(m: &mut AppModel) -> Vec<String> {
    m.start_pack();
    poll_until(m, "the question", |m| !m.pack.running());
    match m.pack_state() {
        PackState::Asking(rows) => rows.iter().map(|r| r.row.clone()).collect(),
        other => panic!("{other:?}"),
    }
}

/// NB-17 review I1: Replace approves the archive that was shown, also at the default name and folder.
#[test]
fn an_archive_written_again_while_the_question_is_up_is_asked_about_again() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let src = d.path().join("src");
    add(&src, r"meshes\a.nif", &noise(2000, 1));
    add(&src, r"textures\t.dds", &noise(3000, 2));
    let mut m = model(&input);
    m.open_pack_dialog();
    let (dest, name) = (m.pack.draft.dest.clone(), m.pack.draft.name.clone());
    let textures = dest.join(format!("{name} - Textures.bsa"));
    create_into(&src, &dest, &name, 4000);
    question(&mut m);

    add(&src, r"textures\t.dds", &noise(3100, 3));
    create_into(&src, &dest, &name, 4000);
    let second = std::fs::read(&textures).unwrap();
    question(&mut m);
    assert!(std::fs::read(&textures).unwrap() == second, "asked again");
    m.start_pack();
    poll_until(&mut m, "the replacing pack", is_done);
    assert!(std::fs::read(&textures).unwrap() != second, "Replace");
}

/// NB-17 review M1: the question lists what Pack would replace, and says who wrote it.
#[test]
fn the_question_leaves_out_what_pack_keeps_and_names_the_writer() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    let mut m = ready(&input, &dest);
    assert!(!asks(&mut m), "the first pack");
    let src = d.path().join("src");
    add(&src, r"meshes\a.nif", &noise(2000, 1));
    create_into(&src, &dest, "X", vfs::pack::DEFAULT_MAX_SIZE);

    let mut m = ready(&input, &dest);
    let rows = question(&mut m);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with("X - Textures.bsa  "), "{rows:?}");
    assert!(rows[0].ends_with("recorded as Pack's"), "{rows:?}");

    // Create's textures archive is in the way: listed, and said to be Create's.
    add(&src, r"textures\t.dds", &noise(3000, 2));
    create_into(&src, &dest, "X", 4000);
    let mut m = ready(&input, &dest);
    let rows = question(&mut m);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].ends_with("recorded as Create's"), "{rows:?}");
}

/// bug-224: every Pack writes `<name> - Textures.bsa`, so the question about Create's comes before anything is read.
#[test]
fn creates_textures_archive_is_asked_about_before_anything_is_compressed() {
    let d = tempfile::tempdir().unwrap();
    let input = twelve(d.path());
    let dest = d.path().join("out");
    let src = d.path().join("src");
    add(&src, r"meshes\a.nif", &noise(2000, 1));
    add(&src, r"textures\t.dds", &noise(3000, 2));
    create_into(&src, &dest, "X", 4000);
    let mut m = ready(&input, &dest);
    // A run that reads a file stops there, so only a question asked before it arrives.
    let (_hold, held) = channel();
    m.pack.hold_after_first_file = Some(held);
    let rows = question(&mut m);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with("X - Textures.bsa  "), "{rows:?}");
    assert!(rows[0].ends_with("recorded as Create's"), "{rows:?}");
    m.pack.hold_after_first_file = None;
    m.start_pack();
    poll_until(&mut m, "the replacing pack", is_done);
}
