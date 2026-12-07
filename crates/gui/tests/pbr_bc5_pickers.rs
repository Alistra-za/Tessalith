//! Note IP3: a texture's own Format pickers and write guard leave BC5 out of a `pbr_normal` whose set is not PBR or
//! whose normal base level is Keep; a bulk edit and Copy settings follow validation (LA1) and report what landed.
mod support;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use engine::config::{ColorTag, Format, Subtype};
use engine::shader::Shader;
use sdc_gui::model::bulk::BulkOp;
use sdc_gui::model::fields::format_label;
use sdc_gui::model::*;
use serde_json::json;
use std::path::Path;
use std::time::Duration;
use support::*;

const N: &str = "landscape/rock01_normal.png";
const LEAF: &str = "landscape/leaf.png";

fn idle(m: &mut AppModel) {
    assert!(
        m.wait_idle(Duration::from_secs(120)),
        "planning did not finish"
    );
}

fn file(m: &AppModel, k: &str, f: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(k, f)
}

/// `pbr_opened` with the normal's set read as `shader` (None: the fixture's own pick) and its base level `base`.
fn model(dir: &Path, shader: Option<Shader>, keep: bool) -> AppModel {
    let mut m = pbr_opened(dir);
    if let Some(s) = shader {
        m.set_shader("landscape/rock01", Some(s));
        idle(&mut m);
    }
    if keep {
        m.set_field(N, "mips.normal_base", json!("keep"));
        idle(&mut m);
    }
    let j = m.item(N).unwrap().job.as_ref().unwrap();
    assert_eq!(j.profile.subtype, Subtype::PbrNormal);
    m
}

fn bc5_label() -> String {
    format_label(Format::Bc5, ColorTag::Unorm)
}

/// Whether the texture panel's Format combo of `N` lists BC5.
fn panel_offers_bc5(m: AppModel) -> bool {
    let mut m = m;
    m.select_item(N);
    let mut h = crate::bc6h_colour_gui::harness(m);
    crate::bc6h_colour_gui::open_format(&mut h);
    // The texture panel's choices are named by format alone (Note HI11).
    h.query_by_label("BC5").is_some()
}

/// Whether the set card's Normal slot format combo lists BC5.
fn card_offers_bc5(m: AppModel) -> bool {
    let mut m = m;
    let set = m
        .sets
        .iter()
        .find(|s| s.key.ends_with("landscape/rock01"))
        .unwrap()
        .key
        .clone();
    m.select_set(&set);
    let mut h = crate::bc6h_colour_gui::harness(m);
    let combos: Vec<_> = h
        .query_all_by_role(Role::ComboBox)
        .filter(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.ends_with(" format") && l.contains("ormal"))
        })
        .collect();
    assert_eq!(combos.len(), 1, "one Normal slot format combo");
    combos[0].click();
    h.run();
    h.query_by_label(&bc5_label()).is_some()
}

/// The RED of each pair is the Advanced Skin and Keep rows; the PBR control offers BC5 before and after.
#[test]
fn the_texture_panel_offers_bc5_on_a_pbr_normal_but_not_on_a_skin_or_keep_one() {
    let d = tempfile::tempdir().unwrap();
    assert!(panel_offers_bc5(model(d.path(), None, false)));
    let d = tempfile::tempdir().unwrap();
    assert!(!panel_offers_bc5(model(
        d.path(),
        Some(Shader::AdvancedSkin),
        false
    )));
    let d = tempfile::tempdir().unwrap();
    assert!(!panel_offers_bc5(model(d.path(), None, true)));
}

#[test]
fn the_set_card_offers_bc5_on_a_pbr_normal_but_not_on_a_skin_or_keep_one() {
    let d = tempfile::tempdir().unwrap();
    assert!(card_offers_bc5(model(d.path(), None, false)));
    let d = tempfile::tempdir().unwrap();
    assert!(!card_offers_bc5(model(
        d.path(),
        Some(Shader::AdvancedSkin),
        false
    )));
    let d = tempfile::tempdir().unwrap();
    assert!(!card_offers_bc5(model(d.path(), None, true)));
}

#[test]
fn the_write_guard_refuses_bc5_on_a_skin_or_keep_pbr_normal() {
    for (shader, keep, want) in [
        (None, false, true),
        (Some(Shader::AdvancedSkin), false, false),
        (None, true, false),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = model(d.path(), shader, keep);
        m.set_format(N, Format::Bc5, ColorTag::Unorm);
        idle(&mut m);
        assert_eq!(
            file(&m, N, "format").is_some(),
            want,
            "{shader:?} keep {keep}"
        );
    }
}

/// Two `pbr_normal`s, `N` on Keep and `LEAF` on Renormalize: a bulk BC5 writes both (LA1 shows its CFG-INVALID on
/// the Keep one) and the report counts both. The RED is the report and the Keep texture's format.
#[test]
fn a_bulk_bc5_writes_a_keep_normal_too_and_reports_what_landed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), None, true);
    m.decide(LEAF, Answer::Subtype(Subtype::PbrNormal));
    idle(&mut m);
    m.apply_bulk_edit(
        &[N.to_string(), LEAF.to_string()],
        "format",
        BulkOp::Set(json!(["bc5", "unorm"])),
    );
    idle(&mut m);
    assert_eq!(file(&m, N, "format"), Some(json!("bc5")));
    assert_eq!(file(&m, LEAF, "format"), Some(json!("bc5")));
    let report = m.bulk.report.clone().unwrap_or_default();
    assert!(report.contains("written to 2 of 2"), "{report}");
}

/// Copying BC5 and Renormalize together onto a Keep texture writes both, however the pair looked before the copy.
#[test]
fn copy_settings_writes_bc5_and_renormalize_onto_a_keep_normal() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), None, false);
    m.decide(LEAF, Answer::Subtype(Subtype::PbrNormal));
    idle(&mut m);
    m.set_field(LEAF, "mips.normal_base", json!("keep"));
    idle(&mut m);
    m.set_format(N, Format::Bc5, ColorTag::Unorm);
    m.set_field(N, "mips.normal_base", json!("renormalize"));
    idle(&mut m);
    m.apply_copy_settings(
        N,
        &[LEAF.to_string()],
        &["format".to_string(), "mips.normal_base".to_string()],
    );
    idle(&mut m);
    assert_eq!(file(&m, LEAF, "format"), Some(json!("bc5")));
    assert_eq!(
        file(&m, LEAF, "mips.normal_base"),
        Some(json!("renormalize"))
    );
    let report = m.bulk.report.clone().unwrap_or_default();
    let lines: Vec<&str> = report.lines().collect();
    assert_eq!(lines.len(), 2, "{report}");
    assert!(
        lines.iter().all(|l| l.contains("written to 1 of 1")),
        "{report}"
    );
}

/// A destination retyped `normal` whose plan has not landed: the write guard (which reads the document's type)
/// refuses BC5 there inside the batch, and the report counts only the texture that took it.
#[test]
fn a_bulk_report_counts_only_what_the_guard_let_through() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), None, false);
    m.decide(LEAF, Answer::Subtype(Subtype::PbrNormal));
    idle(&mut m);
    m.decide(LEAF, Answer::Subtype(Subtype::Normal));
    m.apply_bulk_edit(
        &[N.to_string(), LEAF.to_string()],
        "format",
        BulkOp::Set(json!(["bc5", "unorm"])),
    );
    idle(&mut m);
    assert_eq!(file(&m, N, "format"), Some(json!("bc5")));
    assert_eq!(file(&m, LEAF, "format"), None);
    let report = m.bulk.report.clone().unwrap_or_default();
    assert!(report.contains("written to 1 of 2"), "{report}");
}
