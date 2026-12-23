//! Track C Task 9 (DECISIONS Notes CL40, PU): `mips.variance_bake = true` on a complex material `_m` bakes the footprint
//! variance of its set's `normal` into its gloss (G); off by default, the `_n` itself unchanged.
use engine::api::*;
use engine::codes::Code;
use engine::config::{Subtype, Target};
use engine::events::*;
use engine::image::Rgba32F;
use engine::manifest::profile_sha256;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, Provenance, ResolvedJob};
use engine::session::Session;
use image::{DynamicImage, ImageBuffer, Rgb};
use std::path::Path;
use std::sync::Arc;

const CM: &str = "file:**/wall_m.png.subtype=complex_material";
const OPT_IN: &str = "file:**/wall_m.png.mips.variance_bake=true";
const OPT_OUT: &str = "file:**/wall_m.png.mips.variance_bake=false";
/// Keeps the 1024² encodes of the size-mismatch case quick; applies to every run compared.
const FAST: &str = "encoder.effort=ultrafast";
/// G of the `_m`: 0.8.
const GLOSS: u8 = 204;

fn request(dir: &Path, target: Target, sets: &[&str], allow: &[Code]) -> BatchRequest {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), target);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    req.allow = allow.iter().copied().collect();
    req.on_existing = OnExisting::Overwrite;
    req
}

#[path = "common/plan_req.rs"]
mod plan_req;
use plan_req::plan_req as plan;

/// Plan and run; the events.
fn convert(req: BatchRequest) -> Vec<EngineEvent> {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "gloss");
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    let summary = e.run(plan, &rep, &CancelToken::default()).unwrap();
    assert_eq!(summary.failed, 0, "{summary:?}");
    sink.take()
}

fn job<'a>(p: &'a Plan, name: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.input.ends_with(name))
        .unwrap_or_else(|| panic!("no job for {name}"))
}

fn put(dir: &Path, name: &str, img: DynamicImage) {
    let p = dir.join("in/textures/a").join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    img.save(p).unwrap();
}

fn out(dir: &Path, name: &str) -> Vec<u8> {
    std::fs::read(dir.join("out/textures/a").join(name)).unwrap()
}

/// A tangent-space normal: bumpy where `bumpy(x)`, flat +Z elsewhere.
fn normal(w: u32, h: u32, bumpy: impl Fn(u32) -> bool) -> DynamicImage {
    DynamicImage::ImageRgb8(ImageBuffer::from_fn(w, h, |x, y| {
        if !bumpy(x) {
            return Rgb([128, 128, 255]);
        }
        let nx = 0.6 * (x as f32 * 1.3 + y as f32 * 0.7).sin();
        let ny = 0.6 * (x as f32 * 0.9 - y as f32 * 1.1).cos();
        let nz = (1.0 - nx * nx - ny * ny).sqrt();
        let e = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u8;
        Rgb([e(nx), e(ny), e(nz)])
    }))
}

/// A complex material `_m`: metal 0.25, gloss 0.8, B a ramp.
fn material(w: u32, h: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(ImageBuffer::from_fn(w, h, |x, _| {
        Rgb([64, GLOSS, (x % 200) as u8])
    }))
}

fn diffuse(w: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(ImageBuffer::from_fn(w, w, |x, y| {
        Rgb([(x * 3) as u8, (y * 3) as u8, 90])
    }))
}

/// wall.png + wall_n.png + wall_m.png (complex material), 64².
fn wall_set(dir: &Path, bumpy: impl Fn(u32) -> bool) {
    put(dir, "wall.png", diffuse(64));
    put(dir, "wall_n.png", normal(64, 64, bumpy));
    put(dir, "wall_m.png", material(64, 64));
}

fn chain(p: &Plan, name: &str) -> Vec<Rgba32F> {
    let s = Session::new().unwrap();
    let c = s
        .preview_source(job(p, name), 16384, &CancelToken::default())
        .unwrap();
    assert_eq!(c.first_level, 0);
    c.levels
}

#[test]
fn without_the_opt_in_a_complex_set_is_byte_identical() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    wall_set(a.path(), |_| true);
    wall_set(b.path(), |_| true);
    let pa = plan(request(a.path(), Target::Vanilla, &[CM], &[]));
    assert_eq!(
        job(&pa, "wall_m.png").profile.subtype,
        Subtype::ComplexMaterial
    );
    assert_eq!(job(&pa, "wall_n.png").profile.subtype, Subtype::Normal);
    assert!(job(&pa, "wall_m.png").bake.is_none());
    convert(request(a.path(), Target::Vanilla, &[CM], &[]));
    convert(request(b.path(), Target::Vanilla, &[CM, OPT_OUT], &[]));
    for f in ["wall.dds", "wall_n.dds", "wall_m.dds"] {
        assert!(out(a.path(), f) == out(b.path(), f), "{f} differs");
    }
}

#[test]
fn opting_in_lowers_gloss_where_the_normal_is_bumpy_and_keeps_it_where_flat() {
    let d = tempfile::tempdir().unwrap();
    // Left half bumpy, right half flat; the boundary is on a power-of-two column.
    wall_set(d.path(), |x| x < 32);
    let plain = chain(
        &plan(request(d.path(), Target::Vanilla, &[CM], &[])),
        "wall_m.png",
    );
    let p = plan(request(d.path(), Target::Vanilla, &[CM, OPT_IN], &[]));
    let m = job(&p, "wall_m.png");
    let b = m.bake.as_ref().expect("the _m bakes its set's _n");
    assert!(b.normal.ends_with("wall_n.png") && b.shift == 0);
    let baked = chain(&p, "wall_m.png");
    assert_eq!(baked.len(), plain.len());
    let mean_g = |l: &Rgba32F, xs: std::ops::Range<u32>| {
        let mut s = 0.0f64;
        let mut k = 0;
        for y in 0..l.height {
            for x in xs.clone() {
                s += f64::from(l.at(x, y)[1]);
                k += 1;
            }
        }
        s / f64::from(k)
    };
    let (u, v) = (&plain[2], &baked[2]);
    let half = u.width / 2;
    assert!(
        mean_g(v, 0..half) < mean_g(u, 0..half) - 5.0 / 255.0,
        "bumpy half: baked {} vs plain {}",
        mean_g(v, 0..half),
        mean_g(u, 0..half)
    );
    // Flat half: bit for bit on every level whose texels lie in one half (the 1×1 level spans both).
    for (level, (u, v)) in plain.iter().zip(&baked).enumerate() {
        if u.width < 2 {
            continue;
        }
        for y in 0..u.height {
            for x in u.width / 2..u.width {
                assert_eq!(
                    u.at(x, y),
                    v.at(x, y),
                    "flat half changed at mip {level} ({x}, {y})"
                );
            }
        }
    }
    // Every other channel is untouched.
    for (u, v) in plain.iter().zip(&baked) {
        for (a, b) in u.px.iter().zip(&v.px) {
            assert_eq!((a[0], a[2], a[3]), (b[0], b[2], b[3]));
        }
    }
}

#[test]
fn keep_gloss_bakes_only_angular_variance() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "wall_m.png", material(8, 8));
    put(
        d.path(),
        "wall_n.png",
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(8, 8, |x, _| {
            Rgb([
                if x < 4 {
                    128
                } else if x % 2 == 0 {
                    146
                } else {
                    109
                },
                128,
                189,
            ])
        })),
    );
    let written = |base, mode| {
        let mut req = request(
            d.path(),
            Target::Vanilla,
            &[
                CM,
                mode,
                "format=rgba8",
                "color.tag=unorm",
                &format!("file:**/wall_n.png.mips.normal_base={base}"),
            ],
            &[],
        );
        req.output_root = d.path().join(format!("{base}-{}", mode == OPT_IN));
        req.on_existing = OnExisting::IfChanged;
        let p = plan(req.clone());
        let m = job(&p, "wall_m.png");
        assert_eq!(
            m.provenance.get("mips.variance_bake"),
            Some(&Provenance::User)
        );
        assert_eq!(m.bake.is_some(), mode == OPT_IN);
        let path = m.output.clone();
        let rep = Reporter::new(Arc::new(NullSink), "gloss");
        let run = |p| {
            Engine::new()
                .unwrap()
                .run(p, &rep, &CancelToken::default())
                .unwrap()
        };
        assert_eq!(run(p).converted, 2);
        assert_eq!(run(plan(req)).up_to_date, 2);
        let f = engine::dds::read_dds(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(f.format, engine::config::Format::Rgba8.pixel_format(false));
        [0, 1, 2].map(|level: usize| {
            let (w, h, r) = &f.levels[level];
            let engine::decode::Decoded::Ldr(px) =
                engine::decode::decode_level(f.format, *w, *h, &f.data[r.clone()]).unwrap()
            else {
                panic!("expected RGBA8");
            };
            px
        })
    };
    let plain = written("keep", OPT_OUT);
    let unit = written("renormalize", OPT_IN);
    let kept = written("keep", OPT_IN);
    for level in 0..=2 {
        let width = 8 >> level;
        for (i, px) in kept[level].iter().enumerate() {
            let off = &plain[level][i];
            let reference = &unit[level][i];
            assert_eq!((px[0], px[2], px[3]), (off[0], off[2], off[3]));
            if level == 0 || i % width < width / 2 {
                assert_eq!(px, off, "mip {level} texel {i}");
            } else {
                assert!(reference[1] < off[1]);
                assert_eq!(px, reference, "mip {level} texel {i}");
            }
        }
    }
}

#[test]
fn the_normal_itself_is_unchanged_by_the_opt_in() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    wall_set(a.path(), |_| true);
    wall_set(b.path(), |_| true);
    let hash = |dir: &Path, sets: &[&str]| {
        profile_sha256(
            &job(
                &plan(request(dir, Target::Vanilla, sets, &[])),
                "wall_n.png",
            )
            .profile,
        )
        .unwrap()
    };
    assert_eq!(hash(a.path(), &[CM]), hash(b.path(), &[CM, OPT_IN]));
    let baked = |ev: &[EngineEvent]| {
        ev.iter()
            .any(|e| matches!(e.kind, EventKind::SetResolved { bake: true, .. }))
    };
    // Review M2: the set reports its bake.
    assert!(!baked(&convert(request(
        a.path(),
        Target::Vanilla,
        &[CM],
        &[]
    ))));
    assert!(baked(&convert(request(
        b.path(),
        Target::Vanilla,
        &[CM, OPT_IN],
        &[]
    ))));
    assert!(out(a.path(), "wall_n.dds") == out(b.path(), "wall_n.dds"));
    // The opt-in run did bake the _m.
    assert!(out(a.path(), "wall_m.dds") != out(b.path(), "wall_m.dds"));
}

/// Note PU: an `_m` that is switched on in a set with no `_n`, or with one whose type is not decided, bakes nothing, says
/// nothing (the switch's row does), and is written once.
#[test]
fn an_m_switched_on_without_a_decided_normal_bakes_nothing() {
    for undecided in [false, true] {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "wall_m.png", material(64, 64));
        if undecided {
            put(d.path(), "wall_normal.png", normal(64, 64, |_| true));
        }
        let run = |sets: &[&str]| {
            let mut req = request(d.path(), Target::Vanilla, sets, &[]);
            req.accept = AcceptSuggestions::None;
            req.on_existing = OnExisting::IfChanged;
            let p = plan(req);
            if undecided {
                let n = job(&p, "wall_normal.png");
                assert!(
                    matches!(n.status, engine::policy::JobStatus::Unresolved { .. }),
                    "{:?}",
                    n.status
                );
            }
            let m = job(&p, "wall_m.png");
            assert!(m.profile.bakes_variance() == (sets.len() > 1) && m.bake.is_none());
            assert!(
                m.warnings
                    .iter()
                    .all(|w| !w.code.as_str().starts_with("SET-")),
                "{:?}",
                m.warnings
            );
            let rep = Reporter::new(Arc::new(NullSink), "gloss");
            let s = Engine::new()
                .unwrap()
                .run(p, &rep, &CancelToken::default())
                .unwrap();
            (s.converted, s.up_to_date)
        };
        let on = "file:**/wall_m.png.mips.variance_bake=true";
        assert_eq!([run(&[CM]), run(&[CM, on])], [(1, 0), (0, 1)]);
    }
}

#[test]
fn a_size_mismatch_fits_and_bakes() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for d in [a.path(), b.path()] {
        put(d, "wall_n.png", normal(1024, 1024, |_| true));
        put(d, "wall_m.png", material(1024, 512));
    }
    let allow: [Code; 0] = [];
    let p = plan(request(
        b.path(),
        Target::Vanilla,
        &[CM, OPT_IN, FAST],
        &allow,
    ));
    let m = job(&p, "wall_m.png");
    assert_eq!(m.bake.as_ref().map(|b| b.fit), Some(Some((1024, 512))));
    assert!(
        !m.warnings.iter().any(|w| w.code == Code::SetBakeRatio),
        "{:?}",
        m.warnings
    );
    convert(request(a.path(), Target::Vanilla, &[CM, FAST], &allow));
    convert(request(
        b.path(),
        Target::Vanilla,
        &[CM, OPT_IN, FAST],
        &allow,
    ));
    assert!(out(a.path(), "wall_m.dds") != out(b.path(), "wall_m.dds"));
}

#[test]
fn a_pbr_set_still_bakes_roughness_only() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron.png", diffuse(64));
    put(d.path(), "iron_n.png", normal(64, 64, |_| true));
    put(
        d.path(),
        "iron_rmaos.png",
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |_, _| Rgb([100, 0, 255]))),
    );
    let p = plan(request(d.path(), Target::Cs, &[], &[]));
    let n = job(&p, "iron_n.png");
    assert_eq!(n.profile.subtype, Subtype::PbrNormal);
    assert!(job(&p, "iron_rmaos.png").bake.is_some());
    for j in p
        .jobs
        .iter()
        .filter(|j| !j.input.ends_with("iron_rmaos.png"))
    {
        assert!(j.bake.is_none(), "{} bakes", j.input.display());
    }
}

/// The roughness and the gloss bake of one set, from one plain normal, are switched apart (N-12, Note PU).
#[test]
fn the_roughness_and_the_gloss_bake_of_a_set_are_independent() {
    let d = tempfile::tempdir().unwrap();
    wall_set(d.path(), |_| true);
    put(
        d.path(),
        "wall_rmaos.png",
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(64, 64, |x, _| {
            Rgb([(x * 4) as u8, 0, 255])
        })),
    );
    let off = "file:**/wall_rmaos.png.mips.variance_bake=false";
    for (sets, want) in [
        (&[][..], (true, false)),
        (&[OPT_IN], (true, true)),
        (&[off], (false, false)),
        (&[off, OPT_IN], (false, true)),
    ] {
        let mut all = vec![
            CM,
            "file:**/wall_n.png.subtype=normal",
            "file:**/wall_rmaos.png.subtype=rmaos",
        ];
        all.extend(sets);
        let p = plan(request(d.path(), Target::Cs, &all, &[]));
        let bakes = |name| job(&p, name).bake.is_some();
        assert_eq!(
            (bakes("wall_rmaos.png"), bakes("wall_m.png")),
            want,
            "{sets:?}"
        );
    }
}
