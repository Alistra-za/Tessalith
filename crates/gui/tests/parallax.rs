//! DECISIONS AH2 (owner, 2026-10-14): "Enable parallax" on the complex `_m`. Off writes alpha 0 (complex material on,
//! parallax off); a source without alpha cannot turn it on.
use crate::support;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use engine::config::{Subtype, Target};
use image::{ImageBuffer, Rgb, Rgba};
use sdc_gui::model::fields::{field_hidden, field_view};
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use serde_json::json;
use std::path::Path;
use std::time::Duration;
use support::idle;
use support::session;

const IRON_M: &str = "m/iron_m.png";
const BOLT_M: &str = "m/bolt_m.png";

/// `iron`: a diffuse and an `_m` with a varying (height) alpha. `bolt`: a diffuse and an RGB-only `_m`.
fn fixture(dir: &Path) -> AppModel {
    let r = dir.join("m");
    std::fs::create_dir_all(&r).unwrap();
    let rgb = |x: u32, y: u32| [(x * 4) as u8, (y * 4) as u8, 90u8];
    for base in ["iron", "bolt"] {
        ImageBuffer::from_fn(64, 64, |x, y| Rgb(rgb(x, y)))
            .save(r.join(format!("{base}.png")))
            .unwrap();
    }
    ImageBuffer::from_fn(64, 64, |x, y| {
        let [a, b, c] = rgb(x, y);
        Rgba([a, b, c, (40 + x * 2) as u8])
    })
    .save(r.join("iron_m.png"))
    .unwrap();
    ImageBuffer::from_fn(64, 64, |x, y| Rgb(rgb(x, y)))
        .save(r.join("bolt_m.png"))
        .unwrap();
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::High;
    m.open_folder(dir.to_path_buf());
    idle(&mut m);
    m
}

fn parallax(m: &AppModel, key: &str) -> Option<bool> {
    m.item(key)
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .profile
        .alpha
        .parallax
}

fn editor(mut m: AppModel, set: &str) -> Harness<'static, AppModel> {
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with(set))
        .expect("the set")
        .key
        .clone();
    m.select_set(&key);
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h
}

fn settle(h: &mut Harness<'static, AppModel>) {
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
}

#[test]
fn the_complex_m_card_checkbox_turns_parallax_off_in_one_undo_step() {
    let d = tempfile::tempdir().unwrap();
    let m = fixture(d.path());
    assert_eq!(
        m.item(IRON_M)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .subtype,
        Subtype::ComplexMaterial
    );
    assert_eq!(parallax(&m, IRON_M), Some(true), "varying alpha: on");
    let mut h = editor(m, "m/iron");
    h.run();
    h.get_by_label("Enable parallax").click();
    settle(&mut h);
    let m = h.state_mut();
    assert_eq!(
        m.project
            .as_ref()
            .unwrap()
            .file_value(IRON_M, "alpha.parallax"),
        Some(json!(false))
    );
    assert_eq!(parallax(m, IRON_M), Some(false));
    m.undo();
    idle(m);
    assert_eq!(
        m.project
            .as_ref()
            .unwrap()
            .file_value(IRON_M, "alpha.parallax"),
        None,
        "one undo step takes the toggle back"
    );
    assert_eq!(parallax(m, IRON_M), Some(true));
}

#[test]
fn the_settings_row_shows_only_for_complex_material_and_locks_without_source_alpha() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    let job = m.item(IRON_M).unwrap().job.clone().unwrap();
    let v = field_view(m.target, &job, "alpha.parallax").expect("a parallax row");
    assert_eq!(
        (v.label, v.value.clone(), v.lock),
        ("Enable parallax", json!(true), None)
    );
    assert!(!field_hidden(&job.profile, "alpha.parallax"));
    let diffuse = m.item("m/iron.png").unwrap().job.clone().unwrap();
    assert!(field_hidden(&diffuse.profile, "alpha.parallax"));

    m.set_field(BOLT_M, "subtype", json!(Subtype::ComplexMaterial));
    idle(&mut m);
    let job = m.item(BOLT_M).unwrap().job.clone().unwrap();
    assert_eq!(job.profile.alpha.parallax, Some(false), "no alpha: off");
    let v = field_view(Target::Cs, &job, "alpha.parallax").unwrap();
    assert!(
        v.lock.is_some_and(|w| w.contains("no alpha")),
        "{:?}",
        v.lock
    );
}

#[test]
fn parallax_resets_name_their_file_in_one_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    m.set_field(BOLT_M, "subtype", json!(Subtype::ComplexMaterial));
    idle(&mut m);
    m.edit_docs("move", None, true, |_, s| {
        s.remove_member("m/bolt", BOLT_M);
        s.add_member("m/iron", BOLT_M);
    });
    idle(&mut m);
    for key in [IRON_M, BOLT_M] {
        m.set_field(key, "alpha.parallax", json!(false));
        idle(&mut m);
    }
    let mut h = editor(m, "m/iron");
    h.run();
    assert_eq!(h.query_all_by_label("Enable parallax").count(), 2);
    assert_eq!(h.query_all_by_label("Reset Enable parallax").count(), 0);
    h.get_by_label("Reset iron_m.png Enable parallax");
    h.get_by_label("Reset bolt_m.png Enable parallax").click();
    settle(&mut h);
    let doc = h.state().project.as_ref().unwrap();
    assert_eq!(doc.file_value(BOLT_M, "alpha.parallax"), None);
    assert_eq!(doc.file_value(IRON_M, "alpha.parallax"), Some(json!(false)));
}

/// Fix round 1: a box ticked by the texture's own entry on a source without alpha is locked; the reset next to it
/// clears the entry.
#[test]
fn a_locked_ticked_box_has_a_reset() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    m.set_field(BOLT_M, "subtype", json!(Subtype::ComplexMaterial));
    idle(&mut m);
    m.set_field(BOLT_M, "alpha.parallax", json!(true));
    idle(&mut m);
    let job = m.item(BOLT_M).unwrap().job.clone().unwrap();
    let v = field_view(Target::Cs, &job, "alpha.parallax").unwrap();
    assert!(v.lock.is_some() && v.edited, "{v:?}");
    let mut h = editor(m, "m/bolt");
    h.run();
    h.get_by_label("Reset bolt_m.png Enable parallax").click();
    settle(&mut h);
    let m = h.state_mut();
    assert_eq!(
        m.project
            .as_ref()
            .unwrap()
            .file_value(BOLT_M, "alpha.parallax"),
        None
    );
    assert_eq!(parallax(m, BOLT_M), Some(false));
}

/// Fix round 1: an explicit `remove` hides the row with its own reason; each hidden field has its own reason.
#[test]
fn hidden_rows_say_why() {
    use sdc_gui::model::fields::hidden_reason;
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    m.set_field(IRON_M, "alpha.policy", json!("remove"));
    idle(&mut m);
    let p = m.item(IRON_M).unwrap().job.clone().unwrap().profile;
    assert_eq!(
        hidden_reason(&p, "alpha.parallax"),
        Some("alpha removed: 255")
    );
    let diffuse = m.item("m/iron.png").unwrap().job.clone().unwrap().profile;
    assert_eq!(
        hidden_reason(&diffuse, "alpha.parallax"),
        Some("complex material _m only")
    );
    assert_eq!(
        hidden_reason(&diffuse, "mips.coverage"),
        Some("used only by cutout and cutout + blend")
    );
}

/// Note FS1 (T12): the box shows the landed plan, so it waits while an edit is planned: a second click sent the first
/// one's value again. Its reset compares with nothing and stays.
#[test]
fn the_parallax_box_waits_for_the_plan() {
    use eframe::egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    fn off(h: &Harness<'static, AppModel>) -> bool {
        let tick = support::widget(h, Role::CheckBox, "Enable parallax");
        tick.accesskit_node().is_disabled()
    }
    let own = |h: &Harness<'static, AppModel>| {
        let doc = h.state().project.as_ref().unwrap();
        doc.file_value(IRON_M, "alpha.parallax")
    };
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(fixture(d.path()), "m/iron");
    support::instant_tips(&h.ctx);
    h.run();
    assert!(!off(&h), "premise");
    h.state_mut().hold_plan_results = true;
    h.get_by_label("Enable parallax").click();
    h.run_steps(4);
    assert_eq!(own(&h), Some(json!(false)));
    assert!(h.state().plan_wait(), "premise");
    let steps = h.state().history.undo.len();
    assert!(off(&h));
    h.get_by_label("Enable parallax").click();
    let at = |h: &Harness<'_, AppModel>| h.get_by_label("Enable parallax").rect();
    assert!(support::hover_says(
        &mut h,
        at,
        "Wait for the plan to finish"
    ));
    assert_eq!(own(&h), Some(json!(false)));
    assert_eq!(h.state().history.undo.len(), steps);
    h.state_mut().hold_plan_results = false;
    settle(&mut h);
    assert_eq!(parallax(h.state(), IRON_M), Some(false));
    assert!(!off(&h));
    h.get_by_label("Enable parallax").click();
    settle(&mut h);
    assert_eq!(parallax(h.state(), IRON_M), Some(true));
}

#[test]
fn a_failed_plan_allows_switching_parallax_back() {
    use egui_kittest::kittest::NodeT;
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(fixture(d.path()), "m/iron");
    support::instant_tips(&h.ctx);
    h.run();
    h.state_mut().hold_plan_results = true;
    h.get_by_label("Enable parallax").click();
    h.run_steps(4);
    assert!(h.state().plan_wait());
    crate::sets_model::fail_the_plan(h.state_mut());
    h.run_steps(4);
    assert!(!h
        .get_by_label("Enable parallax")
        .accesskit_node()
        .is_disabled());
    h.state_mut().hold_plan_results = false;
    h.get_by_label("Enable parallax").click();
    settle(&mut h);
    assert_eq!(parallax(h.state(), IRON_M), Some(true));
    assert_eq!(
        h.state()
            .project
            .as_ref()
            .unwrap()
            .file_value(IRON_M, "alpha.parallax"),
        Some(json!(true))
    );
}

#[test]
fn a_failed_parallax_reset_leaves_no_second_reset_on_a_loose_map() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fixture(d.path());
    m.set_field(IRON_M, "alpha.parallax", json!(false));
    idle(&mut m);
    let mut h = editor(m, "m/iron");
    h.run();
    let reset = "Reset iron_m.png Enable parallax";
    h.state_mut().hold_plan_results = true;
    h.get_by_label(reset).click();
    h.run_steps(4);
    assert!(h.state().plan_wait());
    crate::sets_model::fail_the_plan(h.state_mut());
    h.run_steps(4);
    h.get_by_label("Enable parallax");
    assert!(h.query_by_label(reset).is_none());
}
