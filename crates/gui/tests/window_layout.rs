//! Task 3 (item 3, AG3, AG17-AG20): the window and layout are remembered in gui.toml.
use crate::support;
use eframe::egui::{self, pos2, vec2, Rect};
use sdc_gui::layout::{fit_window, initial_window, native_points, SaveDebounce, DEFAULT_SIZE};
use sdc_gui::model::view::Channel;
use sdc_gui::model::viewport3d::Look;
use sdc_gui::settings::*;
use std::time::{Duration, Instant};

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

fn full() -> LayoutSettings {
    LayoutSettings {
        window: Some(WindowSettings {
            x: 120.0,
            y: 80.0,
            w: 1500.0,
            h: 950.0,
            ppp: 1.5,
            maximized: true,
        }),
        widths: [("textures".to_string(), 410.0), ("sets".to_string(), 275.5)].into(),
        bottom_height: Some(333.0),
        meshes_view: true,
        filters: vec!["hide-helpers".into()],
        filter_subtype: Some("normal".into()),
        filter_format: None,
        filter_set: "in".into(),
        sort: "size".into(),
        tile: 128.0,
        sets_shader: Some("pbr_landscape".into()),
        preview_channel: 3,
        look: Some(LookSettings {
            mode: Some("hdri".into()),
            bg: Some([0.25; 3]),
            sun: Some(2.0),
            point: Some(1.5),
            radius: Some(3.0),
            sun_yaw: Some(0.5),
            deferred: None,
            effects: None,
        }),
        set_look: None,
        hdri_file: None,
        settings_window: Some([300.0, 140.0, 460.0, 600.0]),
        details: vec!["set-3d-details".into()],
    }
}

fn load_text(text: &str) -> (GuiSettings, Option<String>) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("gui.toml");
    std::fs::write(&p, text).unwrap();
    GuiSettings::load(&p)
}

#[test]
fn retired_layout_keys_load_quietly_and_disappear_on_save() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("gui.toml");
    std::fs::write(
        &path,
        r#"[layout]
filters = ["warnings", "hide-helpers", "needs-decision", "hide-helpers", "not-in-set", "failed"]
sets_filters = ["ready"]
[layout.look]
hdri = true
grey = 0.25
sun = 2.0
"#,
    )
    .unwrap();
    let (s, err) = GuiSettings::load(&path);
    assert_eq!(err, None);
    s.save(&path).unwrap();
    let saved: toml::Table = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let layout = &saved["layout"];
    let look = &layout["look"];
    assert_eq!(look["sun"].as_float(), Some(2.0));
    assert!(look.get("bg").is_none(), "grey became bg: {look:?}");
    assert!(look.get("grey").is_none() && look.get("hdri").is_none());
    assert!(layout.get("sets_filters").is_none());
    assert_eq!(
        layout["filters"].as_array().unwrap(),
        &[toml::Value::from("hide-helpers")]
    );
}

#[test]
fn layout_sanitizing_agrees_with_the_model() {
    use sdc_gui::model::texture_view::{ColumnPrefs, SetFilter, SortKey};

    for name in SetFilter::ALL
        .map(SetFilter::name)
        .into_iter()
        .chain(["bogus"])
    {
        let mut l = LayoutSettings {
            filter_set: name.into(),
            ..Default::default()
        };
        l.sanitize();
        assert_eq!(
            l.filter_set,
            SetFilter::from_name(name).unwrap_or_default().name()
        );
    }
    for name in SortKey::ALL.map(SortKey::name).into_iter().chain(["bogus"]) {
        let mut l = LayoutSettings {
            sort: name.into(),
            ..Default::default()
        };
        l.sanitize();
        assert_eq!(l.sort, SortKey::from_name(name).unwrap_or_default().name());
    }
    let (min, max) = ColumnPrefs::TILE_RANGE;
    for tile in [
        min - 1.0,
        min,
        min + 0.5,
        max,
        max + 1.0,
        f32::NAN,
        f32::INFINITY,
    ] {
        let mut l = LayoutSettings {
            tile,
            ..Default::default()
        };
        l.sanitize();
        let expected = if (min..=max).contains(&tile) {
            tile
        } else {
            ColumnPrefs::TILE_DEFAULT
        };
        assert_eq!(l.tile, expected);
    }
    for id in 0..=u8::MAX {
        let mut l = LayoutSettings {
            preview_channel: id,
            ..Default::default()
        };
        l.sanitize();
        assert_eq!(
            u32::from(l.preview_channel),
            Channel::from_id(u32::from(id))
                .unwrap_or_default()
                .shader_id()
        );
    }
}

#[test]
fn the_layout_round_trips_through_gui_toml() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    let s = GuiSettings {
        layout: full(),
        set_view_3d: true,
        ..GuiSettings::default()
    };
    s.save(&p).unwrap();
    let (back, err) = GuiSettings::load(&p);
    assert_eq!(err, None);
    assert_eq!(back, s);
}

#[test]
fn a_missing_or_old_file_gives_todays_defaults() {
    let (s, err) = load_text("live_encode = true\nset_view_3d = true\n");
    assert_eq!(err, None);
    assert_eq!(s.layout, LayoutSettings::default());
    assert!(
        s.set_view_3d,
        "the state of the Preview button is kept (RA7)"
    );
    assert_eq!(s.layout.window, None);
    let w = initial_window(&s.layout, &[(rect(0.0, 0.0, 1920.0, 1080.0), Some(1.0))]);
    assert_eq!((w.size, w.pos, w.maximized), (DEFAULT_SIZE, None, false));
    assert_eq!(DEFAULT_SIZE, [1400.0, 900.0]);
    assert!(!GuiSettings::default().set_view_3d, "2D stays the default");
}

#[test]
fn a_bad_value_is_ignored_on_its_own() {
    let (s, err) = load_text(
        r#"
live_encode = true
[layout]
bottom_height = 1.0e9
meshes_view = true
filters = ["warnings", "bogus", 7, "failed", "hide-helpers"]
preview_channel = 99
preview_layout = "split"
[layout.widths]
textures = 120.0
sets = 300
set-3d = "wide"
nonsense = 500.0
meshes-tree = 1.0e9
[layout.window]
x = 10.0
y = 10.0
w = "wide"
h = 700.0
ppp = 1.0
maximized = false
[layout.look]
grey = 7.0
sun = "bright"
point = 1.0
radius = 0.0
"#,
    );
    assert_eq!(err, None, "no whole-file failure");
    assert!(s.live_encode, "the rest of the file is read");
    let l = &s.layout;
    assert!(l.meshes_view, "a valid sibling survives");
    assert_eq!(l.filters, ["hide-helpers"]);
    assert_eq!(l.preview_channel, 0, "channel 99 is ignored");
    assert_eq!(
        l.widths,
        [("sets".to_string(), 300.0)].into(),
        "width < 200, text, unknown names and absurd widths are dropped"
    );
    assert_eq!(l.bottom_height, None, "an absurd height is ignored");
    assert_eq!(l.window, None, "a window with a bad field is ignored");
    let look = l.look.clone().expect("the look table is read");
    assert_eq!(look.bg, None);
    assert_eq!(look.sun, None, "text is ignored");
    assert_eq!(look.point, Some(1.0));
    assert_eq!(look.radius, Some(0.1), "clamped to its range");
}

#[test]
fn a_whole_layout_of_the_wrong_type_is_ignored() {
    let (s, err) = load_text("layout = 5\nlive_encode = true\n");
    assert_eq!(err, None);
    assert!(s.live_encode);
    assert_eq!(s.layout, LayoutSettings::default());
}

#[test]
fn channels_and_looks_convert_both_ways() {
    for c in [
        Channel::Rgba,
        Channel::R,
        Channel::G,
        Channel::B,
        Channel::A,
        Channel::AlphaMask,
    ] {
        assert_eq!(Channel::from_id(c.shader_id()), Some(c));
    }
    assert_eq!(Channel::from_id(99), None);
    let look = Look {
        mode: sdc_gui::model::viewport3d::BgMode::Hdri,
        bg: [0.5, 0.25, 0.0],
        sun: 2.0,
        point: 1.0,
        radius: 4.0,
        sun_yaw: 1.5,
        deferred: false,
        effects: false,
        // Not saved: off when the app starts.
        collision: false,
    };
    assert_eq!(Look::from_settings(Some(&LookSettings::of(&look))), look);
    assert_eq!(Look::from_settings(None), Look::default());
    let partial = LookSettings {
        sun: Some(3.0),
        ..LookSettings::default()
    };
    assert_eq!(
        Look::from_settings(Some(&partial)),
        Look {
            sun: 3.0,
            ..Look::default()
        }
    );
}

/// v2 D8: "Accurate (deferred)" is on by default, saved on its own, and a bad value keeps the default.
#[test]
fn the_deferred_toggle_round_trips_and_defaults_to_on() {
    assert!(Look::default().deferred);
    assert!(Look::from_settings(None).deferred);
    let off = Look {
        deferred: false,
        ..Look::default()
    };
    let saved = LookSettings::of(&off);
    assert_eq!(saved.deferred, Some(false));
    assert_eq!(Look::from_settings(Some(&saved)), off);
    let unset = LookSettings {
        deferred: None,
        ..saved
    };
    assert!(Look::from_settings(Some(&unset)).deferred, "None = on");
    let (s, err) = load_text("[layout.look]\ndeferred = 3\nsun = 2.0\n");
    assert_eq!(err, None);
    let look = s.layout.look.expect("the look table is read");
    assert_eq!(look.deferred, None, "a number is ignored");
    assert_eq!(look.effects, None, "not written yet: on");
    assert_eq!(look.sun, Some(2.0), "its siblings survive");
    let (s, _) = load_text("[layout.look]\ndeferred = false\n");
    assert!(!Look::from_settings(s.layout.look.as_ref()).deferred);
}

// ---- the off-screen clamp

fn mon() -> Rect {
    rect(0.0, 0.0, 1920.0, 1080.0)
}

#[test]
fn a_rect_that_fits_is_kept() {
    let r = rect(100.0, 50.0, 1400.0, 900.0);
    assert_eq!(fit_window(r, &[mon()]), r);
}

#[test]
fn no_overlap_centres_on_the_primary_at_the_saved_size() {
    // Saved on a second monitor that is gone.
    let r = fit_window(rect(3000.0, 100.0, 1400.0, 900.0), &[mon()]);
    assert_eq!(r.size(), vec2(1400.0, 900.0));
    assert_eq!(r.center(), mon().center());
}

#[test]
fn no_overlap_caps_the_size_to_90_percent_of_the_monitor() {
    let r = fit_window(rect(5000.0, 0.0, 3000.0, 2000.0), &[mon()]);
    assert_eq!(r.size(), vec2(1920.0 * 0.9, 1080.0 * 0.9));
    assert_eq!(r.center(), mon().center());
}

#[test]
fn a_10_px_overlap_is_off_screen() {
    // 10 px of the window still touches the monitor's right edge.
    let r = fit_window(rect(1910.0, 100.0, 800.0, 600.0), &[mon()]);
    assert_eq!(r.center(), mon().center());
    // Exactly 64 px on both axes stays.
    let kept = rect(1856.0, 1016.0, 800.0, 600.0);
    assert_eq!(fit_window(kept, &[mon()]), kept);
}

#[test]
fn a_window_bigger_than_the_screen_shrinks_to_it() {
    let r = fit_window(rect(-200.0, -100.0, 3000.0, 1500.0), &[mon()]);
    assert_eq!(r, mon());
}

#[test]
fn any_monitor_counts_and_with_no_monitor_info_the_rect_is_kept() {
    let second = rect(1920.0, 0.0, 1920.0, 1080.0);
    let on_second = rect(2000.0, 100.0, 1400.0, 900.0);
    assert_eq!(fit_window(on_second, &[mon(), second]), on_second);
    assert_eq!(fit_window(on_second, &[]), on_second);
}

#[test]
fn the_initial_window_is_in_points_and_uses_the_saved_scale() {
    let l = LayoutSettings {
        window: Some(WindowSettings {
            x: 100.0,
            y: 50.0,
            w: 1000.0,
            h: 700.0,
            ppp: 2.0,
            maximized: false,
        }),
        ..LayoutSettings::default()
    };
    // The monitors are in pixels: at 2x the window is 2000 x 1400 px, bigger than the 1920 x 1080 monitor.
    let w = initial_window(&l, &[(mon(), Some(1.0))]);
    assert_eq!(w.size, [960.0, 540.0]);
    assert_eq!(w.pos, Some([0.0, 0.0]));
    assert!(!w.maximized);
    // No monitor info: the size is applied, the OS places the window.
    let w = initial_window(&l, &[]);
    assert_eq!((w.size, w.pos), ([1000.0, 700.0], None));
    // Fits: the saved points come back as they were.
    let w = initial_window(&l, &[(rect(0.0, 0.0, 4000.0, 3000.0), Some(1.0))]);
    assert_eq!((w.size, w.pos), ([1000.0, 700.0], Some([100.0, 50.0])));
}

// ---- the debounce

#[test]
fn two_changes_inside_two_seconds_give_one_write() {
    let t0 = Instant::now();
    let mut d = SaveDebounce::default();
    assert!(!d.due(t0), "nothing changed");
    d.changed(t0);
    d.changed(t0 + Duration::from_millis(900));
    assert!(!d.due(t0 + Duration::from_millis(1900)));
    assert!(d.due(t0 + Duration::from_millis(2000)), "one write");
    assert!(!d.due(t0 + Duration::from_millis(2100)), "and not another");
    d.changed(t0 + Duration::from_secs(5));
    assert!(!d.due(t0 + Duration::from_secs(6)));
    assert!(d.due(t0 + Duration::from_secs(7)));
}

#[test]
fn the_app_writes_a_changed_layout_once_per_two_seconds_and_on_exit() {
    use sdc_gui::app::SdcApp;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("sdc/gui.toml");
    let model = sdc_gui::model::AppModel::new(
        GuiSettings::default(),
        Some(path.clone()),
        support::session(),
    );
    let mut app = SdcApp::new(model);
    let ctx = egui::Context::default();
    let t0 = Instant::now();
    app.sync_layout_at(&ctx, t0);
    assert!(!path.exists(), "nothing changed, nothing written");
    app.model.filter.hide_helpers = true;
    app.sync_layout_at(&ctx, t0 + Duration::from_millis(100));
    app.model.view.channel = Channel::G;
    app.sync_layout_at(&ctx, t0 + Duration::from_millis(1500));
    assert!(!path.exists(), "inside the 2 s");
    app.sync_layout_at(&ctx, t0 + Duration::from_millis(2200));
    let (s, _) = GuiSettings::load(&path);
    assert_eq!(s.layout.filters, vec!["hide-helpers".to_string()]);
    assert_eq!(s.layout.preview_channel, Channel::G.shader_id() as u8);
    // A change after that waits for its own 2 s, but the exit writes it.
    app.model.prefs.tile = 150.0;
    app.sync_layout_at(&ctx, t0 + Duration::from_millis(2300));
    assert_eq!(
        GuiSettings::load(&path).0.layout.tile,
        LayoutSettings::default().tile
    );
    eframe::App::on_exit(&mut app);
    assert_eq!(GuiSettings::load(&path).0.layout.tile, 150.0);
}

#[test]
fn a_new_app_starts_from_the_saved_layout() {
    use sdc_gui::app::SdcApp;
    let settings = GuiSettings {
        layout: LayoutSettings {
            set_look: Some(LookSettings {
                sun: Some(0.5),
                ..LookSettings::default()
            }),
            ..full()
        },
        ..GuiSettings::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let mut model = sdc_gui::model::AppModel::new(settings, None, support::session());
    model.open_folder(dir.path().to_owned());
    assert!(model.wait_idle(Duration::from_secs(60)));
    let mut app = SdcApp::new(model);
    // The fixture's status pills are an old file's: ignored (review E19). Hide-helpers is kept.
    assert!(app.model.filter.hide_helpers);
    assert!(!app.model.filter.warnings && !app.model.filter.not_in_set);
    assert!(!app.model.filter.failed && !app.model.filter.needs_decision);
    let s = &app.model.sets_filter;
    assert!(!s.attention && !s.no_json && !s.ready);
    assert_eq!(s.shader, Some(engine::shader::Shader::PbrLandscape.into()));
    assert_eq!(app.model.view.channel, Channel::B);
    assert_eq!(
        app.meshes.v3.look,
        Look {
            mode: sdc_gui::model::viewport3d::BgMode::Hdri,
            bg: [0.25; 3],
            sun: 2.0,
            point: 1.5,
            radius: 3.0,
            sun_yaw: 0.5,
            deferred: true,
            effects: true,
            collision: false,
        }
    );
    assert_eq!(app.state.set3d.v3.look.sun, 0.5);
    let ctx = egui::Context::default();
    app.restore_ctx(&ctx);
    assert!(sdc_gui::ui::header::meshes_view_active(&ctx));
    // The same layout comes back out of the context, the partial set look included.
    app.sync_layout_at(&ctx, Instant::now());
    let mut want = full();
    want.set_look = Some(LookSettings {
        sun: Some(0.5),
        ..LookSettings::default()
    });
    assert_eq!(app.model.settings.layout, want);
}

#[test]
fn saved_column_widths_come_back_in_the_real_panels() {
    use sdc_gui::ui::State;
    let d = tempfile::tempdir().unwrap();
    let layout = LayoutSettings {
        widths: [("textures".to_string(), 520.0), ("sets".to_string(), 333.0)].into(),
        ..LayoutSettings::default()
    };
    let h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(vec2(1800.0, 900.0))
        .build_ui_state(
            |ui, (m, s): &mut (sdc_gui::model::AppModel, State)| sdc_gui::ui::draw_with(ui, m, s),
            (support::opened(d.path()), State::default()),
        );
    sdc_gui::layout::restore_ctx(&h.ctx, &layout, true);
    let mut h = h;
    h.run();
    h.run();
    let w = |id: &str| sdc_gui::ui::panel_ids::panel_rect(&h.ctx, id).map(|r| r.width());
    assert_eq!(w("textures"), Some(520.0));
    assert_eq!(w("sets"), Some(333.0));
}

/// The Meshes tree's saved width is applied when the view first builds the panel (egui 0.37 keys it per parent `Ui`).
#[test]
fn a_saved_meshes_tree_width_comes_back() {
    use sdc_gui::model::meshes::MeshesModel;
    let layout = LayoutSettings {
        widths: [("meshes-tree".to_string(), 450.0)].into(),
        ..LayoutSettings::default()
    };
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(move |ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            // Before the first frame, as the app does (`main.rs` calls `restore_ctx` from the creation context).
            sdc_gui::layout::restore_ctx(ctx, &layout, false);
        })
        .with_size(vec2(1600.0, 800.0))
        .build_ui_state(
            |ui, m: &mut MeshesModel| sdc_gui::ui::meshes::show(ui, m),
            {
                // A scanned mod: a panel is as wide as what it holds, and "No scan yet." holds less than its minimum.
                let mut m = MeshesModel::empty();
                m.mods = vec![modscan::store::ModRow {
                    id: 1,
                    name: "A".into(),
                    kind: 1,
                    priority: 0,
                    derived: false,
                    nifs: 1,
                }];
                m
            },
        );
    h.run();
    assert_eq!(
        sdc_gui::ui::panel_ids::panel_rect(&h.ctx, "meshes-tree").map(|r| r.width()),
        Some(450.0)
    );
}

/// Review round 1 (Critical): a width restored for a panel this session never builds is still what `capture` reads
/// and what gui.toml keeps. `name`'s width is 450 in the saved layout; no frame is drawn, so the panel is never built.
fn a_restored_width_survives_a_session_without(name: &str) {
    use sdc_gui::app::SdcApp;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("sdc/gui.toml");
    let settings = GuiSettings {
        layout: LayoutSettings {
            widths: [(name.to_string(), 450.0)].into(),
            ..LayoutSettings::default()
        },
        ..GuiSettings::default()
    };
    let model = sdc_gui::model::AppModel::new(settings, Some(path.clone()), support::session());
    let mut app = SdcApp::new(model);
    let ctx = egui::Context::default();
    app.restore_ctx(&ctx);
    let t0 = Instant::now();
    app.sync_layout_at(&ctx, t0);
    // One real change, so the debounce writes the file.
    app.model.filter.hide_helpers = true;
    app.sync_layout_at(&ctx, t0 + Duration::from_millis(100));
    app.sync_layout_at(&ctx, t0 + Duration::from_millis(2200));
    assert!(path.exists(), "the change was written");
    let (s, _) = GuiSettings::load(&path);
    assert_eq!(s.layout.widths.get(name), Some(&450.0), "gui.toml");
    assert_eq!(
        sdc_gui::layout::panel_width(&ctx, name),
        Some(450.0),
        "panel_width"
    );
}

#[test]
fn a_restored_meshes_tree_width_survives_a_session_without_the_meshes_view() {
    a_restored_width_survives_a_session_without("meshes-tree");
}

#[test]
fn a_restored_preview_settings_width_survives_a_session_without_the_panel() {
    a_restored_width_survives_a_session_without("preview-settings");
}

#[test]
fn the_monitor_list_has_positive_areas() {
    for (m, scale) in sdc_gui::layout::monitors() {
        assert!(m.width() > 0.0 && m.height() > 0.0, "{m:?}");
        if let Some(scale) = scale {
            assert!(scale > 0.0 && scale <= 5.0, "{scale} pixels per point");
        }
    }
}

// ---- Task 3 review carry-over (Task 4)

#[test]
fn a_start_that_changes_nothing_writes_nothing() {
    use sdc_gui::app::SdcApp;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("sdc/gui.toml");
    let model = sdc_gui::model::AppModel::new(
        GuiSettings::default(),
        Some(path.clone()),
        support::session(),
    );
    let mut app = SdcApp::new(model);
    let ctx = egui::Context::default();
    // The first frame reads parts the file did not have (here a panel width): that is the starting point, not a change.
    sdc_gui::layout::restore_ctx(
        &ctx,
        &LayoutSettings {
            widths: [("textures".to_string(), 500.0)].into(),
            ..LayoutSettings::default()
        },
        false,
    );
    let t0 = Instant::now();
    app.sync_layout_at(&ctx, t0);
    assert_eq!(
        app.model.settings.layout.widths.get("textures"),
        Some(&500.0)
    );
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(3));
    assert!(
        !path.exists(),
        "a start with nothing changed wrote gui.toml"
    );
    eframe::App::on_exit(&mut app);
    assert!(!path.exists(), "and so did the exit");
    // A real change still writes.
    app.model.filter.hide_helpers = true;
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(4));
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(7));
    assert_eq!(
        GuiSettings::load(&path).0.layout.filters,
        vec!["hide-helpers".to_string()]
    );
}

#[test]
fn an_old_file_with_pills_is_not_rewritten_by_a_start_but_loses_them_on_the_next_save() {
    use sdc_gui::app::SdcApp;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("sdc/gui.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "[layout]\nfilters = [\"warnings\", \"hide-helpers\", \"failed\"]\nsets_filters = [\"ready\", \"no-json\"]\n",
    )
    .unwrap();
    let before = std::fs::read_to_string(&path).unwrap();
    let (settings, err) = GuiSettings::load(&path);
    assert_eq!(err, None);
    let model = sdc_gui::model::AppModel::new(settings, Some(path.clone()), support::session());
    let mut app = SdcApp::new(model);
    let ctx = egui::Context::default();
    let t0 = Instant::now();
    app.sync_layout_at(&ctx, t0);
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(3));
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(6));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        before,
        "a start on an old file rewrote gui.toml"
    );
    eframe::App::on_exit(&mut app);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        before,
        "and so did the exit"
    );
    // A change something else causes writes the file, and the pills are gone from it.
    app.model.prefs.tile = 150.0;
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(7));
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(10));
    let (back, _) = GuiSettings::load(&path);
    assert_eq!(back.layout.tile, 150.0);
    let raw: toml::Table = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let layout = raw["layout"].as_table().unwrap();
    let names = |k: &str| -> Vec<String> {
        layout.get(k).map_or(vec![], |v| {
            v.as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_string())
                .collect()
        })
    };
    assert_eq!(names("filters"), ["hide-helpers"]);
    assert!(names("sets_filters").is_empty());
}

#[test]
fn the_title_bar_stays_on_a_monitor() {
    // 100 px of the window show at the top of the monitor, but its title bar is 500 px above the screen.
    let r = fit_window(rect(100.0, -500.0, 800.0, 600.0), &[mon()]);
    assert_eq!(r.min, pos2(100.0, 0.0));
    assert_eq!(r.size(), vec2(800.0, 600.0));
    // A title bar a little above a second monitor's top that is above the first's comes down onto the second.
    let upper = rect(0.0, -1080.0, 1920.0, 1080.0);
    let r = fit_window(rect(300.0, -1100.0, 800.0, 600.0), &[mon(), upper]);
    assert_eq!(r.min, pos2(300.0, -1080.0));
    // One already on the screen stays.
    let r = rect(100.0, 10.0, 800.0, 600.0);
    assert_eq!(fit_window(r, &[mon()]), r);
}

#[test]
fn the_preview_settings_panel_width_is_saved_too() {
    // Note JI7: the Advanced drawer's width is no longer one of them.
    assert_eq!(
        WIDTH_IDS,
        ["textures", "sets", "meshes-tree", "preview-settings"]
    );
    let (s, _) = load_text("[layout.widths]\npreview-settings = 300.0\n");
    assert_eq!(s.layout.widths.get("preview-settings"), Some(&300.0));
}

#[test]
fn the_3d_panels_requests_reach_the_app() {
    use sdc_gui::app::SdcApp;
    let d = tempfile::tempdir().unwrap();
    let model = support::opened(d.path());
    let key = model
        .item_for_game_path("Textures/Landscape/Rock01.dds")
        .expect("rock01 is in the open folder");
    assert!(model
        .item_for_game_path("textures/elsewhere/x.dds")
        .is_none());
    let mut app = SdcApp::new(model);
    let ctx = egui::Context::default();
    sdc_gui::ui::header::set_meshes_view(&ctx, true);
    app.meshes.v3.report = Some(render3d::LoadReport {
        missing_textures: vec![
            "textures/landscape/rock01.dds".into(),
            "textures/elsewhere/x.dds".into(),
        ],
        ..Default::default()
    });
    app.route_3d(&ctx);
    assert_eq!(app.meshes.v3.missing_items, vec![Some(key.clone()), None]);
    app.meshes.v3.show_in_textures = Some(key.clone());
    app.route_3d(&ctx);
    assert!(
        !sdc_gui::ui::header::meshes_view_active(&ctx),
        "back to Textures"
    );
    assert_eq!(app.model.selection, sdc_gui::model::Selection::Item(key));
    assert!(app.meshes.v3.show_in_textures.is_none());
}

#[test]
fn a_window_saved_at_egui_zoom_restores_at_the_same_size() {
    // Zoom 1.25: egui reports the rects in zoomed points, a 1400 x 900 window as 1120 x 720.
    let (inner, outer) = (
        rect(88.0, 72.0, 1120.0, 720.0),
        rect(80.0, 64.0, 1136.0, 760.0),
    );
    let (i, o) = (native_points(inner, 1.25), native_points(outer, 1.25));
    let l = LayoutSettings {
        window: Some(WindowSettings {
            x: o.min.x,
            y: o.min.y,
            w: i.width(),
            h: i.height(),
            ppp: 1.0,
            maximized: false,
        }),
        ..LayoutSettings::default()
    };
    let w = initial_window(&l, &[(rect(0.0, 0.0, 4000.0, 3000.0), Some(1.0))]);
    assert_eq!((w.size, w.pos), ([1400.0, 900.0], Some([100.0, 80.0])));
}

#[test]
fn the_details_footers_open_state_is_saved_and_restored() {
    use sdc_gui::ui::viewport3d::{details_open, set_details_open, MESHES_DETAILS, SET_DETAILS};
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("sdc/gui.toml");
    let model = sdc_gui::model::AppModel::new(
        GuiSettings::default(),
        Some(path.clone()),
        support::session(),
    );
    let mut app = sdc_gui::app::SdcApp::new(model);
    let ctx = egui::Context::default();
    let t0 = Instant::now();
    app.sync_layout_at(&ctx, t0);
    set_details_open(&ctx, SET_DETAILS, true);
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(1));
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(4));
    let saved = GuiSettings::load(&path).0.layout;
    assert_eq!(saved.details, vec![SET_DETAILS.to_string()]);
    // A new start opens it again, and only it.
    let ctx = egui::Context::default();
    sdc_gui::layout::restore_ctx(&ctx, &saved, false);
    assert!(details_open(&ctx, SET_DETAILS));
    assert!(!details_open(&ctx, MESHES_DETAILS));
}

#[test]
fn an_old_grey_is_ignored_even_with_a_bad_bg() {
    let (s, err) = load_text("[layout.look]\ngrey = 0.25\n");
    assert_eq!(err, None);
    assert_eq!(
        Look::from_settings(s.layout.look.as_ref()).bg,
        Look::default().bg
    );
    let (s, _) = load_text("[layout.look]\ngrey = 0.5\nbg = [1.0, 0.5]\n");
    assert_eq!(
        Look::from_settings(s.layout.look.as_ref()).bg,
        Look::default().bg,
        "wrong arity: bg ignored"
    );
    let (s, _) = load_text("[layout.look]\nbg = \"red\"\n");
    assert_eq!(
        Look::from_settings(s.layout.look.as_ref()).bg,
        Look::default().bg
    );
    let (s, _) = load_text("[layout.look]\nbg = [2.0, 0.5, -1.0]\n");
    assert_eq!(
        s.layout.look.unwrap().bg,
        Some([1.0, 0.5, 0.0]),
        "clamped per channel"
    );
    // What the app writes back has bg and no grey.
    let text = toml::to_string(&LookSettings::of(&Look {
        bg: [0.1, 0.2, 0.3],
        ..Look::default()
    }))
    .unwrap();
    assert!(text.contains("bg") && !text.contains("grey"), "{text}");
}

/// The studio HDRI is gone: the old `hdri` key is read and ignored, and what the app writes has `mode`, not `hdri`.
#[test]
fn old_hdri_true_loads_as_solid() {
    use sdc_gui::model::viewport3d::BgMode;
    let (s, err) = load_text("[layout.look]\nhdri = true\nsun = 2.0\n");
    assert_eq!(err, None);
    let look = Look::from_settings(s.layout.look.as_ref());
    assert_eq!(look.mode, BgMode::Solid);
    assert_eq!(look.sun, 2.0, "its siblings survive");
    let text = toml::to_string(s.layout.look.as_ref().unwrap()).unwrap();
    assert!(!text.contains("hdri"), "never written back: {text}");
    // The new key: "hdri" turns it on, an unknown name or a wrong type is Solid.
    for (toml_text, want) in [
        ("mode = \"hdri\"", BgMode::Hdri),
        ("mode = \"gradient\"", BgMode::Gradient),
        ("mode = \"solid\"", BgMode::Solid),
        ("mode = \"plaid\"", BgMode::Solid),
        ("mode = 3", BgMode::Solid),
    ] {
        let (s, _) = load_text(&format!("[layout.look]\n{toml_text}\n"));
        assert_eq!(
            Look::from_settings(s.layout.look.as_ref()).mode,
            want,
            "{toml_text}"
        );
    }
    let saved = toml::to_string(&LookSettings::of(&Look {
        mode: BgMode::Hdri,
        ..Look::default()
    }))
    .unwrap();
    assert!(
        saved.contains("mode = \"hdri\"") && !saved.contains("hdri = "),
        "{saved}"
    );
    // Gradient writes its name and reads back as itself.
    let saved = toml::to_string(&LookSettings::of(&Look {
        mode: BgMode::Gradient,
        ..Look::default()
    }))
    .unwrap();
    assert!(saved.contains("mode = \"gradient\""), "{saved}");
    let (s, _) = load_text(&format!("[layout.look]\n{saved}"));
    assert_eq!(
        Look::from_settings(s.layout.look.as_ref()).mode,
        BgMode::Gradient
    );
}

#[test]
fn hdri_file_round_trips() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sdc/gui.toml");
    let s = GuiSettings {
        layout: LayoutSettings {
            hdri_file: Some(d.path().join("skies").join("studio sky.hdr")),
            ..full()
        },
        ..GuiSettings::default()
    };
    s.save(&p).unwrap();
    let (back, err) = GuiSettings::load(&p);
    assert_eq!(err, None);
    assert_eq!(back, s);
    assert!(back.layout.hdri_file.is_some());
    // A wrong type is ignored on its own.
    let (s, _) = load_text("[layout]\nhdri_file = 5\nmeshes_view = true\n");
    assert_eq!(s.layout.hdri_file, None);
    assert!(s.layout.meshes_view);
}

#[test]
fn a_missing_hdri_file_at_start_falls_back_to_solid_with_a_notice() {
    use sdc_gui::app::SdcApp;
    use sdc_gui::model::viewport3d::BgMode;
    let d = tempfile::tempdir().unwrap();
    let gone = d.path().join("gone.hdr");
    let settings = GuiSettings {
        layout: LayoutSettings {
            look: Some(LookSettings {
                mode: Some("hdri".into()),
                ..LookSettings::default()
            }),
            hdri_file: Some(gone.clone()),
            ..LayoutSettings::default()
        },
        ..GuiSettings::default()
    };
    let mut app = SdcApp::new(sdc_gui::model::AppModel::new(
        settings,
        None,
        support::session(),
    ));
    assert_eq!(
        app.meshes.v3.look.mode,
        BgMode::Hdri,
        "kept until the read fails"
    );
    let ctx = egui::Context::default();
    let t = Instant::now();
    while app.meshes.v3.notice.is_none() {
        // `route_3d` starts the decode: the panel shows the HDRI background.
        app.route_3d(&ctx);
        app.meshes.v3.poll();
        assert!(t.elapsed() < Duration::from_secs(20), "no notice");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.meshes.v3.look.mode, BgMode::Solid);
    assert!(app
        .meshes
        .v3
        .notice
        .as_deref()
        .unwrap()
        .contains("gone.hdr"));
    // The saved path stays: a drive that is back later gets its file again.
    app.sync_layout_at(&ctx, Instant::now());
    assert_eq!(app.model.settings.layout.hdri_file, Some(gone));
}

/// Review Focus 1: a file the renderer refuses leaves the saved path alone (and the panel on the previous file).
#[test]
fn a_refused_hdri_file_leaves_the_saved_path() {
    use sdc_gui::app::SdcApp;
    let d = tempfile::tempdir().unwrap();
    let write = |name: &str, w: usize, h: usize| {
        let mut b = format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {h} +X {w}\n").into_bytes();
        for _ in 0..w * h {
            b.extend([128, 128, 128, 129]);
        }
        let p = d.path().join(name);
        std::fs::write(&p, b).unwrap();
        p
    };
    let (good, bad) = (write("good.hdr", 128, 64), write("wide.hdr", 100, 64));
    // The Meshes panel on the HDRI background, so the saved file is decoded (a Solid start decodes nothing).
    let settings = GuiSettings {
        layout: LayoutSettings {
            look: Some(LookSettings {
                mode: Some("hdri".into()),
                ..LookSettings::default()
            }),
            hdri_file: Some(good.clone()),
            ..LayoutSettings::default()
        },
        ..GuiSettings::default()
    };
    let mut app = SdcApp::new(sdc_gui::model::AppModel::new(
        settings,
        None,
        support::session(),
    ));
    let ctx = egui::Context::default();
    let t = Instant::now();
    while app.meshes.v3.hdri_env().is_none() {
        app.route_3d(&ctx);
        app.meshes.v3.poll();
        assert!(t.elapsed() < Duration::from_secs(20), "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
    app.route_3d(&ctx);
    app.sync_layout_at(&ctx, Instant::now());
    assert_eq!(app.model.settings.layout.hdri_file, Some(good.clone()));
    // The user picks a refused file in the Meshes panel.
    app.meshes.v3.load_hdri(bad, true);
    let t = Instant::now();
    while app.meshes.v3.notice.is_none() {
        app.meshes.v3.poll();
        assert!(t.elapsed() < Duration::from_secs(20), "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.meshes.v3.notice.as_deref().unwrap().contains("2:1"));
    assert_eq!(app.meshes.v3.hdri_file(), Some(good.as_path()));
    assert!(app.meshes.v3.take_accepted_hdri().is_none());
    app.route_3d(&ctx);
    app.sync_layout_at(&ctx, Instant::now());
    assert_eq!(
        app.model.settings.layout.hdri_file,
        Some(good),
        "the saved path is unchanged"
    );
}

/// A flat 128 × 64 RGBE `.hdr` of one grey, `name` in `dir`.
fn hdr_file(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let mut b = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 64 +X 128\n".to_vec();
    for _ in 0..128 * 64 {
        b.extend([128, 128, 128, 129]);
    }
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    p
}

/// Both panels on the HDRI background and `file` saved, written to `gui.toml` in `dir`.
fn hdri_app(dir: &std::path::Path, file: &std::path::Path, mode: &str) -> sdc_gui::app::SdcApp {
    let look = || {
        Some(LookSettings {
            mode: Some(mode.into()),
            ..LookSettings::default()
        })
    };
    let settings = GuiSettings {
        layout: LayoutSettings {
            look: look(),
            set_look: look(),
            hdri_file: Some(file.to_path_buf()),
            ..LayoutSettings::default()
        },
        ..GuiSettings::default()
    };
    sdc_gui::app::SdcApp::new(sdc_gui::model::AppModel::new(
        settings,
        Some(dir.join("gui.toml")),
        support::session(),
    ))
}

/// One app frame of the 3D panels' part: both panels polled, then `route_3d`, then the layout sync at `now`.
fn hdri_frame(app: &mut sdc_gui::app::SdcApp, ctx: &egui::Context, now: Instant) {
    app.meshes.v3.poll();
    app.state.set3d.v3.poll();
    app.route_3d(ctx);
    app.sync_layout_at(ctx, now);
}

/// Final review: a file chosen in Set 3D is the saved one from the frame Set 3D takes it, while Meshes has not
/// decoded anything of it; Meshes shows it too, and `gui.toml` gets it.
#[test]
fn a_file_chosen_in_set_3d_is_saved_from_the_frame_set_3d_takes_it() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (hdr_file(d.path(), "a.hdr"), hdr_file(d.path(), "b.hdr"));
    let mut app = hdri_app(d.path(), &a, "hdri");
    let ctx = egui::Context::default();
    let t0 = Instant::now();
    let t = Instant::now();
    loop {
        hdri_frame(&mut app, &ctx, t0);
        let both = app.meshes.v3.hdri_file() == Some(a.as_path())
            && app.state.set3d.v3.hdri_file() == Some(a.as_path());
        if both && !app.meshes.v3.busy() && !app.state.set3d.v3.busy() {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(20), "A in both panels");
        std::thread::sleep(Duration::from_millis(5));
    }
    // The user picks B in Set 3D; only Set 3D is polled until it shows B.
    app.state.set3d.v3.load_hdri(b.clone(), true);
    let t = Instant::now();
    while app.state.set3d.v3.hdri_file() != Some(b.as_path()) {
        app.state.set3d.v3.poll();
        assert!(t.elapsed() < Duration::from_secs(20), "B in Set 3D");
        std::thread::sleep(Duration::from_millis(5));
    }
    app.route_3d(&ctx);
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(1));
    assert_eq!(app.model.settings.layout.hdri_file, Some(b.clone()));
    assert_eq!(app.meshes.v3.hdri_file(), Some(b.as_path()), "Meshes too");
    assert_eq!(
        app.meshes.v3.look.mode,
        sdc_gui::model::viewport3d::BgMode::Hdri
    );
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(4));
    let text = std::fs::read_to_string(d.path().join("gui.toml")).unwrap();
    assert!(text.contains("b.hdr") && !text.contains("a.hdr"), "{text}");
}

/// A pick still decoding in one panel is not dropped when the other panel takes the saved file meanwhile: the saved
/// file reaches it first, then the pick lands and is what both panels show and what is saved.
#[test]
fn a_pick_decoding_in_one_panel_survives_the_other_taking_the_saved_file() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (hdr_file(d.path(), "a.hdr"), hdr_file(d.path(), "b.hdr"));
    let mut app = hdri_app(d.path(), &a, "solid");
    let ctx = egui::Context::default();
    let t0 = Instant::now();
    app.sync_layout_at(&ctx, t0);
    // Meshes: the user picks B (its decode is out, Meshes not polled yet). Set 3D decodes the saved A meanwhile.
    app.meshes.v3.load_hdri(b.clone(), true);
    app.state.set3d.v3.look.mode = sdc_gui::model::viewport3d::BgMode::Hdri;
    app.state.set3d.v3.decode_saved_hdri();
    let t = Instant::now();
    while app.state.set3d.v3.hdri_file() != Some(a.as_path()) || app.state.set3d.v3.busy() {
        app.state.set3d.v3.poll();
        assert!(t.elapsed() < Duration::from_secs(20), "A in Set 3D");
        std::thread::sleep(Duration::from_millis(5));
    }
    app.route_3d(&ctx);
    // Now the pick lands.
    let t = Instant::now();
    while app.meshes.v3.busy() {
        app.meshes.v3.poll();
        assert!(t.elapsed() < Duration::from_secs(20), "B decoded");
        std::thread::sleep(Duration::from_millis(5));
    }
    app.route_3d(&ctx);
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(1));
    assert_eq!(
        app.meshes.v3.hdri_file(),
        Some(b.as_path()),
        "the pick stands"
    );
    assert_eq!(app.state.set3d.v3.hdri_file(), Some(b.as_path()));
    assert_eq!(app.model.settings.layout.hdri_file, Some(b));
}

/// Final review: a saved file is not decoded while neither panel shows the HDRI background (its name shows), and
/// once one does it is decoded once: the other panel holds the same environment.
#[test]
fn the_saved_hdri_is_decoded_once_when_a_panel_first_needs_it() {
    use sdc_gui::model::viewport3d::BgMode;
    let d = tempfile::tempdir().unwrap();
    let a = hdr_file(d.path(), "a.hdr");
    let mut app = hdri_app(d.path(), &a, "solid");
    let ctx = egui::Context::default();
    let t0 = Instant::now();
    for _ in 0..20 {
        hdri_frame(&mut app, &ctx, t0);
        std::thread::sleep(Duration::from_millis(5));
    }
    for v in [&app.meshes.v3, &app.state.set3d.v3] {
        assert!(
            v.hdri_env().is_none() && !v.busy(),
            "nothing decoded in Solid"
        );
        assert_eq!(v.hdri_file(), Some(a.as_path()), "the name shows");
    }
    app.state.set3d.v3.look.mode = BgMode::Hdri;
    let t = Instant::now();
    while app.meshes.v3.hdri_env().is_none() || app.state.set3d.v3.hdri_env().is_none() {
        hdri_frame(&mut app, &ctx, t0);
        assert!(t.elapsed() < Duration::from_secs(20), "decoded");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(std::sync::Arc::ptr_eq(
        app.meshes.v3.hdri_env().unwrap(),
        app.state.set3d.v3.hdri_env().unwrap()
    ));
    assert_eq!(
        app.meshes.v3.look.mode,
        BgMode::Solid,
        "the other panel's mode stays"
    );
    // Both panels on HDRI at start: still one decode.
    let d = tempfile::tempdir().unwrap();
    let a = hdr_file(d.path(), "a.hdr");
    let mut app = hdri_app(d.path(), &a, "hdri");
    let t = Instant::now();
    while app.meshes.v3.hdri_env().is_none()
        || app.state.set3d.v3.hdri_env().is_none()
        || app.meshes.v3.busy()
        || app.state.set3d.v3.busy()
    {
        hdri_frame(&mut app, &ctx, t0);
        assert!(t.elapsed() < Duration::from_secs(20), "decoded");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(std::sync::Arc::ptr_eq(
        app.meshes.v3.hdri_env().unwrap(),
        app.state.set3d.v3.hdri_env().unwrap()
    ));
}

#[test]
fn an_unrelated_save_drops_grey_without_inventing_a_background() {
    use sdc_gui::app::SdcApp;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("gui.toml");
    std::fs::write(&path, "[layout.look]\ngrey = 0.25\n").unwrap();
    let (settings, err) = GuiSettings::load(&path);
    assert_eq!(err, None);
    let model = sdc_gui::model::AppModel::new(settings, Some(path.clone()), support::session());
    let mut app = SdcApp::new(model);
    let ctx = egui::Context::default();
    let t0 = Instant::now();
    app.sync_layout_at(&ctx, t0);
    app.model.filter.hide_helpers = true;
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(3));
    app.sync_layout_at(&ctx, t0 + Duration::from_secs(6));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("hide-helpers"),
        "the unrelated change was written: {text}"
    );
    assert!(!text.contains("grey"), "{text}");
    let (back, _) = GuiSettings::load(&path);
    assert_eq!(back.layout.look.unwrap().bg, None);
}

/// Note FB7: `[layout] presets_window` is gone; a gui.toml that still has it loads with no notice and keeps the rest.
#[test]
fn an_old_presets_window_key_loads_quietly() {
    let (s, err) = load_text(
        "[layout]\nsort = \"size\"\npresets_window = [80.0, 60.0, 900.0, 700.0]\nsettings_window = [300.0, 140.0, 460.0, 600.0]\n",
    );
    assert_eq!(err, None);
    assert_eq!(s.layout.sort, "size");
    assert_eq!(s.layout.settings_window, Some([300.0, 140.0, 460.0, 600.0]));
}

/// Review B-01: an archive open's save merges another window's sort into the settings; the live column preferences
/// still hold the old one, so a later capture must not publish it over the merged value. This window's own change
/// still publishes.
#[test]
fn a_layout_capture_after_a_merging_save_keeps_the_other_windows_sort() {
    use sdc_gui::app::SdcApp;
    use sdc_gui::model::texture_view::SortKey;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("sdc/gui.toml");
    GuiSettings::default().save(&path).unwrap();
    let window = || {
        let (s, _, sha) = GuiSettings::load_hashed(&path);
        let model = sdc_gui::model::AppModel::with_loaded_settings(
            s,
            Some(path.clone()),
            sha,
            support::session(),
        );
        (SdcApp::new(model), egui::Context::default())
    };
    let (mut a, ctx_a) = window();
    let (mut b, ctx_b) = window();
    let t0 = Instant::now();
    a.sync_layout_at(&ctx_a, t0);
    b.sync_layout_at(&ctx_b, t0);
    a.model.prefs.sort = SortKey::Size;
    a.meshes.v3.look.sun = 2.5;
    a.sync_layout_at(&ctx_a, t0 + Duration::from_secs(1));
    a.sync_layout_at(&ctx_a, t0 + Duration::from_secs(4));
    let a_look = GuiSettings::load(&path).0.layout.look;
    assert_eq!(GuiSettings::load(&path).0.layout.sort, "size");
    assert!(a_look.is_some(), "premise: A saved a look");

    b.model
        .save_settings_promoting(Some(&d.path().join("a.bsa")));
    assert_eq!(b.model.settings.layout.sort, "size", "the merge took it");

    let tile = |l: &LayoutSettings| l.widths.get("textures").copied();
    sdc_gui::layout::restore_ctx(
        &ctx_b,
        &LayoutSettings {
            widths: [("textures".to_string(), 450.0)].into(),
            ..LayoutSettings::default()
        },
        false,
    );
    b.sync_layout_at(&ctx_b, t0 + Duration::from_secs(5));
    b.sync_layout_at(&ctx_b, t0 + Duration::from_secs(8));
    let saved = GuiSettings::load(&path).0.layout;
    assert_eq!(saved.sort, "size", "the resize published a stale sort");
    assert_eq!(saved.look, a_look, "the resize published the default look");
    assert_eq!(tile(&saved), Some(450.0), "this window's own change");
}

/// Note RJ8: a window saved smaller than the minimum opens at the minimum. Catches a minimum that only the window
/// manager knows, which leaves the first frame at the saved size.
#[test]
fn a_window_saved_under_the_minimum_opens_at_it() {
    let small = |ppp: f32| LayoutSettings {
        window: Some(WindowSettings {
            x: 100.0,
            y: 100.0,
            w: 500.0,
            h: 400.0,
            maximized: false,
            ppp,
        }),
        ..Default::default()
    };
    for monitors in [vec![], vec![(rect(0.0, 0.0, 1920.0, 1080.0), Some(1.0))]] {
        assert_eq!(initial_window(&small(1.0), &monitors).size, [960.0, 600.0]);
    }
    let big = [(rect(0.0, 0.0, 3840.0, 2160.0), Some(2.0))];
    assert_eq!(initial_window(&small(2.0), &big).size, [960.0, 600.0]);
}

/// Note RJ8: the minimum is 960x600 points at any scale, and never more than the smallest monitor holds. Catches a
/// minimum in pixels, and one that keeps part of the window off a small screen.
#[test]
fn the_minimum_fits_the_smallest_monitor() {
    use sdc_gui::layout::min_size;
    let screen = |w, h, ppp| (rect(0.0, 0.0, w, h), Some(ppp));
    assert_eq!(min_size(&[]), [960.0, 600.0]);
    assert_eq!(min_size(&[screen(1920.0, 1080.0, 1.0)]), [960.0, 600.0]);
    assert_eq!(min_size(&[screen(3840.0, 2160.0, 2.0)]), [960.0, 600.0]);
    let small = [screen(3840.0, 2160.0, 1.0), screen(1280.0, 800.0, 2.0)];
    assert_eq!(min_size(&small), [640.0, 400.0]);
}

/// Note RJ8: the lines beside the columns end at the bottom panel, however small the window. Catches a separator
/// painted over the whole height the column wanted.
#[test]
fn the_column_lines_stop_at_the_bottom_panel() {
    use egui_kittest::kittest::Queryable;
    let d = tempfile::tempdir().unwrap();
    for size in [
        egui::vec2(640.0, 480.0),
        egui::vec2(720.0, 540.0),
        egui::vec2(960.0, 600.0),
    ] {
        let mut m = support::opened(d.path());
        m.show_tab(sdc_gui::model::bottom::BottomTab::Problems);
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(size)
            .build_ui_state(
                |ui, m: &mut sdc_gui::model::AppModel| sdc_gui::ui::draw(ui, m),
                m,
            );
        h.run_steps(6);
        assert!(h.query_all_by_label("Textures").next().is_some());
        let bottom = support::panel(&h.ctx, "bottom").shrink(1.0);
        let over: Vec<_> = h
            .output()
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::LineSegment { points: [a, b], .. } if a.x == b.x => {
                    let line = egui::Rect::from_two_pos(*a, *b).expand(0.5);
                    Some(line.intersect(c.clip_rect).intersect(bottom))
                }
                _ => None,
            })
            .filter(|r| r.is_positive() && r.height() > 30.0)
            .collect();
        assert!(over.is_empty(), "{size:?}: {over:?} in {bottom:?}");
    }
}

/// Note RJ8: in the smallest window with a set open, a Textures column dragged to its minimum keeps its whole title and the link to the
/// undecided rows (FB13), as its count alone but under its whole name. Catches a link that takes the title's room, one
/// that is left out, and a bare number for a screen reader.
#[test]
fn the_textures_title_is_whole_in_the_smallest_window() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    assert!(m.undecided() > 0, "fixture");
    let key = sdc_gui::model::sets::views(&m)[0].key.clone();
    m.select_set(&key);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            let id = sdc_gui::ui::panel_ids::chosen_width_id("textures");
            ctx.data_mut(|d| d.insert_persisted(id, sdc_gui::ui::columns::TEXTURES_MIN));
        })
        .with_size(egui::vec2(960.0, 600.0))
        .build_ui_state(
            |ui, m: &mut sdc_gui::model::AppModel| sdc_gui::ui::draw(ui, m),
            m,
        );
    h.run_steps(8);
    let column = support::panel(&h.ctx, "textures");
    assert!(
        column.width() < 200.0,
        "fixture: a narrow column, {column:?}"
    );
    let title: Vec<bool> = support::shapes(&h)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if column.contains(t.pos) && t.galley.job.text == "Textures" => {
                Some(t.galley.elided)
            }
            _ => None,
        })
        .collect();
    assert_eq!(title, [false], "the title, cut or not");
    use egui_kittest::kittest::Queryable;
    let n = h.state().undecided();
    let name = format!("{n} undecided");
    let link = h.get_by_role_and_label(egui::accesskit::Role::Link, &name);
    let painted: Vec<_> = support::shapes(&h)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if link.rect().contains(t.visual_bounding_rect().center()) => {
                let underline = t.galley.job.sections[0].format.underline;
                Some((t.galley.job.text.clone(), underline != egui::Stroke::NONE))
            }
            _ => None,
        })
        .collect();
    // Underlined, or a bare number doesn't look like a link.
    assert_eq!(painted, [(n.to_string(), true)]);
    link.click();
    h.run_steps(3);
    assert_eq!(
        h.state().bottom.filter,
        Some(sdc_gui::model::bottom::ProblemsFilter::Undecided)
    );
}

/// Note RJ8: a saved window whose monitor is gone opens in the middle of a small one at the minimum, not under it.
/// Catches the 90 % of such a window taken after the minimum, and one centred before it grew.
#[test]
fn a_lost_window_on_a_small_monitor_opens_at_the_minimum() {
    for (w, h, scale, ppp, size, pos) in [
        (1024.0, 640.0, 1.0, 1.0, [960.0, 600.0], [32.0, 20.0]),
        (1280.0, 800.0, 2.0, 2.0, [640.0, 400.0], [0.0, 0.0]),
        // Saved at a larger scale than the monitor's: its title bar still starts on the screen.
        (1024.0, 640.0, 1.0, 2.0, [960.0, 600.0], [0.0, 0.0]),
    ] {
        let lost = LayoutSettings {
            window: Some(WindowSettings {
                x: 9000.0,
                y: 9000.0,
                w: 500.0,
                h: 400.0,
                ppp,
                maximized: false,
            }),
            ..Default::default()
        };
        let got = initial_window(&lost, &[(rect(0.0, 0.0, w, h), Some(scale))]);
        assert_eq!((got.size, got.pos), (size, Some(pos)), "{w}x{h} at {ppp}");
    }
}
