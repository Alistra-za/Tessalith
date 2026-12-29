//! The searchable path list (`ui::path_picker`): when it filters, what it says of a cut list, and the JSON
//! editor's use of it.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use sdc_gui::model::known_paths::KnownPaths;
use sdc_gui::model::AppModel;
use sdc_gui::ui::{path_picker, State};
use std::sync::Arc;
use support::*;

const CUT: &str = "The first 200 matches; type more to narrow them.";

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

/// Exactly the limit is the whole list: only one more says the list was cut.
#[test]
fn only_a_cut_list_says_it_is_one() {
    for (n, cut) in [(199, false), (200, false), (201, true)] {
        let h = picker(n);
        assert_eq!(h.query_by_label(CUT).is_some(), cut, "{n}");
        assert_eq!(
            h.query_all_by_label_contains(".dds").count(),
            n.min(200),
            "{n}"
        );
        if !cut {
            h.get_by_label(&format!("{n} of {n} paths"));
        }
    }
}

/// The known paths with one texture used in slot 2.
fn known(name: &str) -> KnownPaths {
    KnownPaths {
        textures: [(format!("textures/{name}.dds"), 1 << 1)].into(),
        ..KnownPaths::default()
    }
}

/// A new scan's list can live where the old one did; the picker must not take it for the old one.
#[test]
fn the_json_editor_picker_lists_the_new_scan_at_a_reused_address() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_known(known("first"));
    m.open_json_editor();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1600.0, 1200.0))
        .build_ui_state(
            |ui, (m, s): &mut (AppModel, State)| sdc_gui::ui::draw_with(ui, m, s),
            (m, State::default()),
        );
    h.run();
    h.query_all_by_label("+ key").next().unwrap().click();
    h.run();
    h.query_all_by_label_contains("Match")
        .last()
        .unwrap()
        .click();
    h.run();
    h.query_all_by_label("Match: exact, slot 2 (Normal)")
        .last()
        .unwrap()
        .click();
    h.run();
    h.run();
    let open = |h: &mut Harness<'static, (AppModel, State)>| {
        h.query_all_by_label("▾").last().unwrap().click();
        h.run();
        h.run();
    };
    open(&mut h);
    h.get_by_label("textures/first");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("textures/first").is_none(), "closed");
    let m = &mut h.state_mut().0;
    // What a new scan at the same address looks like: the list changes in place and `evidence_rev` moves, as
    // `set_known` moves it. The allocator gives no way to force the reuse through `set_known` itself.
    let at = Arc::as_ptr(&m.known);
    *Arc::make_mut(&mut m.known) = known("second");
    m.evidence_rev += 1;
    assert_eq!(Arc::as_ptr(&m.known), at, "premise: the same address");
    open(&mut h);
    h.get_by_label("textures/second");
}

/// Pickers opened one after another, each with its own id and list: only the live one's paths stay in memory.
#[test]
fn a_closed_pickers_list_is_not_kept() {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .build_ui_state(
            |ui, (salt, paths): &mut (usize, Arc<Vec<String>>)| {
                path_picker::list(ui, ("t", *salt), paths);
            },
            (0, Arc::new(vec![])),
        );
    let lists: Vec<_> = (1..=5)
        .map(|i| {
            *h.state_mut() = (i, Arc::new(vec![format!("t/{i}.dds")]));
            h.run();
            h.get_by_label(&format!("t/{i}.dds"));
            Arc::downgrade(&h.state().1)
        })
        .collect();
    let held = lists.iter().filter(|l| l.upgrade().is_some()).count();
    assert_eq!(held, 1);
}
