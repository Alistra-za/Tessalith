//! The Archives view's Browse page (Note IL4), over `ArchivesModel` alone. Archives come from the vfs fixture builder,
//! in temp folders; the harness polls the model every frame, as `SdcApp::ui` does.
#[path = "../../vfs/tests/common/mod.rs"]
mod bsa_fixture;

use bsa_fixture::{build, compressible, noise, Rec};
use eframe::egui::{self, accesskit::Role, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::archives::{ArchivesModel, Browse, Opened, SizeCell, STOPPED};
use sdc_gui::ui::archives::{FILTER_NAME, OPEN_BUTTON, UNKNOWN_HOVER};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

type H = Harness<'static, ArchivesModel>;

/// A harness over `m`, with the system fonts as the app has them; each frame polls, then draws.
fn harness(m: ArchivesModel) -> H {
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 800.0))
        .build_ui_state(
            |ui, m: &mut ArchivesModel| {
                m.poll();
                sdc_gui::ui::archives::show(ui, m)
            },
            m,
        )
}

/// Steps frames until `done` holds (at most 60 s), then lets the page settle.
fn wait(h: &mut H, what: &str, done: impl Fn(&ArchivesModel) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        h.run_steps(1);
        if done(h.state()) {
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

/// Five files in `meshes\a` (2), `meshes\a\b` (1) and `textures` (2), interleaved so the archive holds five folder
/// records for three folders; LZ4 by default (flags 0x7), file flags 0x3.
fn five(fx: &Fx) -> PathBuf {
    let files = [
        ("meshes\\a", "one.nif", noise(100, 1), false),
        ("textures", "t1.dds", compressible(300, 2), true),
        ("meshes\\a", "two.nif", noise(40, 3), false),
        ("meshes\\a\\b", "three.nif", compressible(200, 4), true),
        ("textures", "T2.DDS", noise(60, 5), false),
    ];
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
        .query_all_by_label_contains("files in")
        .filter_map(|n| n.value())
        .collect::<Vec<_>>();
    assert_eq!(facts.len(), 1, "{facts:?}");
    let f = &facts[0];
    // Five folder records name three folders.
    assert!(f.starts_with("5 files in 3 folders · "), "{f}");
    assert!(f.contains(" · LZ4 · "), "{f}");
    assert!(!f.contains("embedded names ·"), "{f}");
    assert!(
        f.contains("flags 0x7 (folder names, file names, compressed)"),
        "{f}"
    );
    assert!(f.ends_with(" · file flags 0x3 (meshes, textures)"), "{f}");
    // Each row is named by its whole path; `meshes` is implied by its subfolders.
    for row in [
        "All folders (5)",
        "meshes (3)",
        "meshes\\a (3)",
        "meshes\\a\\b (1)",
        "textures (2)",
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
    h.get_by_role_and_label(Role::Button, "m\\a (2)").click();
    h.run();
    assert_eq!(row_names(&h), ["m\\a\\b\\y.nif", "m\\A\\z.nif"]);
}

#[test]
fn selecting_a_folder_lists_it_and_below() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    h.get_by_role_and_label(Role::Button, "meshes\\a (3)")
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
    h.get_by_role_and_label(Role::Button, "meshes\\a\\b (1)")
        .click();
    h.run();
    assert_eq!(row_names(&h), ["meshes\\a\\b\\three.nif"]);
    assert!(
        open_of(&h).selected.is_empty(),
        "a folder change clears the selection"
    );
    h.get_by_label("1 file · 0 selected (0 B)");
    h.get_by_role_and_label(Role::Button, "All folders (5)")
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
    h.get_by_role_and_label(Role::TextInput, FILTER_NAME)
        .type_text(".DDS");
    h.run();
    assert_eq!(row_names(&h), ["textures\\t1.dds", "textures\\T2.DDS"]);
    assert!(
        open_of(&h).selected.is_empty(),
        "a filter change clears the selection"
    );
    h.get_by_label("2 files · 0 selected (0 B)");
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
        ["meshes\\a", "…", "…", "as is"]
    );
    // A selection made before its sizes are in counts them once they are.
    h.get_by_role_and_label(Role::Button, "meshes\\a\\b\\three.nif")
        .click();
    h.run();
    h.get_by_label("5 files · 1 selected (0 B)");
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
        ["meshes\\a", "40 B", "40 B", "as is"]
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
    h.get_by_label("5 files · 1 selected (200 B)");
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
        ["meshes", "?", "?", "as is"]
    );
    assert_eq!(
        row_cells(&h, "meshes\\z.nif"),
        ["meshes", "10 B", "10 B", "as is"]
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
    h.get_by_label("0 files · 0 selected (0 B)");
    h.get_by_role_and_label(Role::Button, "All folders (0)");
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
        .query_all_by_label_contains("files in")
        .filter_map(|n| n.value())
        .collect();
    assert_eq!(facts.len(), 1);
    assert!(facts[0].starts_with("2 files in 1 folder · "), "{facts:?}");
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
        ["meshes\\a", "?", "?", "as is"]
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
    let n2 = name(&h, 2);
    h.get_by_role_and_label(Role::Button, &n2)
        .click_modifiers(Modifiers::SHIFT);
    h.run();
    assert_eq!(open_of(&h).selected.len(), 3);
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
    h.get_by_label("5 files · 2 selected (240 B)");
    // A plain click selects that row alone.
    h.get_by_role_and_label(Role::Button, &n1).click();
    h.run();
    assert_eq!(open_of(&h).selected.len(), 1);
    h.get_by_label("5 files · 1 selected (100 B)");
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
        .query_all_by_label_contains("file in")
        .filter_map(|n| n.value())
        .collect();
    assert_eq!(facts.len(), 1, "{facts:?}");
    let f = &facts[0];
    assert!(f.starts_with("1 file in 1 folder · "), "{f}");
    assert!(
        f.ends_with(
            " · not compressed · embedded names · flags 0x103 (folder names, file names, embedded names) · file flags 0x2 (textures)"
        ),
        "{f}"
    );
    assert_eq!(
        row_cells(&h, "textures\\a.dds"),
        ["textures", "5 B", "5 B", "as is"]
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
    h.get_by_label("100,000 files · 100,000 selected (97.7 KiB)");
}
