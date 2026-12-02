//! The Archives view's Browse page (Note IL4), over `ArchivesModel` alone. Archives come from the vfs fixture builder,
//! in temp folders; the harness polls the model every frame, as `SdcApp::ui` does.
#[path = "../../vfs/tests/common/mod.rs"]
mod bsa_fixture;

use bsa_fixture::{build, compressible, noise, Rec};
use eframe::egui::{self, accesskit::Role, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::archives::{ArchivesModel, Browse, Job, Opened, SizeCell, STOPPED};
use sdc_gui::ui::archives::{FILTER_NAME, OPEN_BUTTON, UNKNOWN_HOVER};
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

/// A harness over `m`, with the system fonts as the app has them; each frame polls, then draws.
fn harness(m: ArchivesModel) -> H {
    harness_at(m, 1400.0)
}

/// [`harness`] in a window `width` wide.
fn harness_at(m: ArchivesModel, width: f32) -> H {
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(width, 800.0))
        .build_ui_state(
            |ui, m: &mut ArchivesModel| {
                m.poll();
                sdc_gui::ui::archives::show(ui, m)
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

// ---- The file table's columns (Part B fix wave) ----

const HEADINGS: [&str; 5] = ["Name", "Folder", "Size", "Packed", "Stored as"];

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
    HEADINGS.map(|t| h.get_by_label(t).rect())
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

/// Every row's Folder, Size, Packed and Stored as cells start under their heading, and the Name button spans its column.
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
        "Stored as ends at {}, the page at {} (tree {tree:?})",
        stored_as.right(),
        page.right()
    );
}

/// A click on a row's Folder, Size, Packed or Stored as cell selects the row as its name button does, Ctrl included;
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
    h.get_by_label_contains("3 files · 1 selected");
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
    assert_eq!(selected(&h), [items[2]], "the Stored as cell of row 3");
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

// ---- Extract (Task B3) ----

use sdc_gui::model::archives::{PageTab, JOB_STOPPED};
use sdc_gui::model::picker::{PickerBackend, PickerSpec, BUSY_HOVER};
use sdc_gui::ui::archives::{CLOSE_QUESTION, STOPPING_HOVER};
use sdc_gui::ui::header::{CHOOSE_EXTRACT_TEXT, EXTRACT_FOLDER_NAME};
use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use vfs::archive::ExtractReport;

/// A folder dialog: it records its title, waits for the test's gate when it has one, then answers the next queued
/// path (a cancel once the queue is empty). While it waits the shared picker is busy, so a request shows at once.
struct Dialogs {
    asked: Mutex<Vec<String>>,
    answers: Mutex<VecDeque<Option<PathBuf>>>,
    gate: Option<Mutex<std::sync::mpsc::Receiver<()>>>,
}

impl PickerBackend for Dialogs {
    fn pick(&self, spec: &PickerSpec) -> Option<PathBuf> {
        let title = spec.title.unwrap_or_default().to_string();
        self.asked.lock().unwrap().push(title);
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
}

#[test]
fn extract_all_writes_the_files_and_shows_the_summary() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("out");
    let mut h = open_done(five(&fx));
    let d = dialogs(h.state(), vec![Some(dest.clone())]);
    h.get_by_role_and_label(Role::Button, "Extract all…")
        .click();
    wait(&mut h, "the extract", extracted);
    assert_eq!(asked(&d), ["Extract to"]);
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
fn extract_folder_and_extract_selected_take_only_their_scope() {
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
    for (button, want) in [("Extract folder…", folder), ("Extract selected…", picked)] {
        let dest = fx.dir.path().join(button.replace('…', ""));
        let mut h = open_done(path.clone());
        dialogs(h.state(), vec![Some(dest.clone())]);
        if button == "Extract folder…" {
            h.get_by_role_and_label(Role::Button, "meshes\\a (3)")
                .click();
        } else {
            h.get_by_role_and_label(Role::Button, "textures\\t1.dds")
                .click();
            h.run();
            h.get_by_role_and_label(Role::Button, "meshes\\a\\two.nif")
                .click_modifiers(Modifiers::COMMAND);
        }
        h.run();
        h.get_by_role_and_label(Role::Button, button).click();
        wait(&mut h, "the extract", extracted);
        assert_eq!(files_below(&dest), want, "{button}");
    }
}

#[test]
fn the_extract_buttons_say_why_they_are_off() {
    let asks = ["Extract all…", "Extract folder…", "Extract selected…"];
    let starts = ["Extract all", "Extract folder", "Extract selected"];
    let mut h = harness(ArchivesModel::default());
    h.run();
    for b in asks {
        assert_eq!(off(&h, b).as_deref(), Some("Open an archive first"), "{b}");
    }
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    assert_eq!(off(&h, asks[0]), None);
    assert_eq!(off(&h, asks[1]).as_deref(), Some("Select a folder first"));
    assert_eq!(off(&h, asks[2]).as_deref(), Some("Select files first"));
    // A file dialog is open.
    let (_d, gate) = gated_dialogs(h.state(), vec![]);
    let ctx = h.ctx.clone();
    assert!(h.state().pick_extract_folder(&ctx));
    h.run();
    for b in asks {
        assert_eq!(off(&h, b).as_deref(), Some(BUSY_HOVER), "{b}");
    }
    drop(gate);
    answered(&mut h);
    // A job runs.
    let (release, hold) = channel();
    h.state_mut().hold_after_first_file = Some(hold);
    h.state_mut().extract_dest = Some(fx.dir.path().join("out"));
    h.run();
    h.get_by_role_and_label(Role::Button, starts[0]).click();
    wait(
        &mut h,
        "the first file",
        |m| matches!(&m.job, Job::Extracting { progress, .. } if progress.files_done > 0),
    );
    for b in starts {
        assert_eq!(
            off(&h, b).as_deref(),
            Some("An archive job is running"),
            "{b}"
        );
    }
    drop(release);
    wait(&mut h, "the extract", extracted);
    // A result shows.
    for b in starts {
        assert_eq!(
            off(&h, b).as_deref(),
            Some("Close the last result first"),
            "{b}"
        );
    }
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run();
    assert!(matches!(h.state().job, Job::Idle));
    assert_eq!(off(&h, starts[0]), None);
}

/// `five` extracted with `textures\t1.dds` already in `dest`, holding other bytes of the same length: the page shows
/// one `Exists` row.
fn one_listed(fx: &Fx, dest: &std::path::Path) -> (H, PathBuf) {
    let t1 = dest.join("textures").join("t1.dds");
    std::fs::create_dir_all(t1.parent().unwrap()).unwrap();
    std::fs::write(&t1, noise(300, 99)).unwrap();
    let mut h = open_done(five(fx));
    h.state_mut().extract_dest = Some(dest.to_path_buf());
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all").click();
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
    h.get_by_label(&format!("Extracted 4 files (400 B) to {}", dest.display()));
    h.get_by_label("Not written (1)");
    h.get_by_label(&format!("{} - a different file is there", t1.display()));
    assert_eq!(std::fs::read(&t1).unwrap(), noise(300, 99), "kept");
    h.get_by_role_and_label(Role::Button, "Overwrite 1 file")
        .click();
    wait(&mut h, "the overwrite", replaced_one);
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
    let (mut h, t1) = one_listed(&fx, &dest);
    let from_a = format!("From {}", fx.dir.path().join("five.bsa").display());
    let from_lines = |h: &H| {
        h.query_all_by_role(Role::Label)
            .filter_map(|n| n.value())
            .filter(|v| v.starts_with("From "))
            .collect::<Vec<_>>()
    };
    assert!(
        from_lines(&h).is_empty(),
        "the result's archive is the one shown"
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
    let one = dest.join("meshes").join("a").join("one.nif");
    std::fs::remove_file(&one).unwrap();
    h.get_by_role_and_label(Role::Button, "Overwrite 1 file")
        .click();
    wait(&mut h, "the overwrite", replaced_one);
    assert_eq!(
        std::fs::read(&t1).unwrap(),
        compressible(300, 2),
        "a's bytes"
    );
    assert!(!one.exists(), "only the listed row is written again");
    assert!(
        !dest.join("textures").join("only_b.dds").exists(),
        "nothing of b"
    );
}

/// One frame that holds `key` (down and up) and a click on `label`: a pointer click, or an AccessKit one.
fn click_with_key<S>(h: &mut Harness<'static, S>, label: &str, key: Key, accesskit: bool) {
    let at = h.get_by_role_and_label(Role::Button, label).rect().center();
    let mut events = Vec::new();
    for pressed in [true, false] {
        events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
    }
    if accesskit {
        h.input_mut().events.extend(events);
        h.get_by_role_and_label(Role::Button, label)
            .click_accesskit();
    } else {
        events.push(egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            events.push(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        h.input_mut().events.extend(events);
    }
    h.step();
}

/// Note FC5 on the three Extract buttons and on Overwrite: Enter or Space on the focused button starts nothing; an
/// AccessKit click acts, and so does a click in a frame that also holds Space or Enter.
#[test]
fn write_buttons_ignore_enter_and_space() {
    let fx = Fx::new();
    let path = five(&fx);
    for button in ["Extract all…", "Extract folder…", "Extract selected…"] {
        let mut h = open_done(path.clone());
        h.get_by_role_and_label(Role::Button, "meshes\\a (3)")
            .click();
        h.run();
        h.get_by_role_and_label(Role::Button, "meshes\\a\\one.nif")
            .click();
        h.run();
        let (d, gate) = gated_dialogs(h.state(), vec![]);
        for key in [Key::Enter, Key::Space] {
            h.get_by_role_and_label(Role::Button, button).focus();
            h.run();
            assert!(h.get_by_role_and_label(Role::Button, button).is_focused());
            h.key_press(key);
            h.run();
            assert!(
                !h.state().picker.busy(),
                "{button}: {key:?} asked for a folder"
            );
        }
        h.get_by_role_and_label(Role::Button, button)
            .click_accesskit();
        h.run();
        assert!(h.state().picker.busy(), "{button}: an AccessKit click asks");
        gate.send(()).unwrap();
        answered(&mut h);
        for (key, accesskit) in [(Key::Space, false), (Key::Enter, false), (Key::Space, true)] {
            h.get_by_role_and_label(Role::Button, button).focus();
            h.run();
            click_with_key(&mut h, button, key, accesskit);
            assert!(
                h.state().picker.busy(),
                "{button}: a click with {key:?} (AccessKit {accesskit}) asks"
            );
            gate.send(()).unwrap();
            answered(&mut h);
        }
        assert_eq!(asked(&d).len(), 4, "{button}");
        assert!(
            matches!(h.state().job, Job::Idle),
            "{button}: every answer was a cancel"
        );
    }
    // Overwrite: each case on a fresh result with one listed file.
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
}

/// A destination answer that outlived an open or a tab switch starts nothing and sets nothing.
#[test]
fn a_late_picker_answer_is_dropped() {
    let fx = Fx::new();
    let path = five(&fx);
    let other = fx.put(
        "other.bsa",
        &build(&[rec(b"meshes", b"x.nif", b"x", false)], false, false, 0x1),
    );
    for cause in ["open", "tab"] {
        let dest = fx.dir.path().join(format!("out-{cause}"));
        let mut h = open_done(path.clone());
        let (_d, gate) = gated_dialogs(h.state(), vec![Some(dest.clone())]);
        h.get_by_role_and_label(Role::Button, "Extract all…")
            .click();
        h.run();
        assert!(
            h.state().picker.busy(),
            "{cause}: premise, the dialog is open"
        );
        if cause == "open" {
            h.state_mut().open(other.clone());
            wait(&mut h, "the other archive", done);
        } else {
            h.state_mut().set_tab(PageTab::Create);
            h.state_mut().set_tab(PageTab::Browse);
        }
        gate.send(()).unwrap();
        answered(&mut h);
        h.run_steps(3);
        assert!(matches!(h.state().job, Job::Idle), "{cause}: no job");
        assert_eq!(h.state().extract_dest, None, "{cause}: nothing remembered");
        assert!(!dest.exists(), "{cause}: nothing written");
    }
}

/// 130 small files are batches of 64, 64 and 2. The worker holds after its first count (the first batch is written by
/// then); a Cancel stops it before the second batch. With 64 files the held count is in the last batch, and a Cancel
/// then changes nothing.
#[test]
fn cancel_while_running_reports_what_was_written() {
    let fx = Fx::new();
    for (n, stops) in [(130usize, true), (64, false)] {
        let names: Vec<String> = (0..n).map(|i| format!("f{i:03}.nif")).collect();
        let data: Vec<Vec<u8>> = (0..n).map(|i| noise(50 + i, i as u64)).collect();
        let recs: Vec<Rec> = names
            .iter()
            .zip(&data)
            .map(|(f, d)| rec(b"m", f.as_bytes(), d, false))
            .collect();
        let mut h = open_done(fx.put(&format!("many{n}.bsa"), &build(&recs, false, false, 0x1)));
        let dest = fx.dir.path().join(format!("out{n}"));
        let (release, hold) = channel();
        h.state_mut().hold_after_first_file = Some(hold);
        h.state_mut().extract_dest = Some(dest.clone());
        h.run();
        h.get_by_role_and_label(Role::Button, "Extract all").click();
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
        assert_eq!((r.written, cancelled), (64, stops), "{n} files");
        assert_eq!(h.query_by_label("Cancelled").is_some(), stops, "{n} files");
        h.get_by_label_contains("Extracted 64 files (");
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
    h.get_by_role_and_label(Role::Button, "Extract all").click();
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
    h.get_by_role_and_label(Role::Button, "Extract all").click();
    wait(&mut h, "the extract", extracted);
    assert_eq!(h.state().open_folder_request, None);
    h.get_by_role_and_label(Role::Button, "Open folder").click();
    h.run();
    assert_eq!(
        h.state().open_folder_request.as_deref(),
        Some(dest.as_path())
    );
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
    h.get_by_role_and_label(Role::Button, "Extract all").click();
    wait(&mut h, "the extract", extracted);
    h.get_by_label(&format!("Extracted 1 file (2 B) to {}", dest.display()));
    h.get_by_label("Not written (1)");
    let a = dest.join("m").join("a");
    h.get_by_label(&format!(
        "{} - {} is a link or a folder",
        a.display(),
        a.display()
    ));
    assert_eq!(std::fs::read(a.join("x.nif")).unwrap(), b"xx");
}

// ---- The extract folder in Export's place (owner, 2026-12-01) ----

type Hh = Harness<'static, (sdc_gui::model::AppModel, ArchivesModel)>;

/// The header and the page as the app's Archives branch draws them, with no project open.
fn header_harness() -> Hh {
    let m = sdc_gui::model::AppModel::new(
        Default::default(),
        None,
        Arc::new(engine::session::Session::new().unwrap()),
    );
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 800.0))
        .build_ui_state(
            |ui, (m, a): &mut (sdc_gui::model::AppModel, ArchivesModel)| {
                sdc_gui::ui::header::set_archives_view(ui.ctx(), true);
                a.poll();
                sdc_gui::ui::header::draw(ui, m, None, Some(&mut *a));
                sdc_gui::ui::archives::show(ui, a)
            },
            (m, ArchivesModel::default()),
        )
}

fn header_open(path: PathBuf) -> Hh {
    let mut h = header_harness();
    h.state_mut().1.open(path);
    wait(&mut h, "the sizes", done);
    h
}

/// What the header's extract folder button reads.
fn folder_button(h: &Hh) -> String {
    h.get_by_role_and_label(Role::Button, EXTRACT_FOLDER_NAME)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

#[test]
fn choosing_the_extract_folder_sets_it() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("Chosen folder");
    let mut h = header_open(five(&fx));
    let d = dialogs(&h.state().1, vec![Some(dest.clone())]);
    assert_eq!(folder_button(&h), CHOOSE_EXTRACT_TEXT);
    h.get_by_role_and_label(Role::Button, EXTRACT_FOLDER_NAME)
        .click();
    wait(&mut h, "the folder", |m| m.extract_dest.is_some());
    assert_eq!(h.state().1.extract_dest.as_deref(), Some(dest.as_path()));
    let shown = folder_button(&h);
    assert!(
        shown.starts_with("Extract to: ") && shown.ends_with("Chosen folder…"),
        "{shown}"
    );
    let node = h.get_by_role_and_label(Role::Button, EXTRACT_FOLDER_NAME);
    assert_eq!(
        node.accesskit_node().description(),
        Some(dest.display().to_string())
    );
    h.get_by_role_and_label(Role::Button, "Extract all").click();
    h.run_steps(1);
    assert!(h.state().1.job_running(), "it starts at once");
    wait(&mut h, "the extract", extracted);
    assert_eq!(asked(&d), ["Extract to"], "one dialog: the header's");
    assert_eq!(files_below(&dest).len(), 5);
}

#[test]
fn the_first_extract_asks_once_and_remembers() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("First answer");
    let mut h = header_open(five(&fx));
    let d = dialogs(&h.state().1, vec![Some(dest.clone())]);
    h.get_by_role_and_label(Role::Button, "Extract all…")
        .click();
    wait(&mut h, "the extract", extracted);
    assert_eq!(files_below(&dest).len(), 5);
    assert!(
        folder_button(&h).ends_with("First answer…"),
        "{}",
        folder_button(&h)
    );
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "meshes\\a (3)")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract folder")
        .click();
    h.run_steps(1);
    assert!(h.state().1.job_running(), "the second extract asks nothing");
    wait(&mut h, "the second extract", extracted);
    assert_eq!(asked(&d), ["Extract to"]);
    let (r, _) = result_of(&h.state().1);
    assert_eq!(
        (r.written, r.unchanged),
        (0, 3),
        "the folder's files, already there"
    );
}

#[test]
fn a_cancelled_folder_choice_changes_nothing() {
    let fx = Fx::new();
    let mut h = header_open(five(&fx));
    let d = dialogs(&h.state().1, vec![]);
    h.get_by_role_and_label(Role::Button, EXTRACT_FOLDER_NAME)
        .click();
    h.run_steps(1);
    answered(&mut h);
    assert_eq!(h.state().1.extract_dest, None);
    assert_eq!(folder_button(&h), CHOOSE_EXTRACT_TEXT);
    h.get_by_role_and_label(Role::Button, "Extract all…")
        .click();
    h.run_steps(1);
    answered(&mut h);
    h.run_steps(2);
    assert!(
        matches!(h.state().1.job, Job::Idle),
        "a cancelled destination starts nothing"
    );
    assert_eq!(h.state().1.extract_dest, None);
    // With a folder set, a cancelled choice keeps it.
    let kept = fx.dir.path().join("kept");
    h.state_mut().1.extract_dest = Some(kept.clone());
    h.run();
    h.get_by_role_and_label(Role::Button, EXTRACT_FOLDER_NAME)
        .click();
    h.run_steps(1);
    answered(&mut h);
    assert_eq!(h.state().1.extract_dest.as_deref(), Some(kept.as_path()));
    assert_eq!(asked(&d).len(), 3);
}

#[test]
fn the_extract_folder_outlives_another_archive() {
    let fx = Fx::new();
    let dest = fx.dir.path().join("Kept folder");
    let mut h = header_open(five(&fx));
    dialogs(&h.state().1, vec![Some(dest.clone())]);
    h.get_by_role_and_label(Role::Button, EXTRACT_FOLDER_NAME)
        .click();
    wait(&mut h, "the folder", |m| m.extract_dest.is_some());
    let other = fx.put(
        "other.bsa",
        &build(&[rec(b"meshes", b"x.nif", b"x", false)], false, false, 0x1),
    );
    h.state_mut().1.open(other);
    wait(&mut h, "the other archive", done);
    assert_eq!(h.state().1.extract_dest.as_deref(), Some(dest.as_path()));
    assert!(folder_button(&h).ends_with("Kept folder…"));
    h.get_by_role_and_label(Role::Button, "Extract all");
}

#[test]
fn the_close_question_is_drawn_on_the_page() {
    let fx = Fx::new();
    let mut h = open_done(five(&fx));
    let (release, hold) = channel();
    h.state_mut().hold_after_first_file = Some(hold);
    h.state_mut().extract_dest = Some(fx.dir.path().join("out"));
    h.run();
    h.get_by_role_and_label(Role::Button, "Extract all").click();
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
    h.get_by_role_and_label(Role::Button, "Extract all").click();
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
