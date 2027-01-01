//! `mip_bench <in dir> <scratch dir> <replace|add|resize> <fast|default|max> <files at once> <repeats> [substrings]`
//! Filter by comma-separated file name substrings. BC5 uses normals, BC4 linear data,
//! BC1 and BC7 opaque colour, all other formats blended colour.
//! Each repeat publishes into a fresh temporary directory below scratch.
//! Stage totals include worker time and may overlap. Peak working set is process-wide.
use engine::dds::{read_dds_header, DdsPixelFormat as P};
use engine::{
    mip_edit::{self, Alpha, Content, Options},
    profile::{span, CallKind, Recorder, Stage},
};

use std::{
    collections::BTreeMap,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    assert!(
        (7..=8).contains(&a.len()),
        "expected input, scratch, operation, effort, concurrency, repeats and optional filter"
    );
    let (dir, out, op) = (Path::new(&a[1]), Path::new(&a[2]), a[3].as_str());
    assert!(matches!(op, "replace" | "add" | "resize"));
    let effort = mip_edit::parse_effort(&a[4]).unwrap();
    let at: usize = a[5].parse().unwrap();
    let reps: usize = a[6].parse().unwrap();
    assert!(at > 0 && reps > 0);
    let want = a.get(7).map_or("", String::as_str);
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dds"))
            && path.metadata().unwrap().is_file()
            && want
                .split(',')
                .any(|w| path.file_name().unwrap().to_string_lossy().contains(w))
        {
            files.push(path);
        }
    }
    assert!(!files.is_empty(), "no matching DDS files");
    std::fs::create_dir_all(out).unwrap();
    files.sort();
    let threads = rayon::current_num_threads();
    for rep in 0..reps {
        let run = tempfile::tempdir_in(out).unwrap();
        let rec = Recorder::new();
        let call = rec.begin_call(CallKind::Run, threads);
        let failures = AtomicUsize::new(0);
        let process = |p: &Path| -> Result<(), Box<dyn std::error::Error>> {
            let name = p.file_name().unwrap();
            let _job = rec.enter_job(call, &name.to_string_lossy());
            let _f = span(Stage::File);
            let bytes = {
                let _s = span(Stage::BakeLoad);
                std::fs::read(p)?
            };
            let dds = read_dds_header(&bytes, bytes.len() as u64)?;
            let content = match dds.format {
                P::Bc5 => Content::Normal,
                P::Bc4 => Content::Linear,
                P::Bc1 { .. } | P::Bc7 { .. } => Content::Colour(Alpha::Opaque),
                _ => Content::Colour(Alpha::Blend),
            };
            let data = match op {
                "resize" => {
                    let _s = span(Stage::DdsAssemble);
                    mip_edit::resize(&bytes, dds.width.max(dds.height) / 2)
                }
                "add" => mip_edit::add(&bytes, content, Options::new(effort)),
                _ => mip_edit::replace(&bytes, content, Options::new(effort)),
            }?;
            let _s = span(Stage::Write);
            if matches!(
                engine::publish::publish_new(&run.path().join(name), &data)?,
                engine::publish::NewFile::Exists
            ) {
                return Err("output exists".into());
            }
            Ok(())
        };
        let one = |p: &std::path::PathBuf| {
            if let Err(e) = process(p) {
                eprintln!("{}: {e}", p.display());
                failures.fetch_add(1, Ordering::Relaxed);
            }
        };
        let t = Instant::now();
        if at <= 1 {
            files.iter().for_each(one)
        } else {
            // A queue of its own threads, so a file waiting for its rows cannot pick up another file.
            let next = AtomicUsize::new(0);
            std::thread::scope(|s| {
                for _ in 0..at.min(files.len()) {
                    s.spawn(|| loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(p) = files.get(i) else { break };
                        one(p);
                    });
                }
            });
        }
        let wall = t.elapsed().as_secs_f64();
        rec.end_call(call, 0, 0);
        let r = rec.report("mip_bench", vec![]);
        let cpu = (r.calls[0].cpu_end_ns - r.calls[0].cpu_start_ns) as f64 / 1e9;
        let failed = failures.into_inner();
        println!("RUN op={op} effort={effort:?} at={at} rep={rep} files={} failed={failed} wall={wall:.3} cpu={cpu:.2} busy={:.1}% peak_mb={}", files.len(), 100. * cpu / wall / threads as f64, r.process.peak_working_set >> 20);
        let groups: Vec<_> = r
            .jobs
            .iter()
            .map(|job| job.output.split('_').take(2).collect::<Vec<_>>().join("_"))
            .collect();
        let mut totals = BTreeMap::new();
        for s in &r.spans {
            let key = (&groups[s.1 as usize], &r.stages[s.0 as usize].name);
            *totals.entry(key).or_insert(0.) += s.5 as f64 / 1e9;
        }
        for ((job, stage), seconds) in totals {
            println!("S {op} {at} {rep} {job} {stage} {seconds:.4}");
        }
    }
}
