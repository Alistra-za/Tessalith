//! Note RI: the Textures and Sets columns have one width whatever is selected, and the set editor's rows fit the centre
//! that leaves them.
use crate::support;
use eframe::egui::{self, accesskit::Role, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::set_preview::{SetPreview, DEFAULT_CAP};
use sdc_gui::model::{AppModel, SetTarget};
use sdc_gui::pgp::schema::KeyKind;
use sdc_gui::ui::{panel_ids, State};
use support::*;

type H = Harness<'static, (AppModel, State)>;

const PLAIN: &str = "architecture/plain";

/// `w` is the width the panels get: the harness keeps an 8 px margin of its own, which the app has not.
fn harness(m: AppModel, w: f32, h: f32) -> H {
    let state = State {
        set3d: SetPreview::new(None, DEFAULT_CAP),
        ..State::default()
    };
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(window(w, h))
        .build_ui_state(
            |ui, (m, s): &mut (AppModel, State)| sdc_gui::ui::draw_with(ui, m, s),
            (m, state),
        );
    h.run_steps(4);
    h
}

fn window(w: f32, h: f32) -> egui::Vec2 {
    egui::vec2(w + 16.0, h + 16.0)
}

fn select(h: &mut H, id: &str) {
    let m = &mut h.state_mut().0;
    let t = SetTarget::view(
        sdc_gui::model::sets::views(m)
            .iter()
            .find(|v| v.id == id)
            .unwrap(),
    );
    m.select_target(t);
    h.run_steps(4);
}

/// The two columns' outer rects.
fn columns(h: &H) -> [Rect; 2] {
    ["textures", "sets"].map(|id| panel(&h.ctx, id))
}

fn centre(h: &H) -> Rect {
    sdc_gui::ui::centre_rect(&h.ctx)
        .unwrap()
        .intersect(h.ctx.content_rect())
}

fn choose(h: &mut H, id: &str, w: f32) {
    h.ctx
        .data_mut(|d| d.insert_persisted(panel_ids::chosen_width_id(id), w));
}

/// The card of set `id` in the Sets column.
fn card(h: &H, id: &str) -> Rect {
    let name = format!("Set {id}, position");
    let rect = h.query_all_by_label_contains(&name).next().unwrap().rect();
    rect
}

#[test]
fn the_columns_stay_where_they_are_whatever_is_selected() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(full_rows(d.path(), 3), 1600.0, 800.0);
    for dragged in [None, Some((300.0, 230.0)), Some((500.0, 330.0))] {
        for w in [640.0, 800.0, 960.0, 1100.0, 1280.0, 1600.0] {
            let at = format!("{w} px, dragged {dragged:?}");
            if let Some((t, s)) = dragged {
                choose(&mut h, "textures", t);
                choose(&mut h, "sets", s);
            }
            h.state_mut().0.clear_selection();
            h.set_size(window(w, 800.0));
            h.run_steps(4);
            let before = columns(&h);
            h.state_mut().0.select_item("architecture/plain.png");
            h.run_steps(4);
            assert_eq!(columns(&h), before, "{at}: a texture");
            // A real click on a card's free area: the card is still under the pointer after it.
            let pos = card(&h, PLAIN).left_top() + egui::vec2(30.0, 6.0);
            h.hover_at(pos);
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            h.run_steps(6);
            assert!(
                h.query_by_label("Slot commands…").is_some(),
                "{at}: the click opened the set"
            );
            assert_eq!(columns(&h), before, "{at}: a set");
            assert!(card(&h, PLAIN).contains(pos), "{at}: under the pointer");
            select(&mut h, FULL);
            assert_eq!(columns(&h), before, "{at}: the other set");
            h.state_mut().0.open_json_editor();
            h.run_steps(4);
            assert_eq!(columns(&h), before, "{at}: behind a centre tab");
            select(&mut h, PLAIN);
            assert_eq!(columns(&h), before, "{at}: in front of a docked tab");
            h.state_mut().0.select_all_visible();
            h.run_steps(4);
            assert!(h.state().0.in_bulk(), "{at}: premise");
            assert_eq!(columns(&h), before, "{at}: several");
            h.state_mut().0.settings.set_view_3d = true;
            select(&mut h, FULL);
            let (m, s) = h.state();
            assert!(sdc_gui::ui::set_preview::mesh_shown(
                m,
                &s.set3d,
                &m.selection
            ));
            assert_eq!(columns(&h), before, "{at}: 3D");
            h.state_mut().0.settings.set_view_3d = false;
            h.state_mut().0.clear_selection();
            h.run_steps(4);
            assert_eq!(columns(&h), before, "{at}: back to nothing");
        }
    }
}

/// At 1100 px both columns have their default widths with a set open.
#[test]
fn no_column_gives_way_at_1100() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(full_rows(d.path(), 3), 1100.0, 800.0);
    select(&mut h, FULL);
    let [t, s] = columns(&h);
    assert!((t.width() - 380.0).abs() <= 0.5, "Textures {t:?}");
    assert!((s.width() - 266.0).abs() <= 0.5, "Sets {s:?}");
}

/// A width dragged while a set is open is kept over a restart, and a set open at the start doesn't change it.
#[test]
fn a_dragged_width_holds_after_a_restart_with_a_set_open() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(full_rows(d.path(), 3), 1100.0, 800.0);
    select(&mut h, FULL);
    let from = panel(&h.ctx, "sets").right_center();
    let to = from + egui::vec2(40.0, 0.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for e in [
        egui::Event::PointerMoved(from),
        button(from, true),
        egui::Event::PointerMoved(to),
        button(to, false),
    ] {
        h.input_mut().events.push(e);
        h.step();
    }
    h.run_steps(3);
    let dragged = columns(&h);
    assert!(
        (dragged[1].width() - 306.0).abs() <= 2.0,
        "the drag took: {dragged:?}"
    );
    let m = &h.state().0;
    let saved = sdc_gui::layout::capture(
        &h.ctx,
        &sdc_gui::settings::LayoutSettings::default(),
        &m.filter,
        &m.prefs,
        &m.sets_filter,
        &m.view,
        (&Default::default(), &Default::default()),
    );
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(full_rows(d.path(), 3), 1100.0, 800.0);
    sdc_gui::layout::restore_ctx(&h.ctx, &saved, true);
    select(&mut h, FULL);
    for (a, b) in columns(&h).iter().zip(dragged) {
        assert!((a.width() - b.width()).abs() <= 0.5, "{a:?} was {b:?}");
    }
}

/// Both columns drawn under 200 px come back from `gui.toml` as they were, also when the window squeezed them before the
/// save.
#[test]
fn a_narrow_width_survives_gui_toml() {
    use sdc_gui::ui::columns::{SETS_MIN, TEXTURES_MIN};
    for (t, s) in [(150.0, 180.0), (TEXTURES_MIN, SETS_MIN)] {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(full_rows(d.path(), 1), 1100.0, 800.0);
        choose(&mut h, "textures", t);
        choose(&mut h, "sets", s);
        select(&mut h, FULL);
        let want = columns(&h).map(|r| r.width());
        assert!((want[0] - t).abs() <= 1.0 && (want[1] - s).abs() <= 1.0);
        h.set_size(window(640.0, 800.0));
        h.run_steps(4);
        let m = &h.state().0;
        let layout = sdc_gui::layout::capture(
            &h.ctx,
            &Default::default(),
            &m.filter,
            &m.prefs,
            &m.sets_filter,
            &m.view,
            (&Default::default(), &Default::default()),
        );
        let path = d.path().join("gui.toml");
        let settings = sdc_gui::settings::GuiSettings {
            layout,
            ..Default::default()
        };
        settings.save(&path).unwrap();
        let (saved, why) = sdc_gui::settings::GuiSettings::load(&path);
        assert_eq!(why, None);
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(full_rows(d.path(), 1), 1100.0, 800.0);
        sdc_gui::layout::restore_ctx(&h.ctx, &saved.layout, true);
        h.run_steps(4);
        for (now, was) in columns(&h).iter().zip(want) {
            assert!((now.width() - was).abs() <= 0.5, "{now:?} was {was}");
        }
    }
}

/// The controls between the head's top and Slot commands…, each with its whole rect and the part of it that takes a click.
fn controls(h: &H) -> Vec<(String, Rect, Rect)> {
    let c = centre(h);
    let end = h
        .get_by_role_and_label(Role::Button, "Slot commands…")
        .rect()
        .max
        .y;
    let hit: Vec<(Rect, Rect)> = h.ctx.viewport(|v| {
        let all = v.this_pass.widgets.layers().flat_map(|(_, ws)| ws);
        all.map(|w| (w.rect, w.interact_rect)).collect()
    });
    let mut out = vec![];
    for role in [
        Role::Button,
        Role::ComboBox,
        Role::SpinButton,
        Role::TextInput,
        Role::Image,
    ] {
        for n in h.query_all_by_role(role) {
            let r = n.rect();
            if r.min.x < c.min.x || r.min.y < c.min.y || r.max.y > end {
                continue;
            }
            let name = n.accesskit_node().label().unwrap_or_default();
            let clickable = hit.iter().filter(|(w, _)| *w == r).map(|(_, i)| *i);
            let clickable = clickable
                .max_by(|a, b| a.area().total_cmp(&b.area()))
                .unwrap_or(Rect::NOTHING);
            out.push((name, r, clickable));
        }
    }
    out
}

/// The scroll bars that move the set editor sideways: bars wider than tall in the centre.
fn sideways_bars(h: &H) -> usize {
    let c = centre(h);
    h.query_all_by_role(Role::ScrollBar)
        .map(|n| n.rect())
        .filter(|r| c.intersects(*r) && r.width() > r.height())
        .count()
}

/// Every control of the slot rows and of the Match row is whole, takes its clicks, lies under no other and has a name of
/// its own, at each width; the rows need no sideways scrolling from the smallest window's 960 px up.
#[test]
fn every_control_of_the_rows_is_in_reach() {
    for matches in [3, 7] {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(full_rows(d.path(), matches), 1600.0, 1600.0);
        select(&mut h, FULL);
        for w in [640.0, 800.0, 960.0, 1100.0, 1280.0, 1600.0] {
            h.set_size(window(w, 1600.0));
            h.run_steps(5);
            let at = format!("{w} px, {matches} matches");
            let all = controls(&h);
            let named = |n: &str| {
                let hits: Vec<_> = all.iter().filter(|c| c.0 == n).collect();
                assert_eq!(hits.len(), 1, "{at}: {n}: {all:#?}");
                hits[0].1
            };
            for n in [
                "Diffuse thumbnail",
                "Diffuse size",
                "Reset Diffuse size",
                "Slot alpha type: Blend",
                "Reset slot alpha",
                "Diffuse format",
                "RMAOS format",
                "roughness channel source",
                "Reset specular fill",
                "Height thumbnail",
                "Stop matching on Emissive",
            ] {
                named(n);
            }
            assert_eq!(all.iter().filter(|c| c.0 == "Assign…").count(), 3, "{at}");
            let matched = all.iter().filter(|c| c.0.starts_with("Stop matching"));
            assert_eq!(matched.count(), usize::from(matches), "{at}");
            let edge = centre(&h).max.x - 8.0;
            for (i, (a, r, hit)) in all.iter().enumerate() {
                assert_eq!(hit, r, "{at}: {a:?} is cut or covered");
                assert!(r.max.x <= edge, "{at}: {a:?} {r:?} ends past {edge}");
                for (b, q, _) in &all[i + 1..] {
                    assert!(a != b || a == "Assign…", "{at}: two controls named {a:?}");
                    let over = r.intersect(*q);
                    assert!(
                        over.width() <= 0.5 || over.height() <= 0.5,
                        "{at}: {a:?} {r:?} overlaps {b:?} {q:?}"
                    );
                }
            }
            if w >= 960.0 {
                assert_eq!(sideways_bars(&h), 0, "{at}: scrolls sideways");
            }
        }
    }
}

/// The file name of slot row `title`: its label in the centre.
fn file_label(h: &H, name: &str) -> Rect {
    let c = centre(h);
    h.query_all_by_label(name)
        .filter(|n| n.accesskit_node().role() == Role::Label)
        .map(|n| n.rect())
        .find(|r| r.min.x >= c.min.x)
        .unwrap_or_else(|| panic!("no file label {name}"))
}

const DIFFUSE_FILE: &str = "weathered_mountain_rock_face_large01.png";

fn titled(h: &H) -> Rect {
    let thumb = h
        .get_by_role_and_label(Role::Image, "Diffuse thumbnail")
        .rect();
    let c = centre(h);
    h.query_all_by_label("Diffuse")
        .map(|n| n.rect())
        .find(|r| r.min.x >= c.min.x && r.min.y >= thumb.min.y - 1.0 && r.max.y <= thumb.max.y)
        .expect("the Diffuse row's title")
}

/// How the rows are laid out: 1 = one line, 2 = the file under the slot's name, 3 = the controls on a line of their own too.
fn shape(h: &H) -> u8 {
    let r = |role, n: &str| h.get_by_role_and_label(role, n).rect();
    let thumb = r(Role::Image, "Diffuse thumbnail");
    let size = r(Role::ComboBox, "Diffuse size");
    let (file, title) = (file_label(h, DIFFUSE_FILE), titled(h));
    let under = file.min.y >= title.max.y - 1.0;
    assert_eq!(
        under,
        (file.min.x - title.min.x).abs() <= 1.0,
        "{file:?} against {title:?}"
    );
    let below = size.min.y >= thumb.max.y;
    match (under, below) {
        (false, false) => 1,
        (true, false) => 2,
        (true, true) => 3,
        (false, true) => panic!("the controls wrapped before the file name"),
    }
}

/// The harness with both columns hidden, so the window's width is the centre's.
fn centre_only(matches: u8, w: f32, h: f32) -> (H, tempfile::TempDir) {
    let d = tempfile::tempdir().unwrap();
    let mut m = full_rows(d.path(), matches);
    (m.settings.textures_hidden, m.settings.sets_hidden) = (true, true);
    let mut h = harness(m, w, h);
    select(&mut h, FULL);
    (h, d)
}

/// What a frame shows of the rows: the layout, the scroll bars and the controls' places.
fn frame(h: &H) -> (u8, Vec<Rect>, Vec<(String, Rect)>) {
    let c = centre(h);
    let bars = h.query_all_by_role(Role::ScrollBar).map(|n| n.rect());
    let bars = bars.filter(|r| c.intersects(*r)).collect();
    let places = controls(h).into_iter().map(|c| (c.0, c.1)).collect();
    (shape(h), bars, places)
}

/// The frame, which the next three repeat.
fn settled(h: &mut H, at: &str) -> (u8, Vec<Rect>, Vec<(String, Rect)>) {
    let drawn = frame(h);
    for n in 1..=3 {
        h.step();
        assert_eq!(frame(h), drawn, "{at}: {n} frames after it settled");
    }
    drawn
}

/// As the room shrinks the File cell narrows, then goes under the slot's name, then the controls take a line of their own.
/// Each width gives one layout: the same on the way down and up, with and without the vertical scroll bar, and still.
#[test]
fn each_width_has_one_layout() {
    let (mut h, _d) = centre_only(3, 900.0, 700.0);
    let mut down = std::collections::BTreeMap::new();
    let mut last = (1, f32::INFINITY, 0.0);
    let range = 360..=900;
    for w in range.clone().rev() {
        h.set_size(window(w as f32, 700.0));
        h.step();
        let first = shape(&h);
        assert_eq!(sideways_bars(&h), 0, "{w}: a bar flashes on the way down");
        h.run_steps(2);
        let (now, file) = (shape(&h), file_label(&h, DIFFUSE_FILE));
        assert_eq!(first, now, "{w}: one frame decides the layout");
        assert!(now >= last.0, "{w}: {} went back to {now}", last.0);
        // The widest rows show each title on one line; at the width where they wrap, the File cell gets the room.
        if now == 1 && file.min.x == last.2 {
            assert!(file.width() <= last.1 + 0.5, "{w}: the File cell grew");
        }
        last = (now, file.width(), file.min.x);
        down.insert(w, settled(&mut h, &format!("{w}, way down")));
    }
    let seen: std::collections::BTreeSet<u8> = down.values().map(|v| v.0).collect();
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), [1, 2, 3]);
    for w in range {
        h.set_size(window(w as f32, 700.0));
        h.step();
        assert_eq!(sideways_bars(&h), 0, "{w}: a bar flashes on the way up");
        h.run_steps(2);
        let up = settled(&mut h, &format!("{w}, way up"));
        assert_eq!(up, down[&w], "{w}: way up");
    }
    // A window so tall that nothing scrolls. Its bar is gone, the layout is not.
    let (mut tall, _d) = centre_only(3, 900.0, 4000.0);
    for (w, (want, bars, _)) in &down {
        tall.set_size(window(*w as f32, 4000.0));
        tall.step();
        assert_eq!(shape(&tall), *want, "{w}: without the vertical bar");
        assert!(!bars.is_empty(), "premise: {w} has a bar at 700 px");
        tall.run_steps(2);
        let (still, bars, _) = settled(&mut tall, &format!("{w}, tall"));
        assert_eq!(still, *want, "{w}: without the vertical bar");
        assert!(
            bars.is_empty(),
            "premise: {w} has none at 4000 px: {bars:?}"
        );
    }
}

/// Text `full` cut in the middle, as painted in `r`.
fn assert_middle_cut(h: &H, r: Rect, full: &str) {
    let text = painted_in(h, r);
    let (a, b) = text
        .split_once('…')
        .unwrap_or_else(|| panic!("{text:?} is not cut"));
    assert!(
        !a.is_empty() && !b.is_empty() && full.starts_with(a) && full.ends_with(b),
        "{text:?} is no middle cut of {full:?}"
    );
}

/// A file name that is cut keeps its start and its end, and its whole text is the label's name and its hover.
#[test]
fn a_long_file_name_is_cut_in_the_middle() {
    let normal = "weathered_mountain_rock_face_large01_normal.png";
    let (mut h, _d) = centre_only(3, 650.0, 1200.0);
    instant_tips(&h.ctx);
    for w in [650.0, 560.0, 400.0] {
        h.set_size(window(w, 1200.0));
        h.run_steps(4);
        for name in [DIFFUSE_FILE, normal] {
            let r = file_label(&h, name);
            if w > 600.0 || painted_in(&h, r).contains('…') {
                assert_middle_cut(&h, r, name);
            }
        }
        h.hover_at(file_label(&h, normal).center());
        h.run_steps(4);
        assert!(
            h.query_by_label_contains(&format!("{normal}\n")).is_some(),
            "{w}: the hover has the whole name"
        );
    }
}

/// A centre narrower than its floor (both columns at their minimum in a small harness window) scrolls sideways under a bar
/// that shows, so nothing is out of reach.
#[test]
fn a_centre_too_narrow_for_the_rows_scrolls_sideways() {
    let (h, _d) = centre_only(3, 240.0, 1600.0);
    assert_eq!(sideways_bars(&h), 1);
}

/// Opens every closed group of the centre, the ones an opened group shows too, and gives their titles. A group's header is
/// its arrow, a node without a role, and its title. It has no state in AccessKit: one whose click left fewer nodes was
/// open, and is clicked again.
fn open_groups(h: &mut H) -> Vec<String> {
    let mut opened: Vec<String> = vec![];
    loop {
        let left = centre(h).min.x;
        let arrows: Vec<Rect> = h
            .query_all_by_role(Role::Unknown)
            .filter(|n| n.accesskit_node().raw_bounds().is_some())
            .map(|n| n.rect())
            .filter(|r| r.min.x >= left && r.width() < 20.0 && r.height() < 20.0)
            .collect();
        let next = h.query_all_by_role(Role::Label).find_map(|n| {
            let (title, r) = (n.accesskit_node().value()?, n.rect());
            let headed = arrows.iter().any(|a| {
                (0.0..=8.0).contains(&(r.min.x - a.max.x)) && r.y_range().contains(a.center().y)
            });
            (headed && !opened.contains(&title)).then(|| (title, r.center()))
        });
        let Some((title, at)) = next else {
            return opened;
        };
        let nodes = |h: &H| h.root().children_recursive().count();
        let before = nodes(h);
        for _ in 0..2 {
            click_at(h, at);
            h.run_steps(20);
            if nodes(h) >= before {
                break;
            }
        }
        opened.push(title);
    }
}

fn click_at(h: &mut H, pos: egui::Pos2) {
    h.event(egui::Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
}

/// From the smallest window up nothing in the set editor needs sideways scrolling, whichever groups are open; a colour's
/// R, G or B stands on its number box's line, and no other field covers one of its fields.
#[test]
fn no_open_group_scrolls_sideways() {
    use engine::shader::Shader;
    let runs = Shader::ALL.into_iter().map(|s| (s, false));
    for (shader, invalid) in runs.chain([(Shader::Pbr, true), (Shader::PbrLandscape, true)]) {
        let d = tempfile::tempdir().unwrap();
        let mut m = full_rows(d.path(), 3);
        m.set_shader(FULL, Some(shader.into()));
        idle(&mut m);
        // Colours of the set's own, so their rows have a reset.
        for (k, v) in [
            ("multilayer", serde_json::json!(true)),
            ("emissive", serde_json::json!(true)),
            ("coat_color", serde_json::json!([1.25, 0.5, 0.25])),
            ("emissive_color", serde_json::json!([1.25, 0.5, 0.25])),
        ] {
            m.set_json_value(FULL, k, Some(v));
        }
        if invalid {
            for spec in sdc_gui::pgp::schema::KEYS {
                if matches!(spec.kind, KeyKind::Number(_)) {
                    m.set_json_value(FULL, spec.key, Some(serde_json::json!(-1234.5)));
                }
            }
        }
        idle(&mut m);
        let mut h = harness(m, 1600.0, 6000.0);
        select(&mut h, FULL);
        let opened = open_groups(&mut h);
        assert!(opened.iter().any(|t| t == "Output files"), "{opened:?}");
        if shader == Shader::Pbr {
            for title in ["NiAlphaProperty", "Advanced TruePBR settings"] {
                assert!(opened.iter().any(|t| t == title), "{title}: {opened:?}");
            }
            assert!(h.query_by_label("Coat colour red").is_some(), "premise");
            assert!(h.query_by_label("Emissive colour red").is_some(), "premise");
        }
        if invalid {
            let notes = h
                .query_all_by_label_contains("is not valid; clamped")
                .count();
            assert_eq!(notes, 2, "premise: the two alpha numbers");
            assert!(h.query_all_by_label_contains("clamped to").count() > 5);
        }
        for w in [
            960.0, 1000.0, 1050.0, 1100.0, 1180.0, 1240.0, 1280.0, 1600.0,
        ] {
            h.set_size(window(w, 6000.0));
            // From 1600 to 960 px the cards' Grids need six frames.
            h.run_steps(7);
            let at = format!("{shader:?}, invalid {invalid}, {w} px");
            assert_eq!(sideways_bars(&h), 0, "{at}: scrolls sideways");
            let edge = centre(&h).max.x - 8.0;
            let mut fields = vec![];
            for role in [
                Role::Button,
                Role::SpinButton,
                Role::TextInput,
                Role::CheckBox,
            ] {
                let named = h.query_all_by_role(role);
                fields.extend(named.map(|n| (n.accesskit_node().label(), n.rect())));
            }
            // The path boxes stand in Advanced TruePBR settings, so they prove that its header opened.
            let pbr = matches!(
                shader,
                Shader::Pbr | Shader::PbrGrass | Shader::PbrLandscape
            );
            for name in PATH_BOXES.into_iter().filter(|_| pbr) {
                let r = input(&h, Role::TextInput, name).rect();
                assert!(r.max.x <= edge, "{at}: {name} {r:?} ends past {edge}");
                assert!((120.0..=160.0).contains(&r.width()), "{at}: {name} {r:?}");
            }
            let checked = fields.iter().filter(|f| {
                let name = f.0.as_deref().unwrap_or_default();
                name.starts_with("Coat colour")
                    || name.starts_with("Emissive colour")
                    || PATH_BOXES.contains(&name)
            });
            for (name, r) in checked {
                let over = fields.iter().find(|(other, q)| {
                    let both = r.intersect(*q);
                    other != name && both.width() > 0.5 && both.height() > 0.5
                });
                assert!(over.is_none(), "{at}: {name:?} {r:?} under {over:?}");
            }
            for n in h.query_all_by_label_contains("clamped to") {
                let r = n.rect();
                assert!(r.max.x <= edge, "{at}: a note {r:?} ends past {edge}");
            }
            for (letter, channel) in [("R", "red"), ("G", "green"), ("B", "blue")] {
                for n in h.query_all_by_label_contains(&format!(" colour {channel}")) {
                    let r = n.rect();
                    assert!(r.max.x <= edge, "{at}: {channel} {r:?} ends past {edge}");
                    let beside = h.query_all_by_label(letter).map(|l| l.rect()).any(|l| {
                        (l.center().y - r.center().y).abs() <= 2.0
                            && (0.0..=12.0).contains(&(r.min.x - l.max.x))
                    });
                    assert!(beside, "{at}: {letter} is not beside {r:?}");
                }
            }
        }
    }
}

/// In the two narrower layouts an empty slot takes one line: its name, "empty" and Assign…. A long name may take two.
#[test]
fn an_empty_slot_takes_one_line_in_the_narrow_layouts() {
    let (mut h, _d) = centre_only(3, 900.0, 1600.0);
    let least = h.ctx.global_style().spacing.interact_size.y;
    for (w, layout) in [(600.0, 2), (440.0, 3), (360.0, 3)] {
        h.set_size(window(w, 1600.0));
        h.run_steps(5);
        assert_eq!(shape(&h), layout, "{w}: premise");
        for (name, lines) in [
            ("Emissive (slot 3)", 1.0),
            ("Coat normal / Fuzz (slot 7)", 2.0),
            ("\u{1f512} Subsurface / Coat diffuse (slot 8)", 2.0),
        ] {
            let title = h.get_by_label(name).rect();
            let row = title.expand2(egui::vec2(f32::INFINITY, 4.0));
            let on_line = |label: &str| {
                let mut all = h.query_all_by_label(label).map(|n| n.rect());
                all.find(|r| row.contains(r.center()))
                    .unwrap_or_else(|| panic!("{w}: no {label:?} beside {name}, {title:?}"))
            };
            let (empty, assign) = (on_line("empty"), on_line("Assign…"));
            assert!(
                title.max.x <= empty.min.x && empty.max.x <= assign.min.x,
                "{w}: {name} {title:?}, empty {empty:?}, Assign… {assign:?}"
            );
            // The row's own rect takes the drop and the right-click: the narrowest widget round both ends.
            let round = title.union(assign);
            let hit = h.ctx.viewport(|v| {
                let all = v.this_pass.widgets.layers().flat_map(|(_, ws)| ws);
                all.map(|w| w.rect)
                    .filter(|r| r.contains_rect(round))
                    .min_by(|a, b| a.area().total_cmp(&b.area()))
                    .unwrap()
            });
            assert!(
                hit.height() >= least && hit.height() <= lines * least + 4.0,
                "{w}: {name} is {} px high, a line {least}",
                hit.height()
            );
        }
    }
}

/// Note AO7: a slot clash's two file names are cut as the row's own is.
#[test]
fn the_names_of_a_slot_clash_are_cut_in_the_middle() {
    let d = tempfile::tempdir().unwrap();
    let names = ["_cnr", "_f"].map(|s| format!("{FULL}{s}.png"));
    let base = format!("{FULL}.png");
    let refs = [base.as_str(), &names[0], &names[1]];
    let toml = format!("[files.\"{base}\"]\nsubtype = \"pbr_albedo\"\n");
    let mut m = textures_fixture(d.path(), &refs, &toml);
    m.set_shader(FULL, Some(engine::shader::Shader::Pbr.into()));
    idle(&mut m);
    (m.settings.textures_hidden, m.settings.sets_hidden) = (true, true);
    let mut h = harness(m, 560.0, 1600.0);
    select(&mut h, FULL);
    for name in names.iter().map(|n| n.rsplit('/').next().unwrap()) {
        let x = h.get_by_label(&format!("Remove {name}")).rect();
        let label = h
            .query_all_by_label(name)
            .map(|n| n.rect())
            .find(|r| (r.center().y - x.center().y).abs() <= 4.0)
            .unwrap_or_else(|| panic!("the clash line of {name}"));
        assert_middle_cut(&h, label, name);
    }
}

const PATH_BOXES: [&str; 2] = ["Rename", "Mesh path contains"];

/// A path box shows a good part of a path in the smallest window and in a wide one, and takes a long one whole. Where 120
/// px don't fit beside the labels it stands under its own, and what is being typed stays through that change.
#[test]
fn a_path_box_is_wide_enough_to_read() {
    let long = "architecture/weathered_mountain/rock_face_large01/north_side/rock_face_large01_b";
    let open = |w: f32| {
        let d = tempfile::tempdir().unwrap();
        let mut m = full_rows(d.path(), 1);
        (m.settings.textures_hidden, m.settings.sets_hidden) = (w < 900.0, w < 900.0);
        let mut h = harness(m, w, 6000.0);
        select(&mut h, FULL);
        open_groups(&mut h);
        (h, d)
    };
    for (w, least) in [(960.0, 120.0), (1600.0, 160.0)] {
        for (name, key) in PATH_BOXES.into_iter().zip(["rename", "nif_filter"]) {
            let (mut h, _d) = open(w);
            let r = input(&h, Role::TextInput, name).rect();
            assert!((least..=160.0).contains(&r.width()), "{name} at {w}: {r:?}");
            let label = header_at(&h, name, centre(&h).min.x).unwrap();
            assert!(label.max.x <= r.min.x, "{name} at {w}: beside its label");
            input(&h, Role::TextInput, name).focus();
            h.run_steps(2);
            ctrl_a_and_type(&mut h, long);
            let same = input(&h, Role::TextInput, name).rect();
            assert_eq!(same, r, "{name} at {w}: a long path moves nothing");
            h.key_press(egui::Key::Enter);
            h.run_steps(3);
            idle(&mut h.state_mut().0);
            let views = sdc_gui::model::sets::views(&h.state().0);
            let v = views.iter().find(|v| v.id == FULL).unwrap();
            assert_eq!(
                v.settings.get(key),
                Some(&serde_json::json!(long)),
                "{name}"
            );
        }
    }
    let (mut h, _d) = open(500.0);
    let name = PATH_BOXES[1];
    input(&h, Role::TextInput, name).focus();
    h.run_steps(2);
    ctrl_a_and_type(&mut h, long);
    h.set_size(window(300.0, 6000.0));
    h.run_steps(6);
    for name in PATH_BOXES {
        let r = input(&h, Role::TextInput, name).rect();
        let label = header_at(&h, name, centre(&h).min.x).unwrap();
        assert!(label.max.y <= r.min.y, "{name}: {r:?} under {label:?}");
        assert!((120.0..=160.0).contains(&r.width()), "{name}: {r:?}");
    }
    let node = input(&h, Role::TextInput, name);
    assert!(node.accesskit_node().is_focused(), "lost the focus");
    assert_eq!(node.accesskit_node().value().as_deref(), Some(long));
}

fn ctrl_a_and_type(h: &mut H, text: &str) {
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    for c in text.chars() {
        h.event(egui::Event::Text(c.into()));
        h.step();
    }
}

/// What the project holds of the set: its JSON values and `sdc.toml`.
fn stored(m: &AppModel) -> String {
    let views = sdc_gui::model::sets::views(m);
    let v = views.iter().find(|v| v.id == FULL).unwrap();
    let toml = m.project.as_ref().unwrap().text();
    format!("{}\n{toml}", serde_json::json!(v.settings))
}

/// A full set with a coat and an emissive colour, open in a window so tall that nothing of it scrolls.
fn typing(d: &std::path::Path, w: f32) -> H {
    let mut m = full_rows(d, 3);
    for k in ["multilayer", "emissive"] {
        m.set_json_value(FULL, k, Some(serde_json::json!(true)));
        idle(&mut m);
    }
    let mut h = harness(m, w, 3000.0);
    select(&mut h, FULL);
    h
}

/// The one input `name` right of the side columns.
fn input<'h>(h: &'h H, role: Role, name: &'h str) -> egui_kittest::Node<'h> {
    let c = centre(h);
    let mut all = h.query_all_by_role(role).filter(|n| {
        n.rect().min.x >= c.min.x && n.accesskit_node().label().as_deref() == Some(name)
    });
    let one = all.next().unwrap_or_else(|| panic!("no {role:?} {name}"));
    assert!(all.next().is_none(), "one {name}");
    one
}

/// What is being typed when the window's width changes the rows' layout stays in its box, and leaving the box writes it
/// as one undo step.
#[test]
fn a_layout_change_keeps_what_is_being_typed() {
    use Role::{SpinButton, TextInput};
    for (role, name, text, want) in [
        (SpinButton, "metallic fill", "77", "77"),
        (SpinButton, "specular fill", "66", "66"),
        (SpinButton, "Specular level", "0.25", "0.25"),
        (SpinButton, "Coat colour green", "0.375", "0.375"),
        (TextInput, "Coat colour hex colour", "#102030", "0.12549"),
        (
            TextInput,
            "Emissive colour hex colour",
            "#102030",
            "0.12549",
        ),
        (
            TextInput,
            "Normal match path",
            r"architecture\other",
            "other",
        ),
    ] {
        for (from, to) in [(1600.0, 1100.0), (1100.0, 1280.0), (1280.0, 960.0)] {
            let at = format!("{name}, {from} to {to} px");
            let d = tempfile::tempdir().unwrap();
            let mut h = typing(d.path(), from);
            let before = stored(&h.state().0);
            let was = shape(&h);
            input(&h, role, name).focus();
            h.run_steps(2);
            ctrl_a_and_type(&mut h, text);
            h.set_size(window(to, 3000.0));
            h.run_steps(4);
            assert_ne!(shape(&h), was, "{at}: premise");
            let node = input(&h, role, name);
            assert!(node.accesskit_node().is_focused(), "{at}: lost the focus");
            let shown = painted_in(&h, node.rect().expand(2.0));
            assert!(shown.contains(text), "{at}: shows {shown:?}");
            h.key_press(egui::Key::Enter);
            h.run_steps(3);
            idle(&mut h.state_mut().0);
            h.run_steps(3);
            let now = stored(&h.state().0);
            assert!(now.contains(want) && now != before, "{at}: {now}");
            h.state_mut().0.undo();
            idle(&mut h.state_mut().0);
            assert_eq!(stored(&h.state().0), before, "{at}: one undo step");
        }
    }
}

/// A number whose label starts to wrap keeps what is being typed too.
#[test]
fn a_label_that_wraps_keeps_what_is_being_typed() {
    let name = "Vertex colour luminance ×";
    let d = tempfile::tempdir().unwrap();
    let mut m = full_rows(d.path(), 3);
    m.set_shader(FULL, Some(engine::shader::Shader::PbrLandscape.into()));
    idle(&mut m);
    let mut h = harness(m, 1280.0, 6000.0);
    select(&mut h, FULL);
    open_groups(&mut h);
    let before = stored(&h.state().0);
    let label = |h: &H| {
        let mut all = h.query_all_by_role(Role::Label);
        let n = all.find(|n| n.accesskit_node().value().as_deref() == Some(name));
        n.expect("the label").rect().height()
    };
    let line = label(&h);
    input(&h, Role::SpinButton, name).focus();
    h.run_steps(2);
    ctrl_a_and_type(&mut h, "0.625");
    h.set_size(window(960.0, 6000.0));
    h.run_steps(6);
    assert!(label(&h) > 1.5 * line, "premise: the label wraps");
    let node = input(&h, Role::SpinButton, name);
    assert!(node.accesskit_node().is_focused());
    assert!(painted_in(&h, node.rect().expand(2.0)).contains("0.625"));
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    idle(&mut h.state_mut().0);
    assert!(stored(&h.state().0).contains("0.625"));
    h.state_mut().0.undo();
    idle(&mut h.state_mut().0);
    assert_eq!(stored(&h.state().0), before, "one undo step");
}

/// The name box and the Slot commands paths keep their text over a layout change too.
#[test]
fn a_layout_change_keeps_a_typed_name_and_a_slot_path() {
    let d = tempfile::tempdir().unwrap();
    let mut h = typing(d.path(), 1600.0);
    input(&h, Role::TextInput, "Input name").focus();
    h.run_steps(2);
    ctrl_a_and_type(&mut h, "textures/a/b");
    h.set_size(window(960.0, 3000.0));
    h.run_steps(4);
    let node = input(&h, Role::TextInput, "Input name");
    assert!(node.accesskit_node().is_focused());
    assert!(painted_in(&h, node.rect().expand(2.0)).contains("textures/a/b"));
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    h.set_size(window(1600.0, 3000.0));
    h.run_steps(3);
    h.state_mut().1.slot_cmds.open = Some(FULL.into());
    h.state_mut().1.slot_cmds.mode[4] = Some(1);
    h.run_steps(4);
    let path = |h: &H| {
        let mut all = h.query_all_by_role(Role::TextInput);
        let n = all.find(|n| {
            let l = n.accesskit_node().label().unwrap_or_default();
            l.starts_with("Slot 5")
        });
        let n = n.expect("the path box of slot 5");
        (n.accesskit_node().is_focused(), n.rect())
    };
    let r = path(&h).1;
    h.get_all_by_role(Role::TextInput)
        .find(|n| n.rect() == r)
        .unwrap()
        .focus();
    h.run_steps(2);
    ctrl_a_and_type(&mut h, "cubemaps/x.dds");
    h.set_size(window(960.0, 3000.0));
    h.run_steps(4);
    assert!(path(&h).0, "the slot path keeps the focus");
    assert_eq!(h.state().1.slot_cmds.text[4], "cubemaps/x.dds");
}

/// An open list of a slot row stays open when the layout changes, at its combo, and Esc closes it.
#[test]
fn a_layout_change_keeps_an_open_list() {
    for (role, name) in [
        (Role::ComboBox, "Diffuse size"),
        (Role::ComboBox, "Slot alpha type: Blend"),
        (Role::ComboBox, "Diffuse format"),
        (Role::ComboBox, "RMAOS format"),
        (Role::ComboBox, "metallic channel source"),
        (Role::Button, "Assign…"),
    ] {
        for (from, to) in [(1600.0, 1100.0), (1280.0, 960.0)] {
            let at = format!("{name}, {from} to {to} px");
            let d = tempfile::tempdir().unwrap();
            let mut h = typing(d.path(), from);
            let c = centre(&h);
            h.query_all_by_role(role)
                .filter(|n| n.rect().min.x >= c.min.x)
                .find(|n| n.accesskit_node().label().as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no {name}"))
                .click();
            h.run_steps(3);
            assert!(egui::Popup::is_any_open(&h.ctx), "{at}: premise");
            h.set_size(window(to, 3000.0));
            h.run_steps(4);
            assert!(egui::Popup::is_any_open(&h.ctx), "{at}: closed");
            h.key_press(egui::Key::Escape);
            h.run_steps(3);
            assert!(!egui::Popup::is_any_open(&h.ctx), "{at}: Esc closes it");
        }
    }
}

/// The rect of the text `name` right of `left`.
fn header_at<S>(h: &Harness<'_, S>, name: &str, left: f32) -> Option<Rect> {
    let mut all = h.query_all_by_label(name).map(|n| n.rect());
    all.find(|r| r.min.x >= left)
}

/// In the smallest window a bottom panel dragged tall leaves the centre room to scroll in, whatever it shows; the
/// height the user chose comes back with a taller window.
#[test]
fn a_tall_review_leaves_the_centre_room() {
    let d = tempfile::tempdir().unwrap();
    let mut m = full_rows(d.path(), 3);
    m.open_review();
    let mut h = harness(m, 960.0, 600.0);
    sdc_gui::ui::bottom::restore_height(&h.ctx, 420.0);
    h.run_steps(4);
    let room = |h: &H| panel(&h.ctx, "bottom").top() - centre(h).top();
    let m = |h: &mut H, f: &dyn Fn(&mut AppModel)| {
        f(&mut h.state_mut().0);
        h.run_steps(4);
    };
    type Show = fn(&mut AppModel);
    let shows: [(&str, Show); 4] = [
        ("nothing", |m| m.clear_selection()),
        ("a texture", |m| m.select_item("architecture/plain.png")),
        ("several", |m| m.select_all_visible()),
        ("the JSON editor", |m| m.open_json_editor()),
    ];
    for (what, show) in shows {
        m(&mut h, &show);
        assert!(room(&h) >= 239.0, "{what} has {} px", room(&h));
    }
    select(&mut h, FULL);
    assert!(h.state().0.review.is_some(), "premise: Review is open");
    assert!(room(&h) >= 239.0, "the set has {} px", room(&h));
    // The reasons take two lines at most, and the link counts the ones they leave out.
    let left = centre(&h).min.x;
    let first = header_at(&h, "Not ready:", left).expect("the status line");
    let reasons: Vec<Rect> = h
        .query_all_by_label_contains("— go to the fix")
        .map(|n| n.rect())
        .collect();
    let m = &h.state().0;
    let views = sdc_gui::model::sets::views(m);
    let key = &views.iter().find(|v| v.id == FULL).unwrap().key;
    let all = sdc_gui::model::bottom::set_reasons(m, key).len();
    let more = header_at(
        &h,
        &format!("+{} more in Problems", all - reasons.len()),
        left,
    );
    let more = more.expect("the link to the rest");
    assert!(!reasons.is_empty() && reasons.len() < all);
    for r in reasons.iter().chain([&more]) {
        assert!(r.max.y <= first.min.y + 48.0, "{r:?} under {first:?}");
    }
    // The last control of the editor is reached with the wheel and takes a click.
    let last = "Advanced TruePBR settings";
    let (at, bottom) = (centre(&h), panel(&h.ctx, "bottom").top());
    let over = egui::pos2(at.center().x, bottom - 40.0);
    let top = reasons.iter().map(|r| r.max.y).fold(0.0, f32::max);
    wheel_to(&mut h, over, (top, bottom), last, |h| {
        header_at(h, last, at.min.x)
    });
    let pos = header_at(&h, last, at.min.x).unwrap().center();
    assert!(header_at(&h, "Smooth angle", at.min.x).is_none(), "premise");
    click_at(&mut h, pos);
    h.run_steps(20);
    let open = header_at(&h, "Smooth angle", at.min.x).is_some();
    assert!(open, "the click opened {last}");
    h.set_size(window(960.0, 1000.0));
    h.run_steps(4);
    let height = panel(&h.ctx, "bottom").height();
    assert!((height - 420.0).abs() <= 1.0, "the chosen height: {height}");
}
