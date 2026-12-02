//! Note NC2: BC6H on a colour map (`Category::Color`, not the cubemap) under cs needs a 16-bit or deeper source
//! without varying alpha; any other source is blocked with FMT-BC6H-SOURCE, whichever layer chose BC6H.
use engine::api::*;
use engine::codes::{Code, Severity};
use engine::config::*;
use engine::dds::{
    dds_bytes, read_dds, resolve_header, DdsDesc, DdsFile, DdsPixelFormat, DDPF_ALPHAPIXELS,
};
use engine::decode::{decode_level, Decoded};
use engine::events::*;
use engine::ops::{linear_to_srgb, srgb_to_linear, HdrDisplay};
use engine::overrides::parse_set;
use engine::policy::{allowed_encodings, AcceptSuggestions, JobStatus, Provenance, ResolvedJob};
use engine::session::{PreviewResult, Session, SourcePreview};
use image::{DynamicImage, ImageBuffer, Luma, Rgb, Rgba};
use std::path::Path;
use std::sync::Arc;

const EIGHT_BIT: &str = "BC6H needs a 16-bit or deeper source without alpha (this source: 8-bit)";
const HAS_ALPHA: &str =
    "BC6H needs a 16-bit or deeper source without alpha (this source: has alpha)";
const BOTH: &str =
    "BC6H needs a 16-bit or deeper source without alpha (this source: 8-bit, with alpha)";

/// `--set` for an explicit BC6H diffuse.
const DIFFUSE_BC6H: [&str; 3] = ["subtype=diffuse", "format=bc6h_uf16", "color.tag=n/a"];

/// A user preset `mine` (base cs-quality) that gives `diffuse` and `pbr_emissive` BC6H.
const MINE: &str =
    "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
[subtypes.diffuse]\nformat = \"bc6h_uf16\"\ncolor = { tag = \"n/a\" }\n\
[subtypes.pbr_emissive]\nformat = \"bc6h_uf16\"\ncolor = { tag = \"n/a\" }\n";

struct Case<'a> {
    target: Target,
    sets: &'a [&'a str],
    allow: &'a [Code],
    preset: bool,
}

const CS: Case = Case {
    target: Target::Cs,
    sets: &[],
    allow: &[],
    preset: false,
};

fn request(dir: &Path, c: &Case) -> BatchRequest {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), c.target);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.overrides = c.sets.iter().map(|s| parse_set(s).unwrap()).collect();
    req.allow = c.allow.iter().copied().collect();
    req.on_existing = OnExisting::Overwrite;
    if c.preset {
        let presets = dir.join("presets");
        std::fs::create_dir_all(&presets).unwrap();
        std::fs::write(presets.join("mine.toml"), MINE).unwrap();
        req.user_presets = Some(presets);
        req.preset = Some("mine".into());
    }
    req
}

/// Plans the one file `in/<rel>` and returns its job.
fn plan_one(dir: &Path, rel: &str, img: DynamicImage, c: &Case) -> ResolvedJob {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    img.save(&p).unwrap();
    let plan = Engine::new()
        .unwrap()
        .plan(
            request(dir, c),
            &Reporter::new(Arc::new(NullSink), "t"),
            &CancelToken::default(),
        )
        .unwrap();
    plan.jobs
        .into_iter()
        .find(|j| j.input.ends_with(rel))
        .expect("a job for the file")
}

fn rgb8() -> DynamicImage {
    DynamicImage::ImageRgb8(ImageBuffer::from_fn(16, 16, |x, y| {
        Rgb([(x * 16) as u8, (y * 16) as u8, 90])
    }))
}

fn rgb16() -> DynamicImage {
    DynamicImage::ImageRgb16(ImageBuffer::from_fn(16, 16, |x, y| {
        Rgb([(x * 4096) as u16, (y * 4096) as u16, 30000])
    }))
}

/// A 16-bit RGB with alpha `a(x)`.
fn rgba16(a: impl Fn(u32) -> u16) -> DynamicImage {
    DynamicImage::ImageRgba16(ImageBuffer::from_fn(16, 16, |x, y| {
        Rgba([(x * 4096) as u16, (y * 4096) as u16, 30000, a(x)])
    }))
}

/// An alpha ramp from 0 to 61440 (varying alpha).
fn ramp16(x: u32) -> u16 {
    (x * 4096) as u16
}

fn rgba8_ramp() -> DynamicImage {
    DynamicImage::ImageRgba8(ImageBuffer::from_fn(16, 16, |x, y| {
        Rgba([(x * 16) as u8, (y * 16) as u8, 90, (x * 16) as u8])
    }))
}

fn luma16() -> DynamicImage {
    DynamicImage::ImageLuma16(ImageBuffer::from_fn(16, 16, |x, y| {
        Luma([(x * 2048 + y * 1024) as u16])
    }))
}

/// A float glow with an alpha ramp: a rule that judged a float source would name its alpha.
fn float_glow() -> DynamicImage {
    DynamicImage::ImageRgba32F(ImageBuffer::from_fn(16, 16, |x, _| {
        Rgba([0.8 * x as f32 / 15.0, 0.2, 0.1, x as f32 / 15.0])
    }))
}

/// The job's warning codes at `sev` or above, in order.
fn codes_at(j: &ResolvedJob, sev: Severity) -> Vec<Code> {
    j.warnings
        .iter()
        .filter(|w| w.severity >= sev)
        .map(|w| w.code)
        .collect()
}

/// The FMT-BC6H-SOURCE messages of `j`.
fn fault_messages(j: &ResolvedJob) -> Vec<&str> {
    j.warnings
        .iter()
        .filter(|w| w.code == Code::FmtBc6hSource)
        .map(|w| w.message.as_str())
        .collect()
}

/// `j` is blocked by FMT-BC6H-SOURCE alone with `message`, and its warnings are exactly `all`.
fn blocked_by_the_rule(j: &ResolvedJob, message: &str, all: &[Code]) {
    assert_eq!(
        j.status,
        JobStatus::Blocked {
            codes: vec![Code::FmtBc6hSource]
        },
        "{:?}",
        j.warnings
    );
    assert_eq!(codes_at(j, Severity::Info), all);
    assert_eq!(fault_messages(j), [message]);
}

#[test]
fn a_16_bit_opaque_diffuse_takes_explicit_bc6h() {
    let d = tempfile::tempdir().unwrap();
    let c = Case {
        sets: &DIFFUSE_BC6H,
        ..CS
    };
    let j = plan_one(d.path(), "textures/a/wall.png", rgb16(), &c);
    assert_eq!(j.profile.format, Format::Bc6hUf16);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(codes_at(&j, Severity::Info), []);
}

#[test]
fn an_8_bit_diffuse_with_explicit_bc6h_is_blocked() {
    let d = tempfile::tempdir().unwrap();
    let c = Case {
        sets: &DIFFUSE_BC6H,
        ..CS
    };
    let j = plan_one(d.path(), "textures/a/wall.png", rgb8(), &c);
    assert_eq!(j.profile.format, Format::Bc6hUf16);
    blocked_by_the_rule(&j, EIGHT_BIT, &[Code::FmtBc6hSource]);
}

/// P6: one code for the alpha, never LOSS-ALPHA-DATA beside it, and an explicit `remove` does not lift it. Without a
/// stated alpha meaning the file also waits for one (SUG-LOW-CONFIDENCE, so Unresolved comes first).
#[test]
fn a_16_bit_diffuse_with_varying_alpha_is_blocked_once() {
    let d = tempfile::tempdir().unwrap();
    let c = Case {
        sets: &DIFFUSE_BC6H,
        ..CS
    };
    let j = plan_one(d.path(), "textures/a/wall.png", rgba16(ramp16), &c);
    assert_eq!(fault_messages(&j), [HAS_ALPHA]);
    assert_eq!(
        codes_at(&j, Severity::Info),
        [Code::FmtBc6hSource, Code::SugLowConfidence]
    );
    assert!(
        matches!(j.status, JobStatus::Unresolved { .. }),
        "{:?}",
        j.status
    );
    let remove = [
        "subtype=diffuse",
        "format=bc6h_uf16",
        "color.tag=n/a",
        "alpha.policy=remove",
    ];
    let d = tempfile::tempdir().unwrap();
    let c = Case {
        sets: &remove,
        ..CS
    };
    let j = plan_one(d.path(), "textures/a/wall.png", rgba16(ramp16), &c);
    blocked_by_the_rule(&j, HAS_ALPHA, &[Code::FmtBc6hSource]);
}

#[test]
fn an_8_bit_diffuse_with_alpha_names_both() {
    let d = tempfile::tempdir().unwrap();
    let c = Case {
        sets: &DIFFUSE_BC6H,
        ..CS
    };
    let j = plan_one(d.path(), "textures/a/wall.png", rgba8_ramp(), &c);
    assert_eq!(fault_messages(&j), [BOTH]);
    // No LOSS-ALPHA-DATA; SUG-LOW-CONFIDENCE asks what the alpha means, as in the 16-bit case.
    assert_eq!(
        codes_at(&j, Severity::Info),
        [Code::FmtBc6hSource, Code::SugLowConfidence]
    );
}

/// Review Focus 1: alpha at 65535 everywhere is no alpha; the output is BC6H with no alpha in its header.
#[test]
fn constant_alpha_is_not_alpha() {
    let d = tempfile::tempdir().unwrap();
    let c = Case {
        sets: &DIFFUSE_BC6H,
        ..CS
    };
    let j = plan_one(d.path(), "textures/a/wall.png", rgba16(|_| 65535), &c);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(codes_at(&j, Severity::Info), []);
    let e = Engine::new().unwrap();
    let rep = Reporter::new(Arc::new(NullSink), "t");
    let plan = e
        .plan(request(d.path(), &c), &rep, &CancelToken::default())
        .unwrap();
    let summary = e.run(plan, &rep, &CancelToken::default()).unwrap();
    assert_eq!(summary.converted, 1, "{summary:?}");
    let dds = read_dds(&std::fs::read(d.path().join("out/textures/a/wall.dds")).unwrap()).unwrap();
    assert_eq!(dds.format, DdsPixelFormat::Bc6hUf16);
    assert_eq!(dds.pf_flags & DDPF_ALPHAPIXELS, 0);
}

/// Review Focus 5: a 16-bit greyscale PNG is 16-bit with one channel, so it may take BC6H.
#[test]
fn an_l16_source_is_16_bit() {
    let d = tempfile::tempdir().unwrap();
    let c = Case {
        sets: &DIFFUSE_BC6H,
        ..CS
    };
    let j = plan_one(d.path(), "textures/a/wall.png", luma16(), &c);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(codes_at(&j, Severity::Info), []);
    let (_, info) = engine::load::load_image(&d.path().join("in/textures/a/wall.png")).unwrap();
    assert_eq!((info.bit_depth, info.channels), (16, 1));
}

#[test]
fn pbr_albedo_offers_bc6h_but_not_rgba16f() {
    for st in [Subtype::PbrAlbedo, Subtype::PbrSubsurface, Subtype::PbrFuzz] {
        let a = allowed_encodings(st, Target::Cs);
        assert!(
            a.contains(&(Format::Bc6hUf16, ColorTag::NotApplicable)),
            "{st:?}: {a:?}"
        );
        assert!(
            a.iter().all(|(f, _)| *f != Format::Rgba16f),
            "{st:?}: {a:?}"
        );
    }
}

/// P1 (engine side): a user preset's BC6H is explicit, so an 8-bit diffuse is blocked, with no fallback.
#[test]
fn a_user_preset_bc6h_blocks_an_8_bit_file() {
    let c = Case {
        sets: &["subtype=diffuse"],
        preset: true,
        ..CS
    };
    let d = tempfile::tempdir().unwrap();
    let j = plan_one(d.path(), "textures/a/wall.png", rgb8(), &c);
    assert_eq!(j.profile.format, Format::Bc6hUf16);
    assert_eq!(j.provenance["format"].to_string(), "preset:mine");
    blocked_by_the_rule(&j, EIGHT_BIT, &[Code::FmtBc6hSource]);
    let d = tempfile::tempdir().unwrap();
    let j = plan_one(d.path(), "textures/a/wall.png", rgb16(), &c);
    assert_eq!(j.profile.format, Format::Bc6hUf16);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(codes_at(&j, Severity::Info), []);
}

/// The emissive's float auto choice never sees a user preset's BC6H: it stays, and an 8-bit emissive is blocked.
#[test]
fn a_user_preset_bc6h_blocks_an_8_bit_emissive() {
    let c = Case { preset: true, ..CS };
    let d = tempfile::tempdir().unwrap();
    let j = plan_one(d.path(), "textures/pbr/lamp_g.png", rgb8(), &c);
    assert_eq!(j.profile.subtype, Subtype::PbrEmissive);
    assert_eq!(
        (j.profile.format, j.provenance["format"].to_string()),
        (Format::Bc6hUf16, "preset:mine".to_string())
    );
    // FMT-HDR-SOURCE (info) says the HDR check is skipped for the explicit format.
    blocked_by_the_rule(&j, EIGHT_BIT, &[Code::FmtBc6hSource, Code::FmtHdrSource]);
    let d = tempfile::tempdir().unwrap();
    let j = plan_one(d.path(), "textures/pbr/lamp_g.png", rgb16(), &c);
    assert_eq!(j.profile.format, Format::Bc6hUf16);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(codes_at(&j, Severity::Info), [Code::FmtHdrSource]);
}

#[test]
fn float_and_vanilla_are_outside_the_rule() {
    // The explicit `remove` keeps LOSS-ALPHA-DATA out, so the list holds only what the rule adds.
    let glow = [
        "subtype=glow",
        "format=bc6h_uf16",
        "color.tag=n/a",
        "alpha.policy=remove",
    ];
    let d = tempfile::tempdir().unwrap();
    let c = Case { sets: &glow, ..CS };
    let j = plan_one(d.path(), "textures/a/lamp.tif", float_glow(), &c);
    assert_eq!(j.profile.format, Format::Bc6hUf16);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(codes_at(&j, Severity::Info), []);
    // File-scoped: an unscoped HDR `--set` under vanilla is refused for the whole batch.
    let glow = [
        "file:**/lamp.png.subtype=glow",
        "file:**/lamp.png.format=bc6h_uf16",
        "file:**/lamp.png.color.tag=n/a",
    ];
    let d = tempfile::tempdir().unwrap();
    let c = Case {
        target: Target::Vanilla,
        sets: &glow,
        ..CS
    };
    let j = plan_one(d.path(), "textures/a/lamp.png", rgb8(), &c);
    assert_eq!(codes_at(&j, Severity::Info), [Code::CfgUnavailable]);
    assert_eq!(
        j.status,
        JobStatus::Error {
            codes: vec![Code::CfgUnavailable]
        }
    );
}

#[test]
fn a_cubemap_keeps_only_cfg_invalid() {
    let d = tempfile::tempdir().unwrap();
    let c = Case {
        sets: &["subtype=cubemap", "format=bc6h_uf16", "color.tag=n/a"],
        ..CS
    };
    let strip = DynamicImage::ImageRgb8(ImageBuffer::from_fn(96, 16, |x, y| {
        Rgb([(x * 2) as u8, (y * 16) as u8, 90])
    }));
    let j = plan_one(d.path(), "textures/cubemaps/sky.png", strip, &c);
    assert_eq!(j.profile.subtype, Subtype::Cubemap);
    assert_eq!(codes_at(&j, Severity::Blocking), [Code::CfgInvalid]);
}

#[test]
fn allow_clears_it() {
    let d = tempfile::tempdir().unwrap();
    let c = Case {
        sets: &DIFFUSE_BC6H,
        allow: &[Code::FmtBc6hSource],
        ..CS
    };
    let j = plan_one(d.path(), "textures/a/wall.png", rgb8(), &c);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    let w: Vec<_> = j
        .warnings
        .iter()
        .map(|w| (w.code, w.severity, w.message.as_str()))
        .collect();
    assert_eq!(w, [(Code::FmtBc6hSource, Severity::Warning, EIGHT_BIT)]);
}

// ---- Note NC3: what non-PBR colour stores in BC6H and RGBA16F. ----

/// The 16-bit codes of a 16 x 16 mid-tone gradient along the diagonal: R 0.3 to 0.6, G 0.35 to 0.6, B 0.45 to 0.35.
/// One direction keeps each block's colours on a line, which BC6H's endpoints can hold.
fn mid_code(x: u32, y: u32) -> [u16; 3] {
    let q = |v: f32| (v * 65535.0).round() as u16;
    let t = (x + y) as f32 / 30.0;
    [q(0.3 + 0.3 * t), q(0.35 + 0.25 * t), q(0.45 - 0.1 * t)]
}

/// [`mid_code`] as the loader reads it: the stored (sRGB) values.
fn mid(x: u32, y: u32) -> [f32; 3] {
    mid_code(x, y).map(|c| f32::from(c) / 65535.0)
}

fn mid16() -> DynamicImage {
    DynamicImage::ImageRgb16(ImageBuffer::from_fn(16, 16, |x, y| Rgb(mid_code(x, y))))
}

/// Linear values along the diagonal of a 16 x 16 float image (R 0.1 to 0.5, G 0.08 to 0.4, B 0.3 to 0.2): the float
/// controls.
fn linear(x: u32, y: u32) -> [f32; 3] {
    let t = (x + y) as f32 / 30.0;
    let v = 0.1 + 0.4 * t;
    [v, v * 0.8, 0.3 - 0.1 * t]
}

struct Converted {
    events: Vec<EngineEvent>,
    dds: DdsFile,
}

/// Converts everything under `dir/in` under cs, validating, at effort veryslow with the tent filter unless `sets` says
/// otherwise; every job must be Ready and one file is written, at `out`.
fn convert_to(dir: &Path, sets: &[&str], out: &str) -> Converted {
    let all: Vec<&str> = ["encoder.effort=veryslow", "mips.filter=tent"]
        .into_iter()
        .chain(sets.iter().copied())
        .collect();
    let c = Case { sets: &all, ..CS };
    let mut req = request(dir, &c);
    req.validate = true;
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "t");
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    for j in &plan.jobs {
        assert_eq!(j.status, JobStatus::Ready, "{sets:?}: {:?}", j.warnings);
    }
    let summary = e.run(plan, &rep, &CancelToken::default()).unwrap();
    assert_eq!(summary.converted, 1, "{sets:?}: {summary:?}");
    Converted {
        events: sink.take(),
        dds: read_dds(&std::fs::read(dir.join("out").join(out)).unwrap()).unwrap(),
    }
}

fn put(dir: &Path, rel: &str, img: &DynamicImage) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    img.save(p).unwrap();
}

fn put_bytes(dir: &Path, rel: &str, bytes: &[u8]) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// Mip `i` of a half-float output, decoded.
fn hdr_level(f: &DdsFile, i: usize) -> Vec<[f32; 3]> {
    let (w, h, r) = f.levels[i].clone();
    match decode_level(f.format, w, h, &f.data[r]).unwrap() {
        Decoded::Hdr(px) => px,
        Decoded::Ldr(_) => panic!("{:?} decoded to codes", f.format),
    }
}

/// Mip 0 of an 8-bit output, decoded.
fn ldr_level0(f: &DdsFile) -> Vec<[u8; 4]> {
    let (w, h, r) = f.levels[0].clone();
    match decode_level(f.format, w, h, &f.data[r]).unwrap() {
        Decoded::Ldr(px) => px,
        Decoded::Hdr(_) => panic!("{:?} decoded to floats", f.format),
    }
}

/// Every texel of `px` (`w` a row) is within `tol` of `want(x, y)` in R, G and B.
fn near_each(px: &[[f32; 3]], w: u32, want: impl Fn(u32, u32) -> [f32; 3], tol: f32) {
    for (i, p) in px.iter().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let e = want(x, y);
        for c in 0..3 {
            assert!(
                (p[c] - e[c]).abs() <= tol,
                "({x}, {y}) channel {c}: {} against {}",
                p[c],
                e[c]
            );
        }
    }
}

/// The source's stored value through decode and encode: what BC7 UNORM keeps of an sRGB colour.
fn encoded_once(x: u32, y: u32) -> [f32; 3] {
    mid(x, y).map(|v| linear_to_srgb(srgb_to_linear(v)))
}

/// A 16 x 16 RGBA16F DDS of `rgb(x, y)` with alpha 1.
fn dds_rgba16f(rgb: impl Fn(u32, u32) -> [f32; 3]) -> Vec<u8> {
    let d = DdsDesc {
        width: 16,
        height: 16,
        format: Format::Rgba16f,
        srgb: false,
        header: resolve_header(Format::Rgba16f, false, HeaderForm::Auto),
    };
    let mut data = vec![];
    for y in 0..16 {
        for x in 0..16 {
            let [r, g, b] = rgb(x, y);
            for v in [r, g, b, 1.0] {
                data.extend(half::f16::from_f32(v).to_bits().to_le_bytes());
            }
        }
    }
    dds_bytes(&d, &[data]).unwrap()
}

/// A 16 x 16 RGBA32F DDS of `rgb(x, y)` with alpha 1: the engine writes no RGBA32F, so the RGBA16F header (DX10) is
/// given DXGI format 2 and a 16-byte texel.
fn dds_rgba32f(rgb: impl Fn(u32, u32) -> [f32; 3]) -> Vec<u8> {
    let mut b = dds_rgba16f(|_, _| [0.0; 3]);
    assert_eq!(&b[84..88], b"DX10");
    b.truncate(148);
    b[20..24].copy_from_slice(&(16u32 * 16).to_le_bytes());
    b[128..132].copy_from_slice(&2u32.to_le_bytes());
    for y in 0..16 {
        for x in 0..16 {
            let [r, g, bl] = rgb(x, y);
            for v in [r, g, bl, 1.0] {
                b.extend(v.to_le_bytes());
            }
        }
    }
    assert_eq!(read_dds(&b).unwrap().format, DdsPixelFormat::Rgba32f);
    b
}

/// NC3: a 16-bit diffuse in BC6H decodes to `linear_to_srgb(source_linear)` within 0.01 (hand value), as BC7 UNORM
/// stores it. Linear storage, the old behaviour, gives 0.214 for a stored 0.5.
#[test]
fn non_pbr_bc6h_stores_srgb_encoded_values() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "textures/a/wall.png", &mid16());
    let o = convert_to(d.path(), &DIFFUSE_BC6H, "textures/a/wall.dds");
    assert_eq!(o.dds.format, DdsPixelFormat::Bc6hUf16);
    near_each(&hdr_level(&o.dds, 0), 16, encoded_once, 0.01);
}

/// NC3: PBR albedo in BC6H stores linear values, within 0.01 of the decoded source (hand value). Catches the
/// encoded storage leaking onto PBR colour (0.5 stored would read back as 0.5, not 0.214).
#[test]
fn pbr_bc6h_stores_linear_values() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "textures/pbr/wall.png", &mid16());
    let sets = ["subtype=pbr_albedo", "format=bc6h_uf16", "color.tag=n/a"];
    let o = convert_to(d.path(), &sets, "textures/pbr/wall.dds");
    near_each(
        &hdr_level(&o.dds, 0),
        16,
        |x, y| mid(x, y).map(srgb_to_linear),
        0.01,
    );
}

/// NC3: RGBA16F follows BC6H's rule: a 16-bit diffuse decodes to its encoded value within 0.001 (hand value; a half
/// near 0.5 is exact to 0.00025).
#[test]
fn non_pbr_rgba16f_stores_encoded_values() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "textures/a/wall.png", &mid16());
    let sets = ["subtype=diffuse", "format=rgba16f", "color.tag=n/a"];
    let o = convert_to(d.path(), &sets, "textures/a/wall.dds");
    assert_eq!(o.dds.format, DdsPixelFormat::Rgba16f);
    near_each(&hdr_level(&o.dds, 0), 16, encoded_once, 0.001);
}

/// NC3: an explicit `color.content = "linear"` stores the raw sample, as its BC7 form does: 0.5 stays 0.5 within
/// 0.01 (hand value). Catches the encoded storage keyed on the sub-type alone (0.5 would read back as 0.735).
#[test]
fn explicit_linear_content_stores_raw_values() {
    let d = tempfile::tempdir().unwrap();
    let flat = DynamicImage::ImageRgb16(ImageBuffer::from_pixel(16, 16, Rgb([32768u16; 3])));
    put(d.path(), "textures/a/wall.png", &flat);
    let sets = [
        "subtype=diffuse",
        "format=bc6h_uf16",
        "color.tag=n/a",
        "color.content=linear",
    ];
    let o = convert_to(d.path(), &sets, "textures/a/wall.dds");
    near_each(&hdr_level(&o.dds, 0), 16, |_, _| [0.5; 3], 0.01);
}

/// P2: a float glow peaking at 4.0 keeps its highlight: the decoded peak is the extended sRGB of 4.0, 1.8247963, within
/// 2 % (hand value). Catches a clamp at 1 on the encoded path (1.0) and linear storage (4.0).
#[test]
fn a_float_glow_above_one_keeps_its_highlight() {
    let d = tempfile::tempdir().unwrap();
    let glow = DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, _| {
        let v = 0.25 + 3.75 * x as f32 / 15.0;
        Rgb([v, v, v])
    }));
    put(d.path(), "textures/a/lamp.tif", &glow);
    let sets = ["subtype=glow", "format=bc6h_uf16", "color.tag=n/a"];
    let o = convert_to(d.path(), &sets, "textures/a/lamp.dds");
    let peak = hdr_level(&o.dds, 0)
        .iter()
        .flatten()
        .fold(0.0f32, |m, &v| m.max(v));
    assert!(
        (peak / 1.824_796_3 - 1.0).abs() <= 0.02,
        "decoded peak {peak}"
    );
}

/// NC4 (P3): a float glow at Slowest whose base holds one texel at 32 (stored about 4.42) over a dark ground keeps its
/// highlight: the decoded peak is at least 0.8 of the source's (hand value). A pin of the outcome, not of the level:
/// on this fixture plain Veryslow (0.986) and the value level keep the peak too, as encoded storage narrows the range.
#[test]
fn an_isolated_bright_texel_keeps_its_peak_at_slowest() {
    let d = tempfile::tempdir().unwrap();
    let glow = DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, y| {
        if (x, y) == (6, 9) {
            Rgb([32.0; 3])
        } else {
            let v = 0.001 + 0.002 * (x + y) as f32 / 30.0;
            Rgb([v, v * 0.8, v * 0.6])
        }
    }));
    put(d.path(), "textures/a/lamp.tif", &glow);
    let sets = [
        "subtype=glow",
        "format=bc6h_uf16",
        "color.tag=n/a",
        "encoder.effort=slowest",
    ];
    let o = convert_to(d.path(), &sets, "textures/a/lamp.dds");
    let ratio = o
        .events
        .iter()
        .find_map(|e| match &e.kind {
            EventKind::FileDone { validation, .. } => validation.bc6h_peak_ratio,
            _ => None,
        })
        .expect("a BC6H output reports its peak ratio");
    assert!(ratio >= 0.8, "ratio {ratio}");
}

/// NC3: the BC6H peak check compares stored values with stored values: a mid-tone diffuse keeps its peak, a ratio
/// within 0.02 of 1 (hand value), with no VAL-BC6H-PEAK. Catches the source peak left on linear values (about 2.1).
#[test]
fn the_peak_ratio_compares_stored_values() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "textures/a/wall.png", &mid16());
    let o = convert_to(d.path(), &DIFFUSE_BC6H, "textures/a/wall.dds");
    let ratio = o
        .events
        .iter()
        .find_map(|e| match &e.kind {
            EventKind::FileDone { validation, .. } => validation.bc6h_peak_ratio,
            _ => None,
        })
        .expect("a BC6H output reports its peak ratio");
    assert!((ratio - 1.0).abs() <= 0.02, "ratio {ratio}");
    let peak_warned = o
        .events
        .iter()
        .any(|e| matches!(&e.kind, EventKind::Warning(w) if w.code == Code::ValBc6hPeak));
    assert!(!peak_warned);
}

/// P4, Review Focus 4: a non-PBR BC6H output stores encoded values, and fed back in with `reencode` it is read as
/// stored values, so the second output decodes as the first: a mean absolute difference of at most 2/255 (hand
/// value). Read as linear light, it would be encoded a second time (0.735 becomes 0.876).
#[test]
fn a_bc6h_dds_input_is_not_encoded_twice() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "textures/a/wall.png", &mid16());
    let first = convert_to(d.path(), &DIFFUSE_BC6H, "textures/a/wall.dds").dds;
    let once = hdr_level(&first, 0);
    near_each(&once, 16, encoded_once, 0.01);
    let d2 = tempfile::tempdir().unwrap();
    let bytes = std::fs::read(d.path().join("out/textures/a/wall.dds")).unwrap();
    put_bytes(d2.path(), "textures/a/wall.dds", &bytes);
    let sets = [&DIFFUSE_BC6H[..], &["reencode=true"]].concat();
    let again = hdr_level(&convert_to(d2.path(), &sets, "textures/a/wall.dds").dds, 0);
    let diff: f32 = once
        .iter()
        .flatten()
        .zip(again.iter().flatten())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / (once.len() * 3) as f32;
    assert!(diff <= 2.0 / 255.0, "mean difference {diff}");
}

/// P4: an RGBA16F DDS input on a colour sub-type holds stored values, so its BC7 decodes to them (within 3 codes, hand
/// value), not brighter. Read as linear light, a stored 0.5 would come out as 188, not 128.
#[test]
fn half_float_dds_inputs_on_colour_are_stored_values() {
    let d = tempfile::tempdir().unwrap();
    put_bytes(d.path(), "textures/a/wall.dds", &dds_rgba16f(mid));
    let sets = [
        "subtype=diffuse",
        "format=bc7",
        "color.tag=unorm",
        "alpha.policy=remove",
        "reencode=true",
    ];
    let o = convert_to(d.path(), &sets, "textures/a/wall.dds");
    for (i, p) in ldr_level0(&o.dds).iter().enumerate() {
        let want = mid(i as u32 % 16, i as u32 / 16).map(|v| (v * 255.0).round() as i32);
        for c in 0..3 {
            assert!(
                (i32::from(p[c]) - want[c]).abs() <= 3,
                "texel {i} channel {c}: {} against {}",
                p[c],
                want[c]
            );
        }
    }
}

/// P2, P4: a stored half far above 1 round-trips. An RGBA16F DDS input holding stored 200.0 (about 293,057 in linear
/// light) re-encoded as a non-PBR RGBA16F writes 200.0 again, within one half step (0.125, hand value 0.25), and the
/// stored 0.5 beside it stays 0.5 within 0.001. Catches the half clamp put before the sRGB transfer, which caps every
/// stored value at about 107.1.
#[test]
fn a_stored_half_far_above_one_round_trips() {
    let d = tempfile::tempdir().unwrap();
    let rgb = |x: u32, _| {
        if x < 8 {
            [200.0, 0.5, 0.25]
        } else {
            [0.5; 3]
        }
    };
    put_bytes(d.path(), "textures/a/wall.dds", &dds_rgba16f(rgb));
    let sets = [
        "subtype=diffuse",
        "format=rgba16f",
        "color.tag=n/a",
        "alpha.policy=remove",
        "reencode=true",
    ];
    let o = convert_to(d.path(), &sets, "textures/a/wall.dds");
    for (i, p) in hdr_level(&o.dds, 0).iter().enumerate() {
        let want = rgb(i as u32 % 16, i as u32 / 16);
        for c in 0..3 {
            let tol = if want[c] > 1.0 { 0.25 } else { 0.001 };
            assert!(
                (p[c] - want[c]).abs() <= tol,
                "texel {i} channel {c}: {} against {}",
                p[c],
                want[c]
            );
        }
    }
}

/// P4 control: an RGBA32F DDS input is linear light, not stored halves, so its BC6H holds each value encoded once
/// (within 0.01, hand value). Read as stored values, 0.5 would stay 0.5.
#[test]
fn an_rgba32f_dds_input_stays_linear() {
    let d = tempfile::tempdir().unwrap();
    put_bytes(d.path(), "textures/a/wall.dds", &dds_rgba32f(linear));
    let sets = [&DIFFUSE_BC6H[..], &["alpha.policy=remove", "reencode=true"]].concat();
    let o = convert_to(d.path(), &sets, "textures/a/wall.dds");
    near_each(
        &hdr_level(&o.dds, 0),
        16,
        |x, y| linear(x, y).map(linear_to_srgb),
        0.01,
    );
}

/// P4 control: a float EXR is linear light: its BC6H holds each value encoded once (within 0.01, hand value).
#[test]
fn a_float_exr_input_stays_linear() {
    let d = tempfile::tempdir().unwrap();
    let exr = DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, y| Rgb(linear(x, y))));
    put(d.path(), "textures/a/wall.exr", &exr);
    let o = convert_to(d.path(), &DIFFUSE_BC6H, "textures/a/wall.dds");
    near_each(
        &hdr_level(&o.dds, 0),
        16,
        |x, y| linear(x, y).map(linear_to_srgb),
        0.01,
    );
}

/// NC3: mips filter in linear light: a checker of 0 and 1 with a period of 2 texels averages to linear 0.5, stored as
/// 0.73535698 (hand value), within 0.02. Filtering the stored values, or storing linear, gives 0.5.
#[test]
fn mips_filter_in_linear_light() {
    let d = tempfile::tempdir().unwrap();
    let checker = DynamicImage::ImageRgb16(ImageBuffer::from_fn(16, 16, |x, y| {
        Rgb([if (x + y) % 2 == 0 { 0 } else { 65535u16 }; 3])
    }));
    put(d.path(), "textures/a/wall.png", &checker);
    let o = convert_to(d.path(), &DIFFUSE_BC6H, "textures/a/wall.dds");
    assert!(o.dds.levels.len() > 1);
    near_each(&hdr_level(&o.dds, 1), 8, |_, _| [0.735_357; 3], 0.02);
}

/// Note LZ2 on encoded colour: Kaiser on a float glow above 1 falls back to tent with CFG-FILTER-RANGE, as on HDR; in
/// range, a Kaiser level is clamped at 1 like sRGB, so a hard 0-to-1 step's ring above 1 is cut: no RGBA16F value of
/// a lower mip passes 1.0 (hand value; BC6H's error near 1 is as large as the ring, so the halves are read). Catches
/// either rule keyed on `Domain::Hdr` alone (the unclamped ring stores about 1.004).
#[test]
fn kaiser_on_encoded_colour_follows_lz2() {
    let d = tempfile::tempdir().unwrap();
    let glow = DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, _| {
        Rgb([0.25 + 3.75 * x as f32 / 15.0, 0.5, 0.5])
    }));
    let sets = [
        "subtype=glow",
        "format=bc6h_uf16",
        "color.tag=n/a",
        "mips.filter=kaiser",
    ];
    let c = Case { sets: &sets, ..CS };
    let j = plan_one(d.path(), "textures/a/lamp.tif", glow, &c);
    assert_eq!(j.profile.mips.filter, MipFilter::Tent, "{:?}", j.warnings);
    assert_eq!(j.provenance["mips.filter"], Provenance::Fallback);
    assert!(
        j.warnings.iter().any(|w| w.code == Code::CfgFilterRange),
        "{:?}",
        j.warnings
    );
    let d = tempfile::tempdir().unwrap();
    let step = DynamicImage::ImageRgb16(ImageBuffer::from_fn(32, 32, |x, _| {
        Rgb([if x < 16 { 0 } else { 65535u16 }; 3])
    }));
    put(d.path(), "textures/a/wall.png", &step);
    let sets = [
        "subtype=diffuse",
        "format=rgba16f",
        "color.tag=n/a",
        "mips.filter=kaiser",
        "mips.anti_ringing=false",
    ];
    let o = convert_to(d.path(), &sets, "textures/a/wall.dds");
    for i in 1..o.dds.levels.len() {
        let top = hdr_level(&o.dds, i)
            .iter()
            .flatten()
            .fold(0.0f32, |m, &v| m.max(v));
        assert!(top <= 1.0, "mip {i}: {top}");
    }
}

// ---- Note NC6: how the preview shows each kind of half-float output. ----

/// `img` at `in/<rel>` planned under cs with `sets` through a session, as the GUI plans: the display mode of the encoded
/// preview, of its source side, and of the source pane's own read.
fn preview_display(rel: &str, img: &DynamicImage, sets: &[&str]) -> [Option<HdrDisplay>; 3] {
    preview_display_with(rel, img, sets, None)
}

/// [`preview_display`] with `preset` (the text of a user preset `lin`) as the project's preset.
fn preview_display_with(
    rel: &str,
    img: &DynamicImage,
    sets: &[&str],
    preset: Option<&str>,
) -> [Option<HdrDisplay>; 3] {
    preview_job(rel, img, sets, preset).1
}

/// [`preview_display_with`], the job it previewed, the encoded preview and the source pane's own read.
fn preview_job(
    rel: &str,
    img: &DynamicImage,
    sets: &[&str],
    preset: Option<&str>,
) -> (
    ResolvedJob,
    [Option<HdrDisplay>; 3],
    PreviewResult,
    SourcePreview,
) {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), rel, img);
    let c = Case { sets, ..CS };
    let mut req = request(d.path(), &c);
    if let Some(text) = preset {
        let presets = d.path().join("presets");
        std::fs::create_dir_all(&presets).unwrap();
        std::fs::write(presets.join("lin.toml"), text).unwrap();
        req.user_presets = Some(presets);
        req.preset = Some("lin".into());
    }
    let s = Session::new().unwrap();
    let cancel = CancelToken::default();
    let rep = Reporter::new(Arc::new(NullSink), "t");
    let plan = s.plan(req, &rep, &cancel).unwrap();
    let j = plan
        .jobs
        .into_iter()
        .find(|j| j.input.ends_with(rel))
        .expect("a job for the file");
    assert_eq!(j.status, JobStatus::Ready, "{sets:?}: {:?}", j.warnings);
    let r = s.preview(&j, 64, &cancel).unwrap();
    let src = s.preview_source_stored(&j, 64, &cancel).unwrap();
    let display = [r.display, r.source.display, src.display];
    (j, display, r, src)
}

/// A 16 x 16 float ramp from 0.25 to `peak` along x.
fn float_ramp(peak: f32) -> DynamicImage {
    DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, _| {
        let v = 0.25 + (peak - 0.25) * x as f32 / 15.0;
        Rgb([v, v * 0.8, 0.3])
    }))
}

/// [`linear`] as a float image: in range.
fn float_in_range() -> DynamicImage {
    DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, y| Rgb(linear(x, y))))
}

/// NC6: each kind of half-float output's display mode, the same on the encoded result, its source side and the source
/// pane's own read. Catches the old rule (tone map every half float), and each mode decided from the wrong input:
/// in-range colour tone-mapped, encoded storage ignored for a bright glow, the float-source fact taken for an explicit
/// linear, PBR colour checked before an explicit linear, a float emissive above 1 shown as codes, and the sky's sub-type
/// ignored (the sky fixture is in range, so only `Category::Hdr` makes it real HDR).
#[test]
fn preview_display_by_type() {
    use HdrDisplay::*;
    let bc6h = |st: &'static str| [st, "format=bc6h_uf16", "color.tag=n/a"];
    let linear = |st: &'static str| {
        [
            st,
            "format=bc6h_uf16",
            "color.tag=n/a",
            "color.content=linear",
        ]
    };
    let check = |rel: &str, img: DynamicImage, sets: &[&str], want: Option<HdrDisplay>| {
        assert_eq!(
            preview_display(rel, &img, sets),
            [want; 3],
            "{rel} {sets:?}"
        );
    };
    let (wall, pbr_wall) = ("textures/a/wall.png", "textures/pbr/wall.png");
    check(wall, mid16(), &bc6h("subtype=diffuse"), Some(AsUnormCodes));
    let glow = float_ramp(4.0);
    check(
        "textures/a/lamp.tif",
        glow,
        &bc6h("subtype=glow"),
        Some(ToneMapEncoded),
    );
    check(
        pbr_wall,
        mid16(),
        &bc6h("subtype=pbr_albedo"),
        Some(AsSrgbCodes),
    );
    let albedo = float_in_range();
    check(
        "textures/pbr/wall.tif",
        albedo,
        &bc6h("subtype=pbr_albedo"),
        Some(AsSrgbCodes),
    );
    check(wall, mid16(), &linear("subtype=diffuse"), Some(AsRawLinear));
    check(
        pbr_wall,
        mid16(),
        &linear("subtype=pbr_albedo"),
        Some(AsRawLinear),
    );
    let emissive = float_ramp(4.0);
    check(
        "textures/pbr/lamp.tif",
        emissive,
        &["subtype=pbr_emissive"],
        Some(ToneMap),
    );
    check(
        "textures/sky/sky.tif",
        float_in_range(),
        &["subtype=hdr_sky"],
        Some(ToneMap),
    );
    check(wall, mid16(), &["subtype=diffuse", "format=bc7"], None);
}

/// Final review finding 2 (Note NC11): an EXR with alpha is judged by the values its conversion reads. Stored RGB 0.5
/// under alpha 0.25 is 2.0 un-premultiplied but 0.5 read straight (`alpha.exr_straight = true`), so its BC6H diffuse
/// shows as codes, with no tone map and so no exposure. Controls: the same file read un-premultiplied, and stored RGB
/// 1.5 read straight, stay tone-mapped. Catches the un-premultiplied maxima used for a straight-alpha preview, and
/// the stored maxima used whatever the setting.
#[test]
fn a_straight_alpha_exr_previews_by_the_values_it_converts() {
    use HdrDisplay::*;
    let exr = |red: f32| {
        DynamicImage::ImageRgba32F(ImageBuffer::from_fn(16, 16, |x, _| {
            Rgba([red, 0.2 + 0.02 * x as f32, 0.1, 0.25])
        }))
    };
    for (red, straight, want) in [
        (0.5, true, AsUnormCodes),
        (0.5, false, ToneMapEncoded),
        (1.5, true, ToneMapEncoded),
    ] {
        let s = format!("alpha.exr_straight={straight}");
        let sets = [&DIFFUSE_BC6H[..], &["alpha.policy=remove", &s]].concat();
        let got = preview_display("textures/a/wall.exr", &exr(red), &sets);
        assert_eq!(got, [Some(want); 3], "{red} {straight}");
        assert_eq!(
            got[0].is_some_and(HdrDisplay::tone_mapped),
            want != AsUnormCodes,
            "exposure is offered only for a tone map: {red} {straight}"
        );
    }
}

/// Note NC16: the planned load of an EXR with alpha records the finite stored RGB minima, as planning copies them into
/// `Analysis::exr_stored` (hand values [-0.25, 0.5, 0.1]). The second texel holds larger stored values and a -inf blue
/// at alpha 0.5. Catches minima taken after the division (R would be -1.0, G 1.5), the maxima recorded as the minima
/// ([0.0, 0.75, 0.1]) and a non-finite minimum (B would be -inf).
#[test]
fn an_exr_records_its_stored_minima() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("stored.exr");
    DynamicImage::ImageRgba32F(ImageBuffer::from_fn(2, 1, |x, _| {
        Rgba(if x == 0 {
            [-0.25, 0.5, 0.1, 0.25]
        } else {
            [0.0, 0.75, f32::NEG_INFINITY, 0.5]
        })
    }))
    .save(&p)
    .unwrap();
    let (_, _, meta) = engine::load::load_image_meta(&p).unwrap();
    let stored: engine::analyse::ExrStoredStats =
        meta.exr_stored.expect("the load un-premultiplied").into();
    assert_eq!(stored.min, [-0.25, 0.5, 0.1]);
}

/// One case of [`straight_exr_emissive_is_judged_by_stored_values`]: the stored red, green peak and blue, the alpha,
/// whether `alpha.policy` keeps it (`blend`) or removes it, the `alpha.exr_straight` setting and an explicit format,
/// then the job's format and tag, FMT-HDR-SOURCE's `hdr`, `peak` and message parts, the display mode of all three
/// preview fields, a fragment of LOSS-CLAMP-HDR's message and the green the preview holds at the peak texel.
struct Emissive {
    case: &'static str,
    rgb: [f32; 3],
    alpha: f32,
    keep_alpha: bool,
    straight: bool,
    format: Option<&'static str>,
    want: (Format, ColorTag),
    hdr: bool,
    peak: f64,
    display: Option<HdrDisplay>,
    notice: &'static [&'static str],
    clip: Option<&'static str>,
    green: Option<PeakGreen>,
}

/// The green at the peak texel (15, 0), in the values the file stores: the source side's (within 0.001) and the decoded
/// output's (within `tol`).
struct PeakGreen {
    stored: f32,
    tol: f32,
}

/// The green of the texel at (15, 0) of the first mip kept: the source side, the source pane's own read and the
/// encoded output decoded (8-bit codes / 255, or the half values).
fn peak_green(r: &PreviewResult, src: &SourcePreview) -> [f32; 3] {
    let i = 15;
    let (w, h) = r.source.dims[r.source.first_level];
    let fmt = r.format.pixel_format(r.srgb);
    let out = match decode_level(fmt, w, h, &r.levels[0]).unwrap() {
        Decoded::Ldr(px) => f32::from(px[i][1]) / 255.0,
        Decoded::Hdr(px) => px[i][1],
    };
    [r.source.levels[0].px[i][1], src.levels[0].px[i][1], out]
}

/// Note NC16: a straight-alpha EXR `pbr_emissive` is judged by the stored values its conversion reads: the automatic
/// format, FMT-HDR-SOURCE's verdict and peak, the preview and LOSS-CLAMP-HDR's range. Stored green peaks at 0.5 or 1.5
/// under alpha 0.25, so 2.0 or 6.0 un-premultiplied; red (0.2 stored, 0.8 un-premultiplied) and blue (0.1, 0.4) stay
/// below every threshold, so only green decides (hand values). Catches the un-premultiplied maxima used for the format
/// (A is BC6H, peak 2.00), the notice's verdict or peak (D would print 6.00), the clip range (F's low end would be -1,
/// D's high end 6), a red-only peak, and the stored values read with `exr_straight` off (B). D and E keep their explicit
/// format whatever the source. Fix round 1: G's stored maxima are all below 0 (-0.75, -0.25, -0.5), so its notice peak
/// is -0.25, not a floor of 0. Final review: the clip range counts alpha only when the conversion keeps it (Note NC17).
/// G's and H1's alpha is removed, so G's range ends at its stored green -0.25 (not at alpha 0.25) and H1's alpha 2.0
/// raises no warning, while H2 keeps the same alpha (`blend`), so its range ends at 2. A, C and E also check the pixels:
/// the green at the peak, 0.5, 1.5 and 0.5 stored, reaches the source side and the decoded output (A as sRGB codes of
/// linear 0.5, 0.7354; C and E as halves). Catches a conversion that loads the EXR un-premultiplied while planning reads
/// it straight (green 2.0 clamps to 1.0 in A, 6.0 in C, 2.0 in E).
#[test]
fn straight_exr_emissive_is_judged_by_stored_values() {
    use HdrDisplay::*;
    // Green rises along x to its peak at x = 15, exact as stored.
    let exr = |[red, green, blue]: [f32; 3], alpha: f32| {
        DynamicImage::ImageRgba32F(ImageBuffer::from_fn(16, 16, |x, _| {
            Rgba([red, green - 0.02 * (15 - x) as f32, blue, alpha])
        }))
    };
    let bc7 = (Format::Bc7, ColorTag::Srgb);
    let bc6h = (Format::Bc6hUf16, ColorTag::NotApplicable);
    let skipped: &[&str] = &["(the HDR check is skipped)"];
    // Hand values: BC7 sRGB holds 8-bit codes of the sRGB-encoded linear 0.5; BC6H holds the half within 1 %.
    let srgb_half = Some(PeakGreen {
        stored: 0.7354,
        tol: 2.0 / 255.0,
    });
    let cases = [
        Emissive {
            case: "A",
            rgb: [0.2, 0.5, 0.1],
            alpha: 0.25,
            keep_alpha: false,
            straight: true,
            format: None,
            want: bc7,
            hdr: false,
            peak: 0.5,
            display: None,
            notice: &["peak 0.50 ≤ 1.0", "→ BC7 sRGB"],
            clip: None,
            green: srgb_half,
        },
        Emissive {
            case: "B",
            rgb: [0.2, 0.5, 0.1],
            alpha: 0.25,
            keep_alpha: false,
            straight: false,
            format: None,
            want: bc6h,
            hdr: true,
            peak: 2.0,
            display: Some(ToneMap),
            notice: &["peak 2.00 > 1.0", "→ BC6H"],
            clip: None,
            green: None,
        },
        Emissive {
            case: "C",
            rgb: [0.2, 1.5, 0.1],
            alpha: 0.25,
            keep_alpha: false,
            straight: true,
            format: None,
            want: bc6h,
            hdr: true,
            peak: 1.5,
            display: Some(ToneMap),
            notice: &["peak 1.50 > 1.0", "→ BC6H"],
            clip: None,
            green: Some(PeakGreen {
                stored: 1.5,
                tol: 0.015,
            }),
        },
        Emissive {
            case: "D",
            rgb: [0.2, 1.5, 0.1],
            alpha: 0.25,
            keep_alpha: false,
            straight: true,
            format: Some("bc7"),
            want: bc7,
            hdr: true,
            peak: 1.5,
            display: None,
            notice: skipped,
            clip: Some("range 0.1 to 1.5:"),
            green: None,
        },
        Emissive {
            case: "E",
            rgb: [0.2, 0.5, 0.1],
            alpha: 0.25,
            keep_alpha: false,
            straight: true,
            format: Some("bc6h_uf16"),
            want: bc6h,
            hdr: false,
            peak: 0.5,
            display: Some(AsSrgbCodes),
            notice: skipped,
            clip: None,
            green: Some(PeakGreen {
                stored: 0.5,
                tol: 0.005,
            }),
        },
        Emissive {
            case: "F",
            rgb: [-0.25, 0.5, 0.1],
            alpha: 0.25,
            keep_alpha: false,
            straight: true,
            format: None,
            want: bc7,
            hdr: false,
            peak: 0.5,
            display: None,
            notice: &["peak 0.50 ≤ 1.0", "→ BC7 sRGB"],
            clip: Some("range -0.25 to 0.5:"),
            green: None,
        },
        Emissive {
            case: "G",
            rgb: [-0.75, -0.25, -0.5],
            alpha: 0.25,
            keep_alpha: false,
            straight: true,
            format: None,
            want: bc7,
            hdr: false,
            peak: -0.25,
            display: None,
            notice: &["peak -0.25 ≤ 1.0", "→ BC7 sRGB"],
            clip: Some("range -0.75 to -0.25:"),
            green: None,
        },
        Emissive {
            case: "H1",
            rgb: [0.2, 0.5, 0.1],
            alpha: 2.0,
            keep_alpha: false,
            straight: true,
            format: None,
            want: bc7,
            hdr: false,
            peak: 0.5,
            display: None,
            notice: &["peak 0.50 ≤ 1.0", "→ BC7 sRGB"],
            clip: None,
            green: None,
        },
        Emissive {
            case: "H2",
            rgb: [0.2, 0.5, 0.1],
            alpha: 2.0,
            keep_alpha: true,
            straight: true,
            format: None,
            want: bc7,
            hdr: false,
            peak: 0.5,
            display: None,
            notice: &["peak 0.50 ≤ 1.0", "→ BC7 sRGB"],
            clip: Some("range 0.1 to 2:"),
            green: None,
        },
    ];
    let mut failures = Vec::new();
    for c in cases {
        let straight = format!("alpha.exr_straight={}", c.straight);
        let format = c.format.map(|f| format!("format={f}"));
        let policy = if c.keep_alpha {
            "alpha.policy=blend"
        } else {
            "alpha.policy=remove"
        };
        let mut sets = vec!["subtype=pbr_emissive", policy, straight.as_str()];
        sets.extend(format.as_deref());
        let (j, display, r, src) =
            preview_job("textures/pbr/lamp.exr", &exr(c.rgb, c.alpha), &sets, None);
        let green = peak_green(&r, &src);
        let green_ok = c.green.as_ref().is_none_or(|g| {
            (green[0] - g.stored).abs() <= 0.001
                && (green[1] - g.stored).abs() <= 0.001
                && (green[2] - g.stored).abs() <= g.tol
        });
        let notice = j
            .warnings
            .iter()
            .find(|w| w.code == Code::FmtHdrSource)
            .expect("FMT-HDR-SOURCE");
        let clip: Vec<_> = j
            .warnings
            .iter()
            .filter(|w| w.code == Code::LossClampHdr)
            .map(|w| w.message.as_str())
            .collect();
        let clip_ok = match c.clip {
            Some(range) => clip.len() == 1 && clip[0].contains(range),
            None => clip.is_empty(),
        };
        // Every case runs, so one failure lists every case that went wrong.
        let ok = (j.profile.format, j.profile.color.tag) == c.want
            && notice.data["hdr"] == c.hdr
            && notice.data["peak"] == c.peak
            && notice.data["explicit"] == c.format.is_some()
            && c.notice.iter().all(|part| notice.message.contains(part))
            && display == [c.display; 3]
            && clip_ok
            && green_ok;
        if !ok {
            failures.push(format!(
                "{}: {:?} {:?}, {} {}, display {display:?}, clip {clip:?}, peak green {green:?}",
                c.case, j.profile.format, j.profile.color.tag, notice.message, notice.data
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A 16 x 16 EXR whose every texel stores `px`.
fn flat_exr(px: [f32; 4]) -> DynamicImage {
    DynamicImage::ImageRgba32F(ImageBuffer::from_pixel(16, 16, Rgba(px)))
}

/// The LOSS-CLAMP-HDR messages of `j`.
fn clip_messages(j: &ResolvedJob) -> Vec<&str> {
    j.warnings
        .iter()
        .filter(|w| w.code == Code::LossClampHdr)
        .map(|w| w.message.as_str())
        .collect()
}

/// Note NC17: a grey map that reads its value from alpha (`channels.grayscale_source = "a"`) consumes the alpha even
/// though `alpha.policy = "remove"` drops the channel, so its alpha 2.0 is in LOSS-CLAMP-HDR's range; read from R,
/// the same file's alpha is dropped and its stored RGB (0.2, 0.5, 0.1) clips nothing. Catches a rule that counts alpha
/// only by the policy (no warning from A).
#[test]
fn a_grey_map_from_alpha_counts_alpha_in_the_clip_range() {
    for (source, want) in [("a", Some("range 0.1 to 2:")), ("r", None)] {
        let d = tempfile::tempdir().unwrap();
        let pick = format!("channels.grayscale_source={source}");
        let sets = [
            "subtype=gray",
            "alpha.policy=remove",
            "alpha.exr_straight=true",
            pick.as_str(),
        ];
        let c = Case { sets: &sets, ..CS };
        let j = plan_one(
            d.path(),
            "textures/a/mask.exr",
            flat_exr([0.2, 0.5, 0.1, 2.0]),
            &c,
        );
        let clip = clip_messages(&j);
        match want {
            Some(range) => assert!(
                clip.len() == 1 && clip[0].contains(range),
                "{source}: {clip:?}"
            ),
            None => assert!(clip.is_empty(), "{source}: {clip:?}"),
        }
    }
}

/// Note NC16 on a type other than the emissive: a straight-alpha EXR diffuse going to BC7 with stored R -0.25 under
/// alpha 0.25 prints the stored range -0.25 to 0.5, both from a fresh analysis and from the disk cache reopened with no
/// load (hand values; un-premultiplied it would be -1 to 2). Catches the stored range read only for `pbr_emissive`,
/// and a cached entry that loses the stored minima (the reopened plan would see 0 and warn of nothing).
#[test]
fn a_straight_diffuse_prints_its_stored_range_from_the_cache_too() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "textures/a/wall.exr",
        &flat_exr([-0.25, 0.5, 0.1, 0.25]),
    );
    let cache = d.path().join("cache");
    let sets = [
        "subtype=diffuse",
        "format=bc7",
        "alpha.policy=remove",
        "alpha.exr_straight=true",
    ];
    let c = Case { sets: &sets, ..CS };
    let plan = |s: &Session| {
        let rep = Reporter::new(Arc::new(NullSink), "t");
        let p = s
            .plan(request(d.path(), &c), &rep, &CancelToken::default())
            .unwrap();
        assert_eq!(p.jobs.len(), 1);
        p.jobs[0].clone()
    };
    let session = || {
        Session::new()
            .unwrap()
            .with_disk_cache(cache.clone(), u64::MAX)
    };
    let fresh = plan(&session());
    let s = session();
    let cached = plan(&s);
    assert_eq!(
        s.cache().loads(),
        0,
        "the second plan read the cached entry"
    );
    for (when, j) in [("fresh", &fresh), ("cached", &cached)] {
        let clip = clip_messages(j);
        assert!(
            clip.len() == 1 && clip[0].contains("range -0.25 to 0.5:"),
            "{when}: {clip:?}"
        );
    }
}

/// Note NC17: IN-NONFINITE counts the samples the conversion reads. Stored R -f32::MAX under alpha 0.25 is finite read
/// straight, but its un-premultiplied value -f32::MAX / 0.25 overflows to -inf: the straight read has no IN-NONFINITE,
/// the un-premultiplied read of the same file keeps it. Catches the un-premultiplied count used for a straight read,
/// and the stored count used whatever the setting.
#[test]
fn in_nonfinite_counts_the_values_the_conversion_reads() {
    for straight in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let s = format!("alpha.exr_straight={straight}");
        let sets = [
            "subtype=diffuse",
            "format=bc7",
            "alpha.policy=remove",
            s.as_str(),
        ];
        let c = Case { sets: &sets, ..CS };
        let j = plan_one(
            d.path(),
            "textures/a/wall.exr",
            flat_exr([-f32::MAX, 0.5, 0.1, 0.25]),
            &c,
        );
        let nonfinite = j.warnings.iter().any(|w| w.code == Code::InNonfinite);
        assert_eq!(nonfinite, !straight, "{straight}: {:?}", j.warnings);
    }
}

/// A user preset whose PBR albedo is BC6H with linear content: a layer below the `float-source` fact.
const LINEAR_ALBEDO: &str =
    "schema_version = 1\nid = \"lin\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
[subtypes.pbr_albedo]\nformat = \"bc6h_uf16\"\ncolor = { content = \"linear\", tag = \"n/a\" }\n";

/// NC6 fix round 1: linear content a preset chose stays the preset's on a float albedo, so it previews as raw values
/// (`AsRawLinear`), as its explicitly linear BC7 form stores them. The `float-source` fact used to take the provenance
/// over, which gave `AsSrgbCodes`.
#[test]
fn a_preset_linear_on_a_float_albedo_keeps_its_layer() {
    let got = preview_display_with(
        "textures/pbr/wall.tif",
        &float_in_range(),
        &["subtype=pbr_albedo"],
        Some(LINEAR_ALBEDO),
    );
    assert_eq!(got, [Some(HdrDisplay::AsRawLinear); 3]);
}

/// NC6 fix round 1: the HDR fact travels with the job. A glow peaking at 4, planned by an engine and previewed by a
/// session whose cache never read it, is still `ToneMapEncoded`; the cache lookup gave `AsUnormCodes`.
#[test]
fn the_hdr_fact_travels_with_the_job() {
    let d = tempfile::tempdir().unwrap();
    let rel = "textures/a/lamp.tif";
    put(d.path(), rel, &float_ramp(4.0));
    let sets = ["subtype=glow", "format=bc6h_uf16", "color.tag=n/a"];
    let c = Case { sets: &sets, ..CS };
    let cancel = CancelToken::default();
    let rep = Reporter::new(Arc::new(NullSink), "t");
    let plan = Engine::new()
        .unwrap()
        .plan(request(d.path(), &c), &rep, &cancel)
        .unwrap();
    let j = &plan.jobs[0];
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    let s = Session::new().unwrap();
    let r = s.preview(j, 64, &cancel).unwrap();
    let src = s.preview_source_stored(j, 64, &cancel).unwrap();
    let want = Some(HdrDisplay::ToneMapEncoded);
    assert_eq!([r.display, r.source.display, src.display], [want; 3]);
}
