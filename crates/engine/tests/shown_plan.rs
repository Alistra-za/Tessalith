//! Note SQ: comparing the export's plan with the shown one plans no second time and hashes each job once. One test,
//! because the counts are process-wide.
#![cfg(feature = "test-hooks")]
use engine::api::{BatchRequest, CancelToken, EngineError};
use engine::config::Target;
use engine::events::{new_batch_id, NullSink, Reporter};
use engine::overrides::parse_set;
use engine::print::PlanPrint;
use engine::session::Session;
use engine::visits::{self, Row};
use std::sync::Arc;

#[test]
fn a_compared_export_plans_once_and_writes_nothing_when_it_differs() {
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("in");
    std::fs::create_dir_all(&input).unwrap();
    let png = |name: &str| {
        image::RgbImage::from_fn(16, 16, |x, y| {
            image::Rgb([(x * 16) as u8, (y * 16) as u8, 90])
        })
        .save(input.join(name))
        .unwrap();
    };
    for n in ["a.png", "b.png", "c.png"] {
        png(n);
    }
    // A DDS input has no job: its removal changes nothing that is written.
    let extra = input.join("notes.dds");
    std::fs::write(&extra, b"not read").unwrap();
    let session = Session::new().unwrap();
    let rep = Reporter::new(Arc::new(NullSink), new_batch_id());
    let cancel = CancelToken::default();
    let request = |out: &str| {
        let mut r = BatchRequest::new(vec![input.clone()], d.path().join(out), Target::Cs);
        r.overrides = vec![parse_set("file:**/*.png.subtype=diffuse").unwrap()];
        r
    };
    let plan = session.plan(request("shown"), &rep, &cancel).unwrap();
    let print = Arc::new(PlanPrint::of(&plan));

    std::fs::remove_file(&extra).unwrap();
    visits::reset();
    let mut r = request("out");
    r.shown = Some(print.clone());
    let (summary, ..) = session.export_listed(r, &rep, &cancel).unwrap();
    assert_eq!(summary.converted, 3);
    assert_eq!(visits::total(Row::Discoveries), 1, "one plan");
    assert_eq!(visits::total(Row::PrintedJobs), 3, "one hash a job");

    png("d.png");
    let mut r = request("refused");
    r.shown = Some(print);
    let stopped = session.export_listed(r, &rep, &cancel).unwrap_err();
    let EngineError::PlanChanged(changed) = stopped.error else {
        panic!("{}", stopped.error);
    };
    assert_eq!(changed, ["d.dds"]);
    assert!(!d.path().join("refused").exists(), "nothing is written");
}
