//! Note NC3 on the bundled Community Shaders: a non-PBR colour map in BC6H renders as bright as its BC7 UNORM form,
//! and a PBR albedo in BC6H as bright as its BC7 `_SRGB` form (design, Verification). Each texture is a 16-bit source
//! the engine encodes, drawn on the built-in sphere with features on. `render_*`: run alone with `--test-threads=1`.
use engine::api::*;
use engine::config::{Format, HeaderForm, Target};
use engine::dds::{dds_bytes, resolve_header, DdsDesc};
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, JobStatus};
use image::{DynamicImage, ImageBuffer, Rgb};
use nif::material::MaterialState;
use render3d::scene::Scene;
use render3d::{Builtin, Renderer, ShaderSource, ShapeStatus};
use std::sync::Arc;

const SIDE: u32 = 128;

/// A 64 x 64 smooth mid-tone gradient in stored (sRGB) 16-bit values, each scaled by `scale`.
fn gradient(scale: f32) -> DynamicImage {
    let v = |f: f32| (f * scale * 65535.0).round() as u16;
    DynamicImage::ImageRgb16(ImageBuffer::from_fn(64, 64, |x, y| {
        let (x, y) = (x as f32 / 63.0, y as f32 / 63.0);
        Rgb([v(0.3 + 0.3 * x), v(0.35 + 0.25 * y), v(0.45)])
    }))
}

/// `img` converted under cs as `textures/t/grad.png` with `sets`, at effort veryslow with the tent filter; the DDS bytes.
fn encode(img: &DynamicImage, sets: &[&str]) -> Vec<u8> {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in/textures/t/grad.png");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    img.save(&src).unwrap();
    let mut req = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.on_existing = OnExisting::Overwrite;
    req.overrides = sets
        .iter()
        .chain(&["encoder.effort=veryslow", "mips.filter=tent"])
        .map(|s| parse_set(s).unwrap())
        .collect();
    let e = Engine::new().unwrap();
    let rep = Reporter::new(Arc::new(NullSink), "t");
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    assert_eq!(plan.jobs.len(), 1);
    let j = &plan.jobs[0];
    assert_eq!(j.status, JobStatus::Ready, "{sets:?}: {:?}", j.warnings);
    let summary = e.run(plan, &rep, &CancelToken::default()).unwrap();
    assert_eq!(summary.converted, 1, "{sets:?}: {summary:?}");
    std::fs::read(d.path().join("out/textures/t/grad.dds")).unwrap()
}

/// A white 4 x 4 RGBA8 DDS: the mask's third render, so only texels the texture lights are compared.
fn white() -> Vec<u8> {
    let d = DdsDesc {
        width: 4,
        height: 4,
        format: Format::Rgba8,
        srgb: false,
        header: resolve_header(Format::Rgba8, false, HeaderForm::Auto),
    };
    dds_bytes(&d, &[vec![255; 64]]).unwrap()
}

/// The TruePBR RMAOS of render3d's `projected.rs` (`grey_pbr`): roughness 0.9, metal 0, AO 1, specular 0.04. Without
/// it the default RMAOS (specular 1) leaves the albedo almost no part in the frame.
const RMAOS: &str = "textures/bc6h/grey_rmaos.dds";

fn rmaos() -> Vec<u8> {
    let d = DdsDesc {
        width: 4,
        height: 4,
        format: Format::Rgba8,
        srgb: false,
        header: resolve_header(Format::Rgba8, false, HeaderForm::Auto),
    };
    dds_bytes(&d, &[[230, 0, 255, 10].repeat(16)]).unwrap()
}

/// One frame of the built-in sphere with `m`, its slot 0 bound to `dds` under a path of its own (`name`).
fn frame(r: &mut Renderer, mut m: MaterialState, name: &str, dds: &[u8]) -> Vec<u8> {
    let canon = format!("textures/bc6h/{name}.dds");
    m.set_slot_raw(0, &format!(r"textures\bc6h\{name}.dds"));
    let grey = rmaos();
    let rep = r.load_builtin(Builtin::Sphere, m, &|p| {
        if p == canon {
            Some(dds.to_vec())
        } else {
            (p == RMAOS).then(|| grey.clone())
        }
    });
    assert!(
        rep.errors.is_empty() && rep.compile_errors.is_empty(),
        "{name}: {rep:?}"
    );
    assert!(!rep.missing_textures.contains(&canon), "{name}: {rep:?}");
    assert_eq!((rep.shapes, rep.pending), (1, 0), "{name}: {rep:?}");
    assert_eq!(r.shapes()[0].status, ShapeStatus::Drawing, "{name}");
    // Half the neutral sun keeps the lit side below white, where the frame still follows the texture.
    let scene = Scene {
        sun_brightness: 0.5,
        ..Scene::neutral()
    };
    r.render(&scene, SIDE, SIDE).unwrap()
}

/// Texel `i` of an RGBA8 frame is lit: its RGB sum is above 12 (the background is black).
fn lit(f: &[u8], i: usize) -> bool {
    f[i * 4..i * 4 + 3]
        .iter()
        .map(|&c| u32::from(c))
        .sum::<u32>()
        > 12
}

/// Texels lit in every frame, with their four neighbours: the sphere's interior, off its silhouette.
fn interior(frames: &[&[u8]]) -> Vec<bool> {
    let n = SIDE as usize;
    let lit_in_all = |i: usize| frames.iter().all(|f| lit(f, i));
    (0..n * n)
        .map(|i| {
            let (x, y) = (i % n, i / n);
            let inside = x > 0 && y > 0 && x + 1 < n && y + 1 < n;
            inside && [i, i - 1, i + 1, i - n, i + n].into_iter().all(lit_in_all)
        })
        .collect()
}

/// The mean display level of RGB over the masked texels.
fn masked_mean(f: &[u8], mask: &[bool]) -> f64 {
    let (sum, n) =
        mask.iter()
            .enumerate()
            .filter(|(_, &m)| m)
            .fold((0u64, 0u64), |(s, n), (i, _)| {
                (
                    s + f[i * 4..i * 4 + 3]
                        .iter()
                        .map(|&c| u64::from(c))
                        .sum::<u64>(),
                    n + 3,
                )
            });
    sum as f64 / n as f64
}

/// The `subtype` gradient in BC6H against BC7 tagged `bc7_tag`, both drawn with `m`: the masked means differ by at most
/// 2 display levels (hand value). A white texture and a 25 % darker BC7 show that the texture decides the mean.
fn same_brightness(subtype: &str, bc7_tag: &str, mut m: MaterialState) {
    // CS scales the specular level by glossiness on PBR; the default 80 can make the diffuse black (render3d's
    // `projected.rs`, `grey_pbr`). Set on every material, as the brief's render fixture says.
    m.params.glossiness = 1.0;
    let st = format!("subtype={subtype}");
    let tag = format!("color.tag={bc7_tag}");
    let bc7 = encode(&gradient(1.0), &[&st, "format=bc7", &tag]);
    let bc6h = encode(&gradient(1.0), &[&st, "format=bc6h_uf16", "color.tag=n/a"]);
    let dark = encode(&gradient(0.75), &[&st, "format=bc7", &tag]);
    let cache = tempfile::tempdir().unwrap();
    let mut r = Renderer::with_source(ShaderSource::Bundled, cache.path().to_path_buf()).unwrap();
    r.set_features_on(true);
    let f7 = frame(&mut r, m.clone(), "bc7", &bc7);
    let f6 = frame(&mut r, m.clone(), "bc6h", &bc6h);
    let fw = frame(&mut r, m.clone(), "white", &white());
    let fd = frame(&mut r, m, "dark", &dark);
    let mask = interior(&[&f7, &f6, &fw]);
    let texels = mask.iter().filter(|&&m| m).count();
    assert!(texels > 1000, "{subtype}: {texels} interior texels");
    let [m7, m6, mw, md] = [&f7, &f6, &fw, &fd].map(|f| masked_mean(f, &mask));
    println!("{subtype}: bc7 {m7:.2}, bc6h {m6:.2}, white {mw:.2}, 25 % darker {md:.2} over {texels} texels");
    assert!(mw > m7 + 10.0, "{subtype}: white {mw:.2}, bc7 {m7:.2}");
    // Visible means well past the 2-level equality tolerance below. The weakest response measured is the diffuse's
    // 9.2 levels at glossiness 1 (its broad specular adds light the texture does not scale; skin and PBR move 17 to
    // 19), so 5 keeps about 3 levels of margin on each side.
    assert!(
        m7 - md > 5.0,
        "{subtype}: a darker diffuse must show: {m7:.2} -> {md:.2}"
    );
    assert!(
        (m6 - m7).abs() <= 2.0,
        "{subtype}: BC6H {m6:.2} against BC7 {bc7_tag} {m7:.2}"
    );
}

#[test]
fn render_bc6h_diffuse_matches_bc7_unorm_brightness() {
    same_brightness("diffuse", "unorm", MaterialState::builtin_default());
}

/// FaceGen (type 4, as render3d's `skin_rfaos.rs` sets it) tints the raw sample before `DiffuseToWorking`.
#[test]
fn render_bc6h_skin_matches_bc7_unorm_brightness() {
    let mut m = MaterialState::builtin_default();
    m.shader_type = 4;
    same_brightness("skin_albedo", "unorm", m);
}

/// TruePBR (SLSF2 bit 23) samples the albedo as linear: BC7 `_SRGB` is decoded by the sampler, BC6H holds linear.
#[test]
fn render_bc6h_pbr_albedo_matches_bc7_srgb_brightness() {
    let mut m = MaterialState::builtin_default();
    m.slsf2 |= 1 << 23;
    m.set_slot_raw(5, r"textures\bc6h\grey_rmaos.dds");
    same_brightness("pbr_albedo", "srgb", m);
}
