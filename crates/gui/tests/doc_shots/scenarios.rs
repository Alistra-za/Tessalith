//! The demo project, the harness and one function per documentation shot. Everything is generated here: no game or
//! mod assets (docs/DOCUMENTATION.md §5).

use crate::app_harness::{demo, harness, rect_of, settle, H};
use crate::support;
use eframe::egui::{self, accesskit::Role, Pos2, Rect};
use egui_kittest::kittest::{NodeT as _, Queryable};
use image::{ImageBuffer, Rgb, RgbaImage};
use sdc_gui::model::bottom::BottomTab;
use sdc_gui::model::panel_groups::{self, PanelGroup};
use sdc_gui::model::rename::RenameMode;
use sdc_gui::model::{Answer, AppModel};
use sdc_gui::settings::GuiSettings;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub struct Frame {
    pub img: RgbaImage,
    /// The surface the shot shows; `None` keeps the whole window.
    pub crop: Option<Rect>,
}

/// The argument is a fresh, empty temp folder of the shot's own.
pub type Scenario = fn(&Path) -> Frame;

pub const SCENARIOS: &[(&str, Scenario)] = &[
    ("main_window", main_window),
    ("start_screen", start_screen),
    ("export_to_menu", export_to_menu),
    ("tools_menu", tools_menu),
    ("settings_tab", settings_tab),
    ("problems_tab", problems_tab),
    ("tile_menu", tile_menu),
    ("texture_panel", texture_panel),
    ("set_card_menu", set_card_menu),
    ("review_tab", review_tab),
    ("files_not_written", files_not_written),
    ("presets_tab", presets_tab),
    ("json_editor", json_editor),
    ("rename_inputs", rename_inputs),
    ("marker_dialog", marker_dialog),
    ("set_editor", set_editor),
    ("slot_menu", slot_menu),
    ("also_export_tab", also_export_tab),
    ("pgp_material", pgp_material),
    ("helper_panel", helper_panel),
    ("cube_panel", cube_panel),
    ("preview_encoded", preview_encoded),
    ("preview_normal", preview_normal),
    ("meshes_view", meshes_view),
    ("mo2_popup", mo2_popup),
    ("skin_card", skin_card),
    ("landscape_card", landscape_card),
    ("pack_dialog", pack_dialog),
    ("archives_view", archives_view),
    ("archives_result", archives_result),
    ("archives_create", archives_create),
    ("archives_created", archives_created),
    ("archives_empty", archives_empty),
    ("archives_replace", archives_replace),
];

/// The topmost widget of `role` whose label starts with `start`.
fn rect_starting(h: &H, role: Role, start: &str) -> Rect {
    h.query_all_by_role(role)
        .filter(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with(start))
        })
        .map(|n| n.rect())
        .min_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .unwrap_or_else(|| {
            let labels: Vec<String> = h
                .query_all_by_role(role)
                .filter_map(|n| n.accesskit_node().label())
                .collect();
            panic!("no {role:?} starting {start:?}; there are {labels:?}")
        })
}

/// 3x5 digit glyphs, one row per `u8` (bits 2..0).
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 2, 2],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];

/// A filled, white-ringed circle at `c` with the number `n` (1 or 2 digits) in white.
fn marker(img: &mut RgbaImage, c: Pos2, n: u32) {
    let (r, px) = (9.0f32, 2i32);
    let (w, h) = (img.width() as i32, img.height() as i32);
    let (cx, cy) = (c.x.round() as i32, c.y.round() as i32);
    let mut put = |x: i32, y: i32, col: [u8; 4]| {
        if (0..w).contains(&x) && (0..h).contains(&y) {
            img.put_pixel(x as u32, y as u32, image::Rgba(col));
        }
    };
    for gy in -12..=12 {
        for gx in -12..=12 {
            let d = ((gx * gx + gy * gy) as f32).sqrt();
            if d <= r {
                put(cx + gx, cy + gy, [214, 40, 57, 255]);
            } else if d <= r + 2.0 {
                put(cx + gx, cy + gy, [255, 255, 255, 255]);
            }
        }
    }
    let digits: Vec<u32> = n
        .to_string()
        .chars()
        .map(|c| c.to_digit(10).unwrap())
        .collect();
    let tw = digits.len() as i32 * 4 * px - px; // 3 columns + 1 gap per digit
    let (x0, y0) = (cx - tw / 2, cy - 5 * px / 2);
    for (i, d) in digits.iter().enumerate() {
        for (ry, row) in DIGITS[*d as usize].iter().enumerate() {
            for rx in 0..3 {
                if row >> (2 - rx) & 1 == 1 {
                    for dy in 0..px {
                        for dx in 0..px {
                            put(
                                x0 + i as i32 * 4 * px + rx * px + dx,
                                y0 + ry as i32 * px + dy,
                                [255; 4],
                            );
                        }
                    }
                }
            }
        }
    }
}

const EXPORT: &str = "D:\\Mods\\StoneWork\\sdc-out";

/// Settings that read the same on every machine: a fixed export folder and recent list.
fn settings() -> GuiSettings {
    GuiSettings {
        export_folder: Some(EXPORT.into()),
        recent: recent(),
        ..GuiSettings::default()
    }
}

fn recent() -> Vec<PathBuf> {
    vec![
        "D:\\Mods\\StoneWork\\textures".into(),
        "D:\\Mods\\Banners\\textures".into(),
    ]
}

/// The demo project opened with the cobble set on PBR and the export folder chosen, then `f`, then a settled harness.
fn opened_with(dir: &Path, f: impl FnOnce(&mut AppModel)) -> H {
    opened_extra(dir, &[], f)
}

/// `opened_with` with extra 128x128 grey files (paths under `textures`) written before the folder opens.
fn opened_extra(dir: &Path, extra: &[&str], f: impl FnOnce(&mut AppModel)) -> H {
    let root = demo(dir);
    for rel in extra {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        ImageBuffer::from_fn(128, 128, |x, y| Rgb([(x + 60) as u8, (y + 60) as u8, 120]))
            .save(p)
            .unwrap();
    }
    let mut m = AppModel::new(settings(), None, support::session());
    m.open_folder(root);
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not finish"
    );
    m.set_shader(
        "architecture/stone/cobble",
        Some(engine::shader::Shader::Pbr.into()),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_export_folder(EXPORT.into());
    assert!(m.wait_idle(Duration::from_secs(60)));
    f(&mut m);
    assert!(m.wait_idle(Duration::from_secs(60)));
    // Opening put the temp folder first in the recent list.
    m.settings.recent = recent();
    let mut h = harness(m);
    settle(&mut h, 10);
    h
}

type Ids = std::collections::HashSet<String>;

fn ids(h: &H) -> Ids {
    h.query_all(egui_kittest::kittest::by())
        .map(|n| format!("{:?}", n.accesskit_node().id()))
        .collect()
}

/// The union of the nodes that `act` made appear: the menu, popup, window or panel it opened.
fn reveal(h: &mut H, act: impl FnOnce(&mut H)) -> Rect {
    let before = ids(h);
    act(h);
    settle(h, 4);
    let r = h
        .query_all(egui_kittest::kittest::by())
        .filter(|n| !before.contains(&format!("{:?}", n.accesskit_node().id())))
        .filter_map(|n| n.accesskit_node().bounding_box())
        .map(|b| {
            Rect::from_min_max(
                Pos2::new(b.x0 as f32, b.y0 as f32),
                Pos2::new(b.x1 as f32, b.y1 as f32),
            )
        })
        .filter(|r| r.is_positive())
        .fold(Rect::NOTHING, |a, b| a.union(b));
    assert!(r.is_positive(), "nothing appeared");
    r
}

/// The first widget labelled `label` (leftmost, then topmost).
fn node<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label(label)
        .min_by(|a, b| {
            (a.rect().min.x, a.rect().min.y)
                .partial_cmp(&(b.rect().min.x, b.rect().min.y))
                .unwrap()
        })
        .unwrap_or_else(|| panic!("no widget labelled {label:?}; labels: {:?}", labels(h)))
}

fn labels(h: &H) -> Vec<String> {
    h.query_all(egui_kittest::kittest::by())
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| l.len() < 40)
        .collect()
}

/// The topmost button whose label starts with `start`.
fn button_starting<'a>(h: &'a H, start: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::Button)
        .filter(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with(start))
        })
        .min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
        .unwrap_or_else(|| panic!("no button starting {start:?}"))
}

fn shot(h: &mut H, crop: Rect) -> Frame {
    Frame {
        img: h.render().expect("render"),
        crop: Some(crop),
    }
}

/// GUI-Main-Window: the window before a folder is open.
fn start_screen(_dir: &Path) -> Frame {
    let mut m = AppModel::new(settings(), None, support::session());
    // The two folders are only names here; without this they are drawn as gone (Note RJ6).
    m.recent.set_look(|_| Ok(()));
    let mut h = harness(m);
    settle(&mut h, 6);
    Frame {
        img: h.render().expect("render"),
        crop: None,
    }
}

/// GUI-Main-Window: the Export to ▾ menu.
fn export_to_menu(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |_| {});
    let r = reveal(&mut h, |h| button_starting(h, "Export to").click());
    let b = button_starting(&h, "Export to").rect();
    shot(&mut h, r.union(b))
}

/// GUI-Main-Window: the open project's Tools menu.
fn tools_menu(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |_| {});
    let r = reveal(&mut h, |h| h.get_by_label("Tools").click());
    let b = h.get_by_label("Tools").rect();
    shot(&mut h, r.union(b))
}

/// GUI-Main-Window: the Settings tab in front of the centre column (Note JI1).
fn settings_tab(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |_| {});
    let r = reveal(&mut h, |h| h.state_mut().model.open_settings_tab());
    shot(&mut h, r)
}

/// GUI-Problems: the Problems tab with the demo's rows.
fn problems_tab(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |_| {});
    let r = reveal(&mut h, |h| {
        h.state_mut().model.toggle_tab(BottomTab::Problems)
    });
    shot(&mut h, r)
}

/// GUI-Bulk-and-Rename: a tile's right-click menu.
fn tile_menu(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |m| m.select_item("architecture/stone/stonewall.png"));
    let r = reveal(&mut h, |h| node(h, "stonewall.png").click_secondary());
    shot(&mut h, r)
}

/// GUI-Texture-Panel: the settings of a diffuse with cut-out alpha.
fn texture_panel(dir: &Path) -> Frame {
    // One open group (Mipmaps) shows what a group's rows look like beside the closed ones.
    let mut h = opened_with(dir, |m| {
        panel_groups::set_open(&mut m.settings, PanelGroup::Mipmaps, true)
    });
    let r = reveal(&mut h, |h| {
        h.state_mut().model.select_item("plants/fern.png")
    });
    shot(&mut h, r)
}

/// GUI-Sets-Column: a set card's right-click menu.
fn set_card_menu(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |m| select_set(m, "architecture/stone/stonewall"));
    let r = reveal(&mut h, |h| {
        node(h, "architecture/stone/stonewall").click_secondary()
    });
    shot(&mut h, r)
}

/// GUI-Review-and-Export: Review in the bottom panel.
fn review_tab(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |_| {});
    let r = reveal(&mut h, |h| button_starting(h, "Review ").click());
    h.get_by_role_and_label(Role::DisclosureTriangle, "Options");
    shot(&mut h, r)
}

/// GUI-Review-and-Export: the Files tab's Not written section after an export kept files Tessalith did not write
/// (Note LY). The rows are made here under the fixed export folder; nothing is exported.
fn files_not_written(dir: &Path) -> Frame {
    use engine::publish::{NotWritten, NotWrittenReason};
    use sdc_gui::model::export::{NotWrittenRow, RowKind};
    let row = |rel: &str, reason, sha: Option<&str>, kind| NotWrittenRow {
        kind,
        entry: NotWritten {
            path: Path::new(EXPORT).join(rel),
            reason,
            disk_sha256: sha.map(str::to_owned),
            staged_left: None,
        },
        selected: false,
    };
    let rows = vec![
        row(
            "PBRNifPatcher\\StoneWork.json",
            NotWrittenReason::Changed,
            Some("1f"),
            RowKind::Json {
                kind: sdc_gui::model::review::JsonKind::PgPatcher,
            },
        ),
        row(
            "textures\\architecture\\stone\\cobble.dds",
            NotWrittenReason::Changed,
            Some("2e"),
            RowKind::Dds,
        ),
        row(
            "textures\\architecture\\stone\\stonewall.dds",
            NotWrittenReason::Unreadable("it is open in another program".into()),
            None,
            RowKind::Dds,
        ),
        row(
            "textures\\architecture\\stone\\stonewall_n.dds",
            NotWrittenReason::Unrecorded,
            Some("3d"),
            RowKind::Dds,
        ),
    ];
    let mut h = opened_with(dir, |_| {});
    let r = reveal(&mut h, |h| {
        let m = &mut h.state_mut().model;
        m.export.not_written = rows;
        m.export.not_written[1].selected = true;
        m.show_tab(BottomTab::Files);
    });
    shot(&mut h, r)
}

/// Presets-and-Targets: the preset creator on a built-in preset.
fn presets_tab(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |_| {});
    let r = reveal(&mut h, |h| {
        let m = &mut h.state_mut().model;
        m.open_presets();
        let id = engine::presets::default_preset_for(m.target).to_string();
        m.presets_model().select(&id);
    });
    shot(&mut h, r)
}

/// GUI-PGPatcher-JSON: the TruePBR JSON editor.
fn json_editor(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |_| {});
    let r = reveal(&mut h, |h| h.state_mut().model.open_json_editor());
    shot(&mut h, r)
}

/// The demo project with `f` run on the model after the first frames: the dialog (or window) it opens, cropped.
fn dialog(dir: &Path, pre: impl FnOnce(&mut AppModel), f: impl FnOnce(&mut AppModel)) -> Frame {
    let mut h = opened_with(dir, pre);
    let r = reveal(&mut h, |h| f(&mut h.state_mut().model));
    shot(&mut h, r)
}

fn rename_inputs(dir: &Path) -> Frame {
    dialog(
        dir,
        |m| {
            m.select_item("architecture/stone/stonewall.png");
            m.click_item("architecture/stone/cobble.png", true, false);
        },
        |m| m.open_rename(RenameMode::Inputs),
    )
}
fn marker_dialog(dir: &Path) -> Frame {
    dialog(dir, |_| {}, |m| m.open_marker_dialog())
}

/// GUI-Review-and-Export: the Pack dialog (Note IK9), with fixed paths (the demo's export folder is not on disk).
fn pack_dialog(dir: &Path) -> Frame {
    dialog(
        dir,
        |_| {},
        |m| {
            m.open_pack_dialog();
            m.pack.draft.input = EXPORT.into();
            m.pack.draft.name = "StoneWork".into();
            m.pack.draft.dest = "D:\\Mods\\StoneWork\\release".into();
        },
    )
}

#[path = "../../../vfs/tests/common/mod.rs"]
mod bsa_fixture;

/// The wiki page the Archives shots serve. A scenario takes the control names it asserts from this page, not from the
/// app's constants, so a control renamed on either side fails the render (exit 2) instead of passing on a name both
/// share (T6-03).
const WIKI: &str = include_str!("../../../../docs/wiki/GUI-Main-Window.md");

/// `name`, which the wiki shows in bold, for a lookup on the rendered page.
fn wiki(name: &str) -> &str {
    assert!(
        WIKI.contains(&format!("**{name}**")),
        "the wiki does not name **{name}**"
    );
    name
}

/// The instant whose local date and time read `civil` (`YYYY-MM-DD HH:MM`) on this machine, so the picture shows the
/// same text in every time zone. The search is centred on that clock time in UTC: every zone from UTC-12 to UTC+14 reads
/// it at some instant within 14 hours of that, so the window of 18 hours holds it. `civil` must be 2023-11-14 14:13.
fn at_local(civil: &str) -> std::time::SystemTime {
    assert_eq!(
        civil, "2023-11-14 14:13",
        "the search is centred on this time"
    );
    let base = std::time::UNIX_EPOCH + Duration::from_secs(1_699_971_180);
    (-18 * 60..=18 * 60)
        .map(|m: i64| {
            if m < 0 {
                base - Duration::from_secs(m.unsigned_abs() * 60)
            } else {
                base + Duration::from_secs(m.unsigned_abs() * 60)
            }
        })
        .find(|t| sdc_gui::model::archives::local_date_time(*t).as_deref() == Some(civil))
        .unwrap_or_else(|| panic!("no instant reads {civil} locally"))
}

/// The texts painted this frame, in paint order.
fn painted_texts(h: &H) -> Vec<String> {
    h.output()
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
            _ => None,
        })
        .collect()
}

/// The harness for the Create shots: the Archives view on its Create tab with the StoneWork folder set by hand (a name
/// only, so no walk starts) and the survey it would have counted, so the counts read the same on every machine. With
/// `ran`, the form is what the run of `stonework_options(true)` started from: the loader tick on, a split cap that
/// makes the textures archive separate, no picked file (a start clears the picks) and no file directly in the folder.
fn create_tab(options_open: bool, ran: bool) -> H {
    use sdc_gui::model::archives::{CreateDraft, PageTab};
    let mut h = harness(AppModel::new(settings(), None, support::session()));
    // Just past the wide layout's threshold, so the second column does not stretch the picture (D2).
    h.set_size(egui::vec2(1200.0, 780.0));
    settle(&mut h, 3);
    sdc_gui::ui::header::set_archives_view(&h.ctx, true);
    // A frame on the shown page, before any folder is set, so the model counts the page as shown (no walk starts).
    settle(&mut h, 3);
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.options_open = options_open;
    a.create = CreateDraft {
        input: Some(PathBuf::from("D:\\Mods\\StoneWork")),
        name: "StoneWork".into(),
        dest: Some(PathBuf::from("D:\\Mods\\StoneWork packed")),
        exclude_text: "*.psd\nsource\\**".into(),
        except_text: "source\\keep.txt".into(),
        exclude_files: if ran {
            Vec::new()
        } else {
            vec!["textures\\architecture\\stone\\wall_test.dds".into()]
        },
        max_size_text: if ran { "0.025".into() } else { "2".into() },
        loader_plugin: ran,
        ..CreateDraft::default()
    };
    // `set_survey` rebuilds the rule rows, so the counts show under their boxes.
    let hit = |rule: &str, files| vfs::archive::RuleHit {
        rule: rule.into(),
        files,
        folder: None,
    };
    a.set_survey(vfs::archive::Survey {
        eligible: 186,
        at_root: usize::from(!ran),
        by_pattern: 14,
        picked: usize::from(!ran),
        top_folders: vec![
            ("textures".into(), 120),
            ("meshes".into(), 40),
            ("scripts".into(), 20),
        ],
        folder_count: 5,
        hits: vfs::archive::RuleHits {
            exclude: vec![hit("*.psd", 3), hit("source\\**", 12)],
            except: vec![hit("source\\keep.txt", 1)],
        },
        ..vfs::archive::Survey::default()
    });
    h
}

/// What the StoneWork Create runs with: for the result (`ran`) the form of `create_tab(_, true)`, for the question the
/// form of `create_tab(_, false)`.
fn stonework_options(ran: bool) -> vfs::archive::CreateOptions {
    vfs::archive::CreateOptions {
        input: PathBuf::from("D:\\Mods\\StoneWork"),
        name: "StoneWork".into(),
        dest: PathBuf::from("D:\\Mods\\StoneWork packed"),
        max_size: if ran { 25_000_000 } else { 2_000_000_000 },
        mode: vfs::archive::Mode::Lz4,
        loader_plugin: ran,
        exclude: vec!["*.psd".into(), "source\\**".into()],
        exclude_except: vec!["source\\keep.txt".into()],
        exclude_files: if ran {
            Vec::new()
        } else {
            vec!["textures\\architecture\\stone\\wall_test.dds".into()]
        },
    }
}

/// The Archives view with a small made-up archive open (its path shown as a fixed one), the stone folder selected.
fn stonework(dir: &Path) -> H {
    use bsa_fixture::{build, compressible, noise, Rec};
    use sdc_gui::model::archives::Browse;
    let (stone, plants) = ("textures\\architecture\\stone", "textures\\plants");
    // (folder, name, size): the mesh is stored as is, the textures as LZ4.
    let files = [
        ("meshes\\architecture\\stone", "wall01.nif", 3100),
        (stone, "cobble.dds", 44_000),
        (stone, "cobble_n.dds", 44_000),
        (stone, "stonewall.dds", 88_000),
        (stone, "stonewall_n.dds", 88_000),
        (plants, "Fern.dds", 22_000),
        (plants, "fern.dds", 22_000),
    ];
    let data: Vec<Vec<u8>> = (0..files.len())
        .map(|i| match i {
            0 => noise(files[0].2, 1),
            _ => compressible(files[i].2, i as u64 + 1),
        })
        .collect();
    let recs: Vec<Rec> = files
        .iter()
        .zip(&data)
        .map(|((folder, file, _), data)| Rec {
            folder: folder.as_bytes(),
            file: file.as_bytes(),
            data,
            lz4: !file.ends_with(".nif"),
        })
        .collect();
    let bsa = dir.join("StoneWork.bsa");
    std::fs::write(&bsa, build(&recs, true, false, 0x3)).unwrap();
    let mut h = harness(AppModel::new(settings(), None, support::session()));
    settle(&mut h, 3);
    sdc_gui::ui::header::set_archives_view(&h.ctx, true);
    h.state_mut().archives.open(bsa);
    for _ in 0..600 {
        if matches!(&h.state().archives.browse, Browse::Open(o) if o.sizes_done) {
            break;
        }
        settle(&mut h, 1);
    }
    let Browse::Open(o) = &h.state().archives.browse else {
        panic!("the archive did not open");
    };
    let row = o
        .tree
        .iter()
        .position(|r| r.path == "textures\\architecture\\stone")
        .expect("the stone folder");
    let a = &mut h.state_mut().archives;
    a.select_folder(Some(row));
    a.shown_archive_path = Some("D:\\Mods\\StoneWork\\StoneWork.bsa".into());
    h
}

/// GUI-Main-Window: the Archives view (Notes IL4, IN13) as the steps leave it before an extract: the stone folder
/// shown through the filter `stone`, two of its files selected, the Extract row with its destination, no result. The
/// window is 1100 px wide, so the table does not stretch the picture past its text (D2). The names the wiki's steps
/// bold are asserted from the wiki page itself (T6-03). Task 8's must-keeps (M2): filter-as-you-type with the
/// selection's size is the filter box and the footer's two pills here; a dropped `.bsa` with the project kept shows in
/// no picture, since this view's header carries no project, and `app_shell::a_dropped_archive_keeps_a_dirty_project_open`
/// pins it.
fn archives_view(dir: &Path) -> Frame {
    use sdc_gui::model::archives::Browse;
    let mut h = stonework(dir);
    h.set_size(egui::vec2(1100.0, 560.0));
    let Browse::Open(o) = &h.state().archives.browse else {
        panic!("the archive did not open");
    };
    let item = |name: &str| {
        o.archive
            .items()
            .iter()
            .position(|i| i.name == name)
            .unwrap_or_else(|| panic!("no {name}"))
    };
    let (cobble, wall) = (item("cobble.dds"), item("stonewall.dds"));
    let a = &mut h.state_mut().archives;
    a.set_filter("stone".into());
    settle(&mut h, 3);
    let a = &mut h.state_mut().archives;
    a.click_row(cobble, false, false);
    a.click_row(wall, true, false);
    // A fixed folder, so the destination reads the same on every machine.
    a.extract_dest = Some(PathBuf::from("D:\\Mods\\StoneWork\\extracted"));
    settle(&mut h, 6);
    let button = h.get_by_label(wiki("Extract 2 files"));
    assert!(!button.accesskit_node().is_disabled(), "Extract is off");
    h.get_by_label("Extract destination: D:\\Mods\\StoneWork\\extracted");
    h.get_by_label(wiki("Open folder when done"));
    h.get_by_label(wiki("Open archive…"));
    assert!(
        h.query_by_label_contains("Choose the extract folder")
            .is_none(),
        "the header still has the extract folder button"
    );
    let header = support::panel(&h.ctx, "header");
    for name in ["Textures view", "Meshes view", "Archives view", "Settings…"] {
        let rect = h.get_by_label(name).rect();
        assert!(
            header.contains_rect(rect),
            "{name} {rect:?} is outside the header {header:?}"
        );
    }
    for gone in ["MO2…", "Save", "Tools", "Preset"] {
        assert!(
            h.query_by_label(gone).is_none(),
            "the header still has {gone}"
        );
    }
    let filter = h.get_by_role_and_label(Role::TextInput, sdc_gui::ui::archives::FILTER_NAME);
    assert_eq!(
        filter.accesskit_node().value().as_deref(),
        Some("stone"),
        "the filter box does not hold the text"
    );
    h.get_by_label("4 files");
    h.get_by_label("2 selected · 128.9 KiB");
    assert!(
        h.query_by_label("Archives").is_none(),
        "the page has the generic Archives title"
    );
    let len = std::fs::metadata(dir.join("StoneWork.bsa")).unwrap().len();
    h.get_by_label(&format!(
        "7 files · {} · {}",
        sdc_gui::model::out_size::human(len),
        wiki("LZ4")
    ));
    h.get_by_label(wiki("Details"));
    assert!(
        painted_texts(&h).iter().any(|t| t == wiki("Folder")),
        "no table heading paints {}",
        wiki("Folder")
    );
    for c in sdc_gui::model::archives::Column::ALL {
        h.get_by_label(c.sort_name());
    }
    // The `_n` files have the same sizes, so the footer alone cannot tell them from the intended rows.
    let Browse::Open(o) = &h.state().archives.browse else {
        panic!("the archive did not open");
    };
    let picked: Vec<&str> = o
        .selected
        .iter()
        .map(|&i| o.archive.items()[i].name.as_str())
        .collect();
    assert_eq!(
        picked,
        ["cobble.dds", "stonewall.dds"],
        "wrong rows selected"
    );
    assert!(
        h.query_all_by_label_contains("Extracted").next().is_none(),
        "a result is drawn"
    );
    let window = Rect::from_min_size(Pos2::ZERO, h.ctx.content_rect().size());
    shot(&mut h, window)
}

/// GUI-Main-Window: an extract's result (Note IL4), hand-set so its folder reads the same on every machine: six files
/// written and one not, because another entry extracts to the same path. The band's details are opened; the crop runs
/// from the Extract row, through the band, to the bottom of the details. Task 8's must-keep: the Not written row with
/// its reason is asserted whole below (T6-04).
fn archives_result(dir: &Path) -> Frame {
    use sdc_gui::model::archives::{Browse, ExtractRequest, Mark};
    use vfs::archive::{ExtractReport, NotWritten, Scope, Why};
    let mut h = stonework(dir);
    // The band spans the page, so a narrow window keeps its headline and buttons together (D2).
    h.set_size(egui::vec2(900.0, 420.0));
    settle(&mut h, 3);
    let Browse::Open(o) = &h.state().archives.browse else {
        panic!("the archive did not open");
    };
    let archive = o.archive.clone();
    let dest = PathBuf::from("D:\\Mods\\StoneWork\\extracted");
    let a = &mut h.state_mut().archives;
    a.extract_dest = Some(dest.clone());
    a.land_extract(
        ExtractRequest {
            archive,
            dest,
            scope: Scope::All,
        },
        false,
        Ok(ExtractReport {
            written: 6,
            replaced: 0,
            unchanged: 0,
            bytes: 3100 + 2 * 44_000 + 2 * 88_000 + 22_000,
            not_written: vec![NotWritten {
                item: 6,
                stored: "textures\\plants\\fern.dds".into(),
                rel: Some("textures\\plants\\fern.dds".into()),
                why: Why::SamePath("textures\\plants\\Fern.dds".into()),
            }],
        }),
    );
    // The display path does not exist, and the band's Open folder needs a folder (Note IY4).
    a.dest_is_folder = true;
    let (mark, headline) = a.result_headline().expect("a result shows");
    assert_eq!(mark, Mark::Partial, "one file is not written");
    assert_eq!(
        headline,
        "Extracted 6 files (282.3 KiB) to D:\\Mods\\StoneWork\\extracted · 1 not written"
    );
    let headline = headline.to_owned();
    assert_eq!(a.details_toggle(), Some("Show 1 file"));
    a.toggle_details();
    settle(&mut h, 6);
    let first = h.get_by_label(&headline).rect();
    let row = h
        .query_all_by_label_contains("textures\\plants\\fern.dds")
        .find(|n| {
            n.accesskit_node().value().or_else(|| n.accesskit_node().label()).as_deref()
                == Some(
                    "textures\\plants\\fern.dds: skipped, the archive holds another file with this name",
                )
        })
        .expect("the Not written row is not drawn whole")
        .rect();
    h.get_by_label(&format!("{} (1)", wiki("Not written")));
    h.get_by_label("Result: done with problems");
    h.get_by_label(wiki("Open folder"));
    let details = h
        .ctx
        .memory(|m| {
            m.areas()
                .visible_layer_ids()
                .into_iter()
                .filter(|l| l.order == egui::Order::Foreground)
                .find_map(|l| m.area_rect(l.id))
        })
        .expect("the details overlay is not drawn");
    let extract = rect_starting(&h, Role::Button, "Extract ");
    // `crop` adds 16 px on every side: from the Extract row to the bottom of the details, and the page's width.
    let right = first.right().max(row.right()).max(details.right());
    shot(
        &mut h,
        Rect::from_min_max(
            Pos2::new(first.left().min(extract.left()), extract.top() + 16.0),
            Pos2::new(right, details.bottom() - 16.0),
        ),
    )
}

/// GUI-Main-Window: the Archives view's Create tab (Note IL4) in its three sections (Note IN15) with Options open, a
/// folder chosen, two leave-out patterns, one still-pack pattern and one picked file. The draft is set, not picked, so
/// its paths read the same on every machine, and the survey is set through `set_survey`; no run starts. Task 8's
/// must-keep (M2): sound, scripts and interface files never compressed is the Compression line under Options here, and
/// the Created summary's `not compressed` count in `archives_created`.
fn archives_create(_dir: &Path) -> Frame {
    use sdc_gui::model::archives::ArchivesModel;
    let mut h = create_tab(true, false);
    let a = &mut h.state_mut().archives;
    // Asserted before the render, so a wording drift fails here and not in a screenshot nobody reads.
    let rows = |a: &ArchivesModel, k| {
        a.rule_rows(k)
            .iter()
            .map(|r| r.text.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows(a, vfs::archive::RuleKind::Exclude),
        ["*.psd - 3 files", "source\\** - 12 files"]
    );
    assert_eq!(
        rows(a, vfs::archive::RuleKind::Except),
        ["source\\keep.txt - 1 file packed anyway"]
    );
    settle(&mut h, 6);
    for label in [
        "*.psd - 3 files",
        "source\\** - 12 files",
        "source\\keep.txt - 1 file packed anyway",
        "186 files can be packed, in textures, meshes, scripts and 2 more · 1 file directly in the folder is not packed",
        "14 files left out by your patterns · 1 left out by hand",
    ] {
        h.get_by_label(label);
    }
    h.get_by_role_and_label(Role::TextInput, wiki("Name"));
    h.get_by_label(wiki("Create archives"));
    h.get_by_role_and_label(Role::Button, wiki("Options"));
    h.get_by_label(wiki("Split archives at"));
    h.get_by_label(wiki("Leave out a file…"));
    h.get_by_label(wiki("Will write"));
    // The Choose… buttons are named for what they choose, so the painted caption is what meets the wiki's.
    let painted = painted_texts(&h);
    assert_eq!(
        painted.iter().filter(|t| *t == wiki("Choose…")).count(),
        2,
        "the folder and destination rows do not paint {}",
        wiki("Choose…")
    );
    for label in ["Mod folder", "Output", "Left out this run"] {
        h.get_by_label(label);
    }
    assert!(h.query_by_label_contains("split at").is_none());
    // The Compression line names every folder kind that stays uncompressed.
    let stored = h
        .query_by_label_contains("never compressed")
        .expect("the Compression line is not drawn");
    let line = stored
        .accesskit_node()
        .value()
        .or_else(|| stored.accesskit_node().label())
        .unwrap_or_default()
        .to_lowercase();
    for kind in ["sound", "music", "scripts", "interface"] {
        assert!(line.contains(kind), "the line does not name {kind}: {line}");
    }
    // `crop` adds 16 px around the rect.
    let tabs = rect_of(&h, "Browse and extract tab");
    let choose = rect_of(&h, "Choose the folder to pack");
    let last = rect_of(&h, "textures\\architecture\\stone\\wall_test.dds");
    // The wide layout's second column, which the crop must hold.
    let will = rect_of(&h, sdc_gui::ui::archives::WILL_WRITE);
    let base = rect_of(&h, "StoneWork.bsa in D:\\Mods\\StoneWork packed");
    let more = rect_of(&h, "If it grows past the limit, more archives follow: StoneWork - Textures.bsa for textures, then numbered archives (StoneWork1.bsa, StoneWork1 - Textures.bsa and on). Create asks for a plugin for each numbered set, StoneWork1.esp and on; one that Tessalith did not write is kept, with a warning.");
    let crop = Rect::from_min_max(
        // 4 px above the tabs, below the page heading.
        Pos2::new(tabs.left(), tabs.top() + 12.0),
        Pos2::new(choose.right().max(more.right()), last.bottom()),
    );
    assert!(
        crop.contains_rect(will) && crop.contains_rect(base) && crop.contains_rect(more),
        "the crop {crop:?} misses the Will write column: {will:?} {base:?} {more:?}"
    );
    shot(&mut h, crop)
}

/// GUI-Main-Window: a Create's result (Notes IN7, IN18): the band with its green mark and headline above the form,
/// and in the wide layout's second column one card for each of the two archives, each with its own **Open**, then the
/// plugin written. Hand-set with `land_create` so its numbers read the same on every machine. Task 8's must-keeps
/// (M2): per-row Open on a created archive is the two buttons asserted below; the `not compressed` count in each
/// card shows that the stored files are counted apart.
fn archives_created(_dir: &Path) -> Frame {
    use sdc_gui::model::archives::Mark;
    use vfs::archive::{CreateReport, LeftOut};
    use vfs::pack::{ArchiveSummary, PackReport};
    let mut h = create_tab(false, true);
    let archive = |name: &str, bytes, files, lz4, stored| ArchiveSummary {
        file_name: name.into(),
        bytes,
        files,
        lz4,
        stored,
        archive_flags: 0x7,
        file_flags: 0x3,
    };
    let a = &mut h.state_mut().archives;
    a.land_create(
        stonework_options(true),
        Ok(CreateReport {
            pack: PackReport {
                archives: vec![
                    archive("StoneWork.bsa", 4_718_592, 66, 40, 26),
                    archive("StoneWork - Textures.bsa", 23_068_672, 120, 120, 0),
                ],
                plugins: vec!["StoneWork.esp".into()],
                packed_loose_bytes: 52_428_800,
                packed_archive_bytes: 27_787_264,
                ..PackReport::default()
            },
            replaced: Vec::new(),
            left_out: LeftOut {
                by_pattern: 14,
                picked: 0,
            },
        }),
    );
    a.dest_is_folder = true;
    let (mark, headline) = a.result_headline().expect("a result shows");
    assert_eq!(mark, Mark::Done, "nothing is left out of the result");
    assert_eq!(headline, CREATED_HEADLINE);
    settle(&mut h, 6);
    h.get_by_label("14 files left out by your patterns");
    assert!(
        h.query_by_label_contains("left out by hand").is_none(),
        "a picked file is left in the form after the run"
    );
    let open = wiki("Open");
    let buttons: Vec<Rect> = ["StoneWork.bsa", "StoneWork - Textures.bsa"]
        .iter()
        .map(|name| {
            h.get_by_role_and_label(Role::Button, &format!("{open} {name}"))
                .rect()
        })
        .collect();
    h.get_by_label("Result: done");
    h.get_by_label("Wrote StoneWork.esp");
    h.get_by_label_contains("(40 LZ4, 26 not compressed)");
    // The split cap the form shows is below the 26.5 MiB the archives add up to, which is why textures are apart.
    h.get_by_label_contains("split at 0.025 GiB");
    let tick = h
        .query_all_by_role(Role::CheckBox)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Also write StoneWork.esp"))
        })
        .expect("the loader tick is not drawn");
    assert_eq!(
        tick.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True),
        "the loader tick is off beside a written plugin"
    );
    let create = h
        .get_by_role_and_label(Role::Button, sdc_gui::ui::archives::CREATE_BUTTON)
        .rect();
    assert!(
        buttons.iter().all(|b| b.min.x > create.max.x),
        "the layout is not the wide one"
    );
    let tabs = rect_of(&h, "Browse and extract tab");
    let options = h.get_by_role_and_label(Role::Button, "Options").rect();
    let right = h.ctx.content_rect().right() - 16.0;
    shot(
        &mut h,
        Rect::from_min_max(
            Pos2::new(tabs.left(), tabs.top() + 12.0),
            Pos2::new(right, options.bottom()),
        ),
    )
}

/// The band's headline for the two archives `archives_created` lands.
const CREATED_HEADLINE: &str = "Created 2 archives in D:\\Mods\\StoneWork packed";

/// GUI-Main-Window: the Archives view with nothing open (Note IN14): the dashed drop target with **Open archive…**,
/// the line on what the page is for, and two recent archives, each a name with its folder beside it. The recent paths
/// are set by hand in the settings (they are not files on this machine), as `shown_archive_path` is for an open
/// archive. Step 1 of the wiki names Open archive… and the recent list.
fn archives_empty(_dir: &Path) -> Frame {
    let mut s = settings();
    s.archives.recent = vec![
        PathBuf::from("D:\\Mods\\StoneWork\\StoneWork.bsa"),
        PathBuf::from("D:\\Mods\\Cobble Streets\\Cobble Streets - Textures.bsa"),
    ];
    let mut m = AppModel::new(s, None, support::session());
    m.recent_archives.set_look(|_| Ok(()));
    let mut h = harness(m);
    settle(&mut h, 3);
    sdc_gui::ui::header::set_archives_view(&h.ctx, true);
    settle(&mut h, 6);
    let heading = h.get_by_label(sdc_gui::ui::archives::DROP_HEADING).rect();
    let open = h.get_by_label(wiki("Open archive…")).rect();
    let line = h.get_by_label(sdc_gui::ui::archives::EMPTY_LINE).rect();
    let recent = ["StoneWork.bsa", "Cobble Streets - Textures.bsa"]
        .map(|name| h.get_by_role_and_label(Role::Link, name).rect());
    h.get_by_label("D:\\Mods\\StoneWork");
    h.get_by_label("D:\\Mods\\Cobble Streets");
    let outline = recent
        .iter()
        .fold(heading.union(open).union(line), |r, n| r.union(*n))
        .expand(24.0);
    // The block's dashed outline is 24 px beyond its content; `crop` adds 16 px more.
    shot(&mut h, outline)
}

/// GUI-Main-Window: the replace question (Note IN19) over a Create: the panel above the form, which stays below it
/// dimmed and off. Two archives of the destination, one that Tessalith did not write and one it did, each with its
/// size, local date and time, its fate and who wrote it. Task 8's must-keep (M2): the size, date and writer are the
/// facts asserted on each row below.
fn archives_replace(_dir: &Path) -> Frame {
    use vfs::archive::{Fate, ForeignFile, ForeignWhy, Seen};
    let mut h = create_tab(false, false);
    let modified = at_local("2023-11-14 14:13");
    let dest = PathBuf::from("D:\\Mods\\StoneWork packed");
    let file = |name: &str, len, fate, why| ForeignFile {
        fate: Some(fate),
        name: name.into(),
        path: dest.join(name),
        seen: Some(Seen {
            len,
            modified: Some(modified),
        }),
        why,
        also_listed_by: Vec::new(),
    };
    let a = &mut h.state_mut().archives;
    a.show_question_for_tests(
        stonework_options(false),
        vec![
            file(
                "StoneWork.bsa",
                4_718_592,
                Fate::Replaced,
                ForeignWhy::NotOurs,
            ),
            file(
                "StoneWork - Textures.bsa",
                23_068_672,
                Fate::ReplacedOrRemoved,
                ForeignWhy::Recorded,
            ),
        ],
    );
    settle(&mut h, 6);
    h.get_by_label("D:\\Mods\\StoneWork packed already holds 2 archives");
    let replace = h
        .get_by_role_and_label(Role::Button, &wiki("Replace N archives").replace('N', "2"))
        .rect();
    let no = h
        .get_by_role_and_label(Role::Button, wiki("Don't replace"))
        .rect();
    for (name, size, writer) in [
        ("StoneWork.bsa", "4.5 MiB", "Tessalith did not write it"),
        ("StoneWork - Textures.bsa", "22.0 MiB", "Tessalith wrote it"),
    ] {
        let row = h
            .query_all_by_label_contains(name)
            .filter_map(|n| {
                let a = n.accesskit_node();
                a.value().or_else(|| a.label())
            })
            .find(|t| t.starts_with(name) && t.contains("will be replaced"))
            .unwrap_or_else(|| panic!("no question row for {name}"));
        for fact in [size, "2023-11-14 14:13", writer] {
            assert!(row.contains(fact), "{fact:?} is not in the row {row:?}");
        }
    }
    let tabs = rect_of(&h, "Browse and extract tab");
    let form = rect_of(&h, "Mod folder");
    shot(
        &mut h,
        Rect::from_min_max(
            Pos2::new(tabs.left(), tabs.top() + 12.0),
            Pos2::new(
                replace.right().max(no.right()).max(tabs.left() + 760.0),
                form.bottom() + 40.0,
            ),
        ),
    )
}

fn set_key(m: &AppModel, id: &str) -> String {
    m.sets
        .iter()
        .find(|s| s.key.ends_with(id))
        .unwrap_or_else(|| panic!("no set {id}"))
        .key
        .clone()
}

fn select_set(m: &mut AppModel, id: &str) {
    let k = set_key(m, id);
    m.select_set(&k);
}

/// The rightmost widget labelled `label` (the set editor's, not the Sets column's).
fn rightmost<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label(label)
        .max_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x))
        .unwrap_or_else(|| panic!("no widget labelled {label:?}"))
}

/// GUI-Set-Editor: the set editor of the stone wall.
fn set_editor(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |_| {});
    let r = reveal(&mut h, |h| {
        select_set(&mut h.state_mut().model, "architecture/stone/stonewall")
    });
    shot(&mut h, r)
}

/// GUI-Set-Editor: the Also export tab of a PBR set, opened as Review's "Recipe settings…" opens it (Note JI2).
fn also_export_tab(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |m| select_set(m, "architecture/stone/cobble"));
    let r = reveal(&mut h, |h| sdc_gui::ui::set_editor::show_also_tab(&h.ctx));
    let tab = rightmost(&h, "Also export").rect();
    shot(&mut h, r.union(tab))
}

/// GUI-Set-Editor: a set-editor slot row's right-click menu (the slot menus).
fn slot_menu(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |m| select_set(m, "architecture/stone/cobble"));
    let r = reveal(&mut h, |h| rightmost(h, "RMAOS").click_secondary());
    let b = rightmost(&h, "RMAOS").rect();
    shot(&mut h, r.union(b))
}

/// GUI-PGPatcher-JSON: the Material tab of a TruePBR set.
fn pgp_material(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |_| {});
    let r = reveal(&mut h, |h| {
        select_set(&mut h.state_mut().model, "architecture/stone/cobble")
    });
    shot(&mut h, r)
}

/// Texture-Packing: a roughness helper's panel.
fn helper_panel(dir: &Path) -> Frame {
    let mut h = opened_extra(
        dir,
        &[
            "props/crate.png",
            "props/crate_roughness.png",
            "props/crate_opacity.png",
        ],
        |_| {},
    );
    let r = reveal(&mut h, |h| {
        h.state_mut().model.select_item("props/crate_roughness.png")
    });
    shot(&mut h, r)
}

/// Cubemaps: a six-face cube's settings.
fn cube_panel(dir: &Path) -> Frame {
    let faces = ["px", "nx", "py", "ny", "pz", "nz"].map(|f| format!("sky/env_{f}.png"));
    let extra: Vec<&str> = faces.iter().map(|s| s.as_str()).collect();
    let mut h = opened_extra(dir, &extra, |m| {
        for f in &faces {
            m.decide(f, Answer::Subtype(engine::config::Subtype::Cubemap));
            assert!(m.wait_idle(Duration::from_secs(60)));
        }
        // A full chain, so no CUBE-NO-MIPS problem forces Mipmaps open beside the Cubemap group.
        m.set_field("sky/env_px.png", "mips.levels", serde_json::json!("full"));
        assert!(m.wait_idle(Duration::from_secs(60)));
        panel_groups::set_open(&mut m.settings, PanelGroup::Cubemap, true);
    });
    let r = reveal(&mut h, |h| {
        h.state_mut().model.select_item("sky/env_px.png")
    });
    shot(&mut h, r)
}

/// Previews: the 2D preview of the stone wall after Encode now.
fn preview_encoded(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |m| m.select_item("architecture/stone/stonewall.png"));
    let r = reveal(&mut h, |h| {
        let m = &mut h.state_mut().model;
        m.expand("architecture/stone/stonewall.png");
        m.encode_now();
    });
    settle(&mut h, 10);
    // The Preview button was there before, so `reveal` doesn't count it.
    let r = r.union(rect_of(&h, "Preview"));
    shot(&mut h, r)
}

/// Previews: a normal map expanded, not yet encoded.
fn preview_normal(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |m| m.select_item("architecture/stone/stonewall_n.png"));
    let r = reveal(&mut h, |h| {
        h.state_mut()
            .model
            .expand("architecture/stone/stonewall_n.png")
    });
    let r = r.union(rect_of(&h, "Preview"));
    shot(&mut h, r)
}

fn nif_row(copy_id: i64, path: &str) -> modscan::store::NifRow {
    modscan::store::NifRow {
        copy_id,
        path: path.into(),
        wins: true,
        overridden_by: None,
        n_copies: 1,
        derived: false,
        le_mesh: false,
        problem: None,
        patched_in_game: false,
    }
}

/// The demo project in the Meshes view, with a made-up scan: five meshes from three mods.
fn meshes(dir: &Path, f: impl FnOnce(&mut sdc_gui::model::meshes::MeshesModel)) -> H {
    use modscan::store::{ModRow, NifRow};
    let mut h = opened_with(dir, |_| {});
    {
        let m = &mut h.state_mut().meshes;
        let r#mod = |id, name: &str, derived| ModRow {
            id,
            name: name.into(),
            kind: 1,
            priority: id as i32,
            derived,
            nifs: 2,
        };
        m.mods = vec![
            r#mod(1, "StoneWork", false),
            r#mod(2, "Banners of the Hold", false),
            r#mod(3, "PGPatcher output", true),
        ];
        m.winners = Arc::new(vec![
            (
                nif_row(1, "meshes/architecture/stone/wall01.nif"),
                "StoneWork".into(),
            ),
            (
                NifRow {
                    n_copies: 2,
                    ..nif_row(2, "meshes/architecture/stone/wall02.nif")
                },
                "StoneWork".into(),
            ),
            (
                NifRow {
                    derived: true,
                    patched_in_game: true,
                    ..nif_row(3, "meshes/architecture/stone/cobblefloor.nif")
                },
                "PGPatcher output".into(),
            ),
            (
                nif_row(4, "meshes/clutter/banner01.nif"),
                "Banners of the Hold".into(),
            ),
            (
                NifRow {
                    le_mesh: true,
                    ..nif_row(5, "meshes/clutter/banner02.nif")
                },
                "Banners of the Hold".into(),
            ),
        ]);
        f(m);
    }
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    settle(&mut h, 6);
    h
}

/// Mod-Scanning: the Meshes view with its mesh list.
fn meshes_view(dir: &Path) -> Frame {
    let mut h = meshes(dir, |_| {});
    Frame {
        img: h.render().expect("render"),
        crop: None,
    }
}

/// Mod-Scanning: the MO2… popup.
fn mo2_popup(dir: &Path) -> Frame {
    let mut h = opened_with(dir, |_| {});
    let r = reveal(&mut h, |h| node(h, "MO2…").click());
    let b = node(&h, "MO2…").rect();
    shot(&mut h, r.union(b))
}

/// A set's Material tab after giving it `shader`.
fn material_tab(dir: &Path, set: &'static str, shader: engine::shader::Shader) -> Frame {
    let mut h = opened_with(dir, |m| {
        m.set_shader(set, Some(shader.into()));
        assert!(m.wait_idle(Duration::from_secs(60)));
    });
    let r = reveal(&mut h, |h| select_set(&mut h.state_mut().model, set));
    shot(&mut h, r)
}

/// Skin: the Advanced skin card.
fn skin_card(dir: &Path) -> Frame {
    material_tab(dir, "actors/body", engine::shader::Shader::AdvancedSkin)
}

/// PBR-Landscape: the PBR Landscape card.
fn landscape_card(dir: &Path) -> Frame {
    material_tab(dir, "pbr/metal", engine::shader::Shader::PbrLandscape)
}

/// The annotated main window of GUI-Guide.md. The numbers match its key ("Main window").
fn main_window(dir: &Path) -> Frame {
    let root = demo(dir);
    let settings = GuiSettings {
        // Shown in the header; nothing is exported, so the folder is never created.
        export_folder: Some("D:\\Mods\\StoneWork\\sdc-out".into()),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, support::session());
    m.open_folder(root);
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not finish"
    );
    m.set_shader(
        "architecture/stone/cobble",
        Some(engine::shader::Shader::Pbr.into()),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    // Note FB1: the header names the export folder once one is chosen for the project.
    m.set_export_folder("D:\\Mods\\StoneWork\\sdc-out".into());
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.select_item("architecture/stone/stonewall.png");
    m.toggle_tab(BottomTab::Problems);
    let mut h = harness(m);
    settle(&mut h, 10);

    // Each marker sits just outside the top-left corner of its widget so it hides as little as possible.
    let tl = |r: Rect| r.left_top() + egui::vec2(-3.0, -3.0);
    let tile = h
        .query_all_by_role(Role::Image)
        .map(|n| n.rect())
        .min_by(|a, b| (a.min.y, a.min.x).partial_cmp(&(b.min.y, b.min.x)).unwrap())
        .expect("a thumbnail");
    let marks: Vec<(u32, Pos2)> = vec![
        (1, tl(rect_of(&h, "Open"))),
        (2, tl(rect_of(&h, "MO2…"))),
        (3, tl(rect_of(&h, "Textures view"))),
        (4, tl(rect_starting(&h, Role::Button, "Export to"))),
        (5, tl(rect_of(&h, "Save"))),
        // Review is the default even when every file is ready (Note JY2).
        (6, tl(rect_starting(&h, Role::Button, "Review "))),
        (7, tl(rect_starting(&h, Role::Button, "Undecided"))),
        (8, tl(tile)),
        (9, tl(rect_starting(&h, Role::Button, "Not ready"))),
        // The first slot chip of the first set card (a "D" button; the Textures column has none).
        (10, tl(rect_of(&h, "D")) + egui::vec2(-4.0, 0.0)),
        // The panel's first row: the groups under it carry no "Type" header any more.
        (11, tl(rect_of(&h, "Texture type"))),
        (12, tl(rect_of(&h, "Settings…"))),
        (13, tl(rect_starting(&h, Role::Button, "Problems"))),
    ];
    let mut img = h.render().expect("render");
    for (n, p) in marks {
        marker(&mut img, p, n);
    }
    Frame { img, crop: None }
}
