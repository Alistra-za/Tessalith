//! Deferred composite (v2 Phase D, D4): after the opaque DEFERRED draws, CS's DeferredCompositeCS runs into RT0
//! (MainRW), then blended shapes draw forward on top. The stand-in composite adds Specular x NormalRoughness.x under
//! STANDIN_COMPOSITE_ADD and is a passthrough otherwise.
mod common;
use common::{cache_files, plane_shape, renderer, renderer_at, standin_root, FLAT, IDENT};
use nif::props::Alpha;
use render3d::composite::Composite;
use render3d::scene::Scene;
use render3d::{EditKind, Renderer, ShapeId};

/// The stand-in's RT4 (Specular) marker; its RT2.x (NormalRoughness) is 1.
const M4: [f32; 3] = [0.5, 0.25, 0.125];
const ADD: &str = "STANDIN_COMPOSITE_ADD";

fn feats(extra: &[&'static str]) -> Vec<&'static str> {
    FLAT.iter().copied().chain(extra.iter().copied()).collect()
}

fn px(v: &[f32], w: usize, x: usize, y: usize) -> [f32; 4] {
    v[(y * w + x) * 4..][..4].try_into().unwrap()
}

fn bits(p: [f32; 4]) -> [u32; 4] {
    p.map(f32::to_bits)
}

/// `base + M4` as RT0 (R16G16B16A16_FLOAT) stores it, alpha 1.
fn plus_m4(base: [f32; 4]) -> [f32; 4] {
    let f = |a: f32, b: f32| half::f16::from_f32(a + b).to_f32();
    [f(base[0], M4[0]), f(base[1], M4[1]), f(base[2], M4[2]), 1.0]
}

fn loaded(
    cache: &std::path::Path,
    features: &[&str],
    shapes: Vec<render3d::ParsedShape>,
) -> Renderer {
    let mut r = renderer(cache, features);
    load(&mut r, shapes);
    r
}

fn load(r: &mut Renderer, shapes: Vec<render3d::ParsedShape>) {
    let parsed = render3d::ParsedNif {
        shapes,
        ..Default::default()
    };
    let rep = r.load_parsed(&parsed, &|_| None);
    assert!(
        rep.errors.is_empty() && rep.compile_errors.is_empty(),
        "{rep:?}"
    );
}

fn opaque() -> render3d::ParsedShape {
    plane_shape(0, IDENT, [0.25, 0.125, 0.0], 1)
}

fn blended(id: u32) -> render3d::ParsedShape {
    let mut s = plane_shape(id, IDENT, [0.0, 0.0, 1.0], 1);
    s.material.alpha = Some(Alpha {
        flags: 0x00ED,
        threshold: 0,
    });
    s
}

fn has_deferred(r: &mut Renderer, id: u32) -> bool {
    r.draw_diag(ShapeId(id))
        .unwrap()
        .0
        .iter()
        .any(|(k, _)| k == "DEFERRED")
}

#[test]
fn composite_runs_on_warp_with_stub_inputs() {
    let gpu = render3d::device::Gpu::new_warp().unwrap();
    assert!(
        Composite::typed_uav_load(&gpu),
        "WARP reads RGBA16F through a UAV"
    );
    let cache = tempfile::tempdir().unwrap();
    let mut r = loaded(cache.path(), &feats(&[ADD]), vec![opaque()]);
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let fwd = r.read_mrt(0).unwrap();
    let (base, corner) = (px(&fwd, 64, 32, 32), px(&fwd, 64, 0, 0));
    assert_ne!(base, corner, "the plane covers the centre");
    r.set_deferred(true).unwrap();
    assert_eq!(r.deferred_error(), None);
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let rt0 = r.read_mrt(0).unwrap();
    // b5 BufferDim written (else every thread exits), t0/t2 bound; t4 (the deferred depth) is bound but reaches only
    // u1 without STANDIN_COMPOSITE_DEPTH, as CS reads depth outside DYNAMIC_CUBEMAPS only for MotionVectorsRW.
    assert_eq!(px(&rt0, 64, 32, 32), plus_m4(base));
    assert_eq!(
        bits(px(&rt0, 64, 0, 0)),
        bits(corner),
        "no deferred draw: unchanged"
    );
    assert_eq!(r.composite_builds(), 1);
    assert_eq!(r.bound_cs_views(), 0, "the dispatch unbinds what it bound");
}

/// Opaque o (deferred) and blended b (forward, alpha 0.5: the stand-in returns base.a x 0.5) overlap at the centre:
/// the composite adds s to o before b blends, so D = lerp(o + s, b, a) = F + (1 - a)s, F the forward frame.
#[test]
fn blended_shapes_draw_forward_after_the_composite() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = loaded(cache.path(), &feats(&[ADD]), vec![opaque(), blended(1)]);
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let fwd = r.read_mrt(0).unwrap();
    r.set_deferred(true).unwrap();
    r.render(&Scene::neutral(), 64, 64).unwrap();
    assert!(!has_deferred(&mut r, 1), "blended stays forward");
    let d = r.read_mrt(0).unwrap();
    let (f, got) = (px(&fwd, 64, 32, 32), px(&d, 64, 32, 32));
    let a = 0.5;
    for k in 0..3 {
        let want = f[k] + (1.0 - a) * M4[k];
        assert!((got[k] - want).abs() <= 2e-3, "ch {k}: {got:?} vs {want}");
    }
    let after = (0..3)
        .map(|k| (got[k] - (f[k] + M4[k])).abs())
        .fold(0.0, f32::max);
    assert!(after > 0.02, "composited after the blend: {got:?} vs {f:?}");
    // Where no DEFERRED draw wrote (RT7 = 0), the frame is the forward one.
    let rt7 = r.read_mrt(7).unwrap();
    for p in 0..64 * 64 {
        if rt7[p * 4] == 0.0 {
            assert_eq!(
                bits(px(&d, 64, p % 64, p / 64)),
                bits(px(&fwd, 64, p % 64, p / 64)),
                "pixel {p}"
            );
        }
    }
}

/// A stand-in copy whose composite is `composite` (None = no file).
fn shaders_with(composite: Option<&str>) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::copy(
        standin_root().join("Lighting.hlsl"),
        d.path().join("Lighting.hlsl"),
    )
    .unwrap();
    if let Some(c) = composite {
        std::fs::write(d.path().join("DeferredCompositeCS.hlsl"), c).unwrap();
    }
    d
}

#[test]
fn composite_compile_failure_falls_back_to_forward() {
    const P: &str = "Deferred preview unavailable: ";
    // (i) the composite does not compile.
    let shaders = shaders_with(Some("this is not hlsl"));
    let cache = tempfile::tempdir().unwrap();
    let mut r = renderer_at(shaders.path(), cache.path(), FLAT);
    load(&mut r, vec![opaque()]);
    let a = r.render(&Scene::neutral(), 64, 64).unwrap();
    assert!(a.chunks(4).any(|p| p != &a[..4]), "the plane shows");
    let e = r.set_deferred(true).unwrap_err();
    assert!(e.starts_with(P) && e.len() > P.len(), "{e}");
    assert!(!r.deferred());
    assert_eq!(r.deferred_error(), Some(e.as_str()));
    assert_eq!(r.render(&Scene::neutral(), 64, 64).unwrap(), a);

    // (ii) no composite file.
    let shaders = shaders_with(None);
    let mut r = renderer_at(shaders.path(), cache.path(), FLAT);
    load(&mut r, vec![opaque()]);
    let e = r.set_deferred(true).unwrap_err();
    assert!(
        e.starts_with(P) && e.contains("DeferredCompositeCS.hlsl"),
        "{e}"
    );
    assert!(!r.deferred());

    // (iii) late: the composite breaks after deferred mode is on; render falls back, never Err.
    let mut r = loaded(cache.path(), &feats(&[ADD]), vec![opaque()]);
    r.set_deferred(true).unwrap();
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let broken = feats(&[ADD, "STANDIN_COMPOSITE_BROKEN"]);
    r.set_features(broken.iter().map(|s| s.to_string()).collect());
    let f = r.render(&Scene::neutral(), 64, 64).unwrap();
    assert!(!r.deferred());
    let e = r.deferred_error().unwrap();
    assert!(
        e.starts_with(P) && e.contains("STANDIN_COMPOSITE_BROKEN"),
        "{e}"
    );
    assert_eq!(r.target_dims().len(), 2, "forward target");
    let fresh = loaded(cache.path(), &broken, vec![opaque()]).render(&Scene::neutral(), 64, 64);
    assert_eq!(f, fresh.unwrap());
}

#[test]
fn cbuffer_edit_in_deferred_mode_compiles_nothing() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = loaded(cache.path(), &feats(&[ADD]), vec![opaque()]);
    r.set_deferred(true).unwrap();
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let files = cache_files(cache.path());
    let mut edited = opaque();
    edited.material.params.emissive_color = [0.0, 0.25, 0.5];
    assert_eq!(
        r.set_material(ShapeId(0), edited.material.clone(), &|_| None),
        Ok(EditKind::Cbuffer)
    );
    for _ in 0..3 {
        r.render(&Scene::neutral(), 64, 64).unwrap();
    }
    assert_eq!(cache_files(cache.path()), files);
    assert_eq!(r.composite_builds(), 1);
    let mut fwd = loaded(cache.path(), &feats(&[ADD]), vec![edited]);
    fwd.render(&Scene::neutral(), 64, 64).unwrap();
    let new = px(&fwd.read_mrt(0).unwrap(), 64, 32, 32);
    assert_eq!(px(&r.read_mrt(0).unwrap(), 64, 32, 32), plus_m4(new));
}

/// Step-1 record: the bundled composite compiles with CSHADER + ENABLE_LL; prints its reflection.
#[test]
fn bundled_composite_reflects() {
    let gpu = render3d::device::Gpu::new().unwrap();
    println!(
        "adapter {} typed load {}",
        gpu.adapter,
        Composite::typed_uav_load(&gpu)
    );
    let src = render3d::source::SourceSet::new(render3d::ShaderSource::Bundled);
    let cache = tempfile::tempdir().unwrap();
    let t = std::time::Instant::now();
    let c = Composite::new(
        &gpu,
        &src,
        &["CSHADER".into(), "ENABLE_LL".into()],
        cache.path(),
    )
    .unwrap();
    println!("built in {:?}", t.elapsed());
    let r = &c.reflection;
    println!("srvs {:?}", r.srvs);
    println!("uavs {:?}", r.uavs);
    println!(
        "cbuffers {:?}",
        r.cbuffers
            .iter()
            .map(|c| (&c.name, c.slot, c.size))
            .collect::<Vec<_>>()
    );
    println!("threads {:?}; unbound {:?}", r.threads, c.unbound);
    let srvs: Vec<(&str, u32)> = r.srvs.iter().map(|s| (s.0.as_str(), s.1)).collect();
    assert_eq!(
        srvs,
        [
            ("SpecularTexture", 0),
            ("NormalRoughnessTexture", 2),
            ("DepthTexture", 4)
        ]
    );
    assert_eq!(r.threads, [8, 8, 1]);
}

/// D5 step 0: the bundled composite with the A_DC defines reflects exactly what frame246061's composite.json binds
/// (t0, t2, t4 depth, t5, t7 cube; t6 EnvTexture is stripped) and one sampler, s0 LinearSampler.
#[test]
fn bundled_dc_composite_reflects() {
    use render3d::compile::SrvKind;
    let gpu = render3d::device::Gpu::new().unwrap();
    let src = render3d::source::SourceSet::new(render3d::ShaderSource::Bundled);
    let cache = tempfile::tempdir().unwrap();
    let defines = [
        "CSHADER",
        "DYNAMIC_CUBEMAPS",
        "ENABLE_LL",
        "CS_GAME_GAMMA=1.600000024",
    ]
    .map(String::from);
    let c = Composite::new(&gpu, &src, &defines, cache.path()).unwrap();
    let r = &c.reflection;
    println!("srvs {:?}\nsamplers {:?}", r.srvs, r.samplers);
    let srvs: Vec<(&str, u32, SrvKind)> = r.srvs.iter().map(|s| (s.0.as_str(), s.1, s.2)).collect();
    assert_eq!(
        srvs,
        [
            ("SpecularTexture", 0, SrvKind::Tex2D),
            ("NormalRoughnessTexture", 2, SrvKind::Tex2D),
            ("DepthTexture", 4, SrvKind::Tex2D),
            ("ReflectanceTexture", 5, SrvKind::Tex2D),
            ("EnvReflectionsTexture", 7, SrvKind::Cube),
        ]
    );
    assert_eq!(r.samplers, [("LinearSampler".to_string(), 0)]);
    assert!(c.needs_env());
    if let Ok(root) = std::env::var("SDC_GOLDEN") {
        let p = std::path::Path::new(&root)
            .join("Skyrim_AE_1.6.1170_frame246061/composite/composite.json");
        let j: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let bound: Vec<(String, u32)> = j["srvs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s["name"].as_str().unwrap().into(),
                    s["bind"].as_u64().unwrap() as u32,
                )
            })
            .collect();
        let refl: Vec<(String, u32)> = r.srvs.iter().map(|s| (s.0.clone(), s.1)).collect();
        assert_eq!(refl, bound, "frame246061 composite.json");
    }
}

/// D-P12: a late composite failure with async compilation on still gives a complete forward frame at once: the
/// forward programs are rebuilt synchronously, and no DEFERRED program (tinted here) draws into the forward target.
#[test]
fn late_composite_failure_in_async_mode_draws_forward_at_once() {
    let cache = tempfile::tempdir().unwrap();
    let tint = feats(&[ADD, "STANDIN_DEFERRED_TINT"]);
    let mut r = loaded(cache.path(), &tint, vec![opaque()]);
    r.set_deferred(true).unwrap();
    r.render(&Scene::neutral(), 64, 64).unwrap();
    r.set_async_compile(true);
    let broken = feats(&[ADD, "STANDIN_DEFERRED_TINT", "STANDIN_COMPOSITE_BROKEN"]);
    r.set_features(broken.iter().map(|s| s.to_string()).collect());
    let f = r.render(&Scene::neutral(), 64, 64).unwrap();
    assert!(!r.deferred());
    assert!(r.deferred_error().is_some());
    let fresh = loaded(cache.path(), &broken, vec![opaque()]).render(&Scene::neutral(), 64, 64);
    let fresh = fresh.unwrap();
    let diff = f
        .chunks(4)
        .zip(fresh.chunks(4))
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(diff, 0, "pixels that differ from a fresh forward frame");
}

/// D-P13: toggling deferred off in async mode keeps the deferred frame (target, composite) while any draw still holds
/// a DEFERRED program, so opaque shapes never vanish; the frame goes forward once every program has landed.
#[test]
fn toggle_off_in_async_mode_keeps_the_deferred_frame_until_forward_lands() {
    let cache = tempfile::tempdir().unwrap();
    let tint = feats(&[ADD, "STANDIN_DEFERRED_TINT"]);
    // Deferred before the load: only DEFERRED programs exist, so the forward ones must compile after the toggle.
    let mut r = renderer(cache.path(), &tint);
    r.set_deferred(true).unwrap();
    load(&mut r, vec![opaque()]);
    let d = r.render(&Scene::neutral(), 64, 64).unwrap();
    r.set_async_compile(true);
    r.set_deferred(false).unwrap();
    assert_eq!(r.render(&Scene::neutral(), 64, 64).unwrap(), d);
    assert_eq!(r.target_dims().len(), 10);
    for j in r.take_jobs() {
        r.apply_compiled(render3d::run_job(j));
    }
    let f = r.render(&Scene::neutral(), 64, 64).unwrap();
    assert_eq!(r.target_dims().len(), 2);
    let fresh = loaded(cache.path(), &tint, vec![opaque()]).render(&Scene::neutral(), 64, 64);
    assert!(
        f == fresh.unwrap(),
        "the forward frame after the programs land"
    );
    assert!(
        f != d,
        "the tint shows the deferred frame was the deferred one"
    );
}

/// D-P36 (F4): toggled off in async mode, a shape whose forward compile fails keeps only its DEFERRED draw, which a
/// forward frame never draws: it must not report that its previous draw is on screen.
#[test]
fn a_dropped_deferred_draw_does_not_report_showing_previous() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = renderer(cache.path(), &feats(&["STANDIN_FORWARD_BROKEN"]));
    r.set_deferred(true).unwrap();
    load(&mut r, vec![opaque()]);
    r.render(&Scene::neutral(), 64, 64).unwrap();
    r.set_async_compile(true);
    r.set_deferred(false).unwrap();
    for j in r.take_jobs() {
        r.apply_compiled(render3d::run_job(j));
    }
    r.render(&Scene::neutral(), 64, 64).unwrap();
    assert_eq!(r.target_dims().len(), 2, "the frame is forward");
    match &r.shapes()[0].status {
        render3d::ShapeStatus::Failed {
            showing_previous, ..
        } => assert!(!showing_previous, "its DEFERRED draw is not on screen"),
        s => panic!("the forward compile fails: {s:?}"),
    }
}

/// D-P14: toggled off in async mode, then a define change before the forward programs land: the composite is stale,
/// so the forward programs are built at once with the new defines and the frame is complete and forward.
#[test]
fn define_change_during_async_toggle_off_settles_forward_at_once() {
    let cache = tempfile::tempdir().unwrap();
    let tint = feats(&[ADD, "STANDIN_DEFERRED_TINT"]);
    let mut r = renderer(cache.path(), &tint);
    r.set_deferred(true).unwrap();
    load(&mut r, vec![opaque()]);
    r.render(&Scene::neutral(), 64, 64).unwrap();
    r.set_async_compile(true);
    r.set_deferred(false).unwrap();
    let changed = feats(&["STANDIN_DEFERRED_TINT"]);
    r.set_features(changed.iter().map(|s| s.to_string()).collect());
    let f = r.render(&Scene::neutral(), 64, 64).unwrap();
    assert_eq!(r.target_dims().len(), 2);
    let fresh = loaded(cache.path(), &changed, vec![opaque()]).render(&Scene::neutral(), 64, 64);
    let fresh = fresh.unwrap();
    let diff = f
        .chunks(4)
        .zip(fresh.chunks(4))
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(diff, 0, "pixels that differ from a fresh forward frame");
}

const DEPTH: &str = "STANDIN_COMPOSITE_DEPTH";
const DC: &str = "DYNAMIC_CUBEMAPS";
/// The stand-in's RT5 (Reflectance) marker.
const M5: [f32; 3] = [0.25, 0.125, 0.5];

/// The environment a frame with the neutral scene reflects: the procedural one of its ambient (solid background).
fn env_image() -> render3d::hdri::Hdr {
    render3d::hdri::procedural(&Scene::neutral().ambient6)
}

/// The 1×1 mip of face +Z of the neutral scene's env cube at yaw 0, as the GPU stores it (RGBA16F).
fn env_last_z() -> [f32; 4] {
    env_last_z_of(&env_image())
}

fn env_last_z_of(img: &render3d::hdri::Hdr) -> [f32; 4] {
    let faces = render3d::hdri::cube_faces(img, 256, 0.0);
    let chains = render3d::hdri::specular_chain(&faces, 256).unwrap();
    chains[4].last().unwrap()[0].map(|v| half::f16::from_f32(v).to_f32())
}

fn f16(v: f32) -> f32 {
    half::f16::from_f32(v).to_f32()
}

/// The deferred depth is bound to DepthTexture: with STANDIN_COMPOSITE_DEPTH a pixel no draw covered (cleared depth
/// 1.0) gains exactly 1.
#[test]
fn composite_reads_the_bound_depth() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = loaded(cache.path(), &feats(&[DEPTH]), vec![opaque()]);
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let corner = px(&r.read_mrt(0).unwrap(), 64, 0, 0);
    r.set_deferred(true).unwrap();
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let got = px(&r.read_mrt(0).unwrap(), 64, 0, 0);
    let want = [
        f16(corner[0] + 1.0),
        f16(corner[1] + 1.0),
        f16(corner[2] + 1.0),
        1.0,
    ];
    assert_eq!(bits(got), bits(want), "{got:?} vs {want:?}");
    assert_eq!(r.bound_cs_views(), 0);
}

/// DYNAMIC_CUBEMAPS: the composite adds RT5 × the env cube's level-15 +Z sample (the neutral scene's procedural cube, yaw 0).
#[test]
fn dc_composite_adds_reflectance_times_the_env_cube() {
    let cache = tempfile::tempdir().unwrap();
    let mut fwd = loaded(cache.path(), FLAT, vec![opaque()]);
    fwd.render(&Scene::neutral(), 64, 64).unwrap();
    let base = px(&fwd.read_mrt(0).unwrap(), 64, 32, 32);
    let mut r = loaded(cache.path(), &feats(&[DC]), vec![opaque()]);
    r.set_deferred(true).unwrap();
    assert_eq!(r.deferred_error(), None);
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let e = env_last_z();
    let got = px(&r.read_mrt(0).unwrap(), 64, 32, 32);
    let sums: Vec<f32> = (0..3).map(|k| base[k] + M5[k] * e[k]).collect();
    assert_store(got, [sums[0], sums[1], sums[2], 1.0]);
    assert_eq!(r.bound_cs_views(), 0);
}

/// `got` (an RGBA16F store) equals each exact f32 `sum` rounded to a half, bit for bit: the nearest-even half or the half
/// toward zero. D3D11 lets a float-to-f16 store round either way, and WARP rounds toward zero on any inexact sum, not
/// only on ties (Note DL: the mirrored HDRI's env cube gave non-tie sums). The sums must be exact in f32 (a power of two
/// times an f16 plus an f16).
fn assert_store(got: [f32; 4], sum: [f32; 4]) {
    for k in 0..4 {
        let near = f16(sum[k]);
        let ok = got[k].to_bits() == near.to_bits() || got[k] == f16_toward_zero(sum[k]);
        assert!(ok, "ch {k}: {got:?}, exact {:?} -> {near}", sum);
    }
}

/// `v` (positive) rounded to a half toward zero.
fn f16_toward_zero(v: f32) -> f32 {
    let h = half::f16::from_f32(v);
    if h.to_f32() > v {
        half::f16::from_bits(h.to_bits() - 1).to_f32()
    } else {
        h.to_f32()
    }
}

#[test]
fn a_store_may_round_to_nearest_or_toward_zero_and_nothing_else() {
    // 0.5272827: the Note DL D5 R channel; nearest 0.52734375, toward zero 0.52685547 (WARP).
    let sum = [0.527_282_7, 0.0, 0.0, 1.0];
    assert_store([0.527_343_75, 0.0, 0.0, 1.0], sum);
    assert_store([0.526_855_47, 0.0, 0.0, 1.0], sum);
    // two halves below is neither
    assert!(std::panic::catch_unwind(|| assert_store([0.526_367_2, 0.0, 0.0, 1.0], sum)).is_err());
}

/// Views bound to the compute stage of `gpu` (SRVs 0..20 + UAVs 0..8).
fn cs_views(gpu: &render3d::device::Gpu) -> usize {
    use windows::Win32::Graphics::Direct3D11::{
        ID3D11ShaderResourceView, ID3D11UnorderedAccessView,
    };
    let mut s: [Option<ID3D11ShaderResourceView>; 20] = Default::default();
    let mut u: [Option<ID3D11UnorderedAccessView>; 8] = Default::default();
    // SAFETY: `s` and `u` are live arrays of exactly the 20 and 8 slots asked for, which the getters fill.
    unsafe {
        gpu.ctx.CSGetShaderResources(0, Some(&mut s));
        gpu.ctx.CSGetUnorderedAccessViews(0, Some(&mut u));
    }
    s.iter().flatten().count() + u.iter().flatten().count()
}

#[test]
fn composite_without_env_input_fails_closed() {
    use render3d::composite::Inputs;
    use render3d::device::{Gpu, Target};
    let gpu = Gpu::new_warp().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let src = render3d::source::SourceSet::new(render3d::ShaderSource::Folder(standin_root()));
    let c = Composite::new(&gpu, &src, &["CSHADER".into(), DC.into()], cache.path()).unwrap();
    assert!(c.needs_env());
    let t = Target::new_deferred(&gpu, 16, 16).unwrap();
    let e = c
        .dispatch(
            &gpu,
            &t,
            &Inputs {
                depth: t.depth_srv.as_ref(),
                env: None,
                sampler: None,
            },
        )
        .unwrap_err();
    assert!(e.contains("EnvReflectionsTexture"), "{e}");
    assert_eq!(cs_views(&gpu), 0);
    let plain = Composite::new(&gpu, &src, &["CSHADER".into()], cache.path()).unwrap();
    assert!(!plain.needs_env());
}

/// Built in `render` only when something reads it (the DC composite or a forward env register), once per yaw.
#[test]
fn env_cube_is_built_once_per_yaw() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = loaded(cache.path(), &feats(&[DC]), vec![opaque()]);
    r.set_deferred(true).unwrap();
    let mut s = Scene::neutral();
    r.render(&s, 64, 64).unwrap();
    r.render(&s, 64, 64).unwrap();
    assert_eq!(r.env_builds(), 1);
    // The procedural environment is unturned (as the solid ambient is): a sun drag rebuilds nothing.
    s.env_yaw = 0.5;
    r.render(&s, 64, 64).unwrap();
    assert_eq!(r.env_builds(), 1, "a yaw change on a solid background");
    // An HDRI turns with env_yaw: a new yaw is a new cube.
    s.background = render3d::scene::Background::Hdri(common::test_env());
    r.render(&s, 64, 64).unwrap();
    assert_eq!(r.env_builds(), 2, "the HDRI is another source");
    s.env_yaw = 1.0;
    r.render(&s, 64, 64).unwrap();
    assert_eq!(r.env_builds(), 3, "a yaw change on an HDRI background");
    let mut plain = loaded(cache.path(), &feats(&[ADD]), vec![opaque()]);
    plain.set_deferred(true).unwrap();
    plain.render(&Scene::neutral(), 64, 64).unwrap();
    assert_eq!(plain.env_builds(), 0);
}

/// With a solid background the env cube is the procedural environment of `ambient6`: built once, rebuilt when the
/// ambient changes, not when the frame is unchanged or the yaw turns (it is unturned, like the ambient); and the reflection it gives follows the ambient.
#[test]
fn solid_frames_reflect_the_procedural_environment() {
    let cache = tempfile::tempdir().unwrap();
    let mut plain = loaded(cache.path(), FLAT, vec![opaque()]);
    plain.render(&Scene::neutral(), 64, 64).unwrap();
    let base = px(&plain.read_mrt(0).unwrap(), 64, 32, 32);
    let mut r = loaded(cache.path(), &feats(&[DC]), vec![opaque()]);
    let mut s = Scene::neutral();
    r.render(&s, 64, 64).unwrap();
    r.render(&s, 64, 64).unwrap();
    assert_eq!(
        r.env_builds(),
        1,
        "built once, an unchanged frame reuses it"
    );
    s.ambient6 = s.ambient6.map(|c| c.map(|v| v * 2.0));
    r.render(&s, 64, 64).unwrap();
    assert_eq!(r.env_builds(), 2, "a new ambient rebuilds");
    let e = env_last_z_of(&render3d::hdri::procedural(&s.ambient6));
    let got = px(&r.read_mrt(0).unwrap(), 64, 32, 32);
    assert_store(
        got,
        [base[0] + e[0], base[1] + e[1], base[2] + e[2], base[3]],
    );
    r.render(&s, 64, 64).unwrap();
    assert_eq!(r.env_builds(), 2);
    s.env_yaw = 0.5;
    r.render(&s, 64, 64).unwrap();
    assert_eq!(
        r.env_builds(),
        2,
        "a yaw change does not rebuild the unturned cube"
    );
}

/// R3: a forward DC draw reads the env cube at its EnvReflectionsTexture register (the stand-in adds its level-15 +Z
/// sample under DYNAMIC_CUBEMAPS && STANDIN_FLAT, forward only).
#[test]
fn forward_dc_draw_samples_the_env_cube() {
    let cache = tempfile::tempdir().unwrap();
    let mut plain = loaded(cache.path(), FLAT, vec![opaque()]);
    plain.render(&Scene::neutral(), 64, 64).unwrap();
    let base = px(&plain.read_mrt(0).unwrap(), 64, 32, 32);
    let mut r = loaded(cache.path(), &feats(&[DC]), vec![opaque()]);
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let e = env_last_z();
    let got = px(&r.read_mrt(0).unwrap(), 64, 32, 32);
    assert_store(
        got,
        [base[0] + e[0], base[1] + e[1], base[2] + e[2], base[3]],
    );
    assert_eq!(r.env_builds(), 1);
}

/// Review M7: the forward EnvTexture register (CS t31) gets the env cube too (stand-in STANDIN_ENV_T31 samples t31
/// instead of t30).
#[test]
fn forward_dc_draw_samples_env_texture_t31() {
    let cache = tempfile::tempdir().unwrap();
    let mut plain = loaded(cache.path(), FLAT, vec![opaque()]);
    plain.render(&Scene::neutral(), 64, 64).unwrap();
    let base = px(&plain.read_mrt(0).unwrap(), 64, 32, 32);
    let mut r = loaded(
        cache.path(),
        &feats(&[DC, "STANDIN_ENV_T31"]),
        vec![opaque()],
    );
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let e = env_last_z();
    let got = px(&r.read_mrt(0).unwrap(), 64, 32, 32);
    assert_store(
        got,
        [base[0] + e[0], base[1] + e[1], base[2] + e[2], base[3]],
    );
}

/// Review M6: the composite's own sampler goes only to `LinearSampler`; any other reflected sampler is an error.
#[test]
fn composite_with_an_unknown_sampler_fails_closed() {
    let gpu = render3d::device::Gpu::new_warp().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let src = render3d::source::SourceSet::new(render3d::ShaderSource::Folder(standin_root()));
    let defines = ["CSHADER", DC, "STANDIN_COMPOSITE_SAMPLER2"].map(String::from);
    let e = Composite::new(&gpu, &src, &defines, cache.path())
        .err()
        .expect("unknown sampler");
    assert!(e.contains("PointSampler"), "{e}");
}

/// Review M4: a failed env-cube build is an Err once, then remembered for its source (no rebuild every frame, the frame
/// draws with no reflection); a new source (here another ambient) tries again. The failure is faked with a cube size that is not a power of two.
#[test]
fn failed_env_cube_build_is_not_retried_for_the_same_yaw() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = loaded(cache.path(), &feats(&[DC]), vec![opaque()]);
    r.set_deferred(true).unwrap();
    r.set_env_size(100);
    let mut s = Scene::neutral();
    let e = r.render(&s, 64, 64).unwrap_err();
    assert!(e.contains("power of two"), "{e}");
    r.render(&s, 64, 64).unwrap();
    assert_eq!(r.env_builds(), 0);
    s.ambient6[0] = [0.5; 3];
    assert!(r.render(&s, 64, 64).is_err(), "a new source tries again");
    r.set_env_size(render3d::hdri::ENV_SIZE);
    s.ambient6[0] = [0.6; 3];
    r.render(&s, 64, 64).unwrap();
    assert_eq!(r.env_builds(), 1);
}

/// R2: an unbound env cube (default) is 2×2 black, so Lighting's DC marker test (a 1×1 cube, Lighting.hlsl:2024-2046)
/// never mistakes a missing cube for CS's dynamic cubemap.
#[test]
fn missing_env_cube_is_not_the_dc_marker() {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D11::{ID3D11Texture2D, D3D11_TEXTURE2D_DESC};
    let gpu = render3d::device::Gpu::new_warp().unwrap();
    let v = render3d::textures::default_srv(&gpu, render3d::compile::SrvKind::Cube, [0, 0, 0, 255])
        .unwrap();
    let mut d = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `v` is a live view on `gpu`'s device and `d` is a writable desc out-parameter.
    unsafe {
        v.GetResource()
            .unwrap()
            .cast::<ID3D11Texture2D>()
            .unwrap()
            .GetDesc(&mut d)
    };
    assert_eq!((d.Width, d.Height, d.ArraySize, d.MipLevels), (2, 2, 6, 1));
}

/// A stand-in SpecularIrradianceCS with CS's interface (one cube SRV, one RWTexture2DArray, one sampler, `roughness`):
/// writes (roughness, face / 8, the input's 1×1 +X texel, 1), so a test sees which level and face each dispatch wrote
/// and that the input is bound.
const MARK_PREFILTER: &str = r#"
cbuffer SpecularMapFilterSettings : register(b0) { float roughness; };
TextureCube inputTexture : register(t0);
RWTexture2DArray<float4> outputTexture : register(u0);
SamplerState linear_wrap_sampler : register(s0);
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID) {
    uint w, h, d;
    outputTexture.GetDimensions(w, h, d);
    if (id.x >= w || id.y >= h) return;
    float x = inputTexture.SampleLevel(linear_wrap_sampler, float3(1, 0, 0), 99).r;
    outputTexture[id] = float4(roughness, id.z / 8.0, x, 1);
}
"#;

/// The stand-in with `prefilter` as DynamicCubemaps/SpecularIrradianceCS.hlsl.
fn shaders_with_prefilter(prefilter: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    for f in ["Lighting.hlsl", "DeferredCompositeCS.hlsl"] {
        std::fs::copy(standin_root().join(f), d.path().join(f)).unwrap();
    }
    std::fs::create_dir(d.path().join("DynamicCubemaps")).unwrap();
    std::fs::write(
        d.path().join(render3d::composite::Prefilter::SOURCE),
        prefilter,
    )
    .unwrap();
    d
}

/// Red of `img`'s cube's 1×1 box mip of face +X at yaw 0, as RGBA16F stores it.
fn last_box_x(img: &render3d::hdri::Hdr, size: u32) -> f32 {
    let faces = render3d::hdri::cube_faces(img, size, 0.0);
    let chain = render3d::hdri::mip_chain(&faces[0], size).unwrap();
    f16(chain.last().unwrap()[0][0])
}

/// Note GM1: one dispatch per level 1.. at roughness L / (levels − 1) over all six faces, mip 0 kept as the input, the
/// input cube bound, and nothing left bound afterwards.
#[test]
fn gpu_prefilter_writes_each_level_at_its_roughness() {
    use render3d::composite::{EnvMaps, Prefilter};
    let gpu = render3d::device::Gpu::new_warp().unwrap();
    let (shaders, cache) = (
        shaders_with_prefilter(MARK_PREFILTER),
        tempfile::tempdir().unwrap(),
    );
    let src = render3d::source::SourceSet::new(render3d::ShaderSource::Folder(
        shaders.path().to_path_buf(),
    ));
    let mut p = Prefilter::new(&gpu, &src, &["CSHADER".into()], cache.path()).unwrap();
    let img = &env_image();
    let e = EnvMaps::new_gpu(&gpu, &mut p, img, 16, 0.0).unwrap();
    assert_eq!(cs_views(&gpu), 0);
    let faces = render3d::hdri::cube_faces(img, 16, 0.0);
    let x = last_box_x(img, 16);
    for f in 0..6u32 {
        let mip0 = render3d::textures::read_cube_level(&gpu, &e.env, f, 0).unwrap();
        let want: Vec<[f32; 4]> = faces[f as usize].iter().map(|p| p.map(f16)).collect();
        assert_eq!(mip0, want, "face {f} mip 0");
        for l in 1..5u32 {
            let got = render3d::textures::read_cube_level(&gpu, &e.env, f, l).unwrap();
            let want = [l as f32 / 4.0, f16(f as f32 / 8.0), x, 1.0];
            assert_eq!(got.len(), (16usize >> l).pow(2));
            assert!(
                got.iter().all(|p| *p == want),
                "face {f} level {l}: {:?}",
                got[0]
            );
        }
    }
}

/// Note GM1: an install whose prefilter has another interface is an Err (the renderer keeps the CPU chain).
#[test]
fn prefilter_with_an_unknown_interface_fails_closed() {
    let gpu = render3d::device::Gpu::new_warp().unwrap();
    let two_srvs = MARK_PREFILTER
        .replace(
            "TextureCube inputTexture : register(t0);",
            "TextureCube inputTexture : register(t0); TextureCube other : register(t1);",
        )
        .replace(
            ".r;",
            ".r + other.SampleLevel(linear_wrap_sampler, float3(1, 0, 0), 0).r;",
        );
    let (shaders, cache) = (
        shaders_with_prefilter(&two_srvs),
        tempfile::tempdir().unwrap(),
    );
    let src = render3d::source::SourceSet::new(render3d::ShaderSource::Folder(
        shaders.path().to_path_buf(),
    ));
    let e = render3d::composite::Prefilter::new(&gpu, &src, &["CSHADER".into()], cache.path())
        .err()
        .expect("two SRVs");
    assert!(e.contains("2 SRVs"), "{e}");
}

/// Note GM1, end to end: with a prefilter in the shaders, the forward DC draw reads the GPU-built cube (the stand-in
/// adds the level-15 +Z sample: the last level, roughness 1, face 4).
#[test]
fn forward_dc_draw_samples_the_gpu_prefiltered_cube() {
    let cache = tempfile::tempdir().unwrap();
    let mut plain = loaded(cache.path(), FLAT, vec![opaque()]);
    plain.render(&Scene::neutral(), 64, 64).unwrap();
    let base = px(&plain.read_mrt(0).unwrap(), 64, 32, 32);
    let shaders = shaders_with_prefilter(MARK_PREFILTER);
    let mut r = renderer_at(shaders.path(), cache.path(), &feats(&[DC]));
    load(&mut r, vec![opaque()]);
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let e = [1.0, 0.5, last_box_x(&env_image(), render3d::hdri::ENV_SIZE)];
    let got = px(&r.read_mrt(0).unwrap(), 64, 32, 32);
    assert_store(
        got,
        [base[0] + e[0], base[1] + e[1], base[2] + e[2], base[3]],
    );
    assert_eq!(r.env_builds(), 1);
}

/// Note GM1/GM2 against the CPU reference on the bundled tree: CS's SpecularIrradianceCS on the GPU vs
/// [`render3d::hdri::specular_chain`] texel by texel, per level, and the GPU build time.
#[test]
fn bundled_prefilter_matches_the_cpu_chain() {
    use render3d::composite::{EnvMaps, Prefilter};
    let gpu = render3d::device::Gpu::new().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let src = render3d::source::SourceSet::new(render3d::ShaderSource::Bundled);
    let defines = ["CSHADER", "ENABLE_LL"].map(String::from);
    let mut p = Prefilter::new(&gpu, &src, &defines, cache.path()).unwrap();
    // A textured image (a bright patch on a smooth sky), so the roughness levels differ and a slip shows.
    let mut tex = common::test_image(512);
    for y in 100..140 {
        for x in 300..360 {
            tex.rgb[(y * 512 + x) * 3..][..3].copy_from_slice(&[40.0, 38.0, 30.0]);
        }
    }
    let img = &tex;
    let size = render3d::hdri::ENV_SIZE;
    EnvMaps::new_gpu(&gpu, &mut p, img, size, 0.3).unwrap();
    let t = std::time::Instant::now();
    let e = EnvMaps::new_gpu(&gpu, &mut p, img, size, 0.3).unwrap();
    let mut gpu_faces: Vec<Vec<Vec<[f32; 4]>>> = vec![];
    for f in 0..6u32 {
        let mut levels = vec![];
        for l in 0..9 {
            levels.push(render3d::textures::read_cube_level(&gpu, &e.env, f, l).unwrap());
            if f == 0 && l == 0 {
                // The first readback waits for the GPU: build + this copy.
                println!("GPU build: {:?}", t.elapsed());
            }
        }
        gpu_faces.push(levels);
    }
    let cpu =
        render3d::hdri::specular_chain(&render3d::hdri::cube_faces(img, size, 0.3), size).unwrap();
    for l in 1..9 {
        let (mut diff, mut sum) = (0.0f64, 0.0f64);
        for f in 0..6 {
            for (a, b) in gpu_faces[f][l].iter().zip(&cpu[f][l]) {
                for k in 0..3 {
                    diff += (a[k] - b[k]).abs() as f64;
                    sum += b[k].abs() as f64;
                }
            }
        }
        println!("level {l}: relative mean abs difference {:.4}", diff / sum);
        // Measured 0.0005-0.0012 (the GPU's f16 input and output); a half-texel direction slip gave 0.04-0.24.
        assert!(diff / sum < 0.005, "level {l}: {}", diff / sum);
    }
}

// ---- H18: the composite's FeatureData values are kept, not rebuilt every frame ----
// The stand-in composite reflects no FeatureData field, so these use the bundled CS, whose composite does.

/// Bundled deferred renderer with one opaque plane, `ambientMult` set to `ambient` (a settings change that leaves
/// the defines alone).
fn bundled_deferred(ambient: Option<f64>) -> Renderer {
    let mut r = common::bundled(common::shared_cache(), true, vec![opaque()]);
    if let Some(a) = ambient {
        set_ambient(&mut r, a);
    }
    r
}

fn set_ambient(r: &mut Renderer, ambient: f64) {
    let mut s = r.settings().clone();
    s.merged
        .get_mut("Linear Lighting")
        .and_then(|v| v.as_object_mut())
        .expect("the bundled defaults have a Linear Lighting section")
        .insert("ambientMult".into(), ambient.into());
    r.set_settings(s);
}

/// What a deferred frame left: RT0 as floats and the composite's cbuffers whole.
fn composite_frame(r: &mut Renderer) -> (Vec<f32>, Vec<(u32, Vec<u8>)>) {
    r.render(&Scene::neutral(), 64, 64).unwrap();
    (r.read_mrt(0).unwrap(), r.composite_cb_bytes().unwrap())
}

/// H18 parity: the composite's constants and pixels over two frames, and after a settings change that leaves the
/// defines alone, are those of a renderer built straight with those settings.
#[test]
fn composite_constants_follow_the_settings_over_frames() {
    let mut r = bundled_deferred(None);
    let first = composite_frame(&mut r);
    assert_eq!(composite_frame(&mut r), first, "a second frame");
    assert_eq!(first, composite_frame(&mut bundled_deferred(None)));
    set_ambient(&mut r, 0.5);
    let changed = composite_frame(&mut r);
    assert_ne!(
        changed.1, first.1,
        "ambientMult reaches the composite's cbuffer"
    );
    assert_eq!(changed, composite_frame(&mut bundled_deferred(Some(0.5))));
}

/// H18: lit deferred frames after the first build neither the composite's values nor its reflected field set.
#[test]
fn deferred_frames_rebuild_no_composite_values() {
    let mut r = bundled_deferred(None);
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let (values, fields) = (
        render3d::counters::feature_value_builds(),
        render3d::counters::reflected_field_builds(),
    );
    for _ in 0..2 {
        r.render(&Scene::neutral(), 64, 64).unwrap();
    }
    assert_eq!(render3d::counters::feature_value_builds() - values, 0);
    assert_eq!(render3d::counters::reflected_field_builds() - fields, 0);
}

/// D3, composite rebuild: a features change makes the composite stale, so the next frame builds a new one, and the
/// cached values go with the old one. The constants are those of a renderer whose old composite never held values.
#[test]
fn a_composite_rebuild_clears_the_feature_values() {
    let fewer = |r: &Renderer| {
        r.features()
            .iter()
            .filter(|f| f.as_str() != "EXTENDED_TRANSLUCENCY")
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut r = bundled_deferred(Some(0.5));
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let (clears, builds) = (
        render3d::counters::feature_cache_clears(),
        r.composite_builds(),
    );
    let features = fewer(&r);
    r.set_features(features.clone());
    let builds_after = render3d::counters::feature_value_builds();
    let rebuilt = composite_frame(&mut r);
    assert_eq!(r.composite_builds(), builds + 1);
    assert!(render3d::counters::feature_cache_clears() > clears);
    // One build for the new composite's values: the old composite's kept values did not carry over. Measured before
    // the reference exists, whose own builds would hide a missing drop.
    assert_eq!(render3d::counters::feature_value_builds(), builds_after + 1);
    let mut fresh = bundled_deferred(Some(0.5));
    fresh.set_features(features);
    assert_eq!(rebuilt, composite_frame(&mut fresh));
}

// ---- H17: the composite takes the frame's scene values ----

/// A composite that reflects what `Scene::write` fills by name: World and PreviousWorld, the point-light arrays, the
/// ambient values, camera and light fields, and FeatureData fields of each scalar kind (float, uint, bool). Every
/// field reaches MainRW (scaled down) so the compiler keeps it.
const PIN_COMPOSITE: &str = r#"
#if !defined(CSHADER)
#	error CSHADER is not defined
#endif
struct PinLinear { float ambientMult; float diffuseGamma; float pointLightMult; };
struct PinPbr { uint EnableMicroShadows; float MicroShadowStrength; };
struct PinHair { bool Enabled; float HairGlossiness; };
cbuffer SharedData : register(b5)
{
	float4 BufferDim;
	float4 CameraData;
	row_major float4x4 CameraViewProj;
	float4 CameraPosAdjust;
	float4 DirLightDirection;
	float4 DirLightColor;
	float Timer;
	float4 DynamicResolutionParams2;
	uint InInterior;
};
cbuffer PinGeometry : register(b2)
{
	row_major float3x4 World;
	row_major float3x4 PreviousWorld;
	float4 PointLightPosition[7];
	float4 PointLightColor[7];
	float2 NumLightNumShadowLight;
	float4 ShadowLightMaskSelect;
	row_major float3x4 DirectionalAmbient;
	float4 AmbientSHR;
	float4 AmbientSHG;
	float4 AmbientSHB;
};
cbuffer FeatureData : register(b6)
{
	PinLinear linearLightingSettings;
	PinPbr truePBRSettings;
	PinHair hairSpecularSettings;
};
RWTexture2D<float4> MainRW : register(u0);

[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID) {
	if (any(id.xy >= uint2(BufferDim.xy)))
		return;
	float4 a = BufferDim + CameraData + CameraViewProj[1] + CameraPosAdjust + DirLightDirection + DirLightColor + Timer;
	a += World[0] + World[1] + World[2] + PreviousWorld[0] + PreviousWorld[1] + PreviousWorld[2];
	for (uint k = 0; k < 7; k++)
		a += PointLightPosition[k] * (k + 1) + PointLightColor[k] * (k + 2);
	a.xy += NumLightNumShadowLight;
	a += ShadowLightMaskSelect;
	a += DirectionalAmbient[0] + DirectionalAmbient[1] + DirectionalAmbient[2] + AmbientSHR + AmbientSHG + AmbientSHB;
	a.x += linearLightingSettings.ambientMult + linearLightingSettings.diffuseGamma + linearLightingSettings.pointLightMult;
	a.y += truePBRSettings.EnableMicroShadows + truePBRSettings.MicroShadowStrength;
	a.z += hairSpecularSettings.Enabled + hairSpecularSettings.HairGlossiness;
	// The write_static constants reach only a.w, which the pixel pin does not store.
	a.w += DynamicResolutionParams2.x + DynamicResolutionParams2.w + InInterior;
	MainRW[id.xy] = float4(MainRW[id.xy].xyz + a.xyz * 0.01, 1.0);
}
"#;

/// A deferred frame on [`PIN_COMPOSITE`]: a lit scene with a nondefault camera (eye off the origin), a sun, a point
/// light, an HDRI and settings that differ from the defaults.
fn pin_renderer(cache: &std::path::Path, shaders: &std::path::Path) -> Renderer {
    let mut r = renderer_at(shaders, cache, FLAT);
    load(&mut r, vec![opaque()]);
    r.set_deferred(true).unwrap();
    set_settings_ambient(&mut r, 0.5);
    r
}

fn set_settings_ambient(r: &mut Renderer, ambient: f64) {
    let mut s = r.settings().clone();
    let m = s
        .merged
        .entry("Linear Lighting")
        .or_insert_with(|| serde_json::json!({}));
    m.as_object_mut()
        .unwrap()
        .insert("ambientMult".into(), ambient.into());
    r.set_settings(s);
}

fn pin_scene(second: bool) -> Scene {
    let mut s = Scene::neutral();
    s.camera = render3d::scene::Camera::Orbit {
        target: [0.25, 0.1, 0.0],
        yaw: if second { 1.1 } else { 0.4 },
        pitch: 0.3,
        distance: 3.0,
    };
    s.background = render3d::scene::Background::Hdri(common::test_env());
    s.env_yaw = if second { 0.9 } else { 0.3 };
    s.sun_brightness = 1.5;
    s.point_light = render3d::scene::PointLight {
        brightness: if second { 3.0 } else { 2.0 },
        radius: 5.0,
        position: [1.0, 2.0, 3.0],
    };
    s.time = 2.5;
    s
}

/// What `Scene::write` gives each cbuffer of the composite by name, with feature values computed here, whole, by slot.
fn by_name(r: &Renderer, scene: &Scene) -> Vec<(u32, Vec<u8>)> {
    let c = r.composite().expect("an active composite");
    let layouts = &c.reflection.cbuffers;
    let fields = render3d::cs_settings::reflected_fields(layouts);
    let fv = render3d::cs_settings::feature_data(r.settings(), &fields, true, false);
    let view = render3d::scene::View::new(&scene.camera, r.bounds(), 64, 64);
    assert_ne!(view.eye, [0.0; 3], "a camera off the origin");
    layouts
        .iter()
        .map(|l| {
            let mut w = render3d::cbuffer::CbWriter::new(l);
            scene.write(&mut w, &view, &IDENT, &fv);
            (l.slot, w.bytes().to_vec())
        })
        .collect()
}

#[test]
fn the_composite_writes_what_the_scene_writes_by_name() {
    let shaders = shaders_with(Some(PIN_COMPOSITE));
    let cache = tempfile::tempdir().unwrap();
    let mut r = pin_renderer(cache.path(), shaders.path());
    let scene = pin_scene(false);
    r.render(&scene, 64, 64).unwrap();
    let c = r.composite().expect("an active composite");
    let vars: Vec<(&str, render3d::compile::VarKind)> = c
        .reflection
        .cbuffers
        .iter()
        .flat_map(|l| &l.vars)
        .map(|v| (v.name.as_str(), v.kind))
        .collect();
    use render3d::compile::VarKind::{Bool, Float, Uint};
    for (name, kind) in [
        ("World", Float),
        ("PreviousWorld", Float),
        ("PointLightPosition", Float),
        ("PointLightColor", Float),
        ("NumLightNumShadowLight", Float),
        ("ShadowLightMaskSelect", Float),
        ("DirectionalAmbient", Float),
        ("AmbientSHR", Float),
        ("AmbientSHG", Float),
        ("AmbientSHB", Float),
        ("DynamicResolutionParams2", Float),
        ("InInterior", Uint),
        ("linearLightingSettings.ambientMult", Float),
        ("truePBRSettings.EnableMicroShadows", Uint),
        ("hairSpecularSettings.Enabled", Bool),
    ] {
        assert!(vars.contains(&(name, kind)), "{name} {kind:?} is reflected");
    }
    let first = r.composite_cb_bytes().unwrap();
    // The static constants, read straight from the bytes (not through `Scene::write`).
    let at = |name: &str| {
        let (slot, v) = c
            .reflection
            .cbuffers
            .iter()
            .find_map(|l| l.vars.iter().find(|v| v.name == name).map(|v| (l.slot, v)))
            .unwrap();
        let b = &first.iter().find(|(s, _)| *s == slot).unwrap().1;
        b[v.offset as usize..][..16].to_vec()
    };
    assert_eq!(
        at("DynamicResolutionParams2"),
        [1.0f32; 4].map(f32::to_le_bytes).concat()
    );
    assert_eq!(at("InInterior")[..4], 1u32.to_le_bytes());
    assert_eq!(first, by_name(&r, &scene), "first frame");
    let scene2 = pin_scene(true);
    r.render(&scene2, 64, 64).unwrap();
    let second = r.composite_cb_bytes().unwrap();
    assert_ne!(second, first, "the camera and the light moved");
    assert_eq!(second, by_name(&r, &scene2), "second frame");
}

/// Pixels of [`PIN_COMPOSITE`]'s frame, recorded before H17 changed where the composite's values come from: the
/// centre (the plane) and a corner, as RT0's float bits.
#[test]
fn the_composite_pixels_do_not_change() {
    let shaders = shaders_with(Some(PIN_COMPOSITE));
    let cache = tempfile::tempdir().unwrap();
    let mut r = pin_renderer(cache.path(), shaders.path());
    r.render(&pin_scene(false), 64, 64).unwrap();
    let rt0 = r.read_mrt(0).unwrap();
    let got = [bits(px(&rt0, 64, 32, 32)), bits(px(&rt0, 64, 0, 0))];
    assert_eq!(got, [PIN_CENTRE, PIN_CORNER]);
}

const PIN_CENTRE: [u32; 4] = [1076035584, 1067016192, 1074397184, 1065353216];
const PIN_CORNER: [u32; 4] = [1075937280, 1066401792, 1074749440, 1065353216];

/// H17: a lit deferred frame with an active composite and an HDRI integrates the ambient once, for the frame's own
/// light values. Before: once there plus once per cbuffer the composite reflects (the stand-in reflects one, so 2,
/// measured).
#[test]
fn a_lit_deferred_frame_integrates_the_ambient_once() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = loaded(cache.path(), &feats(&[ADD]), vec![opaque()]);
    r.set_deferred(true).unwrap();
    let mut s = Scene::neutral();
    s.background = render3d::scene::Background::Hdri(common::test_env());
    r.render(&s, 64, 64).unwrap();
    assert_eq!(r.composite_builds(), 1, "the composite is active");
    let before = render3d::counters::ambient_integrations();
    r.render(&s, 64, 64).unwrap();
    assert_eq!(render3d::counters::ambient_integrations() - before, 1);
}
