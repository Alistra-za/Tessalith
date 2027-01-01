//! Cubemap sub-type and its `cubemap` profile section (cubemap support v1, DECISIONS Note DS).
mod cube_support;
use cube_support::*;
use engine::api::*;
use engine::codes::Code;
use engine::config::*;
use engine::cube::layout::{self, cells, detect, import_raw};
use engine::cube::plan::face_tag;
use engine::cube::FACES;
use engine::events::*;
use engine::image::Rgba32F;
use engine::overrides::parse_set;
use engine::policy::{allowed_encodings, AcceptSuggestions, JobStatus, Need, ResolvedJob};
use engine::presets::PresetRegistry;
use engine::shader::Shader;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

fn builtin_ids(reg: &PresetRegistry) -> Vec<String> {
    let mut ids: Vec<String> = reg.selectable().iter().map(|p| p.id.clone()).collect();
    ids.push("sdc-base".into());
    ids
}

#[test]
fn default_cubemap_section_is_not_serialised() {
    let reg = PresetRegistry::builtin().unwrap();
    for id in builtin_ids(&reg) {
        for t in [Target::Cs, Target::Vanilla] {
            for st in Subtype::ALL {
                let p = reg.profile(&id, t, st).unwrap();
                let v = serde_json::to_value(&p).unwrap();
                assert!(v.get("cubemap").is_none(), "{id}/{t:?}/{st:?}");
            }
        }
    }
}

#[test]
fn cubemap_profile_defaults() {
    let reg = PresetRegistry::builtin().unwrap();
    let p = reg
        .profile("cs-quality", Target::Cs, Subtype::Cubemap)
        .unwrap();
    assert_eq!(p.format, Format::Bc7);
    assert_eq!(
        (p.color.content, p.color.tag),
        (ColorContent::Srgb, ColorTag::Unorm)
    );
    assert_eq!(p.alpha.policy, AlphaPolicy::Remove);
    assert_eq!(p.mips.levels, MipLevels::Keyword(MipKeyword::Full));
    assert_eq!(p.category, Category::Color);
}

#[test]
fn cubemap_encodings_are_unorm_bc1_bc3_bc7_rgba8_rgb8() {
    for t in [Target::Cs, Target::Vanilla] {
        assert_eq!(
            allowed_encodings(Subtype::Cubemap, t),
            vec![
                (Format::Bc1, ColorTag::Unorm),
                (Format::Bc3, ColorTag::Unorm),
                (Format::Bc7, ColorTag::Unorm),
                (Format::Rgba8, ColorTag::Unorm),
                (Format::Rgb8, ColorTag::Unorm),
            ],
            "{t:?}"
        );
    }
}

#[test]
fn detect_exact_ratios_only() {
    assert_eq!(detect(1024, 768), Some(CubeLayout::Hcross));
    assert_eq!(detect(768, 1024), Some(CubeLayout::Vcross));
    assert_eq!(detect(1536, 256), Some(CubeLayout::Hstrip));
    assert_eq!(detect(256, 1536), Some(CubeLayout::Vstrip));
    for (w, h) in [
        (512, 512),
        (2048, 1024),
        (1024, 2048),
        (4096, 2049),
        (1025, 768),
        (6145, 1024),
    ] {
        assert_eq!(detect(w, h), None, "{w}x{h}");
    }
}

#[test]
fn every_raw_layout_round_trips_the_arrow_cube() {
    let faces = arrow_faces(64);
    let cases = [
        (CubeLayout::Hcross, hcross(&faces)),
        (CubeLayout::Vcross, vcross(&faces, true)),
        (CubeLayout::Hstrip, hstrip(&faces)),
        (CubeLayout::Vstrip, vstrip(&faces)),
    ];
    for (layout, img) in cases {
        let got = import_raw(&img, layout, &CubemapSpec::default()).unwrap();
        assert!(got == faces, "{layout:?}");
        assert_eq!(cells(layout, img.width, img.height).unwrap().0, 64);
    }
}

#[test]
fn vcross_negz_rotate_toggle() {
    let faces = arrow_faces(32);
    let spec = CubemapSpec::default();
    assert!(import_raw(&vcross(&faces, true), CubeLayout::Vcross, &spec).unwrap() == faces);
    let spec = CubemapSpec {
        vcross_negz_rotate: false,
        ..CubemapSpec::default()
    };
    assert!(import_raw(&vcross(&faces, false), CubeLayout::Vcross, &spec).unwrap() == faces);
    // Left on, the unrotated -Z comes out turned.
    let got = import_raw(
        &vcross(&faces, false),
        CubeLayout::Vcross,
        &CubemapSpec::default(),
    )
    .unwrap();
    assert!(got[5] == turn180(&faces[5]));
}

#[test]
fn face_rotate_and_flip_correct_a_turned_face() {
    let faces = arrow_faces(32);
    let n = 32;
    // A clockwise quarter turn sends the top (white) row to the right column.
    let mut turned = faces.clone();
    let mut t = Rgba32F::new(n, n, [0.0; 4]);
    for y in 0..n {
        for x in 0..n {
            *t.at_mut(x, y) = faces[2].at(y, n - 1 - x);
        }
    }
    assert_eq!(t.at(n - 1, 5), [1.0; 4]);
    turned[2] = t;
    let mut spec = CubemapSpec::default();
    spec.face_rotate[2] = 270;
    assert!(import_raw(&hstrip(&turned), CubeLayout::Hstrip, &spec).unwrap() == faces);

    let mut flipped = faces.clone();
    for y in 0..n {
        for x in 0..n {
            *flipped[3].at_mut(x, y) = faces[3].at(n - 1 - x, y);
        }
    }
    assert!(flipped[3] != faces[3]);
    let mut spec = CubemapSpec::default();
    spec.face_flip[3] = FaceFlip::H;
    assert!(import_raw(&hstrip(&flipped), CubeLayout::Hstrip, &spec).unwrap() == faces);
    // And a vertical flip is its own inverse on a v-flipped face.
    let mut vflipped = faces.clone();
    for y in 0..n {
        for x in 0..n {
            *vflipped[0].at_mut(x, y) = faces[0].at(x, n - 1 - y);
        }
    }
    let mut spec = CubemapSpec::default();
    spec.face_flip[0] = FaceFlip::V;
    assert!(import_raw(&hstrip(&vflipped), CubeLayout::Hstrip, &spec).unwrap() == faces);
}

#[test]
fn photo_shaped_like_a_cross_is_refused_when_auto() {
    let (w, h) = (64, 48);
    let mut seed = 12345u32;
    let mut img = Rgba32F::new(w, h, [0.0; 4]);
    for p in &mut img.px {
        for c in &mut p[..3] {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *c = (seed >> 24) as f32 / 255.0;
        }
        p[3] = 1.0;
    }
    let spec = CubemapSpec::default();
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("in/textures/cubemaps/sky_e.png");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    png8(&img).save(&path).unwrap();
    let (summary, events) = run(plan(d.path(), &["subtype=cubemap"]));
    assert_eq!(summary.converted, 0);
    assert!(events.iter().any(|e| {
        matches!(&e.kind, EventKind::FileFailed { error, .. }
            if error.contains("not a cross") && error.contains("cubemap.layout"))
    }));
    assert!(import_raw(&img, CubeLayout::Hcross, &spec).is_ok());
    // Faces is not a single-image layout.
    assert!(import_raw(&img, CubeLayout::Faces, &spec).is_err());
}

#[test]
fn face_size_rule() {
    let reg = PresetRegistry::builtin().unwrap();
    let mut p = reg
        .profile("cs-quality", Target::Cs, Subtype::Cubemap)
        .unwrap();
    assert_eq!(layout::face_size(&p, CubeLayout::Hcross, (600, 450)), 128);
    assert_eq!(layout::face_size(&p, CubeLayout::Hstrip, (768, 128)), 128);
    // Note FM29: the cell goes through `pot_dims`, so a 250 cell (within 5 % of 256) rounds up.
    assert_eq!(layout::face_size(&p, CubeLayout::Hstrip, (1500, 250)), 256);
    assert_eq!(layout::face_size(&p, CubeLayout::Hstrip, (960, 160)), 128);
    // DS21 (final review M4): the auto size stops at 4096, the top of the documented range.
    assert_eq!(
        layout::face_size(&p, CubeLayout::Hstrip, (6 * 16384, 16384)),
        4096
    );
    assert_eq!(
        layout::face_size(&p, CubeLayout::Vcross, (3 * 16384, 4 * 16384)),
        4096
    );
    assert_eq!(layout::face_size(&p, CubeLayout::Faces, (4096, 4096)), 4096);
    p.cubemap.face_size = Some(64);
    assert_eq!(layout::face_size(&p, CubeLayout::Hcross, (600, 450)), 64);
}

// ---- Task 13: the 3D preview's panorama mapping, yaw and mirror (DECISIONS DS14) ----

use engine::cube::latlong::{dir_to_uv, uv_to_dir};
use engine::cube::world::to_cube;
use engine::cube::{cube_dir, dir_to_face, filter, Cube};

fn near3(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
}

#[test]
fn pano_mapping_matches_the_in_game_check() {
    // results.md "Second check": u 0 west, 0.25 north, 0.5 east, 0.75 south (clockwise seen from above), row 0 up.
    let cases = [
        ((0.0, 0.5), [-1.0, 0.0, 0.0]),
        ((0.25, 0.5), [0.0, 1.0, 0.0]),
        ((0.5, 0.5), [1.0, 0.0, 0.0]),
        ((0.75, 0.5), [0.0, -1.0, 0.0]),
        ((0.3, 0.0), [0.0, 0.0, 1.0]),
    ];
    for ((u, v), want) in cases {
        let d = uv_to_dir(u, v, 0.0);
        assert!(near3(d, want), "({u},{v}) -> {d:?}");
    }
    for (u, v) in [(0.1, 0.3), (0.6, 0.7), (0.9, 0.45)] {
        let (u2, v2) = dir_to_uv(uv_to_dir(u, v, 0.0), 0.0);
        assert!((u - u2).abs() < 1e-4 && (v - v2).abs() < 1e-4, "({u},{v})");
    }
}

/// The centre texel of the face world direction `w` lands on.
fn centre(c: &Cube, w: [f32; 3]) -> [f32; 4] {
    let n = c.size;
    c.faces[dir_to_face(to_cube(w)).0].at(n / 2, n / 2)
}

const EAST: [f32; 3] = [1.0, 0.0, 0.0];
const WEST: [f32; 3] = [-1.0, 0.0, 0.0];
const NORTH: [f32; 3] = [0.0, 1.0, 0.0];
const SOUTH: [f32; 3] = [0.0, -1.0, 0.0];

const UPW: [f32; 3] = [0.0, 0.0, 1.0];
const DOWN: [f32; 3] = [0.0, 0.0, -1.0];

/// A black cube with patches around world east (red), north (green) and up (blue).
fn markers(n: u32) -> Cube {
    let faces = std::array::from_fn(|f| {
        let mut img = Rgba32F::new(n, n, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..n {
            for x in 0..n {
                let d = engine::cube::world::to_world(cube_dir(f, x, y, n));
                let p = img.at_mut(x, y);
                for k in 0..3 {
                    if d[k] > 0.9 {
                        p[k] = 1.0;
                    }
                }
            }
        }
        img
    });
    Cube { size: n, faces }
}

/// Each world direction's face centre is the colour of the marker expected there (black for none).
fn assert_markers(c: &Cube, red: [f32; 3], green: [f32; 3]) {
    for w in [EAST, WEST, NORTH, SOUTH, UPW, DOWN] {
        let want = [w == red, w == green, w == UPW].map(|on| if on { 1.0 } else { 0.0 });
        let got = centre(c, w);
        assert!(
            (0..3).all(|k| (got[k] - want[k]).abs() < 0.1),
            "{w:?}: {got:?}, want {want:?}"
        );
    }
}

#[test]
fn yaw_quarter_turn_moves_east_to_south() {
    assert_markers(&markers(32), EAST, NORTH);
    // Clockwise seen from above: east to south, north to east, up stays up.
    assert_markers(&filter::yaw(&markers(32), 90.0), SOUTH, EAST);
    assert_eq!(filter::yaw(&markers(8), 0.0), markers(8));
}

#[test]
fn mirror_swaps_east_and_west() {
    // North and up stay put.
    assert_markers(&filter::mirror(&markers(32)), WEST, NORTH);
}

/// Texel (f, x, y) is `[v, v / 2, v / 4, 1]` with `v = 1 + f n^2 + y n + x`: every texel unique.
fn distinct(n: u32) -> Cube {
    let faces = std::array::from_fn(|f| {
        let mut img = Rgba32F::new(n, n, [0.0; 4]);
        for y in 0..n {
            for x in 0..n {
                let v = (1 + f as u32 * n * n + y * n + x) as f32;
                *img.at_mut(x, y) = [v, 0.5 * v, 0.25 * v, 1.0];
            }
        }
        img
    });
    Cube { size: n, faces }
}

/// The source texel of every destination texel by direction maths: the destination texel centre's world direction,
/// moved by `rot` (exact sign changes and swaps), lands at the centre of one source texel, half a texel from any edge.
fn oracle(c: &Cube, rot: fn([f32; 3]) -> [f32; 3]) -> Cube {
    let n = c.size;
    let faces = std::array::from_fn(|f| {
        let mut img = Rgba32F::new(n, n, [0.0; 4]);
        for y in 0..n {
            for x in 0..n {
                let w = rot(engine::cube::world::to_world(cube_dir(f, x, y, n)));
                let (g, s, t) = dir_to_face(to_cube(w));
                let at = |v: f32| ((v * n as f32).floor() as u32).min(n - 1);
                *img.at_mut(x, y) = c.faces[g].at(at(s), at(t));
            }
        }
        img
    });
    Cube { size: n, faces }
}

fn assert_bits(got: &Cube, want: &Cube, what: &str) {
    for (f, (fg, fw)) in got.faces.iter().zip(&want.faces).enumerate() {
        for (i, (pg, pw)) in fg.px.iter().zip(&fw.px).enumerate() {
            assert!(
                (0..4).all(|k| pg[k].to_bits() == pw[k].to_bits()),
                "{what}: face {f} texel ({}, {}): {pg:?}, want {pw:?}",
                i as u32 % got.size,
                i as u32 / got.size
            );
        }
    }
}

#[test]
fn mirror_keeps_a_lone_white_texel_a_single_texel() {
    let mut c = Cube {
        size: 8,
        faces: std::array::from_fn(|_| Rgba32F::new(8, 8, [0.0, 0.0, 0.0, 1.0])),
    };
    *c.faces[2].at_mut(3, 5) = [1.0; 4];
    let m = filter::mirror(&c);
    let reds: Vec<f32> = m
        .faces
        .iter()
        .flat_map(|f| f.px.iter().map(|p| p[0]))
        .collect();
    let max = reds.iter().copied().fold(0.0, f32::max);
    assert_eq!(
        reds.iter().filter(|&&r| r > 0.999).count(),
        1,
        "maximum red {max}"
    );
    assert!(
        reds.iter().filter(|&&r| r <= 0.999).all(|&r| r < 1e-5),
        "maximum red {max}: the rest must be black"
    );
}

/// The world direction an output texel reads for d: mirror, then yaw 90, 180 and 270 (out(d) = in(R d)).
const MIRROR: fn([f32; 3]) -> [f32; 3] = |[x, y, z]| [-x, y, z];
const R90: fn([f32; 3]) -> [f32; 3] = |[x, y, z]| [-y, x, z];
const R180: fn([f32; 3]) -> [f32; 3] = |[x, y, z]| [-x, -y, z];
const R270: fn([f32; 3]) -> [f32; 3] = |[x, y, z]| [y, -x, z];

#[test]
fn mirror_and_quarter_yaws_copy_every_texel_bit_for_bit() {
    // Even, odd and the 1 and 2 texel faces: every edge and corner texel is checked.
    for n in [1, 2, 5, 8, 16] {
        let c = distinct(n);
        assert_bits(
            &filter::mirror(&c),
            &oracle(&c, MIRROR),
            &format!("mirror {n}"),
        );
        for (degrees, rot) in [
            (90.0, R90),
            (450.0, R90),
            (-270.0, R90),
            (180.0, R180),
            (-180.0, R180),
            (270.0, R270),
            (-90.0, R270),
        ] {
            assert_bits(
                &filter::yaw(&c, degrees),
                &oracle(&c, rot),
                &format!("yaw {degrees} at {n}"),
            );
        }
    }
}

#[test]
fn the_exact_operations_invert_bit_for_bit() {
    for n in [5, 8] {
        let c = distinct(n);
        assert_eq!(filter::mirror(&filter::mirror(&c)), c);
        assert_eq!(filter::yaw(&filter::yaw(&c, 90.0), 270.0), c);
        assert_eq!(filter::yaw(&filter::yaw(&c, 180.0), 180.0), c);
        let quarter = |c: &Cube| filter::yaw(c, 90.0);
        assert_eq!(quarter(&quarter(&quarter(&quarter(&c)))), c);
        assert_eq!(filter::yaw(&c, 360.0), c);
        assert_ne!(filter::yaw(&c, 180.0), c);
        assert_ne!(filter::mirror(&c), c);
    }
}

#[test]
fn an_angle_just_off_a_quarter_turn_takes_the_sampler() {
    let c = distinct(8);
    let (s, co) = (90.001f64.to_radians() as f32).sin_cos();
    let want = engine::cube::sample::resample(&c, 8, |d| {
        let w = engine::cube::world::to_world(d);
        to_cube([w[0] * co - w[1] * s, w[0] * s + w[1] * co, w[2]])
    });
    let got = filter::yaw(&c, 90.001);
    assert_eq!(got, want);
    assert_ne!(got, filter::yaw(&c, 90.0));
}

#[test]
fn a_yaw_that_is_not_a_quarter_turn_keeps_the_supersampled_resample() {
    let c = distinct(8);
    let (s, co) = 45f32.to_radians().sin_cos();
    let want = engine::cube::sample::resample(&c, 8, |d| {
        let w = engine::cube::world::to_world(d);
        to_cube([w[0] * co - w[1] * s, w[0] * s + w[1] * co, w[2]])
    });
    assert_eq!(filter::yaw(&c, 45.0), want);
}

#[test]
fn a_strip_with_a_power_of_two_cell_is_not_resized() {
    let d = tempfile::tempdir().unwrap();
    png(
        d.path(),
        "textures/cubemaps/s.png",
        768,
        128,
        [90, 120, 200],
    );
    let (p, ev) = plan_of(req(d.path(), &[], true));
    let j = job(&p, "s.dds");
    assert_eq!(j.cube.as_ref().unwrap().layout, CubeLayout::Hstrip);
    assert!(
        !j.warnings.iter().any(|w| w.code == Code::DimResized),
        "{:?} {ev:#?}",
        j.warnings
    );
    // A non-power-of-two cell: the 250 cell is named, not min(w, h).
    let d = tempfile::tempdir().unwrap();
    png(
        d.path(),
        "textures/cubemaps/s.png",
        1500,
        250,
        [90, 120, 200],
    );
    let p = plan(d.path(), &[]);
    let w = job(&p, "s.dds")
        .warnings
        .iter()
        .find(|w| w.code == Code::DimResized)
        .expect("DIM-RESIZED");
    // Note FM29: the cell takes `pot_dims`, so 250 rounds up.
    assert_eq!(w.message, "face 250 → 256");
}

#[test]
fn near_two_to_one_is_not_a_cube_source() {
    assert_eq!(detect(4096, 2049), None);
    assert_eq!(detect(4096, 2048), None);
}

#[test]
fn face_tags_parse_both_spellings() {
    assert_eq!(face_tag("chrome_e_posx"), Some(("chrome_e", 0)));
    assert_eq!(face_tag("chrome_e_NZ"), Some(("chrome_e", 5)));
    assert_eq!(face_tag("chrome_e"), None);
    assert_eq!(face_tag("_px"), None);
    assert_eq!(face_tag("_posx"), None);
    assert_eq!(face_tag("Étoile_PoSy"), Some(("Étoile", 2)));
    assert_eq!(face_tag("aézz"), None);
}

// ---- Task 7: batch planning of cube jobs (DECISIONS DS8) ----

fn png(dir: &Path, rel: &str, w: u32, h: u32, rgb: [u8; 3]) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([
            rgb[0],
            rgb[1].wrapping_add((x * 2) as u8),
            rgb[2] ^ (y as u8),
        ])
    })
    .save(p)
    .unwrap();
}

/// The six faces `<prefix>_posx.png` .. `<prefix>_negz.png`, `n` x `n`.
fn faces(dir: &Path, prefix: &str, n: u32) {
    for (k, f) in FACES.iter().enumerate() {
        png(
            dir,
            &format!("{prefix}_{f}.png"),
            n,
            n,
            [40 * k as u8, 90, 200],
        );
    }
}

fn req(dir: &Path, sets: &[&str], accept: bool) -> BatchRequest {
    let mut r = BatchRequest::new(vec![dir.join("in")], dir.join("out"), Target::Cs);
    r.recursive = true;
    r.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    if accept {
        r.accept = AcceptSuggestions::High;
    }
    r
}

#[path = "common/plan_events.rs"]
mod plan_events;
use plan_events::plan_events as plan_of;

fn plan(dir: &Path, sets: &[&str]) -> Plan {
    plan_of(req(dir, sets, true)).0
}

fn run(p: Plan) -> (BatchSummary, Vec<EngineEvent>) {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "cube");
    let s = Engine::new()
        .unwrap()
        .run(p, &rep, &CancelToken::default())
        .unwrap();
    (s, sink.take())
}

fn name(p: &Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}

fn job<'a>(p: &'a Plan, out: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| name(&j.output) == out)
        .unwrap_or_else(|| panic!("no job writing {out}: {:#?}", p.jobs))
}

#[test]
fn six_faces_become_one_job() {
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    let p = plan(d.path(), &[]);
    assert_eq!(p.jobs.len(), 1, "{:#?}", p.jobs);
    let j = job(&p, "chrome_e.dds");
    assert_eq!(j.status, JobStatus::Ready, "{:#?}", j.warnings);
    assert_eq!(j.game_path, "textures/a/chrome_e.png");
    let cj = j.cube.as_ref().unwrap();
    assert_eq!(cj.layout, CubeLayout::Faces);
    let got: Vec<(String, Option<usize>)> =
        cj.sources.iter().map(|s| (name(&s.path), s.face)).collect();
    let want: Vec<(String, Option<usize>)> = FACES
        .iter()
        .enumerate()
        .map(|(k, f)| (format!("chrome_e_{f}.png"), Some(k)))
        .collect();
    assert_eq!(got, want);
    assert_eq!(j.input, cj.sources[0].path);
    assert!(cj.sources.iter().all(|s| s.stamp.is_some()));
}

/// Backlog T18: every face file and the cube's output stem are planned `[files]` keys, so none is unmatched.
#[test]
fn six_face_files_keys_and_the_stem_key_are_not_unmatched() {
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    let mut toml = String::from("[files.\"textures/a/chrome_e\"]\nalpha.threshold = 90\n");
    for f in FACES {
        let _ = write!(
            toml,
            "[files.\"textures/a/chrome_e_{f}.png\"]\nalpha.threshold = 90\n"
        );
    }
    std::fs::write(d.path().join("in/sdc.toml"), toml).unwrap();
    let (p, ev) = plan_of(req(d.path(), &[], true));
    let unmatched: Vec<_> = ev
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code == Code::CfgFileUnmatched => Some(w.message.clone()),
            _ => None,
        })
        .collect();
    assert!(unmatched.is_empty(), "{unmatched:?}");
    assert!(p.jobs.iter().any(|j| j.cube.is_some()));
}

/// Ruling FR-c: `cubemap.face_size` sizes a cube, so `resize_relative_to` reads no slot and says nothing (no
/// RESIZE-NO-REFERENCE claiming a resize that never happens).
#[test]
fn a_cube_ignores_resize_relative_to() {
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    let p = plan(
        d.path(),
        &[
            "subtype:cubemap.resize=half",
            "subtype:cubemap.resize_relative_to=slot1",
        ],
    );
    let j = job(&p, "chrome_e.dds");
    assert_eq!(j.profile.resize_reference, None);
    assert!(
        !j.warnings
            .iter()
            .any(|w| w.code == engine::codes::Code::ResizeNoReference),
        "{:#?}",
        j.warnings
    );
}

#[test]
fn cubemaps_folder_faces_group_without_e() {
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/cubemaps/sky", 32);
    let p = plan(d.path(), &[]);
    assert_eq!(p.jobs.len(), 1, "{:#?}", p.jobs);
    assert!(job(&p, "sky.dds").cube.is_some());
}

/// The CUBE-FACES message of the one job planned from `d`.
fn fault(d: &Path, sets: &[&str]) -> String {
    let p = plan(d, sets);
    assert_eq!(p.jobs.len(), 1, "{:#?}", p.jobs);
    let j = &p.jobs[0];
    assert_eq!(
        j.status,
        JobStatus::Error {
            codes: vec![Code::CubeFaces]
        }
    );
    j.warnings
        .iter()
        .find(|w| w.code == Code::CubeFaces)
        .unwrap()
        .message
        .clone()
}

/// Review Focus 3.
#[test]
fn broken_face_sets_are_cube_faces_errors() {
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    std::fs::remove_file(d.path().join("in/textures/a/chrome_e_negy.png")).unwrap();
    assert!(fault(d.path(), &[]).contains("missing negy"));

    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    png(d.path(), "textures/a/chrome_e_px.png", 32, 32, [1, 2, 3]);
    assert!(fault(d.path(), &[]).contains("two files for posx"));

    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    png(d.path(), "textures/a/chrome_e_posy.png", 64, 64, [1, 2, 3]);
    assert!(fault(d.path(), &[]).contains("faces differ in size"));

    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    png(d.path(), "textures/a/chrome_e_posz.png", 64, 32, [1, 2, 3]);
    assert!(fault(d.path(), &[]).contains("not square"));

    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    let m = fault(d.path(), &["file:**/chrome_e_negz.png.cubemap.blur=0.5"]);
    assert!(m.contains("faces resolve to different settings"), "{m}");
}

/// Fix round 1: every discovered face file ends with a terminal event, for a good and a broken set.
#[test]
fn every_face_file_gets_a_terminal_event() {
    for broken in [false, true] {
        let d = tempfile::tempdir().unwrap();
        faces(d.path(), "textures/a/chrome_e", 32);
        if broken {
            std::fs::remove_file(d.path().join("in/textures/a/chrome_e_negy.png")).unwrap();
        }
        let (p, plan_ev) = plan_of(req(d.path(), &[], true));
        let (_, run_ev) = run(p);
        let all: Vec<&EngineEvent> = plan_ev.iter().chain(&run_ev).collect();
        // A GUI row is keyed by (path, output key): it ends on a terminal event for that key, or when its path is
        // consumed into another output (a PackedSource skip).
        let row = |e: &EngineEvent| (e.path.clone(), e.job.clone());
        let found: Vec<_> = all
            .iter()
            .filter(|e| matches!(e.kind, EventKind::FileDiscovered { .. }))
            .map(|e| row(e))
            .collect();
        let ended: std::collections::BTreeSet<_> = all
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    EventKind::FileSkipped { .. }
                        | EventKind::FileDone { .. }
                        | EventKind::FileFailed { .. }
                )
            })
            .map(|e| row(e))
            .collect();
        let consumed: std::collections::BTreeSet<_> = all
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    EventKind::FileSkipped {
                        kind: SkipKind::PackedSource,
                        ..
                    }
                )
            })
            .map(|e| e.path.clone())
            .collect();
        assert_eq!(found.len(), if broken { 5 } else { 6 });
        let open: Vec<_> = found
            .iter()
            .filter(|r| !ended.contains(*r) && !consumed.contains(&r.0))
            .collect();
        assert!(
            open.is_empty(),
            "broken={broken}: no terminal event for {open:?}"
        );
    }
}

/// Fix round 1: a merged Blocked status carries the warning of the face that blocks it.
#[test]
fn a_blocking_face_warning_reaches_the_cube_job() {
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    let p = d.path().join("in/textures/a/chrome_e_negz.png");
    image::RgbaImage::from_fn(32, 32, |x, _| image::Rgba([9, 9, 9, (x * 8) as u8]))
        .save(&p)
        .unwrap();
    let pl = plan(d.path(), &[]);
    let j = job(&pl, "chrome_e.dds");
    assert!(
        matches!(&j.status, JobStatus::Blocked { codes } if codes.contains(&Code::LossAlphaData)),
        "{:?}",
        j.status
    );
    assert!(j.warnings.iter().any(|w| w.code == Code::LossAlphaData));
}

/// Note PB1: every face's swizzled alpha is judged. Only +Y's red varies; the others are white.
#[test]
fn a_face_whose_red_makes_a_varying_alpha_blocks_the_cube() {
    let d = tempfile::tempdir().unwrap();
    for f in FACES {
        png(
            d.path(),
            &format!("textures/a/chrome_e_{f}.png"),
            32,
            32,
            [255, 90, 200],
        );
    }
    let sets = [
        "format=rgb8",
        "alpha.policy=data",
        "channels.swizzle=rgbr",
        "file:**/chrome_e_*.png.subtype=cubemap",
    ];
    assert_eq!(
        job(&plan(d.path(), &sets), "chrome_e.dds").status,
        JobStatus::Ready
    );
    image::RgbImage::from_fn(32, 32, |x, _| image::Rgb([(x * 8) as u8, 90, 200]))
        .save(
            d.path()
                .join(format!("in/textures/a/chrome_e_{}.png", FACES[2])),
        )
        .unwrap();
    let p = plan(d.path(), &sets);
    let j = job(&p, "chrome_e.dds");
    assert!(
        matches!(&j.status, JobStatus::Blocked { codes } if codes.contains(&Code::FmtRgb8Alpha)),
        "{:?}",
        j.status
    );
}

/// Note PB1: the unused cells of a cross are never written, so they do not make its swizzled alpha varying. A strip has
/// no such cell: one face's varying red blocks it. Catches the whole image's red judged for a cross.
#[test]
fn the_unused_cells_of_a_cross_do_not_block_it() {
    let white_red = || std::array::from_fn(|_| Rgba32F::new(32, 32, [1.0, 0.25, 0.75, 1.0]));
    let black_padding = |mut img: Rgba32F| {
        for px in img.px.iter_mut().filter(|p| p[0] != 1.0) {
            *px = [0.0, 0.0, 0.0, 1.0];
        }
        img
    };
    let mut one_varies: [Rgba32F; 6] = white_red();
    for (i, px) in one_varies[2].px.iter_mut().enumerate() {
        px[0] = (i % 32) as f32 / 31.0;
    }
    for (what, img, blocked) in [
        ("hcross", black_padding(hcross(&white_red())), false),
        ("vcross", black_padding(vcross(&white_red(), true)), false),
        ("hstrip", hstrip(&white_red()), false),
        ("hstrip, +Y varies", hstrip(&one_varies), true),
        ("vstrip, +Y varies", vstrip(&one_varies), true),
    ] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("in/textures/a/sky.png");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        png8(&img).save(&p).unwrap();
        for (format, code) in [("rgb8", Code::FmtRgb8Alpha), ("bc1", Code::FmtBc1Alpha)] {
            let pl = plan(
                d.path(),
                &[
                    "subtype=cubemap",
                    &format!("format={format}"),
                    "alpha.policy=data",
                    "channels.swizzle=rgbr",
                ],
            );
            let j = job(&pl, "sky.dds");
            assert_eq!(
                matches!(&j.status, JobStatus::Blocked { codes } if codes.contains(&code)),
                blocked,
                "{what} {format}: {:?} {:?}",
                j.status,
                j.warnings
            );
            assert_eq!(j.status == JobStatus::Ready, !blocked, "{what} {format}");
        }
    }
}

#[test]
fn face_status_is_merged() {
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    let sets: Vec<String> = FACES[..5]
        .iter()
        .map(|f| format!("file:**/chrome_e_{f}.png.subtype=cubemap"))
        .collect();
    let sets: Vec<&str> = sets.iter().map(String::as_str).collect();
    let (p, _) = plan_of(req(d.path(), &sets, false));
    assert_eq!(p.jobs.len(), 1, "{:#?}", p.jobs);
    assert!(
        matches!(job(&p, "chrome_e.dds").status, JobStatus::Unresolved { .. }),
        "{:?}",
        p.jobs[0].status
    );
}

#[test]
fn six_face_cube_fills_envmap_e_role() {
    let d = tempfile::tempdir().unwrap();
    for n in ["chrome", "chrome_n", "chrome_m"] {
        png(
            d.path(),
            &format!("textures/a/{n}.png"),
            32,
            32,
            [128, 128, 255],
        );
    }
    faces(d.path(), "textures/a/chrome_e", 32);
    let (p, ev) = plan_of(req(d.path(), &["set:chrome.shader=envmap"], true));
    assert!(job(&p, "chrome_e.dds").cube.is_some());
    let warnings = ev
        .iter()
        .find_map(|e| match &e.kind {
            EventKind::SetResolved {
                warnings, shader, ..
            } if e
                .set
                .as_deref()
                .is_some_and(|s| s.ends_with("textures/a/chrome")) =>
            {
                Some((shader.clone().map(|s| s.shader), warnings.clone()))
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(warnings.0, Some(Shader::Envmap.into()));
    let codes: Vec<Code> = warnings.1.iter().map(|w| w.code).collect();
    assert!(
        !codes.contains(&Code::ShaderExtraMap) && !codes.contains(&Code::ShaderMissingMap),
        "{:#?}",
        warnings.1
    );
}

#[test]
fn cube_output_collision_is_in_duplicate() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "textures/a/chrome_e.png", 128, 96, [9, 9, 9]);
    faces(d.path(), "textures/a/chrome_e", 32);
    let p = plan(d.path(), &[]);
    assert!(p.jobs.is_empty(), "{:#?}", p.jobs);
    let dup: Vec<String> = p
        .skipped
        .iter()
        .filter(|s| s.code == Some(Code::InDuplicate))
        .map(|s| name(&s.path))
        .collect();
    assert!(dup.contains(&"chrome_e.png".to_string()), "{dup:?}");
    assert!(dup.contains(&"chrome_e_posx.png".to_string()), "{dup:?}");
    assert_eq!(dup.len(), 7, "{dup:?}");
    let mut expected = vec!["chrome_e.png".to_string()];
    expected.extend(FACES.iter().map(|tag| format!("chrome_e_{tag}.png")));
    expected.sort();
    assert_eq!(dup, expected);
    for s in &p.skipped {
        assert_eq!(s.output.file_stem(), s.path.file_stem());
    }
}

#[test]
fn single_file_layout_from_aspect_or_key() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "textures/cubemaps/x.png", 1024, 768, [9, 9, 9]);
    png(d.path(), "textures/cubemaps/y.png", 512, 512, [9, 9, 9]);
    png(d.path(), "textures/cubemaps/z.png", 512, 512, [9, 9, 9]);
    let p = plan(d.path(), &["file:**/z.png.cubemap.layout=hstrip"]);
    let x = job(&p, "x.dds").cube.as_ref().unwrap();
    assert_eq!(x.layout, CubeLayout::Hcross);
    assert_eq!(x.sources.len(), 1);
    match &job(&p, "y.dds").status {
        JobStatus::Unresolved { reasons, needs } => {
            // Note GU2: a square image is told what a cube source is.
            assert!(
                reasons[0].contains("six faces, a cross or a strip"),
                "{reasons:?}"
            );
            assert_eq!(needs, &vec![Need::CubeLayout]);
        }
        s => panic!("{s:?}"),
    }
    let z = job(&p, "z.dds");
    assert_eq!(
        z.status,
        JobStatus::Error {
            codes: vec![Code::CubeFaces]
        }
    );
    assert!(z
        .warnings
        .iter()
        .any(|w| w.message.contains("layout does not fit 512x512")));
}

/// Note GU2: the reason a cube-typed image that is no cube source gives, and the one answer left (change its sub-type).
fn refused_reason(w: u32, h: u32) -> String {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "textures/cubemaps/x.png", w, h, [9, 9, 9]);
    let p = plan(d.path(), &[]);
    match &job(&p, "x.dds").status {
        JobStatus::Unresolved { reasons, needs } => {
            assert_eq!(needs, &vec![Need::CubeLayout]);
            reasons.join("; ")
        }
        s => panic!("{w}x{h}: {s:?}"),
    }
}

#[test]
fn a_square_image_names_the_accepted_sources() {
    let r = refused_reason(1024, 1024);
    assert!(
        r.contains("1024x1024 is not six faces, a cross or a strip"),
        "{r}"
    );
    assert!(
        r.contains("Change this file's type.")
            && !r.contains("sub-type")
            && !r.contains("equirect"),
        "{r}"
    );
}

#[test]
fn a_2_to_1_image_names_the_accepted_sources() {
    let r = refused_reason(2048, 1024);
    assert!(
        r.contains("2048x1024 is not six faces, a cross or a strip"),
        "{r}"
    );
    assert!(r.contains("3.0 no longer reads panoramas"), "{r}");
    assert!(!refused_reason(64, 64).contains("panoramas"));
}

/// A pin of existing behaviour: an explicit layout the image does not fit stays a CUBE-FACES error. `fits` wants the
/// exact cell proportions, so a cross or strip with a border can never pass and the message does not offer it.
#[test]
fn a_misfit_layout_still_reports_cube_faces() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "textures/cubemaps/s.png", 1536, 256, [9, 9, 9]);
    let p = plan(d.path(), &["file:**/s.png.cubemap.layout=hcross"]);
    let j = job(&p, "s.dds");
    assert_eq!(
        j.status,
        JobStatus::Error {
            codes: vec![Code::CubeFaces]
        }
    );
    assert!(j
        .warnings
        .iter()
        .any(|w| w.message.contains("hcross layout does not fit 1536x256")));
}

#[test]
fn cube_sources_drive_if_changed() {
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    let go = || {
        let mut r = req(d.path(), &[], true);
        r.on_existing = OnExisting::IfChanged;
        run(plan_of(r).0).0
    };
    assert_eq!(go().converted, 1);
    let s = go();
    assert_eq!((s.converted, s.up_to_date), (0, 1));
    png(d.path(), "textures/a/chrome_e_negz.png", 32, 32, [7, 7, 7]);
    let s = go();
    assert_eq!((s.converted, s.up_to_date), (1, 0));
}

#[test]
fn cube_stamps_are_checked() {
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    let p = plan(d.path(), &[]);
    png(d.path(), "textures/a/chrome_e_negz.png", 64, 64, [7, 7, 7]);
    let (s, ev) = run(p);
    assert_eq!((s.converted, s.failed), (0, 1));
    let err = ev
        .iter()
        .find_map(|e| match &e.kind {
            EventKind::FileFailed { error, .. } => Some(error.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        err.contains("chrome_e_negz.png") && err.contains("source changed since planning"),
        "{err}"
    );
}

// ---- Task 8: encode a cube job end to end (DECISIONS DS10) ----

/// Review Focus 5: an `.hdr` cross with a highlight above 1.0 and no `cubemap.highlight_clamp` converts, and its
/// events carry LOSS-CLAMP-HDR.
#[test]
fn hdr_cross_without_clamp_warns_end_to_end() {
    let d = tempfile::tempdir().unwrap();
    let mut cross = hcross(&arrow_faces(16));
    // +X sits in cell (2, 1).
    *cross.at_mut(2 * 16 + 8, 16 + 8) = [40.0, 40.0, 40.0, 1.0];
    let img = image::Rgb32FImage::from_fn(cross.width, cross.height, |x, y| {
        let p = cross.at(x, y);
        image::Rgb([p[0], p[1], p[2]])
    });
    let p = d.path().join("in/textures/cubemaps/hot.hdr");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::DynamicImage::ImageRgb32F(img).save(&p).unwrap();
    let (plan, plan_ev) = plan_of(req(d.path(), &[], true));
    let (s, run_ev) = run(plan);
    assert_eq!(s.converted, 1, "{plan_ev:#?}");
    assert!(
        plan_ev.iter().chain(&run_ev).any(|e| matches!(
            &e.kind,
            EventKind::Warning(w) if w.code == Code::LossClampHdr
        )),
        "no LOSS-CLAMP-HDR"
    );
}

/// Validation decodes all six faces: a corrupted face 3 mip 0 is named in VAL-MIP-ERROR.
#[test]
fn cube_validation_reads_every_face() {
    use engine::dds::read_dds;
    use engine::decode::{decode_level, Decoded};
    use engine::quantize::EncoderInput;
    use engine::validate::{validate, ValidationInput};
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    let p = plan(d.path(), &["format=rgba8"]);
    let profile = job(&p, "chrome_e.dds").profile.clone();
    let (s, _) = run(p);
    assert_eq!(s.converted, 1);
    let mut bytes = std::fs::read(d.path().join("out/textures/a/chrome_e.dds")).unwrap();
    let f = read_dds(&bytes).unwrap();
    // rgba8 is lossless, so the decoded surfaces are the encoder input.
    let inputs: Vec<EncoderInput> = f
        .surfaces()
        .into_iter()
        .map(
            |(w, h, r)| match decode_level(f.format, w, h, &f.data[r]).unwrap() {
                Decoded::Ldr(px) => EncoderInput::Ldr(px),
                Decoded::Hdr(_) => unreachable!(),
            },
        )
        .collect();
    assert_eq!(inputs.len(), 36);
    let check = |bytes: &[u8]| {
        validate(&ValidationInput {
            bytes,
            profile: &profile,
            encoder_input: Some(&inputs),
            base_coverage: None,
            source_peak: None,
            expected_levels: Some(6),
        })
    };
    assert!(
        check(&bytes).summary.passed,
        "{:#?}",
        check(&bytes).warnings
    );
    let header = bytes.len() - f.data.len();
    let r = f.surfaces()[3 * 6].2.clone();
    for b in &mut bytes[header + r.start..header + r.end] {
        *b = !*b;
    }
    let rep = check(&bytes);
    assert!(!rep.summary.passed);
    let w = rep
        .warnings
        .iter()
        .find(|w| w.code == Code::ValMipError)
        .unwrap_or_else(|| panic!("{:#?}", rep.warnings));
    assert!(w.message.starts_with("face 3 mip 0:"), "{}", w.message);
    // Review M1: the data names the face and mip; `level` stays the surface index.
    assert_eq!(
        (&w.data["level"], &w.data["face"], &w.data["mip"]),
        (
            &serde_json::json!(18),
            &serde_json::json!(3),
            &serde_json::json!(0)
        )
    );
}

/// The preview of a cube job: the source side is its +X face, the encoded side all six.
#[test]
fn cube_preview_is_the_pos_x_face() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    for (k, f) in arrow_faces(32).iter().enumerate() {
        png8(f)
            .save(dir.join(format!("chrome_e_{}.png", FACES[k])))
            .unwrap();
    }
    // A face size the 2D path would never produce from 32-px files, so this proves the cube path ran.
    let p = plan(d.path(), &["cubemap.face_size=16"]);
    let j = job(&p, "chrome_e.dds");
    let s = engine::session::Session::new().unwrap();
    let pv = s.preview(j, 4096, &CancelToken::default()).unwrap();
    assert_eq!(pv.source.first_level, 0);
    assert_eq!(pv.source.dims[0], (16, 16));
    // The source side is one face's 16 -> 1 chain; the encoded side is all six (DT2).
    assert_eq!(pv.source.dims.len(), 5, "one face's chain");
    assert_eq!(
        (pv.faces, pv.levels.len(), pv.source.levels.len()),
        (6, 30, 5)
    );
    // +X is red under its white and black bands.
    let c = pv.source.levels[0].at(10, 10);
    assert!(c[0] > 0.9 && c[1] < 0.1 && c[2] < 0.1, "{c:?}");
}

/// Fix round 1: `face_rotate` corrects a turned file of a six-file cube, as it does a cell of a strip.
#[test]
fn face_rotate_applies_to_six_face_files() {
    use engine::dds::read_dds;
    use engine::decode::{decode_level, Decoded};
    let n = 32;
    let faces = arrow_faces(n);
    let mut files = faces.clone();
    // +Y turned a clockwise quarter: its top (white) row becomes the right column.
    for y in 0..n {
        for x in 0..n {
            *files[2].at_mut(x, y) = faces[2].at(y, n - 1 - x);
        }
    }
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    for (k, f) in files.iter().enumerate() {
        png8(f)
            .save(dir.join(format!("chrome_e_{}.png", FACES[k])))
            .unwrap();
    }
    let p = plan(
        d.path(),
        &["format=rgba8", "cubemap.face_rotate=[0, 0, 270, 0, 0, 0]"],
    );
    let (s, ev) = run(p);
    assert_eq!(s.converted, 1, "{ev:#?}");
    let f =
        read_dds(&std::fs::read(d.path().join("out/textures/a/chrome_e.dds")).unwrap()).unwrap();
    let surf = f.surfaces();
    for (k, face) in faces.iter().enumerate() {
        let (w, h, r) = surf[k * 6].clone();
        let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
            unreachable!()
        };
        assert!(px == texels8(face), "face {k} differs");
    }
}

/// DS20 (final review I2): an auto face below 4 is CFG-INVALID as well as DIM-SMALL, so allowing DIM-SMALL batch-wide
/// still writes no 2x2 picture cube (only `sdc cubemap-marker` writes a tiny cube).
#[test]
fn an_auto_face_below_4_is_refused_even_when_dim_small_is_allowed() {
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 2);
    let mut r = req(d.path(), &["format=rgba8"], true);
    r.allow = [Code::DimSmall].into_iter().collect();
    let (p, _) = plan_of(r);
    let j = job(&p, "chrome_e.dds");
    assert!(
        matches!(&j.status, JobStatus::Error { codes } if codes.contains(&Code::CfgInvalid)),
        "{:#?}",
        j.status
    );
    let (s, ev) = run(p);
    assert_eq!(s.converted, 0, "{ev:#?}");
    assert!(!d.path().join("out/textures/a/chrome_e.dds").exists());
}

/// DECISIONS DS11: a cube's mips average linear light decoded with the game's 1.6 gamma, not sRGB: 0/255 halves give
/// round(255 * 0.5^(1/1.6)) = 165 (sRGB would give 188).
#[test]
fn cube_mips_average_in_game_gamma() {
    use engine::dds::read_dds;
    use engine::decode::{decode_level, Decoded};
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    for f in FACES {
        image::RgbImage::from_fn(4, 4, |x, y| {
            let v = if (x + y) % 2 == 0 { 255 } else { 0 };
            image::Rgb([v, v, v])
        })
        .save(dir.join(format!("chrome_e_{f}.png")))
        .unwrap();
    }
    let (s, ev) = run(plan(d.path(), &["format=rgba8"]));
    assert_eq!(s.converted, 1, "{ev:#?}");
    let f =
        read_dds(&std::fs::read(d.path().join("out/textures/a/chrome_e.dds")).unwrap()).unwrap();
    assert_eq!(f.mip_count, 3);
    for (k, (w, h, r)) in f
        .surfaces()
        .into_iter()
        .enumerate()
        .filter(|(k, _)| k % 3 == 1)
    {
        let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
            unreachable!()
        };
        // Mip 1 is 2x2: each texel averages a 2x2 block of the checkerboard. The solid-angle weights favour the
        // texel nearer the face centre a little (167 measured), still far from sRGB's 188.
        for p in &px {
            for c in &p[..3] {
                assert!((*c as i32 - 165).abs() <= 3, "face {} mip 1: {p:?}", k / 3);
            }
        }
    }
}

/// DECISIONS DS11: a float source is linear already, so it is only re-encoded: linear 0.25 is
/// round(255 * 0.25^(1/1.6)) = 107.
#[test]
fn cube_float_source_is_only_reencoded() {
    use engine::dds::read_dds;
    use engine::decode::{decode_level, Decoded};
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("in/textures/cubemaps/flat.exr");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::DynamicImage::ImageRgb32F(image::Rgb32FImage::from_pixel(
        64,
        48,
        image::Rgb([0.25, 0.25, 0.25]),
    ))
    .save(&p)
    .unwrap();
    let (s, ev) = run(plan_of(req(d.path(), &["format=rgba8"], true)).0);
    assert_eq!(s.converted, 1, "{ev:#?}");
    let f =
        read_dds(&std::fs::read(d.path().join("out/textures/cubemaps/flat.dds")).unwrap()).unwrap();
    let per = f.mip_count as usize;
    for (k, (w, h, r)) in f
        .surfaces()
        .into_iter()
        .enumerate()
        .filter(|(k, _)| k % per == 0)
    {
        let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
            unreachable!()
        };
        assert!(
            px.iter().all(|p| p[..3] == [107, 107, 107]),
            "face {}: {:?}",
            k / per,
            px[0]
        );
    }
}

/// Six 4-px grey float EXR faces `in/textures/cubemaps/sky_<face>.exr`, texel (x, y) of face k at `v(k, x, y)`.
fn exr_faces(dir: &Path, v: impl Fn(usize, u32, u32) -> f32) {
    let d = dir.join("in/textures/cubemaps");
    std::fs::create_dir_all(&d).unwrap();
    for (k, f) in FACES.iter().enumerate() {
        image::DynamicImage::ImageRgb32F(image::Rgb32FImage::from_fn(4, 4, |x, y| {
            image::Rgb([v(k, x, y); 3])
        }))
        .save(d.join(format!("sky_{f}.exr")))
        .unwrap();
    }
}

/// The 8-bit texels of an exported cube, `[face][mip]`.
fn export8(dir: &Path, sets: &[&str], out: &str) -> Vec<Vec<Vec<[u8; 4]>>> {
    use engine::dds::read_dds;
    use engine::decode::{decode_level, Decoded};
    let (s, ev) = run(plan_of(req(dir, sets, true)).0);
    assert_eq!(s.converted, 1, "{ev:#?}");
    let f = read_dds(&std::fs::read(dir.join("out").join(out)).unwrap()).unwrap();
    let per = f.mip_count as usize;
    let mut faces = vec![vec![]; 6];
    for (k, (w, h, r)) in f.surfaces().into_iter().enumerate() {
        let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
            unreachable!()
        };
        faces[k / per].push(px);
    }
    faces
}

/// Review C1: exposure took a finite 1e38 cube to infinity, the GGX taps interpolated `inf - inf` and the NaN
/// exported black. RGB is held to a finite-safety bound after exposure (Note NU6), so the export clips it to white.
#[test]
fn an_exposed_cube_at_the_f32_limit_exports_white_not_black() {
    let d = tempfile::tempdir().unwrap();
    exr_faces(d.path(), |_, _, _| 1e38);
    let got = export8(
        d.path(),
        &["format=rgba8", "cubemap.exposure=2", "cubemap.blur=1.0"],
        "textures/cubemaps/sky.dds",
    );
    for (f, face) in got.iter().enumerate() {
        for (m, mip) in face.iter().enumerate() {
            assert!(
                mip.iter().all(|p| p[..3] == [255; 3]),
                "face {f} mip {m}: {mip:?}"
            );
        }
    }
}

/// Review C3: kept alpha copied from a 1e38 red overflowed in the blur's source mips, and the NaN exported alpha 0.
/// The finite-safety bound holds all four channels.
#[test]
fn kept_alpha_at_the_f32_limit_exports_opaque_after_a_blur() {
    let d = tempfile::tempdir().unwrap();
    exr_faces(d.path(), |_, _, _| 1e38);
    let got = export8(
        d.path(),
        &[
            "format=rgba8",
            "alpha.policy=data",
            "channels.swizzle=rgbr",
            "cubemap.blur=1",
        ],
        "textures/cubemaps/sky.dds",
    );
    for (f, face) in got.iter().enumerate() {
        for (m, mip) in face.iter().enumerate() {
            assert!(
                mip.iter().all(|p| *p == [255; 4]),
                "face {f} mip {m}: {mip:?}"
            );
        }
    }
}

/// `+Y` negative, every other face positive.
const PLUS_Y_NEGATIVE: fn(usize, u32, u32) -> f32 = |k, _, _| if k == 2 { -1.0 } else { 1.0 };

/// Review C2: after the blur the mip chain summed opposite infinities, and +X's 1x1 mip (0.8827 at ±1) exported
/// black. It clips to white where the cube at ±1 exports above 0, black elsewhere.
#[test]
fn opposite_extremes_keep_their_mips_finite_after_a_tiny_blur() {
    let sets = ["format=rgba8", "cubemap.blur=1e-12"];
    let export = |scale: f32| {
        let d = tempfile::tempdir().unwrap();
        exr_faces(d.path(), |k, x, y| PLUS_Y_NEGATIVE(k, x, y) * scale);
        export8(d.path(), &sets, "textures/cubemaps/sky.dds")
    };
    let (got, unit) = (export(1e38), export(1.0));
    assert_eq!(got[0].last().unwrap()[0][..3], [255; 3]);
    for (f, (gf, uf)) in got.iter().zip(&unit).enumerate() {
        for (m, (gm, um)) in gf.iter().zip(uf).enumerate() {
            for (i, (g, u)) in gm.iter().zip(um).enumerate() {
                let want = u.map(|c| if c > 0 { 255 } else { 0 });
                assert_eq!(g[..3], want[..3], "face {f} mip {m} texel {i}: at ±1 {u:?}");
            }
        }
    }
}

/// The resample of a yaw that is no quarter turn, and of an enlarged face, sums four f32 taps before exposure; an
/// enlarged face of two-texel stripes at ±2^127 reached the yaw's taps as adjacent opposite infinities. Each export
/// must equal the same cube's at ±2^100: both clip, and a power-of-two scale changes no rounding, so only an
/// overflow can tell them apart.
#[test]
fn opposite_extremes_stay_finite_through_resize_and_a_non_quarter_yaw() {
    let stripes: fn(usize, u32, u32) -> f32 = |k, x, _| {
        if (x / 2 + k as u32).is_multiple_of(2) {
            1.0
        } else {
            -1.0
        }
    };
    for (sets, sign) in [
        (&["format=rgba8", "cubemap.yaw=45"][..], PLUS_Y_NEGATIVE),
        (
            &["format=rgba8", "cubemap.face_size=8", "cubemap.yaw=45"][..],
            stripes,
        ),
    ] {
        let export = |scale: f32| {
            let d = tempfile::tempdir().unwrap();
            exr_faces(d.path(), |k, x, y| sign(k, x, y) * scale);
            export8(d.path(), sets, "textures/cubemaps/sky.dds")
        };
        assert_eq!(export(2f32.powi(127)), export(2f32.powi(100)), "{sets:?}");
    }
}

/// A source brighter than the half-float limit (a sun at 1e6) keeps its whole energy into the blur, as the Gaussian
/// did: the colour filters' finite-safety clamp leaves it alone, so the blur equals the blur of the unclamped cube
/// bit for bit (a clamp at 65504 spread 15 times less light). Only the export clips.
#[test]
fn a_source_above_the_half_float_limit_keeps_its_energy_into_the_blur() {
    let n = 16;
    let faces = std::array::from_fn(|f| {
        let mut img = Rgba32F::new(n, n, [0.0, 0.0, 0.0, 1.0]);
        if f == 0 {
            *img.at_mut(8, 8) = [1e6, 1e6, 1e6, 1.0];
        }
        img
    });
    let src = Cube { size: n, faces };
    let want = engine::cube::sample::blur(src.clone(), 0.35);
    let mut got = src.clone();
    filter::colour(&mut got, &CubemapSpec::default());
    let got = engine::cube::sample::blur(got, 0.35);
    assert!(want.faces[0].at(9, 8)[0] > 1.0, "the neighbour is lit");
    assert_bits(&got, &want, "blur 0.35 of a 1e6 texel");
}

/// Varying alpha through yaw, mirror, exposure and blur: with linear content, R equal to alpha and G to 1 - alpha,
/// exposure -1 halves R and G, so each exported texel keeps `2 R = A` and `2 G = 255 - A` when alpha is addressed
/// and weighted like colour.
#[test]
fn alpha_follows_colour_through_yaw_mirror_exposure_and_blur() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/cubemaps");
    std::fs::create_dir_all(&dir).unwrap();
    for (k, f) in FACES.iter().enumerate() {
        image::RgbaImage::from_fn(8, 8, |x, y| {
            let a = ((k as u32 * 37 + x * 29 + y * 11) % 256) as u8;
            image::Rgba([a, 255 - a, 0, a])
        })
        .save(dir.join(format!("sky_{f}.png")))
        .unwrap();
    }
    let got = export8(
        d.path(),
        &[
            "format=rgba8",
            "color.content=linear",
            "alpha.policy=data",
            "cubemap.yaw=90",
            "cubemap.mirror=true",
            "cubemap.exposure=-1",
            "cubemap.blur=0.35",
        ],
        "textures/cubemaps/sky.dds",
    );
    let mut spread = std::collections::BTreeSet::new();
    for (f, face) in got.iter().enumerate() {
        for (m, mip) in face.iter().enumerate() {
            for (i, p) in mip.iter().enumerate() {
                let (r, g, a) = (p[0] as i32, p[1] as i32, p[3] as i32);
                assert!(
                    (2 * r - a).abs() <= 2 && (2 * g - (255 - a)).abs() <= 2,
                    "face {f} mip {m} texel {i}: {p:?}"
                );
                spread.insert(a);
            }
        }
    }
    assert!(spread.len() > 20, "alpha must vary: {spread:?}");
}

// ---- Task 10: cube checks (DECISIONS DS12) ----

/// A RGBA8 cube of `size` with `mips` levels per face (all texels `px`), as written by Task 2's writer.
fn cube_dds(
    size: u32,
    mips: u32,
    srgb: bool,
    hdr: engine::dds::ResolvedHeader,
    px: impl Fn(usize) -> [u8; 4],
) -> engine::dds::DdsFile {
    use engine::dds::*;
    let d = DdsDesc {
        width: size,
        height: size,
        format: Format::Rgba8,
        srgb,
        header: hdr,
    };
    let mut levels = vec![];
    for face in 0..6 {
        let mut s = size;
        for _ in 0..mips {
            levels.push(px(face).repeat((s * s) as usize));
            s = (s / 2).max(1);
        }
    }
    read_dds(&dds_bytes_cube(&d, &levels).unwrap()).unwrap()
}

#[test]
fn cube_checks() {
    use engine::cube::checks::inspect_issues;
    use engine::dds::ResolvedHeader::{Dx10, Legacy};
    let none = |p: &str, f| inspect_issues(p, &f);
    let full = cube_dds(8, 4, false, Legacy, |_| [9, 9, 9, 255]);
    assert!(none("textures/a/x_e.dds", full).is_empty());
    let mipless = cube_dds(8, 1, false, Legacy, |_| [9, 9, 9, 255]);
    assert_eq!(
        none("textures/a/x_e.dds", mipless),
        ["cube has no mips: curved surfaces will sparkle; re-encode it with a full chain"]
    );
    // +Y is face 2: a lit +X alone is the dynamic marker, a lit +Y alone is not.
    let only = |k: usize| {
        cube_dds(1, 1, false, Legacy, move |f| {
            if f == k {
                [0, 0, 8, 255]
            } else {
                [0, 0, 0, 255]
            }
        })
    };
    assert!(none("x_e.dds", only(0)).is_empty());
    assert_eq!(
        none("x_e.dds", only(2)),
        ["1x1 cube with a non-black +Y: Community Shaders treats it as a static, near-black reflection, not a dynamic-cubemap marker"]
    );
    assert_eq!(
        none("x_e.dds", cube_dds(8, 4, true, Dx10, |_| [9, 9, 9, 255])),
        ["cube uses an sRGB format; Community Shaders expects UNORM cubes"]
    );
    // A BC7 sRGB cube (DX10 header) is flagged too.
    {
        use engine::dds::*;
        let d = DdsDesc {
            width: 8,
            height: 8,
            format: Format::Bc7,
            srgb: true,
            header: Dx10,
        };
        let levels: Vec<Vec<u8>> = (0..6)
            .flat_map(|_| [8u32, 4, 2, 1].map(|s| vec![0; level_size(Format::Bc7, s, s)]))
            .collect();
        let f = read_dds(&dds_bytes_cube(&d, &levels).unwrap()).unwrap();
        assert_eq!(
            none("x_e.dds", f),
            ["cube uses an sRGB format; Community Shaders expects UNORM cubes"]
        );
    }
    let flat = engine::dds::read_dds(
        &engine::dds::dds_bytes(
            &engine::dds::DdsDesc {
                width: 4,
                height: 4,
                format: Format::Rgba8,
                srgb: false,
                header: Legacy,
            },
            &[vec![0; 64]],
        )
        .unwrap(),
    )
    .unwrap();
    let want = "2D texture where a cubemap is expected (the game reads _e and textures\\cubemaps\\ files as cubes)";
    for p in [
        "Textures\\X_E.DDS",
        "textures/CubeMaps/sky.dds",
        "a/b_e",
        "F:\\mods\\Textures\\CubeMaps\\foo.dds",
    ] {
        assert_eq!(inspect_issues(p, &flat), [want], "{p}");
    }
    for p in [
        "textures/a/x.dds",
        "textures/a/x_e_n.dds",
        "textures/cubemapsx/x.dds",
        "F:\\mods\\cubemaps\\textures\\armor\\iron_d.dds",
        "cubemaps/x.dds",
    ] {
        assert!(inspect_issues(p, &flat).is_empty(), "{p}");
    }
}

#[test]
fn our_cube_output_has_no_cube_issues() {
    use engine::dds::read_dds;
    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/a/chrome_e", 32);
    let (s, ev) = run(plan(d.path(), &[]));
    assert_eq!(s.converted, 1, "{ev:#?}");
    let f =
        read_dds(&std::fs::read(d.path().join("out/textures/a/chrome_e.dds")).unwrap()).unwrap();
    assert!(f.is_cubemap);
    assert!(engine::cube::checks::inspect_issues("textures/a/chrome_e.dds", &f).is_empty());
}

/// The marker's colour sits on +X and +Y stays black, so any --color reads as a dynamic marker (not a static cube).
#[test]
fn marker_reads_back_as_a_dynamic_marker() {
    use engine::cube::marker::marker_bytes;
    for rgb in [[0, 0, 0], [255, 197, 78]] {
        let f = engine::dds::read_dds(&marker_bytes(rgb, 255)).unwrap();
        assert!(engine::cube::checks::inspect_issues("textures/x_e.dds", &f).is_empty());
    }
}

// ---- Note GU2: a cube source is six faces, a cross or a strip ----

#[test]
fn square_images_are_never_auto_detected() {
    assert_eq!(detect(512, 512), None);
    for l in [
        CubeLayout::Hcross,
        CubeLayout::Vcross,
        CubeLayout::Hstrip,
        CubeLayout::Vstrip,
        CubeLayout::Faces,
    ] {
        assert!(!layout::fits(l, 512, 512), "{l:?}");
        assert_eq!(cells(l, 512, 512), None, "{l:?}");
    }
    let p = PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, Subtype::Cubemap)
        .unwrap();
    assert_eq!(layout::face_size(&p, CubeLayout::Faces, (512, 512)), 512);
    // A cell the layout cannot read falls back to the shorter side.
    assert_eq!(layout::source_cell(CubeLayout::Hstrip, (700, 700)), 700);
    assert_eq!(layout::source_cell(CubeLayout::Hstrip, (3072, 512)), 512);
}

/// DT1 (Note GU2): a square single image typed as a cube is not a cube source.
#[test]
fn square_image_is_not_a_cube_source() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    png8(&Rgba32F::new(512, 512, [0.5, 0.5, 0.5, 1.0]))
        .save(dir.join("chrome_e.png"))
        .unwrap();
    let p = plan(d.path(), &[]);
    assert_eq!(p.jobs.len(), 1, "{:#?}", p.jobs);
    let JobStatus::Unresolved { needs, .. } = &p.jobs[0].status else {
        panic!("{:#?}", p.jobs[0].status)
    };
    assert_eq!(needs, &vec![Need::CubeLayout]);
    assert_eq!(
        serde_json::to_string(&Need::CubeLayout).unwrap(),
        "\"cube_layout\""
    );
}

/// DT2: a cube's preview encodes all six faces, face-major, at the preview cap applied to the face edge.
#[test]
fn cube_preview_has_six_faces() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    let fs = arrow_faces(64);
    png8(&hstrip(&fs)).save(dir.join("chrome_e.png")).unwrap();
    let p = plan(d.path(), &["format=rgba8"]);
    let s = engine::session::Session::new().unwrap();
    let pv = s
        .preview(&p.jobs[0], 4096, &CancelToken::default())
        .unwrap();
    let mips = pv.source.dims.len() - pv.source.first_level;
    assert_eq!((pv.faces, pv.levels.len(), mips), (6, 6 * 7, 7));
    // +Y (face 2) mip 0 decodes to the strip's +Y colour: green under the white and black bands.
    let (w, _) = pv.source.dims[pv.source.first_level];
    // rgba8 levels are raw texels.
    let i = ((40 * w + 40) * 4) as usize;
    assert_eq!(pv.levels[2 * mips][i..i + 4], [0, 255, 0, 255]);
    // The cap is the face edge: 16 keeps 16 -> 1.
    let small = s.preview(&p.jobs[0], 16, &CancelToken::default()).unwrap();
    assert_eq!((small.faces, small.levels.len()), (6, 6 * 5));
}

/// A 2D texture still previews as one face.
#[test]
fn two_d_preview_has_one_face() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/a");
    std::fs::create_dir_all(&dir).unwrap();
    png8(&Rgba32F::new(32, 32, [0.3, 0.6, 0.9, 1.0]))
        .save(dir.join("wall_d.png"))
        .unwrap();
    let p = plan(d.path(), &[]);
    let s = engine::session::Session::new().unwrap();
    let pv = s
        .preview(&p.jobs[0], 4096, &CancelToken::default())
        .unwrap();
    assert_eq!((pv.faces, pv.levels.len()), (1, 6));
}

#[test]
fn a_bc3_face_set_writes_one_marked_bc1_cube_and_one_notice() {
    use engine::dds::{read_dds, DdsPixelFormat};
    use engine::decode::{decode_level, Decoded};
    use engine::manifest::Manifest;

    let d = tempfile::tempdir().unwrap();
    faces(d.path(), "textures/cubemaps/sky", 64);
    let (p, events) = plan_of(req(
        d.path(),
        &[
            "subtype:cubemap.format=bc3",
            "subtype:cubemap.alpha.policy=remove",
        ],
        true,
    ));
    assert_eq!(p.jobs.len(), 1, "{:#?}", p.jobs);
    let j = job(&p, "sky.dds");
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert!(j.cube.is_some());
    assert_eq!(
        j.warnings
            .iter()
            .filter(|w| w.code == Code::FmtBc3AsBc1)
            .count(),
        1
    );
    let key = engine::manifest::output_key(&p.request.output_root, &j.output);
    let out = p.request.output_root.clone();
    let (summary, _) = run(p);
    assert_eq!(summary.converted, 1);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(&e.kind, EventKind::Warning(w) if w.code == Code::FmtBc3AsBc1))
            .count(),
        1
    );
    let records = Manifest::at(&out).load().unwrap();
    assert_eq!(records[&key].raw["profile"]["format"], "bc1");
    assert_eq!(records[&key].raw["profile"]["format_requested"], "bc3");
    let cube = read_dds(&std::fs::read(out.join(key)).unwrap()).unwrap();
    assert_eq!(cube.format, DdsPixelFormat::Bc1 { srgb: false });
    assert!(cube.is_cubemap);
    assert_eq!(cube.mip_count, 7);
    assert_eq!(cube.data.len(), 16_464);
    let surfaces = cube.surfaces();
    assert_eq!(surfaces.len(), 42);
    let colours: std::collections::BTreeSet<_> = surfaces
        .iter()
        .step_by(7)
        .map(|(w, h, r)| {
            let Decoded::Ldr(px) =
                decode_level(cube.format, *w, *h, &cube.data[r.clone()]).unwrap()
            else {
                panic!("expected LDR face")
            };
            assert_eq!(px[0][3], 255);
            px[0]
        })
        .collect();
    assert_eq!(colours.len(), 6);
}

/// DS7 allows a spread of 2/255 in an unused cell: of the values the file holds, not of the light they decode to, which
/// would refuse a light cell and pass a dark one six times as wide.
#[test]
fn an_unused_cell_is_judged_by_the_values_in_the_file() {
    for (lo, hi, converts) in [
        (253, 255, true),
        (100, 102, true),
        (252, 255, false),
        (0, 12, false),
    ] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("in/textures/cubemaps/sky_e.png");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let img = image::RgbImage::from_fn(128, 96, |x, y| {
            let used = layout::HCROSS.contains(&(x / 32, y / 32));
            let v = (lo + (x + y) % (hi - lo + 1)) as u8;
            image::Rgb(if used { [90, 140, 200] } else { [v; 3] })
        });
        img.save(&p).unwrap();
        let (s, events) = run(plan(d.path(), &["subtype=cubemap"]));
        let refused = events.iter().any(|e| {
            matches!(&e.kind, EventKind::FileFailed { error, .. } if error.contains("not a cross"))
        });
        assert_eq!(
            (s.converted == 1, refused),
            (converts, !converts),
            "{lo}..={hi}"
        );
    }
}

/// The unused cells are judged as the file has them: the limit is exact for a 16-bit source, a swizzle can't hide a
/// picture, and an alpha that the cube drops doesn't count.
#[test]
fn an_unused_cell_is_judged_before_the_swizzle_and_to_the_code() {
    let ramp = |lo: u16, hi: u16| move |i: u16| [lo + i.min(hi - lo); 3];
    type Cell = Box<dyn Fn(u16) -> [u16; 3]>;
    let cases: [(&str, Cell, bool, &str, bool); 5] = [
        ("514", Box::new(ramp(32639, 33153)), false, "rgb1", true),
        ("515", Box::new(ramp(32639, 33154)), false, "rgb1", false),
        (
            "hidden",
            Box::new(|i| [32639, i * 16, i * 32]),
            false,
            "rrr1",
            false,
        ),
        (
            "seen",
            Box::new(|i| [32639, i * 16, i * 32]),
            false,
            "rgb1",
            false,
        ),
        ("alpha", Box::new(|_| [32639; 3]), true, "rgb1", true),
    ];
    for (what, cell, alpha, swizzle, converts) in cases {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("in/textures/cubemaps/sky_e.png");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let img = image::ImageBuffer::from_fn(128, 96, |x, y| {
            let used = layout::HCROSS.contains(&(x / 32, y / 32));
            let i = ((x % 32) * 32 + y % 32) as u16;
            let [r, g, b] = if used { [23000; 3] } else { cell(i) };
            image::Rgba([r, g, b, if alpha { i * 60 } else { 65535 }])
        });
        image::DynamicImage::ImageRgba16(img).save(&p).unwrap();
        let swizzle = format!("channels.swizzle={swizzle}");
        let sets = ["subtype=cubemap", "alpha.policy=remove", &swizzle];
        let (s, events) = run(plan(d.path(), &sets));
        let refused = events.iter().any(|e| {
            matches!(&e.kind, EventKind::FileFailed { error, .. } if error.contains("not a cross"))
        });
        assert_eq!((s.converted == 1, refused), (converts, !converts), "{what}");
    }
}
