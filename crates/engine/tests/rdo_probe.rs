#![cfg(feature = "test-hooks")]

use engine::api::{BatchRequest, CancelToken, Engine, Plan};
use engine::config::Target;
use engine::dds::read_dds;
use engine::events::{NullSink, Reporter};
use engine::rdo::{probe, Decision};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

static PROBE_LOCK: Mutex<()> = Mutex::new(());

struct Record {
    index: usize,
    place: bcrdo::Place,
    candidate: Vec<u8>,
    original_frame: usize,
    rdo_frame: usize,
    decision: Decision,
}

struct ResetProbe;

impl Drop for ResetProbe {
    fn drop(&mut self) {
        probe::set(None);
        probe::set_price_hook(None);
    }
}

fn capture<T>(run: impl FnOnce() -> T) -> (T, Vec<Record>) {
    let records = Arc::new(Mutex::new(Vec::new()));
    let incoming = records.clone();
    probe::set(Some(Arc::new(move |record| {
        incoming.lock().unwrap().push(Record {
            index: record.index,
            place: record.place,
            candidate: record.candidate.to_vec(),
            original_frame: record.original_frame,
            rdo_frame: record.rdo_frame,
            decision: record.decision,
        });
    })));
    let reset = ResetProbe;
    let result = run();
    drop(reset);
    let records = Arc::try_unwrap(records).ok().unwrap().into_inner().unwrap();
    (result, records)
}

fn export(
    engine: &Engine,
    plan: Plan,
    report: &Reporter,
    cancel: &CancelToken,
) -> (PathBuf, Vec<Record>) {
    assert_eq!(plan.jobs.len(), 1);
    let output = plan.jobs[0].output.clone();
    let (result, records) = capture(|| engine.run(plan, report, cancel).unwrap());
    assert_eq!(result.converted, 1, "{result:?}");
    (output, records)
}

fn banded_image() -> image::RgbaImage {
    image::RgbaImage::from_fn(256, 256, |x, y| {
        let t = (x % 4) * 4 + y % 4;
        let band = ((x / 4) ^ (y / 4)) % 9;
        image::Rgba([
            (24 + t * 9 + band) as u8,
            (54 + t * 6) as u8,
            (150 - t * 4 + band) as u8,
            255,
        ])
    })
}

#[test]
fn probe_sees_every_rdo_level() {
    let _guard = PROBE_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("sample.png");
    banded_image().save(&source).unwrap();
    let session = engine::session::Session::new().unwrap();
    let report = Reporter::new(Arc::new(NullSink), "probe-smoke");
    let cancel = CancelToken::default();
    let mut req = BatchRequest::new(vec![source], dir.path().join("export"), Target::Cs);
    for value in [
        "subtype=diffuse",
        "format=bc7",
        "alpha.policy=remove",
        "encoder.rdo=balanced",
    ] {
        req.overrides
            .push(engine::overrides::parse_set(value).unwrap());
    }
    let plan = session.plan(req, &report, &cancel).unwrap();
    assert_eq!(plan.jobs.len(), 1);
    let baseline = session
        .preview_without_rdo(&plan.jobs[0], 256, &cancel)
        .unwrap();
    assert!(baseline.rdo_skipped);
    let (file, records) = export(session.engine(), plan, &report, &cancel);
    let bytes = fs::read(file).unwrap();
    let dds = read_dds(&bytes).unwrap();
    assert_eq!(records.len(), dds.levels.len());
    let mut frame = Vec::new();
    for (index, ((record, (_, _, range)), original)) in records
        .iter()
        .zip(dds.levels)
        .zip(baseline.levels)
        .enumerate()
    {
        assert_eq!(record.index, index);
        let shipped = &dds.data[range];
        if record.candidate == original {
            assert_eq!(record.decision, Decision::Unchanged);
            assert_eq!((record.original_frame, record.rdo_frame), (0, 0));
            assert_eq!(shipped, original);
        } else {
            let before = lz4f::compress_entry(&original, &mut frame).unwrap();
            let after = lz4f::compress_entry(&record.candidate, &mut frame).unwrap();
            assert_eq!((record.original_frame, record.rdo_frame), (before, after));
            if after < before {
                assert_eq!(record.decision, Decision::Rdo);
                assert_eq!(shipped, record.candidate);
            } else {
                assert_eq!(record.decision, Decision::Original);
                assert_eq!(shipped, original);
            }
        }
    }
}

#[test]
fn cancel_during_final_mip_pricing_aborts_preview_and_export() {
    let _guard = PROBE_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("sample.png");
    banded_image().save(&source).unwrap();
    let session = engine::session::Session::new().unwrap();
    let report = Reporter::new(Arc::new(NullSink), "cancel-price");
    let mut req = BatchRequest::new(vec![source], dir.path().join("export"), Target::Cs);
    for value in [
        "subtype=diffuse",
        "format=bc7",
        "alpha.policy=remove",
        "encoder.rdo=balanced",
        "mips.levels=1",
    ] {
        req.overrides
            .push(engine::overrides::parse_set(value).unwrap());
    }
    for price in [1, 2] {
        let cancel = CancelToken::default();
        let plan = session.plan(req.clone(), &report, &cancel).unwrap();
        assert_eq!(plan.jobs.len(), 1);
        assert_eq!(
            session
                .preview_without_rdo(&plan.jobs[0], 256, &cancel)
                .unwrap()
                .levels
                .len(),
            1
        );
        let output = plan.jobs[0].output.clone();
        let prices = Arc::new(AtomicUsize::new(0));
        let install = |cancel: CancelToken| {
            let prices = prices.clone();
            probe::set_price_hook(Some(Arc::new(move || {
                if prices.fetch_add(1, Ordering::Relaxed) + 1 == price {
                    cancel.cancel();
                }
            })));
            ResetProbe
        };

        let reset = install(cancel.clone());
        let preview = session.preview(&plan.jobs[0], 256, &cancel);
        drop(reset);
        assert!(
            cancel.is_cancelled(),
            "preview fixture must reach price {price}"
        );
        assert_eq!(
            preview.err().map(|error| format!("{error:?}")).as_deref(),
            Some("Cancelled"),
            "preview at price {price}"
        );
        assert_eq!(prices.swap(0, Ordering::Relaxed), price);

        let cancel = CancelToken::default();
        let reset = install(cancel.clone());
        let summary = session.engine().run(plan, &report, &cancel).unwrap();
        drop(reset);
        assert_eq!(prices.load(Ordering::Relaxed), price);
        assert_eq!(
            (summary.converted, summary.failed, summary.cancelled.len()),
            (0, 0, 1)
        );
        assert!(!output.exists());
    }
}

#[test]
fn probe_records_export_placement_for_preview() {
    let _guard = PROBE_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("sample.png");
    image::RgbaImage::from_fn(256, 256, |x, y| {
        image::Rgba([(x ^ y) as u8, (x * 3 + y) as u8, (y * 5 + x) as u8, 255])
    })
    .save(&source)
    .unwrap();
    let session = engine::session::Session::new().unwrap();
    let report = Reporter::new(Arc::new(NullSink), "probe-preview");
    let cancel = CancelToken::default();
    for (format, form, header) in [("bc1", "legacy", 128), ("bc7", "dx10", 148)] {
        let mut req = BatchRequest::new(vec![source.clone()], dir.path().join(format), Target::Cs);
        for value in [
            "subtype=diffuse",
            "alpha.policy=remove",
            "color.tag=unorm",
            "encoder.rdo=balanced",
            &format!("format={format}"),
            &format!("header={form}"),
        ] {
            req.overrides
                .push(engine::overrides::parse_set(value).unwrap());
        }
        let plan = session.plan(req, &report, &cancel).unwrap();
        let (preview, observed) = capture(|| session.preview(&plan.jobs[0], 64, &cancel).unwrap());
        let (file, export) = export(session.engine(), plan, &report, &cancel);
        let bytes = fs::read(file).unwrap();
        let parsed = read_dds(&bytes).unwrap();
        assert_eq!(bytes.len() - parsed.data.len(), header);
        assert_eq!(preview.source.first_level, 2);
        assert_eq!(observed.len(), export.len() - 2);
        for ((record, shipped), (_, _, range)) in
            observed.iter().zip(&export[2..]).zip(&parsed.levels[2..])
        {
            assert_eq!(record.index, shipped.index);
            assert_eq!(record.place.offset, header + range.start);
            assert_eq!(record.place.offset, shipped.place.offset);
            assert_eq!(record.place.independent, shipped.place.independent);
            assert_eq!(record.candidate, shipped.candidate);
        }
    }
}

#[test]
#[ignore = "needs SDC_RDO_PROBE_LIST and SDC_RDO_PROBE_OUT (Task 10 step 4)"]
fn rdo_probe_writes_the_pre_guard_candidates() {
    let (Some(list), Some(out)) = (
        std::env::var_os("SDC_RDO_PROBE_LIST"),
        std::env::var_os("SDC_RDO_PROBE_OUT"),
    ) else {
        eprintln!("skipped: set SDC_RDO_PROBE_LIST and SDC_RDO_PROBE_OUT for Task 10 step 4");
        return;
    };
    let _guard = PROBE_LOCK.lock().unwrap();
    let list = Path::new(&list);
    let out = Path::new(&out);
    fs::create_dir_all(out).unwrap();
    let mut csv = std::io::BufWriter::new(fs::File::create(out.join("levels.csv")).unwrap());
    writeln!(
        csv,
        "# commit {} input {}",
        engine::manifest::engine_commit(),
        list.display()
    )
    .unwrap();
    writeln!(
        csv,
        "case,mip,candidate,sha256,original_frame,rdo_frame,decision"
    )
    .unwrap();
    let mut cases = std::io::BufWriter::new(fs::File::create(out.join("cases.tsv")).unwrap());
    writeln!(cases, "case\tsource\tconfig\toutput").unwrap();

    // One source and one materialised configuration per tab-delimited row. Relative paths
    // are relative to the list. The config carries the variant's overrides and allow codes.
    let input = fs::read_to_string(list).unwrap();
    let mut rows = input.lines();
    assert_eq!(rows.next(), Some("source\tconfig"));
    let parent = list.parent().unwrap_or_else(|| Path::new("."));
    let engine = Engine::new().unwrap();
    let report = Reporter::new(Arc::new(NullSink), "rdo-probe");
    let cancel = CancelToken::default();
    for (case, row) in rows.enumerate() {
        let (source, config) = row.split_once('\t').expect("expected source<TAB>config");
        let source = parent.join(source);
        let config = parent.join(config);
        let case = format!("{case:04}");
        let case_dir = out.join(&case);
        let mut req = BatchRequest::new(vec![source.clone()], case_dir.clone(), Target::Cs);
        req.target = None;
        req.project_config = Some(config.clone());
        req.on_existing = engine::api::OnExisting::Overwrite;
        let plan = engine.plan(req, &report, &cancel).unwrap();
        let (file, records) = export(&engine, plan, &report, &cancel);
        writeln!(
            cases,
            "{case}\t{}\t{}\t{}",
            source.display(),
            config.display(),
            file.display()
        )
        .unwrap();
        for rec in records {
            let candidate = format!("{case}/mip-{}.bin", rec.index);
            fs::write(out.join(&candidate), &rec.candidate).unwrap();
            let sha = hex::encode(Sha256::digest(&rec.candidate));
            let decision = match rec.decision {
                Decision::Rdo => "rdo",
                Decision::Original => "original",
                Decision::Unchanged => "unchanged",
            };
            writeln!(
                csv,
                "{case},{},{candidate},{sha},{},{},{decision}",
                rec.index, rec.original_frame, rec.rdo_frame
            )
            .unwrap();
        }
        csv.flush().unwrap();
        cases.flush().unwrap();
    }
}
