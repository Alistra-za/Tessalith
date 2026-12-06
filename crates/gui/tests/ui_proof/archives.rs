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
    j.play(&[r#"{"op":"click","at":{"label":"Create"}}"#]);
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
        r#"{"op":"click","at":{"label":"Close"}}"#,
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
    j.play(&[r#"{"op":"click","at":{"label":"Create"}}"#]);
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
    j.until("the folder to fill Create", |a| a.create.name == "mixed");
    j.play(&[
        r#"{"op":"click","at":{"label":"Exclude rules","role":"MultilineTextInput"}}"#,
        r#"{"op":"type","text":"*.psd\ntextures","at":{"label":"Exclude rules","role":"MultilineTextInput"}}"#,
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
