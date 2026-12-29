//! The 3D viewport of the Meshes view (plan B Task B8): panel texts, the render-thread protocol and, with
//! `--ignored`, a real render of the owner's femalebody_1.nif at 1600×900 (frame-time measurement).
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::meshes::LE_WARNING;
use sdc_gui::model::viewport3d::{self as v3, V3State, Viewport3d};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn harness(v: Viewport3d) -> Harness<'static, Viewport3d> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1000.0, 700.0))
        .build_ui_state(
            |ui, v: &mut Viewport3d| {
                sdc_gui::ui::viewport3d::show(ui, v);
            },
            v,
        );
    // The toggle, the footer and the notes these tests read are in the Details footer (AG132).
    sdc_gui::ui::viewport3d::set_details_open(
        &h.ctx,
        sdc_gui::ui::viewport3d::MESHES_DETAILS,
        true,
    );
    h
}

/// Note KP: a mesh of heat haze alone says why nothing is to be seen, without opening Details.
#[test]
fn an_empty_view_shows_its_notes() {
    let mut v = Viewport3d::with_state(V3State::Ready);
    let note = "Heat: not drawn";
    let mut report = render3d::LoadReport {
        warnings: vec![note.into()],
        ..Default::default()
    };
    v.report = Some(report.clone());
    let mut h = harness(v);
    h.run();
    h.get_by_label(note);
    // The flag was switched off since: the shape shows, and the load's note no longer holds.
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.report = Some(report.clone());
    v.shapes = vec![info(ShapeStatus::Drawing)];
    let mut h = harness(v);
    h.run();
    assert!(h.query_by_label(note).is_none(), "the shape is on show");
    report.shapes = 1;
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.report = Some(report);
    let mut h = harness(v);
    h.run();
    assert!(h.query_by_label(note).is_none(), "in Details, as before");
}

#[test]
fn le_mesh_message_and_no_frame() {
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.report = Some(render3d::LoadReport {
        le_mesh: true,
        ..Default::default()
    });
    v.frame = Some(std::sync::Arc::new(v3::Frame {
        width: 2,
        height: 2,
        rgba: vec![255; 16],
        id: 1,
    }));
    let mut h = harness(v);
    h.run();
    h.get_by_label(LE_WARNING);
    assert!(h.query_by_label(v3::FRAME_LABEL).is_none());
}

#[test]
fn panel_shows_toggle_footer_and_problems() {
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.report = Some(render3d::LoadReport {
        shapes: 1,
        missing_textures: vec!["textures/a/b.dds".into()],
        compile_errors: vec!["Body: ps: X3000".into()],
        ..Default::default()
    });
    v.frame = Some(std::sync::Arc::new(v3::Frame {
        width: 2,
        height: 2,
        rgba: vec![255; 16],
        id: 1,
    }));
    let mut h = harness(v);
    h.run();
    h.get_by_label("Community Shaders features");
    assert!(
        h.query_by_label_contains("Off in this preview").is_none(),
        "no off line when nothing is off"
    );
    h.get_by_label("Missing texture: textures/a/b.dds");
    h.get_by_label("Compile error: Body: ps: X3000");
    h.get_by_label(v3::FRAME_LABEL);
}

#[test]
fn features_toggle_flips_the_model() {
    let v = Viewport3d::with_state(V3State::Ready);
    assert!(v.features_on, "on by default");
    let mut h = harness(v);
    h.run();
    h.get_by_label("Community Shaders features").click();
    h.run();
    assert!(!h.state().features_on);
}

#[test]
fn orbit_starts_at_the_auto_camera_and_double_click_resets() {
    use render3d::scene::{Camera, View};
    let b = Some(([1.0, 2.0, 3.0], 4.0));
    let o = v3::Orbit::default();
    let a = View::new(&Camera::Auto, b, 64, 64);
    let c = View::new(&o.camera(b), b, 64, 64);
    for k in 0..3 {
        assert!(
            (a.eye[k] - c.eye[k]).abs() < 1e-3,
            "{:?} {:?}",
            a.eye,
            c.eye
        );
    }
    let mut o2 = o;
    o2.drag(40.0, -10.0);
    o2.zoom(2.0);
    assert_ne!(o2, o);
    o2.reset();
    assert_eq!(o2, o);
}

// ---- real render (owner's machine) ----

const BODY: &str = r"meshes\actors\character\character assets\femalebody_1.nif";
const PNG_NAME: &str = "b8_femalebody_1600x900.png";

/// A viewport on the owner's winning femalebody_1.nif and its textures, shaders cached in `cache`, starting forward
/// (`look.deferred` off). None, with the skip line, when SDC_ACHERUS is unset.
fn femalebody_viewport(cache: &Path) -> Option<Viewport3d> {
    let Some(instance) = std::env::var_os("SDC_ACHERUS") else {
        eprintln!("skipped: set SDC_ACHERUS");
        return None;
    };
    let inst = modscan::mo2::Instance::load(Path::new(&instance), None).unwrap();
    let (mut origins, _) = modscan::mo2::loose_origins(&inst).unwrap();
    origins.sort_by_key(|o| std::cmp::Reverse(o.priority));
    let winner = origins
        .iter()
        .find(|o| o.root.join(BODY).is_file())
        .expect("a femalebody_1.nif");
    println!("NIF from {}", winner.name);
    let nif = std::fs::read(winner.root.join(BODY)).unwrap();
    let scan = nif::scan::scan(&nif).unwrap();
    let mut textures = std::collections::HashMap::new();
    for s in &scan.shapes {
        if let nif::scan::Shader::Lighting(_, slots) = &s.shader {
            for p in slots.iter().filter(|p| !p.norm.is_empty()) {
                let rel = p.norm.replace('/', "\\");
                if let Some(o) = origins.iter().find(|o| o.root.join(&rel).is_file()) {
                    textures.insert(p.norm.clone(), v3::FileSource::Loose(o.root.join(&rel)));
                }
            }
        }
    }
    let mut v = Viewport3d::new();
    v.cache_dir = Some(cache.to_path_buf());
    v.look.deferred = false;
    v.set_mesh(Some(v3::MeshSpec {
        key: 1,
        nif: v3::FileSource::Loose(winner.root.join(BODY)),
        textures,
        le_mesh: false,
        head_part: false,
        txst: Default::default(),
    }));
    Some(v)
}

/// Polls until nothing is in flight (5 min at most).
fn wait_idle(v: &mut Viewport3d) {
    let t = std::time::Instant::now();
    while v.busy() && t.elapsed().as_secs() < 300 {
        v.poll();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(!v.busy(), "timed out");
}

/// Renders the winning femalebody_1.nif through the viewport's worker at 1600×900 (forward), prints the frame times
/// and writes the sRGB-encoded frame to %TEMP%. Needs SDC_ACHERUS. `cargo test -p sdc-gui --release --test it viewport3d:: -- --ignored --nocapture`.
#[test]
#[ignore = "needs the owner's MO2 instance, CS install and a D3D11 device"]
fn femalebody_1600x900_frame_times() {
    let Some(mut v) = femalebody_viewport(&std::env::temp_dir().join("sdc_b8_shader_cache")) else {
        return;
    };
    let wait = wait_idle;
    v.request_frame(1600, 900);
    wait(&mut v);
    println!("report: {:#?}", v.report);
    println!("adapter: {:?}", v.adapter);
    // Untimed warm-up frames (GPU clocks ramp up).
    for _ in 0..5 {
        v.orbit.drag(-3.0, 0.0);
        v.request_frame(1600, 900);
        wait(&mut v);
    }
    let mut times = vec![];
    for i in 0..10 {
        v.orbit.drag(5.0 * (i + 1) as f32, 0.0);
        v.request_frame(1600, 900);
        wait(&mut v);
        let f = v.frame.clone().unwrap();
        let t = std::time::Instant::now();
        let img = eframe::egui::ColorImage::from_rgba_unmultiplied(
            [f.width as usize, f.height as usize],
            &f.rgba,
        );
        let upload_cpu = t.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(img);
        times.push((v.timing.unwrap(), upload_cpu));
    }
    for (t, u) in &times {
        println!(
            "draw {:.2} ms · gpu wait {:.2} ms · readback {:.2} ms · ColorImage {:.2} ms",
            t.draw_ms, t.gpu_ms, t.readback_ms, u
        );
    }
    let n = times.len() as f64;
    let avg =
        |f: &dyn Fn(&(render3d::FrameTiming, f64)) -> f64| times.iter().map(f).sum::<f64>() / n;
    println!(
        "AVG draw {:.2} · gpu {:.2} · readback {:.2} · ColorImage {:.2}",
        avg(&|t| t.0.draw_ms),
        avg(&|t| t.0.gpu_ms),
        avg(&|t| t.0.readback_ms),
        avg(&|t| t.1)
    );
    v.orbit.reset();
    v.request_frame(1600, 900);
    wait(&mut v);
    let f = v.frame.clone().unwrap();
    let out = std::env::temp_dir().join(PNG_NAME);
    image::save_buffer(&out, &f.rgba, f.width, f.height, image::ColorType::Rgba8).unwrap();
    println!("wrote {}", out.display());
    // Features off: no ENABLE_LL, gamma-space output, no display encode (for a by-eye check). No reload (P1-C):
    // the thread recompiles in the background and sends refresh frames; take the picture once none came for 5 s.
    let before = v.frame.clone().unwrap().id;
    v.set_features(false);
    let t = std::time::Instant::now();
    let mut last = (before, std::time::Instant::now());
    while (last.0 == before || last.1.elapsed().as_secs() < 5) && t.elapsed().as_secs() < 300 {
        v.poll();
        let id = v.frame.as_ref().unwrap().id;
        if id != last.0 {
            last = (id, std::time::Instant::now());
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_ne!(
        v.frame.as_ref().unwrap().id,
        before,
        "re-rendered after the toggle"
    );
    println!(
        "features off: {:?}",
        v.report
            .as_ref()
            .map(|r| (r.shapes, r.compile_errors.len()))
    );
    let f = v.frame.clone().unwrap();
    let off = std::env::temp_dir().join("b8_femalebody_features_off.png");
    image::save_buffer(&off, &f.rgba, f.width, f.height, image::ColorType::Rgba8).unwrap();
    println!("wrote {}", off.display());
}

/// The central frame of the Meshes view at `layout::DEFAULT_SIZE` (1400×900): 780×800 points at 1.0 ppp (the
/// brief's figure for that layout; not re-measured with a kittest).
const MESHES_DEFAULT: (u32, u32) = (780, 800);

/// Mean ms of 10 timed frames after 5 warm-up orbits: draw + GPU + readback + the `ColorImage` build.
fn mean_frame_ms(v: &mut Viewport3d, (w, h): (u32, u32)) -> f64 {
    for _ in 0..5 {
        v.orbit.drag(-3.0, 0.0);
        v.request_frame(w, h);
        wait_idle(v);
    }
    let mut total = 0.0;
    for i in 0..10 {
        v.orbit.drag(5.0 * (i + 1) as f32, 0.0);
        v.request_frame(w, h);
        wait_idle(v);
        let (f, tm) =
            fresh_sample(v, (w, h)).unwrap_or_else(|e| panic!("sample {i} at {w}x{h}: {e}"));
        let t = Instant::now();
        let img =
            eframe::egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &f.rgba);
        let upload = t.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(img);
        total += tm.draw_ms + tm.gpu_ms + tm.readback_ms + upload;
    }
    total / 10.0
}

/// The frame and timing answering the last `Render` sent, at `w x h`: Err when it is stale (an older or refresh
/// frame), the wrong size, or a render error or a notice (a deferred fallback) arrived since the request.
fn fresh_sample(
    v: &Viewport3d,
    (w, h): (u32, u32),
) -> Result<(Arc<v3::Frame>, render3d::FrameTiming), String> {
    if let Some(e) = &v.render_error {
        return Err(format!("render error: {e}"));
    }
    if let Some(n) = &v.notice {
        return Err(format!("notice since the request: {n}"));
    }
    let f = v.frame.clone().ok_or("no frame")?;
    let want = v.render_sent_for_test();
    if f.id != want {
        return Err(format!("stale frame {} (the request was {want})", f.id));
    }
    if (f.width, f.height) != (w, h) {
        return Err(format!("frame {}x{}, asked {w}x{h}", f.width, f.height));
    }
    Ok((f, v.timing.ok_or("no timing")?))
}

#[test]
fn a_perf_sample_takes_only_a_fresh_error_free_frame() {
    let (mut v, _cmds) = rendered();
    let (w, h) = (1, 1); // the size frame_of makes
    v.request_frame(w, h);
    let rid = v.render_sent_for_test();
    v.handle(v3::V3Reply::Frame {
        frame: frame_of(rid, 9),
        timing: Default::default(),
    });
    assert!(fresh_sample(&v, (w, h)).is_ok());
    assert!(fresh_sample(&v, (64, 64)).is_err(), "wrong size");
    // The next render fails: the old frame and timing stay, but they are stale.
    v.orbit.drag(5.0, 0.0);
    v.request_frame(w, h);
    let rid = v.render_sent_for_test();
    v.handle(v3::V3Reply::RenderError {
        id: rid,
        message: "boom".into(),
    });
    assert!(!v.busy());
    let e = fresh_sample(&v, (w, h)).unwrap_err();
    assert!(e.contains("boom"), "{e}");
    // A frame for the request, but a fallback notice arrived meanwhile.
    v.handle(v3::V3Reply::Frame {
        frame: frame_of(rid, 9),
        timing: Default::default(),
    });
    assert!(fresh_sample(&v, (w, h)).is_ok());
    v.handle(v3::V3Reply::Notice(
        "Deferred preview unavailable: x".into(),
    ));
    assert!(
        fresh_sample(&v, (w, h)).is_err(),
        "a notice since the request"
    );
    // A refresh frame (compile-triggered) is not the answer to the request.
    v.notice = None;
    v.handle(v3::V3Reply::Refresh {
        frame: frame_of(1 << 62, 9),
        timing: Default::default(),
    });
    assert!(fresh_sample(&v, (w, h)).is_err(), "a refresh frame");
}

/// v2 D8 perf gate: the deferred toggle never blocks the UI thread (each UI-side call < 16 ms), and deferred frames
/// stay under 33.3 ms (30 fps) at 1600×900 and the Meshes default size. Cold = a fresh shader cache; warm = a new
/// viewport on the same cache.
#[test]
#[ignore = "needs the owner's MO2 instance, CS install and a D3D11 device"]
fn femalebody_deferred_holds_30_fps() {
    let cache = tempfile::tempdir().unwrap();
    let mut last = None;
    for pass in ["cold", "warm"] {
        let Some(mut v) = femalebody_viewport(cache.path()) else {
            return;
        };
        v.request_frame(1600, 900);
        wait_idle(&mut v);
        println!("adapter: {:?}", v.adapter);
        let before = v.frame.as_ref().map(|f| f.id);
        let mut slowest = 0.0f64;
        let mut timed = |f: &mut dyn FnMut()| {
            let t = Instant::now();
            f();
            slowest = slowest.max(t.elapsed().as_secs_f64() * 1000.0);
        };
        let t0 = Instant::now();
        timed(&mut || v.set_deferred(true));
        let mut first = None;
        loop {
            timed(&mut || {
                v.poll();
            });
            timed(&mut || v.request_frame(1600, 900));
            if first.is_none() && v.frame.as_ref().map(|f| f.id) != before {
                first = Some(t0.elapsed());
            }
            if first.is_some() && !v.busy() {
                break;
            }
            assert!(t0.elapsed().as_secs() < 300, "the toggle never settled");
            std::thread::sleep(Duration::from_millis(1));
        }
        let settled = t0.elapsed();
        let statuses: Vec<_> = v.shapes.iter().map(|s| (&s.name, &s.status)).collect();
        println!(
            "{pass} toggle: first new frame {:.1} ms, idle {:.1} ms, slowest UI call {slowest:.2} ms, shapes {statuses:?}",
            first.unwrap().as_secs_f64() * 1000.0,
            settled.as_secs_f64() * 1000.0
        );
        assert_eq!(v.notice, None, "no deferred fallback");
        assert!(
            !v.shapes.is_empty()
                && v.shapes
                    .iter()
                    .all(|s| s.status == render3d::ShapeStatus::Drawing),
            "{statuses:?}"
        );
        assert!(
            slowest < 16.0,
            "{pass}: a UI-side call took {slowest:.2} ms"
        );
        last = Some(v);
    }
    let mut v = last.unwrap();
    for size in [(1600, 900), MESHES_DEFAULT] {
        let deferred = mean_frame_ms(&mut v, size);
        v.set_deferred(false);
        v.request_frame(size.0, size.1);
        wait_idle(&mut v);
        let forward = mean_frame_ms(&mut v, size);
        v.set_deferred(true);
        v.request_frame(size.0, size.1);
        wait_idle(&mut v);
        println!(
            "{}x{}: deferred mean {deferred:.2} ms, forward mean {forward:.2} ms",
            size.0, size.1
        );
        assert!(
            deferred < 33.3,
            "{size:?}: deferred mean {deferred:.2} ms is under 30 fps"
        );
    }
}

// ---- fix round 1 ----

fn spec(key: i64, le_mesh: bool) -> v3::MeshSpec {
    v3::MeshSpec {
        key,
        nif: v3::FileSource::Loose(PathBuf::from(format!("C:/nope/{key}.nif"))),
        textures: Default::default(),
        le_mesh,
        head_part: false,
        txst: Default::default(),
    }
}

/// A Render queued when a new Load arrives is dropped by the render thread with no reply: busy must not stick.
#[test]
fn a_render_dropped_by_a_new_load_does_not_keep_busy() {
    let mut v = Viewport3d::new();
    let cmds = v.attach_test_thread();
    v.set_mesh(Some(spec(1, false)));
    v.request_frame(64, 64);
    let v3::V3Cmd::Load { id, .. } = cmds.try_recv().unwrap() else {
        panic!("load first")
    };
    v.handle(v3::V3Reply::Loaded {
        id,
        report: render3d::LoadReport {
            shapes: 1,
            ..Default::default()
        },
        bounds: Some(([0.0; 3], 1.0)),
    });
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
    assert!(v.busy());
    // The next mesh fails to read: the thread drops the render and answers only the load.
    v.set_mesh(Some(spec(2, false)));
    v.request_frame(64, 64);
    let v3::V3Cmd::Load { id, .. } = cmds.try_recv().unwrap() else {
        panic!("load")
    };
    v.handle(v3::V3Reply::Loaded {
        id,
        report: render3d::LoadReport {
            errors: vec!["NIF: unreadable".into()],
            ..Default::default()
        },
        bounds: None,
    });
    assert!(!v.busy());
    // Same with an LE mesh or a cleared selection after a render was sent.
    v.set_mesh(Some(spec(1, false)));
    v.request_frame(64, 64);
    let v3::V3Cmd::Load { id, .. } = cmds.try_recv().unwrap() else {
        panic!("load")
    };
    v.handle(v3::V3Reply::Loaded {
        id,
        report: render3d::LoadReport {
            shapes: 1,
            ..Default::default()
        },
        bounds: Some(([0.0; 3], 1.0)),
    });
    v.request_frame(64, 64);
    assert!(v.busy());
    v.set_mesh(Some(spec(3, true)));
    assert!(!v.busy());
    v.set_mesh(None);
    assert!(!v.busy());
}

#[test]
fn le_mesh_shows_its_text_without_a_load() {
    let mut v = Viewport3d::with_state(V3State::Ready);
    let cmds = v.attach_test_thread();
    v.set_mesh(Some(spec(7, true)));
    v.request_frame(64, 64);
    assert!(cmds.try_recv().is_err(), "nothing sent for an LE mesh");
    assert!(v.report.as_ref().is_some_and(|r| r.le_mesh));
    assert!(!v.busy());
    let mut h = harness(v);
    h.run();
    h.get_by_label(LE_WARNING);
}

// ---- final fix wave ----

fn loaded(v: &mut Viewport3d, id: u64, report: render3d::LoadReport) {
    v.handle(v3::V3Reply::Loaded {
        id,
        report,
        bounds: Some(([0.0; 3], 1.0)),
    });
}

/// Review Focus #3 (P0 ruling): a reload of the same mesh whose permutations now fail keeps the last frame and
/// lists the compile errors; a new mesh that draws nothing still clears.
#[test]
fn a_reload_with_compile_errors_keeps_the_last_frame() {
    let mut v = Viewport3d::new();
    let cmds = v.attach_test_thread();
    v.set_mesh(Some(spec(1, false)));
    v.request_frame(64, 64);
    let v3::V3Cmd::Load { id, .. } = cmds.try_recv().unwrap() else {
        panic!("load")
    };
    loaded(
        &mut v,
        id,
        render3d::LoadReport {
            shapes: 2,
            ..Default::default()
        },
    );
    v.request_frame(64, 64);
    let v3::V3Cmd::Render { id: rid, .. } = cmds.try_recv().unwrap() else {
        panic!("render")
    };
    v.handle(v3::V3Reply::Frame {
        frame: std::sync::Arc::new(v3::Frame {
            width: 64,
            height: 64,
            rgba: vec![9; 64 * 64 * 4],
            id: rid,
        }),
        timing: Default::default(),
    });
    // A reload of the same mesh recompiles; both shapes now fail.
    loaded(
        &mut v,
        id,
        render3d::LoadReport {
            compile_errors: vec!["a: ps: X3000".into(), "b: ps: X3000".into()],
            ..Default::default()
        },
    );
    assert!(v.frame.is_some(), "the last frame stays");
    assert_eq!(v.report.as_ref().unwrap().compile_errors.len(), 2);
    let mut h = harness(v);
    h.run();
    h.get_by_label("Compile error: a: ps: X3000");
    h.get_by_label(v3::FRAME_LABEL);
    let mut v = h.into_state();
    // A different mesh that draws nothing clears the frame as before.
    v.set_mesh(Some(spec(2, false)));
    v.frame = Some(std::sync::Arc::new(v3::Frame {
        width: 1,
        height: 1,
        rgba: vec![9; 4],
        id: 99,
    }));
    v.request_frame(64, 64);
    let v3::V3Cmd::Load { id, .. } = cmds.try_recv().unwrap() else {
        panic!("load")
    };
    loaded(
        &mut v,
        id,
        render3d::LoadReport {
            compile_errors: vec!["c: ps: X3000".into()],
            ..Default::default()
        },
    );
    assert!(v.frame.is_none());
}

// ---- P1-A Task 12: Memory sources, parsed and built-in content, material edits ----

use nif::material::MaterialState;
use render3d::builtin::Builtin;
use render3d::{EditKind, ShapeId, ShapeInfo, ShapeStatus};
use std::collections::HashMap;
use std::sync::Arc;

fn mem(id: u64, b: &[u8]) -> v3::FileSource {
    v3::FileSource::Memory {
        id,
        bytes: Arc::new(b.to_vec()),
    }
}

fn confirmed() -> (
    tempfile::TempDir,
    Viewport3d,
    std::sync::mpsc::Receiver<v3::V3Cmd>,
) {
    let d = tempfile::tempdir().unwrap();
    let mut v = Viewport3d::new();
    let cmds = v.attach_test_thread();
    (d, v, cmds)
}

fn parsed(key: u64, nif: &Arc<render3d::ParsedNif>, tex: &[(&str, v3::FileSource)]) -> v3::Content {
    v3::Content::Parsed {
        key,
        nif: nif.clone(),
        textures: Arc::new(
            tex.iter()
                .map(|(k, s)| (k.to_string(), s.clone()))
                .collect(),
        ),
    }
}

#[test]
fn memory_sources_compare_by_id_print_their_length_and_serve_their_bytes() {
    assert_eq!(mem(1, b"DDS a"), mem(1, b"DDS b"));
    assert_ne!(mem(1, b"DDS a"), mem(2, b"DDS a"));
    assert_ne!(mem(1, b"x"), v3::FileSource::Loose(PathBuf::from("x")));
    let dbg = format!("{:?}", mem(7, &[0u8; 4096]));
    assert!(dbg.contains("4096") && dbg.len() < 64, "{dbg}");
    assert_eq!(v3::read_file(&mem(3, b"DDS bytes")).unwrap(), b"DDS bytes");
}

#[test]
fn parsed_content_loads_once_and_material_edits_follow_the_load() {
    let (_d, mut v, cmds) = confirmed();
    let nif = Arc::new(render3d::ParsedNif::default());
    v.set_content(
        Some(parsed(1, &nif, &[("textures/pbr/a.dds", mem(1, b"DDS "))])),
        false,
    );
    assert!(
        !v.set_material(ShapeId(3), MaterialState::builtin_default()),
        "nothing sent yet: the caller puts the material into the content"
    );
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::LoadParsed { id, textures, .. }) = cmds.try_recv() else {
        panic!("LoadParsed first")
    };
    assert!(textures.contains_key("textures/pbr/a.dds"));
    // Queued behind the load: the thread applies it after the load.
    let mut m = MaterialState::builtin_default();
    m.params.glossiness = 12.0;
    assert!(v.set_material(ShapeId(3), m.clone()));
    assert!(matches!(
        cmds.try_recv(),
        Ok(v3::V3Cmd::SetMaterial { content, id: ShapeId(3), material }) if material == m && content == id
    ));
    assert!(v.busy());
    loaded(
        &mut v,
        id,
        render3d::LoadReport {
            shapes: 1,
            ..Default::default()
        },
    );
    v.handle(v3::V3Reply::Shapes(vec![ShapeInfo {
        id: ShapeId(3),
        name: "Bottle".into(),
        material: m.clone(),
        status: ShapeStatus::Drawing,
    }]));
    assert_eq!(v.shapes.len(), 1);
    v.handle(v3::V3Reply::MaterialSet {
        content: id,
        result: Ok(EditKind::Cbuffer),
    });
    assert!(!v.busy());
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
    // The same content (same key, same Memory ids) is no reload.
    v.set_content(
        Some(parsed(
            1,
            &nif,
            &[("textures/pbr/a.dds", mem(1, b"other bytes, same id"))],
        )),
        false,
    );
    v.request_frame(64, 64);
    assert!(cmds.try_recv().is_err());
    assert!(matches!(
        v.content(),
        Some(v3::Content::Parsed { key: 1, .. })
    ));
}

#[test]
fn a_keep_view_reload_keeps_frame_and_camera_and_a_new_model_resets_them() {
    let (_d, mut v, cmds) = confirmed();
    let nif = Arc::new(render3d::ParsedNif::default());
    v.set_content(Some(parsed(1, &nif, &[])), false);
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::LoadParsed { id, .. }) = cmds.try_recv() else {
        panic!("load")
    };
    loaded(
        &mut v,
        id,
        render3d::LoadReport {
            shapes: 1,
            ..Default::default()
        },
    );
    v.frame = Some(Arc::new(v3::Frame {
        width: 1,
        height: 1,
        rgba: vec![9; 4],
        id: 50,
    }));
    v.orbit.drag(40.0, 0.0);
    let yaw = v.orbit.yaw;
    // Re-encoded textures: the same model, a new key and new bytes.
    v.set_content(
        Some(parsed(2, &nif, &[("textures/a.dds", mem(9, b"DDS "))])),
        true,
    );
    assert!(
        v.frame.is_some(),
        "the last frame stays until the reload lands"
    );
    assert_eq!(v.orbit.yaw, yaw);
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::LoadParsed { .. })));
    // A built-in shape is another model.
    v.set_content(
        Some(v3::Content::Builtin {
            key: 3,
            shape: Builtin::Sphere,
            material: MaterialState::builtin_default(),
            textures: Arc::new(HashMap::new()),
        }),
        false,
    );
    assert!(v.frame.is_none());
    assert_ne!(v.orbit.yaw, yaw);
    v.request_frame(64, 64);
    assert!(matches!(
        cmds.try_recv(),
        Ok(v3::V3Cmd::LoadBuiltin {
            shape: Builtin::Sphere,
            ..
        })
    ));
}

#[test]
fn an_le_parsed_nif_is_never_loaded() {
    let (_d, mut v, cmds) = confirmed();
    let nif = Arc::new(render3d::ParsedNif {
        le_mesh: true,
        ..Default::default()
    });
    v.set_content(Some(parsed(1, &nif, &[])), false);
    v.request_frame(64, 64);
    assert!(cmds.try_recv().is_err());
    assert!(v.report.as_ref().is_some_and(|r| r.le_mesh));
    assert!(!v.busy());
}

// ---- Task 12 fix round 1 ----

fn loaded_parsed(
    v: &mut Viewport3d,
    cmds: &std::sync::mpsc::Receiver<v3::V3Cmd>,
    key: u64,
    shapes: usize,
) -> u64 {
    let nif = Arc::new(render3d::ParsedNif::default());
    v.set_content(Some(parsed(key, &nif, &[])), false);
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::LoadParsed { id, .. }) = cmds.try_recv() else {
        panic!("load")
    };
    loaded(
        v,
        id,
        render3d::LoadReport {
            shapes,
            ..Default::default()
        },
    );
    id
}

fn info(status: ShapeStatus) -> ShapeInfo {
    ShapeInfo {
        id: ShapeId(0),
        name: "S".into(),
        material: MaterialState::builtin_default(),
        status,
    }
}

/// Note KM: a mesh that is effects alone has no `Shapes` to wait for; the wait ends with its effects.
#[test]
fn effects_keep_the_panel_waiting_until_they_draw() {
    let (_d, mut v, cmds) = confirmed();
    let nif = Arc::new(render3d::ParsedNif::default());
    v.set_content(Some(parsed(1, &nif, &[])), false);
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::LoadParsed { id, .. }) = cmds.try_recv() else {
        panic!("load")
    };
    let report = render3d::LoadReport {
        shapes: 1,
        pending: 1,
        ..Default::default()
    };
    loaded(&mut v, id, report);
    assert_eq!(v.compiling(), 1);
    let effects = |drawing, waiting| v3::V3Reply::Effects { drawing, waiting };
    v.handle(effects(0, 1));
    v.handle(v3::V3Reply::Shapes(vec![]));
    assert!(v.compiling() == 1 && v.busy());
    v.handle(effects(1, 0));
    v.handle(v3::V3Reply::Shapes(vec![]));
    assert!(v.compiling() == 0 && !v.busy());
    // Every ordinary shape hidden: the effects still show, but not beside one shape alone.
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Hidden)]));
    v.solo = true;
    v.request_frame(64, 64);
    assert!(cmds.try_recv().is_err());
    v.solo = false;
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
}

#[test]
fn a_stale_material_reply_does_not_touch_the_new_contents_edits() {
    let (_d, mut v, cmds) = confirmed();
    let a = loaded_parsed(&mut v, &cmds, 1, 1);
    assert!(v.set_material(ShapeId(0), MaterialState::builtin_default()));
    let _ = cmds.try_recv();
    let b = loaded_parsed(&mut v, &cmds, 2, 1);
    assert_ne!(a, b);
    assert!(v.set_material(ShapeId(0), MaterialState::builtin_default()));
    // A's late reply (an error) must neither free B's pending edit nor show its error.
    v.handle(v3::V3Reply::MaterialSet {
        content: a,
        result: Err("old".into()),
    });
    assert!(v.busy());
    assert!(v.render_error.is_none());
    v.handle(v3::V3Reply::MaterialSet {
        content: b,
        result: Ok(EditKind::Same),
    });
    assert!(!v.busy());
}

/// Note KP: nothing is left to draw, so no new picture comes: the old one may not stay, however the view got empty.
#[test]
fn an_empty_view_keeps_no_picture() {
    let picture = || {
        Arc::new(v3::Frame {
            width: 2,
            height: 2,
            rgba: vec![255; 16],
            id: 1,
        })
    };
    let shapes = |s| v3::V3Reply::Shapes(vec![info(s)]);
    let (_d, mut v, cmds) = confirmed();
    loaded_parsed(&mut v, &cmds, 1, 1);
    v.frame = Some(picture());
    v.handle(shapes(ShapeStatus::Drawing));
    v.request_frame(64, 64);
    assert!(v.frame.is_some());
    v.handle(shapes(ShapeStatus::Hidden));
    v.request_frame(64, 64);
    assert!(v.frame.is_none(), "the last shape was hidden");
    // A render that was asked for before the shape went answers with the empty background.
    v.handle(v3::V3Reply::Frame {
        frame: picture(),
        timing: Default::default(),
    });
    v.request_frame(64, 64);
    assert!(v.frame.is_none(), "a late picture");
    // Effects are on show; the hidden shape alone is asked for, and back.
    let effects = v3::V3Reply::Effects {
        drawing: 1,
        waiting: 0,
    };
    v.handle(effects);
    while cmds.try_recv().is_ok() {}
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
    v.frame = Some(picture());
    v.solo = true;
    v.request_frame(64, 64);
    assert!(v.frame.is_none(), "only the hidden shape");
    v.solo = false;
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
}

/// The picture that stays while a reload compiles goes too when its shape is hidden.
#[test]
fn hiding_the_last_shape_ends_a_held_picture() {
    let (_d, mut v, cmds) = confirmed();
    loaded_parsed(&mut v, &cmds, 1, 1);
    v.frame = Some(Arc::new(v3::Frame {
        width: 2,
        height: 2,
        rgba: vec![255; 16],
        id: 1,
    }));
    let nif = Arc::new(render3d::ParsedNif::default());
    v.set_content(Some(parsed(2, &nif, &[])), true);
    v.request_frame(64, 64);
    let id = std::iter::from_fn(|| cmds.try_recv().ok())
        .find_map(|c| match c {
            v3::V3Cmd::LoadParsed { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    let report = render3d::LoadReport {
        shapes: 1,
        pending: 1,
        ..Default::default()
    };
    loaded(&mut v, id, report);
    v.request_frame(64, 64);
    assert!(v.frame.is_some(), "held while the reload compiles");
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Hidden)]));
    v.request_frame(64, 64);
    assert!(v.frame.is_none());
}

#[test]
fn a_recovered_shape_is_rendered_although_the_load_drew_nothing() {
    let (_d, mut v, cmds) = confirmed();
    loaded_parsed(&mut v, &cmds, 1, 0);
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Hidden)]));
    v.request_frame(64, 64);
    assert!(cmds.try_recv().is_err(), "nothing drawable");
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Drawing)]));
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
}

#[test]
fn a_dead_worker_does_not_leave_edits_busy() {
    let (_d, mut v, cmds) = confirmed();
    loaded_parsed(&mut v, &cmds, 1, 1);
    assert!(v.set_material(ShapeId(0), MaterialState::builtin_default()));
    assert!(v.busy());
    v.handle(v3::V3Reply::Failed("gone".into()));
    assert!(!v.busy());
}

#[test]
fn a_failed_edit_on_the_only_shape_keeps_the_camera_live() {
    let (_d, mut v, cmds) = confirmed();
    let id = loaded_parsed(&mut v, &cmds, 1, 1);
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Drawing)]));
    assert!(v.set_material(ShapeId(0), MaterialState::builtin_default()));
    let _ = cmds.try_recv();
    v.handle(v3::V3Reply::MaterialSet {
        content: id,
        result: Err("compile".into()),
    });
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Failed {
        error: "compile".into(),
        showing_previous: true,
    })]));
    v.orbit.drag(10.0, 0.0);
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
}

#[test]
fn the_spinner_needs_300_ms_of_continuous_work_and_resets_when_idle() {
    use std::time::{Duration, Instant};
    let mut v = Viewport3d::with_state(V3State::Ready);
    let _cmds = v.attach_test_thread();
    let t0 = Instant::now();
    assert!(!v.show_spinner(t0), "idle");
    v.set_features(false); // busy until the render thread answers
    assert!(v.busy());
    assert!(!v.show_spinner(t0), "just started");
    assert!(!v.show_spinner(t0 + Duration::from_millis(299)));
    assert!(v.show_spinner(t0 + v3::SPINNER_DELAY));
    v.handle(v3::V3Reply::Reconfigured(1));
    assert!(!v.busy());
    assert!(!v.show_spinner(t0 + Duration::from_secs(5)), "idle: off");
    // The timer restarted: new work does not inherit the old start.
    v.set_features(true);
    let t1 = t0 + Duration::from_secs(10);
    assert!(!v.show_spinner(t1));
    assert!(!v.show_spinner(t1 + Duration::from_millis(100)));
    assert!(v.show_spinner(t1 + Duration::from_millis(300)));
}

/// v2 B3 perf gate (spec §6.3): a playback frame (new clock time + a cbuffer SetMaterial per shape + the Render) stays
/// under 33.3 ms (30 fps) at 1600×900 and the Meshes default size, deferred (the default look) and forward.
/// `cargo test -p sdc-gui --release --offline --test it viewport3d::femalebody_playback -- --ignored --nocapture`
#[test]
#[ignore = "needs the owner's MO2 instance, CS install and a D3D11 device"]
fn femalebody_playback_holds_30_fps() {
    let cache = tempfile::tempdir().unwrap();
    let Some(mut v) = femalebody_viewport(cache.path()) else {
        return;
    };
    let Some(v3::Content::Mesh(spec)) = v.content().cloned() else {
        panic!("a mesh")
    };
    let nif = Arc::new(render3d::parse(&v3::read_file(&spec.nif).unwrap()));
    assert!(!nif.shapes.is_empty());
    v.set_content(
        Some(v3::Content::Parsed {
            key: 2,
            nif: nif.clone(),
            textures: Arc::new(spec.textures.clone()),
        }),
        false,
    );
    v.clock = Some(v3::Clock::new((0.0, 1.0)));
    for deferred in [true, false] {
        v.set_deferred(deferred);
        for (w, h) in [(1600, 900), MESHES_DEFAULT] {
            v.request_frame(w, h);
            wait_idle(&mut v);
            v.request_frame(w, h);
            wait_idle(&mut v);
            println!("adapter: {:?}", v.adapter);
            let (mut wall, mut render, n) = (0.0, 0.0, 60);
            for i in 0..n + 5 {
                v.clock.as_mut().unwrap().scrub((i as f32 / 60.0).fract());
                let t0 = Instant::now();
                for s in &nif.shapes {
                    let mut m = s.material.clone();
                    m.params.uv_offset[0] = v.clock.unwrap().t;
                    assert!(v.set_material(s.id, m));
                }
                v.request_frame(w, h);
                wait_idle(&mut v);
                let (f, tm) = fresh_sample(&v, (w, h))
                    .unwrap_or_else(|e| panic!("frame {i} at {w}x{h}: {e}"));
                let img = eframe::egui::ColorImage::from_rgba_unmultiplied(
                    [w as usize, h as usize],
                    &f.rgba,
                );
                std::hint::black_box(img);
                if i >= 5 {
                    wall += t0.elapsed().as_secs_f64() * 1000.0;
                    render += tm.draw_ms + tm.gpu_ms + tm.readback_ms;
                }
            }
            let (wall, render) = (wall / n as f64, render / n as f64);
            println!(
                "deferred {deferred}, {w}x{h}: playback {wall:.2} ms/frame wall, {render:.2} ms render (FrameTiming)"
            );
            assert!(
                v.edit_kinds
                    .iter()
                    .all(|k| *k == render3d::EditKind::Cbuffer),
                "cbuffer edits only: {:?}",
                v.edit_kinds
            );
            assert!(
                wall < 33.3,
                "deferred {deferred}, {w}x{h}: {wall:.2} ms is under 30 fps"
            );
        }
    }
}
// ---- M2: background and light controls ----

/// A viewport with a loaded mesh and its first Render already sent and drained.
fn rendered() -> (Viewport3d, std::sync::mpsc::Receiver<v3::V3Cmd>) {
    let mut v = Viewport3d::new();
    let cmds = v.attach_test_thread();
    v.set_mesh(Some(spec(1, false)));
    v.request_frame(64, 64);
    let v3::V3Cmd::Load { id, .. } = cmds.try_recv().unwrap() else {
        panic!("load first")
    };
    v.handle(v3::V3Reply::Loaded {
        id,
        report: render3d::LoadReport {
            shapes: 1,
            ..Default::default()
        },
        bounds: Some(([0.0; 3], 2.0)),
    });
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
    (v, cmds)
}

#[test]
fn changing_the_look_sends_a_render_and_no_load() {
    let (mut v, cmds) = rendered();
    // Nothing changed: nothing is sent.
    v.request_frame(64, 64);
    assert!(cmds.try_recv().is_err());
    for change in [
        (|l: &mut v3::Look| l.mode = v3::BgMode::Hdri) as fn(&mut v3::Look),
        |l| l.mode = v3::BgMode::Gradient,
        |l| l.bg = [0.5, 0.25, 0.0],
        |l| l.sun = 2.0,
        |l| l.point = 1.5,
        |l| l.radius = 4.0,
    ] {
        change(&mut v.look);
        let want = v.look;
        v.request_frame(64, 64);
        match cmds.try_recv() {
            Ok(v3::V3Cmd::Render { look, .. }) => assert_eq!(look, want),
            Ok(_) => panic!("a look change must only render"),
            Err(e) => panic!("no command for {want:?}: {e}"),
        }
        assert!(cmds.try_recv().is_err(), "exactly one command");
    }
    assert!(v.busy(), "the render is in flight");
}

#[test]
fn the_default_look_is_the_unchanged_scene() {
    use render3d::scene::{Background, Camera, Scene};
    let l = v3::Look::default();
    // The neutral scene with shadows on: the preview always draws them (Note IH3).
    assert_eq!(
        l.scene(Camera::Auto, None, None),
        Scene {
            shadows: true,
            ..Scene::neutral()
        }
    );
    // With bounds the point light is placed but off.
    let s = l.scene(Camera::Auto, Some(([1.0, 2.0, 3.0], 2.0)), None);
    assert_eq!(s.point_light.brightness, 0.0);
    assert_eq!(s.background, Background::Solid([0.0; 3]));
    let env = test_env();
    let hdri_look = v3::Look {
        mode: v3::BgMode::Hdri,
        sun: 9.0,
        point: 1.0,
        radius: 2.0,
        ..l
    };
    // Hdri mode without a loaded file draws the solid colour.
    let none = hdri_look.scene(Camera::Auto, None, None);
    assert_eq!(none.background, Background::Solid([0.0; 3]));
    let on = hdri_look.scene(Camera::Auto, Some(([1.0, 2.0, 3.0], 2.0)), Some(&env));
    assert_eq!(on.background, Background::Hdri(env.clone()));
    assert_eq!(on.sun_brightness, 4.0, "clamped to the slider range");
    assert_eq!(on.point_light.brightness, 1.0);
    assert!(
        (on.point_light.radius - 4.0).abs() < 1e-5,
        "2 x bounds radius 2"
    );
    // The HDRI turns with the sun (owner D4): one yaw for both.
    let turned = v3::Look { sun_yaw: 1.25, ..l }.scene(Camera::Auto, None, None);
    assert_eq!(turned.env_yaw, 1.25);
    assert_eq!(l.scene(Camera::Auto, None, None).env_yaw, 0.0);
}

#[test]
fn view_section_offers_background_and_lights() {
    let mut h = harness(Viewport3d::with_state(V3State::Ready));
    h.run();
    h.get_by_label(sdc_gui::ui::viewport3d::VIEW_MENU).click();
    h.run();
    h.get_by_label("Solid");
    h.get_by_label("HDRI file…");
    h.state_mut().look.sun = 2.5;
    h.state_mut().look.mode = v3::BgMode::Hdri;
    h.run();
    h.get_by_label("Reset view").click();
    h.run();
    assert_eq!(h.state().look, v3::Look::default());
}

/// Note IH4: the background row reads Solid, Gradient, HDRI file…, left to right; Gradient switches the mode and the
/// look's scene then draws the Gradient background.
#[test]
fn the_background_radio_has_three_modes_in_order() {
    use render3d::scene::{Background, Camera};
    let mut h = harness(Viewport3d::with_state(V3State::Ready));
    h.run();
    h.get_by_label(sdc_gui::ui::viewport3d::VIEW_MENU).click();
    h.run();
    let x = |h: &Harness<'_, Viewport3d>, name: &str| h.get_by_label(name).rect().min.x;
    let (solid, gradient, hdri) = (x(&h, "Solid"), x(&h, "Gradient"), x(&h, "HDRI file…"));
    assert!(
        solid < gradient && gradient < hdri,
        "{solid} {gradient} {hdri}"
    );
    assert_eq!(h.state().look.mode, v3::BgMode::Solid, "the default");
    h.get_by_label("Gradient").click();
    h.run();
    assert_eq!(h.state().look.mode, v3::BgMode::Gradient);
    assert_eq!(
        h.state().look.scene(Camera::Auto, None, None).background,
        Background::Gradient
    );
}

/// A flat RGBE `.hdr` of one grey, `w` × `h`.
fn hdr_file(dir: &Path, name: &str, w: usize, h: usize) -> PathBuf {
    let mut b = format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {h} +X {w}\n").into_bytes();
    for _ in 0..w * h {
        b.extend([128, 128, 128, 129]); // 1.0
    }
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    p
}

fn test_env() -> Arc<render3d::hdri::Environment> {
    Arc::new(
        render3d::hdri::Environment::from_image(render3d::hdri::Hdr {
            width: 64,
            height: 32,
            rgb: vec![0.5; 64 * 32 * 3],
        })
        .unwrap(),
    )
}

/// A file dialog that answers the next path of `answers` (None: the user cancels) and counts its openings.
struct Answers(
    std::sync::Mutex<Vec<Option<PathBuf>>>,
    std::sync::atomic::AtomicUsize,
);

impl sdc_gui::model::picker::PickerBackend for Answers {
    fn pick(&self, _: &sdc_gui::model::picker::PickerSpec) -> Option<PathBuf> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.0.lock().unwrap().remove(0)
    }
}

fn answers(a: Vec<Option<PathBuf>>) -> Arc<Answers> {
    Arc::new(Answers(a.into(), 0.into()))
}

/// Polls `v` (picker results, decodes) until `done` holds; the dialog and the decode run on threads.
fn poll_until(v: &mut Viewport3d, what: &str, done: impl Fn(&Viewport3d) -> bool) {
    let t = Instant::now();
    while !done(v) {
        v.poll();
        assert!(t.elapsed() < Duration::from_secs(20), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `poll_until` with the panel drawn meanwhile. Steps, not `run()`: a decode that is out past `SPINNER_DELAY` shows the
/// spinner, which never goes idle.
fn poll_until_h(
    h: &mut Harness<'static, Viewport3d>,
    what: &str,
    done: impl Fn(&Viewport3d) -> bool,
) {
    let t = Instant::now();
    while !done(h.state()) {
        h.step();
        h.state_mut().poll();
        assert!(t.elapsed() < Duration::from_secs(20), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.step();
}

fn open_view_menu(h: &mut Harness<'static, Viewport3d>) {
    h.run();
    h.get_by_label(sdc_gui::ui::viewport3d::VIEW_MENU).click();
    h.run();
}

#[test]
fn the_background_radio_offers_solid_and_hdri_file() {
    let mut h = harness(Viewport3d::with_state(V3State::Ready));
    open_view_menu(&mut h);
    h.get_by_label("Solid");
    h.get_by_label("HDRI file…");
    assert!(h.query_by_label("Studio HDRI").is_none());
    assert!(h.query_all_by_label_contains("Poly Haven").next().is_none());
    assert!(h.query_all_by_label_contains("CC0").next().is_none());
    // Turned on, the help line names the turn, not a credit.
    h.state_mut().look.mode = v3::BgMode::Hdri;
    h.run();
    assert!(h.query_all_by_label_contains("Poly Haven").next().is_none());
}

#[test]
fn choosing_hdri_file_opens_the_picker_and_a_good_file_shows() {
    let dir = tempfile::tempdir().unwrap();
    let (v, cmds) = rendered();
    let backend = answers(vec![Some(hdr_file(dir.path(), "sky.hdr", 128, 64))]);
    v.picker.set_backend(backend.clone());
    let mut h = harness(v);
    // Steps, not `run()`: no thread answers the Render, so the panel stays busy.
    h.run_steps(4);
    h.get_by_label(sdc_gui::ui::viewport3d::VIEW_MENU).click();
    h.run_steps(4);
    h.get_by_label("HDRI file…").click();
    poll_until_h(&mut h, "the file is loaded", |v| v.hdri_file().is_some());
    assert_eq!(backend.1.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(h.state().look.mode, v3::BgMode::Hdri);
    h.run_steps(4);
    h.get_by_label("sky.hdr");
    h.get_by_label("Change…");
    let last = cmds
        .try_iter()
        .filter_map(|c| match c {
            v3::V3Cmd::Render { look, env, .. } => Some((look, env)),
            _ => None,
        })
        .last()
        .expect("a Render after the file loaded");
    assert_eq!(last.0.mode, v3::BgMode::Hdri);
    assert!(last.1.is_some(), "the render carries the environment");
}

#[test]
fn a_second_file_sends_a_new_frame() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (
        hdr_file(dir.path(), "a.hdr", 128, 64),
        hdr_file(dir.path(), "b.hdr", 64, 32),
    );
    let (mut v, cmds) = rendered();
    let env_of = |cmds: &std::sync::mpsc::Receiver<v3::V3Cmd>| match cmds.try_recv() {
        Ok(v3::V3Cmd::Render { env, .. }) => env.expect("Hdri mode carries the environment"),
        Ok(_) => panic!("a Render was expected, got another command"),
        Err(e) => panic!("a Render was expected: {e}"),
    };
    v.load_hdri(a.clone(), true);
    poll_until(&mut v, "file A", |v| v.hdri_file() == Some(a.as_path()));
    v.request_frame(64, 64);
    let first = env_of(&cmds);
    v.request_frame(64, 64);
    assert!(cmds.try_recv().is_err(), "the same file sends nothing");
    v.load_hdri(b.clone(), true);
    poll_until(&mut v, "file B", |v| v.hdri_file() == Some(b.as_path()));
    v.request_frame(64, 64);
    let second = env_of(&cmds);
    assert!(!Arc::ptr_eq(&first, &second), "a new file is a new frame");
    assert_eq!(second.image().width, 64);
}

/// Waits until the `n`th dialog has answered, then takes the answer: the picker is busy until its answer is queued.
fn poll_answer(h: &mut Harness<'static, Viewport3d>, backend: &Answers, n: usize) {
    let t = Instant::now();
    while backend.1.load(std::sync::atomic::Ordering::SeqCst) < n || h.state().picker.busy() {
        assert!(t.elapsed() < Duration::from_secs(20), "no answer {n}");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.state_mut().poll();
}

#[test]
fn a_cancelled_picker_keeps_the_previous_mode() {
    let dir = tempfile::tempdir().unwrap();
    let a = hdr_file(dir.path(), "a.hdr", 128, 64);
    // No file loaded: the radio asks, the user cancels, the background stays Solid.
    let v = Viewport3d::with_state(V3State::Ready);
    let backend = answers(vec![None, None]);
    v.picker.set_backend(backend.clone());
    let mut h = harness(v);
    open_view_menu(&mut h);
    h.get_by_label("HDRI file…").click();
    h.step();
    poll_answer(&mut h, &backend, 1);
    h.run();
    assert_eq!(h.state().look.mode, v3::BgMode::Solid);
    assert!(h.state().hdri_file().is_none());
    // A file loaded and in use: Change… cancelled keeps the file and the mode.
    h.state_mut().load_hdri(a.clone(), true);
    poll_until_h(&mut h, "file A", |v| v.hdri_file().is_some());
    h.run();
    h.get_by_label("Change…").click();
    h.step();
    poll_answer(&mut h, &backend, 2);
    h.run();
    assert_eq!(h.state().look.mode, v3::BgMode::Hdri);
    assert_eq!(h.state().hdri_file(), Some(a.as_path()));
}

#[test]
fn a_refused_file_keeps_the_previous_hdri() {
    let dir = tempfile::tempdir().unwrap();
    let a = hdr_file(dir.path(), "a.hdr", 128, 64);
    let bad = hdr_file(dir.path(), "wide.hdr", 100, 64);
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.picker.set_backend(answers(vec![Some(bad)]));
    v.load_hdri(a.clone(), true);
    poll_until(&mut v, "file A", |v| v.hdri_file().is_some());
    assert_eq!(v.take_accepted_hdri().map(|(p, _)| p), Some(a.clone()));
    let mut h = harness(v);
    open_view_menu(&mut h);
    h.get_by_label("Change…").click();
    poll_until_h(&mut h, "the refusal", |v| v.notice.is_some());
    let notice = h.state().notice.clone().unwrap();
    assert!(
        notice.contains("2:1") && notice.contains("wide.hdr"),
        "{notice}"
    );
    assert_eq!(
        h.state().hdri_file(),
        Some(a.as_path()),
        "the old file stays"
    );
    assert_eq!(h.state().look.mode, v3::BgMode::Hdri);
    assert!(
        h.state_mut().take_accepted_hdri().is_none(),
        "a refused file is not handed to the other panel"
    );
    h.run();
    h.get_by_label("a.hdr");
}

/// Final review: a picked file that lands after a later background action (another background, or Reset view) is
/// kept but does not switch the background over that action.
#[test]
fn a_pick_that_lands_after_another_background_choice_keeps_that_choice() {
    let dir = tempfile::tempdir().unwrap();
    let a = hdr_file(dir.path(), "a.hdr", 128, 64);
    for (action, want) in [
        ("Gradient", v3::BgMode::Gradient),
        ("Reset view", v3::BgMode::Solid),
    ] {
        let mut h = harness(Viewport3d::with_state(V3State::Ready));
        open_view_menu(&mut h);
        // The decode starts as the picker's answer would start it; the user acts before it lands.
        h.state_mut().load_hdri(a.clone(), true);
        // As on a busy machine, where the decode outlasts the spinner's delay. Only `poll` takes the decode.
        h.state_mut()
            .show_spinner(Instant::now() - 2 * v3::SPINNER_DELAY);
        h.get_by_label(action).click();
        h.run_steps(2);
        assert!(h.state().hdri_decoding(), "{action}: the decode is out");
        h.get_by_label("Working");
        poll_until_h(&mut h, "the file is loaded", |v| v.hdri_file().is_some());
        assert_eq!(
            h.state().look.mode,
            want,
            "{action}: the later choice stays"
        );
        assert_eq!(
            h.state().hdri_file(),
            Some(a.as_path()),
            "{action}: the file is kept"
        );
        h.run();
    }
}

/// The saved file keeps its name (and with it the switch-only radio and Change…) while it decodes; a saved file that
/// fails leaves no name behind.
#[test]
fn a_saved_file_keeps_its_name_while_it_decodes() {
    let dir = tempfile::tempdir().unwrap();
    let a = hdr_file(dir.path(), "a.hdr", 128, 64);
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.set_saved_hdri(a.clone());
    v.look.mode = v3::BgMode::Hdri;
    v.decode_saved_hdri();
    assert_eq!(v.hdri_file(), Some(a.as_path()), "named while it decodes");
    assert!(!v.wants_saved_hdri(), "asked once");
    poll_until(&mut v, "decoded", |v| v.hdri_env().is_some());
    assert_eq!(v.hdri_file(), Some(a.as_path()));
    let gone = dir.path().join("gone.hdr");
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.set_saved_hdri(gone.clone());
    v.look.mode = v3::BgMode::Hdri;
    v.decode_saved_hdri();
    assert_eq!(v.hdri_file(), Some(gone.as_path()));
    poll_until(&mut v, "the failure", |v| v.notice.is_some());
    assert_eq!(
        v.hdri_file(),
        None,
        "a failed saved file is not offered again"
    );
    assert!(!v.wants_saved_hdri());
    assert_eq!(v.look.mode, v3::BgMode::Solid);
}

/// A file dialog that stays open until the test drops the sender, then answers "cancel".
struct Held(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

impl sdc_gui::model::picker::PickerBackend for Held {
    fn pick(&self, _: &sdc_gui::model::picker::PickerSpec) -> Option<PathBuf> {
        let _ = self.0.lock().unwrap().recv();
        None
    }
}

/// Final review: with no file loaded, "HDRI file…" needs the dialog, so it is disabled while another one is open;
/// with a file loaded it only switches, and stays available.
#[test]
fn the_hdri_radio_waits_for_a_busy_file_dialog_only_when_it_needs_one() {
    let dir = tempfile::tempdir().unwrap();
    let a = hdr_file(dir.path(), "a.hdr", 128, 64);
    let (release, held) = std::sync::mpsc::channel::<()>();
    let v = Viewport3d::with_state(V3State::Ready);
    v.picker
        .set_backend(Arc::new(Held(std::sync::Mutex::new(held))));
    let mut h = harness(v);
    open_view_menu(&mut h);
    // Another part of the app opens a dialog (the picker is shared).
    let other = sdc_gui::model::picker::Picker::shared();
    let ctx = h.ctx.clone();
    assert!(other.request(
        &ctx,
        sdc_gui::model::picker::PickerPurpose::ScanFolder,
        None,
        sdc_gui::model::picker::PickerSpec::folder(),
    ));
    h.run();
    let radio = |h: &Harness<'static, Viewport3d>| {
        h.get_by_label("HDRI file…").accesskit_node().is_disabled()
    };
    assert!(radio(&h), "no file: it would need the busy dialog");
    h.state_mut().load_hdri(a.clone(), false);
    poll_until_h(&mut h, "the file is loaded", |v| v.hdri_file().is_some());
    h.run();
    assert!(!radio(&h), "a loaded file only switches");
    drop(release);
}

#[test]
fn a_missing_file_with_no_hdri_loaded_drops_to_solid_with_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.look.mode = v3::BgMode::Hdri;
    v.load_hdri(dir.path().join("gone.hdr"), false);
    poll_until(&mut v, "the failure", |v| v.notice.is_some());
    assert_eq!(v.look.mode, v3::BgMode::Solid);
    assert!(v.notice.as_deref().unwrap().contains("gone.hdr"));
    assert!(v.hdri_file().is_none());
}

#[test]
fn work_that_starts_after_idle_does_not_inherit_the_old_spinner_timer() {
    use std::time::{Duration, Instant};
    let mut v = Viewport3d::with_state(V3State::Ready);
    let _cmds = v.attach_test_thread();
    let t0 = Instant::now();
    v.set_features(false);
    assert!(!v.show_spinner(t0));
    assert!(v.show_spinner(t0 + v3::SPINNER_DELAY));
    v.handle(v3::V3Reply::Reconfigured(1));
    // Idle, and nothing drew in between (the viewport was hidden); then new work starts.
    v.poll();
    v.set_features(true);
    assert!(
        !v.show_spinner(t0 + Duration::from_secs(10)),
        "a new piece of work starts its own delay"
    );
}

/// Final review I2: a set-preview reload (`set_content(.., true)`, a new key every push) whose shapes all fail to
/// compile keeps the last frame and lists the errors; new content (keep_view false) still clears.
#[test]
fn a_keep_view_reload_whose_shapes_all_fail_keeps_the_frame_and_lists_the_errors() {
    let (_d, mut v, cmds) = confirmed();
    let id = loaded_parsed(&mut v, &cmds, 1, 1);
    v.request_frame(64, 64);
    let v3::V3Cmd::Render { id: rid, .. } = cmds.try_recv().unwrap() else {
        panic!("render")
    };
    v.handle(v3::V3Reply::Frame {
        frame: Arc::new(v3::Frame {
            width: 64,
            height: 64,
            rgba: vec![9; 64 * 64 * 4],
            id: rid,
        }),
        timing: Default::default(),
    });
    let _ = id;
    let nif = Arc::new(render3d::ParsedNif::default());
    v.set_content(Some(parsed(2, &nif, &[])), true);
    assert!(v.frame.is_some(), "kept while the reload is pending");
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::LoadParsed { id: id2, .. }) = cmds.try_recv() else {
        panic!("reload")
    };
    loaded(
        &mut v,
        id2,
        render3d::LoadReport {
            compile_errors: vec!["a: ps: X3000".into()],
            ..Default::default()
        },
    );
    assert!(v.frame.is_some(), "the old image stays");
    assert_eq!(v.report.as_ref().unwrap().compile_errors.len(), 1);
    // The shapes come back Failed (no draw after a load): a camera change must not render over the kept frame.
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Failed {
        error: "x".into(),
        showing_previous: false,
    })]));
    v.orbit.drag(5.0, 0.0);
    v.request_frame(64, 64);
    assert!(
        cmds.try_recv().is_err(),
        "no Render while the frame is held"
    );
    assert!(v.frame.is_some());
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Drawing)]));
    v.orbit.drag(5.0, 0.0);
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
    // New content (not a reload) that draws nothing clears it.
    v.set_content(Some(parsed(3, &nif, &[])), false);
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::LoadParsed { id: id3, .. }) = cmds.try_recv() else {
        panic!("load")
    };
    loaded(
        &mut v,
        id3,
        render3d::LoadReport {
            compile_errors: vec!["b: ps: X3000".into()],
            ..Default::default()
        },
    );
    assert!(v.frame.is_none());
}

/// Final review M-d: a render error for content replaced since is dropped like the other replies.
#[test]
fn a_render_error_for_replaced_content_is_dropped() {
    let (_d, mut v, cmds) = confirmed();
    let nif = Arc::new(render3d::ParsedNif::default());
    v.set_content(Some(parsed(1, &nif, &[])), false);
    v.request_frame(64, 64);
    let _ = cmds.try_recv();
    // Load pending: nothing is loaded for the error to belong to.
    v.handle(v3::V3Reply::RenderError {
        id: 1,
        message: "old".into(),
    });
    assert!(v.render_error.is_none());
}

// ---- P1-B Task 6: background compiles ----

fn load_with(
    v: &mut Viewport3d,
    cmds: &std::sync::mpsc::Receiver<v3::V3Cmd>,
    key: u64,
    keep: bool,
    shapes: usize,
    pending: usize,
) -> u64 {
    let nif = Arc::new(render3d::ParsedNif::default());
    v.set_content(Some(parsed(key, &nif, &[])), keep);
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::LoadParsed { id, .. }) = cmds.try_recv() else {
        panic!("load")
    };
    loaded(
        v,
        id,
        render3d::LoadReport {
            shapes,
            pending,
            ..Default::default()
        },
    );
    id
}

fn frame_of(id: u64, px: u8) -> Arc<v3::Frame> {
    Arc::new(v3::Frame {
        width: 1,
        height: 1,
        rgba: vec![px; 4],
        id,
    })
}

fn pending(previous: bool) -> ShapeStatus {
    ShapeStatus::Pending {
        showing_previous: previous,
    }
}

/// A first load of an uncached mesh has no drawing shape yet; the camera must still go out so the render
/// thread has something to redraw with when the programs land (03 §1.4).
#[test]
fn a_first_load_with_only_pending_shapes_still_gets_a_camera() {
    let (_d, mut v, cmds) = confirmed();
    load_with(&mut v, &cmds, 1, false, 1, 1);
    v.request_frame(64, 64);
    assert!(
        matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })),
        "report.shapes counts the pending shape"
    );
    v.handle(v3::V3Reply::Shapes(vec![info(pending(false))]));
    v.orbit.drag(5.0, 0.0);
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
}

#[test]
fn pending_shapes_are_busy_so_a_long_compile_shows_the_spinner_and_idle_does_not() {
    use std::time::{Duration, Instant};
    let (_d, mut v, cmds) = confirmed();
    load_with(&mut v, &cmds, 1, false, 1, 1);
    assert!(v.busy(), "report.pending before the first Shapes reply");
    assert_eq!(v.compiling(), 1);
    v.handle(v3::V3Reply::Shapes(vec![info(pending(false))]));
    assert!(v.busy());
    let t0 = Instant::now();
    assert!(!v.show_spinner(t0));
    assert!(!v.show_spinner(t0 + Duration::from_millis(299)));
    assert!(
        v.show_spinner(t0 + v3::SPINNER_DELAY),
        "a compile longer than 300 ms spins"
    );
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Drawing)]));
    assert_eq!(v.compiling(), 0);
    assert!(!v.busy());
    assert!(!v.show_spinner(t0 + Duration::from_secs(5)));
    assert!(!v.poll(), "idle: nothing arrives, nothing to repaint for");
}

#[test]
fn a_dead_render_thread_does_not_leave_pending_shapes_busy() {
    let (_d, mut v, cmds) = confirmed();
    load_with(&mut v, &cmds, 1, false, 1, 1);
    v.handle(v3::V3Reply::Shapes(vec![info(pending(false))]));
    assert!(v.busy());
    v.handle(v3::V3Reply::Failed("gone".into()));
    assert!(!v.busy());
}

/// Note IW6: a failed or panicked render thread is replaced when the selection changes; the same selection stays.
#[test]
fn a_failed_preview_retries_on_the_next_selection() {
    for panicked in [false, true] {
        let mut v = Viewport3d::new();
        let cmds = v.attach_test_thread();
        v.set_mesh(Some(spec(1, false)));
        if panicked {
            v.panic_for_test("boom");
            v.poll();
        } else {
            v.handle(v3::V3Reply::Failed("gone".into()));
        }
        assert!(matches!(v.state, V3State::Error(_)));
        v.set_mesh(Some(spec(1, false)));
        assert!(matches!(v.state, V3State::Error(_)), "same selection");
        let cmds2 = v.attach_test_thread();
        v.set_mesh(Some(spec(2, false)));
        assert!(
            !matches!(v.state, V3State::Error(_)),
            "panicked: {panicked}"
        );
        v.request_frame(64, 64);
        assert!(matches!(cmds2.try_recv(), Ok(v3::V3Cmd::Load { .. })));
        drop(cmds);
    }
}

#[test]
fn a_read_failure_clears_the_previous_mesh() {
    let cache = tempfile::tempdir().unwrap();
    let mut v = real_viewport(cache.path(), MaterialState::builtin_default());
    let mesh = |nif: PathBuf| v3::MeshSpec {
        nif: v3::FileSource::Loose(nif),
        ..spec(1, false)
    };
    v.set_mesh(Some(mesh(PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_DeepGraph_SE.nif"
    )))));
    run_idle(&mut v);
    // 26 of this mesh's 27 shapes draw with the stand-in shader, so stale bounds would show.
    assert!(
        !v.shapes.is_empty() && v.bounds.is_some(),
        "the real mesh loaded"
    );
    v.set_mesh(Some(v3::MeshSpec {
        key: 2,
        ..mesh(PathBuf::from("C:/nope/missing.nif"))
    }));
    v.request_frame(64, 64);
    // `Reconfigured` follows the load's `Loaded` and `Shapes` replies, so idle means both were applied.
    v.set_features(false);
    wait_idle(&mut v);
    assert!(v.bounds.is_none(), "stale bounds");
    assert!(v.shapes.is_empty(), "{:?}", v.shapes);
    assert!(v.report.as_ref().unwrap().errors[0].starts_with("NIF:"));
}

#[test]
fn a_refresh_frame_replaces_the_image_without_touching_the_render_accounting() {
    let (_d, mut v, cmds) = confirmed();
    load_with(&mut v, &cmds, 1, false, 1, 1);
    v.handle(v3::V3Reply::Shapes(vec![info(pending(false))]));
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::Render { id: rid, .. }) = cmds.try_recv() else {
        panic!("render")
    };
    v.handle(v3::V3Reply::Frame {
        frame: frame_of(rid, 1),
        timing: Default::default(),
    });
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Drawing)]));
    v.handle(v3::V3Reply::Refresh {
        frame: frame_of((1 << 62) + 1, 7),
        timing: Default::default(),
    });
    assert_eq!(v.frame.as_ref().unwrap().rgba, vec![7; 4]);
    // A real render sent now is still in flight: the refresh id did not advance render_done.
    v.orbit.drag(5.0, 0.0);
    v.request_frame(64, 64);
    assert!(v.busy());
}

/// A reload whose programs are all new has no old draws to keep (load_parsed discards them): the old image
/// stays until the new content is ready, not replaced by a half-built one.
#[test]
fn a_reload_with_pending_shapes_holds_the_old_image_until_they_all_resolve() {
    let (_d, mut v, cmds) = confirmed();
    load_with(&mut v, &cmds, 1, false, 1, 0);
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Drawing)]));
    v.frame = Some(frame_of(50, 9));
    load_with(&mut v, &cmds, 2, true, 2, 2);
    v.handle(v3::V3Reply::Shapes(vec![
        info(pending(false)),
        info(pending(false)),
    ]));
    assert_eq!(
        v.frame.as_ref().unwrap().rgba,
        vec![9; 4],
        "the old image stays"
    );
    v.orbit.drag(5.0, 0.0);
    v.request_frame(64, 64);
    assert!(cmds.try_recv().is_err(), "no Render over the held image");
    // One shape lands, one still has no program: still held, refreshes ignored.
    v.handle(v3::V3Reply::Shapes(vec![
        info(ShapeStatus::Drawing),
        info(pending(false)),
    ]));
    v.handle(v3::V3Reply::Refresh {
        frame: frame_of((1 << 62) + 1, 7),
        timing: Default::default(),
    });
    assert_eq!(v.frame.as_ref().unwrap().rgba, vec![9; 4]);
    v.request_frame(64, 64);
    assert!(cmds.try_recv().is_err());
    // Everything resolved: released, the camera goes out, refreshes are taken again.
    v.handle(v3::V3Reply::Shapes(vec![
        info(ShapeStatus::Drawing),
        info(ShapeStatus::Drawing),
    ]));
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
    v.handle(v3::V3Reply::Refresh {
        frame: frame_of((1 << 62) + 2, 5),
        timing: Default::default(),
    });
    assert_eq!(v.frame.as_ref().unwrap().rgba, vec![5; 4]);
}

/// An edit's shapes keep their old draw in the renderer, so camera moves keep rendering while it compiles.
#[test]
fn an_edit_waiting_for_its_shader_keeps_the_camera_live_on_the_old_draw() {
    let (_d, mut v, cmds) = confirmed();
    let id = load_with(&mut v, &cmds, 1, false, 1, 0);
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Drawing)]));
    assert!(v.set_material(ShapeId(0), MaterialState::builtin_default()));
    let _ = cmds.try_recv();
    v.handle(v3::V3Reply::MaterialSet {
        content: id,
        result: Ok(EditKind::Permutation),
    });
    v.handle(v3::V3Reply::Shapes(vec![info(pending(true))]));
    v.orbit.drag(10.0, 0.0);
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::Render { id: rid, .. }) = cmds.try_recv() else {
        panic!("render over the old draw")
    };
    v.handle(v3::V3Reply::Frame {
        frame: frame_of(rid, 3),
        timing: Default::default(),
    });
    assert!(v.busy(), "the compile is still running");
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Drawing)]));
    assert!(!v.busy());
}

#[test]
fn dropping_the_viewport_tells_the_render_thread_to_quit() {
    let (_d, v, cmds) = confirmed();
    drop(v);
    assert!(matches!(cmds.try_iter().last(), Some(v3::V3Cmd::Quit)));
}

// ---- P1-B Task 6: a real render thread, the repo stand-in shader, the real pool ----

fn standin_root() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../render3d/tests/fixtures/standin"
    ))
}

fn real_viewport(cache: &Path, material: MaterialState) -> Viewport3d {
    let mut v = Viewport3d::new();
    v.use_shader_folder(standin_root());
    v.cache_dir = Some(cache.to_path_buf());
    v.set_content(
        Some(v3::Content::Builtin {
            key: 1,
            shape: Builtin::Sphere,
            material,
            textures: Arc::new(HashMap::new()),
        }),
        false,
    );
    v
}

/// Drives the UI-thread side until nothing is in flight (the way the app's frames do).
fn run_idle(v: &mut Viewport3d) {
    let t = std::time::Instant::now();
    loop {
        v.poll();
        v.request_frame(64, 64);
        if !v.busy() && !v.shapes.is_empty() {
            return;
        }
        assert!(
            t.elapsed().as_secs() < 60,
            "never went idle: {:?}",
            v.shapes
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_real_load_compiles_in_the_background_then_draws_and_goes_idle() {
    let cache = tempfile::tempdir().unwrap();
    let mut m = MaterialState::builtin_default();
    m.alpha = Some(nif::props::Alpha {
        flags: 0x200,
        threshold: 0,
    }); // DO_ALPHA_TEST: the stand-in's pixel permutation compiles
    let mut v = real_viewport(cache.path(), m);
    run_idle(&mut v);
    assert_eq!(v.shapes[0].status, ShapeStatus::Drawing);
    // The refresh frame follows the Shapes reply on the same queue; wait for the lit image.
    let lit = |v: &Viewport3d| {
        v.frame.as_ref().is_some_and(|f| {
            f.rgba
                .chunks(4)
                .any(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 0)
        })
    };
    let t = std::time::Instant::now();
    while !lit(&v) && t.elapsed().as_secs() < 10 {
        v.poll();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(lit(&v), "the compile-triggered refresh drew the sphere");
    // Idle stays idle: no endless repaints.
    std::thread::sleep(std::time::Duration::from_millis(100));
    v.poll();
    for _ in 0..5 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!v.poll());
        assert!(!v.busy());
    }
}

#[test]
fn a_real_compile_failure_is_listed_and_the_panel_goes_idle() {
    let cache = tempfile::tempdir().unwrap();
    let mut m = MaterialState::builtin_default();
    m.alpha = None; // the stand-in's pixel permutation without DO_ALPHA_TEST does not compile
    let mut v = real_viewport(cache.path(), m);
    run_idle(&mut v);
    assert!(matches!(
        &v.shapes[0].status,
        ShapeStatus::Failed { error, showing_previous: false } if error.starts_with("ps:")
    ));
    assert!(
        v.frame.is_some(),
        "the background frame was shown meanwhile"
    );
    assert!(!v.busy());
}

// ---- P1-B Task 8a: texture swaps ----

#[test]
fn texture_swaps_follow_the_load_re_render_and_report_errors() {
    use render3d::Variant;
    let (_d, mut v, cmds) = confirmed();
    let nif = Arc::new(render3d::ParsedNif::default());
    v.set_content(Some(parsed(1, &nif, &[])), false);
    let p = "textures/a.dds";
    let bytes = Arc::new(vec![1u8, 2, 3]);
    assert!(
        !v.swap_texture(p.into(), bytes.clone(), Variant::Encoded),
        "no load sent yet: the caller pushes the scene instead"
    );
    assert!(!v.set_texture_variant(p.into(), Variant::Encoded));
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::LoadParsed { id, .. }) = cmds.try_recv() else {
        panic!("LoadParsed first (the default load variant is never announced)")
    };
    assert!(v.swap_texture(p.into(), bytes.clone(), Variant::Encoded));
    assert!(v.set_texture_variant(p.into(), Variant::Encoded));
    assert!(matches!(
        cmds.try_recv(),
        Ok(v3::V3Cmd::SwapTexture { path, variant: Variant::Encoded, bytes: b }) if path == p && b == bytes
    ));
    assert!(matches!(
        cmds.try_recv(),
        Ok(v3::V3Cmd::SetTextureVariant { path, variant: Variant::Encoded }) if path == p
    ));
    loaded(
        &mut v,
        id,
        render3d::LoadReport {
            shapes: 1,
            ..Default::default()
        },
    );
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })));
    v.request_frame(64, 64);
    assert!(cmds.try_recv().is_err(), "nothing changed: nothing sent");
    assert!(v.swap_texture(p.into(), bytes, Variant::Source));
    cmds.try_recv().unwrap();
    v.request_frame(64, 64);
    assert!(
        matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { .. })),
        "a swap draws on the next request"
    );
    // A failed swap is listed; a reply for content replaced since is dropped.
    v.handle(v3::V3Reply::TextureSwap {
        content: id,
        path: p.into(),
        result: Err("boom".into()),
    });
    assert_eq!(v.swap_errors, vec!["textures/a.dds: boom".to_string()]);
    v.handle(v3::V3Reply::TextureSwap {
        content: id + 99,
        path: p.into(),
        result: Err("stale".into()),
    });
    assert_eq!(v.swap_errors.len(), 1);
}

#[test]
fn only_parsed_and_builtin_content_takes_swaps_and_the_load_variant_is_announced_once() {
    use render3d::Variant;
    let (_d, mut v, cmds) = confirmed();
    v.set_mesh(Some(spec(1, false)));
    v.request_frame(64, 64);
    cmds.try_recv().unwrap(); // Load
    assert!(!v.swap_texture("textures/a.dds".into(), Arc::new(vec![1]), Variant::Source));
    let nif = Arc::new(render3d::ParsedNif::default());
    v.set_load_variant(Variant::Encoded);
    v.set_content(Some(parsed(2, &nif, &[])), false);
    v.request_frame(64, 64);
    assert!(matches!(
        cmds.try_recv(),
        Ok(v3::V3Cmd::SetLoadVariant(Variant::Encoded))
    ));
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::LoadParsed { .. })));
    // Unchanged for the next load: not announced again.
    v.set_content(Some(parsed(3, &nif, &[])), false);
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::LoadParsed { .. })));
}

/// A real render thread on WARP with the repo stand-in: a swap shows in the next frame and is applied again after
/// a device rebuild (forced by `lose_device_for_test`), which loads the content's own bytes again.
#[test]
fn a_texture_swap_reaches_the_render_thread() {
    use nif::material::MaterialState;
    use render3d::Variant;
    use sdc_gui::model::set_preview::uncompressed_dds;
    const PATH: &str = "textures/ab/t.dds";
    let standin = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../render3d/tests/fixtures/standin"
    ));
    let cache = tempfile::tempdir().unwrap();
    let mut v = Viewport3d::new();
    v.use_shader_folder(standin);
    v.cache_dir = Some(cache.path().to_path_buf());
    let tex = |c: [f32; 4]| {
        uncompressed_dds(
            &[engine::image::Rgba32F {
                width: 1,
                height: 1,
                px: vec![c],
            }],
            false,
            false,
        )
        .unwrap()
    };
    let mut material = MaterialState::builtin_default();
    material.set_slot_raw(0, PATH);
    // DO_ALPHA_TEST: the stand-in refuses the other permutations.
    material.alpha = Some(nif::props::Alpha {
        flags: 0x200,
        threshold: 0,
    });
    let red = v3::FileSource::Memory {
        id: 1,
        bytes: Arc::new(tex([1.0, 0.0, 0.0, 1.0])),
    };
    v.set_content(
        Some(v3::Content::Builtin {
            key: 1,
            shape: render3d::builtin::Builtin::Sphere,
            material,
            textures: Arc::new(HashMap::from([(PATH.to_string(), red)])),
        }),
        false,
    );
    let chan = |v: &Viewport3d, c: usize| -> u64 {
        let f = v.frame.as_ref().expect("a frame");
        f.rgba.chunks(4).map(|p| p[c] as u64).sum()
    };
    // The first frame is blank while the programs compile; the compile-triggered refresh draws the lit one.
    // Frame ids: refresh frames use a private range, so a new frame is one with a different id.
    let wait_for = |v: &mut Viewport3d, c: usize, newer_than: u64| {
        let t = std::time::Instant::now();
        loop {
            v.request_frame(64, 64);
            v.poll();
            let ok = v
                .frame
                .as_ref()
                .is_some_and(|f| f.id != newer_than && chan(v, c) > chan(v, 1 - c) + 1000);
            if ok && !v.busy() {
                break;
            }
            assert!(
                t.elapsed().as_secs() < 60,
                "no frame dominated by channel {c}: {:?} {:?} {:?}",
                v.swap_errors,
                v.frame.as_ref().map(|f| (f.id, chan(v, 0), chan(v, 1))),
                v.render_error
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    wait_for(&mut v, 0, 0);
    assert!(v.render_error.is_none(), "{:?}", v.render_error);
    let green = Arc::new(tex([0.0, 1.0, 0.0, 1.0]));
    let id0 = v.frame.as_ref().unwrap().id;
    assert!(v.swap_texture(PATH.into(), green, Variant::Source));
    wait_for(&mut v, 1, id0);
    assert!(v.swap_errors.is_empty(), "{:?}", v.swap_errors);
    let id1 = v.frame.as_ref().unwrap().id;
    // A lost device: the render thread rebuilds it and loads the content's own (red) bytes again, then replays the
    // swap log. The rebuild's `Loaded` reply refills the report; the frame after it is green again.
    v.report = None;
    v.lose_device_for_test();
    v.orbit.drag(10.0, 0.0);
    wait_for(&mut v, 1, id1);
    assert!(v.report.is_some(), "the device was rebuilt");
}

/// Note KU: places reach the picture, outlast a lost device, and end with their content.
#[test]
fn places_reach_the_render_thread_and_outlast_a_lost_device() {
    let standin = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../render3d/tests/fixtures/standin"
    ));
    let cache = tempfile::tempdir().unwrap();
    let mut v = Viewport3d::new();
    v.use_shader_folder(standin);
    v.cache_dir = Some(cache.path().to_path_buf());
    let mut material = MaterialState::builtin_default();
    // DO_ALPHA_TEST: the stand-in refuses the other permutations.
    material.alpha = Some(nif::props::Alpha {
        flags: 0x200,
        threshold: 0,
    });
    let sphere = |key: u64| v3::Content::Builtin {
        key,
        shape: render3d::builtin::Builtin::Sphere,
        material: material.clone(),
        textures: Arc::default(),
    };
    v.set_content(Some(sphere(1)), false);
    // Drawn as often as it takes; the picture of the last request once nothing waits.
    let settle = |v: &mut Viewport3d| -> Vec<u8> {
        let t = std::time::Instant::now();
        let mut same = 0;
        let mut last: Option<Vec<u8>> = None;
        while same < 5 {
            v.request_frame(64, 64);
            v.poll();
            let now = v.frame.as_ref().map(|f| f.rgba.clone());
            same = match now.is_some() && now == last && !v.busy() {
                true => same + 1,
                false => 0,
            };
            last = now;
            assert!(t.elapsed().as_secs() < 60, "{:?}", v.render_error);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        last.unwrap()
    };
    let rest = settle(&mut v);
    let place = |hidden| render3d::Place {
        id: ShapeId(0),
        world: [
            [1.0, 0.0, 0.0, 0.5],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.3],
        ],
        hidden,
        bones: None,
    };
    assert!(v.set_places(vec![place(false)]));
    let moved = settle(&mut v);
    assert!(moved != rest);
    v.report = None;
    v.lose_device_for_test();
    v.orbit.drag(10.0, 0.0);
    settle(&mut v);
    v.orbit.drag(-10.0, 0.0);
    assert!(settle(&mut v) == moved, "the device was rebuilt");
    assert!(v.report.is_some());
    assert!(v.set_places(vec![place(true)]));
    assert!(settle(&mut v) != moved);
    // They go with their content.
    assert!(v.set_places(vec![place(false)]));
    v.set_content(Some(sphere(2)), true);
    assert!(!v.set_places(vec![place(true)]), "no load sent yet");
    assert!(settle(&mut v) == rest);
}

fn frame_reply(v: &mut Viewport3d, id: u64) {
    v.handle(v3::V3Reply::Frame {
        frame: Arc::new(v3::Frame {
            width: 2,
            height: 2,
            rgba: vec![0; 16],
            id,
        }),
        timing: Default::default(),
    });
}

// ---- P1-C Task 5: the user's CS settings (T-S4b) ----

#[test]
fn the_features_toggle_sends_set_features_and_no_load() {
    let (_d, mut v, cmds) = confirmed();
    let nif = Arc::new(render3d::ParsedNif::default());
    v.set_content(Some(parsed(1, &nif, &[])), false);
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::LoadParsed { id, .. }) = cmds.try_recv() else {
        panic!("LoadParsed")
    };
    loaded(
        &mut v,
        id,
        render3d::LoadReport {
            shapes: 1,
            ..Default::default()
        },
    );
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::Render { id: rid, .. }) = cmds.try_recv() else {
        panic!("render")
    };
    frame_reply(&mut v, rid); // answered, so nothing is in flight before the toggle
    v.set_features(false);
    v.request_frame(64, 64);
    let sent: Vec<v3::V3Cmd> = cmds.try_iter().collect();
    assert_eq!(sent.len(), 1, "only the toggle: no load, no render");
    assert!(matches!(sent[0], v3::V3Cmd::SetFeatures(false)));
    assert_eq!(v.loaded_for_test(), Some(id));
    assert!(v.busy(), "awake until the render thread answers the toggle");
    v.handle(v3::V3Reply::Reconfigured(1));
    assert!(!v.busy());
}

#[test]
fn the_panel_stays_awake_until_the_refresh_after_the_last_shapes_is_read() {
    let (_d, mut v, _cmds) = loaded_mesh();
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Pending {
        showing_previous: true,
    })]));
    // The worker sends the refresh frame, then the final Shapes: read in separate polls.
    assert!(v.busy());
    v.handle(v3::V3Reply::Refresh {
        frame: Arc::new(v3::Frame {
            width: 2,
            height: 2,
            rgba: vec![0; 16],
            id: 1 << 62,
        }),
        timing: Default::default(),
    });
    assert!(v.busy(), "Shapes still unread");
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Drawing)]));
    assert!(!v.busy());
}

#[test]
fn the_off_line_lists_what_the_renderer_leaves_off() {
    assert_eq!(v3::off_line(&[]), None);
    let off = ["DynamicCubemaps", "LODBlending", "ScreenSpaceGI", "NRD"].map(String::from);
    assert_eq!(
        v3::off_line(&off).as_deref(),
        Some("Off in this preview: Dynamic Cubemaps, LOD Blending, Screen Space GI, NRD")
    );
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.handle(v3::V3Reply::OffInPreview(off.to_vec()));
    let mut h = harness(v);
    h.run();
    h.get_by_label_contains("Off in this preview: Dynamic Cubemaps, LOD Blending");
}

/// Note GT4: with all 48 defaults off the line is still one row, and the full list stays the label's text.
#[test]
fn the_off_line_is_one_row_with_the_full_text() {
    let height = |off: Vec<String>| {
        let mut v = Viewport3d::with_state(V3State::Ready);
        v.handle(v3::V3Reply::OffInPreview(off));
        let mut h = harness(v);
        h.run();
        h.get_by_label_contains("Off in this preview")
            .rect()
            .height()
    };
    let all: Vec<String> = render3d::cs_settings::defaults()
        .loaded
        .iter()
        .cloned()
        .collect();
    assert_eq!(all.len(), 48);
    let one = height(vec![all[0].clone()]);
    let many = height(all.clone());
    assert!((many - one).abs() < 1.0, "one row: {one} vs {many}");
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.handle(v3::V3Reply::OffInPreview(all.clone()));
    let mut h = harness(v);
    h.run();
    let last = v3::off_line(&all).unwrap();
    h.get_by_label(&last);
}

// ---- P1-C Task 6: default settings ----

// ---- audit finding 14: recompiles on a loaded mesh ----

fn loaded_mesh() -> (
    tempfile::TempDir,
    Viewport3d,
    std::sync::mpsc::Receiver<v3::V3Cmd>,
) {
    let (d, mut v, cmds) = confirmed();
    v.set_mesh(Some(spec(1, false)));
    v.request_frame(64, 64);
    let Ok(v3::V3Cmd::Load { id, .. }) = cmds.try_recv() else {
        panic!("load")
    };
    loaded(&mut v, id, render3d::LoadReport::default());
    (d, v, cmds)
}

#[test]
fn a_recompile_on_a_loaded_mesh_keeps_the_panel_busy() {
    let (_d, mut v, _cmds) = loaded_mesh();
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Drawing)]));
    assert!(!v.busy());
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Pending {
        showing_previous: true,
    })]));
    assert!(v.busy());
}

#[test]
fn a_failed_recompile_on_a_loaded_mesh_is_listed() {
    let (_d, mut v, _cmds) = loaded_mesh();
    v.handle(v3::V3Reply::Shapes(vec![info(ShapeStatus::Failed {
        error: "X3000".into(),
        showing_previous: true,
    })]));
    let mut h = harness(v);
    h.run();
    h.get_by_label("S: shader failed: X3000 (previous look kept)");
}

#[test]
fn a_late_ack_after_failed_does_not_overcount_reconfigurations() {
    let (_d, mut v, _cmds) = loaded_mesh();
    v.set_features(false);
    assert!(v.busy());
    v.handle(v3::V3Reply::Failed("device".into()));
    v.handle(v3::V3Reply::Reconfigured(1));
    assert!(!v.busy());
    let _new = v.attach_test_thread();
    v.set_features(true);
    assert!(v.busy(), "the next command is waited for again");
    v.handle(v3::V3Reply::Reconfigured(1));
    assert!(!v.busy());
}

// ---- Task 10 (item 12): pan, sun rotation, debug views, magenta missing slots, Copy image

fn target(o: &v3::Orbit, b: Option<([f32; 3], f32)>) -> [f32; 3] {
    match o.camera(b) {
        render3d::scene::Camera::Orbit { target, .. } => target,
        c => panic!("orbit camera wanted, got {c:?}"),
    }
}

#[test]
fn pan_moves_the_target_in_the_view_plane_scaled_by_distance() {
    let b = Some(([1.0, 2.0, 3.0], 2.0));
    let mut o = v3::Orbit::default();
    assert_eq!(target(&o, b), [1.0, 2.0, 3.0]);
    // The default camera sits on +Y looking towards -Y, so its screen right is world -X. A drag to the right moves
    // the model right, so the target goes to the left of the screen: +X.
    o.pan(10.0, 0.0);
    let t = target(&o, b);
    assert!(t[0] > 1.0, "{t:?}");
    assert!(
        (t[1] - 2.0).abs() < 1e-5 && (t[2] - 3.0).abs() < 1e-5,
        "{t:?}"
    );
    // A drag down moves the model down: the target goes up (+Z at this small pitch).
    let mut d = v3::Orbit::default();
    d.pan(0.0, 10.0);
    let up = target(&d, b);
    assert!(up[2] > 3.0, "{up:?}");
    // The offset stays in the view plane: nothing along the view direction.
    let (y, p) = (d.yaw, d.pitch);
    let view = [p.cos() * y.sin(), -p.cos() * y.cos(), p.sin()];
    let dot = (up[0] - 1.0) * view[0] + (up[1] - 2.0) * view[1] + (up[2] - 3.0) * view[2];
    assert!(dot.abs() < 1e-4, "{dot}");
    // Twice as far away, the same drag moves twice as much.
    let mut far = v3::Orbit::default();
    far.zoom(2.0);
    far.pan(10.0, 0.0);
    let (near_dx, far_dx) = (t[0] - 1.0, target(&far, b)[0] - 1.0);
    assert!((far_dx - 2.0 * near_dx).abs() < 1e-4, "{near_dx} {far_dx}");
    // Reset (double-click, Home, Reset view) recentres.
    o.reset();
    assert_eq!(target(&o, b), [1.0, 2.0, 3.0]);
    assert_eq!(o, v3::Orbit::default());
}

#[test]
fn shift_right_drag_turns_the_sun_about_the_vertical() {
    use render3d::scene::Camera;
    let mut l = v3::Look::default();
    let a = l.scene(Camera::Auto, None, None).dir_light.direction;
    l.rotate_sun(std::f32::consts::FRAC_PI_2 / 0.01);
    let b = l.scene(Camera::Auto, None, None).dir_light.direction;
    assert!((a[2] - b[2]).abs() < 1e-5, "the height stays");
    let dot = a[0] * b[0] + a[1] * b[1];
    let len_a = (a[0] * a[0] + a[1] * a[1]).sqrt();
    let len_b = (b[0] * b[0] + b[1] * b[1]).sqrt();
    assert!((len_a - len_b).abs() < 1e-5);
    assert!(dot.abs() < 1e-4, "a quarter turn: {a:?} -> {b:?}");
    // The angle wraps into one turn.
    for _ in 0..10 {
        l.rotate_sun(-300.0);
    }
    assert!(
        (0.0..std::f32::consts::TAU).contains(&l.sun_yaw),
        "{}",
        l.sun_yaw
    );
}

#[test]
fn the_sun_turn_round_trips_through_gui_toml() {
    use sdc_gui::settings::LookSettings;
    let mut l = v3::Look::default();
    l.rotate_sun(123.0);
    let s = LookSettings::of(&l);
    let text = toml::to_string(&s).unwrap();
    assert!(text.contains("sun_yaw"), "{text}");
    let back: LookSettings = toml::from_str(&text).unwrap();
    assert_eq!(v3::Look::from_settings(Some(&back)), l);
    // An old gui.toml without it keeps the default sun.
    let old: LookSettings = toml::from_str("sun = 2.0").unwrap();
    assert_eq!(v3::Look::from_settings(Some(&old)).sun_yaw, 0.0);
}

#[test]
fn the_debug_selector_lists_only_views_the_renderer_can_make() {
    use v3::DebugView;
    // Without render3d's support (no thread yet) only Lit is offered.
    assert_eq!(DebugView::ALL.len(), 6);
    let mut h = harness(Viewport3d::with_state(V3State::Ready));
    h.run();
    h.get_by_label(sdc_gui::ui::viewport3d::VIEW_MENU).click();
    h.run();
    h.get_by_label("Lit");
    for missing in ["Albedo", "Normals", "Roughness", "Metallic", "AO"] {
        assert!(h.query_by_label(missing).is_none(), "{missing} is offered");
    }
    // The menu lists exactly the offered views, and nothing else of the debug set.
    let listed: Vec<DebugView> = DebugView::ALL
        .into_iter()
        .filter(|d| h.query_by_label(d.label()).is_some())
        .collect();
    assert_eq!(listed, h.state().offered());
    assert_eq!(listed, [DebugView::Lit]);
}

#[test]
fn a_debug_view_change_goes_to_the_render_thread_and_waits_for_its_answer() {
    let (mut v, cmds) = rendered();
    v.set_debug(v3::DebugView::Albedo);
    assert!(matches!(
        cmds.try_recv(),
        Ok(v3::V3Cmd::SetDebug(v3::DebugView::Albedo))
    ));
    assert!(v.busy());
    v.handle(v3::V3Reply::Reconfigured(1));
    v.set_debug(v3::DebugView::Albedo);
    assert!(cmds.try_recv().is_err(), "no change, nothing sent");
}

#[test]
fn missing_textures_are_listed_in_magenta_with_show_in_textures() {
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.report = Some(render3d::LoadReport {
        missing_textures: vec!["textures/a.dds".into(), "textures/b.dds".into()],
        ..Default::default()
    });
    v.missing_items = vec![Some("landscape/a.png".into()), None];
    let mut h = harness(v);
    h.run();
    h.get_by_label("Missing texture: textures/a.dds");
    h.get_by_label("Missing texture: textures/b.dds");
    // Only the path in the open folder has the button.
    h.get_by_label("Open in Textures").click();
    h.run();
    assert_eq!(
        h.state().show_in_textures.as_deref(),
        Some("landscape/a.png")
    );
}

#[test]
fn copy_image_puts_the_last_frame_on_the_clipboard() {
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.copy_image(|_, _, _| panic!("no frame yet"));
    assert_eq!(v.status.take().as_deref(), Some("Nothing to copy yet"));
    let rgba: Vec<u8> = (0..8).collect();
    v.frame = Some(std::sync::Arc::new(v3::Frame {
        width: 2,
        height: 1,
        rgba: rgba.clone(),
        id: 1,
    }));
    let mut got = None;
    v.copy_image(|w, h, b| {
        got = Some((w, h, b.to_vec()));
        Ok(())
    });
    assert_eq!(got, Some((2, 1, rgba)));
    assert_eq!(v.status.take().as_deref(), Some("Copied 3D view (2×1)"));
    v.copy_image(|_, _, _| Err("busy".into()));
    assert_eq!(v.status.take().as_deref(), Some("Copy failed: busy"));
}

#[test]
fn copy_button_emits_a_copy_image_command() {
    use eframe::egui::{Color32, OutputCommand};
    // 3×2 and opaque, so a swapped size or a wrong row stride changes what the command holds.
    let rgba: Vec<u8> = (0..6u8).flat_map(|i| [i * 10, 100, 200, 255]).collect();
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.frame = Some(std::sync::Arc::new(v3::Frame {
        width: 3,
        height: 2,
        rgba,
        id: 1,
    }));
    let mut h = harness(v);
    h.run();
    h.get_by_label("Copy image").click();
    h.step();
    let images: Vec<_> = h
        .output()
        .platform_output
        .commands
        .iter()
        .filter_map(|c| match c {
            OutputCommand::CopyImage(i) => Some(i),
            _ => None,
        })
        .collect();
    assert_eq!(images.len(), 1, "one CopyImage command");
    assert_eq!(images[0].size, [3, 2]);
    assert_eq!(images[0].pixels[0], Color32::from_rgb(0, 100, 200));
    assert_eq!(images[0].pixels[5], Color32::from_rgb(50, 100, 200));
    assert_eq!(h.state().status.as_deref(), Some("Copied 3D view (3×2)"));
}

#[test]
fn ctrl_shift_c_emits_one_copy_image_command() {
    use eframe::egui::{Event, Key, Modifiers, OutputCommand};
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.frame = Some(std::sync::Arc::new(v3::Frame {
        width: 3,
        height: 2,
        rgba: vec![200; 24],
        id: 1,
    }));
    let mut h = harness(v);
    h.run();
    // One frame holds the key press: `key_press_modifiers` queues a frame for each event, and the output kept is the
    // last frame's.
    let mods = Modifiers::COMMAND | Modifiers::SHIFT;
    h.input_mut().events.push(Event::Key {
        key: Key::C,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: mods,
    });
    h.step();
    let sizes: Vec<_> = h
        .output()
        .platform_output
        .commands
        .iter()
        .filter_map(|c| match c {
            OutputCommand::CopyImage(i) => Some(i.size),
            _ => None,
        })
        .collect();
    assert_eq!(sizes, [[3, 2]]);
    assert_eq!(h.state().status.as_deref(), Some("Copied 3D view (3×2)"));
}

#[test]
fn the_3d_keys_reset_cycle_and_are_listed() {
    use eframe::egui::Key;
    use sdc_gui::ui::actions::{action, keys_text, Area};
    for (id, keys) in [
        ("3d-reset", "Home"),
        ("3d-debug", "V"),
        ("3d-copy", "Ctrl+Shift+C"),
    ] {
        let a = action(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(a.area, Area::View3d);
        assert_eq!(keys_text(id), keys);
    }
    let (mut v, _cmds) = rendered();
    v.orbit.pan(30.0, 5.0);
    v.handle(v3::V3Reply::DebugSupport(true));
    v.handle(v3::V3Reply::Shapes(vec![shape_info(
        0,
        MaterialState::builtin_default(),
    )]));
    let mut h = harness(v);
    // The shape is still drawing: busy, so it repaints; step instead of run().
    h.run_steps(4);
    h.key_press(Key::Home);
    h.run_steps(4);
    assert_eq!(h.state().orbit, v3::Orbit::default());
    h.key_press(Key::V);
    h.run_steps(4);
    assert_eq!(
        h.state().debug(),
        v3::DebugView::Albedo,
        "Lit, then the next offered"
    );
}

fn shape_info(id: u32, m: MaterialState) -> ShapeInfo {
    ShapeInfo {
        id: ShapeId(id),
        name: format!("s{id}").into(),
        material: m,
        status: ShapeStatus::Drawing,
    }
}

fn pbr() -> MaterialState {
    let mut m = MaterialState::builtin_default();
    m.slsf2 |= nif::material::SLSF2_TRUE_PBR;
    m
}

#[test]
fn offered_views_follow_support_and_the_loaded_materials() {
    use v3::DebugView::*;
    let (mut v, _cmds) = rendered();
    v.handle(v3::V3Reply::Shapes(vec![shape_info(
        0,
        MaterialState::builtin_default(),
    )]));
    assert_eq!(v.offered(), [Lit], "no support reported yet");
    v.handle(v3::V3Reply::DebugSupport(true));
    assert_eq!(
        v.offered(),
        [Lit, Albedo, Normals, Roughness, Ao],
        "non-PBR: no Metallic"
    );
    assert_eq!(v.stand_in(Roughness), Some("1 − specular mask"));
    assert_eq!(v.stand_in(Albedo), None);
    let mut face = MaterialState::builtin_default();
    face.shader_type = 4;
    v.handle(v3::V3Reply::Shapes(vec![shape_info(0, face.clone())]));
    assert!(!v.offered().contains(&Ao), "FaceGen: vertex AO is constant");
    v.handle(v3::V3Reply::Shapes(vec![
        shape_info(0, face),
        shape_info(1, pbr()),
    ]));
    assert_eq!(v.offered().len(), 6, "one PBR shape offers everything");
    assert_eq!(Lit.next(&v.offered()), Albedo);
    assert_eq!(Ao.next(&v.offered()), Lit, "wraps over the offered views");
    assert_eq!(
        Metallic.next(&[Lit, Albedo]),
        Lit,
        "a view not offered goes to the first"
    );
}

#[test]
fn a_load_that_drops_the_current_view_falls_back_to_lit() {
    let (mut v, cmds) = rendered();
    v.handle(v3::V3Reply::DebugSupport(true));
    v.handle(v3::V3Reply::Shapes(vec![shape_info(0, pbr())]));
    v.set_debug(v3::DebugView::Metallic);
    assert!(matches!(
        cmds.try_recv(),
        Ok(v3::V3Cmd::SetDebug(v3::DebugView::Metallic))
    ));
    v.handle(v3::V3Reply::Reconfigured(1));
    v.handle(v3::V3Reply::Shapes(vec![shape_info(
        0,
        MaterialState::builtin_default(),
    )]));
    assert_eq!(v.debug(), v3::DebugView::Lit);
    assert!(matches!(
        cmds.try_recv(),
        Ok(v3::V3Cmd::SetDebug(v3::DebugView::Lit))
    ));
}

#[test]
fn losing_debug_support_falls_back_to_lit_with_a_status_line() {
    let (mut v, cmds) = rendered();
    v.handle(v3::V3Reply::DebugSupport(true));
    v.handle(v3::V3Reply::Shapes(vec![shape_info(0, pbr())]));
    v.set_debug(v3::DebugView::Albedo);
    let _ = cmds.try_recv();
    v.handle(v3::V3Reply::Reconfigured(1));
    // A refused SetDebug.
    v.handle(v3::V3Reply::DebugSupport(false));
    assert_eq!(v.debug(), v3::DebugView::Lit);
    assert_eq!(v.status.as_deref(), Some(v3::DEBUG_UNSUPPORTED));
    assert!(matches!(
        cmds.try_recv(),
        Ok(v3::V3Cmd::SetDebug(v3::DebugView::Lit))
    ));
    assert_eq!(v.offered(), [v3::DebugView::Lit]);
}

#[test]
fn the_view_section_lists_the_offered_views_with_the_stand_in_hover() {
    let (mut v, _cmds) = rendered();
    v.handle(v3::V3Reply::DebugSupport(true));
    v.handle(v3::V3Reply::Shapes(vec![shape_info(
        0,
        MaterialState::builtin_default(),
    )]));
    let mut h = harness(v);
    // The harness size asks for a frame no thread answers: busy, so it repaints; step instead of run().
    h.run_steps(4);
    h.get_by_label(sdc_gui::ui::viewport3d::VIEW_MENU).click();
    h.run_steps(4);
    for offered in ["Lit", "Albedo", "Normals", "Roughness", "AO"] {
        h.get_by_label(offered);
    }
    assert!(h.query_by_label("Metallic").is_none());
    h.get_by_label("Roughness").hover();
    h.run_steps(4);
    h.get_by_label_contains("1 − specular mask");
}

/// Note GJ8: the Debug view selector no longer lists a UV checker; every other view is still there.
#[test]
fn the_debug_view_menu_has_no_uv_checker() {
    let (mut v, _cmds) = rendered();
    v.handle(v3::V3Reply::DebugSupport(true));
    v.handle(v3::V3Reply::Shapes(vec![shape_info(0, pbr())]));
    let mut h = harness(v);
    h.run_steps(4);
    h.get_by_label(sdc_gui::ui::viewport3d::VIEW_MENU).click();
    h.run_steps(4);
    for view in v3::DebugView::ALL {
        h.get_by_label(view.label());
    }
    assert!(h.query_by_label("UV checker").is_none());
    assert_eq!(v3::DebugView::ALL.len(), 6);
}

/// Audit 3 item 3: two panels both count frame ids from 1; each keeps its own texture.
#[test]
fn two_panels_with_the_same_frame_id_keep_their_own_textures() {
    let frame = |c: u8| {
        Some(std::sync::Arc::new(v3::Frame {
            width: 2,
            height: 2,
            rgba: vec![c; 16],
            id: 1,
        }))
    };
    let mut a = Viewport3d::with_state(V3State::Ready);
    a.panel = "meshes";
    a.frame = frame(10);
    let mut b = Viewport3d::with_state(V3State::Ready);
    b.panel = "set_preview";
    b.frame = frame(200);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(400.0, 700.0))
        .build_ui_state(
            |ui, (a, b): &mut (Viewport3d, Viewport3d)| {
                sdc_gui::ui::viewport3d::image(ui, a);
                sdc_gui::ui::viewport3d::image(ui, b);
            },
            (a, b),
        );
    h.run();
    let get = |p| {
        h.ctx.data(|d| {
            d.get_temp::<(u64, eframe::egui::TextureHandle)>(
                sdc_gui::ui::viewport3d::frame_cache_id(p),
            )
        })
    };
    let (ta, tb) = (get("meshes").unwrap().1, get("set_preview").unwrap().1);
    assert_ne!(ta.id(), tb.id());
}

// ---- v2 Phase D, D8: the "Accurate (deferred)" toggle ----

#[test]
fn deferred_toggle_sends_one_command_and_rerenders() {
    let (mut v, cmds) = rendered();
    assert!(v.look.deferred, "on by default");
    let rid = v.render_sent_for_test();
    frame_reply(&mut v, rid); // nothing in flight before the toggle
    assert!(!v.busy());
    v.set_deferred(false);
    let sent: Vec<v3::V3Cmd> = cmds.try_iter().collect();
    assert_eq!(sent.len(), 1, "exactly one command");
    assert!(matches!(sent[0], v3::V3Cmd::SetDeferred(false)));
    assert!(v.busy(), "awake until the render thread answers the toggle");
    v.set_deferred(false);
    assert!(cmds.try_recv().is_err(), "the same value sends nothing");
    v.request_frame(64, 64);
    let sent: Vec<v3::V3Cmd> = cmds.try_iter().collect();
    assert_eq!(sent.len(), 1, "a render, no load");
    match &sent[0] {
        v3::V3Cmd::Render { look, .. } => assert!(!look.deferred),
        _ => panic!("a render, no load"),
    }
    let rid = v.render_sent_for_test();
    frame_reply(&mut v, rid);
    v.handle(v3::V3Reply::Reconfigured(1));
    assert!(!v.busy());
}

/// Step-2 choice: `fake_render_thread` hands `ensure_thread` a channel instead of spawning the render loop, so the
/// real `request_frame → ensure_thread → Load` order is what is checked (`attach_test_thread` stays silent).
#[test]
fn a_saved_deferred_choice_is_sent_before_the_first_load() {
    for on in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut v = Viewport3d::new();
        v.cache_dir = Some(d.path().to_path_buf());
        v.look.deferred = on;
        let cmds = v.fake_render_thread();
        v.set_mesh(Some(spec(1, false)));
        v.request_frame(64, 64);
        let sent: Vec<v3::V3Cmd> = cmds.try_iter().collect();
        if on {
            assert_eq!(sent.len(), 2, "on: SetDeferred, then Load");
            assert!(matches!(sent[0], v3::V3Cmd::SetDeferred(true)));
            assert!(matches!(sent[1], v3::V3Cmd::Load { .. }));
            assert!(v.busy());
        } else {
            assert_eq!(sent.len(), 1, "off: the thread starts forward, Load only");
            assert!(matches!(sent[0], v3::V3Cmd::Load { .. }));
        }
    }
}

#[test]
fn deferred_toggle_is_in_the_view_menu() {
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.look.sun = 3.0;
    v.look.mode = v3::BgMode::Hdri;
    let mut h = harness(v);
    h.run();
    h.get_by_label(sdc_gui::ui::viewport3d::VIEW_MENU).click();
    h.run();
    h.get_by_label(v3::DEFERRED_LABEL).click();
    h.run();
    assert!(!h.state().look.deferred);
    h.get_by_label("Reset view").click();
    h.run();
    assert!(!h.state().look.deferred, "Reset view keeps the toggle");
    assert_eq!(
        h.state().look,
        v3::Look {
            deferred: false,
            ..v3::Look::default()
        }
    );
}

fn alpha_tested() -> MaterialState {
    let mut m = MaterialState::builtin_default();
    m.alpha = Some(nif::props::Alpha {
        flags: 0x200,
        threshold: 0,
    }); // DO_ALPHA_TEST: the stand-in's pixel permutation compiles
    m
}

fn lit(v: &Viewport3d) -> bool {
    v.frame.as_ref().is_some_and(|f| {
        f.rgba
            .chunks(4)
            .any(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 0)
    })
}

fn wait_lit(v: &mut Viewport3d) {
    let t = std::time::Instant::now();
    while !lit(v) && t.elapsed().as_secs() < 10 {
        v.poll();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(lit(v), "a lit frame");
}

/// A viewport on a copy of the stand-in whose `DeferredCompositeCS.hlsl` is `composite` (None: the stand-in's).
fn standin_copy(composite: Option<&str>) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    for f in ["Lighting.hlsl", "DeferredCompositeCS.hlsl"] {
        std::fs::copy(standin_root().join(f), d.path().join(f)).unwrap();
    }
    if let Some(c) = composite {
        std::fs::write(d.path().join("DeferredCompositeCS.hlsl"), c).unwrap();
    }
    d
}

fn viewport_on(shaders: &Path, cache: &Path) -> Viewport3d {
    let mut v = Viewport3d::new();
    v.use_shader_folder(shaders.to_path_buf());
    v.cache_dir = Some(cache.to_path_buf());
    v.set_content(
        Some(v3::Content::Builtin {
            key: 1,
            shape: Builtin::Sphere,
            material: alpha_tested(),
            textures: Arc::new(HashMap::new()),
        }),
        false,
    );
    v
}

const DEFERRED_NOTICE: &str = "Deferred preview unavailable: ";

#[test]
fn deferred_falls_back_and_shows_the_notice() {
    // No composite file at first: a missing file is not memoised, so a later retry reads the folder again.
    let shaders = standin_copy(None);
    std::fs::remove_file(shaders.path().join("DeferredCompositeCS.hlsl")).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut v = viewport_on(shaders.path(), cache.path());
    assert!(v.look.deferred);
    run_idle(&mut v);
    let notice = v.notice.clone().expect("the fallback notice");
    assert!(notice.starts_with(DEFERRED_NOTICE), "{notice}");
    assert_eq!(v.shapes[0].status, ShapeStatus::Drawing);
    wait_lit(&mut v);
    assert!(v.look.deferred, "D-P30: the preference stays");
    // D-P36: a features change retries deferred and fails the same way; the same failure is not told twice.
    v.notice = None;
    v.set_features(false);
    run_idle(&mut v);
    assert_eq!(v.notice, None, "the same failure after a features change");
    v.set_features(true);
    run_idle(&mut v);
    assert_eq!(v.notice, None, "and when they come back");
    // D-P33: turning it off says nothing new; turning it on again reports the failure again.
    v.notice = None;
    v.set_deferred(false);
    run_idle(&mut v);
    assert_eq!(v.notice, None, "no notice when the toggle turns off");
    v.set_deferred(true);
    run_idle(&mut v);
    let again = v.notice.clone().expect("the notice is back");
    assert!(again.starts_with(DEFERRED_NOTICE), "{again}");
    // D-P36: the retry really runs. The composite now exists but is broken, so it fails differently; only a retried
    // deferred can tell it.
    std::fs::write(
        shaders.path().join("DeferredCompositeCS.hlsl"),
        "this is not hlsl",
    )
    .unwrap();
    v.notice = None;
    v.set_features(false);
    run_idle(&mut v);
    let retried = v.notice.clone().expect("the retry failed anew and said so");
    assert!(retried.starts_with(DEFERRED_NOTICE), "{retried}");
    assert_ne!(retried, again, "a new failure, so a new notice");
    let again = retried;
    let mut h = harness(v);
    h.run_steps(4);
    h.get_by_label(&again);
}

#[test]
fn deferred_on_with_the_standin_draws_and_goes_idle() {
    let shaders = standin_copy(None);
    let cache = tempfile::tempdir().unwrap();
    let mut v = viewport_on(shaders.path(), cache.path());
    run_idle(&mut v);
    assert_eq!(v.notice, None);
    assert_eq!(v.shapes[0].status, ShapeStatus::Drawing);
    wait_lit(&mut v);
    v.report = None;
    let before = v.frame.as_ref().unwrap().id;
    v.set_deferred(false);
    run_idle(&mut v);
    let t = std::time::Instant::now();
    while v.frame.as_ref().unwrap().id == before && t.elapsed().as_secs() < 10 {
        v.poll();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_ne!(v.frame.as_ref().unwrap().id, before, "re-rendered");
    assert!(lit(&v));
    assert_eq!(v.notice, None);
    assert!(
        v.report.is_none(),
        "no Loaded reply: nothing was loaded again"
    );
}

// ---- v2 B3: the animation clock ----

#[test]
fn the_clock_wraps_clamps_and_caps_dt() {
    let mut v = Viewport3d::with_state(V3State::Ready);
    assert!(!v.tick(0.1), "no clock");
    v.clock = Some(v3::Clock::new((1.0, 2.0)));
    assert!(!v.tick(0.1), "paused");
    v.clock.as_mut().unwrap().play();
    assert!(v.tick(1.0));
    assert!(
        (v.clock.unwrap().t - (1.0 + v3::Clock::MAX_DT)).abs() < 1e-5,
        "one frame advances at most MAX_DT"
    );
    let c = v.clock.as_mut().unwrap();
    c.t = 1.99;
    c.rate = 2.0;
    v.tick(0.01);
    assert!(
        (v.clock.unwrap().t - 1.01).abs() < 1e-5,
        "looping wraps: {:?}",
        v.clock
    );
    let c = v.clock.as_mut().unwrap();
    c.looping = false;
    c.t = 1.99;
    v.tick(0.01);
    assert_eq!(
        (v.clock.unwrap().t, v.clock.unwrap().playing),
        (2.0, false),
        "stops at the end"
    );
    v.clock.as_mut().unwrap().play();
    assert_eq!(v.clock.unwrap().t, 1.0, "Play at the end starts again");
    v.clock.as_mut().unwrap().scrub(9.0);
    assert_eq!(
        (v.clock.unwrap().t, v.clock.unwrap().playing),
        (2.0, false),
        "scrub clamps and pauses"
    );
    v.clock.as_mut().unwrap().play();
    assert!(
        !v.busy(),
        "a playing clock alone is not work in flight (F6: the app may sleep)"
    );
}

#[test]
fn the_clock_time_joins_the_render_dedupe() {
    let (mut v, cmds) = rendered();
    v.clock = Some(v3::Clock::new((0.0, 1.0)));
    v.request_frame(64, 64);
    assert!(
        matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { time, .. }) if time == 0.0),
        "1.0 → 0.0 is a change"
    );
    v.request_frame(64, 64);
    assert!(cmds.try_recv().is_err(), "same time: nothing sent");
    v.clock.as_mut().unwrap().scrub(0.5);
    v.request_frame(64, 64);
    assert!(matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { time, .. }) if time == 0.5));
    assert!(cmds.try_recv().is_err(), "exactly one command");
    v.clock = None;
    v.request_frame(64, 64);
    assert!(
        matches!(cmds.try_recv(), Ok(v3::V3Cmd::Render { time, .. }) if time == 1.0),
        "no clock: 1.0"
    );
}

#[test]
fn orbit_pitch_stays_below_the_up_switch() {
    let mut o = v3::Orbit::default();
    for _ in 0..500 {
        o.drag(0.0, 10.0);
    }
    assert!((1.5..0.999f32.asin()).contains(&o.pitch), "{}", o.pitch);
    for _ in 0..500 {
        o.drag(0.0, -10.0);
    }
    assert!((-0.999f32.asin()..-1.5).contains(&o.pitch), "{}", o.pitch);
}

// ---- Note GT4: the preview compiles the bundled tree and never looks for the user's CS ----

/// The panel has no locate controls: no "Shader folder" button, no "not found" line, no moved/updated popup.
#[test]
fn the_preview_has_no_locate_controls() {
    let mut h = harness(Viewport3d::with_state(V3State::Ready));
    h.run();
    h.get_by_label("Community Shaders features");
    for gone in [
        "Shader folder",
        "Choose folder",
        "not found",
        "Use new",
        "Keep old",
        "Looking for",
        "moved/updated",
    ] {
        assert!(
            h.query_by_label_contains(gone).is_none(),
            "{gone} is still offered"
        );
    }
}

/// A shader that does not compile is listed in the panel, and nothing about a missing CS replaces it.
#[test]
fn a_compile_error_is_still_shown() {
    let cache = tempfile::tempdir().unwrap();
    let mut m = MaterialState::builtin_default();
    m.alpha = None; // the stand-in's pixel permutation without DO_ALPHA_TEST does not compile
    let mut v = real_viewport(cache.path(), m);
    run_idle(&mut v);
    assert!(matches!(
        &v.shapes[0].status,
        ShapeStatus::Failed { error, .. } if error.starts_with("ps:")
    ));
    v.nif_view = true; // the Meshes panel lists a shape's failure; the set preview lists its own
    let mut h = harness(v);
    h.run_steps(4);
    h.get_by_label_contains("shader failed: ps:");
    assert!(h.query_by_label_contains("not found").is_none());
}

/// A missing archive is tried once per reader, however many NIFs name it (it was pinned beside the UV reads).
#[test]
fn a_reader_opens_each_archive_once() {
    let r = v3::FileReader::default();
    let bsa = |n: &str| v3::FileSource::Bsa {
        archive: "Z:/missing/Meshes.bsa".into(),
        norm: n.into(),
    };
    assert!(r.read(&bsa("meshes/a.nif")).is_err());
    assert!(r.read(&bsa("meshes/b.nif")).is_err());
    assert_eq!(r.archives(), 1);
}

/// Note KH1: every problem line and the software renderer's note are readable in both themes.
#[test]
fn the_3d_views_lines_are_readable_in_both_themes() {
    for theme in [eframe::egui::Theme::Dark, eframe::egui::Theme::Light] {
        let mut v = Viewport3d::with_state(V3State::Error("no adapter".into()));
        v.notice = Some("The renderer was restarted".into());
        v.render_error = Some("device lost".into());
        v.adapter = Some(("Basic Render Driver".into(), true));
        v.report = Some(render3d::LoadReport {
            shapes: 1,
            missing_textures: vec!["textures/a/b.dds".into()],
            compile_errors: vec!["Body: ps: X3000".into()],
            errors: vec!["bad block".into()],
            ..Default::default()
        });
        let mut h = harness(v);
        h.ctx.set_theme(theme);
        h.run_steps(4);
        for line in [
            "The renderer was restarted",
            "no adapter",
            "Render error: device lost",
            "Compile error: Body: ps: X3000",
            "Error: bad block",
            "Missing texture: textures/a/b.dds",
        ] {
            h.get_by_label(line);
        }
        h.get_by_label_contains("(software renderer)");
        crate::support::readable::assert_readable(&h, 8, &format!("{theme:?}"));
        // Alone, so that the list's height does not hide it.
        let v = h.state_mut();
        v.render_error = None;
        v.report = Some(render3d::LoadReport {
            shapes: 1,
            missing_textures: vec!["textures/a/b.dds".into()],
            ..Default::default()
        });
        h.run_steps(4);
        h.get_by_label("Missing texture: textures/a/b.dds");
        crate::support::readable::assert_readable(&h, 5, &format!("{theme:?}, missing"));
    }
}

/// F40: a features change after a new load draws nothing until a Render for that content arrives.
#[test]
fn a_new_model_is_never_drawn_with_the_old_camera() {
    let cache = tempfile::tempdir().unwrap();
    let mut v = real_viewport(cache.path(), MaterialState::builtin_default());
    run_idle(&mut v);
    assert!(v.frame.is_some(), "premise: a camera was drawn with");
    v.set_content(
        Some(v3::Content::Builtin {
            key: 2,
            shape: Builtin::Sphere,
            material: MaterialState::builtin_default(),
            textures: Arc::new(HashMap::new()),
        }),
        false,
    );
    v.request_frame(64, 64); // sends the load
    v.set_features(false);
    let t = std::time::Instant::now();
    while t.elapsed().as_secs() < 5 && v.frame.is_none() {
        v.poll(); // no Render is asked for
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(v.loaded_for_test().is_some(), "premise: loaded");
    assert!(
        v.frame.is_none(),
        "drawn with a camera nobody sent for this model"
    );
}

/// The list of problems stops at its limit and says how many it left out.
#[test]
fn a_cut_problem_list_says_how_much_is_left() {
    let mut v = Viewport3d::with_state(V3State::Ready);
    let many = |n: usize, t: &str| (0..n).map(|i| format!("{t}{i}")).collect::<Vec<_>>();
    v.report = Some(render3d::LoadReport {
        missing_textures: many(60, "textures/a"),
        errors: many(57, "e"),
        compile_errors: many(50, "c"),
        ..Default::default()
    });
    let mut h = harness(v);
    h.run();
    h.get_by_label("and 10 more missing textures");
    h.get_by_label("and 7 more errors");
    assert!(h.query_by_label_contains("more compile error").is_none());
    let mut v = Viewport3d::with_state(V3State::Ready);
    v.report = Some(render3d::LoadReport {
        errors: many(51, "e"),
        ..Default::default()
    });
    let mut h = harness(v);
    h.run();
    h.get_by_label("and 1 more error");
}

/// The 3D view says why an archive does not open.
#[test]
fn an_archive_that_does_not_open_says_why() {
    let d = tempfile::tempdir().unwrap();
    let archive = d.path().join("cut.bsa");
    std::fs::write(&archive, b"BSA\0").unwrap();
    let why = v3::read_file(&v3::FileSource::Bsa {
        archive: archive.clone(),
        norm: "meshes/x.nif".into(),
    })
    .unwrap_err();
    let cause = vfs::bsa::Bsa::open(&archive).err().unwrap().to_string();
    assert_eq!(
        why,
        format!("{}: cannot open the archive: {cause}", archive.display())
    );
}

/// A layer texture that cannot be read gives the reason, not only "not in the load order".
#[test]
fn a_layer_texture_that_cannot_be_read_gives_the_reason() {
    use nif::material::MaterialState;
    let d = tempfile::tempdir().unwrap();
    let gone = d.path().join("projecteddiffuse.dds");
    let mut v = Viewport3d::new();
    v.use_shader_folder(PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../render3d/tests/fixtures/standin"
    )));
    v.cache_dir = Some(d.path().to_path_buf());
    v.set_content(
        Some(v3::Content::Builtin {
            key: 1,
            shape: render3d::builtin::Builtin::Sphere,
            material: MaterialState::builtin_default(),
            textures: Arc::new(HashMap::from([(
                "textures/effects/projecteddiffuse.dds".to_string(),
                v3::FileSource::Loose(gone),
            )])),
        }),
        false,
    );
    v.request_frame(64, 64);
    v.set_projected_layer(Some(render3d::material::ProjectedLayer {
        falloff_scale: 0.2,
        falloff_bias: 0.0,
        noise_uv_scale: 1.0,
        material_uv_scale: None,
        detail_uv_scale: None,
        colour: [1.0; 3],
        base_color_scale: [1.0; 3],
        roughness: 1.0,
        specular_level: 0.04,
        glint: None,
    }));
    poll_until(&mut v, "a notice", |v| v.notice.is_some());
    let notice = v.notice.clone().unwrap();
    assert!(notice.contains("projecteddiffuse.dds: "), "{notice}");
}
