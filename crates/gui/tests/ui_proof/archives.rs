//! Journeys on the Archives page, driven through the `archives` fixture.

use crate::{app_harness, fixtures};
use sdc_gui::model::archives::{ArchivesModel, Browse, Job};
use std::time::{Duration, Instant};

/// One run of the `archives` fixture. It owns the `fixtures::Run`, which a later `pick` needs: `crate::replay` drops it.
/// Archives state is read through `page()`: `expect` and `check` steps read `AppModel` only, and `settle` waits only
/// on `AppModel::wait_idle`, so a journey plays up to an action, calls `until`, then plays on.
pub struct Journey {
    pub dir: tempfile::TempDir,
    pub h: app_harness::H,
    run: fixtures::Run,
    done: usize,
}

impl Journey {
    pub fn start() -> Journey {
        crate::app_data();
        let dir = tempfile::tempdir().unwrap();
        let (h, run) = fixtures::start("archives", dir.path(), false).unwrap();
        Journey {
            dir,
            h,
            run,
            done: 0,
        }
    }

    pub fn play(&mut self, lines: &[&str]) {
        crate::play(&mut self.h, &self.run, lines, self.done);
        self.done += lines.len();
    }

    /// Frames until `done` holds on the page, 20 ms apart; panics naming `what` after 10 s.
    pub fn until(&mut self, what: &str, done: impl Fn(&ArchivesModel) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done(self.page()) {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            self.h.run_steps(1);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn page(&self) -> &ArchivesModel {
        &self.h.state().archives
    }
}

#[test]
fn a1_a_second_folder_packs_under_its_own_name() {
    let mut j = Journey::start();
    j.play(&[
        r#"{"op":"click","at":{"label":"Archives view"}}"#,
        r#"{"op":"click","at":{"label":"Create tab"}}"#,
        r#"{"op":"pick","path":"pack/mixed"}"#,
        r#"{"op":"click","at":{"label":"Choose the folder to pack"}}"#,
    ]);
    j.until("the folder to fill Create", |a| a.create.name == "mixed");
    j.play(&[r#"{"op":"click","at":{"label":"Create archives"}}"#]);
    j.until("the first create to end", |a| {
        matches!(a.job, Job::Created { .. })
    });
    let first = j.dir.path().join("pack").join("mixed packed");
    let archive = first.join("mixed.bsa");
    let record = first.join("_sdc").join("pack-mixed.json");
    let (bytes, rec) = (
        std::fs::read(&archive).unwrap(),
        std::fs::read(&record).unwrap(),
    );
    j.play(&[
        r#"{"op":"click","at":{"label":"Dismiss result"}}"#,
        r#"{"op":"pick","path":"pack/texonly"}"#,
        r#"{"op":"click","at":{"label":"Choose the folder to pack"}}"#,
    ]);
    j.until("the second folder to fill Create", |a| {
        a.create.name == "texonly"
    });
    let c = &j.page().create;
    assert_eq!(c.name, "texonly");
    assert_eq!(
        c.input.as_deref(),
        Some(j.dir.path().join("pack").join("texonly").as_path())
    );
    assert_eq!(
        c.dest.as_deref().and_then(|d| d.file_name()),
        Some(std::ffi::OsStr::new("texonly packed"))
    );
    j.play(&[r#"{"op":"click","at":{"label":"Create archives"}}"#]);
    j.until("the second create to end", |a| {
        matches!(a.job, Job::Created { .. })
    });
    let Job::Created { result, .. } = &j.page().job else {
        unreachable!("until saw it end");
    };
    let report = result.as_ref().expect("the second create succeeds");
    assert_eq!(report.pack.archives[0].file_name, "texonly.bsa");
    assert_eq!(std::fs::read(&archive).unwrap(), bytes);
    assert_eq!(std::fs::read(&record).unwrap(), rec);
}

#[test]
fn a4_a_folder_rule_says_it_matched_nothing() {
    use egui_kittest::kittest::Queryable;
    use sdc_gui::model::archives::SurveyShown;
    let mut j = Journey::start();
    j.play(&[
        r#"{"op":"click","at":{"label":"Archives view"}}"#,
        r#"{"op":"click","at":{"label":"Create tab"}}"#,
        r#"{"op":"pick","path":"pack/mixed"}"#,
        r#"{"op":"click","at":{"label":"Choose the folder to pack"}}"#,
    ]);
    // The first count adds sentences that move Options, and a click presses where it was.
    j.until("the first count", |a| {
        a.create.name == "mixed" && matches!(a.survey_shown(), SurveyShown::Ready(_))
    });
    j.play(&[
        r#"{"op":"click","at":{"label":"Options"}}"#,
        r#"{"op":"click","at":{"label":"Leave-out patterns","role":"MultilineTextInput"}}"#,
        r#"{"op":"type","text":"*.psd\ntextures","at":{"label":"Leave-out patterns","role":"MultilineTextInput"}}"#,
    ]);
    j.until("the survey", |a| {
        matches!(a.survey_shown(), SurveyShown::Ready(_))
    });
    j.h.run();
    j.h.get_by_label("*.psd - 2 files");
    j.h.get_by_label("textures - matched no file; for a folder, write textures\\**");
    assert!(
        j.h.query_by_label_contains("Nothing is counted").is_none(),
        "the old sentence is gone"
    );
}

/// Textures 3, source 2, then meshes, sound, scripts and interface 1 each (interface first by name), `readme.txt` at
/// the root, and a non-ASCII name the archive layout refuses.
#[test]
fn choosing_a_folder_shows_what_it_holds() {
    use egui_kittest::kittest::Queryable;
    use sdc_gui::model::archives::SurveyShown;
    let mut j = Journey::start();
    j.play(&[
        r#"{"op":"click","at":{"label":"Archives view"}}"#,
        r#"{"op":"click","at":{"label":"Create tab"}}"#,
        r#"{"op":"pick","path":"pack/mixed"}"#,
        r#"{"op":"click","at":{"label":"Choose the folder to pack"}}"#,
    ]);
    j.until("the survey", |a| {
        matches!(a.survey_shown(), SurveyShown::Ready(_))
    });
    j.h.run();
    j.h.get_by_label(
        "9 files can be packed, in textures, source, interface and 3 more · 1 file directly in the folder is not packed",
    );
    j.h.get_by_label("1 cannot be packed (listed after the run)");
}

/// `rootfile.txt` (folder `""`) and `\rooted\r.txt` (its parent is `""` by the subtree rule) make the unnamed folder's
/// count 2.
#[test]
fn the_hostile_archive_names_its_unnamed_folder() {
    use egui_kittest::kittest::Queryable;
    let mut j = Journey::start();
    j.play(&[
        r#"{"op":"click","at":{"label":"Archives view"}}"#,
        r#"{"op":"pick","path":"bsa/hostile.bsa"}"#,
        r#"{"op":"click","at":{"label":"Open archive…"}}"#,
    ]);
    j.until(
        "hostile.bsa to open with its sizes",
        |a| matches!(&a.browse, Browse::Open(o) if o.sizes_done),
    );
    j.h.run();
    j.h.get_by_label("(no folder) · 2 files");
}

/// Guard for the Archives redesign: every refused entry has its own reason, in the model first and on a rendered row
/// second.
#[test]
fn the_hostile_archive_lists_every_refusal_with_its_reason() {
    use egui_kittest::kittest::Queryable;
    use vfs::archive::{UnsafeName, Why};
    let mut j = Journey::start();
    j.play(&[
        r#"{"op":"click","at":{"label":"Archives view"}}"#,
        r#"{"op":"pick","path":"bsa/hostile.bsa"}"#,
        r#"{"op":"click","at":{"label":"Open archive…"}}"#,
    ]);
    j.until(
        "hostile.bsa to open with its sizes",
        |a| matches!(&a.browse, Browse::Open(o) if o.sizes_done),
    );
    let n = match &j.page().browse {
        Browse::Open(o) => o.archive.items().len(),
        _ => unreachable!("until saw it open"),
    };
    let click = format!(r#"{{"op":"click","at":{{"label":"Extract all {n} files"}}}}"#);
    j.play(&[&click]);
    j.until("the extract to end", |a| {
        matches!(a.job, Job::Extracted { .. })
    });
    let Job::Extracted { result, .. } = &j.page().job else {
        unreachable!("until saw it end");
    };
    let report = result.as_ref().expect("the extract ran");
    let why = |stored: &str| {
        let hits: Vec<&Why> = report
            .not_written
            .iter()
            .filter(|n| n.stored == stored)
            .map(|n| &n.why)
            .collect();
        (hits.len(), hits.first().map(|w| (*w).clone()))
    };
    assert_eq!(report.not_written.len(), 15);
    assert_eq!(
        why(r"..\..\escape\evil.txt"),
        (1, Some(Why::Unsafe(UnsafeName::Dots)))
    );
    let (n, device) = why(r"textures\dev\CON.dds");
    assert_eq!(n, 1);
    assert!(matches!(device, Some(Why::Unsafe(UnsafeName::Device(_)))));
    assert_eq!(
        why(r"textures\case\file.dds"),
        (1, Some(Why::SamePath(r"textures\Case\File.dds".into())))
    );
    // Both `textures\dup\same.dds` entries are in the archive; only the second is refused.
    let (n, dup) = why(r"textures\dup\same.dds");
    assert_eq!(n, 1);
    assert!(matches!(dup, Some(Why::SamePath(_))));
    let Browse::Open(opened) = &j.page().browse else {
        unreachable!("the archive stays open");
    };
    let same: Vec<usize> = (0..opened.archive.items().len())
        .filter(|&i| opened.archive.stored_name(i) == r"textures\dup\same.dds")
        .collect();
    assert_eq!(same.len(), 2, "both copies are in the archive");
    let refused = report
        .not_written
        .iter()
        .find(|n| n.stored == r"textures\dup\same.dds")
        .unwrap();
    assert_eq!(refused.item, same[1], "the second copy is the refused one");
    let out = j.dir.path().join("bsa").join("hostile extracted");
    assert!(out.join("textures").join("ok.dds").is_file());
    // `textures\..\..\up\evil2.txt` would land here, one level above `out`.
    assert!(!out.parent().unwrap().join("up").exists());
    // The rows are in the result's details, closed until the band's toggle opens them. The window is short, so the
    // details (at most 40 % of the page) cannot hold all 15 rows.
    j.h.set_size(eframe::egui::vec2(1100.0, 460.0));
    j.h.run();
    j.play(&[r#"{"op":"click","at":{"label":"Show 15 files"}}"#]);
    j.h.run();
    j.h.get_by_label_contains(
        r"..\..\escape\evil.txt: the name in the archive is not safe to write (a . or .. part)",
    );
    // The list draws only the rows in view: a later refusal shows once the list scrolls to it.
    let Job::Extracted { result, .. } = &j.page().job else {
        unreachable!("the result stays");
    };
    let texts: Vec<String> = result
        .as_ref()
        .unwrap()
        .not_written
        .iter()
        .map(sdc_gui::model::archives::not_written_text)
        .collect();
    let last = texts.last().unwrap().clone();
    // A text widget carries its words as the value.
    let text = |n: &egui_kittest::Node<'_>| {
        let a = egui_kittest::kittest::NodeT::accesskit_node(n);
        a.label().or_else(|| a.value())
    };
    let drawn = |h: &app_harness::H| -> Vec<String> {
        h.query_all_by_label_contains(": ")
            .filter_map(|n| text(&n))
            .collect()
    };
    assert!(
        !drawn(&j.h).contains(&last),
        "premise: the last refusal is out of view before any scroll: {last}"
    );
    for _ in 0..60 {
        if drawn(&j.h).contains(&last) {
            break;
        }
        let anchor =
            j.h.query_all_by_label_contains(": ")
                .find(|n| text(n).is_some_and(|l| texts.contains(&l)))
                .expect("a refusal row is drawn");
        anchor.scroll_down();
        j.h.run_steps(2);
    }
    assert!(
        drawn(&j.h).contains(&last),
        "the last refusal never showed: {last}"
    );
}

#[test]
fn the_archives_fixture_fills_create_and_opens_clean() {
    let mut j = Journey::start();
    j.play(&[
        r#"{"op":"click","at":{"label":"Archives view"}}"#,
        r#"{"op":"click","at":{"label":"Create tab"}}"#,
        r#"{"op":"pick","path":"pack/mixed"}"#,
        r#"{"op":"click","at":{"label":"Choose the folder to pack"}}"#,
    ]);
    j.until("the folder to fill Create", |a| a.create.name == "mixed");
    j.play(&[
        r#"{"op":"click","at":{"label":"Browse and extract tab"}}"#,
        r#"{"op":"pick","path":"bsa/clean.bsa"}"#,
        r#"{"op":"click","at":{"label":"Open archive…"}}"#,
    ]);
    j.until(
        "clean.bsa to open with its sizes",
        |a| matches!(&a.browse, Browse::Open(o) if o.sizes_done),
    );
    let Browse::Open(o) = &j.page().browse else {
        unreachable!("until saw it open");
    };
    assert_eq!(o.archive.items().len(), 7);
    assert!(j.dir.path().join("bsa").join("clean.bsa").is_file());
}

/// Every file below `dir`, relative to it, with `/` between the parts.
fn files_below(dir: &std::path::Path) -> std::collections::BTreeSet<String> {
    fn walk(
        dir: &std::path::Path,
        base: &std::path::Path,
        out: &mut std::collections::BTreeSet<String>,
    ) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, base, out);
            } else {
                let rel = p.strip_prefix(base).unwrap();
                let parts: Vec<_> = rel
                    .iter()
                    .map(|s| s.to_string_lossy().into_owned())
                    .collect();
                out.insert(parts.join("/"));
            }
        }
    }
    let mut out = std::collections::BTreeSet::new();
    walk(dir, dir, &mut out);
    out
}

fn open_clean(j: &mut Journey) {
    j.play(&[
        r#"{"op":"click","at":{"label":"Archives view"}}"#,
        r#"{"op":"pick","path":"bsa/clean.bsa"}"#,
        r#"{"op":"click","at":{"label":"Open archive…"}}"#,
    ]);
    j.until(
        "clean.bsa to open with its sizes",
        |a| matches!(&a.browse, Browse::Open(o) if o.sizes_done),
    );
}

#[test]
fn a2_extract_takes_what_the_filter_shows() {
    let mut j = Journey::start();
    open_clean(&mut j);
    j.play(&[
        r#"{"op":"type","text":".dds","at":{"label":"Filter files"}}"#,
        r#"{"op":"click","at":{"label":"Extract 3 shown"}}"#,
    ]);
    j.until("the extract to end", |a| {
        matches!(a.job, Job::Extracted { .. })
    });
    let out = j.dir.path().join("bsa").join("clean extracted");
    let want: std::collections::BTreeSet<String> = [
        "textures/arch/wall.dds",
        "textures/arch/wall_n.dds",
        "textures/plants/fern.dds",
    ]
    .map(String::from)
    .into();
    assert_eq!(files_below(&out), want);
}

#[test]
fn a2_a_filter_that_shows_nothing_extracts_nothing() {
    use egui_kittest::kittest::Queryable;
    let mut j = Journey::start();
    open_clean(&mut j);
    j.play(&[r#"{"op":"type","text":"zzzz","at":{"label":"Filter files"}}"#]);
    j.h.run();
    let button =
        j.h.get_by_role_and_label(eframe::egui::accesskit::Role::Button, "Extract");
    let node = egui_kittest::kittest::NodeT::accesskit_node(&button);
    assert!(node.is_disabled(), "Extract is on");
    j.h.get_by_label("The filter shows no files");
    j.h.get_by_role_and_label(eframe::egui::accesskit::Role::Button, "Extract")
        .click();
    j.h.run_steps(3);
    assert!(matches!(j.page().job, Job::Idle), "a job started");
    assert!(
        !j.dir.path().join("bsa").join("clean extracted").exists(),
        "a folder was created"
    );
}

/// Review A3 (`browse3.jsonl` steps 5-9): a row click gives the table the keyboard, Ctrl+A takes every shown row, and
/// Extract then says so.
#[test]
fn a3_select_all_with_the_keyboard() {
    use egui_kittest::kittest::Queryable;
    let mut j = Journey::start();
    open_clean(&mut j);
    j.play(&[
        r#"{"op":"click","at":{"label":"scripts\\a.pex"}}"#,
        r#"{"op":"key","key":"Ctrl+A"}"#,
    ]);
    j.h.run();
    j.h.get_by_role_and_label(eframe::egui::accesskit::Role::Button, "Extract 7 files");
    j.h.get_by_label("7 files");
    // The whole pill: the count and the size on one label.
    let Browse::Open(o) = &j.page().browse else {
        panic!("no archive open");
    };
    let size = sdc_gui::model::out_size::human(o.selected_bytes());
    j.h.get_by_label(&format!("7 selected · {size}"));
    assert!(
        matches!(&j.page().browse, Browse::Open(o) if o.selected.len() == 7),
        "the page's selection"
    );
}
