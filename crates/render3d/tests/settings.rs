//! P1-C T-S6 and C11: the user's CS settings applied to a loaded model, on WARP with the stand-in shader. The
//! test is the pool, as in async_compile.rs: it takes the jobs and runs them with `run_job`.
mod common;
use common::{cache_files, channel, covered, fixture, renderer, standin_root, FLAT};
use nif::material::MaterialState;
use render3d::cs_settings::CsSettings;
use render3d::device::Gpu;
use render3d::scene::Scene;
use render3d::{parse, run_job, EditKind, Renderer, ShapeId, ShapeStatus, Variant};
use std::path::Path;

/// FLAT plus the stand-in's FeatureData hook: the flat colour × `linearLightingSettings.ambientMult`.
const FEATURE_DATA: &[&str] = &["STANDIN_OPAQUE_OK", "STANDIN_FLAT", "STANDIN_FEATURE_DATA"];
const N: u32 = 64;

fn none(_: &str) -> Option<Vec<u8>> {
    None
}

/// Settings with only a "Linear Lighting" section.
/// Both `linear_lighting` and the merged key are set, so the test does not depend on which one
/// `preview_defines` reads.
fn settings(ll: bool, ambient: f64) -> CsSettings {
    let merged = serde_json::json!({
        "Linear Lighting": {"enableLinearLighting": i32::from(ll), "ambientMult": ambient}
    });
    CsSettings {
        linear_lighting: ll,
        merged: merged.as_object().unwrap().clone(),
        ..CsSettings::default()
    }
}

fn statuses(r: &Renderer) -> Vec<ShapeStatus> {
    r.shapes().into_iter().map(|s| s.status).collect()
}

fn rgb(px: &[u8]) -> u64 {
    channel(px, 0) + channel(px, 1) + channel(px, 2)
}

/// Everything queued so far, compiled on this thread and applied. Returns how many jobs there were.
fn drain(r: &mut Renderer) -> usize {
    let jobs = r.take_jobs();
    let n = jobs.len();
    for j in jobs {
        r.apply_compiled(run_job(j));
    }
    n
}

/// The furniture fixture (2 Lighting shapes) with `features` and settings `s`, async, every program compiled.
fn furniture(cache: &Path, features: &[&str], s: CsSettings) -> Renderer {
    let (r, jobs) = furniture_with(cache, features, s, true, None, &none);
    assert!(jobs >= 1);
    assert_eq!(statuses(&r), vec![ShapeStatus::Drawing; 2]);
    r
}

/// [`furniture`] with the toggle `features_on` set first, one shape's material replaced before the load, and the
/// textures `resolve` finds; also how many compile jobs the load queued (none when the cache already holds them).
fn furniture_with(
    cache: &Path,
    features: &[&str],
    s: CsSettings,
    features_on: bool,
    edit: Option<(ShapeId, MaterialState)>,
    resolve: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> (Renderer, usize) {
    let mut r = renderer(cache, features);
    r.set_async_compile(true);
    if !features_on {
        r.set_features_on(false);
    }
    r.set_settings(s);
    let mut parsed = parse(&fixture("TestNifFile_Furniture_Col_SE.nif"));
    if let Some((id, m)) = edit {
        parsed
            .shapes
            .iter_mut()
            .find(|p| p.id == id)
            .unwrap()
            .material = m;
    }
    let rep = r.load_parsed(&parsed, resolve);
    assert!(
        rep.errors.is_empty() && rep.compile_errors.is_empty(),
        "{rep:?}"
    );
    let jobs = drain(&mut r);
    (r, jobs)
}

/// 03 T-S6: LL off → on is a define change: every shape goes through the permutation path, old draws on screen.
#[test]
fn settings_change_of_define_goes_through_swap() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path(), FLAT, settings(false, 1.0));
    assert_eq!(r.features(), FLAT, "LL off: no ENABLE_LL");
    let scene = Scene::neutral();
    // C11 switches the display encode on with LL at once; what must not change meanwhile is the draws, so the
    // reference frame is the old draws read back with the encode on.
    r.set_encode_srgb(true);
    let before = r.render(&scene, N, N).unwrap();
    assert!(covered(&before) > 0);
    r.set_settings(settings(true, 1.0));
    assert!(r.features().iter().any(|f| f == "ENABLE_LL"));
    assert_eq!(
        statuses(&r),
        vec![
            ShapeStatus::Pending {
                showing_previous: true
            };
            2
        ]
    );
    let jobs = r.take_jobs();
    assert!(
        !jobs.is_empty(),
        "the new programs are queued, not compiled inline"
    );
    assert_eq!(
        r.render(&scene, N, N).unwrap(),
        before,
        "the old draws, byte-identical, while the programs compile"
    );
    for j in jobs {
        r.apply_compiled(run_job(j));
    }
    assert_eq!(statuses(&r), vec![ShapeStatus::Drawing; 2]);
    assert!(covered(&r.render(&scene, N, N).unwrap()) > 0);
}

/// C11: same defines, new FeatureData values → a cbuffer edit only: no job, no cache entry, next frame differs.
#[test]
fn a_settings_change_without_define_change_compiles_nothing() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path(), FEATURE_DATA, settings(true, 1.0));
    let scene = Scene::neutral();
    let before = r.render(&scene, N, N).unwrap();
    assert_eq!(r.render(&scene, N, N).unwrap(), before);
    assert_eq!(r.last_uploads(), 0, "a steady frame uploads nothing");
    let features = r.features().to_vec();
    let files = cache_files(cache.path());
    r.set_settings(settings(true, 0.5));
    assert_eq!(r.features(), features, "the defines did not change");
    assert!(r.take_jobs().is_empty(), "no compile job");
    assert_eq!(statuses(&r), vec![ShapeStatus::Drawing; 2]);
    let after = r.render(&scene, N, N).unwrap();
    assert!(
        r.last_uploads() > 0,
        "the rewritten static block is uploaded"
    );
    assert_eq!(cache_files(cache.path()), files, "nothing compiled");
    assert!(
        rgb(&after) < rgb(&before),
        "ambientMult 1 → 0.5 darkens: {} → {}",
        rgb(&before),
        rgb(&after)
    );
}

/// C8: loaded features (Info.ini) the preview does not compile; TruePBR (settings only) is never listed.
#[test]
fn off_in_preview_lists_loaded_but_uncompiled_features() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = renderer(cache.path(), FLAT);
    let mut s = settings(true, 1.0);
    s.loaded = ["CSEditor", "LightLimitFix", "LinearLighting", "TruePBR"]
        .map(String::from)
        .into();
    r.set_features_on(false);
    r.set_settings(s.clone());
    assert_eq!(r.off_in_preview(), ["LightLimitFix", "LinearLighting"]);
    r.set_features_on(true);
    assert_eq!(r.off_in_preview(), ["LightLimitFix"]);
    assert_eq!(r.settings(), &s);
}

/// Note GT5: with the 48 pinned defaults loaded, the off list names real visual gaps and none of the tools,
/// display or performance features.
#[test]
fn off_in_preview_for_the_pinned_defaults_names_only_visual_features() {
    let cache = tempfile::tempdir().unwrap();
    let source = render3d::ShaderSource::Folder(standin_root());
    let r = Renderer::with_gpu_source(Gpu::new_warp().unwrap(), source, cache.path().to_path_buf())
        .unwrap();
    let off = r.off_in_preview();
    for tool in [
        "CSEditor",
        "Effects11",
        "NRD",
        "PerformanceOverlay",
        "RemoteControl",
        "RenderDoc",
        "SceneManager",
        "Screenshot",
        "Upscaling",
    ] {
        assert!(
            !off.iter().any(|n| n == tool),
            "{tool} is not visual: {off:?}"
        );
    }
    for visual in ["LightLimitFix", "Skylighting", "ScreenSpaceShadows"] {
        assert!(off.iter().any(|n| n == visual), "{visual} draws: {off:?}");
    }
}

/// Trace 2026-11-04 #45: CS_GAME_GAMMA is a settings define: a new value replaces the old one, back to 1.6 drops it.
#[test]
fn game_gamma_define_follows_the_settings() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = renderer(cache.path(), FLAT);
    let gamma = |g: f64| {
        let mut s = settings(true, 1.0);
        s.merged["Linear Lighting"]["gameGamma"] = g.into();
        s
    };
    let gammas = |r: &Renderer| -> Vec<String> {
        r.features()
            .iter()
            .filter(|f| f.starts_with("CS_GAME_GAMMA"))
            .cloned()
            .collect()
    };
    r.set_settings(gamma(2.2));
    assert_eq!(gammas(&r), ["CS_GAME_GAMMA=2.200000048"]);
    r.set_settings(gamma(3.0));
    assert_eq!(gammas(&r), ["CS_GAME_GAMMA=3.000000000"]);
    r.set_settings(gamma(1.6));
    assert!(gammas(&r).is_empty(), "{:?}", r.features());
}

/// C11: a device rebuild keeps the settings, the toggle, the FeatureData values and the sRGB mode.
#[test]
fn rebuild_device_on_keeps_settings() {
    let cache = tempfile::tempdir().unwrap();
    let s = settings(true, 0.5);
    let mut r = furniture(cache.path(), FEATURE_DATA, s.clone());
    r.set_features_on(false); // drops ENABLE_LL: a define change, compiled here
    assert!(drain(&mut r) >= 1);
    assert_eq!(statuses(&r), vec![ShapeStatus::Drawing; 2]);
    let scene = Scene::neutral();
    let before = r.render(&scene, N, N).unwrap();
    let features = r.features().to_vec();
    r.rebuild_device_on(Gpu::new_warp().unwrap()).unwrap();
    assert_eq!(r.settings(), &s);
    assert_eq!(r.features(), features);
    let rep = r.load_parsed(&parse(&fixture("TestNifFile_Furniture_Col_SE.nif")), &none);
    assert_eq!((rep.shapes, rep.pending), (2, 0), "{rep:?}");
    assert_eq!(
        r.render(&scene, N, N).unwrap(),
        before,
        "same FeatureData values and sRGB mode"
    );
    // The toggle survived too: re-applying the same settings leaves ENABLE_LL off and compiles nothing.
    r.set_settings(s);
    assert_eq!(r.features(), features);
    assert!(r.take_jobs().is_empty());
}

/// P1-D: an old Linear Lighting build (its source names `isDirLightLinear`) never gets `-D ENABLE_LL`: the shader
/// aliases ENABLE_LL to the cbuffer flag (old Color.hlsli:7), which feature_data writes from the setting.
#[test]
fn an_old_linear_lighting_build_compiles_without_the_enable_ll_define() {
    let cache = tempfile::tempdir().unwrap();
    let old = tempfile::tempdir().unwrap();
    let src = std::fs::read_to_string(standin_root().join("Lighting.hlsl")).unwrap();
    std::fs::write(
        old.path().join("Lighting.hlsl"),
        // A declaration, not a comment, so the marker survives any comment handling in the expander.
        src + "\nstatic const uint isDirLightLinear = 0; // P1-D old-LL marker\n",
    )
    .unwrap();
    let ll_defined = |root: &Path| -> Vec<bool> {
        let fp = render3d::ShaderSource::Folder((root).to_path_buf());
        let mut r =
            Renderer::with_gpu_source(Gpu::new_warp().unwrap(), fp, cache.path().to_path_buf())
                .unwrap();
        r.set_features(FLAT.iter().map(|s| s.to_string()).collect());
        r.set_settings(settings(true, 1.0));
        assert!(
            r.features().iter().any(|f| f == "ENABLE_LL"),
            "the settings still say on"
        );
        let rep = r.load_parsed(&parse(&fixture("TestNifFile_Furniture_Col_SE.nif")), &none);
        assert!(
            rep.errors.is_empty() && rep.compile_errors.is_empty(),
            "{rep:?}"
        );
        let ids: Vec<_> = r.shapes().into_iter().map(|s| s.id).collect();
        ids.into_iter()
            .map(|id| {
                r.draw_diag(id)
                    .unwrap()
                    .0
                    .iter()
                    .any(|(n, _)| n == "ENABLE_LL")
            })
            .collect()
    };
    assert_eq!(
        ll_defined(&standin_root()),
        [true, true],
        "new-LL stand-in: defined"
    );
    assert_eq!(ll_defined(old.path()), [false, false], "old LL: never a -D");
}

/// P1-D fix round 1: the display encode follows the LL generation of the shader source. An old-LL build with no LL
/// key in the settings reads the flag off, so no encode; the new-LL stand-in defaults on.
#[test]
fn the_display_encode_follows_the_ll_generation_of_the_source() {
    let cache = tempfile::tempdir().unwrap();
    let old = tempfile::tempdir().unwrap();
    let src = std::fs::read_to_string(standin_root().join("Lighting.hlsl")).unwrap();
    std::fs::write(
        old.path().join("Lighting.hlsl"),
        src + "\nstatic const uint isDirLightLinear = 0; // P1-D old-LL marker\n",
    )
    .unwrap();
    let on = |root: &Path| {
        let fp = render3d::ShaderSource::Folder(root.to_path_buf());
        let mut r =
            Renderer::with_gpu_source(Gpu::new_warp().unwrap(), fp, cache.path().to_path_buf())
                .unwrap();
        r.set_features(FLAT.iter().map(|s| s.to_string()).collect());
        r.set_settings(CsSettings::default());
        let rep = r.load_parsed(&parse(&fixture("TestNifFile_Furniture_Col_SE.nif")), &none);
        assert!(
            rep.errors.is_empty() && rep.compile_errors.is_empty(),
            "{rep:?}"
        );
        let ids: Vec<_> = r.shapes().into_iter().map(|s| s.id).collect();
        let defined: Vec<bool> = ids
            .into_iter()
            .map(|id| {
                r.draw_diag(id)
                    .unwrap()
                    .0
                    .iter()
                    .any(|(n, _)| n == "ENABLE_LL")
            })
            .collect();
        (r.encode_srgb(), defined)
    };
    assert_eq!(
        on(old.path()),
        (false, vec![false, false]),
        "old LL, no key"
    );
    assert_eq!(on(&standin_root()), (true, vec![true, true]), "new LL");
}

// ---- H16, H18: feature values kept per draw ----

/// Every cbuffer of every shape's draw as written, whole, by shape.
type Written = Vec<(ShapeId, Option<Vec<(&'static str, u32, Vec<u8>)>>)>;

const CYL1: ShapeId = ShapeId(9);

/// A frame's pixels and the constants every draw holds after it.
fn frame(r: &mut Renderer) -> (Vec<u8>, Written) {
    let px = r.render(&Scene::neutral(), N, N).unwrap();
    let written = r
        .shapes()
        .iter()
        .map(|s| (s.id, r.draw_cb_bytes(s.id)))
        .collect();
    (px, written)
}

fn material_of(r: &Renderer, id: ShapeId) -> MaterialState {
    r.shapes()
        .into_iter()
        .find(|s| s.id == id)
        .unwrap()
        .material
}

/// The reference every test below compares with: [`furniture_with`] on a cache that may be warm, so no job count.
fn fresh(
    cache: &Path,
    s: CsSettings,
    features_on: bool,
    edit: Option<(ShapeId, MaterialState)>,
    resolve: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Renderer {
    furniture_with(cache, FEATURE_DATA, s, features_on, edit, resolve).0
}

/// A 1x1 red DDS.
fn red() -> Vec<u8> {
    common::dds_rgba8(1, 1, &[[255, 0, 0, 255]])
}

fn finds_red(bytes: Vec<u8>) -> impl Fn(&str) -> Option<Vec<u8>> {
    move |p| (p == "textures/standin/red.dds").then(|| bytes.clone())
}

/// CYL1 reading the red texture's path in slot 0.
fn reads_red(r: &Renderer) -> MaterialState {
    let mut m = material_of(r, CYL1);
    m.set_slot_raw(0, "Textures\\Standin\\Red.dds");
    m
}

/// A 2x2 texture whose four texels differ, so a wrong UV constant shows in pixels.
fn asymmetric() -> Vec<u8> {
    common::dds_rgba8(
        2,
        2,
        &[
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255, 255, 0, 255],
        ],
    )
}

/// H16 and H18 parity: three UV edits leave a draw with the constants and pixels of a fresh load of the final
/// material, on a texture that differs by position (so the UV constants reach the pixels).
#[test]
fn three_uv_edits_write_what_a_fresh_load_writes() {
    let cache = tempfile::tempdir().unwrap();
    let resolve = finds_red(asymmetric());
    let m0 = reads_red(&furniture(cache.path(), FEATURE_DATA, settings(true, 0.5)));
    let (mut r, _) = furniture_with(
        cache.path(),
        FEATURE_DATA,
        settings(true, 0.5),
        true,
        Some((CYL1, m0.clone())),
        &resolve,
    );
    let first = frame(&mut r);
    let mut m = m0;
    for i in 0..3 {
        m.params.uv_scale = [2.5 + i as f32, 3.0];
        assert_eq!(
            r.set_material(CYL1, m.clone(), &resolve),
            Ok(EditKind::Cbuffer)
        );
    }
    let mut fresh = fresh(
        cache.path(),
        settings(true, 0.5),
        true,
        Some((CYL1, m)),
        &resolve,
    );
    let last = frame(&mut r);
    assert_ne!(last.0, first.0, "the final UV edit changes pixels");
    assert_eq!(last, frame(&mut fresh));
}

/// H18 parity: a settings change that leaves the defines alone gives every draw the constants and pixels of a
/// load under the new settings.
#[test]
fn a_settings_change_writes_what_a_fresh_load_writes() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path(), FEATURE_DATA, settings(true, 1.0));
    let before = frame(&mut r);
    r.set_settings(settings(true, 0.5));
    let after = frame(&mut r);
    assert_ne!(after.1, before.1, "ambientMult reaches the draw's cbuffer");
    let mut fresh = fresh(cache.path(), settings(true, 0.5), true, None, &none);
    assert_eq!(after, frame(&mut fresh));
}

// D3: one test per event that clears the cached feature values. Each asserts the clear count grew and compares the
// constants with a fresh build, because a clear can leave every value equal.

#[test]
fn a_settings_change_with_equal_defines_clears_the_feature_values() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path(), FEATURE_DATA, settings(true, 1.0));
    let before = frame(&mut r);
    let clears = render3d::counters::feature_cache_clears();
    r.set_settings(settings(true, 0.5));
    assert!(render3d::counters::feature_cache_clears() > clears);
    let after = frame(&mut r);
    assert_ne!(after.1, before.1);
    // The revision advanced before the rewrite, so a UV edit now hits the values the rewrite built.
    let builds = render3d::counters::feature_value_builds();
    let mut m = material_of(&r, CYL1);
    m.params.uv_scale = [4.0, 5.0];
    assert_eq!(r.set_material(CYL1, m, &none), Ok(EditKind::Cbuffer));
    assert_eq!(render3d::counters::feature_value_builds(), builds);
    let mut fresh = fresh(cache.path(), settings(true, 0.5), true, None, &none);
    assert_eq!(after, frame(&mut fresh));
}

#[test]
fn a_feature_toggle_clears_the_feature_values() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path(), FEATURE_DATA, settings(true, 0.5));
    frame(&mut r);
    let clears = render3d::counters::feature_cache_clears();
    r.set_features_on(false);
    assert!(render3d::counters::feature_cache_clears() > clears);
    drain(&mut r);
    assert_eq!(statuses(&r), vec![ShapeStatus::Drawing; 2]);
    let mut off = fresh(cache.path(), settings(true, 0.5), false, None, &none);
    assert_eq!(frame(&mut r), frame(&mut off));
}

#[test]
fn a_material_texture_edit_clears_the_feature_values() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path(), FEATURE_DATA, settings(true, 0.5));
    frame(&mut r);
    let m = reads_red(&r);
    let (clears, builds) = (
        render3d::counters::feature_cache_clears(),
        render3d::counters::feature_value_builds(),
    );
    let resolve = finds_red(red());
    assert_eq!(
        r.set_material(CYL1, m.clone(), &resolve),
        Ok(EditKind::Textures)
    );
    assert!(render3d::counters::feature_cache_clears() > clears);
    // The edited draw's values are built again; read before the reference's own builds can hide a missing drop.
    assert_eq!(render3d::counters::feature_value_builds(), builds + 1);
    let mut fresh = fresh(
        cache.path(),
        settings(true, 0.5),
        true,
        Some((CYL1, m)),
        &resolve,
    );
    assert_eq!(frame(&mut r), frame(&mut fresh));
}

#[test]
fn replacing_a_bound_texture_clears_the_feature_values() {
    let cache = tempfile::tempdir().unwrap();
    let m = reads_red(&furniture(cache.path(), FEATURE_DATA, settings(true, 0.5)));
    // Loaded with no file for the path: the shape draws the default, then the texture arrives.
    let edit = Some((CYL1, m.clone()));
    let mut r = fresh(cache.path(), settings(true, 0.5), true, edit, &none);
    frame(&mut r);
    let (clears, builds) = (
        render3d::counters::feature_cache_clears(),
        render3d::counters::feature_value_builds(),
    );
    let touched = r
        .replace_texture("textures/standin/red.dds", &red(), Variant::Source)
        .unwrap();
    assert!(!touched.is_empty(), "the shape reads the path");
    assert!(render3d::counters::feature_cache_clears() > clears);
    // One draw went from the default to a real texture: its values are built again (before the reference builds any).
    assert_eq!(render3d::counters::feature_value_builds(), builds + 1);
    let resolve = finds_red(red());
    let mut loaded = fresh(
        cache.path(),
        settings(true, 0.5),
        true,
        Some((CYL1, m)),
        &resolve,
    );
    assert_eq!(frame(&mut r), frame(&mut loaded));
}

#[test]
fn replacing_the_device_clears_the_feature_values() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path(), FEATURE_DATA, settings(true, 0.5));
    frame(&mut r);
    let clears = render3d::counters::feature_cache_clears();
    r.rebuild_device_on(Gpu::new_warp().unwrap()).unwrap();
    assert!(render3d::counters::feature_cache_clears() > clears);
    r.load_parsed(&parse(&fixture("TestNifFile_Furniture_Col_SE.nif")), &none);
    drain(&mut r);
    assert_eq!(statuses(&r), vec![ShapeStatus::Drawing; 2]);
    let mut fresh = fresh(cache.path(), settings(true, 0.5), true, None, &none);
    assert_eq!(frame(&mut r), frame(&mut fresh));
}
