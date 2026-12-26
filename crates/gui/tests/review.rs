//! Layout v2 Task 1.3 (B2, C2, C5; rulings R1–R4): Review replaces the undecided, blocked and pitfall modals. Since
//! Note FM it gates on blockers, undecided textures and the overwrite questions only.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::NodeT as _;
use egui_kittest::Harness;
use engine::codes::Code;
use engine::config::{AlphaPolicy, GreenConvention, Subtype};
use sdc_gui::model::bottom::{problems, BottomTab, Level};
use sdc_gui::model::review::{DiskState, JsonKind};
use sdc_gui::model::*;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;
use support::idle_long;
use support::*;

const ROCK: &str = "landscape/rock01.png";
const LEAF: &str = "landscape/leaf.png";
const ODD: &str = "landscape/odd.png";
const NORMAL: &str = "landscape/rock01_normal.png";

#[test]
fn a_clean_project_exports_without_review() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    m.export_clicked();
    assert!(m.review.is_none() && m.dialog.is_none(), "{:?}", m.dialog);
    idle_long(&mut m);
    assert!(m.export.summary.is_some());
}

/// A texture the plan gave an error (here a cube whose six faces differ in size) is never written, so the button's
/// count leaves it out: the count is the number of DDS files the export writes. (A format the type does not allow
/// is no such error in the GUI: Note JG3 resets it.)
#[test]
fn a_texture_that_will_fail_is_not_in_the_export_count() {
    use sdc_gui::model::items::ItemStatus;
    let d = tempfile::tempdir().unwrap();
    let c = d.path().join("textures/clutter");
    std::fs::create_dir_all(&c).unwrap();
    for f in ["px", "nx", "py", "ny", "pz", "nz"] {
        let n = if f == "pz" { 32 } else { 16 };
        image::RgbImage::from_pixel(n, n, image::Rgb([5, 6, 7]))
            .save(c.join(format!("chrome_e_{f}.png")))
            .unwrap();
    }
    image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgb([128u8, 128, 255]))
        .save(c.join("barrel_n.png"))
        .unwrap();
    let export = d.path().join("export");
    let mut m = opened_as_the_app(d.path().join("textures"), export.clone());
    let cube = m
        .items
        .iter()
        .find(|i| matches!(i.status, ItemStatus::Error(_)))
        .expect("the broken cube is an error item");
    // It has a job, so only its status keeps it out of the count.
    assert!(cube.job.is_some(), "{}", cube.key);
    assert_eq!(m.undecided(), 0, "only the error is in the way");
    let counted = m.export_files();
    let button = m.header_export_text();
    export_through(&mut m);
    idle_long(&mut m);
    let written = dds_under(&export);
    assert_eq!(written, 1, "the normal map alone");
    assert_eq!(counted, written, "{button}");
    assert!(button.ends_with(" 1 file…"), "{button}");
}

#[test]
fn undecided_textures_open_review_not_a_dialog() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export_clicked();
    assert!(m.review.is_some());
    assert_eq!(m.dialog, None);
    assert_eq!(m.bottom.tab, BottomTab::Review);
    assert!(m.bottom.open);
    let (_, skipped) = m
        .review_gate()
        .expect("undecided textures never disable Export");
    assert_eq!(skipped, m.undecided());
    assert!(
        m.review_button_text()
            .contains(&format!("(skip {} undecided)", m.undecided())),
        "{}",
        m.review_button_text()
    );
}

#[test]
fn a_blocker_disables_review_export_with_its_reason() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    m.set_json_value("landscape/rock01", "emissive", Some(json!(true)));
    m.export_clicked();
    assert!(m.review.is_some());
    assert_eq!(m.review_gate(), Err("Fix 1 blocker first".to_string()));
    m.export_from_review();
    idle_long(&mut m);
    assert!(m.export.summary.is_none() && m.review.is_some());
}

/// Was pbr_export.rs::blocks_never_offer_proceed_anyway: a block and a pitfall, the block wins.
#[test]
fn a_blocker_wins_over_a_pitfall() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    m.set_json_value("landscape/rock01", "match8", Some(json!(r"x\leaf_s.dds")));
    m.set_json_value("landscape/rock01", "emissive", Some(json!(true)));
    idle_long(&mut m);
    assert!(!pbr_export::export_asks(&m).is_empty());
    m.export_clicked();
    assert!(m.review.is_some());
    assert_eq!(m.review_gate(), Err("Fix 1 blocker first".to_string()));
}

/// Was pbr_export.rs::pitfalls_ask_and_proceeding_continues_to_the_undecided_check: a pitfall gates nothing, so Export
/// skips the undecided textures.
#[test]
fn a_pitfall_does_not_stop_export_skipping_the_undecided_textures() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    m.set_json_value("landscape/rock01", "match8", Some(json!(r"x\leaf_s.dds")));
    idle_long(&mut m);
    assert!(m.undecided() > 0);
    m.export_clicked();
    assert!(m.review.is_some() && m.dialog.is_none(), "{:?}", m.dialog);
    let (_, skipped) = m.review_gate().unwrap();
    assert_eq!(skipped, m.undecided());
}

/// Was pbr_export.rs::proceeding_with_warnings_waits_for_a_plan_in_flight (audit 08f-2). Note NW8: a press during the
/// plan writes nothing; the press after it lands exports past the pitfall.
#[test]
fn an_export_with_a_pitfall_waits_for_a_plan_in_flight() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    m.set_json_value("landscape/rock01", "match8", Some(json!(r"x\leaf_s.dds")));
    idle_long(&mut m);
    m.export_clicked();
    m.replan();
    m.export_from_review();
    assert!(!m.export_queued() && m.export.running.is_none());
    idle_long(&mut m);
    assert!(m.export.summary.is_none());
    m.export_from_review();
    idle_long(&mut m);
    assert!(m.export.summary.is_some());
}

/// Note NW8: a press during a plan writes nothing; the press on the settled plan skips the undecided textures (N3).
#[test]
fn export_from_review_waits_for_a_plan_in_flight() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export_clicked();
    // A plan starts.
    m.decide(ROCK, Answer::Subtype(Subtype::Diffuse));
    m.export_from_review();
    assert!(!m.export_queued() && m.export.running.is_none());
    idle_long(&mut m);
    assert!(m.export.summary.is_none());
    m.export_from_review();
    idle_long(&mut m);
    let s = m
        .export
        .summary
        .clone()
        .expect("exported on the settled plan");
    assert!(
        s.skipped > 0,
        "the other undecided textures were skipped (N3)"
    );
    assert!(d
        .path()
        .join("export/textures/landscape/rock01.dds")
        .exists());
}

#[test]
fn export_from_review_reruns_the_blocks() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    answer_all_but_subtypes(&mut m);
    // Emissive is on with no emissive texture: a block only once rock01 is a PBR set, which it is not yet.
    m.set_json_value("landscape/rock01", "emissive", Some(json!(true)));
    idle_long(&mut m);
    m.export_clicked();
    assert!(m.review.is_some());
    m.decide(ROCK, Answer::Subtype(Subtype::PbrAlbedo));
    idle_long(&mut m);
    while let Some(k) = m.undecided_keys().first().cloned() {
        let st = m.subtype_question(&k).flatten().unwrap_or(Subtype::Diffuse);
        m.decide(&k, Answer::Subtype(st));
        idle_long(&mut m);
    }
    m.export_from_review();
    idle_long(&mut m);
    assert!(m.export.running.is_none() && m.export.summary.is_none());
    assert!(m.review_gate().unwrap_err().starts_with("Fix "));
}

/// Note NW8: the press plans again for the changed source and writes nothing; the press over the new rows exports.
#[test]
fn export_from_review_plans_again_when_a_source_changed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export_clicked();
    let p = m.root.clone().unwrap().join(LEAF);
    image::ImageBuffer::from_fn(32, 32, |_, _| image::Rgba([9u8, 9, 9, 255]))
        .save(&p)
        .unwrap();
    let g = m.generation();
    m.export_from_review();
    assert!(m.generation() == g + 1 && !m.export_queued());
    idle_long(&mut m);
    assert!(m.export.summary.is_none());
    assert!(m.items.iter().all(|i| !i.changed_on_disk));
    m.export_from_review();
    idle_long(&mut m);
    assert!(m.export.summary.is_some());
}

#[test]
fn deciding_the_last_undecided_texture_never_exports_by_itself() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export_clicked();
    m.accept_all_suggestions();
    idle_long(&mut m);
    // Accept all leaves the questions that are not a sub-type.
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Cutout));
    m.decide(ODD, Answer::Acknowledge(Code::DimSmall));
    m.decide(NORMAL, Answer::Green(GreenConvention::Directx));
    idle_long(&mut m);
    assert_eq!(m.undecided(), 0, "{:?}", m.undecided_keys());
    assert!(m.export.summary.is_none() && m.review.is_some());
    assert_eq!(
        m.review_button_text(),
        format!("Export {} files", m.review_gate().unwrap().0)
    );
}

#[test]
fn opening_another_folder_closes_review_without_exporting() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export_clicked();
    // A scan-finished read pending, so the click below is queued (Note NW8: Review queues behind nothing else).
    let _read = scan_read_pending(&mut m);
    m.export_from_review();
    assert!(m.export_queued());
    let d2 = tempfile::tempdir().unwrap();
    let root2 = mod_folder(d2.path());
    assert!(m.request_open(root2.clone()));
    idle_long(&mut m);
    assert!(m.review.is_none());
    assert!(!(m.bottom.open && m.bottom.tab == BottomTab::Review));
    assert!(m.export.summary.is_none());
    assert!(!root2.join("sdc.toml").exists());
}

/// K4: Reload drops a queued Review export and closes Review.
#[test]
fn reload_closes_review_and_drops_its_queued_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export_clicked();
    let _read = scan_read_pending(&mut m);
    m.export_from_review();
    assert!(m.export_queued());
    m.reload_documents();
    assert!(!m.export_queued());
    idle_long(&mut m);
    assert!(m.review.is_none());
    assert!(m.export.summary.is_none() && m.export.running.is_none());
}

#[test]
fn undo_reverts_a_decision_made_in_review() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export_clicked();
    m.decide(ROCK, Answer::Subtype(Subtype::Diffuse));
    idle_long(&mut m);
    assert!(!m.undecided_keys().contains(&ROCK.to_string()));
    m.undo();
    idle_long(&mut m);
    assert!(m.undecided_keys().contains(&ROCK.to_string()));
    assert!(m.review.is_some() && m.export.summary.is_none());
}

#[test]
fn the_gate_names_a_read_only_project() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export_clicked();
    assert!(m.review.is_some());
    assert_eq!(m.fix_off(), None);
    std::fs::write(m.root.clone().unwrap().join("sdc.toml"), "nonsense = [").unwrap();
    m.reload_documents();
    idle_long(&mut m);
    m.open_review();
    let why = m.review_gate().unwrap_err();
    assert!(why.starts_with("sdc.toml is read-only: "), "{why}");
    assert_eq!(m.fix_off(), Some(why));
}

#[test]
fn fix_buttons_wait_for_a_plan_in_flight() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.replan();
    assert_eq!(m.fix_off().as_deref(), Some("Wait for the plan to finish"));
    idle_long(&mut m);
    assert_eq!(m.fix_off(), None);
}

#[test]
fn closing_review_collapses_the_panel_it_showed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export_clicked();
    assert!(m.bottom.open);
    m.close_review();
    assert!(m.review.is_none() && !m.bottom.open);
}

// ---- ported from export_undecided.rs (the undecided list is Review's now)

/// Every non-sub-type question answered, so only the sub-types are still undecided.
fn answer_all_but_subtypes(m: &mut AppModel) {
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Cutout));
    m.decide(ODD, Answer::Acknowledge(Code::DimSmall));
    m.decide(NORMAL, Answer::Green(GreenConvention::Directx));
    idle_long(m);
}

#[test]
fn a_texture_without_a_sub_type_suggestion_stays_listed_and_undecided() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    // leaf's sub-type is decided; it now waits for its alpha meaning, which Accept all never answers.
    m.decide(LEAF, Answer::Subtype(Subtype::Diffuse));
    idle_long(&mut m);
    assert_eq!(m.subtype_question(LEAF), None);
    assert!(m.undecided_keys().contains(&LEAF.to_string()));
    m.export_clicked();
    assert!(m.review.is_some());
    m.accept_all_suggestions();
    assert!(m.undecided_keys().contains(&LEAF.to_string()));
    assert!(m.export.running.is_none());
    idle_long(&mut m);
    assert!(m.undecided_keys().contains(&LEAF.to_string()));
    assert!(!m.undecided_keys().contains(&ROCK.to_string()));
}

// ---- fix round 1

/// A press waits for a scan-finished read (AF4); a plan starts and then a fresh read (no scan DB: it lands at once,
/// unchanged), which never starts the press on the stale plan. Note NW8: nor does that plan; the next press exports.
#[test]
fn a_scan_read_landing_before_the_plan_never_starts_a_queued_review_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export_clicked();
    assert!(m.review.is_some());
    let _read = scan_read_pending(&mut m);
    m.export_from_review();
    assert!(m.export_queued(), "guard: the press waits for the read");
    m.hold_plan_results = true;
    m.replan();
    assert!(
        m.export_queued() && !m.votes_pending(),
        "guard: the plan dropped the read and kept the press"
    );
    m.scan_db = None;
    m.refresh_mesh_votes(false);
    assert!(
        m.export.running.is_none(),
        "started while a plan was in flight"
    );
    assert!(m.full_plan_pending(), "guard: the plan is held");
    m.hold_plan_results = false;
    for x in m.take_held() {
        m.handle_held(x);
    }
    idle_long(&mut m);
    assert!(
        m.export.summary.is_none(),
        "the press during the plan wrote"
    );
    m.export_from_review();
    idle_long(&mut m);
    assert!(m.export.summary.is_some(), "exported on the settled plan");
}

/// Closing Review (Task 1.4's Close) drops its queued export.
#[test]
fn closing_review_drops_its_queued_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export_clicked();
    let _read = scan_read_pending(&mut m);
    m.export_from_review();
    assert!(m.export_queued());
    m.close_review();
    assert!(!m.export_queued());
    idle_long(&mut m);
    assert!(m.export.summary.is_none() && m.export.running.is_none());
}

/// Note NW8, t9b review (Minor): the notice asks to look at Review's list, so closing Review takes it out of the
/// status note and the status line, alone or in front of the counts. Its Messages entry stays, and so does any other
/// note.
#[test]
fn closing_review_clears_the_plan_changed_notice() {
    const NOTICE: &str = "The plan changed. Check the list and press Export again.";
    for counts_shown in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened(d.path());
        m.export_clicked();
        idle_long(&mut m);
        m.replan();
        m.export_from_review();
        assert_eq!(m.status_line, NOTICE, "guard: the notice alone");
        if counts_shown {
            idle_long(&mut m);
            assert_eq!(
                m.status_line,
                format!("{NOTICE} {}", m.status_line_counts()),
                "guard"
            );
        }
        m.close_review();
        assert_eq!(m.status_note, None, "counts shown: {counts_shown}");
        assert_eq!(m.status_line, m.status_line_counts());
        assert_eq!(m.messages.entries().filter(|e| e.text == NOTICE).count(), 1);
        idle_long(&mut m);
        m.open_review();
        m.status_note = Some("Another note.".into());
        m.status_line = "Another note. 1 file".into();
        m.close_review();
        assert_eq!(m.status_note.as_deref(), Some("Another note."));
        assert_eq!(m.status_line, "Another note. 1 file");
    }
}

/// Review's Export does nothing while Review is closed.
#[test]
fn export_from_review_needs_review_open() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    assert!(m.review.is_none());
    m.replan();
    m.export_from_review();
    assert!(!m.export_queued());
    idle_long(&mut m);
    assert!(m.export.summary.is_none() && m.export.running.is_none());
}

/// `support::pbr_with_edited_json`, a JSON edit (so the next export has something to write), Review open.
fn reviewing_an_edited_json(dir: &std::path::Path) -> (AppModel, std::path::PathBuf) {
    let (mut m, p) = pbr_with_edited_json(dir);
    m.set_json_value("landscape/rock01", "specular_level", Some(json!(0.06)));
    idle_long(&mut m);
    m.open_review();
    (m, p)
}

fn exported_from_review(m: &mut AppModel) {
    m.export_from_review();
    idle_long(m);
    assert!(m.export.summary.is_some(), "{:?}", m.review_gate());
}

#[test]
fn review_shows_an_edited_pgpatcher_json() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, p) = pbr_with_edited_json(d.path());
    m.open_review();
    let l = m
        .review_json()
        .into_iter()
        .find(|l| l.kind == JsonKind::PgPatcher)
        .unwrap();
    assert_eq!((l.path, l.state), (p, DiskState::Edited));
}

/// Spec C9 (supersedes R6's question and Note FC5's wait for it): Review open for its own reasons with an edited
/// PGPatcher JSON asks nothing; its Export keeps the file and lists it as not written, with the warning.
#[test]
fn review_export_keeps_an_edited_pgpatcher_json_and_lists_it() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, p) = reviewing_an_edited_json(d.path());
    assert_eq!(m.review_gate().map(|_| ()), Ok(()), "nothing to answer");
    exported_from_review(&mut m);
    assert_eq!(m.dialog, None);
    assert!(std::fs::read_to_string(&p).unwrap().contains("edited"));
    let rows: Vec<_> = m
        .export
        .not_written
        .iter()
        .map(|r| r.entry.path.clone())
        .collect();
    assert_eq!(rows, std::slice::from_ref(&p));
    let toast = format!(
        "PGPatcher JSON not written: {}; see Not written in the Files tab",
        p.display()
    );
    assert!(
        m.messages.entries().any(|e| e.text == toast),
        "{:?}",
        m.messages.entries().map(|e| &e.text).collect::<Vec<_>>()
    );
}

/// C2 with a PBR set: Tessalith's own JSON reads as Ours, so the second export starts without Review or a question.
#[test]
fn our_own_pgpatcher_json_does_not_open_review() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    m.decide(LEAF, Answer::Subtype(Subtype::Diffuse));
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Cutout));
    m.decide(ODD, Answer::Subtype(Subtype::Diffuse));
    m.decide(ODD, Answer::Acknowledge(Code::DimSmall));
    idle_long(&mut m);
    m.export_clicked();
    idle_long(&mut m);
    let p = pgp_json_path(&m);
    let l = m
        .review_json()
        .into_iter()
        .find(|l| l.kind == JsonKind::PgPatcher)
        .unwrap();
    assert_eq!((l.path, l.state), (p, DiskState::Ours));
    m.export_clicked();
    assert!(m.review.is_none() && m.export.running.is_some());
    idle_long(&mut m);
    assert_eq!(m.dialog, None);
}

/// `pbr_ready` with leaf and odd decided (not `decide_all`, which would make rock01 a plain diffuse): nothing is
/// undecided, so only a pitfall could open Review.
fn decided_pbr(dir: &std::path::Path) -> AppModel {
    let mut m = pbr_ready(dir);
    m.decide(LEAF, Answer::Subtype(Subtype::Diffuse));
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Cutout));
    m.decide(ODD, Answer::Subtype(Subtype::Diffuse));
    m.decide(ODD, Answer::Acknowledge(Code::DimSmall));
    idle_long(&mut m);
    m
}

/// Note FM (supersedes FC2, FC7, FC12 as to the ticks): a PGPatcher pitfall is an ordinary Warning row in Problems.
/// It opens no Review and gates nothing.
#[test]
fn a_pgpatcher_pitfall_is_a_problems_row_not_a_gate() {
    let d = tempfile::tempdir().unwrap();
    let mut m = decided_pbr(d.path());
    m.set_json_value("landscape/rock01", "match8", Some(json!(r"x\leaf_s.dds")));
    idle_long(&mut m);
    // match8 here raises two pitfalls: its `_s` list, and match slots that point at different textures.
    let asks = pbr_export::export_asks(&m);
    assert_eq!(asks.len(), 2, "{asks:?}");
    let rows = problems(&m);
    for a in &asks {
        let r = rows.iter().find(|p| p.text == a.text);
        assert_eq!(r.map(|p| p.level), Some(Level::Warning), "{}", a.text);
    }
    assert_eq!(m.review_gate().map(|_| ()), Ok(()));
    // With nothing else to ask, the click exports at once.
    m.export_clicked();
    assert!(m.review.is_none(), "a pitfall alone opens no Review");
    assert!(m.export.running.is_some(), "{:?}", m.status_line);
    idle_long(&mut m);
    assert!(m.export.summary.is_some());
    // Review open for another reason: its Export is enabled with the pitfalls listed in Problems.
    m.open_review();
    assert_eq!(m.review_gate().map(|_| ()), Ok(()));
}

/// Note FM: Review still gates on a blocker and on an undecided texture (it opens, and Export skips it). An edited
/// PGPatcher JSON no longer gates (spec C9: `review_has_no_pgpatcher_question`); a NIF overwrite question does
/// (`review_nif_answer::export_waits_for_a_foreign_nif_answer`).
#[test]
fn review_still_gates_on_blockers_and_undecided() {
    // A blocker disables Export.
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    m.set_json_value("landscape/rock01", "emissive", Some(json!(true)));
    m.export_clicked();
    assert!(m.review.is_some());
    assert_eq!(m.review_gate(), Err("Fix 1 blocker first".to_string()));
    // An undecided texture opens Review instead of exporting; Export then skips it.
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    assert!(m.undecided() > 0);
    m.export_clicked();
    assert!(m.review.is_some() && m.export.running.is_none());
    assert_eq!(m.review_gate().map(|g| g.1), Ok(m.undecided()));
}

/// Spec C9 (P2, Task 11b): Review no longer asks about an edited PGPatcher JSON. Opened for undecided textures with a
/// PGPatcher JSON Tessalith did not write at its path, it shows no Keep / Overwrite controls, and its Export is enabled
/// once the textures are decided. Catches the question row, or its gate, left in place.
#[test]
fn review_has_no_pgpatcher_question() {
    use egui_kittest::kittest::Queryable as _;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    let p = pgp_json_path(&m);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, "{ \"edited\": true }\n").unwrap();
    assert!(m.undecided() > 0, "guard: undecided textures");
    m.export_clicked();
    assert!(
        m.review.is_some() && m.export.running.is_none(),
        "guard: Review opens for the undecided textures"
    );
    assert!(m.pgp_json_edited(), "guard: the JSON is not Tessalith's");
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    for label in ["Keep the edited file", "Overwrite it"] {
        assert!(h.query_by_label(label).is_none(), "Review shows {label}");
    }
    let m = h.state_mut();
    m.decide(LEAF, Answer::Subtype(Subtype::Diffuse));
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Cutout));
    m.decide(ODD, Answer::Subtype(Subtype::Diffuse));
    m.decide(ODD, Answer::Acknowledge(Code::DimSmall));
    idle_long(m);
    assert_eq!(m.undecided(), 0, "guard: every texture is decided");
    h.run();
    assert_eq!(h.state().review_gate().map(|_| ()), Ok(()));
    let text = h.state().review_button_text();
    assert!(
        !h.get_by_label(&text).accesskit_node().is_disabled(),
        "{text} is disabled"
    );
}

/// The labels of the widgets Review draws, sorted: the tab's panel rect, every role that carries text. Paths under
/// `skip` (the test's temp folder) show it as `<tmp>`.
fn review_labels(h: &Harness<'static, AppModel>, skip: &str) -> Vec<String> {
    let panel = support::panel(&h.ctx, "bottom");
    // The Sets list scrolls under this panel: a card or the drop hint scrolled out of view still has a box in the
    // panel's rect once the cards are tall enough (Note HP). Everything under the Sets column's own node is left out.
    let sets = support::panel(&h.ctx, "sets");
    let search = h
        .root()
        .children_recursive()
        .find(|n| n.accesskit_node().placeholder() == Some("Search sets"))
        .expect("the Search sets box");
    // Containers have no box of their own: the column's node is the topmost ancestor of the search box whose
    // descendants all lie inside the Sets column's width.
    let inside = |n: &egui_kittest::Node<'_>| {
        n.children_recursive()
            .filter_map(|c| c.accesskit_node().bounding_box())
            .all(|b| b.x0 >= f64::from(sets.min.x) - 2.0 && b.x1 <= f64::from(sets.max.x) + 2.0)
    };
    let column = std::iter::successors(search.parent(), |n| n.parent())
        .take_while(|n| inside(n))
        .last()
        .expect("the Sets column's node");
    let in_sets: std::collections::HashSet<_> = std::iter::once(column.accesskit_node().id())
        .chain(column.children_recursive().map(|n| n.accesskit_node().id()))
        .collect();
    let mut out: Vec<String> = h
        .root()
        .children_recursive()
        .filter(|n| !in_sets.contains(&n.accesskit_node().id()))
        .filter(|n| {
            n.accesskit_node().bounding_box().is_some_and(|b| {
                b.x0 >= f64::from(panel.min.x)
                    && b.y0 >= f64::from(panel.min.y)
                    && b.x1 <= f64::from(panel.max.x)
                    && b.y1 <= f64::from(panel.max.y)
            })
        })
        .filter(|n| n.accesskit_node().role() != egui::accesskit::Role::TextRun)
        .filter_map(|n| {
            let a = n.accesskit_node();
            a.label().or_else(|| a.value())
        })
        .filter(|l| !l.is_empty())
        .map(|l| l.replace(skip, "<tmp>"))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// P17: the EXACT groups and rows Review shows. The list is intentionally exact: a new, renamed or returning group or row must fail this test and be added on purpose. An absence-only test passes after any rename, so this lists everything
/// drawn in the tab for one fixture: an undecided project with its export folder chosen, one NIF edit written and
/// one blocked. There is no Warnings group, no half-size question and no Stale outputs group.
#[test]
fn review_has_no_half_size_or_stale_group() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    choose_export(&mut m, d.path().join("export"));
    m.set_nif_review_rows(vec![
        sdc_gui::model::meshes::NifReviewRow {
            path: r"meshes\a.nif".into(),
            mod_name: "My Mod".into(),
            draft: Default::default(),
            draft_unsaved: false,
            kept_backup: None,
            record: d
                .path()
                .join(r"export\.sdc\nif-edits\meshes\a.nif.sdc-nifedit.toml"),
            record_move_aside: None,
            draft_backup: None,
            export_note: None,
            draft_removals: vec![],
            nif_matches: false,
            blocked: None,
            foreign: None,
            answer: None,
            compaction: None,
        },
        sdc_gui::model::meshes::NifReviewRow {
            path: r"meshes\b.nif".into(),
            mod_name: "My Mod".into(),
            draft: Default::default(),
            draft_unsaved: false,
            kept_backup: None,
            record: d
                .path()
                .join(r"export\.sdc\nif-edits\meshes\b.nif.sdc-nifedit.toml"),
            record_move_aside: None,
            draft_backup: None,
            export_note: None,
            draft_removals: vec![],
            nif_matches: false,
            blocked: Some("conflicts are open".into()),
            foreign: None,
            answer: None,
            compaction: None,
        },
    ]);
    m.open_review();
    m.review.as_mut().unwrap().options_open = true;
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        // Tall, so the footer's list, at most a third of the tab, holds every row.
        .with_size(egui::vec2(1500.0, 1080.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    let skip = d.path().to_string_lossy().into_owned();
    let got = review_labels(&h, &skip);
    // Review E2: the tab's label counts problems and notes apart; it is computed, not written out.
    let tab =
        sdc_gui::model::bottom::tab_label(sdc_gui::model::bottom::cached_tab_counts(h.state()));
    let expected: Vec<&str> = vec![
        "1 file · checking which changed…",
        "Accept all suggestions",
        "Acknowledge for this texture",
        "Also export as",
        "Also folders go in",
        "Also folders go in: <tmp>\\export",
        "Also updated:",
        "Blockers (0)",
        "CM",
        "CM folder name",
        "Choose where the Also folders go…",
        "Close",
        "Complex material",
        "Export 1 file + 1 NIF edit (skip 4 undecided, 1 NIF edit)",
        "Export without review next time",
        "Files",
        "Messages",
        "NIF edits (1)",
        "NIF edits skipped (1)",
        "None",
        "Options",
        "PBR",
        "PBR folder name",
        &tab,
        "Recipe settings…",
        "Review",
        "Set type: Landscape diffuse ✓",
        "Set type: PBR normal ✓",
        "Set type…",
        "Skip these sets",
        "This texture is too small for its format — use a bigger image",
        "Undecided (4)",
        "Vanilla",
        "Vanilla folder name",
        "What will be written",
        "a.nif (<tmp>\\export\\meshes\\a.nif)",
        "a.nif.sdc-nifedit.toml (<tmp>\\export\\.sdc\\nif-edits\\meshes\\a.nif.sdc-nifedit.toml)",
        "landscape/rock01",
        "leaf.png",
        "manifest.jsonl (<tmp>\\export\\textures\\_sdc\\manifest.jsonl)",
        "meshes\\a.nif · My Mod · written to <tmp>\\export",
        "meshes\\b.nif: conflicts are open",
        "odd.png",
        "rock01.png",
        "rock01_normal.png",
        "▼",
    ];
    assert_eq!(got, expected, "{got:#?}");
}

/// Spec C8: an output Tessalith did not write is listed in Review under "Not Tessalith's", and the count line uses the
/// same words. Catches the old "Protected" heading.
#[test]
fn a_foreign_output_is_listed_under_not_tessaliths() {
    use egui_kittest::kittest::Queryable as _;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_chosen_decided(d.path());
    let path = m
        .item("g/a.png")
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .output
        .clone();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"foreign").unwrap();
    m.open_review();
    idle_long(&mut m);
    assert_eq!(
        m.written_text(),
        "Will be written (3) · Not Tessalith's (1)"
    );
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        // Tall, so the footer's capped list reaches its last group.
        .with_size(egui::vec2(1500.0, 2000.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    h.get_by_label("Not Tessalith's");
    assert!(h.query_by_label("Protected").is_none());
}

/// A filled diffuse, a six-file cube and a PBR set whose `_rmaos` bakes from its normal, all decided.
fn reads_other_files(dir: &std::path::Path) -> AppModel {
    use image::{ImageBuffer, Luma, Rgb};
    let a = dir.join("textures/a");
    std::fs::create_dir_all(&a).unwrap();
    for n in ["wall", "rock"] {
        colour(&a.join(format!("{n}.png")), 90);
    }
    let ramp = |x: u32, _| Luma([(x * 4) as u8]);
    ImageBuffer::from_fn(64, 64, ramp)
        .save(a.join("wall_opacity.png"))
        .unwrap();
    for (i, f) in ["px", "nx", "py", "ny", "pz", "nz"].iter().enumerate() {
        ImageBuffer::from_pixel(16, 16, Rgb([30 + 40 * i as u8, 20, 10]))
            .save(a.join(format!("chrome_e_{f}.png")))
            .unwrap();
    }
    ImageBuffer::from_fn(64, 64, |x, _| {
        Rgb([if x % 2 == 0 { 204u8 } else { 51 }, 128, 230])
    })
    .save(a.join("rock_n.png"))
    .unwrap();
    ImageBuffer::from_pixel(64, 64, Rgb([100u8, 0, 255]))
        .save(a.join("rock_rmaos.png"))
        .unwrap();
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    let cube = m.items.iter().find(|i| i.key.contains("chrome"));
    let cube = cube.expect("the cube's item").key.clone();
    m.set_field(&cube, "subtype", json!("cubemap"));
    m.set_field("a/wall.png", "subtype", json!("diffuse"));
    m.set_field("a/wall.png", "alpha.policy", json!("blend"));
    idle_long(&mut m);
    decide_all(&mut m);
    idle_long(&mut m);
    assert_eq!(m.undecided(), 0, "fixture: every output is written");
    m
}

/// Notes NW8, PB7: a file an output reads besides its own input (an alpha helper, a later cube face, the normal a
/// roughness map bakes from) changes behind an open Review. The press writes nothing and says why, and a press over the
/// new list exports. With nothing changed the first press exports. Catches a check of each job's input alone.
#[test]
fn review_notices_a_changed_helper_and_cube_face() {
    type Reads = fn(&engine::policy::ResolvedJob) -> Vec<&std::path::Path>;
    const NOTICE: &str = "The plan changed. Check the list and press Export again.";
    let rows: [(&str, Option<(&str, Reads)>); 4] = [
        (
            "an alpha helper",
            Some(("a/wall_opacity.png", |j| {
                j.fill.iter().map(|f| f.source.path.as_path()).collect()
            })),
        ),
        (
            "the third face of a cube",
            Some(("a/chrome_e_py.png", |j| {
                let faces = j.cube.iter().flat_map(|c| &c.sources);
                faces.map(|s| s.path.as_path()).collect()
            })),
        ),
        (
            "a baked normal",
            Some(("a/rock_n.png", |j| {
                j.bake.iter().map(|b| b.normal.as_path()).collect()
            })),
        ),
        ("nothing", None),
    ];
    for (what, change) in rows {
        let d = tempfile::tempdir().unwrap();
        let mut m = reads_other_files(d.path());
        m.open_review();
        assert!(m.review_gate().is_ok(), "{what}: {:?}", m.review_gate());
        // Each file once, though the normal is an input of its own and the roughness map's too.
        let named: Vec<PathBuf> = m
            .items
            .iter()
            .filter_map(|i| i.job.as_ref())
            .flat_map(|j| {
                let packed = j.pack.iter().flat_map(|p| &p.sources).map(|s| &s.path);
                let faces = j.cube.iter().flat_map(|c| &c.sources).map(|s| &s.path);
                let own = j.pack.is_none().then_some(&j.input);
                own.into_iter()
                    .chain(packed)
                    .chain(faces)
                    .chain(j.fill.iter().map(|f| &f.source.path))
                    .chain(j.bake.iter().map(|b| &b.normal))
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .collect();
        let distinct: std::collections::HashSet<&PathBuf> = named.iter().collect();
        assert!(distinct.len() < named.len(), "fixture: a shared source");
        let reads = source_reads();
        assert_eq!(m.check_sources(), 0, "{what}");
        assert_eq!(source_reads() - reads, distinct.len(), "{what}");
        let output =
            |m: &AppModel, key: &str| m.item(key).unwrap().job.as_ref().unwrap().output.clone();
        let readers: Vec<PathBuf> = m
            .items
            .iter()
            .filter(|i| {
                let j = i.job.as_ref();
                j.is_some_and(|j| j.fill.is_some() || j.cube.is_some() || j.bake.is_some())
            })
            .map(|i| output(&m, &i.key))
            .collect();
        assert_eq!(readers.len(), 3, "fixture: one reader for each row");
        let all_written = |m: &AppModel| {
            let s = m.export.summary.as_ref().expect("an export ran");
            assert_eq!(s.failed, 0, "{what}");
            for f in &readers {
                assert!(f.is_file(), "{what}: {}", f.display());
            }
        };
        let mut reader = None;
        if let Some((file, reads)) = change {
            let path = m.root.as_ref().unwrap().join(file);
            let read_by = |i: &&items::TextureItem| {
                i.job
                    .as_ref()
                    .is_some_and(|j| reads(j).contains(&path.as_path()))
            };
            let item = m.items.iter().find(read_by);
            reader = Some(
                item.unwrap_or_else(|| panic!("fixture: {what}"))
                    .key
                    .clone(),
            );
            let was = std::fs::metadata(&path).unwrap().modified().unwrap();
            let mut img = image::open(&path).unwrap();
            img.invert();
            img.save(&path).unwrap();
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(was + Duration::from_secs(10)).unwrap();
        }
        let exported = |m: &AppModel| m.export.summary.is_some();
        m.export_from_review();
        let flagged: Vec<String> = m
            .items
            .iter()
            .filter(|i| i.changed_on_disk)
            .map(|i| i.key.clone())
            .collect();
        idle_long(&mut m);
        let Some(reader) = reader else {
            all_written(&m);
            assert_eq!(flagged, [""; 0], "{what}");
            continue;
        };
        assert!(!exported(&m), "{what}: nothing is written");
        assert_eq!(dds_under(&d.path().join("export")), 0, "{what}");
        assert_eq!(m.status_note.as_deref(), Some(NOTICE), "{what}");
        assert!(m.messages.entries().any(|e| e.text == NOTICE), "{what}");
        assert!(flagged.contains(&reader), "{what}: {flagged:?}");
        assert!(m.items.iter().all(|i| !i.changed_on_disk), "{what}");
        m.export_from_review();
        idle_long(&mut m);
        all_written(&m);
        assert!(output(&m, &reader).is_file(), "{what}: its reader");
    }
}

/// `rock` and `stone`, whose packed files have one item key.
fn two_packs_of_one_key(dir: &std::path::Path) -> AppModel {
    let toml = ["stone", "stone_roughness", "stone_ao"].map(|name| {
        let read = name.replace("stone", "rock");
        format!("[inputs.\"a/{name}.png\"]\nas = \"b/{read}.png\"\n")
    });
    let files =
        ["rock", "stone"].map(|s| ["", "_roughness", "_ao"].map(|t| format!("a/{s}{t}.png")));
    let files: Vec<&str> = files.iter().flatten().map(String::as_str).collect();
    let mut m = textures_fixture(dir, &files, &toml.concat());
    decide_all(&mut m);
    idle_long(&mut m);
    let packed = m.items.iter().filter(|i| i.kind == items::ItemKind::Packed);
    let packs = m
        .producers
        .values()
        .flatten()
        .filter(|p| p.sources.len() > 1);
    assert_eq!(
        (packed.count(), packs.count()),
        (1, 2),
        "fixture: one item for two packs"
    );
    m
}

/// Another picture in the source `a/<name>.png`, ten seconds newer.
fn change_source(m: &AppModel, name: &str) {
    let path = m.root.as_ref().unwrap().join(format!("a/{name}.png"));
    let was = std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut img = image::open(&path).unwrap();
    img.invert();
    img.save(&path).unwrap();
    let f = std::fs::File::options().write(true).open(&path).unwrap();
    f.set_modified(was + Duration::from_secs(10)).unwrap();
}

/// Two packed files can have one item key, and the list then keeps one of the two jobs. Review also sees a change of a
/// source that only the other one reads. Catches a check of the kept job's sources alone, which exports the new file
/// under the old list.
#[test]
fn review_notices_a_changed_source_of_a_pack_the_list_leaves_out() {
    for changed in ["rock_roughness", "rock_ao", "stone_roughness", "stone_ao"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = two_packs_of_one_key(d.path());
        m.open_review();
        assert!(m.review_gate().is_ok(), "{:?}", m.review_gate());
        assert_eq!(m.check_sources(), 0, "{changed}");
        change_source(&m, changed);
        m.export_from_review();
        idle_long(&mut m);
        assert!(
            m.export.summary.is_none(),
            "{changed}: exported under the old list"
        );
        assert!(
            m.status_line.contains("The plan changed."),
            "{changed}: {}",
            m.status_line
        );
    }
}

/// The same while only the fast plan of an edit of one of the two sets has landed. Catches a splice whose new item stands
/// for its own set alone.
#[test]
fn a_fast_plan_keeps_the_sources_of_a_pack_the_list_leaves_out() {
    for edited in ["a/rock.png", "a/stone.png"] {
        for changed in ["rock_roughness", "rock_ao", "stone_roughness", "stone_ao"] {
            let what = format!("{edited} edited, {changed} changed");
            let d = tempfile::tempdir().unwrap();
            let mut m = two_packs_of_one_key(d.path());
            m.hold_plan_results = true;
            m.set_field(edited, "mips.levels", json!(3));
            land_alone(&mut m, true);
            assert_eq!(m.check_sources(), 0, "{what}: premise");
            change_source(&m, changed);
            assert!(m.check_sources() > 0, "{what}: not noticed");
        }
    }
}
