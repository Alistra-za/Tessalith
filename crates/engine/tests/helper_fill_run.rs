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

/// Note PR4 (plan review round 2): a glossiness hand-set to fill `cnr.a` (coat roughness) is written as it is. An alpha
/// fill takes no automatic roughness/gloss inversion, so the coat's Roughness kind must not add one.
#[test]
fn a_glossiness_filling_coat_roughness_is_not_inverted() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "x_cnr.png");
    checker(d.path(), "x_glossiness.png", 40, 200);
    toml(
        d.path(),
        "[files.\"textures/a/x_glossiness\"]\nhelper.fills = [\"cnr.a\"]\n",
    );
    let p = plan(
        d.path(),
        Target::Cs,
        &["file:**/x_cnr.png.subtype=coat_normal", "format=rgba8"],
    );
    let j = job(&p, "x_cnr.png");
    assert_eq!(j.profile.subtype, Subtype::CoatNormal);
    assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
    assert_eq!(
        j.provenance["fill.a"].to_string(),
        "source:x_glossiness.png:R",
        "{:?}",
        j.provenance
    );
    run(p);
    assert_codes(&alpha(d.path(), "x_cnr.dds").1, |x, y| {
        checker_value(x, y, 40, 200)
    });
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

/// Held by each test that sets `SDC_TEST_PANIC_ON_PLAN` to the same file: one must not remove it under another.
static PANIC_HOOK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
    let _one = PANIC_HOOK.lock().unwrap_or_else(|e| e.into_inner());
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
        left_out: Default::default(),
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

// Note PP: a `_flow` with the Hair flow role, packed into its set's `_n`.

const HAIR_FLOW: &str = "file:**/x_flow.*.helper.role=hairflow";
const N_RGBA8: &str = "file:**/x_n.*.format=rgba8";

/// The nearest 8-bit code of a signed component.
fn vcode(v: f64) -> u8 {
    ((v * 0.5 + 0.5) * 255.0).round() as u8
}

/// What 8-bit code `c` decodes to.
fn signed(c: u8) -> f64 {
    f64::from(c) / 255.0 * 2.0 - 1.0
}

/// The normal's X and Y at `(x, y)`: both vary along both axes. Y turns far from texel to texel, so the length of an
/// average shows.
fn hair_xy(x: u32, y: u32) -> [f64; 2] {
    let (x, y) = (f64::from(x), f64::from(y));
    [
        0.5 * (x * 0.037 + y * 0.011).sin(),
        0.4 * (y * 1.7 + x * 0.9).cos() - 0.2,
    ]
}

/// The unit flow at `(x, y)`.
fn hair_dir(x: u32, y: u32) -> [f64; 2] {
    let a = f64::from(x) * 0.02 + f64::from(y) * 0.035;
    [a.cos(), a.sin()]
}

fn unit_normal(x: u32, y: u32) -> Rgb<u8> {
    let [nx, ny] = hair_xy(x, y);
    let nz = (1.0 - nx * nx - ny * ny).sqrt();
    Rgb([nx, ny, nz].map(vcode))
}

/// Blue is no part of a flow, so it is noise here.
fn flow_px(x: u32, y: u32) -> Rgb<u8> {
    let [fx, fy] = hair_dir(x, y);
    Rgb([vcode(fx), vcode(fy), (x * 7 + y * 3) as u8])
}

fn normal_png(d: &Path, n: u32) {
    ImageBuffer::from_fn(n, n, unit_normal)
        .save(at(d, "x_n.png"))
        .unwrap();
}

fn flow_png(d: &Path, n: u32) {
    ImageBuffer::from_fn(n, n, flow_px)
        .save(at(d, "x_flow.png"))
        .unwrap();
}

/// Mip 0 of the written `x_n.dds`: its size and its texels' codes.
fn packed_n(d: &Path) -> (u32, u32, Vec<[u8; 4]>) {
    let f = read_dds(&std::fs::read(out(d, "x_n.dds")).unwrap()).unwrap();
    let (w, h, r) = f.surfaces()[0].clone();
    let px = decode_level_rgba(f.format, w, h, &f.data[r]).unwrap();
    let codes = |p: &[f32; 4]| p.map(|c| (c * 255.0).round() as u8);
    (w, h, px.iter().map(codes).collect())
}

/// Converts the one packed `_n` of `d` and reads it.
fn convert_n(d: &Path, sets: &[&str]) -> Vec<[u8; 4]> {
    let p = plan(d, Target::Cs, sets);
    let j = p.jobs.iter().find(|j| j.output.ends_with("x_n.dds"));
    let j = j.unwrap_or_else(|| panic!("{:#?}", p.failed));
    assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
    assert_eq!(j.profile.subtype, Subtype::HairNormalFlow);
    let (s, ev) = run(p);
    assert_eq!((s.converted, s.failed), (1, 0), "{ev:#?}");
    packed_n(d).2
}

fn assert_texels(got: &[[u8; 4]], w: u32, want: impl Fn(u32, u32) -> [f64; 4]) {
    for (i, g) in got.iter().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let v = want(x, y).map(|v| (v * 0.5 + 0.5) * 255.0);
        assert!(
            g.iter()
                .zip(v)
                .all(|(g, v)| (f64::from(*g) - v).abs() <= 1.0),
            "texel ({x}, {y}): {g:?}, want {v:?}"
        );
    }
}

fn codes_of(j: &ResolvedJob, code: engine::codes::Code) -> Vec<&engine::codes::Warning> {
    j.warnings.iter().filter(|w| w.code == code).collect()
}

#[test]
fn a_flow_is_packed_into_the_normal() {
    let d = tempfile::tempdir().unwrap();
    normal_png(d.path(), N);
    flow_png(d.path(), N);
    let p = plan(d.path(), Target::Cs, &[HAIR_FLOW, N_RGBA8]);
    let j = job(&p, "x_n.png");
    assert_eq!(j.provenance["subtype"].to_string(), "set");
    assert_eq!(j.provenance["fill.b"].to_string(), "source:x_flow.png:R");
    assert_eq!(j.provenance["fill.a"].to_string(), "source:x_flow.png:G");
    assert_eq!(j.suggestions[0].subtype, Subtype::Normal);
    let got = convert_n(d.path(), &[HAIR_FLOW, N_RGBA8]);
    assert_texels(&got, N, |x, y| {
        let ([nx, ny], [fx, fy]) = (hair_xy(x, y), hair_dir(x, y));
        [nx, ny, fx, fy]
    });
    assert!(!out(d.path(), "x_flow.dds").exists());
    let m = engine::manifest::Manifest::at(&d.path().join("out"))
        .load()
        .unwrap();
    assert_eq!(m.len(), 1, "{m:#?}");
    let e = m.values().next().unwrap();
    assert!(e.output.ends_with("x_n.dds"));
    let helper = e.sources.last().expect("the helper is recorded");
    assert!(helper.path.ends_with("/x_flow.png"), "{}", helper.path);
    assert_eq!(helper.fill.as_deref(), Some("ba:rg"));
}

/// Outside a hair folder the `_flow`'s name is all that says Hair, though the file has no job of its own any more.
#[test]
fn the_flow_alone_picks_hair() {
    use engine::codes::Code::{ShaderExtraMap, ShaderMissingMap};
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/wigs");
    std::fs::create_dir_all(&dir).unwrap();
    ImageBuffer::from_fn(N, N, unit_normal)
        .save(dir.join("x_n.png"))
        .unwrap();
    ImageBuffer::from_fn(N, N, flow_px)
        .save(dir.join("x_flow.png"))
        .unwrap();
    ImageBuffer::from_pixel(N, N, Rgb([90u8, 60, 30]))
        .save(dir.join("x.png"))
        .unwrap();
    let (p, ev) = plan_of(req(d.path(), Target::Cs, &[HAIR_FLOW]));
    assert_eq!(p.jobs.len(), 2, "{:#?}", p.jobs);
    assert!(p.jobs.iter().all(|j| j.pack.is_none()));
    let n = job(&p, "x_n.png");
    assert_eq!(n.profile.subtype, Subtype::HairNormalFlow);
    let sets: Vec<_> = ev
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::SetResolved {
                recipes,
                shader: Some(s),
                warnings,
                pbr,
                ..
            } => Some((recipes, s, warnings, *pbr)),
            _ => None,
        })
        .collect();
    assert_eq!(sets.len(), 1, "{ev:#?}");
    let (recipes, pick, warnings, pbr) = sets[0];
    assert_eq!(pick.shader, engine::shader::Shader::Hair);
    assert!(recipes.is_empty() && !pbr, "{recipes:?}");
    let maps = [ShaderExtraMap, ShaderMissingMap];
    assert!(
        warnings.iter().all(|w| !maps.contains(&w.code)),
        "{warnings:?}"
    );
}

/// (0.3, 0, 0.4) is the direction (0.6, 0, 0.8). Catches X taken as it is, which stays 0.3 through every later step. A Z
/// below the surface counts as 0, as in a plain normal's export, so (0.3, 0, -0.4) is (1, 0, 0) and not (0.6, 0, -0.8).
#[test]
fn a_short_source_normal_is_made_unit() {
    for (z, x) in [(0.4, 0.6), (-0.4, 1.0)] {
        let d = tempfile::tempdir().unwrap();
        ImageBuffer::from_pixel(N, N, Rgb([0.3, 0.0, z].map(vcode)))
            .save(at(d.path(), "x_n.png"))
            .unwrap();
        flow_png(d.path(), N);
        let got = convert_n(d.path(), &[HAIR_FLOW, N_RGBA8]);
        let x = vcode(x);
        assert!(got.iter().all(|p| p[0].abs_diff(x) <= 1), "{:?}", got[0]);
    }
}

/// An RG8 DDS has no blue: the loader's 0 is not Z = -1. Catches the length taken with it (0.5 instead of 0.6).
#[test]
fn a_two_channel_source_normal_is_taken_as_it_is() {
    use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};
    let d = tempfile::tempdir().unwrap();
    let desc = DdsDesc {
        width: N,
        height: N,
        format: Format::Rg8,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let texels = [vcode(0.6), vcode(0.3)].repeat((N * N) as usize);
    let bytes = dds_bytes(&desc, &[texels]).unwrap();
    std::fs::write(at(d.path(), "x_n.dds"), bytes).unwrap();
    flow_png(d.path(), N);
    // A two-channel source has Rebuild Z on by itself, which alone would keep the blue out.
    let sets = [
        HAIR_FLOW,
        N_RGBA8,
        "file:**/x_n.dds.reencode=true",
        "file:**/x_n.dds.channels.reconstruct_z=false",
    ];
    let got = convert_n(d.path(), &sets);
    assert_texels(&got, N, |x, y| {
        let [fx, fy] = hair_dir(x, y);
        [0.6, 0.3, fx, fy]
    });
}

/// A legacy 24-bit RGB DDS has no DXGI format and no alpha of its own. The filled image has four real channels, so the
/// packed type does not refuse it. Catches the source's unknown format (0) carried to the filled image.
#[test]
fn a_legacy_rgb_dds_normal_takes_a_flow() {
    let d = tempfile::tempdir().unwrap();
    let mut words = vec![u32::from_le_bytes(*b"DDS "), 124, 0x1007, N, N, 0, 0, 1];
    words.extend([0; 11]);
    words.extend([32, 0x40, 0, 24, 0xff_0000, 0xff00, 0xff, 0]);
    words.extend([0x1000, 0, 0, 0, 0]);
    let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    for y in 0..N {
        for x in 0..N {
            let [r, g, b] = unit_normal(x, y).0;
            bytes.extend([b, g, r]);
        }
    }
    std::fs::write(at(d.path(), "x_n.dds"), bytes).unwrap();
    flow_png(d.path(), N);
    let sets = [HAIR_FLOW, N_RGBA8, "file:**/x_n.dds.reencode=true"];
    let got = convert_n(d.path(), &sets);
    assert_texels(&got, N, |x, y| {
        let ([nx, ny], [fx, fy]) = (hair_xy(x, y), hair_dir(x, y));
        [nx, ny, fx, fy]
    });
}

/// A grey or A8L8 `_n` has one or two channels of its own, and four once it is filled, so the packed type does not refuse
/// it. The PNG decodes as one channel, so its X and Y stay; the A8L8 file as four, so they are made unit with its blue.
/// Catches the source's channel count kept for the filled image.
#[test]
fn a_grey_normal_takes_a_flow() {
    for dds in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (name, sets) = if dds {
            let mut words = vec![u32::from_le_bytes(*b"DDS "), 124, 0x1007, N, N, 0, 0, 1];
            words.extend([0; 11]);
            words.extend([32, 0x2_0001, 0, 16, 0xff, 0, 0, 0xff00]);
            words.extend([0x1000, 0, 0, 0, 0]);
            let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            bytes.extend([160u8, 255].repeat((N * N) as usize));
            std::fs::write(at(d.path(), "x_n.dds"), bytes).unwrap();
            let sets = [HAIR_FLOW, N_RGBA8, "file:**/x_n.dds.reencode=true"];
            ("x_n.dds", sets.to_vec())
        } else {
            ImageBuffer::from_pixel(N, N, Luma([160u8]))
                .save(at(d.path(), "x_n.png"))
                .unwrap();
            ("x_n.png", vec![HAIR_FLOW, N_RGBA8])
        };
        flow_png(d.path(), N);
        let p = plan(d.path(), Target::Cs, &sets);
        let j = job(&p, name);
        assert_eq!(j.status, JobStatus::Ready, "{name}: {:#?}", j.warnings);
        assert_eq!(j.profile.subtype, Subtype::HairNormalFlow, "{name}");
        let got = convert_n(d.path(), &sets);
        for (i, p) in got.iter().enumerate() {
            let [fx, fy] = hair_dir(i as u32 % N, i as u32 / N);
            let xy = if dds { vcode(1.0 / 3f64.sqrt()) } else { 160 };
            let want = [xy, xy, vcode(fx), vcode(fy)];
            assert!(
                p.iter().zip(want).all(|(p, w)| p.abs_diff(w) <= 1),
                "{name} {i}: {p:?}, want {want:?}"
            );
        }
    }
}

#[test]
fn an_opengl_normal_flips_only_its_green() {
    let d = tempfile::tempdir().unwrap();
    normal_png(d.path(), N);
    flow_png(d.path(), N);
    let with = |green: &str| {
        let set = format!("file:**/x_n.png.channels.green_convention={green}");
        convert_n(d.path(), &[HAIR_FLOW, N_RGBA8, &set])
    };
    let (dx, gl) = (with("directx"), {
        std::fs::remove_dir_all(d.path().join("out")).unwrap();
        with("opengl")
    });
    for (a, b) in dx.iter().zip(&gl) {
        assert_eq!([a[0], a[2], a[3]], [b[0], b[2], b[3]]);
        assert!(b[1].abs_diff(255 - a[1]) <= 1, "{a:?} {b:?}");
    }
}

/// Settings recorded for the plain normal that the packed type cannot use are left out with a note each, whatever layer
/// holds them, and apply again without the helper.
#[test]
fn recorded_settings_do_not_block() {
    use engine::codes::Code::CfgInheritDropped;
    let file = "[files.\"textures/a/x_n\"]\nsubtype = \"normal\"\nformat = \"bc3\"\nheader = \"legacy\"\nalpha.policy = \"remove\"\nchannels.swizzle = \"rgb1\"\n";
    let rule = "[[rules]]\nmatch = { suffix = \"n\" }\noverrides = { format = \"bc3\", header = \"legacy\", alpha = { policy = \"remove\" }, channels = { swizzle = \"rgb1\" } }\n";
    let tag = "[subtypes.hair_normal_flow]\ncolor = { tag = \"srgb\" }\nformat = \"bc5\"\n";
    let four = ["alpha.policy", "channels.swizzle", "format", "header"];
    for (text, fields) in [
        (file, &four[..]),
        (rule, &four[..]),
        (tag, &["color.tag", "format"][..]),
    ] {
        let d = tempfile::tempdir().unwrap();
        normal_png(d.path(), N);
        flow_png(d.path(), N);
        toml(d.path(), text);
        let p = plan(d.path(), Target::Cs, &[HAIR_FLOW]);
        let j = job(&p, "x_n.png");
        assert_eq!(j.status, JobStatus::Ready, "{text}: {:#?}", j.warnings);
        assert_eq!(j.profile.subtype, Subtype::HairNormalFlow);
        assert_eq!(j.profile.format, Format::Bc7);
        assert_eq!(j.profile.color.tag, ColorTag::Unorm);
        assert_eq!(j.profile.header, HeaderForm::Auto);
        assert_eq!(j.profile.alpha.policy, AlphaPolicy::Data);
        assert_eq!(j.profile.channels.swizzle, None);
        let mut dropped: Vec<&str> = codes_of(j, CfgInheritDropped)
            .iter()
            .map(|w| w.data["field"].as_str().unwrap())
            .collect();
        dropped.sort_unstable();
        assert_eq!(dropped, fields, "{text}");
        let (s, ev) = run(p);
        assert_eq!((s.converted, s.failed), (1, 0), "{ev:#?}");
        let kept = std::fs::read_to_string(d.path().join("in/sdc.toml")).unwrap();
        assert_eq!(kept, text);
        if fields.len() == 4 {
            let p = plan(d.path(), Target::Cs, &[]);
            let q = &job(&p, "x_n.png").profile;
            assert_eq!(q.subtype, Subtype::Normal);
            assert_eq!(q.format_requested, Some(Format::Bc3));
            assert_eq!(q.header, HeaderForm::Legacy);
            assert_eq!(q.alpha.policy, AlphaPolicy::Remove);
            assert_eq!(q.channels.swizzle.as_deref(), Some("rgb1"));
        }
    }
}

/// A user preset is a layer above the type's own defaults too, though it is a preset.
#[test]
fn a_user_presets_settings_do_not_block() {
    for (table, from, said) in [
        ("defaults", "preset:mine", "preset mine"),
        (
            "categories.normal",
            "category:normal:mine",
            "preset mine [categories.normal]",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        normal_png(d.path(), N);
        flow_png(d.path(), N);
        let file = d.path().join("mine.toml");
        let text = format!("schema_version = 1\nid = \"mine\"\nversion = \"1\"\nbase = \"cs-quality\"\n[{table}]\nchannels = {{ swizzle = \"rgb1\" }}\nresize_floor = 32\n");
        std::fs::write(&file, text).unwrap();
        let mut r = req(d.path(), Target::Cs, &[HAIR_FLOW]);
        r.preset_files = vec![file];
        r.preset = Some("mine".into());
        let p = plan_of(r).0;
        let j = job(&p, "x_n.png");
        assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
        assert_eq!(j.profile.channels.swizzle, None);
        assert_eq!(j.profile.resize_floor, 32, "the rest of it applies");
        let dropped = codes_of(j, engine::codes::Code::CfgInheritDropped);
        assert_eq!(dropped.len(), 1, "{dropped:?}");
        assert_eq!(dropped[0].data["from"], from);
        let said = format!("`channels.swizzle = rgb1` from {said} is not carried to this output");
        assert_eq!(dropped[0].message, said);
    }
}

#[test]
fn hidden_colour_default_is_not_dropped_when_a_normal_takes_flow() {
    for keep in [false, true] {
        let d = tempfile::tempdir().unwrap();
        normal_png(d.path(), N);
        flow_png(d.path(), N);
        toml(
            d.path(),
            &format!("[defaults]\nalpha.keep_hidden_color = {keep}\n"),
        );
        let p = plan(d.path(), Target::Cs, &[HAIR_FLOW]);
        let j = job(&p, "x_n.png");
        assert_eq!(j.profile.subtype, Subtype::HairNormalFlow);
        let notes = codes_of(j, engine::codes::Code::CfgInheritDropped);
        assert_eq!(notes.len(), usize::from(keep), "{notes:?}");
    }
}

/// RGBA8 has a legacy header, so both settings stay. A refused format over it leaves the layer below in force.
#[test]
fn a_recorded_rgba8_is_kept() {
    use engine::codes::Code::CfgInheritDropped;
    let files = "[files.\"textures/a/x_n\"]\n";
    for (text, notes) in [
        (
            format!("{files}format = \"rgba8\"\nheader = \"legacy\"\n"),
            0,
        ),
        (
            format!(
                "[defaults]\nformat = \"rgba8\"\nheader = \"legacy\"\n{files}format = \"bc5\"\n"
            ),
            1,
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        normal_png(d.path(), N);
        flow_png(d.path(), N);
        toml(d.path(), &text);
        let p = plan(d.path(), Target::Cs, &[HAIR_FLOW]);
        let j = job(&p, "x_n.png");
        assert_eq!(j.status, JobStatus::Ready, "{text}: {:#?}", j.warnings);
        assert_eq!(j.profile.subtype, Subtype::HairNormalFlow);
        assert_eq!(j.profile.format, Format::Rgba8, "{text}");
        assert_eq!(j.profile.header, HeaderForm::Legacy, "{text}");
        assert_eq!(codes_of(j, CfgInheritDropped).len(), notes, "{text}");
    }
}

/// `src` (an `n` px image of vectors) at `x, y` of a `to` px one: linear interpolation, clamped at the ends.
fn bilinear<const C: usize>(
    src: impl Fn(u32, u32) -> [f64; C],
    n: u32,
    to: u32,
    x: u32,
    y: u32,
) -> [f64; C] {
    let axis = |i: u32| {
        let s = (f64::from(i) + 0.5) * f64::from(n) / f64::from(to) - 0.5;
        let at = |v: f64| v.clamp(0.0, f64::from(n - 1)) as u32;
        (at(s.floor()), at(s.floor() + 1.0), s - s.floor())
    };
    let ((x0, x1, tx), (y0, y1, ty)) = (axis(x), axis(y));
    let [a, b, c, d] = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| src(x, y));
    std::array::from_fn(|i| {
        let (top, low) = (a[i] + (b[i] - a[i]) * tx, c[i] + (d[i] - c[i]) * tx);
        top + (low - top) * ty
    })
}

/// A `normal` px `_n` and a `flow` px `_flow` against an f64 reference at the larger size, both decoded from the files'
/// codes. Catches a nearest or wrapped enlarge, and X and Y interpolated without their Z.
fn check_enlarged(normal: u32, flow: u32) {
    let d = tempfile::tempdir().unwrap();
    normal_png(d.path(), normal);
    flow_png(d.path(), flow);
    let sets = [HAIR_FLOW, N_RGBA8, "file:**/x_n.png.mips.edge=clamp"];
    let p = plan(d.path(), Target::Cs, &sets);
    let j = job(&p, "x_n.png");
    let resized = codes_of(j, engine::codes::Code::PackSourceResized);
    assert_eq!(resized.len(), 1, "{:#?}", j.warnings);
    let to = normal.max(flow);
    let got = convert_n(d.path(), &sets);
    assert_eq!(packed_n(d.path()).0, to);
    let unit = |v: [f64; 3]| {
        let len = v.iter().map(|c| c * c).sum::<f64>().sqrt();
        v.map(|c| c / len)
    };
    assert_texels(&got, to, |x, y| {
        let n = bilinear(
            |x, y| unit(unit_normal(x, y).0.map(signed)),
            normal,
            to,
            x,
            y,
        );
        let f = bilinear(
            |x, y| {
                let [r, g, _] = flow_px(x, y).0.map(signed);
                [r, g, 0.0]
            },
            flow,
            to,
            x,
            y,
        );
        let ([nx, ny, _], [fx, fy, _]) = (unit(n), unit(f));
        [nx, ny, fx, fy]
    });
}

#[test]
fn a_larger_flow_enlarges_the_normal() {
    check_enlarged(64, 128);
}

#[test]
fn a_larger_normal_enlarges_the_flow() {
    check_enlarged(128, 64);
}

/// A 2 px flow with +X, -X over +X, +X, enlarged to the 3 px normal: the top row's middle cancels, and so does the middle
/// row's end. Both stay the zero vector, so the 1 px mip is +X. Catches the emitted neutral (0, +1) in the working image,
/// which bends that mip.
#[test]
fn a_cancelling_pair_stays_zero_through_the_enlarge() {
    let d = tempfile::tempdir().unwrap();
    ImageBuffer::from_pixel(3, 3, Rgb([128u8, 128, 255]))
        .save(at(d.path(), "x_n.png"))
        .unwrap();
    ImageBuffer::from_fn(2, 2, |x, y| {
        Rgb([if (x, y) == (1, 0) { 0u8 } else { 255 }, 128, 0])
    })
    .save(at(d.path(), "x_flow.png"))
    .unwrap();
    let sets = [HAIR_FLOW, N_RGBA8, "file:**/x_n.png.mips.edge=clamp"];
    let p = plan(d.path(), Target::Cs, &sets);
    let j = job(&p, "x_n.png");
    let (mut img, mut info) = load_image(&j.input).unwrap();
    apply_fill(&mut img, &mut info, j.fill.as_ref().unwrap(), &j.profile).unwrap();
    assert_eq!((img.width, img.height), (3, 3));
    for i in [1, 5] {
        assert_eq!(img.px[i][2..], [0.5, 0.5], "texel {i}");
    }
    let mut p = j.profile.clone();
    p.mips.levels = MipLevels::Keyword(MipKeyword::None);
    let work = engine::ops::preprocess(img, &p);
    assert_eq!(work.img.width, 3, "no power of two in the way");
    p.mips.levels = MipLevels::Count(2);
    let chain = engine::mips::build_chain(&work, &p);
    let last = chain[1].px[0];
    assert!((last[2] - 1.0).abs() < 0.002, "{last:?}");
    assert!((last[3] - 0.5).abs() < 0.01, "{last:?}");
}

#[test]
fn another_aspect_ratio_is_an_error() {
    let d = tempfile::tempdir().unwrap();
    normal_png(d.path(), N);
    ImageBuffer::from_fn(N, N / 2, flow_px)
        .save(at(d.path(), "x_flow.png"))
        .unwrap();
    let p = plan(d.path(), Target::Cs, &[HAIR_FLOW]);
    assert_eq!(
        job(&p, "x_n.png").status,
        JobStatus::Error {
            codes: vec![engine::codes::Code::PackSizeMismatch]
        }
    );
}

/// An EXR flow, and an EXR normal, whose alpha is neither 0 nor 1: neither is divided by it.
#[test]
fn a_flow_exr_is_read_as_stored() {
    let stored = |v: f64| (v * 0.5 + 0.5) as f32;
    let exr = |d: &Path, name: &str, px: &dyn Fn(u32, u32) -> [f64; 3]| {
        ImageBuffer::from_fn(N, N, |x, y| {
            let [r, g, b] = px(x, y).map(stored);
            Rgba([r, g, b, 0.25 + 0.5 * x as f32 / 63.0])
        })
        .save(at(d, name))
        .unwrap();
    };
    let unit = |x: u32, y: u32| {
        let [nx, ny] = hair_xy(x, y);
        [nx, ny, (1.0 - nx * nx - ny * ny).sqrt()]
    };
    let dir = |x: u32, y: u32| {
        let [fx, fy] = hair_dir(x, y);
        [fx, fy, 0.0]
    };
    for (n_exr, flow_exr) in [(false, true), (true, false)] {
        let d = tempfile::tempdir().unwrap();
        if n_exr {
            exr(d.path(), "x_n.exr", &unit);
        } else {
            normal_png(d.path(), N);
        }
        if flow_exr {
            exr(d.path(), "x_flow.exr", &dir);
        } else {
            flow_png(d.path(), N);
        }
        let got = convert_n(d.path(), &[HAIR_FLOW, N_RGBA8]);
        assert_texels(&got, N, |x, y| {
            let ([nx, ny], [fx, fy]) = (hair_xy(x, y), hair_dir(x, y));
            [nx, ny, fx, fy]
        });
        // The plan's analysis is of the same pixels. Blue is flow X.
        let cache = engine::session::AnalysisCache::default();
        let p = Engine::new()
            .unwrap()
            .plan_cached(
                req(d.path(), Target::Cs, &[HAIR_FLOW, N_RGBA8]),
                &Reporter::new(Arc::new(NullSink), "hair-exr"),
                &CancelToken::default(),
                &cache,
            )
            .unwrap();
        let a = cache.analysis(&p.jobs[0]).expect("the packed analysis");
        for c in 0..4 {
            let codes = || got.iter().map(|p| p[c]);
            let (min, max) = (codes().min().unwrap(), codes().max().unwrap());
            let seen = [a.channels[c].min, a.channels[c].max].map(code);
            assert!(
                seen[0].abs_diff(min) <= 1 && seen[1].abs_diff(max) <= 1,
                "channel {c}: {seen:?}, written {min}..{max}"
            );
        }
    }
}

#[test]
fn a_specular_mask_warns() {
    for (mask, warned) in [(true, 1), (false, 0)] {
        let d = tempfile::tempdir().unwrap();
        ImageBuffer::from_fn(N, N, |x, y| {
            let [r, g, b] = unit_normal(x, y).0;
            Rgba([r, g, b, if mask { (x * 4) as u8 } else { 255 }])
        })
        .save(at(d.path(), "x_n.png"))
        .unwrap();
        flow_png(d.path(), N);
        let p = plan(d.path(), Target::Cs, &[HAIR_FLOW]);
        let j = job(&p, "x_n.png");
        assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
        let w = codes_of(j, engine::codes::Code::PackAlphaReplaced);
        assert_eq!(w.len(), warned, "{:#?}", j.warnings);
        if let [w] = w[..] {
            let said = |s| w.message.contains(s);
            assert!(said("x_n.png") && said("x_flow.png"), "{}", w.message);
        }
    }
}

#[test]
fn if_changed_follows_the_flow() {
    let d = tempfile::tempdir().unwrap();
    normal_png(d.path(), N);
    flow_png(d.path(), N);
    let again = || {
        let mut r = req(d.path(), Target::Cs, &[HAIR_FLOW]);
        r.on_existing = OnExisting::IfChanged;
        let s = run(plan_of(r).0).0;
        (s.converted, s.up_to_date)
    };
    assert_eq!(again(), (1, 0));
    assert_eq!(again(), (0, 1));
    ImageBuffer::from_fn(N, N, |x, y| flow_px(y, x + 9))
        .save(at(d.path(), "x_flow.png"))
        .unwrap();
    assert_eq!(again(), (1, 0));
}

/// Pass 1 loads both files and the fill step loads both again, once: the re-typed job keeps the first fill's cache key.
/// Catches a key that holds the plain normal's sub-type or EXR setting, which misses on every re-plan.
#[test]
fn an_unchanged_replan_loads_nothing() {
    let d = tempfile::tempdir().unwrap();
    normal_png(d.path(), N);
    flow_png(d.path(), N);
    let s = engine::session::Session::new().unwrap();
    let replan = || {
        let p = s
            .plan_and_keep(
                req(d.path(), Target::Cs, &[HAIR_FLOW]),
                &Reporter::new(Arc::new(NullSink), "hair-fill-cache"),
                &CancelToken::default(),
            )
            .unwrap();
        assert_eq!(job(&p, "x_n.png").profile.subtype, Subtype::HairNormalFlow);
        s.cache().loads()
    };
    assert_eq!(replan(), 4);
    assert_eq!(replan(), 4, "no file changed");
    ImageBuffer::from_pixel(N, N, Rgb([255u8, 128, 0]))
        .save(at(d.path(), "x_flow.png"))
        .unwrap();
    assert_eq!(replan(), 4 + 3, "the changed flow, then the fill's two");
    assert_eq!(replan(), 7);
}

const REBUILD_Z: &str = "file:**/x_n.png.channels.reconstruct_z=true";

/// X 0.3 and Y 0.4 with a blue of 0, which is no Z.
fn no_blue_png(d: &Path) {
    let [x, y] = [0.3, 0.4].map(vcode);
    ImageBuffer::from_pixel(N, N, Rgb([x, y, 0]))
        .save(at(d, "x_n.png"))
        .unwrap();
}

/// Rebuild Z says the blue is unusable, so X and Y are taken as they are, wherever the plain normal got the setting. Off,
/// the normal is made unit with its blue. Catches a setting lost with the plain normal's sub-type.
#[test]
fn rebuild_z_keeps_the_blue_out_of_the_packed_normal() {
    for (text, set, xy) in [
        ("", None, [0.6, 0.8]),
        ("", Some(REBUILD_Z), [0.3, 0.4]),
        (
            "[files.\"textures/a/x_n\"]\nchannels.reconstruct_z = true\n",
            None,
            [0.3, 0.4],
        ),
        (
            "[[rules]]\nmatch = { suffix = \"n\" }\noverrides = { channels = { reconstruct_z = true } }\n",
            None,
            [0.3, 0.4],
        ),
        (
            "[defaults]\nchannels = { reconstruct_z = true }\n",
            None,
            [0.3, 0.4],
        ),
        (
            "[subtypes.normal]\nchannels = { reconstruct_z = true }\n",
            None,
            [0.3, 0.4],
        ),
        (
            "[subtypes.normal]\nchannels = { reconstruct_z = true }\n",
            Some("file:**/x_n.png.channels.reconstruct_z=false"),
            [0.6, 0.8],
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        no_blue_png(d.path());
        flow_png(d.path(), N);
        toml(d.path(), text);
        let sets: Vec<&str> = [HAIR_FLOW, N_RGBA8].into_iter().chain(set).collect();
        let got = convert_n(d.path(), &sets);
        eprintln!("{text:?} {set:?}");
        assert_texels(&got, N, |x, y| {
            let [fx, fy] = hair_dir(x, y);
            [xy[0], xy[1], fx, fy]
        });
    }
}

#[test]
fn if_changed_follows_rebuild_z() {
    let d = tempfile::tempdir().unwrap();
    no_blue_png(d.path());
    flow_png(d.path(), N);
    let again = |text: &str| {
        toml(d.path(), text);
        let mut r = req(d.path(), Target::Cs, &[HAIR_FLOW]);
        r.on_existing = OnExisting::IfChanged;
        let s = run(plan_of(r).0).0;
        (s.converted, s.up_to_date)
    };
    for on in [
        "[files.\"textures/a/x_n\"]\nchannels.reconstruct_z = true\n",
        "[subtypes.normal]\nchannels = { reconstruct_z = true }\n",
    ] {
        assert_eq!(again(""), (1, 0), "off, {on}");
        assert_eq!(again(on), (1, 0), "{on}");
        assert_eq!(again(on), (0, 1), "unchanged, {on}");
    }
}

/// The plan's analysis is of the image the run writes, so switching Rebuild Z fills again, once. A two-channel source has
/// it on by itself. Catches a cache key without the setting, and one that misses on every re-plan.
#[test]
fn rebuild_z_fills_again_once() {
    let d = tempfile::tempdir().unwrap();
    no_blue_png(d.path());
    flow_png(d.path(), N);
    let s = engine::session::Session::new().unwrap();
    let replan = |input: &str, sets: &[&str]| {
        let p = s
            .plan_and_keep(
                req(d.path(), Target::Cs, sets),
                &Reporter::new(Arc::new(NullSink), "hair-rebuild-z"),
                &CancelToken::default(),
            )
            .unwrap();
        let red = s.cache().analysis(job(&p, input)).unwrap().channels[0].max;
        (code(red), s.cache().loads())
    };
    let (off, on) = ([HAIR_FLOW], [HAIR_FLOW, REBUILD_Z]);
    let near = |a: u8, v: f64| a.abs_diff(vcode(v)) <= 1;
    let (red, loads) = replan("x_n.png", &off);
    assert!(near(red, 0.6), "{red}");
    let (red, switched) = replan("x_n.png", &on);
    assert!(near(red, 0.3), "{red}");
    assert_eq!(switched, loads + 2, "the fill's two");
    assert_eq!(replan("x_n.png", &on).1, switched, "unchanged");

    std::fs::remove_file(at(d.path(), "x_n.png")).unwrap();
    let desc = engine::dds::DdsDesc {
        width: N,
        height: N,
        format: Format::Rg8,
        srgb: false,
        header: engine::dds::ResolvedHeader::Dx10,
    };
    let texels = [vcode(0.6), vcode(0.3)].repeat((N * N) as usize);
    let bytes = engine::dds::dds_bytes(&desc, &[texels]).unwrap();
    std::fs::write(at(d.path(), "x_n.dds"), bytes).unwrap();
    let sets = [HAIR_FLOW, "file:**/x_n.dds.reencode=true"];
    let first = replan("x_n.dds", &sets);
    assert_eq!(replan("x_n.dds", &sets), first, "RG8, unchanged");
}

/// A float normal of `px` as `x_n.tif`.
fn float_normal(d: &Path, px: [f32; 3]) {
    image::DynamicImage::ImageRgb32F(ImageBuffer::from_pixel(N, N, Rgb(px)))
        .save(at(d, "x_n.tif"))
        .unwrap();
}

/// A constant normal keeps its direction, whichever size its flow has. Without a usable blue, red 1.5 counts as 1 in both
/// (X 1, Y 0.5): catches the enlarge reading X as 2, which gives (251, 158). With one the normal is made unit first, so no
/// code is out of range. The clamp is still reported where the plan can see it.
#[test]
fn a_float_normal_out_of_range_keeps_its_direction_when_enlarged() {
    const REBUILD: &str = "file:**/x_n.tif.channels.reconstruct_z=true";
    for (px, set, want, clamped) in [
        ([1.5, 0.75, 0.9], Some(REBUILD), [242, 185], 1),
        ([0.75, 1.5, 0.9], Some(REBUILD), [185, 242], 1),
        ([-0.5, 0.75, 0.9], Some(REBUILD), [13, 185], 1),
        ([1.5, 0.75, 0.9], None, [244, 157], 0),
    ] {
        let sets: Vec<&str> = [HAIR_FLOW, N_RGBA8].into_iter().chain(set).collect();
        for flow in [N, 2 * N] {
            let d = tempfile::tempdir().unwrap();
            float_normal(d.path(), px);
            flow_png(d.path(), flow);
            let p = plan(d.path(), Target::Cs, &sets);
            let j = job(&p, "x_n.tif");
            let got = convert_n(d.path(), &sets);
            assert_eq!(got.len(), (flow * flow) as usize);
            for p in got {
                assert!(
                    p[0].abs_diff(want[0]) <= 1 && p[1].abs_diff(want[1]) <= 1,
                    "{px:?} {set:?}, flow {flow}: {p:?}, want {want:?}"
                );
            }
            if flow == N {
                let said = codes_of(j, engine::codes::Code::LossClampHdr).len();
                assert_eq!(said, clamped, "{px:?} {set:?}: {:#?}", j.warnings);
            }
        }
    }
}

/// Rulings 10 and 12: the green convention describes the source normal, so the packed one flips as the plain one does,
/// also for a setting on the plain normal's sub-type, and its notes are judged on the same values.
#[test]
fn a_convention_on_the_normals_type_reaches_the_packed_normal() {
    use engine::codes::Code::{CfgGreenConflict, InGreenUnstated};
    let table = |keys: &str| format!("[subtypes.normal]\nchannels = {{ {keys} }}\n");
    let opengl = table("green_convention = \"opengl\"");
    let clash = table("green_convention = \"opengl\", flip_green = false");
    // The convention, and the flip alone.
    for (text, y) in [
        (String::new(), 0.6),
        (opengl.clone(), -0.6),
        (table("flip_green = true"), -0.6),
        (clash.clone(), 0.6),
    ] {
        let d = tempfile::tempdir().unwrap();
        ImageBuffer::from_pixel(N, N, Rgb([0.0, 0.6, 0.8].map(vcode)))
            .save(at(d.path(), "x_n.png"))
            .unwrap();
        flow_png(d.path(), N);
        toml(d.path(), &text);
        let got = convert_n(d.path(), &[HAIR_FLOW, N_RGBA8]);
        assert!(got[0][1].abs_diff(vcode(y)) <= 1, "{text}: {:?}", got[0]);
    }
    for (text, unstated, conflict) in [(String::new(), 1, 0), (opengl, 0, 0), (clash, 0, 1)] {
        let d = tempfile::tempdir().unwrap();
        ImageBuffer::from_fn(N, N, unit_normal)
            .save(at(d.path(), "x_normal.png"))
            .unwrap();
        flow_png(d.path(), N);
        toml(d.path(), &text);
        for sets in [&[][..], &[HAIR_FLOW][..]] {
            let p = plan(d.path(), Target::Cs, sets);
            let j = job(&p, "x_normal.png");
            assert_eq!(j.fill.is_some(), !sets.is_empty());
            assert_eq!(
                codes_of(j, InGreenUnstated).len(),
                unstated,
                "{text} {sets:?}"
            );
            assert_eq!(
                codes_of(j, CfgGreenConflict).len(),
                conflict,
                "{text} {sets:?}"
            );
        }
        let p = plan(d.path(), Target::Cs, &[HAIR_FLOW]);
        let plain = plan(d.path(), Target::Cs, &[]);
        for key in ["channels.green_convention", "channels.flip_green"] {
            assert_eq!(
                job(&p, "x_normal.png").provenance.get(key),
                job(&plain, "x_normal.png").provenance.get(key),
                "{text} {key}"
            );
        }
        for p in [&p, &plain] {
            let forced = job(p, "x_normal.png").flip_green_forced;
            assert_eq!(forced, text.contains("flip_green"), "{text}");
        }
    }
}

#[test]
fn if_changed_follows_the_green_convention_of_the_normals_type() {
    let d = tempfile::tempdir().unwrap();
    normal_png(d.path(), N);
    flow_png(d.path(), N);
    let again = |text: &str| {
        toml(d.path(), text);
        let mut r = req(d.path(), Target::Cs, &[HAIR_FLOW]);
        r.on_existing = OnExisting::IfChanged;
        let s = run(plan_of(r).0).0;
        (s.converted, s.up_to_date)
    };
    let opengl = "[subtypes.normal]\nchannels = { green_convention = \"opengl\" }\n";
    assert_eq!(again(""), (1, 0));
    assert_eq!(again(opengl), (1, 0));
    assert_eq!(again(opengl), (0, 1));
}

/// Both codes are under the threshold of a direction, so they are the same flow: none. The first columns decide whether
/// the edges wrap, and a wrapped enlarge to 64 px reaches the last column.
#[test]
fn a_flow_without_direction_is_the_same_in_any_code() {
    const M: u32 = 61;
    let written = |none: [u8; 2]| {
        let d = tempfile::tempdir().unwrap();
        ImageBuffer::from_pixel(M, M, Rgb([128u8, 128, 255]))
            .save(at(d.path(), "x_n.png"))
            .unwrap();
        ImageBuffer::from_fn(M, M, |x, _| {
            let [r, g] = match x {
                0 | 1 => none,
                60 => [255, 128],
                _ => [127, 255],
            };
            Rgb([r, g, 0])
        })
        .save(at(d.path(), "x_flow.png"))
        .unwrap();
        let edge = "file:**/x_n.png.mips.edge=auto";
        let got = convert_n(d.path(), &[HAIR_FLOW, N_RGBA8, edge]);
        (got[0], std::fs::read(out(d.path(), "x_n.dds")).unwrap())
    };
    let (a, b) = (written([126, 128]), written([128, 128]));
    assert_eq!(a.0, b.0, "the first texel");
    assert!(a.1 == b.1, "the files differ");
}

/// A broken sample is replaced as Preprocess does, before the arithmetic: NaN red is X = -1, so (NaN, 0.5, 1) is the unit
/// vector of (-1, 0, 1), and a flow of (NaN, 0.5) points along -X. Only the samples read are counted, also on a cached
/// plan.
#[test]
fn broken_samples_are_replaced_before_the_packing() {
    use engine::codes::Code::InNonfinite;
    let texels = u64::from(N * N);
    let broken_flow = |d: &Path| {
        let px = Rgb([f32::NAN, 0.5, f32::NAN]);
        image::DynamicImage::ImageRgb32F(ImageBuffer::from_pixel(N, N, px))
            .save(at(d, "x_flow.tif"))
            .unwrap();
    };
    let x = -std::f64::consts::FRAC_1_SQRT_2;
    for (normal, flow_broken, want, samples) in [
        ([f32::NAN, 0.5, 1.0], false, [vcode(x), 128], texels),
        ([0.5, 0.5, 1.0], true, [128, 128], texels),
        ([f32::NAN, 0.5, 1.0], true, [vcode(x), 128], 2 * texels),
    ] {
        let d = tempfile::tempdir().unwrap();
        float_normal(d.path(), normal);
        if flow_broken {
            broken_flow(d.path());
        } else {
            flow_png(d.path(), N);
        }
        let s = engine::session::Session::new().unwrap();
        let mut loads = vec![];
        for _ in 0..2 {
            let p = s
                .plan_and_keep(
                    req(d.path(), Target::Cs, &[HAIR_FLOW, N_RGBA8]),
                    &Reporter::new(Arc::new(NullSink), "hair-broken"),
                    &CancelToken::default(),
                )
                .unwrap();
            let j = job(&p, "x_n.tif");
            let w = codes_of(j, InNonfinite);
            assert_eq!(w.len(), 1, "{:#?}", j.warnings);
            assert_eq!(w[0].data["samples"], samples);
            loads.push(s.cache().loads());
        }
        assert_eq!(loads[0], loads[1], "the second plan is cached");
        for p in convert_n(d.path(), &[HAIR_FLOW, N_RGBA8]) {
            assert!(
                p[0].abs_diff(want[0]) <= 1 && p[1].abs_diff(want[1]) <= 1,
                "{p:?}, want {want:?}"
            );
            if flow_broken {
                assert!(p[2] == 0 && p[3].abs_diff(128) <= 1, "{p:?}");
            }
        }
    }
}

/// BC7 has no legacy header. Each layer that asks for one is left out with its own note, and the layer below stays, with
/// its provenance.
#[test]
fn a_refused_header_leaves_the_layer_below_in_force() {
    use engine::codes::Code::CfgInheritDropped;
    let d = tempfile::tempdir().unwrap();
    normal_png(d.path(), N);
    flow_png(d.path(), N);
    let base = "[defaults]\nheader = \"dx10\"\n";
    let rule = "[[rules]]\nmatch = { suffix = \"n\" }\noverrides = { format = \"bc3\", header = \"legacy\" }\n";
    let file = "[files.\"textures/a/x_n\"]\nformat = \"bc3\"\nheader = \"legacy\"\n";
    let planned = |text: String| {
        toml(d.path(), &text);
        let p = plan(d.path(), Target::Cs, &[HAIR_FLOW]);
        job(&p, "x_n.png").clone()
    };
    let below = planned(base.into());
    for (text, layers) in [
        (format!("{base}{file}"), 1),
        (format!("{base}{rule}{file}"), 2),
    ] {
        let j = planned(text.clone());
        assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
        assert_eq!(j.profile.header, HeaderForm::Dx10, "{text}");
        assert_eq!(j.provenance.get("header"), below.provenance.get("header"));
        assert_eq!(j.profile, below.profile, "{text}");
        let notes = codes_of(&j, CfgInheritDropped);
        let headers = notes.iter().filter(|w| w.data["field"] == "header");
        assert_eq!(headers.count(), layers, "{text}: {notes:?}");
    }
}

/// The type's own `alpha` values are its sub-type table's, not the generic ones a user preset's `[defaults]` sit on.
#[test]
fn a_user_presets_alpha_is_judged_against_the_packed_type() {
    for (alpha, dropped) in [
        ("policy = \"data\", exr_straight = true", &[][..]),
        ("policy = \"remove\"", &["alpha.policy"][..]),
        ("exr_straight = false", &["alpha.exr_straight"][..]),
    ] {
        let d = tempfile::tempdir().unwrap();
        normal_png(d.path(), N);
        flow_png(d.path(), N);
        let file = d.path().join("mine.toml");
        let text = format!("schema_version = 1\nid = \"mine\"\nversion = \"1\"\nbase = \"cs-quality\"\n[defaults]\nalpha = {{ {alpha} }}\n");
        std::fs::write(&file, text).unwrap();
        let mut r = req(d.path(), Target::Cs, &[HAIR_FLOW]);
        r.preset_files = vec![file];
        r.preset = Some("mine".into());
        let p = plan_of(r).0;
        let j = job(&p, "x_n.png");
        assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
        assert_eq!(j.profile.alpha.policy, AlphaPolicy::Data);
        assert!(j.profile.alpha.exr_straight);
        let notes: Vec<&str> = codes_of(j, engine::codes::Code::CfgInheritDropped)
            .iter()
            .map(|w| w.data["field"].as_str().unwrap())
            .collect();
        assert_eq!(notes, dropped, "{alpha}");
    }
}

/// A complete preset with no built-in below it packs too: what the type refuses of it is replaced by the type's own
/// value, and nothing else is. Catches a refused field left without a value, and the whole built-in base put under it.
#[test]
fn a_standalone_preset_packs_a_flow() {
    const BASE: &str = include_str!("../../../presets/sdc-base.toml");
    let (_, rest) = BASE.split_once("[defaults]").unwrap();
    let (defaults, _) = rest.split_once("[subtypes.").unwrap();
    let defaults = defaults.replace("effort = \"default\"", "effort = \"fast\"");
    let typed = |t: &str| format!("[subtypes.hair_normal_flow]\n{t}\n");
    let mut wrong = vec![];
    for (packed, dropped) in [
        (String::new(), &["alpha.policy"][..]),
        (
            typed("format = \"bc5\"\ncolor.tag = \"srgb\"\nheader = \"legacy\""),
            &["alpha.policy", "color.tag", "format", "header"][..],
        ),
        (typed("alpha.policy = \"data\""), &["alpha.policy"][..]),
    ] {
        let d = tempfile::tempdir().unwrap();
        normal_png(d.path(), N);
        flow_png(d.path(), N);
        let file = d.path().join("mine.toml");
        let head = "schema_version = 1\nid = \"mine\"\nversion = \"1\"\ntarget = \"cs\"\n";
        std::fs::write(&file, format!("{head}[defaults]{defaults}{packed}")).unwrap();
        let planned = |sets: &[&str]| {
            let mut r = req(d.path(), Target::Cs, sets);
            r.preset_files = vec![file.clone()];
            r.preset = Some("mine".into());
            job(&plan_of(r).0, "x_n.png").clone()
        };
        let plain = planned(&[]);
        assert_eq!(plain.status, JobStatus::Ready, "{:#?}", plain.warnings);
        assert_eq!(plain.profile.subtype, Subtype::Normal);
        assert_eq!(plain.profile.encoder.effort, Effort::Fast);
        let j = planned(&[HAIR_FLOW]);
        if j.status != JobStatus::Ready {
            wrong.push((packed, format!("{:?}", j.warnings)));
            continue;
        }
        let p = &j.profile;
        assert_eq!(p.subtype, Subtype::HairNormalFlow);
        assert_eq!(p.alpha.policy, AlphaPolicy::Data, "{packed}");
        assert_eq!(p.alpha.threshold, 127, "{packed}");
        assert!(p.alpha.exr_straight, "{packed}");
        assert_eq!((p.format, p.color.tag), (Format::Bc7, ColorTag::Unorm));
        assert_eq!(p.header, engine::dds::HeaderForm::Auto, "{packed}");
        assert_eq!(p.encoder, plain.profile.encoder, "{packed}");
        let mut notes: Vec<&str> = codes_of(&j, engine::codes::Code::CfgInheritDropped)
            .iter()
            .map(|w| w.data["field"].as_str().unwrap())
            .collect();
        notes.sort_unstable();
        assert_eq!(notes, dropped, "{packed}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Rulings 11 and 12: what the plain `_n` says about its own pixels is still said once a flow is packed into it, and
/// only that (Note PQ3): a flat normal packed with a +Y flow is grey (128, 128, 128) and far from unit length as RGB.
#[test]
fn the_source_normals_warnings_stay() {
    use engine::codes::Code::{ChanNormalLength, SugContradiction};
    let bad_blue = [0.3, 0.4, -1.0].map(vcode);
    let up = Some([128u8, 255, 0]);
    for (px, rebuild, codes, flow) in [
        ([128, 128, 255], false, &[][..], None),
        ([128, 128, 255], false, &[][..], up),
        (
            [160; 3],
            false,
            &[SugContradiction, ChanNormalLength][..],
            up,
        ),
        (
            [160; 3],
            false,
            &[SugContradiction, ChanNormalLength][..],
            None,
        ),
        (bad_blue, false, &[ChanNormalLength][..], None),
        (bad_blue, true, &[][..], None),
    ] {
        let d = tempfile::tempdir().unwrap();
        ImageBuffer::from_pixel(N, N, Rgb(px))
            .save(at(d.path(), "x_n.png"))
            .unwrap();
        match flow {
            Some(f) => ImageBuffer::from_pixel(N, N, Rgb(f))
                .save(at(d.path(), "x_flow.png"))
                .unwrap(),
            None => flow_png(d.path(), N),
        }
        for role in [&[][..], &[HAIR_FLOW][..]] {
            let mut sets = role.to_vec();
            sets.extend(rebuild.then_some(REBUILD_Z));
            let p = plan(d.path(), Target::Cs, &sets);
            let j = job(&p, "x_n.png");
            assert_eq!(j.fill.is_some(), !role.is_empty());
            assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
            for c in [SugContradiction, ChanNormalLength] {
                let want = usize::from(codes.contains(&c));
                assert_eq!(codes_of(j, c).len(), want, "{px:?} {flow:?} {sets:?} {c:?}");
            }
        }
    }
}

/// One export folder under `if-changed`: the flow as its own file, packed, and as its own file again. Packing neither
/// deletes nor rewrites the `_flow.dds` of the first export, and unpacking brings it up to date.
#[test]
fn a_flow_is_exported_again_once_the_helper_is_off() {
    let d = tempfile::tempdir().unwrap();
    normal_png(d.path(), N);
    flow_png(d.path(), N);
    let export = |sets: &[&str]| {
        let mut r = req(d.path(), Target::Cs, sets);
        r.on_existing = OnExisting::IfChanged;
        let (s, ev) = run(plan_of(r).0);
        assert_eq!(s.failed, 0, "{ev:#?}");
        let m = engine::manifest::Manifest::at(&d.path().join("out"));
        ((s.converted, s.up_to_date), m.load().unwrap())
    };
    let bytes = |name: &str| std::fs::read(out(d.path(), name)).unwrap();
    let entry = |m: &std::collections::BTreeMap<String, engine::manifest::ManifestEntry>,
                 name: &str| {
        let hits: Vec<_> = m.values().filter(|e| e.output.ends_with(name)).collect();
        assert_eq!(hits.len(), 1, "{name}: {:?}", m.keys());
        hits[0].clone()
    };

    let (n, m) = export(&[]);
    assert_eq!(n, (2, 0));
    let (flow, normal) = (bytes("x_flow.dds"), bytes("x_n.dds"));
    let (flow_entry, normal_entry) = (entry(&m, "x_flow.dds"), entry(&m, "x_n.dds"));

    let (n, m) = export(&[HAIR_FLOW]);
    assert_eq!(n, (1, 0));
    assert_ne!(bytes("x_n.dds"), normal, "packed");
    assert_eq!(
        entry(&m, "x_n.dds").sources[0].fill.as_deref(),
        Some("ba:rg")
    );
    assert_eq!(bytes("x_flow.dds"), flow, "the earlier export stays");
    assert_eq!(entry(&m, "x_flow.dds"), flow_entry);

    ImageBuffer::from_fn(N, N, |x, y| flow_px(y, x + 9))
        .save(at(d.path(), "x_flow.png"))
        .unwrap();
    assert_eq!(export(&[HAIR_FLOW]).0, (1, 0), "the edited flow");
    assert_eq!(bytes("x_flow.dds"), flow);

    let (n, m) = export(&[]);
    assert_eq!(n, (2, 0));
    assert_eq!(bytes("x_n.dds"), normal, "the plain normal is back");
    let back = entry(&m, "x_n.dds");
    assert_eq!(
        (back.sources, back.profile_sha256),
        (normal_entry.sources, normal_entry.profile_sha256)
    );
    let restored = entry(&m, "x_flow.dds");
    assert_ne!(bytes("x_flow.dds"), flow, "from the edited source");
    assert_ne!(restored.source_sha256, flow_entry.source_sha256);
    let hash = engine::publish::sha256_hex(&bytes("x_flow.dds"));
    assert_eq!(restored.output_sha256.as_deref(), Some(hash.as_str()));
    assert_eq!(export(&[]).0, (0, 2));
}

/// Note DY: a helper fills the texture of its own stem without the last segment. A hand-set `rock_01_detail`, which
/// grouping has in `rock_01` already (Note GW1), stays there and does not move on to `rock`.
#[test]
fn a_hand_set_helper_in_a_numbered_set_fills_that_set() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "rock.png");
    rgb(d.path(), "rock_01.png");
    checker(d.path(), "rock_01_detail.png", 0, 255);
    let sets = [
        "file:**/rock.png.subtype=diffuse",
        "file:**/rock_01.png.subtype=diffuse",
        "file:**/rock_01_detail.png.helper.role=opacity",
        "alpha.policy=blend",
    ];
    run(plan(d.path(), Target::Cs, &sets));
    let m = engine::manifest::Manifest::at(&d.path().join("out"))
        .load()
        .unwrap();
    let filled: Vec<_> = m
        .values()
        .filter(|e| e.sources.iter().any(|s| s.fill.is_some()))
        .map(|e| e.output.as_str())
        .collect();
    assert_eq!(filled, ["textures/a/rock_01.dds"]);
}

/// An AO that both fills the diffuse's alpha and packs into a refused `_rmaos`: when the fill fails, it ends as the
/// filled helper it is, and is not skipped a second way.
#[test]
fn a_dual_use_helper_of_a_failed_fill_ends_as_a_helper() {
    let d = tempfile::tempdir().unwrap();
    rgb(d.path(), "fillboom.png");
    for name in [
        "fillboom_roughness.png",
        "fillboom_metallic.png",
        "fillboom_ao.png",
    ] {
        checker(d.path(), name, 0, 255);
    }
    toml(
        d.path(),
        "[files.\"textures/a/fillboom_ao\"]\nhelper.fills = [\"diffuse.a\", \"rmaos.b\"]\n",
    );
    let _one = PANIC_HOOK.lock().unwrap_or_else(|e| e.into_inner());
    // The fill step is named by the output (pass 1 by the input), so only it panics.
    std::env::set_var("SDC_TEST_PANIC_ON_PLAN", "fillboom.dds@load");
    let _hook = HookVar("SDC_TEST_PANIC_ON_PLAN");
    let mut r = req(
        d.path(),
        Target::Cs,
        &["file:**/fillboom.png.subtype=diffuse", "alpha.policy=blend"],
    );
    r.output_paths.insert(
        engine::sets::OutputKey::Packed {
            set: "textures/a/fillboom".into(),
            suffix: "rmaos".into(),
        },
        "textures/a/fillboom.dds".into(),
    );
    let (p, plan_ev) = plan_of(r);
    // Premise: the fill step failed, so no job fills the target.
    assert!(
        p.failed.iter().any(|f| f.path.ends_with("fillboom.png")),
        "{:?}",
        p.failed
    );
    assert!(p.jobs.iter().all(|j| !j.input.ends_with("fillboom.png")));
    let (_, run_ev) = run(p);
    let all: Vec<&EngineEvent> = plan_ev.iter().chain(&run_ev).collect();
    let t = terminal(all.iter().copied(), "fillboom_ao.png");
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(filled_into(t[0], "/fillboom.dds"), "{t:?}");
}
