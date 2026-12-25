//! Note RJ9: painted text has a contrast of 4.5:1 on what is painted under it, in both themes.
use crate::support;
use eframe::egui::{self, Color32, Rect, Shape};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use sdc_gui::model::bottom::BottomTab;
use sdc_gui::model::AppModel;

fn luminance(c: Color32) -> f32 {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `over` (premultiplied, as egui paints) on `under`.
fn blend(over: Color32, under: Color32) -> Color32 {
    let keep = 1.0 - f32::from(over.a()) / 255.0;
    let mix = |o: u8, u: u8| (f32::from(o) + f32::from(u) * keep).round().min(255.0) as u8;
    Color32::from_rgb(
        mix(over.r(), under.r()),
        mix(over.g(), under.g()),
        mix(over.b(), under.b()),
    )
}

/// The Sets pills that would show nothing: greyed by the owner's answer (Note HP4), though they stay clickable.
const EMPTY_PILLS: [&str; 3] = ["Not ready 0", "Ready 0", "No JSON 0"];

/// How the check badge's text starts. It is weak by the owner's ruling (CL5), in the dark theme 3.1:1 on a button's fill,
/// and keeps that fill: one of its own draws the eye more than the warning beside it.
const CHECK_BADGE: char = 'ⓘ';

/// The painted texts under 4.5:1, with their colour and ground. Left out: a text whose middle is on a picture or on a
/// control that is off, the `EMPTY_PILLS` and, in the dark theme, the
/// `CHECK_BADGE`.
fn unreadable(h: &Harness<'_, AppModel>) -> (usize, Vec<String>) {
    let off: Vec<Rect> = h
        .query_all_by(|n| n.is_disabled())
        .map(|n| n.rect())
        .collect();
    let style = h.ctx.global_style();
    let (window, dark) = (style.visuals.panel_fill, style.visuals.dark_mode);
    let mut grounds: Vec<(Rect, Option<Color32>)> = vec![];
    let (mut seen, mut bad) = (0, vec![]);
    let mut visit = |s: &Shape, clip: Rect| match s {
        Shape::Rect(r) if r.brush.is_some() => grounds.push((r.rect.intersect(clip), None)),
        Shape::Rect(r) if r.fill.a() > 0 => grounds.push((r.rect.intersect(clip), Some(r.fill))),
        Shape::Mesh(m) => grounds.push((m.calc_bounds().intersect(clip), None)),
        Shape::Text(t) => {
            let middle = t.visual_bounding_rect().center();
            let text = t.galley.job.text.trim();
            if !clip.contains(middle)
                || text.is_empty()
                || EMPTY_PILLS.contains(&text)
                || (dark && text.starts_with(CHECK_BADGE))
                || off.iter().any(|r| r.contains(middle))
            {
                return;
            }
            let mut ground = Some(window);
            for (r, fill) in &grounds {
                if r.contains(middle) {
                    ground = fill.and_then(|f| {
                        if f.a() == 255 {
                            Some(f)
                        } else {
                            ground.map(|g| blend(f, g))
                        }
                    });
                }
            }
            let Some(ground) = ground else { return };
            seen += 1;
            for s in &t.galley.job.sections {
                let ink = match (t.override_text_color, s.format.color) {
                    (Some(c), _) => c,
                    (None, Color32::PLACEHOLDER) => t.fallback_color,
                    (None, c) => c,
                };
                let r = contrast(blend(ink, ground), ground);
                if r < 4.5 {
                    bad.push(format!(
                        "{r:.1} {ink:?} on {ground:?}: {:?}",
                        t.galley.job.text
                    ));
                }
            }
        }
        _ => {}
    };
    fn flat(s: &Shape, clip: Rect, f: &mut impl FnMut(&Shape, Rect)) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| flat(s, clip, f)),
            s => f(s, clip),
        }
    }
    for c in &h.output().shapes {
        flat(&c.shape, c.clip_rect, &mut visit);
    }
    (seen, bad)
}

/// Catches the one amber of both themes, egui's weak grey (0.6 of the text) and its light link blue.
#[test]
fn the_main_window_text_is_readable_in_both_themes() {
    let d = tempfile::tempdir().unwrap();
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for tab in [BottomTab::Problems, BottomTab::Files, BottomTab::Messages] {
            let mut m = support::opened(d.path());
            let set = sdc_gui::model::sets::views(&m)
                .iter()
                .find(|v| v.members.len() > 1)
                .expect("fixture: a set")
                .key
                .clone();
            m.select_set(&set);
            m.show_tab(tab);
            let mut h = Harness::builder()
                .with_context_setup(move |ctx| {
                    sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
                    ctx.set_theme(theme);
                })
                .with_size(egui::vec2(1600.0, 1000.0))
                .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
            h.run_steps(6);
            let (seen, mut bad) = unreadable(&h);
            assert!(seen > 40, "fixture: {seen} texts");
            bad.sort();
            bad.dedup();
            assert!(bad.is_empty(), "{theme:?} {tab:?}:\n{}", bad.join("\n"));
        }
    }
}

/// Note RJ9: a pointed-at group heading is readable too. Catches the weak colour on the fill a heading takes under the
/// pointer.
#[test]
fn a_hovered_group_is_readable_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let d = tempfile::tempdir().unwrap();
        let mut m = crate::checks::pbr_wall(d.path(), true, true);
        let id = sdc_gui::model::sets::views(&m)[0].id.clone();
        m.move_to_group(
            &[id],
            sdc_gui::model::set_groups::GroupTarget::New("Walls".into()),
        )
        .unwrap();
        m.set_group_excluded("Walls", true).unwrap();
        support::idle(&mut m);
        let mut h = Harness::builder()
            .with_context_setup(move |ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
                ctx.set_theme(theme);
            })
            .with_size(egui::vec2(1600.0, 1000.0))
            .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
        h.run_steps(6);
        h.get_by_label_contains("Group Walls, 1 set").hover();
        h.run_steps(6);
        let mut bad = unreadable(&h).1;
        bad.sort();
        bad.dedup();
        assert!(bad.is_empty(), "{theme:?}:\n{}", bad.join("\n"));
    }
}
