//! The Archives view's Browse page (Note IL4), over `ArchivesModel` alone. Archives come from the vfs fixture builder,
//! in temp folders; the harness polls the model every frame, as `SdcApp::ui` does.
#[path = "../../vfs/tests/common/mod.rs"]
mod bsa_fixture;

use crate::support::click_with_key;
use bsa_fixture::{build, compressible, noise, Rec};
use eframe::egui::{self, accesskit::Role, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::archives::{
    ArchivesModel, Browse, Column, Job, Mark, Opened, SizeCell, STOPPED,
};
use sdc_gui::ui::archives::{DISMISS_NAME, FILTER_NAME, OPEN_BUTTON, TABLE_NAME, UNKNOWN_HOVER};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

type H = Harness<'static, ArchivesModel>;

/// A harness state that holds the page's model.
trait Page {
    fn page(&self) -> &ArchivesModel;
}

impl Page for ArchivesModel {
    fn page(&self) -> &ArchivesModel {
        self
    }
}

impl Page for (sdc_gui::model::AppModel, ArchivesModel) {
    fn page(&self) -> &ArchivesModel {
        &self.1
    }
}

/// A harness over `m`, with the system fonts as the app has them; each frame polls, then draws, then starts a Create
/// the page asked for (as `SdcApp::ui` does, without its settings save).
fn harness(m: ArchivesModel) -> H {
    harness_at(m, 1400.0)
}

/// [`harness`] in a window `width` wide.
fn harness_at(m: ArchivesModel, width: f32) -> H {
    harness_stepping(m, width, None)
}

/// [`harness_at`] with each frame `dt` seconds long: two clicks must land within egui's double-click delay.
fn harness_stepping(m: ArchivesModel, width: f32, dt: Option<f32>) -> H {
    harness_sized(m, egui::vec2(width, 800.0), dt)
}

/// [harness_stepping] in a window of size.
fn harness_sized(m: ArchivesModel, size: egui::Vec2, dt: Option<f32>) -> H {
    let mut b = Harness::builder();
    if let Some(dt) = dt {
        b = b.with_step_dt(dt);
    }
    b.with_context_setup(|ctx| {
        sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
    })
    .with_size(size)
    .build_ui_state(
        |ui, m: &mut ArchivesModel| {
            m.poll();
            sdc_gui::ui::archives::show(ui, m);
            if m.take_create_request().is_some() {
                m.start_create();
            }
        },
        m,
    )
}

/// Steps frames until `done` holds (at most 60 s), then lets the page settle.
fn wait<S: Page>(h: &mut Harness<'static, S>, what: &str, done: impl Fn(&ArchivesModel) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        h.run_steps(1);
        if done(h.state().page()) {
            break;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.run();
}

fn opened(m: &ArchivesModel) -> Option<&Opened> {
    match &m.browse {
        Browse::Open(o) => Some(o),
        _ => None,
    }
}

fn open_of(h: &H) -> &Opened {
    opened(h.state()).expect("an archive is open")
}

/// Every size is in.
fn done(m: &ArchivesModel) -> bool {
    opened(m).is_some_and(|o| o.sizes_done)
}

/// The stored names of the rows, in order.
fn row_names(h: &H) -> Vec<String> {
    let o = open_of(h);
    o.rows().iter().map(|&i| o.archive.stored_name(i)).collect()
}

fn rec<'a>(folder: &'a [u8], file: &'a [u8], data: &'a [u8], lz4: bool) -> Rec<'a> {
    Rec {
        folder,
        file,
        data,
        lz4,
    }
}

struct Fx {
    dir: tempfile::TempDir,
}

impl Fx {
    fn new() -> Fx {
        Fx {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn put(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

/// `five`'s files in record order: folder, name, bytes, stored as LZ4.
fn five_files() -> [(&'static str, &'static str, Vec<u8>, bool); 5] {
    [
        ("meshes\\a", "one.nif", noise(100, 1), false),
        ("textures", "t1.dds", compressible(300, 2), true),
        ("meshes\\a", "two.nif", noise(40, 3), false),
        ("meshes\\a\\b", "three.nif", compressible(200, 4), true),
        ("textures", "T2.DDS", noise(60, 5), false),
    ]
}

/// Five files in `meshes\a` (2), `meshes\a\b` (1) and `textures` (2), interleaved so the archive holds five folder
/// records for three folders; LZ4 by default (flags 0x7), file flags 0x3.
fn five(fx: &Fx) -> PathBuf {
    let files = five_files();
    let recs: Vec<Rec> = files
        .iter()
        .map(|(f, n, d, z)| rec(f.as_bytes(), n.as_bytes(), d, *z))
        .collect();
    fx.put("five.bsa", &build(&recs, true, false, 0x3))
}

/// A harness with `path` opened and every size in.
fn open_done(path: PathBuf) -> H {
    let mut h = harness(ArchivesModel::default());
    h.state_mut().open(path);
    wait(&mut h, "the sizes", done);
    h
}

/// The texts of the labels on the row whose name button is `stored`, left to right after the button.
fn row_cells(h: &H, stored: &str) -> Vec<String> {
    let b = h.get_by_role_and_label(Role::Button, stored).rect();
    let y = b.center().y;
    let mut cells: Vec<(f32, String)> = h
        .query_all_by_role(Role::Label)
        .filter(|n| {
            let r = n.rect();
            r.min.y <= y && y <= r.max.y && r.min.x >= b.max.x
        })
        .map(|n| (n.rect().min.x, n.value().unwrap_or_default()))
        .collect();
    cells.sort_by(|a, b| a.0.total_cmp(&b.0));
    cells.into_iter().map(|(_, t)| t).collect()
}

/// Waits for a held worker's next message to be taken: sends one unit, then steps until `landed` holds.
fn release(h: &mut H, hold: &Sender<()>, what: &str, landed: impl Fn(&ArchivesModel) -> bool) {
    hold.send(()).expect("the worker waits for this message");
    wait(h, what, landed);
}

#[test]
fn open_shows_facts_and_tree() {
    let fx = Fx::new();
    let h = open_done(five(&fx));
    let facts = h
        .query_all_by_label_contains("5 files · ")
        .filter_map(|n| n.value())
        .collect::<Vec<_>>();
    assert_eq!(facts.len(), 1, "{facts:?}");
    let f = &facts[0];
    assert!(f.starts_with("5 files · "), "{f}");
    assert!(f.ends_with(" · LZ4"), "{f}");
    assert!(!f.contains("flags"), "{f}");
    // Each row is named by its whole path; `meshes` is implied by its subfolders.
    for row in [
        "All folders · 5 files",
        "meshes · 3 files",
        "meshes\\a · 3 files",
        "meshes\\a\\b · 1 file",
        "textures · 2 files",
    ] {
        h.get_by_role_and_label(Role::Button, row);
    }
    let o = open_of(&h);
    let tree: Vec<(&str, &str, usize, usize)> = o
        .tree
        .iter()
        .map(|r| (r.path.as_str(), r.label.as_str(), r.depth, r.files))
        .collect();
    assert_eq!(
        tree,
        [
            ("meshes", "meshes", 0, 3),
            ("meshes\\a", "a", 1, 3),
            ("meshes\\a\\b", "b", 2, 1),
            ("textures", "textures", 0, 2),
        ]
    );
    // Sorted by the lower-cased stored name; the names are shown as stored.
    assert_eq!(
        row_names(&h),
        [
            "meshes\\a\\b\\three.nif",
            "meshes\\a\\one.nif",
            "meshes\\a\\two.nif",
            "textures\\t1.dds",
            "textures\\T2.DDS",
        ]
    );
}

/// The tree keeps a folder's subfolders under it, before a sibling whose name sorts between them as text
/// (`a\b` before `a2`; `\` sorts after the digits).
#[test]
fn a_subfolder_stays_under_its_parent() {
    let fx = Fx::new();
    let p = fx.put(
        "t.bsa",
        &build(
            &[
                rec(b"m\\a2", b"x.nif", b"x", false),
                rec(b"m\\a\\b", b"y.nif", b"y", false),
                rec(b"m\\A", b"z.nif", b"z", false),
            ],
            false,
            false,
            0x1,
        ),
    );
    let mut h = open_done(p);
    let paths: Vec<(String, usize)> = open_of(&h)
        .tree
        .iter()
        .map(|r| (r.path.clone(), r.files))
        .collect();
    // `m\A` and `m\a` (implied by `m\a\b`) are one folder, spelt as first met.
    let want = [("m", 3), ("m\\a", 2), ("m\\a\\b", 1), ("m\\a2", 1)];
    assert_eq!(
        paths,
        want.map(|(p, n)| (p.to_string(), n)),
        "the tree in order"
    );
    h.get_by_role_and_label(Role::Button, "m\\a · 2 files")
        .click();
    h.run();
    assert_eq!(row_names(&h), ["m\\a\\b\\y.nif", "m\\A\\z.nif"]);
}

#[test]
fn selecting_a_folder_lists_it_and_below() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    h.get_by_role_and_label(Role::Button, "meshes\\a · 3 files")
        .click();
    h.run();
    assert_eq!(open_of(&h).folder, Some(1));
    assert_eq!(
        row_names(&h),
        [
            "meshes\\a\\b\\three.nif",
            "meshes\\a\\one.nif",
            "meshes\\a\\two.nif"
        ]
    );
    h.get_by_role_and_label(Role::Button, "meshes\\a\\one.nif")
        .click();
    h.run();
    assert_eq!(open_of(&h).selected.len(), 1);
    h.get_by_role_and_label(Role::Button, "meshes\\a\\b · 1 file")
        .click();
    h.run();
    assert_eq!(row_names(&h), ["meshes\\a\\b\\three.nif"]);
    assert!(
        open_of(&h).selected.is_empty(),
        "a folder change clears the selection"
    );
    pills(&h, "1 file", "0 selected · 0 B");
    h.get_by_role_and_label(Role::Button, "All folders · 5 files")
        .click();
    h.run();
    assert_eq!(row_names(&h).len(), 5);
}

#[test]
fn the_filter_narrows_the_rows() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    h.get_by_role_and_label(Role::Button, "textures\\t1.dds")
        .click();
    h.run();
    assert_eq!(open_of(&h).selected.len(), 1);
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    let type_one = |h: &mut H, c: &str| {
        h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
            .type_text(c);
        h.run();
        row_names(h)
    };
    assert_eq!(
        type_one(&mut h, "t"),
        [
            "meshes\\a\\b\\three.nif",
            "meshes\\a\\two.nif",
            "textures\\t1.dds",
            "textures\\T2.DDS"
        ]
    );
    assert_eq!(type_one(&mut h, "h"), ["meshes\\a\\b\\three.nif"]);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    assert_eq!(type_one(&mut h, ".").len(), 5, "'.' is in every name");
    assert_eq!(open_of(&h).filter, ".");
    assert_eq!(
        type_one(&mut h, "D"),
        ["textures\\t1.dds", "textures\\T2.DDS"]
    );
    assert_eq!(open_of(&h).filter, ".D");
    assert_eq!(
        type_one(&mut h, "D"),
        ["textures\\t1.dds", "textures\\T2.DDS"]
    );
    type_one(&mut h, "S");
    assert_eq!(open_of(&h).filter, ".DDS");
    assert_eq!(row_names(&h), ["textures\\t1.dds", "textures\\T2.DDS"]);
    assert!(
        open_of(&h).selected.is_empty(),
        "a filter change clears the selection"
    );
    pills(&h, "2 files", "0 selected · 0 B");
    // Compared as game paths: `/` reads as `\`, and case does not count.
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .type_text("A/B");
    h.run();
    assert_eq!(row_names(&h), ["meshes\\a\\b\\three.nif"]);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run();
    assert_eq!(open_of(&h).filter, "");
    assert_eq!(row_names(&h).len(), 5);
}

#[test]
fn sizes_arrive_after_the_names() {
    let fx = Fx::new();
    let path = five(&fx);
    let mut m = ArchivesModel::default();
    let (hold, rx) = channel();
    m.hold_messages.push_back(rx);
    let mut h = harness(m);
    h.state_mut().open(path);
    h.run_steps(2);
    assert!(h.state().busy());
    release(&mut h, &hold, "the archive", |m| opened(m).is_some());
    assert!(h.state().busy(), "the sizes are still to come");
    assert_eq!(
        row_cells(&h, "meshes\\a\\two.nif"),
        ["meshes\\a", "…", "…", "not compressed"]
    );
    // A selection made before its sizes are in counts them once they are.
    h.get_by_role_and_label(Role::Button, "meshes\\a\\b\\three.nif")
        .click();
    h.run();
    pills(&h, "5 files", "1 selected · 0 B");
    // One block of sizes, then "done".
    release(&mut h, &hold, "the sizes", |m| {
        opened(m).is_some_and(|o| o.sizes.iter().all(|c| *c != SizeCell::Pending))
    });
    assert!(h.state().busy(), "busy until the reader says it is done");
    release(&mut h, &hold, "done", done);
    assert!(!h.state().busy());
    // A stored file: its size and its packed size are equal.
    assert_eq!(
        row_cells(&h, "meshes\\a\\two.nif"),
        ["meshes\\a", "40 B", "40 B", "not compressed"]
    );
    // An LZ4 file: packed is its LZ4 frame.
    let data = compressible(200, 4);
    let mut frame = Vec::new();
    lz4f::compress_frame(&data, &mut frame).unwrap();
    assert!(frame.len() < 200);
    assert_eq!(
        row_cells(&h, "meshes\\a\\b\\three.nif"),
        [
            "meshes\\a\\b".to_string(),
            "200 B".into(),
            format!("{} B", frame.len()),
            "LZ4".into()
        ]
    );
    pills(&h, "5 files", "1 selected · 200 B");
}

#[test]
fn a_size_that_cannot_be_read_shows_as_unknown() {
    let fx = Fx::new();
    let mut bytes = build(
        &[
            rec(b"meshes", b"z.nif", b"good bytes", false),
            rec(b"meshes", b"bad.nif", b"never read", false),
        ],
        false,
        false,
        0x1,
    );
    // One folder: header 36, folder record 24, folder name 8, so the file records start at 68 and the second one's
    // offset field is the last 4 bytes of its 16.
    let at = 68 + 16 + 12;
    bytes[at..at + 4].copy_from_slice(&0x7FFF_FFF0u32.to_le_bytes());
    let h = open_done(fx.put("t.bsa", &bytes));
    assert!(!h.state().busy());
    assert_eq!(
        row_cells(&h, "meshes\\bad.nif"),
        ["meshes", "?", "?", "not compressed"]
    );
    assert_eq!(
        row_cells(&h, "meshes\\z.nif"),
        ["meshes", "10 B", "10 B", "not compressed"]
    );
    let unknown: Vec<_> = h
        .query_all_by_role(Role::Label)
        .filter(|n| n.value().as_deref() == Some("?"))
        .map(|n| n.accesskit_node().description())
        .collect();
    assert_eq!(unknown, vec![Some(UNKNOWN_HOVER.to_string()); 2]);
}

/// An archive with no files is done as soon as it lands, before the reader's "done".
#[test]
fn an_empty_archive_is_not_busy() {
    let fx = Fx::new();
    let path = fx.put("empty.bsa", &build(&[], true, false, 0));
    let mut m = ArchivesModel::default();
    let (hold, rx) = channel();
    m.hold_messages.push_back(rx);
    let mut h = harness(m);
    h.state_mut().open(path);
    release(&mut h, &hold, "the archive", |m| opened(m).is_some());
    assert!(!h.state().busy());
    pills(&h, "0 files", "0 selected · 0 B");
    h.get_by_role_and_label(Role::Button, "All folders · 0 files");
}

#[test]
fn a_file_that_is_not_an_archive_shows_the_reason() {
    let fx = Fx::new();
    let path = fx.put("notes.bsa", b"hello, this is text");
    let mut h = harness(ArchivesModel::default());
    h.state_mut().open(path.clone());
    wait(
        &mut h,
        "the failure",
        |m| matches!(&m.browse, Browse::Failed { message, .. } if !message.is_empty()),
    );
    match &h.state().browse {
        Browse::Failed { path: p, message } => {
            assert_eq!(p, &path);
            assert_eq!(message, "not a BSA archive");
        }
        _ => panic!("expected a failure"),
    }
    assert!(!h.state().busy());
    h.get_by_label("not a BSA archive");
    h.get_by_label(&path.to_string_lossy());
}

#[test]
fn a_second_open_wins() {
    let fx = Fx::new();
    let a = fx.put(
        "a.bsa",
        &build(&[rec(b"meshes", b"x.nif", b"x", false)], true, false, 0x1),
    );
    let b = fx.put(
        "b.bsa",
        &build(
            &[
                rec(b"textures", b"p.dds", b"pp", false),
                rec(b"textures", b"q.dds", b"qqq", false),
            ],
            false,
            false,
            0x2,
        ),
    );
    let mut m = ArchivesModel::default();
    let (hold_a, rx) = channel();
    m.hold_messages.push_back(rx);
    let (hold_b, rx) = channel();
    m.hold_messages.push_back(rx);
    let mut h = harness(m);
    h.state_mut().open(a);
    h.state_mut().open(b.clone());
    for _ in 0..3 {
        hold_b.send(()).unwrap();
    }
    wait(&mut h, "b", done);
    // `a`'s reader now gets its turn, message by message, until it has nothing more to send.
    let end = Instant::now() + Duration::from_secs(30);
    while hold_a.send(()).is_ok() {
        assert!(Instant::now() < end, "a's reader never ended");
        h.run_steps(1);
        std::thread::sleep(Duration::from_millis(5));
    }
    h.run_steps(5);
    h.run();
    let o = open_of(&h);
    assert_eq!(o.archive.path(), b.as_path());
    assert_eq!(row_names(&h), ["textures\\p.dds", "textures\\q.dds"]);
    let facts: Vec<String> = h
        .query_all_by_label_contains("2 files · ")
        .filter_map(|n| n.value())
        .collect();
    assert_eq!(facts.len(), 1);
    assert!(facts[0].ends_with(" · not compressed"), "{facts:?}");
    assert!(!h.state().busy());
}

#[test]
fn a_reader_that_stops_before_the_archive_lands() {
    let fx = Fx::new();
    let path = five(&fx);
    let mut m = ArchivesModel::default();
    m.drop_open_worker = true;
    let mut h = harness(m);
    h.state_mut().open(path.clone());
    wait(
        &mut h,
        "the failure",
        |m| matches!(&m.browse, Browse::Failed { message, .. } if !message.is_empty()),
    );
    match &h.state().browse {
        Browse::Failed { path: p, message } => {
            assert_eq!(p, &path);
            assert_eq!(message, STOPPED);
        }
        _ => panic!("expected a failure"),
    }
    assert!(STOPPED.contains("the reader stopped"));
    h.get_by_label(STOPPED);
    assert!(!h.state().busy());
    assert!(!h.state().drop_open_worker, "the hook is for one open");
}

/// A reader that ends after the archive landed leaves the sizes it never sent unknown, and the page not busy.
#[test]
fn a_reader_that_stops_after_the_archive_lands() {
    let fx = Fx::new();
    let path = five(&fx);
    let mut m = ArchivesModel::default();
    let (hold, rx) = channel();
    m.hold_messages.push_back(rx);
    let mut h = harness(m);
    h.state_mut().open(path);
    release(&mut h, &hold, "the archive", |m| opened(m).is_some());
    assert!(h.state().busy());
    // The worker's next wait fails, so it ends without sending.
    drop(hold);
    wait(&mut h, "the end of the reader", done);
    assert!(!h.state().busy());
    assert_eq!(
        row_cells(&h, "meshes\\a\\two.nif"),
        ["meshes\\a", "?", "?", "not compressed"]
    );
}

#[test]
fn click_ctrl_and_shift_select() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let name = |h: &H, row: usize| row_names(h)[row].clone();
    let n0 = name(&h, 0);
    h.get_by_role_and_label(Role::Button, &n0).click();
    h.run();
    // Rows 0..2 decode to 200 (three.nif), 100 (one.nif) and 40 (two.nif) bytes.
    assert_eq!(open_of(&h).selected_bytes(), 200);
    pills(&h, "5 files", "1 selected · 200 B");
    let n2 = name(&h, 2);
    h.get_by_role_and_label(Role::Button, &n2)
        .click_modifiers(Modifiers::SHIFT);
    h.run();
    assert_eq!(open_of(&h).selected.len(), 3);
    assert_eq!(open_of(&h).selected_bytes(), 340);
    pills(&h, "5 files", "3 selected · 340 B");
    let n1 = name(&h, 1);
    h.get_by_role_and_label(Role::Button, &n1)
        .click_modifiers(Modifiers::COMMAND);
    h.run();
    let o = open_of(&h);
    let picked: Vec<String> = o
        .selected
        .iter()
        .map(|&i| o.archive.stored_name(i))
        .collect();
    assert_eq!(picked.len(), 2);
    assert!(picked.contains(&n0) && picked.contains(&n2), "{picked:?}");
    // three.nif (200 bytes decoded, fewer packed) and two.nif (40): the footer counts the decoded sizes.
    assert_eq!(o.selected_bytes(), 240);
    pills(&h, "5 files", "2 selected · 240 B");
    // A plain click selects that row alone.
    h.get_by_role_and_label(Role::Button, &n1).click();
    h.run();
    assert_eq!(open_of(&h).selected.len(), 1);
    assert_eq!(open_of(&h).selected_bytes(), 100);
    pills(&h, "5 files", "1 selected · 100 B");
}

/// A text widget's words: a label carries them as its value.
fn node_text(n: &egui_kittest::Node<'_>) -> Option<String> {
    n.accesskit_node()
        .label()
        .or_else(|| n.accesskit_node().value())
}

/// The footer's two pills (Note IN13): the shown count (`files`), and the selection's count and size together on one
/// whole label (`selected`).
fn pills<S: Page>(h: &Harness<'static, S>, files: &str, selected: &str) {
    h.get_by_label(files);
    let labels: Vec<String> = h
        .query_all_by_label_contains("selected")
        .filter_map(|n| node_text(&n))
        .collect();
    assert!(
        labels.iter().any(|l| l == selected),
        "{selected:?} not on one label in {labels:?}"
    );
}

/// `n selected · {size}` for the open archive's current selection.
fn selected_of(h: &H, n: usize) -> String {
    format!(
        "{n} selected · {}",
        sdc_gui::model::out_size::human(open_of(h).selected_bytes())
    )
}
// ---- The file table's columns (Part B fix wave) ----

const HEADINGS: [&str; 5] = ["Name", "Folder", "Size", "Packed", "Compressed"];

/// Three rows whose names, folders and sizes differ in length, so a cell as wide as its text moves every cell after it.
/// In row order: `meshes\m.nif` (500 B), `textures\deep\stonewall_normal_long.dds` (2,000 B, LZ4) and `x\a.dds`
/// (100 B).
fn uneven(fx: &Fx) -> PathBuf {
    let (short, long, mid) = (noise(100, 11), compressible(2000, 12), noise(500, 13));
    fx.put(
        "uneven.bsa",
        &build(
            &[
                rec(b"x", b"a.dds", &short, false),
                rec(b"textures\\deep", b"stonewall_normal_long.dds", &long, true),
                rec(b"meshes", b"m.nif", &mid, false),
            ],
            false,
            false,
            0x3,
        ),
    )
}

/// The table's headings, left to right.
fn heading_rects<S>(h: &Harness<'static, S>) -> [egui::Rect; 5] {
    HEADINGS.map(|t| h.get_by_label(&format!("Sort by {t}")).rect())
}

/// The labels on the row whose name button is `stored`, left to right after the button: their rects and texts.
fn row_labels(h: &H, stored: &str) -> Vec<(egui::Rect, String)> {
    let b = h.get_by_role_and_label(Role::Button, stored).rect();
    let y = b.center().y;
    let mut cells: Vec<(egui::Rect, String)> = h
        .query_all_by_role(Role::Label)
        .filter(|n| {
            let r = n.rect();
            r.min.y <= y && y <= r.max.y && r.min.x >= b.max.x
        })
        .map(|n| (n.rect(), n.value().unwrap_or_default()))
        .collect();
    cells.sort_by(|a, b| a.0.min.x.total_cmp(&b.0.min.x));
    cells
}

fn gap<S>(h: &Harness<'static, S>) -> f32 {
    h.ctx.global_style().spacing.item_spacing.x
}

/// A primary click at `at`, holding `modifiers`, then the page settles.
fn click_at(h: &mut H, at: egui::Pos2, modifiers: Modifiers) {
    h.hover_at(at);
    h.event(egui::Event::ModifiersChanged(modifiers));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        });
    }
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run();
}

/// Drags the tree's divider to `to_x`, then lets the page settle.
fn drag_tree(h: &mut H, to_x: f32) {
    use sdc_gui::ui::panel_ids;
    let panel = panel_ids::panel_id(&h.ctx, "archives-tree").expect("the tree is built");
    let handle = h
        .ctx
        .read_response(panel_ids::resize_id(panel))
        .unwrap()
        .rect;
    let from = handle.center();
    h.hover_at(from);
    h.step();
    h.drag_at(from);
    h.step();
    for i in 1..=8 {
        h.hover_at(egui::pos2(
            from.x + (to_x - from.x) * i as f32 / 8.0,
            from.y,
        ));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: egui::pos2(to_x, from.y),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run();
}

/// Every row's Folder, Size, Packed and Compressed cells start under their heading, and the Name button spans its column.
/// With the tree dragged as wide as it goes in a narrow window, the last heading stays inside the page.
#[test]
fn table_columns_line_up_under_their_headings() {
    let fx = Fx::new();
    let path = uneven(&fx);
    let h = open_done(path.clone());
    let heads = heading_rects(&h);
    let gap = gap(&h);
    let rows = row_names(&h);
    assert_eq!(rows.len(), 3);
    for stored in &rows {
        let b = h.get_by_role_and_label(Role::Button, stored).rect();
        assert!(
            (b.left() - heads[0].left()).abs() <= 1.0,
            "{stored}: the name button starts at {}, the Name heading at {}",
            b.left(),
            heads[0].left()
        );
        assert!(
            (b.right() - (heads[1].left() - gap)).abs() <= 1.0,
            "{stored}: the name button ends at {}, the Folder column starts at {}",
            b.right(),
            heads[1].left()
        );
        let cells = row_labels(&h, stored);
        assert_eq!(cells.len(), 4, "{stored}: {cells:?}");
        for ((r, text), (head, title)) in cells.iter().zip(heads[1..].iter().zip(&HEADINGS[1..])) {
            assert!(
                (r.left() - head.left()).abs() <= 1.0,
                "{stored}: {text:?} starts at {}, the {title} heading at {}",
                r.left(),
                head.left()
            );
        }
    }
    // A narrow window, the tree dragged to the window's right edge: its maximum leaves the table its columns.
    let width = 900.0;
    let mut h = harness_at(ArchivesModel::default(), width);
    h.state_mut().open(path);
    wait(&mut h, "the sizes", done);
    drag_tree(&mut h, width);
    let tree = sdc_gui::ui::panel_ids::panel_rect(&h.ctx, "archives-tree").unwrap();
    assert!(
        tree.width() > 300.0,
        "premise: the drag widened the tree, {tree:?}"
    );
    let page = h.get_by_role_and_label(Role::TextInput, FILTER_NAME).rect();
    let stored_as = heading_rects(&h)[4];
    assert!(
        stored_as.right() <= page.right() + 0.5,
        "Compressed ends at {}, the page at {} (tree {tree:?})",
        stored_as.right(),
        page.right()
    );
}

/// Note IQ2: in a window narrower than the columns' minimums the table scrolls sideways, headings and rows together, so
/// the Compressed heading and its cells can be reached and clicked.
#[test]
fn a_narrow_window_scrolls_the_table_to_its_last_column() {
    let fx = Fx::new();
    let path = uneven(&fx);
    let mut h = harness_at(ArchivesModel::default(), 560.0);
    h.state_mut().open(path);
    wait(&mut h, "the sizes", done);
    let page = h.get_by_role_and_label(Role::TextInput, FILTER_NAME).rect();
    let before = heading_rects(&h)[4];
    assert!(
        before.right() > page.right() + 20.0,
        "premise: Compressed starts out of reach, {before:?} against {page:?}"
    );
    let at = egui::pos2(page.center().x, heading_rects(&h)[0].center().y + 40.0);
    h.hover_at(at);
    h.step();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(-2000.0, 0.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    // egui spreads a wheel turn over several frames.
    h.run_steps(20);
    h.run();
    let heads = heading_rects(&h);
    assert!(
        heads[4].right() <= page.right() + 0.5 && heads[4].left() >= page.left(),
        "Compressed after scrolling right: {:?} against the page {page:?}",
        heads[4]
    );
    // Rows move with the headings: each cell starts under its heading, the last one inside the page.
    let stored = row_names(&h);
    for s in &stored {
        let cells = row_labels(&h, s);
        let (last, _) = cells.last().expect("a Compressed cell");
        assert!(
            (last.left() - heads[4].left()).abs() <= 1.0 && last.right() <= page.right() + 0.5,
            "{s}: Compressed cell {last:?}, heading {:?}, page {page:?}",
            heads[4]
        );
    }
    // A pointer click on the heading sorts by it.
    click_at(&mut h, heads[4].center(), Modifiers::NONE);
    assert_eq!(open_of(&h).sort.0, Column::Compressed);
    let first = row_names(&h)[0].clone();
    let item = open_of(&h).rows()[0];
    let row = h.get_by_role_and_label(Role::Button, &first).rect();
    let heading = h.get_by_label("Sort by Compressed").rect();
    let at = egui::pos2(heading.center().x, row.center().y);
    assert!(
        page.x_range().contains(at.x),
        "premise: the cell is in view: {at:?} against {page:?}"
    );
    click_at(&mut h, at, Modifiers::NONE);
    assert!(
        open_of(&h).selected.iter().eq([&item]),
        "the Compressed cell selects its row"
    );
}

/// A click on a row's Folder, Size, Packed or Compressed cell selects the row as its name button does, Ctrl included;
/// the name button's AccessKit Click still selects.
#[test]
fn a_click_anywhere_on_a_row_selects_it() {
    let fx = Fx::new();
    let mut h = open_done(uneven(&fx));
    let heads = heading_rects(&h);
    let gap = gap(&h);
    let rows = row_names(&h);
    let items: Vec<usize> = open_of(&h).rows().to_vec();
    // The centre of column `k`'s cell on row `row`: empty space right of a short text, not the text itself.
    let at = |h: &H, row: usize, k: usize| {
        let y = h
            .get_by_role_and_label(Role::Button, &rows[row])
            .rect()
            .center()
            .y;
        let right = match heads.get(k + 1) {
            Some(next) => next.left() - gap,
            None => heads[k].left() + 64.0,
        };
        egui::pos2((heads[k].left() + right) / 2.0, y)
    };
    let selected = |h: &H| open_of(h).selected.iter().copied().collect::<Vec<_>>();
    let p = at(&h, 1, 1);
    click_at(&mut h, p, Modifiers::NONE);
    assert_eq!(selected(&h), [items[1]], "the Folder cell of row 2");
    pills(&h, "3 files", &selected_of(&h, 1));
    let p = at(&h, 0, 2);
    click_at(&mut h, p, Modifiers::NONE);
    assert_eq!(selected(&h), [items[0]], "the Size cell of row 1");
    let p = at(&h, 2, 2);
    click_at(&mut h, p, Modifiers::COMMAND);
    let mut want = vec![items[0], items[2]];
    want.sort();
    assert_eq!(selected(&h), want, "Ctrl and the Size cell of row 3");
    let p = at(&h, 1, 3);
    click_at(&mut h, p, Modifiers::NONE);
    assert_eq!(selected(&h), [items[1]], "the Packed cell of row 2");
    let p = at(&h, 2, 4);
    click_at(&mut h, p, Modifiers::NONE);
    assert_eq!(selected(&h), [items[2]], "the Compressed cell of row 3");
    h.get_by_role_and_label(Role::Button, &rows[0])
        .click_accesskit();
    h.run();
    assert_eq!(
        selected(&h),
        [items[0]],
        "an AccessKit Click on a name button"
    );
    // On the cell's text itself (`textures\deep`), not beside it: a label that takes the click keeps it from the row.
    let p = row_labels(&h, &rows[1])[0].0.center();
    click_at(&mut h, p, Modifiers::NONE);
    assert_eq!(selected(&h), [items[1]], "the Folder text of row 2");
}

// ---- Sorting, entering a folder and full names (Note IN10) ----

/// `a\big.dds` (3,000 B), `a\small.dds` (100 B), `a\zz_big.dds` (5,000 B) and `b\other.txt` (1,000 B), all stored as
/// they are: the size order differs from the name order.
fn sorty(fx: &Fx) -> PathBuf {
    let (big, small, zz, other) = (
        noise(3000, 21),
        noise(100, 22),
        noise(5000, 23),
        noise(1000, 24),
    );
    fx.put(
        "sorty.bsa",
        &build(
            &[
                rec(b"a", b"big.dds", &big, false),
                rec(b"a", b"small.dds", &small, false),
                rec(b"a", b"zz_big.dds", &zz, false),
                rec(b"b", b"other.txt", &other, false),
            ],
            false,
            false,
            0x3,
        ),
    )
}

/// A click on the heading `title`.
fn sort_click<S>(h: &mut Harness<'static, S>, title: &str) {
    h.get_by_role_and_label(Role::Button, &format!("Sort by {title}"))
        .click();
    h.run();
}

fn heading_of(h: &H, c: Column) -> String {
    open_of(h).heading(c).to_string()
}

/// Whether the last frame painted a text exactly `text` (the heading buttons carry the name "Sort by …", not the text).
fn painted(h: &H, text: &str) -> bool {
    h.output().shapes.iter().any(|c| match &c.shape {
        egui::Shape::Text(t) => t.galley.job.text == text,
        _ => false,
    })
}

#[test]
fn clicking_a_heading_sorts_and_again_reverses() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let by_name: Vec<String> = row_names(&h);
    assert_eq!(heading_of(&h, Column::Name), "Name ▲");
    assert_eq!(heading_of(&h, Column::Size), "Size");
    // The active heading reverses.
    sort_click(&mut h, "Name");
    let mut reversed = by_name.clone();
    reversed.reverse();
    assert_eq!(row_names(&h), reversed);
    assert_eq!(open_of(&h).sort, (Column::Name, true));
    assert_eq!(heading_of(&h, Column::Name), "Name ▼");
    sort_click(&mut h, "Name");
    assert_eq!(row_names(&h), by_name);
    assert_eq!(heading_of(&h, Column::Name), "Name ▲");
    // Another heading sorts, and the old one loses its arrow; Size starts descending.
    sort_click(&mut h, "Size");
    assert_eq!(open_of(&h).sort, (Column::Size, true));
    assert_eq!(heading_of(&h, Column::Size), "Size ▼");
    assert_eq!(heading_of(&h, Column::Name), "Name");
    assert!(
        painted(&h, "Size ▼") && painted(&h, "Name"),
        "the drawn headings"
    );
    sort_click(&mut h, "Size");
    assert_eq!(open_of(&h).sort, (Column::Size, false));
    assert_eq!(heading_of(&h, Column::Size), "Size ▲");
    // Folder starts ascending, in the tree's order.
    sort_click(&mut h, "Folder");
    assert_eq!(open_of(&h).sort, (Column::Folder, false));
    assert_eq!(
        row_names(&h),
        [
            "meshes\\a\\one.nif",
            "meshes\\a\\two.nif",
            "meshes\\a\\b\\three.nif",
            "textures\\t1.dds",
            "textures\\T2.DDS"
        ]
    );
}

#[test]
fn size_sorts_largest_first() {
    let fx = Fx::new();
    let mut h = open_done(sorty(&fx));
    sort_click(&mut h, "Size");
    let largest_first = [
        "a\\zz_big.dds",
        "a\\big.dds",
        "b\\other.txt",
        "a\\small.dds",
    ];
    assert_eq!(row_names(&h), largest_first);
    sort_click(&mut h, "Size");
    let mut smallest_first = largest_first;
    smallest_first.reverse();
    assert_eq!(row_names(&h), smallest_first);
    // Packed is its own key: the LZ4 files of `five` pack smaller than they decode.
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    sort_click(&mut h, "Packed");
    let o = open_of(&h);
    let packed: Vec<u64> = o
        .rows()
        .iter()
        .map(|&i| match o.sizes[i] {
            SizeCell::Ready(s) => s.stored,
            _ => panic!("every size is in"),
        })
        .collect();
    assert!(packed.windows(2).all(|w| w[0] >= w[1]), "{packed:?}");
    // Compressed: the LZ4 files first on the first click, each group in name order.
    sort_click(&mut h, "Compressed");
    assert_eq!(
        row_names(&h),
        [
            "meshes\\a\\b\\three.nif",
            "textures\\t1.dds",
            "meshes\\a\\one.nif",
            "meshes\\a\\two.nif",
            "textures\\T2.DDS"
        ]
    );
}

/// Unknown sizes (`?`, or `…` while pending) sort last in both directions.
#[test]
fn sorting_by_size_with_sizes_pending_keeps_unknowns_last() {
    let fx = Fx::new();
    let mut bytes = build(
        &[
            rec(b"meshes", b"z.nif", b"good bytes", false),
            rec(b"meshes", b"bad.nif", b"never read", false),
        ],
        false,
        false,
        0x1,
    );
    // As `a_size_that_cannot_be_read_shows_as_unknown`: the second record's offset field.
    let at = 68 + 16 + 12;
    bytes[at..at + 4].copy_from_slice(&0x7FFF_FFF0u32.to_le_bytes());
    let mut h = open_done(fx.put("t.bsa", &bytes));
    assert!(
        open_of(&h).sizes.contains(&SizeCell::Failed),
        "premise: one size is unknown"
    );
    for pass in ["descending", "ascending"] {
        sort_click(&mut h, "Size");
        assert_eq!(
            row_names(&h),
            ["meshes\\z.nif", "meshes\\bad.nif"],
            "{pass}"
        );
    }
    // While every size is pending the rows keep the name order, and the sizes then sort them.
    let mut m = ArchivesModel::default();
    let (hold, rx) = channel();
    m.hold_messages.push_back(rx);
    let mut h = harness(m);
    h.state_mut().open(sorty(&fx));
    release(&mut h, &hold, "the archive", |m| opened(m).is_some());
    let by_name = row_names(&h);
    sort_click(&mut h, "Size");
    assert_eq!(row_names(&h), by_name, "no size is known yet");
    release(&mut h, &hold, "the sizes", |m| {
        opened(m).is_some_and(|o| o.sizes.iter().all(|c| *c != SizeCell::Pending))
    });
    assert_eq!(
        row_names(&h),
        [
            "a\\zz_big.dds",
            "a\\big.dds",
            "b\\other.txt",
            "a\\small.dds"
        ]
    );
}

#[test]
fn sizes_landing_under_a_sort_keep_the_selection() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let mut m = ArchivesModel::default();
    let (hold, rx) = channel();
    m.hold_messages.push_back(rx);
    let mut h = harness(m);
    h.state_mut().open(sorty(&fx));
    release(&mut h, &hold, "the archive", |m| opened(m).is_some());
    h.get_by_role_and_label(Role::Button, "a\\small.dds")
        .click();
    h.run();
    sort_click(&mut h, "Size");
    release(&mut h, &hold, "the sizes", |m| {
        opened(m).is_some_and(|o| o.sizes.iter().all(|c| *c != SizeCell::Pending))
    });
    release(&mut h, &hold, "done", done);
    // The rows moved: `small` was the second row and is the last now.
    assert_eq!(row_names(&h)[3], "a\\small.dds");
    let o = open_of(&h);
    let picked: Vec<String> = o
        .selected
        .iter()
        .map(|&i| o.archive.stored_name(i))
        .collect();
    assert_eq!(picked, ["a\\small.dds"]);
    h.state_mut().extract_dest = Some(dest.clone());
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract 1 file")
        .click();
    wait(&mut h, "the extract", extracted);
    assert_eq!(
        files_below(&dest),
        BTreeSet::from(["a\\small.dds".to_string()])
    );
}

/// The last block of sizes and "done" can be taken in one poll, which then ends on `Done`.
#[test]
fn a_block_and_done_in_one_poll_still_sort() {
    let fx = Fx::new();
    let mut m = ArchivesModel::default();
    let (hold, rx) = channel();
    m.hold_messages.push_back(rx);
    let mut h = harness(m);
    h.state_mut().open(sorty(&fx));
    release(&mut h, &hold, "the archive", |m| opened(m).is_some());
    sort_click(&mut h, "Size");
    hold.send(()).unwrap();
    hold.send(()).unwrap();
    // No frame runs meanwhile, so both messages wait for the same poll.
    std::thread::sleep(Duration::from_millis(300));
    wait(&mut h, "done", done);
    assert_eq!(
        row_names(&h),
        [
            "a\\zz_big.dds",
            "a\\big.dds",
            "b\\other.txt",
            "a\\small.dds"
        ]
    );
}

/// The sort belongs to the table, not to one build of its rows (I7).
#[test]
fn the_sort_survives_a_filter_and_a_folder_change() {
    let fx = Fx::new();
    let mut h = open_done(sorty(&fx));
    assert_eq!(
        row_names(&h),
        [
            "a\\big.dds",
            "a\\small.dds",
            "a\\zz_big.dds",
            "b\\other.txt"
        ],
        "premise: the name order"
    );
    sort_click(&mut h, "Size");
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .type_text(".dds");
    h.run();
    let dds = ["a\\zz_big.dds", "a\\big.dds", "a\\small.dds"];
    assert_eq!(row_names(&h), dds);
    assert_eq!(heading_of(&h, Column::Size), "Size ▼");
    h.get_by_role_and_label(Role::Button, "a · 3 files").click();
    h.run();
    assert_eq!(row_names(&h), dds);
    assert_eq!(heading_of(&h, Column::Size), "Size ▼");
    h.get_by_role_and_label(Role::Button, "All folders · 4 files")
        .click();
    h.run();
    h.state_mut().set_filter(String::new());
    h.run();
    assert_eq!(
        row_names(&h),
        [
            "a\\zz_big.dds",
            "a\\big.dds",
            "b\\other.txt",
            "a\\small.dds"
        ]
    );
    assert_eq!(heading_of(&h, Column::Size), "Size ▼");
}

#[test]
fn a_heading_click_keeps_the_anchor() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    h.get_by_role_and_label(Role::Button, "meshes\\a\\one.nif")
        .click();
    h.run();
    sort_click(&mut h, "Name");
    assert_eq!(
        row_names(&h),
        [
            "textures\\T2.DDS",
            "textures\\t1.dds",
            "meshes\\a\\two.nif",
            "meshes\\a\\one.nif",
            "meshes\\a\\b\\three.nif"
        ]
    );
    h.get_by_role_and_label(Role::Button, "textures\\t1.dds")
        .click_modifiers(Modifiers::SHIFT);
    h.run();
    let o = open_of(&h);
    let picked: BTreeSet<String> = o
        .selected
        .iter()
        .map(|&i| o.archive.stored_name(i))
        .collect();
    let want: BTreeSet<String> = [
        "textures\\t1.dds",
        "meshes\\a\\two.nif",
        "meshes\\a\\one.nif",
    ]
    .map(String::from)
    .into();
    assert_eq!(picked, want, "the range runs from one.nif's new place");
}

/// Two clicks at `at` within one frame, as a double-click.
fn double_click_at(h: &mut H, at: egui::Pos2) {
    h.hover_at(at);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
    }
    h.run();
}

#[test]
fn double_clicking_a_folder_cell_enters_it() {
    let fx = Fx::new();
    let path = five(&fx);
    // One harness per double-click: egui counts clicks across them by time and place.
    let fresh = || {
        let mut h = harness_stepping(ArchivesModel::default(), 1400.0, Some(0.02));
        h.state_mut().open(path.clone());
        wait(&mut h, "the sizes", done);
        h
    };
    // A double-click elsewhere on the row (its Size cell) only selects it.
    let mut h = fresh();
    let sizes = heading_rects(&h)[2];
    let y = h
        .get_by_role_and_label(Role::Button, "meshes\\a\\one.nif")
        .rect()
        .center()
        .y;
    double_click_at(&mut h, egui::pos2(sizes.center().x, y));
    assert_eq!(open_of(&h).folder, None);
    assert_eq!(open_of(&h).selected.len(), 1);
    let mut h = fresh();
    let at = row_labels(&h, "meshes\\a\\one.nif")[0].0.center();
    double_click_at(&mut h, at);
    assert_eq!(open_of(&h).folder, Some(1), "the tree row `meshes\\a`");
    assert_eq!(
        row_names(&h),
        [
            "meshes\\a\\b\\three.nif",
            "meshes\\a\\one.nif",
            "meshes\\a\\two.nif"
        ]
    );
    // A subfolder's file leads into its own folder.
    let mut h = fresh();
    let at = row_labels(&h, "meshes\\a\\b\\three.nif")[0].0.center();
    double_click_at(&mut h, at);
    assert_eq!(open_of(&h).folder, Some(2));
    assert_eq!(row_names(&h), ["meshes\\a\\b\\three.nif"]);
}

/// A name or folder wider than its column; `short.nif` fits.
fn long_names(fx: &Fx) -> (PathBuf, String, String) {
    let name = format!("{}.nif", "n".repeat(240));
    let folder = "d".repeat(240);
    let p = fx.put(
        "long.bsa",
        &build(
            &[
                rec(b"meshes", name.as_bytes(), b"x", false),
                rec(folder.as_bytes(), b"short.nif", b"y", false),
            ],
            false,
            false,
            0x1,
        ),
    );
    (p, format!("meshes\\{name}"), format!("{folder}\\short.nif"))
}

/// The tooltip's text, as a label of its own.
fn tooltips(h: &H, text: &str) -> usize {
    h.query_all_by_role(Role::Label)
        .filter(|n| n.value().as_deref() == Some(text))
        .count()
}

#[test]
fn a_cut_name_shows_its_whole_path_on_hover() {
    let fx = Fx::new();
    let (p, long_name, long_folder) = long_names(&fx);
    let mut h = harness_at(ArchivesModel::default(), 900.0);
    h.state_mut().open(p);
    wait(&mut h, "the sizes", done);
    assert_eq!(tooltips(&h, &long_name) + tooltips(&h, &long_folder), 0);
    // A cut name.
    let at = h
        .get_by_role_and_label(Role::Button, &long_name)
        .rect()
        .center();
    h.hover_at(at);
    h.run();
    assert_eq!(tooltips(&h, &long_name), 1, "the whole stored path");
    // A cut folder.
    let at = row_labels(&h, &long_folder)[0].0.center();
    h.hover_at(at);
    h.run();
    assert_eq!(tooltips(&h, &long_folder), 1, "the whole stored path");
    assert_eq!(tooltips(&h, &long_name), 0);
    // A name that fits has no tooltip.
    let at = h
        .get_by_role_and_label(Role::Button, &long_folder)
        .rect()
        .center();
    h.hover_at(at);
    h.run();
    assert_eq!(tooltips(&h, &long_folder), 0, "short.nif is not cut");
}

#[test]
fn the_folder_column_shows_the_part_below_the_selection() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let folder_cell = |h: &H, stored: &str| row_labels(h, stored).into_iter().next().map(|c| c.1);
    assert_eq!(
        folder_cell(&h, "meshes\\a\\b\\three.nif").as_deref(),
        Some("meshes\\a\\b")
    );
    h.get_by_role_and_label(Role::Button, "meshes\\a · 3 files")
        .click();
    h.run();
    assert_eq!(
        folder_cell(&h, "meshes\\a\\b\\three.nif").as_deref(),
        Some("b")
    );
    // A file directly in the folder has an empty Folder cell: the next label is its Size.
    assert_eq!(
        row_cells(&h, "meshes\\a\\one.nif")
            .iter()
            .filter(|t| t.contains("meshes"))
            .count(),
        0,
        "{:?}",
        row_cells(&h, "meshes\\a\\one.nif")
    );
    h.get_by_role_and_label(Role::Button, "meshes · 3 files")
        .click();
    h.run();
    assert_eq!(
        folder_cell(&h, "meshes\\a\\b\\three.nif").as_deref(),
        Some("a\\b")
    );
    assert_eq!(folder_cell(&h, "meshes\\a\\one.nif").as_deref(), Some("a"));
}

#[test]
fn at_1920_the_name_column_is_capped() {
    let fx = Fx::new();
    let mut h = harness_at(ArchivesModel::default(), 1920.0);
    h.state_mut().open(uneven(&fx));
    wait(&mut h, "the sizes", done);
    let heads = heading_rects(&h);
    assert!(
        heads[0].width() <= 480.0 + 0.5,
        "the Name heading is {} wide",
        heads[0].width()
    );
    // Name and Folder together are at most 800 px (`NAMES_MAX_W`), so Size starts within 800 px and two gaps of the
    // names whatever the window: critique rec 9 asks that the sizes do not sit 900 px from them.
    let limit = 800.0 + 2.0 * gap(&h) + 0.5;
    assert!(
        heads[2].left() - heads[0].left() <= limit,
        "Size starts {} from Name's left, the limit is {limit}",
        heads[2].left() - heads[0].left()
    );
}

/// Whether the last frame painted `text` cut short.
fn painted_elided(h: &H, text: &str) -> bool {
    h.output().shapes.iter().any(|c| match &c.shape {
        egui::Shape::Text(t) => t.galley.job.text == text && t.galley.elided,
        _ => false,
    })
}

/// A name that is cut, by however little, shows its whole path on hover; one that fits shows none. The window grows in
/// 2 px steps across the width where the name starts to fit.
#[test]
fn a_clipped_name_always_shows_its_whole_path_on_hover() {
    let fx = Fx::new();
    let name = format!("{}.nif", "n".repeat(36));
    let p = fx.put(
        "b.bsa",
        &build(
            &[rec(b"meshes", name.as_bytes(), b"x", false)],
            false,
            false,
            0x1,
        ),
    );
    let stored = format!("meshes\\{name}");
    let mut h = harness_at(ArchivesModel::default(), 900.0);
    h.state_mut().open(p);
    wait(&mut h, "the sizes", done);
    let (mut clipped, mut fits) = (0, 0);
    for w in (900..=1500).step_by(2) {
        h.hover_at(egui::pos2(1.0, 1.0));
        h.set_size(egui::vec2(w as f32, 800.0));
        h.run();
        let at = h
            .get_by_role_and_label(Role::Button, &stored)
            .rect()
            .center();
        h.hover_at(at);
        h.run();
        let elided = painted_elided(&h, &name);
        if elided {
            clipped += 1;
        } else {
            fits += 1;
        }
        assert_eq!(
            tooltips(&h, &stored),
            usize::from(elided),
            "window {w} wide: elided {elided}"
        );
    }
    assert!(
        clipped > 3 && fits > 3,
        "premise: {clipped} cut, {fits} fit"
    );
}

#[test]
fn the_active_heading_says_its_direction() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let said = |h: &H| -> Vec<Option<String>> {
        Column::ALL
            .iter()
            .map(|c| {
                h.get_by_role_and_label(Role::Button, c.sort_name())
                    .accesskit_node()
                    .description()
            })
            .collect()
    };
    let some = |s: &str| Some(s.to_string());
    assert_eq!(said(&h), [some("Sorted ascending"), None, None, None, None]);
    sort_click(&mut h, "Name");
    assert_eq!(
        said(&h),
        [some("Sorted descending"), None, None, None, None]
    );
    sort_click(&mut h, "Size");
    assert_eq!(
        said(&h),
        [None, None, some("Sorted descending"), None, None]
    );
    sort_click(&mut h, "Size");
    assert_eq!(said(&h), [None, None, some("Sorted ascending"), None, None]);
}

/// All folders shows a stored folder as it is; a selected folder takes off its own prefix and the one slash after it.
#[test]
fn the_folder_column_keeps_what_is_stored() {
    let fx = Fx::new();
    let p = fx.put(
        "s.bsa",
        &build(
            &[
                rec(b"\\meshes", b"a.nif", b"a", false),
                rec(b"meshes", b"b.nif", b"b", false),
                rec(b"meshes\\sub", b"c.nif", b"c", false),
                rec(b"meshes\\\\deep", b"d.nif", b"d", false),
            ],
            false,
            false,
            0x1,
        ),
    );
    let mut h = open_done(p);
    let cell = |h: &H, stored: &str| row_labels(h, stored).into_iter().next().map(|c| c.1);
    assert_eq!(
        cell(&h, "\\meshes\\a.nif").as_deref(),
        Some("\\meshes"),
        "the leading separator stays"
    );
    assert_eq!(cell(&h, "meshes\\b.nif").as_deref(), Some("meshes"));
    let row = open_of(&h)
        .tree
        .iter()
        .position(|r| r.path == "meshes")
        .expect("the meshes row");
    h.state_mut().select_folder(Some(row));
    h.run();
    assert_eq!(cell(&h, "meshes\\sub\\c.nif").as_deref(), Some("sub"));
    // Two separators after the selected folder: only the one the tree path ends at goes.
    assert_eq!(cell(&h, "meshes\\\\deep\\d.nif").as_deref(), Some("\\deep"));
}

/// The `meshes\` tree row (the one slash after `meshes` is the row's path) extracts only what it shows: the file
/// stored under `meshes\\deep`, never `meshes\b.nif` or `meshes\sub\c.nif` (Note IW1: the library matches exactly).
#[test]
fn a_folder_row_with_a_trailing_separator_extracts_only_its_subtree() {
    let fx = Fx::new();
    let p = fx.put(
        "s.bsa",
        &build(
            &[
                rec(b"meshes", b"b.nif", b"b", false),
                rec(b"meshes\\sub", b"c.nif", b"c", false),
                rec(b"meshes\\\\deep", b"d.nif", b"d", false),
            ],
            false,
            false,
            0x1,
        ),
    );
    let dest = fx.dir.path().join("out");
    let mut h = open_done(p);
    let row = open_of(&h)
        .tree
        .iter()
        .position(|r| r.path == "meshes\\")
        .expect("the meshes\\ row");
    h.state_mut().select_folder(Some(row));
    h.state_mut().extract_dest = Some(dest.clone());
    h.run();
    assert_eq!(
        h.state().extract_scope(),
        Some(Scope::Folder("meshes\\".into()))
    );
    let label = extract_text(&h);
    h.get_by_role_and_label(Role::Button, &label).click();
    wait(&mut h, "the extract", extracted);
    // A finished run whose only refusal is the unsafe `d.nif`; a run that failed before writing would not pass.
    let (report, cancelled) = result_of(h.state());
    assert!(!cancelled);
    assert!(
        matches!(&report.not_written[..], [n] if n.stored.ends_with("d.nif") && matches!(n.why, vfs::archive::Why::Unsafe(_))),
        "{:?}",
        report.not_written
    );
    let mut written = vec![];
    let mut stack = vec![dest];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                written.push(p.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    assert!(
        !written.iter().any(|n| n == "b.nif" || n == "c.nif"),
        "{written:?}"
    );
}

/// 5,000 files in one folder: two blocks of sizes. Decoded sizes vary, and every file is LZ4 so Packed differs
/// from Size.
fn many(fx: &Fx) -> PathBuf {
    let names: Vec<Vec<u8>> = (0..5000)
        .map(|i| format!("f{i:05}.bin").into_bytes())
        .collect();
    let data: Vec<Vec<u8>> = (0..5000)
        .map(|i| compressible(300 + (i * 7) % 900, i as u64))
        .collect();
    let recs: Vec<Rec> = names
        .iter()
        .zip(&data)
        .map(|(n, d)| rec(b"f", n, d, true))
        .collect();
    fx.put("many.bsa", &build(&recs, true, false, 0x1))
}

/// Two blocks of sizes and "done" taken by one poll are ordered once, and idle frames order nothing.
#[test]
fn one_poll_orders_the_rows_once() {
    let fx = Fx::new();
    let mut m = ArchivesModel::default();
    let (hold, rx) = channel();
    m.hold_messages.push_back(rx);
    let mut h = harness(m);
    h.state_mut().open(many(&fx));
    release(&mut h, &hold, "the archive", |m| opened(m).is_some());
    sort_click(&mut h, "Size");
    let before = open_of(&h).reorders();
    for _ in 0..3 {
        hold.send(()).unwrap();
    }
    // No frame runs meanwhile: the worker queues both blocks and "done" for the one poll below.
    let end = Instant::now() + Duration::from_secs(60);
    while !h.state().open_worker_finished() {
        assert!(Instant::now() < end, "timed out waiting for the worker");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.state_mut().poll();
    assert!(
        done(h.state()),
        "the worker was too slow to queue all three"
    );
    assert_eq!(open_of(&h).reorders(), before + 1, "one reorder per poll");
    h.run_steps(5);
    assert_eq!(open_of(&h).reorders(), before + 1, "an idle frame ordered");
}

/// Rows whose sizes are known come first in both directions, in size order; the ones still pending come last.
#[test]
fn sizes_still_pending_sort_after_the_known_ones() {
    let fx = Fx::new();
    let mut m = ArchivesModel::default();
    let (hold, rx) = channel();
    m.hold_messages.push_back(rx);
    let mut h = harness(m);
    h.state_mut().open(many(&fx));
    release(&mut h, &hold, "the archive", |m| opened(m).is_some());
    // The first block only: the second stays held.
    release(&mut h, &hold, "the first block", |m| {
        opened(m).is_some_and(|o| o.sizes.iter().any(|c| matches!(c, SizeCell::Ready(_))))
    });
    let o = open_of(&h);
    assert!(
        o.sizes.contains(&SizeCell::Pending),
        "premise: some sizes pending"
    );
    for (title, packed) in [("Size", false), ("Packed", true)] {
        for descending in [true, false] {
            sort_click(&mut h, title);
            let o = open_of(&h);
            let keys: Vec<Option<u64>> = o
                .rows()
                .iter()
                .map(|&i| match o.sizes[i] {
                    SizeCell::Ready(s) => Some(if packed { s.stored } else { s.decoded }),
                    _ => None,
                })
                .collect();
            let known = keys.iter().take_while(|k| k.is_some()).count();
            assert!(
                keys[known..].iter().all(|k| k.is_none()) && known > 0 && known < keys.len(),
                "{title} {descending}: pending rows are last"
            );
            let sorted = keys[..known].windows(2).all(|w| {
                if descending {
                    w[0] >= w[1]
                } else {
                    w[0] <= w[1]
                }
            });
            assert!(sorted, "{title} {descending}: known sizes in order");
        }
    }
}

/// Note KF: folders that differ only at their end stay apart in the Folder column.
#[test]
fn a_long_folder_keeps_its_last_part() {
    let fx = Fx::new();
    let base = "textures\\actors\\character\\dragonscale armour overhaul\\variants\\heavy\\female";
    let folders = [format!("{base}\\set00"), format!("{base}\\set01")];
    let recs: Vec<Rec> = folders
        .iter()
        .map(|f| rec(f.as_bytes(), b"a.dds", b"x", false))
        .collect();
    let mut h = open_done(fx.put("long.bsa", &build(&recs, false, false, 0x2)));
    h.set_size(egui::vec2(900.0, 700.0));
    h.run_steps(4);
    for end in ["set00", "set01"] {
        let shown = h.output().shapes.iter().any(|c| match &c.shape {
            egui::Shape::Text(t) => {
                let text: String = t.galley.rows.iter().map(|r| r.text()).collect();
                text.contains('…') && text.ends_with(end)
            }
            _ => false,
        });
        assert!(shown, "{end} is cut off");
        let folder = format!("{base}\\{end}");
        let cells = row_cells(&h, &format!("{folder}\\a.dds"));
        assert_eq!(cells[0], folder, "the whole folder is the cell's name");
    }
}

/// The facts line reads in words with no folder count, and the flags sit behind a Details label.
#[test]
fn the_facts_line_speaks_words_and_hides_flags_behind_details() {
    let fx = Fx::new();
    let p = five(&fx);
    let mut h = open_done(p.clone());
    let o = open_of(&h);
    let len = std::fs::metadata(&p).unwrap().len();
    assert_eq!(
        o.facts(),
        format!("5 files · {} · LZ4", sdc_gui::model::out_size::human(len))
    );
    let details =
        "flags 0x7 (folder names, file names, compressed) · file flags 0x3 (meshes, textures)";
    assert_eq!(o.details(), details);
    let facts = h.get_by_label(o.facts()).rect();
    let details_rect = h.get_by_label("Details").rect();
    assert!(h.query_by_label("Archives").is_none());
    assert_eq!(open_of(&h).file_name(), "five.bsa");
    assert!(h.query_by_label("Archives").is_none());
    let heading_size = egui::TextStyle::Heading.resolve(&h.ctx.global_style()).size;
    let painted_size = h.output().shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.job.text == "five.bsa" => {
            t.galley.job.sections.first().map(|s| s.format.font_id.size)
        }
        _ => None,
    });
    assert_eq!(painted_size, Some(heading_size), "the page heading's size");
    // Another widget can already carry the path, so only a count above `before` shows the facts line's own tooltip.
    let path = p.to_string_lossy().into_owned();
    let before = h.query_all_by_label(&path).count();
    assert!(
        hover_count(&mut h, facts.center(), &path) > before,
        "hovering the facts line shows the path"
    );
    assert!(
        hover_count(&mut h, details_rect.center(), details) > 0,
        "hovering Details shows the flags"
    );
}

/// Hovers `at` for eight frames (a tooltip shows on the 4th, see `egui_gotchas`), then counts the nodes labelled `text`.
fn hover_count(h: &mut H, at: egui::Pos2, text: &str) -> usize {
    h.hover_at(at);
    for _ in 0..8 {
        h.step();
    }
    h.query_all_by_label(text).count()
}

#[test]
fn tree_rows_say_files() {
    let fx = Fx::new();
    let h = open_done(five(&fx));
    let o = open_of(&h);
    let texts: Vec<&str> = o.tree.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "meshes · 3 files",
            "a · 3 files",
            "b · 1 file",
            "textures · 2 files"
        ]
    );
    assert_eq!(o.all_text, "All folders · 5 files");
}

/// A folder stored with an empty name has no label of its own: it reads `(no folder)`, and a one-file count is
/// singular.
#[test]
fn a_folder_with_no_name_reads_no_folder() {
    let fx = Fx::new();
    let p = fx.put(
        "n.bsa",
        &build(
            &[
                rec(b"", b"root.txt", b"r", false),
                rec(b"a", b"x.txt", b"x", false),
            ],
            false,
            false,
            0x1,
        ),
    );
    let h = open_done(p);
    h.get_by_role_and_label(Role::Button, "(no folder) · 1 file");
    h.get_by_role_and_label(Role::Button, "a · 1 file");
    let o = open_of(&h);
    assert_eq!(o.tree[0].path, "");
    assert_eq!(o.tree[0].label, "(no folder)");
}

/// Archive flags without LZ4 and with embedded names; one file in one folder.
#[test]
fn the_facts_line_names_a_stored_archive_with_embedded_names() {
    let fx = Fx::new();
    let p = fx.put(
        "e.bsa",
        &build(
            &[rec(b"textures", b"a.dds", b"12345", false)],
            false,
            true,
            0x2,
        ),
    );
    let h = open_done(p);
    let facts: Vec<String> = h
        .query_all_by_label_contains("1 file · ")
        .filter_map(|n| n.value())
        .collect();
    assert_eq!(facts.len(), 1, "{facts:?}");
    let f = &facts[0];
    assert!(f.starts_with("1 file · "), "{f}");
    assert!(f.ends_with(" · not compressed"), "{f}");
    assert_eq!(
        open_of(&h).details(),
        "embedded names · flags 0x103 (folder names, file names, embedded names) · file flags 0x2 (textures)"
    );
    assert_eq!(
        row_cells(&h, "textures\\a.dds"),
        ["textures", "5 B", "5 B", "not compressed"]
    );
}

/// Open archive… asks for a `.bsa` through the shared picker, and its answer opens on the page.
#[test]
fn the_open_button_asks_for_a_bsa() {
    use sdc_gui::model::picker::{PickerBackend, PickerKind, PickerSpec};
    use std::sync::{Arc, Mutex};
    /// Answers its path; records each file dialog's title and filter.
    struct Fake(PathBuf, Mutex<Vec<String>>);
    impl PickerBackend for Fake {
        fn pick(&self, spec: &PickerSpec) -> Option<PathBuf> {
            if let PickerKind::File { filter } = &spec.kind {
                let asked = format!("{:?} {} {:?}", spec.title, filter.0, filter.1);
                self.1.lock().unwrap().push(asked);
            }
            Some(self.0.clone())
        }
    }
    let fx = Fx::new();
    let path = five(&fx);
    let fake = Arc::new(Fake(path.clone(), Mutex::new(Vec::new())));
    let m = ArchivesModel::default();
    m.picker.set_backend(fake.clone());
    let mut h = harness(m);
    h.get_by_role_and_label(Role::Button, OPEN_BUTTON).click();
    wait(&mut h, "the picked archive", done);
    assert_eq!(open_of(&h).archive.path(), path.as_path());
    assert_eq!(
        *fake.1.lock().unwrap(),
        [r#"Some("Open a BSA archive") Skyrim SE archive ["bsa"]"#]
    );
}

/// 100,000 one-byte files in 20,000 folders: a frame draws only the rows on screen, and neither the rows nor the
/// selection's total are rebuilt by frames.
#[test]
fn a_large_archive_stays_cheap() {
    let fx = Fx::new();
    let folders: Vec<Vec<u8>> = (0..20_000)
        .map(|i| format!("f{i:05}").into_bytes())
        .collect();
    let names: Vec<Vec<u8>> = (0..5).map(|j| format!("x{j}.txt").into_bytes()).collect();
    let recs: Vec<Rec> = folders
        .iter()
        .flat_map(|f| names.iter().map(move |n| rec(f, n, b"z", false)))
        .collect();
    assert_eq!(recs.len(), 100_000);
    let mut h = open_done(fx.put("big.bsa", &build(&recs, false, false, 0x1)));
    let count = |h: &H, file_rows: bool| {
        h.query_all_by_role(Role::Button)
            .filter_map(|n| n.accesskit_node().label())
            .filter(|l| l.starts_with('f') && l.contains('\\') == file_rows)
            .count()
    };
    let (files, tree) = (count(&h, true), count(&h, false));
    assert!(files > 0 && files < 200, "{files} file rows drawn");
    assert!(tree > 0 && tree < 200, "{tree} folder rows drawn");
    let first = row_names(&h)[0].clone();
    assert_eq!(first, "f00000\\x0.txt");
    h.get_by_role_and_label(Role::Button, &first).click();
    h.run();
    // The last row is far off screen: Shift+click it through the model, as its button would.
    let last = *open_of(&h).rows().last().unwrap();
    h.state_mut().click_row(last, false, true);
    h.run();
    let o = open_of(&h);
    assert_eq!(o.selected.len(), 100_000);
    let (rows, sums) = (o.row_builds(), o.selected_builds());
    h.run_steps(10);
    let o = open_of(&h);
    assert_eq!(o.row_builds(), rows, "a frame rebuilt the rows");
    assert_eq!(o.selected_builds(), sums, "a frame summed the selection");
    pills(&h, "100,000 files", "100,000 selected · 97.7 KiB");
}

// ---- Extract (Task B3) ----

use sdc_gui::model::archives::{PageTab, EMPTY_ARCHIVE, FILTER_SHOWS_NOTHING, JOB_STOPPED};
use sdc_gui::model::picker::{PickerBackend, PickerSpec, BUSY_HOVER};
use sdc_gui::ui::archives::{CLOSE_QUESTION, STOPPING_HOVER};
use sdc_gui::ui::archives::{DEST_NAME, OPEN_WHEN_DONE};
use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use vfs::archive::{ExtractReport, Scope};

/// A folder dialog: it records its title, waits for the test's gate when it has one, then answers the next queued
/// path (a cancel once the queue is empty). While it waits the shared picker is busy, so a request shows at once.
struct Dialogs {
    asked: Mutex<Vec<String>>,
    opened: Condvar,
    answers: Mutex<VecDeque<Option<PathBuf>>>,
    gate: Option<Mutex<std::sync::mpsc::Receiver<()>>>,
}

impl PickerBackend for Dialogs {
    fn pick(&self, spec: &PickerSpec) -> Option<PathBuf> {
        let title = spec.title.unwrap_or_default().to_string();
        self.asked.lock().unwrap().push(title);
        self.opened.notify_all();
        if let Some(g) = &self.gate {
            let _ = g.lock().unwrap().recv();
        }
        self.answers.lock().unwrap().pop_front().flatten()
    }
}

fn install(
    m: &ArchivesModel,
    answers: Vec<Option<PathBuf>>,
    gate: Option<std::sync::mpsc::Receiver<()>>,
) -> Arc<Dialogs> {
    let d = Arc::new(Dialogs {
        asked: Mutex::new(Vec::new()),
        opened: Condvar::new(),
        answers: Mutex::new(answers.into()),
        gate: gate.map(Mutex::new),
    });
    m.picker.set_backend(d.clone());
    d
}

/// Dialogs that answer `answers` in turn, at once.
fn dialogs(m: &ArchivesModel, answers: Vec<Option<PathBuf>>) -> Arc<Dialogs> {
    install(m, answers, None)
}

/// Dialogs that answer only when the returned sender sends (or is dropped).
fn gated_dialogs(m: &ArchivesModel, answers: Vec<Option<PathBuf>>) -> (Arc<Dialogs>, Sender<()>) {
    let (gate, rx) = channel();
    (install(m, answers, Some(rx)), gate)
}

/// Waits until the first dialog is up: the look for its start folder is over.
fn wait_dialog(d: &Dialogs) {
    let (asked, limit) = (d.asked.lock().unwrap(), Duration::from_secs(30));
    let waited = d.opened.wait_timeout_while(asked, limit, |a| a.is_empty());
    assert!(!waited.unwrap().1.timed_out(), "the dialog never opened");
}

fn asked(d: &Dialogs) -> Vec<String> {
    d.asked.lock().unwrap().clone()
}

fn extracted(m: &ArchivesModel) -> bool {
    matches!(m.job, Job::Extracted { .. })
}

fn result_of(m: &ArchivesModel) -> (&ExtractReport, bool) {
    match &m.job {
        Job::Extracted {
            result: Ok(r),
            cancelled,
            ..
        } => (r, *cancelled),
        _ => panic!("no report on the page"),
    }
}

/// The disabled button's reason (its AccessKit description), or `None` while it is on.
fn off<S>(h: &Harness<'static, S>, label: &str) -> Option<String> {
    let b = h.get_by_role_and_label(Role::Button, label);
    let a = b.accesskit_node();
    a.is_disabled().then(|| a.description().unwrap_or_default())
}

/// Every file below `dir`, relative to it.
fn files_below(dir: &std::path::Path) -> BTreeSet<String> {
    fn walk(dir: &std::path::Path, base: &std::path::Path, out: &mut BTreeSet<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, base, out);
            } else {
                out.insert(p.strip_prefix(base).unwrap().display().to_string());
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(dir, dir, &mut out);
    out
}

/// Steps until the dialog has answered and the page has taken the answer.
fn answered<S: Page>(h: &mut Harness<'static, S>) {
    wait(h, "the dialog's answer", |m| !m.picker.busy());
    // An answer that changes the draft starts a count, and its sentences move what is under them.
    wait(h, "the count", count_done);
}

/// Task 1's `bsa/clean.bsa`: 7 files, the textures LZ4, the rest stored.
fn clean7(fx: &Fx) -> PathBuf {
    let files: [(&str, &str, usize); 7] = [
        ("meshes\\arch", "wall.nif", 3100),
        ("textures\\arch", "wall.dds", 44_000),
        ("textures\\arch", "wall_n.dds", 44_000),
        ("textures\\plants", "fern.dds", 22_000),
        ("scripts", "a.pex", 700),
        ("scripts", "b.pex", 900),
        ("interface", "menu.swf", 1200),
    ];
    let data: Vec<Vec<u8>> = files
        .iter()
        .enumerate()
        .map(|(i, (f, _, len))| {
            if f.starts_with("textures") {
                compressible(*len, i as u64 + 1)
            } else {
                noise(*len, i as u64 + 1)
            }
        })
        .collect();
    let recs: Vec<Rec> = files
        .iter()
        .zip(&data)
        .map(|((f, n, _), d)| rec(f.as_bytes(), n.as_bytes(), d, f.starts_with("textures")))
        .collect();
    fx.put("clean.bsa", &build(&recs, true, false, 0x3))
}

/// The page's Extract button text, which the page also draws.
fn extract_text(h: &H) -> String {
    h.state().extract_label().to_string()
}

#[test]
fn extract_all_writes_the_files_and_shows_the_summary() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let mut h = open_done(five(&fx));
    let d = dialogs(h.state(), vec![]);
    h.state_mut().extract_dest = Some(dest.clone());
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    assert!(asked(&d).is_empty(), "Extract asks for no folder");
    let (r, cancelled) = result_of(h.state());
    assert_eq!(
        (
            r.written,
            r.replaced,
            r.unchanged,
            r.not_written.len(),
            cancelled
        ),
        (5, 0, 0, 0, false)
    );
    // The decoded bytes: packed, the two LZ4 files are smaller.
    h.get_by_label(&format!("Extracted 5 files (700 B) to {}", dest.display()));
    assert!(h.query_by_label_contains("Not written").is_none());
    assert!(h.query_by_label("Cancelled").is_none());
    for (folder, name, data, _) in five_files() {
        assert_eq!(
            std::fs::read(dest.join(folder).join(name)).unwrap(),
            data,
            "{name}"
        );
    }
    assert!(!h.state().busy());
    assert_eq!(h.state().extract_dest.as_deref(), Some(dest.as_path()));
}

#[test]
fn the_label_follows_the_scope() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let nifs = |h: &H| -> Vec<usize> {
        let o = open_of(h);
        o.rows()
            .iter()
            .copied()
            .filter(|&i| o.archive.stored_name(i).ends_with(".nif"))
            .collect()
    };
    assert_eq!(extract_text(&h), "Extract all 5 files");
    assert_eq!(h.state().extract_scope(), Some(Scope::All));
    // A tree folder.
    h.get_by_role_and_label(Role::Button, "meshes\\a · 3 files")
        .click();
    h.run();
    assert_eq!(extract_text(&h), "Extract a (3 files)");
    assert_eq!(
        h.state().extract_scope(),
        Some(Scope::Folder("meshes\\a".into()))
    );
    h.get_by_role_and_label(Role::Button, "Extract a (3 files)");
    // A filter beats the folder.
    h.state_mut().set_filter(".nif".into());
    h.run();
    assert_eq!(extract_text(&h), "Extract 3 shown");
    assert_eq!(h.state().extract_scope(), Some(Scope::Items(nifs(&h))));
    // Selected rows beat the filter.
    h.get_by_role_and_label(Role::Button, "meshes\\a\\one.nif")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, "meshes\\a\\two.nif")
        .click_modifiers(Modifiers::COMMAND);
    h.run();
    assert_eq!(extract_text(&h), "Extract 2 files");
    let picked: Vec<usize> = open_of(&h).selected.iter().copied().collect();
    assert_eq!(h.state().extract_scope(), Some(Scope::Items(picked)));
    h.get_by_role_and_label(Role::Button, "Extract 2 files");
    // One selected row reads "file".
    h.get_by_role_and_label(Role::Button, "meshes\\a\\two.nif")
        .click_modifiers(Modifiers::COMMAND);
    h.run();
    assert_eq!(extract_text(&h), "Extract 1 file");
    // Clearing the filter shows every row again: the label is the whole archive's.
    h.state_mut().set_filter(String::new());
    h.run();
    assert_eq!(extract_text(&h), "Extract a (3 files)");
    h.state_mut().select_folder(None);
    h.run();
    assert_eq!(extract_text(&h), "Extract all 5 files");
}

#[test]
fn extract_takes_only_the_scope_the_button_says() {
    let fx = Fx::new();
    let path = five(&fx);
    let folder: BTreeSet<String> = [
        "meshes\\a\\b\\three.nif",
        "meshes\\a\\one.nif",
        "meshes\\a\\two.nif",
    ]
    .map(String::from)
    .into();
    let picked: BTreeSet<String> = ["meshes\\a\\two.nif", "textures\\t1.dds"]
        .map(String::from)
        .into();
    let shown: BTreeSet<String> = ["textures\\T2.DDS", "textures\\t1.dds"]
        .map(String::from)
        .into();
    for (case, want) in [("folder", folder), ("selected", picked), ("shown", shown)] {
        let dest = fx.dir.path().join(case);
        let mut h = open_done(path.clone());
        h.state_mut().extract_dest = Some(dest.clone());
        match case {
            "folder" => h
                .get_by_role_and_label(Role::Button, "meshes\\a · 3 files")
                .click(),
            "selected" => {
                h.get_by_role_and_label(Role::Button, "textures\\t1.dds")
                    .click();
                h.run();
                h.get_by_role_and_label(Role::Button, "meshes\\a\\two.nif")
                    .click_modifiers(Modifiers::COMMAND);
            }
            _ => h.state_mut().set_filter("textures".into()),
        }
        h.run();
        let label = extract_text(&h);
        h.get_by_role_and_label(Role::Button, &label).click();
        wait(&mut h, "the extract", extracted);
        assert_eq!(files_below(&dest), want, "{label}");
    }
}

#[test]
fn an_empty_archive_has_nothing_to_extract() {
    let fx = Fx::new();
    let mut h = open_done(fx.put("empty.bsa", &build(&[], false, false, 0x1)));
    assert_eq!(h.state().extract_scope(), None);
    assert_eq!(off(&h, "Extract").as_deref(), Some(EMPTY_ARCHIVE));
    h.get_by_label(EMPTY_ARCHIVE);
    h.get_by_role_and_label(Role::Button, "Extract").click();
    h.run_steps(3);
    assert!(matches!(h.state().job, Job::Idle));
    assert!(!fx.dir.path().join("empty extracted").exists());
}

#[test]
fn a_filter_that_shows_nothing_turns_extract_off() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    h.state_mut().set_filter("zzzz".into());
    h.run();
    assert_eq!(extract_text(&h), "Extract");
    assert_eq!(off(&h, "Extract").as_deref(), Some(FILTER_SHOWS_NOTHING));
    h.get_by_label(FILTER_SHOWS_NOTHING);
    // The empty filter shows rows again.
    h.state_mut().set_filter(String::new());
    h.run();
    assert_eq!(off(&h, "Extract all 5 files"), None);
}

#[test]
fn the_extract_button_says_why_it_is_off() {
    let mut h = harness(ArchivesModel::default());
    h.run();
    assert!(
        h.query_all_by_label_contains("Extract").next().is_none(),
        "no Extract button before an archive is open (Note IN14)"
    );
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    assert_eq!(off(&h, "Extract all 5 files"), None);
    // A file dialog is open.
    let (d, gate) = gated_dialogs(h.state(), vec![]);
    let ctx = h.ctx.clone();
    assert!(h.state().pick_extract_folder(&ctx));
    wait_dialog(&d);
    h.run();
    assert_eq!(off(&h, "Extract all 5 files").as_deref(), Some(BUSY_HOVER));
    drop(gate);
    answered(&mut h);
    // A job runs.
    let (release, hold) = channel();
    h.state_mut().hold_after_first_file = Some(hold);
    h.state_mut().extract_dest = Some(fx.dir.path().join("out"));
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(
        &mut h,
        "the first file",
        |m| matches!(&m.job, Job::Extracting { progress, .. } if progress.files_done > 0),
    );
    assert_eq!(
        off(&h, "Extract all 5 files").as_deref(),
        Some("An archive job is running")
    );
    drop(release);
    wait(&mut h, "the extract", extracted);
    // A result shows: it gives the button no reason, and Extract is on.
    assert_eq!(off(&h, "Extract all 5 files"), None);
}

#[test]
fn the_destination_follows_the_archive_until_chosen() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let first = fx.dir.path().join("five extracted");
    assert_eq!(h.state().extract_dest_shown(), Some(first.clone()));
    let name = |p: &std::path::Path| format!("{DEST_NAME}{}", p.display());
    h.get_by_role_and_label(Role::Button, &name(&first));
    let other = fx.put(
        "other.bsa",
        &build(&[rec(b"meshes", b"x.nif", b"x", false)], false, false, 0x1),
    );
    h.state_mut().open(other);
    wait(&mut h, "the other archive", done);
    let second = fx.dir.path().join("other extracted");
    assert_eq!(h.state().extract_dest_shown(), Some(second.clone()));
    h.get_by_role_and_label(Role::Button, &name(&second));
    // A chosen folder stays across archives.
    let chosen = fx.dir.path().join("Chosen folder");
    let d = dialogs(h.state(), vec![Some(chosen.clone())]);
    h.get_by_role_and_label(Role::Button, &name(&second))
        .click();
    wait(&mut h, "the folder", |m| m.extract_dest.is_some());
    assert_eq!(asked(&d), ["Extract to"]);
    assert_eq!(h.state().extract_dest_shown(), Some(chosen.clone()));
    h.state_mut().open(five(&fx));
    wait(&mut h, "five again", done);
    assert_eq!(h.state().extract_dest_shown(), Some(chosen.clone()));
    h.get_by_role_and_label(Role::Button, &name(&chosen));
    // Extract writes there, with no further question.
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    assert_eq!(asked(&d), ["Extract to"], "one dialog: the destination's");
    assert_eq!(files_below(&chosen).len(), 5);
    assert!(!first.exists(), "nothing beside the archive");
}

#[test]
fn a_cancelled_destination_choice_changes_nothing() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let d = dialogs(h.state(), vec![]);
    let beside = fx.dir.path().join("five extracted");
    let name = |p: &std::path::Path| format!("{DEST_NAME}{}", p.display());
    h.get_by_role_and_label(Role::Button, &name(&beside))
        .click();
    h.run_steps(1);
    answered(&mut h);
    assert_eq!(h.state().extract_dest, None);
    assert_eq!(h.state().extract_dest_shown(), Some(beside));
    // With a folder set, a cancelled choice keeps it.
    let kept = fx.dir.path().join("kept");
    h.state_mut().extract_dest = Some(kept.clone());
    h.run();
    h.get_by_role_and_label(Role::Button, &name(&kept)).click();
    h.run_steps(1);
    answered(&mut h);
    assert_eq!(h.state().extract_dest.as_deref(), Some(kept.as_path()));
    assert_eq!(asked(&d).len(), 2);
    assert!(matches!(h.state().job, Job::Idle));
}

#[test]
fn a_different_file_at_the_default_destination_is_listed_not_replaced() {
    let fx = Fx::new();
    let t1 = fx
        .dir
        .path()
        .join("five extracted")
        .join("textures")
        .join("t1.dds");
    std::fs::create_dir_all(t1.parent().unwrap()).unwrap();
    std::fs::write(&t1, noise(300, 99)).unwrap();
    let mut h = open_done(five(&fx));
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    let (r, _) = result_of(h.state());
    assert_eq!((r.written, r.replaced, r.not_written.len()), (4, 0, 1));
    assert_eq!(std::fs::read(&t1).unwrap(), noise(300, 99), "kept");
    h.get_by_label("Not written (1)");
}
/// One frame that types `text` into the focused Filter files box and clicks the button `label`, which the frame draws
/// before the filter applies. `label` must name a button of the frame's old rows.
fn type_and_click(h: &mut H, text: &str, label: &str) {
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    // An AccessKit click: a pointer press elsewhere would take the focus from the box before it reads the text.
    h.input_mut().events.push(egui::Event::Text(text.into()));
    h.get_by_role_and_label(Role::Button, label)
        .click_accesskit();
    h.step();
}

#[test]
fn a_filter_edit_in_the_click_frame_drops_the_click() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    assert_eq!(extract_text(&h), "Extract all 7 files");
    // "d" narrows the 7 rows to the 3 .dds files.
    type_and_click(&mut h, "d", "Extract all 7 files");
    h.run_steps(3);
    assert!(
        matches!(h.state().job, Job::Idle),
        "the click started a job"
    );
    assert!(
        !fx.dir.path().join("clean extracted").exists(),
        "nothing written"
    );
    assert_eq!(extract_text(&h), "Extract 3 shown");
    h.get_by_role_and_label(Role::Button, "Extract 3 shown");
}

#[test]
fn a_row_click_in_the_filter_frame_selects_nothing() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    type_and_click(&mut h, ".dds", "scripts\\a.pex");
    h.run();
    assert!(
        open_of(&h).selected.is_empty(),
        "the hidden row is selected"
    );
    pills(&h, "3 files", "0 selected · 0 B");
    assert_eq!(extract_text(&h), "Extract 3 shown");
    // A separate frame: Extract writes the 3 shown rows, and no a.pex.
    h.get_by_role_and_label(Role::Button, "Extract 3 shown")
        .click();
    wait(&mut h, "the extract", extracted);
    let shown: Vec<usize> = open_of(&h).rows().to_vec();
    let Job::Extracted { request, .. } = &h.state().job else {
        unreachable!("wait saw it end");
    };
    assert_eq!(request.scope, Scope::Items(shown));
    let dest = fx.dir.path().join("clean extracted");
    assert_eq!(request.dest, dest);
    assert_eq!(
        files_below(&dest),
        [
            "textures\\arch\\wall.dds",
            "textures\\arch\\wall_n.dds",
            "textures\\plants\\fern.dds"
        ]
        .map(String::from)
        .into()
    );
}

#[test]
fn open_folder_when_done_is_asked_of_the_shell_once_an_extract_ends() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let dest = fx.dir.path().join("five extracted");
    assert!(!h.state().open_when_done);
    h.get_by_role_and_label(Role::CheckBox, OPEN_WHEN_DONE)
        .click();
    h.run();
    assert!(h.state().open_when_done);
    assert_eq!(h.state().open_folder_request, None, "not before it ends");
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    assert_eq!(
        h.state().open_folder_request.as_deref(),
        Some(dest.as_path())
    );
    // Without the tick, an extract asks nothing.
    h.state_mut().open_folder_request = None;
    h.state_mut().open_when_done = false;
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the second extract", extracted);
    assert_eq!(h.state().open_folder_request, None);
}

/// `five` extracted with `textures\t1.dds` already in `dest`, holding other bytes of the same length: the page shows
/// one `Exists` row.
fn one_listed(fx: &Fx, dest: &std::path::Path) -> (H, PathBuf) {
    one_listed_from(fx, dest, "")
}

/// [`one_listed`], the extract started from the files `filter` shows (all of them when it is empty).
fn one_listed_from(fx: &Fx, dest: &std::path::Path, filter: &str) -> (H, PathBuf) {
    let t1 = dest.join("textures").join("t1.dds");
    std::fs::create_dir_all(t1.parent().unwrap()).unwrap();
    std::fs::write(&t1, noise(300, 99)).unwrap();
    let mut h = open_done(five(fx));
    h.state_mut().extract_dest = Some(dest.to_path_buf());
    h.state_mut().set_filter(filter.into());
    h.run();
    let label = extract_text(&h);
    assert_eq!(
        label.starts_with("Extract all"),
        filter.is_empty(),
        "{label}"
    );
    h.get_by_role_and_label(Role::Button, &label).click();
    wait(&mut h, "the extract", extracted);
    (h, t1)
}

fn replaced_one(m: &ArchivesModel) -> bool {
    matches!(&m.job, Job::Extracted { result: Ok(r), .. } if r.replaced == 1)
}

#[test]
fn a_different_file_is_listed_then_overwritten_by_a_click() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let (mut h, t1) = one_listed(&fx, &dest);
    h.get_by_label(&format!(
        "Extracted 4 files (400 B) to {} · 1 not written",
        dest.display()
    ));
    h.get_by_label("Not written (1)");
    h.get_by_label("textures\\t1.dds: a different file is there");
    assert_eq!(std::fs::read(&t1).unwrap(), noise(300, 99), "kept");
    h.get_by_role_and_label(Role::Button, "Overwrite 1 file")
        .click();
    wait(&mut h, "the overwrite", replaced_one);
    h.get_by_role_and_label(Role::Button, "Show details")
        .click();
    h.run();
    h.get_by_label("Replaced 1");
    h.get_by_label(&format!("Extracted 1 file (300 B) to {}", dest.display()));
    assert_eq!(std::fs::read(&t1).unwrap(), compressible(300, 2));
    assert!(h.query_by_label_contains("Not written").is_none());
    assert!(
        h.query_by_label_contains("Overwrite").is_none(),
        "nothing left to offer"
    );
}

#[test]
fn overwrite_acts_on_the_archive_it_listed() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    // The first extract is a filtered one (Scope::Items: t1.dds, which differs, and T2.DDS); its retry reads that result.
    let (mut h, t1) = one_listed_from(&fx, &dest, ".dds");
    assert!(
        dest.join("textures").join("T2.DDS").exists() && !dest.join("meshes").exists(),
        "only the filtered files were written"
    );
    let from_a = format!("From {}", fx.dir.path().join("five.bsa").display());
    let from_lines = |h: &H| {
        h.query_all_by_role(Role::Label)
            .filter_map(|n| n.value())
            .filter(|v| v.starts_with("From "))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        from_lines(&h),
        std::slice::from_ref(&from_a),
        "an offer names its source even when that archive is the one shown"
    );
    let b = fx.put(
        "b.bsa",
        &build(
            &[
                rec(b"textures", b"t1.dds", &noise(300, 50), false),
                rec(b"textures", b"only_b.dds", b"bbb", false),
            ],
            false,
            false,
            0x2,
        ),
    );
    h.state_mut().open(b.clone());
    wait(
        &mut h,
        "archive b",
        |m| matches!(&m.browse, Browse::Open(o) if o.sizes_done && o.archive.path() == b.as_path()),
    );
    // partB-I1: with b shown, the result names a, the archive Overwrite reads.
    assert_eq!(from_lines(&h), [from_a]);
    let t2 = dest.join("textures").join("T2.DDS");
    std::fs::remove_file(&t2).unwrap();
    h.get_by_role_and_label(Role::Button, "Overwrite 1 file")
        .click();
    wait(&mut h, "the overwrite", replaced_one);
    assert_eq!(
        std::fs::read(&t1).unwrap(),
        compressible(300, 2),
        "a's bytes"
    );
    assert!(!t2.exists(), "only the listed row is written again");
    assert!(
        !dest.join("textures").join("only_b.dds").exists(),
        "nothing of b"
    );
}

/// Note FC5 on the three Extract buttons and on Overwrite: Enter or Space on the focused button starts nothing; an
/// AccessKit click acts, and so does a click in a frame that also holds Space or Enter.
#[test]
fn write_buttons_ignore_enter_and_space() {
    let fx = Fx::new();
    let path = five(&fx);
    // Extract writes at once, so Enter or Space on the focused button leaves the folder absent and the job idle; an
    // AccessKit click, and a click in a frame that also holds a key, write.
    let button = "Extract all 5 files";
    let mut h = open_done(path.clone());
    let keyed = fx.dir.path().join("keyed");
    h.state_mut().extract_dest = Some(keyed.clone());
    h.run();
    for key in [Key::Enter, Key::Space] {
        h.get_by_role_and_label(Role::Button, button).focus();
        h.run();
        assert!(h.get_by_role_and_label(Role::Button, button).is_focused());
        h.key_press(key);
        h.run_steps(3);
        assert!(!keyed.exists(), "{key:?} wrote a folder");
        assert!(matches!(h.state().job, Job::Idle), "{key:?} started a job");
        h.get_by_label(CLICK_TO_RUN);
    }
    h.get_by_role_and_label(Role::Button, button)
        .click_accesskit();
    wait(&mut h, "the extract", extracted);
    assert_eq!(files_below(&keyed).len(), 5, "an AccessKit click writes");
    for (case, (key, accesskit)) in [(Key::Space, false), (Key::Enter, false), (Key::Space, true)]
        .into_iter()
        .enumerate()
    {
        let dest = fx.dir.path().join(format!("keyed-click-{case}"));
        let mut h = open_done(path.clone());
        h.state_mut().extract_dest = Some(dest.clone());
        h.run();
        h.get_by_role_and_label(Role::Button, button).focus();
        h.run();
        click_with_key(&mut h, button, key, accesskit);
        wait(&mut h, "the extract", extracted);
        assert_eq!(
            files_below(&dest).len(),
            5,
            "a click with {key:?} (AccessKit {accesskit}) writes"
        );
    } // Overwrite: each case on a fresh result with one listed file.
    for (case, key) in [Key::Enter, Key::Space].into_iter().enumerate() {
        let dest = fx.dir.path().join(format!("keys{case}"));
        let (mut h, t1) = one_listed(&fx, &dest);
        h.get_by_role_and_label(Role::Button, "Overwrite 1 file")
            .focus();
        h.run();
        h.key_press(key);
        h.run();
        assert!(
            !h.state().job_running() && !replaced_one(h.state()),
            "{key:?} on Overwrite"
        );
        assert_eq!(
            std::fs::read(&t1).unwrap(),
            noise(300, 99),
            "{key:?}: nothing written"
        );
    }
    let dest = fx.dir.path().join("accesskit");
    let (mut h, t1) = one_listed(&fx, &dest);
    h.get_by_role_and_label(Role::Button, "Overwrite 1 file")
        .click_accesskit();
    wait(&mut h, "the overwrite", replaced_one);
    assert_eq!(std::fs::read(&t1).unwrap(), compressible(300, 2));
    for (key, accesskit) in [(Key::Space, false), (Key::Enter, true)] {
        let dest = fx.dir.path().join(format!("click-{key:?}-{accesskit}"));
        let (mut h, t1) = one_listed(&fx, &dest);
        h.get_by_role_and_label(Role::Button, "Overwrite 1 file")
            .focus();
        h.run();
        click_with_key(&mut h, "Overwrite 1 file", key, accesskit);
        wait(&mut h, "the overwrite", replaced_one);
        assert_eq!(
            std::fs::read(&t1).unwrap(),
            compressible(300, 2),
            "{key:?} {accesskit}"
        );
    }
    // A finished result with a remembered folder: Extract all writes there at once, so a key alone must not.
    let (old, fresh) = (fx.dir.path().join("old"), fx.dir.path().join("fresh"));
    let mut h = open_done(path);
    h.state_mut().extract_dest = Some(old.clone());
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    h.state_mut().extract_dest = Some(fresh.clone());
    h.run();
    for key in [Key::Enter, Key::Space] {
        h.get_by_role_and_label(Role::Button, "Extract all 5 files")
            .focus();
        h.run();
        assert!(h
            .get_by_role_and_label(Role::Button, "Extract all 5 files")
            .is_focused());
        h.key_press(key);
        h.run_steps(3);
        assert!(
            matches!(&h.state().job, Job::Extracted { request, .. } if request.dest == old),
            "{key:?}: the old result stays"
        );
        assert!(
            !fresh.exists(),
            "{key:?}: nothing written to the new folder"
        );
    }
}

/// 130 small files are batches of 64, 64 and 2. The worker holds after its first count (the first batch is written by
/// then); a Cancel stops it before the second batch. With 64 files the held count is in the last batch, and a Cancel
/// then changes nothing. A third run finds the first 64 files already there byte for byte: the cancelled headline still
/// counts the 64 files done.
#[test]
fn cancel_while_running_reports_what_was_written() {
    let fx = Fx::new();
    for (n, stops, same) in [
        (130usize, true, false),
        (64, false, false),
        (130, true, true),
    ] {
        let names: Vec<String> = (0..n).map(|i| format!("f{i:03}.nif")).collect();
        let data: Vec<Vec<u8>> = (0..n).map(|i| noise(50 + i, i as u64)).collect();
        let recs: Vec<Rec> = names
            .iter()
            .zip(&data)
            .map(|(f, d)| rec(b"m", f.as_bytes(), d, false))
            .collect();
        let mut h = open_done(fx.put(&format!("many{n}.bsa"), &build(&recs, false, false, 0x1)));
        let dest = fx.dir.path().join(format!("out{n}-{same}"));
        if same {
            std::fs::create_dir_all(dest.join("m")).unwrap();
            for i in 0..64 {
                std::fs::write(dest.join("m").join(&names[i]), &data[i]).unwrap();
            }
        }
        let (release, hold) = channel();
        h.state_mut().hold_after_first_file = Some(hold);
        h.state_mut().extract_dest = Some(dest.clone());
        h.run();
        h.get_by_role_and_label(Role::Button, &format!("Extract all {n} files"))
            .click();
        wait(
            &mut h,
            "the first count",
            |m| matches!(&m.job, Job::Extracting { progress, .. } if progress.files_done > 0),
        );
        assert!(h.state().busy());
        h.get_by_label_contains(&format!("Extracting 1/{n}"));
        h.get_by_role_and_label(Role::Button, "Cancel").click();
        h.run();
        assert!(h.state().job_stopping());
        assert_eq!(off(&h, "Cancel").as_deref(), Some(STOPPING_HOVER));
        release.send(()).unwrap();
        wait(&mut h, "the end", extracted);
        let (r, cancelled) = result_of(h.state());
        assert_eq!(
            (r.written, r.unchanged, cancelled),
            (if same { 0 } else { 64 }, if same { 64 } else { 0 }, stops),
            "{n} files, identical {same}"
        );
        assert_eq!(
            h.query_by_label_contains("Cancelled after 64 files")
                .is_some(),
            stops,
            "{n} files"
        );
        assert_eq!(
            h.query_by_label_contains("Extracted 64 files (").is_some(),
            !stops,
            "{n} files"
        );
        let want = if stops { Mark::Failed } else { Mark::Done };
        assert_eq!(h.state().result_headline().map(|(m, _)| m), Some(want));
        assert_eq!(files_below(&dest).len(), 64, "{n} files");
        assert!(!h.state().busy());
    }
}

#[test]
fn a_worker_that_ends_without_its_result() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    h.state_mut().drop_result = true;
    h.state_mut().extract_dest = Some(fx.dir.path().join("out"));
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the end", extracted);
    match &h.state().job {
        Job::Extracted {
            result: Err(e),
            cancelled: false,
            ..
        } => assert_eq!(e, JOB_STOPPED),
        _ => panic!("the stopped worker left no failure"),
    }
    assert!(JOB_STOPPED.contains("the extract stopped"));
    h.get_by_label(JOB_STOPPED);
    assert!(!h.state().busy());
    assert!(!h.state().drop_result, "the hook is for one job");
}

#[test]
fn open_folder_asks_the_shell() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let mut h = open_done(five(&fx));
    h.state_mut().extract_dest = Some(dest.clone());
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    assert_eq!(h.state().open_folder_request, None);
    h.get_by_role_and_label(Role::Button, "Open folder").click();
    h.run();
    assert_eq!(
        h.state().open_folder_request.as_deref(),
        Some(dest.as_path())
    );
}

/// A result whose destination is not a folder has no Open folder: the shell would launch a file (Note IY4).
#[test]
fn open_folder_is_not_offered_when_the_destination_is_not_a_folder() {
    let fx = Fx::new();
    // An extract into a path that is a file fails.
    let file = fx.put("not a folder", b"x");
    let mut h = open_done(five(&fx));
    h.state_mut().set_tab(PageTab::Browse);
    h.state_mut().extract_dest = Some(file.clone());
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    assert!(matches!(
        h.state().job,
        Job::Extracted { result: Err(_), .. }
    ));
    assert_eq!(
        h.state().result_headline().map(|(m, _)| m),
        Some(Mark::Failed)
    );
    assert!(h
        .query_by_role_and_label(Role::Button, "Open folder")
        .is_none());
    // A create with nothing to pack into a destination that does not exist.
    let bare = fx.dir.path().join("Bare");
    std::fs::create_dir_all(&bare).unwrap();
    std::fs::write(bare.join("readme.txt"), b"r").unwrap();
    let (mut h, _) = create_tab(&fx, &bare);
    let fresh = fx.dir.path().join("fresh");
    h.state_mut().create.dest = Some(fresh.clone());
    h.run();
    run_create(&mut h);
    assert!(matches!(
        create_err(h.state()),
        CreateFailure::NothingToPack { .. }
    ));
    assert!(!fresh.exists());
    assert!(h
        .query_by_role_and_label(Role::Button, "Open folder")
        .is_none());
}

/// A request for a path that stopped being a folder opens nothing and says why, by the button and by the tick.
#[test]
fn an_open_folder_request_for_a_file_opens_nothing_and_says_why() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let mut h = app_on(&fx.dir.path().join("gui.toml"));
    h.state_mut().shell_log = Some(vec![]);
    h.state_mut().archives.set_tab(PageTab::Browse);
    open_in(&mut h, &five(&fx));
    h.state_mut().archives.extract_dest = Some(dest.clone());
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    // The destination becomes a file after the result landed.
    std::fs::remove_dir_all(&dest).unwrap();
    std::fs::write(&dest, b"x").unwrap();
    h.get_by_role_and_label(Role::Button, "Open folder").click();
    h.run_steps(2);
    let why = format!(
        "{} is not a folder any more, so it was not opened.",
        dest.display()
    );
    let warned = |h: &Ha| {
        h.state()
            .model
            .messages
            .entries()
            .filter(|e| e.severity == sdc_gui::model::messages::Severity::Warning && e.text == why)
            .count()
    };
    assert_eq!(h.state().shell_log, Some(vec![]), "nothing opened");
    assert_eq!(warned(&h), 1);
    // "Open folder when done" asks through the same request.
    h.state_mut().archives.open_when_done = true;
    h.state_mut().archives.open_folder_request = Some(dest.clone());
    h.run_steps(2);
    assert_eq!(h.state().shell_log, Some(vec![]), "nothing opened");
    assert_eq!(warned(&h), 2);
    // bug-182: with no thread to look with, it says so and a close waits for nothing.
    h.state_mut().archives.fail_look_in = Some(0);
    h.state_mut().archives.open_folder_request = Some(dest.clone());
    h.run_steps(2);
    let why = format!(
        "could not start a thread to check {}, so it was not opened",
        dest.display()
    );
    let said = h.state().model.messages.entries();
    assert_eq!(said.filter(|e| e.text == why).count(), 1);
    assert!(!h.state().archives.open_folder_pending());
}

/// The pA-I1 shape: a file `m\a` and a file `m\a\x.nif`, with `m\a` a folder at the destination. The name-only preview
/// refuses `x.nif`; the run writes it and refuses `m\a`. The page shows the run's report.
#[test]
fn the_outcome_is_the_runs_report() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    std::fs::create_dir_all(dest.join("m").join("a")).unwrap();
    let p = fx.put(
        "t.bsa",
        &build(
            &[
                rec(b"m", b"a", b"file a", false),
                rec(b"m\\a", b"x.nif", b"xx", false),
            ],
            false,
            false,
            0x1,
        ),
    );
    let mut h = open_done(p);
    h.state_mut().extract_dest = Some(dest.clone());
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 2 files")
        .click();
    wait(&mut h, "the extract", extracted);
    h.get_by_label(&format!(
        "Extracted 1 file (2 B) to {} · 1 not written",
        dest.display()
    ));
    h.get_by_role_and_label(Role::Button, "Show 1 file").click();
    h.run();
    h.get_by_label("Not written (1)");
    let a = dest.join("m").join("a");
    h.get_by_label(&format!("m\\a: {} is a link or a folder", a.display()));
    assert_eq!(std::fs::read(a.join("x.nif")).unwrap(), b"xx");
}

#[test]
fn the_close_question_is_drawn_on_the_page() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let (release, hold) = channel();
    h.state_mut().hold_after_first_file = Some(hold);
    h.state_mut().extract_dest = Some(fx.dir.path().join("out"));
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the first file", |m| m.job_running());
    assert!(h.state_mut().blocks_close());
    h.run();
    h.get_by_label(CLOSE_QUESTION);
    h.get_by_role_and_label(Role::Button, "Keep going").click();
    h.run();
    assert!(h.query_by_label(CLOSE_QUESTION).is_none());
    assert!(h.state().job_running() && !h.state().job_stopping());
    drop(release);
    wait(&mut h, "the extract", extracted);
}

/// tB3-m1: a close asked again once the job is stopping takes the question down, so no Keep going is left to drop the
/// held close; the window closes when the job has ended.
#[test]
fn a_close_while_stopping_takes_the_question_down() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let (release, hold) = channel();
    h.state_mut().hold_after_first_file = Some(hold);
    h.state_mut().extract_dest = Some(fx.dir.path().join("out"));
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the first file", |m| m.job_running());
    assert!(h.state_mut().blocks_close());
    assert!(h.state().close_question, "premise: the first close asks");
    h.state_mut().cancel_job();
    assert!(h.state().job_stopping());
    assert!(
        h.state_mut().blocks_close(),
        "a stopping job still holds the close"
    );
    assert!(
        !h.state().close_question,
        "once the job is stopping, a close asks nothing"
    );
    h.run();
    assert!(h.query_by_label(CLOSE_QUESTION).is_none());
    drop(release);
    wait(&mut h, "the extract", extracted);
    assert!(
        h.state_mut().take_close_ready(),
        "the held close goes ahead"
    );
}

/// tB2-I2: a folder stored with `/` is labelled by its last part, as one stored with `\` is; its path stays as stored.
#[test]
fn a_folder_stored_with_a_slash_is_labelled_by_its_last_part() {
    let fx = Fx::new();
    let p = fx.put(
        "slash.bsa",
        &build(
            &[rec(b"meshes/a", b"x.nif", b"x", false)],
            false,
            false,
            0x1,
        ),
    );
    let h = open_done(p);
    let tree: Vec<(&str, &str, usize)> = open_of(&h)
        .tree
        .iter()
        .map(|r| (r.path.as_str(), r.label.as_str(), r.depth))
        .collect();
    assert_eq!(tree, [("meshes", "meshes", 0), ("meshes/a", "a", 1)]);
}

// ---- The Create tab (Task C6) ----

use bsa_fixture::mod_folder;
use sdc_gui::app::SdcApp;
use sdc_gui::model::archives::{
    max_size_from_gb, CreateFailure, LeafKind, BEING_CREATED, CREATE_STOPPED, EXCEPTED, KEPT_BOTH,
    KEPT_DEST, KEPT_NAME, NOT_A_FILE_PICK, NO_DEST, NO_INPUT, OUTSIDE_INPUT, OVERWRITE_FIRST,
    SIZE_EMPTY, SIZE_FORMAT, SIZE_NOT_POSITIVE, SIZE_OVER,
};
use sdc_gui::settings::{ArchivesSettings, GuiSettings};
use sdc_gui::ui::archives::{
    CREATE_BUTTON, CREATE_STOPPING_HOVER, EXCEPT_NAME, EXCLUDE_FILE, EXCLUDE_NAME, NOT_CHOSEN,
    STORED_LINE,
};
use std::path::Path;
use vfs::archive::{CreateReport, Mode};
use vfs::pack::LooseReason;

/// `<fx>\MyMod`, written by `mod_folder`: seven files in sub-folders (three LZ4, four stored by rule) and `readme.txt`
/// at the root.
fn my_mod(fx: &Fx) -> PathBuf {
    let p = fx.dir.path().join("MyMod");
    mod_folder(&p);
    p
}

/// The Create tab with `input` chosen and `<fx>\out` (made, so it can be resolved) as the destination.
fn create_tab(fx: &Fx, input: &Path) -> (H, PathBuf) {
    let dest = fx.dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let mut h = harness(ArchivesModel::default());
    let m = h.state_mut();
    m.set_tab(PageTab::Create);
    m.set_create_input(input.to_path_buf());
    m.create.dest = Some(dest.clone());
    h.run();
    wait(&mut h, "the count", count_done);
    (h, dest)
}

fn created(m: &ArchivesModel) -> bool {
    matches!(m.job, Job::Created { .. })
}

fn create_ok(m: &ArchivesModel) -> &CreateReport {
    match &m.job {
        Job::Created { result: Ok(r), .. } => r,
        Job::Created { result: Err(e), .. } => panic!("the create failed: {e:?}"),
        _ => panic!("no create result"),
    }
}

fn create_err(m: &ArchivesModel) -> &CreateFailure {
    match &m.job {
        Job::Created { result: Err(e), .. } => e,
        _ => panic!("no create failure"),
    }
}

/// Each archive: its file name, files, LZ4 files and stored files.
fn summary(r: &CreateReport) -> Vec<(String, usize, usize, usize)> {
    r.pack
        .archives
        .iter()
        .map(|a| (a.file_name.clone(), a.files, a.lz4, a.stored))
        .collect()
}

fn mymod_only(files: usize, lz4: usize, stored: usize) -> Vec<(String, usize, usize, usize)> {
    vec![("MyMod.bsa".to_string(), files, lz4, stored)]
}

/// The loose files a report lists as excluded, by path below the input.
fn excluded_rows(r: &CreateReport) -> Vec<String> {
    r.pack
        .loose
        .iter()
        .filter(|l| l.reason == LooseReason::Excluded)
        .map(|l| l.rel.display().to_string())
        .collect()
}

/// No count is running (it is `Ready`, `Failed` or not wanted): a landing count adds sentences that move the Create
/// button, and a click presses where the button was. Not for a held count, which never lands.
fn count_done(m: &ArchivesModel) -> bool {
    !matches!(m.survey_shown(), SurveyShown::Counting(_))
}

/// Clicks Create, then steps until the run's result is on the page.
fn run_create<S: Page>(h: &mut Harness<'static, S>) {
    wait(h, "the count", count_done);
    h.get_by_role_and_label(Role::Button, CREATE_BUTTON).click();
    wait(h, "the create", created);
}

/// Clicks Create with the worker held after its first file; the returned sender lets it go on.
fn held_create<S: Page>(
    h: &mut Harness<'static, S>,
    hold_on: impl FnOnce(&mut S, std::sync::mpsc::Receiver<()>),
) -> Sender<()> {
    let (release, hold) = channel();
    hold_on(h.state_mut(), hold);
    h.get_by_role_and_label(Role::Button, CREATE_BUTTON).click();
    wait(
        h,
        "the first file",
        |m| matches!(&m.job, Job::Creating { progress, .. } if progress.files_done > 0),
    );
    release
}

fn hold_page(m: &mut ArchivesModel, hold: std::sync::mpsc::Receiver<()>) {
    m.hold_after_first_file = Some(hold);
}

/// Replaces the text of the field named `name` with `lines`, an Enter between two lines.
fn retype<S>(h: &mut Harness<'static, S>, role: Role, name: &str, lines: &[&str]) {
    if [SIZE_FIELD, EXCLUDE_NAME, EXCEPT_NAME].contains(&name) {
        ensure_options(h);
    }
    h.get_by_role_and_label(role, name).focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            h.key_press(Key::Enter);
        }
        if !line.is_empty() {
            h.get_by_role_and_label(role, name).type_text(line);
        }
    }
    h.run_steps(3);
}

/// A path row's label, named `<field>: <whole path>` over its shortened text (kittest's label queries read a Label's
/// text, so this compares the AccessKit names itself).
fn path_label<S>(h: &Harness<'static, S>, name: &str) {
    let found = h
        .query_all_by_role(Role::Label)
        .any(|n| n.accesskit_node().label().as_deref() == Some(name));
    assert!(found, "no label named {name:?}");
}

fn disabled<S>(h: &Harness<'static, S>, role: Role, name: &str) -> bool {
    h.get_by_role_and_label(role, name)
        .accesskit_node()
        .is_disabled()
}

// Guard (Archives redesign): sound, scripts and interface files are never compressed; only `meshes\` and
// `textures\` entries are LZ4. The summary count and the reopened archive's per-entry flags both pin it.
#[test]
fn create_writes_the_archive_and_shows_the_summary() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let dest = fx.dir.path().join("Packed here");
    let mut h = harness(ArchivesModel::default());
    h.state_mut().set_tab(PageTab::Create);
    h.run();
    let d = dialogs(h.state(), vec![Some(input.clone()), Some(dest.clone())]);
    h.get_by_role_and_label(Role::Button, "Choose the folder to pack")
        .click();
    answered(&mut h);
    h.get_by_role_and_label(Role::Button, "Choose where the archives go")
        .click();
    answered(&mut h);
    assert_eq!(asked(&d), ["Folder to pack", "Put the archives in"]);
    let start = Instant::now();
    run_create(&mut h);
    assert!(start.elapsed() < Duration::from_secs(30), "within 30 s");
    let written = vfs::archive::Archive::open(&dest.join("MyMod.bsa")).unwrap();
    let mut seen_stored = BTreeSet::new();
    for (i, item) in written.items().iter().enumerate() {
        let name = written.stored_name(i);
        let lz4 = name.starts_with(r"meshes\") || name.starts_with(r"textures\");
        assert_eq!(item.compressed, lz4, "{name}");
        if !lz4 {
            seen_stored.insert(name.split('\\').next().unwrap().to_owned());
        }
    }
    for dir in ["sound", "scripts", "interface"] {
        assert!(seen_stored.contains(dir), "no {dir} entry: {seen_stored:?}");
    }
    assert_eq!(summary(create_ok(h.state())), mymod_only(7, 3, 4));
    let line = h.get_by_label_contains("MyMod.bsa  ").value().unwrap();
    assert!(
        line.contains("  7 files (3 LZ4, 4 not compressed) · flags "),
        "{line}"
    );
    h.get_by_label("readme.txt (not in a folder)");
    h.get_by_role_and_label(Role::Button, "Open MyMod.bsa")
        .click();
    wait(&mut h, "the created archive", done);
    assert_eq!(h.state().tab, PageTab::Browse);
    assert_eq!(open_of(&h).archive.path(), dest.join("MyMod.bsa"));
    let facts = h.get_by_label_contains("7 files · ").value().unwrap();
    assert!(facts.ends_with(" · LZ4"), "{facts}");
    // The Browse row keeps the result's way back and still carries the facts line's hovers.
    let (facts_rect, details_rect) = (
        h.get_by_label_contains("7 files · ").rect(),
        h.get_by_label("Details").rect(),
    );
    h.get_by_role_and_label(Role::Button, "Show the result");
    let path = dest.join("MyMod.bsa").to_string_lossy().into_owned();
    let before = h.query_all_by_label(&path).count();
    assert!(
        hover_count(&mut h, facts_rect.center(), &path) > before,
        "hovering the facts line shows the path"
    );
    let flags = open_of(&h).details().to_owned();
    assert!(
        hover_count(&mut h, details_rect.center(), &flags) > 0,
        "hovering Details shows the flags"
    );
}

#[test]
fn choosing_the_folder_fills_name_and_destination() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let second = fx.dir.path().join("Second");
    std::fs::create_dir_all(&second).unwrap();
    let mut h = harness(ArchivesModel::default());
    h.state_mut().set_tab(PageTab::Create);
    h.run();
    path_label(&h, &format!("Folder: {NOT_CHOSEN}"));
    path_label(&h, &format!("Destination: {NOT_CHOSEN}"));
    dialogs(h.state(), vec![Some(input.clone()), Some(second.clone())]);
    h.get_by_role_and_label(Role::Button, "Choose the folder to pack")
        .click();
    answered(&mut h);
    h.run();
    let packed = fx.dir.path().join("MyMod packed");
    let c = &h.state().create;
    assert_eq!(
        (c.input.as_deref(), c.name.as_str(), c.dest.as_deref()),
        (Some(input.as_path()), "MyMod", Some(packed.as_path()))
    );
    path_label(&h, &format!("Folder: {}", input.display()));
    path_label(&h, &format!("Destination: {}", packed.display()));
    // A name typed by hand stays when another folder is chosen; the destination still follows.
    retype(&mut h, Role::TextInput, "Name", &["Renamed"]);
    h.get_by_role_and_label(Role::Button, "Choose the folder to pack")
        .click();
    answered(&mut h);
    h.run();
    let second_packed = fx.dir.path().join("Second packed");
    let c = &h.state().create;
    assert_eq!(
        (c.input.as_deref(), c.name.as_str(), c.dest.as_deref()),
        (
            Some(second.as_path()),
            "Renamed",
            Some(second_packed.as_path())
        )
    );
    assert_eq!(h.state().kept_note(c), Some(KEPT_NAME));
    h.get_by_label(KEPT_NAME);
}

fn pick_folder(h: &mut H, folder: &Path) {
    dialogs(h.state(), vec![Some(folder.to_path_buf())]);
    h.get_by_role_and_label(Role::Button, "Choose the folder to pack")
        .click();
    answered(h);
    h.run();
}

fn pick_dest(h: &mut H, dest: &Path) {
    dialogs(h.state(), vec![Some(dest.to_path_buf())]);
    h.get_by_role_and_label(Role::Button, "Choose where the archives go")
        .click();
    answered(h);
    h.run();
}

fn two_folders(fx: &Fx) -> (PathBuf, PathBuf) {
    let second = fx.dir.path().join("Second");
    std::fs::create_dir_all(&second).unwrap();
    (my_mod(fx), second)
}

#[test]
fn a_chosen_destination_stays_for_a_second_folder() {
    let fx = Fx::new();
    let (input, second) = two_folders(&fx);
    let chosen = fx.dir.path().join("X");
    let mut h = harness(ArchivesModel::default());
    h.state_mut().set_tab(PageTab::Create);
    h.run();
    pick_folder(&mut h, &input);
    pick_dest(&mut h, &chosen);
    pick_folder(&mut h, &second);
    let c = &h.state().create;
    assert_eq!(
        (c.name.as_str(), c.dest.as_deref()),
        ("Second", Some(chosen.as_path()))
    );
    assert_eq!(h.state().kept_note(c), Some(KEPT_DEST));
    h.get_by_label(KEPT_DEST);
}

#[test]
fn a_hand_set_name_and_destination_both_stay() {
    let fx = Fx::new();
    let (input, second) = two_folders(&fx);
    let chosen = fx.dir.path().join("X");
    let mut h = harness(ArchivesModel::default());
    h.state_mut().set_tab(PageTab::Create);
    h.run();
    pick_folder(&mut h, &input);
    retype(&mut h, Role::TextInput, "Name", &["Renamed"]);
    pick_dest(&mut h, &chosen);
    pick_folder(&mut h, &second);
    let c = &h.state().create;
    assert_eq!(
        (c.name.as_str(), c.dest.as_deref()),
        ("Renamed", Some(chosen.as_path()))
    );
    assert_eq!(h.state().kept_note(c), Some(KEPT_BOTH));
    h.get_by_label(KEPT_BOTH);
}

#[test]
fn a_destination_equal_to_the_filled_one_follows() {
    let fx = Fx::new();
    let (input, second) = two_folders(&fx);
    let mut h = harness(ArchivesModel::default());
    h.state_mut().set_tab(PageTab::Create);
    h.run();
    pick_folder(&mut h, &input);
    pick_dest(&mut h, &fx.dir.path().join("MyMod packed"));
    pick_folder(&mut h, &second);
    let c = &h.state().create;
    let want = fx.dir.path().join("Second packed");
    assert_eq!(
        (c.name.as_str(), c.dest.as_deref()),
        ("Second", Some(want.as_path()))
    );
    assert_eq!(h.state().kept_note(c), None);
}

#[test]
fn the_kept_note_goes_when_the_field_changes() {
    let fx = Fx::new();
    let (input, second) = two_folders(&fx);
    let mut h = harness(ArchivesModel::default());
    h.state_mut().set_tab(PageTab::Create);
    h.run();
    pick_folder(&mut h, &input);
    retype(&mut h, Role::TextInput, "Name", &["Renamed"]);
    pick_folder(&mut h, &second);
    assert_eq!(h.state().kept_note(&h.state().create), Some(KEPT_NAME));
    retype(&mut h, Role::TextInput, "Name", &["Other"]);
    assert_eq!(h.state().kept_note(&h.state().create), None);
    assert!(h.query_by_label(KEPT_NAME).is_none());
}

#[test]
#[cfg(windows)]
fn a_junction_then_its_real_path_then_another_folder_follows() {
    let fx = Fx::new();
    let (input, second) = two_folders(&fx);
    let alias = fx.dir.path().join("Alias");
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&alias)
        .arg(&input)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let mut m = ArchivesModel::default();
    m.set_tab(PageTab::Create);
    m.set_create_input(alias.clone());
    let alias_packed = fx.dir.path().join("Alias packed");
    assert_eq!(
        (m.create.name.as_str(), m.create.dest.as_deref()),
        ("Alias", Some(alias_packed.as_path()))
    );
    m.set_create_input(input.clone());
    assert_eq!(
        (m.create.name.as_str(), m.create.dest.as_deref()),
        ("Alias", Some(alias_packed.as_path()))
    );
    assert_eq!(m.create.input.as_deref(), Some(input.as_path()));
    m.set_create_input(second.clone());
    let second_packed = fx.dir.path().join("Second packed");
    assert_eq!(
        (m.create.name.as_str(), m.create.dest.as_deref()),
        ("Second", Some(second_packed.as_path()))
    );
    assert_eq!(m.kept_note(&m.create), None);
}

#[test]
fn not_compressed_stores_everything() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    ensure_options(&mut h);
    h.get_by_label(STORED_LINE);
    h.get_by_role_and_label(Role::RadioButton, "Not compressed")
        .click();
    h.run();
    assert_eq!(h.state().create.mode, Mode::Stored);
    assert!(
        h.query_by_label(STORED_LINE).is_none(),
        "the LZ4 line goes with LZ4"
    );
    run_create(&mut h);
    assert_eq!(summary(create_ok(h.state())), mymod_only(7, 0, 7));
    h.get_by_label_contains("7 files (0 LZ4, 7 not compressed)");
}

#[test]
fn create_says_why_it_is_off() {
    let mut h = harness(ArchivesModel::default());
    h.state_mut().set_tab(PageTab::Create);
    h.run();
    assert_eq!(off(&h, CREATE_BUTTON).as_deref(), Some(NO_INPUT));
    let fx = Fx::new();
    let input = my_mod(&fx);
    h.state_mut().set_create_input(input);
    h.state_mut().create.dest = None;
    h.run();
    assert_eq!(off(&h, CREATE_BUTTON).as_deref(), Some(NO_DEST));
    h.state_mut().create.dest = Some(fx.dir.path().join("out"));
    h.run();
    assert_eq!(off(&h, CREATE_BUTTON), None);
    for (text, why) in [
        ("abc", Some(SIZE_FORMAT)),
        ("", Some(SIZE_EMPTY)),
        ("0", Some(SIZE_NOT_POSITIVE)),
        ("-1", Some(SIZE_NOT_POSITIVE)),
        ("2.5", Some(SIZE_OVER)),
        ("2,5", Some(SIZE_OVER)),
        ("1,5", None),
        ("1.5", None),
    ] {
        retype(&mut h, Role::TextInput, SIZE_FIELD, &[text]);
        assert_eq!(off(&h, CREATE_BUTTON).as_deref(), why, "{text}");
        if let Some(why) = why {
            h.get_by_label(why);
        }
    }
    retype(&mut h, Role::TextInput, "Name", &[""]);
    assert_eq!(off(&h, CREATE_BUTTON).as_deref(), Some("the name is empty"));
    retype(&mut h, Role::TextInput, "Name", &["MyMod"]);
    // A file dialog is open.
    let (d, gate) = gated_dialogs(h.state(), vec![]);
    let ctx = h.ctx.clone();
    assert!(h.state_mut().pick_create_dest(&ctx));
    wait_dialog(&d);
    h.run();
    assert_eq!(off(&h, CREATE_BUTTON).as_deref(), Some(BUSY_HOVER));
    drop(gate);
    answered(&mut h);
    assert_eq!(off(&h, CREATE_BUTTON), None);
}

#[test]
fn the_size_field_is_in_gb() {
    const CAP: u64 = 2_115_271_393;
    for (text, bytes) in [
        ("2", CAP),
        ("2.0", CAP),
        (" 2 ", CAP),
        ("1.99", CAP),
        ("1.98", CAP),
        ("1", 1_073_741_824),
        ("0.5", 536_870_912),
        // 1,288,490,188.8 bytes: rounded, not cut.
        ("1.2", 1_288_490_189),
    ] {
        assert_eq!(max_size_from_gb(text), Ok(bytes), "{text:?}");
    }
    // Note IW3: a comma is a decimal point, and a K, M or G after the number is read.
    assert_eq!(max_size_from_gb("1,5"), Ok(1_610_612_736));
    assert_eq!(max_size_from_gb("1900M"), Ok(1_992_294_400));
    for text in ["2.0000001", "2.01", "2.5", "2,5", "3"] {
        assert_eq!(max_size_from_gb(text), Err(SIZE_OVER.into()), "{text:?}");
    }
    // Each reason has its own message. 0.0000000001 GiB is 0.107 bytes, which rounds to 0.
    for (text, why) in [
        ("", SIZE_EMPTY),
        ("   ", SIZE_EMPTY),
        ("0", SIZE_NOT_POSITIVE),
        ("-1", SIZE_NOT_POSITIVE),
        ("0.0000000001", SIZE_NOT_POSITIVE),
        ("abc", SIZE_FORMAT),
        ("1e9", SIZE_FORMAT),
        ("NaN", SIZE_FORMAT),
        ("inf", SIZE_FORMAT),
    ] {
        assert_eq!(max_size_from_gb(text), Err(why.into()), "{text:?}");
    }
}

#[test]
fn the_size_reaches_the_create_options() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, dest) = create_tab(&fx, &input);
    retype(&mut h, Role::TextInput, SIZE_FIELD, &["1.2"]);
    let release = held_create(&mut h, hold_page);
    match &h.state().job {
        Job::Creating { options, .. } => {
            assert_eq!(options.max_size, 1_288_490_189);
            assert_eq!(
                (options.input.as_path(), options.dest.as_path()),
                (input.as_path(), dest.as_path())
            );
            assert_eq!((options.name.as_str(), options.mode), ("MyMod", Mode::Lz4));
        }
        _ => panic!("the create is not running"),
    }
    drop(release);
    wait(&mut h, "the create", created);
}

/// Note FC5 on Create: Enter or Space on the focused button starts nothing; an AccessKit click starts it, and so does
/// a click in a frame that also holds Space or Enter.
#[test]
fn create_ignores_enter_and_space() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, dest) = create_tab(&fx, &input);
    for key in [Key::Enter, Key::Space] {
        h.get_by_role_and_label(Role::Button, CREATE_BUTTON).focus();
        h.run();
        assert!(h
            .get_by_role_and_label(Role::Button, CREATE_BUTTON)
            .is_focused());
        h.key_press(key);
        h.run();
        assert!(
            matches!(h.state().job, Job::Idle),
            "{key:?} started a create"
        );
        h.get_by_label(CLICK_TO_RUN);
        assert!(
            files_below(&dest).is_empty(),
            "{key:?} wrote into the output folder"
        );
    }
    h.get_by_role_and_label(Role::Button, CREATE_BUTTON)
        .click_accesskit();
    wait(&mut h, "the AccessKit create", created);
    for (key, accesskit) in [(Key::Space, false), (Key::Enter, false), (Key::Space, true)] {
        h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
        h.run();
        assert!(matches!(h.state().job, Job::Idle));
        h.state_mut().create.dest = Some(dest.join(format!("{key:?}-{accesskit}")));
        h.get_by_role_and_label(Role::Button, CREATE_BUTTON).focus();
        h.run();
        click_with_key(&mut h, CREATE_BUTTON, key, accesskit);
        assert!(
            h.state().job_running() || created(h.state()),
            "a click with {key:?} (AccessKit {accesskit}) starts"
        );
        wait(&mut h, "the create", created);
    }
}

const REPLACE_ONE: &str = "Replace 1 archive";
const DONT_REPLACE: &str = "Don't replace";
const OLD_ARCHIVE: &[u8] = b"not Tessalith's";

fn with_existing_archive(fx: &Fx) -> (H, PathBuf) {
    let (h, dest) = create_tab(fx, &my_mod(fx));
    let path = dest.join("MyMod.bsa");
    std::fs::write(&path, OLD_ARCHIVE).unwrap();
    (h, path)
}

fn is_asked(m: &ArchivesModel) -> bool {
    matches!(
        m.job,
        Job::Creating {
            question: Some(_),
            ..
        }
    )
}

/// The question is up and its first row is the archive `name`.
fn asked_about(m: &ArchivesModel, name: &str) -> bool {
    matches!(&m.job, Job::Creating { question: Some(q), .. } if q.files.first().is_some_and(|f| f.name == name))
}

fn start_and_wait_for_question<S: Page>(h: &mut Harness<'static, S>) {
    wait(h, "the count", count_done);
    h.get_by_role_and_label(Role::Button, CREATE_BUTTON).click();
    wait(h, "a replacement question or result", |m| {
        is_asked(m) || created(m)
    });
    assert!(
        is_asked(h.state().page()),
        "Create must ask before replacing"
    );
}

#[test]
fn existing_archives_ask_before_replacing() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    assert!(h.state().job_running());
    assert!(!h.state().busy(), "waiting for an answer needs no frames");
    assert_question_row(&h, &path, "Tessalith did not write it");
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
    h.get_by_role_and_label(Role::Button, REPLACE_ONE).click();
    wait(&mut h, "the replacement", created);
    assert_eq!(create_ok(h.state()).replaced, ["MyMod.bsa"]);
    h.get_by_label("Replaced: MyMod.bsa");
    assert!(vfs::archive::Archive::open(&path).is_ok());
}

/// IL9 and rec 8: the question is headed by the folder, and each row says what happens to its archive and why it is
/// in the batch. A Create's two archives are rewritten: the main one is replaced, the numbered one may also go.
#[test]
fn the_question_names_the_folder_and_each_fate() {
    let fx = Fx::new();
    let input = fx.dir.path().join("MyMod");
    std::fs::create_dir_all(input.join("meshes")).unwrap();
    std::fs::write(input.join("meshes/a.nif"), noise(6000, 23)).unwrap();
    std::fs::write(input.join("meshes/b.nif"), noise(6000, 29)).unwrap();
    let (mut h, dest) = create_tab(&fx, &input);
    retype(&mut h, Role::TextInput, SIZE_FIELD, &["0.00001"]);
    run_create(&mut h);
    let (main, second) = (dest.join("MyMod.bsa"), dest.join("MyMod1.bsa"));
    assert!(main.is_file() && second.is_file(), "premise: two archives");
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run();
    let main_bytes = std::fs::read(&main).unwrap();
    std::fs::write(&second, OLD_ARCHIVE).unwrap();
    start_and_wait_for_question(&mut h);
    h.get_by_label(&format!("{} already holds 2 archives", dest.display()));
    h.get_by_role_and_label(Role::Button, "Replace 2 archives");
    assert_dont_replace_is_the_only_no(&h);
    let warn = h.ctx.global_style().visuals.warn_fg_color;

    let (row, galley) = question_row(&h, "MyMod.bsa");
    assert!(row.contains("will be replaced"), "{row:?}");
    assert!(!row.contains("or removed"), "{row:?}");
    assert!(row.contains("Tessalith wrote it"), "{row:?}");
    assert_ne!(part_color(&galley, "Tessalith wrote it"), warn);

    let (row, galley) = question_row(&h, "MyMod1.bsa");
    assert!(row.contains("will be replaced or removed"), "{row:?}");
    assert!(row.contains("changed since Tessalith wrote it"), "{row:?}");
    assert_eq!(part_color(&galley, "changed since"), warn);
    assert_eq!(std::fs::read(&main).unwrap(), main_bytes);
    assert_eq!(std::fs::read(&second).unwrap(), OLD_ARCHIVE);
}

/// A foreign archive's reason is the foreign mark too.
#[test]
fn a_foreign_archive_is_marked_in_the_warning_colour() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    let warn = h.ctx.global_style().visuals.warn_fg_color;
    let (_, galley) = question_row(&h, "MyMod.bsa");
    assert_eq!(part_color(&galley, "Tessalith did not write it"), warn);
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
}

#[test]
fn replace_one_archive_reads_singular() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    let dest = path.parent().unwrap().display().to_string();
    h.get_by_label(&format!("{dest} already holds 1 archive"));
    h.get_by_role_and_label(Role::Button, "Replace 1 archive");
    assert!(h
        .query_by_role_and_label(Role::Button, "Replace 1 archives")
        .is_none());
}

#[test]
fn dont_replace_is_the_only_no() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    assert_dont_replace_is_the_only_no(&h);
    h.get_by_role_and_label(Role::Button, DONT_REPLACE).click();
    wait(&mut h, "the decline", created);
    assert!(
        matches!(create_err(h.state()), CreateFailure::Declined(files)
        if files.len() == 1 && files[0].name == "MyMod.bsa")
    );
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
    let dest = path.parent().unwrap().display().to_string();
    let (mark, text) = h.state().result_headline().expect("a result shows");
    assert_eq!(mark, Mark::Done);
    assert_eq!(
        text,
        format!("Nothing was written. You kept the archives in {dest}.")
    );
}

#[test]
fn escape_answers_dont_replace() {
    for focus_replace in [false, true] {
        let fx = Fx::new();
        let (mut h, path) = with_existing_archive(&fx);
        start_and_wait_for_question(&mut h);
        if focus_replace {
            h.get_by_role_and_label(Role::Button, REPLACE_ONE).focus();
            h.run_steps(2);
        }
        h.key_press(Key::Escape);
        wait(&mut h, "the decline", created);
        assert!(
            matches!(create_err(h.state()), CreateFailure::Declined(_)),
            "Escape with Replace focused: {focus_replace}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
    }
}

#[test]
fn the_question_takes_focus() {
    let fx = Fx::new();
    let (mut h, _path) = with_existing_archive(&fx);
    h.get_by_role_and_label(Role::TextInput, "Name").focus();
    h.run_steps(2);
    start_and_wait_for_question(&mut h);
    h.run_steps(2);
    assert!(
        h.get_by_role_and_label(Role::Button, DONT_REPLACE)
            .is_focused(),
        "Don't replace has no focus"
    );
}

/// The form stays in view under the question, dimmed and off: no pointer or keyboard input reaches it.
#[test]
fn the_form_below_the_question_takes_no_input() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    let draft = (
        h.state().create.input.clone(),
        h.state().create.name.clone(),
    );
    let nodes = [
        (Role::TextInput, "Name"),
        (Role::Button, "Choose the folder to pack"),
        (Role::Button, "Choose where the archives go"),
        (Role::Button, CREATE_BUTTON),
    ];
    for (role, name) in nodes {
        let node = h.get_by_role_and_label(role, name);
        assert!(node.accesskit_node().is_disabled(), "{name} is on");
        node.click();
    }
    h.get_by_role_and_label(Role::TextInput, "Name")
        .type_text("x");
    h.run_steps(2);
    assert!(!h.state().picker.busy(), "a Choose… opened a dialog");
    assert_eq!(
        (
            h.state().create.input.clone(),
            h.state().create.name.clone()
        ),
        draft
    );
    assert!(is_asked(h.state()), "the question was answered or replaced");
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
}

/// T20B-03: Shift+Tab pressed on back-to-back frames still ends on one of the two buttons.
#[test]
fn consecutive_shift_tabs_stay_in_the_question() {
    let fx = Fx::new();
    let (mut h, _path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    h.run_steps(2);
    for repeat in [false, true, true] {
        h.input_mut().events.push(egui::Event::Key {
            key: Key::Tab,
            pressed: true,
            modifiers: Modifiers::SHIFT,
            repeat,
            physical_key: None,
        });
        h.step();
    }
    h.step();
    let on_a_button = [REPLACE_ONE, DONT_REPLACE]
        .into_iter()
        .any(|b| h.get_by_role_and_label(Role::Button, b).is_focused());
    assert!(on_a_button, "the focus left the question");
    assert!(
        h.get_by_role_and_label(Role::Button, REPLACE_ONE)
            .is_focused(),
        "three Shift+Tab from Don't replace end on Replace"
    );
}

/// T20B-R2-01: Tab from Stop and close lands on Keep going, and Enter there keeps going with the question still up.
#[test]
fn tab_from_stop_and_close_reaches_keep_going() {
    let fx = Fx::new();
    let (mut h, _path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    assert!(h.state_mut().blocks_close());
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Stop and close")
        .focus();
    h.run_steps(2);
    assert!(h
        .get_by_role_and_label(Role::Button, "Stop and close")
        .is_focused());
    h.key_press(Key::Tab);
    h.run_steps(3);
    assert!(
        h.get_by_role_and_label(Role::Button, "Keep going")
            .is_focused(),
        "Tab from Stop and close did not reach Keep going"
    );
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(!h.state().close_question, "Enter did not keep going");
    assert!(is_asked(h.state()), "Enter answered the question");
}

/// T20B-R2-02: a question that lands while the close prompt is up leaves the prompt's focus alone.
#[test]
fn a_question_arriving_under_the_close_prompt_leaves_its_focus() {
    let fx = Fx::new();
    let mut h = harness(ArchivesModel::default());
    h.state_mut().set_tab(PageTab::Create);
    h.state_mut()
        .show_question_for_tests(question_options(&fx), question_files(&fx, 1));
    h.run_steps(3);
    assert!(h.state_mut().blocks_close());
    h.run_steps(3);
    assert!(
        h.get_by_role_and_label(Role::Button, "Keep going")
            .is_focused(),
        "premise: the prompt has the focus"
    );
    h.state_mut()
        .show_question_for_tests(question_options(&fx), question_files(&fx, 2));
    h.run_steps(3);
    assert!(
        h.get_by_role_and_label(Role::Button, "Keep going")
            .is_focused(),
        "the new question took the prompt's focus"
    );
}

/// T20B-R2-03: Escape on the focused Create tab is not an answer to the question.
#[test]
fn escape_on_a_page_tab_leaves_the_question() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    h.get_by_role_and_label(Role::Button, "Create tab").focus();
    h.run_steps(2);
    assert!(h
        .get_by_role_and_label(Role::Button, "Create tab")
        .is_focused());
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(is_asked(h.state()), "Escape on the tab declined Create");
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
}

/// T23-03: an Escape on the frame the first question lands is not an answer to a question nobody has seen.
#[test]
fn an_escape_on_the_frame_a_question_lands_leaves_it() {
    let fx = Fx::new();
    let mut h = harness(ArchivesModel::default());
    h.state_mut().set_tab(PageTab::Create);
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Create tab").focus();
    h.run_steps(2);
    h.state_mut()
        .show_question_for_tests(question_options(&fx), question_files(&fx, 1));
    h.input_mut().events.push(egui::Event::Key {
        key: Key::Escape,
        pressed: true,
        modifiers: Modifiers::NONE,
        repeat: false,
        physical_key: None,
    });
    h.step();
    h.run_steps(3);
    assert!(is_asked(h.state()), "the Escape declined a new question");
}

/// T23-05: a fallback font that changes a row's wrapping, with the primary font's metrics the same, re-measures the
/// rows.
#[test]
fn the_question_rows_are_measured_again_when_a_fallback_font_changes() {
    let fx = Fx::new();
    let mut h = harness(ArchivesModel::default());
    // Second in the family: the primary font's metrics stay. U+E618 is a private-use glyph of egui's icon font, so
    // the rows fall back to it on every host.
    let mut defs = h.ctx.fonts(|f| f.definitions().clone());
    let icons = egui::FontData::from_static(epaint_default_fonts::EGUI_ICONS);
    defs.font_data
        .insert("test-fallback".into(), std::sync::Arc::new(icons));
    for family in defs.families.values_mut() {
        family.insert(1.min(family.len()), "test-fallback".into());
    }
    h.ctx.set_fonts(defs);
    h.run_steps(2);
    h.state_mut().set_tab(PageTab::Create);
    let mut files = question_files(&fx, 300);
    for f in &mut files {
        f.also_listed_by = vec![format!("pack-{}.json", "\u{e618}".repeat(200))];
    }
    h.state_mut()
        .show_question_for_tests(question_options(&fx), files);
    h.run_steps(4);
    let between = |h: &H| question_node(h, 200).1.min.y - question_node(h, 100).1.min.y;
    let before = between(&h);
    let mut defs = h.ctx.fonts(|f| f.definitions().clone());
    let data = defs
        .font_data
        .get_mut("test-fallback")
        .expect("added above");
    std::sync::Arc::make_mut(data).tweak.scale = 2.0;
    let probe = |h: &H| {
        h.ctx.fonts_mut(|f| {
            f.layout_no_wrap(
                "\u{e618}\u{e618}\u{e618}".into(),
                egui::FontId::proportional(14.0),
                egui::Color32::WHITE,
            )
            .size()
            .x
        })
    };
    let w0 = probe(&h);
    h.ctx.set_fonts(defs);
    h.run_steps(4);
    assert!(
        probe(&h) > w0,
        "premise: the tweak widens the fallback glyphs"
    );
    assert!(
        between(&h) > before + 100.0,
        "100 rows went from {before} to {} after the fallback font doubled",
        between(&h)
    );
}

/// T20B-R2-05: Shift+Tab from the Create tab, which registers before the panel, ends on the question's Replace and
/// stays there on the pass after (no queued move to the tab before it).
#[test]
fn shift_tab_from_the_page_tab_enters_the_question_and_stays() {
    let fx = Fx::new();
    let (mut h, _path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    h.get_by_role_and_label(Role::Button, "Create tab").focus();
    h.run_steps(2);
    h.input_mut().events.push(egui::Event::Key {
        key: Key::Tab,
        pressed: true,
        modifiers: Modifiers::SHIFT,
        repeat: false,
        physical_key: None,
    });
    h.step();
    h.step();
    h.step();
    assert!(
        h.get_by_role_and_label(Role::Button, REPLACE_ONE)
            .is_focused(),
        "the focus did not stay on Replace"
    );
}

fn question_options(fx: &Fx) -> vfs::archive::CreateOptions {
    vfs::archive::CreateOptions {
        input: fx.dir.path().join("Mod"),
        name: "Mod".into(),
        dest: fx.dir.path().join("Mod packed"),
        max_size: 2_000_000_000,
        mode: vfs::archive::Mode::Lz4,
        loader_plugin: false,
        exclude: Vec::new(),
        exclude_except: Vec::new(),
        exclude_files: Vec::new(),
    }
}

/// `n` archives `Mod0.bsa`.. that a Create would replace.
fn question_files(fx: &Fx, n: usize) -> Vec<vfs::archive::ForeignFile> {
    use vfs::archive::{Fate, ForeignFile, ForeignWhy, Seen};
    (0..n)
        .map(|i| ForeignFile {
            fate: Some(Fate::ReplacedOrRemoved),
            name: format!("Mod{i}.bsa"),
            path: fx.dir.path().join("Mod packed").join(format!("Mod{i}.bsa")),
            seen: Some(Seen {
                len: 4096,
                modified: Some(
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000),
                ),
            }),
            why: ForeignWhy::NotOurs,
            also_listed_by: vec!["pack-other.json".into()],
        })
        .collect()
}

/// The numbers of the question rows that are painted this frame.
fn painted_question_rows(h: &H) -> Vec<usize> {
    h.output()
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.job.text.contains("will be replaced") => t
                .galley
                .job
                .text
                .strip_prefix("Mod")?
                .split_once(".bsa")?
                .0
                .parse()
                .ok(),
            _ => None,
        })
        .collect()
}

/// The id and rect of the one accessibility node that is archive `i`'s row (its painted text runs are other nodes).
fn question_node(h: &H, i: usize) -> (String, egui::Rect) {
    let name = format!("Mod{i}.bsa");
    let rows: Vec<_> = h
        .query_all_by_label_contains(&name)
        .filter(|n| n.accesskit_node().role() == Role::Label)
        .filter(|n| node_text(n).is_some_and(|t| t.starts_with(&name)))
        .map(|n| (format!("{:?}", n.accesskit_node().id()), n.rect()))
        .collect();
    assert_eq!(rows.len(), 1, "one row node for {name}");
    rows.into_iter().next().unwrap()
}

fn question_node_id(h: &H, i: usize) -> String {
    question_node(h, i).0
}

/// T20B-R2-06: every archive of a long question is in the accessibility tree under one id for good, while only the
/// rows near the viewport are painted.
#[test]
fn every_question_row_is_exposed_under_a_stable_id_and_few_are_painted() {
    let fx = Fx::new();
    let mut h = harness(ArchivesModel::default());
    h.state_mut().set_tab(PageTab::Create);
    h.state_mut()
        .show_question_for_tests(question_options(&fx), question_files(&fx, 300));
    h.run_steps(4);
    let painted = painted_question_rows(&h);
    assert!(
        !painted.is_empty() && painted.len() < 100,
        "painted rows: {}",
        painted.len()
    );
    let ids: Vec<_> = (0..300).map(|i| question_node_id(&h, i)).collect();
    assert_eq!(
        ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
        300,
        "two archives share an id"
    );
    h.event(egui::Event::PointerMoved(question_node(&h, 0).1.center()));
    h.run_steps(2);
    for _ in 0..4 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -300.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        });
        h.run_steps(2);
    }
    let after = painted_question_rows(&h);
    assert!(
        !after.is_empty() && after.iter().all(|i| !painted.contains(i)),
        "the wheel did not move the list: {painted:?} then {after:?}"
    );
    let again: Vec<_> = (0..300).map(|i| question_node_id(&h, i)).collect();
    assert_eq!(ids, again, "a row changed its id as the list scrolled");
}

/// T20B-R2-07: the row tops are measured again when the row gap changes.
#[test]
fn the_question_rows_are_measured_again_when_the_row_gap_changes() {
    let fx = Fx::new();
    let mut h = harness(ArchivesModel::default());
    h.state_mut().set_tab(PageTab::Create);
    h.state_mut()
        .show_question_for_tests(question_options(&fx), question_files(&fx, 300));
    h.run_steps(4);
    let between = |h: &H| question_node(h, 200).1.min.y - question_node(h, 100).1.min.y;
    let before = between(&h);
    h.ctx.all_styles_mut(|s| s.spacing.item_spacing.y += 6.0);
    h.run_steps(4);
    let grown = between(&h) - before;
    assert!(
        (grown - 600.0).abs() < 1.0,
        "100 rows grew by {grown}, not by 100 gaps of 6"
    );
}

/// T20B-04: the wheel over the dimmed form moves nothing, and the wide window's second column is off too.
#[test]
fn the_dimmed_form_does_not_scroll_and_the_wide_column_is_off() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let dest = fx.dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("MyMod.bsa"), OLD_ARCHIVE).unwrap();
    let mut h = harness_sized(ArchivesModel::default(), egui::vec2(1400.0, 240.0), None);
    let m = h.state_mut();
    m.set_tab(PageTab::Create);
    m.set_create_input(input);
    m.create.dest = Some(dest);
    h.run();
    wait(&mut h, "the count", count_done);
    let wheel = |h: &mut H, dy: f32| {
        h.event(egui::Event::PointerMoved(egui::pos2(200.0, 200.0)));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dy),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        });
        h.run_steps(6);
    };
    let top = |h: &H| {
        h.get_by_role_and_label(Role::Button, CREATE_BUTTON)
            .rect()
            .min
            .y
    };
    let before = top(&h);
    let sign = [-200.0, 200.0]
        .into_iter()
        .find(|&dy| {
            wheel(&mut h, dy);
            top(&h) != before
        })
        .expect("premise: the free form scrolls in this window");
    wheel(&mut h, -sign * 2.0);
    h.state_mut().create_request = true;
    wait(&mut h, "the question", is_asked);
    h.run_steps(2);
    let before = top(&h);
    wheel(&mut h, sign);
    assert_eq!(top(&h), before, "the wheel moved the dimmed form");
    assert!(
        h.get_by_label(sdc_gui::ui::archives::WILL_WRITE)
            .accesskit_node()
            .is_disabled(),
        "the wide column is on"
    );
}

/// Tab and Shift+Tab walk Replace and Don't replace and never leave the panel.
#[test]
fn tab_stays_in_the_question() {
    let fx = Fx::new();
    let (mut h, _path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    h.run_steps(2);
    let focused = |h: &H| {
        [REPLACE_ONE, DONT_REPLACE]
            .into_iter()
            .map(|b| h.get_by_role_and_label(Role::Button, b).is_focused())
            .collect::<Vec<_>>()
    };
    assert_eq!(focused(&h), [false, true]);
    for (shift, want) in [
        (false, [true, false]),
        (false, [false, true]),
        (true, [true, false]),
        (true, [false, true]),
    ] {
        let mods = if shift {
            Modifiers::SHIFT
        } else {
            Modifiers::NONE
        };
        h.key_press_modifiers(mods, Key::Tab);
        h.run_steps(2);
        assert_eq!(focused(&h), want, "Tab (shift: {shift})");
    }
}

/// An archive Tessalith itself wrote is also asked about, and the row says so (with its size and date).
#[test]
fn a_recorded_archive_says_tessalith_wrote_it() {
    let fx = Fx::new();
    let (mut h, dest) = create_tab(&fx, &my_mod(&fx));
    run_create(&mut h);
    let path = dest.join("MyMod.bsa");
    assert!(created(h.state()) && path.is_file(), "premise: written");
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run();
    start_and_wait_for_question(&mut h);
    assert_question_row(&h, &path, "Tessalith wrote it");
}

/// The one drawn question row for the archive `name`: its label text and its painted galley. Exactly one widget
/// carries the name, so every fact checked on it belongs to that row.
fn question_row<S>(
    h: &Harness<'static, S>,
    name: &str,
) -> (String, std::sync::Arc<egui::epaint::Galley>) {
    let rows: Vec<String> = h
        .query_all_by_label_contains(name)
        .filter_map(|n| node_text(&n))
        .filter(|text| text.starts_with(name) && text.contains("will be replaced"))
        .collect();
    assert_eq!(rows.len(), 1, "one row names {name:?}: {rows:?}");
    let galley = h
        .output()
        .shapes
        .iter()
        .find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.job.text.starts_with(name) => Some(t.galley.clone()),
            _ => None,
        })
        .expect("the row is painted");
    (rows.into_iter().next().unwrap(), galley)
}

/// The colour of the part of a painted row that reads `part`.
fn part_color(galley: &egui::epaint::Galley, part: &str) -> egui::Color32 {
    let at = galley.job.text.find(part).expect("the part is in the row");
    galley
        .job
        .sections
        .iter()
        .find(|s| s.byte_range.contains(&egui::epaint::text::ByteIndex(at)))
        .expect("a section holds the part")
        .format
        .color
}

/// The one question row names the file, who wrote it, its size and its local date and time. The model's
/// observation is checked against the disk, then every fact is looked for in the one drawn row.
fn assert_question_row<S: Page>(h: &Harness<'static, S>, path: &Path, writer: &str) {
    let meta = std::fs::metadata(path).unwrap();
    let modified = meta.modified().unwrap();
    let Job::Creating {
        question: Some(q), ..
    } = &h.state().page().job
    else {
        panic!("no question");
    };
    assert_eq!(q.files.len(), 1);
    let seen = q.files[0].seen.as_ref().expect("the file was observed");
    assert_eq!((seen.len, seen.modified), (meta.len(), Some(modified)));
    let name = path.file_name().unwrap().to_str().unwrap();
    let (row, _) = question_row(h, name);
    let facts = [
        name.to_owned(),
        writer.to_owned(),
        format!(
            "{} · {}",
            sdc_gui::model::out_size::human(meta.len()),
            sdc_gui::model::archives::local_date_time(modified).unwrap()
        ),
    ];
    for fact in &facts {
        assert!(row.contains(fact), "{fact:?} not in the row {row:?}");
    }
}

/// The question's two buttons are the only way to answer it: no Keep them and no Cancel.
fn assert_dont_replace_is_the_only_no<S>(h: &Harness<'static, S>) {
    h.get_by_role_and_label(Role::Button, DONT_REPLACE);
    for gone in ["Keep them", "Cancel"] {
        assert!(
            h.query_by_role_and_label(Role::Button, gone).is_none(),
            "{gone} is drawn beside the question"
        );
    }
}

#[test]
fn the_replace_question_shows_a_pre_epoch_file_time() {
    use std::time::UNIX_EPOCH;

    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    let modified = UNIX_EPOCH - Duration::from_secs(60);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(
        std::fs::metadata(path).unwrap().modified().unwrap(),
        modified
    );
    let expected = local_new_years_eve_1969();
    start_and_wait_for_question(&mut h);
    let (row, _) = question_row(&h, "MyMod.bsa");
    assert!(
        row.contains(&expected),
        "expected local time {expected} in {row:?}"
    );
    h.get_by_label_contains(&expected);
    h.get_by_role_and_label(Role::Button, REPLACE_ONE).click();
    wait(&mut h, "the replacement", created);
    assert_eq!(create_ok(h.state()).replaced, ["MyMod.bsa"]);
}

#[cfg(windows)]
fn local_new_years_eve_1969() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

    let utc = SYSTEMTIME {
        wYear: 1969,
        wMonth: 12,
        wDay: 31,
        wHour: 23,
        wMinute: 59,
        ..SYSTEMTIME::default()
    };
    let mut local = SYSTEMTIME::default();
    // SAFETY: both structs are valid for the call and null selects the machine's time zone.
    let converted = unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) };
    assert_ne!(converted, 0);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
    )
}

#[cfg(not(windows))]
fn local_new_years_eve_1969() -> String {
    "1969-12-31 23:59".into()
}

#[test]
fn the_peer_claimed_second_batch_needs_its_own_answer() {
    let fx = Fx::new();
    let input = fx.dir.path().join("MyMod");
    std::fs::create_dir_all(input.join("meshes")).unwrap();
    std::fs::write(input.join("meshes/a.nif"), noise(6000, 23)).unwrap();
    std::fs::write(input.join("meshes/b.nif"), noise(6000, 29)).unwrap();
    let (mut h, dest) = create_tab(&fx, &input);
    let (first, second) = (dest.join("MyMod.bsa"), dest.join("MyMod1.bsa"));
    let peer = vfs::archive::CreateOptions {
        input,
        name: "MyMod1".into(),
        dest: dest.clone(),
        max_size: vfs::pack::DEFAULT_MAX_SIZE,
        mode: Mode::Stored,
        loader_plugin: false,
        exclude: Vec::new(),
        exclude_except: Vec::new(),
        exclude_files: Vec::new(),
    };
    vfs::archive::create(&peer, &|| false, &mut |_| {}, &mut |_| false).unwrap();
    let peer_record = dest.join("_sdc/pack-mymod1.json");
    let peer_bytes = std::fs::read(&peer_record).unwrap();
    let second_bytes = std::fs::read(&second).unwrap();
    std::fs::write(&first, OLD_ARCHIVE).unwrap();
    retype(&mut h, Role::TextInput, SIZE_FIELD, &["0.00001"]);

    start_and_wait_for_question(&mut h);
    h.get_by_label(&format!("{} already holds 1 archive", dest.display()));
    let (row, _) = question_row(&h, "MyMod.bsa");
    assert!(
        row.contains("will be replaced") && !row.contains("or removed"),
        "{row:?}"
    );
    assert!(row.contains("Tessalith did not write it"), "{row:?}");
    h.get_by_role_and_label(Role::Button, REPLACE_ONE).click();
    wait(&mut h, "the second question or result", |m| {
        created(m) || asked_about(m, "MyMod1.bsa")
    });
    assert!(
        is_asked(h.state()),
        "the first answer must not approve the second batch"
    );
    h.get_by_label(&format!("{} already holds 1 archive", dest.display()));
    let (row, galley) = question_row(&h, "MyMod1.bsa");
    assert!(
        row.contains("will be replaced") && !row.contains("or removed"),
        "{row:?}"
    );
    assert!(row.contains("Tessalith did not write it"), "{row:?}");
    assert!(row.contains("pack-mymod1.json also lists it"), "{row:?}");
    let warn = h.ctx.global_style().visuals.warn_fg_color;
    assert_eq!(part_color(&galley, "Tessalith did not write it"), warn);
    h.run_steps(2);
    assert!(
        h.get_by_role_and_label(Role::Button, DONT_REPLACE)
            .is_focused(),
        "the second question takes the focus"
    );
    assert_eq!(std::fs::read(&first).unwrap(), OLD_ARCHIVE);
    assert_eq!(std::fs::read(&second).unwrap(), second_bytes);
    h.get_by_role_and_label(Role::Button, DONT_REPLACE).click();
    wait(&mut h, "the second batch's decline", created);
    assert!(
        matches!(create_err(h.state()), CreateFailure::Declined(rows) if rows.len() == 1 && rows[0].name == "MyMod1.bsa")
    );
    assert_eq!(std::fs::read(first).unwrap(), OLD_ARCHIVE);
    assert_eq!(std::fs::read(second).unwrap(), second_bytes);
    assert_eq!(std::fs::read(peer_record).unwrap(), peer_bytes);
    assert!(!dest.join("_sdc/pack-mymod.json").exists());
}

#[test]
fn keep_them_writes_nothing() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    h.get_by_role_and_label(Role::Button, DONT_REPLACE).click();
    wait(&mut h, "the decline", created);
    assert!(
        matches!(create_err(h.state()), CreateFailure::Declined(files)
        if files.len() == 1 && files[0].name == "MyMod.bsa")
    );
    let dest = path.parent().unwrap().display().to_string();
    h.get_by_label(&format!(
        "Nothing was written. You kept the archives in {dest}."
    ));
    h.get_by_label_contains("MyMod.bsa - Tessalith did not write it");
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
}

#[test]
fn replace_ignores_enter_and_space() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    for key in [Key::Enter, Key::Space] {
        h.get_by_role_and_label(Role::Button, REPLACE_ONE).focus();
        h.run_steps(2);
        assert!(h
            .get_by_role_and_label(Role::Button, REPLACE_ONE)
            .is_focused());
        h.key_press(key);
        h.run_steps(2);
        assert!(is_asked(h.state()), "{key:?} answered the question");
        assert!(h.state().job_running(), "{key:?} ended the job");
        assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
        h.get_by_label(CLICK_TO_RUN);
    }
    // Replace is the page's one accent action, outlined red like Stop and close, and shows its focus.
    let style = h.ctx.global_style();
    let replace = h.get_by_role_and_label(Role::Button, REPLACE_ONE).rect();
    let shape = frame_shape(&h, replace).expect("Replace paints a frame");
    assert_eq!(shape.fill, style.visuals.selection.bg_fill);
    assert_eq!(
        shape.stroke,
        egui::Stroke::new(1.5, sdc_gui::ui::status::RED)
    );
    assert!(focus_ring(&h, replace), "Replace shows no focus ring");
    h.get_by_role_and_label(Role::Button, REPLACE_ONE)
        .click_accesskit();
    wait(&mut h, "the accessible replacement", created);
    assert_eq!(create_ok(h.state()).replaced, ["MyMod.bsa"]);
}

#[test]
fn cancel_while_asked_says_cancelled_and_writes_nothing() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    assert!(h.state_mut().blocks_close());
    h.run();
    h.get_by_role_and_label(Role::Button, "Stop and close")
        .click();
    wait(&mut h, "the cancelled replacement", created);
    assert!(matches!(create_err(h.state()), CreateFailure::Cancelled));
    h.get_by_label("Cancelled");
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
}

/// IL9: with Cancel gone from the question, Stop and close is what still ends the wait with a cancellation.
#[test]
fn stop_and_close_still_cancels_while_asked() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    assert!(h.state_mut().blocks_close());
    h.run();
    h.get_by_role_and_label(Role::Button, "Keep going").click();
    h.run_steps(2);
    assert!(is_asked(h.state()), "Keep going left the question");
    assert!(h.state_mut().blocks_close());
    h.run();
    h.get_by_role_and_label(Role::Button, "Stop and close")
        .click();
    wait(&mut h, "the cancelled replacement", created);
    assert!(matches!(create_err(h.state()), CreateFailure::Cancelled));
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
}

/// Review Focus: a dismiss that was queued for the result before a new Create started must not end that Create's
/// question, drop its reply channel or touch its archive.
#[test]
fn a_stale_dismiss_leaves_the_question() {
    let fx = Fx::new();
    let (mut h, dest) = create_tab(&fx, &my_mod(&fx));
    run_create(&mut h);
    assert!(created(h.state()), "premise: a result shows");
    let path = dest.join("MyMod.bsa");
    std::fs::write(&path, OLD_ARCHIVE).unwrap();
    start_and_wait_for_question(&mut h);
    h.state_mut().dismiss_result();
    h.run_steps(2);
    assert!(is_asked(h.state()), "the dismiss ended the question");
    h.get_by_role_and_label(Role::Button, REPLACE_ONE);
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
    h.get_by_role_and_label(Role::Button, REPLACE_ONE).click();
    wait(&mut h, "the replacement", created);
    assert_eq!(create_ok(h.state()).replaced, ["MyMod.bsa"]);
}

/// IL9: Replace needs every row to show its time. The row says so, Replace stays off, Tab has nowhere else to go
/// than Don't replace, and Don't replace still answers.
#[test]
fn a_row_without_a_time_keeps_replace_off() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    h.state_mut().strip_question_times = true;
    start_and_wait_for_question(&mut h);
    let (row, _) = question_row(&h, "MyMod.bsa");
    assert!(row.contains("Time unavailable"), "{row:?}");
    let replace = h.get_by_role_and_label(Role::Button, REPLACE_ONE);
    assert!(replace.accesskit_node().is_disabled());
    replace.click();
    h.run_steps(2);
    assert!(
        is_asked(h.state()),
        "a click on the disabled Replace answered"
    );
    for shift in [false, true] {
        let mods = if shift {
            Modifiers::SHIFT
        } else {
            Modifiers::NONE
        };
        h.key_press_modifiers(mods, Key::Tab);
        h.run_steps(2);
        assert!(
            h.get_by_role_and_label(Role::Button, DONT_REPLACE)
                .is_focused(),
            "Tab (shift: {shift}) left Don't replace"
        );
    }
    h.get_by_role_and_label(Role::Button, DONT_REPLACE).click();
    wait(&mut h, "the decline", created);
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
}

#[test]
fn enter_on_dont_replace_answers_it() {
    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    start_and_wait_for_question(&mut h);
    h.get_by_role_and_label(Role::Button, DONT_REPLACE).focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    wait(&mut h, "the decline", created);
    assert!(matches!(create_err(h.state()), CreateFailure::Declined(_)));
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
}

#[test]
fn a_cancel_before_the_question_is_seen_still_ends_the_job() {
    use std::sync::mpsc::{sync_channel, TrySendError};

    let fx = Fx::new();
    let (mut h, path) = with_existing_archive(&fx);
    let (release, hold) = sync_channel(0);
    h.state_mut().hold_before_question = Some(hold);
    h.get_by_role_and_label(Role::Button, CREATE_BUTTON).click();
    h.run_steps(2);
    let end = Instant::now() + Duration::from_secs(30);
    // A rendezvous proves the worker reached ask without polling its question on the UI thread.
    loop {
        match release.try_send(()) {
            Ok(()) => break,
            Err(TrySendError::Full(())) => {
                assert!(
                    Instant::now() < end,
                    "the worker never waited before sending its question"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(TrySendError::Disconnected(())) => panic!("the worker dropped the question hold"),
        }
    }
    h.state_mut().cancel_job();
    wait(&mut h, "the cancelled replacement", created);
    assert!(matches!(create_err(h.state()), CreateFailure::Cancelled));
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
}

#[test]
fn a_folder_in_the_way_shows_the_refusal() {
    use sdc_gui::model::archives::local_date_time;

    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, dest) = create_tab(&fx, &input);
    let path = dest.join("MyMod.bsa");
    std::fs::create_dir(&path).unwrap();
    run_create(&mut h);
    assert!(
        matches!(create_err(h.state()), CreateFailure::Foreign(files)
        if files.len() == 1 && files[0].seen.is_none())
    );
    h.get_by_label("No archives or plugins were written. These files are in the way:");
    h.get_by_label_contains("MyMod.bsa - a link or a folder, not a file");
    assert!(!h.state().foreign_rows()[0].contains(" · "));
    h.get_by_label("They cannot be replaced: move them and create again.");

    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run_steps(2);
    std::fs::remove_dir(&path).unwrap();
    let release = held_create(&mut h, hold_page);
    std::fs::write(&path, OLD_ARCHIVE).unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let time = local_date_time(modified).unwrap();
    assert_eq!(time.len(), 16);
    assert_eq!(&time[4..5], "-");
    assert_eq!(&time[7..8], "-");
    assert_eq!(&time[10..11], " ");
    assert_eq!(&time[13..14], ":");
    release.send(()).unwrap();
    wait(&mut h, "the hard refusal for an appeared file", created);
    assert!(
        matches!(create_err(h.state()), CreateFailure::Foreign(files)
        if files.len() == 1 && files[0].seen.is_some())
    );
    let size = sdc_gui::model::out_size::human(OLD_ARCHIVE.len() as u64);
    h.get_by_label_contains(&format!(
        "MyMod.bsa - not written by Tessalith · {size} · {time}"
    ));
    assert_eq!(std::fs::read(&path).unwrap(), OLD_ARCHIVE);
}

#[test]
fn cancel_while_creating_says_cancelled() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, dest) = create_tab(&fx, &input);
    let release = held_create(&mut h, hold_page);
    h.get_by_label_contains("Creating 1/");
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run();
    assert!(h.state().job_stopping());
    assert_eq!(off(&h, "Cancel").as_deref(), Some(CREATE_STOPPING_HOVER));
    release.send(()).unwrap();
    wait(&mut h, "the create", created);
    assert!(matches!(create_err(h.state()), CreateFailure::Cancelled));
    h.get_by_label("Cancelled");
    assert!(!dest.join("MyMod.bsa").exists(), "nothing published");
    // The count of the unchanged draft starts again once no job runs.
    wait(&mut h, "the count", ready);
    assert!(!h.state().busy());
}

/// The job belongs to the page: a tab switch and an open in Browse lose none of its messages. An archive in the run's
/// destination is not opened meanwhile.
#[test]
fn switching_tabs_and_opening_an_archive_keep_the_running_create() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, dest) = create_tab(&fx, &input);
    let elsewhere = five(&fx);
    let inside = dest.join("inside.bsa");
    std::fs::copy(&elsewhere, &inside).unwrap();
    let release = held_create(&mut h, hold_page);
    h.get_by_role_and_label(Role::Button, "Browse and extract tab")
        .click();
    h.run();
    assert_eq!(h.state().tab, PageTab::Browse);
    h.get_by_label_contains("Creating 1/");
    h.state_mut().open(elsewhere.clone());
    wait(&mut h, "the other archive", done);
    h.state_mut().open(inside.clone());
    h.run();
    match &h.state().browse {
        Browse::Failed { path, message } => {
            assert_eq!((path, message.as_str()), (&inside, BEING_CREATED))
        }
        _ => panic!("an archive in the destination was opened"),
    }
    h.get_by_label(BEING_CREATED);
    h.get_by_role_and_label(Role::Button, "Create tab").click();
    h.run();
    assert!(h.state().job_running());
    release.send(()).unwrap();
    wait(&mut h, "the create", created);
    assert_eq!(summary(create_ok(h.state())), mymod_only(7, 3, 4));
}

#[test]
fn a_create_worker_that_ends_without_its_result() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    h.state_mut().drop_result = true;
    run_create(&mut h);
    match create_err(h.state()) {
        CreateFailure::Other { message } => {
            assert_eq!(message.as_str(), CREATE_STOPPED)
        }
        e => panic!("want the stopped worker's failure, got {e:?}"),
    }
    h.get_by_label(CREATE_STOPPED);
    // The count of the unchanged draft starts again once no job runs.
    wait(&mut h, "the count", ready);
    assert!(!h.state().busy());
    assert!(!h.state().drop_result, "the hook is for one job");
}

const FORM_BUTTONS: [&str; 3] = [
    "Choose the folder to pack",
    "Choose where the archives go",
    EXCLUDE_FILE,
];

#[test]
fn the_fields_are_off_only_while_a_create_runs() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    ensure_options(&mut h);
    let release = held_create(&mut h, hold_page);
    for b in FORM_BUTTONS {
        assert!(disabled(&h, Role::Button, b), "{b} while a create runs");
    }
    assert!(disabled(&h, Role::TextInput, "Name"));
    assert!(disabled(&h, Role::MultilineTextInput, EXCLUDE_NAME));
    assert_eq!(
        off(&h, CREATE_BUTTON).as_deref(),
        Some("An archive job is running")
    );
    drop(release);
    wait(&mut h, "the create", created);
    for b in FORM_BUTTONS {
        assert!(!disabled(&h, Role::Button, b), "{b} with a result showing");
    }
    assert!(!disabled(&h, Role::TextInput, "Name"));
    assert!(!disabled(&h, Role::MultilineTextInput, EXCLUDE_NAME));
    assert_eq!(off(&h, CREATE_BUTTON), None);
}

#[test]
fn create_fields_stay_on_while_a_result_shows() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    run_create(&mut h);
    assert!(!disabled(&h, Role::TextInput, "Name"));
    assert!(!disabled(&h, Role::Button, "Choose the folder to pack"));
    assert_eq!(off(&h, CREATE_BUTTON), None);
}

#[test]
fn leave_out_a_file_works_while_a_result_shows() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    run_create(&mut h);
    dialogs(
        h.state(),
        vec![Some(input.join("meshes").join("a").join("one.nif"))],
    );
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    assert_eq!(h.state().create.exclude_files, ["meshes\\a\\one.nif"]);
    assert!(
        created(h.state()),
        "the result stays until a job replaces it"
    );
}

#[test]
fn a_create_result_does_not_block_extract() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    run_create(&mut h);
    h.state_mut().open(five(&fx));
    wait(&mut h, "the archive", done);
    h.state_mut().set_tab(PageTab::Browse);
    let out = fx.dir.path().join("x-out");
    h.state_mut().extract_dest = Some(out.clone());
    h.run();
    assert_eq!(off(&h, "Extract all 5 files"), None);
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    assert_eq!(files_below(&out).len(), 5);
}

#[test]
fn extract_with_a_result_showing_writes_beside_the_archive() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    run_create(&mut h);
    h.state_mut().open(five(&fx));
    wait(&mut h, "the archive", done);
    h.state_mut().set_tab(PageTab::Browse);
    h.run();
    let d = dialogs(h.state(), vec![]);
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    assert!(asked(&d).is_empty(), "Extract asks no folder");
    let out = fx.dir.path().join("five extracted");
    assert_eq!(files_below(&out).len(), 5);
    assert_eq!(h.state().extract_dest, None, "nothing was chosen");
}

#[test]
fn a_second_extract_replaces_the_first_result() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let (one, two) = (fx.dir.path().join("one"), fx.dir.path().join("two"));
    h.state_mut().extract_dest = Some(one.clone());
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the first extract", extracted);
    h.state_mut().extract_dest = Some(two.clone());
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    let into_two = {
        let two = two.clone();
        move |m: &ArchivesModel| matches!(&m.job, Job::Extracted { request, .. } if request.dest == two)
    };
    wait(&mut h, "the second extract", into_two);
    h.get_by_label(&format!("Extracted 5 files (700 B) to {}", two.display()));
    assert!(h
        .query_by_label_contains(&one.display().to_string())
        .is_none());
    assert_eq!(files_below(&two).len(), 5);
}

#[test]
fn overwrite_rows_hold_extract_until_dismissed() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let (mut h, t1) = one_listed(&fx, &dest);
    assert_eq!(
        off(&h, "Extract all 5 files").as_deref(),
        Some(OVERWRITE_FIRST)
    );
    h.get_by_label(OVERWRITE_FIRST);
    assert_eq!(h.state().extract_gate(), Some(OVERWRITE_FIRST));
    // A request that skips the button is held too: the result and its offer stay.
    h.state_mut().request_extract(Scope::All);
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Overwrite 1 file");
    assert_eq!(std::fs::read(&t1).unwrap(), noise(300, 99), "kept");
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run();
    assert_eq!(off(&h, "Extract all 5 files"), None);
    assert!(h.query_by_label(OVERWRITE_FIRST).is_none());
}

#[test]
fn overwrite_uses_its_own_archive_after_another_opens() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let (mut h, t1) = one_listed(&fx, &dest);
    let b = fx.put(
        "b.bsa",
        &build(
            &[
                rec(b"textures", b"t1.dds", &noise(300, 50), false),
                rec(b"textures", b"only_b.dds", b"bbb", false),
            ],
            false,
            false,
            0x2,
        ),
    );
    h.state_mut().open(b.clone());
    wait(
        &mut h,
        "archive b",
        |m| matches!(&m.browse, Browse::Open(o) if o.sizes_done && o.archive.path() == b.as_path()),
    );
    let elsewhere = fx.dir.path().join("elsewhere");
    // The new folder arrives through the folder picker, as the header button sends it.
    dialogs(h.state(), vec![Some(elsewhere.clone())]);
    let ctx = h.ctx.clone();
    assert!(h.state().pick_extract_folder(&ctx));
    answered(&mut h);
    assert_eq!(h.state().extract_dest.as_deref(), Some(elsewhere.as_path()));
    h.get_by_role_and_label(Role::Button, "Overwrite 1 file")
        .click();
    wait(&mut h, "the overwrite", replaced_one);
    assert_eq!(
        std::fs::read(&t1).unwrap(),
        compressible(300, 2),
        "a's bytes"
    );
    assert!(!dest.join("textures").join("only_b.dds").exists());
    assert!(!elsewhere.exists(), "nothing at the new folder");
    // A fresh offer from b into the new folder, dismissed: nothing is left to overwrite.
    let t1b = elsewhere.join("textures").join("t1.dds");
    std::fs::create_dir_all(t1b.parent().unwrap()).unwrap();
    std::fs::write(&t1b, noise(300, 98)).unwrap();
    h.get_by_role_and_label(Role::Button, "Extract all 2 files")
        .click();
    let into_elsewhere = {
        let elsewhere = elsewhere.clone();
        move |m: &ArchivesModel| matches!(&m.job, Job::Extracted { request, .. } if request.dest == elsewhere)
    };
    wait(&mut h, "the second extract", into_elsewhere);
    h.get_by_role_and_label(Role::Button, "Overwrite 1 file");
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run();
    assert!(h.query_by_label_contains("Overwrite").is_none());
    h.state_mut().overwrite_listed();
    h.run_steps(3);
    assert_eq!(std::fs::read(&t1b).unwrap(), noise(300, 98), "not written");
    assert!(matches!(h.state().job, Job::Idle));
}

#[test]
fn a_running_job_still_blocks_the_others() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    h.state_mut().open(five(&fx));
    wait(&mut h, "the archive", done);
    let release = held_create(&mut h, hold_page);
    h.state_mut().set_tab(PageTab::Browse);
    h.run();
    assert_eq!(
        off(&h, "Extract all 5 files").as_deref(),
        Some("An archive job is running")
    );
    drop(release);
    wait(&mut h, "the create", created);
    // And the other way: a running extract refuses a Create.
    let (release, hold) = channel();
    h.state_mut().hold_after_first_file = Some(hold);
    h.state_mut().extract_dest = Some(fx.dir.path().join("held-out"));
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(
        &mut h,
        "the first file",
        |m| matches!(&m.job, Job::Extracting { progress, .. } if progress.files_done > 0),
    );
    assert_eq!(
        h.state().create_problem().as_deref(),
        Some("An archive job is running")
    );
    h.state_mut().start_create();
    assert!(matches!(h.state().job, Job::Extracting { .. }));
    drop(release);
    wait(&mut h, "the extract", extracted);
}

#[test]
fn a_failed_create_can_be_fixed_and_run_again() {
    let fx = Fx::new();
    let bare = fx.dir.path().join("Bare");
    std::fs::create_dir_all(bare.join("meshes")).unwrap();
    std::fs::write(bare.join("readme.txt"), b"r").unwrap();
    let (mut h, _dest) = create_tab(&fx, &bare);
    run_create(&mut h);
    assert!(matches!(
        create_err(h.state()),
        CreateFailure::NothingToPack { .. }
    ));
    dialogs(h.state(), vec![Some(my_mod(&fx))]);
    h.get_by_role_and_label(Role::Button, "Choose the folder to pack")
        .click();
    answered(&mut h);
    h.run();
    assert_eq!(off(&h, CREATE_BUTTON), None);
    h.get_by_role_and_label(Role::Button, CREATE_BUTTON).click();
    wait(&mut h, "the second create", |m| {
        matches!(&m.job, Job::Created { result: Ok(_), .. })
    });
    assert_eq!(summary(create_ok(h.state())), mymod_only(7, 3, 4));
}

#[test]
fn the_counts_follow_the_rules_while_a_result_shows() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &counted(&fx));
    h.state_mut().create.exclude_text = "*.psd".into();
    wait(&mut h, "the first count", |m| exclude_hits(m).is_some());
    run_create(&mut h);
    h.state_mut().create.exclude_text = "*.nif".into();
    wait(&mut h, "the count after the edit", |m| {
        exclude_hits(m) == Some(vec![("*.nif".to_string(), 3)])
    });
    assert!(created(h.state()), "the result stays while the count runs");
}

#[test]
fn a_picked_folder_never_shows_the_old_folders_counts() {
    let fx = Fx::new();
    let (one, two) = (fx.dir.path().join("a"), fx.dir.path().join("b"));
    for (dir, files) in [(&one, 3), (&two, 1)] {
        let folder = dir.join("Same").join("meshes");
        std::fs::create_dir_all(&folder).unwrap();
        for i in 0..files {
            std::fs::write(folder.join(format!("f{i}.nif")), b"x").unwrap();
        }
    }
    let (one, two) = (one.join("Same"), two.join("Same"));
    let (mut h, _) = create_tab(&fx, &one);
    h.state_mut().create.exclude_text = "*.nif".into();
    wait(&mut h, "the count of the first folder", |m| {
        exclude_hits(m) == Some(vec![("*.nif".to_string(), 3)])
    });
    let (_d, gate) = gated_dialogs(h.state(), vec![Some(two.clone())]);
    h.get_by_role_and_label(Role::Button, "Choose the folder to pack")
        .click();
    h.run();
    gate.send(()).unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    while h.state().create.input.as_deref() != Some(two.as_path()) {
        assert!(Instant::now() < end, "the answer never landed");
        h.run_steps(1);
        std::thread::sleep(Duration::from_millis(5));
    }
    // The first frame that holds the new folder.
    assert!(
        h.query_by_label_contains("3 files").is_none(),
        "the old folder's count is still drawn"
    );
    assert_ne!(
        exclude_hits(h.state()),
        Some(vec![("*.nif".to_string(), 3)])
    );
}

/// The result's Open folder and Open read the destination the run was started with, not the draft's. Guard for the
/// Archives redesign: the per-row Open on a created archive keeps opening that archive.
#[test]
fn open_and_open_folder_use_the_runs_destination() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, dest) = create_tab(&fx, &input);
    run_create(&mut h);
    h.state_mut().create.dest = Some(fx.dir.path().join("elsewhere"));
    h.run();
    h.get_by_role_and_label(Role::Button, "Open folder").click();
    h.run();
    assert_eq!(
        h.state().open_folder_request.as_deref(),
        Some(dest.as_path())
    );
    h.get_by_role_and_label(Role::Button, "Open MyMod.bsa")
        .click();
    wait(&mut h, "the created archive", done);
    assert_eq!(open_of(&h).archive.path(), dest.join("MyMod.bsa"));
}

/// Each archive of a split output has its own Open, and the second one opens the second archive.
#[test]
fn each_split_archive_has_its_own_open() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Big");
    std::fs::create_dir_all(input.join(r"textures\a")).unwrap();
    for (name, seed) in [("one.dds", 5), ("two.dds", 6)] {
        std::fs::write(input.join(r"textures\a").join(name), noise(300_000, seed)).unwrap();
    }
    let (mut h, dest) = create_tab(&fx, &input);
    assert_eq!(run_with_cap(&mut h, "0.0004"), None);
    let names: Vec<String> = create_ok(h.state())
        .pack
        .archives
        .iter()
        .map(|a| a.file_name.clone())
        .collect();
    assert_eq!(names.len(), 2, "premise: split into two: {names:?}");
    h.get_by_role_and_label(Role::Button, &format!("Open {}", names[1]))
        .click();
    wait(&mut h, "the second archive", done);
    assert_eq!(open_of(&h).archive.path(), dest.join(&names[1]));
}

/// A folder answer that outlived a tab switch or an open, a cancelled one, and one that lands while a job runs change
/// nothing.
#[test]
fn a_late_picker_answer_changes_nothing() {
    for cause in ["tab", "open", "cancel"] {
        let fx = Fx::new();
        let input = my_mod(&fx);
        let mut h = harness(ArchivesModel::default());
        h.state_mut().set_tab(PageTab::Create);
        h.run();
        let answer = (cause != "cancel").then(|| input.clone());
        let (_d, gate) = gated_dialogs(h.state(), vec![answer]);
        h.get_by_role_and_label(Role::Button, "Choose the folder to pack")
            .click();
        h.run();
        assert!(h.state().picker.busy(), "{cause}: premise");
        if cause == "tab" {
            h.state_mut().set_tab(PageTab::Browse);
            h.state_mut().set_tab(PageTab::Create);
        } else if cause == "open" {
            h.state_mut().open(five(&fx));
            wait(&mut h, "the archive", done);
        }
        gate.send(()).unwrap();
        answered(&mut h);
        h.run_steps(3);
        let c = &h.state().create;
        assert_eq!((c.input.as_deref(), c.name.as_str()), (None, ""), "{cause}");
    }
    // A destination asked for while a job runs.
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, dest) = create_tab(&fx, &input);
    let release = held_create(&mut h, hold_page);
    dialogs(h.state(), vec![Some(fx.dir.path().join("late"))]);
    let ctx = h.ctx.clone();
    assert!(h.state_mut().pick_create_dest(&ctx));
    answered(&mut h);
    h.run_steps(3);
    assert_eq!(h.state().create.dest.as_deref(), Some(dest.as_path()));
    drop(release);
    wait(&mut h, "the create", created);
}

#[test]
fn nothing_to_pack_shows_the_reasons() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Bare");
    std::fs::create_dir_all(input.join("meshes")).unwrap();
    std::fs::write(input.join("readme.txt"), b"r").unwrap();
    std::fs::write(input.join("meshes").join("é.nif"), b"n").unwrap();
    let (mut h, _dest) = create_tab(&fx, &input);
    run_create(&mut h);
    let message = match create_err(h.state()) {
        CreateFailure::NothingToPack { message, loose, .. } => {
            assert_eq!(loose.len(), 2, "{loose:?}");
            message.clone()
        }
        e => panic!("want nothing to pack, got {e:?}"),
    };
    assert_eq!(message, "Nothing to pack: every file cannot be packed (1).");
    assert!(h.query_all_by_label(&message).count() >= 1);
    h.get_by_label("Loose: 2 files");
    h.get_by_label("readme.txt (not in a folder)");
}

/// A folder holding one noise texture of `len` bytes, for the Split archives at runs.
fn big_texture(fx: &Fx, len: usize) -> PathBuf {
    let input = fx.dir.path().join("Big");
    std::fs::create_dir_all(input.join(r"textures\a")).unwrap();
    std::fs::write(input.join(r"textures\a\big.dds"), noise(len, 5)).unwrap();
    input
}

/// Runs Create with `cap` in the Split archives at field; the failure's message when the run failed.
fn run_with_cap(h: &mut H, cap: &str) -> Option<String> {
    cap.clone_into(&mut h.state_mut().create.max_size_text);
    h.run();
    run_create(h);
    match create_err_or_ok(h.state()) {
        Err(CreateFailure::Other { message, .. }) => Some(message.clone()),
        Err(e) => panic!("want a failure message, got {e:?}"),
        Ok(()) => None,
    }
}

fn create_err_or_ok(m: &ArchivesModel) -> Result<(), &CreateFailure> {
    match &m.job {
        Job::Created { result: Err(e), .. } => Err(e),
        Job::Created { result: Ok(_), .. } => Ok(()),
        _ => panic!("no create result"),
    }
}

fn close_result(h: &mut H) {
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run();
}

#[test]
fn the_suggested_size_fits() {
    let fx = Fx::new();
    let input = big_texture(&fx, 300_000);
    let (mut h, _dest) = create_tab(&fx, &input);
    let message = run_with_cap(&mut h, "0.0001").expect("too big");
    assert!(
        message.contains("more than the \"Split archives at\" size (0.0001 GiB)"),
        "{message}"
    );
    assert!(message.contains(" GiB on its own,"), "{message}");
    assert!(
        message.contains(" No archive was written. Set "),
        "{message}"
    );
    h.get_by_label(&message);
    let v = message
        .split("Set \"Split archives at\" to ")
        .nth(1)
        .and_then(|t| t.split(" or more").next())
        .unwrap_or_else(|| panic!("no recommendation in {message}"))
        .to_owned();
    close_result(&mut h);
    let below = format!("{:.4}", v.parse::<f64>().unwrap() - 0.0001);
    let message = run_with_cap(&mut h, &below).expect("one step below still too big");
    assert!(
        message.contains("Set \"Split archives at\" to "),
        "{message}"
    );
    close_result(&mut h);
    assert_eq!(run_with_cap(&mut h, &v), None, "{v} must fit");
}

/// A typed suffix is stated as typed, with no unit added (Note IW3): 100K is 102,400 bytes, under the 300,000-byte file.
#[test]
fn a_cap_with_a_suffix_is_stated_as_typed() {
    let fx = Fx::new();
    let input = big_texture(&fx, 300_000);
    let (mut h, _dest) = create_tab(&fx, &input);
    let message = run_with_cap(&mut h, " 100K ").expect("too big");
    assert!(
        message.contains("more than the \"Split archives at\" size (100K)"),
        "{message}"
    );
}

/// `c.dds` fails at 0.0003 GiB in the main layout; at the size that layout needs it would fail again in a textures
/// archive, which embeds the name.
#[test]
fn the_suggested_size_holds_a_texture_that_moves() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Three");
    std::fs::create_dir_all(input.join("textures")).unwrap();
    for (n, len, seed) in [("a", 240_000, 1), ("b", 240_000, 2), ("c", 751_461, 3)] {
        std::fs::write(input.join(format!(r"textures\{n}.dds")), noise(len, seed)).unwrap();
    }
    let (mut h, _dest) = create_tab(&fx, &input);
    let message = run_with_cap(&mut h, "0.0003").expect("too big");
    assert!(
        message.contains(" No archive was written. Set "),
        "{message}"
    );
    let v = message
        .split("Set \"Split archives at\" to ")
        .nth(1)
        .and_then(|t| t.split(" or more").next())
        .unwrap_or_else(|| panic!("no recommendation in {message}"))
        .to_owned();
    close_result(&mut h);
    assert_eq!(run_with_cap(&mut h, &v), None, "{v} must fit");
}

#[test]
fn the_cap_is_stated_as_typed() {
    let fx = Fx::new();
    let input = big_texture(&fx, 130_000);
    let (mut h, _dest) = create_tab(&fx, &input);
    assert_eq!(max_size_from_gb("0.00011"), Ok(118_112));
    let message = run_with_cap(&mut h, "0.00011").expect("too big");
    assert!(
        message.contains("more than the \"Split archives at\" size (0.00011 GiB)"),
        "{message}"
    );
    assert!(
        message.contains("Set \"Split archives at\" to 0.0002 or more"),
        "{message}"
    );
    assert!(message.contains("or leave that file out."), "{message}");
    assert!(
        message.contains(" No archive was written. Set "),
        "{message}"
    );
    // An edit of the field leaves the shown text as the run's.
    h.state_mut().create.max_size_text = "1".into();
    h.run();
    h.get_by_label(&message);
    close_result(&mut h);
    assert_eq!(run_with_cap(&mut h, "1"), None);
}

/// Starting Create releases the archive Browse holds in the destination. An archive from another folder stays open.
#[test]
fn create_again_over_an_archive_open_in_browse() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, dest) = create_tab(&fx, &input);
    run_create(&mut h);
    h.get_by_role_and_label(Role::Button, "Open MyMod.bsa")
        .click();
    wait(&mut h, "the created archive", done);
    h.get_by_role_and_label(Role::Button, "Show the result")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run();
    let new = input.join("meshes").join("b").join("new.nif");
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::write(&new, noise(500, 77)).unwrap();
    start_and_wait_for_question(&mut h);
    assert!(matches!(h.state().browse, Browse::Empty));
    let (row, _) = question_row(&h, "MyMod.bsa");
    assert!(row.contains("Tessalith wrote it"), "{row:?}");
    h.get_by_role_and_label(Role::Button, REPLACE_ONE).click();
    wait(&mut h, "the replacement", created);
    assert_eq!(create_ok(h.state()).replaced, ["MyMod.bsa"]);
    let back = vfs::archive::Archive::open(&dest.join("MyMod.bsa")).unwrap();
    assert_eq!(back.items().len(), 8);
    // Another folder's archive stays.
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    let elsewhere = five(&fx);
    h.state_mut().open(elsewhere.clone());
    wait(&mut h, "the other archive", done);
    run_create(&mut h);
    create_ok(h.state());
    assert_eq!(open_of(&h).archive.path(), elsewhere);
}

/// Create over the folder of an archive Browse is still reading tells that reader to stop and joins it before the run.
#[test]
fn create_stops_and_joins_a_reader_that_is_still_running() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, dest) = create_tab(&fx, &input);
    run_create(&mut h);
    close_result(&mut h);
    let (hold, held) = channel();
    h.state_mut().hold_messages.push_back(held);
    h.state_mut().open(dest.join("MyMod.bsa"));
    // A send only lets the reader proceed. Closing Browse before the sizes land can end it before the held Done.
    hold.send(()).unwrap();
    release(&mut h, &hold, "the sizes", |m| {
        opened(m).is_some_and(|o| !o.sizes.contains(&SizeCell::Pending))
    });
    assert!(!h.state().open_worker_finished());

    // Let the destination check and the join run off the window thread, so we can keep Done held through both.
    let told = h.state().open_stop_flag();
    h.state_mut().look_gate = Some(Arc::new(|| {}));
    h.state_mut().start_create();
    wait(&mut h, "Browse to close", |m| {
        matches!(m.browse, Browse::Empty)
    });
    h.state_mut().look_gate = None;
    assert!(
        told.load(std::sync::atomic::Ordering::Relaxed),
        "the reader was never told to stop"
    );
    assert!(
        h.state().create_checking(),
        "Create went on beside the reader"
    );
    drop(hold);
    // Wait for the answer that lets Create proceed. A slow look that merely drops the handle can't pass.
    finish_create(h.state_mut());
    assert_eq!(
        h.state().readers_joined,
        1,
        "Create never joined the reader"
    );
    create_ok(h.state());
}

// ---- Exclude from pack (owner, 2026-12-01) ----

/// The input `Textures` (Create adds no `textures\` prefix, unlike Pack): a pick answered with `/` and mixed case keys
/// as the walk does, and the run leaves that file loose; a name `exclude_key` refuses adds nothing and leaves Create on.
#[test]
fn a_picked_file_keys_like_the_walk() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Textures");
    for (rel, data) in [("Meshes/A.NIF", b"a" as &[u8]), ("scripts/x.pex", b"x")] {
        let p = input.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }
    let (mut h, _dest) = create_tab(&fx, &input);
    let picked = PathBuf::from(format!("{}/Meshes/A.NIF", input.display()));
    let bad = input.join("Meshes").join("é.nif");
    std::fs::write(&bad, b"non-ASCII name").unwrap();
    let d = dialogs(h.state(), vec![Some(picked), Some(bad)]);
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    assert_eq!(asked(&d), ["Leave out a file"]);
    assert_eq!(h.state().create.exclude_files, ["meshes\\a.nif"]);
    h.get_by_label("meshes\\a.nif");
    h.get_by_role_and_label(Role::Button, "Stop leaving out meshes\\a.nif");
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    assert_eq!(h.state().create.exclude_files, ["meshes\\a.nif"]);
    let note = h.state().exclude_note.clone().expect("the key's error");
    assert_eq!(
        note,
        vfs::archive::exclude_key("Meshes\\é.nif").unwrap_err()
    );
    h.get_by_label(&note);
    assert_eq!(off(&h, CREATE_BUTTON), None, "the draft stays usable");
    run_create(&mut h);
    let r = create_ok(h.state());
    assert_eq!(
        excluded_rows(r),
        [Path::new("Meshes").join("A.NIF").display().to_string()]
    );
    assert_eq!(summary(r), [("Textures.bsa".to_string(), 1, 0, 1)]);
}

/// Picks `path` in Leave out a file…, with the leaf taken to be `kind` when given; the input is `Textures` with
/// `Meshes\A.NIF`, and the model's note and list come back.
fn pick_leaf(path: &str, kind: Option<LeafKind>) -> (Option<String>, Vec<String>, bool) {
    let fx = Fx::new();
    let input = fx.dir.path().join("Textures");
    let p = input.join("Meshes").join("A.NIF");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"a").unwrap();
    std::fs::create_dir(input.join("Meshes").join("Sub")).unwrap();
    let (mut h, _dest) = create_tab(&fx, &input);
    h.state_mut().leaf_kind = kind;
    dialogs(h.state(), vec![Some(input.join(path))]);
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    let shown = h.query_by_label(NOT_A_FILE_PICK).is_some();
    let m = h.state();
    (
        m.exclude_note.clone(),
        m.create.exclude_files.clone(),
        shown,
    )
}

/// A link, a folder or a missing path keys nothing and says why (a link's name could exclude a regular file that
/// differs only by case); a regular file keys as before. Deterministic: the leaf kind is injected.
#[test]
fn a_picked_link_or_folder_or_missing_path_excludes_nothing() {
    for kind in [LeafKind::Link, LeafKind::Folder, LeafKind::Missing] {
        let (note, files, shown) = pick_leaf("Meshes/A.NIF", Some(kind));
        assert_eq!(note.as_deref(), Some(NOT_A_FILE_PICK), "{kind:?}");
        assert!(files.is_empty(), "{kind:?}: {files:?}");
        assert!(shown, "{kind:?}: the warning is on screen");
    }
    let (note, files, _) = pick_leaf("Meshes/A.NIF", Some(LeafKind::File));
    assert_eq!((note, files), (None, vec!["meshes\\a.nif".to_string()]));
    let (note, files, _) = pick_leaf("Meshes/gone.nif", None);
    assert_eq!(note.as_deref(), Some(NOT_A_FILE_PICK));
    assert!(files.is_empty());
    let (note, files, _) = pick_leaf("Meshes/Sub", None);
    assert_eq!(note.as_deref(), Some(NOT_A_FILE_PICK));
    assert!(files.is_empty());
}

/// A link picked as `Meshes/a.nif` keys nothing, and Create still stores the regular `Meshes/A.NIF` beside it.
#[test]
fn a_picked_link_leaves_its_case_twin_in_the_archive() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Textures");
    let p = input.join("Meshes").join("A.NIF");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"a").unwrap();
    let (mut h, dest) = create_tab(&fx, &input);
    h.state_mut().leaf_kind = Some(LeafKind::Link);
    dialogs(h.state(), vec![Some(input.join("Meshes").join("a.nif"))]);
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    assert!(h.state().create.exclude_files.is_empty());
    run_create(&mut h);
    create_ok(h.state());
    let archive = vfs::archive::Archive::open(&dest.join("Textures.bsa")).unwrap();
    let names: Vec<_> = (0..archive.items().len())
        .map(|i| archive.stored_name(i))
        .collect();
    assert_eq!(names, ["meshes\\a.nif"]);
}

/// An AF_UNIX socket at `path`: a reparse point that `symlink_metadata` calls a file.
#[cfg(windows)]
fn unix_socket(path: &std::path::Path) {
    use windows_sys::Win32::Networking::WinSock as ws;
    let name = path.to_str().expect("a UTF-8 path").as_bytes();
    let mut addr = ws::SOCKADDR_UN {
        sun_family: ws::AF_UNIX,
        sun_path: [0; 108],
    };
    assert!(name.len() < addr.sun_path.len(), "{path:?} is too long");
    for (to, from) in addr.sun_path.iter_mut().zip(name) {
        *to = *from as _;
    }
    // SAFETY: `data` and `addr` are live and of the sizes passed; the socket is closed before it goes.
    unsafe {
        let mut data = std::mem::zeroed();
        assert_eq!(ws::WSAStartup(0x202, &mut data), 0, "WSAStartup");
        let s = ws::socket(ws::AF_UNIX.into(), ws::SOCK_STREAM, 0);
        assert_ne!(s, ws::INVALID_SOCKET, "socket");
        let size = std::mem::size_of_val(&addr) as i32;
        let bound = ws::bind(s, std::ptr::from_ref(&addr).cast(), size);
        assert_eq!(bound, 0, "bind: {}", ws::WSAGetLastError());
        ws::closesocket(s);
    }
}

/// L204: a picked socket keys nothing, as a link does.
#[cfg(windows)]
#[test]
fn a_picked_socket_excludes_nothing() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Textures");
    std::fs::create_dir_all(input.join("Meshes")).unwrap();
    let socket = input.join("Meshes").join("s.sock");
    unix_socket(&socket);
    let (mut h, _dest) = create_tab(&fx, &input);
    dialogs(h.state(), vec![Some(socket)]);
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    assert_eq!(h.state().exclude_note.as_deref(), Some(NOT_A_FILE_PICK));
    assert!(h.state().create.exclude_files.is_empty());
}

/// The walk skips a socket as it skips a link, so a Create over a folder that holds one goes through.
#[cfg(windows)]
#[test]
fn a_socket_in_the_folder_does_not_stop_create() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Textures");
    let meshes = input.join("Meshes");
    std::fs::create_dir_all(&meshes).unwrap();
    std::fs::write(meshes.join("a.nif"), b"a").unwrap();
    unix_socket(&meshes.join("s.sock"));
    let (mut h, dest) = create_tab(&fx, &input);
    run_create(&mut h);
    create_ok(h.state());
    let archive = vfs::archive::Archive::open(&dest.join("Textures.bsa")).unwrap();
    let names: Vec<_> = (0..archive.items().len())
        .map(|i| archive.stored_name(i))
        .collect();
    assert_eq!(names, ["meshes\\a.nif"]);
}

/// The same with a real file symlink; skips, saying why, where the runner cannot make one.
#[test]
fn a_picked_real_file_link_excludes_nothing() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Textures");
    let meshes = input.join("Meshes");
    std::fs::create_dir_all(&meshes).unwrap();
    std::fs::write(meshes.join("real.nif"), b"a").unwrap();
    let link = meshes.join("link.nif");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(meshes.join("real.nif"), &link);
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(meshes.join("real.nif"), &link);
    if let Err(e) = made {
        eprintln!("skipped: this runner cannot make a file symlink ({e})");
        return;
    }
    let (mut h, _dest) = create_tab(&fx, &input);
    dialogs(h.state(), vec![Some(link)]);
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    assert!(h.state().create.exclude_files.is_empty());
    h.get_by_label(NOT_A_FILE_PICK);
}

#[test]
fn picks_last_one_run() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    dialogs(
        h.state(),
        vec![Some(input.join("meshes").join("a").join("one.nif"))],
    );
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    assert_eq!(h.state().create.exclude_files, ["meshes\\a\\one.nif"]);
    run_create(&mut h);
    assert!(
        h.state().create.exclude_files.is_empty(),
        "the run took the list"
    );
    let r = create_ok(h.state());
    assert_eq!(excluded_rows(r), ["meshes\\a\\one.nif"]);
    assert_eq!(summary(r), mymod_only(6, 2, 4));
    h.get_by_label("meshes\\a\\one.nif (excluded)");
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run();
    h.state_mut().create.dest = Some(fx.dir.path().join("second-out"));
    run_create(&mut h);
    let r = create_ok(h.state());
    assert!(excluded_rows(r).is_empty());
    assert_eq!(summary(r), mymod_only(7, 3, 4));
}

/// Note IW1: a Leave-out line that ends in a separator names the folder.
#[test]
fn a_leave_out_line_with_a_trailing_separator_leaves_the_folder_out() {
    let fx = Fx::new();
    let input = fx.dir.path().join("MyMod");
    for rel in ["scripts/a.pex", "meshes/a.nif"] {
        let p = input.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"fixture").unwrap();
    }
    let dest = fx.dir.path().join("out");
    let path = fx.dir.path().join("gui.toml");
    let mut h = app_create(&path, &input, &dest);
    retype(
        &mut h,
        Role::MultilineTextInput,
        EXCLUDE_NAME,
        &["scripts\\"],
    );
    wait(&mut h, "the count", ready);
    assert_eq!(off(&h, CREATE_BUTTON), None);
    run_create(&mut h);
    let archive = vfs::archive::Archive::open(&dest.join("MyMod.bsa")).unwrap();
    let names: Vec<_> = (0..archive.items().len())
        .map(|i| archive.stored_name(i))
        .collect();
    assert_eq!(names, ["meshes\\a.nif"]);
    h.get_by_label("scripts\\a.pex (excluded)");
}

#[test]
fn create_packs_an_exception_and_lists_the_excluded_file() {
    let fx = Fx::new();
    let input = fx.dir.path().join("MyMod");
    for rel in ["interface/menu.swf", "interface/keep.swf", "meshes/a.nif"] {
        let p = input.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"fixture").unwrap();
    }
    let dest = fx.dir.path().join("out");
    let path = fx.dir.path().join("gui.toml");
    let mut h = app_create(&path, &input, &dest);
    retype(&mut h, Role::MultilineTextInput, EXCLUDE_NAME, &["*.swf"]);
    retype(
        &mut h,
        Role::MultilineTextInput,
        EXCEPT_NAME,
        &["interface\\keep.swf"],
    );
    wait(&mut h, "the count", ready);
    run_create(&mut h);
    let archive = vfs::archive::Archive::open(&dest.join("MyMod.bsa")).unwrap();
    let names: BTreeSet<_> = (0..archive.items().len())
        .map(|i| archive.stored_name(i))
        .collect();
    assert_eq!(
        names,
        BTreeSet::from(["interface\\keep.swf".into(), "meshes\\a.nif".into()])
    );
    h.get_by_label("interface\\menu.swf (excluded)");
}

#[test]
fn choosing_the_same_folder_keeps_the_picked_file() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    let key = "meshes\\a\\one.nif";
    dialogs(h.state(), vec![Some(input.join(key)), Some(input.clone())]);
    leave_out_file(&mut h);
    answered(&mut h);
    h.get_by_label(key);
    h.get_by_role_and_label(Role::Button, "Choose the folder to pack")
        .click();
    answered(&mut h);
    let row_remains = h.query_by_label(key).is_some();
    let release = held_create(&mut h, hold_page);
    let Job::Creating { options, .. } = &h.state().job else {
        panic!("the create is not running");
    };
    assert_eq!(options.exclude_files, [key]);
    assert!(
        row_remains,
        "the picked file should still be shown after reselecting the folder"
    );
    release.send(()).unwrap();
    wait(&mut h, "the create", created);
}

#[test]
#[cfg(windows)]
fn replacing_a_junction_spelling_keeps_picks_and_accepts_real_paths() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let alias = fx.dir.path().join("Alias");
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&alias)
        .arg(&input)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let (mut h, _dest) = create_tab(&fx, &alias);
    let first = r"meshes\a\one.nif";
    let second = r"meshes\a\two.nif";
    dialogs(
        h.state(),
        vec![
            Some(alias.join(first)),
            Some(input.clone()),
            Some(input.join(second)),
        ],
    );
    leave_out_file(&mut h);
    answered(&mut h);
    assert_eq!(h.state().create.exclude_files, [first]);
    h.get_by_role_and_label(Role::Button, "Choose the folder to pack")
        .click();
    answered(&mut h);
    assert_eq!(
        h.state().create.input.as_deref(),
        Some(input.as_path()),
        "choosing the real folder must store its path"
    );
    leave_out_file(&mut h);
    answered(&mut h);
    assert_eq!(h.state().create.exclude_files, [first, second]);
}

#[test]
fn a_bad_rule_turns_create_off() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    assert_eq!(off(&h, CREATE_BUTTON), None);
    let why = vfs::archive::check_exclude("\\").unwrap_err();
    for name in [EXCLUDE_NAME, EXCEPT_NAME] {
        retype(&mut h, Role::MultilineTextInput, name, &["*.psd", "\\"]);
        assert_eq!(
            off(&h, CREATE_BUTTON).as_deref(),
            Some(why.as_str()),
            "{name}"
        );
        h.get_by_label(&why);
        retype(&mut h, Role::MultilineTextInput, name, &[""]);
        assert_eq!(off(&h, CREATE_BUTTON), None, "{name}");
        assert!(h.query_by_label(&why).is_none(), "{name}");
    }
}

#[test]
fn a_picked_file_row_says_when_an_exception_matches_it() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    dialogs(
        h.state(),
        vec![Some(input.join("interface").join("menu.swf"))],
    );
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    assert!(h.query_by_label(EXCEPTED).is_none());
    retype(&mut h, Role::MultilineTextInput, EXCEPT_NAME, &["*.SWF"]);
    h.get_by_label(EXCEPTED);
    wait(&mut h, "the count", ready);
    run_create(&mut h);
    let r = create_ok(h.state());
    assert_eq!(excluded_rows(r), ["interface\\menu.swf"]);
}

/// The picked files belong to the folder they were picked in; an answer for the old draft adds nothing, even for a
/// file below the new folder.
#[test]
fn choosing_another_folder_clears_the_picked_files() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    let one = input.join("meshes").join("a").join("one.nif");
    let two = input.join("meshes").join("a").join("two.nif");
    dialogs(h.state(), vec![Some(one.clone()), Some(two)]);
    for _ in 0..2 {
        leave_out_file(&mut h);
        answered(&mut h);
        h.run();
    }
    assert_eq!(h.state().create.exclude_files.len(), 2);
    let (_d, gate) = gated_dialogs(h.state(), vec![Some(one)]);
    leave_out_file(&mut h);
    h.run();
    assert!(h.state().picker.busy(), "premise: the third pick is open");
    // The fixture's folder holds `MyMod`, so the late answer is below the new folder too.
    h.state_mut().set_create_input(fx.dir.path().to_path_buf());
    h.run();
    assert!(h.state().create.exclude_files.is_empty());
    assert!(h.query_by_label_contains("Stop leaving out").is_none());
    gate.send(()).unwrap();
    answered(&mut h);
    h.run_steps(3);
    assert!(
        h.state().create.exclude_files.is_empty(),
        "the old draft's answer"
    );
}

// ---- The rules in gui.toml, through the app (`save_settings` is `AppModel`'s) ----

type Ha = Harness<'static, SdcApp>;

impl Page for SdcApp {
    fn page(&self) -> &ArchivesModel {
        &self.archives
    }
}

/// The app on the `gui.toml` at `path` (read as `main` reads it), in Archives' Create tab.
fn app_on(path: &Path) -> Ha {
    app_with(model_on(path))
}

/// The app model on the `gui.toml` at `path`.
fn model_on(path: &Path) -> sdc_gui::model::AppModel {
    let (settings, _) = GuiSettings::load(path);
    sdc_gui::model::AppModel::new(
        settings,
        Some(path.to_path_buf()),
        Arc::new(engine::session::Session::new().unwrap()),
    )
}

/// `app_on` for a model the test set up first (a project open, a drawer shown).
fn app_with(m: sdc_gui::model::AppModel) -> Ha {
    let mut app = SdcApp::new(m);
    app.meshes.procs = sdc_gui::model::meshes::no_procs;
    let mut frame = eframe::Frame::_new_kittest();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            move |ui, app: &mut SdcApp| eframe::App::ui(app, ui, &mut frame),
            app,
        );
    sdc_gui::ui::header::set_archives_view(&h.ctx, true);
    h.state_mut().archives.set_tab(PageTab::Create);
    h.run_steps(3);
    h
}

/// `app_on` with `input` and `dest` chosen.
fn app_create(path: &Path, input: &Path, dest: &Path) -> Ha {
    let mut h = app_on(path);
    let a = &mut h.state_mut().archives;
    a.set_create_input(input.to_path_buf());
    a.create.dest = Some(dest.to_path_buf());
    h.run_steps(3);
    wait(&mut h, "the count", count_done);
    h
}

fn saved(path: &Path) -> GuiSettings {
    let (s, error) = GuiSettings::load(path);
    assert_eq!(error, None);
    s
}

fn rules(exclude: &[&str], except: &[&str]) -> ArchivesSettings {
    ArchivesSettings {
        exclude: exclude.iter().map(|s| s.to_string()).collect(),
        exclude_except: except.iter().map(|s| s.to_string()).collect(),
        ..ArchivesSettings::default()
    }
}

#[test]
fn exclude_rules_are_remembered() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let dest = fx.dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("MyMod.bsa"), b"foreign").unwrap();
    let path = fx.dir.path().join("gui.toml");
    let mut h = app_create(&path, &input, &dest);
    retype(
        &mut h,
        Role::MultilineTextInput,
        EXCLUDE_NAME,
        &["*.psd", "", "  source\\**  "],
    );
    retype(
        &mut h,
        Role::MultilineTextInput,
        EXCEPT_NAME,
        &["keep.json"],
    );
    wait(&mut h, "the count", ready);
    start_and_wait_for_question(&mut h);
    h.get_by_role_and_label(Role::Button, DONT_REPLACE).click();
    wait(&mut h, "the decline", created);
    assert!(matches!(
        create_err(&h.state().archives),
        CreateFailure::Declined(_)
    ));
    assert_eq!(
        saved(&path).archives,
        rules(&["*.psd", "source\\**"], &["keep.json"])
    );
    drop(h);
    let mut h = app_on(&path);
    ensure_options(&mut h);
    let c = &h.state().archives.create;
    assert_eq!(
        (c.exclude_text.as_str(), c.except_text.as_str()),
        ("*.psd\nsource\\**", "keep.json")
    );
    let shown = |name| {
        h.get_by_role_and_label(Role::MultilineTextInput, name)
            .value()
            .unwrap_or_default()
    };
    assert_eq!(
        (shown(EXCLUDE_NAME), shown(EXCEPT_NAME)),
        ("*.psd\nsource\\**".into(), "keep.json".into())
    );
}

#[test]
fn an_older_settings_file_loads_empty_lists() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let dest = fx.dir.path().join("out");
    let path = fx.dir.path().join("gui.toml");
    std::fs::write(&path, "recent = ['D:\\Mods\\Old']\n").unwrap();
    let mut h = app_create(&path, &input, &dest);
    ensure_options(&mut h);
    for name in [EXCLUDE_NAME, EXCEPT_NAME] {
        let v = h
            .get_by_role_and_label(Role::MultilineTextInput, name)
            .value()
            .unwrap_or_default();
        assert_eq!(v, "", "{name}");
    }
    retype(&mut h, Role::MultilineTextInput, EXCLUDE_NAME, &["*.psd"]);
    wait(&mut h, "the count", ready);
    run_create(&mut h);
    create_ok(&h.state().archives);
    let s = saved(&path);
    assert_eq!(s.recent, [PathBuf::from("D:\\Mods\\Old")]);
    assert_eq!(s.archives, rules(&["*.psd"], &[]));
}

/// Models A and B on one `gui.toml`: B saves a recent folder, then A's Create saves its rules; the file keeps both.
#[test]
fn two_windows_keep_each_others_other_fields() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let dest = fx.dir.path().join("out");
    let path = fx.dir.path().join("gui.toml");
    GuiSettings::default().save(&path).unwrap();
    let mut a = app_create(&path, &input, &dest);
    let mut b = sdc_gui::model::AppModel::new(
        GuiSettings::load(&path).0,
        Some(path.clone()),
        Arc::new(engine::session::Session::new().unwrap()),
    );
    b.settings.push_recent(PathBuf::from("D:\\Mods\\FromB"));
    b.save_settings();
    retype(&mut a, Role::MultilineTextInput, EXCLUDE_NAME, &["*.psd"]);
    retype(
        &mut a,
        Role::MultilineTextInput,
        EXCEPT_NAME,
        &["keep.json"],
    );
    wait(&mut a, "the count", ready);
    run_create(&mut a);
    let s = saved(&path);
    assert_eq!(s.recent, [PathBuf::from("D:\\Mods\\FromB")]);
    assert_eq!(s.archives, rules(&["*.psd"], &["keep.json"]));
}

#[test]
fn a_create_keeps_another_windows_rules_when_its_boxes_are_untouched() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let path = fx.dir.path().join("gui.toml");
    GuiSettings::default().save(&path).unwrap();
    let mut a = app_create(&path, &input, &fx.dir.path().join("out-a"));
    let mut b = app_create(&path, &input, &fx.dir.path().join("out-b"));
    retype(&mut a, Role::MultilineTextInput, EXCLUDE_NAME, &["*.psd"]);
    retype(&mut a, Role::MultilineTextInput, EXCEPT_NAME, &["keep.psd"]);
    wait(&mut a, "the count", ready);
    run_create(&mut a);
    let expected = rules(&["*.psd"], &["keep.psd"]);
    assert_eq!(saved(&path).archives, expected);

    let b_model = &mut b.state_mut().model;
    b_model
        .settings
        .push_recent(PathBuf::from("D:\\Mods\\FromB"));
    b_model.save_settings();
    assert_eq!(b_model.settings.archives, expected);
    let release = held_create(&mut b, |app: &mut SdcApp, hold| {
        hold_page(&mut app.archives, hold)
    });
    assert_eq!(saved(&path).archives, expected, "B never edited the boxes");
    let Job::Creating { options, .. } = &b.state().archives.job else {
        panic!("the create is not running");
    };
    assert_eq!(options.exclude, ["*.psd"]);
    assert_eq!(options.exclude_except, ["keep.psd"]);
    release.send(()).unwrap();
    wait(&mut b, "the create", created);

    // tC6-r1 I1: B changes both rules; A types its leave-out rule away and back to the text it saved (the merge base
    // too) and leaves its still-pack box alone.
    let b_rules = |b: &mut Ha, exclude: &[&str], except: &[&str]| {
        let m = &mut b.state_mut().model;
        m.settings.archives.exclude = exclude.iter().map(|s| s.to_string()).collect();
        m.settings.archives.exclude_except = except.iter().map(|s| s.to_string()).collect();
        m.save_settings();
    };
    b_rules(&mut b, &["*.tga"], &["*.dds"]);
    assert_eq!(
        saved(&path).archives,
        rules(&["*.tga"], &["*.dds"]),
        "premise"
    );
    retype(&mut a, Role::MultilineTextInput, EXCLUDE_NAME, &["*.bmp"]);
    retype(&mut a, Role::MultilineTextInput, EXCLUDE_NAME, &["*.psd"]);
    let held_options = |a: &mut Ha, dest: &str| {
        set_dest(a, fx.dir.path().join(dest));
        let release = held_create(a, |app: &mut SdcApp, hold| {
            hold_page(&mut app.archives, hold)
        });
        let Job::Creating { options, .. } = &a.state().archives.job else {
            panic!("the create is not running");
        };
        let ran = (options.exclude.clone(), options.exclude_except.clone());
        release.send(()).unwrap();
        wait(a, "the create", created);
        ran
    };
    let ran = held_options(&mut a, "out-a2");
    let mine = rules(&["*.psd"], &["*.dds"]);
    assert_eq!(
        saved(&path).archives,
        mine,
        "A's edit wins; B's rule stays in A's untouched box"
    );
    assert_eq!(ran, (mine.exclude.clone(), mine.exclude_except.clone()));

    // A7: that save took A's edit, so A's next Create, with the box untouched since, takes B's newer rule.
    b_rules(&mut b, &["*.png"], &["*.dds"]);
    let ran = held_options(&mut a, "out-a3");
    let theirs = rules(&["*.png"], &["*.dds"]);
    assert_eq!(
        saved(&path).archives,
        theirs,
        "A's saved edit is not an edit any more"
    );
    assert_eq!(ran, (theirs.exclude.clone(), theirs.exclude_except.clone()));
}

/// Points the app's Create at a fresh destination, where a run asks no replacement question.
fn set_dest(h: &mut Ha, dest: PathBuf) {
    h.state_mut().archives.create.dest = Some(dest);
    h.run_steps(3);
    wait(h, "the count", count_done);
}

/// tC6-r1 I1: a box typed empty again is an edit, and its empty list wins over another window's rules.
#[test]
fn an_emptied_rule_box_wins_over_another_windows_rules() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let path = fx.dir.path().join("gui.toml");
    GuiSettings::default().save(&path).unwrap();
    let mut a = app_create(&path, &input, &fx.dir.path().join("out"));
    let mut b = model_on(&path);
    b.settings.archives = rules(&["*.tga"], &["*.dds"]);
    b.save_settings();
    retype(&mut a, Role::MultilineTextInput, EXCLUDE_NAME, &["*.psd"]);
    retype(&mut a, Role::MultilineTextInput, EXCLUDE_NAME, &[]);
    wait(&mut a, "the count", ready);
    let release = held_create(&mut a, |app: &mut SdcApp, hold| {
        hold_page(&mut app.archives, hold)
    });
    assert_eq!(saved(&path).archives, rules(&[], &["*.dds"]));
    let Job::Creating { options, .. } = &a.state().archives.job else {
        panic!("the create is not running");
    };
    assert!(options.exclude.is_empty(), "{:?}", options.exclude);
    assert_eq!(options.exclude_except, ["*.dds"]);
    release.send(()).unwrap();
    wait(&mut a, "the create", created);
}

/// How the warning of a Create that a saved rule stopped starts.
const CREATE_REFUSED: &str = "Create did not start";

/// tC6-r1 m1: a rule Create refuses, saved by another window in a box this one left alone, stops the Create before
/// `gui.toml` is written, and says so; this window's edit is kept for the next Create.
#[test]
fn a_refused_rule_from_another_window_writes_nothing() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let path = fx.dir.path().join("gui.toml");
    GuiSettings::default().save(&path).unwrap();
    let mut a = app_create(&path, &input, &fx.dir.path().join("out"));
    let mut b = model_on(&path);
    b.settings.archives = rules(&["*.tga"], &["a**b"]);
    b.save_settings();
    assert_eq!(saved(&path).archives.exclude_except, ["a**b"], "premise");
    retype(&mut a, Role::MultilineTextInput, EXCLUDE_NAME, &["*.psd"]);
    wait(&mut a, "the count", ready);
    let before = std::fs::read(&path).unwrap();
    a.get_by_role_and_label(Role::Button, CREATE_BUTTON).click();
    a.run_steps(3);
    assert!(
        std::fs::read(&path).unwrap() == before,
        "gui.toml was written"
    );
    // A pin: the run's own check refused the copied rule before this change too.
    assert!(
        matches!(a.state().archives.job, Job::Idle),
        "a pack started"
    );
    // A Label's text is its AccessKit value.
    let shown = a
        .get_by_label_contains(CREATE_REFUSED)
        .accesskit_node()
        .value()
        .unwrap_or_default();
    assert!(
        shown.contains("\"But still pack\"") && shown.contains("\"a**b\""),
        "{shown}"
    );
    // A8: the refused Create's edit stays out of the window's settings, so a later unrelated save does not publish it.
    let a_model = &mut a.state_mut().model;
    a_model
        .settings
        .push_recent(PathBuf::from("D:\\Mods\\FromA"));
    a_model.save_settings();
    assert_eq!(saved(&path).archives, rules(&["*.tga"], &["a**b"]));

    // B saves a rule Create takes; A's edit, kept through the refusal, still wins.
    b.settings.archives.exclude_except = vec!["keep.psd".into()];
    b.save_settings();
    let release = held_create(&mut a, |app: &mut SdcApp, hold| {
        hold_page(&mut app.archives, hold)
    });
    assert_eq!(saved(&path).archives, rules(&["*.psd"], &["keep.psd"]));
    let Job::Creating { options, .. } = &a.state().archives.job else {
        panic!("the create is not running");
    };
    assert_eq!(options.exclude, ["*.psd"]);
    assert_eq!(options.exclude_except, ["keep.psd"]);
    release.send(()).unwrap();
    wait(&mut a, "the create", created);
}

/// tC6-r1 m1: the same refusal when the rule sits in "Leave out" and this window edited only "But still pack".
#[test]
fn a_refused_leave_out_rule_from_another_window_writes_nothing() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let path = fx.dir.path().join("gui.toml");
    GuiSettings::default().save(&path).unwrap();
    let mut a = app_create(&path, &input, &fx.dir.path().join("out"));
    let mut b = model_on(&path);
    b.settings.archives = rules(&["a**b"], &["*.tga"]);
    b.save_settings();
    assert_eq!(saved(&path).archives.exclude, ["a**b"], "premise");
    retype(&mut a, Role::MultilineTextInput, EXCEPT_NAME, &["*.psd"]);
    wait(&mut a, "the count", ready);
    let before = std::fs::read(&path).unwrap();
    a.get_by_role_and_label(Role::Button, CREATE_BUTTON).click();
    a.run_steps(3);
    assert!(
        std::fs::read(&path).unwrap() == before,
        "gui.toml was written"
    );
    assert!(
        matches!(a.state().archives.job, Job::Idle),
        "a pack started"
    );
    let shown = a
        .get_by_label_contains(CREATE_REFUSED)
        .accesskit_node()
        .value()
        .unwrap_or_default();
    assert!(
        shown.contains("\"Leave out\"") && shown.contains("\"a**b\""),
        "{shown}"
    );
}

#[test]
fn an_unreadable_settings_file_is_kept_when_create_saves() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let dest = fx.dir.path().join("out");
    let path = fx.dir.path().join("gui.toml");
    let broken = b"this is = = not toml\n";
    std::fs::write(&path, broken).unwrap();
    let mut h = app_create(&path, &input, &dest);
    retype(&mut h, Role::MultilineTextInput, EXCLUDE_NAME, &["*.psd"]);
    wait(&mut h, "the count", ready);
    run_create(&mut h);
    assert_eq!(
        std::fs::read(path.with_extension("toml.bad")).unwrap(),
        broken
    );
    assert_eq!(saved(&path).archives, rules(&["*.psd"], &[]));
    assert!(h.state().model.messages.entries().any(|e| e
        .text
        .starts_with("gui.toml: it could not be read, so it was kept as ")));
}

/// A start the tab refuses (here a bad size) writes nothing, even when the request reaches the app.
#[test]
fn a_refused_start_writes_no_settings() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let dest = fx.dir.path().join("out");
    let path = fx.dir.path().join("gui.toml");
    GuiSettings::default().save(&path).unwrap();
    let mut h = app_create(&path, &input, &dest);
    retype(&mut h, Role::MultilineTextInput, EXCLUDE_NAME, &["*.psd"]);
    retype(&mut h, Role::TextInput, SIZE_FIELD, &["abc"]);
    assert_eq!(off(&h, CREATE_BUTTON).as_deref(), Some(SIZE_FORMAT));
    let stamp = |p: &Path| {
        (
            std::fs::read(p).unwrap(),
            std::fs::metadata(p).unwrap().modified().unwrap(),
        )
    };
    let before = stamp(&path);
    h.state_mut().archives.create_request = true;
    h.run_steps(3);
    assert!(!h.state().archives.create_request, "the request was taken");
    assert!(matches!(h.state().archives.job, Job::Idle));
    assert!(stamp(&path) == before, "gui.toml was written");
}

#[test]
fn picked_files_are_excluded_and_not_remembered() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let dest = fx.dir.path().join("out");
    let outside = fx.dir.path().join("notes.txt");
    std::fs::write(&outside, b"n").unwrap();
    let one = input.join("meshes").join("a").join("one.nif");
    let path = fx.dir.path().join("gui.toml");
    let mut h = app_create(&path, &input, &dest);
    dialogs(
        &h.state().archives,
        vec![Some(one.clone()), Some(outside), None],
    );
    let pick = |h: &mut Ha| {
        leave_out_file(h);
        answered(h);
        h.run_steps(3);
    };
    pick(&mut h);
    pick(&mut h);
    assert_eq!(
        h.state().archives.create.exclude_files,
        ["meshes\\a\\one.nif"]
    );
    h.get_by_label(OUTSIDE_INPUT);
    // A cancelled pick.
    pick(&mut h);
    assert_eq!(
        h.state().archives.create.exclude_files,
        ["meshes\\a\\one.nif"]
    );
    h.get_by_label(OUTSIDE_INPUT);
    let release = held_create(&mut h, |a: &mut SdcApp, hold| {
        a.archives.hold_after_first_file = Some(hold)
    });
    match &h.state().archives.job {
        Job::Creating { options, .. } => assert_eq!(options.exclude_files, ["meshes\\a\\one.nif"]),
        _ => panic!("the create is not running"),
    }
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("[archives]") && !text.contains("one.nif"),
        "{text}"
    );
    release.send(()).unwrap();
    wait(&mut h, "the create", created);
    assert_eq!(
        excluded_rows(create_ok(&h.state().archives)),
        ["meshes\\a\\one.nif"]
    );
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run_steps(3);
    // On the next draft: picked again, then removed.
    dialogs(&h.state().archives, vec![Some(one)]);
    pick(&mut h);
    h.get_by_role_and_label(Role::Button, "Stop leaving out meshes\\a\\one.nif")
        .click();
    h.run_steps(3);
    assert!(h.state().archives.create.exclude_files.is_empty());
}

// ---- Note IM7: the Create survey's lifecycle ----

use sdc_gui::model::archives::SurveyShown;

/// `<fx>\Counted`: a.psd, b.nif, c.nif and d.nif in `meshes` (a file at the top is never matched by a rule).
fn counted(fx: &Fx) -> PathBuf {
    let p = fx.dir.path().join("Counted");
    std::fs::create_dir_all(p.join("meshes")).unwrap();
    for f in ["a.psd", "b.nif", "c.nif", "d.nif"] {
        std::fs::write(p.join("meshes").join(f), b"x").unwrap();
    }
    p
}

/// The pairs of the survey's Exclude hits, when it is ready.
fn exclude_hits(m: &ArchivesModel) -> Option<Vec<(String, usize)>> {
    match m.survey_shown() {
        SurveyShown::Ready(s) => Some(
            s.hits
                .exclude
                .iter()
                .map(|h| (h.rule.clone(), h.files))
                .collect(),
        ),
        _ => None,
    }
}

/// The worker has made its first progress call and is held there.
fn counting_started(m: &ArchivesModel) -> bool {
    matches!(m.survey_shown(), SurveyShown::Counting(n) if n > 0)
}

#[test]
fn a_newer_rule_text_wins_over_a_running_count() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &counted(&fx));
    wait(&mut h, "the count of no rules", ready);
    let (release, hold) = channel();
    h.state_mut().hold_survey = Some(hold);
    h.state_mut().create.exclude_text = "*.psd".into();
    wait(&mut h, "the held count", counting_started);
    h.state_mut().create.exclude_text = "*.nif".into();
    // The held worker finishes with the old rules' count while the new key starts.
    release.send(()).unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(
            !matches!(h.state().survey_shown(), SurveyShown::Ready(_)),
            "a count shows before the frame that sees the edit"
        );
        h.run_steps(1);
        match exclude_hits(h.state()) {
            Some(hits) => {
                assert_eq!(hits, [("*.nif".to_string(), 3)]);
                break;
            }
            None => assert!(Instant::now() < end, "the new count never landed"),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(h.state().surveys_started(), 3, "none, *.psd, *.nif");
}

#[test]
fn a_folder_that_cannot_be_counted_leaves_create_on() {
    let fx = Fx::new();
    let input = counted(&fx);
    let (mut h, _) = create_tab(&fx, &input);
    wait(&mut h, "the count of no rules", ready);
    std::fs::remove_dir_all(&input).unwrap();
    h.state_mut().create.exclude_text = "*.psd".into();
    wait(&mut h, "the failed count", |m| {
        matches!(m.survey_shown(), SurveyShown::Failed(_))
    });
    assert_eq!(h.state().create_off(), None);
    assert_eq!(h.state().surveys_started(), 2);
}

#[test]
fn a_folder_without_rules_is_counted() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &counted(&fx));
    wait(&mut h, "the count", ready);
    assert_eq!(h.state().surveys_started(), 1);
    // A line the grammar refuses is no rule: the key stays, so the count is not made again.
    h.state_mut().create.exclude_text = "a**b".into();
    h.run_steps(10);
    assert_eq!(h.state().surveys_started(), 1);
    assert!(ready(h.state()));
}

/// The outcome sentences under the Mod folder row and Output (Note IN17), and the colour of the first.
fn says(h: &H, text: &str) -> Option<egui::Color32> {
    h.get_by_label(text);
    text_color(h, text)
}

#[test]
fn a_root_only_folder_says_choose_another() {
    let fx = Fx::new();
    let input = fx.dir.path().join("RootOnly");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(input.join("readme.txt"), b"x").unwrap();
    let (mut h, _) = create_tab(&fx, &input);
    wait(&mut h, "the count", ready);
    h.run();
    let warn = h.ctx.global_style().visuals.warn_fg_color;
    assert_eq!(
        says(
            &h,
            "Nothing to pack. This folder has no sub-folders with files - choose the folder that holds meshes, textures and so on."
        ),
        Some(warn)
    );
    assert!(h.query_by_label_contains("can be packed").is_none());
}

#[test]
fn an_all_excluded_folder_says_left_out() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &rules_mod(&fx));
    {
        let c = &mut h.state_mut().create;
        c.exclude_text = "*.psd".into();
        c.exclude_files = [
            r"meshes\arch\wall.nif",
            r"meshes\arch\other.nif",
            r"scripts\a.pex",
            r"source\keep.txt",
        ]
        .map(String::from)
        .to_vec();
    }
    wait(&mut h, "the count", ready);
    h.run();
    let warn = h.ctx.global_style().visuals.warn_fg_color;
    assert_eq!(
        says(
            &h,
            "Nothing to pack: every file is left out (2 by patterns, 4 by hand)."
        ),
        Some(warn)
    );
}

#[test]
fn an_all_refused_folder_says_cannot_be_packed() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Refused");
    let name = "\u{dc}n\u{ef}c\u{f6}d\u{e9}.dds";
    std::fs::create_dir_all(input.join("textures")).unwrap();
    std::fs::write(input.join("textures").join(name), b"x").unwrap();
    let (mut h, _) = create_tab(&fx, &input);
    wait(&mut h, "the count", ready);
    h.run();
    let warn = h.ctx.global_style().visuals.warn_fg_color;
    assert_eq!(
        says(&h, "Nothing to pack: every file cannot be packed (1)."),
        Some(warn)
    );
}

/// What a ready count of `rules_mod` says, and the line under Output when files are left out.
#[test]
fn a_ready_count_says_what_the_folder_holds_and_what_is_left_out() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &rules_mod(&fx));
    wait(&mut h, "the count", ready);
    h.run();
    let weak = h.ctx.global_style().visuals.weak_text_color();
    assert_eq!(
        says(
            &h,
            "6 files can be packed, in meshes, source, scripts and 1 more"
        ),
        Some(weak)
    );
    assert!(h.query_by_label_contains("left out").is_none());
    {
        let c = &mut h.state_mut().create;
        c.exclude_text = "*.psd".into();
        c.exclude_files = vec![r"scripts\a.pex".into()];
    }
    wait(&mut h, "the new count", ready);
    h.run();
    h.get_by_label("3 files can be packed, in meshes, source");
    h.get_by_label("2 files left out by your patterns · 1 left out by hand");
    let root = fx.dir.path().join("OneRoot");
    std::fs::create_dir_all(root.join("meshes")).unwrap();
    std::fs::write(root.join("meshes").join("a.nif"), b"x").unwrap();
    std::fs::write(root.join("readme.txt"), b"x").unwrap();
    {
        let c = &mut h.state_mut().create;
        c.exclude_text.clear();
        c.exclude_files.clear();
    }
    h.state_mut().set_create_input(root);
    wait(&mut h, "the third count", ready);
    h.run();
    h.get_by_label("1 file can be packed, in meshes · 1 file directly in the folder is not packed");
}

#[test]
fn the_count_runs_off_the_ui_thread() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let (release, hold) = channel();
    let mut h = harness(ArchivesModel::default());
    {
        let m = h.state_mut();
        m.hold_survey = Some(hold);
        // The worker panics when it runs on this thread, instead of blocking the frames in its hold.
        m.survey_not_on = Some(std::thread::current().id());
        m.set_tab(PageTab::Create);
        m.set_create_input(rules_mod(&fx));
        m.create.dest = Some(dest);
    }
    wait(&mut h, "the held count", counting_started);
    h.run_steps(10);
    h.get_by_label_contains("Counting the files…");
    assert_eq!(h.state().create_off(), None, "Create stays usable");
    assert!(!ready(h.state()));
    release.send(()).unwrap();
    wait(&mut h, "the count", ready);
    h.run();
    h.get_by_label("6 files can be packed, in meshes, source, scripts and 1 more");
    assert!(h.query_by_label_contains("Counting the files…").is_none());
}

#[test]
fn only_the_accepted_lines_are_counted() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &counted(&fx));
    h.state_mut().create.exclude_text = "*.psd\na**b".into();
    wait(&mut h, "the count", |m| exclude_hits(m).is_some());
    assert_eq!(
        exclude_hits(h.state()),
        Some(vec![("*.psd".to_string(), 1)])
    );
    assert!(
        h.state().create_off().is_some(),
        "the bad line still blocks Create"
    );
}

#[test]
fn a_create_start_cancels_the_survey() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &counted(&fx));
    let (release, hold) = channel();
    let (exited, exit) = channel();
    h.state_mut().hold_survey = Some(hold);
    h.state_mut().survey_exited = Some(exited);
    h.state_mut().create.exclude_text = "*.psd".into();
    wait(&mut h, "the held count", counting_started);
    let started = h.state().surveys_started();
    // Create is held at its first progress event, so the checks below run while it is certainly running.
    let go = held_create(&mut h, hold_page);
    exit.recv_timeout(Duration::from_secs(5))
        .expect("the count ends when Create starts");
    h.run_steps(3);
    assert!(h.state().job_running());
    assert!(matches!(h.state().survey_shown(), SurveyShown::Off));
    assert_eq!(h.state().surveys_started(), started);
    // Letting the held count go changes nothing: its result is not shown.
    drop(release);
    h.run_steps(3);
    assert!(matches!(h.state().survey_shown(), SurveyShown::Off));
    assert_eq!(h.state().surveys_started(), started);
    go.send(()).unwrap();
    wait(&mut h, "the create", created);
}

#[test]
fn counting_keeps_frames_coming() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &counted(&fx));
    let (_release, hold) = channel();
    h.state_mut().hold_survey = Some(hold);
    h.state_mut().create.exclude_text = "*.psd".into();
    wait(&mut h, "the held count", counting_started);
    assert!(h.state().busy());
}

#[test]
fn dropping_the_page_while_counting_joins_the_survey() {
    let fx = Fx::new();
    let big = fx.dir.path().join("Big");
    std::fs::create_dir_all(&big).unwrap();
    for i in 0..2000 {
        std::fs::write(big.join(format!("f{i}.nif")), b"x").unwrap();
    }
    let dest = fx.dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let (_release, hold) = channel();
    let (exited, exit) = channel();
    let mut m = ArchivesModel::default();
    m.set_tab(PageTab::Create);
    m.set_create_input(big);
    m.create.dest = Some(dest);
    m.create.exclude_text = "*.psd".into();
    m.hold_survey = Some(hold);
    m.survey_exited = Some(exited);
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    m.survey_reads = Some(reads.clone());
    let end = Instant::now() + Duration::from_secs(30);
    // Held after its first progress call, 256 entries into the walk.
    while !matches!(m.survey_shown(), SurveyShown::Counting(256)) {
        assert!(Instant::now() < end, "the count never reached its hold");
        m.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(exit.try_recv().is_err(), "premise: the worker is mid-walk");
    let held_at = reads.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(held_at, 256, "premise: held after 256 entries");
    let (done, dropped) = channel();
    std::thread::spawn(move || {
        drop(m);
        let _ = done.send(());
    });
    dropped
        .recv_timeout(Duration::from_secs(5))
        .expect("the drop returns");
    assert!(
        exit.try_recv().is_ok(),
        "the worker ended before the join returned"
    );
    // The stop flag reached the walk: no entry was read after the drop began.
    assert_eq!(reads.load(std::sync::atomic::Ordering::Relaxed), held_at);
}

// ---- Note IM8: each rule's count under its box, and the run's diagnostics ----

use sdc_gui::model::archives::RuleRow;
use vfs::archive::{LeftOut, RuleKind};

/// `<fx>\Mixed`: two `.psd` files (one in `source`, one in `textures`), `source\keep.txt`, `meshes\arch\wall.nif` and
/// `meshes\arch\other.nif`, and a script.
fn rules_mod(fx: &Fx) -> PathBuf {
    let p = fx.dir.path().join("Mixed");
    for (f, body) in [
        (r"source\art.psd", "a"),
        (r"source\keep.txt", "k"),
        (r"textures\notes.psd", "n"),
        (r"meshes\arch\wall.nif", "w"),
        (r"meshes\arch\other.nif", "o"),
        (r"scripts\a.pex", "p"),
    ] {
        let path = p.join(f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    p
}

fn ready(m: &ArchivesModel) -> bool {
    matches!(m.survey_shown(), SurveyShown::Ready(_))
}

fn texts(rows: &[RuleRow]) -> Vec<&str> {
    rows.iter().map(|r| r.text.as_str()).collect()
}

#[test]
fn each_rule_says_how_many_files_it_leaves_out() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &rules_mod(&fx));
    ensure_options(&mut h);
    h.state_mut().create.exclude_text = "source\\**".into();
    h.state_mut().create.except_text = "source\\keep.txt".into();
    wait(&mut h, "the count", ready);
    let m = h.state();
    assert_eq!(
        texts(m.rule_rows(RuleKind::Exclude)),
        ["source\\** - 2 files"]
    );
    assert_eq!(
        texts(m.rule_rows(RuleKind::Except)),
        ["source\\keep.txt - 1 file packed anyway"]
    );
    h.get_by_label("source\\keep.txt - 1 file packed anyway");
    assert!(h.state().rule_status().is_none());
}

#[test]
fn an_invalid_line_shows_its_error_in_place() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &rules_mod(&fx));
    h.state_mut().create.exclude_text = "*.psd\n..\\x".into();
    wait(&mut h, "the count", ready);
    let m = h.state();
    assert_eq!(
        texts(m.rule_rows(RuleKind::Exclude)),
        ["*.psd - 2 files", "the rule \"..\\x\" has a . or .. part"]
    );
    assert!(m.rule_rows(RuleKind::Exclude)[1].warn);
    assert!(m.create_off().is_some());
    // The counts follow the accepted lines, not the typed positions: a bad line first shifts nothing.
    h.state_mut().create.exclude_text = "..\\x\n*.psd".into();
    wait(&mut h, "the count", ready);
    assert_eq!(
        texts(h.state().rule_rows(RuleKind::Exclude)),
        ["the rule \"..\\x\" has a . or .. part", "*.psd - 2 files"]
    );
}

#[test]
fn rows_without_a_destination_are_only_the_line_errors() {
    let fx = Fx::new();
    let mut m = ArchivesModel::default();
    m.set_tab(PageTab::Create);
    m.set_create_input(rules_mod(&fx));
    m.create.dest = None;
    m.create.exclude_text = "*.psd\n..\\x".into();
    m.refresh_check();
    assert_eq!(
        texts(m.rule_rows(RuleKind::Exclude)),
        ["the rule \"..\\x\" has a . or .. part"]
    );
    assert!(m.rule_status().is_none());
}

#[test]
fn the_result_keeps_the_runs_diagnostics() {
    let fx = Fx::new();
    let input = rules_mod(&fx);
    let (mut h, _) = create_tab(&fx, &input);
    {
        let c = &mut h.state_mut().create;
        c.exclude_text = "*.psd\nzzz\nsource\\**".into();
        c.except_text = "source\\keep.txt".into();
        c.exclude_files = vec!["meshes\\arch\\wall.nif".into()];
    }
    h.run();
    wait(&mut h, "the count", ready);
    run_create(&mut h);
    let warning = "Exclude rule \"zzz\" matched no file in a sub-folder";
    let r = create_ok(h.state());
    assert!(
        r.pack.warnings.iter().any(|w| w == warning),
        "{:?}",
        r.pack.warnings
    );
    assert_eq!(
        r.left_out,
        LeftOut {
            by_pattern: 2,
            picked: 1
        }
    );
    h.get_by_label(&format!("Warning: {warning}"));
    // The draft changes while the result shows: the result does not.
    let other = fx.dir.path().join("Other");
    std::fs::create_dir_all(&other).unwrap();
    {
        let c = &mut h.state_mut().create;
        c.exclude_text.clear();
        c.except_text.clear();
        c.exclude_files.clear();
        c.input = Some(other);
    }
    h.run_steps(3);
    let r = create_ok(h.state());
    assert!(r.pack.warnings.iter().any(|w| w == warning));
    assert_eq!(
        r.left_out,
        LeftOut {
            by_pattern: 2,
            picked: 1
        }
    );
    h.get_by_label(&format!("Warning: {warning}"));
    // A run that packs nothing keeps them too.
    close_result(&mut h);
    {
        let c = &mut h.state_mut().create;
        c.input = Some(input);
        c.exclude_text = "**\nqqq".into();
    }
    h.run();
    wait(&mut h, "the count", ready);
    run_create(&mut h);
    assert!(
        h.query_by_label(&format!("Warning: {warning}")).is_none(),
        "the first run's warning stayed"
    );
    let warning = "Exclude rule \"qqq\" matched no file in a sub-folder";
    match create_err(h.state()) {
        CreateFailure::NothingToPack {
            warnings, left_out, ..
        } => {
            assert!(warnings.iter().any(|w| w == warning), "{warnings:?}");
            assert_eq!(
                *left_out,
                LeftOut {
                    by_pattern: 6,
                    picked: 0
                }
            );
        }
        e => panic!("want nothing to pack, got {e:?}"),
    }
    h.get_by_label(&format!("Warning: {warning}"));
    // The draft changes while the failure shows: the failure does not.
    {
        let c = &mut h.state_mut().create;
        c.exclude_text.clear();
        c.exclude_files = vec!["meshes\\arch\\wall.nif".into()];
    }
    h.run_steps(3);
    match create_err(h.state()) {
        CreateFailure::NothingToPack {
            warnings, left_out, ..
        } => {
            assert!(warnings.iter().any(|w| w == warning), "{warnings:?}");
            assert_eq!(
                *left_out,
                LeftOut {
                    by_pattern: 6,
                    picked: 0
                }
            );
        }
        e => panic!("want nothing to pack, got {e:?}"),
    }
    h.get_by_label(&format!("Warning: {warning}"));
}

#[test]
fn the_count_status_says_counting_and_failing() {
    let fx = Fx::new();
    let input = rules_mod(&fx);
    let (mut h, _) = create_tab(&fx, &input);
    ensure_options(&mut h);
    let (_release, hold) = channel();
    h.state_mut().hold_survey = Some(hold);
    h.state_mut().create.exclude_text = "*.psd".into();
    wait(&mut h, "the held count", counting_started);
    let SurveyShown::Counting(n) = h.state().survey_shown() else {
        unreachable!("counting_started saw it")
    };
    let want = format!("Counting the files… {n}");
    let s = h.state().rule_status().expect("a status while counting");
    assert_eq!((s.text.as_str(), s.warn), (want.as_str(), false));
    h.get_by_label(&want);
    // A folder that cannot be read.
    let fx = Fx::new();
    let input = rules_mod(&fx);
    let (mut h, _) = create_tab(&fx, &input);
    ensure_options(&mut h);
    std::fs::remove_dir_all(&input).unwrap();
    h.state_mut().create.exclude_text = "*.psd".into();
    wait(&mut h, "the failed count", |m| {
        matches!(m.survey_shown(), SurveyShown::Failed(_))
    });
    let SurveyShown::Failed(e) = h.state().survey_shown() else {
        unreachable!()
    };
    let want = format!("Could not count the files: {e}");
    let s = h.state().rule_status().expect("a status after a failure");
    assert_eq!((s.text.as_str(), s.warn), (want.as_str(), true));
    h.get_by_label(&want);
}

#[test]
fn an_unchanged_hidden_page_builds_no_rows() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &rules_mod(&fx));
    h.state_mut().create.exclude_text = "*.psd\n..\\x".into();
    wait(&mut h, "the count", ready);
    h.state_mut().page_shown(false);
    h.run_steps(2);
    let built = h.state().rows_built();
    for _ in 0..3 {
        h.state_mut().page_shown(false);
        h.run_steps(1);
    }
    assert_eq!(h.state().rows_built(), built);
}

/// A result of an earlier rule text never shows for the edited one, even before the next poll.
#[test]
fn a_ready_count_is_gone_the_moment_the_rules_change() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &counted(&fx));
    h.state_mut().create.exclude_text = "*.psd".into();
    wait(&mut h, "the count", |m| exclude_hits(m).is_some());
    assert_eq!(
        exclude_hits(h.state()),
        Some(vec![("*.psd".to_string(), 1)])
    );
    h.state_mut().create.exclude_text = "*.nif".into();
    assert!(
        !matches!(h.state().survey_shown(), SurveyShown::Ready(_)),
        "the *.psd count shows for *.nif"
    );
    wait(&mut h, "the new count", |m| exclude_hits(m).is_some());
    h.state_mut().create.dest = Some(fx.dir.path().join("elsewhere"));
    assert!(
        !matches!(h.state().survey_shown(), SurveyShown::Ready(_)),
        "the old destination's count shows for the new one"
    );
}

// ---- The result band, the progress bar and the status marks (Note IN7) ----

/// The overlay the details open in: the one foreground area.
fn overlay_rect<S>(h: &Harness<'static, S>) -> Option<egui::Rect> {
    h.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == egui::Order::Foreground)
            .find_map(|l| m.area_rect(l.id))
    })
}

/// The header of the file table: where the table starts.
fn table_top(h: &H) -> f32 {
    h.get_by_label("Sort by Name").rect().min.y
}

/// A harness 1055 x 770 over `m`.
fn harness_1055(m: ArchivesModel) -> H {
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1055.0, 770.0))
        .build_ui_state(
            |ui, m: &mut ArchivesModel| {
                m.poll();
                sdc_gui::ui::archives::show(ui, m);
            },
            m,
        )
}

/// `n` stored files of 40 bytes under `m`, each already at `dest` as another file of the same size: an extract lists
/// every one as a different file there, and offers to overwrite it.
fn many_listed(fx: &Fx, dest: &std::path::Path, n: usize) -> H {
    let names: Vec<String> = (0..n).map(|i| format!("f{i:03}.nif")).collect();
    let data: Vec<Vec<u8>> = (0..n).map(|i| noise(40, i as u64)).collect();
    let recs: Vec<Rec> = names
        .iter()
        .zip(&data)
        .map(|(f, d)| rec(b"m", f.as_bytes(), d, false))
        .collect();
    let path = fx.put("many.bsa", &build(&recs, false, false, 0x1));
    std::fs::create_dir_all(dest.join("m")).unwrap();
    for (i, name) in names.iter().enumerate() {
        std::fs::write(dest.join("m").join(name), noise(40, 1000 + i as u64)).unwrap();
    }
    let mut h = harness_1055(ArchivesModel::default());
    h.state_mut().open(path);
    wait(&mut h, "the sizes", done);
    h.state_mut().extract_dest = Some(dest.to_path_buf());
    h.run();
    h
}

#[test]
fn the_result_band_has_a_mark_a_headline_and_a_dismiss() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let mut h = open_done(five(&fx));
    h.state_mut().extract_dest = Some(dest.clone());
    h.run();
    assert!(
        h.query_by_label_contains("5 files · ").is_some(),
        "the facts line"
    );
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    let headline = format!("Extracted 5 files (700 B) to {}", dest.display());
    h.get_by_label(&headline);
    h.get_by_label("Result: done");
    assert_eq!(
        h.state().result_headline(),
        Some((Mark::Done, headline.as_str()))
    );
    assert!(
        h.query_by_label_contains("5 files · ").is_none(),
        "the band takes the facts line's row"
    );
    h.get_by_role_and_label(Role::Button, "Open folder");
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run();
    assert!(matches!(h.state().job, Job::Idle));
    assert_eq!(h.state().result_headline(), None);
    assert!(h.query_by_label(&headline).is_none());
    assert!(
        h.query_by_label_contains("5 files · ").is_some(),
        "the facts line returns"
    );
}

#[test]
fn the_table_never_moves() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let mut h = many_listed(&fx, &dest, 120);
    let y0 = table_top(&h);
    h.get_by_role_and_label(Role::Button, "Extract all 120 files")
        .click();
    wait(&mut h, "the extract", extracted);
    // A result that offers rows opens its details at once.
    assert!(h.state().details_open());
    let limit = h.ctx.content_rect().height() * 0.4;
    let open = overlay_rect(&h).expect("the details overlay");
    assert!(
        open.height() <= limit + 0.5 && open.height() > 0.2 * h.ctx.content_rect().height(),
        "{} of {} (40 %): at most that, and a long list fills it",
        open.height(),
        limit
    );
    assert!(
        open.max.y > y0,
        "the overlay covers the table, it does not push it"
    );
    assert!((table_top(&h) - y0).abs() < 0.5, "expanded band");
    // While Overwrite can act its source stays in view: there is no toggle, and a toggle request does nothing.
    assert!(h
        .query_by_role_and_label(Role::Button, "Show 120 files")
        .is_none());
    h.state_mut().toggle_details();
    h.run();
    assert!(h.state().details_open() && overlay_rect(&h).is_some());
    assert!((table_top(&h) - y0).abs() < 0.5, "still expanded");
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run();
    assert!(overlay_rect(&h).is_none());
    assert!((table_top(&h) - y0).abs() < 0.5, "no result");
    // A refusal Overwrite does not offer collapses and expands without moving the table.
    let dest = fx.dir.path().join("out-refused");
    std::fs::create_dir_all(dest.join("m").join("a")).unwrap();
    let p = fx.put(
        "refused.bsa",
        &build(
            &[
                rec(b"m", b"a", b"file a", false),
                rec(b"m\\a", b"x.nif", b"xx", false),
            ],
            false,
            false,
            0x1,
        ),
    );
    let mut h = harness_1055(ArchivesModel::default());
    h.state_mut().open(p);
    wait(&mut h, "the sizes", done);
    h.state_mut().extract_dest = Some(dest);
    h.run();
    let y0 = table_top(&h);
    h.get_by_role_and_label(Role::Button, "Extract all 2 files")
        .click();
    wait(&mut h, "the extract", extracted);
    assert_eq!(h.state().offered(), 0);
    assert!(!h.state().details_open() && overlay_rect(&h).is_none());
    assert!((table_top(&h) - y0).abs() < 0.5, "collapsed band");
    h.get_by_role_and_label(Role::Button, "Show 1 file").click();
    h.run();
    assert!(overlay_rect(&h).is_some());
    assert!((table_top(&h) - y0).abs() < 0.5, "expanded band");
    h.get_by_role_and_label(Role::Button, "Show 1 file").click();
    h.run();
    assert!(overlay_rect(&h).is_none());
    assert!((table_top(&h) - y0).abs() < 0.5, "collapsed again");
}

/// L183: in a short window the details stay within their share, the lines above the list included.
#[test]
fn the_details_keep_their_cap_in_a_short_window() {
    let fx = Fx::new();
    let mut h = many_listed(&fx, &fx.dir.path().join("out"), 40);
    h.set_size(egui::vec2(1055.0, 300.0));
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 40 files")
        .click();
    wait(&mut h, "the extract", extracted);
    let open = overlay_rect(&h).expect("the details overlay");
    let limit = h.ctx.content_rect().height() * 0.4;
    assert!(open.height() <= limit + 0.5, "{} of {limit}", open.height());
}

#[test]
fn a_running_job_shows_a_progress_bar_with_cancel_at_its_end() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let (release, hold) = channel();
    h.state_mut().hold_after_first_file = Some(hold);
    h.state_mut().extract_dest = Some(fx.dir.path().join("out"));
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(
        &mut h,
        "the first count",
        |m| matches!(&m.job, Job::Extracting { progress, .. } if progress.files_done > 0),
    );
    let Job::Extracting { progress, .. } = &h.state().job else {
        unreachable!()
    };
    let (n, total) = (progress.files_done, progress.files_total);
    assert_eq!((n, total), (1, 5), "the first count, of five");
    let bar = h.get_by_role(Role::ProgressIndicator);
    assert_eq!(bar.accesskit_node().numeric_value(), Some(20.0));
    let text = bar.accesskit_node().label().unwrap_or_default();
    assert_eq!(text, "Extracting 1/5", "no ETA this early");
    let (bar_rect, cancel) = (
        bar.rect(),
        h.get_by_role_and_label(Role::Button, "Cancel").rect(),
    );
    assert!(
        cancel.min.y < bar_rect.max.y && bar_rect.min.y < cancel.max.y,
        "one row: {cancel:?} against {bar_rect:?}"
    );
    // The harness leaves 8 px around the page.
    const HARNESS_MARGIN: f32 = 8.0;
    let content = h.ctx.content_rect();
    let margin = egui::Frame::central_panel(&h.ctx.global_style())
        .total_margin()
        .right;
    assert!(
        (content.max.x - HARNESS_MARGIN - margin - cancel.max.x).abs() < 1.0,
        "Cancel ends the row: {cancel:?} in {content:?}"
    );
    let gap = h.ctx.global_style().spacing.item_spacing.x;
    assert!(
        (bar_rect.max.x - (cancel.min.x - gap)).abs() < 0.5,
        "the bar ends a gap before Cancel: {bar_rect:?} {cancel:?}"
    );
    drop(release);
    wait(&mut h, "the extract", extracted);
    // No count and no total: an empty bar, no panic.
    let o = open_of(&h);
    let request = sdc_gui::model::archives::ExtractRequest {
        archive: o.archive.clone(),
        dest: fx.dir.path().join("out2"),
        scope: vfs::archive::Scope::All,
    };
    h.state_mut().job = Job::Extracting {
        request,
        progress: vfs::archive::Progress::default(),
        pace: sdc_gui::model::export::Pace::new(Instant::now()),
    };
    h.run();
    let bar = h.get_by_role(Role::ProgressIndicator);
    assert_eq!(bar.accesskit_node().numeric_value(), Some(0.0));
    assert_eq!(
        bar.accesskit_node().label().unwrap_or_default(),
        "Extracting: starting…"
    );
}

#[test]
fn the_overwrite_offer_names_its_source_before_the_click() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let (mut h, t1) = one_listed(&fx, &dest);
    let from_a = format!("From {}", fx.dir.path().join("five.bsa").display());
    let b = fx.put(
        "b.bsa",
        &build(
            &[rec(b"textures", b"t1.dds", &noise(300, 50), false)],
            false,
            false,
            0x2,
        ),
    );
    let inside = |h: &H, what: &str| {
        let r = overlay_rect(h).expect("the offer's details are open");
        let at = h.get_by_label_contains(what).rect();
        assert!(
            r.contains_rect(at),
            "{what}: {at:?} outside the details {r:?}"
        );
    };
    let named = |h: &H| {
        let button = h
            .get_by_role_and_label(Role::Button, "Overwrite 1 file")
            .rect();
        let band = h.get_by_label_contains("Extracted 4 files").rect();
        assert!(
            button.min.y < band.max.y && band.min.y < button.max.y,
            "Overwrite is on the band's row"
        );
        h.get_by_label(&from_a);
        inside(h, &from_a);
        inside(h, &format!("To {}", dest.display()));
        inside(h, "textures\\t1.dds: a different file is there");
        inside(h, OVERWRITE_FIRST);
    };
    // While A is the open archive, and again once B is; a try to collapse the offer changes nothing.
    named(&h);
    assert!(h
        .query_by_role_and_label(Role::Button, "Show 1 file")
        .is_none());
    h.state_mut().toggle_details();
    h.run();
    h.state_mut().open(b.clone());
    wait(
        &mut h,
        "archive b",
        |m| matches!(&m.browse, Browse::Open(o) if o.sizes_done && o.archive.path() == b.as_path()),
    );
    named(&h);
    assert_eq!(std::fs::read(&t1).unwrap(), noise(300, 99), "nothing yet");
    h.get_by_role_and_label(Role::Button, "Overwrite 1 file")
        .click();
    wait(&mut h, "the overwrite", replaced_one);
    assert_eq!(
        std::fs::read(&t1).unwrap(),
        compressible(300, 2),
        "a's bytes"
    );
}

/// Dismissing a result clears its band, not just the job: no headline, rows or toggle stay behind.
#[test]
fn a_dismissed_band_holds_no_rows() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let (mut h, _) = one_listed(&fx, &dest);
    assert!(
        !h.state().details_lines().is_empty(),
        "the offer lists rows"
    );
    assert!(!h.state().band_is_cleared());
    h.state_mut().dismiss_result();
    assert!(h.state().band_is_cleared());
    assert!(h.state().details_lines().is_empty());
    assert!(h.state().result_headline().is_none());
    assert!(h.state().details_toggle().is_none());
}

/// A pin: no disabled Extract or Create names Close (the result's button is "Dismiss result", and Task 9 took the
/// "Close the last result first" reason away). A wrong implementation brings the reason back.
#[test]
fn no_hover_covers_the_button_it_names() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let (mut h, _) = one_listed(&fx, &dest);
    let b = h.get_by_role_and_label(Role::Button, "Extract all 5 files");
    let node = b.accesskit_node();
    let why = node.description().unwrap_or_default();
    assert!(!why.contains("Close"), "Extract: {why}");
    assert!(node.is_disabled(), "an offer holds Extract");
    h.get_by_label(OVERWRITE_FIRST);
    h.state_mut().dismiss_result();
    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    run_create(&mut h);
    let create = h.get_by_role_and_label(Role::Button, CREATE_BUTTON);
    let why = create.accesskit_node().description().unwrap_or_default();
    assert!(!why.contains("Close"), "Create: {why}");
}

#[test]
fn marks_follow_the_outcome() {
    use sdc_gui::ui::archives::mark_color;
    use sdc_gui::ui::status::{AMBER, GREEN, RED};
    assert_eq!(
        [Mark::Done, Mark::Partial, Mark::Failed].map(mark_color),
        [GREEN, AMBER, RED]
    );
    let mark = |h: &H| h.state().result_headline().map(|(m, _)| m);
    let fx = Fx::new();
    // Done.
    let mut h = open_done(five(&fx));
    h.state_mut().extract_dest = Some(fx.dir.path().join("clean"));
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    assert_eq!(mark(&h), Some(Mark::Done));
    // Partial: one file not written.
    let (h, _) = one_listed(&fx, &fx.dir.path().join("partial"));
    assert_eq!(mark(&h), Some(Mark::Partial));
    h.get_by_label("Result: done with problems");
    // Failed: nothing to pack.
    let input = rules_mod(&fx);
    let (mut h, _) = create_tab(&fx, &input);
    h.state_mut().create.exclude_text = "**".into();
    h.run();
    run_create(&mut h);
    assert!(matches!(
        create_err(h.state()),
        CreateFailure::NothingToPack { .. }
    ));
    assert_eq!(mark(&h), Some(Mark::Failed));
    h.get_by_label("Result: failed");
}

#[test]
fn a_failure_that_is_not_nothing_to_pack_shows_no_old_warnings() {
    let fx = Fx::new();
    let (mut h, _) = create_tab(&fx, &rules_mod(&fx));
    h.state_mut().create.exclude_text = "*.psd\nzzz\nsource\\**".into();
    h.run();
    wait(&mut h, "the count", ready);
    run_create(&mut h);
    let warning = "Exclude rule \"zzz\" matched no file in a sub-folder";
    assert!(h
        .state()
        .warning_rows()
        .iter()
        .any(|w| w.ends_with(warning)));
    // A refused spawn lands without a run: the old run's warnings must not come with it.
    let Job::Created { options, .. } = std::mem::take(&mut h.state_mut().job) else {
        panic!("the create's result");
    };
    h.state_mut().job = Job::Created {
        options,
        result: Err(CreateFailure::Other {
            message: "the create stopped".into(),
        }),
    };
    h.run();
    assert!(h.state().warning_rows().is_empty());
    assert!(h.query_by_label_contains("Warning:").is_none());
}

// ---- The table's keyboard (Note IN11, review A3) ----

/// A click on the row `stored`, which gives the table the keyboard focus.
fn click_row(h: &mut H, stored: &str) {
    h.get_by_role_and_label(Role::Button, stored).click();
    h.run();
}

/// The stored names of the selected rows, in row order.
fn picked(h: &H) -> Vec<String> {
    let o = open_of(h);
    o.rows()
        .iter()
        .filter(|i| o.selected.contains(i))
        .map(|&i| o.archive.stored_name(i))
        .collect()
}

fn table_focused(h: &H) -> bool {
    h.get_by_role_and_label(Role::ListBox, TABLE_NAME)
        .is_focused()
}

fn press(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run();
}

#[test]
fn ctrl_a_selects_every_shown_row() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    let names = row_names(&h);
    click_row(&mut h, &names[2]);
    assert_eq!(picked(&h), [names[2].clone()]);
    press(&mut h, Modifiers::COMMAND, Key::A);
    assert_eq!(picked(&h), names);
    pills(&h, "7 files", &selected_of(&h, 7));
    assert_eq!(extract_text(&h), "Extract 7 files");
    // A filter that shows two rows: Ctrl+A takes those two.
    let filter = h.get_by_role_and_label(Role::TextInput, FILTER_NAME);
    filter.focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .type_text("scripts");
    h.run();
    let first = row_names(&h)[0].clone();
    click_row(&mut h, &first);
    press(&mut h, Modifiers::COMMAND, Key::A);
    assert_eq!(picked(&h).len(), 2);
    assert_eq!(extract_text(&h), "Extract 2 files");
}

#[test]
fn keys_in_the_filter_box_leave_the_rows_alone() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .type_text("scripts");
    h.run();
    let names = row_names(&h);
    assert_eq!(names.len(), 2);
    click_row(&mut h, &names[1]);
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    assert!(!table_focused(&h));
    press(&mut h, Modifiers::COMMAND, Key::A);
    assert_eq!(picked(&h), [names[1].clone()], "Ctrl+A in Filter");
    // Ctrl+A selected the field's text: typing replaces it.
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .type_text("meshes");
    h.run();
    assert_eq!(open_of(&h).filter, "meshes");
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    let names = row_names(&h);
    click_row(&mut h, &names[0]);
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(picked(&h), [names[0].clone()], "Down and Escape in Filter");
}

#[test]
fn arrows_move_and_shift_extends() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    let n = row_names(&h);
    click_row(&mut h, &n[1]);
    assert!(table_focused(&h), "a row click focuses the table");
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(picked(&h), [n[2].clone()]);
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    assert_eq!(picked(&h), [n[1].clone()]);
    // Shift extends from the anchor (row 1), and comes back.
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(picked(&h), n[1..=3]);
    press(&mut h, Modifiers::SHIFT, Key::ArrowUp);
    assert_eq!(picked(&h), n[1..=2]);
    press(&mut h, Modifiers::SHIFT, Key::ArrowUp);
    press(&mut h, Modifiers::SHIFT, Key::ArrowUp);
    assert_eq!(picked(&h), n[0..=1], "past the anchor the range flips");
    press(&mut h, Modifiers::NONE, Key::End);
    assert_eq!(picked(&h), [n[6].clone()]);
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(picked(&h), [n[6].clone()], "Down at the end stays");
    press(&mut h, Modifiers::NONE, Key::Home);
    assert_eq!(picked(&h), [n[0].clone()]);
    press(&mut h, Modifiers::SHIFT, Key::End);
    assert_eq!(picked(&h), n, "Shift+End extends to the last row");
    // The footer and the Extract label follow the keys.
    pills(&h, "7 files", &selected_of(&h, 7));
    assert_eq!(extract_text(&h), "Extract 7 files");
}

#[test]
fn escape_clears_the_selection() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    let n = row_names(&h);
    click_row(&mut h, &n[0]);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(picked(&h).len(), 2);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(picked(&h).is_empty());
    pills(&h, "7 files", "0 selected · 0 B");
    assert!(table_focused(&h), "Escape leaves the focus on the table");
    // The cursor stays on row 1: Down moves on from it.
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(picked(&h), [n[2].clone()]);
}

#[test]
fn enter_on_the_cursor_row_enters_its_folder() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    let n = row_names(&h);
    let target = n
        .iter()
        .position(|s| s == "meshes\\arch\\wall.nif")
        .unwrap();
    click_row(&mut h, &n[target]);
    press(&mut h, Modifiers::NONE, Key::Enter);
    let o = open_of(&h);
    assert_eq!(
        o.folder.map(|f| o.tree[f].path.clone()),
        Some("meshes\\arch".to_string())
    );
    assert_eq!(row_names(&h), ["meshes\\arch\\wall.nif"]);
    assert!(matches!(h.state().job, Job::Idle), "Enter writes nothing");
    // No cursor, no folder change.
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(row_names(&h).len(), 1);
}

#[test]
fn tab_goes_filter_table_extract() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(table_focused(&h), "Tab from Filter reaches the table");
    // The rows are not tab stops: the next stop is the Extract button, then every sort heading in order.
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(!table_focused(&h));
    let extract = extract_text(&h);
    assert!(h.get_by_role_and_label(Role::Button, &extract).is_focused());
    for t in HEADINGS {
        press(&mut h, Modifiers::NONE, Key::Tab);
        let name = format!("Sort by {t}");
        assert!(
            h.get_by_role_and_label(Role::Button, &name).is_focused(),
            "Tab reaches {name}"
        );
    }
    for t in HEADINGS.iter().rev().skip(1) {
        press(&mut h, Modifiers::SHIFT, Key::Tab);
        let name = format!("Sort by {t}");
        assert!(
            h.get_by_role_and_label(Role::Button, &name).is_focused(),
            "Shift+Tab reaches {name}"
        );
    }
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    assert!(h.get_by_role_and_label(Role::Button, &extract).is_focused());
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    assert!(table_focused(&h));
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    assert!(h
        .get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .is_focused());
    press(&mut h, Modifiers::NONE, Key::Tab);
    press(&mut h, Modifiers::NONE, Key::Tab);
    // Enter on the focused Extract writes nothing (Note FC5).
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(matches!(h.state().job, Job::Idle));
}

/// The label of the one focused widget, or `""`.
fn focused_label(h: &H) -> String {
    let all: Vec<String> = h
        .query_all(egui_kittest::kittest::by().predicate(|n| n.is_focused()))
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    all.last().cloned().unwrap_or_default()
}

#[test]
fn tab_walks_the_whole_page_both_ways() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    let extract = extract_text(&h);
    let tab = |h: &mut H, modifiers| {
        press(h, modifiers, Key::Tab);
        focused_label(h)
    };
    h.get_by_role_and_label(Role::Button, OPEN_BUTTON).focus();
    h.run();
    // Forward from Open archive: the destination and the tick come first, then the tree and Filter, with no stop on
    // Extract; its one stop is after the table.
    assert!(tab(&mut h, Modifiers::NONE).starts_with(DEST_NAME));
    assert_eq!(tab(&mut h, Modifiers::NONE), OPEN_WHEN_DONE);
    let mut seen = 0;
    loop {
        let at = tab(&mut h, Modifiers::NONE);
        assert_ne!(at, extract, "Extract is not a stop before the table");
        seen += 1;
        assert!(seen < 30, "Filter never reached");
        if at == FILTER_NAME {
            break;
        }
    }
    assert!(seen > 2, "the tree has stops");
    assert_eq!(tab(&mut h, Modifiers::NONE), TABLE_NAME);
    assert_eq!(tab(&mut h, Modifiers::NONE), extract);
    for t in HEADINGS {
        assert_eq!(tab(&mut h, Modifiers::NONE), format!("Sort by {t}"));
    }
    // Past the last heading the walk goes on to the page's own tabs and round to Open archive….
    assert_eq!(tab(&mut h, Modifiers::NONE), "Browse and extract tab");
    assert_eq!(tab(&mut h, Modifiers::NONE), "Create tab");
    assert_eq!(tab(&mut h, Modifiers::NONE), OPEN_BUTTON);
    // Backwards from the first tab: every heading, Extract, the table, Filter, the tree, the tick and the destination.
    h.get_by_role_and_label(Role::Button, "Browse and extract tab")
        .focus();
    h.run();
    for t in HEADINGS.iter().rev() {
        assert_eq!(tab(&mut h, Modifiers::SHIFT), format!("Sort by {t}"));
    }
    assert_eq!(tab(&mut h, Modifiers::SHIFT), extract);
    assert_eq!(tab(&mut h, Modifiers::SHIFT), TABLE_NAME);
    assert_eq!(tab(&mut h, Modifiers::SHIFT), FILTER_NAME);
    let mut seen = 0;
    loop {
        let at = tab(&mut h, Modifiers::SHIFT);
        assert_ne!(at, extract, "Extract is not a stop before the tree");
        seen += 1;
        assert!(seen < 30, "the tick never reached");
        if at == OPEN_WHEN_DONE {
            break;
        }
    }
    assert!(tab(&mut h, Modifiers::SHIFT).starts_with(DEST_NAME));
    assert_eq!(tab(&mut h, Modifiers::SHIFT), OPEN_BUTTON);
}

/// Extract turns off while a heading holds the Tab claim (a folder click leaves no shown row): Tab and Shift+Tab move on.
#[test]
fn a_heading_lets_go_of_tab_when_extract_turns_off() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .type_text("scripts");
    h.run();
    for _ in 0..3 {
        press(&mut h, Modifiers::NONE, Key::Tab);
    }
    assert_eq!(focused_label(&h), "Sort by Name");
    h.get_by_label("meshes · 1 file").click_accesskit();
    h.run_steps(3);
    assert!(
        h.state().extract_problem().is_some(),
        "premise: Extract is off"
    );
    assert_eq!(
        focused_label(&h),
        "Sort by Name",
        "premise: Name kept the focus"
    );
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert_eq!(focused_label(&h), "Sort by Folder");
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    assert_eq!(focused_label(&h), "Sort by Name");
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    assert_eq!(focused_label(&h), TABLE_NAME);
}

/// `f/f0000.bin` ... `f/f1999.bin`.
fn two_thousand(fx: &Fx) -> PathBuf {
    let names: Vec<Vec<u8>> = (0..2000)
        .map(|i| format!("f{i:04}.bin").into_bytes())
        .collect();
    let data = noise(16, 9);
    let recs: Vec<Rec> = names.iter().map(|n| rec(b"f", n, &data, false)).collect();
    fx.put("two_thousand.bsa", &build(&recs, false, false, 0x1))
}

#[test]
fn the_cursor_row_scrolls_into_view() {
    let fx = Fx::new();
    let mut h = open_done(two_thousand(&fx));
    let n = row_names(&h);
    assert_eq!(n.len(), 2000);
    click_row(&mut h, &n[0]);
    press(&mut h, Modifiers::NONE, Key::End);
    let table = h.get_by_role_and_label(Role::ListBox, TABLE_NAME).rect();
    let last = h.get_by_role_and_label(Role::Button, &n[1999]).rect();
    assert!(
        last.min.y >= table.min.y && last.max.y <= table.max.y + 1.0,
        "{last:?} not inside {table:?}"
    );
    assert!(h.query_by_role_and_label(Role::Button, &n[0]).is_none());
    // A step of Up keeps it in view without jumping.
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    h.get_by_role_and_label(Role::Button, &n[1998]);
    press(&mut h, Modifiers::NONE, Key::Home);
    h.get_by_role_and_label(Role::Button, &n[0]);
    assert!(h.query_by_role_and_label(Role::Button, &n[1999]).is_none());
}

#[test]
fn a_sort_keeps_the_cursor_on_its_file() {
    let fx = Fx::new();
    let mut h = open_done(sorty(&fx));
    let n = row_names(&h);
    assert_eq!(n[1], "a\\small.dds");
    click_row(&mut h, &n[0]);
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    let o = open_of(&h);
    assert_eq!(
        o.cursor().map(|i| o.archive.stored_name(i)),
        Some(n[1].clone())
    );
    // Size, largest first: zz_big, big, other, small. The cursor stays on small.dds, now the last row.
    sort_click(&mut h, "Size");
    assert_eq!(row_names(&h)[3], n[1]);
    let o = open_of(&h);
    assert_eq!(
        o.cursor().map(|i| o.archive.stored_name(i)),
        Some(n[1].clone())
    );
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    assert_eq!(picked(&h), [row_names(&h)[2].clone()]);
    assert_eq!(picked(&h), ["b\\other.txt"]);
    // A filter edit rebuilds the rows and clears the cursor with the selection.
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .type_text("a");
    h.run();
    assert!(open_of(&h).cursor().is_none());
    assert!(picked(&h).is_empty());
}

#[test]
fn a_boundary_key_does_not_pull_the_view_back() {
    let fx = Fx::new();
    let mut h = open_done(two_thousand(&fx));
    let n = row_names(&h);
    click_row(&mut h, &n[0]);
    press(&mut h, Modifiers::NONE, Key::End);
    h.get_by_role_and_label(Role::Button, &n[1999]);
    // The wheel takes the view away from the cursor; a key that leaves the cursor where it is leaves the view too.
    h.event(egui::Event::PointerMoved(egui::pos2(500.0, 400.0)));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 5000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(30);
    assert!(h.query_by_role_and_label(Role::Button, &n[1999]).is_none());
    for key in [Key::End, Key::ArrowDown] {
        press(&mut h, Modifiers::NONE, key);
        assert!(
            h.query_by_role_and_label(Role::Button, &n[1999]).is_none(),
            "{key:?} at the last row scrolled"
        );
        assert_eq!(picked(&h), [n[1999].clone()]);
    }
}

#[test]
fn the_focused_table_names_the_cursor_file() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    let n = row_names(&h);
    let value = |h: &H| h.get_by_role_and_label(Role::ListBox, TABLE_NAME).value();
    click_row(&mut h, "meshes\\arch\\wall.nif");
    press(&mut h, Modifiers::COMMAND, Key::A);
    let mesh = value(&h);
    click_row(&mut h, "scripts\\a.pex");
    press(&mut h, Modifiers::COMMAND, Key::A);
    let script = value(&h);
    assert_eq!(mesh.as_deref(), Some("meshes\\arch\\wall.nif"));
    assert_eq!(script.as_deref(), Some("scripts\\a.pex"));
    let at = n.iter().position(|s| s == "scripts\\a.pex").unwrap();
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(
        value(&h).as_deref(),
        Some(n[at + 1].as_str()),
        "the cursor moved to the next stored path"
    );
    // A filter edit rebuilds the rows and clears the cursor, so the table names no file.
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .type_text("scripts");
    h.run();
    assert!(open_of(&h).cursor().is_none());
    assert!(value(&h).is_none_or(|v| v.is_empty()), "{:?}", value(&h));
}

// ---- One accent action, view-style tabs, pills (Task 15b, Note IN13) ----

/// What a focused accent write button shows after Enter or Space (decision 10).
const CLICK_TO_RUN: &str = "Click to run: Enter does not start a write";

/// The rect shape the last frame painted with exactly this widget's rect.
fn frame_shape<S>(h: &Harness<'static, S>, rect: egui::Rect) -> Option<egui::epaint::RectShape> {
    let near = |a: egui::Rect, b: egui::Rect| {
        a.expand(0.5).contains_rect(b) && b.expand(0.5).contains_rect(a)
    };
    h.output().shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Rect(r) if near(r.rect, rect) => Some(r.clone()),
        _ => None,
    })
}

/// Every Button's name and rect.
fn button_rects<S>(h: &Harness<'static, S>) -> Vec<(String, egui::Rect)> {
    h.query_all_by_role(Role::Button)
        .filter_map(|n| Some((node_text(&n)?, n.rect())))
        .collect()
}

/// The intended button has the accent fill and the Review button's resting height; no other button on the page has the
/// accent (tabs, headings, tree and table rows excluded by name: a selected one is filled by design).
fn one_accent<S>(h: &Harness<'static, S>, primary: &str, rows: &[String]) {
    let style = h.ctx.global_style();
    let accent = style.visuals.selection.bg_fill;
    let inactive = style.visuals.widgets.inactive.weak_bg_fill;
    let mut seen = false;
    for (label, rect) in button_rects(h) {
        let tree_or_row = label.contains(" · ") || rows.contains(&label);
        if label.ends_with(" tab") || label.starts_with("Sort by") || tree_or_row {
            continue;
        }
        let fill = frame_shape(h, rect).map(|s| s.fill);
        if label == primary {
            seen = true;
            assert_eq!(fill, Some(accent), "{label}");
            let want = 2.0 * style.spacing.interact_size.y;
            assert!(
                (rect.height() - want).abs() < 0.5,
                "{label}: {rect:?} vs {want}"
            );
        } else {
            // A button that is off is painted faded, so it is only checked for the accent's blue.
            let off = h
                .get_by_role_and_label(Role::Button, &label)
                .accesskit_node()
                .is_disabled();
            let blue = fill.is_some_and(|c| c.b() > c.r().saturating_add(20));
            assert!(
                !blue && (off || fill.is_none() || fill == Some(inactive)),
                "{label} has fill {fill:?}, not the inactive {inactive:?}"
            );
        }
    }
    assert!(seen, "no button {primary}: {:?}", button_rects(h));
}

#[test]
fn the_primary_action_has_the_accent() {
    let fx = Fx::new();
    // No archive: Open archive….
    let mut h = harness(ArchivesModel::default());
    h.run();
    one_accent(&h, OPEN_BUTTON, &[]);
    // An archive is open: Extract.
    let h = open_done(five(&fx));
    one_accent(&h, "Extract all 5 files", &row_names(&h));
    // The Create tab: Create.
    let (h, _) = create_tab(&fx, &my_mod(&fx));
    one_accent(&h, CREATE_BUTTON, &[]);
}

/// Whether the last frame painted a keyboard-focus ring around `rect`: a stroke of at least 2 px in the selection
/// colour, outside it.
fn focus_ring<S>(h: &Harness<'static, S>, rect: egui::Rect) -> bool {
    let want = h.ctx.global_style().visuals.selection.stroke.color;
    h.output().shapes.iter().any(|c| match &c.shape {
        egui::Shape::Rect(r) => {
            r.stroke.width >= 2.0 && r.stroke.color == want && r.rect.contains_rect(rect)
        }
        _ => false,
    })
}

/// The page with the extract destination's button focused, and that button's and Extract's places.
fn destination_focused(fx: &Fx) -> (H, String, egui::Rect) {
    let mut h = open_done(five(fx));
    h.state_mut().extract_dest = Some(fx.dir.path().join("out"));
    h.run();
    let dest = format!(
        "{}{}",
        sdc_gui::ui::archives::DEST_NAME,
        fx.dir.path().join("out").display()
    );
    h.get_by_role_and_label(Role::Button, &dest).focus();
    h.run();
    let extract = h
        .get_by_role_and_label(Role::Button, "Extract all 5 files")
        .rect();
    (h, dest, extract)
}

/// L184: a screen reader's Focus on Extract stays there; only a Tab is moved past it.
#[test]
fn an_accesskit_focus_on_extract_stays_on_extract() {
    let fx = Fx::new();
    let (mut h, _dest, _) = destination_focused(&fx);
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .focus();
    h.run();
    assert!(h
        .get_by_role_and_label(Role::Button, "Extract all 5 files")
        .is_focused());
}

/// L185: Shift+Tab from the destination passes Extract without painting its focus ring.
#[test]
fn shift_tab_never_rings_extract_on_its_way_past() {
    let fx = Fx::new();
    let (mut h, _dest, extract) = destination_focused(&fx);
    h.input_mut().events.push(egui::Event::Key {
        key: Key::Tab,
        pressed: true,
        modifiers: Modifiers::SHIFT,
        repeat: false,
        physical_key: None,
    });
    for frame in 0..4 {
        h.step();
        assert!(!focus_ring(&h, extract), "frame {frame}");
    }
    assert!(h
        .get_by_role_and_label(Role::Button, OPEN_BUTTON)
        .is_focused());
}

#[test]
fn the_accent_button_shows_focus() {
    let fx = Fx::new();
    // Extract: reached by Tab from the filter, through the table.
    let mut h = open_done(five(&fx));
    let extract = h
        .get_by_role_and_label(Role::Button, "Extract all 5 files")
        .rect();
    assert!(!focus_ring(&h, extract), "a ring before any focus");
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .focus();
    h.run();
    for _ in 0..2 {
        h.key_press(Key::Tab);
        h.run();
    }
    assert!(h
        .get_by_role_and_label(Role::Button, "Extract all 5 files")
        .is_focused());
    assert!(focus_ring(&h, extract), "Extract shows no focus ring");
    // Open archive… and Create.
    let mut h = harness(ArchivesModel::default());
    h.run();
    let open = h.get_by_role_and_label(Role::Button, OPEN_BUTTON).rect();
    h.get_by_role_and_label(Role::Button, OPEN_BUTTON).focus();
    h.run();
    assert!(focus_ring(&h, open), "Open archive… shows no focus ring");
    let (mut h, _) = create_tab(&fx, &my_mod(&fx));
    let create = h.get_by_role_and_label(Role::Button, CREATE_BUTTON).rect();
    h.get_by_role_and_label(Role::Button, CREATE_BUTTON).focus();
    h.run();
    assert!(focus_ring(&h, create), "Create shows no focus ring");
}

#[test]
fn the_inner_tabs_look_like_the_view_tabs() {
    let mut h = harness(ArchivesModel::default());
    h.run();
    let style = h.ctx.global_style();
    for (name, on) in [("Browse and extract tab", true), ("Create tab", false)] {
        let rect = h.get_by_role_and_label(Role::Button, name).rect();
        // Taller than a row by 6, rounded on top only, filled even when off; the one in front takes the accent.
        assert!(
            (rect.height() - (style.spacing.interact_size.y + 6.0)).abs() < 0.5,
            "{name}: {rect:?}"
        );
        let shape = frame_shape(&h, rect).unwrap_or_else(|| panic!("{name} paints no frame"));
        let r = shape.corner_radius;
        assert_eq!((r.nw, r.ne, r.sw, r.se), (6, 6, 0, 0), "{name}");
        let fill = if on {
            style.visuals.selection.bg_fill
        } else {
            style.visuals.widgets.inactive.weak_bg_fill
        };
        assert_eq!(shape.fill, fill, "{name}");
    }
}

/// The texts the last frame painted at the heading size.
fn heading_texts<S>(h: &Harness<'static, S>) -> Vec<String> {
    let size = egui::TextStyle::Heading.resolve(&h.ctx.global_style()).size;
    h.output()
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t)
                if t.galley
                    .job
                    .sections
                    .first()
                    .is_some_and(|s| s.format.font_id.size == size) =>
            {
                Some(t.galley.job.text.clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_page_has_no_archives_heading() {
    let fx = Fx::new();
    let mut h = harness(ArchivesModel::default());
    h.run();
    assert_eq!(heading_texts(&h), [sdc_gui::ui::archives::DROP_HEADING]);
    assert!(h.query_by_label("Archives").is_none());
    // An open archive's file name is its heading, and the only one: no generic "Archives" title beside it.
    let h = open_done(five(&fx));
    assert_eq!(heading_texts(&h), ["five.bsa"]);
    assert!(h.query_by_label("Archives").is_none());
    let (h, _) = create_tab(&fx, &my_mod(&fx));
    assert!(heading_texts(&h).is_empty(), "{:?}", heading_texts(&h));
    assert!(h.query_by_label("Archives").is_none());
}
#[test]
fn the_footer_counts_are_pills() {
    let fx = Fx::new();
    let mut h = open_done(clean7(&fx));
    for (i, name) in row_names(&h).iter().take(3).enumerate() {
        let mods = if i > 0 {
            Modifiers::COMMAND
        } else {
            Modifiers::NONE
        };
        h.get_by_role_and_label(Role::Button, name)
            .click_modifiers(mods);
        h.run();
    }
    let size = sdc_gui::model::out_size::human(open_of(&h).selected_bytes());
    let selected = format!("3 selected · {size}");
    pills(&h, "7 files", &selected);
    for text in ["7 files", selected.as_str()] {
        let label = h.get_by_label(text).rect();
        let pill = h
            .output()
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Rect(r)
                    if r.rect.contains_rect(label)
                        && r.rect.width() <= label.width() + 24.0
                        && r.rect.height() <= label.height() + 8.0 =>
                {
                    Some(r.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{text:?} sits on no pill: {label:?}"));
        assert!(
            pill.corner_radius.nw >= 6 && pill.stroke.width > 0.0,
            "{text}: {pill:?}"
        );
    }
}

/// One frame with Enter or Space on the focused `label`, then `steps` more frames.
fn keyed_frames<S>(h: &mut Harness<'static, S>, label: &str, key: Key) {
    h.get_by_role_and_label(Role::Button, label).focus();
    h.run();
    assert!(h.get_by_role_and_label(Role::Button, label).is_focused());
    assert!(
        h.query_by_label(CLICK_TO_RUN).is_none(),
        "the hint shows on focus alone"
    );
    h.key_press(key);
    h.step();
}

#[test]
fn enter_on_an_accent_write_button_says_click_to_run() {
    let fx = Fx::new();
    let keyed = fx.dir.path().join("keyed");
    // Every frame is half a second long on the frame clock.
    let mut h = harness_stepping(ArchivesModel::default(), 1400.0, Some(0.5));
    h.state_mut().open(five(&fx));
    wait(&mut h, "the sizes", done);
    h.state_mut().extract_dest = Some(keyed.clone());
    h.run();
    for key in [Key::Enter, Key::Space] {
        keyed_frames(&mut h, "Extract all 5 files", key);
        h.get_by_label(CLICK_TO_RUN);
        assert!(!keyed.exists(), "{key:?} wrote a folder");
        assert!(matches!(h.state().job, Job::Idle), "{key:?} started a job");
        // The page settles with the hint up: its expiry is a timed repaint, not a frame every tick.
        let mut elapsed = 0.5 * (1 + h.run()) as f64;
        h.get_by_label(CLICK_TO_RUN);
        // The settled frame asks to be woken exactly when the hint runs out, not a flat 3 s after a later frame.
        let wake = h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        let left = Duration::from_secs_f64(3.0 - elapsed);
        assert!(
            wake.abs_diff(left) < Duration::from_millis(50),
            "{key:?}: woken in {wake:?}, the hint has {left:?} left"
        );
        // It lasts 3 s, no less and no more.
        while h.query_by_label(CLICK_TO_RUN).is_some() {
            assert!(elapsed < 4.0, "{key:?}: the hint stays");
            h.step();
            elapsed += 0.5;
        }
        assert!(
            (3.0..=3.5).contains(&elapsed),
            "{key:?}: gone after {elapsed} s"
        );
        h.run();
    }
    // A pointer click acts and shows no hint.
    h.get_by_role_and_label(Role::Button, "Extract all 5 files")
        .click();
    wait(&mut h, "the extract", extracted);
    assert_eq!(files_below(&keyed).len(), 5);
    assert!(h.query_by_label(CLICK_TO_RUN).is_none());
}

#[test]
fn enter_on_open_archive_asks_for_a_file_and_shows_no_hint() {
    let m = ArchivesModel::default();
    let d = dialogs(&m, vec![None]);
    let mut h = harness(m);
    h.run();
    h.get_by_role_and_label(Role::Button, OPEN_BUTTON).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run_steps(2);
    answered(&mut h);
    assert_eq!(asked(&d), ["Open a BSA archive"]);
    assert!(h.query_by_label(CLICK_TO_RUN).is_none());
}

/// Review 15B-I1: an expanded result keeps the page at one accent button; its disclosure is not filled.
#[test]
fn an_expanded_result_keeps_one_accent() {
    let fx = Fx::new();
    // A Create result, its details open: Create is the accent, Show/Hide details is not.
    let (mut h, _) = create_tab(&fx, &my_mod(&fx));
    run_create(&mut h);
    // A pointer left over the last click would paint a hover fill.
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run();
    one_accent(&h, CREATE_BUTTON, &[]);
    // A Browse result with a not-written row and no Overwrite offer, expanded.
    let dest = fx.dir.path().join("out2");
    std::fs::create_dir_all(dest.join("m").join("a")).unwrap();
    let p = fx.put(
        "t2.bsa",
        &build(
            &[
                rec(b"m", b"a", b"file a", false),
                rec(b"m\\a", b"x.nif", b"xx", false),
            ],
            false,
            false,
            0x1,
        ),
    );
    let mut h = open_done(p);
    h.state_mut().extract_dest = Some(dest);
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 2 files")
        .click();
    wait(&mut h, "the extract", extracted);
    h.get_by_role_and_label(Role::Button, "Show 1 file").click();
    h.run();
    assert!(h.state().details_open());
    let rows = row_names(&h);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run();
    one_accent(&h, "Extract all 2 files", &rows);
}

/// Review 15B-I3: the hint's label going away must not move the next button's id: Don't replace keeps the focus across it.
#[test]
fn the_hint_expiring_leaves_dont_replace_focused() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let dest = fx.dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let mut h = harness_stepping(ArchivesModel::default(), 1400.0, Some(0.5));
    let m = h.state_mut();
    m.set_tab(PageTab::Create);
    m.set_create_input(input);
    m.create.dest = Some(dest.clone());
    h.run();
    let old = dest.join("MyMod.bsa");
    std::fs::write(&old, OLD_ARCHIVE).unwrap();
    start_and_wait_for_question(&mut h);
    h.get_by_role_and_label(Role::Button, REPLACE_ONE).focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.step();
    h.get_by_label(CLICK_TO_RUN);
    h.get_by_role_and_label(Role::Button, DONT_REPLACE).focus();
    h.step();
    assert!(h
        .get_by_role_and_label(Role::Button, DONT_REPLACE)
        .is_focused());
    for _ in 0..10 {
        h.step();
    }
    assert!(h.query_by_label(CLICK_TO_RUN).is_none(), "the hint stays");
    assert!(
        h.get_by_role_and_label(Role::Button, DONT_REPLACE)
            .is_focused(),
        "Don't replace lost the focus when the hint went"
    );
    h.key_press(Key::Enter);
    wait(&mut h, "Don't replace", created);
    assert_eq!(std::fs::read(&old).unwrap(), OLD_ARCHIVE);
}

/// Review 15B-R2-I1: the file-name heading is gone on the Create tab; the tab row keeps its ids, so Enter on the focused
/// Create tab leaves that tab focused.
#[test]
fn a_keyboard_tab_switch_keeps_the_focus() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    h.get_by_role_and_label(Role::Button, "Create tab").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().tab, PageTab::Create);
    assert!(
        h.get_by_role_and_label(Role::Button, "Create tab")
            .is_focused(),
        "the tab lost the focus when the heading went"
    );
}

/// Review 15B-R2-I2: in a row too narrow for the hint, the Extract row's labels still take one id each, so the
/// destination keeps the focus when the hint expires.
#[test]
fn the_hint_expiring_leaves_the_destination_focused() {
    let fx = Fx::new();
    let keyed = fx.dir.path().join("keyed");
    let mut h = harness_stepping(ArchivesModel::default(), 380.0, Some(0.5));
    h.state_mut().open(five(&fx));
    wait(&mut h, "the sizes", done);
    h.state_mut().extract_dest = Some(keyed.clone());
    h.run();
    keyed_frames(&mut h, "Extract all 5 files", Key::Enter);
    h.get_by_label(CLICK_TO_RUN);
    let dest = format!("{}{}", sdc_gui::ui::archives::DEST_NAME, keyed.display());
    h.get_by_role_and_label(Role::Button, &dest).focus();
    h.step();
    assert!(h.get_by_role_and_label(Role::Button, &dest).is_focused());
    for _ in 0..10 {
        h.step();
    }
    assert!(h.query_by_label(CLICK_TO_RUN).is_none(), "the hint stays");
    assert!(
        h.get_by_role_and_label(Role::Button, &dest).is_focused(),
        "the destination lost the focus when the hint went"
    );
}

/// Review 15B-R2-M1: one click on the details toggle is one click event.
#[test]
fn the_details_toggle_emits_one_click() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out3");
    std::fs::create_dir_all(dest.join("m").join("a")).unwrap();
    let p = fx.put(
        "t3.bsa",
        &build(
            &[
                rec(b"m", b"a", b"file a", false),
                rec(b"m\\a", b"x.nif", b"xx", false),
            ],
            false,
            false,
            0x1,
        ),
    );
    let mut h = open_done(p);
    h.state_mut().extract_dest = Some(dest);
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all 2 files")
        .click();
    wait(&mut h, "the extract", extracted);
    h.get_by_role_and_label(Role::Button, "Show 1 file").click();
    h.step();
    let clicks = h
        .output()
        .platform_output
        .events
        .iter()
        .filter(|e| matches!(e, egui::output::OutputEvent::Clicked(i) if i.label.as_deref() == Some("Show 1 file")))
        .count();
    assert_eq!(clicks, 1, "{:?}", h.output().platform_output.events);
}

// ---- Create in three sections, Options folded (Task 17, Note IN) ----

/// The Split archives at field's name.
const SIZE_FIELD: &str = "Split archives at";

/// Opens the Options section when it is folded.
fn ensure_options<S>(h: &mut Harness<'static, S>) {
    if h.query_by_label("Split archives at").is_some() {
        return;
    }
    if let Some(options) = h.query_by_role_and_label(Role::Button, "Options") {
        options.click();
        h.run();
    }
}

/// Leave out a file…, with the Options section open.
fn leave_out_file<S: Page>(h: &mut Harness<'static, S>) {
    wait(h, "the count", count_done);
    ensure_options(h);
    h.get_by_role_and_label(Role::Button, EXCLUDE_FILE).click();
}

/// The y of the node with this role and label.
fn top_of<S>(h: &Harness<'static, S>, role: Role, label: &str) -> f32 {
    h.get_by_role_and_label(role, label).rect().min.y
}

#[test]
fn create_shows_three_sections_with_options_folded() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    h.get_by_label("The folder that holds meshes, textures, scripts and so on");
    let folder = top_of(&h, Role::Label, "Mod folder");
    let output = top_of(&h, Role::Label, "Output");
    let create = top_of(&h, Role::Button, "Create archives");
    let options = top_of(&h, Role::Button, "Options");
    assert!(
        folder < output && output < create && create < options,
        "{folder} {output} {create} {options}"
    );
    // The accent button sits at the bottom right of Output, right of the Name field.
    let name = h.get_by_role_and_label(Role::TextInput, "Name").rect();
    let button = h.get_by_role_and_label(Role::Button, "Create archives");
    assert!(button.rect().min.x > name.max.x, "{:?}", button.rect());
    // Folded: nothing inside Options is drawn.
    for hidden in ["Split archives at", "Compression"] {
        assert!(h.query_by_label(hidden).is_none(), "{hidden} shows folded");
    }
    for name in ["Leave-out patterns", "Still-pack patterns"] {
        assert!(h
            .query_by_role_and_label(Role::MultilineTextInput, name)
            .is_none());
    }
    assert!(h
        .query_by_role_and_label(Role::Button, EXCLUDE_FILE)
        .is_none());
    h.get_by_role_and_label(Role::Button, "Options").click();
    h.run();
    for shown in ["Split archives at", "Compression", "Left out this run"] {
        h.get_by_label(shown);
    }
    for name in ["Leave-out patterns", "Still-pack patterns"] {
        h.get_by_role_and_label(Role::MultilineTextInput, name);
    }
    assert!(top_of(&h, Role::Label, "Split archives at") > options);
    for example in [
        "*.psd",
        "source\\**",
        "thismodsupports.json",
        "Files left out are listed after packing.",
    ] {
        h.get_by_label_contains(example);
    }
}

#[test]
fn the_folded_options_summarise_their_values() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    h.get_by_label("LZ4 · split at 2 GiB");
    // A blank line is no pattern.
    h.state_mut().create.exclude_text = "*.psd\n\nsource\\**\n".into();
    h.run();
    h.get_by_label("LZ4 · split at 2 GiB · 2 leave-out patterns");
    h.state_mut().create.mode = Mode::Stored;
    h.state_mut().create.max_size_text = "1.5".into();
    h.state_mut().create.exclude_text = "*.psd".into();
    h.run();
    h.get_by_label("Not compressed · split at 1.5 GiB · 1 leave-out pattern");
    h.state_mut().create.except_text = "keep.psd".into();
    h.state_mut().create.exclude_files = vec!["meshes\\a\\one.nif".into()];
    h.run();
    h.get_by_label(
        "Not compressed · split at 1.5 GiB · 1 leave-out pattern · 1 still-pack pattern · 1 picked file",
    );
    // Another pick alone moves the count the line reads.
    h.state_mut()
        .create
        .exclude_files
        .push("meshes\\a\\two.nif".into());
    h.run();
    h.get_by_label(
        "Not compressed · split at 1.5 GiB · 1 leave-out pattern · 1 still-pack pattern · 2 picked files",
    );
    // A typed suffix is shown as typed, with no unit added.
    h.state_mut().create.max_size_text = " 1900M ".into();
    h.run();
    h.get_by_label_contains("split at 1900M · 1 leave-out");
    // Open, the summary is the section's own content.
    wait(&mut h, "the count", count_done);
    h.get_by_role_and_label(Role::Button, "Options").click();
    h.run();
    assert!(h.query_by_label_contains("split at").is_none());
}

/// The size field's message line is always there, so a message does not push the controls below it down.
#[test]
fn the_size_message_does_not_move_the_form() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    h.get_by_role_and_label(Role::Button, "Options").click();
    h.run();
    let below = |h: &H| {
        (
            top_of(h, Role::Label, "Compression"),
            top_of(h, Role::MultilineTextInput, "Leave-out patterns"),
        )
    };
    let without = below(&h);
    h.state_mut().create.max_size_text = "abc".into();
    h.run();
    h.get_by_label(SIZE_FORMAT);
    assert_eq!(below(&h), without);
}

#[test]
fn a_folded_options_error_still_shows() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    h.state_mut().create.max_size_text = "abc".into();
    h.run();
    h.get_by_label(SIZE_FORMAT);
    assert_eq!(off(&h, "Create archives").as_deref(), Some(SIZE_FORMAT));
}

#[test]
fn no_name_hides_the_plugin_and_names_lines() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab_at(&fx, &my_mod(&fx), ONE_COLUMN);
    h.get_by_role_and_label(Role::CheckBox, "Also write MyMod.esp so the game loads the archives. A MyMod.esp that Tessalith did not write is kept.");
    h.get_by_label_contains("Writes MyMod.bsa in ");
    retype(&mut h, Role::TextInput, "Name", &[""]);
    assert!(h.query_all_by_role(Role::CheckBox).next().is_none());
    assert!(h.query_by_label_contains("Also write").is_none());
    assert!(h.query_by_label_contains("Writes ").is_none());
    assert!(h.query_by_label_contains(".bsa in").is_none());
    retype(&mut h, Role::TextInput, "Name", &["Other"]);
    h.get_by_label_contains("Also write Other.esp so the game");
    h.get_by_label_contains("Writes Other.bsa in ");
}

#[test]
fn the_output_line_names_the_destination_and_the_pairs() {
    let fx = Fx::new();
    let (h, dest) = create_tab_at(&fx, &my_mod(&fx), ONE_COLUMN);
    h.get_by_label(&format!(
        "Writes MyMod.bsa in {}. Past the size limit, more archives follow (MyMod - Textures.bsa, MyMod1.bsa and so on), with a numbered plugin such as MyMod1.esp to load each numbered set.",
        dest.display()
    ));
}

/// T17-04: on the frame a key first changes the Name, the tick and the output line name the new one only.
#[test]
fn a_name_edit_shows_only_the_new_name_on_its_first_frame() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab_at(&fx, &my_mod(&fx), ONE_COLUMN);
    h.get_by_role_and_label(Role::TextInput, "Name").focus();
    h.run_steps(2);
    h.key_press(Key::End);
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Name")
        .type_text("2");
    h.step();
    let shown = h
        .get_by_role_and_label(Role::TextInput, "Name")
        .value()
        .unwrap_or_default();
    assert!(
        shown.contains('2'),
        "premise: the field shows the key: {shown:?}"
    );
    let on_page: Vec<String> = h
        .query_all_by_label_contains("MyMod")
        .filter_map(|n| node_text(&n))
        .filter(|t| t.starts_with("Also write") || t.starts_with("Writes "))
        .collect();
    assert_eq!(on_page.len(), 2, "{on_page:?}");
    for t in &on_page {
        assert!(
            t.contains("MyMod2") && !t.contains("MyMod.") && !t.contains("MyMod1"),
            "an old name on the first frame: {t}"
        );
    }
}

#[test]
fn field_labels_share_one_column() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    ensure_options(&mut h);
    let label = |name: &str| h.get_by_role_and_label(Role::Label, name).rect();
    let labels = ["Name", "Destination", "Split archives at", "Compression"].map(label);
    let left = labels[0].min.x;
    for (rect, name) in
        labels
            .iter()
            .zip(["Name", "Destination", "Split archives at", "Compression"])
    {
        assert!((rect.min.x - left).abs() <= 1.0, "{name}: {rect:?}");
    }
    let destination = h
        .query_all_by_role(Role::Label)
        .find(|n| node_text(n).is_some_and(|t| t.starts_with("Destination: ")))
        .expect("the destination path")
        .rect();
    let values = [
        (
            "Name",
            h.get_by_role_and_label(Role::TextInput, "Name").rect(),
        ),
        ("the destination", destination),
        (
            "Split archives at",
            h.get_by_role_and_label(Role::TextInput, "Split archives at")
                .rect(),
        ),
        (
            "Compression",
            h.get_by_role_and_label(Role::RadioButton, "LZ4").rect(),
        ),
    ];
    let value_left = values[0].1.min.x;
    // B18: the fields start 104 px from the window's left (a 16 px page margin, an 80 px label cell, the gap).
    assert!((value_left - 104.0).abs() <= 1.0, "{value_left}");
    assert!((left - 16.0).abs() <= 1.0, "{left}");
    for (name, rect) in values {
        assert!((rect.min.x - value_left).abs() <= 1.0, "{name}: {rect:?}");
        assert!(
            rect.min.x >= labels.iter().map(|l| l.max.x).fold(0.0, f32::max),
            "{name} overlaps a label"
        );
    }
}

#[test]
fn a_path_uses_the_free_width_before_it_is_cut() {
    let fx = Fx::new();
    let long =
        PathBuf::from(r"D:\Mods\Skyrim\Some Long Collection Name\Packed Archives For Release");
    assert!(long.display().to_string().chars().count() > 60);
    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    h.state_mut().create.dest = Some(long.clone());
    h.run();
    let full = long.display().to_string();
    assert!(painted(&h, &full), "the wide row cut the path");
    // A narrow window cuts it in the middle, short of the Choose… button.
    let mut h = harness_at(ArchivesModel::default(), 560.0);
    let m = h.state_mut();
    m.set_tab(PageTab::Create);
    m.set_create_input(my_mod(&fx));
    m.create.dest = Some(long.clone());
    h.run();
    assert!(!painted(&h, &full));
    let cut = h
        .query_all_by_role(Role::Label)
        .find(|n| node_text(n).is_some_and(|t| t.starts_with("Destination: ")))
        .expect("the destination path")
        .rect();
    let choose = h.get_by_role_and_label(Role::Button, "Choose where the archives go");
    assert!(
        cut.max.x <= choose.rect().min.x,
        "{cut:?} {:?}",
        choose.rect()
    );
    assert!(h
        .output()
        .shapes
        .iter()
        .any(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.job.text.contains('…') && t.galley.job.text.ends_with("Packed Archives For Release"))));
}

/// The destination row's path label and Choose… button.
fn dest_row<S>(h: &Harness<'static, S>) -> (egui::Rect, egui::Rect) {
    let path = h
        .query_all_by_role(Role::Label)
        .find(|n| node_text(n).is_some_and(|t| t.starts_with("Destination: ")))
        .expect("the destination path")
        .rect();
    let choose = h
        .get_by_role_and_label(Role::Button, "Choose where the archives go")
        .rect();
    (path, choose)
}

/// T17-06: a path that fits in the row's last pixels is not cut; Choose… and its gap are already reserved.
#[test]
fn a_path_that_fits_the_last_pixels_is_not_cut() {
    let fx = Fx::new();
    let path = PathBuf::from(r"D:\Mods\Skyrim\Some Collection");
    let full = path.display().to_string();
    let page = |width: f32| {
        let mut h = harness_at(ArchivesModel::default(), width);
        let m = h.state_mut();
        m.set_tab(PageTab::Create);
        m.set_create_input(my_mod(&fx));
        m.create.dest = Some(path.clone());
        h.run();
        h
    };
    let wide = page(700.0);
    assert!(painted(&wide, &full), "premise: it fits at 700 px");
    let (label, choose) = dest_row(&wide);
    let natural = wide
        .output()
        .shapes
        .iter()
        .find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.job.text == full => Some(t.galley.size().x),
            _ => None,
        })
        .expect("the path is painted");
    let room = choose.min.x - wide.ctx.global_style().spacing.item_spacing.x - label.min.x;
    // Leave 4 px: inside the 8 px the old margin took.
    let narrow = page(700.0 - (room - natural) + 4.0);
    assert!(
        painted(&narrow, &full),
        "the path was cut with room to spare"
    );
}

/// T17-01: a path of up to four characters in a row narrower than its ellipsis still lays out.
#[test]
fn a_short_path_in_a_row_too_narrow_for_it_lays_out() {
    let fx = Fx::new();
    let mut h = harness_at(ArchivesModel::default(), 150.0);
    let m = h.state_mut();
    m.set_tab(PageTab::Create);
    m.set_create_input(my_mod(&fx));
    for p in ["", "C", "C:", "C:\\", "C:\\a"] {
        h.state_mut().create.dest = Some(PathBuf::from(p));
        h.run();
        path_label(&h, &format!("Destination: {p}"));
    }
}

#[test]
fn a_root_level_pick_is_refused_with_a_warning() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    let elsewhere = fx.put("elsewhere.txt", b"x");
    let d = dialogs(
        h.state(),
        vec![Some(input.join("readme.txt")), Some(elsewhere)],
    );
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    assert_eq!(asked(&d).len(), 1);
    assert!(h.state().create.exclude_files.is_empty());
    let warn = h.ctx.global_style().visuals.warn_fg_color;
    let root = "Files directly in the folder are never packed; no need to leave this one out.";
    h.get_by_label(root);
    assert_eq!(text_color(&h, root), Some(warn));
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    assert!(h.state().create.exclude_files.is_empty());
    assert_eq!(
        text_color(&h, sdc_gui::model::archives::OUTSIDE_INPUT),
        Some(warn)
    );
}

/// 4B-02, rule-edit trigger: on the frame a key first changes a box, the rows under it are the old text's no longer.
#[test]
fn an_edited_rule_never_shows_the_old_count_under_it() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &rules_mod(&fx));
    retype(
        &mut h,
        Role::MultilineTextInput,
        EXCLUDE_NAME,
        &["source\\**"],
    );
    wait(&mut h, "the count", ready);
    h.run();
    h.get_by_label("source\\** - 2 files");
    let (folder, left_out) = (
        "4 files can be packed, in meshes, scripts, textures",
        "2 files left out by your patterns",
    );
    h.get_by_label(folder);
    h.get_by_label(left_out);
    h.get_by_role_and_label(Role::MultilineTextInput, EXCLUDE_NAME)
        .type_text("x");
    h.step();
    let shown = h
        .get_by_role_and_label(Role::MultilineTextInput, EXCLUDE_NAME)
        .value()
        .unwrap_or_default();
    assert!(
        shown.contains('x'),
        "premise: the box shows the key: {shown:?}"
    );
    assert!(
        !painted(&h, "source\\** - 2 files"),
        "the old count shows under the edited rule"
    );
    // T18-01: the sentences above the boxes were drawn before the keystroke, from the old rules.
    for old in [folder, left_out] {
        assert!(!painted(&h, old), "{old:?} shows for the edited rule");
    }
}

/// T18-R2-04: any edit of a rule box hides both outcome sentences on the frame it first shows, also one that leaves the
/// accepted rules as they were (a space after the pattern, a blank line after it), and they come back on the next frame.
#[test]
fn a_text_only_edit_hides_both_outcome_sentences_for_one_frame() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &rules_mod(&fx));
    retype(
        &mut h,
        Role::MultilineTextInput,
        EXCLUDE_NAME,
        &["source\\**"],
    );
    wait(&mut h, "the count", ready);
    h.run();
    let (folder, left_out) = (
        "4 files can be packed, in meshes, scripts, textures",
        "2 files left out by your patterns",
    );
    for blank_line in [false, true] {
        h.get_by_label(folder);
        h.get_by_label(left_out);
        let before = h
            .get_by_role_and_label(Role::MultilineTextInput, EXCLUDE_NAME)
            .value()
            .unwrap_or_default();
        if blank_line {
            // One event, so the one frame this step runs is the frame that takes the key.
            h.input_mut().events.push(egui::Event::Key {
                key: Key::Enter,
                pressed: true,
                modifiers: Modifiers::NONE,
                repeat: false,
                physical_key: None,
            });
        } else {
            h.get_by_role_and_label(Role::MultilineTextInput, EXCLUDE_NAME)
                .type_text(" ");
        }
        h.step();
        let shown = h
            .get_by_role_and_label(Role::MultilineTextInput, EXCLUDE_NAME)
            .value()
            .unwrap_or_default();
        assert_ne!(shown, before, "premise: the box took the edit");
        for old in [folder, left_out] {
            assert!(
                !painted(&h, old),
                "{old:?} shows on the edit's frame (blank line: {blank_line})"
            );
        }
        h.input_mut().events.push(egui::Event::Key {
            key: Key::Enter,
            pressed: false,
            modifiers: Modifiers::NONE,
            repeat: false,
            physical_key: None,
        });
        h.step();
        for back in [folder, left_out] {
            assert!(painted(&h, back), "{back:?} did not come back");
        }
    }
}
/// T18-R2-01: the outcome sentences are laid out through egui's own cache, so a font reset (the glyph atlas is
/// rebuilt) lays them out again instead of painting a galley kept from before it.
#[test]
fn an_outcome_sentence_is_laid_out_again_after_a_font_reset() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &rules_mod(&fx));
    retype(
        &mut h,
        Role::MultilineTextInput,
        EXCLUDE_NAME,
        &["source\\**"],
    );
    wait(&mut h, "the count", ready);
    h.run();
    let line = "2 files left out by your patterns";
    let galley_of = |h: &H| {
        h.output().shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.job.text == line => Some(t.galley.clone()),
            _ => None,
        })
    };
    let before = galley_of(&h).expect("the sentence is painted");
    h.ctx.set_fonts(egui::FontDefinitions::default());
    h.step();
    h.step();
    let after = galley_of(&h).expect("the sentence is still painted");
    assert!(
        !std::sync::Arc::ptr_eq(&before, &after),
        "the sentence still paints the galley laid out before the font reset"
    );
}

/// T17-02: the still-pack count depends on the leave-out rules, so it goes with the old text of either box.
#[test]
fn an_edited_leave_out_rule_never_leaves_the_old_still_pack_count() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &rules_mod(&fx));
    retype(
        &mut h,
        Role::MultilineTextInput,
        EXCEPT_NAME,
        &["source\\keep.txt"],
    );
    retype(
        &mut h,
        Role::MultilineTextInput,
        EXCLUDE_NAME,
        &["source\\**"],
    );
    wait(&mut h, "the count", ready);
    h.run();
    h.get_by_label("source\\keep.txt - 1 file packed anyway");
    h.get_by_role_and_label(Role::MultilineTextInput, EXCLUDE_NAME)
        .type_text("x");
    h.step();
    assert!(
        !painted(&h, "source\\keep.txt - 1 file packed anyway"),
        "the old still-pack count shows under the edited leave-out rule"
    );
}

#[test]
fn stop_leaving_out_removes_the_row() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let (mut h, _dest) = create_tab(&fx, &input);
    dialogs(
        h.state(),
        vec![Some(input.join("meshes").join("a").join("one.nif"))],
    );
    leave_out_file(&mut h);
    answered(&mut h);
    h.run();
    assert_eq!(h.state().create.exclude_files, ["meshes\\a\\one.nif"]);
    h.get_by_label("meshes\\a\\one.nif");
    assert!(painted(&h, "×"), "the row's button reads ×");
    assert!(h.query_by_label("Remove meshes\\a\\one.nif").is_none());
    h.get_by_role_and_label(Role::Button, "Stop leaving out meshes\\a\\one.nif")
        .click();
    h.step();
    let clicks = h
        .output()
        .platform_output
        .events
        .iter()
        .filter(|e| matches!(e, egui::output::OutputEvent::Clicked(i) if matches!(i.label.as_deref(), Some("×" | "Stop leaving out meshes\\a\\one.nif"))))
        .count();
    assert_eq!(clicks, 1, "{:?}", h.output().platform_output.events);
    h.run();
    assert!(h.state().create.exclude_files.is_empty());
    assert!(h.query_by_label("meshes\\a\\one.nif").is_none());
}

// ---- Note IN14: the empty page and the recent archives ----

use sdc_gui::ui::archives::{DROP_HEADING, EMPTY_LINE, OPEN_ANOTHER};

/// `names` as one-file archives in `dir`, in that order.
fn small_archives(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|n| {
            let p = dir.join(format!("{n}.bsa"));
            let bytes = build(&[rec(b"meshes", b"x.nif", b"x", false)], true, false, 0x1);
            std::fs::write(&p, bytes).unwrap();
            p
        })
        .collect()
}

/// A page whose saved recent archives are `recent`.
fn page_with_recent(recent: &[PathBuf]) -> H {
    let s = ArchivesSettings {
        recent: recent.to_vec(),
        ..ArchivesSettings::default()
    };
    harness(ArchivesModel::from_settings(&s))
}

/// The colour the last frame painted `text` in.
fn text_color<S>(h: &Harness<'static, S>, text: &str) -> Option<egui::Color32> {
    h.output().shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text() == text => {
            let c = t.galley.job.sections.first()?.format.color;
            Some(if c == egui::Color32::PLACEHOLDER {
                t.override_text_color.unwrap_or(t.fallback_color)
            } else {
                c
            })
        }
        _ => None,
    })
}

/// The dash segments the last frame painted.
fn dashes<S>(h: &Harness<'static, S>) -> Vec<[egui::Pos2; 2]> {
    h.output()
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::LineSegment { points, .. } => Some(*points),
            _ => None,
        })
        .collect()
}

#[test]
fn the_empty_page_invites_a_drop() {
    let mut h = harness(ArchivesModel::default());
    h.run();
    let heading = h.get_by_label(DROP_HEADING).rect();
    let open = h.get_by_role_and_label(Role::Button, OPEN_BUTTON).rect();
    let line = h.get_by_label(EMPTY_LINE).rect();
    assert!(
        heading.bottom() <= open.top() && open.bottom() <= line.top(),
        "heading {heading:?}, button {open:?}, line {line:?}"
    );
    let size = h.ctx.global_style().text_styles[&egui::TextStyle::Heading].size;
    assert!(
        heading.height() >= size,
        "{heading:?} is not heading-sized ({size})"
    );
    let page = h.ctx.content_rect();
    for (what, r) in [("heading", heading), ("button", open), ("line", line)] {
        assert!(
            (r.center().x - page.center().x).abs() < 24.0,
            "{what} {r:?} is not centred in {page:?}"
        );
    }
    one_accent(&h, OPEN_BUTTON, &[]);
    // The drop outline is dashed (a solid rectangle paints no line segments) and surrounds the block.
    let dashes = dashes(&h);
    assert!(dashes.len() >= 8, "{} dashes", dashes.len());
    let around = heading.union(open).union(line);
    let hull = dashes.iter().flatten().fold(egui::Rect::NOTHING, |r, p| {
        r.union(egui::Rect::from_min_max(*p, *p))
    });
    assert!(hull.contains_rect(around), "{hull:?} around {around:?}");
    assert!(h.query_by_role(Role::Link).is_none(), "no recent archives");
}

#[test]
fn a_recent_archive_opens_on_click() {
    let fx = Fx::new();
    let sub = fx.dir.path().join("older");
    std::fs::create_dir_all(&sub).unwrap();
    let first = small_archives(fx.dir.path(), &["first"]).remove(0);
    let second = small_archives(&sub, &["second"]).remove(0);
    let mut h = page_with_recent(&[first.clone(), second.clone()]);
    h.run();
    // The name is the link; its folder is beside it.
    h.get_by_label(&fx.dir.path().to_string_lossy());
    h.get_by_label(&sub.to_string_lossy());
    h.get_by_role_and_label(Role::Link, "second.bsa").click();
    wait(&mut h, "the archive", done);
    assert_eq!(open_of(&h).archive.path(), second.as_path());
    assert!(
        h.query_by_role(Role::Link).is_none(),
        "the empty page is gone"
    );
}

#[test]
fn only_five_recent_archives_are_listed() {
    let fx = Fx::new();
    let all = small_archives(fx.dir.path(), &["a1", "a2", "a3", "a4", "a5", "a6", "a7"]);
    let mut h = page_with_recent(&all);
    h.run();
    assert_eq!(h.query_all_by_role(Role::Link).count(), 5);
}

/// The gui.toml `recent` archives after each of `opened` opens in one window, newest first and cut to five.
#[test]
fn recent_archives_are_saved_and_capped_at_five() {
    let fx = Fx::new();
    let files = small_archives(fx.dir.path(), &["a1", "a2", "a3", "a4", "a5", "a6"]);
    let path = fx.dir.path().join("gui.toml");
    GuiSettings::default().save(&path).unwrap();
    let mut h = app_on(&path);
    for f in &files {
        open_in(&mut h, f);
    }
    let want: Vec<PathBuf> = files[1..].iter().rev().cloned().collect();
    assert_eq!(raw_recent(&path), strs(&want.iter().collect::<Vec<_>>()));
}

/// Opens `p` in the window and waits for it to land (the app saves the recent list in that frame).
fn open_in(h: &mut Ha, p: &Path) {
    h.state_mut().archives.open(p.to_path_buf());
    wait(h, "the archive", |m| {
        opened(m).is_some_and(|o| o.archive.path() == p)
    });
}

/// Two windows on one gui.toml that starts with `start` as its recent archives.
fn two_windows(fx: &Fx, start: &[PathBuf]) -> (PathBuf, Ha, Ha) {
    let path = fx.dir.path().join("gui.toml");
    let mut s = GuiSettings::default();
    s.archives.recent = start.to_vec();
    s.save(&path).unwrap();
    let a = app_on(&path);
    let b = app_on(&path);
    (path, a, b)
}

#[test]
fn two_windows_keep_both_recent_archives() {
    let fx = Fx::new();
    let f = small_archives(
        fx.dir.path(),
        &["one", "two", "three", "four", "five", "a", "b"],
    );
    let (one, two, three, four, five_, a, b) = (&f[0], &f[1], &f[2], &f[3], &f[4], &f[5], &f[6]);
    let list = |path: &Path| saved(path).archives.recent;
    // From an empty list.
    let (path, mut wa, mut wb) = two_windows(&fx, &[]);
    open_in(&mut wa, a);
    assert_eq!(list(&path), std::slice::from_ref(a));
    open_in(&mut wb, b);
    assert_eq!(list(&path), [b.clone(), a.clone()]);
    drop((wa, wb));
    // From a full list: A's entries shift down, B's save adds its own and keeps A's.
    let full = [one, two, three, four, five_].map(Clone::clone);
    let (path, mut wa, mut wb) = two_windows(&fx, &full);
    open_in(&mut wa, a);
    assert_eq!(
        list(&path),
        [a, one, two, three, four].map(Clone::clone),
        "A's save"
    );
    open_in(&mut wb, b);
    assert_eq!(
        list(&path),
        [b, a, one, two, three].map(Clone::clone),
        "B's save"
    );
    drop((wa, wb));
    // B reopens the entry A pushed off the list: the reopened archive is the newest.
    let (path, mut wa, mut wb) = two_windows(&fx, &full);
    open_in(&mut wa, a);
    open_in(&mut wb, five_);
    assert_eq!(
        list(&path),
        [five_, a, one, two, three].map(Clone::clone),
        "B reopens the fifth"
    );
    drop((wa, wb));
    // B reopens the entry that is already first: it stays first.
    let (path, mut wa, mut wb) = two_windows(&fx, &full);
    open_in(&mut wa, a);
    open_in(&mut wb, one);
    assert_eq!(
        list(&path),
        [one, a, two, three, four].map(Clone::clone),
        "B reopens the first"
    );
}

/// Note IN14: the archives' own rule matches `[archives].recent` only; the project folders keep their ten.
#[test]
fn the_archives_merge_keeps_ten_recent_folders() {
    let fx = Fx::new();
    let f = small_archives(fx.dir.path(), &["a", "b"]);
    let (a, b) = (&f[0], &f[1]);
    let folders: Vec<PathBuf> = (1..=10)
        .map(|i| PathBuf::from(format!("D:\\Mods\\f{i}")))
        .collect();
    let path = fx.dir.path().join("gui.toml");
    let s = GuiSettings {
        recent: folders.clone(),
        ..GuiSettings::default()
    };
    s.save(&path).unwrap();
    let mut wa = app_on(&path);
    let mut wb = app_on(&path);
    open_in(&mut wb, b);
    wa.state_mut()
        .model
        .settings
        .push_recent(PathBuf::from("D:\\Mods\\f11"));
    open_in(&mut wa, a);
    let s = saved(&path);
    let mut want = vec![PathBuf::from("D:\\Mods\\f11")];
    want.extend(folders[..9].iter().cloned());
    assert_eq!(s.recent, want, "ten project folders, newest first");
    assert_eq!(s.archives.recent, [a.clone(), b.clone()]);
}

#[test]
fn an_older_settings_file_loads_no_recent_archives() {
    let fx = Fx::new();
    let a = small_archives(fx.dir.path(), &["a"]).remove(0);
    let path = fx.dir.path().join("gui.toml");
    std::fs::write(&path, "[archives]\nexclude = ['*.psd']\n").unwrap();
    let (s, error) = GuiSettings::load(&path);
    assert_eq!(error, None);
    assert!(s.archives.recent.is_empty());
    assert_eq!(s.archives.exclude, ["*.psd"]);
    let mut h = app_on(&path);
    open_in(&mut h, &a);
    let s = saved(&path);
    assert_eq!(s.archives.recent, [a]);
    assert_eq!(s.archives.exclude, ["*.psd"], "the rules are kept");
}

/// The load looks at no archive (an offline share would hold the start); the page drops a missing one.
#[test]
fn a_missing_recent_archive_is_dropped_by_the_page_not_the_load() {
    let fx = Fx::new();
    let kept = small_archives(fx.dir.path(), &["kept"]).remove(0);
    let gone = fx.dir.path().join("gone.bsa");
    let path = fx.dir.path().join("gui.toml");
    let mut s = GuiSettings::default();
    s.archives.recent = vec![gone, kept.clone()];
    s.save(&path).unwrap();
    assert_eq!(saved(&path).archives.recent, s.archives.recent);
    let mut h = app_on(&path);
    h.state_mut().archives.set_tab(PageTab::Browse);
    wait(&mut h, "the drop", |m| m.recent.len() == 1);
    h.get_by_role_and_label(Role::Link, "kept.bsa");
    assert!(h.query_by_label("gone.bsa").is_none());
}

#[test]
fn a_failed_open_offers_open_another() {
    use sdc_gui::model::picker::{PickerBackend, PickerKind, PickerSpec};
    struct Fake(PathBuf);
    impl PickerBackend for Fake {
        fn pick(&self, spec: &PickerSpec) -> Option<PathBuf> {
            matches!(spec.kind, PickerKind::File { .. }).then(|| self.0.clone())
        }
    }
    let fx = Fx::new();
    let bad = fx.put("notes.bsa", b"hello, this is text");
    let good = five(&fx);
    let m = ArchivesModel::default();
    m.picker.set_backend(Arc::new(Fake(good.clone())));
    let mut h = harness(m);
    h.state_mut().open(bad.clone());
    wait(
        &mut h,
        "the failure",
        |m| matches!(&m.browse, Browse::Failed { message, .. } if !message.is_empty()),
    );
    let reason = h.get_by_label("not a BSA archive").rect();
    let shown = h.get_by_label(&bad.to_string_lossy()).rect();
    let another = h.get_by_role_and_label(Role::Button, OPEN_ANOTHER).rect();
    assert!(
        reason.bottom() <= shown.top() && shown.bottom() <= another.top(),
        "reason {reason:?}, path {shown:?}, button {another:?}"
    );
    let error = h.ctx.global_style().visuals.error_fg_color;
    assert_eq!(text_color(&h, "not a BSA archive"), Some(error));
    assert!(
        h.query_by_role_and_label(Role::Button, OPEN_BUTTON)
            .is_none(),
        "one button opens a file"
    );
    one_accent(&h, OPEN_ANOTHER, &[]);
    h.get_by_role_and_label(Role::Button, OPEN_ANOTHER).click();
    wait(&mut h, "the other archive", done);
    assert_eq!(open_of(&h).archive.path(), good.as_path());
}

#[test]
fn no_extract_row_until_an_archive_is_open() {
    let fx = Fx::new();
    let bad = fx.put("notes.bsa", b"hello, this is text");
    let good = five(&fx);
    let none = |h: &H, state: &str| {
        for what in [
            "Extract",
            OPEN_WHEN_DONE,
            "All folders",
            "· LZ4",
            "Filter files",
        ] {
            assert!(
                h.query_all_by_label_contains(what).next().is_none(),
                "{state}: {what} is drawn"
            );
        }
    };
    let mut m = ArchivesModel::default();
    let (hold, rx) = channel();
    m.hold_messages.push_back(rx);
    let mut h = harness(m);
    h.run();
    none(&h, "empty");
    h.state_mut().open(good);
    h.run_steps(2);
    assert!(matches!(h.state().browse, Browse::Opening(_)));
    none(&h, "opening");
    for _ in 0..3 {
        hold.send(()).unwrap();
    }
    wait(&mut h, "the archive", done);
    h.get_by_label_contains("Extract all 5 files");
    h.get_by_label("Open folder when done");
    h.state_mut().open(bad);
    wait(
        &mut h,
        "the failure",
        |m| matches!(&m.browse, Browse::Failed { message, .. } if !message.is_empty()),
    );
    none(&h, "failed");
}

// ---- Note IN14, review fixes ----

/// The `[archives].recent` array as the file holds it, not as `GuiSettings::load` reads it (which cuts to
/// five).
fn raw_recent(path: &Path) -> Vec<String> {
    raw_table(path)["archives"]["recent"]
        .as_array()
        .expect("[archives].recent is written")
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

fn raw_table(path: &Path) -> toml::Table {
    toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn strs(paths: &[&PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|p| p.to_str().unwrap().to_string())
        .collect()
}

/// A path that is not Unicode (a lone surrogate), as a file or folder name can be on Windows.
fn lone_surrogate(dir: &Path, name: &str) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    wide.insert(1, 0xD800);
    dir.join(std::ffi::OsString::from_wide(&wide))
}

#[test]
fn a_non_unicode_archive_cannot_erase_the_other_windows_save() {
    let fx = Fx::new();
    let good = small_archives(fx.dir.path(), &["good"]).remove(0);
    let bad = lone_surrogate(fx.dir.path(), "x.bsa");
    std::fs::write(
        &bad,
        build(&[rec(b"meshes", b"x.nif", b"x", false)], true, false, 0x1),
    )
    .unwrap();
    assert!(bad.to_str().is_none(), "premise: the name is not Unicode");
    let (path, mut wa, mut wb) = two_windows(&fx, &[]);
    open_in(&mut wa, &good);
    wa.state_mut().model.settings.archives.exclude = vec!["*.psd".into()];
    wa.state_mut().model.save_settings();
    open_in(&mut wb, &bad);
    let raw = raw_table(&path);
    assert_eq!(
        raw["archives"]["exclude"].as_array().unwrap(),
        &[toml::Value::from("*.psd")],
        "A's rule survives B's open"
    );
    assert_eq!(raw_recent(&path), strs(&[&good]), "A's history survives");
    assert!(
        !wb.state().model.settings.archives.recent.contains(&bad),
        "a path the file cannot hold stays out of the settings"
    );
}

#[test]
fn a_non_unicode_project_folder_cannot_erase_the_other_windows_save() {
    let fx = Fx::new();
    let (path, mut wa, mut wb) = two_windows(&fx, &[]);
    wa.state_mut().model.settings.archives.exclude = vec!["*.psd".into()];
    wa.state_mut().model.save_settings();
    let bad = lone_surrogate(fx.dir.path(), "folder");
    let b = &mut wb.state_mut().model;
    b.settings.push_recent(bad);
    b.save_settings();
    assert_eq!(
        raw_table(&path)["archives"]["exclude"].as_array().unwrap(),
        &[toml::Value::from("*.psd")]
    );
}

/// T16-R2-01: B's own edit is saved, A's rule survives, and the HDRI path the file cannot hold is left out.
#[test]
fn a_non_unicode_hdri_path_cannot_block_the_other_windows_save() {
    let fx = Fx::new();
    let (path, mut wa, mut wb) = two_windows(&fx, &[]);
    wa.state_mut().model.settings.archives.exclude = vec!["*.psd".into()];
    wa.state_mut().model.save_settings();
    let bad = lone_surrogate(fx.dir.path(), "sky.hdr");
    assert!(bad.to_str().is_none(), "premise");
    let b = &mut wb.state_mut().model;
    b.settings.layout.hdri_file = Some(bad);
    b.set_analysis_cache_mb(600);
    let raw = raw_table(&path);
    assert_eq!(
        raw["analysis_cache_mb"].as_integer(),
        Some(600),
        "B's own edit is saved"
    );
    assert_eq!(
        raw["archives"]["exclude"].as_array().unwrap(),
        &[toml::Value::from("*.psd")],
        "A's rule survives"
    );
    assert!(
        raw.get("layout").and_then(|l| l.get("hdri_file")).is_none(),
        "the path the file cannot hold is left out"
    );
}

#[test]
fn a_reopened_archive_leads_even_when_the_other_window_never_saw_it_move() {
    let fx = Fx::new();
    let f = small_archives(fx.dir.path(), &["one", "two", "three", "four", "five", "b"]);
    let full = [&f[0], &f[1], &f[2], &f[3], &f[4]].map(Clone::clone);
    let (path, mut wa, mut wb) = two_windows(&fx, &full);
    open_in(&mut wa, &f[4]);
    assert_eq!(
        raw_recent(&path),
        strs(&[&f[4], &f[0], &f[1], &f[2], &f[3]])
    );
    open_in(&mut wb, &f[5]);
    assert_eq!(
        raw_recent(&path),
        strs(&[&f[5], &f[4], &f[0], &f[1], &f[2]])
    );
}

#[test]
fn the_empty_page_follows_another_windows_save() {
    let fx = Fx::new();
    let a = small_archives(fx.dir.path(), &["opened_elsewhere"]).remove(0);
    let (_path, mut wa, mut wb) = two_windows(&fx, &[]);
    wb.state_mut().archives.set_tab(PageTab::Browse);
    wb.run_steps(3);
    assert!(wb.query_by_role(Role::Link).is_none(), "premise");
    open_in(&mut wa, &a);
    wb.state_mut().model.set_analysis_cache_mb(600);
    wb.run_steps(3);
    wb.get_by_role_and_label(Role::Link, "opened_elsewhere.bsa");
}

#[test]
fn an_unrelated_save_publishes_a_clean_archive_list() {
    let fx = Fx::new();
    let f = small_archives(fx.dir.path(), &["p1", "p2", "p3", "p4", "p5", "p6"]);
    let (path, _wa, mut wb) = two_windows(&fx, &[]);
    let quoted: Vec<String> = [&f[0], &f[0], &f[1], &f[2], &f[3], &f[4], &f[5]]
        .iter()
        .map(|p| format!("'{}'", p.display()))
        .collect();
    std::fs::write(
        &path,
        format!("[archives]\nrecent = [{}]\n", quoted.join(", ")),
    )
    .unwrap();
    wb.state_mut().model.set_analysis_cache_mb(600);
    assert_eq!(
        raw_recent(&path),
        strs(&[&f[0], &f[1], &f[2], &f[3], &f[4]]),
        "no duplicate, five at most, in the file's order"
    );
    // A load shows an archive once.
    std::fs::write(
        &path,
        format!("[archives]\nrecent = [{0}, {0}]\n", quoted[0]),
    )
    .unwrap();
    assert_eq!(saved(&path).archives.recent, [f[0].clone()]);
}

#[test]
fn the_fifth_recent_link_scrolls_into_reach_in_a_short_window() {
    let fx = Fx::new();
    let all = small_archives(fx.dir.path(), &["a1", "a2", "a3", "a4", "a5"]);
    let path = fx.dir.path().join("gui.toml");
    let mut s = GuiSettings::default();
    s.archives.recent = all.clone();
    s.save(&path).unwrap();
    let project = fx.dir.path().join("project");
    std::fs::create_dir_all(project.join("textures")).unwrap();
    image::RgbImage::from_pixel(4, 4, image::Rgb([9, 9, 9]))
        .save(project.join("textures").join("a.png"))
        .unwrap();
    let mut m = model_on(&path);
    m.open_folder(project);
    assert!(m.wait_idle(Duration::from_secs(60)), "planning finished");
    m.toggle_tab(sdc_gui::model::bottom::BottomTab::Problems);
    assert!(m.bottom.open, "premise: the drawer is open");
    let mut h = app_with(m);
    h.state_mut().archives.set_tab(PageTab::Browse);
    h.set_size(egui::vec2(1400.0, 520.0));
    h.run_steps(4);
    let drawer_top = |h: &Ha| {
        sdc_gui::ui::panel_ids::panel_rect(&h.ctx, "bottom")
            .unwrap()
            .top()
    };
    let last = h.get_by_role_and_label(Role::Link, "a5.bsa");
    assert!(
        last.rect().bottom() > drawer_top(&h),
        "premise: the fifth link is behind the drawer ({:?}, drawer at {})",
        last.rect(),
        drawer_top(&h)
    );
    last.scroll_to_me();
    h.run_steps(4);
    let last = h.get_by_role_and_label(Role::Link, "a5.bsa");
    assert!(
        last.rect().bottom() <= drawer_top(&h),
        "{:?} is behind the drawer at {}",
        last.rect(),
        drawer_top(&h)
    );
    last.click();
    wait(&mut h, "the archive", done);
    let open = opened(&h.state().archives).expect("the archive is open");
    assert_eq!(open.archive.path(), all[4].as_path());
}

#[test]
fn the_empty_block_is_centred_vertically_when_it_fits() {
    let mut h = harness(ArchivesModel::default());
    h.run();
    h.run_steps(3);
    let page = h.ctx.content_rect();
    // The Browse viewport starts under the tab bar, whose lowest widget is the tab itself.
    let tabs = h.get_by_label("Browse and extract tab").rect();
    let viewport = egui::Rect::from_min_max(egui::pos2(page.left(), tabs.bottom()), page.max);
    // Only the outline's short dashes: the tab bar's rule is a long line segment too.
    let hull = dashes(&h)
        .iter()
        .filter(|s| (s[1] - s[0]).length() < 20.0)
        .flatten()
        .fold(egui::Rect::NOTHING, |r, p| {
            r.union(egui::Rect::from_min_max(*p, *p))
        });
    let off = hull.center().y - viewport.center().y;
    assert!(
        off.abs() < 12.0,
        "the outline's centre {:?} is {off} px from the viewport's {:?} (page {page:?}, tabs {tabs:?}, hull {hull:?})",
        hull.center(),
        viewport.center()
    );
}

#[test]
fn recent_archives_are_reached_by_tab_with_their_folder_beside() {
    let fx = Fx::new();
    let sub = fx.dir.path().join("older");
    std::fs::create_dir_all(&sub).unwrap();
    let first = small_archives(fx.dir.path(), &["first"]).remove(0);
    let second = small_archives(&sub, &["second"]).remove(0);
    let mut h = page_with_recent(&[first.clone(), second.clone()]);
    h.run();
    h.get_by_role_and_label(Role::Button, OPEN_BUTTON).focus();
    h.run();
    for want in ["first.bsa", "second.bsa"] {
        h.key_press(Key::Tab);
        h.run_steps(2);
        assert!(
            h.get_by_role_and_label(Role::Link, want).is_focused(),
            "Tab did not reach {want}"
        );
    }
    let link = h.get_by_role_and_label(Role::Link, "second.bsa").rect();
    let folder = h.get_by_label(&sub.to_string_lossy()).rect();
    assert!(
        (folder.center().y - link.center().y).abs() < 4.0 && folder.left() >= link.right(),
        "folder {folder:?} is not beside {link:?}"
    );
    h.key_press(Key::Enter);
    wait(&mut h, "the archive", done);
    assert_eq!(open_of(&h).archive.path(), second.as_path());
}

/// An archive that disappears after both windows loaded stays in the file while a merge reads it; only the page drops it.
#[test]
fn a_merge_read_keeps_a_vanished_archive_and_the_page_drops_it() {
    let fx = Fx::new();
    let f = small_archives(fx.dir.path(), &["stay", "vanish"]);
    let start = [f[0].clone(), f[1].clone()];
    let (path, mut wa, mut wb) = two_windows(&fx, &start);
    std::fs::remove_file(&f[1]).unwrap();
    wa.state_mut().model.set_analysis_cache_mb(700);
    wb.state_mut().model.set_analysis_cache_mb(800);
    assert_eq!(raw_recent(&path), strs(&[&f[0], &f[1]]));
    let mut h = app_on(&path);
    wait(&mut h, "the drop", |m| m.recent.len() == 1);
    let model = &mut h.state_mut().model;
    assert_eq!(model.settings.archives.recent, [f[0].clone()]);
    // A save that merges the file's list brings it back, and the page drops it again.
    model.set_analysis_cache_mb(900);
    assert_eq!(model.settings.archives.recent.len(), 2, "premise");
    wait(&mut h, "the second drop", |m| m.recent.len() == 1);
}

#[test]
fn an_empty_recent_list_is_written_as_an_empty_array() {
    let fx = Fx::new();
    let path = fx.dir.path().join("gui.toml");
    GuiSettings::default().save(&path).unwrap();
    assert_eq!(raw_recent(&path), Vec::<String>::new());
}

// ---- Create beside its archives (Task 19, Note IN) ----

/// A window too narrow for the second column (the page is under `FORM_WIDTH + 360`).
const ONE_COLUMN: f32 = 900.0;
const WILL_WRITE: &str = "Will write";

fn tick_text(name: &str) -> String {
    format!("Also write {name}.esp so the game loads the archives. A {name}.esp that Tessalith did not write is kept.")
}

fn esp_line(name: &str) -> String {
    format!("{name}.esp, which loads it. A {name}.esp that Tessalith did not write is kept, with a warning after the run")
}

fn more_line(n: &str) -> String {
    format!("If it grows past the limit, more archives follow: {n} - Textures.bsa for textures, then numbered archives ({n}1.bsa, {n}1 - Textures.bsa and on). Create asks for a plugin for each numbered set, {n}1.esp and on; one that Tessalith did not write is kept, with a warning.")
}

/// The Create tab in a window `width` wide, `input` chosen and `<fx>\out` as the destination.
fn create_tab_at(fx: &Fx, input: &Path, width: f32) -> (H, PathBuf) {
    let dest = fx.dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let mut h = harness_at(ArchivesModel::default(), width);
    let m = h.state_mut();
    m.set_tab(PageTab::Create);
    m.set_create_input(input.to_path_buf());
    m.create.dest = Some(dest.clone());
    h.run();
    wait(&mut h, "the count", count_done);
    (h, dest)
}

/// The names of the files in `dir`, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn a_wide_window_shows_what_will_be_written() {
    let fx = Fx::new();
    let (mut h, dest) = create_tab(&fx, &my_mod(&fx));
    h.get_by_label(WILL_WRITE);
    h.get_by_label(&format!("MyMod.bsa in {}", dest.display()));
    h.get_by_label(&more_line("MyMod"));
    // The one-line form of the same facts is for the narrow page.
    assert!(h.query_by_label_contains("Writes MyMod.bsa in").is_none());
    assert!(
        h.query_by_label_contains("MyMod.esp, which loads it")
            .is_none(),
        "the tick is off"
    );
    h.get_by_role_and_label(Role::CheckBox, &tick_text("MyMod"))
        .click();
    h.run();
    h.get_by_label(&esp_line("MyMod"));
    h.get_by_role_and_label(Role::CheckBox, &tick_text("MyMod"))
        .click();
    h.run();
    assert!(h
        .query_by_label_contains("MyMod.esp, which loads it")
        .is_none());
    // A new Name is on the first frame it shows.
    retype(&mut h, Role::TextInput, "Name", &["Other"]);
    h.get_by_label(&format!("Other.bsa in {}", dest.display()));
    h.get_by_label(&more_line("Other"));
}

#[test]
fn the_preview_matches_a_run_that_keeps_a_foreign_plugin() {
    let fx = Fx::new();
    let (mut h, dest) = create_tab(&fx, &my_mod(&fx));
    let sentinel = noise(48, 11);
    std::fs::write(dest.join("MyMod.esp"), &sentinel).unwrap();
    h.state_mut().create.loader_plugin = true;
    h.run();
    h.get_by_label(&esp_line("MyMod"));
    run_create(&mut h);
    assert_eq!(std::fs::read(dest.join("MyMod.esp")).unwrap(), sentinel);
    assert!(create_ok(h.state()).pack.plugins.is_empty());
    assert!(
        h.state()
            .warning_rows()
            .iter()
            .any(|w| w.starts_with("Warning: MyMod.esp is already there and was kept")),
        "{:?}",
        h.state().warning_rows()
    );
    h.get_by_label_contains("Warning: MyMod.esp is already there and was kept");
}

#[test]
fn the_preview_matches_a_split_pair() {
    let fx = Fx::new();
    let input = fx.dir.path().join("two").join("MyMod");
    std::fs::create_dir_all(input.join("meshes").join("a")).unwrap();
    for (n, seed) in [("a.nif", 1), ("b.nif", 2)] {
        std::fs::write(input.join("meshes").join("a").join(n), noise(5000, seed)).unwrap();
    }
    let (mut h, dest) = create_tab(&fx, &input);
    let sentinel = noise(48, 12);
    std::fs::write(dest.join("MyMod1.esp"), &sentinel).unwrap();
    h.state_mut().create.max_size_text = "0.000008".into();
    h.run();
    // What the page says before the run.
    let before = [
        format!("MyMod.bsa in {}", dest.display()),
        more_line("MyMod"),
    ];
    for line in &before {
        h.get_by_label(line);
    }
    run_create(&mut h);
    // The cap split the two meshes, and the run wrote the names the preview describes.
    let written: Vec<String> = create_ok(h.state())
        .pack
        .archives
        .iter()
        .map(|a| a.file_name.clone())
        .collect();
    assert_eq!(written, ["MyMod.bsa", "MyMod1.bsa"]);
    // `_sdc` holds Create's record.
    let files: Vec<String> = names_in(&dest)
        .into_iter()
        .filter(|n| n != "_sdc")
        .collect();
    assert_eq!(files, ["MyMod.bsa", "MyMod1.bsa", "MyMod1.esp"]);
    let preview = before.join(" ");
    for name in &written {
        assert!(
            preview.contains(name.as_str()),
            "{name} is not in the preview"
        );
    }
    // The numbered set's plugin is the foreign one: kept, with its warning, and no plugin the preview did not name.
    assert_eq!(std::fs::read(dest.join("MyMod1.esp")).unwrap(), sentinel);
    assert!(create_ok(h.state()).pack.plugins.is_empty());
    assert!(preview.contains("MyMod1.esp"));
    h.get_by_label_contains("Warning: MyMod1.esp is already there and was kept");
}

#[test]
fn after_a_create_the_archives_are_cards_with_open() {
    let fx = Fx::new();
    let (mut h, dest) = create_tab(&fx, &my_mod(&fx));
    std::fs::write(dest.join("MyMod.esp"), noise(48, 13)).unwrap();
    h.state_mut().create.loader_plugin = true;
    h.run();
    run_create(&mut h);
    let create = h.get_by_role_and_label(Role::Button, CREATE_BUTTON).rect();
    let open = h.get_by_role_and_label(Role::Button, "Open MyMod.bsa");
    let card = h
        .get_by_label_contains("MyMod.bsa  ")
        .value()
        .unwrap_or_default();
    assert!(
        card.contains("  7 files (3 LZ4, 4 not compressed) · flags "),
        "{card}"
    );
    // The card is beside the form, and the warning is above it.
    assert!(
        open.rect().min.x > create.max.x,
        "{:?} {create:?}",
        open.rect()
    );
    let warning = h
        .get_by_label_contains("Warning: MyMod.esp is already there and was kept")
        .rect();
    let first_card = h.get_by_label_contains("MyMod.bsa  ").rect();
    assert!(
        warning.max.y <= first_card.min.y,
        "{warning:?} {first_card:?}"
    );
    assert!(h.query_by_label(WILL_WRITE).is_none());
    open.click();
    wait(&mut h, "the created archive", done);
    assert_eq!(h.state().tab, PageTab::Browse);
    assert_eq!(open_of(&h).archive.path(), dest.join("MyMod.bsa"));
}

#[test]
fn a_narrow_window_keeps_one_column() {
    let fx = Fx::new();
    let (mut h, dest) = create_tab_at(&fx, &my_mod(&fx), ONE_COLUMN);
    assert!(h.query_by_label(WILL_WRITE).is_none());
    h.get_by_label(&format!(
        "Writes MyMod.bsa in {}. Past the size limit, more archives follow (MyMod - Textures.bsa, MyMod1.bsa and so on), with a numbered plugin such as MyMod1.esp to load each numbered set.",
        dest.display()
    ));
    run_create(&mut h);
    let create = h.get_by_role_and_label(Role::Button, CREATE_BUTTON).rect();
    let open = h
        .get_by_role_and_label(Role::Button, "Open MyMod.bsa")
        .rect();
    assert!(open.min.y > create.max.y, "{open:?} {create:?}");
    assert!(h.query_by_label(WILL_WRITE).is_none());
}

/// The narrowest window width (whole points, found by bisection) at which the second column shows.
fn column_edge(fx: &Fx, input: &Path) -> f32 {
    let wide = |width: f32| {
        let (h, _) = create_tab_at(fx, input, width);
        h.query_by_label(WILL_WRITE).is_some()
    };
    assert!(!wide(1100.0) && wide(1200.0));
    let (mut lo, mut hi) = (1100.0_f32, 1200.0_f32);
    while hi - lo > 1.0 {
        let mid = ((lo + hi) / 2.0).floor();
        if wide(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// T19-01: the Name editor keeps its focus, and typing goes on, as one window crosses the threshold both ways.
#[test]
fn crossing_the_threshold_keeps_the_focus_in_name() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let edge = column_edge(&fx, &input);
    let (mut h, _dest) = create_tab(&fx, &input);
    h.get_by_role_and_label(Role::TextInput, "Name").focus();
    h.run_steps(2);
    h.key_press(Key::End);
    h.run_steps(2);
    let mut typed = String::from("MyMod");
    for (width, wide) in [
        (edge - 1.0, false),
        (edge, true),
        (edge - 1.0, false),
        (1400.0, true),
    ] {
        h.set_size(egui::vec2(width, 800.0));
        h.run_steps(3);
        assert_eq!(h.query_by_label(WILL_WRITE).is_some(), wide, "{width}");
        let name = h.get_by_role_and_label(Role::TextInput, "Name");
        assert!(name.is_focused(), "Name lost the focus at {width}");
        name.type_text("x");
        typed.push('x');
        h.run_steps(2);
        assert_eq!(h.state().create.name, typed, "at {width}");
    }
}

/// T19-02: on the first frame after a key, the wide column and the tick name only the new Name; an empty Name clears them.
#[test]
fn a_wide_name_edit_shows_only_the_new_name_on_its_first_frame() {
    let fx = Fx::new();
    let (mut h, dest) = create_tab(&fx, &my_mod(&fx));
    h.state_mut().create.loader_plugin = true;
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Name").focus();
    h.run_steps(2);
    h.key_press(Key::End);
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Name")
        .type_text("2");
    h.step();
    let shown = h
        .get_by_role_and_label(Role::TextInput, "Name")
        .value()
        .unwrap_or_default();
    assert!(
        shown.contains('2'),
        "premise: the field shows the key: {shown:?}"
    );
    let on_page: Vec<String> = h
        .query_all_by_label_contains("MyMod")
        .filter_map(|n| node_text(&n))
        .filter(|t| {
            t.starts_with("Also write") || t.starts_with("MyMod") || t.starts_with("If it grows")
        })
        .collect();
    assert_eq!(on_page.len(), 4, "{on_page:?}");
    for expected in [
        tick_text("MyMod2"),
        format!("MyMod2.bsa in {}", dest.display()),
        esp_line("MyMod2"),
        more_line("MyMod2"),
    ] {
        assert!(on_page.contains(&expected), "{expected} not in {on_page:?}");
    }
    retype(&mut h, Role::TextInput, "Name", &[""]);
    for gone in ["which loads it", "Also write", "If it grows", ".bsa in"] {
        assert!(h.query_by_label_contains(gone).is_none(), "{gone}");
    }
    h.get_by_label(WILL_WRITE);
}

const SPELLING_KEPT: &str =
    "An earlier run in this folder wrote MyMod.bsa, so Create keeps that spelling.";

/// T19-05: after a run, the same destination with the Name in another case keeps the first spelling, and the preview
/// says so before the run does.
#[test]
fn a_case_only_rerun_says_the_existing_spelling_is_kept() {
    let fx = Fx::new();
    let (mut h, dest) = create_tab(&fx, &my_mod(&fx));
    assert!(h.query_by_label_contains("keeps that spelling").is_none());
    run_create(&mut h);
    assert!(names_in(&dest).contains(&"MyMod.bsa".to_owned()));
    assert!(h.query_by_label_contains("keeps that spelling").is_none());
    retype(&mut h, Role::TextInput, "Name", &["mymod"]);
    h.get_by_label(SPELLING_KEPT);
    h.get_by_role_and_label(Role::Button, DISMISS_NAME).click();
    h.run();
    h.get_by_role_and_label(Role::Button, CREATE_BUTTON).click();
    wait(&mut h, "the rerun or its question", |m| {
        is_asked(m) || created(m)
    });
    if is_asked(h.state()) {
        h.get_by_role_and_label(Role::Button, REPLACE_ONE).click();
        wait(&mut h, "the rerun", created);
    }
    let bsas: Vec<String> = names_in(&dest)
        .into_iter()
        .filter(|n| n.to_ascii_lowercase().ends_with(".bsa"))
        .collect();
    assert_eq!(bsas, ["MyMod.bsa"]);
    assert_eq!(create_ok(h.state()).pack.archives[0].file_name, "MyMod.bsa");
}

/// T19-R2-03: the packer reuses a recorded `MyMod.BSA` as spelled, so the note names that file, not a lower-case one.
#[test]
fn the_spelling_note_names_a_recorded_upper_case_extension() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    run_create(&mut h);
    let m = h.state_mut();
    let Job::Created {
        options,
        mut result,
    } = std::mem::replace(&mut m.job, Job::Idle)
    else {
        panic!("no create result");
    };
    result.as_mut().unwrap().pack.archives[0].file_name = "MyMod.BSA".into();
    m.land_create(options, result);
    h.run();
    retype(&mut h, Role::TextInput, "Name", &["mymod"]);
    h.get_by_label("An earlier run in this folder wrote MyMod.BSA, so Create keeps that spelling.");
}

/// T19-R2-04: the note follows the destination's folder, not its spelling: another spelling of the same folder
/// keeps it, and a different folder does not.
#[test]
fn the_spelling_note_compares_folders_not_spellings() {
    let fx = Fx::new();
    let (mut h, dest) = create_tab(&fx, &my_mod(&fx));
    run_create(&mut h);
    let elsewhere = fx.dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    retype(&mut h, Role::TextInput, "Name", &["mymod"]);
    h.get_by_label(SPELLING_KEPT);
    h.state_mut().create.dest = Some(dest.join("..").join("out"));
    h.run_steps(3);
    h.get_by_label(SPELLING_KEPT);
    let upper = dest.with_file_name("OUT");
    if upper.is_dir() {
        h.state_mut().create.dest = Some(upper);
        h.run_steps(3);
        h.get_by_label(SPELLING_KEPT);
    } else {
        eprintln!("skipped: the case alias of out is a different folder on this volume");
    }
    h.state_mut().create.dest = Some(elsewhere);
    h.run_steps(3);
    assert!(h.query_by_label_contains("keeps that spelling").is_none());
}

/// What a frame painted for the Name field, read from the tessellated shapes (Note IN20). The tuple fields are the
/// inputs to compositing, not its result.
struct NamePaint {
    /// The glyph colour after the override or fallback and `opacity_factor`, and the field's fill over the panel.
    text_over_fill: (egui::Color32, egui::Color32),
    /// The edge's strongest vertex colour in the tessellated frame mesh, `None` when no edge was painted.
    edge: Option<egui::Color32>,
    fill: egui::Color32,
}

fn flat_shapes<'a>(
    shape: &'a egui::Shape,
    clip: &'a egui::epaint::ClippedShape,
    out: &mut Vec<(&'a egui::epaint::ClippedShape, &'a egui::Shape)>,
) {
    match shape {
        egui::Shape::Vec(v) => v.iter().for_each(|s| flat_shapes(s, clip, out)),
        s => out.push((clip, s)),
    }
}

/// `src` (premultiplied) over the opaque `dst`.
fn over(src: egui::Color32, dst: egui::Color32) -> egui::Color32 {
    let k = 255 - u16::from(src.a());
    let mix = |s: u8, d: u8| (u16::from(s) + (u16::from(d) * k + 127) / 255).min(255) as u8;
    egui::Color32::from_rgb(
        mix(src.r(), dst.r()),
        mix(src.g(), dst.g()),
        mix(src.b(), dst.b()),
    )
}

/// WCAG contrast ratio of two opaque colours.
fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
    let lum = |c: egui::Color32| {
        let lin = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The strongest vertex colour `shape` tessellates to at the context's pixels per point.
fn strongest_vertex(
    h: &H,
    clip: &egui::epaint::ClippedShape,
    shape: egui::Shape,
) -> Option<egui::Color32> {
    h.ctx
        .tessellate(
            vec![egui::epaint::ClippedShape {
                clip_rect: clip.clip_rect,
                transform_after_tessellation: clip.transform_after_tessellation,
                shape,
            }],
            h.ctx.pixels_per_point(),
        )
        .iter()
        .filter_map(|p| match &p.primitive {
            egui::epaint::Primitive::Mesh(m) => m
                .vertices
                .iter()
                .map(|v| v.color)
                .filter(|c| c.a() > 0)
                .max_by_key(|c| c.a()),
            egui::epaint::Primitive::Callback(_) => None,
        })
        .max_by_key(|c| c.a())
}

/// The painted glyph colour of the text shape reading `text`, after the override or fallback and `opacity_factor`.
fn glyph_of(h: &H, text: &str) -> egui::Color32 {
    let mut flat = Vec::new();
    for c in &h.output().shapes {
        flat_shapes(&c.shape, c, &mut flat);
    }
    let (clip, t) = flat
        .iter()
        .rev()
        .find_map(|(clip, s)| match s {
            egui::Shape::Text(t) if t.galley.job.text == text => Some((*clip, t)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{text:?} was not painted"));
    strongest_vertex(h, clip, egui::Shape::Text(t.clone()))
        .unwrap_or_else(|| panic!("{text:?} tessellated to nothing"))
}

fn panel_fill(h: &H) -> egui::Color32 {
    h.ctx.global_style().visuals.panel_fill
}

/// A label's glyph over the panel behind it.
fn label_contrast(h: &H, text: &str) -> f32 {
    let panel = panel_fill(h);
    contrast(over(glyph_of(h, text), panel), panel)
}

fn name_paint(h: &H) -> NamePaint {
    let field = h.get_by_role_and_label(Role::TextInput, "Name").rect();
    let mut flat = Vec::new();
    for c in &h.output().shapes {
        flat_shapes(&c.shape, c, &mut flat);
    }
    let near =
        |r: egui::Rect| r.expand(4.0).contains_rect(field) && field.expand(4.0).contains_rect(r);
    let frame = flat
        .iter()
        .rev()
        .find_map(|(_, s)| match s {
            egui::Shape::Rect(r) if r.fill.a() > 0 && near(r.rect) => Some(r),
            _ => None,
        })
        .expect("the Name field's frame was not painted");
    // The edge is whichever rect around the field paints a stroke; its fill is dropped so the mesh holds the stroke
    // alone.
    let filled = flat
        .iter()
        .rposition(|(_, s)| matches!(s, egui::Shape::Rect(r) if r.fill.a() > 0 && near(r.rect)))
        .expect("the fill found above");
    let edge = flat[filled..].iter().rev().find_map(|(clip, s)| match s {
        egui::Shape::Rect(r) if r.stroke.width > 0.0 && r.stroke.color.a() > 0 && near(r.rect) => {
            let mut stroke_only = r.clone();
            stroke_only.fill = egui::Color32::TRANSPARENT;
            strongest_vertex(h, clip, egui::Shape::Rect(stroke_only))
        }
        _ => None,
    });
    NamePaint {
        text_over_fill: (glyph_of(h, "MyMod"), over(frame.fill, panel_fill(h))),
        edge,
        fill: over(frame.fill, panel_fill(h)),
    }
}

/// The Create tab in `theme` with Options open, and a Create held running so the fields are off.
fn themed_held_create(theme: egui::Theme) -> (H, Sender<()>, Fx) {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    h.ctx.set_theme(theme);
    ensure_options(&mut h);
    let release = held_create(&mut h, hold_page);
    h.run_steps(3);
    assert!(disabled(&h, Role::TextInput, "Name"));
    (h, release, fx)
}

/// The Create tab in `theme`, a Create's replace question up.
fn themed_question(theme: egui::Theme) -> (H, Fx) {
    let fx = Fx::new();
    let (mut h, _path) = with_existing_archive(&fx);
    h.ctx.set_theme(theme);
    h.run_steps(3);
    start_and_wait_for_question(&mut h);
    h.run_steps(3);
    assert!(disabled(&h, Role::TextInput, "Name"));
    (h, fx)
}

/// The Create tab in `theme`, nothing running, Options open.
fn themed_idle(theme: egui::Theme) -> (H, Fx) {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    h.ctx.set_theme(theme);
    ensure_options(&mut h);
    h.run_steps(3);
    assert!(!disabled(&h, Role::TextInput, "Name"));
    (h, fx)
}

fn zoom(h: &mut H, ppp: f32) {
    h.ctx.set_pixels_per_point(ppp);
    h.run_steps(3);
    assert_eq!(h.ctx.pixels_per_point(), ppp, "the harness kept the zoom");
}

/// The composited Name glyph, as it paints over its own fill.
fn name_glyph(p: &NamePaint) -> egui::Color32 {
    over(p.text_over_fill.0, p.text_over_fill.1)
}

fn glyph_contrast(p: &NamePaint) -> f32 {
    contrast(name_glyph(p), p.fill)
}

fn edge_contrast(p: &NamePaint) -> f32 {
    let edge = p.edge.expect("the Name box painted no edge");
    contrast(over(edge, p.fill), p.fill)
}

/// The context's style for `theme` is `pin_036_style`'s on egui's default, in full.
fn assert_style_is_the_apps(h: &H, theme: egui::Theme) {
    let mut want = theme.default_style();
    sdc_gui::look::pin_036_style(&mut want);
    // The harness turns the caret's blink off.
    want.visuals.text_cursor.blink = false;
    assert!(h.ctx.style_of(theme).visuals == want.visuals);
}

/// A disabled field reads as faded: its glyph is lighter than the same field enabled, yet still readable.
fn assert_fainter_than_enabled(off: &NamePaint, on: &NamePaint) {
    assert_ne!(
        name_glyph(off),
        name_glyph(on),
        "a disabled field paints like an enabled one"
    );
    assert!(
        glyph_contrast(off) < glyph_contrast(on),
        "{:?} vs {:?}",
        off.text_over_fill,
        on.text_over_fill
    );
}

/// Light theme, a Create running. Before the change (disabled_alpha 0.5) the Name text painted as #1E1E1E at alpha
/// 128 over #FCFCFC: contrast 2.68.
#[test]
fn light_theme_disabled_text_has_more_contrast() {
    let (h, _release, _fx) = themed_held_create(egui::Theme::Light);
    let off = name_paint(&h);
    assert!(glyph_contrast(&off) >= 3.0, "{:?}", off.text_over_fill);
    let (idle, _fx) = themed_idle(egui::Theme::Light);
    assert_fainter_than_enabled(&off, &name_paint(&idle));
    assert!(label_contrast(&h, sdc_gui::ui::archives::FOLDER_HINT) >= 3.0);
}

/// Light theme: the box has an edge when the field is on, when it is off and under a replace question, at the
/// default zoom and at 0.8 pixels per point, where a 1 pt line is under one physical pixel. Before the change the
/// enabled box painted a stroke of width 0, and the question's edge fell to about 1.4 at 0.8.
#[test]
fn light_theme_text_boxes_have_a_visible_border() {
    for ppp in [1.0, 0.8] {
        let (mut on, _fx) = themed_idle(egui::Theme::Light);
        zoom(&mut on, ppp);
        let (mut off, _release, _fx2) = themed_held_create(egui::Theme::Light);
        zoom(&mut off, ppp);
        let (mut asked, _fx3) = themed_question(egui::Theme::Light);
        zoom(&mut asked, ppp);
        for (what, h) in [("on", &on), ("running", &off), ("question", &asked)] {
            let p = name_paint(h);
            assert!(edge_contrast(&p) >= 1.5, "{what} at {ppp}: {:?}", p.edge);
        }
    }
}

/// Review T22-R2-01: on the frame Enter surrenders a field's focus, egui still paints its focus stroke, so the page's
/// own edge is not painted on top of it.
#[test]
fn light_theme_enter_in_a_field_paints_one_edge() {
    let (mut h, _fx) = themed_idle(egui::Theme::Light);
    h.get_by_role_and_label(Role::TextInput, "Name").focus();
    h.run_steps(3);
    assert!(h
        .get_by_role_and_label(Role::TextInput, "Name")
        .is_focused());
    let edges = |h: &H| {
        let field = h.get_by_role_and_label(Role::TextInput, "Name").rect();
        let mut flat = Vec::new();
        for c in &h.output().shapes {
            flat_shapes(&c.shape, c, &mut flat);
        }
        flat.iter()
            .filter(|(_, s)| match s {
                egui::Shape::Rect(r) => {
                    r.stroke.width > 0.0
                        && r.stroke.color.a() > 0
                        && r.rect.expand(4.0).contains_rect(field)
                        && field.expand(4.0).contains_rect(r.rect)
                }
                _ => false,
            })
            .count()
    };
    assert_eq!(
        edges(&h),
        1,
        "premise: a focused field paints its focus edge"
    );
    h.input_mut().events.push(egui::Event::Key {
        key: Key::Enter,
        pressed: true,
        modifiers: Modifiers::NONE,
        repeat: false,
        physical_key: None,
    });
    h.step();
    assert_eq!(edges(&h), 1, "the Enter frame painted two edges");
    h.step();
    assert_eq!(edges(&h), 1, "the frame after Enter painted no edge");
}

/// The dim form under a replace question (Task 20b) stays readable in the light theme: the Name text and the folder
/// hint (egui's weak text). Before the change the Name text painted as #0F0F0F at alpha 64 over #FAFAFA (contrast
/// 1.57); the folder hint measured about 2.1 after the first fix, because the question's fade applied twice.
#[test]
fn light_theme_form_under_a_question_stays_readable() {
    let (asked, _fx) = themed_question(egui::Theme::Light);
    let p = name_paint(&asked);
    assert!(glyph_contrast(&p) >= 3.0, "{:?}", p.text_over_fill);
    let hint = label_contrast(&asked, sdc_gui::ui::archives::FOLDER_HINT);
    assert!(hint >= 3.0, "the folder hint reads at {hint}");
    let (idle, _fx) = themed_idle(egui::Theme::Light);
    assert_fainter_than_enabled(&p, &name_paint(&idle));
    let (running, _release, _fx) = themed_held_create(egui::Theme::Light);
    assert_eq!(
        name_glyph(&p),
        name_glyph(&name_paint(&running)),
        "the form under a question is faded once"
    );
}

/// The override stays on the page: `show` hands its `Ui` back with the style it was given, the context's style is
/// the app's, and a button has no new edge.
#[test]
fn light_theme_override_stays_on_the_page() {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 800.0))
        .build_ui_state(
            |ui, m: &mut ArchivesModel| {
                m.poll();
                let before = std::sync::Arc::clone(ui.style());
                sdc_gui::ui::archives::show(ui, m);
                assert!(
                    **ui.style() == *before,
                    "show kept its override on the caller's Ui"
                );
            },
            ArchivesModel::default(),
        );
    h.ctx.set_theme(egui::Theme::Light);
    h.state_mut().set_tab(PageTab::Create);
    h.run_steps(3);
    assert_style_is_the_apps(&h, egui::Theme::Light);
    let button = h
        .get_by_role_and_label(Role::Button, "Choose the folder to pack")
        .rect();
    let mut flat = Vec::new();
    for c in &h.output().shapes {
        flat_shapes(&c.shape, c, &mut flat);
    }
    let frame = flat
        .iter()
        .rev()
        .find_map(|(_, s)| match s {
            egui::Shape::Rect(r) if r.fill.a() > 0 && r.rect.expand(4.0).contains_rect(button) => {
                Some(r)
            }
            _ => None,
        })
        .expect("the button's frame was not painted");
    assert_eq!(frame.stroke.width, 0.0, "{:?}", frame.stroke);
}

/// Dark theme: what the Name field painted before the change (text #5A5A5A at alpha 128 over #121212, no edge), so
/// the light-theme override leaves it alone.
#[test]
fn dark_theme_is_unchanged() {
    let (h, _release, _fx) = themed_held_create(egui::Theme::Dark);
    assert_style_is_the_apps(&h, egui::Theme::Dark);
    let p = name_paint(&h);
    let glyph = egui::Color32::from_rgba_premultiplied(90, 90, 90, 128);
    assert_eq!(
        p.text_over_fill,
        (glyph, egui::Color32::from_rgb(18, 18, 18))
    );
    assert_eq!(p.edge, None);
}

/// An open `five.bsa` whose page shows a hand-set extract result with `not_written` rows.
fn extract_with_rows(
    fx: &Fx,
    written: usize,
    unchanged: usize,
    not_written: Vec<vfs::archive::NotWritten>,
) -> (H, PathBuf) {
    let mut h = open_done(five(fx));
    let Browse::Open(o) = &h.state().browse else {
        panic!("the archive did not open");
    };
    let archive = o.archive.clone();
    let dest = fx.dir.path().join("out");
    h.state_mut().land_extract(
        sdc_gui::model::archives::ExtractRequest {
            archive,
            dest: dest.clone(),
            scope: Scope::All,
        },
        false,
        Ok(ExtractReport {
            written,
            replaced: 0,
            unchanged,
            bytes: 0,
            not_written,
        }),
    );
    h.run_steps(3);
    (h, dest)
}

/// L209: a recovery report below the scrolled view has not been seen: the close holds and scrolls to it.
#[test]
fn a_recovery_report_out_of_view_is_not_seen_until_a_close_scrolls_to_it() {
    let fx = Fx::new();
    let (mut h, dest) = create_tab(&fx, &my_mod(&fx));
    h.set_size(egui::vec2(1055.0, 300.0));
    h.run();
    h.state_mut().create_result_override = Some(vfs::archive::CreateError::Moved {
        cause: Box::new(vfs::archive::CreateError::Pack(vfs::pack::PackError::Io {
            path: dest.join("MyMod.bsa"),
            source: std::io::Error::other("archive move failed"),
        })),
        old: Vec::new(),
        unrepaired: Vec::new(),
        record_name: "pack-mymod.json".into(),
    });
    run_create(&mut h);
    let report = |h: &H| {
        h.query_all_by_label_contains("Run the same create again to finish.")
            .map(|n| n.rect())
            .max_by(|a, b| a.height().total_cmp(&b.height()))
            .expect("the report")
    };
    assert!(
        report(&h).top() >= 300.0,
        "premise: out of view, {:?}",
        report(&h)
    );
    assert!(h.state_mut().blocks_close(), "the report was not on screen");
    h.run();
    assert!(
        report(&h).top() < 300.0 && report(&h).bottom() > 0.0,
        "the close shows it: {:?}",
        report(&h)
    );
    assert!(!h.state_mut().blocks_close(), "seen");
}

/// The Create tab in a 1055 x 300 window after a Create that had to move old archives aside: `old` of them left in
/// place, the report below the view.
fn moved_below_the_view(fx: &Fx, old: usize) -> (H, PathBuf) {
    let (mut h, dest) = create_tab(fx, &my_mod(fx));
    h.set_size(egui::vec2(1055.0, 300.0));
    h.run();
    h.state_mut().create_result_override = Some(moved(&dest, old));
    run_create(&mut h);
    (h, dest)
}

fn moved(dest: &Path, old: usize) -> vfs::archive::CreateError {
    vfs::archive::CreateError::Moved {
        cause: Box::new(vfs::archive::CreateError::Pack(vfs::pack::PackError::Io {
            path: dest.join("MyMod.bsa"),
            source: std::io::Error::other("archive move failed"),
        })),
        old: (0..old)
            .map(|i| vfs::archive::OldFile {
                name: format!("MyMod{i}.bsa"),
                also_listed_by: Vec::new(),
                live: dest.join(format!("MyMod{i}.bsa")),
                state: vfs::archive::OldState::InPlace,
            })
            .collect(),
        unrepaired: Vec::new(),
        record_name: "pack-mymod.json".into(),
    }
}

fn report_rect(h: &H) -> Option<egui::Rect> {
    h.query_all_by_label_contains("Run the same create again to finish.")
        .map(|n| n.rect())
        .max_by(|a, b| a.height().total_cmp(&b.height()))
}

/// L209: its first line alone does not say where the old archives were kept.
#[test]
fn a_recovery_report_with_its_first_lines_in_view_is_not_seen() {
    let fx = Fx::new();
    let (mut h, _dest) = moved_below_the_view(&fx, 4);
    let top = report_rect(&h).expect("the report").top();
    h.set_size(egui::vec2(1055.0, top + 40.0));
    h.run();
    let r = report_rect(&h).expect("the report");
    assert!(
        r.top() < top + 20.0 && r.bottom() > top + 40.0,
        "premise: partly in view, {r:?} in a window {} high",
        top + 40.0
    );
    assert!(
        h.state_mut().blocks_close(),
        "only its first lines were shown"
    );
    h.run();
    assert!(!h.state_mut().blocks_close(), "seen");
}

/// A report longer than the page cannot be on screen whole: a page of it counts, or no close would ever go through.
#[test]
fn a_recovery_report_longer_than_the_page_counts_a_page_at_a_time() {
    let fx = Fx::new();
    let (mut h, _dest) = moved_below_the_view(&fx, 40);
    assert!(h.state_mut().blocks_close(), "the report was not on screen");
    h.run();
    let r = report_rect(&h).expect("the report");
    assert!(r.height() > 300.0, "premise: longer than the window, {r:?}");
    assert!(!h.state_mut().blocks_close(), "seen");
}

#[test]
fn a_close_reopens_folded_details_to_show_the_recovery_report() {
    let fx = Fx::new();
    let (mut h, _dest) = moved_below_the_view(&fx, 0);
    h.state_mut().toggle_details();
    h.run();
    assert_eq!(report_rect(&h), None, "premise: folded");
    assert!(h.state_mut().blocks_close(), "the report was not on screen");
    h.run();
    let r = report_rect(&h).expect("the close opens the details");
    assert!(
        r.top() < 300.0 && r.bottom() > 0.0,
        "the close shows it: {r:?}"
    );
    assert!(!h.state_mut().blocks_close(), "seen");
}

#[test]
fn a_close_scrolls_to_a_report_drawn_apart_with_its_x() {
    use sdc_gui::ui::archives::DISMISS_REPORT_NAME;
    let fx = Fx::new();
    let (mut h, dest) = create_tab(&fx, &my_mod(&fx));
    h.set_size(egui::vec2(1055.0, 300.0));
    h.run();
    // Scrolled to the bottom before the run, which Browse then hides.
    h.hover_at(egui::pos2(500.0, 150.0));
    h.step();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -2000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(20);
    h.run();
    h.state_mut().set_tab(PageTab::Browse);
    h.run();
    h.state_mut().create_result_override = Some(moved(&dest, 4));
    h.state_mut().start_create();
    wait(&mut h, "the create", created);
    h.state_mut().open(five(&fx));
    wait(&mut h, "the other archive", done);
    let Browse::Open(o) = &h.state().browse else {
        panic!("the archive did not open");
    };
    let archive = o.archive.clone();
    let request = sdc_gui::model::archives::ExtractRequest {
        archive,
        dest: fx.dir.path().join("x"),
        scope: Scope::All,
    };
    h.state_mut().land_extract(
        request,
        false,
        Ok(ExtractReport {
            written: 5,
            replaced: 0,
            unchanged: 0,
            bytes: 0,
            not_written: Vec::new(),
        }),
    );
    h.run_steps(3);
    assert!(h.state().kept_report_apart().is_some(), "premise: apart");
    assert!(h.state_mut().blocks_close(), "the report was not on screen");
    h.run();
    let x = h
        .get_by_role_and_label(Role::Button, DISMISS_REPORT_NAME)
        .rect()
        .center();
    let r = report_rect(&h).expect("the report");
    assert!(r.top() < 300.0 && r.bottom() > 0.0, "it shows: {r:?}");
    assert!(!h.state_mut().blocks_close(), "seen");
    // By pointer: a row scrolled away takes no click.
    h.drag_at(x);
    h.drop_at(x);
    h.run();
    assert!(
        h.state().kept_report_apart().is_none(),
        "its x shows: {x:?}"
    );
}

/// B17: every Not written row starts with the archive's stored name, whatever folder it would have gone to, and a
/// clash says what happened to the file.
#[test]
fn the_not_written_rows_lead_with_the_stored_name() {
    use vfs::archive::{NotWritten, Seen, UnsafeName, Why};
    let fx = Fx::new();
    let seen = Seen {
        len: 300,
        modified: Some(std::time::SystemTime::UNIX_EPOCH),
    };
    let (mut h, _dest) = extract_with_rows(
        &fx,
        2,
        0,
        vec![
            NotWritten {
                item: 1,
                stored: "textures\\t1.dds".into(),
                rel: Some("textures\\t1.dds".into()),
                why: Why::Exists(seen),
            },
            NotWritten {
                item: 4,
                stored: "textures\\T2.DDS".into(),
                rel: Some("textures\\T2.DDS".into()),
                why: Why::SamePath("textures\\t2.dds".into()),
            },
            NotWritten {
                item: 0,
                stored: "..\\x".into(),
                rel: None,
                why: Why::Unsafe(UnsafeName::Dots),
            },
        ],
    );
    let rows = [
        "textures\\t1.dds: a different file is there",
        "textures\\T2.DDS: skipped, the archive holds another file with this name",
        "..\\x: the name in the archive is not safe to write (a . or .. part)",
    ];
    assert_eq!(h.state().not_written_text().1, rows);
    h.state_mut().toggle_details();
    h.run_steps(3);
    for row in rows {
        h.get_by_label(row);
    }
}

/// B21, GUI half: an extract result counts what was already there and what was not written in one shape.
#[test]
fn counts_read_already_there_and_not_written() {
    use vfs::archive::{NotWritten, Why};
    let fx = Fx::new();
    let (h, dest) = extract_with_rows(
        &fx,
        2,
        1,
        vec![NotWritten {
            item: 1,
            stored: "textures\\t1.dds".into(),
            rel: None,
            why: Why::Appeared,
        }],
    );
    h.get_by_label(&format!(
        "Extracted 2 files (0 B) to {} · 1 already there · 1 not written",
        dest.display()
    ));
    assert!(h.query_by_label_contains("Unchanged").is_none());
}

/// The loader warning of a Create run says when the game loads the archives.
#[test]
fn the_loader_warning_says_when_the_game_loads_them() {
    let fx = Fx::new();
    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    h.state_mut().create.loader_plugin = false;
    h.run();
    run_create(&mut h);
    h.get_by_label("Warning: The game loads these archives only if a plugin named MyMod.esp (or .esm, .esl) is active.");
    assert!(h.query_by_label_contains("load only beside").is_none());
}

/// I2: a run that packed nothing says why from its own counts, and the draft changing while it shows changes nothing.
#[test]
fn an_empty_run_says_why_from_its_own_counts() {
    const SAID: &str = "Nothing to pack: every file is left out (1 by patterns, 1 by hand) or cannot be packed (1).";
    let fx = Fx::new();
    let input = fx.dir.path().join("Left");
    std::fs::create_dir_all(input.join("meshes")).unwrap();
    for name in ["a.psd", "b.nif"] {
        std::fs::write(input.join("meshes").join(name), b"x").unwrap();
    }
    let (mut h, _dest) = create_tab(&fx, &input);
    {
        let c = &mut h.state_mut().create;
        c.exclude_text = "*.psd".into();
        c.exclude_files = vec!["meshes\\b.nif".into()];
    }
    wait(&mut h, "the survey", ready);
    h.run();
    // The refused file appears after the survey landed, so only the run can count it.
    std::fs::write(input.join("meshes").join("\u{e9}.nif"), b"x").unwrap();
    run_create(&mut h);
    match create_err(h.state()) {
        CreateFailure::NothingToPack { message, .. } => assert_eq!(message, SAID),
        e => panic!("want nothing to pack, got {e:?}"),
    }
    let headline = |h: &H| h.state().result_headline().map(|(_, t)| t.to_owned());
    assert_eq!(headline(&h).as_deref(), Some(SAID));
    h.get_by_label(SAID);
    let other = fx.dir.path().join("Other");
    std::fs::create_dir_all(other.join("meshes")).unwrap();
    std::fs::write(other.join("meshes").join("c.nif"), b"x").unwrap();
    h.state_mut().create.exclude_text.clear();
    h.state_mut().set_create_input(other);
    wait(&mut h, "the new survey", ready);
    h.run();
    assert_eq!(headline(&h).as_deref(), Some(SAID));
    h.get_by_label(SAID);
}

fn labels_with<S>(h: &Harness<'static, S>, words: &[&str]) -> Vec<String> {
    h.query_all_by_role(Role::Label)
        .filter_map(|n| node_text(&n))
        .filter(|t| {
            let t = t.to_lowercase();
            words.iter().any(|w| t.contains(w))
        })
        .collect()
}

/// B21: the GUI says `LZ4` and `not compressed` where it means compression: the facts line, the Compressed column,
/// Create's choice and Create's result. Never `stored` or `as is`.
#[test]
fn one_term_for_compression() {
    let fx = Fx::new();
    let h = open_done(five(&fx));
    let facts: Vec<String> = h
        .query_all_by_label_contains("5 files · ")
        .filter_map(|n| n.value())
        .collect();
    assert_eq!(facts.len(), 1);
    assert!(
        facts[0].to_lowercase().contains("lz4") || facts[0].contains("not compressed"),
        "{facts:?}"
    );
    assert_eq!(
        row_cells(&h, "textures\\t1.dds").last().map(String::as_str),
        Some("LZ4")
    );
    assert_eq!(
        row_cells(&h, "meshes\\a\\one.nif")
            .last()
            .map(String::as_str),
        Some("not compressed")
    );
    assert_eq!(labels_with(&h, &["stored", "as is"]), Vec::<String>::new());

    let (mut h, _dest) = create_tab(&fx, &my_mod(&fx));
    ensure_options(&mut h);
    h.get_by_role_and_label(Role::RadioButton, "LZ4");
    h.get_by_role_and_label(Role::RadioButton, "Not compressed");
    run_create(&mut h);
    h.get_by_label_contains("7 files (3 LZ4, 4 not compressed)");
    assert_eq!(labels_with(&h, &["stored", "as is"]), Vec::<String>::new());
}

/// A directory at the numbered plugin's name is kept like a foreign file: the archives are still written.
#[test]
fn a_folder_at_the_numbered_plugin_is_kept_and_warned() {
    let fx = Fx::new();
    let input = fx.dir.path().join("two").join("MyMod");
    std::fs::create_dir_all(input.join("meshes").join("a")).unwrap();
    for (n, seed) in [("a.nif", 1), ("b.nif", 2)] {
        std::fs::write(input.join("meshes").join("a").join(n), noise(5000, seed)).unwrap();
    }
    let (mut h, dest) = create_tab(&fx, &input);
    std::fs::create_dir(dest.join("MyMod1.esp")).unwrap();
    h.state_mut().create.max_size_text = "0.000008".into();
    h.run();
    h.get_by_label(&more_line("MyMod"));
    run_create(&mut h);
    let written: Vec<String> = create_ok(h.state())
        .pack
        .archives
        .iter()
        .map(|a| a.file_name.clone())
        .collect();
    assert_eq!(written, ["MyMod.bsa", "MyMod1.bsa"]);
    assert!(dest.join("MyMod1.esp").is_dir());
    assert!(create_ok(h.state()).pack.plugins.is_empty());
    h.get_by_label_contains("Warning: MyMod1.esp is already there and was kept");
}

/// The second column starts where the page is `FORM_WIDTH + 360` wide, pinned to the page's own margins.
#[test]
fn the_second_column_starts_at_the_threshold() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let wide = |width: f32| {
        let (h, _) = create_tab_at(&fx, &input, width);
        h.query_by_label(WILL_WRITE).is_some()
    };
    let hi = column_edge(&fx, &input);
    let threshold = sdc_gui::ui::archives::WIDE_AT;
    assert!(
        (0.0..=48.0).contains(&(hi - threshold)),
        "wide from {hi}, threshold {threshold}"
    );
    assert!(!wide(hi - 1.0) && wide(hi));
}

/// Note KH1: the empty page with its Open archive… button is readable in both themes. Catches the plain text colour on
/// the accent fill.
#[test]
fn the_archives_page_is_readable_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let mut h = harness(ArchivesModel::default());
        h.ctx.set_theme(theme);
        for tab in [PageTab::Browse, PageTab::Create] {
            h.state_mut().set_tab(tab);
            h.run_steps(4);
            crate::support::readable::assert_readable(&h, 3, &format!("{theme:?} {tab:?}"));
        }
        h.state_mut().set_tab(PageTab::Browse);
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, OPEN_BUTTON).hover();
        h.run_steps(4);
        crate::support::readable::assert_readable(&h, 3, &format!("{theme:?}, pointed at"));
    }
}

/// Note KH1: an open archive with a chosen and a pointed-at row, its extract's result, a failed open, the Create form
/// and the replace question are readable in both themes.
#[test]
fn the_archives_jobs_are_readable_in_both_themes() {
    use crate::support::readable::assert_readable;
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let fx = Fx::new();
        let mut h = open_done(five(&fx));
        h.ctx.set_theme(theme);
        h.run_steps(4);
        let row = row_names(&h)[0].clone();
        h.get_by_role_and_label(Role::Button, &row).click();
        h.run_steps(4);
        assert_readable(&h, 20, &format!("{theme:?}, a chosen row"));
        let other = row_names(&h)[1].clone();
        h.get_by_role_and_label(Role::Button, &other).hover();
        h.run_steps(4);
        assert_readable(&h, 20, &format!("{theme:?}, a pointed-at row"));
        let extract = extract_text(&h);
        h.get_by_role_and_label(Role::Button, &extract).click();
        wait(&mut h, "the extract", extracted);
        h.run_steps(4);
        assert_readable(&h, 20, &format!("{theme:?}, extracted"));
        h.state_mut().open(fx.put("bad.bsa", b"no archive"));
        wait(&mut h, "the failed open", |m| {
            matches!(m.browse, Browse::Failed { .. })
        });
        h.run_steps(4);
        assert_readable(&h, 5, &format!("{theme:?}, a failed open"));

        let input = my_mod(&fx);
        let (mut h, _dest) = create_tab(&fx, &input);
        h.ctx.set_theme(theme);
        h.run_steps(4);
        assert_readable(&h, 10, &format!("{theme:?}, Create"));
        run_create(&mut h);
        h.run_steps(4);
        assert_readable(&h, 10, &format!("{theme:?}, created"));
        let fx = Fx::new();
        let (mut h, _path) = with_existing_archive(&fx);
        h.ctx.set_theme(theme);
        start_and_wait_for_question(&mut h);
        h.run_steps(4);
        assert_readable(&h, 5, &format!("{theme:?}, the question"));
    }
}

/// Polls the model alone until `done` holds (at most 30 s).
fn poll_for(m: &mut ArchivesModel, what: &str, done: impl Fn(&ArchivesModel) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done(m) {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        m.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// An `export_looks` look that waits while the test holds `gate`.
fn hold_export_look(m: &mut ArchivesModel, gate: &std::sync::Arc<std::sync::Mutex<()>>) {
    let gate = gate.clone();
    m.export_looks.set_look(move |p| {
        drop(gate.lock());
        p.metadata().ok().map(|m| m.file_type())
    });
}

#[test]
fn a_held_look_at_the_export_folder_offers_the_link_when_it_answers() {
    let fx = Fx::new();
    let export = fx.dir.path().join("Export");
    std::fs::create_dir(&export).unwrap();
    let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
    let mut m = ArchivesModel::default();
    hold_export_look(&mut m, &gate);
    let held = gate.lock().unwrap();
    m.set_tab(PageTab::Create);
    m.set_project_export(Some(&export));
    assert_eq!(m.project_export_link(), None, "no answer yet");
    m.use_project_export();
    m.poll();
    assert_eq!(m.create.input, None, "the click waits for the answer");
    drop(held);
    poll_for(&mut m, "the answer", |m| m.create.input.is_some());
    assert_eq!(m.create.input.as_deref(), Some(export.as_path()));
    assert_eq!(m.project_export_link(), Some(export.as_path()));
}

#[test]
fn a_held_look_at_another_projects_export_folder_is_dropped() {
    let fx = Fx::new();
    let (a, b) = (fx.dir.path().join("A"), fx.dir.path().join("B"));
    std::fs::create_dir(&a).unwrap();
    let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
    let mut m = ArchivesModel::default();
    hold_export_look(&mut m, &gate);
    let held = gate.lock().unwrap();
    m.set_project_export(Some(&a));
    m.use_project_export();
    m.set_project_export(Some(&b));
    drop(held);
    m.export_looks.settle();
    m.poll();
    assert_eq!(m.create.input, None, "the click was about A");
    assert_eq!(m.project_export_link(), None, "B is not there");
}

/// Holds every look of the page until the returned lock is dropped.
fn hold_looks(m: &mut ArchivesModel, gate: &std::sync::Arc<std::sync::Mutex<()>>) {
    let gate = gate.clone();
    m.look_gate = Some(std::sync::Arc::new(move || drop(gate.lock())));
}

const CHECKING: &str = "Checking the folder…";

#[test]
fn a_held_drop_fills_the_mod_folder_when_it_answers() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    for later in ["", "tab", "choice"] {
        let other = fx.dir.path().join("Other");
        std::fs::create_dir_all(&other).unwrap();
        let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
        let mut m = ArchivesModel::default();
        m.set_tab(PageTab::Create);
        hold_looks(&mut m, &gate);
        let held = gate.lock().unwrap();
        m.drop_folders(std::slice::from_ref(&input));
        m.poll();
        assert_eq!(m.create.input, None, "no answer yet");
        match later {
            "tab" => m.set_tab(PageTab::Browse),
            "choice" => m.set_create_input(other.clone()),
            _ => {}
        }
        drop(held);
        let start = Instant::now();
        poll_for(&mut m, "the answer", |m| {
            !later.is_empty() && start.elapsed() > Duration::from_millis(300)
                || m.create.input.is_some()
        });
        let want = match later {
            "" => Some(input.clone()),
            "choice" => Some(other),
            _ => None,
        };
        assert_eq!(m.create.input, want, "{later}");
    }
}

#[test]
fn another_spelling_of_the_folder_keeps_the_picked_files_when_it_answers() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let alias = input.join("..").join("MyMod");
    let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
    let mut m = ArchivesModel::default();
    m.set_tab(PageTab::Create);
    m.set_create_input(input.clone());
    m.create.exclude_files.push("meshes\\a.nif".into());
    hold_looks(&mut m, &gate);
    let held = gate.lock().unwrap();
    m.set_create_input(alias.clone());
    m.poll();
    assert_eq!(m.create.input.as_deref(), Some(input.as_path()));
    assert_eq!(m.create_problem().as_deref(), Some(CHECKING));
    assert!(!m.blocks_close(), "a look holds no close");
    drop(held);
    poll_for(&mut m, "the answer", |m| {
        m.create.input.as_deref() == Some(alias.as_path())
    });
    assert_eq!(m.create.exclude_files.len(), 1, "the same folder");
}

#[test]
fn a_held_left_out_file_is_added_when_it_answers() {
    let fx = Fx::new();
    let input = my_mod(&fx);
    let file = input.join("meshes").join("x.nif");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"x").unwrap();
    for later in ["", "folder"] {
        let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
        let mut m = ArchivesModel::default();
        m.set_tab(PageTab::Create);
        m.set_create_input(input.clone());
        dialogs(&m, vec![Some(file.clone())]);
        hold_looks(&mut m, &gate);
        let held = gate.lock().unwrap();
        assert!(m.pick_create_exclude(&egui::Context::default()));
        poll_for(&mut m, "the dialog", |m| !m.picker.busy());
        m.poll();
        assert!(m.create.exclude_files.is_empty(), "no answer yet");
        assert_eq!(m.create_problem().as_deref(), Some(CHECKING));
        if later == "folder" {
            m.look_gate = None;
            m.set_create_input(fx.dir.path().to_path_buf());
        }
        drop(held);
        let start = Instant::now();
        poll_for(&mut m, "the answer", |m| {
            !m.create.exclude_files.is_empty() || start.elapsed() > Duration::from_millis(500)
        });
        assert_eq!(
            m.create.exclude_files.len(),
            usize::from(later.is_empty()),
            "{later}"
        );
    }
}

#[test]
fn a_landed_result_offers_open_folder_when_the_look_answers() {
    let fx = Fx::new();
    let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
    let mut m = ArchivesModel::default();
    hold_looks(&mut m, &gate);
    let held = gate.lock().unwrap();
    let options = vfs::archive::CreateOptions {
        input: my_mod(&fx),
        name: "MyMod".into(),
        dest: fx.dir.path().to_path_buf(),
        max_size: 1 << 30,
        mode: Mode::Lz4,
        loader_plugin: false,
        exclude: Vec::new(),
        exclude_except: Vec::new(),
        exclude_files: Vec::new(),
    };
    m.land_create(options, Err(CreateFailure::Cancelled));
    m.poll();
    assert!(!m.dest_is_folder, "no answer yet");
    drop(held);
    poll_for(&mut m, "the answer", |m| m.dest_is_folder);
}

#[test]
fn an_open_during_a_create_waits_for_the_look_at_its_folder() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    std::fs::create_dir(&dest).unwrap();
    let options = vfs::archive::CreateOptions {
        input: my_mod(&fx),
        name: "MyMod".into(),
        dest: dest.clone(),
        max_size: 1 << 30,
        mode: Mode::Lz4,
        loader_plugin: false,
        exclude: Vec::new(),
        exclude_except: Vec::new(),
        exclude_files: Vec::new(),
    };
    let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
    let mut m = ArchivesModel::default();
    m.show_question_for_tests(options, Vec::new());
    hold_looks(&mut m, &gate);
    let held = gate.lock().unwrap();
    m.open(dest.join("MyMod.bsa"));
    m.poll();
    assert!(matches!(m.browse, Browse::Opening(_)), "no answer yet");
    drop(held);
    poll_for(&mut m, "the answer", |m| {
        matches!(m.browse, Browse::Failed { .. })
    });
}

/// Polls a Create to its result, replacing what an earlier run left when it asks.
fn finish_create(m: &mut ArchivesModel) {
    poll_for(m, "the create or its question", |m| {
        is_asked(m) || created(m)
    });
    if is_asked(m) {
        m.answer_replace(true);
        poll_for(m, "the create", created);
    }
}
/// A Create tab over `<fx>\out`, which holds the archive of an earlier run, open in Browse.
fn over_an_open_archive(fx: &Fx) -> (ArchivesModel, PathBuf) {
    let dest = fx.dir.path().join("out");
    std::fs::create_dir(&dest).unwrap();
    let mut m = ArchivesModel::default();
    m.set_tab(PageTab::Create);
    m.set_create_input(my_mod(fx));
    m.create.dest = Some(dest.clone());
    m.start_create();
    poll_for(&mut m, "the first create", created);
    let bsa = dest.join("MyMod.bsa");
    m.open(bsa.clone());
    poll_for(&mut m, "the archive", done);
    m.dismiss_result();
    (m, bsa)
}

#[test]
fn a_create_waits_for_the_look_before_it_closes_the_open_archive_and_starts() {
    for reopened in [false, true] {
        let fx = Fx::new();
        let (mut m, bsa) = over_an_open_archive(&fx);
        let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
        hold_looks(&mut m, &gate);
        let held = gate.lock().unwrap();
        m.start_create();
        m.poll();
        assert!(!m.job_running(), "no answer yet");
        assert!(
            opened(&m).is_some(),
            "nothing is released before the answer"
        );
        assert_eq!(m.create_problem().as_deref(), Some(CHECKING));
        assert!(!m.blocks_close(), "a look holds no close");
        m.start_create();
        m.set_create_input(fx.dir.path().to_path_buf());
        m.create.name = "Later".into();
        if reopened {
            m.open(bsa.clone());
            poll_for(&mut m, "the archive again", done);
        }
        drop(held);
        finish_create(&mut m);
        assert!(opened(&m).is_none(), "released before the run");
        create_ok(&m);
        assert!(
            matches!(&m.job, Job::Created { options, .. } if options.name == "MyMod"),
            "the options of the click"
        );
        assert_eq!(
            m.create_problem(),
            None,
            "one run, and the form is free again"
        );
    }
}

#[test]
fn a_create_cancelled_while_checking_releases_and_starts_nothing() {
    let fx = Fx::new();
    let (mut m, _) = over_an_open_archive(&fx);
    let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
    hold_looks(&mut m, &gate);
    let mut h = harness(m);
    let held = gate.lock().unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, CREATE_BUTTON).click();
    h.run_steps(3);
    h.get_by_label(CHECKING);
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(3);
    assert!(h.query_by_label(CHECKING).is_none());
    drop(held);
    let start = Instant::now();
    wait(&mut h, "the old answer", |_| {
        start.elapsed() > Duration::from_millis(500)
    });
    assert!(matches!(h.state().job, Job::Idle), "nothing started");
    assert!(opened(h.state()).is_some(), "nothing released");
}

#[test]
fn a_create_joins_a_replaced_open_worker_off_the_window_thread() {
    let fx = Fx::new();
    let (mut m, bsa) = over_an_open_archive(&fx);
    // Held with its archive open, then replaced by a newer open.
    let hold = replace_a_held_open(&mut m, bsa);
    m.look_gate = Some(std::sync::Arc::new(|| {}));
    m.start_create();
    poll_a_while(&mut m);
    assert!(!m.job_running(), "the worker still holds its archive");
    drop(hold);
    finish_create(&mut m);
    create_ok(&m);
}

/// Polls for a second: whatever can be answered meanwhile has been.
fn poll_a_while(m: &mut ArchivesModel) {
    let start = Instant::now();
    poll_for(m, "a second", |_| start.elapsed() > Duration::from_secs(1));
}

/// A Create tab with a Mod folder and a destination chosen.
fn chosen(fx: &Fx) -> ArchivesModel {
    let mut m = ArchivesModel::default();
    m.set_tab(PageTab::Create);
    m.set_create_input(my_mod(fx));
    m
}

#[test]
fn create_is_off_while_a_dropped_folder_or_the_link_is_being_checked() {
    let fx = Fx::new();
    let other = fx.dir.path().join("Other");
    std::fs::create_dir(&other).unwrap();
    let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
    let mut m = chosen(&fx);
    hold_looks(&mut m, &gate);
    let held = gate.lock().unwrap();
    m.drop_folders(std::slice::from_ref(&other));
    assert_eq!(m.create_problem().as_deref(), Some(CHECKING), "drop");
    drop(held);
    poll_for(&mut m, "the drop", |m| {
        m.create.input.as_deref() == Some(other.as_path())
    });

    let mut m = chosen(&fx);
    hold_export_look(&mut m, &gate);
    let held = gate.lock().unwrap();
    m.set_project_export(Some(&other));
    m.use_project_export();
    assert_eq!(m.create_problem().as_deref(), Some(CHECKING), "link");
    drop(held);
    poll_for(&mut m, "the link", |m| {
        m.create.input.as_deref() == Some(other.as_path())
    });
}

#[test]
fn the_last_drop_wins() {
    let fx = Fx::new();
    let (a, b) = (fx.dir.path().join("A"), fx.dir.path().join("B"));
    for p in [&a, &b] {
        std::fs::create_dir(p).unwrap();
    }
    let (a_bsa, b_bsa) = (fx.put("A.bsa", b"a"), fx.put("B.bsa", b"b"));
    for (first, second) in [(a, b), (a_bsa, b_bsa)] {
        let gates: [std::sync::Arc<std::sync::Mutex<()>>; 2] = Default::default();
        let mut m = chosen(&fx);
        let held_first = gates[0].lock().unwrap();
        let held_second = gates[1].lock().unwrap();
        hold_looks(&mut m, &gates[0]);
        m.drop_folders(std::slice::from_ref(&first));
        hold_looks(&mut m, &gates[1]);
        m.drop_folders(std::slice::from_ref(&second));
        drop(held_first);
        poll_a_while(&mut m);
        drop(held_second);
        poll_for(&mut m, "the second drop", |m| match &m.browse {
            Browse::Empty => m.create.input.as_deref() == Some(second.as_path()),
            Browse::Failed { path, .. } => path == &second,
            _ => false,
        });
    }
}
/// bug-183: a later drop with no folder takes nothing from an earlier one, whichever answers first.
#[test]
fn a_drop_without_a_folder_leaves_the_earlier_drop_alone() {
    let fx = Fx::new();
    let other = fx.dir.path().join("Other");
    std::fs::create_dir(&other).unwrap();
    let wrong = fx.put("readme.txt", b"x");
    let bsa = fx.put("A.bsa", b"a");
    for (first, later) in [(&other, &wrong), (&other, &bsa), (&bsa, &wrong)] {
        for later_first in [false, true] {
            let case = format!("{first:?} then {later:?}, later first {later_first}");
            let gates: [std::sync::Arc<std::sync::Mutex<()>>; 2] = Default::default();
            let mut m = chosen(&fx);
            let held = [gates[0].lock().unwrap(), gates[1].lock().unwrap()];
            hold_looks(&mut m, &gates[0]);
            m.drop_folders(std::slice::from_ref(first));
            hold_looks(&mut m, &gates[1]);
            m.drop_folders(std::slice::from_ref(later));
            m.look_gate = None;
            let [a, b] = held;
            let (now, then) = if later_first { (b, a) } else { (a, b) };
            drop(now);
            poll_a_while(&mut m);
            drop(then);
            poll_a_while(&mut m);
            if *first == other {
                assert_eq!(m.create.input.as_deref(), Some(other.as_path()), "{case}");
            }
            if first.extension().is_some() || later == &bsa {
                assert!(
                    matches!(&m.browse, Browse::Failed { path, .. } if path == &bsa),
                    "{case}"
                );
            }
        }
    }
}

/// NB-23 review 1: the later of two waiting choices wins, also when the earlier one is applied first.
#[test]
fn the_later_of_two_waiting_choices_wins() {
    let fx = Fx::new();
    let (a, b) = (fx.dir.path().join("A"), fx.dir.path().join("B"));
    for p in [&a, &b] {
        std::fs::create_dir(p).unwrap();
    }
    for link in [false, true] {
        let gates: [std::sync::Arc<std::sync::Mutex<()>>; 2] = Default::default();
        let mut m = chosen(&fx);
        if link {
            hold_export_look(&mut m, &gates[1]);
            m.set_project_export(Some(&b));
            poll_for(&mut m, "the link", |m| m.project_export_link().is_some());
        }
        let held_a = gates[0].lock().unwrap();
        let held_b = gates[1].lock().unwrap();
        hold_looks(&mut m, &gates[0]);
        m.drop_folders(std::slice::from_ref(&a));
        if link {
            m.use_project_export();
        } else {
            hold_looks(&mut m, &gates[1]);
            m.drop_folders(std::slice::from_ref(&b));
        }
        // So that A is applied before B answers.
        m.look_gate = None;
        drop(held_a);
        poll_for(&mut m, "the first choice", |m| {
            m.create.input.as_deref() == Some(a.as_path())
        });
        drop(held_b);
        poll_a_while(&mut m);
        assert_eq!(m.create.input.as_deref(), Some(b.as_path()), "link {link}");
        assert_ne!(m.create_problem().as_deref(), Some(CHECKING), "link {link}");
    }
}

/// NB-23 review 1: a drop made while a Create waits to start is not applied to the form that run leaves.
#[test]
fn a_drop_made_while_a_create_waits_to_start_is_not_applied_after_it() {
    let fx = Fx::new();
    let other = fx.dir.path().join("Other");
    std::fs::create_dir(&other).unwrap();
    let (mut m, _) = over_an_open_archive(&fx);
    let input = m.create.input.clone();
    let gates: [std::sync::Arc<std::sync::Mutex<()>>; 2] = Default::default();
    let held_create = gates[0].lock().unwrap();
    let held_drop = gates[1].lock().unwrap();
    hold_looks(&mut m, &gates[0]);
    m.start_create();
    hold_looks(&mut m, &gates[1]);
    m.drop_folders(std::slice::from_ref(&other));
    m.look_gate = None;
    drop(held_create);
    finish_create(&mut m);
    drop(held_drop);
    poll_a_while(&mut m);
    assert_eq!(m.create.input, input);
}

/// NB-23 review 2: clicks on the link of a folder that has gone leave nothing waiting.
#[test]
fn two_clicks_on_the_link_of_a_folder_that_has_gone_leave_nothing_waiting() {
    let fx = Fx::new();
    let export = fx.dir.path().join("Export");
    for can_start in [true, false] {
        std::fs::create_dir_all(&export).unwrap();
        let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
        let mut m = chosen(&fx);
        hold_export_look(&mut m, &gate);
        m.set_project_export(Some(&export));
        poll_for(&mut m, "the link", |m| m.project_export_link().is_some());
        std::fs::remove_dir(&export).unwrap();
        let held = gate.lock().unwrap();
        m.export_looks.fail_starts = !can_start;
        m.use_project_export();
        m.use_project_export();
        drop(held);
        poll_a_while(&mut m);
        assert_ne!(
            m.create_problem().as_deref(),
            Some(CHECKING),
            "can start {can_start}"
        );
    }
}

#[test]
fn an_open_or_a_dismissed_result_keeps_a_choice_being_checked() {
    let fx = Fx::new();
    let mut m = chosen(&fx);
    let alias = my_mod(&fx).join("..").join("MyMod");
    let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
    hold_looks(&mut m, &gate);
    let held = gate.lock().unwrap();
    m.set_create_input(alias.clone());
    m.open(fx.dir.path().join("none.bsa"));
    drop(held);
    poll_for(&mut m, "the choice", |m| {
        m.create.input.as_deref() == Some(alias.as_path())
    });
}

#[test]
fn closing_leaves_a_survey_that_never_answers() {
    let fx = Fx::new();
    let stuck = std::sync::Arc::new(std::sync::Mutex::new(()));
    let held = stuck.lock().unwrap();
    let mut m = ArchivesModel::default();
    m.survey_stuck = Some(stuck.clone());
    m.set_tab(PageTab::Create);
    m.set_create_input(my_mod(&fx));
    m.poll();
    assert_eq!(m.surveys_started(), 1, "premise");
    let (done, dropped) = channel();
    std::thread::spawn(move || {
        drop(m);
        let _ = done.send(());
    });
    let closed = dropped.recv_timeout(Duration::from_secs(5));
    drop(held);
    closed.expect("the drop returns");
}

#[test]
fn a_join_with_no_thread_keeps_the_handles() {
    let fx = Fx::new();
    let (mut m, bsa) = over_an_open_archive(&fx);
    let hold = replace_a_held_open(&mut m, bsa);
    m.look_gate = Some(std::sync::Arc::new(|| {}));
    // The look at the folders starts; the join finds no thread.
    m.fail_look_in = Some(1);
    m.start_create();
    poll_for(&mut m, "the failed join", |m| !m.create_checking());
    assert!(!m.job_running(), "nothing started");
    m.start_create();
    poll_a_while(&mut m);
    assert!(!m.job_running(), "the worker still holds its archive");
    drop(hold);
    finish_create(&mut m);
}

#[test]
fn an_open_during_a_create_with_no_thread_fails() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let options = vfs::archive::CreateOptions {
        input: my_mod(&fx),
        name: "MyMod".into(),
        dest: dest.clone(),
        max_size: 1 << 30,
        mode: Mode::Lz4,
        loader_plugin: false,
        exclude: Vec::new(),
        exclude_except: Vec::new(),
        exclude_files: Vec::new(),
    };
    let mut m = ArchivesModel::default();
    m.show_question_for_tests(options, Vec::new());
    m.fail_look_in = Some(0);
    m.open(dest.join("MyMod.bsa"));
    assert!(matches!(m.browse, Browse::Failed { .. }));
}

/// Opens `bsa` with its worker held before its last message, then opens it again over that one. The worker is held
/// until the returned sender goes.
fn replace_a_held_open(m: &mut ArchivesModel, bsa: PathBuf) -> std::sync::mpsc::SyncSender<()> {
    let (hold, held) = std::sync::mpsc::sync_channel::<()>(0);
    m.hold_messages.push_back(held);
    m.open(bsa.clone());
    // No buffer: each send goes through only once the worker waits for it. After "opened" and the one block of sizes,
    // nothing but its hold stands before "done", so a newer open can no longer make it end by itself.
    let end = Instant::now() + Duration::from_secs(30);
    for _ in 0..2 {
        while hold.try_send(()).is_err() {
            assert!(Instant::now() < end, "the worker never reached its hold");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    // The sizes have to arrive first: with the page no longer listening, the worker would end when it sends them.
    poll_for(m, "the sizes", |m| {
        opened(m).is_some_and(|o| {
            o.sizes
                .iter()
                .all(|c| *c != sdc_gui::model::archives::SizeCell::Pending)
        })
    });
    assert!(!m.open_worker_finished(), "premise: the worker is held");
    m.open(bsa);
    poll_for(m, "the archive", done);
    hold
}

/// A drop or the link is the user's choice when it is made: a dialog opened afterwards, and cancelled or answered with
/// something else than a Mod folder, doesn't lose it; a Mod folder chosen there is the later choice.
#[test]
fn a_dialog_opened_after_a_drop_or_the_link_does_not_lose_it() {
    let fx = Fx::new();
    let (b, c) = (fx.dir.path().join("B"), fx.dir.path().join("C"));
    for p in [&b, &c] {
        std::fs::create_dir(p).unwrap();
    }
    let ctx = egui::Context::default();
    for (link, mod_folder_dialog) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("link {link}, Mod folder dialog {mod_folder_dialog}");
        let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
        let mut m = chosen(&fx);
        let (_, close) = gated_dialogs(&m, vec![None]);
        let held = if link {
            hold_export_look(&mut m, &gate);
            let held = gate.lock().unwrap();
            m.set_project_export(Some(&b));
            // The link is offered only for a folder a look has confirmed.
            drop(held);
            poll_for(&mut m, "the link", |m| m.project_export_link().is_some());
            let held = gate.lock().unwrap();
            m.use_project_export();
            held
        } else {
            hold_looks(&mut m, &gate);
            let held = gate.lock().unwrap();
            m.drop_folders(std::slice::from_ref(&b));
            held
        };
        if mod_folder_dialog {
            assert!(m.pick_create_input(&ctx));
        } else {
            assert!(m.pick_create_dest(&ctx));
        }
        assert_eq!(m.create_problem().as_deref(), Some(CHECKING), "{case}");
        drop(held);
        poll_for(&mut m, "the choice, under the dialog", |m| {
            m.create.input.as_deref() == Some(b.as_path())
        });
        close.send(()).unwrap();
        poll_for(&mut m, "the dialog", |m| !m.picker.busy());
        m.poll();
        assert_eq!(m.create.input.as_deref(), Some(b.as_path()), "{case}");
    }

    // A Mod folder answered in a dialog opened after the drop is the later choice.
    let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
    let mut m = chosen(&fx);
    dialogs(&m, vec![Some(c.clone())]);
    hold_looks(&mut m, &gate);
    let held = gate.lock().unwrap();
    m.drop_folders(std::slice::from_ref(&b));
    m.look_gate = None;
    assert!(m.pick_create_input(&ctx));
    poll_for(&mut m, "the answer", |m| {
        m.create.input.as_deref() == Some(c.as_path())
    });
    drop(held);
    poll_a_while(&mut m);
    assert_eq!(m.create.input.as_deref(), Some(c.as_path()));
    assert_eq!(m.create_problem(), None, "nothing is being checked");
}

/// bug-61: a cut-off archive says it is broken, not that a read failed.
#[test]
fn a_cut_off_archive_says_it_is_corrupt() {
    let fx = Fx::new();
    let path = fx.put("cut.bsa", b"BSA\0\x69\0\0\0");
    let mut h = harness(ArchivesModel::default());
    h.state_mut().open(path);
    wait(
        &mut h,
        "the failure",
        |m| matches!(&m.browse, Browse::Failed { message, .. } if !message.is_empty()),
    );
    match &h.state().browse {
        Browse::Failed { message, .. } => {
            assert!(message.starts_with("corrupt archive"), "{message}");
        }
        _ => panic!("expected a failure"),
    }
}

/// NB-17 (bug-212): the window's Create keeps the archive Pack wrote beside its own.
#[test]
fn a_create_keeps_the_archive_pack_wrote_under_its_name() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let packed = fx.dir.path().join("packed");
    std::fs::create_dir_all(packed.join(r"textures\a")).unwrap();
    std::fs::write(packed.join(r"textures\a\t.dds"), b"a texture").unwrap();
    let opts = vfs::pack::PackOptions {
        input: packed,
        name: "Meshes only".into(),
        dest: dest.clone(),
        max_size: vfs::pack::DEFAULT_MAX_SIZE,
        keep_main_free: false,
        loader_plugin: false,
    };
    vfs::pack::pack(&opts, &|| false, &mut |_| {}).unwrap();
    let textures = dest.join("Meshes only - Textures.bsa");
    let before = std::fs::read(&textures).unwrap();

    let input = fx.dir.path().join("Meshes only");
    std::fs::create_dir_all(input.join("meshes")).unwrap();
    std::fs::write(input.join(r"meshes\a.nif"), b"a mesh").unwrap();
    let mut m = ArchivesModel::default();
    m.set_tab(PageTab::Create);
    m.set_create_input(input);
    m.create.dest = Some(dest.clone());
    m.start_create();
    poll_for(&mut m, "the create", created);
    create_ok(&m);
    assert!(dest.join("Meshes only.bsa").is_file(), "Create wrote");
    assert!(
        std::fs::read(&textures).unwrap() == before,
        "Pack's archive"
    );
}
