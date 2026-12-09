//! Note IP: BC5 is an allowed format for a TruePBR set's `_n` (`pbr_normal`) under cs. The file is a BC5 UNORM DDS
//! whose red and green are the source's X and Y, and the set's `_rmaos` does not depend on the `_n`'s format.
use engine::api::*;
use engine::codes::Severity;
use engine::config::*;
use engine::dds::{read_dds, DdsPixelFormat};
use engine::decode::{decode_level, Decoded};
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, JobStatus};
use image::{ImageBuffer, Rgb, Rgba};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const SIZE: u32 = 32;

/// A unit-length DirectX normal map whose X and Y differ and change from texel to texel, so a swapped channel or a
/// flipped green moves the decoded red and green far past BC5's error.
fn source_n(dir: &Path) -> PathBuf {
    let p = dir.join("in/textures/pbr/iron_n.png");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(SIZE, SIZE, |x, y| {
        let nx = 0.6 * (x as f32 * 0.35 + y as f32 * 0.2).sin();
        let ny = 0.3 + 0.3 * (x as f32 * 0.15 - y as f32 * 0.3).cos();
        let nz = (1.0 - nx * nx - ny * ny).sqrt();
        let e = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u8;
        Rgb([e(nx), e(ny), e(nz)])
    })
    .save(&p)
    .unwrap();
    p
}

fn source_rmaos(dir: &Path) {
    let p = dir.join("in/textures/pbr/iron_rmaos.png");
    ImageBuffer::from_fn(SIZE, SIZE, |x, _| Rgba([(x * 6) as u8, 0, 200, 255]))
        .save(p)
        .unwrap();
}

/// Plans and runs the set into `<dir>/<out>` with `sets`, validation on; the plan must have no Blocking warning.
fn convert(dir: &Path, out: &str, sets: &[&str]) -> BatchSummary {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join(out), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.validate = true;
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    let engine = Engine::new().unwrap();
    let plan = engine
        .plan(
            req,
            &Reporter::new(Arc::new(NullSink), "bc5"),
            &CancelToken::default(),
        )
        .unwrap();
    for j in &plan.jobs {
        assert_eq!(
            j.status,
            JobStatus::Ready,
            "{:?}: {:?}",
            j.output,
            j.warnings
        );
        assert!(
            j.warnings.iter().all(|w| w.severity < Severity::Blocking),
            "{:?}",
            j.warnings
        );
    }
    engine
        .run(
            plan,
            &Reporter::new(Arc::new(NullSink), "bc5"),
            &CancelToken::default(),
        )
        .unwrap()
}

fn decoded_mip0(path: &Path) -> (DdsPixelFormat, Vec<[u8; 4]>) {
    let f = read_dds(&std::fs::read(path).unwrap()).unwrap();
    let (w, h, r) = f.levels[0].clone();
    let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
        panic!("LDR expected")
    };
    (f.format, px)
}

/// The decoded X and Y of the written `_n` match the source's within BC5's error.
fn assert_xy_kept(dir: &Path, px: &[[u8; 4]]) {
    let src = image::open(dir.join("in/textures/pbr/iron_n.png"))
        .unwrap()
        .to_rgb8();
    let (mut worst, mut sum) = (0u8, 0u32);
    for (i, t) in px.iter().enumerate() {
        let s = src.get_pixel(i as u32 % SIZE, i as u32 / SIZE);
        for c in 0..2 {
            let diff = t[c].abs_diff(s[c]);
            worst = worst.max(diff);
            sum += u32::from(diff);
        }
    }
    let mean = f64::from(sum) / (px.len() * 2) as f64;
    assert!(worst <= 12 && mean <= 3.0, "worst {worst}, mean {mean}");
}

/// The RED is the first `convert`: the plan's `_n` blocks on FMT-BC5-NORMAL before the change. Green convention is
/// DirectX (no flip) and the source is unit length, which BC5's unit base keeps.
#[test]
fn a_pbr_normal_converts_to_bc5_and_keeps_x_and_y() {
    let d = tempfile::tempdir().unwrap();
    source_n(d.path());
    source_rmaos(d.path());
    let s = convert(d.path(), "bc5", &["file:**/iron_n.png.format=bc5"]);
    assert_eq!((s.converted, s.failed), (2, 0), "{s:?}");
    let (format, px) = decoded_mip0(&d.path().join("bc5/textures/pbr/iron_n.dds"));
    assert_eq!(format, Format::Bc5.pixel_format(false));

    assert_xy_kept(d.path(), &px);

    // The bake and the pack read the `_n` source, never its output (R9): the `_rmaos` bytes are the same as
    // beside a BC7 `_n`.
    let s = convert(d.path(), "bc7", &[]);
    assert_eq!((s.converted, s.failed), (2, 0), "{s:?}");
    let (bc7_format, _) = decoded_mip0(&d.path().join("bc7/textures/pbr/iron_n.dds"));
    assert_ne!(bc7_format, format);
    assert_eq!(
        std::fs::read(d.path().join("bc5/textures/pbr/iron_rmaos.dds")).unwrap(),
        std::fs::read(d.path().join("bc7/textures/pbr/iron_rmaos.dds")).unwrap()
    );
}

/// Note IR: an Advanced Skin set's `_n` is a `pbr_normal` that CS rebuilds Z for (PR 3404), so BC5 plans Ready and
/// converts to a BC5 file with X and Y kept, as in a PBR set. The RED is the Blocked plan the old rule gave it; the
/// same file under `Default` still blocks.
#[test]
fn an_advanced_skin_normal_converts_to_bc5() {
    let d = tempfile::tempdir().unwrap();
    source_n(d.path());
    let engine = Engine::new().unwrap();
    let plan_with = |shader: engine::shader::Shader, out: &str| {
        let mut req = BatchRequest::new(vec![d.path().join("in")], d.path().join(out), Target::Cs);
        req.recursive = true;
        req.accept = AcceptSuggestions::High;
        req.validate = true;
        req.overrides = [
            "file:**/iron_n.png.subtype=pbr_normal",
            "file:**/iron_n.png.format=bc5",
        ]
        .iter()
        .map(|s| parse_set(s).unwrap())
        .collect();
        req.set_shaders.insert("textures/pbr/iron".into(), shader);
        engine
            .plan(
                req,
                &Reporter::new(Arc::new(NullSink), "bc5"),
                &CancelToken::default(),
            )
            .unwrap()
    };
    let plan = plan_with(engine::shader::Shader::Default, "blocked");
    let n = &plan.jobs[0];
    assert_eq!(n.profile.format, Format::Bc5, "{:?}", n.warnings);
    assert_eq!(
        n.status,
        JobStatus::Blocked {
            codes: vec![engine::codes::Code::FmtBc5Normal]
        },
        "{:?}",
        n.warnings
    );

    let plan = plan_with(engine::shader::Shader::AdvancedSkin, "skin");
    let picks: Vec<_> = plan.shaders.values().map(|p| p.shader).collect();
    assert_eq!(picks, [engine::shader::Shader::AdvancedSkin]);
    let n = &plan.jobs[0];
    assert_eq!(n.profile.format, Format::Bc5, "{:?}", n.warnings);
    assert_eq!(n.status, JobStatus::Ready, "{:?}", n.warnings);
    assert!(n.warnings.iter().all(|w| w.severity < Severity::Blocking));
    let s = engine
        .run(
            plan,
            &Reporter::new(Arc::new(NullSink), "bc5"),
            &CancelToken::default(),
        )
        .unwrap();
    assert_eq!((s.converted, s.failed), (1, 0), "{s:?}");
    let (format, px) = decoded_mip0(&d.path().join("skin/textures/pbr/iron_n.dds"));
    assert_eq!(format, Format::Bc5.pixel_format(false));
    assert_xy_kept(d.path(), &px);
}
