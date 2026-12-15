//! Note JI4: the texture panel's Effort row offers what the texture's format reads and writes that field: Effort
//! on BC7 and BC6H, the radius on BC4 and BC5, the BC1 search on BC1, and a pair of both on
//! BC3. The bulk panel's Effort row follows the field every selected texture reads.
mod support;
use eframe::egui::{self, accesskit::Role, Rect};
use egui_kittest::kittest::{by, NodeT, Queryable};
use egui_kittest::Harness;
use engine::config::{ColorTag, Format, Subtype, Target};
use engine::policy::{Provenance, ResolvedJob};
use sdc_gui::model::fields::field_view;
use sdc_gui::model::{Answer, AppModel};
use serde_json::{json, Value};
use std::time::Duration;
use support::*;

const ROCK: &str = "landscape/rock01.png";
const LEAF: &str = "landscape/leaf.png";
const RADIUS: &str = "encoder.bc45_search_radius";
const BC1: &str = "encoder.bc1_search";
/// The BC3 row's id (`fields::BC3_SEARCH`), spelt out so these tests compile before it exists.
const BC3: &str = "encoder.bc3_search";
const LEVELS: [&str; 3] = ["Fast", "Default", "Max"];

fn idle(m: &mut AppModel) {
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not finish"
    );
}

fn file(m: &AppModel, k: &str, f: &str) -> Option<Value> {
    m.project.as_ref().unwrap().file_value(k, f)
}

fn format_of(m: &AppModel, k: &str) -> Format {
    m.item(k).unwrap().job.as_ref().unwrap().profile.format
}

/// `key` decided as a plain diffuse and pinned to `f` UNORM (preflight 4.1: Note JG's rule refuses other pairs).
fn pin(m: &mut AppModel, key: &str, f: Format) {
    m.decide(key, Answer::Subtype(Subtype::Diffuse));
    idle(m);
    if f == Format::Bc3 {
        m.set_field(key, "alpha.policy", json!("blend"));
        idle(m);
    }
    m.set_format(key, f, ColorTag::Unorm);
    idle(m);
    assert_eq!(format_of(m, key), f, "fixture: {key} pinned to {f:?}");
}

fn cs(dir: &std::path::Path) -> AppModel {
    let mut m = opened(dir);
    m.set_target(Target::Cs);
    idle(&mut m);
    m
}

/// rock01 alone, pinned to `f` and selected.
fn single(dir: &std::path::Path, f: Format) -> AppModel {
    let mut m = cs(dir);
    pin(&mut m, ROCK, f);
    m.select_item(ROCK);
    m
}

/// rock01 and leaf pinned to `a` and `b`, both selected (the bulk panel).
fn pair(dir: &std::path::Path, a: Format, b: Format) -> AppModel {
    let mut m = cs(dir);
    pin(&mut m, ROCK, a);
    pin(&mut m, LEAF, b);
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    m
}

/// Tall enough that the Compression group is on screen without scrolling.
fn harness(m: AppModel) -> Harness<'static, AppModel> {
    wide_harness(m, 1400.0)
}

fn wide_harness(mut m: AppModel, w: f32) -> Harness<'static, AppModel> {
    open_texture_groups(&mut m); // groups default to closed; this test reads rows inside them
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(w, 1600.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h
}

fn settle(h: &mut Harness<'static, AppModel>) {
    idle(h.state_mut());
    h.run();
}

fn centre(h: &Harness<'static, AppModel>) -> Rect {
    sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn")
}

/// The one combo named "Effort" in the centre.
fn effort(h: &Harness<'static, AppModel>) -> Rect {
    let c = centre(h);
    let found: Vec<Rect> = h
        .query_all(by().role(Role::ComboBox).label("Effort"))
        .map(|n| n.rect())
        .filter(|r| c.contains(r.center()))
        .collect();
    assert_eq!(found.len(), 1, "one Effort combo in the centre: {found:?}");
    found[0]
}

/// The Effort combo's shown value.
fn effort_value(h: &Harness<'static, AppModel>) -> Option<String> {
    let r = effort(h);
    h.query_all(by().role(Role::ComboBox).label("Effort"))
        .find(|n| n.rect() == r)
        .and_then(|n| n.accesskit_node().value())
}

/// Every named node, as (name, rect, disabled); a label's name is its value.
fn named(h: &Harness<'static, AppModel>) -> Vec<(String, Rect, bool)> {
    h.query_all(by())
        .filter_map(|n| {
            let a = n.accesskit_node();
            let name = if a.role() == Role::Label {
                a.value()
            } else {
                a.label()
            }?;
            Some((name, n.rect(), a.is_disabled()))
        })
        .collect()
}

/// Opens the Effort combo; its popup's entries, top to bottom (the nodes the click added).
fn open_effort(h: &mut Harness<'static, AppModel>) -> Vec<(String, Rect, bool)> {
    let r = effort(h);
    h.query_all(by().role(Role::ComboBox).label("Effort"))
        .find(|n| n.rect() == r)
        .unwrap()
        .click();
    h.run();
    h.query_all(by().role(Role::ComboBox).label("Effort"))
        .find(|n| n.rect() == r)
        .unwrap()
        .query_all_by_role(Role::Button)
        .filter_map(|n| {
            let a = n.accesskit_node();
            Some((a.label()?, n.rect(), a.is_disabled()))
        })
        .collect()
}

fn labels(entries: &[(String, Rect, bool)]) -> Vec<&str> {
    entries.iter().map(|e| e.0.as_str()).collect()
}

/// Clicks the open popup's entry `label`, then waits for the plan.
fn pick(h: &mut Harness<'static, AppModel>, entries: &[(String, Rect, bool)], label: &str) {
    let r = entries
        .iter()
        .find(|e| e.0 == label)
        .unwrap_or_else(|| panic!("{label:?} in {:?}", labels(entries)))
        .1;
    h.query_all(by().label(label))
        .find(|n| n.rect() == r)
        .unwrap()
        .click();
    h.run();
    settle(h);
}

#[test]
fn effort_offers_what_each_format_reads() {
    let ladder = LEVELS;
    for (format, offered, writes) in [
        (Format::Bc7, &LEVELS[..], &["encoder.effort"][..]),
        (Format::Bc4, &ladder[..], &[RADIUS][..]),
        (Format::Bc5, &ladder[..], &[RADIUS][..]),
        (Format::Bc1, &["Fast", "Default"][..], &[BC1][..]),
        (Format::Bc3, &ladder[..], &[BC1, RADIUS][..]),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(single(d.path(), format));
        let entries = open_effort(&mut h);
        assert_eq!(labels(&entries), offered, "{format:?}");
        pick(&mut h, &entries, "Fast");
        for f in writes {
            assert_eq!(
                file(h.state(), ROCK, f),
                Some(json!("fast")),
                "{format:?} {f}"
            );
        }
        if format != Format::Bc7 {
            // Spec 9.1: the same keys the old drawer rows wrote; `encoder.effort` is not touched.
            assert_eq!(file(h.state(), ROCK, "encoder.effort"), None, "{format:?}");
        }
    }
}

#[test]
fn hidden_effort_has_a_closed_value_and_survives_undo() {
    let d = tempfile::tempdir().unwrap();
    let mut m = single(d.path(), Format::Bc7);
    m.set_field(ROCK, "encoder.effort", json!("ultrafast"));
    idle(&mut m);
    let mut h = harness(m);
    assert_eq!(effort_value(&h).as_deref(), Some("Ultra fast"));
    let entries = open_effort(&mut h);
    assert_eq!(labels(&entries), LEVELS);
    assert_eq!(
        file(h.state(), ROCK, "encoder.effort"),
        Some(json!("ultrafast"))
    );
    let (_, rect, _) = entries.last().unwrap();
    h.query_all(by().role(Role::Button).label("Max"))
        .find(|n| n.rect() == *rect)
        .unwrap()
        .focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    settle(&mut h);
    assert_eq!(file(h.state(), ROCK, "encoder.effort"), Some(json!("max")));
    h.state_mut().undo();
    settle(&mut h);
    assert_eq!(effort_value(&h).as_deref(), Some("Ultra fast"));
}

#[test]
fn an_unrelated_fast_re_plan_keeps_hidden_effort() {
    use engine::config::{Effort, MipEdge};
    use sdc_gui::worker::WorkerMsg;

    let d = tempfile::tempdir().unwrap();
    let mut m = single(d.path(), Format::Bc7);
    m.set_field(ROCK, "encoder.effort", json!("ultrafast"));
    idle(&mut m);
    let profile = |m: &AppModel| {
        let p = &m.item(ROCK).unwrap().job.as_ref().unwrap().profile;
        (p.encoder.effort, p.mips.edge)
    };
    assert_eq!(profile(&m).0, Effort::Ultrafast, "full plan");
    assert_ne!(profile(&m).1, MipEdge::Clamp, "fixture");
    m.hold_plan_results = true;
    m.set_field(ROCK, "mips.edge", json!("clamp"));
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        assert!(std::time::Instant::now() < deadline, "partial did not land");
        m.poll();
        if let Some(partial) = m
            .take_held()
            .into_iter()
            .find(|msg| matches!(msg, WorkerMsg::Partial { seq, .. } if *seq == m.edit_seq))
        {
            m.handle_held(partial);
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(profile(&m), (Effort::Ultrafast, MipEdge::Clamp));
}

#[test]
fn bc3_choices_write_the_spec_pairs() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(single(d.path(), Format::Bc3));
    for (choice, label, bc1, radius) in [
        ("fast", "Fast", "fast", "fast"),
        ("default", "Default", "default", "default"),
        ("max", "Max", "default", "max"),
    ] {
        // A pair no choice names, so every pick changes both fields.
        h.state_mut().set_field(ROCK, BC1, json!("fast"));
        h.state_mut().set_field(ROCK, RADIUS, json!("max"));
        settle(&mut h);
        let entries = open_effort(&mut h);
        pick(&mut h, &entries, label);
        let m = h.state();
        assert_eq!(file(m, ROCK, BC1), Some(json!(bc1)), "{choice}");
        assert_eq!(file(m, ROCK, RADIUS), Some(json!(radius)), "{choice}");
        assert_eq!(m.undo_label(), Some("Change Effort"), "{choice}");
        assert_eq!(effort_value(&h).as_deref(), Some(label), "{choice}");
        // One step: one undo puts both fields back.
        h.state_mut().undo();
        settle(&mut h);
        assert_eq!(file(h.state(), ROCK, BC1), Some(json!("fast")), "{choice}");
        assert_eq!(
            file(h.state(), ROCK, RADIUS),
            Some(json!("max")),
            "{choice}"
        );
    }
}

/// Max on BC3, BC4 and BC5 writes the radius; every Effort pick, on any format, undoes as "Change Effort" and its
/// reset as "Reset Effort" (Note NK5), not as the raw key.
#[test]
fn max_writes_max_and_undoes_as_effort_on_bc3_bc4_and_bc5() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(single(d.path(), Format::Bc4));
    let entries = open_effort(&mut h);
    pick(&mut h, &entries, "Max");
    assert_eq!(file(h.state(), ROCK, RADIUS), Some(json!("max")));
    assert_eq!(h.state().undo_label(), Some("Change Effort"));
    h.state_mut().clear_field(ROCK, RADIUS);
    assert_eq!(h.state().undo_label(), Some("Reset Effort"));
    assert_eq!(file(h.state(), ROCK, RADIUS), None);

    let d = tempfile::tempdir().unwrap();
    let mut h = harness(single(d.path(), Format::Bc5));
    let entries = open_effort(&mut h);
    pick(&mut h, &entries, "Max");
    assert_eq!(file(h.state(), ROCK, RADIUS), Some(json!("max")));
    assert_eq!(h.state().undo_label(), Some("Change Effort"));

    let d = tempfile::tempdir().unwrap();
    let mut h = harness(single(d.path(), Format::Bc3));
    let entries = open_effort(&mut h);
    pick(&mut h, &entries, "Max");
    assert_eq!(file(h.state(), ROCK, BC1), Some(json!("default")));
    assert_eq!(file(h.state(), ROCK, RADIUS), Some(json!("max")));
    assert_eq!(h.state().undo_label(), Some("Change Effort"));
}

/// The other two fields the Effort row writes, `encoder.effort` (BC7) and `encoder.bc1_search` (BC1), read "Effort"
/// in the undo step too.
#[test]
fn a_bc7_or_bc1_effort_pick_undoes_as_change_effort() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(single(d.path(), Format::Bc7));
    let entries = open_effort(&mut h);
    pick(&mut h, &entries, "Fast");
    assert_eq!(file(h.state(), ROCK, "encoder.effort"), Some(json!("fast")));
    assert_eq!(h.state().undo_label(), Some("Change Effort"));

    let d = tempfile::tempdir().unwrap();
    let mut h = harness(single(d.path(), Format::Bc1));
    let entries = open_effort(&mut h);
    pick(&mut h, &entries, "Fast");
    assert_eq!(file(h.state(), ROCK, BC1), Some(json!("fast")));
    assert_eq!(h.state().undo_label(), Some("Change Effort"));
}

#[test]
fn a_mixed_bc3_pair_shows_custom_and_a_pick_writes_both() {
    let d = tempfile::tempdir().unwrap();
    let mut m = single(d.path(), Format::Bc3);
    m.set_field(ROCK, BC1, json!("fast"));
    m.set_field(ROCK, RADIUS, json!("max"));
    idle(&mut m);
    let mut h = harness(m);
    const CUSTOM: &str = "Custom: search fast, radius max";
    assert_eq!(effort_value(&h).as_deref(), Some(CUSTOM));
    let entries = open_effort(&mut h);
    assert_eq!(labels(&entries), ["Fast", "Default", "Max", CUSTOM]);
    assert!(entries[3].2, "Custom is shown, never picked");
    assert!(entries[..3].iter().all(|e| !e.2), "{entries:?}");
    pick(&mut h, &entries, "Default");
    assert_eq!(file(h.state(), ROCK, BC1), Some(json!("default")));
    assert_eq!(file(h.state(), ROCK, RADIUS), Some(json!("default")));
    // ↺ on the Effort row (Format and DDS tag carry one too): it clears both fields in one step.
    let row = effort(&h);
    let reset = h
        .query_all(by().label("↺"))
        .map(|n| n.rect())
        .find(|r| r.min.y <= row.center().y && row.center().y <= r.max.y)
        .expect("a reset on the Effort row");
    h.query_all(by().label("↺"))
        .find(|n| n.rect() == reset)
        .unwrap()
        .click();
    h.run();
    settle(&mut h);
    assert_eq!(file(h.state(), ROCK, BC1), None);
    assert_eq!(file(h.state(), ROCK, RADIUS), None);
    assert_eq!(h.state().undo_label(), Some("Reset Effort"));
}

/// A BC3 texture's job, for the model-level views.
fn bc3_job(dir: &std::path::Path) -> ResolvedJob {
    let m = single(dir, Format::Bc3);
    m.item(ROCK).unwrap().job.clone().unwrap()
}

fn with_pair(job: &ResolvedJob, bc1: &str, radius: &str) -> ResolvedJob {
    let mut j = job.clone();
    j.profile.encoder.bc1_search = serde_json::from_value(json!(bc1)).unwrap();
    j.profile.encoder.bc45_search_radius = serde_json::from_value(json!(radius)).unwrap();
    j
}

#[test]
fn every_bc3_pair_maps_to_one_entry() {
    let d = tempfile::tempdir().unwrap();
    let job = bc3_job(d.path());
    for (bc1, radius, entry) in [
        ("fast", "fast", "fast"),
        ("default", "default", "default"),
        ("default", "slowest", "default"),
        ("default", "max", "max"),
        ("fast", "slowest", "custom"),
        ("fast", "default", "custom"),
        ("fast", "max", "custom"),
        ("default", "fast", "custom"),
    ] {
        let v = field_view(Target::Cs, &with_pair(&job, bc1, radius), BC3)
            .expect("the BC3 Effort view");
        assert_eq!(v.value, json!(entry), "({bc1}, {radius})");
        assert_eq!((v.field, v.label, v.lock), (BC3, "Effort", None));
    }
    // The row's `?` names the format it serves.
    let help = sdc_gui::model::fields::field_help(BC3).expect("BC3 Effort help");
    assert!(help.starts_with("How long the encoder searches."), "{help}");
    assert!(
        help.contains("On BC3 it sets both the BC1 colour search and the BC4 alpha radius."),
        "{help}"
    );
    assert!(
        help.contains("Max also tries every alpha endpoint pair near the block's values."),
        "{help}"
    );
    let radius_help = sdc_gui::model::fields::field_help(RADIUS).unwrap();
    assert!(
        radius_help.contains("Fast uses radius 4, Default 5. Max starts at radius 10"),
        "{radius_help}"
    );
    for f in [RADIUS, BC1] {
        let h = sdc_gui::model::fields::field_help(f).unwrap();
        assert!(h.starts_with("How long the encoder searches."), "{f}: {h}");
    }
    // Off BC3 the row is locked, so a bulk write skips the texture with that reason.
    let mut bc7 = job.clone();
    bc7.profile.format = Format::Bc7;
    let v = field_view(Target::Cs, &bc7, BC3).expect("a locked view off BC3");
    assert_eq!(v.lock, Some("BC3 only"));
}

#[test]
fn bc3_provenance_follows_the_differing_field() {
    let d = tempfile::tempdir().unwrap();
    let mut job = bc3_job(d.path());
    job.provenance
        .insert(RADIUS.into(), Provenance::Preset("radius-preset".into()));
    job.provenance.insert(BC1.into(), Provenance::ProjectConfig);
    let prov = |bc1: &str, radius: &str| {
        field_view(Target::Cs, &with_pair(&job, bc1, radius), BC3)
            .expect("the BC3 Effort view")
            .provenance
    };
    assert_eq!(
        prov("default", "max"),
        "preset:radius-preset",
        "radius differs"
    );
    assert_eq!(
        prov("fast", "max"),
        "preset:radius-preset",
        "both differ: the radius"
    );
    assert_eq!(prov("fast", "default"), "project_config", "bc1 differs");
    assert_eq!(
        prov("default", "default"),
        "preset:radius-preset",
        "neither: the radius"
    );
    // Either field in the texture's own entry makes the row resettable.
    let v = field_view(Target::Cs, &with_pair(&job, "fast", "fast"), BC3).unwrap();
    assert!(!v.edited);
    job.provenance.insert(BC1.into(), Provenance::ProjectFile);
    let v = field_view(Target::Cs, &with_pair(&job, "fast", "fast"), BC3).unwrap();
    assert!(v.edited);
}

#[test]
fn an_uncompressed_texture_greys_effort() {
    let d = tempfile::tempdir().unwrap();
    let h = harness(single(d.path(), Format::Rgba8));
    let r = effort(&h);
    let node = h
        .query_all(by().role(Role::ComboBox).label("Effort"))
        .find(|n| n.rect() == r)
        .unwrap();
    assert!(node.accesskit_node().is_disabled());
    let c = centre(&h);
    let hint: Vec<_> = named(&h)
        .into_iter()
        .filter(|(n, r, _)| n == "this format has no search setting" && c.contains(r.center()))
        .collect();
    assert_eq!(hint.len(), 1, "the row's hint says why");
}

#[test]
fn bulk_effort_follows_the_shared_field() {
    // Two BC4 textures share the radius setting.
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pair(d.path(), Format::Bc4, Format::Bc4));
    h.get_by_label("2 textures selected");
    let entries = open_effort(&mut h);
    assert_eq!(labels(&entries), LEVELS);
    pick(&mut h, &entries, "Max");
    for k in [ROCK, LEAF] {
        assert_eq!(file(h.state(), k, RADIUS), Some(json!("max")), "{k}");
        assert_eq!(file(h.state(), k, "encoder.effort"), None, "{k}");
    }
    assert_eq!(h.state().undo_label(), Some("Change Effort on 2 textures"));

    // BC1 and BC3 read different fields (BC3 also the radius): the row still offers the shared rungs (Note NS9).
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pair(d.path(), Format::Bc1, Format::Bc3));
    h.get_by_label("2 textures selected");
    let entries = open_effort(&mut h);
    assert_eq!(
        labels(&entries),
        ["Fast (2 of 2)", "Default (2 of 2)", "Max (1 of 2)"]
    );
    // BC7 and RGBA8: the choices apply to the one texture that reads Effort.
    let d = tempfile::tempdir().unwrap();
    let mut m = pair(d.path(), Format::Bc7, Format::Rgba8);
    m.set_field(ROCK, "encoder.effort", json!("ultrafast"));
    idle(&mut m);
    let mut h = harness(m);
    assert_eq!(effort_value(&h).as_deref(), Some("Ultra fast"));
    let row = effort(&h);
    assert!(
        named(&h).iter().any(|(n, r, _)| n == "applies to 1 of 2"
            && r.min.y <= row.center().y
            && row.center().y <= r.max.y),
        "the Effort row applies to 1 of 2"
    );
    let entries = open_effort(&mut h);
    assert_eq!(labels(&entries), LEVELS);
    assert_eq!(
        file(h.state(), ROCK, "encoder.effort"),
        Some(json!("ultrafast"))
    );

    // BC4 and RGBA8: the radius for the BC4 one; the panel and the write skip RGBA8 for the same reason.
    use sdc_gui::model::bulk::{bulk_fields, plan_bulk_edit, BulkOp, Change};
    let d = tempfile::tempdir().unwrap();
    let m = pair(d.path(), Format::Bc4, Format::Rgba8);
    let ks = vec![ROCK.to_string(), LEAF.to_string()];
    let row = bulk_fields(&m, &ks)
        .into_iter()
        .find(|r| r.label == "Effort")
        .unwrap();
    const NO_SEARCH: &str = "this format has no search setting";
    assert_eq!((row.field, row.applies), (RADIUS, 1));
    assert_eq!(row.skipped, [(NO_SEARCH.to_string(), 1)]);
    assert_eq!(
        plan_bulk_edit(&m, &ks, RADIUS, &BulkOp::Set(json!("max"))),
        [
            (ROCK.to_string(), Change::Write),
            (LEAF.to_string(), Change::Skip(NO_SEARCH.into()))
        ]
    );
}

/// Two BC3 textures: a bulk pick writes both fields on both, as one step named after the row.
#[test]
fn a_bulk_bc3_pick_writes_both_fields_on_every_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pair(d.path(), Format::Bc3, Format::Bc3));
    h.get_by_label("2 textures selected");
    let entries = open_effort(&mut h);
    assert_eq!(labels(&entries), LEVELS);
    pick(&mut h, &entries, "Max");
    for k in [ROCK, LEAF] {
        assert_eq!(file(h.state(), k, BC1), Some(json!("default")), "{k}");
        assert_eq!(file(h.state(), k, RADIUS), Some(json!("max")), "{k}");
    }
    assert_eq!(h.state().undo_label(), Some("Change Effort on 2 textures"));
}

/// Review fix 1: two BC3 textures holding different Custom pairs read "— mixed", not one shared Custom value; the
/// same Custom pair on both is shared.
#[test]
fn different_custom_bc3_pairs_read_mixed_in_bulk() {
    use sdc_gui::model::bulk::bulk_fields;
    let d = tempfile::tempdir().unwrap();
    let mut m = pair(d.path(), Format::Bc3, Format::Bc3);
    m.set_field(ROCK, BC1, json!("fast"));
    m.set_field(ROCK, RADIUS, json!("max"));
    m.set_field(LEAF, BC1, json!("default"));
    m.set_field(LEAF, RADIUS, json!("fast"));
    idle(&mut m);
    let ks = vec![ROCK.to_string(), LEAF.to_string()];
    let effort = |m: &AppModel| {
        bulk_fields(m, &ks)
            .into_iter()
            .find(|r| r.label == "Effort")
            .unwrap()
    };
    let row = effort(&m);
    assert_eq!((row.field, row.value.clone(), row.applies), (BC3, None, 2));
    assert_eq!(row.note(), "— mixed · applies to 2 of 2");
    m.set_field(LEAF, BC1, json!("fast"));
    m.set_field(LEAF, RADIUS, json!("max"));
    idle(&mut m);
    assert_eq!(effort(&m).value, Some(json!("custom")), "one shared pair");
    let h = harness(m);
    assert_eq!(
        effort_value(&h).as_deref(),
        Some("Custom: search fast, radius max")
    );
}

/// Review fix 2: ↺ on the bulk Effort row of two BC3 textures clears both fields on both, as one step.
#[test]
fn a_bulk_bc3_reset_clears_both_fields_on_every_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pair(d.path(), Format::Bc3, Format::Bc3);
    for k in [ROCK, LEAF] {
        m.set_field(k, BC3, json!("max"));
    }
    idle(&mut m);
    let mut h = harness(m);
    let row = effort(&h);
    let reset = h
        .query_all(by().label("↺"))
        .map(|n| n.rect())
        .find(|r| r.min.y <= row.center().y && row.center().y <= r.max.y)
        .expect("a reset on the bulk Effort row");
    h.query_all(by().label("↺"))
        .find(|n| n.rect() == reset)
        .unwrap()
        .click();
    h.run();
    settle(&mut h);
    for k in [ROCK, LEAF] {
        assert_eq!(file(h.state(), k, BC1), None, "{k}");
        assert_eq!(file(h.state(), k, RADIUS), None, "{k}");
    }
    assert_eq!(h.state().undo_label(), Some("Reset Effort on 2 textures"));
}

/// The bulk Effort row's choices come from a texture that reads its field, not from the active one: a mixed BC3
/// pair beside an active RGBA8 texture still shows its Custom entry.
#[test]
fn bulk_effort_options_come_from_a_texture_that_reads_the_field() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pair(d.path(), Format::Bc3, Format::Rgba8);
    m.set_field(ROCK, BC1, json!("fast"));
    m.set_field(ROCK, RADIUS, json!("max"));
    idle(&mut m);
    assert!(
        matches!(&m.selection, sdc_gui::model::Selection::Item(k) if k == LEAF),
        "fixture: the RGBA8 texture is the active one"
    );
    let h = harness(m);
    assert_eq!(
        effort_value(&h).as_deref(),
        Some("Custom: search fast, radius max")
    );
}

/// Rule 3.1: the mixed-format Effort row's combo and note stay inside the centre, with every note and ↺ of its group.
#[test]
fn formats_differ_stays_inside_the_centre() {
    for w in [1100.0, 1280.0] {
        let d = tempfile::tempdir().unwrap();
        let h = wide_harness(pair(d.path(), Format::Bc1, Format::Bc3), w);
        let c = centre(&h);
        let combo = effort(&h);
        assert!(combo.max.x <= c.max.x, "at {w}: {combo:?} past {c:?}");
        let below = named(&h)
            .into_iter()
            .filter(|(_, r, _)| r.min.y >= combo.min.y - 1.0 && c.contains(r.center()));
        for (n, r, _) in below {
            assert!(r.max.x <= c.max.x + 0.5, "at {w}: {n:?} {r:?} past {c:?}");
        }
    }
}
#[test]
fn every_bulk_combo_has_its_row_name() {
    let d = tempfile::tempdir().unwrap();
    let h = harness(pair(d.path(), Format::Bc7, Format::Bc7));
    h.get_by_label("2 textures selected");
    let c = centre(&h);
    let rows: Vec<&str> = sdc_gui::model::bulk::panel_fields()
        .into_iter()
        .map(|(_, l)| l)
        .collect();
    let names: Vec<Option<String>> = h
        .query_all_by_role(Role::ComboBox)
        .filter(|n| c.contains(n.rect().center()))
        .map(|n| n.accesskit_node().label())
        .collect();
    assert!(names.len() >= 5, "the bulk combos: {names:?}");
    for n in &names {
        assert!(
            n.as_deref().is_some_and(|n| rows.contains(&n)),
            "every bulk combo is named after its row: {names:?}"
        );
    }
}

const ODD: &str = "landscape/odd.png";
const NORM: &str = "landscape/rock01_normal.png";

/// `fs` pinned in order on rock01, leaf, odd and rock01_normal, all selected.
fn mixed(dir: &std::path::Path, fs: &[Format]) -> (AppModel, Vec<String>) {
    let keys: Vec<String> = [ROCK, LEAF, ODD, NORM]
        .iter()
        .take(fs.len())
        .map(|k| k.to_string())
        .collect();
    let mut m = cs(dir);
    for (k, f) in keys.iter().zip(fs) {
        pin(&mut m, k, *f);
    }
    m.click_item(&keys[0], false, false);
    for k in &keys[1..] {
        m.click_item(k, true, false);
    }
    (m, keys)
}

/// Opens the bulk Effort combo and clicks the entry starting with `rung`; returns every entry's text.
fn pick_rung(h: &mut Harness<'static, AppModel>, rung: &str) -> Vec<String> {
    let entries = open_effort(h);
    let all: Vec<String> = entries.iter().map(|e| e.0.clone()).collect();
    let label = all
        .iter()
        .find(|l| l.starts_with(rung))
        .unwrap_or_else(|| panic!("{rung} in {all:?}"))
        .clone();
    pick(h, &entries, &label);
    all
}

/// Note NS9: with formats that read different search fields the Effort row still offers the three rungs, and a pick
/// writes each texture's own field in one step.
#[test]
fn bulk_effort_writes_each_formats_own_field_in_one_step() {
    let d = tempfile::tempdir().unwrap();
    let (m, keys) = mixed(
        d.path(),
        &[Format::Bc7, Format::Bc5, Format::Bc4, Format::Bc3],
    );
    let mut h = harness(m);
    h.get_by_label("4 textures selected");
    let offered = pick_rung(&mut h, "Default");
    assert_eq!(
        offered,
        ["Fast (4 of 4)", "Default (4 of 4)", "Max (4 of 4)"]
    );
    let m = h.state();
    assert_eq!(file(m, &keys[0], "encoder.effort"), Some(json!("default")));
    assert_eq!(file(m, &keys[1], RADIUS), Some(json!("default")));
    assert_eq!(file(m, &keys[2], RADIUS), Some(json!("default")));
    assert_eq!(file(m, &keys[3], BC1), Some(json!("default")));
    assert_eq!(file(m, &keys[3], RADIUS), Some(json!("default")));
    assert_eq!(m.undo_label(), Some("Change Effort on 4 textures"));
    h.state_mut().undo();
    idle(h.state_mut());
    for k in &keys {
        for f in ["encoder.effort", RADIUS, BC1] {
            assert_eq!(file(h.state(), k, f), None, "{k} {f} after one Undo");
        }
    }
}

/// Review Focus 3: Max over BC7 + BC1 + RGBA8 writes BC7 only; BC1 and the uncompressed texture are skipped with
/// their reasons, in one step.
#[test]
fn bulk_effort_max_skips_bc1_and_uncompressed_with_reasons() {
    let d = tempfile::tempdir().unwrap();
    let (m, keys) = mixed(d.path(), &[Format::Bc7, Format::Bc1, Format::Rgba8]);
    let mut h = harness(m);
    let offered = pick_rung(&mut h, "Max");
    assert_eq!(
        offered,
        ["Fast (2 of 3)", "Default (2 of 3)", "Max (1 of 3)"]
    );
    let m = h.state();
    assert_eq!(file(m, &keys[0], "encoder.effort"), Some(json!("max")));
    assert_eq!(file(m, &keys[1], BC1), None);
    assert_eq!(file(m, &keys[2], "encoder.effort"), None);
    assert_eq!(
        m.bulk.report.as_deref(),
        Some("Effort: BC7: written to 1; BC1: skipped, no Max; RGBA8: skipped, no search setting")
    );
    assert_eq!(m.undo_label(), Some("Change Effort on 1 texture"));
}

/// Guard: one shared field keeps the row's own editor, with the value shown.
#[test]
fn same_format_bulk_effort_is_unchanged() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, keys) = mixed(d.path(), &[Format::Bc7, Format::Bc7]);
    for k in &keys {
        m.set_field(k, "encoder.effort", json!("ultrafast"));
    }
    idle(&mut m);
    let mut h = harness(m);
    assert_eq!(effort_value(&h).as_deref(), Some("Ultra fast"));
    let entries = open_effort(&mut h);
    assert_eq!(labels(&entries), LEVELS);
    pick(&mut h, &entries, "Max");
    for k in &keys {
        assert_eq!(file(h.state(), k, "encoder.effort"), Some(json!("max")));
    }
    assert_eq!(h.state().undo_label(), Some("Change Effort on 2 textures"));
}

/// Each rung's hover names how many textures it reaches and why the rest are skipped (Note LM11's form).
#[test]
fn a_mixed_effort_rung_hover_names_its_reach_and_skips() {
    use sdc_gui::model::bulk::effort_rung_hover;
    let d = tempfile::tempdir().unwrap();
    let (m, keys) = mixed(d.path(), &[Format::Bc7, Format::Bc1, Format::Rgba8]);
    assert_eq!(
        effort_rung_hover(&m, &keys, "max"),
        "applies to 1 of 3\nlocked on 1 of 3: BC1 has no Max\nlocked on 1 of 3: this format has no search setting"
    );
    assert_eq!(
        effort_rung_hover(&m, &keys, "fast"),
        "applies to 2 of 3\nlocked on 1 of 3: this format has no search setting"
    );
}

/// The hovers of the mixed row are built with the cached view (a frame that draws a tooltip rebuilds no plan), and an
/// entry of the open menu shows its hover.
#[test]
fn the_mixed_effort_hovers_are_cached_and_shown_in_the_menu() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, keys) = mixed(d.path(), &[Format::Bc7, Format::Bc1, Format::Rgba8]);
    let view = m.bulk_view();
    assert_eq!(
        view.effort_hover,
        [
            "applies to 2 of 3\nlocked on 1 of 3: this format has no search setting",
            "applies to 2 of 3\nlocked on 1 of 3: this format has no search setting",
            "applies to 1 of 3\nlocked on 1 of 3: BC1 has no Max\nlocked on 1 of 3: this format has no search setting",
        ]
    );
    assert_eq!(view.keys, keys);
    let mut h = harness(m);
    let entries = open_effort(&mut h);
    let max = entries.iter().find(|e| e.0 == "Max (1 of 3)").unwrap().1;
    h.query_all(by().label("Max (1 of 3)"))
        .find(|n| n.rect() == max)
        .unwrap()
        .hover();
    h.run();
    h.get_by_label_contains("BC1 has no Max");
}

/// Max on a mixed BC3 selection writes the Max pair (the default colour search, the max radius), not the Default one.
#[test]
fn a_mixed_bulk_effort_max_writes_the_bc3_max_pair() {
    let d = tempfile::tempdir().unwrap();
    let (m, keys) = mixed(d.path(), &[Format::Bc3, Format::Bc4, Format::Bc7]);
    let mut h = harness(m);
    pick_rung(&mut h, "Max");
    let m = h.state();
    assert_eq!(file(m, &keys[0], BC1), Some(json!("default")));
    assert_eq!(file(m, &keys[0], RADIUS), Some(json!("max")));
    assert_eq!(file(m, &keys[1], RADIUS), Some(json!("max")));
    assert_eq!(file(m, &keys[2], "encoder.effort"), Some(json!("max")));
}

/// BC6H reads the same `encoder.effort` as BC7 (no source here is high-range, so its profile is built from a job).
#[test]
fn bulk_effort_writes_bc6h_effort_and_refuses_what_it_lacks() {
    use sdc_gui::model::fields::effort_write;
    let d = tempfile::tempdir().unwrap();
    let mut p = bc3_job(d.path()).profile;
    p.format = Format::Bc6hUf16;
    for rung in ["fast", "default", "max"] {
        assert_eq!(
            effort_write(&p, rung),
            Ok(("encoder.effort", json!(rung))),
            "{rung}"
        );
    }
    p.format = Format::Bc1;
    assert_eq!(effort_write(&p, "max"), Err("BC1 has no Max".to_string()));
    assert_eq!(effort_write(&p, "fast"), Ok((BC1, json!("fast"))));
}
