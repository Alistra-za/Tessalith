//! Note FB1 (review C2, amendment B): a project never inherits another project's export folder from `gui.toml`; the
//! header's `Export to:` chip says `not chosen` until one is, and its Export button reads `Review {n} files` until
//! Review would write without skipping anything (Note FI5 amended FB1's "chip only when chosen").
use crate::support;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::meshes::MeshesModel;
use sdc_gui::model::AppModel;
use sdc_gui::settings::{GuiSettings, MeshesSettings};
use sdc_gui::ui::meshes::UndoTarget;
use support::idle;
use support::*;

const NO_FOLDER: &str = "No export folder chosen";

/// The mod fixture opened with `gui.toml` holding another mod's export folder and no per-project choice.
fn fresh(dir: &std::path::Path) -> AppModel {
    let settings = GuiSettings {
        export_folder: Some(dir.join("other-mod")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(mod_folder(dir));
    idle(&mut m);
    m
}

#[test]
fn a_fresh_project_does_not_inherit_the_gui_toml_export_folder() {
    let d = tempfile::tempdir().unwrap();
    let m = fresh(d.path());
    assert_eq!(m.export_folder_chosen(), None);
    assert_eq!(m.export_root(), m.root.clone().unwrap().join("sdc-out"));
    assert_eq!(m.review_gate(), Err(NO_FOLDER.to_string()));
}

#[test]
fn picking_a_folder_clears_the_blocker() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fresh(d.path());
    let out = d.path().join("out");
    m.set_export_folder(out.clone());
    idle(&mut m);
    assert_eq!(m.export_folder_chosen(), Some(out.clone()));
    assert_eq!(m.export_root(), out);
    assert_ne!(m.review_gate(), Err(NO_FOLDER.to_string()));
}

/// Review Focus 1: with no usable project file the pick lives in `gui.toml` (Note BV6), so it counts as chosen, or the
/// user could never export.
#[test]
fn without_a_usable_project_file_gui_toml_still_counts() {
    let d = tempfile::tempdir().unwrap();
    let other = d.path().join("other-mod");
    // No folder open at all.
    let m = AppModel::new(
        GuiSettings {
            export_folder: Some(other.clone()),
            ..GuiSettings::default()
        },
        None,
        session(),
    );
    assert_eq!(m.export_folder_chosen(), Some(other.clone()));

    // A project file that does not parse: read-only, so the folder is picked into gui.toml.
    let root = mod_folder(d.path());
    std::fs::write(root.join("sdc-project.toml"), "target = [\n").unwrap();
    let mut m = AppModel::new(
        GuiSettings {
            export_folder: Some(other.clone()),
            ..GuiSettings::default()
        },
        None,
        session(),
    );
    m.open_folder(root);
    idle(&mut m);
    assert!(m.sets_doc.as_ref().unwrap().read_only());
    assert_eq!(m.export_folder_chosen(), Some(other));
    let out = d.path().join("out");
    m.set_export_folder(out.clone());
    assert_eq!(m.settings.export_folder, Some(out.clone()));
    assert_eq!(m.export_folder_chosen(), Some(out));
}

#[test]
fn header_export_reads_review_until_clean() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fresh(d.path());
    m.set_export_folder(d.path().join("out"));
    idle(&mut m);
    // The fixture has textures that are undecided.
    assert!(m.undecided() > 0);
    assert!(
        m.header_export_text().starts_with("Review "),
        "{}",
        m.header_export_text()
    );
    assert!(!m.export_is_clean());
    decide_all(&mut m);
    idle(&mut m);
    assert_eq!(m.undecided(), 0);
    let n = m.export_files();
    let files = format!("{n} file{}", if n == 1 { "" } else { "s" });
    // E3: a clean project still reads Review; only the project's opt-out turns the label into a write.
    assert_eq!(m.header_export_text(), format!("Review {files}…"));
    assert!(m.export_is_clean());
    // This fixture keeps warning rows (a 3 px diffuse, a landscape set with no `_n`), and any problem row keeps the
    // label on Review even with the project's opt-out (export_shell.rs holds the row-free write-now label).
    m.set_export_without_review(true);
    assert!(m.has_problem_rows(), "guard: the fixture has problem rows");
    assert_eq!(m.header_export_text(), format!("Review {files}…"));
    m.set_export_without_review(false);
    // Note FC14 (final review, minor): a blocked NIF edit is skipped, never written, so it keeps the project clean;
    // one Review's Export would write does not.
    let nif = |blocked: Option<&str>| sdc_gui::model::meshes::NifReviewRow {
        path: r"meshes\x.nif".into(),
        mod_name: "My Mod".into(),
        draft: Default::default(),
        draft_unsaved: false,
        kept_backup: None,
        record: r".sdc\nif-edits\meshes\x.nif.sdc-nifedit.toml".into(),
        record_move_aside: None,
        draft_backup: None,
        export_note: None,
        draft_removals: vec![],
        nif_matches: false,
        blocked: blocked.map(String::from),
        foreign: None,
        answer: None,
        compaction: None,
    };
    m.set_nif_review_rows(vec![nif(Some("its NIF changed on disk"))]);
    assert!(m.export_is_clean());
    m.set_nif_review_rows(vec![nif(None)]);
    assert!(!m.export_is_clean());
    assert!(
        m.header_export_text().starts_with("Review "),
        "a NIF edit Review's Export would write keeps the label on Review, opt-out or not: {}",
        m.header_export_text()
    );
}

fn nif_row(blocked: Option<&str>) -> sdc_gui::model::meshes::NifReviewRow {
    sdc_gui::model::meshes::NifReviewRow {
        path: r"meshes\x.nif".into(),
        mod_name: "My Mod".into(),
        draft: Default::default(),
        draft_unsaved: false,
        kept_backup: None,
        record: r".sdc\nif-edits\meshes\x.nif.sdc-nifedit.toml".into(),
        record_move_aside: None,
        draft_backup: None,
        export_note: None,
        draft_removals: vec![],
        nif_matches: false,
        blocked: blocked.map(String::from),
        foreign: None,
        answer: None,
        compaction: None,
    }
}

/// A decided project with a folder chosen, so only the NIF rows decide the header's verb.
fn decided_with_folder(dir: &std::path::Path) -> AppModel {
    let mut m = fresh(dir);
    m.set_export_folder(dir.join("out"));
    idle(&mut m);
    decide_all(&mut m);
    idle(&mut m);
    assert_eq!(m.undecided(), 0);
    m
}

fn files(m: &AppModel) -> String {
    let n = m.export_files();
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

/// Note FI7 (4a): a pending NIF edit makes the header `Review …`, which writes nothing, so it counts the edit.
#[test]
fn the_header_counts_pending_nif_edits() {
    let d = tempfile::tempdir().unwrap();
    let mut m = decided_with_folder(d.path());
    m.set_nif_review_rows(vec![nif_row(None)]);
    let f = files(&m);
    assert_eq!(m.header_export_text(), format!("Review {f} + 1 NIF edit…"));
    assert_eq!(m.review_button_text(), format!("Export {f} + 1 NIF edit"));
}

/// Review Focus 6: Review's button names only the NIF edits its Export writes; a blocked one joins the skip list.
#[test]
fn the_export_button_does_not_count_a_blocked_nif_edit() {
    let d = tempfile::tempdir().unwrap();
    let mut m = decided_with_folder(d.path());
    m.set_nif_review_rows(vec![
        nif_row(Some("Resolve the conflicts first.")),
        nif_row(None),
    ]);
    let f = files(&m);
    assert_eq!(m.header_export_text(), format!("Review {f} + 2 NIF edits…"));
    assert_eq!(
        m.review_button_text(),
        format!("Export {f} + 1 NIF edit (skip 1 NIF edit)")
    );
    assert!(m.review_gate().is_ok(), "the button stays enabled");
    // Only blocked rows: nothing to write, only a skip.
    m.set_nif_review_rows(vec![nif_row(Some("x"))]);
    assert_eq!(
        m.review_button_text(),
        format!("Export {f} (skip 1 NIF edit)")
    );
}

/// Note FI7 (4a, round 2), E3: the header label counts every pending NIF edit (it reads Review) and its click
/// opens Review; the model's `export_clicked` (the CA1 path the Review opt-out takes) writes the files at once and
/// names no blocked NIF edit as written. The write-now label with a blocked row is in export_shell.rs.
#[test]
fn a_clean_header_export_names_no_blocked_nif_edit() {
    let d = tempfile::tempdir().unwrap();
    let mut m = decided_with_folder(d.path());
    m.set_nif_review_rows(vec![nif_row(Some("its NIF changed on disk"))]);
    assert!(m.export_is_clean());
    let f = files(&m);
    assert_eq!(
        m.header_export_text(),
        format!("Review {f} + 1 NIF edit…"),
        "Review counts every pending NIF edit"
    );
    m.header_export_clicked();
    assert!(m.review.is_some() && m.export.running.is_none());
    m.close_review();
    m.export_clicked();
    idle(&mut m);
    assert!(m.review.is_none(), "{}", m.status_line);
    assert!(m.export.summary.is_some(), "{}", m.status_line);
    assert!(!m.take_nif_export_due(), "no NIF edit was written");
}

#[test]
fn without_a_chosen_folder_the_text_is_review_even_when_everything_is_decided() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fresh(d.path());
    decide_all(&mut m);
    assert_eq!(m.undecided(), 0);
    assert!(m.header_export_text().starts_with("Review "));
    assert!(!m.export_is_clean());
}

fn harness(m: AppModel) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h
}

/// Note FI5 (O2; supersedes FB1's "chip only when chosen"): a project is open and none is chosen, so the header says so.
#[test]
fn the_header_says_the_folder_is_not_chosen() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(fresh(d.path()));
    h.run();
    h.get_by_role_and_label(Role::Button, "Export to: not chosen");
    assert_eq!(h.query_all_by_label("More export options").count(), 0);
    h.get_by_label("Export to: not chosen").click();
    h.run();
    h.get_by_label("Open export folder (none chosen yet)")
        .hover();
    h.run();
    h.get_by_label("No export folder chosen yet");
    h.key_press(eframe::egui::Key::Escape);
    h.run();
    // Once chosen it names the folder.
    let m = h.state_mut();
    m.set_export_folder(d.path().join("out"));
    idle(m);
    h.run();
    assert_eq!(h.query_all_by_label_contains("Export to:").count(), 1);
    assert_eq!(h.query_all_by_label("Export to: not chosen").count(), 0);
    h.get_by_label_contains("Export to: ").click();
    h.run();
    h.state().folder_looks.borrow_mut().settle();
    h.run();
    h.get_by_label("Open export folder (not created yet: export creates it)")
        .hover();
    h.run();
    h.get_by_label(&format!(
        "The export folder does not exist yet: {}. Export creates it.",
        d.path().join("out").display()
    ));
}

/// Note FI5 (A4, Important 7): with no project the `gui.toml` folder is not shown (it vanishes when one opens), so the
/// menu is `More`; a project with no choice of its own then reads `Export to: not chosen`.
#[test]
fn the_start_screen_shows_more_even_with_a_gui_toml_folder() {
    let d = tempfile::tempdir().unwrap();
    let m = AppModel::new(
        GuiSettings {
            export_folder: Some(d.path().join("out")),
            ..GuiSettings::default()
        },
        None,
        session(),
    );
    assert!(m.export_folder_chosen().is_some());
    let mut h = harness(m);
    h.run();
    h.get_by_role_and_label(Role::Button, "More export options");
    assert_eq!(h.query_all_by_label_contains("Export to:").count(), 0);
    let root = mod_folder(d.path());
    h.state_mut().open_folder(root);
    idle(h.state_mut());
    h.run();
    h.get_by_role_and_label(Role::Button, "Export to: not chosen");
    assert_eq!(h.query_all_by_label("More export options").count(), 0);
}

type UndoH = Harness<'static, (AppModel, MeshesModel, Option<String>)>;

/// The Meshes header before and during a NIF edit. The Textures history is active until there is a NIF target.
fn undo_harness(dir: &std::path::Path) -> UndoH {
    let mut meshes = MeshesModel::new(None, MeshesSettings::default());
    meshes.procs = sdc_gui::model::meshes::no_procs;
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, (m, me, step): &mut (AppModel, MeshesModel, Option<String>)| {
                sdc_gui::ui::header::set_meshes_view(ui.ctx(), true);
                let target = step.as_ref().map(|s| UndoTarget {
                    can_undo: true,
                    can_redo: false,
                    undo_label: Some(s.clone()),
                    redo_label: None,
                });
                ui.ctx().data_mut(|d| {
                    d.insert_temp(eframe::egui::Id::unique("nif-undo-target"), target)
                });
                sdc_gui::ui::header::draw(ui, m, Some(&mut *me));
            },
            (fresh(dir), meshes, None),
        );
    h
}

/// Note FI5 (A19): the Undo slot has a fixed width, so a long NIF step label does not move `MO2…` and the rest of the row.
#[test]
fn undo_text_does_not_move_the_header() {
    let d = tempfile::tempdir().unwrap();
    let mut h = undo_harness(d.path());
    h.run_steps(4);
    let (mo2, undo) = (
        h.get_by_label("MO2…").rect(),
        header_undo(&h, "Undo").rect(),
    );
    let style = h.ctx.global_style();
    let font = eframe::egui::TextStyle::Button.resolve(&style);
    let expected = h.ctx.fonts_mut(|f| {
        ["Undo NIF edit", "Redo NIF edit"]
            .iter()
            .map(|label| {
                f.layout_no_wrap((*label).into(), font.clone(), eframe::egui::Color32::WHITE)
                    .size()
                    .x
            })
            .fold(0.0, f32::max)
    }) + 2.0 * style.spacing.button_padding.x;
    assert!(
        (undo.width() - expected).abs() < 0.5,
        "{undo:?} vs {expected}"
    );
    let long = "Add alpha to every shape";
    h.state_mut().2 = Some(long.to_string());
    h.run_steps(4);
    let b = header_undo(&h, "Undo");
    // E28: the name holds the whole step.
    assert_eq!(
        b.accesskit_node().label().as_deref(),
        Some(format!("Undo (NIF edit history): {long}").as_str())
    );
    assert_eq!(b.rect(), undo, "the slot");
    assert_eq!(h.get_by_label("MO2…").rect().min.x, mo2.min.x);
    // Opening the edit kept the same Meshes slot. The hover names the step.
    b.hover();
    h.run();
    h.get_by_label_contains(&format!("Undo NIF edit: {long}"));
}

#[test]
fn the_export_picker_starts_in_the_last_export_folder_then_the_project() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_unchosen(d.path());
    let root = m.root.clone().unwrap();
    std::fs::create_dir(m.settings.export_folder.as_ref().unwrap()).unwrap();
    let (backend, specs) = recording_picker(None);
    m.picker.set_backend(backend.clone());
    let start = |m: &mut AppModel| {
        assert!(m.pick_export_folder(&eframe::egui::Context::default()));
        wait_picker(m);
        specs.lock().unwrap().pop().unwrap().start
    };
    assert_eq!(start(&mut m).as_ref(), Some(&root));
    let last = d.path().join("last");
    std::fs::create_dir(&last).unwrap();
    m.settings.last_export_folder = Some(last.clone());
    assert_eq!(start(&mut m).as_ref(), Some(&last));
    let chosen = d.path().join("chosen");
    std::fs::create_dir(&chosen).unwrap();
    choose_export(&mut m, chosen.clone());
    assert_eq!(start(&mut m).as_ref(), Some(&chosen));
    std::fs::remove_dir(chosen).unwrap();
    assert_eq!(start(&mut m).as_ref(), Some(&last));
    std::fs::remove_dir(last).unwrap();
    assert_eq!(start(&mut m), Some(root));

    let mut m = AppModel::new(m.settings.clone(), None, session());
    m.picker.set_backend(backend);
    for expected in [Some(d.path().to_owned()), None] {
        assert_eq!(start(&mut m), expected);
        m.settings.recent = vec![d.path().join("missing/project")];
    }
}

#[test]
fn the_export_picker_sends_missing_start_candidates_to_the_worker_in_order() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_unchosen(d.path());
    let root = m.root.clone().unwrap();
    let chosen = d.path().join("missing-chosen");
    let last = d.path().join("missing-last");
    choose_export(&mut m, chosen.clone());
    m.settings.last_export_folder = Some(last.clone());
    let (backend, specs) = recording_picker(None);
    m.picker.set_backend(backend);

    assert!(m.pick_export_folder(&eframe::egui::Context::default()));
    wait_picker(&mut m);
    let spec = specs.lock().unwrap().pop().unwrap();
    assert_eq!(spec.start_candidates, [chosen, last, root.clone()]);
    assert_eq!(spec.start, Some(root));
}

#[test]
fn without_a_project_the_export_picker_passes_the_unchecked_recent_parent_to_the_worker() {
    let d = tempfile::tempdir().unwrap();
    let last = d.path().to_owned();
    let recent_parent = d.path().join("missing");
    let settings = GuiSettings {
        last_export_folder: Some(last.clone()),
        recent: vec![recent_parent.join("project")],
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    let (backend, specs) = recording_picker(None);
    m.picker.set_backend(backend);

    assert!(m.pick_export_folder(&eframe::egui::Context::default()));
    wait_picker(&mut m);
    let spec = specs.lock().unwrap().pop().unwrap();
    assert_eq!(spec.start_candidates, [last.clone(), recent_parent]);
    assert_eq!(spec.start, Some(last));
}

#[test]
fn review_lists_the_blocker_and_its_choose_button_picks_the_folder() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fresh(d.path());
    let out = d.path().join("picked");
    let root = m.root.clone().unwrap();
    let (backend, specs) = recording_picker(Some(out.clone()));
    m.picker.set_backend(backend);
    m.open_review();
    let mut h = harness(m);
    h.run();
    // The footer repeats the gate's reason; the Blockers column has its own row.
    assert!(h.query_all_by_label(NO_FOLDER).count() >= 1);
    // The missing folder counts in the heading, because the gate enforces it (Note FB4).
    h.get_by_label("Blockers (1)");
    // Rule 5.4: the button draws its own name, and Review has no bare `Choose…`.
    h.get_by_role_and_label(Role::Button, "Choose the export folder…");
    assert_eq!(
        h.query_all_by_role(Role::Button)
            .filter(|n| n.accesskit_node().label().as_deref() == Some("Choose…"))
            .count(),
        0
    );
    h.get_by_label("Choose the export folder…").click();
    h.step();
    wait_picker(h.state_mut());
    idle(h.state_mut());
    assert_eq!(h.state().export_folder_chosen(), Some(out));
    let specs = specs.lock().unwrap();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].start, Some(root));
    h.run();
    assert_eq!(h.query_all_by_label(NO_FOLDER).count(), 0);
    h.get_by_label("Blockers (0)");
}

/// Note FI5 (O4): the stacked layout draws the export folder row too, under `Blockers (1)`. A guard: it held before.
#[test]
fn the_export_folder_row_shows_in_the_stacked_review() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fresh(d.path());
    m.open_review();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h.get_by_label("Blockers (1)");
    assert!(h.query_all_by_label(NO_FOLDER).count() >= 1);
    h.get_by_role_and_label(Role::Button, "Choose the export folder…");
}

/// Note FI5 (A5, O4): with no folder chosen nothing in the window shows a `sdc-out` path. The Also column is headed
/// `Also folders go in`, its location says the export folder is not chosen yet, and JSON lines are relative to it.
#[test]
fn no_sdc_out_path_is_shown_before_a_folder_is_chosen() {
    use engine::config::{GreenConvention, Subtype};
    use sdc_gui::model::Answer;
    let d = tempfile::tempdir().unwrap();
    let mut m = fresh(d.path());
    m.decide("landscape/rock01.png", Answer::Subtype(Subtype::PbrAlbedo));
    m.decide(
        "landscape/rock01_normal.png",
        Answer::Subtype(Subtype::PbrNormal),
    );
    m.decide(
        "landscape/rock01_normal.png",
        Answer::Green(GreenConvention::Directx),
    );
    idle(&mut m);
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    idle(&mut m);
    assert!(m.also_on() && m.export_folder_chosen().is_none());
    m.open_review();
    m.review.as_mut().unwrap().options_open = true;
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1400.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    // Every label and value in the window, then the hover of the two Choose buttons.
    let all = |h: &Harness<'static, AppModel>| -> Vec<String> {
        h.query_all(egui_kittest::kittest::by().predicate(|_| true))
            .flat_map(|n| {
                let a = n.accesskit_node();
                [a.label(), a.value()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    assert!(
        !all(&h).iter().any(|t| t.contains("sdc-out")),
        "{:?}",
        all(&h)
    );
    h.get_by_label("Also folders go in");
    assert_eq!(h.query_all_by_label_contains("Export location").count(), 0);
    h.get_by_label_contains("Also folders go in: the export folder (not chosen yet)");
    h.get_by_role_and_label(Role::Button, "Choose where the Also folders go…")
        .hover();
    h.run();
    assert!(!all(&h).iter().any(|t| t.contains("sdc-out")));
    h.get_by_role_and_label(Role::Button, "Choose the export folder…")
        .hover();
    h.run();
    assert!(!all(&h).iter().any(|t| t.contains("sdc-out")));
    // The JSON line, if it is drawn (the footer scrolls): it is relative to the export folder.
    // (Task 4: the "Also updated:" line's `generated.json` lives in the project folder, not the export folder; its
    // `manifest.jsonl` is under the export folder and reads relative to it too.)
    let also: Vec<String> = all(&h)
        .into_iter()
        .filter(|t| t.starts_with("manifest.jsonl ("))
        .collect();
    assert!(
        !also.is_empty() && also.iter().all(|t| t.contains("(‹export folder›\\")),
        "{also:?}"
    );
    let json: Vec<String> = all(&h)
        .into_iter()
        .filter(|t| {
            t.contains(".json")
                && !t.starts_with("generated.json")
                && !t.starts_with("manifest.jsonl")
        })
        .collect();
    assert!(
        json.iter().all(|t| t.starts_with("‹export folder›\\")),
        "{json:?}"
    );
    assert!(!json.is_empty(), "the JSON line is drawn");
}

/// A clean project with no folder chosen does not write into `sdc-out`: the click opens Review instead.
#[test]
fn exporting_without_a_chosen_folder_opens_review_and_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fresh(d.path());
    decide_all(&mut m);
    m.export_clicked();
    assert!(m.review.is_some());
    assert!(!m.root.clone().unwrap().join("sdc-out").exists());
}

/// Note FB1 (NIF team GD5): NIF edits need a chosen folder too; they never go to `<root>\sdc-out`.
#[test]
fn nif_edits_need_a_chosen_folder() {
    let d = tempfile::tempdir().unwrap();
    // gui.toml names a folder but no project is open.
    let m = AppModel::new(
        GuiSettings {
            export_folder: Some(d.path().join("other-mod")),
            ..GuiSettings::default()
        },
        None,
        session(),
    );
    assert_eq!(m.nif_export_root(), Some(d.path().join("other-mod")));
    // A fresh project does not inherit it, so there is no root (not `<root>\sdc-out`).
    let mut m = fresh(d.path());
    assert_eq!(m.nif_export_root(), None);
    let x = d.path().join("x");
    m.set_export_folder(x.clone());
    idle(&mut m);
    assert_eq!(m.nif_export_root(), Some(x));
}

/// An empty project has nothing to write, so its Export is never accent "ready" (A12 withheld it too).
#[test]
fn an_empty_project_is_not_clean() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(&root).unwrap();
    let mut m = AppModel::new(GuiSettings::default(), None, session());
    m.open_folder(root);
    idle(&mut m);
    m.set_export_folder(d.path().join("out"));
    idle(&mut m);
    assert_eq!(m.export_files(), 0);
    assert!(!m.export_is_clean());
    assert_eq!(m.header_export_text(), "Review 0 files…");
}

#[test]
fn no_folder_open_draws_no_export_button() {
    let m = AppModel::new(GuiSettings::default(), None, session());
    assert_eq!(m.header_export_text(), "Export");
    assert_eq!(header_export_action(&harness(m)), None);
}

/// Note FI18 (3; HANDOFF 2026-11-01 owed item 3): with no folder open the header counts pending NIF edits as the
/// project case does (Note FI7): `Review k NIF edit(s)`, blocked ones included; none pending keeps plain "Export".
#[test]
fn no_folder_open_counts_pending_nif_edits() {
    let mut m = AppModel::new(GuiSettings::default(), None, session());
    m.set_nif_review_rows(vec![]);
    assert_eq!(m.header_export_text(), "Export");
    m.set_nif_review_rows(vec![nif_row(None)]);
    assert_eq!(m.header_export_text(), "Review 1 NIF edit…");
    m.set_nif_review_rows(vec![
        nif_row(None),
        nif_row(Some("its NIF changed on disk")),
    ]);
    assert_eq!(m.header_export_text(), "Review 2 NIF edits…");
}

/// Note KG: with no folder open, the header's `Review 1 NIF edit…` opens Review: no edit panel may be open to do it.
#[test]
fn the_no_project_review_button_opens_review() {
    let mut m = AppModel::new(GuiSettings::default(), None, session());
    m.set_nif_review_rows(vec![nif_row(None)]);
    let mut h = harness(m);
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Review 1 NIF edit…")
        .click();
    h.run_steps(4);
    assert!(h.state().review.is_some());
}

/// Note KG: a closed NIF edit that is not read yet is no reason to export without Review.
#[test]
fn a_nif_edit_not_read_yet_opens_review() {
    use sdc_gui::model::meshes::nif_edit::CLOSED_WAITS;
    for (why, opens) in [
        (CLOSED_WAITS, true),
        ("Resolve the conflicts first.", false),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = decided_with_folder(d.path());
        m.set_nif_review_rows(vec![nif_row(Some(why))]);
        m.export_clicked();
        assert_eq!(m.review.is_some(), opens, "{why}");
        assert_eq!(m.export.running.is_none(), opens, "{why}");
        if !opens {
            assert!(m.wait_export_done_queued(std::time::Duration::from_secs(120)));
        }
    }
}

/// Note RH1: a NIF edit whose file on disk the user keeps is not written, so Review lists it as skipped and counts it
/// nowhere; with nothing else to write its Export is off.
#[test]
fn a_kept_nif_file_is_not_counted_as_written() {
    use sdc_gui::model::meshes::export::GuardChoice;
    let row = |answer| sdc_gui::model::meshes::NifReviewRow {
        foreign: Some([1; 32]),
        answer,
        ..nif_row(None)
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = decided_with_folder(d.path());
    let f = files(&m);
    m.set_nif_review_rows(vec![row(Some(GuardChoice::KeepTheirs))]);
    assert_eq!(
        m.review_button_text(),
        format!("Export {f} (skip 1 NIF edit)")
    );
    assert!(m.review_gate().is_ok(), "the textures still export");
    m.open_review();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1500.0, 1080.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h.get_by_label("NIF edits skipped (1)");
    h.get_by_label_contains("you kept the file on disk");
    assert!(h.query_by_label("NIF edits (1)").is_none());
    assert!(h.query_all_by_label_contains("written to").next().is_none());

    let mut m = AppModel::new(
        GuiSettings {
            export_folder: Some(d.path().join("out")),
            ..GuiSettings::default()
        },
        None,
        session(),
    );
    m.set_nif_review_rows(vec![row(None)]);
    assert!(m.review_gate().unwrap_err().starts_with("Answer Keep"));
    m.set_nif_review_rows(vec![row(Some(GuardChoice::KeepTheirs))]);
    assert_eq!(m.review_gate(), Err("Nothing to export".into()));
    assert_eq!(
        m.review_button_text(),
        "Export 0 NIF edits (skip 1 NIF edit)"
    );
    m.set_nif_review_rows(vec![
        row(Some(GuardChoice::Overwrite)),
        row(Some(GuardChoice::KeepTheirs)),
    ]);
    assert_eq!(m.review_gate(), Ok((0, 0)));
    assert_eq!(
        m.review_button_text(),
        "Export 1 NIF edit (skip 1 NIF edit)"
    );
    m.set_nif_review_rows(vec![row(Some(GuardChoice::Overwrite))]);
    assert_eq!(m.review_gate(), Ok((0, 0)));
    assert_eq!(m.review_button_text(), "Export 1 NIF edit");
}

/// Note GH8: a fresh start (no project, no folder, no edit) still says "Open a folder first", not the folder reason.
#[test]
fn fresh_start_with_no_folder_says_open_a_folder_first() {
    let m = AppModel::new(GuiSettings::default(), None, session());
    assert_eq!(m.review_gate(), Err("Open a folder first".to_string()));
}

/// Note GH8: with no project and a folder chosen, Review has nothing to write until a NIF edit is pending.
#[test]
fn meshes_only_with_nothing_to_write_says_open_a_folder() {
    let d = tempfile::tempdir().unwrap();
    let m = AppModel::new(
        GuiSettings {
            export_folder: Some(d.path().join("out")),
            ..GuiSettings::default()
        },
        None,
        session(),
    );
    assert_eq!(m.review_gate(), Err("Open a folder first".to_string()));
    assert_eq!(m.review_button_text(), "Export 0 NIF edits");
}

/// Note ST1: the export folder is looked at on a thread, one look for a path however often it is asked about, and a
/// look that never comes back shows "checking", never another folder's answer.
#[test]
fn the_export_folder_is_looked_at_on_a_thread_once_for_each_path() {
    use sdc_gui::model::shell::CHECKING_FOLDER;
    use std::sync::{mpsc::channel, Arc, Mutex};
    let d = tempfile::tempdir().unwrap();
    let (there, gone) = (d.path().join("there"), d.path().join("gone"));
    std::fs::create_dir(&there).unwrap();
    let mut m = fresh(d.path());
    m.set_export_folder(there.clone());
    idle(&mut m);
    let ctx = eframe::egui::Context::default();
    let callers = Arc::new(Mutex::new(Vec::new()));
    let seen = callers.clone();
    m.folder_looks.get_mut().set_look(move |_| {
        seen.lock().unwrap().push(std::thread::current().id());
        None
    });
    m.export_folder_state(&ctx);
    m.folder_looks.borrow_mut().settle();
    {
        let callers = callers.lock().unwrap();
        let own = std::thread::current().id();
        assert!(!callers.is_empty() && callers.iter().all(|t| *t != own));
    }
    // A new model for the gate: the answer above is not wanted.
    let mut m = fresh(&d.path().join("held"));
    m.set_export_folder(there);
    idle(&mut m);
    let (release, held) = channel::<()>();
    let held = Mutex::new(held);
    m.folder_looks.get_mut().set_look(move |p| {
        let _ = held.lock().unwrap().recv();
        p.metadata().ok().map(|x| x.file_type())
    });
    for _ in 0..50 {
        let state = m.export_folder_state(&ctx);
        assert_eq!(state.label, "Open export folder");
        assert_eq!(state.folder.unwrap_err(), CHECKING_FOLDER);
    }
    assert!(m.open_export_folder(&ctx).is_err() && m.take_shell().is_empty());
    assert_eq!(m.folder_looks.borrow().looks, 1, "one look is out");
    assert!(m.request_close(), "a look that is out holds no close");
    release.send(()).unwrap();
    m.folder_looks.borrow_mut().settle();
    assert!(m.export_folder_state(&ctx).folder.is_ok());
    m.set_export_folder(gone);
    idle(&mut m);
    assert_eq!(
        m.export_folder_state(&ctx).folder.unwrap_err(),
        CHECKING_FOLDER
    );
    drop(release);
    m.folder_looks.borrow_mut().settle();
    let why = m.export_folder_state(&ctx).folder.unwrap_err();
    assert!(why.contains("does not exist yet"), "{why}");
}

/// Note ST1: the rechecks a return to the window asks for are that project's. Another one opened while the export
/// folder's look is out drops them.
#[test]
fn a_return_to_one_projects_window_rechecks_nothing_of_another() {
    use std::sync::{mpsc::channel, Mutex};
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let mut m = fresh(&d.path().join("a"));
    m.set_export_folder(out);
    idle(&mut m);
    let (release, held) = channel::<()>();
    let held = Mutex::new(held);
    m.folder_looks.get_mut().set_look(move |p| {
        let _ = held.lock().unwrap().recv();
        p.metadata().ok().map(|x| x.file_type())
    });
    let ctx = eframe::egui::Context::default();
    m.check_sources_on_focus(&ctx);
    assert!(!m.take_due_rechecks(&ctx), "the look is held");
    m.open_folder(mod_folder(&d.path().join("b")));
    idle(&mut m);
    assert!(!m.take_due_rechecks(&ctx), "another project");
    drop(release);
    m.folder_looks.borrow_mut().settle();
    assert!(!m.take_due_rechecks(&ctx), "dropped for good");
}

/// Note ST1: a look that could not start is no answer, so the rechecks wait for the next return.
#[test]
fn a_look_that_could_not_start_runs_no_recheck() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fresh(d.path());
    m.set_export_folder(d.path().join("out"));
    idle(&mut m);
    let ctx = eframe::egui::Context::default();
    m.folder_looks.get_mut().fail_starts = true;
    m.check_sources_on_focus(&ctx);
    assert!(!m.take_due_rechecks(&ctx));
    assert!(!m.take_due_rechecks(&ctx));
    m.folder_looks.get_mut().fail_starts = false;
    m.check_sources_on_focus(&ctx);
    m.folder_looks.borrow_mut().settle();
    assert!(m.take_due_rechecks(&ctx));
}

/// Note ST1: an answer from before the disk was said to have changed stays due for another look.
#[test]
fn an_answer_from_before_a_change_is_looked_up_again() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fresh(d.path());
    m.set_export_folder(d.path().join("out"));
    idle(&mut m);
    let ctx = eframe::egui::Context::default();
    m.export_folder_state(&ctx);
    m.folder_looks.borrow_mut().stale();
    m.folder_looks.borrow_mut().settle();
    m.export_folder_state(&ctx);
    assert_eq!(m.folder_looks.borrow().looks, 2);
}

/// Note ST1: Open export folder looks at the path again, so Explorer is never handed a file or a folder that is gone.
#[test]
fn open_export_folder_opens_only_a_folder_that_is_still_there() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let mut m = fresh(d.path());
    m.set_export_folder(out.clone());
    idle(&mut m);
    let ctx = eframe::egui::Context::default();
    m.export_folder_state(&ctx);
    m.folder_looks.borrow_mut().settle();
    let click = |m: &mut AppModel| {
        m.open_export_folder(&ctx).unwrap();
        m.folder_looks.borrow_mut().settle();
        m.poll();
        m.take_shell()
    };
    let warned = |m: &AppModel| {
        let said = "is not a folder any more, so it was not opened";
        m.messages
            .entries()
            .filter(|e| e.text.contains(said))
            .count()
    };
    std::fs::remove_dir(&out).unwrap();
    std::fs::write(&out, "").unwrap();
    assert_eq!(click(&mut m), [], "a file in its place");
    assert_eq!(warned(&m), 1);
    std::fs::remove_file(&out).unwrap();
    assert_eq!(click(&mut m), [], "gone");
    assert_eq!(warned(&m), 2);
    std::fs::create_dir(&out).unwrap();
    assert_eq!(
        click(&mut m),
        [sdc_gui::model::shell::ShellRequest::Open(out)]
    );
}

/// Note ST1: the button was drawn enabled; an answer that arrives before the click is handled still gets a word.
#[test]
fn a_click_refused_by_a_newer_answer_says_why() {
    let d = tempfile::tempdir().unwrap();
    let mut m = fresh(d.path());
    m.set_export_folder(d.path().join("gone"));
    idle(&mut m);
    let ctx = eframe::egui::Context::default();
    m.export_folder_state(&ctx);
    m.folder_looks.borrow_mut().settle();
    let why = m.open_export_folder(&ctx).unwrap_err();
    assert!(m.messages.entries().any(|e| e.text == why), "{why}");
}

#[test]
fn a_folder_replaced_after_the_click_look_never_reaches_explorer() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let mut m = fresh(d.path());
    m.set_export_folder(out.clone());
    idle(&mut m);
    let ctx = eframe::egui::Context::default();
    m.export_folder_state(&ctx);
    m.folder_looks.borrow_mut().settle();
    m.open_export_folder(&ctx).unwrap();
    m.folder_looks.borrow_mut().settle();
    std::fs::remove_dir(&out).unwrap();
    std::fs::write(&out, "file").unwrap();
    m.poll();
    m.folder_looks.borrow_mut().settle();
    m.poll();
    assert!(m.take_shell().is_empty(), "the first answer is stale");
    assert!(m
        .messages
        .entries()
        .any(|e| e.text.contains("not a folder any more")));
}

/// Note ST1: a second click while the first one's look is out starts none.
#[test]
fn a_second_click_on_open_export_folder_waits_for_the_first() {
    use std::sync::{mpsc::channel, Arc, Mutex};
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let mut m = fresh(d.path());
    m.set_export_folder(out);
    idle(&mut m);
    let ctx = eframe::egui::Context::default();
    m.export_folder_state(&ctx);
    m.folder_looks.borrow_mut().settle();
    let (release, held) = channel::<()>();
    let held = Mutex::new(held);
    let calls = Arc::new(Mutex::new(0));
    let seen = calls.clone();
    m.folder_looks.get_mut().set_look(move |p| {
        *seen.lock().unwrap() += 1;
        let _ = held.lock().unwrap().recv();
        p.metadata().ok().map(|x| x.file_type())
    });
    m.open_export_folder(&ctx).unwrap();
    m.open_export_folder(&ctx).unwrap();
    drop(release);
    m.folder_looks.borrow_mut().settle();
    m.poll();
    assert_eq!(*calls.lock().unwrap(), 1);
    assert_eq!(m.take_shell().len(), 1);
}
