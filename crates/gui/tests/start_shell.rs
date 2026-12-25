//! The status row names the next step once, after a folder's opening plans settle.
use crate::support;
use eframe::egui;
use egui_kittest::{kittest::Queryable, Harness};
use engine::policy::AcceptSuggestions;
use sdc_gui::{model::AppModel, sets_doc::SetsDoc, settings::GuiSettings};
use std::time::Duration;

const TWELVE: &str = "12 textures need a type: start with Undecided.";
const ONE: &str = "1 texture needs a type: start with Undecided.";
const DESTINATION: &str = "Next: choose where to export (Export to ▾).";

fn model() -> AppModel {
    AppModel::new(GuiSettings::default(), None, support::session())
}

fn harness(model: AppModel) -> Harness<'static, AppModel> {
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_step_dt(0.25)
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), model)
}

fn settle(h: &mut Harness<'static, AppModel>) {
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
}

#[track_caller]
fn assert_step(h: &Harness<'_, AppModel>, step: &str) {
    let line = format!("{step} {}", h.state().status_line_counts());
    assert_eq!(h.query_all_by_label(&line).count(), 1, "{line}");
    assert_eq!(h.state().status_note.as_deref(), Some(step));
}

#[test]
fn after_open_one_line_says_the_next_step() {
    let d = tempfile::tempdir().unwrap();
    support::write_undecided_pngs(d.path(), 12);
    let mut m = model();
    m.accept = AcceptSuggestions::None;
    m.open_folder(d.path().into());
    let mut h = harness(m);
    settle(&mut h);
    assert_step(&h, TWELVE);

    support::set_type(h.state_mut(), "mystery_0.png", "diffuse");
    settle(&mut h);
    assert_eq!(h.state().undecided(), 11);
    assert_eq!(
        h.query_all_by_label_contains("start with Undecided.")
            .count(),
        0
    );
    // The next step is gone; the type made a set, which the status line points to (E8).
    assert_eq!(
        h.state().status_note.as_deref(),
        Some("New set textures/mystery_0: see Messages.")
    );
    h.state_mut().undo();
    settle(&mut h);
    assert_eq!(h.state().undecided(), 12);
    assert_eq!(h.query_all_by_label_contains("Undid:").count(), 1);
    assert_eq!(h.query_all_by_label_contains(TWELVE).count(), 0);
}

fn open_with_problems(rows: usize, expected: &str) {
    let d = tempfile::tempdir().unwrap();
    support::colour(&d.path().join("textures/g/rock.png"), 90);
    support::flat(&d.path().join("textures/g/rock_n.png"));
    let mut m = model();
    m.open_folder(d.path().into());
    m.set_nif_problems(
        (0..rows)
            .map(|i| support::nif_problem_warning(&format!("Missing texture {i}")))
            .collect::<Vec<_>>()
            .into(),
    );
    let mut h = harness(m);
    settle(&mut h);
    assert_eq!(h.state().undecided(), 0);
    assert_eq!(sdc_gui::model::bottom::flagged(h.state()).ready_rows, rows);
    assert_step(&h, expected);
}

#[test]
fn one_problem_precedes_the_destination() {
    open_with_problems(1, "1 problem to look at: open Problems.");
}

#[test]
fn two_problems_precede_the_destination() {
    open_with_problems(2, "2 problems to look at: open Problems.");
}

#[test]
fn a_clean_project_without_a_destination_names_the_picker() {
    open_with_problems(0, DESTINATION);
}

fn ready_step(without_review: bool, step: &str) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for name in ["a", "u"] {
        support::colour(&root.join(format!("g/{name}.png")), 90);
        support::flat(&root.join(format!("g/{name}_n.png")));
    }
    let mut doc = SetsDoc::open(&root);
    doc.set_export_folder(&d.path().join("export"));
    doc.set_export_without_review(without_review);
    doc.save(false).unwrap();
    let mut m = model();
    m.open_folder(root);
    let mut h = harness(m);
    settle(&mut h);
    assert_eq!(h.state().export_files(), 4);
    assert!(h.state().needs_write(), "the opening recorder ran");
    assert_step(&h, step);
}

#[test]
fn the_ready_step_names_the_header_button() {
    ready_step(false, "Ready: Review 4 files… shows what will be written.");
}

#[test]
fn the_ready_step_names_the_opted_out_header_button() {
    ready_step(true, "Ready: Export 4 files now writes them.");
}

#[test]
fn cancelling_an_open_does_not_repeat_the_previous_folders_step() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    support::write_undecided_pngs(a.path(), 1);
    support::write_undecided_pngs(b.path(), 12);
    let mut m = model();
    m.open_folder(a.path().into());
    let mut h = harness(m);
    settle(&mut h);
    assert_step(&h, ONE);
    h.state_mut().open_folder(b.path().into());
    h.state_mut().cancel_open();
    settle(&mut h);
    assert_eq!(h.state().root.as_deref(), Some(a.path()));
    assert_eq!(
        h.query_all_by_label_contains("start with Undecided.")
            .count(),
        0
    );
    assert!(h.state().status_note.is_none());
}

#[test]
fn a_replacement_open_names_only_the_folder_that_settled() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    support::write_undecided_pngs(a.path(), 12);
    support::write_undecided_pngs(b.path(), 1);
    let mut m = model();
    m.open_folder(a.path().into());
    m.open_folder(b.path().into());
    let mut h = harness(m);
    settle(&mut h);
    assert_step(&h, ONE);
    assert_eq!(h.query_all_by_label_contains(TWELVE).count(), 0);
}

#[test]
fn a_failed_open_does_not_publish_a_step() {
    let d = tempfile::tempdir().unwrap();
    support::write_undecided_pngs(d.path(), 1);
    std::fs::write(d.path().join("sdc.toml"), "schema_version = 9\n").unwrap();
    let mut m = model();
    m.open_folder(d.path().into());
    let mut h = harness(m);
    settle(&mut h);
    assert!(h.state().project.as_ref().unwrap().read_only());
    assert!(h.state().status_note.is_none());
    assert_eq!(h.query_all_by_label_contains(ONE).count(), 0);
}

#[test]
fn retiring_the_step_preserves_a_newer_status_note() {
    let d = tempfile::tempdir().unwrap();
    support::write_undecided_pngs(d.path(), 1);
    let mut m = model();
    m.open_folder(d.path().into());
    let mut h = harness(m);
    settle(&mut h);
    assert_step(&h, ONE);
    let note = "Export cancelled: the project changed.";
    h.state_mut().status_note = Some(note.into());
    h.state_mut().replan();
    settle(&mut h);
    assert_step(&h, note);
}

/// A start screen whose Recent holds a folder that is gone and one that is there; its gui.toml is `dir/gui.toml`.
fn with_recent(dir: &std::path::Path) -> (AppModel, std::path::PathBuf, std::path::PathBuf) {
    let (gone, there) = (dir.join("gone"), dir.join("there"));
    support::colour(&there.join("g/rock.png"), 90);
    let mut m = model();
    m.settings.recent = vec![gone.clone(), there.clone()];
    m.settings_path = Some(dir.join("gui.toml"));
    m.save_settings();
    (m, gone, there)
}

/// Draw until `done`: a look at a folder answers from its own thread.
#[track_caller]
fn draw_until(h: &mut Harness<'static, AppModel>, done: impl Fn(&AppModel) -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while !done(h.state()) {
        assert!(std::time::Instant::now() < end, "no answer");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    h.run_steps(3);
}

/// The colour `text` is painted in, or the galley's fallback colour when it has none of its own.
fn painted_colour(h: &Harness<'_, AppModel>, text: &str) -> egui::Color32 {
    support::shapes(h)
        .iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.job.text == text => {
                let c = t.galley.job.sections[0].format.color;
                Some(if c == egui::Color32::PLACEHOLDER {
                    t.fallback_color
                } else {
                    c
                })
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{text} is not painted"))
}

/// Note RJ6: Recent marks a folder that is gone; a click on it keeps the start screen, says so and offers to remove it
/// from the list and from gui.toml. Catches a mark on every folder, an open that starts a plan, and a removal the next
/// save brings back.
#[test]
fn a_recent_folder_that_is_gone_says_so_and_can_be_removed() {
    let d = tempfile::tempdir().unwrap();
    let (m, gone, there) = with_recent(d.path());
    let mut h = harness(m);
    let name = |p: &std::path::Path| p.display().to_string();
    draw_until(&mut h, |m| m.recent.fault(&gone).is_some());
    let visuals = h.ctx.global_style().visuals.clone();
    assert_eq!(painted_colour(&h, &name(&gone)), visuals.weak_text_color());
    assert_eq!(painted_colour(&h, &name(&there)), visuals.hyperlink_color);
    h.get_by_label(&name(&gone)).hover();
    h.run_steps(8);
    h.get_by_label("Folder not found");
    h.get_by_label(&name(&gone)).click();
    h.step();
    draw_until(&mut h, |m| m.dialog.is_some());
    assert!(
        h.state().root.is_none() && !h.state().busy(),
        "nothing opened"
    );
    h.get_by_label("Open folder…");
    h.get_by_label("Remove from Recent").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    assert_eq!(h.state().settings.recent, std::slice::from_ref(&there));
    h.state_mut().save_settings();
    let saved = GuiSettings::load(&d.path().join("gui.toml")).0.recent;
    assert_eq!(saved, std::slice::from_ref(&there));
    // The one that is there opens.
    h.get_by_label(&name(&there)).click();
    h.step();
    draw_until(&mut h, |m| m.root.as_ref() == Some(&there));
}

/// Note RJ6: a folder on a drive that takes long to answer never holds up a frame, and each is looked for once, not per
/// frame. Catches a look on the window's own thread, and one each frame.
#[test]
fn a_slow_recent_folder_never_blocks_the_window() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ANSWER: AtomicBool = AtomicBool::new(false);
    fn slow(_: &std::path::Path) -> std::io::Result<()> {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !ANSWER.load(Ordering::SeqCst) && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(std::io::ErrorKind::NotFound.into())
    }
    let d = tempfile::tempdir().unwrap();
    let (mut m, gone, there) = with_recent(d.path());
    m.recent.set_look(slow);
    let mut h = harness(m);
    h.run_steps(20);
    assert_eq!(h.state().recent.looks, 2, "each folder once");
    h.get_by_label(&gone.display().to_string()).click();
    h.run_steps(5);
    h.get_by_label("Looking for the folder…");
    assert!(h.state().recent.fault(&gone).is_none() && h.state().recent.fault(&there).is_none());
    ANSWER.store(true, Ordering::SeqCst);
    draw_until(&mut h, |m| m.dialog.is_some());
    assert_eq!(h.state().recent.looks, 3, "and once more for the click");
}

/// Note RJ6: the window's own thread never looks: a folder that has answered opens, whatever the disk says by then (its
/// plan tells). Catches a second look before the open, which stalls the window on a drive that has gone to sleep.
#[test]
fn a_folder_that_answered_opens_without_a_look_on_the_window_thread() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, gone, _) = with_recent(d.path());
    m.recent.set_look(|_| {
        assert_eq!(std::thread::current().name(), Some("recent folder"));
        Ok(())
    });
    let mut h = harness(m);
    h.run_steps(3);
    h.get_by_label(&gone.display().to_string()).click();
    h.step();
    draw_until(&mut h, |m| m.root.is_some() || m.dialog.is_some());
    assert_eq!(h.state().root.as_ref(), Some(&gone));
}

/// Note RJ6: the answer to the unsaved question looks for the folder again before the edits go. Catches edits dropped
/// for a folder that went while the question was up, and that look made on the window's thread.
#[test]
fn an_answered_question_keeps_the_edits_when_the_folder_has_gone() {
    use sdc_gui::model::{recent::Fault, Dialog};
    let d = tempfile::tempdir().unwrap();
    let other = d.path().join("other");
    support::colour(&other.join("g/rock.png"), 90);
    let mut m = support::opened(&d.path().join("project"));
    support::set_type(&mut m, "landscape/leaf.png", "diffuse");
    support::idle(&mut m);
    assert!(m.unsaved(), "fixture: an edit");
    let (root, items) = (m.root.clone(), m.items.len());
    let mut h = harness(m);
    h.run_steps(3);
    let ask = |h: &mut Harness<'static, AppModel>| {
        let ctx = h.ctx.clone();
        h.state_mut().open_recent(&ctx, other.clone());
        draw_until(h, |m| m.dialog == Some(Dialog::OpenUnsaved(other.clone())));
    };
    ask(&mut h);
    std::fs::rename(&other, d.path().join("away")).unwrap();
    h.get_by_label("Don't save").click();
    draw_until(&mut h, |m| {
        m.dialog != Some(Dialog::OpenUnsaved(other.clone()))
    });
    let gone = Dialog::FolderFault(other.clone(), Fault::Gone);
    assert_eq!(h.state().dialog, Some(gone));
    assert!(h.state().unsaved() && !h.state().full_plan_pending());
    assert_eq!((&h.state().root, h.state().items.len()), (&root, items));
    assert_eq!(h.state().recent.looks, 2, "the click's and the answer's");
    h.state_mut().dialog = None;
    std::fs::rename(d.path().join("away"), &other).unwrap();
    ask(&mut h);
    h.get_by_label("Don't save").click();
    draw_until(&mut h, |m| m.root.as_ref() == Some(&other));
}

/// Note RJ6: a folder that is there but can't be read says why, on its hover and after a click. Catches every error
/// told as "Folder not found".
#[test]
fn a_recent_folder_that_fails_otherwise_says_what_the_system_says() {
    const WHY: &str = "The network path was not found.";
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, there) = with_recent(d.path());
    m.recent.set_look(|_| Err(std::io::Error::other(WHY)));
    let mut h = harness(m);
    draw_until(&mut h, |m| m.recent.fault(&there).is_some());
    let name = there.display().to_string();
    h.get_by_label(&name).hover();
    h.run_steps(8);
    h.get_by_label(WHY);
    h.get_by_label(&name).click();
    h.step();
    draw_until(&mut h, |m| m.dialog.is_some());
    h.get_by_label("Can't open the folder");
    h.get_by_label(WHY);
    assert!(h.query_by_label("Folder not found").is_none());
}

/// Note RJ6: only the clicked look opens or refuses, whichever answers first, and an older answer changes no mark.
/// Catches an answer matched by its path alone.
#[test]
fn an_older_look_never_answers_a_newer_click() {
    use std::sync::Mutex;
    /// The answers in the order the looks were asked; `None` still waits.
    static ANSWERS: Mutex<Vec<Option<bool>>> = Mutex::new(vec![]);
    fn held(_: &std::path::Path) -> std::io::Result<()> {
        let n = {
            let mut a = ANSWERS.lock().unwrap();
            a.push(None);
            a.len() - 1
        };
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while std::time::Instant::now() < end {
            match ANSWERS.lock().unwrap()[n] {
                Some(true) => return Ok(()),
                Some(false) => break,
                None => {}
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Err(std::io::ErrorKind::NotFound.into())
    }
    let asked = |n: usize| move |_: &AppModel| ANSWERS.lock().unwrap().len() == n;
    // Long enough for a given answer to be taken in.
    let land = |h: &mut Harness<'static, AppModel>, n: usize, there: bool| {
        ANSWERS.lock().unwrap()[n] = Some(there);
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(5));
            h.step();
        }
    };
    for old_first in [true, false] {
        ANSWERS.lock().unwrap().clear();
        let d = tempfile::tempdir().unwrap();
        let (mut m, _, there) = with_recent(d.path());
        m.settings.recent = vec![there.clone()];
        m.recent.set_look(held);
        let mut h = harness(m);
        draw_until(&mut h, asked(1));
        h.get_by_label(&there.display().to_string()).click();
        h.step();
        draw_until(&mut h, asked(2));
        if old_first {
            land(&mut h, 0, false);
            assert!(h.state().dialog.is_none(), "the old look refused the click");
            assert_eq!(h.state().recent.opening(), Some(there.as_path()));
        }
        land(&mut h, 1, true);
        assert_eq!(h.state().root.as_ref(), Some(&there));
        if !old_first {
            land(&mut h, 0, false);
        }
        assert_eq!(h.state().recent.fault(&there), None, "it is there");
    }
}

/// Note RJ6: a folder removed from Recent while another opens stays removed after Cancel, in gui.toml too (AG93 puts
/// the rest back). Catches the list of before the open put back whole.
#[test]
fn a_folder_removed_while_another_opens_stays_removed_after_cancel() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, gone, there) = with_recent(d.path());
    let opening = d.path().join("new");
    support::write_undecided_pngs(&opening, 12);
    m.open_folder(opening);
    assert!(m.can_cancel_open(), "fixture: the open is in flight");
    m.remove_recent(&gone);
    m.cancel_open();
    assert_eq!(m.settings.recent, std::slice::from_ref(&there));
    let saved = GuiSettings::load(&d.path().join("gui.toml")).0.recent;
    assert_eq!(saved, [there]);
}

/// Note RJ6: the same for the folder Cancel goes back to: it opens again and stays out of Recent. Catches an open that
/// lists its folder whoever asked for it.
#[test]
fn a_previous_folder_removed_while_another_opens_is_not_listed_again() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, gone, there) = with_recent(d.path());
    m.open_folder(there.clone());
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.settings.recent, [there.clone(), gone.clone()], "fixture");
    let opening = d.path().join("new");
    support::write_undecided_pngs(&opening, 12);
    m.open_folder(opening);
    assert!(m.can_cancel_open(), "fixture: the open is in flight");
    m.remove_recent(&there);
    m.cancel_open();
    assert_eq!(m.root.as_ref(), Some(&there), "it is open again");
    assert_eq!(m.settings.recent, std::slice::from_ref(&gone));
    let saved = GuiSettings::load(&d.path().join("gui.toml")).0.recent;
    assert_eq!(saved, [gone]);
}

/// Note RJ6: Cancel goes back without a look on the window's thread; a previous folder that has gone meanwhile is the
/// plan's to report. Catches a look before going back.
#[test]
fn cancelling_an_open_goes_back_without_a_look() {
    use sdc_gui::model::Dialog;
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    support::write_undecided_pngs(a.path(), 1);
    support::write_undecided_pngs(b.path(), 12);
    let mut m = model();
    m.open_folder(a.path().into());
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.open_folder(b.path().into());
    let previous = a.path().to_path_buf();
    a.close().unwrap();
    m.cancel_open();
    assert_eq!(m.root.as_ref(), Some(&previous));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(matches!(m.dialog, Some(Dialog::Error(_))), "{:?}", m.dialog);
}
/// The image types the loader doesn't refuse by their name alone (Note FM).
fn readable() -> Vec<&'static str> {
    let d = tempfile::tempdir().unwrap();
    let types = engine::discover::IMAGE_EXTS;
    for t in types {
        std::fs::write(d.path().join(format!("{t}.{t}")), "no image").unwrap();
    }
    let mut m = model();
    m.open_folder(d.path().into());
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(m.items.len(), types.len(), "fixture");
    let refused = |t: &str| {
        let i = m.item(&format!("{t}.{t}")).expect("an item");
        matches!(&i.status, sdc_gui::model::items::ItemStatus::Failed(e) if e.contains("files are not read"))
    };
    let ok: Vec<_> = types.into_iter().filter(|t| !refused(t)).collect();
    assert!(ok.contains(&"png") && ok.len() < types.len(), "{ok:?}");
    ok
}

/// Note RJ7: a folder of DDS files alone is a project: Re-encode this file makes one an output. Were it not, the empty
/// folder's text would promise too much.
#[test]
fn a_folder_of_dds_files_alone_converts_one_on_request() {
    let d = tempfile::tempdir().unwrap();
    support::bc1_dds(&d.path().join("textures/kept.dds"));
    let mut m = support::opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    assert_eq!((m.items.len(), m.export_files()), (1, 0));
    m.set_field("kept.dds", "reencode", serde_json::json!(true));
    support::idle(&mut m);
    assert_eq!(m.export_files(), 1);
}

/// Note RJ7: a folder with nothing Tessalith reads says so, names the types and offers another folder; it doesn't while
/// the first plan is out. Catches the empty column's words alone, a list of types typed by hand, and a hint that
/// flashes before the plan lands.
#[test]
fn an_empty_folder_says_what_tessalith_reads() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("readme.txt"), "no image").unwrap();
    let mut m = model();
    m.open_folder(d.path().into());
    let line = format!("No textures in {}.", d.path().display());
    let mut h = harness(m);
    assert!(h.state().busy() || h.query_by_label(&line).is_some());
    settle(&mut h);
    h.get_by_label(&line);
    let types = support::painted_in(&h, h.get_by_label_contains("Tessalith reads ").rect());
    let listed: Vec<_> = types
        .trim_start_matches("Tessalith reads ")
        .trim_end_matches('.')
        .split(", ")
        .collect();
    assert_eq!(listed[0], "DDS");
    assert_eq!(listed[1..].len(), readable().len(), "{types}");
    for t in readable() {
        assert!(listed.contains(&&*t.to_uppercase()), "{t} in {types}");
    }
    assert!(h.query_by_label("Select a texture or a set.").is_none());
    let (picker, specs) = support::recording_picker(None);
    h.state_mut().picker.set_backend(picker);
    h.get_by_label("Open another folder…").click();
    h.run_steps(2);
    support::wait_picker(h.state_mut());
    assert_eq!(specs.lock().unwrap().len(), 1, "the folder picker opened");
}

/// Note RJ7: with nothing to write Review's Export is off and says why; NIF edits alone still export, and so does a
/// folder of kept DDS files. Catches a gate on the count of files alone, which is 0 for both.
#[test]
fn an_empty_folder_has_nothing_to_export_unless_a_nif_edit_waits() {
    let open = |dir: &std::path::Path| {
        let root = dir.join("textures");
        std::fs::create_dir_all(&root).unwrap();
        let mut m = support::opened_as_the_app(root, dir.join("export"));
        m.open_review();
        m
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path());
    assert_eq!(m.review_gate(), Err("Nothing to export".into()));
    m.set_nif_review_rows(vec![support::nif_row("meshes/a.nif", None)]);
    assert_eq!(m.review_gate(), Ok((0, 0)), "a NIF edit is written");
    m.set_nif_review_rows(vec![]);
    let mut h = harness(m);
    h.run_steps(4);
    let export = h.get_by_role_and_label(egui::accesskit::Role::Button, "Export 0 files");
    assert!(egui_kittest::kittest::NodeT::accesskit_node(&export).is_disabled());
    h.get_by_label("Nothing to export");

    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("textures")).unwrap();
    support::bc1_dds(&d.path().join("textures/kept.dds"));
    let m = open(d.path());
    assert_eq!(
        (m.items.len(), m.export_files()),
        (1, 0),
        "fixture: a kept DDS"
    );
    assert_eq!(m.review_gate(), Ok((0, 0)));
}
/// Note RJ8: at the smallest window ten long Recent paths scroll, with a bar at rest, and the last line of the start
/// screen can be reached. Catches a list that runs out of the window.
#[test]
fn the_start_screen_scrolls_in_the_smallest_window() {
    const HINT: &str = "Or drag a folder onto the window.";
    let mut m = model();
    m.settings.recent = (0..10)
        .map(|i| {
            std::path::PathBuf::from(format!(
                "D:\\Mods\\{}\\{i}\\textures",
                "long name ".repeat(14)
            ))
        })
        .collect();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(960.0, 600.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run_steps(6);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 600.0));
    let bars = support::bar_like(&support::filled_rects(&h.output().shapes), screen);
    assert!(bars.iter().any(|(_, a)| *a > 0), "no bar: {bars:?}");
    support::wheel_to(&mut h, screen.center(), (60.0, 600.0), HINT, |h| {
        h.query_by_label(HINT).map(|n| n.rect())
    });
}

/// Notes RJ7, KG: a folder without textures and a closed NIF edit. The edit exports. One that can't be read turns Review's
/// Export off with the scan's reason while nothing else would be written, and the header still opens Review; without an
/// export folder that is the reason. Catches a gate that calls the edit nothing, one that lets an export write nothing,
/// and an unread edit that holds back a JSON file.
#[test]
fn an_empty_folder_with_a_closed_nif_edit_exports_it() {
    use sdc_gui::model::meshes::nif_edit::{CLOSED_UNSCANNED, CLOSED_WAITS};
    use sdc_gui::model::review::NO_EXPORT_FOLDER;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(&root).unwrap();
    let row = |blocked: Option<&str>| sdc_gui::model::meshes::NifReviewRow {
        blocked: blocked.map(str::to_owned),
        ..support::nif_row("meshes/a.nif", None)
    };
    let mut m = model();
    m.open_folder(root.clone());
    support::idle(&mut m);
    m.set_nif_review_rows(vec![row(Some(NO_EXPORT_FOLDER))]);
    assert_eq!(m.review_gate(), Err(NO_EXPORT_FOLDER.into()));

    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    m.open_review();
    for (blocked, gate) in [
        (
            Some("Resolve the conflicts first."),
            Err("Nothing to export".to_string()),
        ),
        (Some(CLOSED_WAITS), Err(CLOSED_WAITS.to_string())),
        (Some(CLOSED_UNSCANNED), Err(CLOSED_UNSCANNED.to_string())),
        (None, Ok((0, 0))),
    ] {
        m.set_nif_review_rows(vec![row(blocked)]);
        assert_eq!(m.review_gate(), gate, "{blocked:?}");
    }
    let mut h = harness(m);
    let export = egui::accesskit::Role::Button;
    let on = |h: &Harness<'static, AppModel>, start: &str| {
        let b = h.get_by(|n| n.role() == export && n.label().is_some_and(|l| l.starts_with(start)));
        !egui_kittest::kittest::NodeT::accesskit_node(&b).is_disabled()
    };
    let unread = vec![row(Some(CLOSED_UNSCANNED))];
    for (rows, review_export) in [(unread.clone(), false), (vec![row(None)], true)] {
        h.state_mut().set_nif_review_rows(rows);
        h.run_steps(4);
        assert!(on(&h, "Review 0 files + 1 NIF edit"), "the header");
        let button = match review_export {
            true => "Export 1 NIF edit",
            false => "Export 0 files (skip 1 NIF edit)",
        };
        assert_eq!(on(&h, button), review_export);
        let said = h.query_all_by_label_contains(CLOSED_UNSCANNED).next();
        assert_eq!(said.is_none(), review_export);
    }

    // Beside another file the unread edit is only skipped.
    let json = d.path().join("json");
    std::fs::create_dir_all(&json).unwrap();
    let sets =
        "schema_version = 1\n[[sets]]\nid = \"a/snow\"\n[sets.cs_mato]\nedids = [\"SnowMat1P\"]\n";
    std::fs::write(json.join("sdc-project.toml"), sets).unwrap();
    let mut other = support::opened_as_the_app(json, d.path().join("export2"));
    other.open_review();
    other.set_nif_review_rows(unread.clone());
    assert_eq!(other.review_gate(), Ok((0, 0)));
    // With no project the edit is all there is.
    let settings = GuiSettings {
        export_folder: Some(d.path().join("export3")),
        ..GuiSettings::default()
    };
    let mut none = AppModel::new(settings, None, support::session());
    none.set_nif_review_rows(unread);
    assert_eq!(none.review_gate(), Err(CLOSED_UNSCANNED.into()));

    let m = h.state_mut();
    m.export_from_review();
    assert!(m.wait_export_done_queued(Duration::from_secs(60)));
    m.poll();
    assert!(m.take_nif_export_due(), "the app writes the NIF edit now");
}
