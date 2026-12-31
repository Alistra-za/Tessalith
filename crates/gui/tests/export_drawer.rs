//! Task 5 (items 6 and 14; DECISIONS AG34-AG37, CA16): Open export folder, Show in Explorer, the progress line, the
//! virtualised Files list with its filters, and a row's warnings on hover.
use crate::support;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::codes::{Code, Warning};
use engine::events::{EngineEvent, EventKind, SkipKind, Stage, EVENT_SCHEMA};
use engine::validate::ValidationSummary;
use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::export::*;
use sdc_gui::model::shell::{command_line, ShellRequest};
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use sdc_gui::ui::drawer::DrawerState;
use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, Instant};
use support::*;

// ---- Show in Explorer: the command line ----

/// Explorer opens Documents for a quoted `"/select,<path>"`, so the quotes start after the comma.
#[test]
fn select_quotes_the_path_alone() {
    for (file, line) in [
        (r"C:\Mods\rock01.dds", r#"/select,"C:\Mods\rock01.dds""#),
        (
            r"G:\Rock Textures\x.dds",
            r#"/select,"G:\Rock Textures\x.dds""#,
        ),
        (r"C:\a,b\c, d.dds", r#"/select,"C:\a,b\c, d.dds""#),
        (
            r"C:\50% off\%TEMP%.dds",
            r#"/select,"C:\50% off\%TEMP%.dds""#,
        ),
        (r"C:\this & that\x.dds", r#"/select,"C:\this & that\x.dds""#),
        ("C:/My Mods/sub/x.dds", r#"/select,"C:\My Mods\sub\x.dds""#),
        (r"\\nas\my mods\x.dds", r#"/select,"\\nas\my mods\x.dds""#),
        (
            "D:/fée ünï/ロック.dds",
            "/select,\"D:\\fée ünï\\ロック.dds\"",
        ),
        (
            r"\\?\UNC\server\My Share\x.dds",
            r#"/select,"\\server\My Share\x.dds""#,
        ),
        (r"\\?\C:\My Mods\x.dds", r#"/select,"C:\My Mods\x.dds""#),
    ] {
        let got = command_line(&ShellRequest::Reveal(file.into()));
        assert_eq!(got, OsString::from(line), "{file}");
    }
}

/// A folder with a comma is one path only in quotes, and no quote follows a backslash.
#[test]
fn open_quotes_the_folder() {
    for (dir, line) in [
        ("C:/out dir/x", r#""C:\out dir\x""#),
        (r"C:\a,b", r#""C:\a,b""#),
        (r"C:\out dir\", r#""C:\out dir""#),
        (r"\\nas\mods\out dir\", r#""\\nas\mods\out dir""#),
        (r"\\nas\my mods\", r#""\\nas\my mods""#),
        (r"D:\", r"D:\"),
        // The shell refuses every `\\?\` path (SHParseDisplayName answers E_INVALIDARG).
        (r"\\?\UNC\server\My Share\", r#""\\server\My Share""#),
        (
            r"\\?\UNC\server\My Share\out, x",
            r#""\\server\My Share\out, x""#,
        ),
        (r"\\?\C:\out dir", r#""C:\out dir""#),
        (r"\\?\D:\", r"D:\"),
    ] {
        let got = command_line(&ShellRequest::Open(dir.into()));
        assert_eq!(got, OsString::from(line), "{dir}");
    }
}

/// A program started as Explorer is gets `command_line` byte for byte; `Command::arg` would quote the whole of it.
/// `cmd /c echo` answers with the rest of its own command line, so no Explorer window opens.
#[cfg(windows)]
#[test]
fn the_started_program_gets_the_command_line_as_it_is() {
    use std::os::windows::process::CommandExt;
    for req in [
        ShellRequest::Reveal(r"C:\My Mods\a, b.dds".into()),
        ShellRequest::Open(r"C:\My Mods\out, x".into()),
    ] {
        let mut echo = std::process::Command::new("cmd.exe");
        echo.raw_arg("/d /c echo");
        let out = sdc_gui::model::shell::with_request(echo, &req)
            .stdout(std::process::Stdio::piped())
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim_end(),
            command_line(&req).to_str().unwrap()
        );
    }
}

// ---- The progress line ----

fn at(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
}

#[test]
fn no_eta_before_three_files_or_two_seconds() {
    let t0 = Instant::now();
    let mut p = Pace::new(t0);
    p.finished(at(t0, 500));
    p.finished(at(t0, 900));
    // Two files, 1.9 s: nothing to base an ETA on yet.
    assert_eq!(p.eta(2, 10, at(t0, 1900)), None);
    assert!(!p.line(2, 10, at(t0, 1900)).contains("ETA"));
    // Two seconds have passed.
    assert!(p.eta(2, 10, at(t0, 2000)).is_some());
    // Or three files have finished, early on.
    let mut q = Pace::new(t0);
    for ms in [100, 200, 300] {
        q.finished(at(t0, ms));
    }
    assert!(q.eta(3, 10, at(t0, 400)).is_some());
}

#[test]
fn the_line_shows_done_elapsed_rate_and_eta() {
    let t0 = Instant::now();
    let mut p = Pace::new(t0);
    // Ten files in the first five seconds: 2 files/s; 10 of 30 done, 20 left, ETA 10 s.
    for i in 1..=10 {
        p.finished(at(t0, i * 500));
    }
    assert_eq!(
        p.line(10, 30, at(t0, 5000)),
        "10/30 · 0:05 · 2.0 files/s · ETA 0:10"
    );
}

#[test]
fn the_rate_is_a_rolling_ten_second_average() {
    let t0 = Instant::now();
    let mut p = Pace::new(t0);
    // 20 files in the first 2 s, then a pause, then 5 files between 20 s and 25 s.
    for i in 1..=20 {
        p.finished(at(t0, i * 100));
    }
    for i in 0..5 {
        p.finished(at(t0, 20_000 + i * 1000));
    }
    // At 25 s the window holds only the last five (those after 15 s): 0.5 files/s, not 25/25.
    let r = p.rate(at(t0, 25_000));
    assert!((r - 0.5).abs() < 1e-9, "{r}");
    // An idle window reads 0.
    assert_eq!(p.rate(at(t0, 60_000)), 0.0);
    assert_eq!(p.eta(25, 100, at(t0, 60_000)), None, "no rate, no ETA");
}

#[test]
fn elapsed_stops_when_the_export_ends_and_hours_format() {
    let t0 = Instant::now();
    let mut p = Pace::new(t0);
    p.stop(at(t0, 65_000));
    assert_eq!(p.elapsed(at(t0, 999_000)), Duration::from_secs(65));
    assert_eq!(fmt_duration(Duration::from_secs(65)), "1:05");
    assert_eq!(fmt_duration(Duration::from_millis(400)), "0:01");
    assert_eq!(fmt_duration(Duration::from_secs(3725)), "1:02:05");
}

#[test]
fn events_feed_the_pace_with_the_clock_they_are_given() {
    let t0 = Instant::now();
    let mut x = ExportModel::default();
    x.pace = Some(Pace::new(t0));
    x.on_event_at(
        ev(0, "a/b.dds", "a/b.png", EventKind::FileStarted),
        at(t0, 100),
    );
    x.on_event_at(ev(1, "a/b.dds", "a/b.png", failed("x")), at(t0, 1000));
    x.on_event_at(
        ev(2, "a/c.dds", "a/c.png", skipped(SkipKind::UpToDate)),
        at(t0, 1500),
    );
    let p = x.pace.as_ref().unwrap();
    // The up-to-date skip is not work: one converted file in the 2 s so far is 0.5 files/s.
    assert!((p.rate(at(t0, 2000)) - 0.5).abs() < 1e-9);
}

// ---- Events ----

fn ev(seq: u64, job: &str, path: &str, kind: EventKind) -> EngineEvent {
    EngineEvent {
        schema: EVENT_SCHEMA,
        seq,
        ts: "2026-10-14T00:00:00.000Z".into(),
        batch: "b".into(),
        set: None,
        path: Some(path.into()),
        job: Some(job.into()),
        kind,
    }
}

fn failed(e: &str) -> EventKind {
    EventKind::FileFailed {
        stage: Stage::Write,
        error: e.into(),
    }
}

fn skipped(kind: SkipKind) -> EventKind {
    EventKind::FileSkipped {
        kind,
        code: None,
        reason: "r".into(),
        check_passed: None,
        not_written: None,
    }
}

fn discovered(x: &mut ExportModel, i: usize) {
    x.on_event(ev(
        i as u64,
        &format!("t/f{i:05}.dds"),
        &format!("t/f{i:05}.png"),
        EventKind::FileDiscovered {
            output: format!("out/t/f{i:05}.dds"),
        },
    ));
}

/// 10 000 rows: every 10th failed, every 4th has a warning (so every 20th is both).
fn big() -> ExportModel {
    let mut x = ExportModel::default();
    for i in 0..10_000 {
        discovered(&mut x, i);
        let (job, path) = (format!("t/f{i:05}.dds"), format!("t/f{i:05}.png"));
        if i % 4 == 0 {
            x.on_event(ev(
                0,
                &job,
                &path,
                EventKind::Warning(Warning::new(Code::DimNpot, format!("odd size {i}"))),
            ));
        }
        if i % 10 == 0 {
            x.on_event(ev(0, &job, &path, failed("boom")));
        }
    }
    x
}

#[test]
fn the_filters_combine_with_and() {
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.export = big();
    let n = |f: FileFilter| FilesIndex::default().len(&m, f);
    let failed_only = FileFilter {
        failed_only: true,
        ..Default::default()
    };
    let warn = FileFilter {
        has_warnings: true,
        ..Default::default()
    };
    let both = FileFilter {
        failed_only: true,
        has_warnings: true,
    };
    assert_eq!(n(FileFilter::default()), 10_000);
    assert_eq!(n(failed_only), 1000);
    assert_eq!(n(warn), 2500);
    assert_eq!(n(both), 500, "failed AND has a warning");
}

#[test]
fn the_filtered_list_is_computed_once_per_change() {
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.export = big();
    let mut idx = FilesIndex::default();
    let both = FileFilter {
        failed_only: true,
        has_warnings: true,
    };
    // 200 frames over 10k rows with nothing changing: one computation.
    for _ in 0..200 {
        assert_eq!(idx.len(&m, both), 500);
        assert_eq!(idx.row(&m, both, 0).unwrap().job_key, "t/f00000.dds");
    }
    assert_eq!(idx.computed, 1);
    // A change of filter recomputes once ...
    let warn = FileFilter {
        has_warnings: true,
        ..Default::default()
    };
    for _ in 0..50 {
        assert_eq!(idx.len(&m, warn), 2500);
    }
    assert_eq!(idx.computed, 2);
    // ... so does an event that changes a row ...
    m.export.on_event(ev(
        0,
        "t/f00001.dds",
        "t/f00001.png",
        EventKind::Warning(Warning::new(Code::DimNpot, "late")),
    ));
    for _ in 0..50 {
        assert_eq!(idx.len(&m, warn), 2501);
    }
    assert_eq!(idx.computed, 3);
    // ... but progress does not, and no filter needs no index at all.
    m.export.on_event(ev(
        0,
        "t/f00001.dds",
        "t/f00001.png",
        EventKind::Progress {
            stage: Stage::Write,
            done: 1,
            total: 2,
        },
    ));
    assert_eq!(idx.len(&m, warn), 2501);
    assert_eq!(idx.len(&m, FileFilter::default()), 10_000);
    assert_eq!(idx.computed, 3);
}

// ---- The drawer ----

fn drawer_harness(m: AppModel) -> Harness<'static, (AppModel, DrawerState)> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1100.0, 500.0))
        .build_ui_state(
            |ui, (m, st): &mut (AppModel, DrawerState)| sdc_gui::ui::bottom::draw(ui, m, st, false),
            (m, DrawerState::default()),
        );
    h
}

fn model_with(dir: &Path, export: &Path, x: ExportModel) -> AppModel {
    let root = dir.join("project");
    std::fs::create_dir(&root).unwrap();
    let mut m = opened_as_the_app(root, export.to_owned());
    m.export = x;
    m.show_tab(sdc_gui::model::bottom::BottomTab::Files);
    m
}

#[test]
fn copy_cli_command_needs_a_project_and_a_destination() {
    let d = tempfile::tempdir().unwrap();
    let check = |m: AppModel, why: &str| {
        // Draw Files directly. With no project the bottom panel also requires an active mesh review.
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(eframe::egui::vec2(1100.0, 500.0))
            .build_ui_state(
                |ui, (m, st): &mut (AppModel, DrawerState)| {
                    sdc_gui::ui::drawer::files_tab(ui, m, st)
                },
                (m, DrawerState::default()),
            );
        let button = h.get_by_label("Copy CLI command");
        assert_eq!(button.accesskit_node().is_disabled(), !why.is_empty());
        if !why.is_empty() {
            button.hover();
            h.run();
            h.run();
            h.get_by_label(why);
        }
    };
    check(
        AppModel::new(GuiSettings::default(), None, session()),
        "Open a project first",
    );
    let m = opened_unchosen(d.path());
    assert!(m.export_folder_chosen().is_none());
    check(m, "Choose an export folder first");
    let out = d.path().join("chosen");
    let other = tempfile::tempdir().unwrap();
    check(model_with(other.path(), &out, ExportModel::default()), "");
    let also = tempfile::tempdir().unwrap();
    let mut m = opened_unchosen(also.path());
    m.set_also_location(&out);
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    idle(&mut m);
    assert!(m.export_folder_chosen().is_none());
    assert!(m.also_on());
    check(m, "");
}

#[test]
fn open_export_folder_is_disabled_until_the_folder_exists() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("export");
    let mut h = drawer_harness(model_with(d.path(), &out, ExportModel::default()));
    h.run();
    h.state().0.folder_looks.borrow_mut().settle();
    h.run();
    assert!(h
        .get_by_label("Files: Open export folder (not created yet: export creates it)")
        .accesskit_node()
        .is_disabled());
    let why = h.state().0.export_folder_state(&h.ctx).folder.unwrap_err();
    assert!(why.contains("does not exist yet"), "{why}");
    h.get_by_label("Files: Open export folder (not created yet: export creates it)")
        .click();
    h.run();
    assert!(
        h.state().0.shell.is_empty(),
        "a disabled button queues nothing"
    );
    // Once it exists the button opens it.
    std::fs::create_dir_all(&out).unwrap();
    h.state().0.folder_looks.borrow_mut().stale();
    h.run();
    h.state().0.folder_looks.borrow_mut().settle();
    h.run();
    assert!(!h
        .get_by_label("Files: Open export folder")
        .accesskit_node()
        .is_disabled());
    h.get_by_label("Files: Open export folder").click();
    h.run();
    h.state().0.folder_looks.borrow_mut().settle();
    h.state_mut().0.poll();
    assert_eq!(h.state_mut().0.take_shell(), vec![ShellRequest::Open(out)]);
}

/// H23 through the drawer: its rows choose what Show in Explorer reveals without owning a path (only a click does).
#[test]
fn the_files_list_owns_no_reveal_path_while_drawing() {
    let d = tempfile::tempdir().unwrap();
    let mut h = drawer_harness(model_with(d.path(), d.path(), big()));
    h.run();
    let before = sdc_gui::model::hot_calls(sdc_gui::model::Hot::RevealCopies);
    h.run();
    h.run();
    let owned = sdc_gui::model::hot_calls(sdc_gui::model::Hot::RevealCopies) - before;
    assert!(
        h.query_all_by_label_contains("t/f").count() > 0,
        "no row is drawn"
    );
    assert_eq!(
        owned, 0,
        "the drawer owned {owned} reveal paths while drawing"
    );
}

#[test]
fn the_files_list_draws_only_the_rows_on_screen() {
    let d = tempfile::tempdir().unwrap();
    let mut h = drawer_harness(model_with(d.path(), d.path(), big()));
    h.run();
    h.run();
    let drawn = h.query_all_by_label_contains("t/f").count();
    assert!(drawn > 0 && drawn < 100, "{drawn} rows drawn of 10000");
}

#[test]
fn the_filter_toggles_narrow_the_files_list() {
    let d = tempfile::tempdir().unwrap();
    let mut h = drawer_harness(model_with(d.path(), d.path(), big()));
    h.run();
    h.get_by_label("Failed only 1000").click();
    h.run();
    h.run();
    // Rows 0, 10, 20 ... fail; the first screenful holds only those.
    assert!(h.query_by_label("t/f00001.dds").is_none());
    h.get_by_label("t/f00010.dds");
    h.get_by_label("Has warnings 500").click();
    h.run();
    h.run();
    // Failed AND warned: 0, 20, 40 ...
    assert!(h.query_by_label("t/f00010.dds").is_none(), "no warning");
    h.get_by_label("t/f00020.dds");
    assert_eq!(h.state().1.index.computed, 2, "once per filter change");
}

#[test]
fn has_warnings_explains_which_warnings_it_counts() {
    let d = tempfile::tempdir().unwrap();
    let mut h = drawer_harness(model_with(d.path(), d.path(), ExportModel::default()));
    h.get_by_label("Has warnings").hover();
    h.run();
    h.run();
    h.get_by_label("Only files with warnings not marked as intended");
}

#[test]
fn a_files_row_lists_its_warnings_on_hover() {
    let d = tempfile::tempdir().unwrap();
    let mut x = ExportModel::default();
    x.on_event(ev(
        0,
        "t/a.dds",
        "t/a.png",
        EventKind::FileDiscovered {
            output: "o/t/a.dds".into(),
        },
    ));
    x.on_event(ev(
        1,
        "t/a.dds",
        "t/a.png",
        EventKind::Warning(Warning::new(
            Code::DimNpot,
            "1000x750 is not a power of two; mips will be uneven",
        )),
    ));
    let mut h = drawer_harness(model_with(d.path(), d.path(), x));
    h.run();
    h.run();
    h.get_by_label("1 warning").hover();
    h.run();
    h.run();
    let line = warning_line(&h.state().0.export.rows[0].warnings[0]);
    h.get_by_label_contains(&line);
    assert_eq!(
        warning_line(&h.state().0.export.rows[0].warnings[0]),
        format!(
            "{} ({}): 1000x750 is not a power of two; mips will be uneven",
            Code::DimNpot.as_str(),
            format!("{:?}", Code::DimNpot.severity()).to_lowercase()
        )
    );
}

/// Plan 3c Task 17b (F4): the Files tab heads what the export did besides converting "Export details (n)", so it never
/// shares the name of the Problems tab's Notes pill.
#[test]
fn the_files_tab_heads_its_export_notes_export_details() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export.notes = vec![
        "1 kept at a higher quality target".into(),
        "PGPatcher JSON written: out/pgp.json".into(),
        "not in JSON: rock01 (no normal)".into(),
    ];
    m.show_tab(sdc_gui::model::bottom::BottomTab::Files);
    let mut h = drawer_harness(m);
    h.run();
    h.run();
    assert_eq!(
        h.query_all_by_label("Notes (3)").count(),
        0,
        "no Notes heading in the Files tab"
    );
    h.get_by_label("Export details (3)");
    h.get_by_label("1 kept at a higher quality target");
}

#[test]
fn a_files_row_reveals_the_output_once_written_else_the_source() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("rock.png");
    let out = d.path().join("rock.dds");
    std::fs::write(&src, b"x").unwrap();
    let mut x = ExportModel::default();
    x.on_event(ev(
        0,
        "rock.dds",
        &src.to_string_lossy(),
        EventKind::FileDiscovered {
            output: out.to_string_lossy().replace('\\', "/"),
        },
    ));
    let m = model_with(d.path(), d.path(), x);
    assert_eq!(m.row_reveal_target(&m.export.rows[0]), Some(src.clone()));
    std::fs::write(&out, b"y").unwrap();
    assert_eq!(m.row_reveal_target(&m.export.rows[0]), Some(out));
    std::fs::remove_file(&src).unwrap();
    // The output is still there.
    assert!(m.row_reveal_target(&m.export.rows[0]).is_some());
    // The row's button queues a Reveal.
    let mut h = drawer_harness(m);
    h.run();
    h.get_by_label("Show in Explorer: rock.dds").click();
    h.run();
    assert!(matches!(
        h.state_mut().0.take_shell().as_slice(),
        [ShellRequest::Reveal(_)]
    ));
}

#[test]
fn done_rows_remember_the_output_the_engine_wrote() {
    let mut x = ExportModel::default();
    x.on_event(ev(
        0,
        "a.dds",
        "a.png",
        EventKind::FileDone {
            output: "C:/out/a.dds".into(),
            validation: ValidationSummary {
                passed: true,
                ..Default::default()
            },
            copied_from: None,
        },
    ));
    assert_eq!(
        x.outputs.get("a.dds").map(String::as_str),
        Some("C:/out/a.dds")
    );
}

// ---- The context menus ----

#[test]
fn the_tile_menu_has_show_in_explorer_for_a_single_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.select_item("landscape/rock01.png");
    let menu = m.item_menu();
    let e = menu
        .iter()
        .find(|e| e.label == "Show in Explorer")
        .expect("the entry");
    assert_eq!(e.disabled, None);
    assert_eq!(
        e.action,
        MenuAction::ShowInExplorer("landscape/rock01.png".into())
    );
    assert_eq!(m.run_menu(e.action.clone()), None);
    let want = m.item("landscape/rock01.png").unwrap().input.clone();
    assert_eq!(m.take_shell(), vec![ShellRequest::Reveal(want.clone())]);
    // The file is gone: the entry is off, with the reason, and the command is refused.
    std::fs::remove_file(&want).unwrap();
    // The menu's answer is cached for a second (AG128); the clock did not move here.
    m.stats.borrow_mut().clear();
    let off = m
        .item_menu()
        .into_iter()
        .find(|e| e.label == "Show in Explorer")
        .unwrap();
    assert!(off.disabled.unwrap().contains("is not on disk"));
    assert!(m.run_menu(off.action).is_some());
    assert!(m.take_shell().is_empty());
    // Two or more selected: the bulk menu has no single file to show.
    m.select_item("landscape/leaf.png");
    m.click_item("landscape/rock01.png", true, false);
    assert!(m.item_menu().iter().all(|e| e.label != "Show in Explorer"));
}

#[test]
fn the_slot_menu_shows_the_member_that_fills_the_slot() {
    use sdc_gui::model::sets::SlotKind;
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let menu = m.slot_menu("landscape/rock01", SlotKind::Diffuse);
    let e = menu
        .iter()
        .find(|e| e.label == "Show in Explorer")
        .expect("the entry");
    assert!(matches!(&e.action, MenuAction::ShowInExplorer(k) if k == "landscape/rock01.png"));
}

// ---- Task 6 carry-over: stat cache, pace without skips ----

#[test]
fn stats_are_made_once_a_second() {
    let t0 = Instant::now();
    let d = tempfile::tempdir().unwrap();
    let mut c = sdc_gui::model::shell::StatCache::default();
    for i in 0..100 {
        assert!(c.is_dir(d.path(), at(t0, i)));
        assert!(!c.is_file(&d.path().join("x"), at(t0, i)));
    }
    assert_eq!(c.stats, 2, "100 frames, two paths: two stats");
    c.is_dir(d.path(), at(t0, 1500));
    assert_eq!(c.stats, 3, "re-checked after a second");
}

#[test]
fn skips_stay_out_of_the_rate_but_count_as_done() {
    let t0 = Instant::now();
    let mut x = ExportModel::default();
    x.pace = Some(Pace::new(t0));
    for i in 0..40 {
        let (job, png) = (format!("a/{i}.dds"), format!("a/{i}.png"));
        x.on_event_at(
            ev(i, &job, &png, skipped(SkipKind::UpToDate)),
            at(t0, 100 * i),
        );
    }
    let p = x.pace.as_ref().unwrap();
    assert_eq!(p.rate(at(t0, 4000)), 0.0);
    assert!(p.eta(40, 100, at(t0, 4000)).is_none(), "no ETA from skips");
}

/// Note LG10: a check in place reads and decodes a DDS, so it is work for the rate and the ETA, though it ends as
/// an up-to-date skip. A passed and a failed check both count; a plain skip beside them does not (the control above).
#[test]
fn checks_in_place_count_as_work_in_the_rate() {
    use engine::api::{CHECKED_IN_PLACE, CHECKED_IN_PLACE_FAILED};
    let t0 = Instant::now();
    let mut x = ExportModel::default();
    x.pace = Some(Pace::new(t0));
    let reasons = [
        format!("up to date; {CHECKED_IN_PLACE}"),
        format!("up to date; {CHECKED_IN_PLACE_FAILED}"),
        "up to date".to_string(),
    ];
    for (i, reason) in reasons.into_iter().enumerate() {
        let (job, png) = (format!("a/{i}.dds"), format!("a/{i}.png"));
        let kind = EventKind::FileSkipped {
            kind: SkipKind::UpToDate,
            code: None,
            reason,
            check_passed: None,
            not_written: None,
        };
        x.on_event_at(ev(i as u64, &job, &png, kind), at(t0, 100 * i as u64));
    }
    let p = x.pace.as_ref().unwrap();
    // Two checks in the 2 s so far: 1 file/s.
    assert!((p.rate(at(t0, 2000)) - 1.0).abs() < 1e-9);
    assert!(p.eta(3, 100, at(t0, 2000)).is_some());
}

/// Audit 2026-10-15 item 6: pack-source skips drop the raw maps' rows (paths compared with `\` and `/` equal) and
/// later events still reach the right rows; the paths keep the engine's spelling.
#[test]
fn packed_source_skips_drop_rows_and_later_events_find_the_rest() {
    let mut x = ExportModel::default();
    for (i, n) in ["a", "b", "c", "d"].iter().enumerate() {
        x.on_event(ev(
            i as u64,
            &format!("t/{n}.dds"),
            &format!(r"C:\m\t\{n}.png"),
            EventKind::FileDiscovered {
                output: format!("o/t/{n}.dds"),
            },
        ));
    }
    for (i, n) in ["a", "c"].iter().enumerate() {
        let mut e = ev(
            10 + i as u64,
            "t/x_rmaos.dds",
            &format!("C:/m/t/{n}.png"),
            EventKind::FileSkipped {
                kind: SkipKind::PackedSource,
                code: None,
                reason: "packed".into(),
                check_passed: None,
                not_written: None,
            },
        );
        e.job = None;
        x.on_event(e);
    }
    x.on_event(ev(20, "t/d.dds", r"C:\m\t\d.png", failed("boom")));
    x.on_event(ev(21, "t/b.dds", r"C:\m\t\b.png", EventKind::FileStarted));
    let rows: Vec<(&str, &str, String)> = x
        .rows
        .iter()
        .map(|r| (r.job_key.as_str(), r.path.as_str(), r.state.label()))
        .collect();
    assert_eq!(
        rows,
        [
            ("t/b.dds", r"C:\m\t\b.png", "running".to_string()),
            ("t/d.dds", r"C:\m\t\d.png", "failed: boom".to_string()),
        ]
    );
}

/// Review minor 4: another folder or a new export makes the drawer forget its cached file checks.
#[test]
fn the_drawer_forgets_its_file_checks_on_a_new_epoch() {
    let d = tempfile::tempdir().unwrap();
    let mut h = drawer_harness(model_with(d.path(), d.path(), ExportModel::default()));
    h.run();
    let now = Instant::now();
    let p = d.path().join("x");
    h.state_mut().1.stats.is_file(&p, now);
    let before = h.state().1.stats.stats;
    h.state_mut().1.stats.is_file(&p, now);
    assert_eq!(h.state().1.stats.stats, before, "cached");
    h.state_mut().0.drawer_epoch += 1;
    h.run();
    let mid = h.state().1.stats.stats;
    h.state_mut().1.stats.is_file(&p, now);
    assert_eq!(h.state().1.stats.stats, mid + 1, "asked again");
}

/// Note RJ2: the two Files filters are pills, as in the other columns, with how many files a click on each would list.
/// Catches the frameless toggles, a count that leaves the other filter out, and the counts read again each frame.
#[test]
fn the_files_filters_are_pills_with_counts() {
    use eframe::egui::Shape;
    let d = tempfile::tempdir().unwrap();
    let mut h = drawer_harness(model_with(d.path(), d.path(), big()));
    h.run();
    h.run();
    for name in ["Failed only 1000", "Has warnings 2500"] {
        let r = h.get_by_label(name).rect();
        assert!(
            support::shapes(&h).iter().any(|s| matches!(s, Shape::Rect(p)
                if p.fill.a() > 0 && p.corner_radius.nw == 10 && p.rect.expand(1.5).contains_rect(r) && r.expand(1.5).contains_rect(p.rect))),
            "{name} has no pill behind it"
        );
    }
    // A count is what a click would list (HP4), and a pill that is on counts the list itself.
    for (click, names) in [
        ("Failed only 1000", ["Failed only 1000", "Has warnings 500"]),
        ("Has warnings 500", ["Failed only 500", "Has warnings 500"]),
        ("Failed only 500", ["Failed only 500", "Has warnings 2500"]),
    ] {
        h.get_by_label(click).click();
        h.run();
        h.run();
        for n in names {
            h.get_by_label(n);
        }
    }
    assert_eq!(h.state().1.index.counted, 1, "counted once, not per frame");
}

#[test]
fn problems_rebuild_only_at_the_edges_of_a_running_export() {
    use sdc_gui::model::bottom::{problems, problems_builds};
    let mut m = AppModel::placeholder(GuiSettings::default());
    problems(&m);
    let before = problems_builds(&m);
    m.export.running = Some(engine::api::CancelToken::default());
    problems(&m);
    assert_eq!(problems_builds(&m), before + 1);
    for i in 0..100 {
        discovered(&mut m.export, i);
        problems(&m);
    }
    m.export.running = None;
    problems(&m);
    assert_eq!(problems_builds(&m) - before, 2);
}

#[test]
fn the_warning_filter_indexes_live_owners_once() {
    use sdc_gui::model::bottom::{intended_key, At};
    use sdc_gui::model::{code_text, hot_calls, Hot};
    let visits = [100, 200].map(|n| {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::opened(d.path());
        let item = m.items[0].clone();
        m.items.clear();
        let code = Code::ChkGreenGuess;
        for i in 0..n {
            discovered(&mut m.export, i);
            let job = format!("t/f{i:05}.dds");
            let mut file = item.clone();
            file.key = format!("t/f{i:05}.png");
            file.job_key = job.clone();
            file.warnings.clear();
            m.export.on_event(ev(
                0,
                &job,
                &file.key,
                EventKind::Warning(Warning::new(code, "guess")),
            ));
            m.items.push(file);
        }
        let mark = intended_key(
            &At::File("t/f00000.dds".into()),
            code.as_str(),
            &code_text::shown_for(Some(code), "guess"),
        );
        m.sets_doc.as_mut().unwrap().set_intended(&mark, true);
        let f = FileFilter {
            has_warnings: true,
            ..Default::default()
        };
        let before = hot_calls(Hot::WarningVisits);
        assert_eq!(FilesIndex::default().len(&m, f), n - 1);
        hot_calls(Hot::WarningVisits) - before
    });
    assert_eq!(visits, [100, 200]);
}
