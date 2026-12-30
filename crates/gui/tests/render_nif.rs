//! `nif_cmd::render` (Note KJ): whole runs over built folders. Named `render_…` so that the gate runs it on one thread.
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
#[path = "../../nif/tests/builder/hkx.rs"]
mod hkx;
#[path = "../../modscan/tests/common/mod.rs"]
mod mo2;

use builder::scenes;
use engine::api::CancelToken;
use engine::dds::{dds_bytes, DdsDesc, Format, ResolvedHeader};
use mo2::{bsa, instance_fixture, put};
use sdc_gui::nif_cmd::npz;
use sdc_gui::nif_cmd::rows::*;
use sdc_gui::nif_cmd::{
    collision, render, set, CollisionRequest, Lookup, RenderRequest, SetRequest, WriteTo,
};
use std::path::{Path, PathBuf};

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const YELLOW: [u8; 3] = [255, 255, 0];
const MAGENTA: [u8; 3] = [255, 0, 255];

/// Two cylinders beside each other: `cylinder_1` with `textures/white.dds`, `cylinder_2` with `textures/gray.dds`.
fn mesh() -> Vec<u8> {
    fixture("TestNifFile_Furniture_Col_SE.nif")
}

fn fixture(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../nif/tests/fixtures");
    std::fs::read(Path::new(dir).join(name)).unwrap()
}

/// A texture of one colour.
fn dds([r, g, b]: [u8; 3]) -> Vec<u8> {
    let desc = DdsDesc {
        width: 4,
        height: 4,
        format: Format::Rgba8,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    dds_bytes(&desc, &[[b, g, r, 255].repeat(16)]).unwrap()
}

/// A folder like the game's Data folder with `meshes/a.nif` and both of its textures.
fn data() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "meshes/a.nif", &mesh());
    put(d.path(), "textures/white.dds", &dds(RED));
    put(d.path(), "textures/gray.dds", &dds(BLUE));
    d
}

/// Small pictures of the plain texture colours; the shaders are compiled once per machine.
fn small() -> RenderRequest {
    RenderRequest {
        views: vec!["front".into()],
        size: Some("96x64".into()),
        show: Some("albedo".into()),
        cache: Path::new(env!("CARGO_TARGET_TMPDIR")).join("render_nif-shaders"),
        ..RenderRequest::default()
    }
}

fn mo2(instance: &Path) -> Lookup {
    Lookup {
        mo2: Some(instance.into()),
        ..Lookup::default()
    }
}

struct Ran {
    done: Done,
    rows: Vec<Row>,
}

fn run_to(inputs: &[PathBuf], req: &RenderRequest, to: &WriteTo) -> Result<Ran, Usage> {
    let mut rows = vec![];
    let cancel = CancelToken::default();
    let done = render(inputs, true, req, to, &cancel, &mut |r| rows.push(r))?;
    Ok(Ran { done, rows })
}

fn run(inputs: &[PathBuf], req: &RenderRequest, out: &Path) -> Ran {
    let to = WriteTo {
        out: out.into(),
        ..WriteTo::default()
    };
    run_to(inputs, req, &to).unwrap()
}

fn picture(r: &Row) -> &PictureRow {
    match r {
        Row::Picture(p) => p,
        r => panic!("{r:?}"),
    }
}

/// How many pixels of the picture have about this colour.
fn share(file: &str, colour: [u8; 3]) -> usize {
    let image = image::open(file).unwrap().to_rgb8();
    let near = |p: &&image::Rgb<u8>| p.0.iter().zip(colour).all(|(a, b)| a.abs_diff(b) < 40);
    image.pixels().filter(near).count()
}

#[test]
fn a_picture_for_every_file_and_view() {
    let d = data();
    put(d.path(), "meshes/deep/b.nif", &mesh());
    let out = tempfile::tempdir().unwrap();
    let req = RenderRequest {
        views: ["front", "back", "near=20,10,3"].map(String::from).to_vec(),
        show: None,
        ..small()
    };
    let r = run(&[d.path().join("meshes")], &req, out.path());
    assert_eq!(
        (r.done.exit_code, r.done.files, r.done.failed),
        (0, 2, 0),
        "{:?}",
        r.rows
    );
    let files = [
        "a_front",
        "a_back",
        "a_near",
        "deep/b_front",
        "deep/b_back",
        "deep/b_near",
    ];
    assert_eq!(r.rows.len(), files.len());
    let mut seen = std::collections::HashSet::new();
    for (row, f) in r.rows.iter().zip(files) {
        let p = picture(row);
        assert_eq!(Path::new(&p.out), out.path().join(format!("{f}.png")));
        assert_eq!((&p.state, p.light.as_str()), (&SetState::Written, "studio"));
        assert!(p.adapter.is_some() && p.problems.is_empty(), "{p:?}");
        let image = image::open(&p.out).unwrap();
        assert_eq!((image.width(), image.height()), (96, 64));
        if !f.starts_with("deep") {
            assert!(
                seen.insert(image.to_rgb8().into_raw()),
                "{f} is another picture"
            );
        }
        let text = serde_json::to_string(row).unwrap();
        assert_eq!(&serde_json::from_str::<Row>(&text).unwrap(), row);
    }
}

/// Note KM: a mesh that is one effect alone is drawn, with its own texture; without effects it holds nothing.
#[test]
fn an_effect_is_drawn_or_left_out() {
    let d = data();
    put(d.path(), "meshes/fx.nif", &scenes::effect_tri());
    let input = [d.path().join("meshes/fx.nif")];
    let mut req = small();
    req.show = None;
    let out = tempfile::tempdir().unwrap();
    let r = run(&input, &req, out.path());
    assert_eq!(r.done.exit_code, 0, "{:?}", r.rows);
    let p = picture(&r.rows[0]);
    let image = image::open(&p.out).unwrap().to_rgb8();
    let red = image
        .pixels()
        .filter(|p| p.0[0] > p.0[1].saturating_add(60));
    assert!(red.count() > 100, "{p:?}");
    req.no_effects = true;
    let r = run(&input, &req, tempfile::tempdir().unwrap().path());
    assert_eq!(r.done.exit_code, 1);
    let Row::Failed { why, .. } = &r.rows[0] else {
        panic!("{:?}", r.rows)
    };
    assert!(why.contains("no shape to draw"), "{why}");
}

#[test]
fn a_missing_texture_is_named_seen_and_a_failure() {
    let d = data();
    std::fs::remove_file(d.path().join("textures/gray.dds")).unwrap();
    let out = tempfile::tempdir().unwrap();
    let mut req = small();
    let input = [d.path().join("meshes/a.nif")];
    let r = run(&input, &req, out.path());
    assert_eq!((r.done.exit_code, r.done.failed), (1, 1));
    let p = picture(&r.rows[0]);
    assert_eq!(p.missing_textures, ["textures/gray.dds"]);
    assert_eq!(
        (p.problems.len(), &p.state),
        (1, &SetState::Written),
        "{p:?}"
    );
    assert!(share(&p.out, MAGENTA) > 100 && share(&p.out, RED) > 100);
    req.allow_missing = true;
    let other = tempfile::tempdir().unwrap();
    let r = run(&input, &req, other.path());
    assert_eq!(r.done.exit_code, 0);
    let p = picture(&r.rows[0]);
    assert!(
        p.problems.is_empty() && p.missing_textures.len() == 1,
        "{p:?}"
    );
    assert!(
        p.notes.iter().any(|n| n.contains("1 texture not found")),
        "{p:?}"
    );
}

/// A profile where A is above B, with two archives of the game.
fn profile() -> tempfile::TempDir {
    let m = instance_fixture("+A\n+B\n");
    let (one, two) = (dds(GREEN), dds(YELLOW));
    let archive = |c: &[u8]| bsa(&[("textures", "gray.dds", c), ("textures", "white.dds", c)]);
    put(m.path(), "Game/Data/Skyrim - Textures0.bsa", &archive(&one));
    put(m.path(), "Game/Data/Skyrim - Textures1.bsa", &archive(&two));
    m
}

#[test]
fn a_texture_comes_from_where_the_game_takes_it() {
    let (d, m) = (data(), profile());
    let input = [d.path().join("meshes/a.nif")];
    let mut req = RenderRequest {
        lookup: mo2(m.path()),
        ..small()
    };
    let colours = |req: &RenderRequest| {
        let out = tempfile::tempdir().unwrap();
        let r = run(&input, req, out.path());
        assert_eq!(r.done.exit_code, 0, "{:?}", r.rows);
        let p = picture(&r.rows[0]);
        [RED, GREEN, BLUE, YELLOW].map(|c| share(&p.out, c) > 100)
    };
    // Both from the later archive; the mesh's own folder isn't part of the profile.
    assert_eq!(colours(&req), [false, false, false, true]);
    // A loose file beats every archive, and the upper mod the lower.
    put(m.path(), "mods/B/textures/white.dds", &dds(BLUE));
    assert_eq!(colours(&req), [false, false, true, true]);
    put(m.path(), "mods/A/textures/white.dds", &dds(RED));
    assert_eq!(colours(&req), [true, false, false, true]);
    // A named folder beats the profile, and the first named beats the next.
    let (x, y) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    put(x.path(), "textures/white.dds", &dds(GREEN));
    put(y.path(), "textures/white.dds", &dds(RED));
    put(y.path(), "textures/gray.dds", &dds(BLUE));
    req.lookup.data = vec![x.path().into(), y.path().into()];
    assert_eq!(colours(&req), [false, true, true, false]);
}

#[test]
fn an_archive_that_cannot_be_read_is_told() {
    let (d, m) = (data(), profile());
    put(m.path(), "Game/Data/Skyrim - Textures1.bsa", b"BSA\0 cut");
    let out = tempfile::tempdir().unwrap();
    let req = RenderRequest {
        lookup: mo2(m.path()),
        allow_missing: true,
        ..small()
    };
    let r = run(&[d.path().join("meshes/a.nif")], &req, out.path());
    assert_eq!(r.done.exit_code, 1);
    let p = picture(&r.rows[0]);
    assert!(p.missing_textures.is_empty(), "the other archive has them");
    let told = p.problems.iter().filter(|t| t.contains("Textures1.bsa"));
    assert_eq!(told.count(), 1, "{p:?}");
}

#[test]
fn a_texture_path_cannot_leave_the_folder() {
    let d = data();
    put(d.path(), "secret.dds", &dds(GREEN));
    let copy = tempfile::tempdir().unwrap();
    change(
        &d.path().join("meshes/a.nif"),
        &[r"slot1=textures\..\secret.dds"],
        copy.path(),
    );
    put(
        d.path(),
        "meshes/b.nif",
        &std::fs::read(copy.path().join("a.nif")).unwrap(),
    );
    let out = tempfile::tempdir().unwrap();
    let r = run(&[d.path().join("meshes/b.nif")], &small(), out.path());
    let p = picture(&r.rows[0]);
    assert_eq!(p.missing_textures, ["textures/../secret.dds"]);
    assert_eq!(share(&p.out, GREEN), 0);
}

/// `file` with every shape changed, written to the folder `out`.
fn change(file: &Path, assignments: &[&str], out: &Path) {
    let req = SetRequest {
        inputs: vec![file.into()],
        assignments: assignments.iter().map(|a| a.to_string()).collect(),
        out: out.into(),
        allow_errors: true,
        ..SetRequest::default()
    };
    let mut rows = vec![];
    let done = set(&req, &CancelToken::default(), &mut |r| rows.push(r)).unwrap();
    assert_eq!(done.exit_code, 0, "{rows:?}");
}

#[test]
fn one_shape_can_fill_the_picture() {
    let d = data();
    let input = [d.path().join("meshes/a.nif")];
    let mut req = small();
    let blue = |req: &RenderRequest| {
        let out = tempfile::tempdir().unwrap();
        let r = run(&input, req, out.path());
        share(&picture(&r.rows[0]).out, BLUE)
    };
    let whole = blue(&req);
    req.look_at = Some("cylinder_2".into());
    let near = blue(&req);
    println!("blue pixels: whole model {whole}, looked at {near}");
    assert!(whole > 0 && near > 2 * whole);
    let b = std::fs::read(&input[0]).unwrap();
    let shapes = nif::model::read_model(&b).unwrap().shapes;
    let named = |s: &&nif::model::ShapeModel| s.name.as_deref() == Some("cylinder_2");
    let block = shapes.iter().find(named).unwrap().block;
    req.look_at = Some(format!("#{block}"));
    assert_eq!(blue(&req), near);
    req.look_at = Some("cylinder_3".into());
    let out = tempfile::tempdir().unwrap();
    let r = run(&input, &req, out.path());
    assert_eq!((r.done.exit_code, r.done.failed), (1, 1));
    match &r.rows[..] {
        [Row::Failed { why, .. }] => assert!(why.contains("cylinder_1, cylinder_2"), "{why}"),
        r => panic!("{r:?}"),
    }
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0);
}

/// A triangle whose glow is stored as 0 and that a controller turns up to 1 within the first second; with `clip`, only
/// the clip "Glow" does.
fn glowing(clip: bool) -> Vec<u8> {
    use builder::{scenes, Nif, W};
    let mut n = Nif::new(100);
    let name = n.string("Rune");
    let shape = scenes::avobj(scenes::net(name));
    let shape = shape.fs(&[0.0; 4]).i32(-1).i32(1).i32(-1);
    let vertices = [0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0];
    // The vertex alone, 16 bytes each.
    let shape = shape.u64((1 << 44) | 4).u16(1).u16(3).u32(3 * 16 + 6);
    let shape = shape.fs(&vertices).u16(0).u16(1).u16(2).u32(0);
    n.block("BSTriShape", shape.0);
    n.block("BSLightingShaderProperty", scenes::lsp_body(0, &[], 2, &[]));
    let glow = W::default().i32(3).u32(11);
    n.block(
        "BSLightingShaderPropertyFloatController",
        scenes::ctrl_body(-1, if clip { 0x68 } else { 0x48 }, 1, glow),
    );
    n.block("NiFloatInterpolator", W::default().f(0.0).i32(4).0);
    let keys = [0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
    n.block("NiFloatData", W::default().u32(3).u32(1).fs(&keys).0);
    if clip {
        let kind = "BSLightingShaderPropertyFloatController";
        let names = ["Glow", "BSLightingShaderProperty", kind, "11"].map(|s| n.string(s));
        let w = W::default().i32(names[0]).u32(1).u32(1).i32(3).i32(2);
        let w = w.u8(0).i32(name).i32(names[1]).i32(names[2]);
        let w = w.i32(names[3]).i32(-1).f(1.0).i32(-1).u32(2);
        let w = w.fs(&[1.0, 0.0, 1.0]).i32(-1).i32(-1).u16(0);
        n.block("NiControllerSequence", w.0);
        let w = W::default().u8(0).u32(1).i32(5).i32(-1);
        n.block("NiControllerManager", scenes::ctrl_body(-1, 0x4C, 0, w));
    }
    n.bytes()
}

/// A weapon's runes glow in the game although the mesh says 0: its controller runs from the start.
#[test]
fn a_glow_that_a_controller_turns_on_is_drawn() {
    let n = |clip, at: &[f32]| glowing_pixels(clip, at);
    assert!(n(false, &[])[0] > 200);
    // Note KU: a clip changes materials too, at each time.
    let by_clip = n(true, &[1.0, 0.0]);
    assert!(by_clip[0] > 200 && by_clip[1] == 0, "{by_clip:?}");
}

/// How many pixels glow in each picture.
fn glowing_pixels(clip: bool, at: &[f32]) -> Vec<usize> {
    let d = tempfile::tempdir().unwrap();
    let (raw, meshes) = (d.path().join("raw/a.nif"), d.path().join("meshes"));
    put(d.path(), "raw/a.nif", &glowing(clip));
    let red = [
        "flag.Own_Emit=on",
        "flag.Double_Sided=on",
        "emissive_color=1,0,0",
        "emissive_multiple=0",
    ];
    change(&raw, &red, &meshes);
    let out = tempfile::tempdir().unwrap();
    let req = RenderRequest {
        show: None,
        clip: clip.then(|| "Glow".into()),
        at: at.to_vec(),
        ..small()
    };
    let r = run(&[meshes], &req, out.path());
    let glows = |p: &&image::Rgb<u8>| p.0[0] > 100 && p.0[0] > p.0[1].saturating_mul(2);
    let count = |r: &Row| {
        let image = image::open(&picture(r).out).unwrap().to_rgb8();
        image.pixels().filter(glows).count()
    };
    r.rows.iter().map(count).collect()
}

#[test]
fn files_can_be_one_model() {
    let d = data();
    let a = d.path().join("meshes/a.nif");
    let parts = d.path().join("meshes/parts");
    change(&a, &["slot1=third.dds", "translation=0,0,300"], &parts);
    put(d.path(), "textures/third.dds", &dds(GREEN));
    let out = tempfile::tempdir().unwrap();
    let mut req = RenderRequest {
        together: true,
        size: Some("384x384".into()),
        ..small()
    };
    let input = [a, parts.join("a.nif")];
    let r = run(&input, &req, out.path());
    assert_eq!(
        (r.done.exit_code, r.done.files, r.rows.len()),
        (0, 1, 1),
        "{:?}",
        r.rows
    );
    let p = picture(&r.rows[0]);
    assert_eq!(p.paths.len(), 2);
    assert_eq!(Path::new(&p.out), out.path().join("a_front.png"));
    for c in [RED, BLUE, GREEN] {
        assert!(share(&p.out, c) > 20, "{c:?}");
    }
    // A part that can't be drawn would be missed by nobody but the one who knows the outfit.
    put(
        d.path(),
        "meshes/le.nif",
        &fixture("TestNifFile_Animated_LE.nif"),
    );
    req.views = vec!["back".into()];
    let r = run(
        &[input[0].clone(), d.path().join("meshes/le.nif")],
        &req,
        out.path(),
    );
    assert_eq!((r.done.exit_code, r.done.failed), (1, 1));
    match &r.rows[..] {
        [Row::Failed { why, .. }] => assert!(why.contains("le.nif") && why.contains("LE"), "{why}"),
        r => panic!("{r:?}"),
    }
}

/// The camera would stand nowhere, and the picture would be empty without a word.
#[test]
fn a_shape_that_is_nowhere_is_a_failure() {
    let d = data();
    let far = d.path().join("meshes/far");
    change(
        &d.path().join("meshes/a.nif"),
        &["translation=1e30,0,0"],
        &far,
    );
    let out = tempfile::tempdir().unwrap();
    let r = run(&[far], &small(), out.path());
    assert_eq!((r.done.exit_code, r.done.failed), (1, 1), "{:?}", r.rows);
    let told = serde_json::to_string(&r.rows).unwrap();
    assert!(told.contains("too far"), "{told}");
}

#[test]
fn a_file_that_cannot_be_drawn_leaves_the_others() {
    let d = data();
    put(
        d.path(),
        "meshes/b.nif",
        &fixture("TestNifFile_Animated_LE.nif"),
    );
    put(d.path(), "meshes/c.nif", b"no nif");
    put(d.path(), "meshes/d.nif", &mesh());
    let out = tempfile::tempdir().unwrap();
    let r = run(&[d.path().join("meshes")], &small(), out.path());
    assert_eq!((r.done.exit_code, r.done.files, r.done.failed), (1, 4, 2));
    let kinds: Vec<bool> = r
        .rows
        .iter()
        .map(|r| matches!(r, Row::Picture(_)))
        .collect();
    assert_eq!(kinds, [true, false, false, true]);
}

#[test]
fn a_picture_that_is_there_stays_and_is_not_drawn_again() {
    let d = data();
    let out = tempfile::tempdir().unwrap();
    let input = [d.path().join("meshes/a.nif")];
    let there = out.path().join("a_front.png");
    std::fs::write(&there, b"mine").unwrap();
    let r = run(&input, &small(), out.path());
    assert_eq!((r.done.exit_code, r.done.kept, r.done.failed), (1, 1, 0));
    let p = picture(&r.rows[0]);
    assert!(
        matches!(p.state, SetState::Kept(_)) && p.adapter.is_none(),
        "{p:?}"
    );
    assert_eq!(std::fs::read(&there).unwrap(), b"mine");
    let to = WriteTo {
        out: out.path().into(),
        overwrite: true,
        ..WriteTo::default()
    };
    let r = run_to(&input, &small(), &to).unwrap();
    assert_eq!((r.done.exit_code, r.done.kept), (0, 0));
    assert!(share(&there.display().to_string(), RED) > 100);
}

#[test]
fn a_cancel_stops_before_the_next_picture() {
    let d = data();
    let out = tempfile::tempdir().unwrap();
    let req = RenderRequest {
        views: ["front", "back"].map(String::from).to_vec(),
        ..small()
    };
    let to = WriteTo {
        out: out.path().into(),
        ..WriteTo::default()
    };
    let cancel = CancelToken::default();
    let mut rows = 0;
    let done = render(
        &[d.path().join("meshes/a.nif")],
        false,
        &req,
        &to,
        &cancel,
        &mut |_| {
            rows += 1;
            cancel.cancel();
        },
    );
    let done = done.unwrap();
    assert_eq!((rows, done.cancelled, done.exit_code), (1, true, 1));
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 1);
}

#[test]
fn what_cannot_work_is_refused_before_anything_is_drawn() {
    let d = data();
    put(d.path(), "meshes/a_b.nif", &mesh());
    let out = tempfile::tempdir().unwrap();
    let meshes = d.path().join("meshes");
    let refused = |req: RenderRequest, out: &Path| {
        let to = WriteTo {
            out: out.into(),
            ..WriteTo::default()
        };
        match run_to(std::slice::from_ref(&meshes), &req, &to) {
            Err(e) => e.text,
            Ok(r) => panic!("{:?}", r.rows),
        }
    };
    // a.nif from the view b_x, and a_b.nif from the view X.
    let clash = RenderRequest {
        views: ["b_x=0,0,1", "X=0,0,1"].map(String::from).to_vec(),
        ..small()
    };
    let text = refused(clash, out.path());
    assert!(text.contains("would both be written"), "{text}");
    refused(small(), &meshes.join("out"));
    let no_profile = RenderRequest {
        lookup: Lookup {
            profile: Some("Default".into()),
            ..Lookup::default()
        },
        ..small()
    };
    assert!(refused(no_profile, out.path()).contains("--mo2"));
    let no_folder = RenderRequest {
        lookup: Lookup {
            data: vec![d.path().join("none")],
            ..Lookup::default()
        },
        ..small()
    };
    refused(no_folder, out.path());
    let no_instance = RenderRequest {
        lookup: mo2(d.path()),
        ..small()
    };
    refused(no_instance, out.path());
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0);
}

/// The folder of a door (see `scenes::door`) with its red and green texture.
fn doors(clips: &[&str], skin: bool) -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "meshes/door.nif", &scenes::door(clips, skin));
    put(d.path(), "textures/red.dds", &dds(RED));
    put(d.path(), "textures/green.dds", &dds(GREEN));
    let file = d.path().join("meshes/door.nif");
    (d, file)
}

fn clip(name: &str, at: &[f32]) -> RenderRequest {
    RenderRequest {
        clip: Some(name.into()),
        at: at.to_vec(),
        ..small()
    }
}

/// The pictures of one run without a failure, and their rows.
fn pictures(file: &Path, req: &RenderRequest) -> (tempfile::TempDir, Vec<PictureRow>) {
    let out = tempfile::tempdir().unwrap();
    let r = run(&[file.into()], req, out.path());
    assert_eq!(r.done.exit_code, 0, "{:?}", r.rows);
    let rows = r.rows.iter().map(|r| picture(r).clone()).collect();
    (out, rows)
}

fn name(p: &PictureRow) -> String {
    let name = Path::new(&p.out).file_name().unwrap();
    name.to_string_lossy().into_owned()
}

/// Which pixels have this colour.
fn mask(file: &str, colour: [u8; 3]) -> Vec<bool> {
    let image = image::open(file).unwrap().to_rgb8();
    let near = |p: &image::Rgb<u8>| p.0.iter().zip(colour).all(|(a, b)| a.abs_diff(b) < 40);
    image.pixels().map(near).collect()
}

/// Note KU: a leaf goes away from the camera's side as the clip says, and a skin goes with its bone.
#[test]
fn a_door_opens() {
    for skin in [false, true] {
        let (_d, file) = doors(&["Open"], skin);
        let (_out, rows) = pictures(&file, &clip("Open", &[0.0, 0.5, 1.0]));
        let red: Vec<usize> = rows.iter().map(|p| share(&p.out, RED)).collect();
        // Seen from the front, the model's left (+X) is on the left.
        let right = |i: usize| i % 96 >= 48;
        let shut = mask(&rows[0].out, RED);
        let wrong = shut.iter().enumerate().filter(|(i, m)| **m && right(*i));
        assert!(red[0] > 100 && wrong.count() < 10, "skin {skin}: {red:?}");
        assert!(red[1] > 50 && red[1] < red[0], "skin {skin}: {red:?}");
        assert!(red[2] < 5, "skin {skin}: {red:?}");
        let at: Vec<Option<f32>> = rows.iter().map(|p| p.at).collect();
        assert_eq!(at, [Some(0.0), Some(0.5), Some(1.0)]);
    }
}

#[test]
fn one_camera_for_all_moments() {
    let (_d, file) = doors(&["Open"], false);
    let mut leaf = vec![];
    // The leaf is block 4 (`scenes::door`).
    for look_at in [None, Some("Leaf"), Some("#4")] {
        let mut req = clip("Open", &[0.0, 1.0]);
        req.look_at = look_at.map(String::from);
        let (_out, rows) = pictures(&file, &req);
        let [a, b] = [0, 1].map(|i| [GREEN, RED].map(|c| mask(&rows[i].out, c)));
        // Seen from the leaf's middle, the open leaf stands before a part of the post.
        let free = |i: &usize| !a[1][*i] && !b[1][*i];
        let post = (0..a[0].len()).filter(free).filter(|i| a[0][*i]);
        assert!(post.count() > 50, "{look_at:?}");
        let other = (0..a[0].len())
            .filter(free)
            .filter(|i| a[0][*i] != b[0][*i]);
        assert_eq!(other.count(), 0, "{look_at:?}");
        // It holds the whole clip, whichever moments are asked for.
        req.at = vec![0.0];
        let (_out, alone) = pictures(&file, &req);
        let same = std::fs::read(&alone[0].out).unwrap() == std::fs::read(&rows[0].out).unwrap();
        assert!(same, "{look_at:?}");
        leaf.push(share(&rows[0].out, RED));
    }
    assert!(leaf[1] > leaf[0] && leaf[1] == leaf[2], "{leaf:?}");
}

#[test]
fn names_have_the_clip_and_the_time() {
    let (_d, file) = doors(&["Open", "a/b:c"], false);
    let names =
        |req: &RenderRequest| -> Vec<String> { pictures(&file, req).1.iter().map(name).collect() };
    // Equal times are one picture.
    let all = names(&clip("Open", &[0.5, 1.0, 0.5, -0.0]));
    let want = ["0.5", "1", "0"].map(|t| format!("door_front_Open_{t}.png"));
    assert_eq!(all, want);
    assert_eq!(names(&clip("a/b:c", &[1.0])), ["door_front_a_b_c_1.png"]);
    // No time asked for: where the clip starts.
    let (_out, rows) = pictures(&file, &clip("Open", &[]));
    assert_eq!(
        (name(&rows[0]), rows[0].at),
        ("door_front_Open.png".into(), Some(0.0))
    );
}

#[test]
fn an_unknown_clip_names_the_clips() {
    let (d, file) = doors(&["Open", "Close"], false);
    put(d.path(), "meshes/still.nif", &scenes::door(&[], false));
    let still = d.path().join("meshes/still.nif");
    let why = |inputs: &[PathBuf], together: bool| {
        let req = RenderRequest {
            together,
            ..clip("Opne", &[])
        };
        let out = tempfile::tempdir().unwrap();
        let r = run(inputs, &req, out.path());
        match &r.rows[..] {
            [Row::Failed { why, .. }] => why.clone(),
            r => panic!("{r:?}"),
        }
    };
    let text = why(std::slice::from_ref(&file), false);
    assert!(
        text.contains("Opne") && text.contains("Open, Close"),
        "{text}"
    );
    assert!(why(std::slice::from_ref(&still), false).contains("no clips"));
    assert!(why(&[file, still], true).contains("Open, Close"));
}

/// The name counts without regard to case, a name twice is the first of them, and a part without the clip stays.
#[test]
fn a_clip_is_found_by_its_name() {
    let (d, file) = doors(&["Vanish", "OPEN", "Open", "Open"], false);
    let (_out, rows) = pictures(&file, &clip("Open", &[1.0]));
    assert!(share(&rows[0].out, RED) < 5);
    let twice = |p: &PictureRow| p.notes.iter().any(|n| n.contains("2 clips"));
    assert!(twice(&rows[0]), "{:?}", rows[0].notes);
    let (_out, rows) = pictures(&file, &clip("vanish", &[1.0]));
    assert!(share(&rows[0].out, RED) < 5 && !twice(&rows[0]));

    put(d.path(), "meshes/a/still.nif", &scenes::door(&[], false));
    let mut req = clip("Open", &[1.0]);
    req.together = true;
    let out = tempfile::tempdir().unwrap();
    let still = d.path().join("meshes/a/still.nif");
    let r = run(&[still, file], &req, out.path());
    let p = picture(&r.rows[0]);
    assert!(share(&p.out, RED) > 100, "{p:?}");
    let told = |n: &String| n.contains("still.nif") && n.contains("Open");
    assert!(p.notes.iter().any(told), "{p:?}");
}

#[test]
fn without_a_clip_nothing_changes() {
    let (_d, with) = doors(&["Open", "Vanish"], false);
    let (_e, without) = doors(&[], false);
    let [a, b] = [with, without].map(|f| {
        let (_out, rows) = pictures(&f, &small());
        assert_eq!(
            (name(&rows[0]), rows[0].at),
            ("door_front.png".into(), None)
        );
        std::fs::read(&rows[0].out).unwrap()
    });
    assert!(a == b);
}

#[test]
fn a_hidden_node_isnt_drawn() {
    let (_d, file) = doors(&["Vanish"], false);
    let (_out, rows) = pictures(&file, &clip("Vanish", &[0.0, 1.0]));
    let red = [0, 1].map(|i| share(&rows[i].out, RED));
    assert!(red[0] > 100 && red[1] == 0, "{red:?}");
    assert!(share(&rows[1].out, GREEN) > 50);
}

/// Gives a node of `file` a shape of wood, in place.
fn solid(file: &Path, node: &str, for_use: &str, shape: (&str, &str), from: Option<PathBuf>) {
    let req = CollisionRequest {
        node: node.into(),
        for_use: for_use.into(),
        shapes: vec![(shape.0.into(), shape.1.into())],
        materials: vec!["WOOD".into()],
        from,
        ..CollisionRequest::default()
    };
    let out = tempfile::tempdir().unwrap();
    let to = WriteTo {
        out: out.path().into(),
        ..WriteTo::default()
    };
    let mut rows = vec![];
    let done = collision(file, &req, &Lookup::default(), &to, &mut |r| rows.push(r));
    assert_eq!(done.unwrap().exit_code, 0, "{rows:?}");
    std::fs::copy(out.path().join(file.file_name().unwrap()), file).unwrap();
}

/// The door with a box around its leaf on the node that turns, and one around the post on the root.
fn solid_doors(leaf: &str) -> (tempfile::TempDir, PathBuf) {
    let (d, file) = doors(&["Open"], false);
    solid(&file, "Door", leaf, ("box", "Leaf"), None);
    solid(&file, "Root", "static", ("box", "Post"), None);
    (d, file)
}

/// How many pixels are more red than blue, and more blue than red, in the left half (0) and the right one (1).
fn tints(file: &str) -> [[usize; 2]; 2] {
    let image = image::open(file).unwrap().to_rgb8();
    let mut out = [[0; 2]; 2];
    for (x, _, p) in image.enumerate_pixels() {
        let [r, _, b] = p.0.map(i32::from);
        let side = usize::from(x >= image.width() / 2);
        out[0][side] += usize::from(r > b + 30);
        out[1][side] += usize::from(b > r + 30);
    }
    out
}

/// Note KW: what follows its node goes with the leaf, what stands still doesn't, or a door that blocks its own way
/// would look right.
#[test]
fn collision_goes_with_a_clip() {
    let with = |leaf: &str| {
        let (_d, file) = solid_doors(leaf);
        let mut req = clip("Open", &[0.0, 1.0]);
        req.collision = Some("only".into());
        let (_out, rows) = pictures(&file, &req);
        assert!(rows[0].missing_textures.is_empty());
        ([0, 1].map(|i| tints(&rows[i].out)), rows[0].notes.clone())
    };
    let ([shut, open], notes) = with("animated");
    let [orange, blue] = shut;
    assert!(orange[0] > 100 && orange[1] < 10, "{shut:?}");
    // Its edge may lie on the middle.
    assert!(blue[1] > 100 && blue[0] < 40, "{shut:?}");
    assert!(open[0][0] < 10, "{open:?}");
    assert!(open[1][1] > 100, "{open:?}");
    let told = "collision: 1 stands still (blue), 1 follows its node (orange)".to_string();
    assert!(notes.contains(&told), "{notes:?}");
    let ([shut, open], _) = with("static");
    assert!(shut[1][0] > 100 && shut == open, "{shut:?} {open:?}");
}

#[test]
fn collision_is_drawn_over_the_model_or_alone() {
    let (d, file) = solid_doors("animated");
    let all = |collision: Option<&str>| {
        let (_out, rows) = pictures(
            &file,
            &RenderRequest {
                collision: collision.map(String::from),
                ..small()
            },
        );
        (std::fs::read(&rows[0].out).unwrap(), rows[0].notes.clone())
    };
    let [bare, over, only] = [None, Some("over"), Some("Only")].map(all);
    assert!(bare.0 != over.0 && over.0 != only.0 && bare.0 != only.0);
    assert_eq!(bare.1, Vec::<String>::new());

    // The frame holds a body that reaches far past the model.
    put(d.path(), "meshes/one/door.nif", &scenes::door(&[], false));
    let one = d.path().join("meshes/one/door.nif");
    let corner = |i: usize| [0, 1, 2].map(|a| if i >> a & 1 == 1 { 40.0 } else { -40.0 });
    let big = npz::Array {
        name: "Big_v".into(),
        shape: vec![8, 3],
        data: npz::Data::F32((0..8).flat_map(corner).collect()),
    };
    let from = d.path().join("big.npz");
    std::fs::write(&from, npz::write(&[big]).unwrap()).unwrap();
    solid(&one, "Root", "static", ("box", "Big"), Some(from));
    let edge = |c: Option<&str>| {
        let req = RenderRequest {
            collision: c.map(String::from),
            ..small()
        };
        let (_out, rows) = pictures(&one, &req);
        let image = image::open(&rows[0].out).unwrap().to_rgb8();
        let (w, h) = image.dimensions();
        let rim = |x: u32, y: u32| x == 0 || y == 0 || x == w - 1 || y == h - 1;
        let blue = |p: &image::Rgb<u8>| i32::from(p.0[2]) > i32::from(p.0[0]) + 30;
        let all = image.enumerate_pixels().filter(|(_, _, p)| blue(p));
        let all: Vec<bool> = all.map(|(x, y, _)| rim(x, y)).collect();
        (all.len() > 500, all.contains(&true))
    };
    assert_eq!([edge(Some("over")), edge(Some("only"))], [(true, false); 2]);
}

#[test]
fn a_body_that_cant_be_read_is_not_counted() {
    let (_d, file) = solid_doors("animated");
    let mut b = std::fs::read(&file).unwrap();
    let h = nif::header::Header::parse(&b).unwrap();
    // The post's object: its body is no body.
    let object = (0..h.sizes.len()).rfind(|i| h.kind(*i) == b"bhkCollisionObject");
    let at = h.offsets()[object.unwrap()] + 6;
    b[at..at + 4].copy_from_slice(&0i32.to_le_bytes());
    std::fs::write(&file, b).unwrap();
    let mut req = small();
    req.collision = Some("over".into());
    let (_out, rows) = pictures(&file, &req);
    let told = [
        "collision: 1 follows its node (orange)",
        "collision: a NiNode",
    ];
    assert_eq!(rows[0].notes, told);
}

#[test]
fn a_file_without_collision_says_so() {
    let (_d, file) = doors(&[], false);
    let mut req = small();
    req.collision = Some("over".into());
    let (_out, rows) = pictures(&file, &req);
    assert!(rows[0].notes.contains(&"it has no collision".into()));
    assert!(share(&rows[0].out, RED) > 100);
    req.collision = Some("only".into());
    let out = tempfile::tempdir().unwrap();
    let r = run(std::slice::from_ref(&file), &req, out.path());
    match &r.rows[..] {
        [Row::Failed { why, .. }] => assert_eq!(why, "no collision to draw"),
        r => panic!("{r:?}"),
    }
    // Beside a file that has some, it is a part without.
    let (_e, solid) = solid_doors("animated");
    req.together = true;
    let r = run(&[file.clone(), solid], &req, out.path());
    assert_eq!(r.done.exit_code, 0, "{:?}", r.rows);
    assert!(tints(&picture(&r.rows[0]).out)[1][1] > 100);

    req.collision = Some("under".into());
    let to = WriteTo::default();
    let why = run_to(&[file], &req, &to).err().unwrap();
    assert_eq!(why.known, ["over", "only"]);
}

#[test]
fn a_time_needs_a_clip_and_is_a_number() {
    let (_d, file) = doors(&["Open"], false);
    let to = WriteTo::default();
    let refused = |req: RenderRequest| run_to(std::slice::from_ref(&file), &req, &to).err();
    let mut req = clip("Open", &[0.5]);
    req.clip = None;
    assert!(refused(req).unwrap().text.contains("--clip"));
    for bad in [f32::NAN, f32::INFINITY] {
        assert!(refused(clip("Open", &[bad])).is_some(), "{bad}");
    }
}

/// A skeleton: name, parent and x of each bone.
fn skeleton(bones: &[(&str, i16, f32)]) -> Vec<u8> {
    let bones: Vec<_> = bones.iter().map(|b| (b.0, b.1, at_x(b.2))).collect();
    let mut p = hkx::Pack::default();
    p.skeleton("NPC Root [Root]", &bones);
    p.bytes()
}

fn at_x(x: f32) -> [f32; 10] {
    let mut p = hkx::REST;
    p[0] = x;
    p
}

/// Two seconds in which the last of `bones`, each given by its x, goes a quarter about z.
fn quarter(bones: &[f32]) -> Vec<u8> {
    let mut places: Vec<[f32; 10]> = [bones, bones].concat().into_iter().map(at_x).collect();
    let half = std::f32::consts::FRAC_PI_4;
    let last = places.last_mut().unwrap();
    last[3..7].copy_from_slice(&[0.0, 0.0, half.sin(), half.cos()]);
    let mut p = hkx::Pack::default();
    let clip = p.plain(2.0, bones.len(), &places);
    p.binding(clip, &[], 0);
    p.bytes()
}

/// The door with a skin, a skeleton that has its bone, and a clip that opens it.
fn posed() -> (tempfile::TempDir, PathBuf, RenderRequest) {
    let (d, file) = doors(&[], true);
    let bones = [("NPC Root [Root]", -1, 0.0), ("door", 0, 10.0)];
    put(d.path(), "skeleton.hkx", &skeleton(&bones));
    put(d.path(), "open.hkx", &quarter(&[0.0, 10.0]));
    let req = RenderRequest {
        pose: Some(d.path().join("open.hkx")),
        skeleton: Some(d.path().join("skeleton.hkx")),
        ..small()
    };
    (d, file, req)
}

fn reds(rows: &[PictureRow]) -> Vec<usize> {
    rows.iter().map(|p| share(&p.out, RED)).collect()
}

/// The leaf left its place between the first two pictures: hardly a pixel of it is red in both.
fn gone(rows: &[PictureRow]) -> bool {
    let [a, b] = [0, 1].map(|i| mask(&rows[i].out, RED));
    let both = a.iter().zip(&b).filter(|(a, b)| **a && **b).count();
    let some = |m: &[bool]| m.iter().filter(|m| **m).count();
    some(&b) > 10 && both * 10 < some(&a)
}

fn noted(p: &PictureRow, words: &[&str]) -> bool {
    let has = |n: &String| words.iter().all(|w| n.contains(w));
    p.notes.iter().any(has)
}

/// Note KZ: the bones stand where the clip has them, and behind its end where it ends.
#[test]
fn a_pose_moves_the_bones_of_a_mesh() {
    let (_d, file, mut req) = posed();
    let (_out, still) = pictures(&file, &small());
    req.at = vec![0.0, 1.0, 2.0, 9.0];
    let (_out, rows) = pictures(&file, &req);
    let red = reds(&rows);
    assert!(red[0] > 100 && red[1] > 50 && red[1] < red[0], "{red:?}");
    assert!(red[2] < 5 && red[3] == red[2], "{red:?}");
    let names: Vec<String> = rows.iter().map(name).collect();
    let want = ["0", "1", "2", "9"].map(|t| format!("door_front_open_{t}.png"));
    assert_eq!(names, want);
    assert!(noted(
        &rows[0],
        &["2.000 s", "2 frames", "2 tracks", "2 bones"]
    ));
    // The place at rest, drawn by the camera of the whole clip: its size alone differs.
    let green = [&still[0], &rows[0]].map(|p| share(&p.out, GREEN));
    assert!(green[0] > 100 && green[1] > 100, "{green:?}");
    // Without a time, the start.
    req.at.clear();
    let (_out, rows) = pictures(&file, &req);
    assert_eq!(
        (name(&rows[0]), rows[0].at),
        ("door_front_open.png".into(), Some(0.0))
    );
}

/// `file` as a mesh with an animation of its own, as a bow is; `project` is its behaviour graph's.
fn behaved(file: &Path, project: &str) {
    let bytes = std::fs::read(file).unwrap();
    let mut doc = nif::write::NifDoc::open(&bytes).unwrap();
    let name = doc.string(b"BGED").unwrap();
    let path = doc.string(project.as_bytes()).unwrap();
    let body = builder::W::default().i32(name).i32(path).u8(0).0;
    doc.append(b"BSBehaviorGraphExtraData", body).unwrap();
    std::fs::write(file, doc.bytes()).unwrap();
}

const BOW: &str = "Weapons\\BowProject.hkx";

/// Its nodes hang as the mesh has them, as in the game, unless the skeleton is an actor's: then as the skeleton has
/// them, as for a mesh without such an animation. Many worn meshes have one for a glow alone.
#[test]
fn a_mesh_with_its_own_animation_keeps_its_tree() {
    for (root, project, keeps) in [
        ("Bow_Mid", BOW, true),
        ("NPC Root [Root]", BOW, false),
        ("Bow_Mid", "AuxBones\\Tail.hkx", false),
    ] {
        let (d, file, mut req) = posed();
        req.at = vec![0.0, 2.0];
        // The door hangs on "Base" in the skeleton and on the root in the mesh; the clip turns "Base".
        let bones = [(root, -1, 0.0), ("Base", 0, 0.0), ("door", 1, 10.0)];
        put(d.path(), "skeleton.hkx", &skeleton(&bones));
        let mut places = [at_x(0.0), at_x(0.0), at_x(10.0)].repeat(2);
        let half = std::f32::consts::FRAC_PI_4;
        places[4][3..7].copy_from_slice(&[0.0, 0.0, half.sin(), half.cos()]);
        let mut p = hkx::Pack::default();
        let clip = p.plain(2.0, 3, &places);
        p.binding(clip, &[], 0);
        put(d.path(), "open.hkx", &p.bytes());
        let (_out, rows) = pictures(&file, &req);
        assert!(gone(&rows), "{:?}", reds(&rows));

        behaved(&file, project);
        let (_out, rows) = pictures(&file, &req);
        let red = reds(&rows);
        let told = noted(&rows[0], &["animation of its own"]);
        if !keeps {
            assert!(gone(&rows) && !told, "{root} {project}: {red:?}");
            continue;
        }
        assert!(red[0] > 100 && red[1] == red[0] && told, "{red:?}");
        // The bone's own track still moves it.
        let bones = [(root, -1, 0.0), ("door", 0, 10.0)];
        put(d.path(), "skeleton.hkx", &skeleton(&bones));
        put(d.path(), "open.hkx", &quarter(&[0.0, 10.0]));
        let (_out, rows) = pictures(&file, &req);
        // Edge on to the camera.
        let red = reds(&rows);
        assert!(red[0] > 100 && red[1] < 5, "{red:?}");
    }
}

/// In a kept tree the root stays where it is, what the skeleton's .nif alone has keeps the mesh's place, and a bone
/// that the skeleton lacks is as in the game.
#[test]
fn a_kept_tree_takes_only_what_the_game_writes() {
    let (d, file, mut req) = posed();
    behaved(&file, BOW);
    req.at = vec![0.0, 2.0];
    // The clip turns the bone that has the root's name. "Door" is in the skeleton's .nif alone, 5 to the side.
    put(d.path(), "skeleton.hkx", &skeleton(&[("Root", -1, 0.0)]));
    put(d.path(), "open.hkx", &quarter(&[0.0]));
    let (_out, alone) = pictures(&file, &req);
    let red = reds(&alone);
    assert!(red[0] > 100 && red[1] == red[0], "{red:?}");
    assert!(
        !alone[0].notes.iter().any(|n| n.contains("at rest")),
        "{:?}",
        alone[0].notes
    );
    put(d.path(), "skeleton.nif", &nif_skeleton());
    let (_out, beside) = pictures(&file, &req);
    assert!(mask(&beside[0].out, RED) == mask(&alone[0].out, RED));
    std::fs::remove_file(d.path().join("skeleton.nif")).unwrap();

    // The door has no bone above it that the skeleton knows: it is at rest, in the game too.
    let other = nif::nodes::NewNode {
        kind: "NiNode",
        name: b"Other",
        under: b"",
        at: [0.0; 3],
        holds: &[],
    };
    let more = nif::nodes::add_node(&scenes::door(&[], true), &other).unwrap();
    std::fs::write(&file, more.bytes).unwrap();
    put(d.path(), "skeleton.hkx", &skeleton(&[("Other", -1, 0.0)]));
    let at_rest = |file: &Path| noted(&pictures(file, &req).1[0], &["at rest", "Door"]);
    assert!(at_rest(&file));
    behaved(&file, BOW);
    assert!(!at_rest(&file));
}
/// A clip that moves nothing changes no pixel.
#[test]
fn a_pose_at_rest_is_todays_picture() {
    let (d, file, req) = posed();
    let mut p = hkx::Pack::default();
    let clip = p.plain(1.0, 2, &[at_x(0.0), at_x(10.0)]);
    p.binding(clip, &[], 0);
    put(d.path(), "open.hkx", &p.bytes());
    let [a, b] = [&small(), &req].map(|r| {
        let (_out, rows) = pictures(&file, r);
        image::open(&rows[0].out).unwrap().to_rgb8()
    });
    let off = a.pixels().zip(b.pixels());
    let off = off.filter(|(a, b)| a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 8));
    assert!(off.count() < 30);
}

#[test]
fn a_bone_the_skeleton_lacks_is_named() {
    let (d, file, mut req) = posed();
    req.at = vec![0.0, 2.0];
    // The door is not in it. The mesh's root is, and takes the door along.
    let put_bone = |name: &str| {
        put(d.path(), "skeleton.hkx", &skeleton(&[(name, -1, 0.0)]));
        put(d.path(), "open.hkx", &quarter(&[0.0]));
    };
    put_bone("Root");
    let (_out, rows) = pictures(&file, &req);
    let red = reds(&rows);
    assert!(red[0] > 100 && gone(&rows), "{red:?}");
    assert!(
        noted(&rows[0], &["with the bone above", "Door"]),
        "{:?}",
        rows[0].notes
    );
    // Another node of the mesh is.
    let more = nif::nodes::NewNode {
        kind: "NiNode",
        name: b"Other",
        under: b"",
        at: [0.0; 3],
        holds: &[],
    };
    let more = nif::nodes::add_node(&scenes::door(&[], true), &more).unwrap();
    std::fs::write(&file, more.bytes).unwrap();
    put_bone("Other");
    let (_out, rows) = pictures(&file, &req);
    let red = reds(&rows);
    assert!(red[0] > 100 && red[1] == red[0], "{red:?}");
    assert!(noted(&rows[0], &["at rest", "Door"]), "{:?}", rows[0].notes);
    // Nothing is: another creature's.
    put_bone("Tail");
    let out = tempfile::tempdir().unwrap();
    let r = run(std::slice::from_ref(&file), &req, out.path());
    let Row::Failed { why, .. } = &r.rows[0] else {
        panic!("{:?}", r.rows);
    };
    assert!(why.contains("none of the bones of skeleton.hkx"), "{why}");
}

/// The scene, "Base" 5 to the side below it, and "Door" 5 further.
fn nif_skeleton() -> Vec<u8> {
    chain(["Scene", "BASE", "Door"])
}

fn chain(names: [&str; 3]) -> Vec<u8> {
    let mut n = builder::Nif::new(100);
    let names = names.map(|s| if s.is_empty() { -1 } else { n.string(s) });
    let turn = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    for (i, x) in [0.0, 5.0, 5.0].into_iter().enumerate() {
        let w = scenes::net(names[i]).u32(14).fs(&[x, 0.0, 0.0]).fs(&turn);
        let w = w.f(1.0).i32(-1).u32(u32::from(i < 2));
        let w = if i < 2 { w.i32(i as i32 + 1) } else { w };
        n.block("NiNode", w.u32(0).0);
    }
    n.roots = vec![0];
    n.bytes()
}

/// Mods add bones to the .nif alone. What both have is where the .hkx says.
#[test]
fn a_nif_skeleton_beside_it_is_used() {
    let (d, file, mut req) = posed();
    req.at = vec![0.0, 2.0];
    put(d.path(), "skeleton.hkx", &skeleton(&[("Base", -1, 5.0)]));
    put(d.path(), "open.hkx", &quarter(&[5.0]));
    put(d.path(), "skeleton.nif", &nif_skeleton());
    let (_out, rows) = pictures(&file, &req);
    let red = reds(&rows);
    assert!(red[0] > 100 && gone(&rows), "{red:?}");
    assert!(
        noted(&rows[0], &["skeleton.nif", "1 more"]),
        "{:?}",
        rows[0].notes
    );
    assert!(!rows[0].notes.iter().any(|n| n.contains("Door")));
    put(d.path(), "skeleton.nif", b"nothing");
    let e = run_to(&[file], &req, &WriteTo::default()).err().unwrap();
    assert!(e.text.contains("skeleton.nif"), "{}", e.text);
}

/// Where the leaf is although something stands in the way: a node above its bone, a bone of the skeleton that is there
/// twice, nodes without a name, a place that is no number.
#[test]
fn a_bone_stands_where_the_skeleton_says() {
    let (d, file, mut req) = posed();
    let root = "NPC Root [Root]";
    let still = |req: &RenderRequest| {
        let (_out, rows) = pictures(&file, req);
        (mask(&rows[0].out, RED), rows[0].notes.clone())
    };
    let want = still(&req).0;
    assert!(want.iter().filter(|m| **m).count() > 100);
    let above = nif::nodes::NewNode {
        kind: "NiNode",
        name: b"Hinge",
        under: b"",
        at: [6.0, 0.0, 0.0],
        holds: &[b"Door"],
    };
    let above = nif::nodes::add_node(&scenes::door(&[], true), &above).unwrap();
    std::fs::write(&file, above.bytes).unwrap();
    assert!(still(&req).0 == want, "a node above");
    std::fs::write(&file, scenes::door(&[], true)).unwrap();

    let twice = [(root, -1, 0.0), ("Door", 0, 10.0), ("door", 0, 90.0)];
    put(d.path(), "skeleton.hkx", &skeleton(&twice));
    assert!(still(&req).0 == want, "twice");

    // The root of the .nif is the scene; two bones without a name are two.
    let nameless = chain(["", "", ""]);
    put(
        d.path(),
        "skeleton.hkx",
        &skeleton(&[(root, -1, 0.0), ("Door", 0, 10.0)]),
    );
    put(d.path(), "skeleton.nif", &nameless);
    let (now, notes) = still(&req);
    assert!(now == want && notes[0].contains("2 more"), "{notes:?}");
    std::fs::remove_file(d.path().join("skeleton.nif")).unwrap();

    // The camera holds a clip that moves nothing.
    let hold = |door: [f32; 10]| {
        let mut p = hkx::Pack::default();
        let clip = p.plain(1.0, 2, &[at_x(0.0), door]);
        p.binding(clip, &[], 0);
        put(d.path(), "open.hkx", &p.bytes());
    };
    hold(at_x(10.0));
    req.at = vec![0.0, 1.0];
    let want = still(&req).0;
    let mut nowhere = at_x(0.0);
    nowhere[4] = f32::NAN;
    hold(nowhere);
    let (now, notes) = still(&req);
    assert!(now == want, "no number");
    let told: Vec<_> = notes.iter().filter(|n| n.contains("no number")).collect();
    assert!(told.len() == 1 && told[0].ends_with(": Door"), "{notes:?}");
}

/// Both files, and the .nif that belongs to them, from an archive by its name and from the load order.
#[test]
fn a_pose_in_an_archive() {
    let (d, file, mut req) = posed();
    req.at = vec![0.0, 2.0];
    let (hkx, clip) = (skeleton(&[("Base", -1, 5.0)]), quarter(&[5.0]));
    let archive = bsa(&[
        ("meshes\\actors\\x", "Skeleton.hkx", &hkx),
        ("meshes\\actors\\x", "Skeleton.nif", &nif_skeleton()),
        ("meshes\\actors\\x", "run.hkx", &clip),
    ]);
    put(d.path(), "Mod.bsa", &archive);
    let ran = |req: &RenderRequest| {
        let (_out, rows) = pictures(&file, req);
        assert_eq!(name(&rows[0]), "door_front_run_0.png");
        let red = reds(&rows);
        assert!(red[0] > 100 && gone(&rows), "{red:?}");
        assert!(noted(&rows[0], &["1 more"]), "{:?}", rows[0].notes);
    };
    let at = |folder: &str, name: &str| Some(PathBuf::from(folder).join(name));
    let inside = d.path().join("Mod.bsa/meshes/actors/x");
    let inside = inside.to_str().unwrap();
    req.pose = at(inside, "run.hkx");
    req.skeleton = at(inside, "skeleton.hkx");
    ran(&req);

    // The .nif is in a higher mod than the .hkx, whose own is never read.
    let data = tempfile::tempdir().unwrap();
    put(data.path(), "b/meshes/actors/x/skeleton.hkx", &hkx);
    put(data.path(), "b/meshes/actors/x/run.hkx", &clip);
    put(data.path(), "b/meshes/actors/x/skeleton.nif", b"nothing");
    put(
        data.path(),
        "a/meshes/actors/x/skeleton.nif",
        &nif_skeleton(),
    );
    req.lookup.data = vec![data.path().join("a"), data.path().join("b")];
    req.lookup.data.push(d.path().into());
    req.pose = at("meshes/actors/x", "run.hkx");
    req.skeleton = at("meshes/actors/x", "skeleton.hkx");
    ran(&req);
}

/// A chain whose last node has the first one as its child, longer than any that is followed.
const RING: usize = 300;

fn ends<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (say, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || say.send(f()));
    let long = std::time::Duration::from_secs(100);
    heard.recv_timeout(long).expect("it has no end")
}

#[test]
fn nodes_in_a_ring_have_an_end() {
    let (d, file, mut req) = posed();
    req.at = vec![0.0, 2.0];
    let mut n = builder::Nif::new(100);
    let name = n.string("Loop");
    let node = |child: Option<usize>| {
        let children: Vec<i32> = child.iter().map(|c| *c as i32).collect();
        scenes::node(name, &[], &children)
    };
    n.block("NiNode", node(None));
    for i in 1..=RING {
        n.block("NiNode", node(Some(i % RING + 1)));
    }
    put(d.path(), "skeleton.nif", &n.bytes());
    let (path, asked) = (file.clone(), req.clone());
    let red = ends(move || reds(&pictures(&path, &asked).1));
    assert!(red[0] > 100, "{red:?}");
    std::fs::remove_file(d.path().join("skeleton.nif")).unwrap();

    // Now the mesh: its bone hangs in the ring, and the skeleton has none of its nodes but one.
    let mut b = scenes::door(&[], true);
    let mut add = |name: &str, under: &[u8], holds: &[&[u8]]| {
        let node = nif::nodes::NewNode {
            kind: "NiNode",
            name: name.as_bytes(),
            under,
            at: [0.0; 3],
            holds,
        };
        b = nif::nodes::add_node(&b, &node).unwrap().bytes;
        nif::header::Header::parse(&b).unwrap().sizes.len() as i32 - 1
    };
    add("Other", b"", &[]);
    let inner = add("Inner", b"Door", &[]);
    let mut last = "Door".to_string();
    let mut top = 0;
    for i in 0..RING {
        let name = format!("N{i}");
        top = add(&name, b"", &[last.as_bytes()]);
        last = name;
    }
    let h = nif::header::Header::parse(&b).unwrap();
    for (block, was, now) in [(0, top, -1), (1, inner, top)] {
        let own = h.offsets()[block]..h.offsets()[block] + h.sizes[block] as usize;
        let at = own
            .clone()
            .rfind(|i| b[*i..].starts_with(&was.to_le_bytes()));
        let at = at.unwrap();
        b[at..at + 4].copy_from_slice(&now.to_le_bytes());
    }
    std::fs::write(&file, b).unwrap();
    put(d.path(), "skeleton.hkx", &skeleton(&[("Other", -1, 0.0)]));
    put(d.path(), "open.hkx", &quarter(&[0.0]));
    let notes = ends(move || pictures(&file, &req).1.remove(0).notes);
    assert!(notes.iter().any(|n| n.contains("at rest")), "{notes:?}");
}

/// One track for the root of [`posed`]'s skeleton, by `make`, made for the skeleton `of`.
fn one_track(of: &str, make: impl FnOnce(&mut hkx::Pack) -> usize) -> Vec<u8> {
    let mut p = hkx::Pack::default();
    let clip = make(&mut p);
    let b = p.binding(clip, &[], 0);
    p.string(b + 16, of);
    p.bytes()
}

/// What the picture may not show as the game does is told: a clip of another skeleton, a length that doesn't fit the
/// frames, the way over the ground, a bone of the skeleton without a place.
#[test]
fn a_pose_tells_what_may_be_wrong() {
    let (d, file, req) = posed();
    let notes = || pictures(&file, &req).1.remove(0).notes;
    let has = |all: &[String], words: &[&str]| {
        let has = |n: &&String| words.iter().all(|w| n.contains(w));
        all.iter().filter(has).count()
    };
    let other = ["TailExport01", "NPC Root [Root]"];
    let long = ["8.333 s", "4.000 s"];
    let ground = ["over the ground"];
    let quiet = notes();
    for words in [&other[..], &long, &ground, &["no place"], &["was made for"]] {
        assert_eq!(has(&quiet, words), 0, "{quiet:?}");
    }
    // Another name, but a track for each bone, as a vanilla bow's clips have on their own skeleton: it fits.
    let whole = one_track("exp_Root", |p| p.plain(2.0, 2, &[at_x(0.0), at_x(10.0)]));
    put(d.path(), "open.hkx", &whole);
    let all = notes();
    assert_eq!(has(&all, &["was made for"]), 0, "{all:?}");
    let spline = |of: &str, held: f32, moves: bool| {
        one_track(of, move |p| {
            let mut b = hkx::Block::default();
            b.track([0, 0, 0, 0], &[]);
            let at = p.spline(4.0, 1, 251, 256, &[b.bytes()]);
            p.put(at + 80, &(held / 250.0).to_le_bytes());
            if moves {
                p.way(at, &[[0.0; 4], [0.0, 90.0, 0.0, 0.0]]);
            }
            at
        })
    };
    put(
        d.path(),
        "open.hkx",
        &spline("TailExport01", 250.0 / 30.0, true),
    );
    let all = notes();
    for words in [&other[..], &ground] {
        assert_eq!(has(&all, words), 1, "{all:?}");
    }
    // The frames' own time, 8.333 s here, is not the clip's: Havok spreads them over the length too (Note KZ4).
    assert_eq!(has(&all, &long), 0, "{all:?}");
    put(
        d.path(),
        "open.hkx",
        &spline("npc root [ROOT]", 4.01, false),
    );
    let all = notes();
    assert_eq!((has(&all, &["4.0"]), has(&all, &ground)), (1, 0), "{all:?}");
    assert_eq!(has(&all, &["was made for"]), 0, "{all:?}");

    let mut nowhere = at_x(10.0);
    nowhere[0] = f32::NAN;
    let mut p = hkx::Pack::default();
    let bones = [("NPC Root [Root]", -1, at_x(0.0)), ("door", 0, nowhere)];
    p.skeleton("NPC Root [Root]", &bones);
    put(d.path(), "skeleton.hkx", &p.bytes());
    let all = notes();
    assert_eq!(has(&all, &["no place", ": door"]), 1, "{all:?}");
}

/// Each time of `--at` is looked at.
#[test]
fn a_place_that_is_none_later_is_told_too() {
    let (d, file, mut req) = posed();
    let mut nowhere = at_x(10.0);
    nowhere[4] = f32::NAN;
    let mut p = hkx::Pack::default();
    let places = [at_x(0.0), at_x(10.0), at_x(0.0), nowhere];
    let clip = p.plain(1.0, 2, &places);
    p.binding(clip, &[], 0);
    put(d.path(), "open.hkx", &p.bytes());
    let told = |req: &RenderRequest| noted(&pictures(&file, req).1[0], &["no number", ": door"]);
    req.at = vec![0.0, 1.0];
    assert!(told(&req));
    req.at = vec![0.0];
    assert!(!told(&req));
}

/// What stays at rest beside a body that moves is named: another part without its bones, and a skin of too many bones.
#[test]
fn what_a_pose_leaves_at_rest_is_told() {
    let (d, file, mut req) = posed();
    put(d.path(), "meshes/a/cup.nif", &mesh());
    req.together = true;
    let out = tempfile::tempdir().unwrap();
    let cup = d.path().join("meshes/a/cup.nif");
    let r = run(&[file.clone(), cup], &req, out.path());
    let p = picture(&r.rows[0]);
    assert!(noted(p, &["cup.nif", "none of the bones"]), "{p:?}");
    let mine = |n: &&String| n.contains("none of the bones");
    assert_eq!(p.notes.iter().filter(mine).count(), 1, "{p:?}");

    req.together = false;
    std::fs::write(&file, scenes::door_on(&[], 81)).unwrap();
    let (_out, rows) = pictures(&file, &req);
    assert!(noted(&rows[0], &["more than 80 bones"]), "{rows:?}");
}

/// An archive of the load order that can't be read may hold the .nif of a skeleton below `meshes`, and of no other.
#[test]
fn a_loose_skeleton_needs_no_archive() {
    let (d, file, mut req) = posed();
    let m = instance_fixture("+A\n");
    put(m.path(), "Game/Data/Skyrim - Textures1.bsa", b"BSA\0 cut");
    req.lookup = mo2(m.path());
    let to = tempfile::tempdir().unwrap();
    let r = run(std::slice::from_ref(&file), &req, to.path());
    let p = picture(&r.rows[0]);
    assert!(noted(p, &["2 tracks for the 2 bones"]), "{p:?}");
    let bones = [("NPC Root [Root]", -1, 0.0), ("door", 0, 10.0)];
    put(d.path(), "Meshes/x/skeleton.hkx", &skeleton(&bones));
    req.skeleton = Some(d.path().join("Meshes/x/skeleton.hkx"));
    let e = run_to(&[file], &req, &WriteTo::default()).err().unwrap();
    assert!(e.text.contains("Textures1.bsa"), "{}", e.text);
}

#[test]
fn one_camera_for_a_whole_pose() {
    let (_d, file, mut req) = posed();
    req.at = vec![0.0, 2.0];
    let (_out, both) = pictures(&file, &req);
    req.at = vec![0.0];
    let (_out, alone) = pictures(&file, &req);
    let [a, b] = [&both[0], &alone[0]].map(|p| std::fs::read(&p.out).unwrap());
    assert!(a == b);
}

#[test]
fn a_pose_that_cannot_work_is_refused() {
    let (d, file, req) = posed();
    let why = |f: &dyn Fn(&mut RenderRequest)| {
        let mut req = req.clone();
        f(&mut req);
        match run_to(std::slice::from_ref(&file), &req, &WriteTo::default()) {
            Err(e) => e.text,
            Ok(r) => panic!("{:?}", r.rows),
        }
    };
    let has = |text: String, words: &[&str]| {
        assert!(words.iter().all(|w| text.contains(w)), "{text}");
    };
    has(why(&|r| r.skeleton = None), &["--pose", "--skeleton"]);
    has(why(&|r| r.pose = None), &["--pose", "--skeleton"]);
    has(
        why(&|r| r.clip = Some("Open".into())),
        &["--clip", "--pose"],
    );
    has(
        why(&|r| r.pose = Some(d.path().join("none.hkx"))),
        &["none.hkx"],
    );
    has(
        why(&|r| r.pose = Some("meshes/none.hkx".into())),
        &["none.hkx", "--mo2"],
    );
    has(why(&|r| r.pose = Some(d.path().into())), &["folder"]);
    has(
        why(&|r| r.pose.clone_from(&r.skeleton)),
        &["skeleton.hkx", "no clip"],
    );
    has(
        why(&|r| r.skeleton.clone_from(&r.pose)),
        &["open.hkx", "no skeleton"],
    );
    has(
        why(&|r| r.skeleton = Some(file.clone())),
        &["door.nif", ".hkx"],
    );
    put(d.path(), "x.hkx", b"<?xml version=\"1.0\"?>");
    has(
        why(&|r| r.pose = Some(d.path().join("x.hkx"))),
        &["x.hkx", "hkxc"],
    );
    let mut p = hkx::Pack::default();
    let two = p.plain(1.0, 1, &[at_x(0.0)]);
    let b = p.binding(two, &[], 0);
    p.string(b + 16, "PairedRoot");
    put(d.path(), "x.hkx", &p.bytes());
    has(
        why(&|r| r.pose = Some(d.path().join("x.hkx"))),
        &["x.hkx", "two actors"],
    );
    // A clip of a creature with more bones.
    put(d.path(), "x.hkx", &quarter(&[0.0, 1.0, 2.0]));
    has(
        why(&|r| r.pose = Some(d.path().join("x.hkx"))),
        &["3 tracks", "2 bones"],
    );
    put(d.path(), "Mod.bsa", &bsa(&[("meshes", "a.hkx", b"")]));
    has(
        why(&|r| r.pose = Some(d.path().join("Mod.bsa/meshes/b.hkx"))),
        &["b.hkx"],
    );
    has(
        why(&|r| r.pose = Some(d.path().join("Mod.bsa"))),
        &["archive"],
    );
}

/// Note KS: a mesh in an archive finds its textures loose beside the archive, in it, and in the one that belongs to it.
#[test]
fn a_packed_mesh_finds_its_textures() {
    let d = tempfile::tempdir().unwrap();
    let nif = mesh();
    let archive = bsa(&[
        ("meshes\\a", "Two.nif", &nif),
        ("textures", "white.dds", &dds(GREEN)),
    ]);
    put(d.path(), "Mod.bsa", &archive);
    let other = [
        ("textures", "gray.dds", &dds(BLUE)[..]),
        ("textures", "white.dds", &dds(YELLOW)),
    ];
    put(d.path(), "Mod - Textures.bsa", &bsa(&other));
    let input = [d.path().join("Mod.bsa/meshes/a/two.nif")];
    let colours = || {
        let out = tempfile::tempdir().unwrap();
        let r = run(&input, &small(), out.path());
        assert_eq!(r.done.exit_code, 0, "{:?}", r.rows);
        let p = picture(&r.rows[0]);
        assert_eq!(Path::new(&p.out), out.path().join("meshes/a/Two_front.png"));
        [RED, GREEN, BLUE, YELLOW].map(|c| share(&p.out, c) > 100)
    };
    assert_eq!(colours(), [false, true, true, false]);
    put(d.path(), "textures/white.dds", &dds(RED));
    assert_eq!(colours(), [true, false, true, false]);
    // What isn't there may be in the load order.
    std::fs::remove_file(d.path().join("Mod - Textures.bsa")).unwrap();
    let out = tempfile::tempdir().unwrap();
    let r = run(&input, &small(), out.path());
    let told = &picture(&r.rows[0]).problems;
    assert!(told.iter().any(|p| p.contains("--mo2")), "{told:?}");
}

/// Real meshes, for a look by eye. `SDC_RENDER` is a JSON object: `inputs`, `out`, and any of `data`, `mo2`, `views`,
/// `clip`, `pose`, `skeleton`, `at`, `hdri`, `look_at`, `together`, `show`, `size`, `recursive`. Reads the inputs alone; the rows go to `<out>/rows.json`.
#[test]
#[ignore = "needs SDC_RENDER"]
fn render_real_meshes() {
    let v: serde_json::Value = serde_json::from_str(&std::env::var("SDC_RENDER").unwrap()).unwrap();
    let text = |k: &str| v[k].as_str().map(String::from);
    let list = |k: &str| -> Vec<String> {
        let all = v[k].as_array().into_iter().flatten();
        all.map(|x| x.as_str().unwrap().into()).collect()
    };
    let paths = |k: &str| -> Vec<PathBuf> { list(k).into_iter().map(PathBuf::from).collect() };
    let req = RenderRequest {
        views: list("views"),
        look_at: text("look_at"),
        clip: text("clip"),
        pose: text("pose").map(PathBuf::from),
        skeleton: text("skeleton").map(PathBuf::from),
        at: v["at"].as_array().map_or(vec![], |all| {
            all.iter().map(|t| t.as_f64().unwrap() as f32).collect()
        }),
        together: v["together"] == true,
        lookup: Lookup {
            data: paths("data"),
            mo2: text("mo2").map(PathBuf::from),
            profile: text("profile"),
        },
        hdri: text("hdri").map(PathBuf::from),
        show: text("show"),
        collision: text("collision"),
        size: text("size"),
        ..RenderRequest {
            cache: small().cache,
            ..RenderRequest::default()
        }
    };
    let to = WriteTo {
        out: text("out").unwrap().into(),
        overwrite: true,
        ..WriteTo::default()
    };
    let start = std::time::Instant::now();
    let mut rows = vec![];
    let recursive = v["recursive"] == true;
    let cancel = CancelToken::default();
    let done = render(&paths("inputs"), recursive, &req, &to, &cancel, &mut |r| {
        rows.push(r)
    });
    println!("{done:?} in {:?}", start.elapsed());
    std::fs::write(
        to.out.join("rows.json"),
        serde_json::to_vec_pretty(&rows).unwrap(),
    )
    .unwrap();
}

/// Note KP: a mesh of heat haze alone fails with the note that says why.
#[test]
fn a_mesh_of_heat_haze_says_why_it_is_empty() {
    let mut b = scenes::heel_tri([0.0, 0.0, 5.0], 0.0);
    let at = nif::header::Header::parse(&b).unwrap().offsets[2] + 16;
    b[at..at + 4].copy_from_slice(&(1u32 << 15).to_le_bytes());
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "meshes/haze.nif", &b);
    let out = tempfile::tempdir().unwrap();
    let r = run(&[d.path().join("meshes/haze.nif")], &small(), out.path());
    let Row::Failed { why, .. } = &r.rows[0] else {
        panic!("{:?}", r.rows);
    };
    assert!(
        why.contains("Shoe: not drawn") && why.contains("heat haze"),
        "{why}"
    );
}

/// The door, whose leaf has a vertex that is no number.
fn broken_leaf() -> Vec<u8> {
    let mut b = scenes::door(&[], false);
    let triangles: Vec<u8> = [0u16, 1, 2, 0, 2, 1]
        .iter()
        .flat_map(|i| i.to_le_bytes())
        .collect();
    // The leaf's are the second in the file, and three vertices of 16 bytes stand before them.
    let at = b.windows(12).rposition(|w| w == triangles).unwrap();
    b[at - 48..at - 44].copy_from_slice(&f32::NAN.to_le_bytes());
    b
}

/// `door` with its "Door" and "Post", in this order, below a switch node that shows child `index`.
fn switched(door: &[u8], index: u32) -> Vec<u8> {
    let switch = nif::nodes::NewNode {
        kind: "NiSwitchNode",
        name: b"Switch",
        under: b"",
        at: [0.0; 3],
        holds: &[b"Door", b"Post"],
    };
    let mut b = nif::nodes::add_node(door, &switch).unwrap().bytes;
    // Its index is the last number of the last block, before the footer's two.
    let at = b.len() - 12;
    b[at..at + 4].copy_from_slice(&index.to_le_bytes());
    b
}

#[test]
fn a_broken_part_that_a_switch_does_not_show_fails_no_file() {
    let (_d, file) = doors(&[], false);
    let showing = |index: u32| {
        std::fs::write(&file, switched(&broken_leaf(), index)).unwrap();
        let out = tempfile::tempdir().unwrap();
        run(std::slice::from_ref(&file), &small(), out.path())
    };
    // The leaf is below "Door", the first of the two.
    let r = showing(1);
    let p = picture(&r.rows[0]);
    assert_eq!((r.done.failed, p.problems.len()), (0, 0), "{p:?}");
    assert!(noted(p, &["Leaf", "switch"]), "{p:?}");
    // Shown, it is all there is to draw: "Post" is the other child.
    let r = showing(0);
    let Row::Failed { why, .. } = &r.rows[0] else {
        panic!("{:?}", r.rows);
    };
    assert!(why.contains("Leaf"), "{why}");
}

#[test]
fn what_a_switch_does_not_show_is_not_drawn() {
    let (d, file) = doors(&[], false);
    // The leaf's texture is not there.
    std::fs::remove_file(d.path().join("textures/red.dds")).unwrap();
    let showing = |index: u32| {
        std::fs::write(&file, switched(&scenes::door(&[], false), index)).unwrap();
        let out = tempfile::tempdir().unwrap();
        let r = run(std::slice::from_ref(&file), &small(), out.path());
        let p = picture(&r.rows[0]).clone();
        let seen = [MAGENTA, GREEN].map(|c| share(&p.out, c) > 50);
        (r.done.failed, seen, p)
    };
    let (failed, seen, p) = showing(0);
    assert_eq!((failed, seen[0]), (1, true), "{p:?}");
    let (failed, seen, p) = showing(1);
    assert_eq!((failed, seen), (0, [false, true]), "{p:?}");
    let told = |n: &&String| n.contains("switch") && n.contains("Leaf");
    assert_eq!(p.notes.iter().filter(told).count(), 1, "{p:?}");
    // An index past the children shows none of them: nothing is left to draw.
    std::fs::write(&file, switched(&scenes::door(&[], false), 7)).unwrap();
    let out = tempfile::tempdir().unwrap();
    let r = run(std::slice::from_ref(&file), &small(), out.path());
    let Row::Failed { why, .. } = &r.rows[0] else {
        panic!("{:?}", r.rows);
    };
    assert!(why.contains("switch"), "{why}");
}

fn hidden(hide: &[&str]) -> RenderRequest {
    RenderRequest {
        hide: hide.iter().map(|h| h.to_string()).collect(),
        ..small()
    }
}

#[test]
fn a_hidden_shape_is_not_drawn() {
    let (_d, file) = doors(&[], false);
    let colours = |hide: &[&str]| {
        let (_out, rows) = pictures(&file, &hidden(hide));
        [RED, GREEN].map(|c| share(&rows[0].out, c) > 50)
    };
    assert_eq!(colours(&[]), [true, true]);
    assert_eq!(colours(&["Post"]), [true, false]);
    assert_eq!(colours(&["#4"]), [false, true]);
    let why = |hide: &[&str]| {
        let out = tempfile::tempdir().unwrap();
        let r = run(std::slice::from_ref(&file), &hidden(hide), out.path());
        match &r.rows[0] {
            Row::Failed { why, .. } => why.clone(),
            row => panic!("{row:?}"),
        }
    };
    let e = why(&["Post", "Scabbard"]);
    assert!(
        e.contains("no shape Scabbard to hide") && e.contains("Leaf"),
        "{e}"
    );
    assert!(why(&["Post", "Leaf"]).contains("no shape to draw"));
    // What is left out fails nothing either.
    std::fs::write(&file, broken_leaf()).unwrap();
    assert_eq!(colours(&["Leaf"]), [false, true]);
}

#[test]
fn a_hidden_shape_of_one_of_several_files() {
    let (d, file) = doors(&[], false);
    put(d.path(), "meshes/haze.nif", &scenes::effect_tri());
    let both = [file.clone(), d.path().join("meshes/haze.nif")];
    let ran = |req: &RenderRequest| {
        let out = tempfile::tempdir().unwrap();
        let r = run(&both, req, out.path());
        (r.done.failed, r.rows.len(), format!("{:?}", r.rows))
    };
    // Each file is a model: only one of them has the shape.
    let req = RenderRequest {
        allow_missing: true,
        ..hidden(&["Post"])
    };
    let (failed, rows, told) = ran(&req);
    assert_eq!((failed, rows), (0, 2), "{told}");
    let out = tempfile::tempdir().unwrap();
    let to = WriteTo {
        out: out.path().into(),
        ..WriteTo::default()
    };
    let e = run_to(&both, &hidden(&["Scabbard"]), &to);
    let e = e.err().unwrap().text;
    assert!(e.contains("no file has a shape Scabbard"), "{e}");
    // One model: a file may lose all it has, an effect that isn't drawn can be named, and collision alone knows the
    // names too.
    let together = |hide: &[&str]| RenderRequest {
        together: true,
        allow_missing: true,
        ..hidden(hide)
    };
    let (failed, rows, told) = ran(&together(&["Post", "Leaf"]));
    assert_eq!((failed, rows), (0, 1), "{told}");
    let quiet = RenderRequest {
        no_effects: true,
        ..together(&["Haze"])
    };
    let (failed, rows, told) = ran(&quiet);
    assert_eq!((failed, rows), (0, 1), "{told}");
    let only = RenderRequest {
        collision: Some("only".into()),
        ..together(&["Scabbard"])
    };
    let (_, _, told) = ran(&only);
    assert!(told.contains("no shape Scabbard to hide"), "{told}");
}

#[test]
fn a_picture_tells_where_it_was_taken_from() {
    let (_d, file) = doors(&[], false);
    let req = RenderRequest {
        views: vec!["level=90,0,1".into()],
        ..small()
    };
    let (_out, rows) = pictures(&file, &req);
    let c = rows[0].camera.expect("a camera");
    // Yaw 90: on -X of the model, looking towards +X.
    let off = c.direction.iter().zip([1.0, 0.0, 0.0]);
    assert!(off.map(|(a, b)| (a - b).abs()).sum::<f32>() < 1e-3, "{c:?}");
    assert!(c.position[0] < -10.0 && c.fov_y == 50.0, "{c:?}");
}
