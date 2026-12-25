//! Note RJ9: painted text has a contrast of 4.5:1 on what is painted under it, in both themes.
use crate::support::{self, readable::unreadable};
use eframe::egui;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use sdc_gui::model::bottom::BottomTab;
use sdc_gui::model::AppModel;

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
