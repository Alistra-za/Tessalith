//! Batch P3, E-H05: what the planner's dispatcher and workers ask of the analysis cache for each input, counted across
//! the worker threads (`engine::visits::total`). One test, because the counts are process-wide.
use engine::api::{BatchRequest, CancelToken};
use engine::config::Target;
use engine::events::{Reporter, VecSink};
use engine::session::Session;
use engine::shader::Shader;
use engine::visits::{self, Row};
use image::{ImageBuffer, Rgb};
use std::sync::Arc;

const FILES: usize = 300;

fn request(root: &std::path::Path) -> BatchRequest {
    let mut req = BatchRequest::new(vec![root.join("in")], root.join("out"), Target::Cs);
    req.recursive = true;
    req
}

#[test]
fn a_file_is_looked_up_once_to_admit_it_and_once_more_only_when_that_missed() {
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
    let session = Session::new()
        .unwrap()
        .with_disk_cache(tmp.path().join("cache"), 1 << 30);
    let reporter = Reporter::new(Arc::new(VecSink::default()), "t");
    let n = FILES as u64;

    // Cold: every file misses memory and the empty disk store at admission, and its worker looks again (another worker
    // or session may have stored it since).
    visits::reset();
    let cold = session
        .plan(request(tmp.path()), &reporter, &CancelToken::default())
        .unwrap();
    assert_eq!(cold.jobs.len(), FILES);
    assert_eq!(session.cache().loads(), n);
    assert!(
        cold.peak_admitted_bytes > 0,
        "a cold file is admitted by its size"
    );
    assert_eq!(
        visits::total(Row::CacheProbes),
        2 * n,
        "memory probes, cold"
    );
    assert_eq!(
        visits::total(Row::CacheDiskGets),
        2 * n,
        "disk probes, cold"
    );
    // The one that reads the hints at admission: neither the worker nor the pass after it splits a plain file's name.
    assert_eq!(visits::total(Row::MemberSplits), n, "name splits, cold");

    // Warm: a hit is admitted at 0 and the worker takes the hit the dispatcher found.
    visits::reset();
    let warm = session
        .plan(request(tmp.path()), &reporter, &CancelToken::default())
        .unwrap();
    assert_eq!(session.cache().loads(), n, "a warm plan decodes nothing");
    assert_eq!(warm.peak_admitted_bytes, 0, "a hit is admitted at 0");
    assert_eq!(visits::total(Row::CacheProbes), n, "memory probes, warm");
    assert_eq!(visits::total(Row::CacheDiskGets), 0);
    assert_eq!(visits::total(Row::MemberSplits), n, "name splits, warm");
    assert_eq!(warm.jobs, cold.jobs, "the hit gives the job the load gave");

    // A file whose stamp changed after the plan misses and is loaded again, admitted by its size.
    let changed = dir.join("f007.png");
    ImageBuffer::from_fn(9, 9, |x, _| Rgb([x as u8, 1, 2]))
        .save(&changed)
        .unwrap();
    visits::reset();
    let edited = session
        .plan(request(tmp.path()), &reporter, &CancelToken::default())
        .unwrap();
    assert_eq!(session.cache().loads(), n + 1);
    assert!(edited.peak_admitted_bytes > 0);
    assert_eq!(
        visits::total(Row::CacheDiskGets),
        2,
        "only the changed file reaches the disk store, at dispatch and again in its worker"
    );
    assert_eq!(
        visits::total(Row::CacheProbes),
        n + 1,
        "one more probe for the miss"
    );

    // A normal lent to a set whose shader doesn't rebuild its Z is judged for that set too. That needs the file's split,
    // and so does a type the shader gives: one for both, also for the lender's albedo.
    let lent = tmp.path().join("lent");
    let (lender, borrower) = ("textures/pbr/02/cloak", "textures/pbr/07/cloak");
    for file in [
        format!("{lender}_d"),
        format!("{lender}_n"),
        format!("{borrower}_d"),
    ] {
        let path = lent.join(format!("in/{file}.png"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let px = match file.ends_with("_n") {
            true => [128, 128, 255],
            false => [90, 120, 60],
        };
        ImageBuffer::from_fn(8, 8, |x, _| Rgb([px[0], px[1], px[2] - x as u8]))
            .save(path)
            .unwrap();
    }
    // The second shader types its set's files again, the first does not.
    for (shader, splits) in [(Shader::Pbr, 3 + 2), (Shader::PbrGrass, 3 + 2)] {
        let mut req = request(&lent);
        req.set_shaders.insert(lender.into(), shader.into());
        req.set_shaders
            .insert(borrower.into(), Shader::Default.into());
        req.borrowed_normal.insert(borrower.into(), lender.into());
        visits::reset();
        let plan = (session.plan(req, &reporter, &CancelToken::default())).unwrap();
        assert_eq!(plan.jobs.len(), 3);
        let made = visits::total(Row::MemberSplits);
        assert_eq!(made, splits, "name splits, lender {shader:?}");
    }

    // A cancelled plan asks the cache for nothing and loads nothing.
    let cancel = CancelToken::default();
    cancel.cancel();
    visits::reset();
    let cancelled = session
        .plan(request(tmp.path()), &reporter, &cancel)
        .unwrap();
    assert_eq!(visits::total(Row::CacheProbes), 0);
    assert_eq!(session.cache().loads(), n + 1 + 3);
    assert!(cancelled.jobs.is_empty());
}
