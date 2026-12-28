//! A cube job previewed through the worker: all six faces come back, decoded as one cross per mip.
use engine::api::{BatchRequest, CancelToken, Engine};
use engine::config::Target;
use engine::events::{Reporter, VecSink};
use engine::overrides::parse_set;
use engine::policy::AcceptSuggestions;
use sdc_gui::worker::{spawn_encode, WorkerMsg};
use std::sync::mpsc::channel;
use std::sync::Arc;

#[test]
fn a_cube_preview_decodes_a_cross_per_mip() {
    let out = cube_preview(4096);
    // Six faces, each a 16 -> 1 chain of 5 mips, face-major; one cross (4x3 faces) decoded per mip.
    assert_eq!(
        (out.result.faces, out.result.levels.len(), out.decoded.len()),
        (6, 30, 5)
    );
    assert_eq!(out.decoded_mip(0).unwrap().len(), 64 * 48);
    assert_eq!(out.decoded_mip(4).unwrap().len(), 4 * 3);
    // +X sits in cell (2, 1) of the cross, red; -X in cell (0, 1), grey.
    let at =
        |col: usize, row: usize| out.decoded_mip(0).unwrap()[(row * 16 + 8) * 64 + col * 16 + 8];
    assert!(at(2, 1)[0] > 0.9 && at(2, 1)[1] < 0.1, "+X is red");
    assert!(at(0, 1)[1] > 0.1, "-X is grey");
    assert_eq!(at(0, 0), [0.0; 4], "a corner cell is empty");
}

/// The cross obeys the 2D preview cap: under a cap of 32 a 16-px-face cube previews from the 8-px mip (a 32x24 cross).
#[test]
fn a_cube_preview_keeps_its_cross_within_the_cap() {
    let out = cube_preview(32);
    assert_eq!(out.result.source.first_level, 1);
    assert_eq!(out.decoded.len(), 4, "mips 8, 4, 2, 1");
    assert_eq!(
        out.decoded_mip(0).unwrap().len(),
        32 * 24,
        "the whole cross fits the cap"
    );
}

/// A one-level RGBA8 cube DDS whose header says `w` x `h` (the writer refuses a face that is not square, so the
/// header of a square one is patched; the six faces' data stay long enough for either shape).
fn cube_dds_file(
    dir: &std::path::Path,
    name: &str,
    (w, h): (u32, u32),
    header: engine::dds::ResolvedHeader,
) -> std::path::PathBuf {
    use engine::dds::{dds_bytes_cube, DdsDesc, Format};
    let side = w.max(h);
    let desc = DdsDesc {
        width: side,
        height: side,
        format: Format::Rgba8,
        srgb: false,
        header,
    };
    let faces: Vec<Vec<u8>> = (0..6u8)
        .map(|f| vec![40 * f; (side * side * 4) as usize])
        .collect();
    let mut bytes = dds_bytes_cube(&desc, &faces).unwrap();
    bytes[12..16].copy_from_slice(&h.to_le_bytes());
    bytes[16..20].copy_from_slice(&w.to_le_bytes());
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Note NW13: a cube DDS whose faces are not square is refused with a message (legacy and DX10 headers alike); a
/// square cube and an ordinary rectangular DDS still preview.
#[test]
fn a_cube_dds_that_is_not_square_is_refused() {
    use engine::dds::ResolvedHeader::{Dx10, Legacy};
    let d = tempfile::tempdir().unwrap();
    for header in [Legacy, Dx10] {
        for (w, h) in [(8, 4), (4, 8)] {
            let path = cube_dds_file(d.path(), &format!("c{w}x{h}.dds"), (w, h), header);
            let err = sdc_gui::model::preview::dds_preview(&path, 1024)
                .err()
                .unwrap_or_else(|| panic!("{w}x{h} previewed"));
            assert!(
                err.contains("square") && err.contains(&format!("{w}x{h}")),
                "{err}"
            );
        }
        let ok = cube_dds_file(d.path(), "c4x4.dds", (4, 4), header);
        assert!(sdc_gui::model::preview::dds_preview(&ok, 1024).is_ok());
    }
    let desc = engine::dds::DdsDesc {
        width: 8,
        height: 4,
        format: engine::dds::Format::Rgba8,
        srgb: false,
        header: Legacy,
    };
    let flat = engine::dds::dds_bytes(&desc, &[vec![90; 8 * 4 * 4]]).unwrap();
    let path = d.path().join("flat8x4.dds");
    std::fs::write(&path, flat).unwrap();
    assert!(sdc_gui::model::preview::dds_preview(&path, 1024).is_ok());
}
fn cube_preview(cap: u32) -> Arc<sdc_gui::model::preview::PreviewOut> {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    // 6:1 strip of 16-px faces: +X red, the rest grey.
    let strip = image::RgbImage::from_fn(96, 16, |x, _| {
        if x < 16 {
            image::Rgb([255, 0, 0])
        } else {
            image::Rgb([128, 128, 128])
        }
    });
    strip.save(dir.join("chrome_e.png")).unwrap();
    let mut r = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
    r.recursive = true;
    r.overrides = vec![parse_set("format=rgba8").unwrap()];
    r.accept = AcceptSuggestions::High;
    let rep = Reporter::new(Arc::new(VecSink::default()), "t");
    let plan = Engine::new()
        .unwrap()
        .plan(r, &rep, &CancelToken::default())
        .unwrap();
    let session = Arc::new(engine::session::Session::new().unwrap());
    let (tx, rx) = channel();
    spawn_encode(
        tx,
        session,
        plan.jobs[0].clone(),
        cap,
        CancelToken::default(),
        1,
        true,
    );
    let WorkerMsg::Encoded { result, .. } = rx.recv().unwrap() else {
        panic!("not an Encoded message")
    };
    result.expect("the preview must not fail")
}

/// A project that holds `a/sky_e.dds`, a cube kept as it is, with its picture open in a window with room for both
/// panes. `tile`: Tile 3×3 was left on by a texture before it.
fn kept_cube(
    d: &std::path::Path,
    tile: bool,
) -> egui_kittest::Harness<'static, sdc_gui::model::AppModel> {
    use sdc_gui::ui::preview::{draw, GpuStatus, PreviewUi};
    let root = d.join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    cube_dds_file(
        &root.join("a"),
        "sky_e.dds",
        (16, 16),
        engine::dds::ResolvedHeader::Legacy,
    );
    let mut m = crate::support::opened_as_the_app(root, d.join("export"));
    assert!(m.item("a/sky_e.dds").unwrap().kept_dds());
    m.view.tile = tile;
    m.expand("a/sky_e.dds");
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(m.preview.encoded.shown().unwrap().result.faces, 6);
    let gpu = GpuStatus {
        renderer: true,
        encoded: Some(sdc_gui::render::UploadPath::CpuDecoded("")),
        ..GpuStatus::default()
    };
    let mut state = PreviewUi::default();
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1600.0, 900.0))
        .build_ui_state(move |ui, m| draw(ui, m, &mut state, &gpu), m);
    h.run();
    h
}

/// Notes DT16, DT23: a cube DDS kept as it is draws a cross too, so it is a cube to every control of its picture.
#[test]
fn a_kept_cube_dds_is_a_cube_to_the_controls() {
    use egui_kittest::kittest::{NodeT as _, Queryable};
    let d = tempfile::tempdir().unwrap();
    let mut h = kept_cube(d.path(), true);
    let d2 = tempfile::tempdir().unwrap();
    let plain = kept_cube(d2.path(), false).state().view.zoom;
    assert_eq!(h.state().view.zoom, plain, "one cross fills the pane");
    assert!(h.state().view.tile, "the stored setting is left alone");
    for name in ["Heatmap", "Lens", "Tile 3×3"] {
        let n = h.get_by_label(name);
        assert!(n.accesskit_node().is_disabled(), "{name}");
    }
    h.get_by_label_contains("16×16 per face");
    // The names on the cross go with their button.
    let names = |h: &egui_kittest::Harness<'_, _>| {
        let r = h.ctx.content_rect();
        crate::support::painted_in(h, r).contains("+X east")
    };
    assert!(names(&h));
    h.get_by_label("Face labels").click();
    h.run();
    assert!(!h.state().view.face_labels && !names(&h));
}

/// The settings open beside a very low picture: Source and Encoded are 72 px wide side by side. All of the source's
/// face control lies in the Source pane, and still picks a face.
#[test]
fn the_face_selector_fits_a_narrow_low_pane() {
    use eframe::egui;
    use egui_kittest::kittest::Queryable;
    use sdc_gui::ui::preview::{draw, GpuStatus, PreviewUi};
    for ppp in [1.0, 1.5] {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("textures/a");
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["px", "nx", "py", "ny", "pz", "nz"] {
            image::RgbImage::from_pixel(16, 16, image::Rgb([5, 6, 7]))
                .save(dir.join(format!("chrome_e_{f}.png")))
                .unwrap();
        }
        let mut m =
            crate::support::opened_as_the_app(d.path().join("textures"), d.path().join("export"));
        let key = m
            .items
            .iter()
            .find(|i| i.job.is_some())
            .unwrap()
            .key
            .clone();
        m.expand(&key);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let gpu = GpuStatus {
            renderer: true,
            source: true,
            ..GpuStatus::default()
        };
        let mut state = PreviewUi::default();
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(420.0, 250.0))
            .with_pixels_per_point(ppp)
            .build_ui_state(move |ui, m| draw(ui, m, &mut state, &gpu), m);
        h.run();
        h.get_by_label("Preview settings").click();
        h.run();
        let (source, encoded) = (
            h.get_by_label("Source").rect(),
            h.get_by_label("Encoded").rect(),
        );
        let step = encoded.left() - source.left();
        assert!(
            step < 90.0 && encoded.top() == source.top(),
            "premise: narrow, side by side: {source:?} {encoded:?}"
        );
        // The pane: its title is 6 px in, and a 6 px gap parts the two. It is 72 px high at least.
        let pane = egui::Rect::from_min_size(
            egui::pos2(source.left() - 6.0, source.top() - 4.0),
            egui::vec2(step - 6.0, 72.0),
        );
        let faces: Vec<_> = (h.query_all_by_label_contains("Source face"))
            .map(|n| n.rect())
            .collect();
        assert!(!faces.is_empty());
        for r in &faces {
            assert!(
                pane.expand(0.5).contains_rect(*r) && !r.intersects(source.shrink(1.0)),
                "{ppp}: {r:?} in {pane:?}, clear of {source:?}"
            );
        }
        h.get_by_label("Source face").click();
        h.run();
        h.get_by_label("+Y north").click();
        h.run_steps(3);
        assert_eq!(h.state().view.source_face, 2);
    }
}

/// Note DT23: Tile 3×3 is off for a cube wherever it is offered. The key and the palette leave the setting as it is, so the
/// texture opened next isn't tiled.
#[test]
fn tile_does_nothing_on_a_cube_from_the_key_or_the_palette() {
    use eframe::egui::{Key, Modifiers};
    use egui_kittest::kittest::Queryable;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let dir = root.join("a");
    std::fs::create_dir_all(&dir).unwrap();
    cube_dds_file(
        &dir,
        "sky_e.dds",
        (16, 16),
        engine::dds::ResolvedHeader::Legacy,
    );
    image::RgbImage::from_pixel(16, 16, image::Rgb([5, 6, 7]))
        .save(dir.join("wall.png"))
        .unwrap();
    let wait = std::time::Duration::from_secs(60);
    let mut m = crate::support::opened_as_the_app(root, d.path().join("export"));
    m.expand("a/sky_e.dds");
    assert!(m.wait_idle(wait));
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1500.0, 900.0))
        .build_ui_state(sdc_gui::ui::draw, m);
    h.run();
    h.key_press(Key::L);
    h.run();
    assert!(!h.state().view.lens, "L on a cube");
    h.key_press(Key::T);
    h.run();
    assert!(!h.state().view.tile, "T on a cube");
    let palette = |h: &mut egui_kittest::Harness<'_, sdc_gui::model::AppModel>| {
        h.key_press_modifiers(Modifiers::COMMAND, Key::K);
        h.run();
        h.state_mut().nav.palette.as_mut().unwrap().query = "tile the picture".into();
        h.run();
        h.run();
        h.key_press(Key::Enter);
        h.run();
        h.run();
    };
    palette(&mut h);
    assert!(!h.state().view.tile, "the palette on a cube");
    h.get_by_label_contains("not for cubes");
    h.state_mut().nav.palette = None;
    h.state_mut().expand("a/wall.png");
    assert!(h.state_mut().wait_idle(wait));
    h.run();
    assert!(!h.state().view.tile);
    h.key_press(Key::T);
    h.run();
    assert!(h.state().view.tile, "T on a texture");
    palette(&mut h);
    assert!(!h.state().view.tile, "the palette on a texture");
}

/// B22: a kept DDS has no job to say it is a cube before it is read, so Tile 3×3 waits for the first result.
#[test]
fn tile_is_off_while_a_kept_cube_loads() {
    use eframe::egui::Key;
    use egui_kittest::kittest::{NodeT as _, Queryable};
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let dir = root.join("a");
    std::fs::create_dir_all(&dir).unwrap();
    cube_dds_file(
        &dir,
        "sky_e.dds",
        (16, 16),
        engine::dds::ResolvedHeader::Legacy,
    );
    let mut m = crate::support::opened_as_the_app(root, d.path().join("export"));
    // Nothing polls the model here, so the read never lands.
    m.expand("a/sky_e.dds");
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1500.0, 900.0))
        .build_ui_state(sdc_gui::ui::draw, m);
    h.run_steps(4);
    assert!(
        h.state().preview.encoded.shown().is_none(),
        "guard: loading"
    );
    h.key_press(Key::T);
    h.key_press(Key::L);
    h.run_steps(4);
    assert!(!h.state().view.tile, "T on a loading cube");
    assert!(!h.state().view.lens, "L on a loading cube");
    for name in ["Tile 3×3", "Lens"] {
        assert!(
            h.get_by_label(name).accesskit_node().is_disabled(),
            "{name}"
        );
    }
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, Key::K);
    h.run_steps(4);
    h.state_mut().nav.palette.as_mut().unwrap().query = "magnifier lens".into();
    h.run_steps(4);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(!h.state().view.lens, "the palette on a loading cube");
    h.get_by_label_contains("no picture yet");
}
