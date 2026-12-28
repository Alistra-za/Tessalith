//! Times what a plan does to each new input (load, analyse, thumbnail) and hashes the results, so two builds can be
//! compared for speed and for equal output: `analyse_bench <folder> <threads> <repeats>`.
use engine::analyse::analyse_with;
use engine::checks::hints_for;
use engine::load::load_image_meta;
use engine::session::make_thumbnail;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (threads, repeats): (usize, usize) = (args[2].parse().unwrap(), args[3].parse().unwrap());
    assert!(threads > 0, "threads must be at least 1");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&args[1])
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    for rep in 0..repeats {
        let next = AtomicUsize::new(0);
        let total = Mutex::new([0f64; 3]);
        let results = Mutex::new(vec![String::new(); files.len()]);
        let wall = Instant::now();
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    let mut mine = [0f64; 3];
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(f) = files.get(i) else { break };
                        let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
                        let hints = hints_for(stem.rsplit_once('_').map(|(_, s)| s), true);
                        let t = Instant::now();
                        let (img, info, _) = load_image_meta(f).unwrap();
                        mine[0] += t.elapsed().as_secs_f64();
                        let t = Instant::now();
                        let a = analyse_with(&img, &info, hints);
                        mine[1] += t.elapsed().as_secs_f64();
                        let t = Instant::now();
                        let th = make_thumbnail(&img, &info);
                        mine[2] += t.elapsed().as_secs_f64();
                        results.lock().unwrap()[i] = format!(
                            "{stem} {} {:x}",
                            serde_json::to_string(&a).unwrap(),
                            Sha256::digest(&th.rgba)
                        );
                    }
                    let mut all = total.lock().unwrap();
                    for (a, m) in all.iter_mut().zip(mine) {
                        *a += m;
                    }
                });
            }
        });
        let [l, a, t] = total.into_inner().unwrap();
        println!(
            "rep {rep} files {} threads {threads} wall {:.2} load {l:.2} analyse {a:.2} thumb {t:.2} hash {:x}",
            files.len(),
            wall.elapsed().as_secs_f64(),
            Sha256::digest(results.into_inner().unwrap().join("\n")),
        );
    }
}
