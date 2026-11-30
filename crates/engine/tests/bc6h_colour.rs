//! Note NC2: BC6H on a colour map (`Category::Color`, not the cubemap) under cs needs a 16-bit or deeper source
//! without varying alpha; any other source is blocked with FMT-BC6H-SOURCE, whichever layer chose BC6H.
use engine::api::*;
use engine::codes::{Code, Severity};
use engine::config::*;
use engine::dds::{read_dds, DdsPixelFormat, DDPF_ALPHAPIXELS};
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{allowed_encodings, AcceptSuggestions, JobStatus, ResolvedJob};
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
