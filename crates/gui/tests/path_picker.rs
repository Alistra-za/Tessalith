//! The searchable path list (`ui::path_picker`): when it filters.
use eframe::egui;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use sdc_gui::ui::path_picker;
use std::sync::Arc;

/// The list alone over `n` names `t/00000.dds`.
fn picker(n: usize) -> Harness<'static, Arc<Vec<String>>> {
    let paths: Vec<String> = (0..n).map(|i| format!("t/{i:05}.dds")).collect();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(800.0, 800.0))
        .build_ui_state(
            |ui, paths: &mut Arc<Vec<String>>| {
                path_picker::list(ui, "t", paths);
            },
            Arc::new(paths),
        );
    h.run();
    h
}

#[test]
fn an_open_picker_filters_only_when_the_list_or_the_text_changes() {
    let mut h = picker(1000);
    let before = path_picker::filter_passes();
    h.run_steps(5);
    assert_eq!(path_picker::filter_passes(), before, "still frames");
    h.get_by_label("Filter paths").focus();
    h.run();
    h.get_by_label("Filter paths").type_text("00007");
    h.run();
    h.get_by_label("t/00007.dds");
    assert_eq!(path_picker::filter_passes(), before + 1, "a changed text");
    *h.state_mut() = Arc::new(vec!["u/00007.dds".into()]);
    h.run();
    h.get_by_label("u/00007.dds");
    assert_eq!(path_picker::filter_passes(), before + 2, "a changed list");
}
