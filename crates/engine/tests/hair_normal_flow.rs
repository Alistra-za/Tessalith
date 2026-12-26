//! Note PP: `hair_normal_flow`, a hair normal map with normal X/Y in RG and flow X/Y in BA.
use engine::api::*;
use engine::codes::Code;
use engine::config::*;
use engine::dds::{read_dds, DdsFile, DdsPixelFormat};
use engine::decode::{decode_level, Decoded};
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{offered, AcceptSuggestions, JobStatus, ResolvedJob};
use image::{DynamicImage, ImageBuffer, Rgba};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;

/// An 8-bit code of a signed component.
fn code(v: f64) -> u8 {
    ((v * 0.5 + 0.5) * 255.0).round() as u8
}

/// Unit normal and flow of texel `(x, y)`: both vary along both axes, each in its own way.
fn vectors(x: u32, y: u32) -> ([f64; 2], [f64; 2]) {
    let (x, y) = (f64::from(x), f64::from(y));
    let n = [0.5 * (x * 0.37 + y * 0.11).sin(), 0.4 * (y * 0.29).cos()];
    let a = x * 0.05 + y * 0.09;
    (n, [a.cos(), a.sin()])
}

fn put(dir: &Path, rel: &str, img: DynamicImage) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    img.save(p).unwrap();
}

fn request(dir: &Path, target: Target, sets: &[&str]) -> BatchRequest {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), target);
    req.recursive = true;
    req.validate = true;
    req.accept = AcceptSuggestions::High;
    req.on_existing = OnExisting::Overwrite;
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    req
}

fn convert(req: BatchRequest) -> (BatchSummary, Vec<EngineEvent>) {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "hair-normal-flow");
    let cancel = CancelToken::default();
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &cancel).unwrap();
    let summary = e.run(plan, &rep, &cancel).unwrap();
    (summary, sink.take())
}

/// Control, captured at 237266023: a separate `_flow` and its `_n` keep their bytes.
#[test]
fn a_separate_flow_is_unchanged() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "textures/a/x_n.png",
        DynamicImage::ImageRgba8(ImageBuffer::from_fn(64, 64, |x, y| {
            let ([nx, ny], _) = vectors(x, y);
            let nz = (1.0 - nx * nx - ny * ny).sqrt();
            Rgba([code(nx), code(ny), code(nz), (x * 3 + y) as u8])
        })),
    );
    put(
        d.path(),
        "textures/a/x_flow.png",
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, y| {
            let (_, [fx, fy]) = vectors(x, y);
            image::Rgb([code(fx), code(fy), 0])
        })),
    );
    let (s, events) = convert(request(
        d.path(),
        Target::Cs,
        &["file:**/x_n.png.format=rgba8"],
    ));
    assert_eq!(
        (s.converted, s.failed, s.skipped, s.validation_failed),
        (2, 0, 0, 0),
        "{events:#?}"
    );
    let sha = |name: &str| {
        let bytes = std::fs::read(d.path().join("out/textures/a").join(name)).unwrap();
        hex::encode(Sha256::digest(bytes))
    };
    assert_eq!(
        [sha("x_n.dds"), sha("x_flow.dds")],
        [
            "9d5f7087fa32b04b0e3327ff29c74cc70c078e97b3bb4b1098471632afef7f4c",
            "b375b381727dd46fdfe3293e71ca54ca2b218d466a3587ebb74d42b3a08a90fb"
        ]
        .map(String::from)
    );
}

const TYPE: &str = "file:**/x_n.*.subtype=hair_normal_flow";
const RGBA8: &str = "file:**/x_n.*.format=rgba8";

fn plan_jobs(req: BatchRequest) -> Vec<ResolvedJob> {
    let rep = Reporter::new(Arc::new(NullSink), "hair-normal-flow");
    let e = Engine::new().unwrap();
    e.plan(req, &rep, &CancelToken::default()).unwrap().jobs
}

/// Converts `in/textures/a/<name>` alone with `sets` under cs and reads its DDS.
fn converted(name: &str, img: DynamicImage, sets: &[&str]) -> (DdsFile, Vec<EngineEvent>) {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), &format!("textures/a/{name}"), img);
    let (s, events) = convert(request(d.path(), Target::Cs, sets));
    assert_eq!(
        (s.converted, s.failed, s.skipped, s.validation_failed),
        (1, 0, 0, 0),
        "{events:#?}"
    );
    let bytes = std::fs::read(d.path().join("out/textures/a/x_n.dds")).unwrap();
    (read_dds(&bytes).unwrap(), events)
}

fn texels(dds: &DdsFile, level: usize) -> Vec<[u8; 4]> {
    let (w, h, range) = &dds.levels[level];
    match decode_level(dds.format, *w, *h, &dds.data[range.clone()]).unwrap() {
        Decoded::Ldr(px) => px,
        Decoded::Hdr(_) => panic!("an 8-bit file"),
    }
}

/// A packed source. The flow has no direction in one corner (code 128, 128) and is short in another.
fn packed(w: u32, h: u32) -> image::RgbaImage {
    ImageBuffer::from_fn(w, h, |x, y| {
        let ([nx, ny], [fx, fy]) = vectors(x, y);
        let k = match (x < 16, y < 16) {
            (true, true) => 0.0,
            (false, true) => 0.4,
            _ => 1.0,
        };
        Rgba([code(nx), code(ny), code(fx * k), code(fy * k)])
    })
}

/// An f64 image of (normal X, Y, Z, flow X, Y): the reference the engine's levels are compared with.
struct Reference {
    w: u32,
    h: u32,
    v: Vec<[f64; 5]>,
}

impl Reference {
    fn of(w: u32, h: u32, stored: impl Fn(u32, u32) -> [f64; 4]) -> Self {
        let texel = |i: u32| {
            let [x, y, fx, fy] = stored(i % w, i / w).map(|c| c * 2.0 - 1.0);
            let k = f64::from(u8::from(fx.hypot(fy) >= 0.02));
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            [x, y, z, fx * k, fy * k]
        };
        let v = (0..w * h).map(texel).collect();
        Reference { w, h, v }
    }

    fn of_png(img: &image::RgbaImage) -> Self {
        Self::of(img.width(), img.height(), |x, y| {
            img.get_pixel(x, y).0.map(|c| f64::from(c) / 255.0)
        })
    }

    /// The mean over each destination texel's area.
    fn resized(&self, w: u32, h: u32) -> Self {
        let axis = |i: u32, n: u32, m: u32| {
            let scale = f64::from(n) / f64::from(m);
            let (lo, hi) = (f64::from(i) * scale, f64::from(i + 1) * scale);
            (0..n)
                .map(move |j| {
                    let over = hi.min(f64::from(j + 1)) - lo.max(f64::from(j));
                    (j, over.max(0.0) / scale)
                })
                .filter(|(_, weight)| *weight > 0.0)
        };
        let mut v = vec![];
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0.0; 5];
                for (sy, wy) in axis(y, self.h, h) {
                    for (sx, wx) in axis(x, self.w, w) {
                        let t = self.v[(sy * self.w + sx) as usize];
                        sum.iter_mut().zip(t).for_each(|(s, t)| *s += t * wx * wy);
                    }
                }
                v.push(sum);
            }
        }
        Reference { w, h, v }
    }

    /// Both halves at unit length; a flow without direction stays zero.
    fn unit(&self) -> Self {
        let texel = |&[x, y, z, fx, fy]: &[f64; 5]| {
            let n = (x * x + y * y + z * z).sqrt();
            let f = fx.hypot(fy);
            let k = if f >= 0.02 { 1.0 / f } else { 0.0 };
            [x / n, y / n, z / n, fx * k, fy * k]
        };
        Reference {
            v: self.v.iter().map(texel).collect(),
            ..*self
        }
    }

    /// Every level of `dds` is within one code of this mip 0 and its area means.
    fn check(self, dds: &DdsFile) {
        assert_eq!((dds.width, dds.height), (self.w, self.h));
        let mut acc = self;
        for level in 0..dds.levels.len() {
            if level > 0 {
                acc = acc.resized((acc.w / 2).max(1), (acc.h / 2).max(1));
            }
            for (i, (got, v)) in texels(dds, level).iter().zip(acc.unit().v).enumerate() {
                let [x, y, _, fx, fy] = v;
                let flow = if fx == 0.0 && fy == 0.0 {
                    [0.0, 1.0]
                } else {
                    [fx, fy]
                };
                let want = [x, y, flow[0], flow[1]].map(|v| (v * 0.5 + 0.5) * 255.0);
                assert!(
                    got.iter()
                        .zip(want)
                        .all(|(g, w)| (f64::from(*g) - w).abs() <= 1.0),
                    "mip {level} texel {i}: {got:?} vs {want:?}"
                );
            }
        }
        assert_eq!((acc.w, acc.h), (1, 1), "a full chain");
    }
}

/// Catches plain stored averages (short flows), a 2D renormalise of RG, and a corner without direction averaged in.
#[test]
fn a_packed_image_converts_and_every_mip_is_unit() {
    let src = packed(64, 64);
    let (dds, _) = converted("x_n.png", src.clone().into(), &[TYPE, RGBA8]);
    for level in 0..dds.levels.len() {
        for px in texels(&dds, level) {
            let [fx, fy] = [px[2], px[3]].map(|c| f64::from(c) / 255.0 * 2.0 - 1.0);
            let len = fx.hypot(fy);
            assert!((len - 1.0).abs() <= 2.0 / 255.0, "mip {level}: {px:?}");
        }
    }
    for (got, want) in texels(&dds, 0).iter().zip(src.pixels()) {
        assert!(got[0].abs_diff(want[0]) <= 1 && got[1].abs_diff(want[1]) <= 1);
    }
    assert_eq!(texels(&dds, 0)[0][2..], [128, 255], "no direction");
    Reference::of_png(&src).check(&dds);
}

#[test]
fn a_packed_image_converts_as_bc7_unorm() {
    let (dds, _) = converted("x_n.png", packed(64, 64).into(), &[TYPE]);
    assert_eq!(dds.format, DdsPixelFormat::Bc7 { srgb: false });
    assert_eq!(engine::dds::dxgi_format(Format::Bc7, false), 98);
}

/// Catches a flip that also negates the flow's Y, and none at all.
#[test]
fn green_flips_the_normal_only() {
    let with = |green: &str| {
        let set = format!("file:**/x_n.png.channels.green_convention={green}");
        converted("x_n.png", packed(64, 64).into(), &[TYPE, RGBA8, &set]).0
    };
    let (dx, gl) = (with("directx"), with("opengl"));
    for level in 0..dx.levels.len() {
        for (a, b) in texels(&dx, level).iter().zip(texels(&gl, level)) {
            assert!(b[1].abs_diff(255 - a[1]) <= 1, "mip {level}: {a:?} {b:?}");
            assert_eq!([a[0], a[2], a[3]], [b[0], b[2], b[3]], "mip {level}");
        }
    }
}

/// Alpha is flow Y, so an EXR's RGB is never divided by it, whatever the file's own entry says.
#[test]
fn a_packed_exr_is_read_as_stored() {
    let stored = |x: u32, y: u32| {
        let ([nx, ny], _) = vectors(x, y);
        let ramp = |v: u32| v as f32 / 63.0;
        [
            (nx * 0.5 + 0.5) as f32,
            (ny * 0.5 + 0.5) as f32,
            0.8 + 0.1 * ramp(y),
            0.25 + 0.5 * ramp(x),
        ]
    };
    let exr =
        || DynamicImage::ImageRgba32F(ImageBuffer::from_fn(64, 64, |x, y| Rgba(stored(x, y))));
    let off = "file:**/x_n.exr.alpha.exr_straight=false";
    for (sets, notes) in [(&[TYPE, RGBA8][..], 0), (&[TYPE, RGBA8, off][..], 1)] {
        let (dds, _) = converted("x_n.exr", exr(), sets);
        Reference::of(64, 64, |x, y| stored(x, y).map(f64::from)).check(&dds);
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "textures/a/x_n.exr", exr());
        let job = plan_jobs(request(d.path(), Target::Cs, sets)).remove(0);
        assert!(job.profile.alpha.exr_straight, "{sets:?}");
        let dropped = (job.warnings.iter())
            .filter(|w| w.code == Code::CfgInheritDropped)
            .inspect(|w| assert_eq!(w.data["field"], "alpha.exr_straight"));
        assert_eq!(dropped.count(), notes, "{sets:?}");
    }
}

/// What is shown for a packed EXR is what the export reads: the statistics and the thumbnail are of the stored pixels, in
/// a cold plan, after the type was given or taken back, and from the store on disk. Another type keeps the divided ones.
#[test]
fn a_packed_exr_is_shown_as_stored() {
    use engine::session::{make_thumbnail, Session};
    let d = tempfile::tempdir().unwrap();
    // Alpha 0.25 to 0.75, so dividing by it moves every colour.
    let px = |x: u32, y: u32| Rgba([0.2, y as f32 / 80.0, 0.3, 0.25 + x as f32 / 126.0]);
    let exr = ImageBuffer::from_fn(64, 64, px);
    put(
        d.path(),
        "textures/a/x_n.exr",
        DynamicImage::ImageRgba32F(exr),
    );
    let file = d.path().join("in/textures/a/x_n.exr");
    let read = |straight: bool| {
        let (img, info) = engine::load::load_image_as(&file, straight).unwrap();
        let of = engine::analyse::analyse(&img, &info).channels;
        (of, make_thumbnail(&img, &info))
    };
    let (stored, divided) = (read(true), read(false));
    let session = || {
        let store = d.path().join("cache");
        Session::new().unwrap().with_disk_cache(store, 1 << 30)
    };
    let shown = |s: &Session, sets: &[&str]| {
        let rep = Reporter::new(Arc::new(NullSink), "hair-normal-flow");
        let req = request(d.path(), Target::Cs, sets);
        let plan = s.plan(req, &rep, &CancelToken::default()).unwrap();
        let job = &plan.jobs[0];
        let of = s.cache().analysis(job).unwrap().channels;
        (of, (*s.thumbnail(job).unwrap()).clone())
    };
    let cold = session();
    // The store keeps a thumbnail as BC7.
    let same = |got: &(_, engine::session::Thumbnail), want: &(_, engine::session::Thumbnail)| {
        let codes = got.1.rgba.iter().zip(&want.1.rgba);
        got.0 == want.0 && codes.map(|(a, b)| a.abs_diff(*b)).max() < Some(16)
    };
    assert!(!same(&stored, &divided), "premise");
    assert_eq!(shown(&cold, &[TYPE]), stored, "cold");
    assert_eq!(shown(&cold, &[]), divided, "the type taken back");
    assert!(same(&shown(&cold, &[TYPE]), &stored), "and given again");
    assert_eq!(cold.cache().loads(), 2, "one load for each reading");
    let next = session();
    assert!(same(&shown(&next, &[TYPE]), &stored), "from the disk");
    assert!(same(&shown(&next, &[]), &divided), "from the disk");
    assert_eq!(next.cache().loads(), 0);
}

#[test]
fn settings_the_type_refuses_are_errors() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "textures/a/x_n.png", packed(64, 64).into());
    let job = |set: &str| plan_jobs(request(d.path(), Target::Cs, &[TYPE, set])).remove(0);
    let formats = "hair_normal_flow is written as BC7 or RGBA8";
    let packed_map = "hair_normal_flow is a packed map";
    let taken: Vec<&str> = [
        ("file:**/x_n.png.format=bc5", formats),
        ("file:**/x_n.png.format=bc4", formats),
        ("file:**/x_n.png.format=r8", formats),
        ("file:**/x_n.png.format=rg8", formats),
        ("file:**/x_n.png.format=rgba16f", packed_map),
        ("file:**/x_n.png.format=bc6h_uf16", packed_map),
        ("file:**/x_n.png.format=bc3", formats),
        ("file:**/x_n.png.format=rgb8", formats),
        ("file:**/x_n.png.color.tag=srgb", formats),
        ("file:**/x_n.png.channels.swizzle=bgra", "channels.swizzle"),
        ("file:**/x_n.png.alpha.policy=blend", "alpha.policy"),
        ("file:**/x_n.png.alpha.policy=remove", "alpha.policy"),
    ]
    .into_iter()
    .filter(|(set, why)| {
        let j = job(set);
        let named =
            (j.warnings.iter()).any(|w| w.code == Code::CfgInvalid && w.message.contains(why));
        !(named && matches!(j.status, JobStatus::Error { .. }))
    })
    .map(|(set, _)| set)
    .collect();
    assert!(taken.is_empty(), "accepted: {taken:?}");
    // Note PQ3: blue is flow X, so the two-channel normal rule says nothing true here; the refusal above is the one.
    for format in [Format::Bc4, Format::Bc5, Format::R8, Format::Rg8] {
        let j = job(&format!("file:**/x_n.png.format={}", format.id()));
        let bc5 = (j.warnings.iter()).filter(|w| w.code == Code::FmtBc5Normal);
        assert_eq!(bc5.count(), 0, "{format:?}: {:?}", j.warnings);
        assert!(
            !Subtype::HairNormalFlow.always_unit_base(format),
            "{format:?}"
        );
        assert!(
            !Subtype::HairNormalFlow.needs_unit_base(format),
            "{format:?}"
        );
    }
    for set in ["mips.filter=kaiser", RGBA8] {
        let j = job(set);
        assert_eq!(j.status, JobStatus::Ready, "{set}: {:?}", j.warnings);
        assert_eq!(j.profile.mips.filter, MipFilter::Box, "{set}");
    }
}

/// The policy an all-255 alpha suggests (`remove`) would drop flow Y, and mip 0 writes the flow at unit length, so its
/// alpha is neither opaque nor gone.
#[test]
fn an_opaque_source_keeps_its_alpha_as_data() {
    let rgb = DynamicImage::ImageRgba8(packed(64, 64)).to_rgb8();
    let opaque = DynamicImage::ImageRgb8(rgb).to_rgba8();
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "textures/a/x_n.png", opaque.into());
    let j = plan_jobs(request(d.path(), Target::Cs, &[TYPE])).remove(0);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Data);
    assert!(!j.opaque_alpha);
    let (img, info) = engine::load::load_image(&j.input).unwrap();
    let a = engine::analyse::analyse(&img, &info);
    assert!(!engine::policy::alpha_gone(&j.profile, &a));
}

/// A legacy DDS header for a 64x64 image: pixel format flags, FourCC, bit count and masks.
fn legacy_dds(flags: u32, fourcc: &[u8; 4], bits: u32, masks: [u32; 4], data: &[u8]) -> Vec<u8> {
    let mut words = vec![u32::from_le_bytes(*b"DDS "), 124, 0x1007, 64, 64, 0, 0, 1];
    words.extend([0; 11]);
    words.extend([32, flags, u32::from_le_bytes(*fourcc), bits]);
    words.extend(masks);
    words.extend([0x1000, 0, 0, 0, 0]);
    let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    bytes.extend(data);
    bytes
}

/// Every layout is read as four channels, with the missing ones made up. Catches a check of `has_alpha` alone (grey
/// with alpha), of the channel count alone (A8L8 counts four), and one of the pixels (the last image is grey too).
#[test]
fn a_source_without_its_own_four_channels_is_refused() {
    let rgba = DynamicImage::ImageRgba8(packed(64, 64));
    let png = |img: DynamicImage| {
        let mut bytes = std::io::Cursor::new(vec![]);
        img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    };
    let pairs = [100u8, 50].repeat(64 * 64);
    let rg8 = legacy_dds(0x40, &[0; 4], 16, [0xff, 0xff00, 0, 0], &pairs);
    let a8l8 = legacy_dds(0x2_0001, &[0; 4], 16, [0xff, 0, 0, 0xff00], &pairs);
    let bc5 = legacy_dds(0x4, b"ATI2", 0, [0; 4], &[0; 64 * 64]);
    let grey_rgba = ImageBuffer::from_pixel(64, 64, Rgba([100u8, 100, 100, 50]));
    let grey_alpha = ImageBuffer::from_pixel(64, 64, image::LumaA([100u8, 50]));
    for (what, name, bytes, missing) in [
        ("RGB", "x_n.png", png(rgba.to_rgb8().into()), "no alpha"),
        ("RG8", "x_n.dds", rg8, "no blue or alpha"),
        ("BC5", "x_n.dds", bc5, "no blue or alpha"),
        (
            "grey",
            "x_n.png",
            png(rgba.to_luma8().into()),
            "no green, blue or alpha",
        ),
        (
            "grey with alpha",
            "x_n.png",
            png(grey_alpha.into()),
            "no green or blue",
        ),
        ("A8L8", "x_n.dds", a8l8, "no green or blue"),
        ("RGBA", "x_n.png", png(rgba), ""),
        ("grey RGBA", "x_n.png", png(grey_rgba.into()), ""),
    ] {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("in/textures/a").join(name);
        std::fs::create_dir_all(input.parent().unwrap()).unwrap();
        std::fs::write(&input, bytes).unwrap();
        let req = request(d.path(), Target::Cs, &[TYPE, "reencode=true"]);
        let j = plan_jobs(req).remove(0);
        let refusals: Vec<_> = (j.warnings.iter())
            .filter(|w| w.code == Code::CfgInvalid)
            .map(|w| w.message.as_str())
            .collect();
        if missing.is_empty() {
            assert_eq!(j.status, JobStatus::Ready, "{what}: {:?}", j.warnings);
            continue;
        }
        assert!(matches!(j.status, JobStatus::Error { .. }), "{what}");
        assert_eq!(refusals.len(), 1, "{what}: {refusals:?}");
        assert!(
            refusals[0].ends_with(&format!("this one has {missing}")),
            "{what}: {refusals:?}"
        );
    }
}

/// Catches `normal` as the fallback, which would read the flow as blue.
#[test]
fn vanilla_refuses_the_type_even_when_allowed() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "textures/a/x_n.png", packed(64, 64).into());
    let mut req = request(d.path(), Target::Vanilla, &[TYPE]);
    req.allow = [Code::CfgUnavailable].into_iter().collect();
    let (s, events) = convert(req);
    assert_eq!((s.converted, s.skipped), (0, 1), "{events:#?}");
    assert!(!d.path().join("out/textures/a/x_n.dds").exists());
}

#[test]
fn the_type_is_offered_on_cs_and_never_suggested() {
    assert!(offered(Target::Cs, Subtype::HairNormalFlow));
    assert!(!offered(Target::Vanilla, Subtype::HairNormalFlow));
    let d = tempfile::tempdir().unwrap();
    for name in ["x", "x_n", "x_flow", "hair_normal_flow"] {
        let rel = format!("textures/hair/{name}.png");
        put(d.path(), &rel, packed(64, 64).into());
    }
    let jobs = plan_jobs(request(d.path(), Target::Cs, &[]));
    assert_eq!(jobs.len(), 4);
    for j in &jobs {
        assert!(
            j.profile.subtype != Subtype::HairNormalFlow
                && (j.suggestions.iter()).all(|s| s.subtype != Subtype::HairNormalFlow),
            "{}",
            j.game_path
        );
    }
    let n = jobs.iter().find(|j| j.input.ends_with("x_n.png")).unwrap();
    assert_eq!(n.profile.subtype, Subtype::Normal);
}

#[test]
fn rdo_changes_nothing_and_says_why() {
    for format in ["bc7", "rgba8"] {
        let format = format!("file:**/x_n.png.format={format}");
        let with = |level: &str| {
            let set = format!("file:**/x_n.png.encoder.rdo={level}");
            converted("x_n.png", packed(64, 64).into(), &[TYPE, &format, &set])
        };
        let ((off, _), (strong, events)) = (with("off"), with("strong"));
        assert!(off.data == strong.data, "{format}: RDO changed the bytes");
        let why = "no measured level for this texture type";
        assert!(
            events.iter().any(|e| matches!(
                &e.kind,
                EventKind::Warning(w) if w.code == Code::RdoNoLevel && w.message.contains(why)
            )),
            "{format}: {events:#?}"
        );
    }
}

/// 48x64 is written 32x64; `resize = half` halves both sides. Catches codes averaged without Z, and a level built from
/// the resize's unnormalised vectors.
#[test]
fn resizing_keeps_both_halves() {
    let src = packed(48, 64);
    let (dds, _) = converted("x_n.png", src.clone().into(), &[TYPE, RGBA8]);
    let resized = Reference::of_png(&src).resized(32, 64).unit();
    resized.check(&dds);
    let src = packed(64, 64);
    let half = [TYPE, RGBA8, "resize=half", "resize_floor=16"];
    let (dds, _) = converted("x_n.png", src.clone().into(), &half);
    let resized = Reference::of_png(&src).resized(32, 32).unit();
    resized.check(&dds);
}

/// Warnings of `code` on `x_n.png` filled with `px`, as a plain normal and as hair.
fn source_warnings(px: [u8; 4], code: Code) -> [usize; 2] {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "textures/a/x_n.png",
        DynamicImage::ImageRgba8(ImageBuffer::from_pixel(64, 64, Rgba(px))),
    );
    [&[][..], &[TYPE][..]].map(|sets| {
        let j = plan_jobs(request(d.path(), Target::Cs, sets)).remove(0);
        let want = if sets.is_empty() {
            Subtype::Normal
        } else {
            Subtype::HairNormalFlow
        };
        assert_eq!(j.profile.subtype, want, "premise");
        (j.warnings.iter()).filter(|w| w.code == code).count()
    })
}

/// Note PQ3: RGB (191, 128, 128) reads as a normal of length 0.5 (mean |length-1| = 0.5), but hair's blue is flow X and
/// both vectors are renormalised at export.
#[test]
fn a_source_far_from_unit_gets_no_length_warning() {
    assert_eq!(
        source_warnings([191, 128, 128, 255], Code::ChanNormalLength),
        [1, 0]
    );
}

/// Note PQ3: a flat normal with a +Y flow is (128, 128, 128), which reads as a grey source.
#[test]
fn a_grey_source_gets_no_grayscale_contradiction() {
    assert_eq!(
        source_warnings([128, 128, 128, 255], Code::SugContradiction),
        [1, 0]
    );
}

/// Note PQ3: the low-detail check reads RGB as colour or one normal. The control is the same profile as a plain normal.
#[test]
fn hair_is_never_measured_for_low_detail() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "textures/a/x_n.png", packed(64, 64).into());
    let hair = plan_jobs(request(d.path(), Target::Cs, &[TYPE]))
        .remove(0)
        .profile;
    assert!(!engine::checks::low_detail_profile_eligible(&hair));
    let mut normal = hair.clone();
    (normal.subtype, normal.category) = (Subtype::Normal, Category::Normal);
    assert!(engine::checks::low_detail_profile_eligible(&normal));
}

/// Note PQ3: the preview's normal lengths would read flow X as Z.
#[test]
fn a_hair_preview_has_no_normal_lengths() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "textures/a/x_n.png", packed(64, 64).into());
    let s = engine::session::Session::new().unwrap();
    let rep = Reporter::new(Arc::new(NullSink), "hair-normal-flow");
    let cancel = CancelToken::default();
    let plan = s
        .plan(request(d.path(), Target::Cs, &[TYPE]), &rep, &cancel)
        .unwrap();
    let job = &plan.jobs[0];
    assert_eq!(job.profile.subtype, Subtype::HairNormalFlow, "premise");
    let p = s.preview(job, 4096, &cancel).unwrap();
    assert!(!p.levels.is_empty());
    assert!(p.normal_len.is_empty(), "{:?}", p.normal_len);
}
