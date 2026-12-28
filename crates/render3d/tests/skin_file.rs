//! Note ON: a skin's `.csskin.json` in the preview, on WARP with the stand-in shader.
mod common;
use common::{dds_rgba8, dds_rgba8_dx10, renderer};
use nif::material::{MaterialState, SkinPreview};
use render3d::cs_settings::CsSettings;
use render3d::scene::Scene;
use render3d::{Builtin, LoadReport, ParsedNif, ParsedShape, Renderer, ShapeId};
use std::collections::BTreeMap;
use std::path::Path;

const SKIN: &[&str] = &[
    "STANDIN_OPAQUE_OK",
    "STANDIN_FLAT",
    "STANDIN_SKIN",
    "STANDIN_SKIN_PROFILE",
    "CS_SKIN",
];
const ID: ShapeId = ShapeId(0);
const NORMAL: &str = "textures/s/body_msn.dds";
const DIFFUSE: &str = "textures/s/body.dds";
const N_FILE: &str = "textures/s/body_msn.csskin.json";
const D_FILE: &str = "textures/s/body.csskin.json";
const GUESS: &str = "textures/s/body_rfaos.dds";
const CONTROLS: &str = "textures/x/controls.dds";
const WET: &str = "textures/x/wet.dds";
const DETAIL: &str = "textures/x/detail.dds";

type Files = BTreeMap<&'static str, Vec<u8>>;

fn file(parameters: &str, textures: &str) -> Vec<u8> {
    format!(
        r#"{{"format":"CommunityShaders.SkinMaterial","version":1,"parameters":{{{parameters}}},"textures":{{{textures}}}}}"#
    )
    .into_bytes()
}

/// `DefaultProfile` values no file below uses.
fn settings() -> CsSettings {
    let merged = serde_json::json!({"Advanced Skin": {"EnableSkin": true, "ExtraSkinWetness": 0.0, "DefaultProfile": {
        "SkinMainRoughness": 0.9, "SkinSecondRoughness": 0.8, "SkinSpecularTexMultiplier": 3.0,
        "SecondarySpecularStrength": 0.6, "F0": 0.05, "BaseColorMultiplier": 1.5,
        "SkinDetailTiling": 7.0, "BodyTilingMultiplier": 3.0, "SkinDetailStrength": 0.5, "EnableSkinDetail": true,
        "Translucency": 0.7, "sssWidth": 0.6, "SSSAmount": 0.5, "UseSSS": true,
        "FuzzStrength": 1.5, "FuzzRoughness": 0.55, "FuzzF0": 0.065, "ExtraEdgeRoughness": 0.75,
        "PhysicalMainRoughnessMultiplier": 1.7, "PhysicalSecondRoughnessMultiplier": 1.6,
        "PhysicalSpecularStrength": 1.4, "WetResponse": 0.3}}});
    CsSettings {
        merged: merged.as_object().unwrap().clone(),
        ..CsSettings::default()
    }
}

fn skin_material(shader_type: u32) -> MaterialState {
    let mut m = MaterialState::builtin_default();
    m.shader_type = shader_type;
    m.set_slot_raw(0, r"textures\s\body.dds");
    m.set_slot_raw(1, r"textures\s\body_msn.dds");
    m
}

fn load_with(r: &mut Renderer, m: MaterialState, files: &Files) -> LoadReport {
    // A parsed shape, not a built-in: the Meshes view's path.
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
    r.load_parsed_sync(&parsed, &|p| files.get(p).cloned())
}

fn load(cache: &Path, shader_type: u32, files: &Files) -> (Renderer, LoadReport) {
    let mut r = renderer(cache, SKIN);
    r.set_settings(settings());
    // `set_settings` drops CS_SKIN, which the card's wetness compiles under.
    r.set_features(SKIN.iter().map(|d| d.to_string()).collect());
    let rep = load_with(&mut r, skin_material(shader_type), files);
    assert!(rep.compile_errors.is_empty(), "{rep:?}");
    (r, rep)
}

/// The colour maps every test has: diffuse, normal and the `_rfaos` name guess.
fn textures() -> Files {
    [NORMAL, DIFFUSE, GUESS, CONTROLS, WET, DETAIL]
        .into_iter()
        .map(|p| (p, dds_rgba8(1, 1, &[[255, 0, 0, 255]])))
        .collect()
}

fn var(r: &Renderer, name: &str) -> Vec<f32> {
    r.draw_cb_floats(ID, name)
        .unwrap_or_else(|| panic!("{name} reflected"))
}

fn profile(r: &Renderer, field: &str) -> Vec<f32> {
    var(r, &format!("skinPerGeometryProfile.{field}"))
}

fn bound(r: &Renderer, reg: u32) -> bool {
    r.draw_bound(ID).unwrap().contains(&reg)
}

#[test]
fn the_normal_file_wins_as_a_whole_and_the_default_profile_fills_the_rest() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    files.insert(N_FILE, file(r#""Roughness":0.25"#, ""));
    files.insert(D_FILE, file(r#""Roughness":0.5,"Fuzz":0.125"#, ""));
    let (r, _) = load(cache.path(), 5, &files);
    assert_eq!(profile(&r, "skinParams"), [0.25, 0.8, 3.0, 1.0]);
    assert_eq!(profile(&r, "fuzzParams")[0], 1.5, "not the diffuse file's");
}

#[test]
fn a_normal_file_that_overrides_nothing_leaves_the_diffuse_file() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    files.insert(N_FILE, file("", r#""controls":"""#));
    files.insert(D_FILE, file(r#""Roughness":0.5"#, ""));
    let (r, _) = load(cache.path(), 5, &files);
    assert_eq!(profile(&r, "skinParams")[0], 0.5);
}

#[test]
fn a_bad_file_is_ignored_as_a_whole_and_says_why() {
    let big = [file(r#""Roughness":0.25"#, ""), vec![b' '; 1024 * 1024]].concat();
    let ok = r#""Roughness":0.25"#;
    let bad: [(&str, Vec<u8>); 10] = [
        ("unknown parameter", file(r#""Roughness":0.25,"Shine":1"#, "")),
        ("out of range", file(r#""Roughness":0.25,"Fuzz":2.5"#, "")),
        ("not a bool", file(r#""Roughness":0.25,"DetailEnabled":0.5"#, "")),
        ("syntax", b"{\"format\":".to_vec()),
        ("unknown texture", file(ok, r#""roughness":"textures/a.dds""#)),
        ("bad path", file(ok, r#""controls":"textures/../a.dds""#)),
        (
            "format",
            br#"{"format":"x","version":1,"parameters":{"Roughness":0.25}}"#.to_vec(),
        ),
        (
            "version",
            br#"{"format":"CommunityShaders.SkinMaterial","version":2,"parameters":{"Roughness":0.25}}"#.to_vec(),
        ),
        (
            "authoredFor",
            br#"{"format":"CommunityShaders.SkinMaterial","version":1,"parameters":{"Roughness":0.25},"authoredFor":{"size":1,"hash":"12"}}"#.to_vec(),
        ),
        ("too large", big),
    ];
    let cache = tempfile::tempdir().unwrap();
    let mut r = renderer(cache.path(), SKIN);
    r.set_settings(settings());
    for (why, bytes) in bad {
        let mut files = textures();
        files.insert(N_FILE, bytes);
        files.insert(D_FILE, file(r#""Fuzz":0.125"#, ""));
        let rep = load_with(&mut r, skin_material(5), &files);
        assert_eq!(profile(&r, "skinParams")[0], 0.9, "{why}");
        assert_eq!(profile(&r, "fuzzParams")[0], 0.125, "{why}: diffuse file");
        assert!(
            rep.errors.iter().any(|e| e.starts_with(N_FILE)),
            "{why}: {rep:?}"
        );
    }
}

#[test]
fn comments_are_accepted() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    let text = "// head\n{\"format\":\"CommunityShaders.SkinMaterial\",/* two\nlines */\"version\":1,\n\
                \"parameters\":{\"Roughness\":0.25}, // tail\n\"textures\":{\"controls\":\"textures//x\"}}";
    // `//` inside a string is no comment: the bad path refuses the file.
    files.insert(N_FILE, text.into());
    files.insert(D_FILE, text.replace("textures//x", "").into_bytes());
    let (r, rep) = load(cache.path(), 5, &files);
    assert_eq!(profile(&r, "skinParams")[0], 0.25);
    assert!(rep.errors.iter().any(|e| e.starts_with(N_FILE)), "{rep:?}");
    assert!(!rep.errors.iter().any(|e| e.starts_with(D_FILE)), "{rep:?}");
}

/// The values of `Arch Resources\textures\arch\skin\tan\body.csskin.json`; capture A4's b7 holds the same.
const ARCH: &str = r#""BodyTilingMultiplier":1.0,"DetailEnabled":false,"DetailStrength":1.0,"DetailTiling":1.0,
    "ExtraEdgeRoughness":0.1,"Fuzz":0.4,"PhysicalMainRoughnessMultiplier":1.0,
    "PhysicalSecondRoughnessMultiplier":0.4,"PhysicalSpecularStrength":0.25,"SSSAmount":0.85,
    "SecondarySpecularStrength":0.28,"Transmission":0.15"#;

/// Over CS's factory `DefaultProfile` (`Parameters.def`), against the b7 of capture A4_frame31351 ev 23851.
#[test]
fn the_arch_body_file_packs_as_cs_uploads_it() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    files.insert(D_FILE, file(ARCH, ""));
    let factory = serde_json::json!({"Advanced Skin": {"EnableSkin": true, "ExtraSkinWetness": 0.0, "DefaultProfile": {
        "SkinMainRoughness": 0.7, "SkinSecondRoughness": 0.35, "SkinSpecularTexMultiplier": 1.0,
        "SecondarySpecularStrength": 0.15, "F0": 0.0278, "BaseColorMultiplier": 1.0,
        "SkinDetailTiling": 10.0, "BodyTilingMultiplier": 2.0, "SkinDetailStrength": 0.25, "EnableSkinDetail": true,
        "Translucency": 0.1, "sssWidth": 0.2, "SSSAmount": 1.0, "UseSSS": true,
        "FuzzStrength": 1.0, "FuzzRoughness": 0.35, "FuzzF0": 0.045, "ExtraEdgeRoughness": 0.25,
        "PhysicalMainRoughnessMultiplier": 1.3, "PhysicalSecondRoughnessMultiplier": 0.75,
        "PhysicalSpecularStrength": 1.0, "WetResponse": 1.0}}});
    let mut r = renderer(cache.path(), SKIN);
    r.set_settings(CsSettings {
        merged: factory.as_object().unwrap().clone(),
        ..CsSettings::default()
    });
    load_with(&mut r, skin_material(5), &files);
    for (field, want) in [
        ("skinParams", [0.7, 0.35, 1.0, 1.0]),
        ("skinParams2", [0.28, 0.0, 0.0278, 1.0]),
        ("skinDetailParams", [1.0, 1.0, 1.0, 0.0]),
        ("sssParams", [0.15, 0.2, 0.85, 1.0]),
        ("fuzzParams", [0.4, 0.35, 0.045, 0.1]),
        ("physicalParams", [1.0, 0.4, 0.25, 1.0]),
    ] {
        assert_eq!(profile(&r, field), want, "{field}");
    }
}

#[test]
fn a_head_has_body_tiling_one() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    files.insert(
        D_FILE,
        file(r#""DetailTiling":4,"BodyTilingMultiplier":5"#, ""),
    );
    let (r, _) = load(cache.path(), 4, &files);
    assert_eq!(profile(&r, "skinDetailParams")[..2], [4.0, 1.0]);
    let cache = tempfile::tempdir().unwrap();
    let (r, _) = load(cache.path(), 5, &files);
    assert_eq!(profile(&r, "skinDetailParams")[..2], [20.0, 5.0]);
}

const ALL: &str = r#""controls":"Textures\\X\\Controls.dds","wet":"data/textures/x/wet.dds","detail":"textures/x/detail.dds""#;

/// A 4×4 `BC5_UNORM` DDS.
fn bc5() -> Vec<u8> {
    let mut b = dds_rgba8_dx10(4, 4, &[[0; 4]; 16], false);
    b[20..24].copy_from_slice(&16u32.to_le_bytes());
    b[128] = 83;
    b.truncate(148 + 16);
    b
}

#[test]
fn the_three_textures_bind_with_their_flags() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    files.insert(D_FILE, file("", ALL));
    let (r, rep) = load(cache.path(), 5, &files);
    assert!(rep.errors.is_empty(), "{rep:?}");
    assert!([71, 72, 74].iter().all(|r_| bound(&r, *r_)));
    assert_eq!(var(&r, "skinMaterialFlags")[..3], [1.0, 1.0, 0.0]);
    assert_eq!(profile(&r, "skinDetailParams")[3], 1.0);
    files.insert(DETAIL, bc5());
    let cache = tempfile::tempdir().unwrap();
    let (r, _) = load(cache.path(), 5, &files);
    assert_eq!(var(&r, "skinMaterialFlags")[..3], [1.0, 1.0, 1.0]);
}

#[test]
fn a_broken_explicit_texture_disables_its_input() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    files.insert(D_FILE, file("", ALL));
    files.remove(CONTROLS);
    files.insert(WET, bc5()); // BC5 is for detail only
    files.remove(DETAIL);
    let (r, rep) = load(cache.path(), 5, &files);
    assert!(
        ![71, 72, 74].iter().any(|r_| bound(&r, *r_)),
        "no guess either"
    );
    assert_eq!(var(&r, "skinMaterialFlags")[..3], [0.0; 3]);
    assert_eq!(profile(&r, "skinDetailParams")[3], 0.0);
    assert!(
        rep.missing_textures.iter().any(|m| m == CONTROLS),
        "{rep:?}"
    );
    assert!(rep.warnings.iter().any(|w| w.contains(WET)), "{rep:?}");
}

const WET_GUESS: &str = "textures/s/body_wet.dds";

/// [`textures`] with a `_wet` name guess too, and the card's wetness up so the preview looks for it.
fn guessable() -> Files {
    let mut files = textures();
    files.insert(WET_GUESS, dds_rgba8(1, 1, &[[255, 0, 0, 255]]));
    files
}

fn set_preview(r: &mut Renderer, files: &Files, rfaos: Option<&str>, wet_map: Option<&str>) {
    let p = SkinPreview {
        rfaos: rfaos.map(String::from),
        wet_map: wet_map.map(String::from),
        wet: 0.5,
    };
    r.set_skin_preview(ID, p, &|p| files.get(p).cloned())
        .unwrap();
}

#[test]
fn a_file_that_names_no_map_leaves_the_slot_empty() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = guessable();
    files.insert(D_FILE, file(r#""Roughness":0.5"#, r#""controls":"""#));
    let (mut r, _) = load(cache.path(), 5, &files);
    set_preview(&mut r, &files, None, None);
    assert!(![71, 72, 74].iter().any(|r_| bound(&r, *r_)), "no guess");
    assert_eq!(var(&r, "skinMaterialFlags")[..2], [0.0, 0.0]);
}

#[test]
fn without_an_active_file_the_name_guesses_stay() {
    let cache = tempfile::tempdir().unwrap();
    for (why, bytes) in [
        ("no file", None),
        ("faulty", Some(file(r#""Shine":1"#, ""))),
        ("empty", Some(file("", r#""controls":"""#))),
    ] {
        let mut files = guessable();
        if let Some(b) = bytes {
            files.insert(D_FILE, b);
        }
        let (mut r, _) = load(cache.path(), 5, &files);
        set_preview(&mut r, &files, None, None);
        assert!(bound(&r, 71) && bound(&r, 74), "{why}");
        assert_eq!(var(&r, "skinMaterialFlags")[..2], [1.0, 1.0], "{why}");
    }
}

/// With the features off the wet amount is only a constant, yet the edit has to look the guess up: turning them on
/// asks no resolver.
#[test]
fn wetness_raised_with_the_features_off_binds_the_guess_when_they_come_on() {
    let cache = tempfile::tempdir().unwrap();
    let files = guessable();
    let mut r = renderer(cache.path(), SKIN);
    let mut s = settings();
    // What the toggle takes CS_SKIN from.
    s.loaded.insert("Skin".into());
    r.set_settings(s);
    load_with(&mut r, skin_material(5), &files);
    r.set_features_on(false);
    set_preview(&mut r, &files, None, None);
    r.set_features_on(true);
    assert!(bound(&r, 74));
}

#[test]
fn a_pick_wins_over_a_file_that_names_no_map_and_over_its_wet() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = guessable();
    files.insert(D_FILE, file(r#""Roughness":0.5"#, ""));
    let (mut r, _) = load(cache.path(), 5, &files);
    set_preview(&mut r, &files, Some(CONTROLS), Some(DETAIL));
    assert!(bound(&r, 71) && bound(&r, 74));
    // The file's `wet` is BC5 (never bound at t74), so a bound t74 is the pick.
    files.insert(D_FILE, file("", r#""wet":"textures/x/wet.dds""#));
    files.insert(WET, bc5());
    let (mut r, _) = load(cache.path(), 5, &files);
    set_preview(&mut r, &files, None, None);
    assert!(!bound(&r, 74));
    set_preview(&mut r, &files, None, Some(DETAIL));
    assert!(bound(&r, 74));
}

/// The entry that reclassifies a flag-only edit: without it the file's textures would stay bound.
#[test]
fn turning_decal_on_and_off_drops_and_restores_the_file() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    files.insert(D_FILE, file(r#""Roughness":0.25"#, ALL));
    let (mut r, _) = load(cache.path(), 5, &files);
    let mut m = skin_material(5);
    for (slsf1, roughness, named) in [(1 << 26, 0.9, false), (0, 0.25, true)] {
        m.slsf1 = skin_material(5).slsf1 | slsf1;
        r.set_material(ID, m.clone(), &|p| files.get(p).cloned())
            .unwrap();
        assert_eq!(profile(&r, "skinParams")[0], roughness, "{slsf1:#x}");
        assert_eq!(bound(&r, 72), named, "{slsf1:#x}");
        assert_eq!(bound(&r, 74), named, "{slsf1:#x}");
    }
}

#[test]
fn a_long_name_from_the_file_is_shortened_in_the_message() {
    let long = "x".repeat(10_000);
    let cache = tempfile::tempdir().unwrap();
    for bad in [
        file(&format!(r#""{long}":1"#), ""),
        file("", &format!(r#""{long}":"""#)),
        file("", &format!(r#""controls":"textures/{long}""#)),
    ] {
        let mut files = textures();
        files.insert(D_FILE, bad);
        let (_, rep) = load(cache.path(), 5, &files);
        assert_eq!(rep.errors.len(), 1, "{rep:?}");
        assert!(rep.errors[0].len() < 500, "{}", rep.errors[0].len());
    }
}

#[test]
fn a_hand_pick_wins_over_the_file() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    files.insert(D_FILE, file("", ALL));
    files.insert(CONTROLS, dds_rgba8(1, 1, &[[0, 255, 0, 255]]));
    let (mut r, _) = load(cache.path(), 5, &files);
    let from_file = r.render(&Scene::neutral(), 64, 64).unwrap();
    let pick = SkinPreview {
        rfaos: Some(GUESS.into()),
        ..SkinPreview::default()
    };
    r.set_skin_preview(ID, pick, &|p| files.get(p).cloned())
        .unwrap();
    assert_ne!(r.render(&Scene::neutral(), 64, 64).unwrap(), from_file);
    assert!(bound(&r, 71));
}

#[test]
fn a_changed_file_is_seen_by_the_next_load() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    files.insert(D_FILE, file(r#""Roughness":0.25"#, ""));
    let (mut r, _) = load(cache.path(), 5, &files);
    files.insert(D_FILE, file(r#""Roughness":0.5"#, ""));
    load_with(&mut r, skin_material(5), &files);
    assert_eq!(profile(&r, "skinParams")[0], 0.5);
}

#[test]
fn other_shapes_and_cs_exclusions_read_no_file() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    files.insert(D_FILE, file(r#""Roughness":0.25"#, ALL));
    let mut r = renderer(cache.path(), SKIN);
    r.set_settings(settings());
    // Environment_Mapping, Decal, Dynamic_Decal, Multi_Layer_Parallax, TruePBR (CS's menu-screen bit).
    let flagged = [
        (5, 1 << 7, 0),
        (5, 1 << 26, 0),
        (4, 1 << 27, 0),
        (4, 0, 1 << 24),
        (5, 0, 1 << 23),
    ];
    for (ty, slsf1, slsf2) in [(0, 0, 0), (6, 0, 0)].into_iter().chain(flagged) {
        let mut m = skin_material(ty);
        m.slsf1 |= slsf1;
        m.slsf2 |= slsf2;
        load_with(&mut r, m, &files);
        if let Some(p) = r.draw_cb_floats(ID, "skinPerGeometryProfile.skinParams") {
            assert_eq!(p[0], 0.9, "{ty} {slsf1:#x} {slsf2:#x}");
        }
        assert!(
            !bound(&r, 72) && !bound(&r, 74),
            "{ty} {slsf1:#x} {slsf2:#x}"
        );
    }
}

/// A build without `skinPerGeometryProfile` (older CS) keeps the name guess, whatever the file names.
#[test]
fn an_older_build_stays_as_it_is() {
    let cache = tempfile::tempdir().unwrap();
    let mut files = textures();
    files.insert(D_FILE, file("", r#""controls":"textures/x/missing.dds""#));
    let old: Vec<&str> = SKIN
        .iter()
        .copied()
        .filter(|d| *d != "STANDIN_SKIN_PROFILE")
        .collect();
    let mut r = renderer(cache.path(), &old);
    r.set_settings(settings());
    load_with(&mut r, skin_material(5), &files);
    assert!(bound(&r, 71));
    assert_eq!(var(&r, "skinMaterialFlags")[0], 1.0);
    files.insert(D_FILE, file(r#""Roughness":0.5"#, ""));
    let rep = load_with(&mut r, skin_material(5), &files);
    assert!(bound(&r, 71), "{rep:?}");
    assert!(
        rep.errors.is_empty() && rep.missing_textures.is_empty(),
        "{rep:?}"
    );
}
