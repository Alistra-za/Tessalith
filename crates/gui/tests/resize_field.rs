//! A texture's own `resize` and its Size floor (Note FM29), and check 3's Problems rows. Review never asks the
//! half-size question (Note FM).
use crate::support;
use eframe::egui;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{by, NodeT as _, Queryable};
use egui_kittest::Harness;
use engine::codes::Code;
use image::{ImageBuffer, Rgb, RgbImage};
use sdc_gui::model::bottom::{problems, At, Level};
use sdc_gui::model::{AppModel, Dialog};
use sdc_gui::settings::GuiSettings;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(120);

/// `n`² RGB white noise from a fixed LCG.
fn noise(n: u32, seed: u64) -> RgbImage {
    let mut s = seed;
    ImageBuffer::from_fn(n, n, |_, _| {
        let mut b = || {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (s >> 56) as u8
        };
        Rgb([b(), b(), b()])
    })
}

/// 512² noise upscaled 2x (nearest): mip 0 adds nothing over mip 1.
fn upscaled(seed: u64) -> RgbImage {
    let small = noise(512, seed);
    ImageBuffer::from_fn(1024, 1024, |x, y| *small.get_pixel(x / 2, y / 2))
}

/// `textures/` with `up.png`, `up2.png` (flagged) and `noise.png` (native 1024²), all diffuse, encoded ultrafast.
fn folder(dir: &Path) -> PathBuf {
    let r = dir.join("textures");
    std::fs::create_dir_all(&r).unwrap();
    noise(1024, 1).save(r.join("noise.png")).unwrap();
    upscaled(2).save(r.join("up.png")).unwrap();
    upscaled(3).save(r.join("up2.png")).unwrap();
    let mut toml = String::from("[defaults.encoder]\neffort = \"ultrafast\"\n");
    for n in ["noise.png", "up.png", "up2.png"] {
        let _ = write!(toml, "\n[files.\"{n}\"]\nsubtype = \"diffuse\"\n");
    }
    std::fs::write(r.join("sdc.toml"), toml).unwrap();
    r
}

fn opened(dir: &Path) -> AppModel {
    let root = folder(dir);
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, support::session());
    m.open_folder(root);
    assert!(m.wait_idle(WAIT), "planning did not finish");
    support::choose_export(&mut m, dir.join("export"));
    m
}

/// An export with no Review: nothing is undecided, and the check's warnings never open it.
fn export(m: &mut AppModel) {
    m.export_clicked();
    assert!(m.review.is_none(), "the fixture needs no Review");
    assert!(m.wait_idle(WAIT));
}

fn job(m: &AppModel, item: &str) -> String {
    m.item(item).unwrap().job_key.clone()
}

/// The written DDS of `item`: (width, height).
fn dims(m: &AppModel, item: &str) -> (u32, u32) {
    let p = m.sets_root().join(job(m, item));
    let b = std::fs::read(&p).unwrap_or_else(|e| panic!("{p:?}: {e}"));
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    (u(16), u(12))
}

fn own(m: &AppModel, item: &str, field: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(item, field)
}

/// The whole app, polled every frame as the real app does.
fn harness(mut model: AppModel) -> Harness<'static, AppModel> {
    support::open_texture_groups(&mut model); // groups default to closed; this test reads rows inside them
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, model: &mut AppModel| {
                model.poll();
                sdc_gui::ui::draw(ui, model)
            },
            model,
        );
    h
}

/// The texture panel's combo named `row` (its row label), which must be inside the centre column.
fn in_centre(h: &Harness<'static, AppModel>, row: &str) -> egui::Rect {
    let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
    let found: Vec<_> = h
        .query_all(by().role(Role::ComboBox).label(row))
        .map(|n| n.rect())
        .collect();
    assert_eq!(found.len(), 1, "one {row} combo: {found:?}");
    assert!(
        c.min.x <= found[0].min.x && found[0].max.x <= c.max.x + 0.5,
        "{row} {:?} in the centre {c:?}",
        found[0]
    );
    found[0]
}

/// Opens the centre combo named `row` (scrolled into view first, as a user would) and picks `pick` in its list.
/// The pick starts a re-plan, so this draws only the one frame that takes the click: the caller waits for the plan
/// (`wait_idle`) before it runs to idle. A `run()` here would race the worker, because on egui 0.37 each new widget
/// the plan's result draws asks for one more frame (`Ui::widget_style`, egui `theme/mod.rs`), and the step count
/// would depend on when the result lands. The pick must land in that one frame: its undo step is written at once,
/// whatever the worker does.
fn pick_in(h: &mut Harness<'static, AppModel>, row: &str, pick: &str) {
    in_centre(h, row);
    h.get_by_role_and_label(Role::ComboBox, row).scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, row).click();
    h.run();
    let before = h.state().undo_label().map(str::to_owned);
    h.get_by_label(pick).click();
    h.step();
    let after = h.state().undo_label();
    assert!(
        after != before.as_deref() && after.is_some_and(|l| l.starts_with("Change ")),
        "the {row} pick of {pick} wrote no \"Change …\" undo step in the one frame after its click: {after:?}"
    );
}

/// Spec 9.1, Note JI3: each row moved out of the Advanced drawer writes the same `[files]` key the drawer row wrote,
/// as one "Change {key}" undo step.
#[test]
fn moved_rows_write_the_same_files_keys() {
    let cases = [
        ("Levels", "2 levels", "mips.levels", serde_json::json!(2)),
        ("Resize", "Half", "resize", serde_json::json!("half")),
        // 512 is the default, and a pick equal to the current value writes nothing.
        (
            "Size floor",
            "256 px",
            "resize_floor",
            serde_json::json!(256),
        ),
        (
            "DDS header",
            "DX10 extended header",
            "header",
            serde_json::json!("dx10"),
        ),
    ];
    for (row, pick, field, value) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened(d.path());
        m.select_item("up.png");
        let mut h = harness(m);
        h.run();
        assert_eq!(
            own(h.state(), "up.png", field),
            None,
            "{field} starts unset"
        );
        pick_in(&mut h, row, pick);
        assert!(h.state_mut().wait_idle(WAIT));
        h.run();
        assert_eq!(own(h.state(), "up.png", field), Some(value), "{row}");
        let label = format!("Change {field}");
        assert_eq!(h.state().undo_label(), Some(label.as_str()), "{row}");
    }
}

/// Backlog T32 (moved from the drawer, Note JI3): while a plan is pending the centre's Resize row is off with the
/// wait reason, so a pick is not dropped as "unchanged" against the stale view; once the plan lands a pick of None
/// is written.
#[test]
fn resize_pick_waits_for_the_plan_then_writes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.select_item("up.png");
    m.set_field("up.png", "resize", serde_json::json!("half"));
    assert!(m.fix_off().is_some(), "the edit left a plan in flight");
    // Drawing only, never polled: the plan lands only at `wait_idle` below.
    support::open_texture_groups(&mut m);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1280.0, 1600.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run_steps(3);
    let resize = |h: &Harness<'static, AppModel>| {
        let n = h.get_by_role_and_label(Role::ComboBox, "Resize");
        (
            n.rect(),
            n.accesskit_node().value(),
            n.accesskit_node().is_disabled(),
        )
    };
    let (r, value, off) = resize(&h);
    // The stale view (Resize: None) is shown, and the row is off until the plan lands.
    assert_eq!((value.as_deref(), off), (Some("None"), true));
    h.hover_at(r.center());
    h.run();
    h.get_by_label("Wait for the plan to finish");
    assert!(h.state_mut().wait_idle(WAIT));
    h.run_steps(3);
    let (_, value, off) = resize(&h);
    assert_eq!((value.as_deref(), off), (Some("Half"), false));
    h.get_by_role_and_label(Role::ComboBox, "Resize").click();
    h.run();
    h.get_by_label("None").click();
    h.run_steps(3);
    assert_eq!(
        own(h.state(), "up.png", "resize"),
        Some(serde_json::json!("none"))
    );
}

/// `textures/` with one flat square diffuse per (name, side).
fn squares(dir: &Path, files: &[(&str, u32)]) -> AppModel {
    let sized: Vec<_> = files.iter().map(|&(n, side)| (n, side, side)).collect();
    diffuses(dir, &sized, "")
}

/// `textures/` with one flat diffuse per (name, width, height), under the rules `rules`.
fn diffuses(dir: &Path, files: &[(&str, u32, u32)], rules: &str) -> AppModel {
    let r = dir.join("textures");
    std::fs::create_dir_all(&r).unwrap();
    let mut toml = String::from(rules);
    for (n, w, h) in files {
        RgbImage::from_pixel(*w, *h, Rgb([90, 80, 70]))
            .save(r.join(n))
            .unwrap();
        let _ = write!(toml, "\n[files.\"{n}\"]\nsubtype = \"diffuse\"\n");
    }
    std::fs::write(r.join("sdc.toml"), toml).unwrap();
    let mut m = support::opened_as_the_app(r, dir.join("export"));
    assert!(m.wait_idle(WAIT));
    m
}

fn resize(m: &mut AppModel, files: &[&str], mode: &str) {
    for f in files {
        m.set_field(f, "resize", serde_json::json!(mode));
    }
    assert!(m.wait_idle(WAIT));
}

/// Note RJ16: a Resize the size floor stops says so on its row, with this texture's numbers. Catches a floor read as
/// the default (small.png's 64 px), a size that is not under the floor called so (512), and a note on a texture that is
/// made smaller (1024).
#[test]
fn a_resize_the_size_floor_stops_says_why() {
    let d = tempfile::tempdir().unwrap();
    let mut m = squares(
        d.path(),
        &[("small.png", 128), ("at.png", 512), ("big.png", 1024)],
    );
    resize(&mut m, &["small.png", "at.png", "big.png"], "quarter");
    m.select_item("small.png");
    let mut h = harness(m);
    h.run();
    let note = "no effect: 128 px is under the 512 px size floor";
    let shown = |h: &Harness<'static, AppModel>, t: &str| h.query_all_by_label(t).count() > 0;
    assert!(shown(&h, note));
    let combo = h.get_by_role_and_label(Role::ComboBox, "Resize");
    assert!(!combo.accesskit_node().is_disabled(), "the row stays on");
    h.state_mut().select_item("at.png");
    h.run();
    let half = "no effect: half of 512 px is under the 512 px size floor";
    assert!(shown(&h, half));
    h.state_mut().select_item("big.png");
    h.run();
    assert_eq!(h.query_all_by_label_contains("no effect: ").count(), 0);
    let floor = serde_json::json!(64);
    h.state_mut().set_field("small.png", "resize_floor", floor);
    assert!(h.state_mut().wait_idle(WAIT));
    h.state_mut().select_item("small.png");
    h.run();
    assert_eq!(h.query_all_by_label_contains("no effect: ").count(), 0);
}

/// Note RJ16: the bulk panel's Resize row says it when no selected texture gets smaller: the numbers where they are one,
/// the rule where they differ. Catches a note taken from the active texture alone.
#[test]
fn the_bulk_resize_row_says_when_the_floor_stops_every_texture() {
    let d = tempfile::tempdir().unwrap();
    let files = [
        ("a.png", 128),
        ("b.png", 128),
        ("c.png", 256),
        ("d.png", 1024),
    ];
    let mut m = squares(d.path(), &files);
    resize(&mut m, &["a.png", "b.png", "c.png", "d.png"], "half");
    m.click_item("a.png", false, false);
    m.click_item("b.png", true, false);
    let mut h = harness(m);
    h.run();
    let count = |h: &Harness<'static, AppModel>, t: &str| h.query_all_by_label_contains(t).count();
    assert!(count(&h, "no effect: 128 px is under the 512 px size floor") > 0);
    h.state_mut().click_item("c.png", true, false);
    h.run();
    assert!(
        count(
            &h,
            "no effect: the size floor stops it on every applicable texture"
        ) > 0
    );
    h.state_mut().click_item("d.png", true, false);
    h.run();
    assert_eq!(count(&h, "no effect: "), 0, "d.png gets smaller");
}

/// Note RJ16: the note's floor is the one in force, here a rule's, and its size the longer side the engine halves: after
/// the power-of-two step, or as it is with no mips. Catches a fixed 512 px, the width alone, and the source's own size
/// where the engine starts from another. The plan of an opened folder is the full one, with no fast one before it.
#[test]
fn the_floor_note_has_the_rules_floor_and_the_engines_first_size() {
    let d = tempfile::tempdir().unwrap();
    let rules = "[[rules]]\nmatch = { subtypes = ['diffuse'] }\noverrides = { resize = 'half', resize_floor = 256 }\n";
    let mut m = diffuses(
        d.path(),
        &[("tall.png", 100, 300), ("menu.png", 100, 300)],
        rules,
    );
    m.set_field("menu.png", "mips.levels", serde_json::json!("none"));
    assert!(m.wait_idle(WAIT));
    m.select_item("tall.png");
    let mut h = harness(m);
    h.run();
    let shown = |h: &Harness<'static, AppModel>, t: &str| h.query_all_by_label(t).count() > 0;
    assert_eq!(engine::resize::pot_dims((100, 300)).1, 256, "premise");
    assert!(shown(
        &h,
        "no effect: half of 256 px is under the 256 px size floor"
    ));
    h.state_mut().select_item("menu.png");
    h.run();
    assert!(shown(
        &h,
        "no effect: half of 300 px is under the 256 px size floor"
    ));
}

/// Note RJ16, and CODING_STANDARDS, "The fast re-plan keeps what the full plan keeps": a new floor is in both panels'
/// notes after either plan alone. Until one lands the bulk row, which reads the edit from the document, has no note.
#[test]
fn the_floor_note_follows_the_fast_plan_and_the_full_plan_each_alone() {
    for fast in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = squares(d.path(), &[("a.png", 128), ("b.png", 128)]);
        resize(&mut m, &["a.png", "b.png"], "half");
        m.click_item("a.png", false, false);
        m.click_item("b.png", true, false);
        m.hold_plan_results = true;
        let mut h = harness(m);
        h.run();
        let count =
            |h: &Harness<'static, AppModel>, t: &str| h.query_all_by_label_contains(t).count();
        assert!(count(&h, "no effect: 128 px is under the 512 px size floor") > 0);
        let floor = serde_json::json!(256);
        h.state_mut().set_field("a.png", "resize_floor", floor);
        h.run();
        assert_eq!(count(&h, "no effect: "), 0, "fast {fast}: the old plan's");
        support::land_alone(h.state_mut(), fast);
        h.run();
        let both = "no effect: the size floor stops it on every applicable texture";
        assert!(count(&h, both) > 0, "fast {fast}");
        h.state_mut().select_item("a.png");
        h.run();
        let one = "no effect: 128 px is under the 256 px size floor";
        assert!(count(&h, one) > 0, "fast {fast}");
    }
}

/// Copy settings lists `resize` and `resize_floor` as ticks like any other field.
#[test]
fn copy_settings_ticks_resize_and_its_floor() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field("up.png", "resize", serde_json::json!("quarter"));
    m.set_field("up.png", "resize_floor", serde_json::json!(256));
    assert!(m.wait_idle(WAIT));
    m.click_item("noise.png", false, false);
    m.click_item("up2.png", true, false);
    m.click_item("up.png", true, false);
    m.open_copy_settings();
    let fields = match &m.dialog {
        Some(Dialog::CopySettings { fields, .. }) => fields.clone(),
        d => panic!("{d:?}"),
    };
    for f in ["resize", "resize_floor"] {
        assert!(fields.contains(&(f.to_string(), true)), "{fields:?}");
    }
    m.apply_copy_settings(
        "up.png",
        &["up2.png".to_string(), "noise.png".to_string()],
        &["resize".to_string(), "resize_floor".to_string()],
    );
    assert_eq!(m.dialog, None);
    for item in ["up2.png", "noise.png"] {
        assert_eq!(own(&m, item, "resize"), Some(serde_json::json!("quarter")));
        assert_eq!(own(&m, item, "resize_floor"), Some(serde_json::json!(256)));
    }
    assert_eq!(m.undo_label(), Some("Copy settings from up.png"));
}

/// `resize = "half"` on the texture's own settings writes the smaller file; Undo removes the key in one step.
#[test]
fn a_saved_half_resize_writes_the_smaller_file_and_undo_removes_it_in_one_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field("up.png", "resize", serde_json::json!("half"));
    m.set_field("up2.png", "resize", serde_json::json!("half"));
    assert!(m.wait_idle(WAIT));
    export(&mut m);
    assert_eq!(dims(&m, "up.png"), (512, 512));
    assert_eq!(dims(&m, "up2.png"), (512, 512));
    assert_eq!(dims(&m, "noise.png"), (1024, 1024));
    m.undo();
    assert!(m.wait_idle(WAIT));
    assert_eq!(own(&m, "up2.png", "resize"), None);
}

#[test]
fn the_cli_command_reproduces_the_resized_output() {
    use engine::api::*;
    use engine::events::{new_batch_id, Reporter, VecSink};
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field("up.png", "resize", serde_json::json!("half"));
    assert!(m.wait_idle(WAIT));
    export(&mut m);
    let root = m.root.clone().unwrap();
    let mut req = BatchRequest::new(
        vec![root.clone()],
        d.path().join("cli"),
        engine::config::Target::Cs,
    );
    req.recursive = true;
    req.accept = engine::policy::AcceptSuggestions::High;
    req.project_config = Some(root.join("sdc.toml"));
    let sink = std::sync::Arc::new(VecSink::default());
    let rep = Reporter::new(sink, new_batch_id());
    let e = Engine::new().unwrap();
    // Note HQ1: job keys are under the request's output root, `cli\textures` for this `textures` root.
    let cli_root = req.output_root.clone();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    let up = plan
        .jobs
        .iter()
        .find(|j| j.input.ends_with("up.png"))
        .unwrap();
    assert_eq!(up.profile.resize, engine::config::ResizeMode::Half);
    e.run(plan, &rep, &CancelToken::default()).unwrap();
    for item in ["up.png", "up2.png"] {
        let k = job(&m, item);
        assert_eq!(
            std::fs::read(cli_root.join(&k)).unwrap(),
            std::fs::read(m.sets_root().join(&k)).unwrap(),
            "{item}"
        );
    }
}

/// A flagged texture is written at full size and listed in Problems; Review is never asked (Note FM).
#[test]
fn flagged_textures_export_full_and_are_listed() {
    use sdc_gui::model::bottom::{filtered, ProblemsFilter};
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    export(&mut m);
    assert_eq!(m.dialog, None);
    assert_eq!(dims(&m, "up.png"), (1024, 1024));
    let k = job(&m, "up.png");
    let row = m.export.rows.iter().find(|r| r.job_key == k).unwrap();
    assert!(row.warnings.iter().any(|w| w.code == Code::ChkLowDetail));
    // K2 / M9 (T2): the engine's CHK row is a check row, counted by the Checks filter and once per texture.
    let low = |m: &AppModel| {
        problems(m)
            .iter()
            .filter(|p| p.code == Some(Code::ChkLowDetail))
            .map(|p| (p.level, p.at.clone()))
            .collect::<Vec<_>>()
    };
    let rows = low(&m);
    assert!(
        rows.contains(&(Level::Check, At::File(k.clone()))),
        "{rows:?}"
    );
    assert_eq!(rows.len(), 2, "once per texture (up, up2): {rows:?}");
    assert!(rows.iter().all(|r| r.0 == Level::Check));
    assert!(filtered(&m, Some(&ProblemsFilter::Checks))
        .iter()
        .any(|p| p.code == Some(Code::ChkLowDetail)));
    // M3: the header Export dot reads `ready_rows`; turning the check off removes the 2 CHK rows and must leave
    // `ready_rows` unchanged (the fixture has other, real warnings, so the dot itself is not green here).
    let on = sdc_gui::model::bottom::flagged(&m);
    let summary_count = |m: &AppModel| -> usize {
        sdc_gui::model::checks::checks_summary(m)
            .and_then(|s| s.split_whitespace().nth(1)?.parse().ok())
            .unwrap_or(0)
    };
    let n_on = summary_count(&m);
    let mut off = m.settings.checks;
    off.low_detail = false;
    m.set_checks(off);
    m.poll();
    assert!(low(&m).is_empty());
    let f_off = sdc_gui::model::bottom::flagged(&m);
    assert_eq!(
        f_off.ready_rows, on.ready_rows,
        "a CHK row never counts as ready"
    );
    assert_eq!(f_off.check_rows + 2, on.check_rows);
    assert_eq!(summary_count(&m) + 2, n_on, "the summary counts each once");
}

/// The size estimate follows the engine: the power of two first, then `resize` down to the floor.
#[test]
fn the_estimate_follows_resize_and_its_floor() {
    use engine::config::{Profile, ResizeMode};
    use sdc_gui::model::out_size::estimate;
    let d = tempfile::tempdir().unwrap();
    let m = opened(d.path());
    let mut p: Profile = m.item("up.png").unwrap().job.clone().unwrap().profile;
    let full = estimate((1000, 1000), &p);
    assert_eq!((full.width, full.height), (1024, 1024));
    p.resize = ResizeMode::Eighth;
    let small = estimate((1024, 1024), &p);
    assert_eq!((small.width, small.height), (512, 512), "the 512 floor");
    assert_eq!(small.chain_bytes, estimate((512, 512), &p).chain_bytes);
    p.resize_floor = 128;
    assert_eq!(estimate((1024, 1024), &p).width, 128);
}

/// Note FM44, JI3: the Size group's "Relative to" row sits after Resize, offers own size and slots 1 to 8 by name, is
/// never locked (so Copy settings carries it onto a texture whose resize is still None), and the size estimate
/// follows the planned reference.
#[test]
fn the_size_row_offers_relative_to_slots() {
    use engine::config::{ResizeMode, Target};
    use sdc_gui::model::fields::{field_views, FIELDS};
    use sdc_gui::model::out_size::estimate;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let at = |f: &str| FIELDS.iter().position(|(g, _)| *g == f).unwrap();
    assert_eq!(at("resize_relative_to"), at("resize") + 1);
    let view = |m: &AppModel, item: &str| {
        let j = m.item(item).unwrap().job.clone().unwrap();
        field_views(m.target, &j)
            .into_iter()
            .find(|v| v.field == "resize_relative_to")
            .unwrap()
    };
    let v = view(&m, "up.png");
    assert_eq!((v.value, v.lock), (serde_json::json!("self"), None));
    let p = m.item("up.png").unwrap().job.clone().unwrap().profile;
    let opts = sdc_gui::ui::presets::field_options("resize_relative_to", Target::Cs, &p);
    assert_eq!(opts.len(), 9, "{opts:?}");
    assert_eq!(opts[0], (serde_json::json!("self"), "Own size".to_string()));
    assert_eq!(opts[1].0, serde_json::json!("slot1"));
    assert!(opts[1].1.starts_with("Slot 1 · Diffuse"), "{opts:?}");
    assert!(opts[8].1.starts_with("Slot 8 · "), "{opts:?}");
    m.set_field("up.png", "resize", serde_json::json!("half"));
    m.set_field("up.png", "resize_relative_to", serde_json::json!("slot1"));
    assert!(m.wait_idle(WAIT));
    let v = view(&m, "up.png");
    assert_eq!(
        (v.value.clone(), v.lock),
        (serde_json::json!("slot1"), None)
    );
    assert!(v.edited);
    m.select_item("up.png");
    let mut h = harness(m);
    h.run();
    in_centre(&h, "Relative to");
    let mut m = h.into_state();
    // Copy settings carries it.
    m.click_item("up2.png", false, false);
    m.click_item("up.png", true, false);
    m.open_copy_settings();
    match &m.dialog {
        Some(Dialog::CopySettings { fields, .. }) => {
            assert!(
                fields.contains(&("resize_relative_to".to_string(), true)),
                "{fields:?}"
            )
        }
        d => panic!("{d:?}"),
    }
    m.apply_copy_settings(
        "up.png",
        &["up2.png".to_string()],
        &["resize_relative_to".to_string()],
    );
    assert_eq!(
        own(&m, "up2.png", "resize_relative_to"),
        Some(serde_json::json!("slot1"))
    );
    // The estimate reads the planned reference: half of a 512 reference over a 128 floor is 256.
    let mut p = p;
    p.resize = ResizeMode::Half;
    p.resize_floor = 128;
    assert_eq!(estimate((1024, 1024), &p).width, 512);
    p.resize_reference = Some((512, 512));
    assert_eq!(estimate((1024, 1024), &p).width, 256);
}

/// Note FM44: the engine's slot table agrees with the set editor's slot cards, both ways. The named sub-types have
/// no card (the cubemap has no slot card; the others share a slot with a card's type), so only the engine has them.
/// The cards' `game_slot` is compared: the skin `_wet` and `_detail_n` have cards (slots 9 and 10) but no game slot.
#[test]
fn the_engine_slot_table_matches_the_slot_cards() {
    use engine::config::Subtype::*;
    let engine_only = [
        (Cubemap, 5),
        (Envmask, 6),
        (ComplexMaterial, 6),
        (SubsurfaceTint, 3),
        (BacklightTint, 8),
        (MsnSpecular, 8),
    ];
    for st in engine::config::Subtype::ALL {
        let gui = sdc_gui::model::sets::slot_kind(st).and_then(|k| k.game_slot());
        match engine_only.iter().find(|(s, _)| *s == st) {
            Some(&(_, n)) => {
                assert_eq!(
                    gui, None,
                    "{st:?} now has a slot card: drop it from the list"
                );
                assert_eq!(st.txst_slot(), Some(n), "{st:?}");
            }
            None => assert_eq!(gui, st.txst_slot(), "{st:?}"),
        }
    }
}

/// Final review (GUI M3): while Resize is None, Relative to and Size floor say they do nothing, in place of where
/// their value came from; with a resize mode they show the provenance again.
#[test]
fn relative_to_and_floor_say_they_do_nothing_without_a_resize() {
    use egui_kittest::kittest::Queryable;
    const NONE: &str = "no effect while Resize is None";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.select_item("up.png");
    let mut h = harness(m);
    h.run();
    // Note JI3: the two notes are on the centre's Size group rows.
    let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
    assert_eq!(
        h.query_all_by_label(NONE)
            .filter(|n| c.min.x <= n.rect().min.x && n.rect().max.x <= c.max.x + 0.5)
            .count(),
        2
    );
    assert_eq!(h.query_all_by_label(NONE).count(), 2);
    h.state_mut()
        .set_field("up.png", "resize", serde_json::json!("half"));
    assert!(h.state_mut().wait_idle(WAIT));
    h.run();
    assert_eq!(h.query_all_by_label(NONE).count(), 0);
}

/// Final review (GUI M3): a cube's Resize, Relative to and Size floor say Face size sizes it, whatever Resize holds;
/// other fields and a 2D map with a resize say nothing.
#[test]
fn a_cubes_resize_rows_say_face_size_sizes_it() {
    use engine::config::{ResizeMode, Subtype};
    use sdc_gui::model::fields::no_effect_reason;
    const CUBE: &str = "no effect on a cubemap: Face size sizes it";
    let d = tempfile::tempdir().unwrap();
    let m = opened(d.path());
    let mut p = m.item("up.png").unwrap().job.clone().unwrap().profile;
    p.resize = ResizeMode::Half;
    for f in ["resize", "resize_relative_to", "resize_floor", "mips"] {
        assert_eq!(no_effect_reason(&p, f), None, "2D {f}");
    }
    p.subtype = Subtype::Cubemap;
    for mode in [ResizeMode::Half, ResizeMode::None] {
        p.resize = mode;
        for f in ["resize", "resize_relative_to", "resize_floor"] {
            assert_eq!(no_effect_reason(&p, f), Some(CUBE), "{mode:?} {f}");
        }
        assert_eq!(no_effect_reason(&p, "mips"), None);
    }
}

/// Note JI3: the Size group has a Size floor row showing the default, then the texture's own value; Clear removes the
/// key.
#[test]
fn the_size_floor_row_follows_resize_and_clear_removes_it() {
    use sdc_gui::model::fields::field_views;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let floor = |m: &AppModel| {
        let j = m.item("up.png").unwrap().job.clone().unwrap();
        field_views(m.target, &j)
            .into_iter()
            .find(|v| v.field == "resize_floor")
            .unwrap()
    };
    let v = floor(&m);
    assert_eq!(v.value, serde_json::json!(512));
    assert_eq!(v.lock, None);
    m.set_field("up.png", "resize", serde_json::json!("half"));
    m.set_field("up.png", "resize_floor", serde_json::json!(256));
    assert!(m.wait_idle(WAIT));
    let v = floor(&m);
    assert_eq!((v.value.clone(), v.lock), (serde_json::json!(256), None));
    assert!(v.edited, "Clear (↺) shows for the texture's own value");
    m.select_item("up.png");
    let mut h = harness(m);
    h.run();
    in_centre(&h, "Size floor");
    let mut m = h.into_state();
    m.clear_field("up.png", "resize_floor");
    assert!(m.wait_idle(WAIT));
    assert_eq!(m.undo_label(), Some("Reset resize_floor"));
    assert_eq!(own(&m, "up.png", "resize_floor"), None);
}
