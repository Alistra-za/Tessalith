//! Notes IP3, IR: a texture's own Format pickers and write guard leave BC5 out of a `pbr_normal` whose set's shader
//! does not rebuild Z (neither PBR nor Advanced Skin) or whose normal base level is Keep; a bulk edit and Copy settings
//! follow validation (LA1) and report what landed.
use crate::support;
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
use support::idle_long;
use support::*;

pub(crate) const N: &str = "landscape/rock01_normal.png";
const LEAF: &str = "landscape/leaf.png";
const SECOND: &str = "landscape/rock01b_normal.png";
const LENDER: &str = "landscape/rock01";
const BORROWER: &str = "landscape/leaf";

fn file(m: &AppModel, k: &str, f: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(k, f)
}

/// `pbr_opened` with the normal's set read as `shader` (None: the fixture's own pick) and its base level `base`.
pub(crate) fn model(dir: &Path, shader: Option<Shader>, keep: bool) -> AppModel {
    let mut m = pbr_opened(dir);
    if let Some(s) = shader {
        m.set_shader("landscape/rock01", Some(s.into()));
        idle_long(&mut m);
    }
    if keep {
        m.set_field(N, "mips.normal_base", json!("keep"));
        idle_long(&mut m);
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
            idle_long(&mut m);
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
        idle_long(&mut m);
    }
    m.set_shader(LENDER, Some(shader.into()));
    idle_long(&mut m);
    m.decide(N, Answer::Subtype(Subtype::Normal));
    idle_long(&mut m);
    let j = m.item(N).unwrap().job.as_ref().unwrap();
    assert_eq!(j.profile.subtype, Subtype::Normal, "{shader:?}");
    m
}

/// `plain_normal` under Advanced Skin, opaque, with `fields` written to `N`.
fn with_fields(dir: &Path, fields: &[(&str, &str)]) -> AppModel {
    let mut m = plain_normal(dir, Shader::AdvancedSkin, false);
    for (f, v) in fields {
        m.set_field(N, f, json!(v));
        idle_long(&mut m);
    }
    m
}

/// `plain_normal` saved, its `sdc.toml` passed through `edit` and the folder opened again.
fn reopened(dir: &Path, edit: impl Fn(String) -> String) -> AppModel {
    let mut m = plain_normal(dir, Shader::AdvancedSkin, false);
    m.save().unwrap();
    let toml = dir.join("textures/sdc.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, edit(text)).unwrap();
    m.reload_documents();
    idle_long(&mut m);
    let j = m.item(N).unwrap().job.as_ref().unwrap();
    assert_eq!(j.profile.subtype, Subtype::Normal);
    assert_eq!(j.shader.as_ref().unwrap().shader, Shader::AdvancedSkin);
    m
}

/// `with_fields` under alpha `policy`, its alpha filled by a specular helper.
fn filled(dir: &Path, policy: &str) -> AppModel {
    use engine::helper::{AlphaTarget, FillTarget};
    const SPEC: &str = "landscape/rock01_specular.png";
    let mut m = with_fields(dir, &[("alpha.policy", policy)]);
    image::GrayImage::from_fn(64, 64, |x, _| image::Luma([(x * 4) as u8]))
        .save(dir.join("textures").join(SPEC))
        .unwrap();
    m.replan();
    idle_long(&mut m);
    m.set_helper_fills(SPEC, Some(vec![FillTarget::Alpha(AlphaTarget::N)]));
    idle_long(&mut m);
    let j = m.item(N).unwrap().job.as_ref().unwrap();
    assert!(j.fill.is_some(), "premise: the helper fills it");
    assert_eq!(j.profile.subtype, Subtype::Normal);
    m
}

/// Both types' own Normal base, from the project's sub-type tables.
fn with_bases(dir: &Path, normal: &str, pbr_normal: &str) -> AppModel {
    reopened(dir, |t| {
        format!(
            "{t}\n[subtypes.normal.mips]\nnormal_base = \"{normal}\"\n\
             [subtypes.pbr_normal.mips]\nnormal_base = \"{pbr_normal}\"\n"
        )
    })
}

const TWIN: &str = "landscape/rock01_normal.tga";

/// `N`'s table written without the extension, so it is also the table of `TWIN`, a normal with a varying alpha that an
/// alias puts in another set.
fn shared_stem(dir: &Path) -> AppModel {
    let m = reopened(dir, |t| {
        // Not before: without the alias the two files are one output.
        let twin = dir.join("textures").join(TWIN);
        std::fs::create_dir_all(twin.parent().unwrap()).unwrap();
        image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgba([128u8, 128, 255, (x * 4) as u8]))
            .save(&twin)
            .unwrap();
        let key = format!("[files.\"{N}\"]");
        assert!(t.contains(&key), "{t}");
        let stem = N.strip_suffix(".png").unwrap();
        format!(
            "{}\n[inputs.\"{TWIN}\"]\nas = \"pbr/copper_n.tga\"\n",
            t.replace(&key, &format!("[files.\"{stem}\"]"))
        )
    });
    let j = m.item(TWIN).unwrap().job.as_ref().unwrap();
    assert_eq!(j.profile.subtype, Subtype::Normal);
    m
}

/// Note NZ1: a pick on one normal leaves the other normal of a shared table alone: its type and its alpha.
#[test]
fn a_two_channel_pick_never_retypes_the_other_normal_of_a_shared_table() {
    let d = tempfile::tempdir().unwrap();
    let mut m = shared_stem(d.path());
    let twin = |m: &AppModel| m.item(TWIN).unwrap().job.as_ref().unwrap().profile.clone();
    let before = twin(&m);
    assert_ne!(before.alpha.policy, AlphaPolicy::Remove);
    let text = m.project.as_ref().unwrap().text();
    m.set_format(N, Format::Rg8, ColorTag::Unorm);
    idle_long(&mut m);
    assert_eq!(twin(&m), before);
    assert_eq!(m.project.as_ref().unwrap().text(), text);
}

/// Note PA4: a size pick on one normal of a shared table writes a table of its own, and the reset clears that one alone.
#[test]
fn a_size_pick_leaves_the_other_normal_of_a_shared_table_alone() {
    use engine::config::ResizeMode;
    let d = tempfile::tempdir().unwrap();
    let mut m = shared_stem(d.path());
    let stem = N.strip_suffix(".png").unwrap();
    let p = m.project.as_mut().unwrap();
    p.set_exact_file_value(stem, "resize", &json!("half"));
    m.replan();
    idle_long(&mut m);
    let mode = |m: &AppModel, k: &str| m.item(k).unwrap().job.as_ref().unwrap().profile.resize;
    let modes = |m: &AppModel| (mode(m, N), mode(m, TWIN));
    assert_eq!(modes(&m), (ResizeMode::Half, ResizeMode::Half), "premise");
    assert!(!m.row_owns(N).resize && !m.row_owns(TWIN).resize);
    let shared = m.project.as_ref().unwrap().text();
    m.clear_own_size(N);
    assert_eq!(m.project.as_ref().unwrap().text(), shared);
    m.set_own_size(N, ResizeMode::Quarter);
    idle_long(&mut m);
    assert_eq!(modes(&m), (ResizeMode::Quarter, ResizeMode::Half));
    assert!(m.row_owns(N).resize && !m.row_owns(TWIN).resize);
    m.clear_own_size(N);
    idle_long(&mut m);
    assert_eq!(modes(&m), (ResizeMode::Half, ResizeMode::Half));
    assert_eq!(m.project.as_ref().unwrap().text(), shared);
}

/// Note NZ1: while a plan is out the set may no longer rebuild Z, so the pick that would retype the normal is off with
/// the reason and the write guard refuses it.
#[test]
fn a_two_channel_pick_waits_for_the_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = plain_normal(d.path(), Shader::AdvancedSkin, false);
    let set = m
        .sets
        .iter()
        .find(|s| s.key.ends_with(LENDER))
        .unwrap()
        .key
        .clone();
    m.select_set(&set);
    m.hold_plan_results = true;
    m.set_shader(LENDER, Some(Shader::Default.into()));
    assert!(m.plan_wait());
    let text = m.project.as_ref().unwrap().text();
    m.set_format(N, Format::Bc5, ColorTag::Unorm);
    m.set_field(N, "format", json!("rg8"));
    assert_eq!(m.project.as_ref().unwrap().text(), text, "refused");

    let mut h = crate::bc6h_colour_gui::harness(m);
    let combo = h
        .query_all_by_role(Role::ComboBox)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.ends_with(" format") && l.contains("ormal"))
        })
        .expect("the Normal slot's format");
    // Note FS1: the whole list waits, so the pick is out of reach.
    assert!(combo.accesskit_node().is_disabled());
    combo.click();
    combo.hover();
    for _ in 0..4 {
        h.step();
    }
    assert!(h.query_by_label("Wait for the plan to finish").is_some());
    assert!(h.query_by_label(&bc5_label()).is_none());

    let m = h.state_mut();
    m.hold_plan_results = false;
    idle_long(m);
    assert_eq!(file(m, N, "format"), None);
    assert_eq!(file(m, N, "subtype"), Some(json!("normal")));
}

/// Note NZ1: a plan that failed for good leaves the jobs of the plan before it, so the retype stays off after the error
/// is dismissed, until a plan lands.
#[test]
fn a_two_channel_pick_waits_after_a_failed_plan() {
    use sdc_gui::model::format_rule::Retype;
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    let d = tempfile::tempdir().unwrap();
    let mut m = plain_normal(d.path(), Shader::AdvancedSkin, false);
    assert_eq!(m.retype_for(N), Retype::Yes);
    m.hold_plan_results = true;
    m.set_shader(LENDER, Some(Shader::Default.into()));
    m.handle_held(WorkerMsg::Planned {
        generation: m.generation(),
        result: Err(PlanFailure {
            message: "the plan failed".into(),
            exit_code: 3,
        }),
    });
    assert!(!m.plan_wait() && !m.full_plan_pending(), "premise: no plan");
    assert!(m.dialog.is_some());
    let text = m.project.as_ref().unwrap().text();
    for dismissed in [false, true] {
        if dismissed {
            m.dialog = None;
        }
        m.set_format(N, Format::Bc5, ColorTag::Unorm);
        m.set_field(N, "format", json!("rg8"));
        assert_eq!(
            m.project.as_ref().unwrap().text(),
            text,
            "dismissed {dismissed}"
        );
    }
    let set = m
        .sets
        .iter()
        .find(|s| s.key.ends_with(LENDER))
        .unwrap()
        .key
        .clone();
    m.select_set(&set);
    let mut h = crate::bc6h_colour_gui::harness(m);
    h.query_all_by_role(Role::ComboBox)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.ends_with(" format") && l.contains("ormal"))
        })
        .expect("the Normal slot's format")
        .click();
    h.step();
    h.step();
    let label = bc5_label();
    let option = h.get_by_label(&label);
    assert!(option.accesskit_node().is_disabled());
    option.hover();
    for _ in 0..4 {
        h.step();
    }
    assert!(h.query_by_label("The plan must run again first.").is_some());
}

/// A document that already says `pbr_normal` over a landed plain `normal`: the base that type would have is not judged
/// yet, so one texture takes no two-channel format until the plan lands. Other formats are written as before. A landed
/// `hair_normal_flow` is a normal too (Note PQ5).
#[test]
fn a_two_channel_write_waits_for_the_plan_of_a_new_type() {
    for landed in [Subtype::Normal, Subtype::HairNormalFlow] {
        let d = tempfile::tempdir().unwrap();
        let mut m = with_fields(d.path(), &[("mips.normal_base", "keep")]);
        if landed != Subtype::Normal {
            m.set_field(N, "subtype", json!(landed));
            idle_long(&mut m);
        }
        let st = m.item(N).unwrap().job.as_ref().unwrap().profile.subtype;
        assert_eq!(st, landed, "premise");
        m.hold_plan_results = true;
        m.set_field(N, "subtype", json!("pbr_normal"));
        assert!(m.plan_wait());
        m.set_format(N, Format::Rg8, ColorTag::Unorm);
        m.set_field(N, "format", json!("bc5"));
        assert_eq!(file(&m, N, "format"), None, "{landed:?}");
        m.set_format(N, Format::Bc7, ColorTag::Unorm);
        assert_eq!(file(&m, N, "format"), Some(json!("bc7")), "{landed:?}");
    }
}

/// Note NZ2: an alpha that a swizzle fills from red is written, so the uncompressed pick is the format that keeps it.
#[test]
fn a_swizzled_alpha_is_offered_the_format_that_stores_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_fields(
        d.path(),
        &[("alpha.policy", "data"), ("channels.swizzle", "rgbr")],
    );
    image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgb([(96 + x) as u8, 128, 240]))
        .save(d.path().join("textures").join(N))
        .unwrap();
    m.replan();
    idle_long(&mut m);
    let i = m.item(N).unwrap();
    let job = i.job.as_ref().unwrap();
    let offered: Vec<Format> = sdc_gui::model::fields::texture_encodings(
        m.target,
        job,
        i.analysis.as_deref(),
        i.source.as_ref(),
        false,
    )
    .into_iter()
    .map(|((f, _), _)| f)
    .filter(|f| matches!(f, Format::Rgba8 | Format::Rgb8))
    .collect();
    assert_eq!(offered, [Format::Rgba8]);
    let output = job.output.clone();
    m.set_format(N, Format::Rgba8, ColorTag::Unorm);
    idle_long(&mut m);
    m.export_clicked();
    if m.review.is_some() {
        m.export_from_review();
    }
    idle_long(&mut m);
    let bytes = std::fs::read(&output).expect("the normal was written");
    let dds = engine::dds::read_dds(&bytes).unwrap();
    let top = &dds.data[dds.levels[0].2.clone()];
    let alpha: std::collections::BTreeSet<u8> = top.iter().skip(3).step_by(4).copied().collect();
    assert!(alpha.len() > 8, "the alpha came from red: {alpha:?}");
}

/// Note NZ1 (owner: "bc5 is unselectable on the shared advanced skin normal set"): a plain `normal` is offered BC5 and
/// RG8 where a `pbr_normal` may take them and no alpha is lost: not under a shader that reads Z directly, not while a
/// varying alpha is kept, and not when a Default set borrows it.
#[test]
fn a_plain_normal_of_a_set_that_rebuilds_z_is_offered_the_two_channel_formats() {
    type Case = (&'static str, fn(&Path) -> AppModel, bool);
    let cases: [Case; 15] = [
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
                idle_long(&mut m);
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
        // The second normal would take the type from the table the two share.
        ("shared table", |d| shared_stem(d), false),
        // The alpha lane reads red, so the written alpha is not the source's.
        (
            "alpha from red",
            |d| with_fields(d, &[("alpha.policy", "data"), ("channels.swizzle", "rgbr")]),
            false,
        ),
        (
            "alpha from red, removed",
            |d| {
                with_fields(
                    d,
                    &[("alpha.policy", "remove"), ("channels.swizzle", "rgbr")],
                )
            },
            true,
        ),
        (
            "alpha set to one",
            |d| with_fields(d, &[("alpha.policy", "data"), ("channels.swizzle", "bgr1")]),
            true,
        ),
        // The base that counts is the one the texture would have as a `pbr_normal`.
        (
            "pbr_normal keeps",
            |d| with_bases(d, "renormalize", "keep"),
            false,
        ),
        (
            "only normal keeps",
            |d| with_bases(d, "keep", "renormalize"),
            true,
        ),
        // A specular helper fills the alpha, which Remove drops again.
        ("helper fill, removed", |d| filled(d, "remove"), true),
        ("helper fill, kept", |d| filled(d, "data"), false),
        (
            "helper fill, removed, lent to a Default set",
            |d| {
                let mut m = filled(d, "remove");
                lend_to(&mut m, Shader::Default, true);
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
        for (bare, format) in [(false, Format::Bc5), (true, Format::Rg8)] {
            let d = tempfile::tempdir().unwrap();
            let mut m = make(d.path());
            if bare {
                m.set_field(N, "format", json!(format));
            } else {
                m.set_format(N, format, ColorTag::Unorm);
            }
            idle_long(&mut m);
            let want = if offers {
                (Some(json!(format)), Some(json!("pbr_normal")))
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
    idle_long(&mut m);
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
    idle_long(&mut m);
    assert_eq!(text(&m), before);

    m.apply_bulk_edit(
        &[N.to_string()],
        "format",
        BulkOp::Set(json!(["bc5", "unorm"])),
    );
    idle_long(&mut m);
    assert_eq!(text(&m), before, "a bulk write retypes nothing");
}

/// Two `pbr_normal`s, `N` on Keep and `LEAF` on Renormalize: a bulk BC5 writes both (LA1 shows its CFG-INVALID on
/// the Keep one) and the report counts both. The RED is the report and the Keep texture's format.
#[test]
fn a_bulk_bc5_writes_a_keep_normal_too_and_reports_what_landed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), None, true);
    m.decide(LEAF, Answer::Subtype(Subtype::PbrNormal));
    idle_long(&mut m);
    m.apply_bulk_edit(
        &[N.to_string(), LEAF.to_string()],
        "format",
        BulkOp::Set(json!(["bc5", "unorm"])),
    );
    idle_long(&mut m);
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
    idle_long(&mut m);
    m.set_field(LEAF, "mips.normal_base", json!("keep"));
    idle_long(&mut m);
    m.set_format(N, Format::Bc5, ColorTag::Unorm);
    m.set_field(N, "mips.normal_base", json!("renormalize"));
    idle_long(&mut m);
    m.apply_copy_settings(
        N,
        &[LEAF.to_string()],
        &["format".to_string(), "mips.normal_base".to_string()],
    );
    idle_long(&mut m);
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
    idle_long(&mut m);
    m.decide(LEAF, Answer::Subtype(Subtype::Normal));
    m.apply_bulk_edit(
        &[N.to_string(), LEAF.to_string()],
        "format",
        BulkOp::Set(json!(["bc5", "unorm"])),
    );
    idle_long(&mut m);
    assert_eq!(file(&m, N, "format"), Some(json!("bc5")));
    assert_eq!(file(&m, LEAF, "format"), None);
    let report = m.bulk.report.clone().unwrap_or_default();
    assert!(report.contains("written to 1 of 2"), "{report}");
}

/// The leaf set, decided as a diffuse and picked `shader`; with `share` its Normal slot borrows rock01's.
pub(crate) fn lend_to(m: &mut AppModel, shader: Shader, share: bool) {
    m.decide(LEAF, Answer::Subtype(Subtype::Diffuse));
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Cutout));
    idle_long(m);
    m.set_shader(BORROWER, Some(shader.into()));
    idle_long(m);
    if share {
        m.edit_docs("Borrow the normal", None, true, |_, s| {
            s.set_borrow(BORROWER, 2, Some(LENDER))
        });
        idle_long(m);
    }
    let pick = m.item(LEAF).unwrap().job.as_ref().unwrap().shader.as_ref();
    assert_eq!(
        pick.and_then(|p| p.shader.builtin()),
        Some(shader),
        "the borrower's pick"
    );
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
    idle_long(&mut m);
    m.decide(SECOND, Answer::Subtype(Subtype::PbrNormal));
    m.decide(SECOND, Answer::Green(GreenConvention::Directx));
    idle_long(&mut m);
    for k in [N, SECOND] {
        m.set_format(k, Format::Bc5, ColorTag::Unorm);
        idle_long(&mut m);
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
            // BC7 is chosen: a current BC5 stays listed, and BC5 is the default where Z is rebuilt (Note SG).
            m.set_format(N, Format::Bc7, ColorTag::Unorm);
            idle_long(&mut m);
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
        idle_long(&mut m);
        let wrote_bc5 = file(&m, N, "format") == Some(json!("bc5"));
        assert_eq!(wrote_bc5, offers, "write, {shader:?}");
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
        idle_long(&mut m);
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

/// Note SG: the Presets editor shows the BC5 a PBR normal gets when no layer chose a format, so a BC7 pick there is a
/// change: it is stored, survives a save and a reopen, and the plan uses it; ↺ shows BC5 again.
#[test]
fn the_presets_editor_shows_bc5_for_a_pbr_normal_and_stores_a_picked_bc7() {
    let d = tempfile::tempdir().unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::write(
        presets.join("mine.toml"),
        "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\ntarget = \"cs\"\n",
    )
    .unwrap();
    let header = |f: Format| format!("PBR normal — {}", format_label(f, ColorTag::Unorm));
    let editor = || {
        let mut m = AppModel::placeholder(Default::default());
        m.user_presets = Some(presets.clone());
        m.open_presets();
        m.presets_model().select("mine");
        let mut h = crate::bc6h_colour_gui::harness(m);
        h.run();
        h
    };
    let stored = |h: &mut egui_kittest::Harness<'static, AppModel>| {
        let pm = h.state_mut().presets_model();
        pm.field(Subtype::PbrNormal, "format")
    };
    let mut h = editor();
    h.get_by_label(&header(Format::Bc5)).click();
    h.run();
    let format = h.get_by_role_and_label(Role::ComboBox, "Format");
    format.hover();
    h.run();
    assert!(
        h.query_all_by_label_contains("blue channel").count() > 0,
        "hover"
    );
    h.get_by_role_and_label(Role::ComboBox, "Format").click();
    h.run();
    h.get_by_label(&format_option("BC7", Format::Bc7)).click();
    h.run();
    assert_eq!(stored(&mut h), Some(json!("bc7")));
    h.get_by_label(&header(Format::Bc7));
    h.state_mut().presets_model().save().unwrap();
    let mut h = editor();
    h.get_by_label(&header(Format::Bc7)).click();
    h.run();
    assert_eq!(stored(&mut h), Some(json!("bc7")));

    let mut m = pbr_opened_plain(&d.path().join("project"));
    m.user_presets = Some(presets.clone());
    m.set_preset(Some("mine".into()));
    idle_long(&mut m);
    assert_eq!(format_of(&m, N), Format::Bc7, "a user preset");

    h.get_by_label("Reset Format, PBR normal").click();
    h.run();
    h.get_by_label(&header(Format::Bc5));
}

fn format_of(m: &AppModel, k: &str) -> Format {
    m.item(k).unwrap().job.as_ref().unwrap().profile.format
}

/// Note SG: a picked BC7 is written wherever it is picked, though it is what the built-in base holds, and no cleanup of
/// a later plan drops it; the reset, and "Use the default", bring BC5 back.
#[test]
fn a_picked_bc7_is_stored_and_kept_wherever_it_is_picked() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_normals(d.path(), Shader::Pbr, false);
    // BC5 by default wherever the fixture's files lie.
    m.set_shader(LENDER, Some(Shader::AdvancedSkin.into()));
    idle_long(&mut m);
    let reopen = |m: &mut AppModel| {
        m.save().unwrap();
        m.reload_documents();
        idle_long(m);
    };
    let check = |m: &AppModel, k: &str, what: &str| {
        assert_eq!(file(m, k, "format"), Some(json!("bc7")), "{what}");
        assert_eq!(format_of(m, k), Format::Bc7, "{what}");
    };
    let back = |m: &mut AppModel, k: &str, what: &str| {
        idle_long(m);
        assert_eq!(file(m, k, "format"), None, "{what}");
        assert_eq!(format_of(m, k), Format::Bc5, "{what}");
    };

    m.set_format(N, Format::Bc7, ColorTag::Unorm);
    idle_long(&mut m);
    reopen(&mut m);
    check(&m, N, "the texture's own Format");
    m.apply_copy_settings(N, &[SECOND.to_string()], &["format".to_string()]);
    idle_long(&mut m);
    reopen(&mut m);
    check(&m, SECOND, "Copy settings");
    m.clear_field(N, "format");
    back(&mut m, N, "reset");
    m.use_default(&["files".into(), SECOND.into(), "format".into()]);
    back(&mut m, SECOND, "Use the default");

    m.apply_bulk_edit(
        &[N.to_string(), SECOND.to_string()],
        "format",
        BulkOp::Set(json!("bc7")),
    );
    idle_long(&mut m);
    reopen(&mut m);
    check(&m, N, "bulk");
    check(&m, SECOND, "bulk");
    for k in [N, SECOND] {
        m.clear_field(k, "format");
        back(&mut m, k, "reset after bulk");
    }

    m.save().unwrap();
    let toml = d.path().join("textures/sdc.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(
        &toml,
        format!("{text}\n[subtypes.pbr_normal]\nformat = \"bc7\"\n"),
    )
    .unwrap();
    m.reload_documents();
    idle_long(&mut m);
    assert_eq!(format_of(&m, N), Format::Bc7, "the type in the project");
    reopen(&mut m);
    assert!(std::fs::read_to_string(&toml)
        .unwrap()
        .contains("[subtypes.pbr_normal]\nformat = \"bc7\""));
}

/// An Advanced Skin lender, whose normals are BC5 by default at any path.
fn skin_normals(dir: &Path) -> AppModel {
    let mut m = two_normals(dir, Shader::AdvancedSkin, false);
    m.set_shader(LENDER, Some(Shader::AdvancedSkin.into()));
    idle_long(&mut m);
    // `two_normals` chose BC5; the default is what is under test.
    for k in [N, SECOND] {
        m.clear_field(k, "format");
        idle_long(&mut m);
    }
    assert_eq!(format_of(&m, N), Format::Bc5);
    assert_eq!(file(&m, N, "format"), None);
    m
}

/// Note SG (review I1): clicking the BC5 a Format list already shows, automatic here, stores it, so a later reader that
/// takes blue as stored does not turn it back to BC7; undo and "Use the default" drop it.
#[test]
fn clicking_the_shown_format_stores_it() {
    let shown = |h: &mut egui_kittest::Harness<'static, AppModel>| {
        let short = format_option("BC5", Format::Bc5);
        let long = bc5_label();
        match h.query_by_label(&long) {
            Some(n) => n.click(),
            None => h.get_by_label(&short).click(),
        }
        h.run();
        idle_long(h.state_mut());
    };

    // The texture panel.
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_normals(d.path());
    m.select_item(N);
    let mut h = crate::bc6h_colour_gui::harness(m);
    crate::bc6h_colour_gui::open_format(&mut h);
    shown(&mut h);
    let m = h.state_mut();
    assert_eq!(file(m, N, "format"), Some(json!("bc5")), "panel");
    m.undo();
    idle_long(m);
    assert_eq!(file(m, N, "format"), None, "undone");
    m.redo();
    idle_long(m);
    m.set_shader(LENDER, Some(Shader::Default.into()));
    idle_long(m);
    m.save().unwrap();
    m.reload_documents();
    idle_long(m);
    assert_eq!(format_of(m, N), Format::Bc5, "kept after a later change");
    m.use_default(&["files".into(), N.into(), "format".into()]);
    idle_long(m);
    assert_eq!(file(m, N, "format"), None);
    assert_eq!(format_of(m, N), Format::Bc7);

    // The set card.
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_normals(d.path());
    let set = m
        .sets
        .iter()
        .find(|s| s.key.ends_with(LENDER))
        .unwrap()
        .key
        .clone();
    m.select_set(&set);
    let mut h = crate::bc6h_colour_gui::harness(m);
    h.query_all_by_role(Role::ComboBox)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.ends_with(" format") && l.contains("ormal"))
        })
        .expect("the card's Format combo")
        .click();
    h.run();
    shown(&mut h);
    assert_eq!(file(h.state(), N, "format"), Some(json!("bc5")), "card");

    // Bulk.
    let d = tempfile::tempdir().unwrap();
    let mut m = skin_normals(d.path());
    m.click_item(N, false, false);
    m.click_item(SECOND, true, false);
    let mut h = crate::bc6h_colour_gui::harness(m);
    crate::bc6h_colour_gui::open_format(&mut h);
    // A bulk option also says how many textures it reaches.
    h.get_all_by_label_contains("of 2)")
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("BC5"))
        })
        .expect("the bulk BC5 entry")
        .click();
    h.run();
    idle_long(h.state_mut());
    for k in [N, SECOND] {
        assert_eq!(file(h.state(), k, "format"), Some(json!("bc5")), "bulk {k}");
    }

    // The Presets editor, over an inherited value.
    let d = tempfile::tempdir().unwrap();
    let mut h = preset_editor(d.path());
    h.get_by_role_and_label(Role::ComboBox, "Format").click();
    h.run();
    h.get_by_label(&format_option("BC5", Format::Bc5)).click();
    h.run();
    let pm = h.state_mut().presets_model();
    assert_eq!(pm.field(Subtype::PbrNormal, "format"), Some(json!("bc5")));
}

/// The Presets editor on a copy of `cs-quality`, with the PBR normal type open.
fn preset_editor(dir: &Path) -> egui_kittest::Harness<'static, AppModel> {
    std::fs::write(
        dir.join("mine.toml"),
        "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\ntarget = \"cs\"\n",
    )
    .unwrap();
    let mut m = AppModel::placeholder(Default::default());
    m.user_presets = Some(dir.to_owned());
    m.open_presets();
    m.presets_model().select("mine");
    let mut h = crate::bc6h_colour_gui::harness(m);
    h.run();
    let header = format!(
        "PBR normal — {}",
        format_label(Format::Bc5, ColorTag::Unorm)
    );
    h.get_by_label(&header).click();
    h.run();
    h
}

/// Note SG (review I2): under the BC5 the Presets editor shows, its Effort row is BC5's: it writes the BC4/BC5 search
/// radius, and its reset removes it.
#[test]
fn the_presets_editor_effort_row_follows_the_shown_bc5() {
    let d = tempfile::tempdir().unwrap();
    let mut h = preset_editor(d.path());
    let stored = |h: &mut egui_kittest::Harness<'static, AppModel>, f: &str| {
        h.state_mut().presets_model().field(Subtype::PbrNormal, f)
    };
    h.get_by_role_and_label(Role::ComboBox, "Effort").click();
    h.run();
    h.get_by_label("Max").click();
    h.run();
    assert_eq!(
        stored(&mut h, "encoder.bc45_search_radius"),
        Some(json!("max"))
    );
    assert_eq!(stored(&mut h, "encoder.effort"), None);
    h.get_by_label("Reset Effort, PBR normal").click();
    h.run();
    assert_eq!(stored(&mut h, "encoder.bc45_search_radius"), None);
}

/// Note SG (review N1): the BC5 shown has no alpha, but the preset's base does, so the Alpha rows stay, and a policy
/// set there reaches the plan.
#[test]
fn the_presets_editor_keeps_the_alpha_rows_under_the_shown_bc5() {
    let d = tempfile::tempdir().unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    let mut h = preset_editor(&presets);
    let stored = |h: &mut egui_kittest::Harness<'static, AppModel>| {
        h.state_mut()
            .presets_model()
            .field(Subtype::PbrNormal, "alpha.policy")
    };
    let pick_data = |h: &mut egui_kittest::Harness<'static, AppModel>| {
        h.get_by_role_and_label(Role::ComboBox, "Policy").click();
        h.run();
        // The entry is the button; "Data" also labels text in the editor.
        h.get_by_role_and_label(Role::Button, "Data").click();
        h.run();
    };
    pick_data(&mut h);
    assert_eq!(stored(&mut h), Some(json!("data")));
    h.get_by_label("Reset Policy, PBR normal").click();
    h.run();
    assert_eq!(stored(&mut h), None);
    pick_data(&mut h);
    h.state_mut().presets_model().save().unwrap();

    let mut m = pbr_opened_plain(&d.path().join("project"));
    m.user_presets = Some(presets);
    m.set_preset(Some("mine".into()));
    idle_long(&mut m);
    let j = m.item(N).unwrap().job.as_ref().unwrap();
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Data);
}
