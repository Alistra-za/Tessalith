//! Note FI3: a DDS input is re-encoded from a button (texture panel, bulk panel), which writes the S6 `reencode`
//! selector; the panel says a skipped DDS is not written, and its header issues read in words.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::bottom::{problems, Level};
use sdc_gui::model::items::ItemStatus;
use sdc_gui::model::AppModel;
use std::path::{Path, PathBuf};
use std::time::Duration;
use support::*;

const REENCODE: &str = "Re-encode this file";

fn harness(model: AppModel) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model),
            model,
        );
    h
}

fn png(path: &Path) {
    image::ImageBuffer::from_fn(64, 64, |x, y| image::Rgb([x as u8 * 4, y as u8 * 4, 90u8]))
        .save(path)
        .unwrap();
}

/// `textures/` with `a.dds`, `b.dds` and `c.png` (no two share an output), plus `extra` written before opening.
fn folder(dir: &Path, extra: impl FnOnce(&Path)) -> PathBuf {
    let root = dir.join("textures");
    bc1_dds(&root.join("a.dds"));
    bc1_dds(&root.join("b.dds"));
    png(&root.join("c.png"));
    extra(&root);
    root
}

fn open(dir: &Path, extra: impl FnOnce(&Path)) -> AppModel {
    opened_as_the_app(folder(dir, extra), dir.join("export"))
}

fn toml(m: &AppModel) -> String {
    m.project.as_ref().unwrap().text().to_string()
}

/// Run the frame that takes a queued click, wait for its plan, and draw the result.
fn idle(h: &mut Harness<'static, AppModel>) {
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
}

fn has_job(m: &AppModel, key: &str) -> bool {
    m.item(key).is_some_and(|i| i.job.is_some())
}

fn hover_shows(h: &mut Harness<'static, AppModel>, label: &str, text: &str) {
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.get_by_label(label).hover();
    h.run();
    h.run();
    h.get_by_label_contains(text);
}

#[test]
fn reencode_leaves_the_shared_stem_alone() {
    check_reencode_twin(true);
}

#[test]
fn stop_reencoding_leaves_the_shared_stem_alone() {
    check_reencode_twin(false);
}

fn check_reencode_twin(on: bool) {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |root| {
        png(&root.join("a.png"));
        std::fs::write(
            root.join("sdc.toml"),
            format!("[files.a]\nreencode = {}\n", !on),
        )
        .unwrap();
    });
    support::idle(&mut m);
    assert_eq!(m.reencode_on("a.dds"), !on);
    m.set_reencode(&["a.dds".into()], on);
    support::idle(&mut m);
    assert_eq!(m.reencode_on("a.dds"), on, "{}", toml(&m));
    assert_eq!(m.reencode_on("a.png"), !on, "{}", toml(&m));
}

#[test]
fn reencode_button_writes_the_selector() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    assert!(!has_job(&m, "a.dds"), "a skipped DDS has no job");
    m.select_item("a.dds");
    let mut h = harness(m);
    h.run();
    h.get_by_label("Already a DDS file: it is left as it is and not written to the export.");
    assert!(!h.state().can_undo());
    check_close(h.state_mut(), (false, false), (false, false));
    let (before, steps) = (toml(h.state()), h.state().history.undo.len());
    h.get_by_label(REENCODE).click();
    idle(&mut h);
    let t = toml(h.state());
    assert!(
        t.contains("[files.\"a.dds\"]\nreencode = true\nsubtype = \"diffuse\""),
        "the selector and the FC1 type it caused: {t}"
    );
    assert!(has_job(h.state(), "a.dds"), "a re-encoded DDS has a job");
    // Note FI3: the plan's FC1 recording joined the re-encode: one step, one Undo, one Redo.
    assert_eq!(h.state().history.undo.len(), steps + 1, "one undo step");
    assert_eq!(h.state().undo_label(), Some("Re-encode 1 DDS file"));
    check_close(h.state_mut(), (true, false), (true, false));
    h.state_mut().undo();
    idle(&mut h);
    assert_eq!(toml(h.state()), before, "one Undo takes back both");
    assert!(!has_job(h.state(), "a.dds"));
    assert!(
        h.state_mut().request_close(),
        "Undo leaves only pending image types"
    );
    assert!(h.state().recovery_snapshot().is_empty());
    assert!(!h.state().can_undo());
    check_close(h.state_mut(), (false, false), (false, false));
    h.state_mut().redo();
    idle(&mut h);
    assert_eq!(toml(h.state()), t, "one Redo puts back both");
    assert!(has_job(h.state(), "a.dds"));
    check_close(h.state_mut(), (true, false), (true, false));
    h.state_mut().undo();
    idle(&mut h);
    check_close(h.state_mut(), (false, false), (false, false));
    record_another_colour(h.state_mut());
    check_close(h.state_mut(), (false, false), (false, false));
    h.state_mut().redo();
    idle(&mut h);
    assert!(!h.state().can_redo());
    assert_eq!(
        h.state()
            .project
            .as_ref()
            .unwrap()
            .file_value("extra_d.png", "subtype"),
        Some(serde_json::json!("diffuse"))
    );
    assert!(toml(h.state()).contains("reencode = true\nsubtype = \"diffuse\""));
    assert!(has_job(h.state(), "a.dds"));
    check_close(h.state_mut(), (true, false), (true, false));
}

#[test]
fn stop_reencoding_clears_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    m.select_item("a.dds");
    let mut h = harness(m);
    h.run();
    h.get_by_label(REENCODE).click();
    idle(&mut h);
    assert!(has_job(h.state(), "a.dds"));
    h.get_by_label("Stop re-encoding").click();
    idle(&mut h);
    assert!(!toml(h.state()).contains("reencode"), "{}", toml(h.state()));
    assert!(!has_job(h.state(), "a.dds"), "skipped again");
    assert_eq!(h.state().undo_label(), Some("Stop re-encoding 1 DDS file"));
    h.get_by_label(REENCODE);
}

#[test]
fn bulk_reencode_counts_only_dds() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    m.click_item("a.dds", false, false);
    m.click_item("b.dds", true, false);
    m.click_item("c.png", true, false);
    let mut h = harness(m);
    h.run();
    let steps = h.state().history.undo.len();
    h.get_by_label("Re-encode 2 DDS files").click();
    idle(&mut h);
    assert_eq!(h.state().history.undo.len(), steps + 1, "one undo step");
    assert_eq!(h.state().undo_label(), Some("Re-encode 2 DDS files"));
    let t = toml(h.state());
    assert!(
        t.contains("[files.\"a.dds\"]") && t.contains("[files.\"b.dds\"]"),
        "{t}"
    );
    assert_eq!(t.matches("reencode = true").count(), 2, "{t}");
    assert!(has_job(h.state(), "a.dds") && has_job(h.state(), "b.dds"));
}

#[test]
fn reencode_is_off_when_read_only() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    reload_unusable(&mut m);
    let before = toml(&m);
    m.select_item("a.dds");
    let mut h = harness(m);
    h.run();
    assert!(h.get_by_label(REENCODE).accesskit_node().is_disabled());
    h.get_by_label(REENCODE).click();
    h.run();
    assert_eq!(toml(h.state()), before, "nothing is written");
    hover_shows(&mut h, REENCODE, "sdc.toml is read-only");
}

/// Review Focus 4: a DDS whose image twin writes the same output is offered off, alone and in the bulk panel.
#[test]
fn reencode_with_an_image_twin_is_offered_off() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |r| png(&r.join("a.png")));
    m.select_item("a.dds");
    let mut h = harness(m);
    h.run();
    assert!(h.get_by_label(REENCODE).accesskit_node().is_disabled());
    hover_shows(&mut h, REENCODE, "a.png already writes this file");
    h.state_mut().click_item("a.dds", false, false);
    h.state_mut().click_item("a.png", true, false);
    h.run();
    let before = toml(h.state());
    let b = h.get_by_label("Re-encode DDS files");
    assert!(b.accesskit_node().is_disabled());
    b.click();
    h.run();
    hover_shows(
        &mut h,
        "Re-encode DDS files",
        "1 left out: another file already writes them",
    );
    assert_eq!(toml(h.state()), before, "nothing is written");
    assert!(
        !problems(h.state())
            .iter()
            .any(|p| p.code == Some(engine::codes::Code::InDuplicate)),
        "no IN-DUPLICATE row"
    );
}

/// Ledger (Task 3 deferred): a bulk selection with both kinds offers the free ones and names the left-out ones; a
/// click re-encodes only the free ones.
#[test]
fn bulk_reencode_offers_the_free_files_and_names_the_left_out_ones() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |r| png(&r.join("a.png")));
    m.click_item("a.dds", false, false);
    m.click_item("b.dds", true, false);
    m.click_item("a.png", true, false);
    let mut h = harness(m);
    h.run();
    let left_out = "(1 left out: another file already writes them)";
    // The hover lists the left-out file's name (the name is on its tile too: count it).
    let names = h.query_all_by_label("a.dds").count();
    hover_shows(&mut h, left_out, left_out);
    assert_eq!(
        h.query_all_by_label("a.dds").count(),
        names + 1,
        "the hover names a.dds"
    );
    h.get_by_label("Re-encode 1 DDS file").click();
    idle(&mut h);
    let t = toml(h.state());
    assert!(t.contains("[files.\"b.dds\"]"), "{t}");
    assert_eq!(t.matches("reencode = true").count(), 1, "{t}");
}

/// Note FI3: two DDS files with one output, neither with a job. Both re-encoded are a blocking duplicate, so the bulk
/// row takes the first and leaves the second out.
#[test]
fn bulk_reencode_takes_one_of_two_dds_files_with_one_output() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |r| {
        bc1_dds(&r.join("iron.dds"));
        bc1_dds(&r.join("iron_basecolor.dds"));
    });
    let key = |m: &AppModel, k: &str| m.item(k).unwrap().job_key.clone();
    assert_eq!(
        key(&m, "iron.dds"),
        key(&m, "iron_basecolor.dds"),
        "guard: one output"
    );
    m.click_item("iron.dds", false, false);
    m.click_item("iron_basecolor.dds", true, false);
    let mut h = harness(m);
    h.run();
    hover_shows(
        &mut h,
        "(1 left out: another file already writes them)",
        "1 left out",
    );
    h.get_by_label("Re-encode 1 DDS file").click();
    idle(&mut h);
    let t = toml(h.state());
    assert_eq!(t.matches("reencode = true").count(), 1);
    assert!(
        t.contains("[files.\"iron.dds\"]\nreencode = true"),
        "the first one: {t}"
    );
    assert!(
        !problems(h.state())
            .iter()
            .any(|p| p.code == Some(engine::codes::Code::InDuplicate)),
        "no IN-DUPLICATE row"
    );
}

/// Note FI3: a DDS file whose entry in `sdc.toml` can't be edited takes no output from its twin, and says its own reason.
#[test]
fn bulk_reencode_passes_over_a_dds_that_cannot_be_edited() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |r| {
        bc1_dds(&r.join("iron.dds"));
        bc1_dds(&r.join("iron_basecolor.dds"));
        std::fs::write(
            r.join("sdc.toml"),
            "schema_version = 1\n[files]\n\"iron.dds\" = \"bad\"\n",
        )
        .unwrap();
    });
    m.click_item("iron.dds", false, false);
    m.click_item("iron_basecolor.dds", true, false);
    let mut h = harness(m);
    h.run();
    h.get_by_label("Re-encode 1 DDS file").click();
    idle(&mut h);
    let t = toml(h.state());
    assert!(
        t.contains("[files.\"iron_basecolor.dds\"]\nreencode = true"),
        "{t}"
    );
    assert!(t.contains("\"iron.dds\" = \"bad\""), "{t}");
    // Alone, it is off with that reason, not with another file's.
    h.state_mut().click_item("iron_basecolor.dds", true, false);
    h.state_mut().click_item("a.dds", true, false);
    h.run();
    hover_shows(
        &mut h,
        "(1 left out)",
        "iron.dds: \"files.iron.dds\" in sdc.toml has a value that can't be used",
    );
}

/// Note FI3: bulk Re-encode waits for the plan of the last one, as the texture panel's button does. Catches a second click
/// that takes the twin of a file whose re-encode is still being planned.
#[test]
fn bulk_reencode_waits_for_the_plan_of_the_last_one() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |r| {
        bc1_dds(&r.join("iron.dds"));
        bc1_dds(&r.join("iron_basecolor.dds"));
    });
    m.click_item("iron.dds", false, false);
    m.click_item("iron_basecolor.dds", true, false);
    m.click_item("a.dds", true, false);
    let mut h = harness(m);
    h.run();
    h.get_by_label("Re-encode 2 DDS files").click();
    // No poll in these frames, so the plan is still out.
    h.run();
    h.state_mut().click_item("iron.dds", true, false);
    h.run();
    let b = h.get_by_label("Re-encode 2 DDS files");
    let off = b.accesskit_node().is_disabled();
    b.click();
    idle(&mut h);
    assert_eq!(toml(h.state()).matches("reencode = true").count(), 2);
    assert!(off, "off while the plan is out");
    assert!(
        !problems(h.state())
            .iter()
            .any(|p| p.code == Some(engine::codes::Code::InDuplicate)),
        "no IN-DUPLICATE row"
    );
}

/// Ledger (Task 3 deferred): the bulk row is off while `sdc.toml` is read-only, and says why.
#[test]
fn bulk_reencode_is_off_when_read_only() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    reload_unusable(&mut m);
    m.click_item("a.dds", false, false);
    m.click_item("b.dds", true, false);
    let before = toml(&m);
    let mut h = harness(m);
    h.run();
    let b = h.get_by_label("Re-encode 2 DDS files");
    assert!(b.accesskit_node().is_disabled());
    b.click();
    h.run();
    assert_eq!(toml(h.state()), before, "nothing is written");
    hover_shows(&mut h, "Re-encode 2 DDS files", "sdc.toml is read-only");
}

#[test]
fn reencode_acts_on_an_accesskit_click() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    m.select_item("a.dds");
    let mut h = harness(m);
    h.run();
    h.get_by_label(REENCODE).click_accesskit();
    idle(&mut h);
    assert!(
        toml(h.state()).contains("reencode = true"),
        "{}",
        toml(h.state())
    );
}

/// A guard (passes before the fix too): the panel has no default, so Enter with nothing focused writes nothing.
#[test]
fn enter_with_nothing_focused_writes_no_reencode() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    m.select_item("a.dds");
    let mut h = harness(m);
    h.run();
    h.key_press(egui::Key::Enter);
    idle(&mut h);
    assert!(!toml(h.state()).contains("reencode"), "{}", toml(h.state()));
}

/// H15: the blocker the panel kept for the items revision follows a plan that lands after it was read: the image twin
/// goes, and the button is offered on at once.
#[test]
fn the_kept_blocker_follows_a_plan_that_removes_the_twin() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |r| png(&r.join("a.png")));
    m.select_item("a.dds");
    let mut h = harness(m);
    h.run();
    h.run();
    assert!(h.get_by_label(REENCODE).accesskit_node().is_disabled());
    h.state_mut().items.retain(|i| i.key != "a.png");
    h.state_mut().invalidate_views();
    h.run();
    assert!(
        !h.get_by_label(REENCODE).accesskit_node().is_disabled(),
        "the panel still shows the blocker of the plan before"
    );
}
/// Review Focus 4: into its own folder, S6 fails the file at plan: a red Failed row, never a silent skip.
#[test]
fn reencode_into_its_own_folder_is_a_failed_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    let root = m.root.clone().unwrap();
    choose_export(&mut m, root);
    m.select_item("a.dds");
    let mut h = harness(m);
    h.run();
    hover_shows(
        &mut h,
        REENCODE,
        "It cannot be written into the folder it comes from.",
    );
    h.get_by_label(REENCODE).click();
    idle(&mut h);
    let why = "re-encoding would overwrite the source DDS: choose another output folder";
    let item = h.state().item("a.dds").unwrap();
    assert_eq!(item.status, ItemStatus::Failed(why.into()));
    assert!(
        problems(h.state())
            .iter()
            .any(|p| p.level == Level::Blocks && p.text.contains(why)),
        "{:?}",
        problems(h.state())
    );
}

/// The enabled button's accessible description carries the quality warning, and the same-file warning when the output
/// would land on the source: a screen reader gets what the hover shows (rule 3.3).
#[test]
fn the_reencode_button_describes_both_warnings_to_a_screen_reader() {
    let quality = "Block-compressed files lose some quality.";
    let same = "It cannot be written into the folder it comes from.";
    let description = |h: &mut Harness<'static, AppModel>| {
        h.run();
        h.get_by_label(REENCODE)
            .accesskit_node()
            .description()
            .unwrap_or_default()
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    m.select_item("a.dds");
    let mut h = harness(m);
    let apart = description(&mut h);
    assert!(apart.contains(quality), "{apart}");
    assert!(!apart.contains(same), "{apart}");

    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    let root = m.root.clone().unwrap();
    choose_export(&mut m, root);
    m.select_item("a.dds");
    let mut h = harness(m);
    let together = description(&mut h);
    assert!(
        together.contains(quality) && together.contains(same),
        "{together}"
    );
}
/// The same-file warning follows a change of the export folder that lands within the second the answer is kept, in
/// either direction.
#[test]
fn the_same_file_warning_follows_the_export_folder_both_ways() {
    let same = "It cannot be written into the folder it comes from.";
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    let root = m.root.clone().unwrap();
    m.select_item("a.dds");
    let mut h = harness(m);
    let warns = |h: &mut Harness<'static, AppModel>| {
        h.run();
        h.get_by_label(REENCODE)
            .accesskit_node()
            .description()
            .unwrap_or_default()
            .contains(same)
    };
    assert!(!warns(&mut h), "guard: a separate export folder");
    choose_export(h.state_mut(), root);
    idle(&mut h);
    assert!(warns(&mut h), "the source folder is the export folder");
    choose_export(h.state_mut(), d.path().join("export"));
    idle(&mut h);
    assert!(!warns(&mut h), "the export folder is separate again");
}
/// Note HQ6 (fix round 1): with the export folder above the opened `textures` folder, the output root is the opened
/// folder (HQ5), so the panel's "into the folder it comes from" check joins the job key there, not to the export
/// folder.
#[test]
fn an_export_folder_above_the_textures_root_is_still_its_source_folder() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    choose_export(&mut m, d.path().to_path_buf());
    assert_eq!(m.sets_root(), m.root.clone().unwrap());
    m.select_item("a.dds");
    let mut h = harness(m);
    h.run();
    hover_shows(
        &mut h,
        REENCODE,
        "It cannot be written into the folder it comes from.",
    );
}
/// Note FI2 follow-up: re-encoding the diffuse of an all-DDS PBR set makes it a full PBR set with its JSON entry.
#[test]
fn reencoding_a_member_of_an_all_dds_set_makes_it_a_pbr_set() {
    use sdc_gui::model::pbr_export::json_entries;
    use sdc_gui::model::sets::{views, SlotKind};
    let d = tempfile::tempdir().unwrap();
    let root = dds_pbr_sets(d.path(), &["a"]);
    let mut m = opened_as_the_app(root, d.path().join("export"));
    let set = |m: &AppModel| {
        views(m)
            .iter()
            .find(|v| v.key.ends_with("pbr/a/a"))
            .cloned()
    };
    let before = set(&m).expect("the all-DDS set is listed");
    assert!(!before.pbr && before.slots.is_empty());
    assert!(json_entries(&m).is_empty());
    m.select_item("pbr/a/a.dds");
    let mut h = harness(m);
    h.run();
    h.get_by_label(REENCODE).click();
    idle(&mut h);
    let after = set(h.state()).unwrap();
    assert!(after.pbr, "{after:?}");
    assert!(
        after.slots.contains_key(&SlotKind::Diffuse),
        "{:?}",
        after.slots
    );
    assert_eq!(json_entries(h.state()).len(), 1);
}
