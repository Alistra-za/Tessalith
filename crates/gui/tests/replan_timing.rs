//! Fast re-plan, Task 9: how fast one edit settles on a real project. Owner data, read-only: `#[ignore]`, and it
//! skips unless `SDC_REPLAN_PROJECT` (the project folder) and `SDC_REPLAN_SCRATCH` (an empty or missing folder on
//! the same volume) are set; `SDC_REPLAN_SCAN_DB` (a copy of scan.db, opened read-only) is optional. The sources are
//! hard-linked into the scratch folder and the `.toml` files copied, so nothing is written to the project. Run with
//! `cargo test -p sdc-gui --release --test replan_timing -- --ignored --nocapture`.
//!
//! Known limits (triage fs-t20 C7, FS-C117):
//! - A case-sensitive project folder holding two names that differ only in case (`A.TOML` and `a.toml`) is not
//!   supported: the scratch copy can write through a hard link into the original.
//! - At the end of a run, `sdc-project.toml` and `sdc.toml` in `SDC_REPLAN_SCRATCH` are removed whatever they hold;
//!   put nothing into the scratch folder while the test runs.
use engine::config::AlphaPolicy;
use sdc_gui::model::bottom::problems;
use sdc_gui::model::pbr_export::{export_asks, export_blocks};
use sdc_gui::model::sets::{self, views};
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "support/app_data_guard.rs"]
mod app_data_guard;
use app_data_guard::ProtectedRoots;

/// The scratch folder's own files: it records each file and folder it creates (links and copies) and removes only
/// those, however the test ends. A file it did not make, or one whose bytes changed, stays, and so does the folder.
struct Scratch {
    root: PathBuf,
    files: Vec<(PathBuf, String)>,
    dirs: Vec<PathBuf>,
}

impl Scratch {
    fn new(root: PathBuf) -> Self {
        Scratch {
            root,
            files: vec![],
            dirs: vec![],
        }
    }

    /// Creates `dir` and the folders above it that are missing, and remembers the ones it made.
    fn make_dir(&mut self, dir: &Path) -> std::io::Result<()> {
        let mut missing: Vec<PathBuf> = dir
            .ancestors()
            .take_while(|a| !a.exists())
            .map(Path::to_path_buf)
            .collect();
        std::fs::create_dir_all(dir)?;
        missing.reverse();
        self.dirs.extend(missing);
        Ok(())
    }

    /// Lists the file at `to`, which this run just made, with the hash it has now.
    fn record(&mut self, to: &Path) -> std::io::Result<()> {
        match engine::publish::observe(to) {
            engine::publish::Observation::Present { sha256 } => {
                self.files.push((to.to_path_buf(), sha256));
                Ok(())
            }
            other => Err(std::io::Error::other(format!(
                "{}: {other:?}",
                to.display()
            ))),
        }
    }

    /// The run's own saves (`set_export_folder` writes `sdc-project.toml`, and a project without one gets it created)
    /// rewrite a project document in the scratch folder: list the file with the hash it has now, so `drop` removes it.
    /// Only these two names, so a file somebody else added is still left.
    fn account_for_project_saves(&mut self) {
        for name in ["sdc-project.toml", "sdc.toml"] {
            let path = self.root.join(name);
            if let engine::publish::Observation::Present { sha256 } =
                engine::publish::observe(&path)
            {
                match self.files.iter_mut().find(|(p, _)| *p == path) {
                    Some(entry) => entry.1 = sha256,
                    None => self.files.push((path, sha256)),
                }
            }
        }
    }

    fn copy(&mut self, from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::copy(from, to)?;
        self.record(to)
    }

    fn link(&mut self, from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::hard_link(from, to)?;
        self.record(to)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Each file goes only when it still hashes to what was recorded; a link or a changed file is put back.
        for (file, sha256) in self.files.iter().rev() {
            let _ = engine::publish::remove_if(file, sha256);
        }
        // `remove_dir` fails on a folder that holds anything else, and that is left.
        for dir in self.dirs.iter().rev() {
            let _ = std::fs::remove_dir(dir);
        }
        let _ = std::fs::remove_dir(&self.root);
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Best and median of `n` runs of `f`, in ms.
fn time(n: usize, mut f: impl FnMut()) -> (f64, f64) {
    let mut t: Vec<f64> = (0..n)
        .map(|_| {
            let s = Instant::now();
            f();
            ms(s.elapsed())
        })
        .collect();
    t.sort_by(f64::total_cmp);
    (t[0], t[n / 2])
}

fn count_files(dir: &Path) -> usize {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .count()
}

#[test]
#[ignore = "owner data: set SDC_REPLAN_PROJECT and SDC_REPLAN_SCRATCH"]
fn one_edit_settles() {
    let _env = env_lock();
    // First, before any redirection below: the folders no tool may touch (FS audit Important 10).
    let roots = ProtectedRoots::capture();
    let (Some(project), Some(scratch)) = (
        std::env::var_os("SDC_REPLAN_PROJECT").map(PathBuf::from),
        std::env::var_os("SDC_REPLAN_SCRATCH").map(PathBuf::from),
    ) else {
        eprintln!("SDC_REPLAN_PROJECT / SDC_REPLAN_SCRATCH unset: skipped");
        return;
    };
    let owner = std::env::var_os("SDC_REPLAN_GUI_TOML").map(PathBuf::from);
    let scan_db = std::env::var_os("SDC_REPLAN_SCAN_DB").map(PathBuf::from);
    for (var, p) in [
        ("SDC_REPLAN_PROJECT", Some(&project)),
        ("SDC_REPLAN_SCRATCH", Some(&scratch)),
        ("SDC_REPLAN_GUI_TOML", owner.as_ref()),
        ("SDC_REPLAN_SCAN_DB", scan_db.as_ref()),
    ] {
        if let Some(p) = p {
            if let Err(e) = roots.check(p) {
                panic!("{var}: {e}");
            }
        }
    }
    assert!(project.is_dir(), "{} is not a folder", project.display());
    assert!(
        !scratch.starts_with(&project) && !project.starts_with(&scratch),
        "the scratch folder must be outside the project"
    );
    assert!(
        !scratch.exists() || std::fs::read_dir(&scratch).unwrap().next().is_none(),
        "{} must be empty",
        scratch.display()
    );
    let before = count_files(&project);
    // Nothing reaches the real %APPDATA%\sdc or %LOCALAPPDATA%\sdc.
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("APPDATA", tmp.path().join("roaming"));
    std::env::set_var("LOCALAPPDATA", tmp.path().join("local"));

    // 1. Hard-link the sources, copy the `.toml` files.
    let mut guard = Scratch::new(scratch.clone());
    guard.make_dir(&scratch).unwrap();
    let t = Instant::now();
    for e in walkdir::WalkDir::new(&project) {
        let e = e.unwrap();
        let to = scratch.join(e.path().strip_prefix(&project).unwrap());
        if e.file_type().is_dir() {
            guard.make_dir(&to).unwrap();
        } else if e.path().extension().is_some_and(|x| x == "toml") {
            guard.copy(e.path(), &to).unwrap();
        } else if let Err(err) = guard.link(e.path(), &to) {
            panic!("hard link {} failed: {err}", e.path().display());
        }
    }
    println!(
        "linked {} files in {:.0} ms",
        count_files(&scratch),
        ms(t.elapsed())
    );

    // 2. Open the copy (the analysis disk cache in scratch: a cold open), then wait.
    let session = engine::session::Session::new()
        .unwrap()
        .with_disk_cache(tmp.path().join("analysis-cache"), u64::MAX);
    let export = tmp.path().join("export");
    // `SDC_REPLAN_GUI_TOML`: a copy of the owner's `gui.toml` (read only, never saved: no settings path). Its export
    // folder and Meshes source are replaced, so nothing outside the tempdir is written or scanned; the accept mode
    // is the app's own default, as the owner runs it. Unset: defaults, and one edit is one plan (accept None).
    let base = match &owner {
        Some(p) => {
            let (s, err) = GuiSettings::load(p);
            assert!(err.is_none(), "{err:?}");
            s
        }
        None => GuiSettings::default(),
    };
    let settings = GuiSettings {
        export_folder: Some(export.clone()),
        meshes: Default::default(),
        ..base
    };
    let mut m = AppModel::new(settings, None, Arc::new(session));
    if owner.is_none() {
        m.accept = engine::policy::AcceptSuggestions::None;
    }
    println!(
        "settings: {}, accept {:?}",
        owner
            .as_ref()
            .map_or("defaults".into(), |p| p.display().to_string()),
        m.accept
    );
    m.scan_db = scan_db;
    let t = Instant::now();
    m.open_folder(scratch.clone());
    assert!(
        m.wait_idle(Duration::from_secs(900)),
        "the open did not settle"
    );
    println!("open settled in {:.1} s", t.elapsed().as_secs_f64());
    m.set_export_folder(export);
    assert!(m.wait_idle(Duration::from_secs(300)));
    let t = Instant::now();
    m.replan();
    assert!(m.wait_idle(Duration::from_secs(300)));
    println!(
        "warm full re-plan (no edit) settled in {:.2} s",
        t.elapsed().as_secs_f64()
    );
    let key = m
        .items
        .iter()
        .find(|i| {
            i.job.as_ref().is_some_and(|j| {
                j.profile.subtype == engine::config::Subtype::Diffuse
                    && j.profile.alpha.policy != AlphaPolicy::Cutout
            })
        })
        .map(|i| i.key.clone())
        .expect("a diffuse with a job");
    println!(
        "{} items, {} sets; edited key {key}",
        m.items.len(),
        m.sets.len()
    );

    // The frame after a full plan (as the app draws one before the next edit), for comparison with (ii).
    let frame = |m: &AppModel| {
        let s = Instant::now();
        let _ = views(m);
        let _ = problems(m);
        ms(s.elapsed())
    };
    m.invalidate_views();
    println!(
        "frame after a full plan (views + problems): {:.1} ms",
        frame(&m)
    );

    // 3. Time (i), (ii), (iii), alternating the value; best of 3. Every poll that changed something is followed by a
    // frame (views + Problems), as the app draws; the panel's grey time (`plan_wait`) is logged with its cause.
    assert!(
        !m.scan_running && !m.scan_store_unsettled,
        "the votes read must run"
    );
    let (mut t1, mut t2, mut t3, mut tf, mut tg) = (vec![], vec![], vec![], vec![], vec![]);
    for (n, policy) in [AlphaPolicy::Cutout, AlphaPolicy::Blend, AlphaPolicy::Cutout]
        .into_iter()
        .enumerate()
    {
        let plans = m.plan_marks().1;
        let s = Instant::now();
        m.set_field(&key, "alpha.policy", json!(policy));
        let edit = s.elapsed();
        assert!(m.partial_pending, "the edit sent a partial plan");
        let (mut i, mut ii, mut rows) = (None, None, 0);
        let mut landings = vec![];
        let (mut slowest_poll, mut slowest_frame) = (Duration::ZERO, Duration::ZERO);
        // Grey intervals: (cause, from, to) in ms since the edit; the cause is the first of partial, votes, plan.
        let mut grey: Vec<(&str, f64, f64)> = vec![];
        let cause = |m: &AppModel| {
            if !m.plan_wait() {
                None
            } else if m.partial_pending {
                Some("partial")
            } else if m.votes_pending() {
                Some("votes")
            } else {
                Some("plan")
            }
        };
        let mut open: Option<(&str, f64)> = cause(&m).map(|c| (c, 0.0));
        loop {
            let p = Instant::now();
            let changed = m.poll();
            let pd = p.elapsed();
            let poll_end = ms(s.elapsed());
            slowest_poll = slowest_poll.max(pd);
            let landed = m.plan_marks().1 > plans + landings.len() as u64;
            let mut fd = Duration::ZERO;
            if changed {
                let f = Instant::now();
                let _ = views(&m);
                let r = problems(&m).len();
                fd = f.elapsed();
                slowest_frame = slowest_frame.max(fd);
                if i.is_none() && m.applied_seq == m.edit_seq && m.plan_marks().1 == plans {
                    i = Some(poll_end);
                    ii = Some(ms(s.elapsed()));
                    rows = r;
                }
            }
            if landed {
                landings.push((ms(pd), ms(fd)));
            }
            let now = ms(s.elapsed());
            let c = cause(&m);
            if open.map(|o| o.0) != c {
                if let Some((oc, from)) = open.take() {
                    grey.push((oc, from, now));
                }
                open = c.map(|c| (c, now));
            }
            if !m.busy() {
                break;
            }
            assert!(s.elapsed() < Duration::from_secs(300), "did not settle");
            std::thread::sleep(Duration::from_millis(1));
        }
        let iii = s.elapsed();
        let (i, ii) = (i.expect("the partial landed first"), ii.unwrap());
        println!(
            "edit {n} ({policy:?}): set_field {:.1} ms; (i) partial applied {i:.0} ms; (ii) +views+problems = \
             {ii:.0} ms ({rows} rows); (iii) settled {:.2} s; {} full plan(s); slowest poll {:.1} ms, slowest frame \
             {:.1} ms",
            ms(edit),
            iii.as_secs_f64(),
            m.plan_marks().1 - plans,
            ms(slowest_poll),
            ms(slowest_frame),
        );
        for (k, (pd, fd)) in landings.iter().enumerate() {
            println!("  full plan {k} landed: its poll {pd:.1} ms, the frame after it {fd:.1} ms");
        }
        let after_partial: f64 = grey
            .iter()
            .filter(|g| g.0 != "partial")
            .map(|g| g.2 - g.1)
            .sum();
        for (c, from, to) in &grey {
            println!("  grey ({c}): {from:.0}..{to:.0} ms ({:.0} ms)", to - from);
        }
        println!("  grey after the partial: {after_partial:.0} ms");
        t1.push(i);
        t2.push(ii);
        t3.push(iii.as_secs_f64());
        tf.extend(landings.iter().map(|l| l.0 + l.1));
        tg.push(after_partial);
    }
    let best = |v: &[f64]| v.iter().copied().fold(f64::INFINITY, f64::min);
    let worst = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    println!(
        "BEST: (i) {:.0} ms, (ii) {:.0} ms, (iii) {:.2} s; full-plan landing poll + frame best {:.0} ms, worst {:.0} \
         ms; grey after the partial worst {:.0} ms",
        best(&t1),
        best(&t2),
        best(&t3),
        best(&tf),
        worst(&tf),
        worst(&tg)
    );
    // The cold parts of a frame after a full plan.
    m.invalidate_views();
    let s = Instant::now();
    let _ = views(&m);
    let v = ms(s.elapsed());
    let s = Instant::now();
    let _ = export_blocks(&m);
    let b = ms(s.elapsed());
    let s = Instant::now();
    let _ = export_asks(&m);
    let a = ms(s.elapsed());
    let s = Instant::now();
    let _ = problems(&m);
    let p = ms(s.elapsed());
    println!("cold: views {v:.1} ms, export_blocks {b:.1} ms, export_asks {a:.1} ms, Problems' own loops {p:.1} ms");

    // The GUI thread's part of one edit, on the settled model.
    let (b, md) = time(5, || {
        let _ = m.request();
    });
    println!("request(): best {b:.1} ms, median {md:.1} ms");
    let doc = m.project.as_ref().unwrap();
    let (b, md) = time(5, || {
        let _ = doc.config();
    });
    println!("  project.config() (sdc.toml to text, parsed): best {b:.1} ms, median {md:.1} ms");
    for (name, f) in [
        (
            "engine_inputs",
            &(|m: &AppModel| sets::engine_inputs(m).0.len()) as &dyn Fn(&AppModel) -> usize,
        ),
        ("  of which output_candidates", &|m: &AppModel| {
            sets::output_candidates(m, &views(m)).len()
        }),
        ("  of which output_name_paths", &|m: &AppModel| {
            sets::output_name_paths(m, &views(m)).len()
        }),
        ("shared_roughness", &|m: &AppModel| {
            sets::shared_roughness(m).len()
        }),
        ("borrowed_normals", &|m: &AppModel| {
            sets::borrowed_normals(m).0.len()
        }),
        ("set_shaders", &|m: &AppModel| sets::set_shaders(m).len()),
        ("pinned_files", &|m: &AppModel| sets::pinned_files(m).len()),
        ("cs_txst_sets", &|m: &AppModel| sets::cs_txst_sets(m).len()),
    ] {
        let (b, md) = time(5, || {
            let _ = f(&m);
        });
        println!("  {name}: best {b:.1} ms, median {md:.1} ms");
    }
    let req = m.request().unwrap();
    let (b, md) = time(5, || {
        let _ = req.sig_without_files();
    });
    println!("sig_without_files: best {b:.1} ms, median {md:.1} ms");
    let old = req.project_config_inline.as_ref().unwrap().files.clone();
    let (b, md) = time(5, || {
        // `send_partial`'s clone and diff of `[files]`.
        let files = req.project_config_inline.as_ref().unwrap().files.clone();
        let n = old
            .keys()
            .chain(files.keys())
            .filter(|k| old.get(*k) != files.get(*k))
            .count();
        assert_eq!(n, 0);
    });
    println!(
        "[files] clone + diff ({} keys): best {b:.1} ms, median {md:.1} ms",
        old.len()
    );

    // `review_gate`, as the header calls it every frame: once on a fresh views key (the first frame after a plan;
    // views and Problems are warm, as that frame draws them), then steady state, and its parts.
    m.invalidate_views();
    let _ = frame(&m);
    let s = Instant::now();
    let gate = m.review_gate();
    println!(
        "review_gate, first call after a plan: {:.2} ms",
        ms(s.elapsed())
    );
    let (b, md) = time(20, || {
        let _ = m.review_gate();
    });
    println!("review_gate ({gate:?}): best {b:.2} ms, median {md:.2} ms");
    for (name, f) in [
        (
            "export_blocks",
            &(|m: &AppModel| export_blocks(m).len()) as &dyn Fn(&AppModel) -> usize,
        ),
        ("export_asks", &|m: &AppModel| export_asks(m).len()),
        ("unanswered_overwrites", &|m: &AppModel| {
            m.unanswered_overwrites().len()
        }),
        ("export_files", &|m: &AppModel| m.export_files()),
        ("undecided", &|m: &AppModel| m.undecided()),
    ] {
        let (b, md) = time(20, || {
            let _ = f(&m);
        });
        println!("  {name}: best {b:.2} ms, median {md:.2} ms");
    }

    // 4. Remove the links and copies; the project is as it was.
    drop(m);
    guard.account_for_project_saves();
    drop(guard);
    assert!(!scratch.exists(), "the scratch folder was removed");
    assert_eq!(count_files(&project), before, "the project is unchanged");
}

/// The tests here set `APPDATA` and `LOCALAPPDATA`, so they run one at a time.
fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

/// Puts `APPDATA` and `LOCALAPPDATA` back as they were when it was made.
struct EnvRestore([(&'static str, Option<std::ffi::OsString>); 2]);
impl EnvRestore {
    fn new() -> Self {
        Self(["APPDATA", "LOCALAPPDATA"].map(|v| (v, std::env::var_os(v))))
    }
}
impl Drop for EnvRestore {
    fn drop(&mut self) {
        for (v, old) in &self.0 {
            match old {
                Some(o) => std::env::set_var(v, o),
                None => std::env::remove_var(v),
            }
        }
    }
}

/// Points both variables at fake roaming and local folders under `base`, and makes `<base>/sdc` (the roaming one).
fn fake_app_data(base: &Path) {
    std::fs::create_dir_all(base.join("sdc")).unwrap();
    std::env::set_var("APPDATA", base);
    std::env::set_var("LOCALAPPDATA", base.join("local"));
}

/// Catches a guard that reads the redirected environment when it is asked, not when the tool started.
#[test]
fn protected_roots_are_captured_before_redirection() {
    let _l = env_lock();
    let _r = EnvRestore::new();
    let (t, u) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fake_app_data(t.path());
    let roots = ProtectedRoots::capture();
    fake_app_data(u.path());
    let e = roots.check(&t.path().join("sdc/gui.toml")).unwrap_err();
    assert!(e.contains("gui.toml"), "{e}");
    assert!(roots.check(&t.path().join("SDC").join("gui.toml")).is_err());
    assert!(roots.check(&t.path().join("sdc")).is_err());
    assert!(roots.check(&u.path().join("sdc/gui.toml")).is_ok());
    assert!(roots.check(&t.path().join("sdcx/gui.toml")).is_ok());
    assert!(roots.check(&t.path().join("scratch")).is_ok());
}

/// Catches a guard that canonicalises only a path that exists: `T/sdc/new/dir/x` is under the root before anything
/// there is made. `..` in the part that does not exist counts too.
#[test]
fn a_prospective_path_under_a_protected_root_is_refused() {
    let _l = env_lock();
    let _r = EnvRestore::new();
    let t = tempfile::tempdir().unwrap();
    fake_app_data(t.path());
    let roots = ProtectedRoots::capture();
    assert!(roots.check(&t.path().join("sdc/new/dir/x")).is_err());
    assert!(roots.check(&t.path().join("other/../sdc/x")).is_err());
    assert!(roots.check(&t.path().join("sdc/new/../../ok.txt")).is_ok());
    assert!(roots.check(&t.path().join("local/sdc/new/x")).is_err());
}

/// FS-C117: the run's own `set_export_folder` saves the project document into the scratch copy, so the copy no longer
/// hashes to what `Scratch` recorded. After the run the scratch folder must hold only files `Scratch` accounts for
/// (the save re-recorded), so `drop` empties it and the timing run's last assert holds. Runs on a generated project
/// with a sets document, and on one without (the save then creates the file).
#[test]
fn the_scratch_copy_is_empty_after_the_run_saves_the_project_document() {
    let _l = env_lock();
    let _r = EnvRestore::new();
    for with_doc in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        fake_app_data(tmp.path());
        let (project, scratch) = (tmp.path().join("project"), tmp.path().join("scratch"));
        std::fs::create_dir_all(project.join("textures")).unwrap();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 40, 10, 255]))
            .save(project.join("textures/stone_d.png"))
            .unwrap();
        if with_doc {
            std::fs::write(project.join("sdc-project.toml"), "# the owner's project\n").unwrap();
        }
        let mut guard = Scratch::new(scratch.clone());
        guard.make_dir(&scratch.join("textures")).unwrap();
        guard
            .link(
                &project.join("textures/stone_d.png"),
                &scratch.join("textures/stone_d.png"),
            )
            .unwrap();
        if with_doc {
            guard
                .copy(
                    &project.join("sdc-project.toml"),
                    &scratch.join("sdc-project.toml"),
                )
                .unwrap();
        }
        let session = engine::session::Session::new().unwrap();
        let export = tmp.path().join("export");
        let settings = GuiSettings {
            export_folder: Some(export.clone()),
            ..GuiSettings::default()
        };
        let mut m = AppModel::new(settings, None, Arc::new(session));
        m.open_folder(scratch.clone());
        assert!(m.wait_idle(Duration::from_secs(120)));
        m.set_export_folder(export);
        assert!(m.wait_idle(Duration::from_secs(120)));
        guard.account_for_project_saves();
        drop(m);
        drop(guard);
        assert!(
            !scratch.exists(),
            "with_doc {with_doc}: left in the scratch folder: {:?}",
            walkdir::WalkDir::new(&scratch)
                .into_iter()
                .filter_map(Result::ok)
                .map(|e| e.path().to_path_buf())
                .collect::<Vec<_>>()
        );
    }
}

/// Catches a drop that removes the folder's whole content: a foreign file, and an own file that was edited, stay.
#[test]
fn scratch_drop_leaves_a_file_it_did_not_make() {
    let t = tempfile::tempdir().unwrap();
    let (src, root) = (t.path().join("src.txt"), t.path().join("scratch"));
    std::fs::write(&src, b"source").unwrap();
    let mut s = Scratch::new(root.clone());
    s.make_dir(&root.join("sub")).unwrap();
    s.copy(&src, &root.join("mine.txt")).unwrap();
    s.link(&src, &root.join("sub/linked.txt")).unwrap();
    s.copy(&src, &root.join("edited.txt")).unwrap();
    std::fs::write(root.join("foreign.txt"), b"not ours").unwrap();
    std::fs::write(root.join("edited.txt"), b"changed since").unwrap();
    drop(s);
    assert_eq!(
        std::fs::read(root.join("foreign.txt")).unwrap(),
        b"not ours"
    );
    assert_eq!(
        std::fs::read(root.join("edited.txt")).unwrap(),
        b"changed since"
    );
    assert!(!root.join("mine.txt").exists());
    assert!(!root.join("sub").exists(), "its own empty folder goes");
    assert_eq!(
        std::fs::read(&src).unwrap(),
        b"source",
        "a hard link's other name is untouched"
    );

    // Everything of its own: the folder goes too.
    std::fs::remove_dir_all(&root).unwrap();
    let mut s = Scratch::new(root.clone());
    s.make_dir(&root).unwrap();
    s.copy(&src, &root.join("mine.txt")).unwrap();
    drop(s);
    assert!(!root.exists());
}

/// With a preset switch's plan out, a bulk type change and Copy settings ask once per texture whether a follow-up of the
/// switch writes to it: twice the textures, twice the work. Catches a walk over the switch's textures for each texture.
#[test]
fn asking_behind_a_waiting_preset_switch_grows_with_the_textures() {
    use sdc_gui::model::bulk::{bulk_fields, BulkOp};
    let _l = env_lock();
    let _r = EnvRestore::new();
    let folds = |n: usize| {
        let tmp = tempfile::tempdir().unwrap();
        fake_app_data(tmp.path());
        let root = tmp.path().join("textures");
        std::fs::create_dir_all(&root).unwrap();
        for i in 0..n {
            image::RgbImage::from_pixel(4, 4, image::Rgb([200, 40, i as u8]))
                .save(root.join(format!("t{i:03}.png")))
                .unwrap();
        }
        let session = engine::session::Session::new().unwrap();
        let mut m = AppModel::new(GuiSettings::default(), None, Arc::new(session));
        m.open_folder(root);
        assert!(m.wait_idle(Duration::from_secs(120)));
        let keys: Vec<String> = m.items.iter().map(|i| i.key.clone()).collect();
        assert_eq!(keys.len(), n);
        m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!("diffuse")));
        assert!(m.wait_idle(Duration::from_secs(120)));
        // A bulk type change while a preset switch waits for its plan.
        m.hold_plan_results = true;
        m.set_preset(Some("cs-quality".into()));
        m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!("rmaos")));
        let start = sdc_gui::model::follow_folds();
        let rows = bulk_fields(&m, &keys);
        let typed = sdc_gui::model::follow_folds() - start;
        let bake = rows.iter().find(|r| r.field == "mips.variance_bake");
        let skipped = &bake.expect("the row").skipped;
        assert_eq!(skipped[0].1, n, "premise: all wait");
        m.hold_plan_results = false;
        for x in m.take_held() {
            m.handle_held(x);
        }
        assert!(m.wait_idle(Duration::from_secs(120)));
        // Copy settings while the format resets of its targets wait for their plan.
        let weights = "encoder.bc1_weights";
        m.apply_bulk_edit(&keys, "format", BulkOp::Set(json!(["bc1", "unorm"])));
        assert!(m.wait_idle(Duration::from_secs(120)));
        m.apply_bulk_edit(&keys, weights, BulkOp::Set(json!("channel")));
        assert!(m.wait_idle(Duration::from_secs(120)));
        m.hold_plan_results = true;
        m.apply_bulk_edit(&keys[1..], "format", BulkOp::Clear);
        let start = sdc_gui::model::follow_folds();
        m.apply_copy_settings(&keys[0], &keys[1..], &[weights.to_string()]);
        let copied = sdc_gui::model::follow_folds() - start;
        let said = m.bulk.report.clone().unwrap_or_default();
        assert!(
            said.contains("a plan is still running"),
            "premise: every target waits: {said}"
        );
        (typed, copied)
    };
    let (few, many) = (folds(100), folds(200));
    // Twice when each texture costs the same, four times with a walk for each; between them for what is there once.
    eprintln!("bulk type change, Copy settings: {few:?} for 100 textures, {many:?} for 200");
    assert!(few.0 > 0 && few.1 > 0, "nothing was counted");
    assert!(
        many.0 < 3 * few.0 && many.1 < 3 * few.1,
        "{few:?}, then {many:?}"
    );
}
