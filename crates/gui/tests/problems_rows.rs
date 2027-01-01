//! Note FC3: every result the user must act on is a Problems row with its action as the row's button; checks are one
//! count, not amber. The rows whose fixtures live elsewhere are pinned there: CHK-GREEN-GUESS in `checks.rs`, the
//! post-Rebuild-Z row in `bottom_panel.rs`, the cube layout in `cubemap_gui.rs`, the dropped fill in
//! `packing_fills.rs` and the cleared format in `encoding_follows_type.rs`.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::codes::{Code, Warning};
use sdc_gui::model::bottom::{self, problems, At, Fix, Level, ProblemsFilter};
use sdc_gui::model::code_text::code_sentence;
use sdc_gui::model::items::Decision;
use sdc_gui::model::meshes::{NifLevel, NifProblem, NifTab};
use sdc_gui::model::shell::ShellRequest;
use sdc_gui::model::AppModel;
use sdc_gui::ui::status::Status;
use std::sync::Arc;
use std::time::Duration;
use support::*;

fn harness(mut m: AppModel) -> Harness<'static, AppModel> {
    m.open_problems(None);
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h
}

fn idle(h: &mut Harness<'static, AppModel>) {
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
}

fn row_of(m: &AppModel, code: Code) -> bottom::Problem {
    problems(m)
        .iter()
        .find(|p| p.code == Some(code))
        .cloned()
        .unwrap_or_else(|| panic!("no {} row: {:?}", code.as_str(), problems(m)))
}

/// Y4: an entry the plan could not read is a row; `Open folder` opens the folder that holds it.
#[test]
fn an_unreadable_entry_is_a_row_with_open_folder() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    let folder = d.path().join("textures").join("landscape");
    let msg = format!(
        "skipped: {}: Access is denied. (os error 5)",
        folder.join("locked").display()
    );
    m.unreadable = vec![Warning::new(Code::InUnreadable, msg)];
    m.invalidate_views();
    let row = row_of(&m, Code::InUnreadable);
    assert_eq!((row.level, &row.at), (Level::Warning, &At::Project));
    assert_eq!(row.fix, Some(Fix::OpenFolder(folder.clone())));
    let mut h = harness(m);
    h.run();
    h.get_by_label(code_sentence(Code::InUnreadable));
    assert!(h.state().shell.is_empty());
    h.get_by_label("Open folder").click();
    h.run();
    assert_eq!(h.state().shell, vec![ShellRequest::Open(folder)]);
}

/// Each unreadable entry has its own mark: one the user accepted never hides another.
#[test]
fn marking_one_unreadable_entry_leaves_the_others() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    // The model's own spelling of the root: a temp folder can have an 8.3 one.
    let folder = m.root.clone().unwrap().join("textures").join("landscape");
    let warn = |name: &str, why: &str| {
        Warning::new(
            Code::InUnreadable,
            format!("skipped: {}: {why}", folder.join(name).display()),
        )
    };
    let row = |m: &AppModel, name: &str| {
        problems(m)
            .iter()
            .find(|p| p.code == Some(Code::InUnreadable) && p.text.contains(name))
            .cloned()
            .unwrap()
    };
    // Only the dead link is there when the user marks it.
    m.unreadable = vec![warn(
        "dead_link",
        "The system cannot find the file specified. (os error 2)",
    )];
    m.invalidate_views();
    let key = row(&m, "dead_link").mark.unwrap();
    m.mark_intended(key.clone(), true, "row");
    // A later plan meets a second entry; the first now fails for another reason.
    m.unreadable = vec![
        warn("dead_link", "Access is denied. (os error 5)"),
        warn("locked", "Access is denied. (os error 5)"),
    ];
    m.invalidate_views();
    assert!(
        row(&m, "dead_link").intended,
        "the marked entry stays marked"
    );
    let locked = row(&m, "locked");
    assert!(!locked.intended && locked.in_worklist());
    assert!(bottom::counts_as_ready_problem(&locked));
    assert!(
        key.sentence.ends_with("textures/landscape/dead_link") && !key.sentence.contains(':'),
        "the stored mark names the entry below the project, not this PC's path: {key:?}"
    );
}

/// CN67 (Note FM: no report any more): DERIVE-NIF-SUGGEST is an engine Info; in the GUI it is a Warning row with no
/// fix, whose hover holds the suggested values. Other Info results of the last export stay off the list.
#[test]
fn derive_results_are_rows_with_the_values_on_hover() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    m.export_clicked();
    assert!(m.wait_idle(Duration::from_secs(120)));
    m.export.rows[0]
        .warnings
        .push(Warning::new(Code::DeriveNotConverted, "not converted"));
    m.export.rows[1].warnings.push(Warning::new(
        Code::DeriveNifSuggest,
        "suggested NIF values: glossiness 30.0, specular strength 1.0",
    ));
    m.invalidate_views();
    let row = row_of(&m, Code::DeriveNifSuggest);
    assert_eq!(row.level, Level::Warning);
    assert!(matches!(row.at, At::File(_)));
    assert_eq!(row.fix, None);
    assert_eq!(
        row.detail.as_deref(),
        Some("suggested NIF values: glossiness 30.0, specular strength 1.0")
    );
    assert!(!code_sentence(Code::DeriveNifSuggest).is_empty());
    assert!(!problems(&m)
        .iter()
        .any(|p| p.code == Some(Code::DeriveNotConverted)));
    let mut h = harness(m);
    h.run();
    let detail = "suggested NIF values: glossiness 30.0, specular strength 1.0";
    assert_eq!(
        h.query_all_by_label(detail).count(),
        0,
        "not shown until hovered"
    );
    h.get_by_label(code_sentence(Code::DeriveNifSuggest))
        .hover();
    h.run();
    h.run();
    assert!(
        h.query_all_by_label(detail).count() >= 1,
        "the hover shows the suggested values"
    );
}

/// One PBR set whose flat `_p` raises a CHK-PARALLAX check and nothing else (as `checks.rs`'s `pbr_wall`).
fn wall_with_a_check(dir: &std::path::Path) -> AppModel {
    use image::{ImageBuffer, Rgb};
    let r = dir.join("textures/test");
    std::fs::create_dir_all(&r).unwrap();
    ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, 128]))
        .save(r.join("wall.png"))
        .unwrap();
    ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, 128]))
        .save(r.join("wall_p.png"))
        .unwrap();
    ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 10, 200]))
        .save(r.join("wall_rmaos.png"))
        .unwrap();
    ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, 255]))
        .save(r.join("wall_n.png"))
        .unwrap();
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    let id = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.key.ends_with("wall"))
        .expect("the set")
        .id
        .clone();
    m.set_shader(&id, Some(engine::shader::Shader::Pbr.into()));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m
}

/// CL5/CL18 amended: a check row is drawn weak, not amber, and is no ready signal: with only a check row the set dot
/// is green and the project is clean.
#[test]
fn checks_are_not_amber_and_not_blocking() {
    let d = tempfile::tempdir().unwrap();
    let m = wall_with_a_check(d.path());
    let checks: Vec<_> = problems(&m)
        .iter()
        .filter(|p| p.level == Level::Check)
        .cloned()
        .collect();
    assert_eq!(checks.len(), 1, "{:?}", problems(&m));
    // Note FC1's "types set automatically" Info row is no problem either: it is the only other row.
    let others: Vec<_> = problems(&m)
        .iter()
        .filter(|p| p.level != Level::Check)
        .cloned()
        .collect();
    assert!(
        others
            .iter()
            .all(|p| p.level == Level::Info && p.text.contains("set automatically")),
        "the check is the only problem row: {others:?}"
    );
    assert!(others.iter().all(|p| !bottom::counts_as_ready_problem(p)));
    assert!(!bottom::counts_as_ready_problem(&checks[0]));
    let status = sdc_gui::ui::problems::status_of(Level::Check);
    assert_eq!(status, Status::Check);
    assert!(status.weak());
    let At::Texture(k) = &checks[0].at else {
        panic!("{:?}", checks[0].at)
    };
    let views = sdc_gui::model::sets::views(&m);
    let v = views
        .iter()
        .find(|v| v.members.contains(k))
        .expect("its set");
    assert!(bottom::set_ready(&m, v), "green set dot");
    assert!(m.export_is_clean(), "a check leaves the project clean");
    let mut h = harness(m);
    h.run();
    // The row's dot is a "check" dot, never a "warning" one.
    let sentence = checks[0].shown().to_string();
    let row = h.get_by_label(&sentence).rect();
    assert!(h
        .query_all_by_label("check")
        .any(|n| (n.rect().center().y - row.center().y).abs() < 8.0));
    assert!(!h
        .query_all_by_label("warning")
        .any(|n| (n.rect().center().y - row.center().y).abs() < 8.0));
}

/// CL18 amended: one count (the tab's), and checks are a `Checks` pill that toggles the filter (rule 6.5).
#[test]
fn problems_shows_one_count() {
    let d = tempfile::tempdir().unwrap();
    let m = wall_with_a_check(d.path());
    // Review E2: the label counts problems and notes apart.
    let label = bottom::tab_label(bottom::cached_tab_counts(&m));
    let mut h = harness(m);
    h.run();
    h.get_by_label(&label);
    assert!(
        h.query_all_by_label_contains("Checks ").next().is_none(),
        "no second count"
    );
    h.get_by_label(sdc_gui::ui::problems::CHECKS_PILL).click();
    h.run();
    assert_eq!(h.state().bottom.filter, Some(ProblemsFilter::Checks));
    h.get_by_label(sdc_gui::ui::problems::CHECKS_PILL).click();
    h.run();
    assert_eq!(h.state().bottom.filter, None);
}

fn nif(level: NifLevel, path: &str, text: &str, tab: NifTab) -> NifProblem {
    NifProblem {
        level,
        path: path.into(),
        text: text.into(),
        tab,
        field: None,
        shape: None,
        target: None,
        several: false,
    }
}

/// bug-163: a row tells its shape in front of the text; its mark does not, so a mark set before that still holds.
#[test]
fn a_nif_rows_mark_does_not_depend_on_its_shape() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let bare = nif(
        NifLevel::Warning,
        "meshes/a.nif",
        "slot 5 is empty",
        NifTab::Shader,
    );
    let mut shaped = bare.clone();
    shaped.shape = Some("Blade".into());
    let row = |m: &mut AppModel, p: NifProblem| {
        m.set_nif_problems(Arc::new(vec![p]));
        let rows = problems(m);
        let row = rows.iter().find(|p| matches!(p.at, At::Nif(_))).unwrap();
        (row.text.clone(), row.mark.clone())
    };
    let (old_text, old_mark) = row(&mut m, bare);
    let (text, mark) = row(&mut m, shaped);
    assert_eq!(old_text, "slot 5 is empty");
    assert_eq!(text, "Blade: slot 5 is empty");
    assert!(mark.is_some());
    assert_eq!(mark, old_mark);
}

/// Review R6: one mark covers the warning on every shape, and the row's button says so when more than one has it.
#[test]
fn a_nif_mark_button_says_it_covers_every_shape() {
    for several in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened(d.path());
        let mut p = nif(
            NifLevel::Warning,
            "meshes/a.nif",
            "slot 5 is empty",
            NifTab::Shader,
        );
        p.several = several;
        m.set_nif_problems(Arc::new(vec![p]));
        let rows = problems(&m);
        let row = rows.iter().find(|p| matches!(p.at, At::Nif(_))).unwrap();
        assert_eq!(
            row.detail.as_deref(),
            several.then_some(bottom::ONE_MARK_EVERY_SHAPE)
        );
        m.show_tab(sdc_gui::model::bottom::BottomTab::Problems);
        let mut h = harness(m);
        h.run();
        h.query_all_by_label_contains("Mark as intended: ")
            .find(|b| {
                let name = b.accesskit_node().label().unwrap_or_default();
                name.ends_with("slot 5 is empty")
            })
            .expect("the row's mark button")
            .hover();
        h.run();
        let said = h.query_by_label_contains(
            "stops counting against Ready. Undo brings it back. One mark covers",
        );
        assert_eq!(said.is_some(), several);
    }
}

/// NB-10 review 2 S2: a blocking row has no mark, so its hover speaks of none.
#[test]
fn a_blocking_nif_row_speaks_of_no_mark() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let mut p = nif(
        NifLevel::Blocks,
        "meshes/a.nif",
        "slot 5 is empty",
        NifTab::Shader,
    );
    p.several = true;
    m.set_nif_problems(Arc::new(vec![p]));
    let rows = problems(&m);
    let row = rows.iter().find(|p| matches!(p.at, At::Nif(_))).unwrap();
    assert_eq!(row.detail, None);
}

/// An Info row (here a NIF one) never takes "ready" away: the flagged counts do not move.
#[test]
fn info_rows_never_count_against_ready() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    let before = bottom::flagged(&m).ready_rows;
    let checks_before = bottom::flagged(&m).check_rows;
    let clean = m.export_is_clean();
    m.set_nif_problems(Arc::new(vec![nif(
        NifLevel::Info,
        "meshes/a.nif",
        "an info line",
        NifTab::Extra,
    )]));
    // The fixture's PACK-DEFAULTED notes are Info rows too (review E2): count the NIF one.
    let rows: Vec<_> = problems(&m)
        .iter()
        .filter(|p| p.level == Level::Info && matches!(p.at, bottom::At::Nif(_)))
        .cloned()
        .collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(!bottom::counts_as_ready_problem(&rows[0]));
    assert_eq!(bottom::flagged(&m).ready_rows, before);
    assert_eq!(
        bottom::flagged(&m).check_rows,
        checks_before,
        "an Info row is not a check"
    );
    assert_eq!(m.export_is_clean(), clean);
    // Fix round 1: the button names the tab in the panel's own words.
    let mut h = harness(m);
    h.run();
    h.get_by_label("Open the Extra data tab");
}

/// GD1 interface: NIF Blocks and Warning map to rows at `At::Nif` whose fix asks for the NIF tab; the same snapshot
/// again does not rebuild Problems.
#[test]
fn nif_problems_map_to_rows() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    let snap = Arc::new(vec![
        nif(
            NifLevel::Blocks,
            "meshes/a.nif",
            "a blocker",
            NifTab::Controllers,
        ),
        nif(
            NifLevel::Warning,
            "meshes/b.nif",
            "slot 5 is empty",
            NifTab::Shader,
        ),
    ]);
    m.set_nif_problems(snap.clone());
    let rows: Vec<_> = problems(&m)
        .iter()
        .filter(|p| matches!(p.at, At::Nif(_)))
        .cloned()
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].level, Level::Blocks);
    assert_eq!(rows[0].at, At::Nif("meshes/a.nif".into()));
    assert_eq!(
        rows[0].fix,
        Some(Fix::ShowNifTab(
            "meshes/a.nif".into(),
            NifTab::Controllers,
            None,
            None
        ))
    );
    assert_eq!(rows[1].level, Level::Warning);
    assert_eq!(rows[1].text, "slot 5 is empty");
    let builds = bottom::problems_builds(&m);
    m.set_nif_problems(snap);
    problems(&m);
    assert_eq!(bottom::problems_builds(&m), builds, "same Arc, no rebuild");
    let mut h = harness(m);
    h.run();
    h.get_by_label("Open the Shader tab").click();
    h.run();
    assert_eq!(
        h.state().nif_tab_request,
        Some(("meshes/b.nif".into(), NifTab::Shader, None, None))
    );
}

fn rock_id(m: &AppModel) -> (String, String) {
    let v = sdc_gui::model::sets::views(m);
    let v = v.iter().find(|v| v.key.ends_with("rock01")).unwrap();
    (v.id.clone(), v.key.clone())
}

/// P26: two features that can't both be on block; the row turns the second one off.
#[test]
fn a_feature_clash_offers_turn_it_off() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    let (id, _) = rock_id(&m);
    m.set_json_value(&id, "hair", Some(serde_json::json!(true)));
    m.set_json_value(&id, "glint_on", Some(serde_json::json!(true)));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let row = problems(&m)
        .iter()
        .find(|p| p.text.contains("can't both be on"))
        .cloned()
        .expect("the clash");
    assert_eq!(row.level, Level::Blocks);
    assert!(matches!(&row.fix, Some(Fix::FeatureClash(i, ..)) if *i == id));
    let mut h = harness(m);
    h.run();
    // Fix round 1: the set row keeps Go to set beside its fix.
    let name = format!("{id}: {}", row.shown());
    let y = h.get_by_label(&name).rect().center().y;
    assert!(h
        .query_all_by_label("Go to set")
        .any(|n| (n.rect().center().y - y).abs() < 8.0));
    h.get_by_label("Turn off glint").click();
    idle(&mut h);
    assert!(!problems(h.state())
        .iter()
        .any(|p| p.text.contains("can't both be on")));
}

/// Owner ruling 2026-11-04 (supersedes FC3's one-click P26 fix in part): the clash row offers both features, neither
/// a default, and each button turns off only its own feature, in one undo step.
#[test]
fn a_feature_clash_offers_both_features_and_each_turns_off_only_its_own() {
    let on = |m: &AppModel, id: &str, key: &str| {
        sdc_gui::model::sets::views(m)
            .iter()
            .find(|v| v.id == id)
            .and_then(|v| v.settings.get(key).cloned())
    };
    for (pick, other) in [("hair", "emissive"), ("emissive", "hair")] {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_ready(d.path());
        let (id, _) = rock_id(&m);
        // Two hand edits, the clicked feature possibly last: the click must not join its step.
        m.set_json_value(&id, "hair", Some(serde_json::json!(true)));
        m.set_json_value(&id, "emissive", Some(serde_json::json!(true)));
        assert!(m.wait_idle(Duration::from_secs(60)));
        let row = problems(&m)
            .iter()
            .find(|p| p.text.contains("can't both be on"))
            .cloned()
            .expect("the clash");
        let mut h = harness(m);
        h.run();
        let y = h
            .get_by_label(&format!("{id}: {}", row.shown()))
            .rect()
            .center()
            .y;
        let x_of = |f: &str| {
            h.query_all_by_label(&format!("Turn off {f}"))
                .find(|n| (n.rect().center().y - y).abs() < 8.0)
                .unwrap_or_else(|| panic!("the row offers Turn off {f}"))
                .rect()
                .center()
                .x
        };
        // The buttons read in the sentence's order ("X and Y can't both be on").
        let at = |f: &str| row.text.find(f).expect("the sentence names both");
        let (first, second) = match at("hair") < at("emissive") {
            true => ("hair", "emissive"),
            false => ("emissive", "hair"),
        };
        assert!(x_of(first) < x_of(second), "Turn off {first} comes first");
        h.get_by_label(&format!("Turn off {pick}")).click();
        idle(&mut h);
        let m = h.state_mut();
        assert_eq!(on(m, &id, pick), Some(serde_json::json!(false)), "{pick}");
        assert_eq!(on(m, &id, other), Some(serde_json::json!(true)), "{other}");
        assert_eq!(m.undo_label(), Some(&*format!("Turn off {pick}")));
        m.undo();
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!(on(m, &id, pick), Some(serde_json::json!(true)), "one step");
    }
}

/// Note TA7: Subsurface is either key, so its clash button removes Foliage in the same step. With an `_s` the explicit
/// off stays (AJ8).
#[test]
fn turn_off_subsurface_also_removes_foliage_in_one_step() {
    for has_s in [false, true] {
        let d = tempfile::tempdir().unwrap();
        if has_s {
            let dir = mod_folder(d.path()).join("landscape");
            image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgb([200u8, 100, 50]))
                .save(dir.join("rock01_s.png"))
                .unwrap();
        }
        let mut m = pbr_ready(d.path());
        let (id, _) = rock_id(&m);
        for key in ["subsurface", "subsurface_foliage", "hair"] {
            m.set_json_value(&id, key, Some(serde_json::json!(true)));
        }
        assert!(m.wait_idle(Duration::from_secs(60)));
        let keys = |m: &AppModel| {
            let views = sdc_gui::model::sets::views(m);
            let v = views.iter().find(|v| v.id == id).unwrap();
            ["subsurface", "subsurface_foliage"].map(|k| v.settings.get(k).cloned())
        };
        let mut h = harness(m);
        h.run();
        h.get_by_label("Turn off subsurface").click();
        idle(&mut h);
        let m = h.state_mut();
        assert_eq!(keys(m), [Some(serde_json::json!(false)), None], "{has_s}");
        assert_eq!(m.undo_label(), Some("Turn off subsurface"));
        m.undo();
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!(keys(m), [true, true].map(|v| Some(serde_json::json!(v))));
    }
}

/// Note TA7: a hand-written table under the Foliage switch is not that switch, so turning Subsurface off keeps it.
#[test]
fn turn_off_subsurface_keeps_a_hand_written_table() {
    const TABLE: &str = "subsurface_foliage = { tint = [0.2, 0.4, 0.1] }";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    let (id, _) = rock_id(&m);
    for key in ["subsurface", "hair"] {
        m.set_json_value(&id, key, Some(serde_json::json!(true)));
    }
    assert!(m.save().is_ok());
    let file = m.root.clone().unwrap().join("sdc-project.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let hand = text.replacen(
        "subsurface = true",
        &format!("subsurface = true\n{TABLE}"),
        1,
    );
    assert_ne!(hand, text);
    std::fs::write(&file, hand).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let on = |m: &AppModel| {
        let views = sdc_gui::model::sets::views(m);
        let v = views.iter().find(|v| v.id == id).unwrap();
        v.settings.get("subsurface").cloned()
    };
    let mut h = harness(m);
    h.run();
    h.get_by_label("Turn off subsurface").click();
    idle(&mut h);
    let m = h.state_mut();
    assert_eq!(on(m), Some(serde_json::json!(false)));
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(on(m), Some(serde_json::json!(true)), "one step");
    m.redo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m.save().is_ok());
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(on(m), Some(serde_json::json!(false)));
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains(TABLE), "{saved}");
}

#[test]
fn fix_path_on_a_key_less_set_opens_that_set_and_its_field() {
    use sdc_gui::model::pbr_export::export_blocks;
    use sdc_gui::model::{Selection, SetTarget};
    let d = tempfile::tempdir().unwrap();
    let mut m = key_less_json_sets(d.path());
    let id = "landscape/other";
    m.set_json_value(id, "rename", Some(serde_json::json!("..\\name")));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let blocks = export_blocks(&m);
    let issue = blocks
        .iter()
        .find(|b| b.set_id == id && b.text.contains("rename:"))
        .expect("the second borrower's rename issue");
    assert!(issue.set_key.is_empty());
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| {
            let set = At::Set {
                key: String::new(),
                id: id.into(),
            };
            p.at == set && p.text == issue.text
        })
        .expect("the target's issue in unfiltered Problems");
    assert_eq!(
        row.fix,
        Some(Fix::FixPath(SetTarget::Id(id.into()), "rename".into()))
    );
    m.select_target(SetTarget::Id("landscape/empty".into()));
    let mut h = harness(m);
    h.run();
    // Leave the editor on Also export, then expand a real texture under Problems.
    h.get_by_label("Also export").scroll_to_me();
    h.run();
    h.get_by_label("Also export").click();
    h.run();
    assert!(h.query_by_label("Advanced TruePBR settings").is_none());
    h.get_by_label("All sets in this project");
    let texture = "landscape/rock01.png";
    h.state_mut().expand(texture);
    h.run();
    assert_eq!(h.state().expanded.as_deref(), Some(texture));
    assert_eq!(h.query_all_by_label("Fix path").count(), 1);
    h.get_by_label("Fix path").scroll_to_me();
    h.run();
    h.get_by_label("Fix path").click();
    for _ in 0..4 {
        h.run();
    }
    assert_eq!(h.state().selection, Selection::SetId(id.into()));
    assert!(h.state().expanded.is_none());
    assert_eq!(h.state().centre_tab, sdc_gui::model::CentreTab::Selection);
    h.get_by_label("Advanced TruePBR settings");
    let focused = h
        .query_all_by_role(egui::accesskit::Role::TextInput)
        .find(|n| n.accesskit_node().is_focused())
        .expect("a focused text field");
    assert_eq!(
        focused.accesskit_node().value().as_deref(),
        Some("..\\name")
    );
}

#[test]
fn fix_path_on_a_match_leaves_a_collapsed_landscape_panel_closed() {
    use sdc_gui::ui::cs_pbr::PGP_PANEL;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    let (id, key) = rock_id(&m);
    let bad = r"..\bad-match";
    m.set_json_value(&id, "match1", Some(serde_json::json!(bad)));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(problems(&m)
        .iter()
        .any(|p| p.text.contains("match1:") && matches!(p.fix, Some(Fix::FixPath(..)))));
    m.select_set(&key);
    let mut h = harness(m);
    h.run();
    const INSIDE: &str = "Advanced TruePBR settings";
    h.get_by_label(PGP_PANEL).scroll_to_me();
    h.run();
    h.get_by_label(INSIDE);
    h.get_by_label(PGP_PANEL).click();
    h.run();
    assert!(h.query_by_label(INSIDE).is_none(), "premise: collapsed");
    h.get_by_label("Fix path").scroll_to_me();
    h.run();
    h.get_by_label("Fix path").click();
    for _ in 0..4 {
        h.run();
    }
    assert!(h
        .query_all_by_role(egui::accesskit::Role::TextInput)
        .any(|n| n.accesskit_node().is_focused()
            && n.accesskit_node().value().as_deref() == Some(bad)));
    assert!(h.query_by_label(INSIDE).is_none(), "the match is above it");
}

/// P13: a path that blocks goes to its set and focuses the field that holds it.
#[test]
fn a_path_blocker_offers_fix_path() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    let (id, key) = rock_id(&m);
    m.set_json_value(&id, "rename", Some(serde_json::json!("..\\name")));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let row = problems(&m)
        .iter()
        .find(|p| p.text.contains("rename:"))
        .cloned()
        .expect("the rename blocker");
    assert_eq!(
        row.fix,
        Some(Fix::FixPath(
            sdc_gui::model::SetTarget::Key(key.clone()),
            "rename".into()
        ))
    );
    let mut h = harness(m);
    h.run();
    h.get_by_label("Fix path").click();
    for _ in 0..4 {
        h.run();
    }
    assert!(
        matches!(&h.state().selection, sdc_gui::model::Selection::Set(k) if *k == key),
        "the set is selected"
    );
    let focused = h
        .query_all_by_role(egui::accesskit::Role::TextInput)
        .find(|n| n.accesskit_node().is_focused())
        .expect("a focused text field");
    assert_eq!(
        focused.accesskit_node().value().as_deref(),
        Some("..\\name")
    );
    // Fix round 1: the request is one-shot, so the group it opened can be collapsed again and stays collapsed.
    h.get_by_label("Advanced TruePBR settings").click();
    for _ in 0..4 {
        h.run();
    }
    assert!(
        !h.query_all_by_role(egui::accesskit::Role::TextInput)
            .any(|n| n.accesskit_node().value().as_deref() == Some("..\\name")),
        "the Advanced group collapsed"
    );
}

/// Fix round 1: a slot path has no box to focus (the JSON editor holds it), so its row offers Go to set, not Fix path.
#[test]
fn a_slot_path_blocker_goes_to_its_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    let (id, key) = rock_id(&m);
    m.set_json_value(&id, "slot1", Some(serde_json::json!("..\\up.dds")));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let row = problems(&m)
        .iter()
        .find(|p| p.text.contains("slot1"))
        .cloned()
        .unwrap_or_else(|| panic!("the slot1 blocker: {:?}", problems(&m)));
    assert_eq!(row.fix, None);
    let mut h = harness(m);
    h.run();
    assert!(h.query_by_label("Fix path").is_none());
    let y = h
        .get_by_label(&format!("{id}: {}", row.shown()))
        .rect()
        .center()
        .y;
    h.query_all_by_label("Go to set")
        .find(|n| (n.rect().center().y - y).abs() < 8.0)
        .expect("Go to set on the slot row")
        .click();
    h.run();
    assert!(
        matches!(&h.state().selection, sdc_gui::model::Selection::Set(k) if *k == key),
        "the set is selected"
    );
}

/// The owner-style fixture of Note FM35: `leaf.png` (half opaque, half clear: a varying alpha no mesh covers) with its
/// sub-type decided, so the alpha is the one open question.
fn leaf_asks_its_alpha(dir: &std::path::Path) -> AppModel {
    let mut m = opened(dir);
    m.decide(
        "landscape/leaf.png",
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::Diffuse),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    m
}

const LEAF: &str = "landscape/leaf.png";
const LEAF_LINE: &str = "Alpha: Cutout (proposed) — confirm";

/// Note FM35: the alpha question is one Problems row that names the type its dropdown opens on. Without a mesh the
/// source is the engine's proposal; the dropdown, not a Decide… menu, is the control.
#[test]
fn the_problems_row_names_the_type() {
    let d = tempfile::tempdir().unwrap();
    let m = leaf_asks_its_alpha(d.path());
    let row = problems(&m)
        .iter()
        .find(|p| p.at == At::Texture(LEAF.into()) && p.level == Level::Decide)
        .cloned()
        .expect("leaf's Decide row");
    assert_eq!(row.text, LEAF_LINE);
    let mut h = harness(m);
    h.run();
    h.get_by_label(&format!("{LEAF}: {LEAF_LINE}"));
    h.get_by_label("Problems alpha type: Cutout");
    assert!(h.query_by_label("Decide…").is_none());
}

/// Note FM35: the three lines the alpha question used to take (the Undecided sentence, the "carries data the format
/// would drop" acknowledgement and its button) are the one row, and the texture panel has one dropdown (Note HI13).
#[test]
fn one_line_replaces_the_three_alpha_lines() {
    let d = tempfile::tempdir().unwrap();
    let mut m = leaf_asks_its_alpha(d.path());
    // The engine still raises the loss code against the default `remove`; it is the same question.
    let item = m.item(LEAF).unwrap();
    assert!(
        item.warnings.iter().any(|w| w.code == Code::LossAlphaData),
        "{:?}",
        item.warnings
    );
    assert_eq!(item.decisions, vec![Decision::AlphaMeaning]);
    m.select_item(LEAF);
    let mut h = harness(m);
    h.run();
    h.run();
    let gone = [
        "carries data the format would drop",
        "alpha that is not fully opaque would be discarded",
        "What does the alpha channel mean?",
        "Undecided: what its alpha means",
    ];
    // egui 0.37 copies a hover text into the name of a widget that has none (the engine's message is in a hover); only
    // shown text counts.
    for g in gone {
        assert_eq!(shown_containing(&h, g).len(), 0, "{g}");
    }
    // (odd.png's own row keeps its Acknowledge; leaf's has none.)
    for l in [
        "Drop the alpha anyway",
        "Drop the alpha anyway for this texture",
        "Acknowledge for this texture",
    ] {
        assert_eq!(h.query_all_by_label(l).count(), 0, "{l}");
    }
    // The row says it (the panel's box asks it as an Alpha row, Note HI13); the row's hover keeps the code.
    // Exactly one line says it; the row itself is also named "landscape/leaf.png: Alpha: …".
    let lines: Vec<_> = h
        .query_all_by_label_contains(LEAF_LINE)
        .filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Label)
        .map(|n| n.rect())
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    // Final review (GUI M5): one dropdown each, with distinct names.
    assert_eq!(h.query_all_by_label("Alpha type: Cutout").count(), 1);
    assert_eq!(
        h.query_all_by_label("Problems alpha type: Cutout").count(),
        1
    );
    let row = problems(h.state())
        .iter()
        .find(|p| p.at == At::Texture(LEAF.into()) && p.level == Level::Decide)
        .cloned()
        .unwrap();
    assert_eq!(row.codes_text().as_deref(), Some("LOSS-ALPHA-DATA"));
    // Positive control for the "gone" lines: the engine's message is in the leaf tile's hover; hovered, it shows, and
    // the same query finds it. The tile to hover is found by its file name in the Textures column; the tile's node
    // carries the message too (checked below), but `shown_containing` leaves such a copied node out.
    let g = "alpha that is not fully opaque would be discarded";
    let column =
        sdc_gui::ui::panel_ids::panel_rect(&h.ctx, "textures").expect("the Textures column");
    let name = h.state().item(LEAF).unwrap().name.clone();
    let at = h
        .query_all_by_label(&name)
        .map(|n| n.rect())
        .find(|r| column.contains_rect(*r))
        .unwrap_or_else(|| panic!("the {name} tile, whose hover says {g:?}"))
        .center();
    // Ruling 3d-F-9: a screen reader gets the hover without hovering: the tile's node carries the hover's lines (its
    // key first, then the warning) as its name and its description, as egui's own hover copy did.
    let tile = h
        .query_all(
            egui_kittest::kittest::by()
                .predicate(|n| n.description().is_some_and(|d| d.contains(g))),
        )
        .find(|n| column.contains_rect(n.rect()))
        .unwrap_or_else(|| panic!("a Textures node whose description says {g:?}"));
    let tile_name = tile.accesskit_node().label().unwrap_or_default();
    assert!(
        tile_name.starts_with(LEAF) && tile_name.contains(g),
        "{tile_name:?}"
    );
    h.hover_at(at);
    h.run();
    h.run();
    assert_eq!(shown_containing(&h, g).len(), 1, "{g} on hover");
}

/// Note HI7: a Problems row lays out right to left; its Confirm still reads after the dropdown.
#[test]
fn problems_confirm_reads_after_its_dropdown() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(leaf_asks_its_alpha(d.path()));
    h.run();
    let dropdown = h.get_by_label("Problems alpha type: Cutout").rect();
    let confirm = h.get_by_label("Problems confirm alpha").rect();
    assert!(
        confirm.min.x > dropdown.max.x,
        "Confirm {confirm:?} before the dropdown {dropdown:?}"
    );
    assert!(
        (confirm.center().y - dropdown.center().y).abs() < 4.0,
        "one line"
    );
}

/// Note FM35: a type picked in the dropdown is the write the five buttons made (`alpha.policy` in the texture's own
/// entry, nothing in `allow`), from the row and from the texture panel alike; the dropdown opens on the proposal.
#[test]
fn picking_a_type_in_the_row_writes_what_the_old_buttons_wrote() {
    let d = tempfile::tempdir().unwrap();
    let m = leaf_asks_its_alpha(d.path());
    let mut h = harness(m);
    h.run();
    pick_alpha(&mut h, "Problems", "Cutout", "Blend");
    idle(&mut h);
    let doc = h.state().project.as_ref().unwrap();
    assert_eq!(
        doc.file_value(LEAF, "alpha.policy"),
        Some(serde_json::json!("blend"))
    );
    assert!(doc.allow(LEAF).is_empty());
    assert!(!problems(h.state())
        .iter()
        .any(|p| p.at == At::Texture(LEAF.into()) && p.level == Level::Decide));
}

/// Note FM35: a texture a mesh decided is Ready, not asked. Note HR2: a mesh `remove` is written into the project at
/// once like any mesh verdict (`auto_record`), so the panel's Alpha row is the one dropdown, on `Remove`. (The
/// `mesh:alpha` hint text is pinned in `fields.rs`.)
#[test]
fn a_mesh_remove_is_recorded_and_not_asked() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.decide(
        LEAF,
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::Diffuse),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m
        .item(LEAF)
        .unwrap()
        .decisions
        .contains(&Decision::AlphaMeaning));
    let no_alpha = engine::shader::MeshAlpha {
        blend: false,
        test: false,
        threshold: 0,
    };
    m.mesh_alpha = [("textures/landscape/leaf".to_string(), vec![no_alpha])].into();
    m.scan_store_unsettled = true;
    m.replan();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let item = m.item(LEAF).unwrap();
    let j = item.job.as_ref().unwrap();
    assert_eq!(
        (
            j.profile.alpha.policy,
            j.provenance["alpha.policy"].to_string()
        ),
        (
            engine::config::AlphaPolicy::Remove,
            "project_file".to_string()
        )
    );
    assert!(item.decisions.is_empty(), "{:?}", item.decisions);
    m.select_item(LEAF);
    open_texture_groups(&mut m); // groups default to closed; this test reads rows inside them
    let mut h = harness(m);
    h.run();
    h.run();
    assert!(!problems(h.state())
        .iter()
        .any(|p| p.at == At::Texture(LEAF.into()) && p.level == Level::Decide));
    // The Alpha row's dropdown is on the mesh's type.
    assert!(h
        .query_all_by_role(egui::accesskit::Role::ComboBox)
        .any(|n| n.accesskit_node().value().as_deref() == Some("Remove")));
}

/// Note JI6: a project with a `[files]` entry for the cs-only `_rmaos` (and, with `extra`, one for a file no mode has),
/// planned in vanilla.
fn vanilla_with_unmatched(d: &std::path::Path, extra: bool) -> AppModel {
    let mut m = opened(d);
    m.set_field(
        "landscape/rock01_rmaos",
        "alpha.threshold",
        serde_json::json!(90),
    );
    if extra {
        m.set_field("missing/ghost", "alpha.threshold", serde_json::json!(90));
    }
    m.set_target(engine::config::Target::Vanilla);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m
}

fn file_keys(m: &AppModel) -> Vec<String> {
    m.project.as_ref().unwrap().file_keys()
}

/// The unmatched row is an Info row, near the list's end: scroll the Problems list to its bottom, as a user would.
fn scroll_to_end(h: &mut Harness<'static, AppModel>) {
    let panel = support::panel(&h.ctx, "bottom");
    h.hover_at(panel.center());
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -5000.0),
        source: egui::MouseWheelSource::Wheel,
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(30);
}

/// Moved from the drawer's tests (Note JI6): the model lists the entry and removes it.
#[test]
fn unmatched_entries_are_listed_and_removable() {
    let d = tempfile::tempdir().unwrap();
    let mut m = vanilla_with_unmatched(d.path(), false);
    assert_eq!(m.unmatched_keys, vec!["landscape/rock01_rmaos".to_string()]);
    m.remove_unmatched_keys(&["landscape/rock01_rmaos".to_string()]);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m.unmatched_keys.is_empty());
    assert!(!file_keys(&m).contains(&"landscape/rock01_rmaos".to_string()));
}

/// Note JI6: the unmatched entries are one Info row of the project, worded for the mode they were checked in.
#[test]
fn unmatched_entries_show_as_one_info_row() {
    let d = tempfile::tempdir().unwrap();
    let m = vanilla_with_unmatched(d.path(), false);
    let rows = problems(&m);
    let r: Vec<_> = rows
        .iter()
        .filter(|p| p.code == Some(Code::CfgFileUnmatched))
        .collect();
    assert_eq!(r.len(), 1, "{rows:?}");
    assert_eq!(r[0].level, Level::Info);
    assert_eq!(r[0].at, At::Project);
    assert_eq!(
        r[0].text,
        "1 saved setting names no file in this mode (vanilla)"
    );
    assert_eq!(r[0].detail.as_deref(), Some("landscape/rock01_rmaos"));
    assert!(!bottom::counts_as_ready_problem(r[0]));
}

/// Note JI6: `Entries ▾` lists each entry with its own Remove, one undo step.
#[test]
fn the_entries_menu_removes_one_entry() {
    let d = tempfile::tempdir().unwrap();
    let m = vanilla_with_unmatched(d.path(), true);
    let mut h = harness(m);
    h.run();
    scroll_to_end(&mut h);
    h.get_by_label("Project: 2 saved settings name no file in this mode (vanilla)");
    h.get_by_label("Entries ▾").click();
    h.run();
    h.get_by_label("Remove missing/ghost").click();
    // The frame that takes the click makes the edit and closes the menu.
    h.run_steps(2);
    assert!(h.query_by_label("Remove landscape/rock01_rmaos").is_none());
    // Before its plan lands the row still carries both entries; the menu lists only those still in `[files]`.
    assert_eq!(h.state().unmatched_keys.len(), 2);
    h.get_by_label("Entries ▾").click();
    h.run_steps(2);
    assert!(h.query_by_label("Remove missing/ghost").is_none());
    h.get_by_label("Remove landscape/rock01_rmaos");
    idle(&mut h);
    let m = h.state();
    assert!(!file_keys(m).contains(&"missing/ghost".to_string()));
    assert!(file_keys(m).contains(&"landscape/rock01_rmaos".to_string()));
    assert_eq!(m.undo_label(), Some("Remove entry"));
    assert_eq!(m.unmatched_keys, vec!["landscape/rock01_rmaos".to_string()]);
}

/// Note JI6: `Remove all` names every entry on hover and removes them in one undo step.
#[test]
fn remove_all_drops_every_entry_in_one_step() {
    let d = tempfile::tempdir().unwrap();
    let m = vanilla_with_unmatched(d.path(), true);
    let mut h = harness(m);
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.run();
    scroll_to_end(&mut h);
    let all = h.get_by_role_and_label(egui::accesskit::Role::Button, "Remove all");
    assert!(!all.accesskit_node().is_disabled());
    h.hover_at(all.rect().center());
    h.run_steps(4);
    // A label's text is its AccessKit value.
    let tip: Vec<String> = h
        .query_all_by_label_contains("Removes these [files] entries: ")
        .filter_map(|n| n.accesskit_node().value())
        .collect();
    assert_eq!(tip.len(), 1, "{tip:?}");
    assert!(tip[0].contains("landscape/rock01_rmaos") && tip[0].contains("missing/ghost"));
    h.get_by_label("Remove all").click();
    h.run_steps(2);
    idle(&mut h);
    let m = h.state_mut();
    for k in ["landscape/rock01_rmaos", "missing/ghost"] {
        assert!(!file_keys(m).contains(&k.to_string()), "{k}");
    }
    assert_eq!(m.undo_label(), Some("Remove 2 entries"));
    assert!(m.unmatched_keys.is_empty());
    assert!(!problems(m)
        .iter()
        .any(|p| p.code == Some(Code::CfgFileUnmatched)));
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    for k in ["landscape/rock01_rmaos", "missing/ghost"] {
        assert!(
            file_keys(m).contains(&k.to_string()),
            "one undo restores {k}"
        );
    }
    // The row comes back with the undo's plan (not a stale cached list).
    let row = row_of(m, Code::CfgFileUnmatched);
    assert_eq!(
        row.text,
        "2 saved settings name no file in this mode (vanilla)"
    );
    let detail = row.detail.unwrap_or_default();
    assert!(detail.contains("landscape/rock01_rmaos") && detail.contains("missing/ghost"));
}

/// Note JI6 (ruling 3.3): with no `target` in sdc.toml the preset's mode decides, so `Remove all` is on, not waiting
/// for a mode change that never comes.
#[test]
fn remove_all_works_without_a_target_key() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field("missing/ghost", "alpha.threshold", serde_json::json!(90));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.project.as_ref().unwrap().target(), None);
    let mut h = harness(m);
    h.run();
    scroll_to_end(&mut h);
    h.get_by_label("Project: 1 saved setting names no file in this mode (cs)");
    let all = h.get_by_role_and_label(egui::accesskit::Role::Button, "Remove all");
    assert!(!all.accesskit_node().is_disabled());
}

/// Review Focus 5, Note JI6: the row was checked in the last full plan's mode. While the project's mode differs (a
/// plan for the new mode is out), Remove all is off and says so; each entry's Remove waits for the plan (Note FS1).
#[test]
fn remove_all_waits_while_the_mode_differs() {
    let d = tempfile::tempdir().unwrap();
    let mut m = vanilla_with_unmatched(d.path(), true);
    m.set_target(engine::config::Target::Cs);
    assert!(m.full_plan_pending());
    let mut h = harness(m);
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.run_steps(2);
    scroll_to_end(&mut h);
    h.get_by_label("Project: 2 saved settings name no file in this mode (vanilla)");
    let all = h.get_by_role_and_label(egui::accesskit::Role::Button, "Remove all");
    assert!(all.accesskit_node().is_disabled());
    h.hover_at(all.rect().center());
    h.run_steps(4);
    assert_eq!(
        h.query_all_by_label("Checked in vanilla; the project is now cs. Wait for the plan.")
            .count(),
        1
    );
    h.get_by_label("Entries ▾").click();
    h.run_steps(2);
    let one = h.get_by_label("Remove missing/ghost");
    assert!(one.accesskit_node().is_disabled(), "it waits for the plan");
    h.hover_at(one.rect().center());
    h.run_steps(4);
    h.get_by_label("Wait for the plan to finish");
    // The menu button closes its menu again.
    h.get_by_label("Entries ▾").click();
    h.run_steps(2);
    assert!(h.query_by_label("Remove missing/ghost").is_none());
    // The plan for cs lands: rock01's `_rmaos` is a file there.
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run_steps(4);
    scroll_to_end(&mut h);
    h.get_by_label("Project: 1 saved setting names no file in this mode (cs)");
    let all = h.get_by_role_and_label(egui::accesskit::Role::Button, "Remove all");
    assert!(!all.accesskit_node().is_disabled());
    h.get_by_label("Entries ▾").click();
    h.run_steps(2);
    assert!(!h
        .get_by_label("Remove missing/ghost")
        .accesskit_node()
        .is_disabled());
}

fn no_tooltip_delay(h: &mut Harness<'static, AppModel>) {
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
}

/// Note JI6, FB8: the row's kind has a name in Kinds ▾, and no code text reaches the screen.
#[test]
fn the_unmatched_kind_has_a_name() {
    let d = tempfile::tempdir().unwrap();
    let m = vanilla_with_unmatched(d.path(), false);
    let mut h = harness(m);
    h.run();
    h.get_by_label("Kinds ▾").click();
    h.run();
    h.get_by_label("Unmatched [files] entries (1)");
    assert_eq!(
        h.query_all_by_label_contains("CFG-FILE-UNMATCHED").count(),
        0
    );
}

/// Note JI6: a read-only sdc.toml turns Remove all off with its reason. One that isn't TOML leaves a document with no
/// entries, so `Entries ▾` offers no Remove at all.
#[test]
fn a_read_only_project_offers_no_removal() {
    let d = tempfile::tempdir().unwrap();
    let mut m = vanilla_with_unmatched(d.path(), true);
    let p = m.project.as_mut().unwrap();
    std::fs::write(p.path(), "target = [\n").unwrap();
    p.reload();
    let why = m.toml_read_only_reason().expect("read-only");
    let mut h = harness(m);
    no_tooltip_delay(&mut h);
    h.run();
    scroll_to_end(&mut h);
    h.get_by_label("Project: 2 saved settings name no file in this mode (vanilla)");
    let all = h.get_by_role_and_label(egui::accesskit::Role::Button, "Remove all");
    assert!(all.accesskit_node().is_disabled());
    h.hover_at(all.rect().center());
    h.run_steps(4);
    h.get_by_label(&why);
    // Final review I4: the document lists no entry, so `Entries ▾` is off too, with the same reason.
    let entries = h.get_by_role_and_label(egui::accesskit::Role::Button, "Entries ▾");
    assert!(entries.accesskit_node().is_disabled(), "Entries ▾ is off");
    h.hover_at(entries.rect().center());
    h.run_steps(4);
    assert!(
        h.query_all_by_label(&why).count() > 0,
        "Entries ▾'s hover gives the reason"
    );
    h.get_by_label("Entries ▾").click();
    h.run_steps(2);
    for k in ["landscape/rock01_rmaos", "missing/ghost"] {
        assert!(
            h.query_by_label(&format!("Remove {k}")).is_none(),
            "{k} is offered"
        );
    }
}

/// The plan messages parked by `hold_plan_results`, once this edit's partial and full plan are there: (partials, the
/// rest). An older edit's partial can land late, after `wait_idle`.
fn held(
    m: &mut AppModel,
) -> (
    Vec<sdc_gui::worker::WorkerMsg>,
    Vec<sdc_gui::worker::WorkerMsg>,
) {
    use sdc_gui::worker::WorkerMsg;
    let end = std::time::Instant::now() + Duration::from_secs(60);
    let mut got = vec![];
    loop {
        m.poll();
        got.extend(m.take_held());
        let partial = got
            .iter()
            .any(|x| matches!(x, WorkerMsg::Partial { seq, .. } if *seq == m.edit_seq));
        let planned = got.iter().any(
            |x| matches!(x, WorkerMsg::Planned { generation, .. } if *generation == m.generation()),
        );
        if partial && planned {
            return got
                .into_iter()
                .partition(|x| matches!(x, WorkerMsg::Partial { .. }));
        }
        assert!(
            std::time::Instant::now() < end,
            "plan messages did not arrive"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Ruling 3.3: Remove all waits for the full plan, the only one that replaces the entries, even once an edit's
/// partial is shown and the other fixes work again.
#[test]
fn remove_all_waits_for_the_full_plan_behind_a_partial() {
    let d = tempfile::tempdir().unwrap();
    let mut m = vanilla_with_unmatched(d.path(), true);
    m.hold_plan_results = true;
    m.set_field(
        "landscape/rock01.png",
        "alpha.threshold",
        serde_json::json!(80),
    );
    let (partials, _full) = held(&mut m);
    for x in partials {
        m.handle_held(x);
    }
    m.poll();
    assert!(m.fix_off().is_none(), "the partial is shown");
    assert!(m.full_plan_pending());
    let mut h = harness(m);
    no_tooltip_delay(&mut h);
    h.run_steps(2);
    scroll_to_end(&mut h);
    let all = h.get_by_role_and_label(egui::accesskit::Role::Button, "Remove all");
    assert!(all.accesskit_node().is_disabled());
    h.hover_at(all.rect().center());
    h.run_steps(4);
    h.get_by_label("Wait for the plan to finish");
    h.get_by_label("Entries ▾").click();
    h.run_steps(2);
    assert!(!h
        .get_by_label("Remove missing/ghost")
        .accesskit_node()
        .is_disabled());
}

/// The texture panel of `key`, groups closed as the app starts them, the Problems drawer shut.
fn panel_harness(mut m: AppModel, key: &str) -> Harness<'static, AppModel> {
    m.select_item(key);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h
}

/// Note NS7: a blocking code the Undecided card names (`also`, with a panel field) marks that field's group and offers
/// Go to, which does what a Problems row's Go to does: opens the group and focuses the field.
#[test]
fn a_blocking_alpha_exact_off_m_marks_compression_and_goes_to_the_a_tick() {
    const ROCK: &str = "landscape/rock01.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    m.set_field(ROCK, "subtype", serde_json::json!("complex_material"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    // An opaque source keeps the engine's alpha-0 exemption (`complex_alpha_zero`) unless the alpha is removed.
    m.set_field(ROCK, "alpha.policy", serde_json::json!("remove"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_field(ROCK, "alpha.exact_opaque", serde_json::json!(false));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let row = problems(&m)
        .iter()
        .find(|p| p.at == At::Texture(ROCK.into()) && p.level == Level::Decide)
        .cloned()
        .unwrap_or_else(|| panic!("fixture: a Decide row: {:?}", problems(&m)));
    assert!(
        row.also.contains(&Code::AlphaExactOffM),
        "fixture: it names ALPHA-EXACT-OFF-M: {row:?}"
    );
    let mut h = panel_harness(m, ROCK);
    // The group starts closed (no forced fill), so the click has a group to open.
    // The first draw opened the marked group (LQ5); the user's click closes it, so the Go to has a group to open.
    h.get_by_label_contains("Compression, expanded").click();
    h.run_steps(3);
    let closed = h
        .query_by_label_contains("Compression, collapsed")
        .is_some();
    // The dot is the red blocker dot, not the amber one (LQ3): its AccessKit label is the status.
    let red = h.query_all_by_label("blocks export").count();
    let button = h.query_by_label("Go to Channel guard A").is_some();
    assert_eq!(
        (closed, red, button),
        (true, 1, true),
        "(closed, red dots, button)"
    );
    h.get_by_label("Go to Channel guard A").click();
    h.run_steps(3);
    assert!(h
        .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Channel guard A")
        .is_focused());
}

/// Note NS7 and LQ2: a plan wait locks the answers, not Go to.
#[test]
fn go_to_stays_clickable_while_the_answers_wait_for_the_plan() {
    const ROCK: &str = "landscape/rock01.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    for (f, v) in [
        ("subtype", serde_json::json!("complex_material")),
        ("alpha.policy", serde_json::json!("remove")),
        ("alpha.exact_opaque", serde_json::json!(false)),
    ] {
        m.set_field(ROCK, f, v);
        assert!(m.wait_idle(Duration::from_secs(60)));
    }
    m.hold_plan_results = true;
    m.set_field(ROCK, "encoder.channel_guard.r", serde_json::json!(true));
    assert!(m.plan_wait(), "fixture: the plan is pending");
    let h = panel_harness(m, ROCK);
    let go = h.get_by_role_and_label(egui::accesskit::Role::Button, "Go to Channel guard A");
    assert!(!go.accesskit_node().is_disabled());
}

/// Note FM35: the alpha question answers LOSS-ALPHA-DATA, so its Decide row's `also` gives no "Go to Format".
#[test]
fn the_alpha_question_card_offers_no_go_to_format() {
    let d = tempfile::tempdir().unwrap();
    let m = leaf_asks_its_alpha(d.path());
    let row = problems(&m)
        .iter()
        .find(|p| p.at == At::Texture(LEAF.into()) && p.level == Level::Decide)
        .cloned()
        .expect("leaf's Decide row");
    assert!(row.also.contains(&Code::LossAlphaData), "fixture: {row:?}");
    let h = panel_harness(m, LEAF);
    assert!(h.query_by_label("Go to Format").is_none());
}

/// Guard (Note NC5): FMT-BC6H-SOURCE's Decide row is its own `code`, and its Problems row still goes to Format.
#[test]
fn fmt_bc6h_source_still_goes_to_format() {
    const HDR: &str =
        "schema_version = 1\nid = \"hdr\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
[subtypes.diffuse]\nformat = \"bc6h_uf16\"\ncolor = { tag = \"n/a\" }\n";
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    colour(&root.join("a").join("lo.png"), 90);
    std::fs::write(root.join("sdc.toml"), "preset = \"hdr\"\n").unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::write(presets.join("hdr.toml"), HDR).unwrap();
    let mut m = AppModel::new(
        sdc_gui::settings::GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..Default::default()
        },
        None,
        session(),
    );
    m.user_presets = Some(presets);
    m.open_folder(root);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let row = problems(&m)
        .iter()
        .find(|p| p.at == At::Texture("a/lo.png".into()) && p.level == Level::Decide)
        .cloned()
        .expect("fixture: a Decide row");
    assert_eq!(row.code, Some(Code::FmtBc6hSource));
    m.select_item("a/lo.png");
    m.open_problems(None);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Link, "a/lo.png")
        .click();
    h.run_steps(3);
    assert!(h
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "Format")
        .is_focused());
}

/// Two members write `wall_msn.dds` and one is a DDS kept as it is, which the engine judges by its name. The row's fix
/// is for the other one.
#[test]
fn an_extra_map_beside_a_kept_dds_of_its_name_names_the_other_file() {
    use sdc_gui::model::nav::SlotTarget;
    use sdc_gui::model::sets::DropChoice;
    let d = tempfile::tempdir().unwrap();
    let kept = d.path().join("textures/a/wall_msn.dds");
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    let level = engine::image::Rgba32F::new(4, 4, [0.5, 0.5, 1.0, 1.0]);
    let dds = sdc_gui::model::set_preview::uncompressed_dds(&[level], false, false).unwrap();
    std::fs::write(kept, dds).unwrap();
    let mut m = textures_fixture(
        d.path(),
        &["a/wall.png", "b/wall_msn.png"],
        "[files.\"b/wall_msn.png\"]\nsubtype = \"normal\"\n",
    );
    accept_drop(&mut m, "b/wall_msn.png", "a/wall", DropChoice::Move).unwrap();
    support::idle(&mut m);
    m.set_shader("a/wall", Some(engine::shader::Shader::Eye.into()));
    support::idle(&mut m);
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| p.code == Some(Code::ShaderExtraMap) && p.text.contains("wall_msn"))
        .unwrap_or_else(|| panic!("premise: {rows:?}"));
    assert_eq!(
        row.target,
        Some(SlotTarget::Item("b/wall_msn.png".into())),
        "{row:?}"
    );
}

/// Note HF10: a set the export leaves out stops nothing. Its broken file, its missing map and its check rows count
/// nowhere.
#[test]
fn a_set_outside_the_export_gives_no_row_that_counts() {
    use sdc_gui::model::set_groups::GroupTarget;
    let d = tempfile::tempdir().unwrap();
    let mut m = project_with(d.path(), &["a", "b"], &[]);
    std::fs::write(d.path().join("textures/g/b_n.png"), b"not a png").unwrap();
    m.replan();
    m.set_shader("g/b", Some(engine::shader::Shader::Glow.into()));
    idle_long(&mut m);
    let counted = |m: &AppModel| -> Vec<String> {
        problems(m)
            .iter()
            .filter(|p| bottom::counts_as_ready_problem(p))
            .map(|p| format!("{:?} {}", p.at, p.text))
            .collect()
    };
    let before = counted(&m);
    assert!(
        before.iter().any(|r| r.contains("Failed")) && before.iter().any(|r| r.contains("g/b")),
        "premise: {before:?}"
    );
    m.move_to_group(&["g/b".into()], GroupTarget::New("Out".into()))
        .expect("grouped");
    m.set_group_excluded("Out", true).unwrap();
    idle_long(&mut m);
    assert_eq!(counted(&m), Vec::<String>::new());
}

/// I1: a failed recipe belongs to the set that makes it, whatever its first source's own set is. Both ways: it stops the
/// export its set takes part in, and no other.
#[test]
fn a_failed_recipe_counts_with_its_set_not_with_its_first_source() {
    use sdc_gui::model::set_groups::GroupTarget;
    use sdc_gui::model::sets::DropChoice;
    const ROUGH: &str = "a/rock_roughness.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = textures_fixture(
        d.path(),
        &["a/rock.png", ROUGH, "b/stone.png", "b/stone_ao.png"],
        "",
    );
    image::GrayImage::from_pixel(64, 32, image::Luma([200]))
        .save(d.path().join("textures/b/stone_ao.png"))
        .unwrap();
    m.replan();
    support::idle(&mut m);
    m.remove_member("a/rock", ROUGH).expect("removed");
    support::idle(&mut m);
    m.drop_choice(ROUGH, "b/stone", DropChoice::Share);
    support::idle(&mut m);
    assert!(m.is_no_set(ROUGH), "premise");
    let failed = |m: &AppModel| {
        let rows = problems(m);
        let mut rows = rows.iter().filter(|p| p.text.contains("aspect ratio"));
        rows.any(bottom::counts_as_ready_problem)
    };
    assert!(failed(&m), "{:?}", problems(&m));
    m.move_to_group(&["b/stone".into()], GroupTarget::New("Out".into()))
        .expect("grouped");
    m.set_group_excluded("Out", true).unwrap();
    support::idle(&mut m);
    assert!(!failed(&m), "{:?}", problems(&m));
    // The helper's own row still goes by the helper: it is in no set.
    let own = m
        .items
        .iter()
        .position(|i| i.key == ROUGH && i.helper.is_some())
        .expect("the helper");
    m.items[own].status = sdc_gui::model::items::ItemStatus::Failed("boom".into());
    m.invalidate_views();
    assert!(problems(&m).iter().all(|p| !p.text.contains("boom")));
}

/// I4: the engine reads a kept DDS's type from its game path, which a project opened at `textures/pbr` leaves out of the
/// item's key.
#[test]
fn a_kept_dds_under_a_pbr_root_is_judged_by_its_game_path() {
    let d = tempfile::tempdir().unwrap();
    kept_glow_target(d.path(), false);
}

#[test]
fn a_kept_dds_renamed_by_an_input_alias_is_the_extra_map() {
    use sdc_gui::model::nav::SlotTarget;
    let d = tempfile::tempdir().unwrap();
    let kept = d.path().join("textures/a/foo.dds");
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    let level = engine::image::Rgba32F::new(4, 4, [0.5, 0.5, 1.0, 1.0]);
    let dds = sdc_gui::model::set_preview::uncompressed_dds(&[level], false, false).unwrap();
    std::fs::write(kept, dds).unwrap();
    let mut m = textures_fixture(
        d.path(),
        &["a/iron.png", "a/iron_n.png"],
        "[inputs.\"a/foo.dds\"]\nas = \"a/iron_p.dds\"\n",
    );
    m.set_shader("a/iron", Some(engine::shader::Shader::Default.into()));
    support::idle(&mut m);
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| p.code == Some(Code::ShaderExtraMap) && p.text.contains("iron_p.dds"))
        .unwrap_or_else(|| panic!("premise: {rows:?}"));
    assert_eq!(
        row.target,
        Some(SlotTarget::Item("a/foo.dds".into())),
        "{row:?}"
    );
}

#[test]
fn a_kept_glow_map_reads_the_f_of_a_pbr_fuzz_map() {
    let d = tempfile::tempdir().unwrap();
    kept_glow_target(d.path(), true);
}

fn kept_glow_target(dir: &std::path::Path, fuzz: bool) {
    use sdc_gui::model::nav::SlotTarget;
    use sdc_gui::model::sets::DropChoice;
    let root = dir.join(if fuzz { "textures" } else { "textures/pbr" });
    let kept = root.join("a/wall_g.dds");
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    let level = engine::image::Rgba32F::new(4, 4, [0.5, 0.5, 0.5, 1.0]);
    let dds = sdc_gui::model::set_preview::uncompressed_dds(&[level], false, false).unwrap();
    std::fs::write(kept, dds).unwrap();
    for f in ["a/wall.png", "b/wall_g.png"] {
        support::flat(&root.join(f));
    }
    std::fs::write(
        root.join("sdc.toml"),
        "[files.\"b/wall_g.png\"]\nsubtype = \"glow\"\n",
    )
    .unwrap();
    if fuzz {
        support::flat(&root.join("a/wall_fuzz.png"));
    }
    let mut m = support::opened_as_the_app(root, dir.join("export"));
    support::idle(&mut m);
    accept_drop(&mut m, "b/wall_g.png", "a/wall", DropChoice::Move).unwrap();
    support::idle(&mut m);
    m.set_shader("a/wall", Some(engine::shader::Shader::Pbr.into()));
    support::idle(&mut m);
    if fuzz {
        m.decide(
            "b/wall_g.png",
            sdc_gui::model::Answer::Subtype(engine::config::Subtype::Glow),
        );
        support::idle(&mut m);
    }
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| p.code == Some(Code::ShaderExtraMap) && p.text.contains("wall_g"))
        .unwrap_or_else(|| panic!("premise: {rows:?}"));
    assert_eq!(
        row.target,
        Some(SlotTarget::Item("b/wall_g.png".into())),
        "{row:?}"
    );
}

/// M1: every setting the engine ranges is named by its exact key, a config-only one with no row to mark.
#[test]
fn an_invalid_setting_is_found_by_its_exact_key() {
    use sdc_gui::model::panel_groups::{panel_group, problem_field, PanelGroup};
    let found = |text: &str| problem_field("CFG-INVALID", text);
    for (text, key) in [
        ("cubemap.yaw 361 outside -360.0..=360.0", "cubemap.yaw"),
        (
            "cubemap.face_size 3 is not a power of two in 4..=4096",
            "cubemap.face_size",
        ),
        (
            "packing.roughness_default 2 outside 0..=1",
            "packing.roughness_default",
        ),
        ("mips.kaiser_width 9 outside 3..=8", "mips.kaiser_width"),
        ("resize_floor 0 outside 1..=16384", "resize_floor"),
    ] {
        assert_eq!(found(text), Some(key), "{text}");
    }
    assert_eq!(found("cubemap.yawning 1"), None);
    let group = |k| panel_group(k);
    assert_eq!(group("cubemap.yaw"), Some(PanelGroup::Cubemap));
    assert_eq!(group("mips.kaiser_width"), None, "no row is invented");
}

/// M2: Review offers Go to set for a set without files of its own, as Problems does.
#[test]
fn review_goes_to_a_key_less_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = key_less_json_sets(d.path());
    m.set_json_value(
        "landscape/other",
        "rename",
        Some(serde_json::json!("..\\name")),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    let blocks = sdc_gui::model::pbr_export::export_blocks(&m);
    assert!(
        blocks
            .iter()
            .all(|b| b.set_key.is_empty() && !b.set_id.is_empty()),
        "premise: {}",
        blocks.len()
    );
    m.open_review();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run_steps(5);
    h.query_all_by_label("Go to set")
        .next()
        .expect("the button")
        .click();
    h.run_steps(5);
    let gone = sdc_gui::model::Selection::SetId("landscape/other".into());
    assert_eq!(h.state().selection, gone);
}
