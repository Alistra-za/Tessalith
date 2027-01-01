//! Cubemap GUI debts: the sub-type dropdown offers Cubemap, the size estimate counts six faces, a six-face set is named so.
use crate::support;
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use engine::config::{Subtype, Target};
use sdc_gui::model::{Answer, AppModel};
use sdc_gui::settings::GuiSettings;
use sdc_gui::ui::settings_panel::{offered_groups, OTHER_HEADING};
use std::time::Duration;

fn open(dir: &std::path::Path) -> AppModel {
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, support::session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(dir.join("textures"));
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not finish"
    );
    support::choose_export(&mut m, dir.join("export"));
    m
}

/// Bytes of a full BC7 chain of an `n` x `n` image: 16 bytes per 4x4 block, blocks rounded up.
fn bc7_chain_bytes(mut n: u32) -> u64 {
    let mut sum = 0;
    loop {
        let b = u64::from(n.div_ceil(4));
        sum += b * b * 16;
        if n == 1 {
            return sum;
        }
        n /= 2;
    }
}

#[test]
fn cubemap_is_offered_in_the_subtype_dropdown() {
    let groups = offered_groups(Target::Cs, false);
    let other = groups.iter().find(|(h, _)| *h == OTHER_HEADING).unwrap();
    assert!(other.1.contains(&Subtype::Cubemap), "{other:?}");
}

#[test]
fn cube_size_estimate_counts_six_faces() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/a");
    std::fs::create_dir_all(&r).unwrap();
    image::RgbImage::from_fn(384, 64, |x, _| image::Rgb([(x % 256) as u8, 9, 9]))
        .save(r.join("chrome.png"))
        .unwrap();
    let mut m = open(d.path());
    m.decide("a/chrome.png", Answer::Subtype(Subtype::Cubemap));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_field(
        "a/chrome.png",
        "cubemap.layout",
        serde_json::json!("hstrip"),
    );
    m.set_field("a/chrome.png", "format", serde_json::json!("bc7"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let e = loop {
        if let Some(e) = m.size_of("a/chrome.png") {
            break e;
        }
        assert!(m.wait_idle(Duration::from_secs(60)));
    };
    assert_eq!(e.chain_bytes, 6 * bc7_chain_bytes(64));
}

#[test]
fn six_face_item_says_six_faces() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/sky");
    std::fs::create_dir_all(&r).unwrap();
    for f in ["px", "nx", "py", "ny", "pz", "nz"] {
        image::RgbImage::from_pixel(16, 16, image::Rgb([5, 6, 7]))
            .save(r.join(format!("env_{f}.png")))
            .unwrap();
    }
    let mut m = open(d.path());
    for f in ["px", "nx", "py", "ny", "pz", "nz"] {
        m.decide(
            &format!("sky/env_{f}.png"),
            Answer::Subtype(Subtype::Cubemap),
        );
        assert!(m.wait_idle(Duration::from_secs(60)));
    }
    let names: Vec<_> = m.items.iter().map(|i| i.name.clone()).collect();
    assert_eq!(
        names.iter().filter(|n| n.ends_with("(6 faces)")).count(),
        1,
        "{names:?}"
    );
}

// ---- the cubemap settings section (Task 3) ----

const CUBE: &str = "a/chrome.png";
const FLAT: &str = "a/flat.png";

/// A cube (a 6:1 strip decided as Cubemap) and a plain 2D texture, planned, with the panel drawn over `selected`.
fn section(d: &std::path::Path, selected: &str) -> Harness<'static, AppModel> {
    let mut m = cube_model(d, selected);
    support::open_texture_groups(&mut m); // groups default to closed; this test reads rows inside them
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1600.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    h
}

fn cube_model(d: &std::path::Path, selected: &str) -> AppModel {
    let r = d.join("textures/a");
    std::fs::create_dir_all(&r).unwrap();
    image::RgbImage::from_fn(384, 64, |x, _| image::Rgb([(x % 256) as u8, 9, 9]))
        .save(r.join("chrome.png"))
        .unwrap();
    image::RgbImage::from_fn(64, 64, |x, y| image::Rgb([x as u8, y as u8, 90]))
        .save(r.join("flat.png"))
        .unwrap();
    let mut m = open(d);
    m.decide(CUBE, Answer::Subtype(Subtype::Cubemap));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.select_item(selected);
    m
}

fn file_value(h: &Harness<'static, AppModel>, field: &str) -> Option<serde_json::Value> {
    h.state().project.as_ref().unwrap().file_value(CUBE, field)
}

fn settle(h: &mut Harness<'static, AppModel>) {
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
}

fn headers(h: &Harness<'static, AppModel>) -> usize {
    // Only a group header's name has the ", " after the title.
    h.query_all_by_label_contains("Cubemap, ").count()
}

#[test]
fn cube_section_shows_only_for_cubes() {
    let d = tempfile::tempdir().unwrap();
    let mut h = section(d.path(), FLAT);
    assert_eq!(headers(&h), 0, "a 2D item has no cube section");
    h.state_mut().select_item(CUBE);
    h.run();
    assert_eq!(headers(&h), 1, "a cube has one");
}

#[test]
fn mixed_selection_hides_the_cube_section() {
    let d = tempfile::tempdir().unwrap();
    let mut h = section(d.path(), CUBE);
    assert_eq!(headers(&h), 1);
    h.state_mut().click_item(FLAT, true, false);
    h.run();
    assert!(h.state().in_bulk(), "two textures are selected");
    assert_eq!(headers(&h), 0, "a mixed selection has no cube section");
    // A bulk edit reaches only the bulk panel's fields.
    let keys = vec![CUBE.to_string(), FLAT.to_string()];
    h.state_mut().apply_bulk_edit(
        &keys,
        "encoder.effort",
        sdc_gui::model::bulk::BulkOp::Set(serde_json::json!("fast")),
    );
    settle(&mut h);
    let text = h.state().project.as_ref().unwrap().text();
    assert!(text.contains("encoder.effort"), "the bulk edit ran: {text}");
    assert!(!text.contains("cubemap."), "{text}");
}

/// `CUBE`'s cube section drawn alone, as the texture panel calls it: its `Ctx` and its cached views, built here each
/// frame (the panel builds the views once per input change).
fn cube_section_alone(
    ui: &mut eframe::egui::Ui,
    m: &AppModel,
    open: bool,
    instant: bool,
) -> (sdc_gui::ui::cube_section::Edits, bool, bool) {
    use sdc_gui::ui::settings_panel::{Ctx, Surface};
    let job = m.item(CUBE).and_then(|i| i.job.as_ref()).expect("a job");
    let views = sdc_gui::model::panel_groups::panel_views(m.target, job);
    let (groups, forced, problems) = Default::default();
    let cx = Ctx {
        key: CUBE,
        epoch: m.folder_epoch,
        job,
        target: m.target.into(),
        busy: m.edit_busy(),
        compact: false,
        alpha_asked: false,
        edit_off: m.fix_off(),
        warnings: &[],
        surface: Surface::Centre,
        groups: &groups,
        forced: &forced,
        problem_groups: &problems,
        summaries: &[],
        reveal: None,
        facts: None,
        analysis: None,
        retype: sdc_gui::model::format_rule::Retype::No,
        mips: None,
        floor_stop: None,
        ack_off: None,
    };
    let head = sdc_gui::ui::group::GroupHead {
        title: "Cubemap",
        summary: "",
        summary_hover: None,
        changed: false,
        problem: None,
    };
    sdc_gui::ui::cube_section::cube_section(ui, m, &cx, &views, &head, open, instant)
}

/// The section's own guard, drawn with no bulk panel in front of it: the active item is a cube but the selection is
/// not all cubes, so nothing shows and nothing is written. Fails when `all_cubes` is removed.
#[test]
fn the_section_guard_hides_a_mixed_selection() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cube_model(d.path(), CUBE);
    m.click_item(FLAT, true, false);
    assert!(m.in_bulk());
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(800.0, 800.0))
        .build_ui_state(
            |ui, m: &mut AppModel| {
                let (edits, toggled, taken) = cube_section_alone(ui, m, true, false);
                assert!(edits.is_empty() && !toggled && !taken);
            },
            m,
        );
    h.run();
    assert_eq!(headers(&h), 0, "cube + 2D selected: no section");
    h.state_mut().select_item(CUBE);
    h.run();
    assert_eq!(headers(&h), 1, "the cube alone: the section");
}

#[test]
fn the_layout_combo_offers_no_six_face_option() {
    let d = tempfile::tempdir().unwrap();
    let mut h = section(d.path(), CUBE);
    h.get_by_label("Cubemap layout").click();
    h.run();
    assert_eq!(h.query_all_by_label("Six face files").count(), 0);
    assert!(h.query_all_by_label("Horizontal cross").count() >= 1);
}

#[test]
fn yaw_edit_writes_the_dotted_key() {
    let d = tempfile::tempdir().unwrap();
    let mut h = section(d.path(), CUBE);
    assert_eq!(file_value(&h, "cubemap.yaw"), None);
    let yaw = h.get_by_label("Cubemap yaw");
    yaw.click();
    h.run();
    h.get_by_label("Cubemap yaw").type_text("90");
    h.key_press(eframe::egui::Key::Enter);
    h.run();
    settle(&mut h);
    assert_eq!(file_value(&h, "cubemap.yaw"), Some(serde_json::json!(90.0)));
    h.get_by_label("Reset Yaw");
    h.state_mut().undo();
    settle(&mut h);
    assert_eq!(file_value(&h, "cubemap.yaw"), None, "undo removes the key");
}

#[test]
fn out_of_range_yaw_shows_the_engine_message() {
    let d = tempfile::tempdir().unwrap();
    let mut h = section(d.path(), CUBE);
    h.state_mut()
        .set_field(CUBE, "cubemap.yaw", serde_json::json!(400.0));
    settle(&mut h);
    settle(&mut h);
    // The engine's text sits under the yaw row, in the section.
    let yaw_y = h.get_by_label("Cubemap yaw").rect().max.y;
    let under: Vec<_> = h
        .query_all_by_label_contains("cubemap.yaw 400 outside")
        // The panel's general warning list repeats it far below; the row's own copy is right under the row.
        .filter(|n| (yaw_y..yaw_y + 40.0).contains(&n.rect().min.y))
        .collect();
    assert_eq!(under.len(), 1, "one message under the row");
    // The GUI neither clamps nor rewrites the file value.
    assert_eq!(
        file_value(&h, "cubemap.yaw"),
        Some(serde_json::json!(400.0))
    );
}

// ---- the not-a-cube-source decision (Task 4) ----

const UNCLEAR: &str = "a/room_e.png";

/// A square `_e.png` (no cube source: not six faces, a cross or a strip) next to a 2D diffuse, planned.
fn unclear_model(d: &std::path::Path) -> AppModel {
    let r = d.join("textures/a");
    std::fs::create_dir_all(&r).unwrap();
    image::RgbImage::from_fn(64, 64, |x, y| image::Rgb([x as u8, y as u8, 7]))
        .save(r.join("room_e.png"))
        .unwrap();
    image::RgbImage::from_fn(64, 64, |x, y| image::Rgb([y as u8, x as u8, 90]))
        .save(r.join("flat.png"))
        .unwrap();
    let mut m = open(d);
    m.decide(UNCLEAR, Answer::Subtype(Subtype::Cubemap));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.select_item(UNCLEAR);
    m
}

#[test]
fn not_a_cube_source_offers_the_decision() {
    let d = tempfile::tempdir().unwrap();
    let m = unclear_model(d.path());
    let it = m.item(UNCLEAR).expect("item");
    assert_eq!(it.status, sdc_gui::model::items::ItemStatus::NeedsDecision);
    assert!(
        it.decisions
            .contains(&sdc_gui::model::items::Decision::NotACubeSource),
        "{:?}",
        it.decisions
    );
    assert_eq!(
        it.decisions,
        [sdc_gui::model::items::Decision::NotACubeSource]
    );
    let flat = &m.item("a/flat.png").unwrap().decisions;
    assert!(!flat.contains(&sdc_gui::model::items::Decision::NotACubeSource));
}

const NOT_A_CUBE: &str = "six faces, a cross or a strip";

/// Note GU2: a square image typed as a cube has no layout answer. The Undecided box, the Review row and the
/// Problems row say what a cube source is; there is no layout combo and no `Set layout` menu.
#[test]
fn a_square_cube_has_no_layout_combo() {
    use sdc_gui::ui::review::undecided_row;
    let d = tempfile::tempdir().unwrap();
    let mut m = unclear_model(d.path());
    let problems = sdc_gui::model::bottom::problems(&m);
    assert!(
        problems
            .iter()
            .any(|p| p.text.contains(NOT_A_CUBE) && p.text.starts_with("Undecided")),
        "{problems:#?}"
    );
    support::open_texture_groups(&mut m);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1600.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    // The settings panel's box shows the engine's own reason (with the size); the Problems row's shorter text has no
    // size, so this label can only come from the box of the selected square cube.
    let reason = "64x64 is not six faces, a cross or a strip. Change this file's type.";
    let box_text: Vec<_> = h.query_all_by_label_contains(reason).collect();
    assert_eq!(box_text.len(), 1, "the texture panel's Undecided box");
    assert!(
        box_text[0].rect().min.x > 500.0,
        "the box is in the right-hand panel: {:?}",
        box_text[0].rect()
    );
    for gone in ["Cube layout", "Set layout ▾", "Pick a layout…"] {
        assert_eq!(h.query_all_by_label(gone).count(), 0, "{gone}");
    }
    assert_eq!(
        h.query_all_by_label_contains("could be several cube layouts")
            .count(),
        0
    );
    // The section's own Layout combo is disabled for the square cube (nothing to set), enabled for a 6:1 strip.
    for n in h.query_all_by_label("Cubemap layout") {
        assert!(
            n.accesskit_node().is_disabled(),
            "square cube: Layout combo is disabled"
        );
    }
    let d2 = tempfile::tempdir().unwrap();
    let strip = section(d2.path(), CUBE);
    assert!(
        !strip
            .get_by_label("Cubemap layout")
            .accesskit_node()
            .is_disabled(),
        "a strip's Layout combo is enabled"
    );
    // The Review row: the same sentence, and no menu.
    let d = tempfile::tempdir().unwrap();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(800.0, 300.0))
        .build_ui_state(
            |ui, m: &mut AppModel| {
                undecided_row(ui, m, UNCLEAR, None);
            },
            unclear_model(d.path()),
        );
    h.run();
    assert_eq!(h.query_all_by_label_contains(NOT_A_CUBE).count(), 1);
    assert_eq!(h.query_all_by_label("Set layout ▾").count(), 0);
    // The row's one answer is a different sub-type: the same Set type… picker as an unsuggested Subtype row.
    h.get_by_role_and_label(eframe::egui::accesskit::Role::Button, "Set type…");
}

/// Changing the sub-type is the one answer: it resolves only that file.
#[test]
fn changing_the_subtype_resolves_only_that_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = unclear_model(d.path());
    m.decide(UNCLEAR, Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let it = m.item(UNCLEAR).unwrap();
    assert!(
        !it.decisions
            .contains(&sdc_gui::model::items::Decision::NotACubeSource),
        "{:?}",
        it.decisions
    );
    assert_eq!(it.status, sdc_gui::model::items::ItemStatus::Ready);
    let p = m.project.as_ref().unwrap();
    assert_eq!(
        p.file_value(UNCLEAR, "subtype"),
        Some(serde_json::json!("diffuse"))
    );
    assert_eq!(p.file_value("a/flat.png", "subtype"), None);
}

// ---- the cross preview (Task 5) ----

/// The cube planned, expanded and drawn in the preview (no GPU, so the panes say so; the controls still draw).
fn preview(d: &std::path::Path, key: &str) -> Harness<'static, AppModel> {
    let mut m = cube_model(d, key);
    m.expand(key);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1600.0, 900.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    h
}

#[test]
fn cube_preview_draws_a_cross() {
    use sdc_gui::model::preview::EncodedState;
    let d = tempfile::tempdir().unwrap();
    let mut h = preview(d.path(), CUBE);
    h.state_mut().encode_now();
    settle(&mut h);
    let EncodedState::Done(out) = &h.state().preview.encoded else {
        panic!("not encoded")
    };
    // 64-px faces: six chains of 7 mips, one 4x3-face cross decoded per mip.
    assert_eq!((out.result.faces, out.result.levels.len()), (6, 42));
    assert_eq!(out.decoded.len(), 7);
    for i in 0..out.decoded.len() {
        let d = out.decoded_mip(i).unwrap();
        let face = 64usize >> i;
        assert_eq!(d.len(), 4 * face * 3 * face, "mip {i}");
    }
    // The toolbar: face labels on offer, heatmap and tile off for a cube, the mip counted per face.
    assert!(h.query_by_label("Face labels").is_some());
    for name in ["Heatmap", "Tile 3×3"] {
        assert!(
            h.get_by_label(name).accesskit_node().is_disabled(),
            "{name} is off for a cube"
        );
    }
    assert!(h.query_by_label_contains("64×64 per face").is_some());
}

#[test]
fn face_labels_toggle_is_a_named_button_and_cube_only() {
    let d = tempfile::tempdir().unwrap();
    let mut h = preview(d.path(), CUBE);
    assert!(h.state().view.face_labels, "on by default");
    h.get_by_label("Face labels").click();
    h.run();
    assert!(!h.state().view.face_labels);
    h.state_mut().expand(FLAT);
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
    assert!(
        h.query_by_label("Face labels").is_none(),
        "a 2D item has none"
    );
    assert!(!h.get_by_label("Tile 3×3").accesskit_node().is_disabled());
}

#[test]
fn broken_six_face_set_shows_the_error() {
    use sdc_gui::model::items::ItemStatus;
    use sdc_gui::model::preview::EncodedState;
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/a");
    std::fs::create_dir_all(&r).unwrap();
    for f in ["px", "nx", "py", "ny", "pz", "nz"] {
        let n = if f == "pz" { 32 } else { 16 };
        image::RgbImage::from_pixel(n, n, image::Rgb([5, 6, 7]))
            .save(r.join(format!("chrome_e_{f}.png")))
            .unwrap();
    }
    let mut m = open(d.path());
    let key = m
        .items
        .iter()
        .find(|i| matches!(i.status, ItemStatus::Error(_)))
        .expect("the broken set is an error item")
        .key
        .clone();
    m.expand(&key);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1600.0, 900.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    assert!(matches!(
        h.state().preview.encoded,
        EncodedState::NotEncoded
    ));
    // The encoded pane says why instead of "Not encoded": the engine's reason, no Encode button, no cross.
    assert!(h.query_by_label("Not encoded").is_none());
    assert!(h
        .query_by_label("Encode now")
        .is_none_or(|n| n.accesskit_node().is_disabled()));
    let xs: Vec<f32> = h
        .query_all_by_label_contains("faces differ in size")
        .map(|n| n.rect().min.x)
        .collect();
    let mid = h.get_by_label("Encoded").rect().min.x;
    assert!(
        xs.iter().any(|&x| x >= mid),
        "the reason is in the encoded pane: {xs:?} vs {mid}"
    );
    assert!(h.query_by_label("Face labels").is_none());
}

// ---- the source pane beside the cross (Task 5 fix round 1) ----

/// A six-file cube (face i a solid colour whose red is `30 + 40 i`), default format, planned and expanded.
fn six_face_model(d: &std::path::Path) -> (AppModel, String) {
    let r = d.join("textures/a");
    std::fs::create_dir_all(&r).unwrap();
    for (i, f) in ["px", "nx", "py", "ny", "pz", "nz"].iter().enumerate() {
        image::RgbImage::from_pixel(16, 16, image::Rgb([30 + 40 * i as u8, 20, 10]))
            .save(r.join(format!("chrome_e_{f}.png")))
            .unwrap();
    }
    let mut m = open(d);
    let key = m
        .items
        .iter()
        .find(|i| i.job.is_some())
        .expect("the six-face item")
        .key
        .clone();
    m.expand(&key);
    (m, key)
}

/// Final review C1: an edit on a six-file cube goes to all six face entries, so the faces still resolve alike.
#[test]
fn a_six_face_edit_writes_all_six_entries_in_one_step() {
    use sdc_gui::model::items::ItemStatus;
    let faces = ["px", "nx", "py", "ny", "pz", "nz"].map(|f| format!("a/chrome_e_{f}.png"));
    for (field, value) in [
        ("cubemap.yaw", serde_json::json!(90.0)),
        ("encoder.effort", serde_json::json!("fast")),
    ] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, key) = six_face_model(d.path());
        // Deciding the merged item decides all six faces (`decide` goes through `edit_subtype`).
        m.decide(&key, Answer::Subtype(Subtype::Cubemap));
        assert!(m.wait_idle(Duration::from_secs(60)));
        let it = m.item(&key).expect("the decided item keeps its key");
        assert_eq!(it.status, ItemStatus::Ready, "{:?}", it.decisions);
        let p = m.project.as_ref().unwrap();
        for f in &faces {
            assert_eq!(
                p.file_value(f, "subtype"),
                Some(serde_json::json!("cubemap")),
                "{f}"
            );
        }
        m.set_field(&key, field, value.clone());
        assert!(m.wait_idle(Duration::from_secs(60)));
        let it = m
            .item(&key)
            .unwrap_or_else(|| panic!("{field}: the item is gone"));
        assert_eq!(it.status, ItemStatus::Ready, "{field}: {:?}", it.status);
        let p = m.project.as_ref().unwrap();
        for f in &faces {
            assert_eq!(p.file_value(f, field), Some(value.clone()), "{field} {f}");
        }
        // The reset clears all six, as one more step.
        m.clear_field(&key, field);
        assert!(m.wait_idle(Duration::from_secs(60)));
        let p = m.project.as_ref().unwrap();
        assert!(
            faces.iter().all(|f| p.file_value(f, field).is_none()),
            "{field}: reset"
        );
        assert_eq!(m.item(&key).unwrap().status, ItemStatus::Ready);
        // Undo the reset, then undo the edit: one step each.
        m.undo();
        assert!(m.wait_idle(Duration::from_secs(60)));
        let p = m.project.as_ref().unwrap();
        assert!(
            faces.iter().all(|f| p.file_value(f, field).is_some()),
            "{field}: undo reset"
        );
        m.undo();
        assert!(m.wait_idle(Duration::from_secs(60)));
        let p = m.project.as_ref().unwrap();
        assert!(
            faces.iter().all(|f| p.file_value(f, field).is_none()),
            "{field}: undo"
        );
        assert_eq!(m.item(&key).unwrap().status, ItemStatus::Ready);
    }
}

/// DT31 on the multi-field paths: `set_format` (format and tag in one step) and a sub-type reset reach all six faces.
#[test]
fn a_six_face_format_and_subtype_reset_reach_all_six() {
    use engine::config::{ColorTag, Format};
    use sdc_gui::model::items::ItemStatus;
    let faces = ["px", "nx", "py", "ny", "pz", "nz"].map(|f| format!("a/chrome_e_{f}.png"));
    let d = tempfile::tempdir().unwrap();
    let (mut m, key) = six_face_model(d.path());
    m.decide(&key, Answer::Subtype(Subtype::Cubemap));
    assert!(m.wait_idle(Duration::from_secs(60)));
    // Cubemaps are UNORM (the engine's CFG-INVALID otherwise).
    m.set_format(&key, Format::Bc7, ColorTag::Unorm);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let it = m.item(&key).unwrap();
    assert_eq!(
        it.status,
        ItemStatus::Ready,
        "{:?}",
        it.job.as_ref().map(|j| &j.warnings)
    );
    let p = m.project.as_ref().unwrap();
    for f in &faces {
        assert_eq!(
            p.file_value(f, "format"),
            Some(serde_json::json!("bc7")),
            "{f}"
        );
        assert!(p.file_value(f, "color.tag").is_some(), "{f}");
    }
    m.clear_field(&key, "subtype");
    assert!(m.wait_idle(Duration::from_secs(60)));
    let p = m.project.as_ref().unwrap();
    assert!(faces.iter().all(|f| p.file_value(f, "subtype").is_none()));
}

fn source_red(m: &mut AppModel) -> f32 {
    use sdc_gui::model::preview::SourceState;
    // The debounce counts from the first tick that sees something scheduled.
    let t0 = std::time::Instant::now();
    m.tick(t0);
    m.tick(t0 + Duration::from_secs(5));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let SourceState::Ready(s) = &m.preview.source else {
        panic!("source not ready: {:?}", m.preview.source)
    };
    s.levels[0].px[0][0]
}

#[test]
fn the_source_face_selector_shows_the_processed_face_of_its_cell() {
    use sdc_gui::model::preview::EncodedState;
    use sdc_gui::ui::preview::{GpuStatus, PreviewUi};
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = six_face_model(d.path());
    let face0 = source_red(&mut m);
    m.encode_now();
    assert!(m.wait_idle(Duration::from_secs(60)));
    // The selector is a row of named buttons in the source pane (drawn once a renderer is there).
    let gpu = GpuStatus {
        renderer: true,
        source: true,
        encoded: Some(sdc_gui::render::UploadPath::CpuDecoded("")),
        ..GpuStatus::default()
    };
    let mut ui_state = PreviewUi::default();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1600.0, 900.0))
        .build_ui_state(
            move |ui, model: &mut AppModel| {
                sdc_gui::ui::preview::draw(ui, model, &mut ui_state, &gpu)
            },
            m,
        );
    h.run();
    h.get_by_label("Source face +Y north").click();
    h.run();
    assert_eq!(h.state().view.source_face, 2);
    let face2 = source_red(h.state_mut());
    assert!(
        face2 > face0 + 0.1,
        "face 2 is not face 0: {face2} vs {face0}"
    );
    // It is the image of that face's cell of the cross.
    let EncodedState::Done(out) = &h.state().preview.encoded else {
        panic!("not encoded")
    };
    let (col, row) = engine::cube::layout::HCROSS[2];
    let cell = out.decoded_mip(0).unwrap()[(row as usize * 16 + 8) * 64 + col as usize * 16 + 8][0];
    assert!((cell - face2).abs() < 0.03, "cell {cell} vs source {face2}");
}

#[test]
fn a_single_image_cube_shows_its_input_in_the_source_pane() {
    use sdc_gui::model::preview::SourceState;
    let d = tempfile::tempdir().unwrap();
    let mut m = cube_model(d.path(), CUBE);
    m.expand(CUBE);
    m.tick(std::time::Instant::now() + Duration::from_secs(5));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let SourceState::Ready(s) = &m.preview.source else {
        panic!("source not ready")
    };
    // The 384x64 strip as the file is, not a 64-px face.
    assert_eq!((s.levels[0].width, s.levels[0].height), (384, 64));
}

#[test]
fn the_tile_button_toggles_on_a_2d_item() {
    let d = tempfile::tempdir().unwrap();
    let mut h = preview(d.path(), FLAT);
    assert!(!h.state().view.tile);
    h.get_by_label("Tile 3×3").click();
    h.run();
    assert!(h.state().view.tile, "the first click turns tiling on");
    h.get_by_label("Tile 3×3").click();
    h.run();
    assert!(!h.state().view.tile, "the second click turns it off");
}

#[test]
fn a_cube_leaves_the_stored_tile_setting_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut h = preview(d.path(), CUBE);
    h.state_mut().view.tile = true;
    h.run();
    assert!(h.state().view.tile, "drawing a cube never writes tile");
}

// ---- the marker cube tool (Task 6) ----

mod marker {
    use super::*;
    use eframe::egui;
    use engine::cube::marker::{alpha_of, marker_bytes};
    use sdc_gui::model::marker::{make_marker, MarkerDraft, MarkerOutcome};
    use sdc_gui::model::picker::{PickerBackend, PickerKind, PickerSpec};
    use sdc_gui::model::Dialog;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    /// A Save dialog that answers `path` and records what it was asked. Never an OS dialog.
    struct Fake {
        path: Option<PathBuf>,
        asked: Mutex<Vec<PickerSpec>>,
    }

    impl PickerBackend for Fake {
        fn pick(&self, spec: &PickerSpec) -> Option<PathBuf> {
            self.asked.lock().unwrap().push(spec.clone());
            self.path.clone()
        }
    }

    fn fake(path: Option<PathBuf>) -> Arc<Fake> {
        Arc::new(Fake {
            path,
            asked: Mutex::default(),
        })
    }

    #[test]
    fn marker_matches_the_cli_bytes() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a_e.dds");
        let draft = MarkerDraft {
            rgb: [200, 100, 50],
            roughness: Some(0.5),
            ..Default::default()
        };
        assert_eq!(make_marker(&p, &draft), MarkerOutcome::Written);
        let want = marker_bytes([200, 100, 50], alpha_of(Some(0.5)).unwrap());
        assert_eq!(std::fs::read(&p).unwrap(), want);
        // Its own file is replaced.
        let again = MarkerDraft {
            rgb: [1, 2, 3],
            roughness: None,
            ..Default::default()
        };
        assert_eq!(make_marker(&p, &again), MarkerOutcome::Written);
        assert_eq!(std::fs::read(&p).unwrap(), marker_bytes([1, 2, 3], 255));
    }

    #[test]
    fn marker_keeps_a_foreign_file() {
        use engine::config::Format;
        use engine::dds::{header_bytes_with, DdsDesc, ResolvedHeader};
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a_e.dds");
        // A real DDS Tessalith did not write: a flat 1x1 texture, not a cube.
        let desc = DdsDesc {
            width: 1,
            height: 1,
            format: Format::Rgba8,
            srgb: false,
            header: ResolvedHeader::Legacy,
        };
        let mut foreign = header_bytes_with(&desc, 1, false).unwrap();
        foreign.extend_from_slice(&[9, 8, 7, 6]);
        std::fs::write(&p, &foreign).unwrap();
        let out = make_marker(&p, &MarkerDraft::default());
        assert!(
            matches!(out, MarkerOutcome::Kept(ref n) if n.path == p && n.disk_sha256.is_some()),
            "{out:?}"
        );
        assert_eq!(std::fs::read(&p).unwrap(), foreign, "left untouched");
    }

    #[test]
    fn marker_without_roughness_is_alpha_255() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a_e.dds");
        let draft = MarkerDraft {
            rgb: [10, 20, 30],
            roughness: None,
            ..Default::default()
        };
        assert_eq!(make_marker(&p, &draft), MarkerOutcome::Written);
        let b = std::fs::read(&p).unwrap();
        // The +X texel is the first after the 128-byte header, stored BGRA.
        assert_eq!(&b[128..132], &[30, 20, 10, 255]);
    }

    #[test]
    fn marker_with_a_bad_roughness_fails_and_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a_e.dds");
        let draft = MarkerDraft {
            rgb: [0; 3],
            roughness: Some(1.5),
            ..Default::default()
        };
        assert!(matches!(make_marker(&p, &draft), MarkerOutcome::Failed(_)));
        assert!(!p.exists());
    }

    fn dialog_harness(m: AppModel) -> Harness<'static, AppModel> {
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(900.0, 700.0))
            .build_ui_state(
                |ui, m: &mut AppModel| sdc_gui::ui::marker_dialog::draw(ui.ctx(), m),
                m,
            );
        // The modal's first frames size and fade it in; a click before they pass lands on the old layout.
        h.run_steps(6);
        h
    }

    fn wait_picker(m: &AppModel) {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while m.picker.busy() {
            assert!(std::time::Instant::now() < end, "the picker never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_dialog_controls_have_names() {
        let mut m = AppModel::placeholder(GuiSettings::default());
        m.open_marker_dialog();
        let mut h = dialog_harness(m);
        for name in ["Marker colour", "Set roughness", "Save…", "Cancel"] {
            assert!(h.query_by_label(name).is_some(), "{name}");
        }
        assert!(h.query_by_label("Roughness").is_none(), "off: no slider");
        assert!(h.query_by_label("F0 = (code/255)^1.6").is_some());
        h.get_by_label("Set roughness").click();
        h.run();
        assert_eq!(h.state().marker.roughness, Some(0.5));
        assert!(
            h.query_all_by_label_contains("Roughness").next().is_some(),
            "the slider"
        );
        h.get_by_label("Set roughness").click();
        h.run();
        assert_eq!(h.state().marker.roughness, None, "off again is alpha 255");
    }

    #[test]
    fn save_writes_the_picked_file_and_closes() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("out_e.dds");
        let mut m = AppModel::placeholder(GuiSettings::default());
        let f = fake(Some(target.clone()));
        m.picker.set_backend(f.clone());
        m.marker = MarkerDraft {
            rgb: [200, 100, 50],
            roughness: Some(0.5),
            ..Default::default()
        };
        m.open_marker_dialog();
        let mut h = dialog_harness(m);
        h.get_by_label("Save…").click();
        h.step();
        wait_picker(h.state());
        h.state_mut().poll();
        assert_eq!(
            std::fs::read(&target).unwrap(),
            marker_bytes([200, 100, 50], alpha_of(Some(0.5)).unwrap())
        );
        assert_eq!(h.state().dialog, None);
        let asked = f.asked.lock().unwrap();
        let PickerKind::Save { file_name, .. } = &asked[0].kind else {
            panic!("not a Save dialog")
        };
        assert_eq!(*file_name, "marker_e.dds");
    }

    #[test]
    fn a_kept_file_leaves_the_dialog_open_with_the_note() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("out_e.dds");
        std::fs::write(&target, b"not ours").unwrap();
        let mut m = AppModel::placeholder(GuiSettings::default());
        m.picker.set_backend(fake(Some(target.clone())));
        m.open_marker_dialog();
        assert!(m.pick_marker_file(&egui::Context::default()));
        wait_picker(&m);
        m.poll();
        assert_eq!(std::fs::read(&target).unwrap(), b"not ours");
        assert_eq!(m.dialog, Some(Dialog::MakeMarker), "pick another name");
        assert!(m.status_line.contains("out_e.dds"), "{}", m.status_line);
    }

    /// T6 M5 (DT34): a kept write's note shows inside the dialog, not only behind its backdrop.
    #[test]
    fn a_kept_note_shows_in_the_dialog() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("out_e.dds");
        std::fs::write(&target, b"not ours").unwrap();
        let mut m = AppModel::placeholder(GuiSettings::default());
        m.picker.set_backend(fake(Some(target.clone())));
        m.open_marker_dialog();
        let mut h = dialog_harness(m);
        h.get_by_label("Save…").click();
        h.step();
        wait_picker(h.state());
        h.state_mut().poll();
        h.run();
        let note = h.state().status_line.clone();
        assert!(note.contains("out_e.dds"), "{note}");
        assert_eq!(
            h.query_all_by_label(&note).count(),
            1,
            "the note in the dialog"
        );
        // Opening the dialog again starts without it.
        h.state_mut().dialog = None;
        h.state_mut().open_marker_dialog();
        h.run();
        assert_eq!(h.query_all_by_label(&note).count(), 0);
    }

    /// Final review M2 (DT33): a Save result that lands after the dialog was cancelled writes nothing, and closes
    /// no other dialog.
    #[test]
    fn a_save_after_cancel_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("out_e.dds");
        let mut m = AppModel::placeholder(GuiSettings::default());
        m.picker.set_backend(fake(Some(target.clone())));
        m.open_marker_dialog();
        let mut h = dialog_harness(m);
        h.get_by_label("Save…").click();
        h.step();
        wait_picker(h.state());
        h.get_by_label("Cancel").click();
        h.run();
        assert_eq!(h.state().dialog, None);
        // Another dialog opened meanwhile stays open.
        h.state_mut().dialog = Some(Dialog::Error("other".into()));
        h.state_mut().poll();
        assert!(!target.exists(), "nothing is written after a cancel");
        assert_eq!(h.state().dialog, Some(Dialog::Error("other".into())));
    }

    #[test]
    fn cancel_while_save_is_open_ignores_the_late_path() {
        let d = tempfile::tempdir().unwrap();
        let kept = d.path().join("old_e.dds");
        let target = d.path().join("late_e.dds");
        let m = kept_model(&kept, b"theirs");
        assert!(m.marker.kept.is_some() && m.marker_note.is_some());
        let (picker, _, answer) = crate::support::held_picker(Some(target.clone()));
        m.picker.set_backend(picker);
        let mut h = dialog_harness(m);
        h.get_by_label("Save…").click();
        h.step();
        assert!(h.state().picker.busy());
        h.get_by_label("Cancel").click();
        h.run();
        let m = h.state_mut();
        assert_eq!(m.dialog, None);
        assert!(m.picker.busy() && m.marker.kept.is_none());

        let draft = m.marker.clone();
        let note = m.marker_note.clone();
        let status = m.status_line.clone();
        let messages = m.messages.len();
        answer.send(()).unwrap();
        crate::support::wait_picker(m);
        assert!(!target.try_exists().unwrap());
        assert_eq!(std::fs::read(kept).unwrap(), b"theirs");
        assert_eq!(m.dialog, None);
        assert_eq!(m.marker, draft);
        assert_eq!(m.marker_note, note);
        assert_eq!(m.status_line, status);
        assert_eq!(m.messages.len(), messages);

        m.open_marker_dialog();
        assert_eq!(m.dialog, Some(Dialog::MakeMarker));
        assert!(m.marker_note.is_none() && m.marker.kept.is_none());
        assert!(!m.picker.busy());
    }

    #[test]
    fn reopening_the_marker_window_cannot_accept_a_cancelled_save() {
        let d = tempfile::tempdir().unwrap();
        let late = d.path().join("late_e.dds");
        let mut m = AppModel::placeholder(GuiSettings::default());
        let (picker, _, answer) = crate::support::held_picker(Some(late.clone()));
        m.picker.set_backend(picker);
        m.open_marker_dialog();
        let mut h = dialog_harness(m);
        h.get_by_label("Save…").click();
        h.step();
        assert!(h.state().picker.busy());
        h.get_by_label("Cancel").click();
        h.run();
        let m = h.state_mut();
        assert_eq!(m.dialog, None);
        m.open_marker_dialog();
        m.marker.rgb = [23, 47, 91];
        let draft = m.marker.clone();
        let status = m.status_line.clone();
        let messages = m.messages.len();
        answer.send(()).unwrap();
        crate::support::wait_picker(m);
        assert!(
            !late.try_exists().unwrap(),
            "the cancelled Save wrote its path"
        );
        assert_eq!(m.dialog, Some(Dialog::MakeMarker));
        assert_eq!(m.marker, draft);
        assert!(m.marker_note.is_none());
        assert_eq!(m.status_line, status);
        assert_eq!(m.messages.len(), messages);

        let fresh = d.path().join("new_e.dds");
        m.picker.set_backend(fake(Some(fresh.clone())));
        assert!(m.pick_marker_file(&egui::Context::default()));
        crate::support::wait_picker(m);
        assert_eq!(std::fs::read(fresh).unwrap(), marker_bytes(draft.rgb, 255));
        assert_eq!(m.dialog, None);
    }

    #[test]
    fn escape_and_cancel_close_without_asking_for_a_file() {
        for esc in [true, false] {
            let mut m = AppModel::placeholder(GuiSettings::default());
            let f = fake(None);
            m.picker.set_backend(f.clone());
            m.open_marker_dialog();
            let mut h = dialog_harness(m);
            if esc {
                h.key_press(egui::Key::Escape);
            } else {
                h.get_by_label("Cancel").click();
            }
            h.run();
            assert_eq!(h.state().dialog, None, "esc={esc}");
            assert!(f.asked.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn enter_asks_for_a_file_in_the_cubemaps_folder_and_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("textures/cubemaps")).unwrap();
        let mut m = open(d.path());
        let f = fake(None);
        m.picker.set_backend(f.clone());
        m.open_marker_dialog();
        let mut h = dialog_harness(m);
        h.key_press(egui::Key::Enter);
        h.step();
        wait_picker(h.state());
        let asked = f.asked.lock().unwrap();
        assert_eq!(asked.len(), 1, "Enter is Save…");
        let PickerKind::Save { dir, .. } = &asked[0].kind else {
            panic!("not a Save dialog")
        };
        assert_eq!(
            dir.as_deref(),
            Some(d.path().join("textures/cubemaps").as_path())
        );
        drop(asked);
        assert_eq!(
            h.state().dialog,
            Some(Dialog::MakeMarker),
            "a cancel leaves it open"
        );
        assert!(!d.path().join("textures/cubemaps/marker_e.dds").exists());
    }

    /// A model whose Save was kept: the target holds `theirs`, the dialog is open and shows the note.
    fn kept_model(target: &std::path::Path, theirs: &[u8]) -> AppModel {
        std::fs::write(target, theirs).unwrap();
        let mut m = AppModel::placeholder(GuiSettings::default());
        m.picker.set_backend(fake(Some(target.to_path_buf())));
        m.marker = MarkerDraft {
            rgb: [200, 100, 50],
            roughness: Some(0.5),
            ..Default::default()
        };
        m.open_marker_dialog();
        assert!(m.pick_marker_file(&egui::Context::default()));
        wait_picker(&m);
        m.poll();
        assert_eq!(m.dialog, Some(Dialog::MakeMarker));
        m
    }

    /// Catches a kept dialog with no way forward: the button is missing, or the click writes nothing.
    #[test]
    fn a_kept_marker_offers_overwrite() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("out_e.dds");
        let mut h = dialog_harness(kept_model(&target, b"not ours"));
        h.run();
        h.get_by_label("Overwrite out_e.dds").click();
        h.run();
        let want = marker_bytes([200, 100, 50], alpha_of(Some(0.5)).unwrap());
        assert_eq!(want.len(), 152);
        assert_eq!(std::fs::read(&target).unwrap(), want);
        assert_eq!(h.state().dialog, None);
    }

    /// Catches a compare-then-`Any`: the approval is the hash the dialog showed, so other bytes are kept.
    #[test]
    fn overwrite_marker_refuses_a_file_changed_since() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("out_e.dds");
        let mut m = kept_model(&target, b"not ours");
        std::fs::write(&target, b"edited after the note").unwrap();
        let e = m.overwrite_marker().unwrap_err();
        assert!(e.contains("changed since you chose"), "{e}");
        assert_eq!(std::fs::read(&target).unwrap(), b"edited after the note");
        assert_eq!(m.dialog, Some(Dialog::MakeMarker), "still open");
    }

    /// Catches an approval checked once and then dropped: the file changes between the check and the swap.
    #[test]
    fn a_file_replaced_during_the_overwrite_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("out_e.dds");
        let mut m = kept_model(&target, b"not ours");
        let q = target.clone();
        let _h = engine::publish::on_before_swap(&target, move || {
            std::fs::write(&q, b"replaced meanwhile").unwrap();
        });
        let e = m.overwrite_marker().unwrap_err();
        assert!(e.contains("changed during the export"), "{e}");
        assert_eq!(std::fs::read(&target).unwrap(), b"replaced meanwhile");
        assert_eq!(m.dialog, Some(Dialog::MakeMarker));
    }

    /// FS-C73: every close drops the kept file at once, and a later overwrite writes nothing.
    /// Catches a `kept` that survives Cancel, Escape, a Save that writes another file, or a close made elsewhere.
    #[test]
    fn every_close_drops_the_kept_file() {
        for how in ["cancel", "escape", "other file", "closed elsewhere"] {
            let d = tempfile::tempdir().unwrap();
            let a = d.path().join("a_e.dds");
            let mut m = kept_model(&a, b"not ours");
            let b = d.path().join("b_e.dds");
            if how == "other file" {
                m.picker.set_backend(fake(Some(b.clone())));
                assert!(m.pick_marker_file(&egui::Context::default()));
                wait_picker(&m);
                m.poll();
                assert!(b.exists());
            }
            let mut h = dialog_harness(m);
            match how {
                "cancel" => {
                    h.get_by_label("Cancel").click();
                    h.run();
                }
                "escape" => {
                    h.key_press(egui::Key::Escape);
                    h.run();
                }
                "closed elsewhere" => h.state_mut().dialog = None,
                _ => {}
            }
            assert_eq!(h.state().dialog, None, "{how}");
            let m = h.state_mut();
            if how != "closed elsewhere" {
                assert!(m.marker.kept.is_none(), "{how}: kept after close");
            }
            assert!(m.overwrite_marker().is_err(), "{how}");
            assert_eq!(std::fs::read(&a).unwrap(), b"not ours", "{how}");
        }
    }

    #[test]
    fn the_export_menu_offers_the_tool() {
        let d = tempfile::tempdir().unwrap();
        for (model, menu) in [
            (cube_model(d.path(), FLAT), "Tools"),
            (
                AppModel::new(GuiSettings::default(), None, support::session()),
                "More export options",
            ),
        ] {
            let mut h = Harness::builder()
                .with_context_setup(|ctx| {
                    sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
                })
                .with_size(egui::vec2(1400.0, 900.0))
                .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), model);
            h.run();
            h.get_by_label(menu).click();
            h.run();
            h.get_by_label("Make marker cube…").click();
            h.run();
            assert_eq!(h.state().dialog, Some(Dialog::MakeMarker));
            h.get_by_label("Marker colour");
            h.get_by_label("Save…");
        }
    }
}

/// A cube header drawn forced open (`instant`) opens in the frame it is told to; one not forced slides (TPC-T5-1).
fn cube_header_top_after_one_step(instant: bool) -> (f32, f32) {
    let d = tempfile::tempdir().unwrap();
    let m = cube_model(d.path(), CUBE);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 120.0)
        .with_max_steps(40)
        .build_ui_state(
            move |ui, s: &mut (AppModel, bool)| {
                cube_section_alone(ui, &s.0, s.1, instant);
                ui.label("below");
            },
            (m, false),
        );
    h.ctx.all_styles_mut(|s| s.animation_time = 1.0 / 12.0);
    sdc_gui::ui::motion::force_reduced(&h.ctx, false);
    h.run();
    h.state_mut().1 = true;
    h.step();
    let one = h.get_by_label("below").rect().top();
    h.run();
    (one, h.get_by_label("below").rect().top())
}

#[test]
fn a_forced_cube_header_opens_without_sliding() {
    let (one, settled) = cube_header_top_after_one_step(true);
    assert_eq!(
        one, settled,
        "the body is at its final height at the first step"
    );
    let (one, settled) = cube_header_top_after_one_step(false);
    assert!(
        one < settled,
        "premise: an unforced header slides ({one} vs {settled})"
    );
}

/// Note NS11: the cube section's rows have a `?` like the texture panel's (Note HI9), named "Help: {label}".
#[test]
fn the_cube_rows_have_help() {
    let d = tempfile::tempdir().unwrap();
    let h = section(d.path(), CUBE);
    // The Faces heading carries the help of the six face rotation and flip rows (a layout is set, so they show).
    for label in [
        "Layout",
        "Yaw",
        "Style",
        "Blur",
        "Face rotation",
        "Face flip",
    ] {
        h.get_by_label(&format!("Help: {label}"));
    }
}

/// F26: leaving the yaw box nobody typed in changes nothing, out of the engine's range or with many decimals.
#[test]
fn leaving_an_untouched_cube_number_writes_nothing() {
    for stored in [400.0, 12.3456789] {
        for secondary in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let mut h = section(d.path(), CUBE);
            h.state_mut()
                .set_field(CUBE, "cubemap.yaw", serde_json::json!(stored));
            settle(&mut h);
            settle(&mut h);
            h.get_by_label("Cubemap yaw").click();
            h.run();
            let flat = h.get_by_label("flat.png");
            if secondary {
                flat.click_secondary();
            } else {
                flat.click();
            }
            h.run();
            settle(&mut h);
            assert_eq!(
                file_value(&h, "cubemap.yaw"),
                Some(serde_json::json!(stored)),
                "secondary {secondary}"
            );
        }
    }
}

fn mirror_box<'a>(h: &'a Harness<'static, AppModel>) -> egui_kittest::Node<'a> {
    let role = eframe::egui::accesskit::Role::CheckBox;
    h.get_by_role_and_label(role, "Cubemap mirror east and west")
}

/// Note SI: unticking a box that `[subtypes.cubemap]` ticks writes `false`, again after a tick.
#[test]
fn an_inherited_mirror_can_be_unticked() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("textures")).unwrap();
    std::fs::write(
        d.path().join("textures/sdc.toml"),
        "[subtypes.cubemap]\ncubemap.mirror = true\n",
    )
    .unwrap();
    let mut h = section(d.path(), CUBE);
    let mirrored = |h: &Harness<'static, AppModel>| {
        let job = h.state().item(CUBE).and_then(|i| i.job.as_ref());
        job.expect("a job").profile.cubemap.mirror
    };
    assert!(mirrored(&h), "premise: inherited");
    assert_eq!(file_value(&h, "cubemap.mirror"), None, "premise");
    for want in [false, true, false] {
        mirror_box(&h).click();
        h.run();
        settle(&mut h);
        assert_eq!(mirrored(&h), want);
        assert_eq!(
            file_value(&h, "cubemap.mirror"),
            Some(serde_json::json!(want))
        );
    }
}

/// Note SI2: an untick keeps the own key, as `false`; the reset button removes it.
#[test]
fn unticking_an_own_mirror_writes_false() {
    let d = tempfile::tempdir().unwrap();
    let mut h = section(d.path(), CUBE);
    for want in [true, false].map(|v| Some(serde_json::json!(v))) {
        mirror_box(&h).click();
        h.run();
        settle(&mut h);
        assert_eq!(file_value(&h, "cubemap.mirror"), want);
    }
}

/// A cube whose `[subtypes.cubemap]` sets `line`.
fn inheriting(d: &std::path::Path, line: &str) -> Harness<'static, AppModel> {
    std::fs::create_dir_all(d.join("textures")).unwrap();
    let toml = format!("[subtypes.cubemap]\n{line}\n");
    std::fs::write(d.join("textures/sdc.toml"), toml).unwrap();
    section(d, CUBE)
}

/// Note SI2: a face put back to 0 over an inherited turn writes the array.
#[test]
fn an_inherited_face_turn_can_be_undone_in_the_section() {
    use eframe::egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    let mut h = inheriting(d.path(), "cubemap.face_rotate = [90, 0, 0, 0, 0, 0]");
    h.get_by_role_and_label(Role::ComboBox, "Cubemap +X rotation")
        .click();
    h.run();
    h.query_all_by_label("0\u{b0}").last().unwrap().click();
    h.run();
    settle(&mut h);
    assert_eq!(
        file_value(&h, "cubemap.face_rotate"),
        Some(serde_json::json!([0, 0, 0, 0, 0, 0]))
    );
    h.get_by_role_and_label(Role::Button, "Reset Face rotation");
}

/// Note SI2: no value of the clamp means off, so an inherited one is not offered to be unticked.
#[test]
fn an_inherited_highlight_clamp_cannot_be_unticked() {
    use eframe::egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    let h = inheriting(d.path(), "cubemap.highlight_clamp = 4.0");
    let tick = h.get_by_role_and_label(Role::CheckBox, "Cubemap highlight clamp");
    assert!(tick.accesskit_node().is_disabled());
}

fn pick_face(h: &mut Harness<'static, AppModel>, name: &str, option: &str) {
    use eframe::egui::accesskit::Role;
    h.get_by_role_and_label(Role::ComboBox, name).click();
    h.run();
    h.query_all_by_label(option).last().unwrap().click();
    h.run();
    settle(h);
}

/// Note SI2: two inherited turns, and two inherited flips, can both be put back.
#[test]
fn two_inherited_face_picks_can_both_be_put_back() {
    for (line, kind, option) in [
        (
            "cubemap.face_rotate = [90, 90, 0, 0, 0, 0]",
            "rotation",
            "0\u{b0}",
        ),
        (
            "cubemap.face_flip = [\"h\", \"h\", \"none\", \"none\", \"none\", \"none\"]",
            "flip",
            "No flip",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut h = inheriting(d.path(), line);
        pick_face(&mut h, &format!("Cubemap +X {kind}"), option);
        pick_face(&mut h, &format!("Cubemap -X {kind}"), option);
        let job = h
            .state()
            .item(CUBE)
            .and_then(|i| i.job.as_ref())
            .expect("a job");
        let c = &job.profile.cubemap;
        assert_eq!(c.face_rotate, [0; 6], "{line}");
        assert_eq!(c.face_flip, [engine::config::FaceFlip::None; 6], "{line}");
    }
}

/// Note SI2: an own value equal to the default, with nothing inherited, takes one click.
#[test]
fn an_own_default_is_clicked_over_at_once() {
    let d = tempfile::tempdir().unwrap();
    let mut h = section(d.path(), CUBE);
    h.state_mut()
        .set_field(CUBE, "cubemap.mirror", serde_json::json!(false));
    settle(&mut h);
    mirror_box(&h).click();
    h.run();
    settle(&mut h);
    assert_eq!(
        file_value(&h, "cubemap.mirror"),
        Some(serde_json::json!(true))
    );
}

/// Note SI2: `vcross_negz_rotate`, whose default is on, over an inherited off; and Undo of the click.
#[test]
fn an_inherited_negz_turn_follows_every_click() {
    use eframe::egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/a");
    std::fs::create_dir_all(&r).unwrap();
    image::RgbImage::from_fn(192, 256, |x, y| image::Rgb([x as u8, y as u8, 9]))
        .save(r.join("chrome.png"))
        .unwrap();
    std::fs::write(
        d.path().join("textures/sdc.toml"),
        "[subtypes.cubemap]\ncubemap.layout = \"vcross\"\ncubemap.vcross_negz_rotate = false\n",
    )
    .unwrap();
    let mut m = open(d.path());
    m.decide(CUBE, Answer::Subtype(Subtype::Cubemap));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.select_item(CUBE);
    support::open_texture_groups(&mut m);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1600.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    let turned = |h: &Harness<'static, AppModel>| {
        let job = h.state().item(CUBE).and_then(|i| i.job.as_ref());
        job.expect("a job").profile.cubemap.vcross_negz_rotate
    };
    for want in [true, false, true] {
        h.get_by_role_and_label(Role::CheckBox, "Cubemap turn -z upright")
            .click();
        h.run();
        settle(&mut h);
        assert_eq!(turned(&h), want);
        assert_eq!(
            file_value(&h, "cubemap.vcross_negz_rotate"),
            Some(serde_json::json!(want))
        );
    }
    h.state_mut().undo();
    settle(&mut h);
    assert!(!turned(&h), "one click, one step");
}

/// The value of `field` in the cube's entry, as `sdc.toml` holds it after a Save.
fn saved(m: &mut AppModel, d: &std::path::Path, field: &str) -> Option<serde_json::Value> {
    m.save().unwrap();
    saved_on_disk(d, field)
}

fn saved_on_disk(d: &std::path::Path, field: &str) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(d.join("textures/sdc.toml")).unwrap();
    let doc: toml::Value = toml::from_str(&text).unwrap();
    let mut v = doc.get("files")?.get(CUBE)?;
    for part in field.split('.') {
        v = v.get(part)?;
    }
    Some(serde_json::to_value(v).unwrap())
}

const ROT: &str = "cubemap.face_rotate";

/// A cube with a saved own turn of +X, and the array a pick of -X 90 asks for.
fn turned_cube(d: &std::path::Path) -> (AppModel, serde_json::Value, serde_json::Value) {
    let mut m = cube_model(d, CUBE);
    let own = serde_json::json!([90, 0, 0, 0, 0, 0]);
    m.set_field(CUBE, ROT, own.clone());
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(saved(&mut m, d, ROT), Some(own.clone()), "premise");
    (m, own, serde_json::json!([90, 90, 0, 0, 0, 0]))
}

/// Note SI2: a pick is in the document at the click, so opening another project and saving while the plan runs
/// keeps it.
#[test]
fn a_cube_pick_saved_while_the_plan_runs_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let (mut m, _, want) = turned_cube(d.path());
    m.set_cube_field(CUBE, ROT, want.clone());
    assert!(m.full_plan_pending(), "premise: the plan runs");
    m.request_open(other.path().to_owned());
    m.resolve_open_unsaved(other.path().to_owned(), true);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(saved_on_disk(d.path(), ROT), Some(want));
}

/// Note SI2: Undo of a later step leaves the pick, which is one step of its own.
#[test]
fn undoing_a_later_step_keeps_the_cube_pick() {
    for settle_first in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, own, want) = turned_cube(d.path());
        m.set_cube_field(CUBE, ROT, want.clone());
        assert!(m.full_plan_pending(), "premise: the plan runs");
        m.add_section("aaa");
        if settle_first {
            assert!(m.wait_idle(Duration::from_secs(60)));
        }
        m.undo();
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert!(m.sections().is_empty());
        assert_eq!(saved(&mut m, d.path(), ROT), Some(want.clone()));
        m.undo();
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!(saved(&mut m, d.path(), ROT), Some(own));
        m.redo();
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!(saved(&mut m, d.path(), ROT), Some(want));
    }
}

/// Note SI2: a setting the engine skips in the same entry does not stop the pick.
#[test]
fn a_cube_pick_lands_beside_a_skipped_setting() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, want) = turned_cube(d.path());
    let file = d.path().join("textures/sdc.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let key = "cubemap.face_rotate";
    assert!(text.contains(key), "premise: {text}");
    std::fs::write(&file, text.replace(key, &format!("formt = 1\n{key}"))).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_cube_field(CUBE, ROT, want.clone());
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(saved(&mut m, d.path(), ROT), Some(want));
}

/// Note SI2: two turns and two flips over inherited ones, each one saved step.
#[test]
fn each_face_pick_is_saved_and_undone_alone() {
    use serde_json::json;
    let off = [
        ("face_rotate", "rotation", "0\u{b0}", json!(90), json!(0)),
        ("face_flip", "flip", "No flip", json!("h"), json!("none")),
    ];
    for (field, kind, option, on, back) in off {
        let d = tempfile::tempdir().unwrap();
        let faces =
            |a: &serde_json::Value, b: &serde_json::Value| json!([a, b, back, back, back, back]);
        let line = format!("cubemap.{field} = {}", faces(&on, &on));
        let mut h = inheriting(d.path(), &line);
        let field = format!("cubemap.{field}");
        let now = |h: &mut Harness<'static, AppModel>| saved(h.state_mut(), d.path(), &field);
        assert_eq!(now(&mut h), None, "premise");
        pick_face(&mut h, &format!("Cubemap +X {kind}"), option);
        assert_eq!(now(&mut h), Some(faces(&back, &on)));
        pick_face(&mut h, &format!("Cubemap -X {kind}"), option);
        assert_eq!(now(&mut h), Some(faces(&back, &back)));
        for want in [Some(faces(&back, &on)), None] {
            h.state_mut().undo();
            settle(&mut h);
            assert_eq!(now(&mut h), want);
        }
        for want in [faces(&back, &on), faces(&back, &back)] {
            h.state_mut().redo();
            settle(&mut h);
            assert_eq!(now(&mut h), Some(want));
        }
    }
}

/// Note SI2: with no own value, a pick of what applies now writes nothing.
#[test]
fn a_pick_of_what_applies_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cube_model(d.path(), CUBE);
    m.set_cube_field(CUBE, "cubemap.mirror", serde_json::json!(false));
    m.set_cube_field(CUBE, ROT, serde_json::json!([0, 0, 0, 0, 0, 0]));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(saved(&mut m, d.path(), "cubemap.mirror"), None);
    assert_eq!(saved(&mut m, d.path(), ROT), None);
}

#[test]
fn escape_discards_a_typed_yaw() {
    let d = tempfile::tempdir().unwrap();
    let mut h = section(d.path(), CUBE);
    let steps = h.state().history.undo.len();
    h.get_by_label("Cubemap yaw").click();
    h.run();
    h.get_by_label("Cubemap yaw").type_text("90");
    h.run();
    h.key_press(eframe::egui::Key::Escape);
    h.run();
    settle(&mut h);
    assert_eq!(file_value(&h, "cubemap.yaw"), None);
    assert_eq!(h.state().history.undo.len(), steps);
}
