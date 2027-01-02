//! The admission hook is process-wide. Exercise both paths through Session::plan.
use engine::api::{BatchRequest, CancelToken, PlanProgress};
use engine::config::Target;
use engine::events::{NullSink, Reporter};
use engine::session::Session;
use image::{ImageBuffer, Luma};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};

#[path = "common/closer.rs"]
mod closer;

static DEFERRED: AtomicUsize = AtomicUsize::new(0);
static READS: Mutex<usize> = Mutex::new(0);
static PAIR: Condvar = Condvar::new();
static STOP: std::sync::OnceLock<(PlanProgress, CancelToken)> = std::sync::OnceLock::new();
static DONE_AT_RETRY: AtomicUsize = AtomicUsize::new(usize::MAX);

fn read(bytes: u64) {
    if bytes == 0 {
        DEFERRED.fetch_add(1, Relaxed);
        return;
    }
    if let Some((progress, cancel)) = STOP.get() {
        DONE_AT_RETRY.store(progress.done.load(Relaxed), Relaxed);
        cancel.cancel();
        return;
    }
    let mut reads = READS.lock().unwrap();
    *reads += 1;
    if *reads == 1 {
        // The first worker must meet a second one. Bound the wait so a
        // serial dispatcher fails the test instead of hanging the suite.
        let (reads, _) = PAIR
            .wait_timeout_while(reads, std::time::Duration::from_secs(5), |n| *n == 1)
            .unwrap();
        let paired = *reads > 1;
        drop(reads);
        assert!(paired, "no concurrent retry");
    } else {
        PAIR.notify_one();
    }
}

#[test]
fn eight_deferred_reads_run_two_at_a_time_for_pass_one_and_fills() {
    let rep = Reporter::new(Arc::new(NullSink), "retry");
    let cancel = CancelToken::default();
    let mut cases = vec![];
    for fill in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("in");
        std::fs::create_dir(&dir).unwrap();
        for i in 0..8 {
            closer::trial_image(false)
                .save(dir.join(format!("rock{i}.png")))
                .unwrap();
            if fill {
                ImageBuffer::from_pixel(64, 64, Luma([255u8]))
                    .save(dir.join(format!("rock{i}_opacity.png")))
                    .unwrap();
            }
        }
        let session = Session::new().unwrap();
        let mut req = BatchRequest::new(vec![dir.clone()], tmp.path().join("out"), Target::Cs);
        req.jobs = 4;
        req.preset = Some("cs-quality".into());
        let warm = session.plan(req.clone(), &rep, &cancel).unwrap();
        assert_eq!(warm.jobs.len(), 8);
        assert!(warm.jobs.iter().all(|j| j.fill.is_some() == fill));
        if fill {
            // Only the helper changes. The base file is still cached.
            for i in 0..8 {
                ImageBuffer::from_fn(64, 64, |x, y| Luma([(x + y) as u8]))
                    .save(dir.join(format!("rock{i}_opacity.png")))
                    .unwrap();
            }
        } else {
            req.preset = Some("cs-max".into());
        }
        cases.push((tmp, session, req, warm, fill));
    }
    engine::worker_boundary::DEFER_READS.set(read).unwrap();
    // The pass-one case installs a cancellation hook for its final plan.
    for (_tmp, session, mut req, warm, fill) in cases.into_iter().rev() {
        *READS.lock().unwrap() = 0;
        let progress = PlanProgress::default();
        req.plan_progress = Some(progress.clone());
        let one = 64 * 64 * 16 * 134 / 100 * 3;
        let limit = 2 * one * if fill { 2 } else { 1 };
        req.mem_budget = limit;
        let p = session.plan(req.clone(), &rep, &cancel).unwrap();
        assert_eq!(DEFERRED.swap(0, Relaxed), 8);
        assert_eq!(*READS.lock().unwrap(), 8);
        assert_eq!(progress.done.load(Relaxed), progress.total.load(Relaxed));
        assert!(p.failed.is_empty(), "{:?}", p.failed);
        assert_eq!(p.peak_admitted_bytes, limit);
        assert!(p
            .jobs
            .iter()
            .map(|j| &j.input)
            .eq(warm.jobs.iter().map(|j| &j.input)));
        if fill {
            // An empty pack cache lets the dispatcher admit every fill up front.
            *READS.lock().unwrap() = 0;
            req.plan_progress = None;
            let cold = Session::new().unwrap().plan(req, &rep, &cancel).unwrap();
            assert_eq!(cold.jobs, p.jobs);
            assert_eq!(DEFERRED.load(Relaxed), 0);
            assert_eq!(*READS.lock().unwrap(), 8);
            assert_eq!(cold.peak_admitted_bytes, limit);
        } else {
            // Change storage so all eight need pixels again. With one worker,
            // only the retry that triggers cancellation can finish.
            let progress = PlanProgress::default();
            req.plan_progress = Some(progress.clone());
            req.jobs = 1;
            req.overrides
                .push(engine::overrides::parse_set("subtype=pbr_albedo").unwrap());
            STOP.set((progress.clone(), cancel.clone())).unwrap();
            let p = session.plan(req, &rep, &cancel).unwrap();
            assert_eq!(DEFERRED.load(Relaxed), 8);
            assert_eq!(p.cancelled.len(), 7);
            assert_eq!(DONE_AT_RETRY.load(Relaxed), 0);
            assert_eq!(progress.done.load(Relaxed), 1);
            assert_eq!(progress.total.load(Relaxed), 8);
        }
    }
}
