//! Note OT: the installed Community Shaders' skin detail map at t72, on WARP. The maps are made here: no test looks
//! for an installed CS.
mod common;
use common::{dds_cube_rgba8, dds_rgba8, dds_rgba8_dx10, renderer};
use nif::material::MaterialState;
use render3d::cs_settings::{defaults, preview_defines};
use render3d::device::Gpu;
use render3d::scene::Scene;
use render3d::{Builtin, LoadReport, ParsedNif, ParsedShape, Renderer, ShapeId};
use std::collections::BTreeMap;

const ID: ShapeId = ShapeId(0);
const INSTALLED: &str = "shaders/skin/skin_detail_n.dds";
const OWN: &str = "textures/x/detail.dds";
const FILE: &str = "textures/s/body.csskin.json";
const SKIN: &[&str] = &[
    "STANDIN_OPAQUE_OK",
    "STANDIN_FLAT",
    "STANDIN_SKIN",
    "STANDIN_SKIN_PROFILE",
    "CS_SKIN",
];

type Files = BTreeMap<&'static str, Vec<u8>>;

/// A detail normal leaning along x, alpha 255.
fn rgba8() -> Vec<u8> {
    dds_rgba8(4, 4, &[[220, 128, 215, 255]; 16])
}

/// The same lean as a 4×4 `BC5_UNORM`: one block, every index 0.
fn bc5(format: u8) -> Vec<u8> {
    let mut b = dds_rgba8_dx10(4, 4, &[[0; 4]; 16], false);
    b[20..24].copy_from_slice(&16u32.to_le_bytes());
    b[128] = format;
    b.truncate(148);
    b.extend([220, 220, 0, 0, 0, 0, 0, 0, 128, 128, 0, 0, 0, 0, 0, 0]);
    b
}

fn textures() -> Files {
    [
        (
            "textures/s/body.dds",
            dds_rgba8(1, 1, &[[180, 130, 110, 255]]),
        ),
        (
            "textures/s/body_n.dds",
            dds_rgba8(1, 1, &[[128, 128, 255, 255]]),
        ),
    ]
    .into()
}

fn with(path: &'static str, bytes: Vec<u8>) -> Files {
    let mut f = textures();
    f.insert(path, bytes);
    f
}

fn material(shader_type: u32) -> MaterialState {
    let mut m = MaterialState::builtin_default();
    m.shader_type = shader_type;
    m.set_slot_raw(0, r"textures\s\body.dds");
    m.set_slot_raw(1, r"textures\s\body_n.dds");
    m
}

fn load(r: &mut Renderer, m: MaterialState, files: &Files) -> LoadReport {
    let mesh = render3d::builtin_mesh(Builtin::Sphere);
    let parsed = ParsedNif {
        shapes: vec![ParsedShape {
            id: ID,
            name: "skin".into(),
            world: mesh.transform,
            mesh: mesh.into(),
            material: m,
        }],
        ..Default::default()
    };
    let rep = r.load_parsed_sync(&parsed, &|p| files.get(p).cloned());
    assert!(rep.compile_errors.is_empty(), "{rep:?}");
    rep
}

/// Whether t72 has a map, and `skinMaterialFlags.z`.
fn t72(r: &Renderer) -> (bool, f32) {
    let z = r.draw_cb_floats(ID, "skinMaterialFlags").unwrap()[2];
    (r.draw_bound(ID).unwrap().contains(&72), z)
}

fn quiet(rep: &LoadReport) -> bool {
    // The stand-in shader warns of its own about the light fields it lacks.
    let told = rep.warnings.iter().any(|w| w.contains("skin_detail"));
    rep.errors.is_empty() && !told && rep.missing_textures.is_empty()
}

#[test]
fn the_installed_map_binds_for_skin_and_says_whether_it_is_bc5() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = renderer(cache.path(), SKIN);
    for shader_type in [4, 5] {
        for (map, z) in [(rgba8(), 0.0), (bc5(83), 1.0)] {
            let rep = load(&mut r, material(shader_type), &with(INSTALLED, map));
            assert_eq!(t72(&r), (true, z), "type {shader_type}");
            assert!(quiet(&rep), "{rep:?}");
        }
    }
    load(&mut r, material(1), &with(INSTALLED, rgba8()));
    assert!(!r.draw_bound(ID).unwrap().contains(&72), "not skin");
    // CS takes a skin shape with an environment map for no skin.
    let mut env = material(5);
    env.slsf1 |= 1 << 7;
    load(&mut r, env, &with(INSTALLED, rgba8()));
    assert!(!r.draw_bound(ID).unwrap().contains(&72), "environment map");
}

#[test]
fn a_map_that_is_not_there_or_not_usable_is_the_flat_one_without_a_word() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = renderer(cache.path(), SKIN);
    let rep = load(&mut r, material(5), &textures());
    assert_eq!(t72(&r), (false, 0.0));
    assert!(quiet(&rep), "{rep:?}");
    let mut array = dds_rgba8_dx10(4, 4, &[[220, 128, 215, 255]; 16], false);
    array[140] = 2;
    let second = array[148..].to_vec();
    array.extend(second);
    for (why, bytes) in [
        ("broken", b"DDS junk".to_vec()),
        ("cube", dds_cube_rgba8([220, 128, 215, 255])),
        ("array", array),
        ("BC5_SNORM", bc5(84)),
    ] {
        let rep = load(&mut r, material(5), &with(INSTALLED, bytes));
        assert_eq!(t72(&r), (false, 0.0), "{why}");
        assert!(quiet(&rep), "{why}: {rep:?}");
    }
}

#[test]
fn a_material_file_map_wins_and_one_without_a_detail_map_takes_the_installed() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = renderer(cache.path(), SKIN);
    let file = |textures: &str| {
        format!(
            r#"{{"format":"CommunityShaders.SkinMaterial","version":1,"parameters":{{"Roughness":0.5}},"textures":{{{textures}}}}}"#
        )
        .into_bytes()
    };
    let mut files = with(INSTALLED, bc5(83));
    files.insert(OWN, rgba8());
    files.insert(FILE, file(r#""detail":"textures/x/detail.dds""#));
    load(&mut r, material(5), &files);
    assert_eq!(t72(&r), (true, 0.0), "the file's RGBA8 map");
    files.remove(OWN);
    load(&mut r, material(5), &files);
    assert_eq!(t72(&r), (false, 0.0), "a named map that isn't there");
    for none in ["", r#""detail":"""#] {
        files.insert(FILE, file(none));
        load(&mut r, material(5), &files);
        assert_eq!(t72(&r), (true, 1.0), "{none}");
    }
}

/// The bundled CS's picture of a skin sphere.
fn picture(files: &Files) -> (Vec<u8>, (i32, u32, i32)) {
    let cache = common::shared_cache();
    let mut r = Renderer::with_gpu_source(
        Gpu::new_warp().unwrap(),
        render3d::ShaderSource::Bundled,
        cache.to_path_buf(),
    )
    .unwrap();
    let mut s = defaults().clone();
    s.merged["Advanced Skin"]["DefaultProfile"]["SkinDetailStrength"] = 2.0.into();
    r.set_settings(s.clone());
    r.set_features(preview_defines(&s, true));
    let rep = load(&mut r, material(5), files);
    assert!(rep.errors.is_empty(), "{rep:?}");
    let px = r.render(&Scene::neutral(), 64, 64).unwrap();
    (px, r.ps_sampler(15).expect("a sampler at s15"))
}

/// How many channels differ by more than 2 of 255; a few edge pixels always do.
fn apart(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 2).count()
}

#[test]
fn the_installed_map_changes_the_picture_and_bc5_draws_as_rgba8_does() {
    let (flat, plain) = picture(&textures());
    let (rgb, detail) = picture(&with(INSTALLED, rgba8()));
    let (two, _) = picture(&with(INSTALLED, bc5(83)));
    // CS's sampler with a map: anisotropic (0x55) 16x, wrap (1). Without one the preview's own stays.
    assert_eq!(detail, (0x55, 16, 1));
    // Trilinear (0x15) says nothing of anisotropy.
    assert_eq!((plain.0, plain.2), (0x15, 1));
    assert!(apart(&flat, &rgb) > 2000, "{}", apart(&flat, &rgb));
    // The RGBA8 map stores z = 215/255, BC5 rebuilds the same from x and y. Without `skinMaterialFlags.z` z would
    // be -1, and thousands of channels would differ.
    assert!(apart(&rgb, &two) < 200, "{}", apart(&rgb, &two));
}
