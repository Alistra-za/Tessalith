//! Helper textures Task 4 (Note DY10-DY12): a helper fills its target's alpha before the target is analysed, and the
//! run writes that alpha.
use engine::api::*;
use engine::config::*;
use engine::dds::read_dds;
use engine::decode::decode_level_rgba;
use engine::events::*;
use engine::helper::apply_fill;
use engine::load::load_image;
use engine::overrides::parse_set;
use engine::policy::*;
use image::{ImageBuffer, Luma, Rgb, Rgba};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const N: u32 = 64;

fn at(d: &Path, name: &str) -> PathBuf {
    let p = d.join("in/textures/a").join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    p
}

fn rgb(d: &Path, name: &str) {
    ImageBuffer::from_fn(N, N, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 90]))
        .save(at(d, name))
        .unwrap();
}

/// 16 px squares (whole BC blocks) of `lo` and `hi`.
fn checker_value(x: u32, y: u32, lo: u8, hi: u8) -> u8 {
    if (x / 16 + y / 16).is_multiple_of(2) {
        hi
    } else {
        lo
    }
}

fn checker(d: &Path, name: &str, lo: u8, hi: u8) {
    ImageBuffer::from_fn(N, N, |x, y| Luma([checker_value(x, y, lo, hi)]))
        .save(at(d, name))
        .unwrap();
}

/// RGBA with an alpha ramp along x.
fn rgba_ramp(d: &Path, name: &str) {
    ImageBuffer::from_fn(N, N, |x, y| Rgba([(y * 4) as u8, 60, 90, (x * 4) as u8]))
        .save(at(d, name))
        .unwrap();
}

fn toml(d: &Path, text: &str) {
    std::fs::write(d.join("in/sdc.toml"), text).unwrap();
}

fn req(d: &Path, target: Target, sets: &[&str]) -> BatchRequest {
    let mut r = BatchRequest::new(vec![d.join("in")], d.join("out"), target);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    r
}

#[path = "common/plan_events.rs"]
mod plan_events;
use plan_events::plan_events as plan_of;

fn plan(d: &Path, target: Target, sets: &[&str]) -> Plan {
    plan_of(req(d, target, sets)).0
}

fn run(p: Plan) -> (BatchSummary, Vec<EngineEvent>) {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "helper-fill");
    let s = Engine::new()
        .unwrap()
        .run(p, &rep, &CancelToken::default())
        .unwrap();
    (s, sink.take())
}

fn job<'a>(p: &'a Plan, input: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.pack.is_none() && j.input.file_name().is_some_and(|n| n == input))
        .unwrap_or_else(|| panic!("no job for {input}: {:#?}", p.jobs))
}

fn out(d: &Path, name: &str) -> PathBuf {
    d.join("out/textures/a").join(name)
}

/// Mip 0 of a written DDS: its format and every texel's alpha code.
fn alpha(d: &Path, name: &str) -> (engine::dds::DdsPixelFormat, Vec<u8>) {
    let bytes = std::fs::read(out(d, name)).unwrap();
    let f = read_dds(&bytes).unwrap();
    let (w, h, r) = f.surfaces()[0].clone();
    let px = decode_level_rgba(f.format, w, h, &f.data[r]).unwrap();
    (
        f.format,
        px.iter().map(|p| (p[3] * 255.0).round() as u8).collect(),
    )
}

fn assert_codes(got: &[u8], want: impl Fn(u32, u32) -> u8) {
    for (i, &g) in got.iter().enumerate() {
        let (x, y) = (i as u32 % N, i as u32 / N);
        let w = want(x, y);
        assert!(g.abs_diff(w) <= 1, "texel ({x}, {y}): alpha {g}, want {w}");
    }
}

const DIFFUSE: &str = "file:**/x.png.subtype=diffuse";

#[test]
fn opacity_fills_bc1_diffuse_and_moves_it_to_an_alpha_format() {
    // A project rule makes every alpha-less file BC1, so the format follows the analysed alpha.
    const BC1_RULE: &str =
        "[[rules]]\nmatch = { alpha = \"none\" }\noverrides = { format = \"bc1\" }\n";
    let bare = tempfile::tempdir().unwrap();
    rgb(bare.path(), "x.png");
    toml(bare.path(), BC1_RULE);
    let (s, _) = run(plan(bare.path(), Target::Cs, &[DIFFUSE]));
    assert_eq!(s.converted, 1);
    let (f, _) = alpha(bare.path(), "x.dds");
    assert!(
        matches!(f, engine::dds::DdsPixelFormat::Bc1 { .. }),
        "{f:?}"
    );

    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 0, 255);
    toml(d.path(), BC1_RULE);
    let p = plan(d.path(), Target::Cs, &[DIFFUSE, "alpha.policy=blend"]);
    let j = job(&p, "x.png");
    assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
    let fill = j.fill.as_ref().expect("x.png takes the fill");
    assert!(fill.source.path.ends_with("x_opacity.png"));
    assert!(fill.source.stamp.is_some());
    assert!(!fill.assigned);
    assert_eq!(
        j.provenance["fill.a"].to_string(),
        "source:x_opacity.png:R",
        "{:?}",
        j.provenance
    );
    assert!(p.jobs.iter().all(|j| !j.input.ends_with("x_opacity.png")));
    let (_, ev) = run(p);
    let (f, a) = alpha(d.path(), "x.dds");
    assert!(
        !matches!(f, engine::dds::DdsPixelFormat::Bc1 { .. }),
        "{f:?}"
    );
    assert_codes(&a, |x, y| checker_value(x, y, 0, 255));
    assert!(!out(d.path(), "x_opacity.dds").exists());
    let skip = ev
        .iter()
        .find(|e| {
            e.path
                .as_deref()
                .is_some_and(|p| p.ends_with("/x_opacity.png"))
        })
        .expect("x_opacity.png has a terminal event");
    match &skip.kind {
        EventKind::FileSkipped {
            kind: SkipKind::PackedSource,
            reason,
            ..
        } => assert!(
            reason.starts_with("filled into ") && reason.ends_with("/out/textures/a/x.dds"),
            "{reason}"
        ),
        k => panic!("{k:?}"),
    }
}

#[test]
fn fill_runs_before_alpha_policy() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    // Near-binary: every code is <= 5 or >= 250.
    checker(d.path(), "x_opacity.png", 3, 252);
    // The source alone has no alpha (`remove` by analysis); the filled image's analysis proposes `cutout`.
    let p = plan(d.path(), Target::Cs, &[DIFFUSE]);
    let j = job(&p, "x.png");
    assert!(j.fill.is_some());
    match &j.status {
        JobStatus::Unresolved { reasons, .. } => assert!(
            reasons.iter().any(|r| r.contains("proposed Cutout")),
            "{reasons:?}"
        ),
        s => panic!("{s:?}"),
    }
    let p = plan(d.path(), Target::Cs, &[DIFFUSE, "alpha.policy=cutout"]);
    let j = job(&p, "x.png");
    assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Cutout);
    assert!(j.profile.coverage_enabled());
    // Without the helper the same file's alpha is removed by analysis.
    toml(
        d.path(),
        "[files.\"textures/a/x_opacity\"]\nhelper.role = \"none\"\n",
    );
    let p = plan(d.path(), Target::Cs, &[DIFFUSE]);
    let j = job(&p, "x.png");
    assert!(j.fill.is_none());
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Remove);
}

/// Note FM31 (supersedes DY's uncached filled analysis): a re-plan of unchanged files loads nothing at the fill step,
/// and a changed target or helper loads again.
#[test]
fn filled_analysis_loads_once_across_replans() {
    use engine::session::Session;
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 3, 252);
    let s = Session::new().unwrap();
    let replan = || {
        s.plan_and_keep(
            req(d.path(), Target::Cs, &[DIFFUSE]),
            &Reporter::new(Arc::new(NullSink), "fill-cache"),
            &CancelToken::default(),
        )
        .unwrap()
    };
    let first = replan();
    assert!(job(&first, "x.png").fill.is_some());
    // Pass 1 loads the target and the helper; the fill step loads and fills the target once (two decodes).
    let loads = s.cache().loads();
    assert_eq!(loads, 4);
    for _ in 0..2 {
        let again = replan();
        assert_eq!(s.cache().loads(), loads, "no file changed: nothing loads");
        let (a, b) = (job(&first, "x.png"), job(&again, "x.png"));
        assert_eq!(
            serde_json::to_string(&(&a.profile, &a.status, &a.fill)).unwrap(),
            serde_json::to_string(&(&b.profile, &b.status, &b.fill)).unwrap(),
            "the cached analysis resolves as the loaded one did"
        );
    }
    // A changed helper (a different size is a different stamp): pass 1 reloads it, the fill step loads both again.
    ImageBuffer::from_fn(N, N, |_, _| Luma([128u8]))
        .save(at(d.path(), "x_opacity.png"))
        .unwrap();
    replan();
    assert_eq!(s.cache().loads(), loads + 3, "a changed helper reloads");
    let loads = s.cache().loads();
    replan();
    assert_eq!(s.cache().loads(), loads, "and is cached again");
    // A changed target, the same.
    ImageBuffer::from_fn(N, N, |_, _| Rgb([9u8, 9, 9]))
        .save(at(d.path(), "x.png"))
        .unwrap();
    replan();
    assert_eq!(s.cache().loads(), loads + 3, "a changed target reloads");
}

/// Note FM31: the checks read `AnalysisCache::analysis`, so a filled job answers with the filled image's analysis (FM31).
#[test]
fn a_filled_job_reads_the_filled_analysis() {
    use engine::presets::AlphaContent;
    use engine::session::Session;
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 3, 252);
    let s = Session::new().unwrap();
    let p = s
        .plan_and_keep(
            req(d.path(), Target::Cs, &[DIFFUSE]),
            &Reporter::new(Arc::new(NullSink), "fill-analysis"),
            &CancelToken::default(),
        )
        .unwrap();
    let j = job(&p, "x.png");
    assert!(j.fill.is_some());
    let filled = s.cache().analysis(j).expect("the filled entry");
    assert_ne!(filled.alpha, AlphaContent::None);
    let mut plain = j.clone();
    plain.fill = None;
    assert_eq!(
        s.cache().analysis(&plain).unwrap().alpha,
        AlphaContent::None
    );
}

/// Final review I1: a raw map the user typed to convert alone (`[files] subtype`, no `helper.*`) fills nothing.
#[test]
fn raw_map_typed_to_convert_alone_fills_nothing() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 0, 255);
    toml(
        d.path(),
        "[files.\"textures/a/x_opacity.png\"]\nsubtype = \"diffuse\"\n",
    );
    let (p, plan_ev) = plan_of(req(d.path(), Target::Cs, &[DIFFUSE, "alpha.policy=blend"]));
    assert!(
        job(&p, "x.png").fill.is_none(),
        "{:#?}",
        job(&p, "x.png").fill
    );
    assert_eq!(
        job(&p, "x_opacity.png").profile.subtype,
        Subtype::Diffuse,
        "converted alone"
    );
    let (_, run_ev) = run(p);
    let t = terminal(plan_ev.iter().chain(&run_ev), "x_opacity.png");
    assert!(t.iter().all(|k| !filled_into(k, "/x.dds")), "{t:?}");
}

const OPACITY_ASSIGNED: &str = "[files.\"textures/a/x_opacity\"]\nhelper.fills = [\"diffuse.a\"]\n";
const RGBA8: [&str; 3] = [DIFFUSE, "alpha.policy=blend", "format=rgba8"];

#[test]
fn assigned_opacity_replaces_varying_alpha() {
    let d = tempfile::tempdir().unwrap();
    rgba_ramp(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 0, 255);
    toml(d.path(), OPACITY_ASSIGNED);
    let p = plan(d.path(), Target::Cs, &RGBA8);
    let j = job(&p, "x.png");
    assert!(j.fill.as_ref().is_some_and(|f| f.assigned));
    run(p);
    assert_codes(&alpha(d.path(), "x.dds").1, |x, y| {
        checker_value(x, y, 0, 255)
    });
}

#[test]
fn suggested_opacity_leaves_varying_alpha() {
    let d = tempfile::tempdir().unwrap();
    rgba_ramp(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 0, 255);
    let p = plan(d.path(), Target::Cs, &RGBA8);
    assert!(job(&p, "x.png").fill.is_none());
    run(p);
    assert_codes(&alpha(d.path(), "x.dds").1, |x, _| (x * 4) as u8);
}

#[test]
fn specular_fills_vanilla_n_alpha() {
    let d = tempfile::tempdir().unwrap();
    ImageBuffer::from_fn(N, N, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 255]))
        .save(at(d.path(), "x_n.png"))
        .unwrap();
    checker(d.path(), "x_spec.png", 40, 200);
    let p = plan(d.path(), Target::Vanilla, &["format=rgba8"]);
    let j = job(&p, "x_n.png");
    assert!(j.fill.is_some(), "{:#?}", p.jobs);
    assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
    run(p);
    assert_codes(&alpha(d.path(), "x_n.dds").1, |x, y| {
        checker_value(x, y, 40, 200)
    });
    assert!(!out(d.path(), "x_spec.dds").exists());
}

#[test]
fn inverted_luma_read() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    let px = |x: u32, y: u32| [(x * 4) as u8, (y * 4) as u8, 200u8];
    ImageBuffer::from_fn(N, N, |x, y| Rgb(px(x, y)))
        .save(at(d.path(), "x_opacity.png"))
        .unwrap();
    toml(
        d.path(),
        "[files.\"textures/a/x_opacity\"]\nhelper.read = \"luma\"\nhelper.invert = true\n",
    );
    let p = plan(d.path(), Target::Cs, &RGBA8);
    let j = job(&p, "x.png");
    assert_eq!(
        j.provenance["fill.a"].to_string(),
        "source:1-x_opacity.png:luma",
        "{:?}",
        j.provenance
    );
    run(p);
    assert_codes(&alpha(d.path(), "x.dds").1, |x, y| {
        let [r, g, b] = px(x, y).map(|c| f32::from(c) / 255.0);
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        ((1.0 - luma) * 255.0).round() as u8
    });
}

#[test]
fn sixteen_bit_helper_fills_eight_bit_target() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    ImageBuffer::from_fn(N, N, |x, _| Luma([(x * 1000) as u16]))
        .save(at(d.path(), "x_opacity.png"))
        .unwrap();
    let p = plan(d.path(), Target::Cs, &RGBA8);
    let j = job(&p, "x.png");
    let f = j.fill.as_ref().expect("x.png takes the fill");
    assert!(f.source.stamp.is_some());
    assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
    let (mut img, mut info) = load_image(&j.input).unwrap();
    assert_eq!(info.bit_depth, 8);
    apply_fill(&mut img, &mut info, f, &j.profile).unwrap();
    assert_eq!(info.bit_depth, 8);
    assert!(!info.is_float);
    assert!(info.has_alpha);
    assert_eq!(info.channels, 4);
    assert!((img.px[5][3] - 5000.0 / 65535.0).abs() < 1e-4);
}

/// A CRC-32 (PNG chunks).
fn crc(bytes: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in bytes {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

/// An 8-bit palette PNG (the `image` crate writes none): entry `i` has R = 4i, and a tRNS alpha of 7 for every entry.
fn palette_png(path: &Path) {
    use std::io::Write;
    let chunk = |out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let body: Vec<u8> = ty.iter().chain(data).copied().collect();
        out.extend(&body);
        out.extend(crc(&body).to_be_bytes());
    };
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = N.to_be_bytes().to_vec();
    ihdr.extend(N.to_be_bytes());
    ihdr.extend([8, 3, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    let plte: Vec<u8> = (0..N as u8).flat_map(|i| [i * 4, 30, 60]).collect();
    chunk(&mut png, b"PLTE", &plte);
    chunk(&mut png, b"tRNS", &[7; N as usize]);
    let raw: Vec<u8> = (0..N)
        .flat_map(|_| std::iter::once(0).chain(0..N as u8))
        .collect();
    let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
    z.write_all(&raw).unwrap();
    chunk(&mut png, b"IDAT", &z.finish().unwrap());
    chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png).unwrap();
}

#[test]
fn palette_helper_with_trns_reads_r() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    palette_png(&at(d.path(), "x_opacity.png"));
    let (img, _) = load_image(&at(d.path(), "x_opacity.png")).unwrap();
    assert!((img.px[0][3] - 7.0 / 255.0).abs() < 1e-6, "the tRNS alpha");
    let p = plan(d.path(), Target::Cs, &RGBA8);
    assert!(job(&p, "x.png").fill.is_some());
    run(p);
    assert_codes(&alpha(d.path(), "x.dds").1, |x, _| (x * 4) as u8);
}

#[test]
fn fill_size_changed_since_planning_fails_at_load() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 0, 255);
    let p = plan(d.path(), Target::Cs, &RGBA8);
    let j = job(&p, "x.png");
    let f = j.fill.as_ref().expect("x.png takes the fill");
    ImageBuffer::from_fn(32, 32, |_, _| Luma([9u8]))
        .save(&f.source.path)
        .unwrap();
    let (mut img, mut info) = load_image(&j.input).unwrap();
    let e = apply_fill(&mut img, &mut info, f, &j.profile).unwrap_err();
    assert!(e.contains("size changed since planning"), "{e}");
    // The run's stamp check names the helper.
    let (s, ev) = run(p);
    assert_eq!(s.converted, 0);
    assert!(ev.iter().any(|e| match &e.kind {
        EventKind::FileFailed { error, .. } =>
            error.contains("x_opacity.png") && error.contains("changed since planning"),
        _ => false,
    }));
}

#[test]
fn cube_never_takes_a_fill() {
    let d = tempfile::tempdir().unwrap();
    ImageBuffer::from_fn(384, 64, |x, y| Rgb([(x % 256) as u8, (y * 4) as u8, 90]))
        .save(at(d.path(), "chrome_e.png"))
        .unwrap();
    checker(d.path(), "chrome_opacity.png", 0, 255);
    let p = plan(d.path(), Target::Cs, &[]);
    let j = p
        .jobs
        .iter()
        .find(|j| j.cube.is_some())
        .unwrap_or_else(|| panic!("no cube job: {:#?}", p.jobs));
    assert!(j.fill.is_none());
}

/// Owner data (`SDC_HELPER_SKIN_DIR`, read only): every PNG there fills a generated diffuse of its size.
#[test]
#[ignore = "owner data: set SDC_HELPER_SKIN_DIR"]
fn owner_skin_f_files_plan() {
    let Ok(dir) = std::env::var("SDC_HELPER_SKIN_DIR") else {
        eprintln!("SDC_HELPER_SKIN_DIR unset; skipped");
        return;
    };
    let mut seen = 0;
    for e in std::fs::read_dir(dir).unwrap() {
        let src = e.unwrap().path();
        if !src
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("png"))
        {
            continue;
        }
        let d = tempfile::tempdir().unwrap();
        let (w, h) = image::image_dimensions(&src).unwrap();
        ImageBuffer::from_fn(w, h, |x, y| Rgb([(x % 256) as u8, (y % 256) as u8, 90]))
            .save(at(d.path(), "x.png"))
            .unwrap();
        std::fs::copy(&src, at(d.path(), "x_h.png")).unwrap();
        toml(
            d.path(),
            "[files.\"textures/a/x_h\"]\nhelper.role = \"opacity\"\nhelper.fills = [\"diffuse.a\"]\n",
        );
        let p = plan(d.path(), Target::Cs, &[DIFFUSE, "alpha.policy=blend"]);
        let j = job(&p, "x.png");
        assert_eq!(
            j.status,
            JobStatus::Ready,
            "{}: {:#?}",
            src.display(),
            j.warnings
        );
        let f = j.fill.as_ref().expect("x.png takes the fill");
        let (mut img, mut info) = load_image(&j.input).unwrap();
        apply_fill(&mut img, &mut info, f, &j.profile).unwrap();
        assert!(
            img.px.iter().any(|p| p[3] < 1.0),
            "{}: alpha is all 1.0",
            src.display()
        );
        seen += 1;
    }
    assert!(seen > 0, "no PNG in SDC_HELPER_SKIN_DIR");
}

/// Every terminal event (skip, failure, done) for the input named `name`, from the plan and run events.
fn terminal<'a>(ev: impl IntoIterator<Item = &'a EngineEvent>, name: &str) -> Vec<&'a EventKind> {
    ev.into_iter()
        .filter(|e| {
            e.path
                .as_deref()
                .is_some_and(|p| p.ends_with(&format!("/{name}")))
        })
        .map(|e| &e.kind)
        .filter(|k| {
            matches!(
                k,
                EventKind::FileSkipped { .. }
                    | EventKind::FileFailed { .. }
                    | EventKind::FileDone { .. }
            )
        })
        .collect()
}

fn filled_into(k: &EventKind, out: &str) -> bool {
    matches!(k, EventKind::FileSkipped { kind: SkipKind::PackedSource, reason, .. }
        if reason.starts_with("filled into ") && reason.ends_with(out))
}

/// Note FM30: an assigned helper of another size and the same aspect ratio is resized by the larger of the two: a
/// 32 px helper is enlarged to the 64 px target, and a 128 px helper makes its 64 px target write at 128 px.
#[test]
fn assigned_helper_of_another_size_is_resized() {
    for (n, want) in [(32u32, 64u32), (128, 128)] {
        let d = tempfile::tempdir().unwrap();
        rgb(d.path(), "x.png");
        let k = 255 / (n - 1);
        ImageBuffer::from_fn(n, n, |x, _| Luma([(x * k) as u8]))
            .save(at(d.path(), "x_opacity.png"))
            .unwrap();
        toml(d.path(), OPACITY_ASSIGNED);
        let p = plan(d.path(), Target::Cs, &RGBA8);
        let j = job(&p, "x.png");
        assert_eq!(j.status, JobStatus::Ready, "{n}: {:?}", j.warnings);
        // Note NS18: one row per fact. The enlarged colour target gets FILL-COLOUR-UPSCALED instead of the Info.
        let (has, not) = if n == 128 {
            (
                engine::codes::Code::FillColourUpscaled,
                engine::codes::Code::PackSourceResized,
            )
        } else {
            (
                engine::codes::Code::PackSourceResized,
                engine::codes::Code::FillColourUpscaled,
            )
        };
        assert!(
            j.warnings.iter().any(|w| w.code == has) && j.warnings.iter().all(|w| w.code != not),
            "{n}: {:?}",
            j.warnings
        );
        let (s, ev) = run(p);
        assert_eq!(s.converted, 1, "{n}: {ev:#?}");
        let f = read_dds(&std::fs::read(out(d.path(), "x.dds")).unwrap()).unwrap();
        assert_eq!((f.width, f.height), (want, want), "{n}");
        let a = alpha(d.path(), "x.dds").1;
        let row = &a[(want as usize / 2) * want as usize..][..want as usize];
        if n == 128 {
            // The helper is the larger image and is not enlarged: its ramp spans the whole width.
            assert!(row[0] <= 8 && row[want as usize - 1] >= 240, "{n}: {row:?}");
            assert!(row.windows(2).all(|w| w[0] <= w[1]), "{n}: {row:?}");
        } else {
            // Note NS17: the 32 px ramp (0, 8, .. 248) is enlarged with the default wrap edge. Output texel 0 sits
            // a quarter texel before the first centre: 248 + (0 - 248) * 0.75 = 62; the last, a quarter texel past
            // the last centre: 248 + (0 - 248) * 0.25 = 186. A clamped enlarge gave 0 and 248.
            let near = |i: usize, want: u8| row[i].abs_diff(want) <= 1;
            assert!(near(0, 62) && near(63, 186), "{n}: {row:?}");
            assert!(near(1, 2) && near(62, 246), "{n}: {row:?}");
        }
    }
}

/// Note NS18: a helper larger than the colour target enlarges it, and the plan says so once, as a Warning that names
/// both sizes.
#[test]
fn a_larger_helper_raises_fill_colour_upscaled() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    ImageBuffer::from_pixel(128, 128, Luma([255u8]))
        .save(at(d.path(), "x_opacity.png"))
        .unwrap();
    toml(d.path(), OPACITY_ASSIGNED);
    let p = plan(d.path(), Target::Cs, &RGBA8);
    let j = job(&p, "x.png");
    let up: Vec<_> = j
        .warnings
        .iter()
        .filter(|w| w.code == engine::codes::Code::FillColourUpscaled)
        .collect();
    assert_eq!(up.len(), 1, "{:?}", j.warnings);
    assert_eq!(up[0].code.severity(), engine::codes::Severity::Warning);
    assert!(
        up[0].message.contains("from 64x64 to 128x128"),
        "{}",
        up[0].message
    );
    assert!(
        up[0].message.contains("its helper x_opacity.png"),
        "{}",
        up[0].message
    );
    assert!(j
        .warnings
        .iter()
        .all(|w| w.code != engine::codes::Code::PackSourceResized));
}

/// Note PP: a rule on the filled alpha turns the normal into `hair_normal_flow`, which would read the normal's Z and the
/// specular as a flow. The rule as `generic_data` keeps the fill.
#[test]
fn a_scalar_fill_never_makes_a_packed_hair_normal() {
    let planned = |st: &str| {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("in/textures/hair");
        std::fs::create_dir_all(&dir).unwrap();
        ImageBuffer::from_pixel(N, N, Rgb([128u8, 128, 255]))
            .save(dir.join("x_n.png"))
            .unwrap();
        ImageBuffer::from_fn(N, N, |x, y| Luma([checker_value(x, y, 40, 200)]))
            .save(dir.join("x_spec.png"))
            .unwrap();
        toml(
            d.path(),
            &format!("[[rules]]\nmatch = {{ glob = \"**/x_n.png\", alpha = \"varying\" }}\nsubtype = \"{st}\"\n"),
        );
        plan(d.path(), Target::Cs, &[])
    };
    let p = planned("generic_data");
    assert!(job(&p, "x_n.png").fill.is_some(), "premise");
    let p = planned("hair_normal_flow");
    assert!(p.jobs.is_empty(), "{:#?}", p.jobs);
    assert_eq!(p.failed.len(), 1, "{:?}", p.failed);
    let why = &p.failed[0].error;
    assert!(
        why.contains("x_spec.png") && why.contains("hair_normal_flow"),
        "{why}"
    );
}

/// Note NS18: the Warning is for every colour map, by the sub-type the job has once its filled alpha is resolved: a
/// diffuse, a `_f` and a `_s` get it. A `_n` or `_cnr` enlarged to its helper keeps the Info, and so does a diffuse that
/// a rule on its filled alpha turns into a `normal` or a data map; one turned into another colour type keeps the
/// Warning. Catches a diagnostic chosen by the alpha target or before the filled image is resolved, and one raised for
/// every enlarged target.
#[test]
fn an_enlarged_target_warns_only_when_it_is_a_colour_map() {
    use engine::codes::Code::{FillColourUpscaled, PackSourceResized};
    let fills = |helper: &str, t: &str| {
        format!("[files.\"textures/a/{helper}\"]\nhelper.fills = [\"{t}.a\"]\n")
    };
    let ruled = |st: &str| {
        format!("{OPACITY_ASSIGNED}[[rules]]\nmatch = {{ glob = \"**/x.png\", alpha = \"varying\" }}\nsubtype = \"{st}\"\n")
    };
    let mut bad = vec![];
    for (target, helper, text, st, want) in [
        (
            "x_n.png",
            "x_spec",
            fills("x_spec", "n"),
            Subtype::Normal,
            PackSourceResized,
        ),
        (
            "x_f.png",
            "x_w",
            fills("x_w", "f"),
            Subtype::PbrFuzz,
            FillColourUpscaled,
        ),
        (
            "x_s.png",
            "x_w",
            fills("x_w", "s"),
            Subtype::PbrSubsurface,
            FillColourUpscaled,
        ),
        (
            "x_cnr.png",
            "x_w",
            fills("x_w", "cnr"),
            Subtype::CoatNormal,
            PackSourceResized,
        ),
        (
            "x.png",
            "x_opacity",
            ruled("generic_data"),
            Subtype::GenericData,
            PackSourceResized,
        ),
        (
            "x.png",
            "x_opacity",
            ruled("normal"),
            Subtype::Normal,
            PackSourceResized,
        ),
        (
            "x.png",
            "x_opacity",
            ruled("landscape_diffuse"),
            Subtype::LandscapeDiffuse,
            FillColourUpscaled,
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        rgb(d.path(), target);
        ImageBuffer::from_fn(128, 128, |x, _| Luma([(x * 2) as u8]))
            .save(at(d.path(), &format!("{helper}.png")))
            .unwrap();
        toml(d.path(), &text);
        let p = plan(
            d.path(),
            Target::Cs,
            &[
                "file:**/x_f.png.subtype=pbr_fuzz",
                "file:**/x_s.png.subtype=pbr_subsurface",
                "file:**/x_cnr.png.subtype=coat_normal",
                "file:**/x_w.png.helper.role=fuzzweight",
            ],
        );
        let j = job(&p, target);
        assert_eq!(j.profile.subtype, st, "{target}");
        assert!(j.fill.is_some(), "{target}");
        let codes: Vec<_> = j
            .warnings
            .iter()
            .map(|w| w.code)
            .filter(|c| matches!(c, FillColourUpscaled | PackSourceResized))
            .collect();
        if codes != [want] {
            bad.push((target, st, codes));
        }
    }
    assert!(bad.is_empty(), "wrong diagnostic: {bad:?}");
}

/// Note PB1: cubes are planned before the fills, so a fill that turns its target into a `cubemap` would be written as a
/// flat 2D texture, and a swizzle on it would lose its alpha. The file fails and says why, with a swizzle or without.
#[test]
fn a_filled_target_that_becomes_a_cubemap_is_refused() {
    let mut published = vec![];
    for channels in ["", ", channels = { swizzle = \"rgbr\" }"] {
        let d = tempfile::tempdir().unwrap();
        ImageBuffer::from_fn(128, 96, |x, _| Rgb([(x * 2) as u8, 60, 90]))
            .save(at(d.path(), "x.png"))
            .unwrap();
        ImageBuffer::from_pixel(128, 96, Luma([255u8]))
            .save(at(d.path(), "x_opacity.png"))
            .unwrap();
        toml(
            d.path(),
            &format!(
                "{OPACITY_ASSIGNED}[[rules]]\nmatch = {{ glob = \"**/x.png\", alpha = \"constant255\" }}\nsubtype = \"cubemap\"\noverrides = {{ format = \"rgb8\", alpha = {{ policy = \"data\" }}{channels} }}\n"
            ),
        );
        let p = plan(d.path(), Target::Cs, &[]);
        let failed = p.failed.clone();
        let (s, _) = run(p);
        if let Ok(b) = std::fs::read(out(d.path(), "x.dds")) {
            let f = read_dds(&b).unwrap();
            published.push((channels, f.format, f.width, f.height, f.is_cubemap));
            continue;
        }
        assert_eq!((s.converted, s.failed), (0, 1), "{s:#?}");
        let [e] = &failed[..] else {
            panic!("one failure: {failed:#?}")
        };
        assert!(e.path.ends_with("x.png"), "{e:?}");
        assert!(
            e.error.contains("x_opacity.png") && e.error.contains("cubemap"),
            "{e:?}"
        );
    }
    assert!(published.is_empty(), "published: {published:?}");
}

/// Smallest red code of mip 0 of a written DDS.
fn min_red(d: &Path, name: &str) -> u8 {
    let f = read_dds(&std::fs::read(out(d, name)).unwrap()).unwrap();
    let (w, h, r) = f.surfaces()[0].clone();
    let px = decode_level_rgba(f.format, w, h, &f.data[r]).unwrap();
    px.iter()
        .map(|p| (p[0] * 255.0).round() as u8)
        .min()
        .unwrap()
}

/// A 64 px target whose red is a ramp of 4 per texel (0 to 252) and an opaque helper of twice its size: the target is
/// enlarged to 128, so its smallest red is 0 with clamped edges and 1 with wrapped ones (texel 1 sits at source
/// position 0.25; texel 0, wrapped to the far end, is 63).
fn ramp_target_with_big_helper(d: &Path) {
    rgb(d, "x.png");
    ImageBuffer::from_pixel(2 * N, 2 * N, Luma([255u8]))
        .save(at(d, "x_opacity.png"))
        .unwrap();
}

/// A plan of `r` on `cache`, and the filled analysis the plan kept for `x.png` (what the cache holds under the job's
/// own profile).
fn plan_kept(
    cache: &engine::session::AnalysisCache,
    r: BatchRequest,
) -> (Plan, engine::analyse::Analysis) {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink, "helper-fill");
    let p = Engine::new()
        .unwrap()
        .plan_cached(r, &rep, &CancelToken::default(), cache)
        .unwrap();
    let a = cache
        .analysis(job(&p, "x.png"))
        .expect("the filled analysis is cached");
    (p, a)
}

fn code(v: f32) -> u8 {
    (v * 255.0).round() as u8
}

/// Note NS17, Note M6: a rule on the filled alpha sets `mips.edge = wrap` on a target planned with `clamp`. The same
/// files and cache are planned again after the rule is added: the first plan's clamped fill is a cache hit, the rule
/// then fires on its alpha, and the plan loads the fill again (2 decodes) and enlarges with the wrap edge the run
/// uses. The plan analysed, and the run wrote, the wrap-enlarged image (smallest red 1), not the clamped one (0).
#[test]
fn a_rule_wrap_edge_reaches_the_planned_fill() {
    let rule = "[[rules]]\nmatch = { alpha = \"constant255\" }\noverrides = { mips = { edge = \"wrap\" } }\n";
    let d = tempfile::tempdir().unwrap();
    ramp_target_with_big_helper(d.path());
    let cache = engine::session::AnalysisCache::default();
    let base = format!("[defaults]\nmips = {{ edge = \"clamp\" }}\n{OPACITY_ASSIGNED}\n");
    toml(d.path(), &base);
    let (p, a) = plan_kept(&cache, req(d.path(), Target::Cs, &RGBA8));
    assert_eq!(job(&p, "x.png").profile.mips.edge, MipEdge::Clamp);
    assert_eq!(code(a.channels[0].min), 0);
    toml(d.path(), &format!("{base}{rule}"));
    let loads = cache.loads();
    let (p, a) = plan_kept(&cache, req(d.path(), Target::Cs, &RGBA8));
    assert_eq!(cache.loads() - loads, 2, "the fill is loaded again");
    assert_eq!(job(&p, "x.png").profile.mips.edge, MipEdge::Wrap);
    assert_eq!(code(a.channels[0].min), 1, "plan");
    let (s, ev) = run(p);
    assert_eq!(s.converted, 1, "{ev:#?}");
    assert_eq!(min_red(d.path(), "x.dds"), 1, "run");
}

/// Note NS17, review I1: a rule can flip back. A 32 px helper has its first column at 250 and the rest 255; the
/// target is 64 px, so the helper is enlarged. With the default clamp that column stays at 250, so the alpha is
/// `varying` and the rule sets wrap; wrapped, the smallest alpha is 251.25, which reads as constant 255, so the rule
/// no longer matches and a second rule makes the job clamp again. The kept analysis is the clamped fill the job
/// exports with, which the plan loop only caches by running the fill once more under the final profile.
#[test]
fn a_rule_that_flips_the_edge_back_keeps_the_analysis_of_the_exported_edge() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    ImageBuffer::from_fn(32, 32, |x, _| Luma([if x == 0 { 250u8 } else { 255 }]))
        .save(at(d.path(), "x_opacity.png"))
        .unwrap();
    // Default `auto` clamps this ramp; the two rules make each outcome flip the edge to the other one.
    toml(
        d.path(),
        &format!(
            "[defaults]\nmips = {{ edge = \"auto\" }}\n{OPACITY_ASSIGNED}\n[[rules]]\nmatch = {{ alpha = \"varying\" }}\noverrides = {{ mips = {{ edge = \"wrap\" }} }}\n[[rules]]\nmatch = {{ alpha = \"constant255\" }}\noverrides = {{ mips = {{ edge = \"clamp\" }} }}\n"
        ),
    );
    let cache = engine::session::AnalysisCache::default();
    let (p, a) = plan_kept(&cache, req(d.path(), Target::Cs, &RGBA8));
    assert_eq!(job(&p, "x.png").profile.mips.edge, MipEdge::Clamp);
    assert_eq!(code(a.channels[3].min), 250, "the plan's analysis");
    let (s, ev) = run(p);
    assert_eq!(s.converted, 1, "{ev:#?}");
    let written = alpha(d.path(), "x.dds").1;
    assert_eq!(*written.iter().min().unwrap(), 250, "the run's alpha");
}

/// Note NR9, NS17: under `auto`, the meshes' hint (wrap) beats the ramp's seam ratio (clamp), and the plan's fill and
/// the run agree on it: both enlarge with the wrap edge.
#[test]
fn an_edge_hint_under_auto_reaches_the_planned_fill() {
    let key = "textures/a/x.dds";
    let wrap_hint = engine::edge_evidence::EdgeEvidence {
        u_wrap: Some(true),
        v_wrap: Some(true),
    };
    let d = tempfile::tempdir().unwrap();
    ramp_target_with_big_helper(d.path());
    toml(
        d.path(),
        &format!("[defaults]\nmips = {{ edge = \"auto\" }}\n{OPACITY_ASSIGNED}"),
    );
    // One cache over both plans of the same files: the hint joins the fill's key, so the second plan loads again.
    let cache = engine::session::AnalysisCache::default();
    for (hint, want, reloads) in [(None, 0u8, false), (Some(wrap_hint), 1, true)] {
        let mk = || {
            let mut r = req(d.path(), Target::Cs, &RGBA8);
            r.edge_evidence.extend(hint.map(|e| (key.to_string(), e)));
            r
        };
        let loads = cache.loads();
        let (p, a) = plan_kept(&cache, mk());
        if reloads {
            assert_eq!(cache.loads() - loads, 2, "the fill is loaded again");
        }
        assert_eq!(code(a.channels[0].min), want, "plan, hint: {hint:?}");
        let (s, ev) = run(p);
        assert_eq!(s.converted, 1, "{ev:#?}");
        assert_eq!(min_red(d.path(), "x.dds"), want, "run, hint: {hint:?}");
    }
}

/// Review 4 I1: an assigned helper of another aspect ratio fails its target; the helper still ends with that output.
#[test]
fn size_mismatch_helper_ends_with_its_target() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    ImageBuffer::from_fn(64, 32, |_, _| Luma([9u8]))
        .save(at(d.path(), "x_opacity.png"))
        .unwrap();
    toml(d.path(), OPACITY_ASSIGNED);
    let (p, plan_ev) = plan_of(req(d.path(), Target::Cs, &RGBA8));
    assert!(matches!(job(&p, "x.png").status, JobStatus::Error { .. }));
    let (_, run_ev) = run(p);
    let t = terminal(plan_ev.iter().chain(&run_ev), "x_opacity.png");
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(filled_into(t[0], "/x.dds"), "{t:?}");
}

struct HookVar(&'static str);

impl Drop for HookVar {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

/// Review 4 I1: a target that fails at the fill step has no job; its helper still ends with that output.
#[test]
fn fill_step_failure_still_ends_the_helper() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "fillboom.png");
    checker(d.path(), "fillboom_opacity.png", 0, 255);
    // The fill step is named by the output (pass 1 by the input), so only it panics.
    std::env::set_var("SDC_TEST_PANIC_ON_PLAN", "fillboom.dds@load");
    let _hook = HookVar("SDC_TEST_PANIC_ON_PLAN");
    let (p, plan_ev) = plan_of(req(
        d.path(),
        Target::Cs,
        &["file:**/fillboom.png.subtype=diffuse", "alpha.policy=blend"],
    ));
    assert!(p.jobs.iter().all(|j| !j.input.ends_with("fillboom.png")));
    assert_eq!(p.failed.len(), 1, "{:?}", p.failed);
    let (_, run_ev) = run(p);
    let all: Vec<&EngineEvent> = plan_ev.iter().chain(&run_ev).collect();
    let t = terminal(all.iter().copied(), "fillboom_opacity.png");
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(filled_into(t[0], "/fillboom.dds"), "{t:?}");
    assert!(matches!(
        terminal(all.iter().copied(), "fillboom.png")[..],
        [EventKind::FileFailed { .. }]
    ));
}

/// Review 4 I1: a derive (Also export) replaces the filled albedo; its helper is a member of the derived set and
/// ends once, and no derived job takes a fill.
#[test]
fn derive_replacing_the_target_ends_the_helper() {
    use engine::derive::recipe::LegacyParams;
    use engine::derive::{DeriveMode, DeriveRequest};
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/pbr/arm");
    std::fs::create_dir_all(&dir).unwrap();
    let px = |name: &str, v: [u8; 4]| {
        ImageBuffer::from_pixel(16, 16, Rgba(v))
            .save(dir.join(name))
            .unwrap()
    };
    px("steel.png", [200, 200, 200, 255]);
    px("steel_n.png", [128, 128, 255, 255]);
    px("steel_rmaos.png", [128, 0, 255, 255]);
    ImageBuffer::from_fn(16, 16, |x, _| Luma([(x * 16) as u8]))
        .save(dir.join("steel_opacity.png"))
        .unwrap();
    let mut r = BatchRequest::new(vec![d.path().join("in")], d.path().join("pbr"), Target::Cs);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    // The filled albedo's alpha needs a meaning, or the set is undecided and not derived.
    r.overrides = vec![parse_set("alpha.policy=blend").unwrap()];
    let (cs, _) = plan_of(r);
    assert!(
        job(&cs, "steel.png").fill.is_some(),
        "the albedo takes the fill: {:#?}",
        cs.jobs
    );
    let sets = engine::also::derive_sets(&cs, &Default::default()).0;
    assert!(
        sets.iter()
            .any(|s| s.members.iter().any(|m| m.ends_with("steel_opacity.png"))),
        "{sets:#?}"
    );
    let mut r = BatchRequest::new(
        vec![d.path().join("in")],
        d.path().join("vanilla"),
        Target::Vanilla,
    );
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    // The filled albedo's alpha needs a meaning, or the set is undecided and not derived.
    r.overrides = vec![parse_set("alpha.policy=blend").unwrap()];
    r.derive = Some(DeriveRequest {
        mode: DeriveMode::Vanilla,
        params: LegacyParams::default(),
        sets,
        drop: vec![],
        scanned: false,
    });
    let (p, plan_ev) = plan_of(r);
    assert!(p.jobs.iter().any(|j| j.derive.is_some()), "{:#?}", p.jobs);
    assert!(p
        .jobs
        .iter()
        .all(|j| j.derive.is_none() || j.fill.is_none()));
    let (_, run_ev) = run(p);
    let t = terminal(plan_ev.iter().chain(&run_ev), "steel_opacity.png");
    assert_eq!(t.len(), 1, "{t:?}");
}

/// Review 4 I2: a rule on the filled alpha turns `alpha.exr_straight` on; the plan analyses the image the run loads
/// (straight RGB 0.6, not 1.2 un-premultiplied by the source's 0.5 alpha).
#[test]
fn exr_decode_setting_changed_by_the_fill_is_reloaded() {
    let d = tempfile::tempdir().unwrap();
    ImageBuffer::from_pixel(N, N, Rgba([0.6f32, 0.6, 0.6, 0.5]))
        .save(at(d.path(), "x.exr"))
        .unwrap();
    ImageBuffer::from_pixel(N, N, Luma([255u8]))
        .save(at(d.path(), "x_opacity.png"))
        .unwrap();
    toml(
        d.path(),
        &format!(
            "{OPACITY_ASSIGNED}\n[[rules]]\nmatch = {{ alpha = \"constant255\" }}\noverrides = {{ alpha = {{ exr_straight = true }} }}\n"
        ),
    );
    let p = plan(
        d.path(),
        Target::Cs,
        &["file:**/x.exr.subtype=diffuse", "alpha.policy=blend"],
    );
    let j = job(&p, "x.exr");
    assert!(j.fill.is_some());
    assert!(j.profile.alpha.exr_straight);
    let clamp: Vec<_> = j
        .warnings
        .iter()
        .filter(|w| w.code == engine::codes::Code::LossClampHdr)
        .collect();
    assert!(clamp.is_empty(), "analysed un-premultiplied: {clamp:?}");
}

/// Review 4 I1: a batch cancelled as the fill step starts lists the target as cancelled; its helper still ends once.
#[test]
fn fill_step_cancel_still_ends_the_helper() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "fillcancel.png");
    checker(d.path(), "fillcancel_opacity.png", 0, 255);
    // Named by the target's output, which only the fill step matches.
    std::env::set_var("SDC_TEST_CANCEL_ON", "fillcancel.dds");
    let _hook = HookVar("SDC_TEST_CANCEL_ON");
    let (p, plan_ev) = plan_of(req(
        d.path(),
        Target::Cs,
        &[
            "file:**/fillcancel.png.subtype=diffuse",
            "alpha.policy=blend",
        ],
    ));
    assert!(p.jobs.iter().all(|j| !j.input.ends_with("fillcancel.png")));
    assert!(
        p.cancelled.iter().any(|c| c.ends_with("fillcancel.png")),
        "{:?}",
        p.cancelled
    );
    let (s, run_ev) = run(p);
    assert!(s.cancelled.iter().any(|c| c.ends_with("fillcancel.png")));
    let t = terminal(plan_ev.iter().chain(&run_ev), "fillcancel_opacity.png");
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(filled_into(t[0], "/fillcancel.dds"), "{t:?}");
}

/// Note FM39: the decision to keep `data` alpha on BC1 reads the alpha the run writes. A helper that fills a target
/// whose own alpha is empty makes it non-empty, so BC1 still refuses it; a helper that is solid 255 changes nothing.
#[test]
fn a_helper_filled_alpha_decides_whether_bc1_keeps_data_alpha() {
    let sets = [DIFFUSE, "format=bc1", "alpha.policy=data"];
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 0, 255);
    let p = plan(d.path(), Target::Cs, &sets);
    let j = job(&p, "x.png");
    assert!(j.fill.is_some(), "the opacity helper fills x.png");
    assert!(
        matches!(&j.status, JobStatus::Blocked { codes } if codes.contains(&engine::codes::Code::FmtBc1Alpha)),
        "{:?} {:#?}",
        j.status,
        j.warnings
    );
    let (s, _) = run(p);
    assert_eq!(s.converted, 0);
    assert!(!out(d.path(), "x.dds").exists());

    // Solid 255: the filled alpha is empty too, so the file is written, with alpha 255.
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x.png");
    checker(d.path(), "x_opacity.png", 255, 255);
    let p = plan(d.path(), Target::Cs, &sets);
    let j = job(&p, "x.png");
    assert!(j.fill.is_some());
    assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
    let (s, _) = run(p);
    assert_eq!(s.converted, 1);
    let (f, a) = alpha(d.path(), "x.dds");
    assert!(
        matches!(f, engine::dds::DdsPixelFormat::Bc1 { .. }),
        "{f:?}"
    );
    assert_codes(&a, |_, _| 255);
}
