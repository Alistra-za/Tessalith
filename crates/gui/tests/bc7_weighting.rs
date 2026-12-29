//! DECISIONS Note CP (owner, 2026-10-21): the "BC7 weighting" dropdown replaces the Perceptual check box. One row,
//! two fields: `encoder.perceptual` and `encoder.bc7_weights`.
use crate::support;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::codes::Code;
use engine::config::{Bc7Weights, ColorTag, Format};
use sdc_gui::model::bulk::BulkOp;
use sdc_gui::model::fields::{
    field_view, hidden_reason, weighting_option_lock, WEIGHTING, WEIGHTING_OPTIONS,
};
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;
use support::idle;
use support::*;

const ROCK: &str = "landscape/rock01.png";
const NORMAL: &str = "landscape/rock01_normal.png";

fn ready(dir: &Path) -> AppModel {
    let mut m = opened(dir);
    decide_all(&mut m);
    m
}

/// `ready` with `sdc_toml` written into the project folder first (an inherited layer).
fn ready_with(dir: &Path, sdc_toml: &str) -> AppModel {
    let root = mod_folder(dir);
    std::fs::write(root.join("sdc.toml"), sdc_toml).unwrap();
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    idle(&mut m);
    decide_all(&mut m);
    m
}

/// A texture's own `encoder.perceptual` and `encoder.bc7_weights`.
type Own = (Option<Value>, Option<Value>);

fn own(m: &AppModel, key: &str) -> Own {
    let p = m.project.as_ref().unwrap();
    (
        p.file_value(key, "encoder.perceptual"),
        p.file_value(key, WEIGHTING),
    )
}

fn row_value(m: &AppModel, key: &str) -> Value {
    let job = m.item(key).unwrap().job.clone().unwrap();
    field_view(m.target, &job, WEIGHTING).unwrap().value
}

/// What the encoder gets: perceptual, and the weights it applies (`linear` is the plain call, as unset is).
fn encode_params(m: &AppModel, key: &str) -> (bool, Option<Bc7Weights>) {
    let job = m.item(key).unwrap().job.as_ref().unwrap();
    let e = &job.profile.encoder;
    (
        e.perceptual,
        e.bc7_weights.filter(|w| *w != Bc7Weights::Linear),
    )
}

fn ignored(m: &AppModel, key: &str) -> bool {
    m.item(key)
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .warnings
        .iter()
        .any(|w| w.code == Code::EncWeightsIgnored)
}

fn harness(mut m: AppModel) -> Harness<'static, AppModel> {
    open_texture_groups(&mut m); // groups default to closed; this test reads rows inside them
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h
}

/// Opens the settings panel's BC7 weighting combo (named "BC7 weighting", M4) and picks `label`.
fn pick(h: &mut Harness<'static, AppModel>, label: &str) {
    let combos: Vec<_> = h
        .query_all_by_role(Role::ComboBox)
        .filter(|n| n.accesskit_node().label().as_deref() == Some("BC7 weighting"))
        .collect();
    assert_eq!(combos.len(), 1, "one named BC7 weighting combo");
    combos[0].click();
    h.run();
    h.get_by_label(label).click();
    h.run();
    idle(h.state_mut());
    h.run();
}

/// The GUI's options are every `Bc7Weights` value (`ALL`, tied to the enum) plus Perceptual, so a new variant is
/// offered and picked by the kittest below.
#[test]
fn the_options_cover_every_weighting() {
    let mut values: Vec<&str> = WEIGHTING_OPTIONS.iter().map(|o| o.0).collect();
    values.retain(|v| *v != "perceptual");
    let all: Vec<Value> = Bc7Weights::ALL.iter().map(|w| json!(w)).collect();
    assert_eq!(values.iter().map(|v| json!(v)).collect::<Vec<_>>(), all);
}

/// Note LN: the dropdown lists Linear, Perceptual, then Alpha x2, x4, x8, x16, x32 and x64, in that order, and picking
/// Alpha x64 writes `bc7_weights = "alpha64"`.
#[test]
fn the_dropdown_lists_the_alpha_weights_in_order_and_alpha64_writes_its_value() {
    let labels: Vec<&str> = WEIGHTING_OPTIONS.iter().map(|o| o.1).collect();
    assert_eq!(
        labels,
        [
            "Linear",
            "Perceptual",
            "Alpha ×2",
            "Alpha ×4",
            "Alpha ×8",
            "Alpha ×16",
            "Alpha ×32",
            "Alpha ×64"
        ]
    );
    let d = tempfile::tempdir().unwrap();
    let mut m = ready(d.path());
    m.select_item(ROCK);
    let mut h = harness(m);
    h.run();
    pick(&mut h, "Alpha ×64");
    let m = h.state();
    assert_eq!(own(m, ROCK), (None, Some(json!("alpha64"))));
    assert_eq!(row_value(m, ROCK), json!("alpha64"));
    assert_eq!(encode_params(m, ROCK), (false, Some(Bc7Weights::Alpha64)));
}

/// Picking each option in the settings panel, one after the other, with nothing inherited: Perceptual sets perceptual
/// and clears the weights; a weighting or Linear over an own value writes both fields, as the row does not prove what
/// is inherited then (Note PB6).
#[test]
fn picking_each_option_sets_the_two_fields() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready(d.path());
    let p = m.item(ROCK).unwrap().job.clone().unwrap().profile;
    assert_eq!(p.format, Format::Bc7);
    m.select_item(ROCK);
    let mut h = harness(m);
    h.run();
    let combo = h.get_by_role_and_label(Role::ComboBox, "BC7 weighting");
    assert_eq!(combo.accesskit_node().value().as_deref(), Some("Linear"));
    // Every option once, Linear last, so each pick changes the value.
    let order = WEIGHTING_OPTIONS
        .iter()
        .filter(|o| o.0 != "linear")
        .chain(WEIGHTING_OPTIONS.iter().filter(|o| o.0 == "linear"));
    for &(value, label, _) in order {
        pick(&mut h, label);
        let want = match value {
            "perceptual" => (Some(json!(true)), None),
            w => (Some(json!(false)), Some(json!(w))),
        };
        let m = h.state();
        assert_eq!(own(m, ROCK), want, "{label}");
        assert_eq!(row_value(m, ROCK), json!(value), "{label}");
        let weights = serde_json::from_value::<Bc7Weights>(json!(value))
            .ok()
            .filter(|w| *w != Bc7Weights::Linear);
        assert_eq!(
            encode_params(m, ROCK),
            (value == "perceptual", weights),
            "{label}"
        );
        assert!(!ignored(m, ROCK), "{label}");
    }
}

/// Fix round 1, I1: with an inherited `perceptual = true`, Linear and Alpha x8 override it per file.
#[test]
fn an_inherited_perceptual_is_overridden_per_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_with(d.path(), "[defaults]\nencoder.perceptual = true\n");
    assert_eq!(encode_params(&m, ROCK), (true, None));
    m.select_item(ROCK);
    let mut h = harness(m);
    h.run();
    pick(&mut h, "Linear");
    let m = h.state();
    assert_eq!(own(m, ROCK), (Some(json!(false)), Some(json!("linear"))));
    assert_eq!(encode_params(m, ROCK), (false, None));
    assert_eq!(row_value(m, ROCK), json!("linear"));
    assert!(!ignored(m, ROCK));
    pick(&mut h, "Alpha ×8");
    let m = h.state();
    assert_eq!(own(m, ROCK), (Some(json!(false)), Some(json!("alpha8"))));
    assert_eq!(encode_params(m, ROCK), (false, Some(Bc7Weights::Alpha8)));
    assert!(!ignored(m, ROCK));
}

/// Fix round 1, I1: with an inherited `bc7_weights = "alpha8"`, Linear writes `linear`, and Alpha x8 then needs no
/// perceptual write of its own.
#[test]
fn an_inherited_weighting_is_overridden_per_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_with(d.path(), "[defaults]\nencoder.bc7_weights = \"alpha8\"\n");
    assert_eq!(encode_params(&m, ROCK), (false, Some(Bc7Weights::Alpha8)));
    m.select_item(ROCK);
    let mut h = harness(m);
    h.run();
    pick(&mut h, "Linear");
    let m = h.state();
    assert_eq!(own(m, ROCK), (Some(json!(false)), Some(json!("linear"))));
    assert_eq!(encode_params(m, ROCK), (false, None));
    assert_eq!(row_value(m, ROCK), json!("linear"));
    assert!(!ignored(m, ROCK));
    pick(&mut h, "Alpha ×8");
    let m = h.state();
    assert_eq!(encode_params(m, ROCK), (false, Some(Bc7Weights::Alpha8)));
    assert_eq!(own(m, ROCK).1, Some(json!("alpha8")));
    assert!(!ignored(m, ROCK));
}

/// Note PB6: an own value hides a different inherited one. One Linear pick overrides both, in one undo step.
#[test]
fn linear_once() {
    // (inherited layer, the own value written first)
    for (toml, first) in [
        ("[defaults]\nencoder.bc7_weights = \"alpha8\"\n", "alpha16"),
        ("[defaults]\nencoder.perceptual = true\n", "perceptual"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready_with(d.path(), toml);
        m.set_field(ROCK, WEIGHTING, json!(first));
        idle(&mut m);
        assert_eq!(row_value(&m, ROCK), json!(first), "{toml}");
        assert!(own(&m, ROCK) != (None, None), "{toml}: an own value");
        m.select_item(ROCK);
        let steps = m.history.undo.len();
        let mut h = harness(m);
        h.run();
        pick(&mut h, "Linear");
        idle(h.state_mut());
        h.run();
        let m = h.state();
        assert_eq!(row_value(m, ROCK), json!("linear"), "{toml}");
        assert_eq!(encode_params(m, ROCK), (false, None), "{toml}");
        assert_eq!(
            own(m, ROCK),
            (Some(json!(false)), Some(json!("linear"))),
            "{toml}"
        );
        assert_eq!(m.history.undo.len(), steps + 1, "{toml}: one step");
    }
}

/// The row's reset clears both fields; a texture's own `perceptual = true` marks the row edited.
#[test]
fn the_reset_clears_both_fields() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready(d.path());
    m.set_field(ROCK, WEIGHTING, json!("perceptual"));
    idle(&mut m);
    let job = m.item(ROCK).unwrap().job.clone().unwrap();
    let v = field_view(m.target, &job, WEIGHTING).unwrap();
    assert!(v.edited && v.provenance == "project_file", "{v:?}");
    // Both of the texture's own fields set (perceptual wins); the reset clears both.
    m.project
        .as_mut()
        .unwrap()
        .set_file_value(ROCK, WEIGHTING, &json!("alpha8"));
    m.clear_field(ROCK, WEIGHTING);
    idle(&mut m);
    assert_eq!(own(&m, ROCK), (None, None));
    assert_eq!(row_value(&m, ROCK), json!("linear"));
}

/// Perceptual keeps the old row's lock (colour without data alpha); the weightings stay open on a normal map. The row
/// shows only for BC7.
#[test]
fn perceptual_keeps_its_lock_and_the_row_is_bc7_only() {
    let d = tempfile::tempdir().unwrap();
    let m = ready(d.path());
    let job = m.item(NORMAL).unwrap().job.clone().unwrap();
    let n = job.profile.clone();
    assert_eq!(n.format, Format::Bc7);
    assert!(weighting_option_lock(m.target, &n, "perceptual").is_some());
    assert_eq!(weighting_option_lock(m.target, &n, "alpha16"), None);
    assert_eq!(hidden_reason(&n, WEIGHTING), None);
    assert_eq!(field_view(m.target, &job, WEIGHTING).unwrap().lock, None);
    let mut j = job.clone();
    j.profile.format = Format::Bc3;
    assert_eq!(hidden_reason(&j.profile, WEIGHTING), Some("BC7 only"));
    assert_eq!(
        field_view(m.target, &j, WEIGHTING).unwrap().lock,
        Some("BC7 only")
    );
}

#[test]
fn the_bc6h_effort_dropdown_shares_the_visible_ladder() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready(d.path());
    m.set_field(ROCK, "subtype", json!("hdr_sky"));
    idle(&mut m);
    let p = m.item(ROCK).unwrap().job.clone().unwrap().profile;
    assert_eq!(p.format, Format::Bc6hUf16);
    m.select_item(ROCK);
    let mut h = harness(m);
    h.run();
    let combo = h.get_by_role_and_label(Role::ComboBox, "Effort");
    assert_eq!(combo.accesskit_node().value().as_deref(), Some("Default"));
    combo.click();
    h.run();
    let combo = h.get_by_role_and_label(Role::ComboBox, "Effort");
    let labels: Vec<_> = combo
        .query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    assert_eq!(labels, ["Fast", "Default", "Max"]);
}

/// Fix round 1, M1: leaving BC7 drops the texture's own weighting, so no hidden value keeps warning.
#[test]
fn a_format_change_away_from_bc7_drops_the_weighting() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready(d.path());
    m.set_field(ROCK, WEIGHTING, json!("alpha8"));
    idle(&mut m);
    m.set_format(ROCK, Format::Bc7, ColorTag::Unorm);
    idle(&mut m);
    assert_eq!(own(&m, ROCK).1, Some(json!("alpha8")), "BC7 keeps it");
    m.set_field(ROCK, "alpha.policy", json!("blend"));
    idle(&mut m);
    m.set_format(ROCK, Format::Bc3, ColorTag::Unorm);
    idle(&mut m);
    assert_eq!(own(&m, ROCK).1, None);
    assert!(!ignored(&m, ROCK));
}

/// Trace-debug 2026-11-04 #4 (Note FO4): a bulk Linear overrides the inherited weighting on every texture, not on the
/// last one alone, in one undo step and one plan (Note PB6).
#[test]
fn bulk_linear_overrides_every_hidden_inherited() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_with(d.path(), "[defaults]\nencoder.bc7_weights = \"alpha8\"\n");
    let leaf = "landscape/leaf.png".to_string();
    let keys = vec![ROCK.to_string(), leaf.clone()];
    for k in &keys {
        m.project
            .as_mut()
            .unwrap()
            .set_file_value(k, WEIGHTING, &json!("alpha16"));
    }
    idle(&mut m);
    let (steps, plans) = (m.history.undo.len(), m.generation());
    m.apply_bulk_edit(&keys, WEIGHTING, BulkOp::Set(json!("linear")));
    idle(&mut m);
    assert_eq!(m.generation() - plans, 1, "re-plans");
    assert_eq!(m.history.undo.len() - steps, 1, "undo steps");
    for k in &keys {
        assert_eq!(row_value(&m, k), json!("linear"), "{k}");
        assert_eq!(encode_params(&m, k), (false, None), "{k}");
        assert_eq!(
            own(&m, k),
            (Some(json!(false)), Some(json!("linear"))),
            "{k}"
        );
    }
    m.undo();
    idle(&mut m);
    for k in &keys {
        assert_eq!(own(&m, k), (None, Some(json!("alpha16"))), "{k}: one Undo");
    }
}

/// Bulk: Perceptual skips the normal map with the lock's reason; Alpha ×16 reaches both. Copy settings carries a
/// perceptual pick, which lives in the other field.
#[test]
fn bulk_and_copy_handle_both_fields() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready(d.path());
    let keys = vec![ROCK.to_string(), NORMAL.to_string()];
    m.apply_bulk_edit(&keys, WEIGHTING, BulkOp::Set(json!("perceptual")));
    idle(&mut m);
    assert_eq!(own(&m, ROCK), (Some(json!(true)), None));
    assert_eq!(own(&m, NORMAL), (None, None));
    assert!(
        m.bulk
            .report
            .as_deref()
            .is_some_and(|r| r.contains("1 of 2")),
        "{:?}",
        m.bulk.report
    );
    m.apply_bulk_edit(&keys, WEIGHTING, BulkOp::Set(json!("alpha16")));
    idle(&mut m);
    let x16 = Some(json!("alpha16"));
    assert_eq!(
        own(&m, ROCK),
        (Some(json!(false)), x16.clone()),
        "over its own"
    );
    assert_eq!(own(&m, NORMAL), (None, x16));
    m.set_field(ROCK, WEIGHTING, json!("perceptual"));
    idle(&mut m);
    let leaf = "landscape/leaf.png".to_string();
    m.apply_copy_settings(ROCK, std::slice::from_ref(&leaf), &[WEIGHTING.into()]);
    idle(&mut m);
    assert_eq!(own(&m, &leaf), (Some(json!(true)), None));
}

/// Note PB6: while the full plan of a Linear pick is out, or after it failed, a newer choice on the row wins: another
/// pick, the row's reset, Reset all settings. Undo and Redo of both restore each as it was made.
#[test]
fn a_newer_weighting_pick_wins_over_one_that_waits() {
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    type Newer = fn(&mut AppModel);
    let rows: [(&str, Newer, Own, Bc7Weights); 3] = [
        (
            "another pick",
            |m| m.set_field(ROCK, WEIGHTING, json!("alpha4")),
            (Some(json!(false)), Some(json!("alpha4"))),
            Bc7Weights::Alpha4,
        ),
        (
            "reset",
            |m| m.clear_field(ROCK, WEIGHTING),
            (None, None),
            Bc7Weights::Alpha8,
        ),
        (
            "reset all",
            |m| m.reset_all_settings(&[ROCK.to_string()]),
            (None, None),
            Bc7Weights::Alpha8,
        ),
    ];
    for (what, newer, want, encoded) in rows {
        for fails in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let mut m = ready_with(d.path(), "[defaults]\nencoder.bc7_weights = \"alpha8\"\n");
            m.set_field(ROCK, "format", json!("bc7"));
            idle(&mut m);
            m.set_field(ROCK, WEIGHTING, json!("alpha16"));
            idle(&mut m);
            let steps = m.history.undo.len();
            m.hold_plan_results = true;
            m.set_field(ROCK, WEIGHTING, json!("linear"));
            // Only the partial plan lands: the row can be edited again while the full plan is out.
            let end = std::time::Instant::now() + Duration::from_secs(60);
            let mut full = vec![];
            while m.plan_wait() {
                assert!(std::time::Instant::now() < end, "no partial plan");
                m.poll();
                for x in m.take_held() {
                    match x {
                        WorkerMsg::Partial { .. } => m.handle_held(x),
                        _ => full.push(x),
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(
                encode_params(&m, ROCK),
                (false, None),
                "the fast re-plan shows the pick"
            );
            if fails {
                m.handle_held(WorkerMsg::Planned {
                    generation: m.generation(),
                    result: Err(PlanFailure {
                        message: "the plan failed".into(),
                        exit_code: 3,
                    }),
                });
                m.dialog = None;
            }
            newer(&mut m);
            m.hold_plan_results = false;
            for x in full {
                m.sender().send(x).unwrap();
            }
            m.replan();
            idle(&mut m);
            assert_eq!(own(&m, ROCK), want.clone(), "{what}, {fails}");
            assert_eq!(encode_params(&m, ROCK), (false, Some(encoded)), "{what}");
            let newer_steps = m.history.undo.len() - steps - 1;
            for _ in 0..=newer_steps {
                m.undo();
            }
            idle(&mut m);
            assert_eq!(own(&m, ROCK).1, Some(json!("alpha16")), "{what}: undone");
            m.redo();
            idle(&mut m);
            assert_eq!(own(&m, ROCK).1, Some(json!("linear")), "{what}: redone");
        }
    }
}

/// Lands the fast re-plan of the last edit and holds the full one, then drops its result: what was picked has to stand on
/// what the edit wrote.
fn land_partial(m: &mut AppModel) {
    use sdc_gui::worker::WorkerMsg;
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while m.plan_wait() {
        assert!(std::time::Instant::now() < end, "no partial plan");
        m.poll();
        for x in m.take_held() {
            if matches!(x, WorkerMsg::Partial { .. }) {
                m.handle_held(x);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Lets a held project plan again and settle.
fn settle(m: &mut AppModel) {
    m.hold_plan_results = false;
    m.take_held();
    m.replan();
    idle(m);
}

/// Rock01 with its own Alpha x16, saved, over an inherited Alpha x8, and Linear just picked: the fast re-plan has landed,
/// the full one has not. The full plan is what used to complete the pick.
fn linear_over_x16(dir: &Path) -> AppModel {
    let mut m = ready_with(dir, "[defaults]\nencoder.bc7_weights = \"alpha8\"\n");
    m.set_field(ROCK, "format", json!("bc7"));
    idle(&mut m);
    m.set_field(ROCK, WEIGHTING, json!("alpha16"));
    idle(&mut m);
    m.save().unwrap();
    m.hold_plan_results = true;
    m.set_field(ROCK, WEIGHTING, json!("linear"));
    land_partial(&mut m);
    m
}

const LINEAR: (bool, Option<Bc7Weights>) = (false, None);

/// Note PB6 (R2-01): an unrelated edit and its Undo, before the full plan lands, leave the Linear pick in force, and so
/// does the Redo. Catches a pick completed by something an Undo can drop.
#[test]
fn undoing_another_edit_keeps_a_fresh_weighting_pick() {
    let d = tempfile::tempdir().unwrap();
    let mut m = linear_over_x16(d.path());
    m.set_field(NORMAL, "mips.filter", json!("tent"));
    m.undo();
    settle(&mut m);
    assert_eq!(encode_params(&m, ROCK), LINEAR, "undone");
    m.redo();
    idle(&mut m);
    assert_eq!(encode_params(&m, ROCK), LINEAR, "redone");
    let p = m.project.as_ref().unwrap();
    assert_eq!(p.file_value(NORMAL, "mips.filter"), Some(json!("tent")));
}

/// Note PB6 (R2-02): a Save before the full plan lands writes the whole pick, through the Save button and through the
/// unsaved-changes question of opening another folder. Catches a file that holds half a pick.
#[test]
fn a_save_right_after_a_weighting_pick_saves_the_pick() {
    for dialog in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = linear_over_x16(d.path());
        let root = m.root.clone().unwrap();
        let od = tempfile::tempdir().unwrap();
        let other = mod_folder(od.path());
        if dialog {
            assert!(!m.request_open(other.clone()), "the question is asked");
            m.resolve_open_unsaved(other, true);
        } else {
            m.save().unwrap();
            m.open_folder(other);
        }
        m.hold_plan_results = false;
        m.take_held();
        idle(&mut m);
        m.open_folder(root);
        idle(&mut m);
        assert_eq!(encode_params(&m, ROCK), LINEAR, "dialog {dialog}");
    }
}

/// Two textures share the table `landscape/big`: each encodes with the weighting picked on it, and the table stays. Catches
/// a pick that reaches the other texture through that table.
#[test]
fn a_weighting_pick_leaves_the_other_texture_of_a_shared_table_alone() {
    const BIG: &str = "landscape/Big.png";
    const ALIASED: &str = "landscape/big.tga";
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    for n in [BIG, ALIASED] {
        image::RgbImage::from_pixel(64, 64, image::Rgb([90, 80, 70]))
            .save(root.join(n))
            .unwrap();
    }
    std::fs::write(
        root.join("sdc.toml"),
        "[defaults]\nencoder.bc7_weights = \"alpha8\"\n\
         [files.\"landscape/big\"]\nsubtype = \"diffuse\"\nformat = \"bc7\"\nencoder.bc7_weights = \"alpha16\"\n\
         [inputs.\"landscape/big.tga\"]\nas = \"pbr/copper.tga\"\n",
    )
    .unwrap();
    let settings = GuiSettings {
        export_folder: Some(d.path().join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.open_folder(root);
    idle(&mut m);
    for k in [BIG, ALIASED] {
        assert_eq!(
            encode_params(&m, k),
            (false, Some(Bc7Weights::Alpha16)),
            "premise: {k}"
        );
    }
    let shared = |m: &AppModel| {
        let doc = m.project.as_ref().unwrap();
        doc.exact_file_entry_text("landscape/big")
    };
    let table = shared(&m);
    m.hold_plan_results = true;
    m.set_field(BIG, WEIGHTING, json!("linear"));
    land_partial(&mut m);
    m.set_field(ALIASED, WEIGHTING, json!("alpha4"));
    settle(&mut m);
    assert_eq!(encode_params(&m, BIG), LINEAR);
    assert_eq!(
        encode_params(&m, ALIASED),
        (false, Some(Bc7Weights::Alpha4))
    );
    assert_eq!(shared(&m), table);
}

/// Note PB6 (R2-04): the reset of an own Linear over an inherited Perceptual fails to plan before its fast re-plan lands,
/// so the row still shows Linear. Alpha x4 picked over that stale row overrides the Perceptual it cannot show.
#[test]
fn a_weighting_pick_after_a_failed_plan_overrides_what_the_row_cannot_show() {
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_with(d.path(), "[defaults]\nencoder.perceptual = true\n");
    m.set_field(ROCK, WEIGHTING, json!("linear"));
    idle(&mut m);
    m.hold_plan_results = true;
    m.clear_field(ROCK, WEIGHTING);
    m.handle_held(WorkerMsg::Planned {
        generation: m.generation(),
        result: Err(PlanFailure {
            message: "the plan failed".into(),
            exit_code: 3,
        }),
    });
    m.dialog = None;
    assert_eq!(own(&m, ROCK), (None, None), "premise: the reset");
    assert_eq!(row_value(&m, ROCK), json!("linear"), "premise: stale");
    m.set_field(ROCK, WEIGHTING, json!("alpha4"));
    settle(&mut m);
    assert_eq!(encode_params(&m, ROCK), (false, Some(Bc7Weights::Alpha4)));
}

/// Note PB6: the fast re-plan already shows the pick and encodes it; the row never passes through what was inherited.
#[test]
fn the_fast_replan_shows_the_weighting_pick_at_once() {
    let d = tempfile::tempdir().unwrap();
    let m = linear_over_x16(d.path());
    assert_eq!(row_value(&m, ROCK), json!("linear"));
    assert_eq!(encode_params(&m, ROCK), LINEAR);
    assert_eq!(own(&m, ROCK), (Some(json!(false)), Some(json!("linear"))));
}

/// Note PB6: on a texture with no weighting of its own and a settled plan the row proves what is inherited, so a pick
/// writes only what it needs, also where another setting is its own. Catches a pick that always writes both fields.
#[test]
fn a_plain_textures_weighting_pick_writes_no_extra_key() {
    for (pick, want) in [
        ("linear", (None, None)),
        ("alpha8", (None, Some(json!("alpha8")))),
        ("perceptual", (Some(json!(true)), None)),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready(d.path());
        m.set_field(ROCK, "mips.filter", json!("tent"));
        idle(&mut m);
        m.set_field(ROCK, WEIGHTING, json!(pick));
        assert_eq!(own(&m, ROCK), want, "{pick}");
        idle(&mut m);
        assert_eq!(own(&m, ROCK), want, "{pick}: settled");
    }
}

/// Note PB6: data alpha holds an inherited Perceptual back, so the row shows no Perceptual to override. A pick writes
/// `perceptual = false` with the weights anyway, and they still apply when the alpha later stops being data. Controls:
/// a texture with no Perceptual inherited, under data alpha or not, gets the weights alone.
#[test]
fn a_pick_under_data_alpha_overrides_the_perceptual_it_holds_back() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_with(d.path(), "target = \"vanilla\"\n");
    const LEAF: &str = "landscape/leaf.png";
    m.set_field(LEAF, "alpha.policy", json!("data"));
    idle(&mut m);
    m.set_field(LEAF, "format", json!("bc7"));
    idle(&mut m);
    assert_eq!(encode_params(&m, LEAF), LINEAR, "premise: held back");
    m.set_field(LEAF, WEIGHTING, json!("alpha4"));
    idle(&mut m);
    assert_eq!(own(&m, LEAF), (Some(json!(false)), Some(json!("alpha4"))));
    m.set_field(LEAF, "alpha.policy", json!("blend"));
    idle(&mut m);
    assert_eq!(encode_params(&m, LEAF), (false, Some(Bc7Weights::Alpha4)));

    let d = tempfile::tempdir().unwrap();
    let mut m = ready(d.path());
    // A plain texture, and a normal map under data alpha: no Perceptual is held back, so no `perceptual` key.
    for (key, policy) in [(ROCK, "blend"), (NORMAL, "data")] {
        m.set_field(key, "alpha.policy", json!(policy));
        idle(&mut m);
        m.set_field(key, "format", json!("bc7"));
        idle(&mut m);
        assert!(!encode_params(&m, key).0, "premise: nothing inherited");
        m.set_field(key, WEIGHTING, json!("alpha4"));
        idle(&mut m);
        assert_eq!(own(&m, key), (None, Some(json!("alpha4"))), "{key}");
    }
}

/// Note PB6: the Linear and Perceptual picks on a texture whose Perceptual data alpha holds back write what they mean
/// and keep meaning it once the alpha is blend; so does Copy settings of a weighting onto it.
#[test]
fn every_pick_under_data_alpha_survives_the_alpha_changing() {
    const LEAF: &str = "landscape/leaf.png";
    let held = |d: &Path| {
        let mut m = ready_with(d, "target = \"vanilla\"\n");
        m.set_field(LEAF, "alpha.policy", json!("data"));
        idle(&mut m);
        m.set_field(LEAF, "format", json!("bc7"));
        idle(&mut m);
        assert_eq!(encode_params(&m, LEAF), LINEAR, "premise: held back");
        m
    };
    let rows = [
        (
            "linear",
            (Some(json!(false)), Some(json!("linear"))),
            LINEAR,
        ),
        ("perceptual", (Some(json!(true)), None), (true, None)),
    ];
    for (pick, keys, after) in rows {
        let d = tempfile::tempdir().unwrap();
        let mut m = held(d.path());
        m.set_field(LEAF, WEIGHTING, json!(pick));
        idle(&mut m);
        assert_eq!(own(&m, LEAF), keys, "{pick}: keys");
        m.set_field(LEAF, "alpha.policy", json!("blend"));
        idle(&mut m);
        assert_eq!(encode_params(&m, LEAF), after, "{pick}: after blend");
    }
    let d = tempfile::tempdir().unwrap();
    let mut m = held(d.path());
    m.set_field(ROCK, WEIGHTING, json!("alpha16"));
    idle(&mut m);
    m.apply_copy_settings(ROCK, &[LEAF.to_string()], &[WEIGHTING.to_string()]);
    idle(&mut m);
    assert_eq!(own(&m, LEAF), (Some(json!(false)), Some(json!("alpha16"))));
    m.set_field(LEAF, "alpha.policy", json!("blend"));
    idle(&mut m);
    assert_eq!(encode_params(&m, LEAF), (false, Some(Bc7Weights::Alpha16)));
}

/// Note PB6: Copy of the alpha policy and Alpha x16: leaf's data alpha holds the built-in Perceptual back, and the copied
/// policy brings it in. The row at the click cannot show that, so the copied weighting overrides it.
#[test]
fn a_copied_weighting_overrides_what_the_same_copy_brings_in() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_with(d.path(), "target = \"vanilla\"\n");
    const LEAF: &str = "landscape/leaf.png";
    m.set_field(ROCK, "alpha.policy", json!("remove"));
    idle(&mut m);
    m.set_field(ROCK, WEIGHTING, json!("alpha16"));
    idle(&mut m);
    m.set_field(LEAF, "alpha.policy", json!("data"));
    idle(&mut m);
    m.set_field(LEAF, "format", json!("bc7"));
    idle(&mut m);
    assert_eq!(encode_params(&m, LEAF), LINEAR, "premise: held back");
    let steps = m.history.undo.len();
    m.apply_copy_settings(
        ROCK,
        &[LEAF.to_string()],
        &["alpha.policy".to_string(), WEIGHTING.to_string()],
    );
    idle(&mut m);
    assert_eq!(encode_params(&m, LEAF), (false, Some(Bc7Weights::Alpha16)));
    assert_eq!(m.history.undo.len(), steps + 1, "one step");
}

#[test]
fn a_failed_source_retype_cannot_copy_the_old_bc7_row() {
    use sdc_gui::model::sets::PLAN_AGAIN;
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    for whole in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready(d.path());
        let leaf = "landscape/leaf.png";
        m.set_field(ROCK, WEIGHTING, json!("alpha16"));
        idle(&mut m);
        let before = own(&m, leaf);
        m.hold_plan_results = true;
        m.edit_docs("new type and weighting", None, true, |p, _| {
            p.set_file_value(ROCK, "subtype", &json!("height"));
            p.set_file_value(ROCK, "encoder.perceptual", &json!(false));
            if whole {
                p.set_file_value(ROCK, WEIGHTING, &json!("alpha4"));
            } else {
                p.clear_file_value(ROCK, WEIGHTING);
            }
        });
        m.handle_held(WorkerMsg::Planned {
            generation: m.generation(),
            result: Err(PlanFailure {
                message: "the plan failed".into(),
                exit_code: 3,
            }),
        });
        m.apply_copy_settings(ROCK, &[leaf.into()], &[WEIGHTING.into()]);
        assert_eq!(own(&m, leaf), before);
        assert!(
            m.bulk
                .report
                .as_deref()
                .is_some_and(|r| r.contains(PLAN_AGAIN)),
            "{:?}",
            m.bulk.report
        );
    }
}

#[test]
fn only_a_pending_source_blocks_the_copy_of_bc7_weighting() {
    const LEAF: &str = "landscape/leaf.png";
    for key in [ROCK, LEAF] {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready(d.path());
        m.set_field(ROCK, WEIGHTING, json!("alpha16"));
        idle(&mut m);
        m.hold_plan_results = true;
        m.set_field(key, WEIGHTING, json!("alpha4"));
        let before = own(&m, LEAF);
        m.apply_copy_settings(ROCK, &[LEAF.into()], &[WEIGHTING.into()]);
        let waits = (m.bulk.report.as_deref()).is_some_and(|r| r.contains("plan is still running"));
        assert_eq!(waits, key == ROCK, "{key}");
        if key == ROCK {
            assert_eq!(own(&m, LEAF), before);
        } else {
            assert_eq!(
                own(&m, LEAF).1,
                Some(json!("alpha16")),
                "the pending pick is replaced"
            );
        }
    }
}

#[test]
fn a_failed_format_edit_blocks_copy_of_bc7_weighting() {
    const LEAF: &str = "landscape/leaf.png";
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    let d = tempfile::tempdir().unwrap();
    let mut m = ready(d.path());
    m.set_field(ROCK, WEIGHTING, json!("alpha16"));
    idle(&mut m);
    m.hold_plan_results = true;
    m.set_field(ROCK, "format", json!(["bc1", "srgb"]));
    m.handle_held(WorkerMsg::Planned {
        generation: m.generation(),
        result: Err(PlanFailure {
            message: "the plan failed".into(),
            exit_code: 3,
        }),
    });
    let before = own(&m, LEAF);
    m.apply_copy_settings(ROCK, &[LEAF.into()], &[WEIGHTING.into()]);
    assert_eq!(own(&m, LEAF), before);
    assert!(m
        .bulk
        .report
        .as_deref()
        .unwrap()
        .contains(sdc_gui::model::sets::PLAN_AGAIN));
}
