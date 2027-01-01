//! v2 artist checks, Task 2 (DECISIONS Note CL): the GUI turns the engine's check stats into `CHK-*` warnings,
//! lists the Warning-level ones as `Level::Check` Problems rows that never change "ready", and shows them on the set
//! card's "ⓘ n" badge.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use engine::analyse::Analysis;
use engine::api::*;
use engine::checks::Curl;
use engine::codes::{Code, Severity, Warning};
use engine::config::{Subtype, Target};
use engine::events::*;
use engine::policy::ResolvedJob;
use engine::session::AnalysisCache;
use engine::shader::Shader;
use image::{ImageBuffer, Rgb, Rgba};
use sdc_gui::model::bottom::{self, At, Level, ProblemsFilter};
use sdc_gui::model::checks::*;
use sdc_gui::model::sets::{SlotFill, SlotKind};
use sdc_gui::model::AppModel;
use sdc_gui::pgp::settings::Settings;
use sdc_gui::settings::{ChecksSettings, GuiSettings};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

// ---- pure checks ------------------------------------------------------------------------------------------------

/// Plan `img` alone as `name` (cs, check stats on) and return its job and analysis.
fn planned(dir: &Path, name: &str, save: impl FnOnce(&Path)) -> (ResolvedJob, Analysis) {
    let input = dir.join("in");
    std::fs::create_dir_all(&input).unwrap();
    save(&input.join(name));
    let mut c = AnalysisCache::default();
    c.checks = true;
    let p = Engine::new()
        .unwrap()
        .plan_cached(
            BatchRequest::new(vec![input], dir.join("out"), Target::Cs),
            &Reporter::new(Arc::new(NullSink), "t"),
            &CancelToken::default(),
            &c,
        )
        .unwrap();
    let job = p
        .jobs
        .iter()
        .find(|j| j.input.file_name().is_some_and(|f| f == name))
        .unwrap_or_else(|| panic!("no job for {name}"))
        .clone();
    let a = c.analysis(&job).expect("an analysis");
    assert!(a.checks.is_some(), "check stats");
    (job, a)
}

/// A `w`×`h` RGB image from a per-texel colour.
fn rgb(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> impl FnOnce(&Path) {
    move |p| {
        ImageBuffer::from_fn(w, h, |x, y| Rgb(f(x, y)))
            .save(p)
            .unwrap()
    }
}

fn rgba(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> impl FnOnce(&Path) {
    move |p| {
        ImageBuffer::from_fn(w, h, |x, y| Rgba(f(x, y)))
            .save(p)
            .unwrap()
    }
}

fn as_subtype(mut j: ResolvedJob, st: Subtype) -> ResolvedJob {
    j.profile.subtype = st;
    j.profile.category = st.category();
    j
}

fn with(code: Code, ws: &[Warning]) -> Vec<&Warning> {
    ws.iter().filter(|w| w.code == code).collect()
}

fn all_on() -> ChecksSettings {
    ChecksSettings::default()
}

#[test]
fn a_two_channel_normal_raises_no_z_sign() {
    let d = tempfile::tempdir().unwrap();
    let (j, mut a) = planned(d.path(), "wall_n.png", rgb(8, 8, |_, _| [128, 128, 0]));
    let j = as_subtype(j, Subtype::Normal);
    a.channels[2].mean = 0.0;
    let z = |a: &Analysis| {
        with(
            Code::ChkZSign,
            &texture_checks(&j, a, HeightNeutral::Half, &all_on()),
        )
        .len()
    };
    a.checks.as_mut().unwrap().two_channel = true;
    assert_eq!(z(&a), 0);
    a.checks.as_mut().unwrap().two_channel = false;
    assert_eq!(z(&a), 1);
    // An MSN is object space: no Z sign.
    let msn = as_subtype(j.clone(), Subtype::Msn);
    assert!(with(
        Code::ChkZSign,
        &texture_checks(&msn, &a, HeightNeutral::Half, &all_on())
    )
    .is_empty());
}

#[test]
fn green_guess_is_info_and_only_when_the_file_does_not_flip() {
    let d = tempfile::tempdir().unwrap();
    let (j, mut a) = planned(d.path(), "wall_n.png", rgb(8, 8, |_, _| [128, 128, 255]));
    let j = as_subtype(j, Subtype::PbrNormal);
    let guess = |j: &ResolvedJob, a: &Analysis| {
        texture_checks(j, a, HeightNeutral::Half, &all_on())
            .into_iter()
            .filter(|w| w.code == Code::ChkGreenGuess)
            .collect::<Vec<_>>()
    };
    a.checks.as_mut().unwrap().curl = Some(Curl {
        as_stored: 1.0,
        flipped: 0.1,
    });
    let g = guess(&j, &a);
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].severity, Severity::Info);
    let mut flips = j.clone();
    flips.profile.channels.flip_green = true;
    assert!(guess(&flips, &a).is_empty());
    a.checks.as_mut().unwrap().curl = Some(Curl {
        as_stored: 5e-5,
        flipped: 0.0,
    });
    assert!(guess(&j, &a).is_empty());
}

/// Note PQ5: hair's blue is flow X and its RG may hold any slopes, so the stats that raise both green checks on a
/// plain normal raise neither on a hand-picked `hair_normal_flow`.
#[test]
fn neither_green_check_reads_a_hand_picked_hair_map() {
    let d = tempfile::tempdir().unwrap();
    let (j, mut a) = planned(d.path(), "wall_n.png", rgb(8, 8, |_, _| [128, 128, 0]));
    a.checks.as_mut().unwrap().curl = Some(Curl {
        as_stored: 1.0,
        flipped: 0.1,
    });
    let codes = |st: Subtype| -> Vec<Code> {
        let j = as_subtype(j.clone(), st);
        let ws = texture_checks(&j, &a, HeightNeutral::Half, &all_on());
        ws.iter().map(|w| w.code).collect()
    };
    assert_eq!(
        (codes(Subtype::Normal), codes(Subtype::HairNormalFlow)),
        (vec![Code::ChkZSign, Code::ChkGreenGuess], vec![])
    );
}

fn parallax(ws: &[Warning]) -> Vec<String> {
    ws.iter()
        .filter(|w| w.code == Code::ChkParallax)
        .map(|w| w.message.clone())
        .collect()
}

#[test]
fn parallax_judges_against_0_5_except_pbr_inner_layer_and_skips_vanilla_multilayer() {
    // White-heavy: R 180..=250 down the rows.
    let d = tempfile::tempdir().unwrap();
    let (j, a) = planned(
        d.path(),
        "wall_p.png",
        rgb(64, 64, |_, y| {
            let v = 180 + y as u8 + (y / 9) as u8;
            [v, v, v]
        }),
    );
    let j = as_subtype(j, Subtype::Height);
    let at = |n| parallax(&texture_checks(&j, &a, n, &all_on()));
    let half = at(HeightNeutral::Half);
    assert!(half.iter().any(|m| m.contains("mostly white")), "{half:?}");
    assert!(
        at(HeightNeutral::White).is_empty(),
        "{:?}",
        at(HeightNeutral::White)
    );
    assert!(at(HeightNeutral::NotHeight).is_empty());

    // 25 % of the rows at code 0, the rest a mid ramp: clipped at the maximum recess for both neutrals.
    let d = tempfile::tempdir().unwrap();
    let (j, a) = planned(
        d.path(),
        "wall_p.png",
        rgb(64, 64, |_, y| {
            let v = if y < 16 { 0 } else { 60 + 2 * y as u8 };
            [v, v, v]
        }),
    );
    let j = as_subtype(j, Subtype::Height);
    for n in [HeightNeutral::Half, HeightNeutral::White] {
        let ms = parallax(&texture_checks(&j, &a, n, &all_on()));
        assert!(ms.iter().any(|m| m.contains("clipped")), "{n:?}: {ms:?}");
    }

    // An R8-style _p decodes with A = 255: A is never read for a height.
    let d = tempfile::tempdir().unwrap();
    let (j, a) = planned(
        d.path(),
        "wall_p.png",
        rgba(64, 64, |_, y| {
            let v = 60 + 2 * y as u8;
            [v, v, v, 255]
        }),
    );
    let j = as_subtype(j, Subtype::Height);
    let ms = parallax(&texture_checks(&j, &a, HeightNeutral::Half, &all_on()));
    assert!(ms.iter().all(|m| !m.contains("clipped")), "{ms:?}");
}

#[test]
fn cpm_alpha_at_or_below_4_counts_as_parallax_off() {
    let cpm = |code: u8, parallax_on: Option<bool>| {
        let d = tempfile::tempdir().unwrap();
        let (j, a) = planned(
            d.path(),
            "wall_m.png",
            rgba(64, 64, move |_, y| {
                [128, 128, 128, if y < 10 { code } else { 128 }]
            }),
        );
        let mut j = as_subtype(j, Subtype::ComplexMaterial);
        j.profile.alpha.parallax = parallax_on;
        parallax(&texture_checks(&j, &a, HeightNeutral::Half, &all_on()))
    };
    let ms = cpm(3, Some(true));
    assert!(
        ms.iter()
            .any(|m| m.contains("4/255") && m.contains("251/255")),
        "{ms:?}"
    );
    let ms = cpm(5, Some(true));
    assert!(ms.iter().all(|m| !m.contains("4/255")), "{ms:?}");
    assert!(cpm(3, None).is_empty());
    // Review I3 (CL1): an _m with no alpha has nothing to judge in A, even with parallax on.
    let d = tempfile::tempdir().unwrap();
    let (j, a) = planned(d.path(), "wall_m.png", rgb(64, 64, |_, _| [128, 128, 128]));
    let mut j = as_subtype(j, Subtype::ComplexMaterial);
    j.profile.alpha.parallax = Some(true);
    assert!(parallax(&texture_checks(&j, &a, HeightNeutral::Half, &all_on())).is_empty());
}

#[test]
fn height_neutral_reads_shader_and_resolved_pgp_flags() {
    let s = |kv: &[(&str, bool)]| -> Settings {
        kv.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
    };
    let ml_coat = s(&[("multilayer", true), ("coat_parallax", true)]);
    assert_eq!(
        height_neutral(Some(Shader::Pbr), &ml_coat),
        HeightNeutral::White
    );
    assert_eq!(
        height_neutral(Some(Shader::Pbr), &s(&[("coat_parallax", true)])),
        HeightNeutral::Half
    );
    assert_eq!(
        height_neutral(Some(Shader::Pbr), &Settings::new()),
        HeightNeutral::Half
    );
    assert_eq!(
        height_neutral(Some(Shader::Multilayer), &Settings::new()),
        HeightNeutral::NotHeight
    );
    for sh in [Shader::Parallax, Shader::Landscape] {
        assert_eq!(height_neutral(Some(sh), &ml_coat), HeightNeutral::Half);
    }
    // X-S1: a _cnr turns multilayer on by itself.
    let mut slots = BTreeMap::new();
    slots.insert(
        SlotKind::Coat,
        SlotFill::Own {
            item: "wall_cnr.png".into(),
        },
    );
    let r = sdc_gui::model::auto_flags::resolved(true, &slots, &s(&[("coat_parallax", true)]));
    assert_eq!(height_neutral(Some(Shader::Pbr), &r), HeightNeutral::White);
}

#[test]
fn landscape_sets_whose_scale_differs_by_more_than_2x_are_flagged() {
    let v = |xs: &[(&str, f64)]| -> Vec<(String, f64)> {
        xs.iter().map(|(k, s)| (k.to_string(), *s)).collect()
    };
    assert_eq!(
        scale_outliers(&v(&[("a", 1.0), ("b", 1.0), ("c", 2.5)])),
        vec!["c".to_string()]
    );
    assert!(scale_outliers(&v(&[("a", 1.0), ("b", 2.0)])).is_empty());
    assert_eq!(
        scale_outliers(&v(&[("a", 1.0), ("b", 3.0)])),
        vec!["a".to_string(), "b".to_string()]
    );
    assert!(scale_outliers(&[]).is_empty());
    assert!(scale_outliers(&v(&[("a", 1.0)])).is_empty());
    assert!(scale_outliers(&v(&[("a", 0.0), ("b", 1.0)])).is_empty());
    assert!(scale_outliers(&v(&[("a", f64::NAN), ("b", 1.0), ("c", 9.0)])).len() == 2);
}

// ---- the model ----------------------------------------------------------------------------------------------------

/// A bumpy tangent-space normal stored with OpenGL green (Y up) while its name says DirectX.
fn gl_bumpy(path: &Path) {
    ImageBuffer::from_fn(64, 64, |x, y| {
        let (u, v) = (x as f32 / 64.0, y as f32 / 64.0);
        let h = |u: f32, v: f32| 0.05 * (u * 12.0).sin() * (v * 7.0).cos();
        let e = 1e-3;
        let (dx, dy) = (
            (h(u + e, v) - h(u - e, v)) / (2.0 * e),
            (h(u, v + e) - h(u, v - e)) / (2.0 * e),
        );
        let (nx, ny) = (-dx * 0.1, dy * 0.1);
        let nz = (1.0 - nx * nx - ny * ny).sqrt();
        let enc = |c: f32| ((c * 0.5 + 0.5) * 255.0).round() as u8;
        Rgb([enc(nx), enc(ny), enc(nz)])
    })
    .save(path)
    .unwrap();
}

/// A PBR set under `textures/test`: `wall.png`, a clean `wall_rmaos.png` and a `wall_n.png`, flat, or with `flipped`
/// a bumpy one stored with the other green. With `flat_p` it also has a flat `wall_p.png`, which raises one
/// CHK-PARALLAX row ("uses only 0/255 of its range"). Opened as the app opens a folder, shader Pbr, target cs.
pub(crate) fn pbr_wall(dir: &Path, flat_p: bool, flipped: bool) -> AppModel {
    pbr_sets(dir, &[("wall", flat_p)], flipped)
}

/// `pbr_wall` with one PBR set per `(stem, flat_p)`.
fn pbr_sets(dir: &Path, sets: &[(&str, bool)], flipped: bool) -> AppModel {
    let r = dir.join("textures/test");
    std::fs::create_dir_all(&r).unwrap();
    for &(stem, flat_p) in sets {
        ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, 128]))
            .save(r.join(format!("{stem}.png")))
            .unwrap();
        if flat_p {
            ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, 128]))
                .save(r.join(format!("{stem}_p.png")))
                .unwrap();
        }
        ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 10, 200]))
            .save(r.join(format!("{stem}_rmaos.png")))
            .unwrap();
        let n = r.join(format!("{stem}_n.png"));
        if flipped {
            gl_bumpy(&n);
        } else {
            ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, 255]))
                .save(n)
                .unwrap();
        }
    }
    let mut m = support::opened_as_the_app(dir.join("textures"), dir.join("export"));
    for &(stem, _) in sets {
        let id = sdc_gui::model::sets::views(&m)
            .iter()
            .find(|v| v.key.ends_with(stem))
            .expect("the set")
            .id
            .clone();
        m.set_shader(&id, Some(Shader::Pbr.into()));
        assert!(m.wait_idle(Duration::from_secs(60)));
        let albedo = m.item(&format!("test/{stem}.png")).expect("albedo item");
        assert_eq!(
            albedo.job.as_ref().map(|j| j.profile.subtype),
            Some(Subtype::PbrAlbedo)
        );
    }
    m
}

fn set_key(m: &AppModel, stem: &str) -> String {
    sdc_gui::model::sets::views(m)
        .iter()
        .find(|v| v.key.ends_with(stem))
        .unwrap()
        .key
        .clone()
}

fn check_rows(m: &AppModel) -> Vec<bottom::Problem> {
    bottom::problems(m)
        .iter()
        .filter(|p| p.level == Level::Check)
        .cloned()
        .collect()
}

#[test]
fn turning_a_check_off_hides_its_warnings_without_a_replan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_wall(d.path(), true, false);
    let rows = check_rows(&m);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].code, Some(Code::ChkParallax));
    assert_eq!(rows[0].at, At::Texture("test/wall_p.png".into()));
    let (gen, rev) = (m.generation(), m.items_rev());
    bottom::problems(&m);
    let builds = bottom::problems_builds(&m);
    m.set_checks(ChecksSettings {
        parallax: false,
        ..ChecksSettings::default()
    });
    m.poll();
    assert!(check_rows(&m).is_empty());
    assert!(m.check_warnings("test/wall_p.png").is_empty());
    assert!(m.items_rev() > rev, "invalidate_views ran");
    assert_eq!(bottom::problems_builds(&m), builds + 1);
    assert_eq!(m.generation(), gen, "no re-plan");

    // K1: a plan that lands is checked in the poll that lands it.
    m.set_checks(ChecksSettings::default());
    m.poll();
    assert_eq!(check_rows(&m).len(), 1);
    ImageBuffer::from_fn(64, 64, |_, y| Rgb([(y * 3) as u8; 3]))
        .save(d.path().join("textures/test/wall_p.png"))
        .unwrap();
    m.replan();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(check_rows(&m).is_empty(), "{:?}", check_rows(&m));
}

/// Review M6: opening another folder drops the old folder's check rows at once, before its plan lands.
#[test]
fn opening_another_folder_drops_the_old_check_rows() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_wall(d.path(), true, false);
    assert_eq!(check_rows(&m).len(), 1);
    let other = tempfile::tempdir().unwrap();
    let r = other.path().join("textures/plain");
    std::fs::create_dir_all(&r).unwrap();
    ImageBuffer::from_fn(8, 8, |_, _| Rgb([128u8, 128, 128]))
        .save(r.join("rock.png"))
        .unwrap();
    m.open_folder(other.path().join("textures"));
    m.poll();
    assert!(m.check_warnings("test/wall_p.png").is_empty());
    assert!(check_rows(&m).is_empty(), "{:?}", check_rows(&m));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(check_rows(&m).is_empty());
}

/// Review M6: an undone edit brings its check rows back with the plan it restores.
#[test]
fn undo_restores_the_check_rows_an_edit_removed() {
    use sdc_gui::model::Answer;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_wall(d.path(), true, false);
    assert_eq!(check_rows(&m).len(), 1);
    // As a plain diffuse the parallax check does not apply.
    m.decide("test/wall_p.png", Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(check_rows(&m).is_empty(), "{:?}", check_rows(&m));
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let rows = check_rows(&m);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].at, At::Texture("test/wall_p.png".into()));
}

/// Review M2: under a Set filter the checks filter keeps the set. Note FC3: it is the `Checks` pill (no count of its
/// own); pressed again it leaves the set filter.
#[test]
fn the_checks_pill_under_a_set_filter_keeps_the_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_sets(d.path(), &[("wall", true), ("rock", true)], false);
    assert_eq!(check_rows(&m).len(), 2);
    let wall = set_key(&m, "wall");
    m.open_problems(Some(ProblemsFilter::Set(wall.clone())));
    let mut h = harness(m, 1600.0);
    h.run();
    h.get_by_label(sdc_gui::ui::problems::CHECKS_PILL).click();
    h.run();
    assert_eq!(
        h.state().bottom.filter,
        Some(ProblemsFilter::SetChecks(wall.clone()))
    );
    let rows = bottom::filtered(h.state(), h.state().bottom.filter.as_ref());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].at, At::Texture("test/wall_p.png".into()));
    assert!(h.query_by_label_contains("Checks 1").is_none());
    h.get_by_label(sdc_gui::ui::problems::CHECKS_PILL).click();
    h.run();
    assert_eq!(h.state().bottom.filter, Some(ProblemsFilter::Set(wall)));
}

/// Every row but Note FC1's "types set automatically" Info row (`pbr_wall` opens as the app, which records them).
fn not_auto(m: &sdc_gui::model::AppModel) -> Vec<bottom::Problem> {
    bottom::problems(m)
        .iter()
        .filter(|p| !p.text.contains("set automatically"))
        .cloned()
        .collect()
}

#[test]
fn soft_check_rows_are_listed_but_leave_ready_alone() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_wall(d.path(), true, false);
    assert!(sdc_gui::model::pbr_export::export_blocks(&m).is_empty());
    assert!(sdc_gui::model::pbr_export::export_asks(&m).is_empty());
    let all = not_auto(&m);
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].level, Level::Check);
    assert!(!bottom::counts_as_ready_problem(&all[0]));
    let views = sdc_gui::model::sets::views(&m);
    let v = views.iter().find(|v| v.key.ends_with("wall")).unwrap();
    assert!(bottom::set_ready(&m, v), "green set dot");
    let wall = m.item("test/wall.png").unwrap();
    assert!(bottom::tile_ready(&m, wall));
    assert!(wall
        .warnings
        .iter()
        .all(|w| !w.code.as_str().starts_with("CHK-")));
    assert!(v
        .set_warnings
        .iter()
        .all(|w| !w.code.as_str().starts_with("CHK-")));
    assert_eq!(m.set_counts().attention, 0);
    assert!(m.export_is_clean());
}

/// Note FC3 (supersedes CL5/CL7's "never rows"): the green guess, an Info result, is a check row because it has an
/// action, `Treat as OpenGL`; it still leaves "ready" alone.
#[test]
fn the_green_guess_is_a_check_row_with_treat_as_opengl() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_wall(d.path(), false, true);
    let n = m.item("test/wall_n.png").expect("the normal");
    assert_eq!(n.status, sdc_gui::model::items::ItemStatus::Ready);
    let ws = m.check_warnings("test/wall_n.png");
    assert!(
        ws.iter()
            .any(|w| w.code == Code::ChkGreenGuess && w.severity == Severity::Info),
        "{ws:?}"
    );
    let all = not_auto(&m);
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].level, Level::Check);
    assert_eq!(all[0].code, Some(Code::ChkGreenGuess));
    assert_eq!(
        all[0].fix,
        Some(bottom::Fix::TreatAsOpenGl("test/wall_n.png".into()))
    );
    assert!(!bottom::counts_as_ready_problem(&all[0]));
    m.open_problems(None);
    let mut h = harness(m, 1400.0);
    h.run();
    h.get_by_label(sdc_gui::model::code_text::code_sentence(
        Code::ChkGreenGuess,
    ));
    h.get_by_label("Treat as OpenGL").click();
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    let v = h
        .state()
        .project
        .as_ref()
        .unwrap()
        .file_value("test/wall_n.png", "channels.green_convention");
    assert_eq!(v, Some(serde_json::json!("opengl")));
}

// ---- the card badge -----------------------------------------------------------------------------------------------

fn harness(model: AppModel, width: f32) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(width, 1000.0))
        .with_step_dt(0.02)
        .build_ui_state(
            |ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model),
            model,
        );
    h
}

#[test]
fn the_card_shows_check_results_on_an_info_badge_outside_the_warning_count() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_wall(d.path(), true, true);
    assert!(m
        .check_warnings("test/wall_n.png")
        .iter()
        .any(|w| w.code == Code::ChkGreenGuess));
    let key = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.key.ends_with("wall"))
        .unwrap()
        .key
        .clone();
    let mut h = harness(m, 1600.0);
    h.run();
    let badge = h.get_by_role_and_label(egui::accesskit::Role::Button, "Check results: 1");
    let badge_rect = badge.rect();
    // The visible text is "ⓘ 1", painted in the weak colour, not amber.
    let weak = h.ctx.global_style().visuals.weak_text_color();
    let painted = h.output().shapes.iter().any(|c| match &c.shape {
        egui::Shape::Text(t) => {
            t.galley.job.text == "ⓘ 1"
                && badge_rect.contains_rect(t.visual_bounding_rect())
                && t.galley.job.sections.iter().all(|s| s.format.color == weak)
        }
        _ => false,
    });
    assert!(painted, "\"ⓘ 1\" in the weak colour on the badge");
    assert!(
        h.query_all_by_label_contains("⚠").next().is_none(),
        "no ⚠ button"
    );
    let sets = support::panel(&h.ctx, "sets");
    assert!(
        h.query_all_by_label("ready")
            .any(|n| sets.contains_rect(n.rect())),
        "the card's dot says ready"
    );
    assert!(
        h.query_all_by_label("warning")
            .all(|n| !sets.contains_rect(n.rect())),
        "no amber dot on the card"
    );
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Check results: 1")
        .click();
    h.run();
    assert_eq!(h.state().bottom.filter, Some(ProblemsFilter::Set(key)));
    assert!(h.state().bottom.open);
    assert_eq!(h.state().bottom.tab, bottom::BottomTab::Problems);

    // On a card narrower than WIDE_CARD the badge wraps with the pill and stays inside the card.
    let d = tempfile::tempdir().unwrap();
    let m = pbr_wall(d.path(), true, true);
    let mut h = harness(m, 1100.0);
    // The Sets column at its minimum: its card is under WIDE_CARD (CD9).
    h.ctx
        .data_mut(|d| d.insert_persisted(sdc_gui::ui::panel_ids::chosen_width_id("sets"), 0.0f32));
    h.run();
    let b = h
        .get_by_role_and_label(egui::accesskit::Role::Button, "Check results: 1")
        .rect();
    let sets = support::panel(&h.ctx, "sets");
    assert!(sets.width() < 200.0, "{sets:?}");
    // Review M7: inside the card's own frame, the smallest painted rect around the set's name and the chips below.
    let name = h
        .query_all_by_label("test/wall")
        .map(|n| n.rect())
        .filter(|r| sets.contains_rect(*r))
        .min_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .expect("the card's name");
    let card = h
        .output()
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r) => Some(r.rect),
            _ => None,
        })
        .filter(|r| r.contains_rect(name) && r.height() > name.height() + 40.0)
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("the card's frame");
    assert!(
        card.contains_rect(b),
        "badge {b:?} inside the card {card:?}"
    );
    assert!(b.min.y > name.max.y, "the badge wrapped below the name row");
}

/// The painted text of the label whose whole text is `full`, row by row, whitespace removed; `None` if none is painted.
fn painted_text(h: &Harness<'static, AppModel>, full: &str) -> Option<String> {
    h.output().shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.job.text == full => Some(
            t.galley
                .rows
                .iter()
                .map(|r| r.text())
                .collect::<String>()
                .split_whitespace()
                .collect::<String>(),
        ),
        _ => None,
    })
}

/// Note FI13 (A10): at the narrowest Sets column a PBR set's pill and badges leave its name no room on one row, so
/// the name has its own row and is painted whole, not as `…`.
#[test]
fn a_narrow_set_card_keeps_its_name() {
    for (width, whole) in [(160.0, false), (210.0, true), (260.0, true)] {
        let (h, sets, name) = mead_card(width, true);
        assert!(
            name.width() >= 80.0,
            "{width}: the name is squeezed: {name:?} in {sets:?}"
        );
        if whole {
            assert_eq!(
                painted_text(&h, "test/mead_bottle").as_deref(),
                Some("test/mead_bottle"),
                "{width}: the name is painted whole"
            );
        }
    }
}

/// A Sets column `width` wide with `mead_bottle` (a check badge, and with `warned` two ⚠ warnings): the harness, the
/// column's rect and the card's name rect.
fn mead_card(width: f32, warned: bool) -> (Harness<'static, AppModel>, egui::Rect, egui::Rect) {
    use engine::codes::{Code, Warning};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_sets(d.path(), &[("mead_bottle", true)], true);
    if warned {
        let key = set_key(&m, "mead_bottle");
        m.sets.iter_mut().find(|s| s.key == key).unwrap().warnings = vec![
            Warning::new(Code::ShaderMissingMap, "the pbr shader needs _rmaos"),
            Warning::new(Code::LossReencode, "re-encoded"),
        ];
        m.invalidate_views();
    }
    let mut h = harness(m, 1600.0);
    h.ctx
        .data_mut(|d| d.insert_persisted(sdc_gui::ui::panel_ids::chosen_width_id("sets"), width));
    h.run();
    let sets = support::panel(&h.ctx, "sets");
    assert!((sets.width() - width).abs() < 40.0, "{width}: {sets:?}");
    let name = h
        .query_all_by_label("test/mead_bottle")
        .map(|n| n.rect())
        .filter(|r| sets.contains_rect(*r))
        .min_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .expect("the card's name");
    (h, sets, name)
}

/// Note FI13: a wide Sets column keeps the one-row heading: the pill and the ⚠ button sit on the name's row.
#[test]
fn a_wide_set_card_keeps_its_one_row_heading() {
    let (h, sets, name) = mead_card(400.0, true);
    for label in ["⚠ 2", "PBR → JSON"] {
        let r = h
            .query_all_by_label(label)
            .map(|n| n.rect())
            .find(|r| sets.contains_rect(*r))
            .unwrap_or_else(|| panic!("{label} on the card"));
        assert!(
            r.center().y >= name.min.y && r.center().y <= name.max.y && r.min.x > name.max.x,
            "{label} {r:?} is on the name's row {name:?}"
        );
    }
}

/// Note FI13: the drop zone's one-off hint wraps instead of eliding.
#[test]
fn the_drop_zone_hint_is_whole() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_sets(d.path(), &[("mead_bottle", true)], true);
    let mut h = harness(m, 1100.0);
    h.ctx
        .data_mut(|d| d.insert_persisted(sdc_gui::ui::panel_ids::chosen_width_id("sets"), 0.0f32));
    h.run();
    assert_eq!(
        painted_text(&h, "Drop here to start a new set").as_deref(),
        Some("Dropheretostartanewset")
    );
}

/// Review I1: an undecided member's results are left out of the badge, as Problems leaves out its rows.
#[test]
fn an_undecided_members_check_results_are_not_on_the_badge() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_wall(d.path(), true, false);
    let i = m
        .items
        .iter()
        .position(|i| i.key == "test/wall_p.png")
        .unwrap();
    m.items[i].status = sdc_gui::model::items::ItemStatus::NeedsDecision;
    m.invalidate_views();
    assert!(!m.check_warnings("test/wall_p.png").is_empty());
    assert!(check_rows(&m).is_empty());
    let mut h = harness(m, 1600.0);
    h.run();
    assert!(h.query_by_label_contains("Check results").is_none());
}

/// Review M3: a badge with only Info results is named for them, not "0".
#[test]
fn an_info_only_badge_is_named_info_only() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_wall(d.path(), false, true);
    let mut h = harness(m, 1600.0);
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Check results: info only");
    assert!(h.query_by_label("Check results: 0").is_none());
}

#[test]
fn checks_settings_default_on_and_load_from_an_old_gui_toml() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("gui.toml");
    std::fs::write(&p, "preview_max = 2048\nreduce_motion = true\n").unwrap();
    let (s, err) = GuiSettings::load(&p);
    assert!(err.is_none(), "{err:?}");
    let c = s.checks;
    assert!(c.low_detail && c.green && c.parallax);
    let mut s = s;
    s.checks.green = false;
    s.save(&p).unwrap();
    let (back, _) = GuiSettings::load(&p);
    assert_eq!(back.checks, s.checks);
    assert!(!back.checks.green);
}

/// Notes FM24, FM26 and IB1: the removed `[checks]` switches (`drop_top_mip`, `range`, `plastic`, `uv`) in an old
/// gui.toml load quietly and are dropped on save.
#[test]
fn removed_check_keys_in_gui_toml_are_ignored() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("gui.toml");
    std::fs::write(
        &p,
        "[checks]\ndrop_top_mip = true\nrange = false\nplastic = false\nuv = false\n",
    )
    .unwrap();
    let (s, err) = GuiSettings::load(&p);
    assert!(err.is_none(), "{err:?}");
    assert!(s.checks.low_detail, "the other keys still load");
    s.save(&p).unwrap();
    let text = std::fs::read_to_string(&p).unwrap();
    for gone in ["drop_top_mip", "range", "plastic", "uv ="] {
        assert!(!text.contains(gone), "{gone} survived the save: {text}");
    }
}

// ---- Task 3: the end-of-export summary and the green suggestion ---------------------------------------------------

#[test]
fn checks_summary_text_has_plurals_and_counts_sets_apart() {
    assert_eq!(
        summary_text(3, 1, 1),
        "Checks: 3 warnings on 1 texture and 1 set; see Problems"
    );
    assert_eq!(
        summary_text(1, 1, 0),
        "Checks: 1 warning on 1 texture; see Problems"
    );
    assert_eq!(
        summary_text(2, 0, 2),
        "Checks: 2 warnings on 2 sets; see Problems"
    );
}

#[test]
fn checks_summary_counts_warning_level_check_results_only() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_sets(d.path(), &[("a", true), ("b", true)], false);
    assert_eq!(
        checks_summary(&m).as_deref(),
        Some("Checks: 2 warnings on 2 textures; see Problems")
    );
    let d = tempfile::tempdir().unwrap();
    let m = pbr_wall(d.path(), false, true); // only the Info CHK-GREEN-GUESS
    assert_eq!(checks_summary(&m), None);
}

/// Marks the first Problems row of `code` as intended, as its **Mark as intended** button does.
fn mark_first(m: &mut AppModel, code: Code) {
    let p = bottom::problems(m)
        .iter()
        .find(|p| p.code == Some(code))
        .cloned()
        .unwrap();
    m.mark_intended(p.mark.clone().unwrap(), true, "row");
}

/// Final fix wave A6 (final review Minor 5): the export's line counts the check rows the Checks pill counts
/// (`counts_as_check`), so a marked result is not counted.
#[test]
fn checks_summary_leaves_out_a_marked_result() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_sets(d.path(), &[("a", true), ("b", true)], false);
    let first = bottom::problems(&m)
        .iter()
        .find(|p| p.code == Some(Code::ChkParallax))
        .cloned()
        .unwrap();
    m.mark_intended(first.mark.clone().unwrap(), true, "row");
    assert_eq!(
        checks_summary(&m).as_deref(),
        Some("Checks: 1 warning on 1 texture; see Problems")
    );
    let second = bottom::problems(&m)
        .iter()
        .find(|p| p.code == Some(Code::ChkParallax) && !p.intended)
        .cloned()
        .unwrap();
    m.mark_intended(second.mark.clone().unwrap(), true, "row");
    assert_eq!(checks_summary(&m), None, "both marked");
}

/// Final fix wave A6: the card's ⓘ hover lists a marked result under "Marked as intended:", after the others.
#[test]
fn the_cards_check_hover_lists_a_marked_result_under_its_line() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_wall(d.path(), true, true);
    let mut h = harness(m, 1600.0);
    h.run();
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    mark_first(h.state_mut(), Code::ChkParallax);
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Check results: info only")
        .hover();
    h.run();
    // A Label's text is its node's value.
    let tip = h
        .query_all_by_label_contains("CHK-GREEN-GUESS")
        .map(|n| {
            use egui_kittest::kittest::NodeT;
            let a = n.accesskit_node();
            a.label().or(a.value()).unwrap_or_default()
        })
        .find(|l| l.starts_with("wall_n.png: CHK-GREEN-GUESS"))
        .expect("the badge's hover");
    let at = |s: &str| tip.find(s).unwrap_or_else(|| panic!("{s:?} in {tip:?}"));
    assert!(
        at("CHK-GREEN-GUESS") < at("\nMarked as intended:\n")
            && at("\nMarked as intended:\n") < at("CHK-PARALLAX"),
        "{tip:?}"
    );
}

#[test]
fn check_warnings_are_not_copied_into_the_export_rows() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_wall(d.path(), true, false);
    m.export_clicked();
    assert!(m.wait_idle(Duration::from_secs(120)));
    assert!(m.export.rows.iter().all(|r| r
        .warnings
        .iter()
        .all(|w| !w.code.as_str().starts_with("CHK-"))));
    let rows = bottom::problems(&m);
    let chk: Vec<_> = rows
        .iter()
        .filter(|p| p.code == Some(Code::ChkParallax))
        .collect();
    assert_eq!(chk.len(), 1, "{rows:?}");
    assert!(matches!(chk[0].at, At::Texture(_)));
    let want = "Checks: 1 warning on 1 texture; see Problems";
    let n = m.messages.entries().filter(|e| e.text == want).count();
    assert_eq!(n, 1, "the summary is logged once");
}

#[test]
fn a_check_row_click_selects_its_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_wall(d.path(), true, false);
    m.open_problems(None);
    let mut h = harness(m, 1400.0);
    h.run();
    // egui 0.37 also names the row's hover area with its hover text, the path; the row's link is the click target.
    support::widget(&h, egui::accesskit::Role::Link, "test/wall_p.png").click();
    h.run();
    assert_eq!(
        h.state().selected_items(),
        vec!["test/wall_p.png".to_string()]
    );
}

#[test]
fn an_n_that_looks_opengl_says_so_under_its_green_direction() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_wall(d.path(), false, true);
    m.select_item("test/wall_n.png");
    let mut h = harness(m, 1400.0);
    h.run();
    // Notes FB8, RJ18: a short line under the row; the check's words and code are on its hover.
    assert_eq!(h.query_all_by_label_contains("CHK-GREEN-GUESS").count(), 0);
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.get_by_label("Looks OpenGL (curl test)").hover();
    h.run();
    h.run();
    h.get_by_label_contains("CHK-GREEN-GUESS");
    use egui::accesskit::Role;
    h.get_by_role_and_label(Role::ComboBox, "Green direction")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, "OpenGL (flip green)")
        .click();
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
    assert!(h.query_by_label("Looks OpenGL (curl test)").is_none());
    let j = h
        .state()
        .item("test/wall_n.png")
        .unwrap()
        .job
        .clone()
        .unwrap();
    assert_eq!(
        j.profile.channels.green_convention,
        Some(engine::config::GreenConvention::Opengl)
    );
}

#[test]
fn an_unstated_normal_that_looks_opengl_gets_the_same_line() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/test");
    std::fs::create_dir_all(&r).unwrap();
    gl_bumpy(&r.join("wall_normal.png"));
    let mut m = support::opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.select_item("test/wall_normal.png");
    let mut h = harness(m, 1400.0);
    h.run();
    h.get_by_label("Looks OpenGL (curl test)");
    assert_eq!(h.query_all_by_label_contains("CHK-GREEN-GUESS").count(), 0);
}

/// Two landscape sets `a` and `b`, each with a bumpy GL-green `_n` (an Info result) and a flat `_p` (a CHK-PARALLAX
/// warning); b has displacement scale 5, so both sets are scale outliers (a set row each).
fn landscape_pair(dir: &Path) -> AppModel {
    let r = dir.join("textures/test");
    std::fs::create_dir_all(&r).unwrap();
    for stem in ["a", "b"] {
        ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, 128]))
            .save(r.join(format!("{stem}.png")))
            .unwrap();
        gl_bumpy(&r.join(format!("{stem}_n.png")));
        ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, 128]))
            .save(r.join(format!("{stem}_p.png")))
            .unwrap();
    }
    let mut m = support::opened_as_the_app(dir.join("textures"), dir.join("export"));
    for stem in ["a", "b"] {
        let id = sdc_gui::model::sets::views(&m)
            .iter()
            .find(|v| v.key.ends_with(stem))
            .expect("the set")
            .id
            .clone();
        m.set_shader(&id, Some(Shader::Landscape.into()));
        if stem == "b" {
            m.set_json_value(&id, "displacement_scale", Some(json!(5.0)));
        }
        assert!(m.wait_idle(Duration::from_secs(60)));
    }
    m.poll();
    m
}

#[test]
fn checks_summary_mixes_items_sets_and_info_without_miscounting() {
    let d = tempfile::tempdir().unwrap();
    let m = landscape_pair(d.path());
    // Note FC3: the green guess is a check row for its button, but the summary counts warnings only.
    let rows: Vec<_> = check_rows(&m)
        .into_iter()
        .filter(|p| p.code != Some(engine::codes::Code::ChkGreenGuess))
        .collect();
    let info = m
        .items
        .iter()
        .flat_map(|i| m.check_warnings(&i.key))
        .filter(|w| w.severity == Severity::Info)
        .count();
    assert!(info >= 1, "an Info result sits beside the warnings");
    let sets = rows
        .iter()
        .filter(|p| matches!(p.at, At::Set { .. }))
        .count();
    assert_eq!(sets, 2, "{rows:?}");
    let tex: std::collections::HashSet<_> = rows
        .iter()
        .filter_map(|p| match &p.at {
            At::Texture(k) => Some(k.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        checks_summary(&m).unwrap(),
        summary_text(rows.len(), tex.len(), 2)
    );
    assert_eq!(
        checks_summary(&m).as_deref(),
        Some("Checks: 4 warnings on 2 textures and 2 sets; see Problems")
    );
}

fn done_row(job_key: &str, warnings: Vec<Warning>) -> sdc_gui::model::export::Row {
    sdc_gui::model::export::Row {
        also: false,
        job_key: job_key.into(),
        path: job_key.into(),
        state: sdc_gui::model::export::RowState::Done { passed: true },
        warnings,
    }
}

#[test]
fn the_summary_covers_what_the_export_wrote_not_the_whole_project() {
    let d = tempfile::tempdir().unwrap();
    let mut m = landscape_pair(d.path());
    let job = m.item("test/a_p.png").unwrap().job_key.clone();
    m.export.rows = vec![done_row(&job, vec![])];
    m.invalidate_views();
    // a_p and its set; b_p and set b were not exported.
    assert_eq!(
        checks_summary(&m).as_deref(),
        Some("Checks: 2 warnings on 1 texture and 1 set; see Problems")
    );
}

#[test]
fn a_texture_with_an_item_row_and_a_file_row_counts_once() {
    let d = tempfile::tempdir().unwrap();
    let mut m = landscape_pair(d.path());
    let job = m.item("test/a_p.png").unwrap().job_key.clone();
    let low = Warning::new(Code::ChkLowDetail, "an engine export-row check result");
    m.export.rows = vec![done_row(&job, vec![low])];
    m.invalidate_views();
    let rows = check_rows(&m);
    assert!(
        rows.iter().any(|p| matches!(&p.at, At::File(_))),
        "{rows:?}"
    );
    // parallax (Texture) + ChkLowDetail (File) on a_p: two warnings, one texture, plus a's set row.
    assert_eq!(
        checks_summary(&m).as_deref(),
        Some("Checks: 3 warnings on 1 texture and 1 set; see Problems")
    );
}

#[test]
fn a_set_row_click_selects_the_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = landscape_pair(d.path());
    m.open_problems(None);
    let mut h = harness(m, 1400.0);
    h.run();
    let go: Vec<_> = h.query_all_by_label("Go to set").collect();
    assert!(!go.is_empty());
    go[0].click();
    h.run();
    let sel = h.state().selected_sets();
    assert_eq!(sel.len(), 1, "{sel:?}");
    assert!(sel[0].ends_with("/a") || sel[0].ends_with("/b"));
}

/// Note CO (Task 7, X-S6): a parallax finding on a generated map says "generated: ".
#[test]
fn check_findings_on_generated_maps_say_generated() {
    let white = || {
        rgb(64, 64, |_, y| {
            let v = 180 + y as u8 + (y / 9) as u8;
            [v, v, v]
        })
    };
    for (name, prefixed) in [("wall_p_generated.png", true), ("wall_p.png", false)] {
        let d = tempfile::tempdir().unwrap();
        let (j, a) = planned(d.path(), name, white());
        let j = as_subtype(j, Subtype::Height);
        let ms = parallax(&texture_checks(&j, &a, HeightNeutral::Half, &all_on()));
        assert!(!ms.is_empty(), "{name}");
        assert!(
            ms.iter().all(|m| m.starts_with("generated: ") == prefixed),
            "{name}: {ms:?}"
        );
    }
}

/// Note PP: a normal with a flow packed into it is checked by its own file's pixels, never by the packed blue and alpha.
/// A normal the user packed by hand has no such file and is not checked.
#[test]
fn a_packed_hair_normal_is_checked_as_its_source() {
    const FLOW: &str = "[files.\"x_flow.png\"]\nhelper.role = \"hairflow\"\n";
    const REBUILD: &str = "[files.\"x_n.png\"]\nchannels.reconstruct_z = true\n";
    const FLIP: &str = "[files.\"x_n.png\"]\nchannels.flip_green = true\n";
    const BY_HAND: &str = "[files.\"x_n.png\"]\nsubtype = \"hair_normal_flow\"\n";
    // Slopes of the height sin(x / 4) * sin(y / 4), with green the wrong way round.
    let bumps = |x: u32, y: u32| {
        let (x, y) = (f64::from(x) / 4.0, f64::from(y) / 4.0);
        let (p, q) = (x.cos() * y.sin() * 0.5, x.sin() * y.cos() * 0.5);
        let l = (p * p + q * q + 1.0).sqrt();
        [-p / l, q / l, 1.0 / l].map(|v| ((v * 0.5 + 0.5) * 255.0).round() as u8)
    };
    let inward = |_: u32, _: u32| [128u8, 128, 0];
    let codes = |px: &dyn Fn(u32, u32) -> [u8; 3], toml: &str| {
        let d = tempfile::tempdir().unwrap();
        // `flat_fixture` writes no file it is not asked for, so the normal is this one.
        ImageBuffer::from_fn(64, 64, |x, y| Rgb(px(x, y)))
            .save(d.path().join("x_n.png"))
            .unwrap();
        // Blue is under one half on average for the packed image: flow X is negative.
        ImageBuffer::from_fn(64, 64, |_, _| Rgb([20u8, 200, 0]))
            .save(d.path().join("x_flow.png"))
            .unwrap();
        let m = support::flat_fixture(d.path(), &["x.png"], toml);
        let job = m.item("x_n.png").unwrap().job.as_ref().unwrap();
        assert_eq!(job.fill.is_some(), toml.contains("hairflow"), "{toml}");
        let found: Vec<Code> = m.check_warnings("x_n.png").iter().map(|w| w.code).collect();
        found
    };
    for flow in ["", FLOW] {
        assert_eq!(codes(&inward, flow), [Code::ChkZSign], "{flow}");
        assert_eq!(codes(&bumps, flow), [Code::ChkGreenGuess], "{flow}");
        assert!(codes(&inward, &format!("{flow}{REBUILD}")).is_empty());
        assert!(codes(&bumps, &format!("{flow}{FLIP}")).is_empty());
        assert!(codes(&|_, _| [128, 128, 255], flow).is_empty(), "{flow}");
    }
    // Note PQ5: a hand-picked hair map is a dual-vector normal. Its plan measures no curl, so the green guess is
    // pinned on stats in `neither_green_check_reads_a_hand_picked_hair_map`.
    assert_eq!(codes(&inward, BY_HAND), []);
}

/// Note PQ5: the checks are worked out when a full plan lands, so the fast re-plan of a retype to hand-picked hair still
/// holds the normal's green results. None of them may show or offer its fix on hair: Treat as OpenGL would flip hair's
/// green. After the full plan they are gone for good.
#[test]
fn a_retype_to_hair_offers_no_green_fix_from_the_fast_re_plan_on() {
    use sdc_gui::worker::WorkerMsg;
    let d = tempfile::tempdir().unwrap();
    // Slopes of the height sin(x / 4) * sin(y / 4), with green the wrong way round, and the blue pointing inward.
    ImageBuffer::from_fn(64, 64, |x, y| {
        let (x, y) = (f64::from(x) / 4.0, f64::from(y) / 4.0);
        let (p, q) = (x.cos() * y.sin() * 0.5, x.sin() * y.cos() * 0.5);
        let l = (p * p + q * q + 1.0).sqrt();
        let [r, g, _] = [-p / l, q / l, 1.0 / l].map(|v| ((v * 0.5 + 0.5) * 255.0).round() as u8);
        Rgba([r, g, 0, 255])
    })
    .save(d.path().join("x_n.png"))
    .unwrap();
    let mut m = support::flat_fixture(d.path(), &["x.png"], "");
    let green = |m: &AppModel| -> (Vec<Code>, bool) {
        let ws = m.item_messages("x_n.png");
        let codes = ws
            .iter()
            .map(|w| w.code)
            .filter(|c| check_of(*c).is_some())
            .collect();
        let fix = Some(bottom::Fix::TreatAsOpenGl("x_n.png".into()));
        (codes, bottom::problems(m).iter().any(|p| p.fix == fix))
    };
    assert_eq!(
        green(&m),
        (vec![Code::ChkZSign, Code::ChkGreenGuess], true),
        "premise: a plain normal"
    );
    m.hold_plan_results = true;
    m.set_field("x_n.png", "subtype", json!("hair_normal_flow"));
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
    m.poll();
    let job = m.item("x_n.png").unwrap().job.as_ref().unwrap();
    assert_eq!(
        job.profile.subtype,
        Subtype::HairNormalFlow,
        "the partial landed"
    );
    assert_eq!(green(&m), (vec![], false), "after the fast re-plan");
    m.hold_plan_results = false;
    m.take_held();
    m.replan();
    support::idle(&mut m);
    assert_eq!(green(&m), (vec![], false), "after the full plan");
}

/// The source normal's analysis belongs to the file it was read from. A file dated before 1970 has no stamp and is never
/// cached, so the entry of the file it replaced must not answer for it.
#[test]
fn a_replaced_normal_without_a_stamp_is_not_checked_as_the_old_file() {
    let d = tempfile::tempdir().unwrap();
    let normal = d.path().join("x_n.png");
    let save = |blue: u8| {
        ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, blue]))
            .save(&normal)
            .unwrap();
    };
    save(0);
    let toml = "[files.\"x_flow.png\"]\nhelper.role = \"hairflow\"\n";
    let mut m = support::flat_fixture(d.path(), &["x.png", "x_flow.png"], toml);
    let codes = |m: &AppModel| -> Vec<Code> {
        m.check_warnings("x_n.png").iter().map(|w| w.code).collect()
    };
    assert_eq!(codes(&m), [Code::ChkZSign], "premise: the old file");
    save(255);
    let old = std::time::UNIX_EPOCH - Duration::from_secs(60);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&normal)
        .unwrap()
        .set_modified(old)
        .unwrap();
    m.reload_changed();
    support::idle(&mut m);
    let i = m.item("x_n.png").unwrap();
    let job = i.job.as_ref().unwrap();
    assert!(job.fill.is_some() && job.source.is_none(), "premise");
    assert!(i.source_normal.is_none(), "no analysis of this file");
    assert_eq!(codes(&m), []);
}

/// Note PP: **Set type…** on this row would write a type the packed flow overrides, so the row has no fix there.
#[test]
fn a_packed_normals_contradiction_offers_no_type() {
    let toml = "[files.\"x_flow.png\"]\nhelper.role = \"hairflow\"\n";
    for (toml, packed) in [("", false), (toml, true)] {
        let d = tempfile::tempdir().unwrap();
        let files = ["x.png", "x_n.png", "x_flow.png"];
        let mut m = support::flat_fixture(d.path(), &files, toml);
        let i = m.items.iter().position(|i| i.key == "x_n.png").unwrap();
        let job = m.items[i].job.as_ref().unwrap();
        assert_eq!(job.fill.is_some(), packed, "premise");
        let w = Warning::new(Code::SugContradiction, "looks like another type");
        m.items[i].warnings.push(w);
        m.invalidate_views();
        let rows = bottom::problems(&m);
        let row = (rows.iter().find(|p| p.code == Some(Code::SugContradiction))).expect("the row");
        assert_eq!(row.fix.is_none(), packed, "{:?}", row.fix);
    }
}

#[test]
fn an_also_check_counts_its_own_file_without_admitting_a_primary_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = landscape_pair(d.path());
    let job = m.item("test/a_p.png").unwrap().job_key.clone();
    let primary = done_row(&job, vec![Warning::new(Code::ChkLowDetail, "low")]);
    let mut also = primary.clone();
    also.also = true;
    m.export.rows = vec![also];
    m.invalidate_views();
    assert_eq!(checks_summary(&m), Some(summary_text(1, 1, 0)));
    m.export.rows.push(primary);
    m.invalidate_views();
    assert_eq!(checks_summary(&m), Some(summary_text(4, 2, 1)));
}

fn custom_job(layout: &str, lanes: &str) -> (ResolvedJob, Analysis) {
    let d = tempfile::tempdir().unwrap();
    let (mut job, a) = planned(
        d.path(),
        "wall.png",
        rgba(16, 16, |x, y| [x as u8, 147, 250, y as u8]),
    );
    let root = d.path();
    std::fs::create_dir(root.join("types")).unwrap();
    std::fs::write(root.join("types/trial.toml"),format!("schema_version=1\nname='Trial'\nlayout='{layout}'\nformat='bc7'\nweights=[3,4,1,6]\n{lanes}")).unwrap();
    let st = engine::target_file::Targets::load(Some(&root.join("targets")))
        .types
        .resolve("trial")
        .unwrap();
    job.profile = engine::presets::PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, st)
        .unwrap();
    (job, a)
}

#[test]
fn custom_height_is_not_skyrim_parallax() {
    let (j, a) = custom_job("values", "[b]\nkind='height'");
    let ws = texture_checks(&j, &a, HeightNeutral::Half, &all_on());
    assert!(parallax(&ws).is_empty(), "{ws:?}");
    assert_eq!(
        engine::checks::hints_for_subtype(j.profile.subtype, true).steps,
        None
    );
}

#[test]
fn custom_weighting_shows_the_tuple_and_can_override_it_with_linear() {
    use sdc_gui::model::fields::*;
    let (mut j, _) = custom_job("values", "[a]\nkind='metallic'");
    let p = &mut j.profile;
    assert_eq!(weighting_value(WEIGHTING, p), "3, 4, 1, 6");
    for own in [None, Some(json!("alpha4"))] {
        assert_eq!(
            weighting_writes(WEIGHTING, "linear", Some(p), None, own.as_ref()).1,
            Some(json!("linear"))
        );
    }
    p.encoder.bc7_weights = Some(engine::config::Bc7Weights::Alpha4);
    assert_eq!(weighting_value(WEIGHTING, p), "alpha4");
}

#[test]
fn custom_locks_identify_the_type_and_leave_scalar_guards_editable() {
    use sdc_gui::model::fields::*;
    for (layout, lanes) in [
        ("values", "[a]\nkind='metallic'"),
        ("normal_rgb", "[normal]\n[a]\nkind='data'"),
        ("normal_ag", "[normal]"),
        ("two_vectors", "[rg]\nkind='normal'\n[ba]\nkind='direction'"),
    ] {
        let (j, _) = custom_job(layout, lanes);
        let p = &j.profile;
        let lock = |f| flow_lock(&j, f).or_else(|| field_lock(Target::Cs, p, f));
        for field in ["alpha.policy", "alpha.exr_straight"] {
            assert_eq!(lock(field), Some("fixed for this type"), "{layout} {field}");
        }
        assert_eq!(
            lock("alpha.exact_opaque"),
            (layout == "normal_ag").then_some("fixed for this type"),
            "{layout}"
        );
        if layout != "values" {
            assert_eq!(
                lock("mips.normal_base"),
                Some("fixed for this type"),
                "{layout}"
            );
        }
    }
}
