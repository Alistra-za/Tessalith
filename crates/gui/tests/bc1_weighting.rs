//! DECISIONS Note NF4: the "BC1/BC3 weighting" dropdown (Linear, Perceptual, Channel weighted) replaces the texture
//! panel's Perceptual tick on BC1 and BC3. One row, two fields: `encoder.perceptual` and `encoder.bc1_weights`, as the
//! BC7 row is over `encoder.bc7_weights` (Note CP, `bc7_weighting.rs`).
mod support;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::codes::Code;
use engine::config::{Bc1Weights, ColorTag, Format, Subtype, Target};
use sdc_gui::model::bulk::{bulk_fields, BulkOp, MenuAction};
use sdc_gui::model::fields::{
    field_view, hidden_reason, weighting_option_lock, BC1_CHANNEL_PACKED_LOCK, BC1_WEIGHTING,
    BC1_WEIGHTING_OPTIONS, PERCEPTUAL_HOVER, WEIGHTING,
};
use sdc_gui::model::{AppModel, Dialog, DocKind};
use sdc_gui::settings::GuiSettings;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;
use support::*;

const ROCK: &str = "landscape/rock01.png";
const LEAF: &str = "landscape/leaf.png";
const ODD: &str = "landscape/odd.png";
const NAME: &str = "BC1/BC3 weighting";
const ONE_BIT: &str = "1-bit alpha BC1 keeps the plain or perceptual weights";

fn idle(m: &mut AppModel) {
    assert!(m.wait_idle(Duration::from_secs(60)));
}

/// The fixture decided, with `sdc_toml` (if any) written into the project folder first as an inherited layer.
fn ready_with(dir: &Path, sdc_toml: Option<&str>) -> AppModel {
    let root = mod_folder(dir);
    if let Some(t) = sdc_toml {
        std::fs::write(root.join("sdc.toml"), t).unwrap();
    }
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

/// `key` as a plain diffuse (Note JG2: a landscape diffuse allows no BC1) in format `f`.
fn as_format(m: &mut AppModel, key: &str, f: Format) {
    m.set_field(key, "subtype", json!("diffuse"));
    idle(m);
    if f == Format::Bc3 && key == ROCK {
        m.set_field(key, "alpha.policy", json!("blend"));
        idle(m);
    }
    m.set_format(key, f, ColorTag::Unorm);
    idle(m);
    assert_eq!(profile(m, key).format, f, "premise: {key} is {f:?}");
}

/// `key` as a packed `_rmaos` (the one packed map that takes Channel weighted, Note NR4) in format `f`; BC1 drops its
/// alpha.
fn as_packed(m: &mut AppModel, key: &str, f: Format) {
    m.set_field(key, "subtype", json!("rmaos"));
    idle(m);
    if f == Format::Bc1 {
        m.set_field(key, "alpha.policy", json!("remove"));
        idle(m);
    }
    m.set_format(key, f, ColorTag::Unorm);
    idle(m);
    assert_eq!(profile(m, key).subtype, Subtype::Rmaos, "premise: {key}");
    assert_eq!(profile(m, key).format, f, "premise: {key} is {f:?}");
}

/// The fixture with rock01 a BC1 or BC3 `_rmaos`.
fn packed_in(dir: &Path, f: Format) -> AppModel {
    let mut m = ready_with(dir, None);
    as_packed(&mut m, ROCK, f);
    m
}

/// The fixture with rock01 a BC1 or BC3 diffuse.
fn rock_in(dir: &Path, f: Format) -> AppModel {
    let mut m = ready_with(dir, None);
    as_format(&mut m, ROCK, f);
    m
}

fn profile(m: &AppModel, key: &str) -> engine::config::Profile {
    m.item(key).unwrap().job.as_ref().unwrap().profile.clone()
}

/// The texture's own `encoder.perceptual` and `encoder.bc1_weights`.
fn own(m: &AppModel, key: &str) -> (Option<Value>, Option<Value>) {
    let p = m.project.as_ref().unwrap();
    (
        p.file_value(key, "encoder.perceptual"),
        p.file_value(key, BC1_WEIGHTING),
    )
}

fn row_value(m: &AppModel, key: &str) -> Value {
    let job = m.item(key).unwrap().job.clone().unwrap();
    field_view(m.target, &job, BC1_WEIGHTING)
        .expect("the BC1/BC3 weighting row")
        .value
}

/// What the encoder gets: perceptual, and the channel weights (`linear` is the plain call, as unset is).
fn encode_params(m: &AppModel, key: &str) -> (bool, bool) {
    let e = profile(m, key).encoder;
    (e.perceptual, e.bc1_weights == Some(Bc1Weights::Channel))
}

/// The texture's ENC-BC1-WEIGHTS-IGNORED messages.
fn ignored(m: &AppModel, key: &str) -> Vec<String> {
    m.item(key)
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .warnings
        .iter()
        .filter(|w| w.code == Code::EncBc1WeightsIgnored)
        .map(|w| w.message.clone())
        .collect()
}

fn harness(mut m: AppModel) -> Harness<'static, AppModel> {
    open_texture_groups(&mut m); // groups default to closed; this test reads rows inside them
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h
}

/// The combos named `name` on screen.
fn combos(h: &Harness<'static, AppModel>, name: &str) -> usize {
    h.query_all_by_role(Role::ComboBox)
        .filter(|n| n.accesskit_node().label().as_deref() == Some(name))
        .count()
}

fn perceptual_ticks(h: &Harness<'static, AppModel>) -> usize {
    h.query_all_by_role(Role::CheckBox)
        .filter(|n| n.accesskit_node().label().as_deref() == Some("Perceptual"))
        .count()
}

/// The shown value of the one combo named `NAME`.
fn shown(h: &Harness<'static, AppModel>) -> Option<String> {
    h.get_by_role_and_label(Role::ComboBox, NAME)
        .accesskit_node()
        .value()
        .map(|v| v.to_string())
}

fn open_combo(h: &mut Harness<'static, AppModel>) {
    assert_eq!(combos(h, NAME), 1, "one {NAME} combo");
    h.get_by_role_and_label(Role::ComboBox, NAME).click();
    h.run();
}

/// Opens the `NAME` combo and picks `label`; the texture panel's pick then plans.
fn pick(h: &mut Harness<'static, AppModel>, label: &str) {
    open_combo(h);
    h.get_by_label(label).click();
    h.run();
    idle(h.state_mut());
    h.run();
}

/// The row shows for BC1 and BC3, with no Perceptual tick and no BC7 weighting row there; BC7 keeps its own row.
#[test]
fn the_row_shows_for_bc1_and_bc3() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_with(d.path(), None);
    m.set_field(ROCK, "subtype", json!("diffuse"));
    idle(&mut m);
    assert_eq!(profile(&m, ROCK).format, Format::Bc7);
    assert_eq!(
        hidden_reason(&profile(&m, ROCK), BC1_WEIGHTING),
        Some("BC1 and BC3 only")
    );
    m.select_item(ROCK);
    let mut h = harness(m);
    assert_eq!(combos(&h, NAME), 0, "BC7 has its own row");
    assert_eq!(combos(&h, "BC7 weighting"), 1);
    assert_eq!(perceptual_ticks(&h), 0, "BC7 picks Perceptual in its row");
    for (fmt, alpha) in [(Format::Bc3, "blend"), (Format::Bc1, "remove")] {
        h.state_mut().set_field(ROCK, "alpha.policy", json!(alpha));
        idle(h.state_mut());
        h.state_mut().set_format(ROCK, fmt, ColorTag::Unorm);
        idle(h.state_mut());
        h.run();
        let p = profile(h.state(), ROCK);
        assert_eq!(p.format, fmt);
        assert_eq!(hidden_reason(&p, BC1_WEIGHTING), None, "{fmt:?}");
        assert_eq!(combos(&h, NAME), 1, "{fmt:?}");
        assert_eq!(shown(&h).as_deref(), Some("Linear"), "{fmt:?}");
        assert_eq!(combos(&h, "BC7 weighting"), 0, "{fmt:?}");
        assert_eq!(
            perceptual_ticks(&h),
            0,
            "{fmt:?}: the dropdown, not the tick"
        );
    }
}

/// Linear, Perceptual, Channel weighted, in that order, with their hovers; the values are every `Bc1Weights` value
/// plus Perceptual, so a new variant is offered.
#[test]
fn the_options_are_linear_perceptual_channel() {
    let labels: Vec<&str> = BC1_WEIGHTING_OPTIONS.iter().map(|o| o.1).collect();
    assert_eq!(labels, ["Linear", "Perceptual", "Channel weighted"]);
    assert_eq!(BC1_WEIGHTING_OPTIONS[1].2, PERCEPTUAL_HOVER);
    let mut values: Vec<Value> = BC1_WEIGHTING_OPTIONS.iter().map(|o| json!(o.0)).collect();
    values.retain(|v| v != "perceptual");
    let all: Vec<Value> = Bc1Weights::ALL.iter().map(|w| json!(w)).collect();
    assert_eq!(values, all);
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_in(d.path(), Format::Bc1);
    m.select_item(ROCK);
    let mut h = harness(m);
    open_combo(&mut h);
    for label in labels {
        assert_eq!(
            h.get_by_label(label).accesskit_node().is_disabled(),
            label == "Channel weighted",
            "{label} on a BC1 diffuse: only Channel weighted is off (Note NR4)"
        );
    }
}

/// CP10's writes on the BC1/BC3 row. Through the panel with nothing inherited: Perceptual sets `true` and clears the
/// weights, Channel sets `"channel"`, Linear over either writes both fields (Note PB6). Over an inherited perceptual or channel pick (the row's own
/// write, `set_field`): Channel adds `perceptual = false`, Linear writes `false` and `"linear"`.
#[test]
fn picking_each_option_sets_the_two_fields() {
    // Perceptual is for colour and Channel weighted for packed maps (Note NR4), so each is picked on its own host.
    for (packed, picks) in [
        (
            false,
            [
                (
                    "Perceptual",
                    "perceptual",
                    (Some(json!(true)), None),
                    (true, false),
                ),
                (
                    "Linear",
                    "linear",
                    (Some(json!(false)), Some(json!("linear"))),
                    (false, false),
                ),
            ],
        ),
        (
            true,
            [
                (
                    "Channel weighted",
                    "channel",
                    (None, Some(json!("channel"))),
                    (false, true),
                ),
                (
                    "Linear",
                    "linear",
                    (Some(json!(false)), Some(json!("linear"))),
                    (false, false),
                ),
            ],
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = if packed {
            packed_in(d.path(), Format::Bc1)
        } else {
            rock_in(d.path(), Format::Bc1)
        };
        m.select_item(ROCK);
        let mut h = harness(m);
        for (label, value, want, params) in picks {
            pick(&mut h, label);
            let m = h.state();
            assert_eq!(own(m, ROCK), want, "{label}");
            assert_eq!(row_value(m, ROCK), json!(value), "{label}");
            assert_eq!(shown(&h).as_deref(), Some(label), "{label}");
            assert_eq!(encode_params(m, ROCK), params, "{label}");
            assert_eq!(ignored(m, ROCK), Vec::<String>::new(), "{label}");
        }
    }
    for (toml, pick, want) in [
        (
            "[defaults.encoder]\nperceptual = true\n",
            "channel",
            (Some(json!(false)), Some(json!("channel"))),
        ),
        (
            "[defaults.encoder]\nperceptual = true\n",
            "linear",
            (Some(json!(false)), Some(json!("linear"))),
        ),
        (
            "[defaults.encoder]\nbc1_weights = \"channel\"\n",
            "linear",
            (Some(json!(false)), Some(json!("linear"))),
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready_with(d.path(), Some(toml));
        as_format(&mut m, ROCK, Format::Bc1);
        assert_ne!(row_value(&m, ROCK), json!(pick), "premise: {toml}");
        m.set_field(ROCK, BC1_WEIGHTING, json!(pick));
        idle(&mut m);
        assert_eq!(own(&m, ROCK), want, "{toml} {pick}");
        assert_eq!(row_value(&m, ROCK), json!(pick), "{toml} {pick}");
        assert_eq!(
            encode_params(&m, ROCK),
            (false, pick == "channel"),
            "{toml} {pick}"
        );
    }
}

/// An `_rmaos` on BC1 or BC3 can take Channel weighted; Perceptual keeps its lock (colour without data alpha).
#[test]
fn an_rmaos_can_pick_channel_but_not_perceptual() {
    let fmt = [Format::Bc1, Format::Bc3]
        .into_iter()
        .find(|f| {
            engine::policy::allowed_encodings_for(Subtype::Rmaos, Target::Cs, false)
                .contains(&(*f, ColorTag::Unorm))
        })
        .expect("an _rmaos may be BC1 or BC3 under cs");
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_with(d.path(), None);
    m.set_target(Target::Cs);
    idle(&mut m);
    m.set_field(ROCK, "subtype", json!("rmaos"));
    idle(&mut m);
    m.set_format(ROCK, fmt, ColorTag::Unorm);
    idle(&mut m);
    let p = profile(&m, ROCK);
    assert_eq!((p.subtype, p.format), (Subtype::Rmaos, fmt));
    assert!(weighting_option_lock(m.target, &p, "perceptual").is_some());
    assert_eq!(weighting_option_lock(m.target, &p, "channel"), None);
    let job = m.item(ROCK).unwrap().job.clone().unwrap();
    assert_eq!(
        field_view(m.target, &job, BC1_WEIGHTING).unwrap().lock,
        None
    );
    // A bulk Perceptual skips it with the lock's reason; Channel weighted reaches it.
    let keys = vec![ROCK.to_string()];
    m.apply_bulk_edit(&keys, BC1_WEIGHTING, BulkOp::Set(json!("perceptual")));
    idle(&mut m);
    assert_eq!(own(&m, ROCK), (None, None));
    m.apply_bulk_edit(&keys, BC1_WEIGHTING, BulkOp::Set(json!("channel")));
    idle(&mut m);
    assert_eq!(own(&m, ROCK), (None, Some(json!("channel"))));
    assert_eq!(encode_params(&m, ROCK), (false, true));
    assert_eq!(ignored(&m, ROCK), Vec::<String>::new());
    // In the panel the Perceptual entry is off, its hover the option's sentence and then the reason.
    m.select_item(ROCK);
    let mut h = harness(m);
    open_combo(&mut h);
    let entry = h.get_by_label("Perceptual");
    assert!(entry.accesskit_node().is_disabled());
    entry.hover();
    h.run();
    let want = format!("{PERCEPTUAL_HOVER}. Not here: perceptual is only for colour");
    assert!(
        h.query_by_label_contains(&want).is_some(),
        "the disabled hover reads {want:?}…"
    );
}

/// On BC1 with 1-bit alpha the engine ignores channel weights, so the entry is off with the reason; BC3 has no such
/// lock (it ignores `bc1_alpha`).
#[test]
fn channel_is_locked_under_one_bit_alpha() {
    let d = tempfile::tempdir().unwrap();
    let mut m = packed_in(d.path(), Format::Bc1);
    m.set_field(ROCK, "encoder.bc1_alpha", json!(true));
    idle(&mut m);
    let p = profile(&m, ROCK);
    assert!(p.bc1_one_bit_alpha());
    assert_eq!(
        weighting_option_lock(m.target, &p, "channel"),
        Some(ONE_BIT)
    );
    m.select_item(ROCK);
    let mut h = harness(m);
    open_combo(&mut h);
    assert!(h
        .get_by_label("Channel weighted")
        .accesskit_node()
        .is_disabled());
    // BC3 with the same `bc1_alpha`: no lock.
    let mut q = p.clone();
    q.format = Format::Bc3;
    assert!(q.encoder.bc1_alpha && !q.bc1_one_bit_alpha());
    assert_eq!(weighting_option_lock(Target::Cs, &q, "channel"), None);
}

/// Note NR4: Channel weighted is only for packed maps of three or more channels. A BC1 colour, normal, grey or `flow`
/// map is locked with the reason; an `_rmaos` is not. Bulk skips the locked one and writes the other.
#[test]
fn channel_is_locked_outside_packed_maps() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_in(d.path(), Format::Bc1);
    as_format(&mut m, LEAF, Format::Bc1);
    m.set_field(ROCK, "subtype", json!("rmaos"));
    idle(&mut m);
    m.set_format(ROCK, Format::Bc1, ColorTag::Unorm);
    idle(&mut m);
    assert_eq!(profile(&m, ROCK).subtype, Subtype::Rmaos, "premise");
    let mut p = profile(&m, LEAF);
    for st in [
        Subtype::Diffuse,
        Subtype::Normal,
        Subtype::Gray,
        Subtype::Flow,
    ] {
        p.subtype = st;
        assert_eq!(
            weighting_option_lock(Target::Cs, &p, "channel"),
            Some(BC1_CHANNEL_PACKED_LOCK),
            "{st:?}"
        );
    }
    assert_eq!(
        weighting_option_lock(Target::Cs, &profile(&m, ROCK), "channel"),
        None
    );
    let keys = vec![ROCK.to_string(), LEAF.to_string()];
    m.apply_bulk_edit(&keys, BC1_WEIGHTING, BulkOp::Set(json!("channel")));
    idle(&mut m);
    assert_eq!(own(&m, ROCK), (None, Some(json!("channel"))));
    assert_eq!(own(&m, LEAF), (None, None));
    let report = m.bulk.report.clone().unwrap_or_default();
    assert!(report.contains(BC1_CHANNEL_PACKED_LOCK), "{report}");
}

/// A stored Channel pick that 1-bit alpha later makes inert is shown as it is, never rewritten; the engine's Note
/// says why.
#[test]
fn channel_stays_shown_when_one_bit_alpha_arrives_later() {
    let d = tempfile::tempdir().unwrap();
    let mut m = packed_in(d.path(), Format::Bc1);
    m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
    idle(&mut m);
    m.set_field(ROCK, "encoder.bc1_alpha", json!(true));
    idle(&mut m);
    assert_eq!(own(&m, ROCK), (None, Some(json!("channel"))));
    assert_eq!(row_value(&m, ROCK), json!("channel"));
    let why = ignored(&m, ROCK);
    assert_eq!(why.len(), 1, "{why:?}");
    assert!(why[0].contains("encoder.bc1_alpha is on"), "{why:?}");
    m.select_item(ROCK);
    let h = harness(m);
    assert_eq!(shown(&h).as_deref(), Some("Channel weighted"));
}

/// Review Focus 5: leaving BC1/BC3 drops the texture's own channel pick, so no hidden value keeps warning.
#[test]
fn a_format_change_to_bc7_drops_the_channel_pick() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_in(d.path(), Format::Bc1);
    m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
    idle(&mut m);
    m.set_format(ROCK, Format::Bc7, ColorTag::Unorm);
    idle(&mut m);
    assert_eq!(profile(&m, ROCK).format, Format::Bc7);
    assert_eq!(own(&m, ROCK).1, None);
    assert_eq!(ignored(&m, ROCK), Vec::<String>::new());
}

/// BC1 and BC3 share the row, so moving between them keeps the pick.
#[test]
fn bc1_to_bc3_keeps_the_channel_pick() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_in(d.path(), Format::Bc1);
    m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
    idle(&mut m);
    for fmt in [Format::Bc3, Format::Bc1] {
        m.set_format(ROCK, fmt, ColorTag::Unorm);
        idle(&mut m);
        assert_eq!(own(&m, ROCK).1, Some(json!("channel")), "{fmt:?}");
        assert_eq!(row_value(&m, ROCK), json!("channel"), "{fmt:?}");
        assert_eq!(encode_params(&m, ROCK), (false, true), "{fmt:?}");
    }
}

/// Review Focus 5: the Format row's reset back to the inherited BC7 drops the channel pick too, in the reset's one
/// undo step; Undo brings both back.
#[test]
fn resetting_the_format_to_an_inherited_bc7_drops_the_channel_pick() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_in(d.path(), Format::Bc1);
    m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
    idle(&mut m);
    let steps = m.history.undo.len();
    m.clear_field(ROCK, "format");
    idle(&mut m);
    assert_eq!(
        profile(&m, ROCK).format,
        Format::Bc7,
        "premise: inherited BC7"
    );
    assert_eq!(own(&m, ROCK).1, None);
    assert_eq!(ignored(&m, ROCK), Vec::<String>::new());
    assert_eq!(m.history.undo.len(), steps + 1, "one step");
    m.undo();
    idle(&mut m);
    assert_eq!(profile(&m, ROCK).format, Format::Bc1);
    assert_eq!(own(&m, ROCK).1, Some(json!("channel")));
}

/// FMT-PERCEPTUAL-DATA's Go to lands on the weighting row the format shows: this one on BC1 and BC3, BC7's on BC7.
#[test]
fn go_to_from_perceptual_data_focuses_the_weighting_combo() {
    let field = sdc_gui::model::panel_groups::fix_field("FMT-PERCEPTUAL-DATA").unwrap();
    for (fmt, combo) in [
        (Format::Bc1, NAME),
        (Format::Bc3, NAME),
        (Format::Bc7, "BC7 weighting"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = rock_in(d.path(), fmt);
        m.select_item(ROCK);
        let mut h = harness(m);
        let pass = h.ctx.cumulative_pass_nr();
        h.state_mut().go_to_field(ROCK, field, pass);
        h.run_steps(3);
        assert!(
            h.get_by_role_and_label(Role::ComboBox, combo).is_focused(),
            "{fmt:?}: {combo} has the focus"
        );
        assert!(h.state().nav.reveal_field.is_none(), "{fmt:?}: taken once");
    }
}

/// Copy settings lists one weighting entry for a source's own `perceptual = true`: "BC1/BC3 weighting" on BC1 and BC3,
/// "BC7 weighting" on BC7, never also "Perceptual".
#[test]
fn copy_settings_lists_one_weighting_row_per_format() {
    for (fmt, want) in [
        (Format::Bc1, NAME),
        (Format::Bc3, NAME),
        (Format::Bc7, "BC7 weighting"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = rock_in(d.path(), fmt);
        let row = if fmt == Format::Bc7 {
            WEIGHTING
        } else {
            BC1_WEIGHTING
        };
        m.set_field(ROCK, row, json!("perceptual"));
        idle(&mut m);
        assert_eq!(own(&m, ROCK).0, Some(json!(true)), "premise: {fmt:?}");
        // The last clicked texture is the active one, which the dialog copies from.
        m.click_item(LEAF, false, false);
        m.click_item(ROCK, true, false);
        m.open_copy_settings();
        assert!(matches!(&m.dialog, Some(Dialog::CopySettings { from, .. }) if from == ROCK));
        let h = harness(m);
        // The checklist's ticks read "{row}: {value}".
        let entries: Vec<String> = h
            .query_all_by_role(Role::CheckBox)
            .filter_map(|n| n.accesskit_node().label().map(|l| l.to_string()))
            .filter(|l| l.contains("weighting: ") || l.starts_with("Perceptual: "))
            .collect();
        assert_eq!(entries, [format!("{want}: perceptual")], "{fmt:?}");
    }
}

/// Copying Format (BC1) and the weighting (Channel weighted) together onto a BC7 texture leaves it BC1 with Channel
/// weighted: the weighting is planned again against the format the copy writes.
#[test]
fn copy_format_and_weighting_onto_a_bc7_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut m = packed_in(d.path(), Format::Bc1);
    m.set_field(ODD, "subtype", json!("rmaos"));
    idle(&mut m);
    assert_eq!(profile(&m, ODD).format, Format::Bc7, "premise");
    m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
    idle(&mut m);
    m.apply_copy_settings(
        ROCK,
        &[ODD.to_string()],
        &["format".to_string(), BC1_WEIGHTING.to_string()],
    );
    idle(&mut m);
    assert_eq!(profile(&m, ODD).format, Format::Bc1);
    // The copy changed the format too, so the row at the click proved nothing of what is inherited (Note PB6).
    let channel = (Some(json!(false)), Some(json!("channel")));
    assert_eq!(own(&m, ODD), channel);
    assert_eq!(encode_params(&m, ODD), (false, true));
    assert!(
        m.bulk
            .report
            .as_deref()
            .is_some_and(|r| r.lines().any(|l| l == format!("{NAME}: written to 1 of 1"))),
        "{:?}",
        m.bulk.report
    );
}

/// The row's ↺ clears both fields and leaves the texture's own format; an own `perceptual = true` marks it edited.
#[test]
fn the_reset_clears_both_fields() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_in(d.path(), Format::Bc1);
    m.set_field(ROCK, BC1_WEIGHTING, json!("perceptual"));
    idle(&mut m);
    let job = m.item(ROCK).unwrap().job.clone().unwrap();
    let v = field_view(m.target, &job, BC1_WEIGHTING).unwrap();
    assert!(v.edited && v.provenance == "project_file", "{v:?}");
    // Both of the texture's own fields set (perceptual wins); the reset clears both.
    m.project
        .as_mut()
        .unwrap()
        .set_file_value(ROCK, BC1_WEIGHTING, &json!("channel"));
    m.select_item(ROCK);
    let mut h = harness(m);
    let combo = h.get_by_role_and_label(Role::ComboBox, NAME).rect();
    h.query_all_by_label("↺")
        .find(|n| (n.rect().center().y - combo.center().y).abs() < 4.0)
        .expect("the row's ↺")
        .click();
    h.run();
    idle(h.state_mut());
    h.run();
    let m = h.state();
    assert_eq!(own(m, ROCK), (None, None));
    assert_eq!(row_value(m, ROCK), json!("linear"));
    assert!(
        m.project
            .as_ref()
            .unwrap()
            .file_value(ROCK, "format")
            .is_some(),
        "the format override stays"
    );
}

/// Bulk: Perceptual skips a data-alpha BC3 with the lock's reason; Channel weighted reaches both. The bulk row lists
/// the three options with their reach. Copy settings carries a perceptual pick, which lives in the other field.
#[test]
fn bulk_and_copy_handle_both_fields() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_in(d.path(), Format::Bc1);
    as_packed(&mut m, LEAF, Format::Bc3);
    m.set_field(LEAF, "alpha.policy", json!("data"));
    idle(&mut m);
    let keys = vec![ROCK.to_string(), LEAF.to_string()];
    let row = bulk_fields(&m, &keys)
        .into_iter()
        .find(|r| r.field == BC1_WEIGHTING)
        .expect("a bulk BC1/BC3 weighting row");
    let reach: Vec<(&str, usize)> = row
        .option_reach
        .iter()
        .map(|(l, _, k)| (l.as_str(), *k))
        .collect();
    // Perceptual is for colour and Channel weighted for packed maps (Note NR4): each reaches one of the two.
    assert_eq!(
        reach,
        [("Linear", 2), ("Perceptual", 1), ("Channel weighted", 1)]
    );
    m.apply_bulk_edit(&keys, BC1_WEIGHTING, BulkOp::Set(json!("perceptual")));
    idle(&mut m);
    assert_eq!(own(&m, ROCK), (Some(json!(true)), None));
    assert_eq!(own(&m, LEAF), (None, None));
    assert!(
        m.bulk
            .report
            .as_deref()
            .is_some_and(|r| r.contains("1 of 2")),
        "{:?}",
        m.bulk.report
    );
    m.apply_bulk_edit(&keys, BC1_WEIGHTING, BulkOp::Set(json!("channel")));
    idle(&mut m);
    assert_eq!(own(&m, ROCK), (Some(json!(true)), None), "skipped");
    assert_eq!(own(&m, LEAF), (None, Some(json!("channel"))));
    m.set_field(ROCK, BC1_WEIGHTING, json!("perceptual"));
    as_format(&mut m, ODD, Format::Bc1);
    m.apply_copy_settings(ROCK, &[ODD.to_string()], &[BC1_WEIGHTING.into()]);
    idle(&mut m);
    assert_eq!(own(&m, ODD), (Some(json!(true)), None));
}

/// Note PB6: on a BC3 diffuse whose Perceptual data alpha holds back, each BC1/BC3 weighting pick writes what it means
/// and keeps meaning it once the alpha is blend.
#[test]
fn every_bc1_pick_under_data_alpha_survives_the_alpha_changing() {
    let rows = [
        (
            "channel",
            (Some(json!(false)), Some(json!("channel"))),
            false,
            Some(Bc1Weights::Channel),
        ),
        (
            "linear",
            (Some(json!(false)), Some(json!("linear"))),
            false,
            Some(Bc1Weights::Linear),
        ),
        ("perceptual", (Some(json!(true)), None), true, None),
    ];
    for (pick, keys, perceptual, weights) in rows {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready_with(d.path(), Some("target = \"vanilla\"\n"));
        as_format(&mut m, LEAF, Format::Bc3);
        m.set_field(LEAF, "alpha.policy", json!("data"));
        idle(&mut m);
        assert!(!profile(&m, LEAF).encoder.perceptual, "premise: held back");
        m.set_field(LEAF, BC1_WEIGHTING, json!(pick));
        idle(&mut m);
        assert_eq!(own(&m, LEAF), keys, "{pick}: keys");
        m.set_field(LEAF, "alpha.policy", json!("blend"));
        idle(&mut m);
        let e = profile(&m, LEAF).encoder;
        assert_eq!(
            (e.perceptual, e.bc1_weights),
            (perceptual, weights),
            "{pick}"
        );
    }
}

fn presets_harness(m: AppModel) -> Harness<'static, AppModel> {
    presets_harness_for(m, Subtype::Diffuse)
}

fn presets_harness_for(m: AppModel, st: Subtype) -> Harness<'static, AppModel> {
    let prefix = format!("{} — ", sdc_gui::model::labels::subtype_name(st));
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    // The families start open; a click on the PBR / CS heading folds it, which a Vanilla row does not need.
    if sdc_gui::model::presets::family_of(st) != "PBR / Community Shaders" {
        h.get_by_label("PBR / Community Shaders").click();
        h.run();
    }
    h.query_all_by_role(Role::DisclosureTriangle)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with(&prefix))
        })
        .expect("the sub-type's row")
        .click();
    h.run();
    h
}

/// The Diffuse row's own `encoder.perceptual` and `encoder.bc1_weights` in the draft.
fn preset_own(h: &mut Harness<'static, AppModel>) -> (Option<Value>, Option<Value>) {
    preset_own_of(h, Subtype::Diffuse)
}

fn preset_own_of(
    h: &mut Harness<'static, AppModel>,
    st: Subtype,
) -> (Option<Value>, Option<Value>) {
    let pm = h.state_mut().presets_model();
    (
        pm.field(st, "encoder.perceptual"),
        pm.field(st, BC1_WEIGHTING),
    )
}

fn preset_format(h: &mut Harness<'static, AppModel>, f: &str) {
    preset_format_of(h, Subtype::Diffuse, f);
}

fn preset_format_of(h: &mut Harness<'static, AppModel>, st: Subtype, f: &str) {
    h.state_mut()
        .presets_model()
        .set_field(st, "format", json!([f, "unorm"]));
    h.run();
}

/// The preset editor's Compression section has the same dropdown for a BC1 or BC3 sub-type, writing the preset's
/// own fields (CP10 over what the base gives), and no Perceptual tick there. BC7 keeps the tick.
#[test]
fn the_preset_weighting_writes_the_preset() {
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    let mut h = presets_harness(m);
    assert_eq!(perceptual_ticks(&h), 1, "premise: BC7 keeps the tick");
    assert_eq!(combos(&h, NAME), 0);
    for f in ["bc1", "bc3"] {
        preset_format(&mut h, f);
        assert_eq!(perceptual_ticks(&h), 0, "{f}: no Perceptual tick");
        for (label, want) in [
            ("Perceptual", (Some(json!(true)), None)),
            ("Linear", (None, None)),
        ] {
            open_combo(&mut h);
            h.get_by_label(label).click();
            h.run();
            assert_eq!(preset_own(&mut h), want, "{f}: {label}");
            assert_eq!(shown(&h).as_deref(), Some(label), "{f}: {label}");
        }
        open_combo(&mut h);
        assert!(
            h.get_by_label("Channel weighted")
                .accesskit_node()
                .is_disabled(),
            "{f}: Channel weighted is for packed maps (Note NR4)"
        );
        h.key_press(eframe::egui::Key::Escape);
        h.run();
    }
    // A packed map takes Channel weighted.
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    let mut h = presets_harness_for(m, Subtype::Rmaos);
    for f in ["bc1", "bc3"] {
        preset_format_of(&mut h, Subtype::Rmaos, f);
        for (label, want) in [
            ("Channel weighted", (None, Some(json!("channel")))),
            ("Linear", (None, None)),
        ] {
            open_combo(&mut h);
            h.get_by_label(label).click();
            h.run();
            assert_eq!(preset_own_of(&mut h, Subtype::Rmaos), want, "{f}: {label}");
            assert_eq!(shown(&h).as_deref(), Some(label), "{f}: {label}");
        }
    }
    // A base that sets perceptual (vanilla-quality's diffuse, FM43): Linear overrides it in the preset, also after an
    // own Perceptual pick that hides the base's value from the row's own profile.
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().new_preset(Target::Vanilla);
    m.presets_model().set_base("vanilla-quality");
    let mut h = presets_harness(m);
    preset_format(&mut h, "bc1");
    assert_eq!(
        shown(&h).as_deref(),
        Some("Perceptual"),
        "premise: inherited"
    );
    for (label, want) in [
        ("Linear", (Some(json!(false)), Some(json!("linear")))),
        ("Perceptual", (Some(json!(true)), None)),
        ("Linear", (Some(json!(false)), Some(json!("linear")))),
    ] {
        open_combo(&mut h);
        h.get_by_label(label).click();
        h.run();
        assert_eq!(preset_own(&mut h), want, "{label}");
        assert_eq!(shown(&h).as_deref(), Some(label), "{label}");
    }
}

/// Review A1: the draft's own `[defaults]` is part of what the sub-type inherits, so Linear over a draft default of
/// Channel weighted writes the override instead of clearing the sub-type's keys, and the saved preset resolves to
/// Linear.
#[test]
fn a_preset_linear_pick_holds_over_the_drafts_own_default() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("dflt.toml"),
        "schema_version = 1\nid = \"dflt\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n\
         [defaults.encoder]\nbc1_weights = \"channel\"\n",
    )
    .unwrap();
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.user_presets = Some(dir.path().to_path_buf());
    m.open_presets();
    m.presets_model().select("dflt");
    let mut h = presets_harness(m);
    preset_format(&mut h, "bc1");
    assert_eq!(
        shown(&h).as_deref(),
        Some("Channel weighted"),
        "premise: the draft's default"
    );
    open_combo(&mut h);
    h.get_by_label("Linear").click();
    h.run();
    assert_eq!(
        preset_own(&mut h),
        (Some(json!(false)), Some(json!("linear")))
    );
    assert_eq!(shown(&h).as_deref(), Some("Linear"));
    h.state_mut().presets_model().save().unwrap();
    let mut r = engine::presets::PresetRegistry::builtin().unwrap();
    r.add_dir(dir.path());
    let p = r.profile("dflt", Target::Cs, Subtype::Diffuse).unwrap();
    assert_eq!(
        (p.format, p.encoder.perceptual, p.encoder.bc1_weights),
        (Format::Bc1, false, Some(Bc1Weights::Linear)),
        "the saved preset"
    );
}

/// Re-review item 4: the sub-type already owns a Perceptual pick over the draft's Channel weighted default, so Linear
/// is written over the sub-type with its own two keys stripped (the default kept): the preset saves and reloads as
/// Linear.
#[test]
fn a_preset_linear_pick_over_an_own_perceptual_holds_after_reload() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("dflt.toml"),
        "schema_version = 1\nid = \"dflt\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n\
         [defaults.encoder]\nbc1_weights = \"channel\"\n",
    )
    .unwrap();
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.user_presets = Some(dir.path().to_path_buf());
    m.open_presets();
    m.presets_model().select("dflt");
    let mut h = presets_harness(m);
    preset_format(&mut h, "bc1");
    open_combo(&mut h);
    h.get_by_label("Perceptual").click();
    h.run();
    assert_eq!(
        preset_own(&mut h),
        (Some(json!(true)), None),
        "premise: an own Perceptual pick"
    );
    open_combo(&mut h);
    h.get_by_label("Linear").click();
    h.run();
    assert_eq!(
        preset_own(&mut h),
        (Some(json!(false)), Some(json!("linear")))
    );
    assert_eq!(shown(&h).as_deref(), Some("Linear"));
    h.state_mut().presets_model().save().unwrap();
    h.state_mut().presets_model().select("dflt");
    h.run();
    assert_eq!(
        preset_own(&mut h),
        (Some(json!(false)), Some(json!("linear"))),
        "reloaded"
    );
    assert_eq!(shown(&h).as_deref(), Some("Linear"), "reloaded");
    let mut r = engine::presets::PresetRegistry::builtin().unwrap();
    r.add_dir(dir.path());
    let p = r.profile("dflt", Target::Cs, Subtype::Diffuse).unwrap();
    assert_eq!(
        (p.format, p.encoder.perceptual, p.encoder.bc1_weights),
        (Format::Bc1, false, Some(Bc1Weights::Linear)),
        "the saved preset"
    );
}

/// Final review 2: a parent preset's `_d` branch rule makes the diffuse BC1 with Channel weighted, and its child picks
/// Linear on its own `_d` branch. The pick is written over what the branch resolves to with only the child rule's two
/// weighting keys left out (the parent's rule of the same shape kept), so the child saves an explicit Linear, which
/// still holds after a reload and in the registry.
#[test]
fn a_child_branch_linear_pick_holds_over_the_parents_same_suffix_rule() {
    let (f, t) = engine::policy::allowed_encodings(Subtype::Diffuse, Target::Cs)
        .into_iter()
        .find(|(f, _)| *f == Format::Bc1)
        .expect("a BC1 diffuse under cs");
    let id = |v: Value| v.as_str().unwrap().to_string();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("parent.toml"),
        format!(
            "schema_version = 1\nid = \"parent\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n\
             [[rules]]\nmatch = {{ subtypes = [\"diffuse\"], suffix = \"d\" }}\n\
             overrides = {{ format = \"{}\", color = {{ tag = \"{}\" }}, encoder = {{ bc1_weights = \"channel\" }} }}\n",
            id(json!(f)),
            id(json!(t))
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("child.toml"),
        "schema_version = 1\nid = \"child\"\nversion = \"1.0.0\"\nbase = \"parent\"\n",
    )
    .unwrap();
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.user_presets = Some(dir.path().to_path_buf());
    m.open_presets();
    m.presets_model().select("child");
    let mut h = presets_harness(m);
    h.query_all_by_role(Role::DisclosureTriangle)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("_d — "))
        })
        .expect("the _d branch")
        .click();
    h.run();
    assert_eq!(
        shown(&h).as_deref(),
        Some("Channel weighted"),
        "premise: the parent's rule"
    );
    open_combo(&mut h);
    h.get_by_label("Linear").click();
    h.run();
    let branch = |h: &mut Harness<'static, AppModel>| {
        let pm = h.state_mut().presets_model();
        let p = pm
            .row(Subtype::Diffuse)
            .and_then(|r| r.branches.iter().find(|b| b.suffix == "d"))
            .and_then(|b| b.profile.as_ref().ok())
            .map(|p| (p.format, p.encoder.perceptual, p.encoder.bc1_weights));
        (
            pm.branch_field(Subtype::Diffuse, "d", "encoder.perceptual"),
            pm.branch_field(Subtype::Diffuse, "d", BC1_WEIGHTING),
            p,
        )
    };
    let want = (
        Some(json!(false)),
        Some(json!("linear")),
        Some((Format::Bc1, false, Some(Bc1Weights::Linear))),
    );
    assert_eq!(branch(&mut h), want, "the pick");
    assert_eq!(shown(&h).as_deref(), Some("Linear"));
    h.state_mut().presets_model().save().unwrap();
    h.state_mut().presets_model().select("child");
    h.run();
    assert_eq!(branch(&mut h), want, "reloaded");
    // With the branch's own keys set, Linear is written over the branch without them, the parent's rule kept
    // (`Branch::weighting_inherited`), not over AP11's hint profile, which leaves the parent's rule out too.
    open_combo(&mut h);
    // The BC7 sub-type keeps its Perceptual tick beside the branch: the combo's entry is the other node.
    h.query_all_by_label("Perceptual")
        .find(|n| n.accesskit_node().role() != Role::CheckBox)
        .expect("the combo's Perceptual entry")
        .click();
    h.run();
    assert_eq!(
        branch(&mut h).0,
        Some(json!(true)),
        "premise: an own Perceptual pick"
    );
    open_combo(&mut h);
    h.get_by_label("Linear").click();
    h.run();
    assert_eq!(branch(&mut h), want, "Linear over an own Perceptual pick");
    h.state_mut().presets_model().save().unwrap();
    let mut r = engine::presets::PresetRegistry::builtin().unwrap();
    r.add_dir(dir.path());
    assert!(
        r.check_preset("child").is_ok(),
        "the saved child loads: {:?}",
        r.check_preset("child")
    );
}

/// Note NF4: `weighting_inherited` is the profile without exactly the two weighting keys and with every other key of
/// the same table kept; a sub-type that sets neither has none. A draft sub-type that sets only `bc1_weights` counts.
#[test]
fn a_sub_types_inherited_profile_loses_exactly_the_two_weighting_keys() {
    use engine::config::Bc1Search;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("wk.toml"),
        "schema_version = 1\nid = \"wk\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n\
         [subtypes.diffuse]\nformat = \"bc1\"\ncolor = { tag = \"unorm\" }\n\
         encoder = { perceptual = true, bc1_weights = \"channel\", bc1_search = \"fast\" }\n\n\
         [subtypes.rmaos]\nformat = \"bc1\"\ncolor = { tag = \"unorm\" }\n\
         encoder = { bc1_weights = \"channel\" }\n\n\
         [subtypes.glow.encoder]\nbc1_search = \"fast\"\n",
    )
    .unwrap();
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.user_presets = Some(dir.path().to_path_buf());
    m.open_presets();
    m.presets_model().select("wk");
    let pm = &*m.presets_model();
    let row = |st| pm.row(st).expect("a row");
    let diffuse = row(Subtype::Diffuse);
    let own = diffuse.profile.as_ref().unwrap();
    assert_eq!(
        own.encoder.bc1_weights,
        Some(Bc1Weights::Channel),
        "premise"
    );
    let e = &diffuse
        .weighting_inherited
        .as_ref()
        .expect("the sub-type sets both")
        .encoder;
    assert_eq!(e.bc1_weights, None, "bc1_weights is stripped too");
    assert!(!e.perceptual, "perceptual is back to its inherited false");
    assert_eq!(e.bc1_search, Bc1Search::Fast, "other encoder keys stay");
    assert_eq!(
        row(Subtype::Rmaos)
            .weighting_inherited
            .as_ref()
            .expect("bc1_weights alone is enough")
            .encoder
            .bc1_weights,
        None
    );
    assert!(row(Subtype::Glow).weighting_inherited.is_none());
    assert!(row(Subtype::Normal).weighting_inherited.is_none());
}

/// The same for a draft branch rule, and for the rule stripped by its index.
#[test]
fn a_branch_inherited_profile_loses_exactly_the_two_weighting_keys() {
    use engine::config::Bc1Search;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("wb.toml"),
        "schema_version = 1\nid = \"wb\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n\
         [[rules]]\nmatch = { subtypes = [\"diffuse\"], suffix = \"d\" }\n\
         overrides = { format = \"bc1\", color = { tag = \"unorm\" }, \
         encoder = { perceptual = true, bc1_weights = \"channel\", bc1_search = \"fast\" } }\n",
    )
    .unwrap();
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.user_presets = Some(dir.path().to_path_buf());
    m.open_presets();
    m.presets_model().select("wb");
    let row = m.presets_model().row(Subtype::Diffuse).expect("a row");
    let branch = |suffix: &str| row.branches.iter().find(|b| b.suffix == suffix).unwrap();
    let d = branch("d");
    assert_eq!(
        d.profile.as_ref().unwrap().encoder.bc1_weights,
        Some(Bc1Weights::Channel),
        "premise"
    );
    let e = &d
        .weighting_inherited
        .as_ref()
        .expect("the rule sets both")
        .encoder;
    assert_eq!(e.bc1_weights, None);
    assert!(!e.perceptual, "perceptual is back to its inherited false");
    assert_eq!(e.bc1_search, Bc1Search::Fast, "other encoder keys stay");
    assert!(
        row.weighting_inherited.is_none(),
        "the sub-type itself sets neither"
    );
    let others: Vec<_> = row.branches.iter().filter(|b| b.suffix != "d").collect();
    assert!(!others.is_empty(), "premise: another branch");
    assert!(others.iter().all(|b| b.weighting_inherited.is_none()));
}

/// Review A2: a copied format can turn on a destination's own 1-bit alpha (BC3 ignored it), so a Channel weighted
/// write the first plan let through is checked again against the format the copy leaves, and skipped with the lock.
#[test]
fn copy_checks_channel_against_the_copied_one_bit_alpha() {
    let d = tempfile::tempdir().unwrap();
    let mut m = packed_in(d.path(), Format::Bc1);
    m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
    idle(&mut m);
    as_packed(&mut m, ODD, Format::Bc1);
    m.set_field(ODD, "encoder.bc1_alpha", json!(true));
    idle(&mut m);
    m.set_field(ODD, "alpha.policy", json!("data"));
    idle(&mut m);
    m.set_format(ODD, Format::Bc3, ColorTag::Unorm);
    idle(&mut m);
    let p = profile(&m, ODD);
    assert!(
        p.format == Format::Bc3 && p.encoder.bc1_alpha,
        "premise: a BC3 with its own 1-bit alpha"
    );
    m.apply_copy_settings(
        ROCK,
        &[ODD.to_string()],
        &["format".to_string(), BC1_WEIGHTING.to_string()],
    );
    idle(&mut m);
    assert!(profile(&m, ODD).bc1_one_bit_alpha(), "BC1 with 1-bit alpha");
    assert_eq!(own(&m, ODD), (None, None));
    assert_eq!(ignored(&m, ODD), Vec::<String>::new());
    let report = m.bulk.report.clone().unwrap_or_default();
    assert!(
        report
            .lines()
            .any(|l| l.starts_with(&format!("{NAME}: ")) && l.contains(ONE_BIT)),
        "{report}"
    );
}

#[test]
fn copy_into_marked_bc1_checks_the_destinations_layered_one_bit_alpha() {
    for (inherited, copy_alpha) in [(false, false), (true, false), (true, true)] {
        let d = tempfile::tempdir().unwrap();
        let toml = inherited.then_some(
            r#"
[files."landscape/odd.png"]
subtype = "rmaos"

[subtypes.rmaos.encoder]
bc1_alpha = true
"#,
        );
        let mut m = ready_with(d.path(), toml);
        as_packed(&mut m, ROCK, Format::Bc1);
        if inherited {
            m.set_field(ROCK, "encoder.bc1_alpha", json!(false));
            idle(&mut m);
        }
        m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
        idle(&mut m);
        assert_eq!(row_value(&m, ROCK), json!("channel"));
        as_packed(&mut m, ODD, Format::Bc1);
        if !inherited {
            m.set_field(ODD, "encoder.bc1_alpha", json!(true));
        }
        m.set_field(ODD, "alpha.policy", json!("remove"));
        m.set_format(ODD, Format::Bc3, ColorTag::Unorm);
        idle(&mut m);
        let p = profile(&m, ODD);
        assert!(p.stores_bc3_colour_as_bc1());
        assert!(!p.encoder.bc1_alpha);
        assert_eq!(
            m.project
                .as_ref()
                .unwrap()
                .file_value(ODD, "encoder.bc1_alpha"),
            (!inherited).then_some(json!(true))
        );
        let before = own(&m, ODD);
        let mut fields = vec!["format".into(), BC1_WEIGHTING.into()];
        if copy_alpha {
            fields.push("encoder.bc1_alpha".into());
        }
        m.apply_copy_settings(ROCK, &[ODD.into()], &fields);
        idle(&mut m);
        let report = m.bulk.report.as_deref().unwrap();
        assert!(report.contains("Format: written to 1 of 1"), "{report}");
        if copy_alpha {
            assert!(
                report.contains(&format!("{NAME}: written to 1 of 1")),
                "{report}"
            );
            assert_eq!(own(&m, ODD).1, Some(json!("channel")));
        } else {
            assert!(
                report
                    .lines()
                    .any(|l| l.starts_with(NAME) && l.contains(ONE_BIT)),
                "{report}"
            );
            assert_eq!(own(&m, ODD), before);
        }
        let p = profile(&m, ODD);
        assert_eq!((p.format, p.format_requested), (Format::Bc1, None));
        assert_eq!(p.bc1_one_bit_alpha(), !copy_alpha);
        m.save().unwrap();
        let doc: toml::Value =
            toml::from_str(&std::fs::read_to_string(d.path().join("textures/sdc.toml")).unwrap())
                .unwrap();
        assert_eq!(doc["files"][ODD]["format"].as_str(), Some("bc1"));
    }
}

/// Review A3: a bulk Format reset and the channel picks its full plan drops are one undo step; one Undo brings back
/// both formats and both picks.
#[test]
fn a_bulk_format_reset_and_its_dropped_picks_undo_together() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock_in(d.path(), Format::Bc1);
    as_format(&mut m, LEAF, Format::Bc1);
    let keys = vec![ROCK.to_string(), LEAF.to_string()];
    for k in &keys {
        m.set_field(k, BC1_WEIGHTING, json!("channel"));
        idle(&mut m);
    }
    let steps = m.history.undo.len();
    m.apply_bulk_edit(&keys, "format", BulkOp::Clear);
    idle(&mut m);
    for k in &keys {
        assert_eq!(profile(&m, k).format, Format::Bc7, "{k}: inherited BC7");
        assert_eq!(own(&m, k).1, None, "{k}: dropped");
    }
    assert_eq!(m.history.undo.len(), steps + 1, "one step");
    m.undo();
    idle(&mut m);
    for k in &keys {
        assert_eq!(profile(&m, k).format, Format::Bc1, "{k}");
        assert_eq!(own(&m, k).1, Some(json!("channel")), "{k}");
    }
}

/// Review A4: a texture saved by the old Perceptual tick owns only `perceptual = false` over an inherited `true`. Its
/// row reads Linear, and Copy settings lists and writes Linear.
#[test]
fn copy_settings_carries_a_legacy_perceptual_off() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_with(d.path(), Some("[defaults.encoder]\nperceptual = true\n"));
    as_format(&mut m, ROCK, Format::Bc1);
    as_format(&mut m, ODD, Format::Bc1);
    m.project
        .as_mut()
        .unwrap()
        .set_file_value(ROCK, "encoder.perceptual", &json!(false));
    m.replan();
    idle(&mut m);
    assert_eq!(row_value(&m, ROCK), json!("linear"), "premise");
    assert_eq!(row_value(&m, ODD), json!("perceptual"), "premise");
    m.click_item(ODD, false, false);
    m.click_item(ROCK, true, false);
    m.open_copy_settings();
    let mut h = harness(m);
    let entries: Vec<String> = h
        .query_all_by_role(Role::CheckBox)
        .filter_map(|n| n.accesskit_node().label().map(|l| l.to_string()))
        .filter(|l| l.contains("weighting: "))
        .collect();
    assert_eq!(entries, [format!("{NAME}: linear")]);
    let m = h.state_mut();
    m.apply_copy_settings(ROCK, &[ODD.to_string()], &[BC1_WEIGHTING.to_string()]);
    idle(m);
    assert_eq!(own(m, ODD), (Some(json!(false)), Some(json!("linear"))));
    assert_eq!(row_value(m, ODD), json!("linear"));
    assert_eq!(encode_params(m, ODD), (false, false));
}

/// Review minor: the Copy menu and its checklist offer the same rows. A weighting row needs the source's resolved
/// format, so a texture with no job whose only own value is `perceptual = true` offers nothing to copy.
#[test]
fn the_copy_menu_offers_what_the_checklist_lists() {
    const AO: &str = "landscape/rock01_ao.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_with(
        d.path(),
        Some("[files.\"landscape/rock01_ao.png\"]\nencoder.perceptual = true\n"),
    );
    assert!(
        m.item(AO).is_some_and(|i| i.job.is_none()),
        "premise: no job"
    );
    m.click_item(ROCK, false, false);
    m.click_item(AO, true, false);
    let copy = m
        .item_menu()
        .into_iter()
        .find(|e| e.action == MenuAction::CopyFromActive)
        .unwrap();
    assert!(copy.disabled.is_some(), "{copy:?}");
    m.open_copy_settings();
    assert!(m.dialog.is_none(), "no checklist opens");
}

/// Rock01 as a saved BC1 with its own Channel pick, its Format just reset: the follow-up that drops the pick waits for
/// the held full plan.
fn format_reset_waiting(dir: &Path) -> AppModel {
    let mut m = packed_in(dir, Format::Bc1);
    m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
    idle(&mut m);
    m.edit_docs("sets", None, true, |_, s| s.create_set("mine/empty"));
    idle(&mut m);
    m.save().unwrap();
    m.hold_plan_results = true;
    m.clear_field(ROCK, "format");
    m
}

/// Note NW8: every reload of `sdc.toml` from disk drops the follow-up a Format reset queued: Reload, the save-conflict
/// dialog's, and the focus return's. The text read stays as it is on disk, with no undo step and nothing unsaved.
#[test]
fn every_reload_from_disk_drops_a_queued_format_reset() {
    for how in ["reload", "dialog", "focus"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = format_reset_waiting(d.path());
        let toml = m.root.clone().unwrap().join("sdc.toml");
        // The reset without its follow-up, so the follow-up would still have the pick to drop after the reload.
        let on_disk = m.project.as_ref().unwrap().text() + "# by another editor\n";
        if how == "dialog" {
            std::fs::write(&toml, &on_disk).unwrap();
            assert!(m.save().is_err(), "guard: the save meets the edit on disk");
            m.resolve_external_change(DocKind::SdcToml, false);
        } else {
            m.save().unwrap();
            std::fs::write(&toml, &on_disk).unwrap();
            if how == "reload" {
                m.reload_documents();
            } else {
                assert_eq!(m.check_sources(), 1, "guard: the hand edit is seen");
            }
        }
        assert_eq!(m.project.as_ref().unwrap().text(), on_disk, "guard: {how}");
        let end = std::time::Instant::now() + Duration::from_secs(60);
        let mut held = vec![];
        let current = m.generation();
        while !held.iter().any(|x| {
            matches!(x, sdc_gui::worker::WorkerMsg::Planned { generation, .. } if *generation == current)
        }) {
            m.poll();
            held.extend(m.take_held());
            assert!(std::time::Instant::now() < end, "the plan never arrived");
            std::thread::sleep(Duration::from_millis(10));
        }
        for x in held {
            m.handle_held(x);
        }
        m.hold_plan_results = false;
        idle(&mut m);
        assert_eq!(
            m.project.as_ref().unwrap().text(),
            on_disk,
            "{how}: the dropped reset was written"
        );
        assert_eq!(m.history.undo.len(), 0, "{how}");
        assert!(!m.is_dirty(), "{how}");
    }
}

/// Note NW8: reloading `sdc-project.toml` alone keeps the follow-up of a Format reset in `sdc.toml`, which that reload
/// leaves as it was saved: the settled plan still drops the Channel pick.
#[test]
fn reloading_the_sets_file_keeps_a_queued_format_reset() {
    let d = tempfile::tempdir().unwrap();
    let mut m = format_reset_waiting(d.path());
    let sets = m.root.clone().unwrap().join("sdc-project.toml");
    m.edit_docs("sets", None, true, |_, s| s.create_set("mine/other"));
    let on_disk = std::fs::read_to_string(&sets).unwrap() + "# by another editor\n";
    std::fs::write(&sets, &on_disk).unwrap();
    assert!(m.save().is_err(), "guard: the save meets the edit on disk");
    m.resolve_external_change(DocKind::Project, false);
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), on_disk, "guard");
    assert_eq!(own(&m, ROCK).1, Some(json!("channel")), "guard: it waits");
    m.hold_plan_results = false;
    for x in m.take_held() {
        m.handle_held(x);
    }
    idle(&mut m);
    assert_eq!(own(&m, ROCK), (None, None));
}

/// Locks the slot `key` fills, in the set it belongs to (a lone file gets its own set first).
fn lock_slot_of(m: &mut AppModel, key: &str) {
    use sdc_gui::model::sets::{set_views, SlotFill};
    let find = |m: &AppModel| {
        set_views(m)
            .into_iter()
            .find(|v| v.members.iter().any(|k| k == key))
    };
    if find(m).is_none() {
        m.drop_new_set(key).unwrap();
        idle(m);
    }
    let v = find(m).expect("a set holding the texture");
    let n = v
        .slots
        .iter()
        .find(|(_, f)| matches!(f, SlotFill::Own { item } if item == key))
        .and_then(|(k, _)| k.slot_number())
        .expect("a numbered slot the texture fills");
    m.set_slot_lock(&v.id, n, true).unwrap();
    idle(m);
}

/// A locked BC3 and a locked BC1 target take none of format, weighting or 1-bit alpha from a copy, while an unlocked BC1
/// target beside them takes the weighting. Catches the retry loop of `apply_copy_settings` losing its locked filter (the
/// locked cells flip to Write), and a re-judge that skips every cell (the unlocked one is not written).
#[test]
fn copy_leaves_locked_bc1_and_bc3_targets_alone() {
    const FIELDS: [&str; 5] = [
        "format",
        "color.tag",
        BC1_WEIGHTING,
        "encoder.bc1_alpha",
        "encoder.perceptual",
    ];
    let d = tempfile::tempdir().unwrap();
    const MOSS: &str = "landscape/moss.png";
    let root = mod_folder(d.path());
    std::fs::copy(root.join(LEAF), root.join(MOSS)).unwrap();
    let mut m = packed_in(d.path(), Format::Bc1);
    m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
    idle(&mut m);
    as_packed(&mut m, ODD, Format::Bc1);
    as_packed(&mut m, LEAF, Format::Bc1);
    as_packed(&mut m, MOSS, Format::Bc1);
    m.set_field(ODD, "encoder.bc1_alpha", json!(true));
    idle(&mut m);
    m.set_field(ODD, "alpha.policy", json!("data"));
    idle(&mut m);
    m.set_format(ODD, Format::Bc3, ColorTag::Unorm);
    idle(&mut m);
    for k in [ODD, LEAF] {
        lock_slot_of(&mut m, k);
        assert!(
            sdc_gui::model::sets::locked_items(&m).contains_key(k),
            "premise: {k} fills a locked slot"
        );
    }
    let snapshot = |m: &AppModel| {
        let p = m.project.as_ref().unwrap();
        [ODD, LEAF].map(|k| FIELDS.map(|f| p.file_value(k, f)))
    };
    let (before, formats) = (snapshot(&m), [ODD, LEAF].map(|k| profile(&m, k).format));
    assert_eq!(formats, [Format::Bc3, Format::Bc1], "premise");
    m.apply_copy_settings(
        ROCK,
        &[ODD.to_string(), LEAF.to_string(), MOSS.to_string()],
        &[
            "format".into(),
            BC1_WEIGHTING.into(),
            "encoder.bc1_alpha".into(),
        ],
    );
    idle(&mut m);
    assert_eq!(snapshot(&m), before, "a locked target is not written");
    assert_eq!(
        [ODD, LEAF].map(|k| profile(&m, k).format),
        formats,
        "nor re-formatted"
    );
    let report = m.bulk.report.clone().unwrap_or_default();
    assert_eq!(
        own(&m, MOSS).1,
        Some(json!("channel")),
        "the unlocked target takes it: {report}"
    );
    let why = sdc_gui::model::sets::SLOT_LOCKED;
    assert!(
        report.contains(&format!("locked on 2 of 3: {why}")),
        "{report}"
    );
}
