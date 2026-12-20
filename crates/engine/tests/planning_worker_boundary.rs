//! Batch P3, E-H05 review I1: what a file's worker does with the cache entry that appears between the dispatcher's
//! read (a miss, so the file was admitted by its size) and the worker's start. One test: the hook is process-wide.
use engine::api::{BatchRequest, CancelToken};
use engine::config::Target;
use engine::events::{Reporter, VecSink};
use engine::session::Session;
use engine::worker_boundary::{self, Boundary};
use image::{ImageBuffer, Rgb};
use std::sync::Arc;

const FILES: usize = 40;

fn request(root: &std::path::Path) -> BatchRequest {
    let mut req = BatchRequest::new(vec![root.join("in")], root.join("out"), Target::Cs);
    req.recursive = true;
    req.jobs = 2;
    req
}

#[test]
fn a_late_cache_hit_is_used_by_the_worker_and_cancellation_after_admission_holds() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("in/dir");
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..FILES {
        ImageBuffer::from_fn(4 + (i % 5) as u32, 4, |x, y| {
            Rgb([(x * 9 + i as u32) as u8, (y * 7) as u8, 40])
        })
        .save(dir.join(format!("f{i:03}.png")))
        .unwrap();
    }
    let reporter = Reporter::new(Arc::new(VecSink::default()), "t");
    // Another session's analyses of the same files.
    let donor = Session::new().unwrap();
    let first = donor
        .plan(request(tmp.path()), &reporter, &CancelToken::default())
        .unwrap();
    let late: Vec<_> = first
        .jobs
        .iter()
        .map(|j| {
            (
                j.input.clone(),
                donor.cache().analysis(j).unwrap(),
                donor.cache().source_info(j).unwrap(),
            )
        })
        .collect();
    assert_eq!(late.len(), FILES);

    // The files miss at dispatch and are admitted by size; the disk store gains each one before its worker starts.
    worker_boundary::set(Some(Boundary {
        late_disk_hits: late.clone(),
        cancel_on: None,
    }));
    let session = Session::new()
        .unwrap()
        .with_disk_cache(tmp.path().join("cache"), 1 << 30);
    let plan = session
        .plan(request(tmp.path()), &reporter, &CancelToken::default())
        .unwrap();
    assert!(plan.failed.is_empty() && plan.cancelled.is_empty());
    assert_eq!(plan.jobs.len(), FILES);
    assert!(
        plan.peak_admitted_bytes > 0,
        "the files were admitted by size"
    );
    assert_eq!(session.cache().loads(), 0, "the late hit avoids the decode");
    assert_eq!(plan.jobs, first.jobs);
    assert_eq!(worker_boundary::admitted_after_last_plan(), (0, 0));

    // Cancelled once f010 is admitted: its worker never starts, and nothing after it is dispatched.
    worker_boundary::set(Some(Boundary {
        late_disk_hits: late,
        cancel_on: Some("f010.png".into()),
    }));
    let session = Session::new()
        .unwrap()
        .with_disk_cache(tmp.path().join("cache2"), 1 << 30);
    let plan = session
        .plan(request(tmp.path()), &reporter, &CancelToken::default())
        .unwrap();
    worker_boundary::set(None);
    assert!(
        plan.cancelled.iter().any(|p| p.ends_with("f010.png")),
        "{:?}",
        plan.cancelled
    );
    assert!(plan.cancelled.iter().any(|p| p.ends_with("f039.png")));
    assert!(plan.jobs.len() < FILES);
    assert_eq!(session.cache().loads(), 0);
    assert_eq!(worker_boundary::admitted_after_last_plan(), (0, 0));
}
