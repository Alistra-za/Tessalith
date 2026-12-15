//! Notes IP3, IR: a texture's own Format pickers and write guard leave BC5 out of a `pbr_normal` whose set's shader
//! does not rebuild Z (neither PBR nor Advanced Skin) or whose normal base level is Keep; a bulk edit and Copy settings
//! follow validation (LA1) and report what landed.
mod support;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use engine::codes::Code;
use engine::config::{AlphaPolicy, ColorTag, Format, GreenConvention, Subtype};
use engine::shader::Shader;
use sdc_gui::model::bulk::BulkOp;
use sdc_gui::model::fields::format_label;
use sdc_gui::model::sets::{borrowed_normal, views, SlotFill, SlotKind};
use sdc_gui::model::*;
use serde_json::json;
use std::path::Path;
use std::time::Duration;
use support::*;

pub(crate) const N: &str = "landscape/rock01_normal.png";
const LEAF: &str = "landscape/leaf.png";
const SECOND: &str = "landscape/rock01b_normal.png";
const LENDER: &str = "landscape/rock01";
const BORROWER: &str = "landscape/leaf";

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
pub(crate) fn model(dir: &Path, shader: Option<Shader>, keep: bool) -> AppModel {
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
    format_option(&format_label(Format::Bc5, ColorTag::Unorm), Format::Bc5)
}

/// Whether the texture panel's Format combo of `N` lists BC5; it lists RG8 with it (Note NZ1).
fn panel_offers_bc5(m: AppModel) -> bool {
    let mut m = m;
    m.select_item(N);
    let mut h = crate::bc6h_colour_gui::harness(m);
    crate::bc6h_colour_gui::open_format(&mut h);
    // The texture panel's choices are named by format alone (Note HI11).
    let bc5 = h.query_by_label("BC5 8 bpp").is_some();
    assert_eq!(
        h.query_by_label("RG8 16 bpp").is_some(),
        bc5,
        "RG8 goes with BC5"
    );
    bc5
}

/// Whether the set card's Normal slot format combo lists BC5; it lists RG8 with it (Note NZ1).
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
    let bc5 = h.query_by_label(&bc5_label()).is_some();
    let rg8 = format_option(&format_label(Format::Rg8, ColorTag::Unorm), Format::Rg8);
    assert_eq!(h.query_by_label(&rg8).is_some(), bc5, "RG8 goes with BC5");
    bc5
}

/// Note IR: Advanced Skin rebuilds Z like TruePBR, so its rows offer BC5 (the RED: they hid it); the Default and Keep
/// rows still hide it.
#[test]
fn the_texture_panel_offers_bc5_on_a_pbr_normal_but_not_on_a_default_or_keep_one() {
    let d = tempfile::tempdir().unwrap();
    assert!(panel_offers_bc5(model(d.path(), None, false)));
    let d = tempfile::tempdir().unwrap();
    assert!(panel_offers_bc5(model(
        d.path(),
        Some(Shader::AdvancedSkin),
        false
    )));
    let d = tempfile::tempdir().unwrap();
    assert!(!panel_offers_bc5(model(
        d.path(),
        Some(Shader::Default),
        false
    )));
    let d = tempfile::tempdir().unwrap();
    assert!(!panel_offers_bc5(model(d.path(), None, true)));
}

#[test]
fn the_set_card_offers_bc5_on_a_pbr_normal_but_not_on_a_default_or_keep_one() {
    let d = tempfile::tempdir().unwrap();
    assert!(card_offers_bc5(model(d.path(), None, false)));
    let d = tempfile::tempdir().unwrap();
    assert!(card_offers_bc5(model(
        d.path(),
        Some(Shader::AdvancedSkin),
        false
    )));
    let d = tempfile::tempdir().unwrap();
    assert!(!card_offers_bc5(model(
        d.path(),
        Some(Shader::Default),
        false
    )));
    let d = tempfile::tempdir().unwrap();
    assert!(!card_offers_bc5(model(d.path(), None, true)));
}

#[test]
fn the_write_guard_refuses_bc5_on_a_default_or_keep_pbr_normal() {
    for (shader, keep, want) in [
        (None, false, true),
        (Some(Shader::AdvancedSkin), false, true),
        (Some(Shader::Default), false, false),
        (None, true, false),
    ] {
        for format in [Format::Bc5, Format::Rg8] {
            let d = tempfile::tempdir().unwrap();
            let mut m = model(d.path(), shader, keep);
            m.set_format(N, format, ColorTag::Unorm);
            idle(&mut m);
            assert_eq!(
                file(&m, N, "format").is_some(),
                want,
                "{shader:?} keep {keep} {format:?}"
            );
        }
    }
}

/// `pbr_opened` with `N` typed plain `normal` in a set read as `shader`; with `alpha`, its source alpha varies.
fn plain_normal(dir: &Path, shader: Shader, alpha: bool) -> AppModel {
    let mut m = pbr_opened(dir);
    if alpha {
        image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgba([128u8, 128, 255, (x * 4) as u8]))
            .save(dir.join("textures").join(N))
            .unwrap();
        m.replan();
        idle(&mut m);
    }
    m.set_shader(LENDER, Some(shader));
    idle(&mut m);
    m.decide(N, Answer::Subtype(Subtype::Normal));
    idle(&mut m);
    let j = m.item(N).unwrap().job.as_ref().unwrap();
    assert_eq!(j.profile.subtype, Subtype::Normal, "{shader:?}");
    m
}

/// Note NZ1 (owner: "bc5 is unselectable on the shared advanced skin normal set"): a plain `normal` is offered BC5 and
/// RG8 where a `pbr_normal` may take them and no alpha is lost: not under a shader that reads Z directly, not while a
/// varying alpha is kept, and not when a Default set borrows it.
#[test]
fn a_plain_normal_of_a_set_that_rebuilds_z_is_offered_the_two_channel_formats() {
    type Case = (&'static str, fn(&Path) -> AppModel, bool);
    let cases: [Case; 6] = [
        (
            "skin",
            |d| plain_normal(d, Shader::AdvancedSkin, false),
            true,
        ),
        ("pbr", |d| plain_normal(d, Shader::Pbr, false), true),
        (
            "default",
            |d| plain_normal(d, Shader::Default, false),
            false,
        ),
        (
            "alpha kept",
            |d| plain_normal(d, Shader::AdvancedSkin, true),
            false,
        ),
        (
            "alpha removed",
            |d| {
                let mut m = plain_normal(d, Shader::AdvancedSkin, true);
                m.set_field(N, "alpha.policy", json!("remove"));
                idle(&mut m);
                m
            },
            true,
        ),
        (
            "lent to a Default set",
            |d| {
                let mut m = plain_normal(d, Shader::AdvancedSkin, false);
                lend_to(&mut m, Shader::Default, true);
                assert_eq!(borrowed(&m).as_deref(), Some(N));
                m
            },
            false,
        ),
    ];
    for (name, make, offers) in cases {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(panel_offers_bc5(make(d.path())), offers, "panel, {name}");
        let d = tempfile::tempdir().unwrap();
        assert_eq!(card_offers_bc5(make(d.path())), offers, "card, {name}");
        // The write guard agrees with the offer, through either setter.
        for bare in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let mut m = make(d.path());
            if bare {
                m.set_field(N, "format", json!("rg8"));
            } else {
                m.set_format(N, Format::Rg8, ColorTag::Unorm);
            }
            idle(&mut m);
            let want = if offers {
                (Some(json!("rg8")), Some(json!("pbr_normal")))
            } else {
                (None, Some(json!("normal")))
            };
            assert_eq!(
                (file(&m, N, "format"), file(&m, N, "subtype")),
                want,
                "write, {name}, bare {bare}"
            );
        }
    }
}

/// Note NZ1: the pick writes the type, the format and the tag as one step; nothing is written before it, and a bulk
/// write retypes nothing.
#[test]
fn a_two_channel_pick_on_a_plain_normal_is_one_undo_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain_normal(d.path(), Shader::AdvancedSkin, false);
    let text = |m: &AppModel| m.project.as_ref().unwrap().text();
    let before = text(&m);
    let pushes = m.history.pushes;
    m.set_format(N, Format::Bc5, ColorTag::Unorm);
    idle(&mut m);
    assert_eq!(m.history.pushes, pushes + 1);
    assert_eq!(m.undo_label(), Some("Format"));
    for (f, v) in [
        ("subtype", "pbr_normal"),
        ("format", "bc5"),
        ("color.tag", "unorm"),
    ] {
        assert_eq!(file(&m, N, f), Some(json!(v)), "{f}");
    }
    let j = m.item(N).unwrap().job.as_ref().unwrap();
    assert_eq!(
        j.status,
        engine::policy::JobStatus::Ready,
        "{:?}",
        j.warnings
    );
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), before);

    m.apply_bulk_edit(
        &[N.to_string()],
        "format",
        BulkOp::Set(json!(["bc5", "unorm"])),
    );
    idle(&mut m);
    assert_eq!(text(&m), before, "a bulk write retypes nothing");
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

/// The leaf set, decided as a diffuse and picked `shader`; with `share` its Normal slot borrows rock01's.
pub(crate) fn lend_to(m: &mut AppModel, shader: Shader, share: bool) {
    m.decide(LEAF, Answer::Subtype(Subtype::Diffuse));
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Cutout));
    idle(m);
    m.set_shader(BORROWER, Some(shader));
    idle(m);
    if share {
        m.edit_docs("Borrow the normal", None, true, |_, s| {
            s.set_borrow(BORROWER, 2, Some(LENDER))
        });
        idle(m);
    }
    let pick = m.item(LEAF).unwrap().job.as_ref().unwrap().shader.as_ref();
    assert_eq!(pick.map(|p| p.shader), Some(shader), "the borrower's pick");
}

/// The item the leaf set's Normal slot borrows, if any.
fn borrowed(m: &AppModel) -> Option<String> {
    let all = views(m);
    let v = all.iter().find(|v| v.id == BORROWER)?;
    match v.slots.get(&SlotKind::Normal) {
        Some(SlotFill::Borrowed { from, item }) if from == LENDER => Some(item.clone()),
        _ => None,
    }
}

/// The item that fills rock01's own Normal slot.
fn own_normal(m: &AppModel) -> String {
    let all = views(m);
    let v = all.iter().find(|v| v.id == LENDER).unwrap();
    match v.slots.get(&SlotKind::Normal) {
        Some(SlotFill::Own { item }) => item.clone(),
        other => panic!("rock01's Normal slot: {other:?}"),
    }
}

fn has_bc5_code(m: &AppModel, k: &str) -> bool {
    let j = m.item(k).unwrap().job.as_ref().unwrap();
    j.warnings.iter().any(|w| w.code == Code::FmtBc5Normal)
}

/// `pbr_opened` with a second flat normal `SECOND` joined to rock01, both BC5 `pbr_normal`s, and the leaf set picked
/// `borrower`, borrowing rock01's Normal slot when `share`.
fn two_normals(dir: &Path, borrower: Shader, share: bool) -> AppModel {
    flat(&dir.join("textures").join(SECOND));
    let mut m = pbr_opened(dir);
    m.edit_docs("Join the second normal", None, true, |_, s| {
        s.add_member(LENDER, SECOND)
    });
    idle(&mut m);
    m.decide(SECOND, Answer::Subtype(Subtype::PbrNormal));
    m.decide(SECOND, Answer::Green(GreenConvention::Directx));
    idle(&mut m);
    for k in [N, SECOND] {
        m.set_format(k, Format::Bc5, ColorTag::Unorm);
        idle(&mut m);
    }
    for k in [N, SECOND] {
        let j = m.item(k).unwrap().job.as_ref().unwrap();
        assert_eq!(j.profile.subtype, Subtype::PbrNormal, "{k}");
        assert_eq!(j.profile.format, Format::Bc5, "{k}");
    }
    lend_to(&mut m, borrower, share);
    m
}

fn the_other(k: &str) -> &'static str {
    if k == N {
        SECOND
    } else {
        N
    }
}

/// Note NP3: the borrower reads one member of rock01, so only that one is blocked for BC5. The RED is
/// the unlent member's code: the engine knew only the lender set.
#[test]
fn bc5_on_the_normal_member_no_borrower_reads_is_not_blocked() {
    let d = tempfile::tempdir().unwrap();
    let m = two_normals(d.path(), Shader::Default, true);
    let lent = borrowed(&m).expect("the leaf set borrows rock01's normal");
    let unlent = the_other(&lent);
    assert!(has_bc5_code(&m, &lent), "{lent}");
    assert!(!has_bc5_code(&m, unlent), "{unlent}");
}

/// Notes NP3, IR: a TruePBR `_n` a Default set borrows offers no BC5 in its own pickers, and its write guard refuses
/// it; lent to a PBR or Advanced Skin set (both rebuild Z) it offers BC5 and takes the write. The RED is the Advanced
/// Skin row.
#[test]
fn a_pbr_normal_lent_to_a_default_set_offers_no_bc5() {
    for (shader, offers) in [
        (Shader::Default, false),
        (Shader::AdvancedSkin, true),
        (Shader::Pbr, true),
    ] {
        let lent = || {
            let d = tempfile::tempdir().unwrap();
            let mut m = model(d.path(), None, false);
            lend_to(&mut m, shader, true);
            assert_eq!(borrowed(&m).as_deref(), Some(N), "{shader:?}");
            let j = m.item(N).unwrap().job.as_ref().unwrap();
            assert_eq!(j.profile.format, Format::Bc7, "{shader:?}");
            (d, m)
        };
        let (_d, m) = lent();
        assert_eq!(panel_offers_bc5(m), offers, "panel, {shader:?}");
        let (_d, m) = lent();
        assert_eq!(card_offers_bc5(m), offers, "card, {shader:?}");
        let (_d, mut m) = lent();
        m.set_format(N, Format::Bc5, ColorTag::Unorm);
        idle(&mut m);
        assert_eq!(file(&m, N, "format").is_some(), offers, "write, {shader:?}");
    }
}

/// Pin (Note NP3): retyping the lent normal out of the Normal slot moves the borrow to the
/// other normal, and the settled plan blocks BC5 on that one only. The move re-plans once through `finish_plan`'s
/// compare, which today `output_paths` triggers as well (a PBR lender names its outputs by slot), so a shared run
/// plans as often as its unshared twin. Not a RED: the old code passes, and it passes without the map in
/// `EngineInputs`.
#[test]
fn a_change_of_the_lent_file_settles_on_the_new_one() {
    let run = |share: bool, lent_edit: bool| {
        let d = tempfile::tempdir().unwrap();
        let mut m = two_normals(d.path(), Shader::Default, share);
        let lent = own_normal(&m);
        let edit = if lent_edit {
            lent.clone()
        } else {
            the_other(&lent).to_string()
        };
        let owners = borrowed_normal(&m);
        if share {
            assert_eq!(borrowed(&m).as_deref(), Some(lent.as_str()));
        }
        let g = m.generation();
        m.decide(&edit, Answer::Subtype(Subtype::Height));
        idle(&mut m);
        let delta = m.generation() - g;
        assert_eq!(
            m.item(&edit).unwrap().job.as_ref().unwrap().profile.subtype,
            Subtype::Height
        );
        if share {
            assert_eq!(borrowed_normal(&m), owners, "the owner map stays");
            let now = if lent_edit {
                the_other(&lent)
            } else {
                lent.as_str()
            };
            assert_eq!(borrowed(&m).as_deref(), Some(now), "the borrowed item");
        }
        (d, m, lent, delta)
    };
    let (_, _, _, unshared_unlent) = run(false, false);
    let (_, _, _, shared_unlent) = run(true, false);
    let (_, _, _, unshared_lent) = run(false, true);
    let (_d, m, lent, shared_lent) = run(true, true);
    let deltas = format!(
        "unshared unlent {unshared_unlent}, shared unlent {shared_unlent}, unshared lent {unshared_lent}, shared lent \
         {shared_lent}"
    );
    assert_eq!(shared_unlent, unshared_unlent, "{deltas}");
    assert_eq!(shared_lent, unshared_lent, "{deltas}");
    let now = the_other(&lent);
    assert!(has_bc5_code(&m, now), "{now}");
    assert!(!has_bc5_code(&m, &lent), "{lent}");
    assert!(m.inputs_settled());
}
