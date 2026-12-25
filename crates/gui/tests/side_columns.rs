//! Note RI: the Textures and Sets columns have one width whatever is selected, and the set editor's rows fit the centre
//! that leaves them.
use crate::support;
use eframe::egui::{self, accesskit::Role, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::set_preview::{SetPreview, DEFAULT_CAP};
use sdc_gui::model::{AppModel, SetTarget};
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
            assert!(s.set3d.enabled && sdc_gui::ui::set_preview::wanted(m));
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
        h.run_steps(2);
        let (now, file) = (shape(&h), file_label(&h, DIFFUSE_FILE));
        assert_eq!(first, now, "{w}: one frame decides the layout");
        assert!(now >= last.0, "{w}: {} went back to {now}", last.0);
        // The widest rows show each title on one line; at the width where they wrap, the File cell gets the room.
        if now == 1 && file.min.x == last.2 {
            assert!(file.width() <= last.1 + 0.5, "{w}: the File cell grew");
        }
        last = (now, file.width(), file.min.x);
        let drawn: Vec<_> = controls(&h).into_iter().map(|c| (c.0, c.1)).collect();
        h.run_steps(2);
        let still: Vec<_> = controls(&h).into_iter().map(|c| (c.0, c.1)).collect();
        assert_eq!(drawn, still, "{w}: the layout has settled");
        down.insert(w, (now, drawn));
    }
    let seen: std::collections::BTreeSet<u8> = down.values().map(|v| v.0).collect();
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), [1, 2, 3]);
    for w in range {
        h.set_size(window(w as f32, 700.0));
        h.run_steps(3);
        let now: Vec<_> = controls(&h).into_iter().map(|c| (c.0, c.1)).collect();
        assert_eq!((shape(&h), &now), (down[&w].0, &down[&w].1), "{w}: way up");
    }
    // A window so tall that nothing scrolls. Its bar is gone, the layout is not.
    let (mut tall, _d) = centre_only(3, 900.0, 4000.0);
    assert_eq!(
        tall.query_all_by_role(Role::ScrollBar).count(),
        0,
        "premise"
    );
    for (w, (want, _)) in &down {
        tall.set_size(window(*w as f32, 4000.0));
        tall.step();
        assert_eq!(shape(&tall), *want, "{w}: without the vertical bar");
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

/// Opens every closed group of the centre, the ones an opened group shows too.
fn open_groups(h: &mut H) {
    loop {
        let c = centre(h);
        let closed = h
            .query_all_by_role(Role::DisclosureTriangle)
            .filter(|n| n.rect().min.x >= c.min.x)
            .find(|n| n.accesskit_node().data().is_expanded() != Some(true))
            .map(|n| n.click());
        if closed.is_none() {
            return;
        }
        h.run_steps(20);
    }
}

/// From the smallest window up nothing in the set editor needs sideways scrolling, whichever groups are open; a colour's
/// R, G or B stands on its number box's line, and no other field covers one of its fields.
#[test]
fn no_open_group_scrolls_sideways() {
    use engine::shader::Shader;
    for shader in Shader::ALL {
        let d = tempfile::tempdir().unwrap();
        let mut m = full_rows(d.path(), 3);
        m.set_shader(FULL, Some(shader));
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
        idle(&mut m);
        let mut h = harness(m, 1600.0, 6000.0);
        select(&mut h, FULL);
        open_groups(&mut h);
        if shader == Shader::Pbr {
            assert!(h.query_by_label("Coat colour red").is_some(), "premise");
            assert!(h.query_by_label("Emissive colour red").is_some(), "premise");
        }
        for w in [
            960.0, 1000.0, 1050.0, 1100.0, 1180.0, 1240.0, 1280.0, 1600.0,
        ] {
            h.set_size(window(w, 6000.0));
            h.run_steps(5);
            let at = format!("{shader:?}, {w} px");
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
            let colours = fields.iter().filter(|f| {
                let name = f.0.as_deref().unwrap_or_default();
                name.starts_with("Coat colour") || name.starts_with("Emissive colour")
            });
            for (name, r) in colours {
                let over = fields.iter().find(|(other, q)| {
                    let both = r.intersect(*q);
                    other != name && both.width() > 0.5 && both.height() > 0.5
                });
                assert!(over.is_none(), "{at}: {name:?} {r:?} under {over:?}");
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
    m.set_shader(FULL, Some(engine::shader::Shader::Pbr));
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
