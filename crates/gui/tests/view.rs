use engine::image::Rgba32F;
use sdc_gui::model::view::*;

#[test]
fn zooming_keeps_the_texel_under_the_cursor() {
    let mut v = ViewState::default();
    v.fit([512.0, 512.0], (1024, 1024));
    let cursor = [0.25, 0.75];
    let before = v.uv_rect([512.0, 512.0], (1024, 1024));
    v.zoom_at(2.0, cursor);
    let after = v.uv_rect([512.0, 512.0], (1024, 1024));
    // The uv at the cursor's screen position is unchanged.
    let at = |(off, scale): ([f32; 2], [f32; 2]), sx: f32, sy: f32| {
        [off[0] + sx * scale[0], off[1] + sy * scale[1]]
    };
    let sx = (cursor[0] - before.0[0]) / before.1[0];
    let sy = (cursor[1] - before.0[1]) / before.1[1];
    let a = at(after, sx, sy);
    assert!(
        (a[0] - cursor[0]).abs() < 1e-4 && (a[1] - cursor[1]).abs() < 1e-4,
        "{a:?}"
    );
    assert!(
        after.1[0] < before.1[0],
        "zoomed in shows less of the texture"
    );
}

#[test]
fn the_mip_is_clamped_to_what_was_previewed() {
    let mut v = ViewState {
        mip: 0,
        ..Default::default()
    };
    v.clamp_mip(2, 7);
    assert_eq!(v.mip, 2);
    v.mip = 99;
    v.clamp_mip(2, 7);
    assert_eq!(v.mip, 6);
}

#[test]
fn the_heatmap_is_black_where_equal_and_bright_where_different() {
    let src = Rgba32F::new(2, 1, [0.5, 0.5, 0.5, 1.0]);
    let dec = vec![[0.5, 0.5, 0.5, 1.0], [1.0, 0.5, 0.5, 1.0]];
    let (w, h, px) = heatmap(&src, &dec, engine::config::Format::Bc7, Channel::R, 0.1);
    assert_eq!((w, h), (2, 1));
    assert_eq!(&px[..3], &[0, 0, 0]);
    assert!(px[4] > 100 || px[5] > 100 || px[6] > 100);
}

#[test]
fn skipped_mips_are_named() {
    let dims = [(8192, 8192), (4096, 4096), (2048, 2048)];
    assert_eq!(
        skipped_note(&dims, 1).as_deref(),
        Some("mip 0 (8192×8192) not previewed: above the preview limit")
    );
    assert_eq!(skipped_note(&dims, 0), None);
    assert_eq!(
        skipped_note(&dims, 2).as_deref(),
        Some("mip 0 (8192×8192), mip 1 (4096×4096) not previewed: above the preview limit")
    );
}

#[test]
fn fit_shows_the_whole_texture_and_pan_moves_the_picture_with_the_pointer() {
    let mut v = ViewState::default();
    v.fit([400.0, 200.0], (100, 100));
    let (off, scale) = v.uv_rect([400.0, 200.0], (100, 100));
    // 200 px tall for 100 texels: zoom 2; the texture's height fills the view, its width is centred.
    assert!((v.zoom - 2.0).abs() < 1e-6);
    assert!((off[1]).abs() < 1e-6 && (scale[1] - 1.0).abs() < 1e-6);
    assert!((off[0] + scale[0] / 2.0 - 0.5).abs() < 1e-6);
    // Dragging 20 px right at zoom 2 over 100 texels moves the view 0.1 uv left.
    v.pan_pixels([20.0, 0.0], (100, 100));
    assert!((v.center[0] - 0.4).abs() < 1e-6, "{:?}", v.center);
}

#[test]
fn changing_the_mip_keeps_the_uv_region_in_view() {
    let mut v = ViewState::default();
    v.fit([512.0, 512.0], (1024, 1024));
    let before = v.uv_rect([512.0, 512.0], (1024, 1024));
    v.set_mip(1, (1024, 1024), (512, 512));
    assert_eq!(v.mip, 1);
    let after = v.uv_rect([512.0, 512.0], (512, 512));
    assert!((before.1[0] - after.1[0]).abs() < 1e-6);
    assert!((before.0[1] - after.0[1]).abs() < 1e-6);
}

fn preview_out(
    first_level: usize,
    normal_len: Vec<engine::session::NormalLenStats>,
) -> sdc_gui::model::preview::PreviewOut {
    use engine::session::{PreviewResult, SourcePreview};
    use engine::validate::alpha::AlphaStats;
    let alpha = |eq255, min| AlphaStats {
        pixels: 100,
        eq255,
        eq254: 0,
        below254: 100 - eq255,
        min,
    };
    sdc_gui::model::preview::PreviewOut {
        note: None,
        subtype: None,
        result: PreviewResult {
            rdo_skipped: false,
            source: SourcePreview {
                first_level,
                dims: vec![(8, 8), (4, 4), (2, 2)],
                levels: vec![],
                display: None,
            },
            format: engine::config::Format::Bc3,
            srgb: true,
            display: None,
            faces: 1,
            levels: vec![],
            validation: engine::validate::ValidationSummary {
                alpha: vec![alpha(100, 255), alpha(75, 40)],
                coverage: vec![0.5, 0.25],
                min_mip_psnr_db: Some(41.25),
                ..Default::default()
            },
            warnings: vec![],
            normal_len,
        },
        decoded: Default::default(),
    }
}

fn find<'a>(r: &'a Readouts, name: &str) -> Option<&'a str> {
    r.lines
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

#[test]
fn readouts_index_from_the_first_previewed_mip() {
    let out = preview_out(1, vec![]);
    // Absolute mip 2 is the second kept mip.
    let r = readouts(&out, 2);
    assert_eq!(find(&r, "Smallest-mip alpha"), Some("40"));
    assert_eq!(find(&r, "α ≠ 255"), Some("25.0 %"));
    assert_eq!(find(&r, "Coverage"), Some("25.0 %"));
    assert_eq!(find(&r, "Minimum mip PSNR"), Some("41.2 dB"));
    assert_eq!(find(&r, "Normal length error"), None);
}

#[test]
fn a_normal_length_that_could_not_be_measured_shows_a_dash() {
    let nan = engine::session::NormalLenStats {
        mean_err: f64::NAN,
        max_err: f64::NAN,
    };
    let r = readouts(&preview_out(0, vec![nan, nan]), 0);
    assert_eq!(find(&r, "Normal length error"), Some("—"));
}

/// Stepping to the smallest mips clamps the zoom at 64x; stepping back shows the picture as large as before.
#[test]
fn the_smallest_mips_and_back_keep_the_zoom() {
    let size = |mip: usize| (2048u32 >> mip, 2048u32 >> mip);
    let step = |v: &mut ViewState, to: usize| v.set_mip(to, size(v.mip), size(to));
    let mut v = ViewState::default();
    v.fit([500.0, 500.0], size(0));
    let fitted = v.zoom;
    // In one jump (the slider), and mip by mip (the keys).
    step(&mut v, 11);
    assert_eq!(v.zoom, 64.0, "premise: clamped");
    step(&mut v, 0);
    assert!((v.zoom - fitted).abs() < 1e-6, "{} vs {fitted}", v.zoom);
    for to in (1..=11).chain((0..11).rev()) {
        step(&mut v, to);
    }
    assert!((v.zoom - fitted).abs() < 1e-6, "{} vs {fitted}", v.zoom);
    // The user's own zoom at the smallest mip is what counts from there on.
    step(&mut v, 11);
    v.zoom_at(0.5, [0.5, 0.5]);
    step(&mut v, 10);
    assert_eq!(v.zoom, 16.0);
    // So is Fit, in a smaller pane.
    step(&mut v, 11);
    v.fit([32.0, 32.0], size(11));
    step(&mut v, 10);
    assert_eq!(v.zoom, 16.0);
}

/// The same through PageDown and PageUp's own path, on a chain that is not square.
#[test]
fn stepping_mips_with_the_keys_and_back_keeps_the_zoom() {
    let mut out = preview_out(0, vec![]);
    out.result.source.dims = (0..11)
        .map(|i| (1024u32 >> i, (512u32 >> i).max(1)))
        .collect();
    out.result.levels = vec![vec![]; 11];
    let mut m = sdc_gui::model::AppModel::new(
        sdc_gui::settings::GuiSettings::default(),
        None,
        crate::support::session(),
    );
    m.preview.encoded = sdc_gui::model::preview::EncodedState::Done(std::sync::Arc::new(out));
    m.view.fit([800.0, 800.0], (1024, 512));
    let fitted = m.view.zoom;
    for step in [1, -1] {
        (0..10).for_each(|_| m.step_mip(step));
    }
    assert_eq!(m.view.mip, 0);
    assert!((m.view.zoom - fitted).abs() < 1e-6, "{}", m.view.zoom);
}

/// The preview of a planned, encoded colour map as `app.rs` draws it with a renderer (whose pictures kittest leaves
/// out), in a window of `size` points at `ppp` pixels per point.
fn pane_harness(
    d: &std::path::Path,
    size: [f32; 2],
    ppp: f32,
) -> egui_kittest::Harness<'static, sdc_gui::model::AppModel> {
    use sdc_gui::ui::preview::{draw, GpuStatus, PreviewUi};
    let mut m = crate::support::opened(d);
    m.expand("landscape/rock01.png");
    m.encode_now();
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    let gpu = GpuStatus {
        renderer: true,
        source: true,
        encoded: Some(sdc_gui::render::UploadPath::Bc),
        ..GpuStatus::default()
    };
    let mut state = PreviewUi::default();
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::Vec2::from(size))
        .with_pixels_per_point(ppp)
        .build_ui_state(move |ui, m| draw(ui, m, &mut state, &gpu), m);
    h.run();
    h
}

/// The rects of the pictures drawn: Source, Encoded, then the lens in each.
fn pictures<S>(h: &egui_kittest::Harness<'_, S>) -> Vec<eframe::egui::Rect> {
    crate::support::shapes(h)
        .iter()
        .filter_map(|s| match s {
            eframe::egui::Shape::Callback(c) => Some(c.rect),
            _ => None,
        })
        .collect()
}

#[test]
fn wheel_zoom_keeps_the_point_under_the_pointer() {
    use eframe::egui;
    let d = tempfile::tempdir().unwrap();
    let mut h = pane_harness(d.path(), [903.0, 601.0], 1.25);
    let pane = pictures(&h)[1];
    let size = [pane.width(), pane.height()];
    let at = [0.31, 0.64];
    let before = h.state().view.uv_at(size, (64, 64), at);
    let zoom = h.state().view.zoom;
    h.hover_at(pane.lerp_inside(egui::vec2(at[0], at[1])));
    h.step();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 90.0),
        source: egui::MouseWheelSource::Wheel,
        phase: egui::TouchPhase::Move,
        modifiers: Default::default(),
    });
    h.run_steps(10);
    let after = h.state().view.uv_at(size, (64, 64), at);
    assert!(h.state().view.zoom > zoom);
    for i in 0..2 {
        assert!(
            (after[i] - before[i]).abs() < 1e-4,
            "{before:?} -> {after:?}"
        );
    }
}

#[test]
fn primary_drag_keeps_the_grabbed_point_under_the_pointer() {
    use eframe::egui;
    let d = tempfile::tempdir().unwrap();
    let mut h = pane_harness(d.path(), [903.0, 601.0], 1.25);
    let pane = pictures(&h)[0];
    let size = [pane.width(), pane.height()];
    let from = pane.center();
    let delta = egui::vec2(24.0, -16.0);
    let to = from + delta;
    let before = h.state().view.uv_at(size, (64, 64), [0.5, 0.5]);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    h.hover_at(from);
    h.step();
    h.event(button(from, true));
    h.step();
    h.event(egui::Event::PointerMoved(to));
    h.step();
    h.event(button(to, false));
    h.step();
    let at = [0.5 + delta.x / size[0], 0.5 + delta.y / size[1]];
    let after = h.state().view.uv_at(size, (64, 64), at);
    for i in 0..2 {
        assert!(
            (after[i] - before[i]).abs() < 1e-4,
            "{before:?} -> {after:?}"
        );
    }
}

/// 1:1 is one texel per screen pixel at any screen scale, with panes that start and end on a pixel, so no texel is
/// drawn wider than another.
#[test]
fn one_to_one_is_one_texel_per_screen_pixel() {
    use egui_kittest::kittest::Queryable;
    for ppp in [1.0, 1.25, 1.5] {
        let d = tempfile::tempdir().unwrap();
        let mut h = pane_harness(d.path(), [903.0, 601.0], ppp);
        h.get_by_label("1:1").click();
        h.run();
        let v = &h.state().view;
        assert!((v.zoom * ppp - 1.0).abs() < 1e-6, "{ppp}: {}", v.zoom);
        for r in pictures(&h) {
            for edge in [r.min.x, r.min.y, r.max.x, r.max.y].map(|x| x * ppp) {
                assert!((edge - edge.round()).abs() < 1e-2, "{ppp}: {r:?}");
            }
            let (_, scale) = v.uv_rect([r.width(), r.height()], (64, 64));
            let texels = scale[0] * 64.0;
            assert!((texels - r.width() * ppp).abs() < 1e-2, "{ppp}: {texels}");
        }
    }
}

/// egui cuts a picture's viewport to the window but not what is drawn in it, so a lens that hangs over the edge must
/// hand over the part inside, or its circle is squashed.
#[test]
fn a_lens_over_the_windows_edge_stays_inside_the_window() {
    for ppp in [1.0, 1.5] {
        let d = tempfile::tempdir().unwrap();
        // Under 760 pt the settings are a strip, and nothing else stands right of the Encoded pane.
        let mut h = pane_harness(d.path(), [700.0, 500.0], ppp);
        h.state_mut().view.lens = true;
        let panes = pictures(&h);
        let [_, encoded] = panes[..] else {
            panic!("{panes:?}")
        };
        let window = h.ctx.content_rect();
        assert!(window.right() - encoded.right() < 60.0, "premise: near it");
        h.hover_at(encoded.right_center() - eframe::egui::vec2(8.0, 0.0));
        h.run();
        let all = pictures(&h);
        assert_eq!(all.len(), 4, "a lens in each pane");
        assert!(
            (all[2].width() - LENS_PX).abs() < 0.1,
            "the Source lens is whole"
        );
        for r in &all {
            assert!(window.contains_rect(*r), "{ppp}: {r:?} in {window:?}");
        }
    }
}
