//! The owner's approved changes of output bytes (Note SD): one test per row of the batch.
use engine::api::*;
use engine::config::Target;
use engine::policy::ResolvedJob;
use std::path::Path;

#[path = "common/plan_req.rs"]
mod plan_req;
use plan_req::plan_req;

fn put_rgb(root: &Path, rel: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(16, 16, |x, y| {
        image::Rgb([x as u8 * 9 + 40, y as u8 * 7 + 40, 230])
    })
    .save(p)
    .unwrap();
}

fn plan_in(root: &Path, out: &Path) -> Plan {
    let mut req = BatchRequest::new(vec![root.to_path_buf()], out.to_path_buf(), Target::Cs);
    req.recursive = true;
    req.accept = engine::policy::AcceptSuggestions::High;
    plan_req(req)
}

fn job<'a>(plan: &'a Plan, name: &str) -> &'a ResolvedJob {
    plan.jobs
        .iter()
        .find(|j| j.input.ends_with(name))
        .unwrap_or_else(|| panic!("no job for {name}"))
}

fn no_mips(j: &ResolvedJob) -> bool {
    serde_json::to_value(j.profile.mips.levels).unwrap() == "none"
}

/// T37: the built-in `interface` and `sky` rules read the path in the game, so a mod folder of that name above
/// `textures` keeps its mips. A rule of the project's own still matches the input path.
#[test]
fn builtin_ui_and_sky_rules_ignore_folders_above_textures() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("in");
    for rel in [
        "Sky/textures/armor/a_n.png",
        "Interface/textures/armor/b_n.png",
        "textures/sky/c.png",
        "textures/interface/d.png",
        "interface/e.png",
    ] {
        put_rgb(&root, rel);
    }
    let out = d.path().join("out");
    let plan = plan_in(&root, &out);
    assert!(!no_mips(job(&plan, "a_n.png")), "mod folder Sky");
    assert!(!no_mips(job(&plan, "b_n.png")), "mod folder Interface");
    assert!(no_mips(job(&plan, "c.png")));
    assert!(no_mips(job(&plan, "d.png")));
    // No `textures` folder: the input-relative path is the path in the game.
    assert!(no_mips(job(&plan, "e.png")));

    std::fs::write(
        root.join("sdc.toml"),
        "[[rules]]\nmatch = { glob = \"**/sky/**\" }\noverrides = { mips = { levels = \"none\" } }\n",
    )
    .unwrap();
    let plan = plan_in(&root, &out);
    assert!(
        no_mips(job(&plan, "a_n.png")),
        "the project's own rule matches as before"
    );
}

/// [`tiff_bits`] at 8 bits a sample.
fn tiff(
    w: u32,
    h: u32,
    spp: u16,
    extra: Option<u16>,
    orientation: Option<u16>,
    px: &[u8],
) -> Vec<u8> {
    tiff_bits(w, h, spp, 8, extra, orientation, px)
}

/// A little-endian strip TIFF: `spp` 1 is gray, 3 RGB, 4 RGB with one extra sample of kind `extra`. 32 bits a sample
/// are floats.
fn tiff_bits(
    w: u32,
    h: u32,
    spp: u16,
    bits: u16,
    extra: Option<u16>,
    orientation: Option<u16>,
    px: &[u8],
) -> Vec<u8> {
    let mut tags: Vec<(u16, u16, u32, u32)> = vec![
        (256, 3, 1, w),
        (257, 3, 1, h),
        (258, 3, u32::from(spp), bits.into()),
        (259, 3, 1, 1),
        (262, 3, 1, if spp == 1 { 1 } else { 2 }),
        (273, 4, 1, 8),
        (277, 3, 1, u32::from(spp)),
        (278, 3, 1, h),
        (279, 4, 1, px.len() as u32),
    ];
    if let Some(o) = orientation {
        tags.push((274, 3, 1, o.into()));
    }
    if let Some(e) = extra {
        tags.push((338, 3, 1, e.into()));
    }
    tags.sort();
    let mut data = px.to_vec();
    data.resize(data.len().next_multiple_of(2), 0);
    let bits_at = 8 + data.len() as u32;
    // More than two SHORTs do not fit the value field.
    if spp > 2 {
        data.extend((0..spp).flat_map(|_| bits.to_le_bytes()));
        tags.iter_mut().find(|t| t.0 == 258).unwrap().3 = bits_at;
    }
    if bits == 32 {
        let at = 8 + data.len() as u32;
        data.extend((0..spp).flat_map(|_| 3u16.to_le_bytes()));
        tags.push((339, 3, spp.into(), at));
        tags.sort();
    }
    let mut out = b"II*\0".to_vec();
    out.extend((8 + data.len() as u32).to_le_bytes());
    out.extend(data);
    out.extend((tags.len() as u16).to_le_bytes());
    for (tag, kind, count, value) in tags {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes());
    out
}

/// A 3 x 2 grid of 8 x 8 flat gray blocks, so a JPEG keeps them, with an EXIF orientation.
fn jpeg(grid: [u8; 6], orientation: u16) -> Vec<u8> {
    let img = image::GrayImage::from_fn(24, 16, |x, y| {
        image::Luma([grid[(y / 8 * 3 + x / 8) as usize]])
    });
    let mut plain = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut plain, 100)
        .encode_image(&img)
        .unwrap();
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    exif.extend(orientation.to_le_bytes());
    exif.extend([0; 6]);
    let mut out = plain[..2].to_vec();
    out.extend([0xff, 0xe1]);
    out.extend((exif.len() as u16 + 2).to_be_bytes());
    out.extend(exif);
    out.extend(&plain[2..]);
    out
}

/// The EXIF table on a stored grid `A B C / D E F`, as the picture's rows.
const TURNED: [&[&str]; 8] = [
    &["ABC", "DEF"],
    &["CBA", "FED"],
    &["FED", "CBA"],
    &["DEF", "ABC"],
    &["AD", "BE", "CF"],
    &["DA", "EB", "FC"],
    &["FC", "EB", "DA"],
    &["CF", "BE", "AD"],
];
const GRID: [u8; 6] = [0, 40, 80, 120, 160, 200];

/// T53: all eight orientation values of a TIFF and a JPEG, in the pixels and in both header sizes.
#[test]
fn every_orientation_of_a_tiff_and_a_jpeg_is_applied_at_load() {
    let d = tempfile::tempdir().unwrap();
    for (o, rows) in (1u16..).zip(TURNED) {
        for (name, bytes, block) in [
            ("t.tif", tiff(3, 2, 1, None, Some(o), &GRID), 1u32),
            ("j.jpg", jpeg(GRID, o), 8),
        ] {
            let p = d.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            let (w, h) = (rows[0].len() as u32 * block, rows.len() as u32 * block);
            let (img, _) = engine::load::load_image(&p).unwrap();
            assert_eq!((img.width, img.height), (w, h), "{name} {o}");
            assert_eq!(engine::load::image_size(&p).unwrap(), (w, h), "{name} {o}");
            let head = engine::load::decoded_header(&p).unwrap();
            assert_eq!((head.0, head.1), (w, h), "{name} {o}");
            for (y, row) in rows.iter().enumerate() {
                for (x, c) in row.bytes().enumerate() {
                    let at = img.at(x as u32 * block, y as u32 * block)[0];
                    let want = GRID[usize::from(c - b'A')];
                    assert!(
                        (at * 255.0 - f32::from(want)).abs() < 2.0,
                        "{name} {o} ({x}, {y}): {} for {want}",
                        at * 255.0
                    );
                }
            }
        }
    }
}

/// An RGB TIFF of one colour ramp, 16 x 16.
fn ramp_tiff(orientation: Option<u16>) -> Vec<u8> {
    let px: Vec<u8> = (0..256u32)
        .flat_map(|i| [(i % 16) as u8 * 9 + 40, (i / 16) as u8 * 7 + 40, 230])
        .collect();
    tiff(16, 16, 3, None, orientation, &px)
}

/// The profile and hash that Tessalith 3.6.0 recorded for `upright_n.tif` of [`ramp_tiff`], copied from its manifest.
const PROFILE_3_6: &str = r#"{"target":"cs","category":"normal","subtype":"normal","color":{"content":"linear","tag":"unorm"},"alpha":{"policy":"remove","threshold":127,"compare":"gt","exact_opaque":false},"channels":{"swizzle":null,"flip_green":false,"reconstruct_z":false,"grayscale_source":"r"},"mips":{"levels":"full","filter":"box","normal":"renormalize","normal_base":"renormalize","bake_clamp":0.25,"coverage":"auto"},"format":"bc7","header":"auto","encoder":{"effort":"default","perceptual":false,"bc7_flat_tolerance":"data","bc45_search_radius":"default"},"validation":{},"packing":{"enabled":true,"roughness_default":0.5,"prefer":"prepacked","fill":{}}}"#;
const PROFILE_3_6_SHA256: &str = "63e95772e083f3fd9334aa054fa5bf0f2f7bdf5e11e4eda4d46a2cbcd6433877";

/// The records as 3.6 wrote them. The plain control's is 3.6's own, so a change to every profile's hash shows; a
/// marked record loses `source_reread`, with the hash of that profile.
fn as_3_6_wrote(root: &Path, plan: &Plan) {
    let path = root.join("_sdc").join("manifest.jsonl");
    let lines: String = std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(|line| {
            let mut v: serde_json::Value = serde_json::from_str(line).unwrap();
            if v["output"] == "textures/a/upright_n.dds" {
                let job = job(plan, "upright_n.tif");
                assert_eq!(
                    engine::manifest::profile_sha256(&job.profile).unwrap(),
                    PROFILE_3_6_SHA256,
                    "a plain file's profile is the one 3.6 wrote"
                );
                v["profile"] = serde_json::from_str(PROFILE_3_6).unwrap();
                v["profile_sha256"] = PROFILE_3_6_SHA256.into();
                v["engine_version"] = "3.6.0".into();
            } else if v["profile"]
                .as_object_mut()
                .is_some_and(|p| p.remove("source_reread").is_some())
            {
                let out = v["output"].as_str().unwrap().to_owned();
                let job = plan.jobs.iter().find(|j| j.output.ends_with(&out)).unwrap();
                let mut p = job.profile.clone();
                p.source_reread = false;
                v["profile_sha256"] = engine::manifest::profile_sha256(&p).unwrap().into();
            }
            format!("{v}\n")
        })
        .collect();
    std::fs::write(path, lines).unwrap();
}

fn export(plan: Plan) -> BatchSummary {
    let rep =
        engine::events::Reporter::new(std::sync::Arc::new(engine::events::NullSink), "owner-batch");
    Engine::new()
        .unwrap()
        .run(plan, &rep, &Default::default())
        .unwrap()
}

/// A 3.6 project's `affected` file is written again under `if-changed`, and its `plain` one is not.
fn only_the_affected_file_is_written_again(affected: (&str, Vec<u8>), plain: (&str, Vec<u8>)) {
    let d = tempfile::tempdir().unwrap();
    let (root, out) = (d.path().join("in"), d.path().join("out"));
    std::fs::create_dir_all(root.join("textures/a")).unwrap();
    for (name, bytes) in [&affected, &plain] {
        std::fs::write(root.join("textures/a").join(name), bytes).unwrap();
    }
    let plan = plan_in(&root, &out);
    assert!(job(&plan, affected.0).profile.source_reread);
    assert!(!job(&plan, plain.0).profile.source_reread);
    let first = export(plan);
    assert_eq!((first.converted, first.failed), (2, 0));
    let plan = plan_in(&root, &out);
    as_3_6_wrote(&plan.request.output_root, &plan);
    let records = |name: &str| {
        let output = Path::new(name).with_extension("dds");
        std::fs::read_to_string(out.join("_sdc/manifest.jsonl"))
            .unwrap()
            .lines()
            .filter(|l| l.contains(&format!("textures/a/{}\"", output.display())))
            .count()
    };
    let before = (records(affected.0), records(plain.0));
    let second = export(plan);
    assert_eq!((second.converted, second.up_to_date), (1, 1));
    // Which of the two was written.
    assert_eq!(
        (records(affected.0), records(plain.0)),
        (before.0 + 1, before.1)
    );
}

/// T53: a half turn keeps the size, so only the profile can tell the record is of the unturned pixels.
#[test]
fn a_rotated_source_is_written_again_and_no_other() {
    only_the_affected_file_is_written_again(
        ("turned_n.tif", ramp_tiff(Some(3))),
        ("upright_n.tif", ramp_tiff(Some(1))),
    );
}

/// T52: a TIFF whose alpha is marked associated (1) is divided by it at load; alpha 0 keeps the stored colour. One
/// marked unassociated (2) reads as stored, as does an associated one with no soft alpha.
#[test]
fn an_associated_alpha_tiff_loads_as_straight_alpha() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.tif");
    let px = [
        100, 90, 80, 128, 7, 8, 9, 0, 200, 100, 50, 255, 90, 90, 90, 51,
    ];
    let load = |extra: u16, px: &[u8]| {
        std::fs::write(&p, tiff(px.len() as u32 / 4, 1, 4, Some(extra), None, px)).unwrap();
        engine::load::load_image(&p).unwrap()
    };
    let near = |got: [f32; 4], want: [f32; 4]| {
        assert!(
            got.iter()
                .zip(want)
                .all(|(g, w)| (g * 255.0 - w).abs() < 0.01),
            "{:?} for {want:?}",
            got.map(|g| g * 255.0)
        );
    };
    let (img, info) = load(1, &px);
    assert!(info.reread);
    near(img.px[0], [199.21875, 179.29688, 159.375, 128.0]);
    near(img.px[1], [7.0, 8.0, 9.0, 0.0]);
    near(img.px[2], [200.0, 100.0, 50.0, 255.0]);
    // More colour than the alpha allows ends at 1.
    near(img.px[3], [255.0, 255.0, 255.0, 51.0]);
    let (img, info) = load(2, &px);
    assert!(!info.reread);
    near(img.px[0], [100.0, 90.0, 80.0, 128.0]);
    assert!(!load(1, &px[4..12]).1.reread, "nothing to divide");
}

#[test]
fn an_associated_alpha_source_is_written_again_and_no_other() {
    let soft = |extra| {
        let px: Vec<u8> = (0..256u32)
            .flat_map(|i| [(i % 16) as u8 * 5, (i / 16) as u8 * 5, 60, 128])
            .collect();
        tiff(16, 16, 4, Some(extra), None, &px)
    };
    only_the_affected_file_is_written_again(
        ("premultiplied_rmaos.tif", soft(1)),
        ("straight_rmaos.tif", soft(2)),
    );
}

/// T35: an alpha that `channels.swizzle` makes is not written when the alpha policy resolves to `remove`, and the
/// plan says so. No alpha asked for, an all-white one, and an explicit `remove` say nothing.
#[test]
fn a_dropped_swizzled_alpha_is_warned_about() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("in");
    // Red is 255 everywhere, green varies.
    let p = root.join("textures/a/x_n.png");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(16, 16, |_, y| image::Rgb([255, y as u8 * 9 + 40, 230]))
        .save(p)
        .unwrap();
    let warned = |sets: &[&str]| {
        let out = d.path().join("out");
        let mut req = BatchRequest::new(vec![root.clone()], out, Target::Cs);
        req.recursive = true;
        req.accept = engine::policy::AcceptSuggestions::High;
        req.overrides = sets
            .iter()
            .map(|s| engine::overrides::parse_set(s).unwrap())
            .collect();
        let plan = plan_req(req);
        let j = job(&plan, "x_n.png");
        assert_eq!(j.status, engine::policy::JobStatus::Ready, "{sets:?}");
        j.warnings
            .iter()
            .any(|w| serde_json::to_value(w.code).unwrap() == "LOSS-ALPHA-SWIZZLE")
    };
    assert!(warned(&["channels.swizzle=rgb0"]));
    assert!(warned(&["channels.swizzle=rgbg"]));
    assert!(!warned(&[]));
    assert!(!warned(&["channels.swizzle=rgb1"]));
    assert!(
        !warned(&["channels.swizzle=rgbr"]),
        "all white: nothing is lost"
    );
    assert!(!warned(&["channels.swizzle=rgb0", "alpha.policy=remove"]));
    assert!(!warned(&["channels.swizzle=rgb0", "alpha.policy=data"]));
    // M1: a grayscale map that picks A writes the swizzled lane as its data.
    assert!(!warned(&[
        "subtype=gray",
        "channels.grayscale_source=a",
        "channels.swizzle=rgbg"
    ]));
}

/// T53: a packed output carries the mark of any source it packs; its neighbour from upright files does not.
#[test]
fn a_packed_output_of_a_rotated_source_is_marked() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("in");
    let at = root.join("textures/pbr/a");
    std::fs::create_dir_all(&at).unwrap();
    put_rgb(&root, "textures/pbr/a/rock.png");
    std::fs::write(at.join("rock_rough.tif"), ramp_tiff(Some(3))).unwrap();
    std::fs::write(at.join("rock_metal.tif"), ramp_tiff(None)).unwrap();
    let plan = plan_in(&root, &d.path().join("out"));
    let marked = |end: &str| {
        plan.jobs
            .iter()
            .find(|j| j.output.to_string_lossy().ends_with(end))
            .unwrap_or_else(|| {
                let all: Vec<_> = plan.jobs.iter().map(|j| &j.output).collect();
                panic!("no {end} in {all:?}")
            })
            .profile
            .source_reread
    };
    assert!(marked("rock_rmaos.dds"));
    assert!(!marked("rock.dds"));
}

/// A damaged ExtraSamples tag fails the load, as other damage does. A pin: the decoder reads the tag itself first.
#[test]
fn a_damaged_extra_samples_tag_fails_the_load() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.tif");
    let mut bytes = tiff(1, 1, 4, Some(1), None, &[1, 2, 3, 4]);
    // Tag 338 (0x0152) as ASCII (type 2) instead of SHORT.
    let at = bytes
        .windows(4)
        .position(|w| w == [0x52, 0x01, 3, 0])
        .unwrap();
    bytes[at + 2] = 2;
    std::fs::write(&p, bytes).unwrap();
    assert!(engine::load::load_image(&p).is_err());
}

/// C3: integer samples divide as integers, so a half rounds as exact arithmetic says: 5 of 34 is 37.5 of 255, and at
/// 16 bits 89 of 534 is 42.5.
#[test]
fn a_half_code_of_an_associated_tiff_rounds_up() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("in");
    std::fs::create_dir_all(root.join("textures/a")).unwrap();
    let eight = [5u8, 5, 5, 34].repeat(16);
    let codes = |texel: [u16; 4]| -> Vec<u8> {
        texel
            .repeat(16)
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    let sixteen = codes([89, 89, 89, 534]);
    // 251.49998 of 255: below the half, and close enough that one `f32` too high writes 252.
    let below = codes([22060, 22060, 22060, 22367]);
    for (name, bits, px) in [
        ("eight.tif", 8, &eight),
        ("sixteen.tif", 16, &sixteen),
        ("below.tif", 16, &below),
    ] {
        std::fs::write(
            root.join("textures/a").join(name),
            tiff_bits(4, 4, 4, bits, Some(1), None, px),
        )
        .unwrap();
    }
    let mut req = BatchRequest::new(vec![root], d.path().join("out"), Target::Cs);
    req.recursive = true;
    req.overrides = [
        "subtype=generic_data",
        "format=rgba8",
        "alpha.policy=data",
        "mips.levels=none",
    ]
    .map(|s| engine::overrides::parse_set(s).unwrap())
    .to_vec();
    let plan = plan_req(req);
    let outputs: Vec<_> = plan.jobs.iter().map(|j| j.output.clone()).collect();
    assert_eq!(export(plan).converted, 3);
    for (name, want) in [
        ("eight.dds", 38.0),
        ("sixteen.dds", 43.0),
        ("below.dds", 251.0),
    ] {
        let out = outputs.iter().find(|o| o.ends_with(name)).unwrap();
        let (img, _) = engine::load::load_image(out).unwrap();
        assert_eq!((img.px[0][0] * 255.0).round(), want, "{name}");
    }
}

/// C4: float colour is divided and nothing else: a NaN stays one, and a value above 1 stays above 1.
#[test]
fn a_float_associated_tiff_keeps_nan_and_values_above_one() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.tif");
    let px: Vec<u8> = [f32::NAN, 0.25, 1.5, 0.5]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    std::fs::write(&p, tiff_bits(1, 1, 4, 32, Some(1), None, &px)).unwrap();
    let (img, _) = engine::load::load_image(&p).unwrap();
    assert!(img.px[0][0].is_nan(), "{:?}", img.px[0]);
    assert_eq!(img.px[0][1..], [0.5, 3.0, 0.5]);
}

const FACE_TAGS: [&str; 6] = ["posx", "negx", "posy", "negy", "posz", "negz"];

fn cube_request(root: &Path, out: &Path, sets: &[&str]) -> BatchRequest {
    let mut req = BatchRequest::new(vec![root.to_path_buf()], out.to_path_buf(), Target::Cs);
    req.recursive = true;
    req.accept = engine::policy::AcceptSuggestions::High;
    req.overrides = sets
        .iter()
        .map(|s| engine::overrides::parse_set(s).unwrap())
        .collect();
    req
}

/// I1: the mark is no setting, so faces that differ in it still make one cube, and the merged cube carries none
/// (Note SD2).
#[test]
fn turned_cube_faces_still_merge_and_mark_nothing() {
    for turned in [&["negx"][..], &FACE_TAGS[..]] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("in");
        std::fs::create_dir_all(root.join("textures/a")).unwrap();
        for tag in FACE_TAGS {
            let o = turned.contains(&tag).then_some(3);
            std::fs::write(root.join(format!("textures/a/sky_{tag}.tif")), ramp_tiff(o)).unwrap();
        }
        let req = cube_request(
            &root,
            &d.path().join("out"),
            &["file:**/sky_*.tif.subtype=cubemap"],
        );
        let plan = plan_req(req);
        let cube = plan.jobs.iter().find(|j| j.cube.is_some()).unwrap();
        assert_eq!(cube.status, engine::policy::JobStatus::Ready, "{turned:?}");
        assert!(!cube.profile.source_reread, "{turned:?}");
        assert_eq!(export(plan).converted, 1, "{turned:?}");
    }
}

/// M2: a swizzled cube alpha is judged on the texels a face uses, and any face's warning reaches the cube.
#[test]
fn a_cube_warns_for_the_face_pixels_it_uses() {
    let warned = |files: &[(&str, image::RgbImage)], swizzle: &str| {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("in");
        std::fs::create_dir_all(root.join("textures/a")).unwrap();
        for (name, img) in files {
            img.save(root.join("textures/a").join(name)).unwrap();
        }
        let set = format!("channels.swizzle={swizzle}");
        let plan = plan_req(cube_request(
            &root,
            &d.path().join("out"),
            &["file:**/*.png.subtype=cubemap", &set],
        ));
        let cube = plan.jobs.iter().find(|j| j.cube.is_some()).unwrap();
        cube.warnings
            .iter()
            .filter(|w| serde_json::to_value(w.code).unwrap() == "LOSS-ALPHA-SWIZZLE")
            .count()
    };
    // A horizontal cross of 16 px cells: red is 255 on the six faces and 0 in the unused cells.
    let cross = |red: u8| {
        image::RgbImage::from_fn(64, 48, |x, y| {
            let used = y / 16 == 1 || x / 16 == 1;
            image::Rgb([if used { red } else { 0 }, 0, 0])
        })
    };
    assert_eq!(warned(&[("sky.png", cross(255))], "rgbr"), 0);
    assert_eq!(warned(&[("sky.png", cross(200))], "rgbr"), 1);
    // Six files: green is white on every face but negative X, and then but negative X and Y.
    let faces = |varying: &[&str]| -> Vec<(String, image::RgbImage)> {
        FACE_TAGS
            .iter()
            .map(|&tag| {
                let g = if varying.contains(&tag) { 90 } else { 255 };
                let img = image::RgbImage::from_pixel(16, 16, image::Rgb([40, g, 40]));
                (format!("sky_{tag}.png"), img)
            })
            .collect()
    };
    for (varying, want) in [(&[][..], 0), (&["negx"], 1), (&["negx", "negy"], 1)] {
        let owned = faces(varying);
        let files: Vec<_> = owned.iter().map(|(n, i)| (n.as_str(), i.clone())).collect();
        assert_eq!(warned(&files, "rgbg"), want, "{varying:?}");
    }
}

/// R1: the 8-bit code of every ratio is the exact one, halves up, on both sides of every rounding boundary of every
/// 16-bit alpha, and for every pair of 8-bit codes. Colour above alpha is white.
#[test]
fn every_associated_ratio_rounds_as_exact_arithmetic_does() {
    let wrong = |c: u32, a: u32| {
        let got = engine::analyse::code8(engine::load::code_ratio(c as f32, a as f32));
        u64::from(u32::from(got) != ((510 * c + a) / (2 * a)).min(255))
    };
    let sweep = |first: u32| {
        let mut n = 0;
        for a in (first..=65535).step_by(8) {
            let mut next = 0;
            // The boundary above code `k` lies at `(2k + 1) a / 510`.
            for k in 0..255 {
                let at = (2 * k + 1) * a;
                let below = at / 510 - u32::from(at % 510 == 0 && at >= 510);
                for c in below.max(next)..=(at / 510 + 1).min(a) {
                    n += wrong(c, a);
                }
                next = at / 510 + 2;
            }
        }
        n
    };
    let mut mismatches: u64 = std::thread::scope(|s| {
        let threads: Vec<_> = (1..=8).map(|first| s.spawn(move || sweep(first))).collect();
        threads.into_iter().map(|t| t.join().unwrap()).sum()
    });
    for a in 1..=255 {
        for c in 0..=255 {
            mismatches += wrong(c, a);
        }
    }
    assert_eq!(mismatches, 0);
}

/// R2: a NaN on a used texel of a cross is written as 0, as everywhere, so the swizzled alpha is not all white. One
/// in an unused cell is never written.
#[test]
fn a_nan_on_a_used_cross_texel_counts_as_the_zero_it_is_written_as() {
    let warned = |nan_at: (u32, u32)| {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("in");
        std::fs::create_dir_all(root.join("textures/a")).unwrap();
        let cross = image::Rgb32FImage::from_fn(64, 48, |x, y| {
            let used = y / 16 == 1 || x / 16 == 1;
            let red = if (x, y) == nan_at {
                f32::NAN
            } else if used {
                1.0
            } else {
                0.0
            };
            image::Rgb([red, 0.0, 0.0])
        });
        cross.save(root.join("textures/a/sky.exr")).unwrap();
        let plan = plan_req(cube_request(
            &root,
            &d.path().join("out"),
            &[
                "file:**/sky.exr.subtype=cubemap",
                "file:**/sky.exr.cubemap.layout=hcross",
                "channels.swizzle=rgbr",
            ],
        ));
        let cube = plan.jobs.iter().find(|j| j.cube.is_some()).unwrap();
        cube.warnings
            .iter()
            .any(|w| serde_json::to_value(w.code).unwrap() == "LOSS-ALPHA-SWIZZLE")
    };
    assert!(warned((20, 4)), "a used cell");
    assert!(!warned((4, 4)), "an unused cell");
}
