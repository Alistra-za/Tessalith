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

const ASKED: &str = "The plan changed. Check the list and press Export again.";

/// Note SQ: a clean project of sets `a` and `u`, four outputs under `<dir>/export`, with Review open over its plan.
fn shown(dir: &std::path::Path) -> AppModel {
    let mut m = opened_chosen_decided(dir);
    m.open_review();
    idle_long(&mut m);
    m
}

fn press_review(m: &mut AppModel) {
    m.export_from_review();
    idle_long(m);
}

/// Note SQ: nothing was written, Review is open again, and Messages name `named`.
#[track_caller]
fn asked_again(m: &AppModel, dir: &std::path::Path, named: &str) {
    let said: Vec<&String> = m.messages.entries().map(|e| &e.text).collect();
    assert_eq!(dds_under(&dir.join("export")), 0, "{said:#?}");
    assert!(
        m.review.is_some() && m.export.summary.is_none(),
        "{said:#?}"
    );
    assert_eq!(m.status_note.as_deref(), Some(ASKED), "{said:#?}");
    let changed = "No output was written (no DDS, JSON or mesh). Changed since Review: ";
    assert!(
        said.iter()
            .any(|t| t.starts_with(changed) && t.contains(named)),
        "{said:#?}"
    );
}

/// The press after the question, over the rows now shown, writes.
#[track_caller]
fn asks_once(m: &mut AppModel) {
    press_review(m);
    let summary = m.export.summary.as_ref().expect("the second press exports");
    assert_eq!((summary.failed, summary.cancelled.len()), (0, 0));
    assert!(m.review.is_none());
}

#[test]
fn a_source_added_after_the_plan_is_not_written_unasked() {
    let d = tempfile::tempdir().unwrap();
    let mut m = shown(d.path());
    colour(&d.path().join("textures/g/late.png"), 20);
    flat(&d.path().join("textures/g/late_n.png"));
    press_review(&mut m);
    asked_again(&m, d.path(), "late.dds");
    asks_once(&mut m);
    assert_eq!(dds_under(&d.path().join("export")), 6);
}

#[test]
fn a_preset_edited_on_disk_is_asked_about() {
    let d = tempfile::tempdir().unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    let write = |levels: u32| {
        let text = format!(
            "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n\
             [categories.color.mips]\nlevels = {levels}\n"
        );
        std::fs::write(presets.join("mine.toml"), text).unwrap();
    };
    write(3);
    let mut m = opened_chosen_decided(d.path());
    m.user_presets = Some(presets.clone());
    m.replan();
    idle_long(&mut m);
    m.set_preset(Some("mine".into()));
    idle_long(&mut m);
    let planned = |m: &AppModel| m.item("g/a.png").unwrap().job.clone().unwrap().profile.mips;
    assert_eq!(
        planned(&m).levels,
        engine::config::MipLevels::Count(3),
        "premise: the preset is on"
    );
    m.open_review();
    idle_long(&mut m);
    write(2);
    press_review(&mut m);
    asked_again(&m, d.path(), "g/a.dds");
    asks_once(&mut m);
}

#[test]
fn a_refused_export_queues_no_nif_write() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_chosen_decided(d.path());
    m.set_nif_review_rows(vec![sdc_gui::model::meshes::NifReviewRow {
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
    }]);
    m.open_review();
    idle_long(&mut m);
    colour(&d.path().join("textures/g/late.png"), 20);
    press_review(&mut m);
    asked_again(&m, d.path(), "late.dds");
    assert!(!m.take_nif_export_due());
}

/// Note SQ: a source that breaks between the press and the run's plan leaves a file out that Review listed.
#[test]
fn a_source_broken_after_the_press_is_asked_about() {
    let d = tempfile::tempdir().unwrap();
    let mut m = shown(d.path());
    m.before_export_worker = Some(|m| {
        let a = m.root.as_ref().unwrap().join("g/a.png");
        std::fs::write(a, b"bad").unwrap();
    });
    press_review(&mut m);
    asked_again(&m, d.path(), "g/a.dds");
}

/// Note SQ: an unchanged plan never asks: a second export, one after a save, one after a scan's read.
#[test]
fn an_unchanged_plan_is_not_asked_about() {
    let d = tempfile::tempdir().unwrap();
    let mut m = shown(d.path());
    press_review(&mut m);
    assert_eq!(dds_under(&d.path().join("export")), 4, "{}", m.status_line);
    for step in ["again", "after a save", "after a scan"] {
        match step {
            "after a save" => {
                m.set_preset(Some("cs-quality".into()));
                idle_long(&mut m);
                m.save().unwrap();
            }
            "after a scan" => {
                let _db = scan_read_pending(&mut m);
                idle_long(&mut m);
            }
            _ => {}
        }
        m.open_review();
        idle_long(&mut m);
        press_review(&mut m);
        assert!(m.export.summary.is_some(), "{step}: {}", m.status_line);
        assert_ne!(m.status_note.as_deref(), Some(ASKED), "{step}");
    }
}

/// Note SQ: nor do a packed file, two files on one output, a refused recipe, or an export of one set of them.
#[test]
fn packed_shared_and_scoped_plans_are_not_asked_about() {
    let d = tempfile::tempdir().unwrap();
    let g = d.path().join("textures/g");
    for n in ["a", "u", "twin"] {
        colour(&g.join(format!("{n}.png")), 90);
        flat(&g.join(format!("{n}_n.png")));
    }
    flat(&g.join("twin.tga"));
    let gray = |name: &str, side: u32| {
        image::GrayImage::from_pixel(side, side, image::Luma([90]))
            .save(g.join(name))
            .unwrap();
    };
    gray("a_roughness.png", 64);
    gray("a_metallic.png", 64);
    gray("u_roughness.png", 64);
    image::GrayImage::from_pixel(64, 32, image::Luma([90]))
        .save(g.join("u_metallic.png"))
        .unwrap();
    let mut m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    assert!(
        m.items
            .iter()
            .any(|i| i.job.as_ref().is_some_and(|j| j.pack.is_some())),
        "premise: a packed file"
    );
    let rows = format!("{:?}", problems(&m));
    assert!(
        m.items.iter().any(|i| {
            use sdc_gui::model::items::ItemStatus;
            i.key.starts_with("g/twin.") && matches!(i.status, ItemStatus::Skipped(_))
        }),
        "premise: two files on one output"
    );
    assert!(
        rows.contains("u_metallic")
            && !m.items.iter().any(|i| {
                let job = i.job.as_ref();
                job.is_some_and(|j| j.output.ends_with("u_rmaos.dds") && j.pack.is_some())
            }),
        "premise: a refused recipe: {rows}"
    );
    for scope in [None, Some("g/a"), Some("g/u")] {
        match scope {
            None => m.open_review(),
            Some(id) => {
                let keys = crate::partial_export::keys(&m, &[id]);
                m.export_sets(keys, "Export set".into());
            }
        }
        idle_long(&mut m);
        assert!(m.review.is_some(), "{scope:?}: {}", m.status_line);
        press_review(&mut m);
        assert!(m.export.summary.is_some(), "{scope:?}: {}", m.status_line);
        assert_ne!(m.status_note.as_deref(), Some(ASKED), "{scope:?}");
        m.export.summary = None;
    }
    assert!(dds_under(&d.path().join("export")) > 3);
}

/// Note SQ: a set that reads another set's file, exported by itself.
#[test]
fn a_borrower_exported_alone_is_not_asked_about() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_chosen_decided(d.path());
    crate::partial_export::share(&mut m, "g/a_n.png", "g/u");
    for round in 0..2 {
        let keys = crate::partial_export::keys(&m, &["g/u"]);
        m.export_sets(keys, "Export set g/u".into());
        if m.review.is_none() {
            idle_long(&mut m);
        } else {
            press_review(&mut m);
        }
        assert!(m.export.summary.is_some(), "{round}: {}", m.status_line);
        assert_ne!(m.status_note.as_deref(), Some(ASKED), "{round}");
        m.export.summary = None;
    }
}

/// Note SQ: a set outside an Export set changes nothing that export writes.
#[test]
fn a_file_added_outside_an_exported_set_is_not_asked_about() {
    let d = tempfile::tempdir().unwrap();
    let mut m = shown(d.path());
    m.close_review();
    let keys = crate::partial_export::keys(&m, &["g/a"]);
    m.open_review();
    m.export_sets(keys, "Export set g/a".into());
    idle_long(&mut m);
    assert!(m.review.is_some(), "premise: {}", m.status_line);
    colour(&d.path().join("textures/g/late.png"), 20);
    flat(&d.path().join("textures/g/late_n.png"));
    press_review(&mut m);
    assert_ne!(m.status_note.as_deref(), Some(ASKED));
    assert_eq!(dds_under(&d.path().join("export")), 2);
}

/// Note SQ: a refused Export set stays one, and the next press writes that set alone.
#[test]
fn a_refused_export_of_a_set_keeps_its_scope() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_chosen_decided(d.path());
    let keys = crate::partial_export::keys(&m, &["g/a"]);
    m.open_review();
    m.export_sets(keys, "Export set g/a".into());
    idle_long(&mut m);
    for name in ["a_roughness.png", "a_metallic.png"] {
        image::GrayImage::from_pixel(64, 64, image::Luma([90]))
            .save(d.path().join("textures/g").join(name))
            .unwrap();
    }
    press_review(&mut m);
    asked_again(&m, d.path(), "a_rmaos.dds");
    assert_eq!(
        m.export_scope().map(|s| s.label.as_str()),
        Some("Export set g/a")
    );
    press_review(&mut m);
    assert!(m.export.summary.is_some(), "{}", m.status_line);
    assert_eq!(dds_under(&d.path().join("export")), 3);
}

/// Note SQ: an overwrite approved in Review goes with the press that is refused: the file keeps its bytes, also on
/// the next press.
#[test]
fn a_refused_export_replaces_no_approved_file() {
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
    std::fs::write(&path, b"mine").unwrap();
    m.open_review();
    idle_long(&mut m);
    press_review(&mut m);
    assert_eq!(std::fs::read(&path).unwrap(), b"mine");
    for row in &mut m.export.not_written {
        row.selected = true;
    }
    // A NIF row makes the overwrite go through Review.
    m.set_nif_review_rows(vec![crate::not_written::nif_row(r"meshes\x.nif")]);
    m.overwrite_not_written().unwrap();
    idle_long(&mut m);
    assert!(m.review.is_some(), "premise: {}", m.status_line);
    colour(&d.path().join("textures/g/late.png"), 20);
    flat(&d.path().join("textures/g/late_n.png"));
    press_review(&mut m);
    assert_eq!(m.status_note.as_deref(), Some(ASKED));
    assert_eq!(std::fs::read(&path).unwrap(), b"mine");
    press_review(&mut m);
    assert!(m.export.summary.is_some(), "{}", m.status_line);
    assert_eq!(std::fs::read(&path).unwrap(), b"mine");
}

/// Note SQ: a preset file written again with the same settings changes nothing that is written.
#[test]
fn a_preset_rewritten_with_equal_settings_is_not_asked_about() {
    let d = tempfile::tempdir().unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    let text = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    std::fs::write(presets.join("mine.toml"), text).unwrap();
    let mut m = opened_chosen_decided(d.path());
    m.user_presets = Some(presets.clone());
    m.replan();
    idle_long(&mut m);
    m.set_preset(Some("mine".into()));
    idle_long(&mut m);
    m.open_review();
    idle_long(&mut m);
    let edited = format!("# the same settings\n{text}");
    std::fs::write(presets.join("mine.toml"), edited).unwrap();
    press_review(&mut m);
    assert!(m.export.summary.is_some(), "{}", m.status_line);
    assert_eq!(dds_under(&d.path().join("export")), 4);
}

/// Note SQ: with Also folders only the PBR folder's plan is compared, and an unchanged one is not asked about.
#[test]
fn an_unchanged_also_export_is_not_asked_about() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_chosen_decided(d.path());
    m.set_also_location(&d.path().join("mods"));
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    for round in 0..2 {
        m.open_review();
        idle_long(&mut m);
        press_review(&mut m);
        assert!(m.export.summary.is_some(), "{round}: {}", m.status_line);
        assert_ne!(m.status_note.as_deref(), Some(ASKED), "{round}");
    }
    let before = bytes_under(&d.path().join("mods"));
    m.open_review();
    idle_long(&mut m);
    colour(&d.path().join("textures/g/late.png"), 20);
    flat(&d.path().join("textures/g/late_n.png"));
    press_review(&mut m);
    let said: Vec<&String> = m.messages.entries().map(|e| &e.text).collect();
    assert_eq!(m.status_note.as_deref(), Some(ASKED), "{said:#?}");
    assert_eq!(
        bytes_under(&d.path().join("mods")),
        before,
        "no folder is written"
    );
}

/// The bytes of every file under `root`.
fn bytes_under(root: &std::path::Path) -> std::collections::BTreeMap<PathBuf, String> {
    support::tree_hashes(&[root])
}

/// Note SQ: a refused press writes no output: the DDS files, records and JSON of the export before keep their bytes.
#[test]
fn a_refused_press_leaves_the_export_folder_as_it_was() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    export_through(&mut m);
    idle_long(&mut m);
    let out = m.output_root();
    let before = bytes_under(&out);
    assert!(
        before.keys().any(|p| p.ends_with("textures.json")),
        "premise: a JSON: {before:?}"
    );
    m.open_review();
    idle_long(&mut m);
    colour(&m.root.clone().unwrap().join("landscape/late.png"), 20);
    flat(&m.root.clone().unwrap().join("landscape/late_n.png"));
    press_review(&mut m);
    assert_eq!(m.status_note.as_deref(), Some(ASKED));
    assert_eq!(bytes_under(&out), before);
}

/// Note SQ: the project is saved at the press (N4), before the comparison, so a refused press keeps the edits.
#[test]
fn a_refused_press_keeps_the_unsaved_edits() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_chosen_decided(d.path());
    m.set_preset(Some("cs-max".into()));
    idle_long(&mut m);
    assert!(m.is_dirty(), "premise: an unsaved edit");
    m.open_review();
    idle_long(&mut m);
    colour(&d.path().join("textures/g/late.png"), 20);
    flat(&d.path().join("textures/g/late_n.png"));
    press_review(&mut m);
    asked_again(&m, d.path(), "late.dds");
    let saved = std::fs::read_to_string(d.path().join("textures/sdc.toml")).unwrap();
    assert!(saved.contains("cs-max"), "{saved}");
    assert!(!m.save_pending());
}

/// Note HH4: the set decides what is written, so a packed file whose first map is a shared no-set one is compared.
#[test]
fn a_recipe_that_starts_with_a_shared_no_set_map_is_compared() {
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    let d = tempfile::tempdir().unwrap();
    let rough = "a/rock_roughness.png";
    let mut m = support::textures_fixture(d.path(), &["a/rock.png", rough, "c/slab.png"], "");
    m.remove_member("a/rock", rough).expect("removed");
    idle_long(&mut m);
    assert!(m.is_no_set(rough));
    assert_eq!(
        m.drop_choice(rough, "c/slab", DropChoice::Share),
        DropOutcome::Joined
    );
    idle_long(&mut m);
    export_through(&mut m);
    idle_long(&mut m);
    let jobs = m.items.iter().filter_map(|i| i.job.as_ref());
    let mut outputs = jobs.map(|j| j.output.clone());
    let dds = outputs
        .find(|o| o.ends_with("c/slab_rmaos.dds"))
        .expect("premise: the packed job");
    let before = std::fs::read(&dds).expect("premise: the packed file");
    m.open_review();
    idle_long(&mut m);
    image::GrayImage::from_pixel(64, 64, image::Luma([200]))
        .save(m.root.clone().unwrap().join("c/slab_metallic.png"))
        .unwrap();
    press_review(&mut m);
    assert_eq!(m.status_note.as_deref(), Some(ASKED));
    assert_eq!(std::fs::read(&dds).unwrap(), before);
    press_review(&mut m);
    assert_ne!(std::fs::read(&dds).unwrap(), before);
}

/// Note SQ: a `textures` folder made below the project moves every file inside the export folder (HQ8).
#[test]
fn a_layout_that_changed_after_the_plan_is_asked_about() {
    for scoped in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened_chosen_decided(d.path());
        m.open_review();
        if scoped {
            let keys = crate::partial_export::keys(&m, &["g/a"]);
            m.export_sets(keys, "Export set g/a".into());
        }
        idle_long(&mut m);
        std::fs::create_dir_all(d.path().join("textures/other/textures")).unwrap();
        press_review(&mut m);
        asked_again(&m, d.path(), "a.dds");
        press_review(&mut m);
        assert!(m.export.summary.is_some(), "{scoped}: {}", m.status_line);
        let written = dds_under(&d.path().join("export"));
        assert_eq!(written, if scoped { 2 } else { 4 }, "{scoped}");
    }
}

/// Note SQ: a destination that is a source file (PX53) is refused by the run alone, so it is no reason to ask: one
/// press writes the others and lists that file with its reason.
#[test]
fn a_destination_that_is_a_source_is_not_asked_about() {
    let d = tempfile::tempdir().unwrap();
    let textures = d.path().join("textures");
    for set in ["g/a", "h/u"] {
        colour(&textures.join(format!("{set}.png")), 90);
        flat(&textures.join(format!("{set}_n.png")));
    }
    let source = textures.join("other/a.dds");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(&source, b"a source").unwrap();
    let link = d.path().join("export").join("textures").join("g");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    link_folder(&link, &textures.join("other"));
    let mut m = opened_as_the_app(textures, d.path().join("export"));
    m.open_review();
    idle_long(&mut m);
    press_review(&mut m);
    let said: Vec<&String> = m.messages.entries().map(|e| &e.text).collect();
    assert_ne!(m.status_note.as_deref(), Some(ASKED), "{said:#?}");
    let summary = m.export.summary.as_ref().expect("one press exports");
    assert_eq!(summary.failed, 1, "{said:#?}");
    assert!(m.export.rows.iter().any(|r| r.state.is_failed()));
    assert!(d.path().join("export/textures/h/u.dds").is_file());
    assert_eq!(std::fs::read(&source).unwrap(), b"a source");
}

fn mips_of(dds: &std::path::Path) -> u32 {
    let bytes = std::fs::read(dds).unwrap();
    engine::dds::read_dds(&bytes).unwrap().mip_count
}

/// A colour, flat normal, roughness and metallic map: a PBR set.
fn pbr_set(folder: &std::path::Path, set: &str) {
    colour(&folder.join(format!("{set}.png")), 90);
    flat(&folder.join(format!("{set}_n.png")));
    for map in ["roughness", "metallic"] {
        image::GrayImage::from_pixel(64, 64, image::Luma([90]))
            .save(folder.join(format!("{set}_{map}.png")))
            .unwrap();
    }
}

/// Note SQ: a refused source is no difference, and hides none: the other files of its set are still compared.
#[test]
fn a_preset_edit_beside_a_refused_source_is_asked_about() {
    let d = tempfile::tempdir().unwrap();
    let textures = d.path().join("textures");
    colour(&textures.join("g/a.png"), 90);
    flat(&textures.join("g/a_n.png"));
    std::fs::create_dir_all(textures.join("other")).unwrap();
    std::fs::write(textures.join("other/a_n.dds"), b"a source").unwrap();
    let link = d.path().join("export").join("textures").join("g");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    link_folder(&link, &textures.join("other"));
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    let write = |levels: u32| {
        let text = format!(
            "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n\
             [categories.color.mips]\nlevels = {levels}\n"
        );
        std::fs::write(presets.join("mine.toml"), text).unwrap();
    };
    write(3);
    let mut m = opened_as_the_app(textures, d.path().join("export"));
    m.user_presets = Some(presets.clone());
    m.replan();
    idle_long(&mut m);
    m.set_preset(Some("mine".into()));
    idle_long(&mut m);
    let keys = crate::partial_export::keys(&m, &["g/a"]);
    m.open_review();
    m.export_sets(keys, "Export set g/a".into());
    idle_long(&mut m);
    write(2);
    press_review(&mut m);
    let dds = d.path().join("export/textures/g/a.dds");
    assert_eq!(m.status_note.as_deref(), Some(ASKED));
    assert!(!dds.exists());
    press_review(&mut m);
    let summary = m.export.summary.as_ref().expect("the second press exports");
    assert_eq!(summary.failed, 1);
    assert_eq!(mips_of(&dds), 2);
}

/// Note SQ: nor does a refused lender's normal, which the run then can't bake from: one press writes the rest.
#[test]
fn a_borrower_of_a_refused_normal_is_not_asked_about() {
    let d = tempfile::tempdir().unwrap();
    let textures = d.path().join("textures");
    let g = textures.join("g");
    for set in ["a", "u"] {
        pbr_set(&g, set);
    }
    std::fs::remove_file(g.join("u_n.png")).unwrap();
    std::fs::create_dir_all(textures.join("other")).unwrap();
    std::fs::write(textures.join("other/a_n.dds"), b"a source").unwrap();
    let mut m = opened_as_the_app(textures.clone(), d.path().join("export"));
    crate::partial_export::share(&mut m, "g/a_n.png", "g/u");
    let jobs: Vec<_> = m.items.iter().filter_map(|i| i.job.clone()).collect();
    let rmaos = jobs
        .iter()
        .find(|j| j.output.ends_with("u_rmaos.dds"))
        .expect("premise: the borrower's packed file");
    let bake = rmaos.bake.as_ref().expect("premise: it bakes");
    assert!(bake.normal.ends_with("g/a_n.png"), "{:?}", bake.normal);
    let normal = jobs
        .iter()
        .find(|j| j.input.ends_with("g/a_n.png"))
        .expect("premise: the lender's normal");
    // Rebuilt from its components: `mklink` reads a forward slash as a switch.
    let folder: PathBuf = normal.output.parent().unwrap().components().collect();
    std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
    link_folder(&folder, &textures.join("other"));
    m.open_review();
    idle_long(&mut m);
    press_review(&mut m);
    let said: Vec<&String> = m.messages.entries().map(|e| &e.text).collect();
    assert_ne!(m.status_note.as_deref(), Some(ASKED), "{said:#?}");
    let summary = m.export.summary.as_ref().expect("one press exports");
    assert_eq!(summary.failed, 1, "{said:#?}");
    let failed: Vec<_> = m
        .export
        .rows
        .iter()
        .filter(|r| r.state.is_failed())
        .collect();
    assert!(
        format!("{:?}", failed[0].state).contains("would overwrite the source"),
        "{:?}",
        failed[0].state
    );
    assert!(rmaos.output.is_file(), "{said:#?}");
}

/// Note SQ: a layout change is asked about also when no output path moves with it: the export folder's records do.
#[test]
fn a_layout_change_that_moves_no_output_path_is_asked_about() {
    let d = tempfile::tempdir().unwrap();
    // PBR sets alone: every output has an explicit path under `textures\pbr`.
    let textures = d.path().join("textures");
    for set in ["a", "u"] {
        pbr_set(&textures.join("g"), set);
    }
    let mut m = opened_as_the_app(textures, d.path().join("export"));
    export_through(&mut m);
    idle_long(&mut m);
    let outputs = |m: &AppModel| {
        let jobs = m.items.iter().filter_map(|i| i.job.as_ref());
        jobs.map(|j| j.output.clone()).collect::<Vec<_>>()
    };
    let planned = outputs(&m);
    let before = bytes_under(&d.path().join("export"));
    let keys = crate::partial_export::keys(&m, &["g/a"]);
    m.open_review();
    m.export_sets(keys, "Export set g/a".into());
    idle_long(&mut m);
    std::fs::create_dir_all(m.root.clone().unwrap().join("other/textures")).unwrap();
    press_review(&mut m);
    assert_eq!(m.status_note.as_deref(), Some(ASKED));
    assert_eq!(bytes_under(&d.path().join("export")), before);
    assert_eq!(outputs(&m), planned, "premise: no path moved");
    assert_eq!(
        m.export_scope().map(|s| s.label.as_str()),
        Some("Export set g/a")
    );
    press_review(&mut m);
    let said: Vec<&String> = m.messages.entries().map(|e| &e.text).collect();
    assert_ne!(m.status_note.as_deref(), Some(ASKED), "{said:#?}");
    assert!(m.export.summary.is_some(), "{said:#?}");
    // The scope lives on in the keys of the new output root. The records stay under the old one, so the run lists the
    // set's own files as unrecorded, as it does when the layout changed before Review opened.
    let own = ["a.dds", "a_n.dds", "a_rmaos.dds"].map(|n| format!("textures/pbr/g/{n}"));
    let rows = m.export.rows.iter().map(|r| r.job_key.as_str());
    let mut ran: Vec<&str> = rows.filter(|k| k.starts_with("textures/")).collect();
    ran.sort_unstable();
    assert_eq!(ran, own, "{said:#?}");
    let listed = m.export.not_written.iter().map(|r| &r.entry.path);
    let mut listed: Vec<String> = listed
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    listed.sort_unstable();
    assert_eq!(listed.len(), 3, "{listed:?}");
    assert!(
        listed
            .iter()
            .zip(&own)
            .all(|(l, o)| l.ends_with(o.as_str())),
        "{listed:?}"
    );
}

fn link_folder(link: &std::path::Path, target: &std::path::Path) {
    #[cfg(windows)]
    {
        let done = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// Note SQ: a refusal ticks Re-encode every output again, but not over a tick the user moved during the run.
#[test]
fn a_refused_press_keeps_the_users_last_re_encode_choice() {
    for touched in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = shown(d.path());
        m.set_reencode_all(true);
        idle_long(&mut m);
        colour(&d.path().join("textures/g/late.png"), 20);
        flat(&d.path().join("textures/g/late_n.png"));
        m.export_from_review();
        assert!(m.export.running.is_some(), "premise: {}", m.status_line);
        if touched {
            m.set_reencode_all(true);
            m.set_reencode_all(false);
        }
        idle_long(&mut m);
        assert_eq!(m.status_note.as_deref(), Some(ASKED));
        assert_eq!(m.reencode_all, !touched);
    }
}
