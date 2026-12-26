//! Live material edits on WARP with the stand-in shader. `STANDIN_FLAT` makes pixels = 0.25·diffuse +
//! EmitColor (+ 0.5 green when PBRFlags ≠ 0), so cbuffer and texture edits show without lighting saturation.
mod common;
use common::{
    cache_files, channel, covered, dds_rgba8, fixture, plane_shape, planes, renderer, FLAT, IDENT,
};
use nif::material::MaterialState;
use nif::props::Alpha;
use render3d::scene::Scene;
use render3d::{pbr_flags, Bound, EditKind, Renderer, ShapeId, ShapeStatus};

const CYL1: ShapeId = ShapeId(9);

fn material(r: &Renderer, id: ShapeId) -> MaterialState {
    r.shapes()
        .into_iter()
        .find(|s| s.id == id)
        .unwrap()
        .material
}

fn status(r: &Renderer, id: ShapeId) -> ShapeStatus {
    r.shapes().into_iter().find(|s| s.id == id).unwrap().status
}

fn furniture(cache: &std::path::Path) -> Renderer {
    let mut r = renderer(cache, FLAT);
    let rep = r.load(&fixture("TestNifFile_Furniture_Col_SE.nif"), &|_| None);
    assert_eq!(rep.shapes, 2, "{rep:?}");
    r
}

#[test]
fn unknown_id_is_an_error() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    let e = r.set_material(ShapeId(9999), MaterialState::builtin_default(), &|_| None);
    assert!(e.is_err());
}

/// 03 T-E1: emissive + UV scale on a vanilla shape → Cbuffer, next frame differs, no compile.
#[test]
fn cbuffer_edit_changes_pixels_without_a_compile() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    let before = r.render(&Scene::neutral(), 64, 64).unwrap();
    let files = cache_files(cache.path());
    let mut m = material(&r, CYL1);
    m.slsf1 |= 1 << 22; // Own_Emit: vanilla EmitColor = colour × multiple (no define reads it)
    m.params.emissive_color = [1.0, 0.0, 0.0];
    m.params.emissive_multiple = 0.5;
    m.params.uv_scale = [2.0, 2.0];
    assert_eq!(
        r.set_material(CYL1, m.clone(), &|_| None),
        Ok(EditKind::Cbuffer)
    );
    let after = r.render(&Scene::neutral(), 64, 64).unwrap();
    assert_eq!(cache_files(cache.path()), files, "nothing was compiled");
    assert!(
        channel(&after, 0) > channel(&before, 0) + 1000,
        "red rose: {} → {}",
        channel(&before, 0),
        channel(&after, 0)
    );
    assert_eq!(channel(&after, 2), channel(&before, 2), "blue untouched");
    assert_eq!(material(&r, CYL1), m);
    assert_eq!(status(&r, CYL1), ShapeStatus::Drawing);
}

#[test]
fn texture_edit_rebinds_without_a_reload() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    let before = r.render(&Scene::neutral(), 64, 64).unwrap();
    let red = dds_rgba8(1, 1, &[[255, 0, 0, 255]]);
    let resolve = |p: &str| (p == "textures/standin/red.dds").then(|| red.clone());
    let mut m = material(&r, CYL1);
    m.set_slot_raw(0, "Textures\\Standin\\Red.dds");
    assert_eq!(r.set_material(CYL1, m, &resolve), Ok(EditKind::Textures));
    let after = r.render(&Scene::neutral(), 64, 64).unwrap();
    // White default (0.25 grey) → red texel (0.25, 0, 0) on cylinder_1.
    assert_eq!(channel(&after, 0), channel(&before, 0));
    assert!(channel(&after, 2) < channel(&before, 2));
}

#[test]
fn missing_texture_is_asked_for_again() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    let mut m = material(&r, CYL1);
    m.set_slot_raw(0, "textures\\standin\\late.dds");
    assert_eq!(
        r.set_material(CYL1, m.clone(), &|_| None),
        Ok(EditKind::Textures)
    );
    let grey = r.render(&Scene::neutral(), 64, 64).unwrap();
    let red = dds_rgba8(1, 1, &[[255, 0, 0, 255]]);
    let resolve = |p: &str| (p == "textures/standin/late.dds").then(|| red.clone());
    // Touch another slot path so the edit is a texture pass; the path that was missing is asked for again.
    m.set_slot_raw(7, "textures\\standin\\other.dds");
    assert_eq!(r.set_material(CYL1, m, &resolve), Ok(EditKind::Textures));
    let red_px = r.render(&Scene::neutral(), 64, 64).unwrap();
    assert!(channel(&red_px, 2) < channel(&grey, 2));
}

#[test]
fn permutation_edit_compiles_synchronously() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    r.render(&Scene::neutral(), 64, 64).unwrap();
    let files = cache_files(cache.path());
    let mut m = material(&r, CYL1);
    m.alpha = Some(Alpha {
        flags: 0x200,
        threshold: 0,
    }); // test only: adds DO_ALPHA_TEST
    assert_eq!(
        r.set_material(CYL1, m, &|_| None),
        Ok(EditKind::Permutation)
    );
    assert!(
        cache_files(cache.path()) > files,
        "a new pixel shader was compiled"
    );
    assert_eq!(status(&r, CYL1), ShapeStatus::Drawing);
    assert!(covered(&r.render(&Scene::neutral(), 64, 64).unwrap()) > 0);
}

/// 03 T-E4 / Review Focus #3, P1-A form: a permutation that fails to compile keeps the old draw on screen.
#[test]
fn failing_permutation_keeps_old_draw() {
    let cache = tempfile::tempdir().unwrap();
    // No STANDIN_OPAQUE_OK: any permutation without DO_ALPHA_TEST fails to compile.
    let mut r = renderer(cache.path(), &["STANDIN_FLAT"]);
    r.load(&fixture("TestNifFile_DeepGraph_SE.nif"), &|_| None);
    let peg = ShapeId(103); // PegLeft01:9, has an NiAlphaProperty
    assert_eq!(status(&r, peg), ShapeStatus::Drawing);
    let before = r.render(&Scene::neutral(), 96, 96).unwrap();
    let good = material(&r, peg);
    let mut bad = good.clone();
    bad.alpha = None;
    assert_eq!(
        r.set_material(peg, bad.clone(), &|_| None),
        Ok(EditKind::Permutation)
    );
    assert!(
        matches!(status(&r, peg), ShapeStatus::Failed { error, showing_previous: true } if error.starts_with("ps:")),
        "{:?}",
        status(&r, peg)
    );
    assert_eq!(material(&r, peg), bad, "the wanted material is reported");
    assert_eq!(
        r.render(&Scene::neutral(), 96, 96).unwrap(),
        before,
        "old draw stays"
    );
    assert_eq!(
        status(&r, ShapeId(107)),
        ShapeStatus::Drawing,
        "others unaffected"
    );
    // Back to the good material: rebuilt, same pixels.
    assert_eq!(
        r.set_material(peg, good, &|_| None),
        Ok(EditKind::Permutation)
    );
    assert_eq!(status(&r, peg), ShapeStatus::Drawing);
    assert_eq!(r.render(&Scene::neutral(), 96, 96).unwrap(), before);
}

#[test]
fn hidden_shape_is_not_drawn_and_comes_back() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    let before = r.render(&Scene::neutral(), 64, 64).unwrap();
    let shown = material(&r, CYL1);
    let mut hidden = shown.clone();
    hidden.hidden = true;
    assert_eq!(
        r.set_material(CYL1, hidden, &|_| None),
        Ok(EditKind::Cbuffer)
    );
    assert_eq!(status(&r, CYL1), ShapeStatus::Hidden);
    let gone = r.render(&Scene::neutral(), 64, 64).unwrap();
    assert_ne!(gone, before);
    assert!(channel(&gone, 0) < channel(&before, 0));
    assert_eq!(
        r.set_material(CYL1, shown, &|_| None),
        Ok(EditKind::Cbuffer)
    );
    assert_eq!(status(&r, CYL1), ShapeStatus::Drawing);
    assert_eq!(r.render(&Scene::neutral(), 64, 64).unwrap(), before);
}

/// Note KP: heat haze (the Refraction flag) only bends what is behind it, so it is not drawn as a surface. Fire
/// Refraction alone hides nothing: vanilla walls have it.
#[test]
fn heat_haze_is_not_drawn() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    let shown = material(&r, CYL1);
    let mut haze = shown.clone();
    haze.slsf1 = shown.slsf1 & !(1 << 15) | 1 << 16;
    r.set_material(CYL1, haze.clone(), &|_| None).unwrap();
    assert_eq!(status(&r, CYL1), ShapeStatus::Drawing);
    haze.slsf1 |= 1 << 15;
    r.set_material(CYL1, haze, &|_| None).unwrap();
    assert_eq!(status(&r, CYL1), ShapeStatus::Hidden);
    r.set_material(CYL1, shown, &|_| None).unwrap();
    assert_eq!(status(&r, CYL1), ShapeStatus::Drawing);
}

/// pgpsim can switch vertex colours on for a mesh without a colour stream (JSON `vertex_colors: true`): the VC
/// permutation must build and read white, not fail or read garbage.
#[test]
fn vertex_colours_without_a_colour_stream_read_white() {
    let (f, stride, bytes) = render3d::mesh::stream_for(
        &nif::geom::Mesh {
            positions: vec![[0.0; 3]; 3],
            ..Default::default()
        },
        "COLOR",
        0,
    );
    assert_eq!(stride, 4);
    assert_eq!(
        f,
        windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM
    );
    assert!(bytes.iter().all(|b| *b == 255));

    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    let before = r.render(&Scene::neutral(), 64, 64).unwrap();
    let mut m = material(&r, CYL1);
    assert!(
        !m.has_vertex_colors,
        "cylinder_1 has no colour stream (vertex attributes 0x1B)"
    );
    m.has_vertex_colors = true;
    m.slsf2 |= 1 << 5; // Vertex_Colors: with has_vertex_colors → VC define (VS)
    assert_eq!(
        r.set_material(CYL1, m, &|_| None),
        Ok(EditKind::Permutation)
    );
    assert_eq!(status(&r, CYL1), ShapeStatus::Drawing);
    assert_eq!(
        r.render(&Scene::neutral(), 64, 64).unwrap(),
        before,
        "white vertex colour"
    );
}

/// The packed PBRFlags reach the shader: Rim on a PBR shape is a cbuffer edit (Subsurface = 16) and turns the
/// stand-in's flag channel on.
#[test]
fn pbr_flags_reach_the_shader() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    let mut m = material(&r, CYL1);
    m.slsf2 &= !((1 << 12) | (1 << 24) | (1 << 25) | (1 << 26) | (1 << 27));
    m.slsf2 |= 1 << 23;
    m.params.emissive_color = [0.0; 3]; // D1 would add the NIF emissive colour under PBR
    assert_eq!(
        r.set_material(CYL1, m.clone(), &|_| None),
        Ok(EditKind::Permutation)
    );
    assert_eq!(pbr_flags(&m, &Bound::default()), 0);
    let plain = r.render(&Scene::neutral(), 64, 64).unwrap();
    m.slsf2 |= 1 << 26;
    assert_eq!(pbr_flags(&m, &Bound::default()), 16);
    assert_eq!(r.set_material(CYL1, m, &|_| None), Ok(EditKind::Cbuffer));
    let subsurface = r.render(&Scene::neutral(), 64, 64).unwrap();
    assert!(
        channel(&subsurface, 1) > channel(&plain, 1) + 1000,
        "green {} → {}",
        channel(&plain, 1),
        channel(&subsurface, 1)
    );
    assert_eq!(channel(&subsurface, 2), channel(&plain, 2));
}

// ---- A14: per-shape blend, cull and depth state ----

#[test]
fn blend_pair_edit_changes_pixels_without_a_compile() {
    let cache = tempfile::tempdir().unwrap();
    let mut s = plane_shape(0, IDENT, [1.0, 0.0, 0.0], 1);
    s.material.alpha = Some(Alpha {
        flags: 0x00ED,
        threshold: 0,
    });
    // A blue opaque plane in the same place sits behind (depth LessEqual lets the blended one through): on a
    // black background the destination factor would show nothing.
    let mut r = planes(
        cache.path(),
        vec![s, plane_shape(1, IDENT, [0.0, 0.0, 1.0], 1)],
    );
    let id = ShapeId(0);
    assert_eq!(r.pipe_of(id).unwrap().blend, Some((6, 7)));
    let before = r.render(&Scene::neutral(), 64, 64).unwrap();
    let files = cache_files(cache.path());
    let mut m = material(&r, id);
    m.alpha = Some(Alpha {
        flags: 0x0001,
        threshold: 0,
    }); // ONE / ONE
    assert_eq!(r.set_material(id, m, &|_| None), Ok(EditKind::Cbuffer));
    let after = r.render(&Scene::neutral(), 64, 64).unwrap();
    assert_eq!(cache_files(cache.path()), files, "nothing was compiled");
    assert_ne!(before, after);
    assert_eq!(r.pipe_of(id).unwrap().blend, Some((6, 0)));
}

#[test]
fn double_sided_shows_back_faces() {
    let cache = tempfile::tempdir().unwrap();
    let flip = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
    ]; // 180 degrees about X
    let mut r = planes(cache.path(), vec![plane_shape(0, flip, [1.0, 0.0, 0.0], 1)]);
    let id = ShapeId(0);
    assert_eq!(covered(&r.render(&Scene::neutral(), 64, 64).unwrap()), 0);
    let mut m = material(&r, id);
    m.slsf2 |= 1 << 4; // Double_Sided
    assert_eq!(r.set_material(id, m, &|_| None), Ok(EditKind::Cbuffer));
    assert!(covered(&r.render(&Scene::neutral(), 64, 64).unwrap()) > 0);
}

#[test]
fn zwrite_off_lets_a_later_shape_draw_through() {
    let cache = tempfile::tempdir().unwrap();
    let near = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 4.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let mut r = planes(
        cache.path(),
        vec![
            plane_shape(0, near, [1.0, 0.0, 0.0], 1),
            plane_shape(1, IDENT, [0.0, 0.0, 1.0], 1),
        ],
    );
    let on = r.render(&Scene::neutral(), 64, 64).unwrap();
    let mut m = material(&r, ShapeId(0));
    m.slsf2 &= !1; // Z_Buffer_Write off
    assert_eq!(
        r.set_material(ShapeId(0), m, &|_| None),
        Ok(EditKind::Cbuffer)
    );
    let off = r.render(&Scene::neutral(), 64, 64).unwrap();
    assert!(
        channel(&off, 2) > channel(&on, 2) + 1000,
        "blue {} -> {}",
        channel(&on, 2),
        channel(&off, 2)
    );
}

#[test]
fn builtin_load_keeps_the_fixed_pipeline() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = renderer(cache.path(), FLAT);
    r.load_builtin(
        render3d::Builtin::Plane,
        MaterialState::builtin_default(),
        &|_| None,
    );
    assert_eq!(r.pipe_of(ShapeId(0)), Some(render3d::material::Pipe::FIXED));
}

// ---- H15, H16, H18: an in-place edit skips the work its inputs did not change ----

/// `n` UV edits of CYL1, each value different from the last, so each is a `Cbuffer` edit.
fn uv_edits(r: &mut Renderer, n: usize) {
    for i in 0..n {
        let mut m = material(r, CYL1);
        m.params.uv_scale = [1.5 + i as f32 * 0.01, 2.0];
        assert_eq!(r.set_material(CYL1, m, &|_| None), Ok(EditKind::Cbuffer));
    }
}

/// H15: a UV edit keeps drawing status and blend bucket, so the draw order is not sorted again.
#[test]
fn uv_edits_do_not_sort_the_draw_order() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    let before = render3d::counters::draw_order_sorts();
    uv_edits(&mut r, 100);
    assert_eq!(render3d::counters::draw_order_sorts() - before, 0);
}

/// H16: equal permutation inputs and deferred flags build no define lists in `classify`.
#[test]
fn uv_edits_build_no_define_lists() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    let before = render3d::counters::material_classifications();
    uv_edits(&mut r, 100);
    assert_eq!(render3d::counters::material_classifications() - before, 0);
}

/// H18: with the settings unchanged, an in-place edit takes the draw's cached FeatureData values.
#[test]
fn uv_edits_build_no_feature_values() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = furniture(cache.path());
    let before = render3d::counters::feature_value_builds();
    uv_edits(&mut r, 100);
    assert_eq!(render3d::counters::feature_value_builds() - before, 0);
}

/// A plane with an alpha property whose blend bit is `blend`: the permutation is the same either way.
fn alpha_plane(id: u32, emissive: [f32; 3], blend: bool) -> render3d::ParsedShape {
    let mut s = plane_shape(id, IDENT, emissive, 1);
    s.material.alpha = Some(Alpha {
        flags: if blend { 0x00ED } else { 0x00EC },
        threshold: 0,
    });
    s
}

/// H15 parity: a shape that keeps `Some(Alpha)` and turns its blend bit on moves from the opaque bucket to the
/// blended one, behind the lower-id blended shape it overlaps. The frame is the one a fresh load of the final
/// materials draws, whose blended pass runs in block order; a stale order draws the edited shape first.
#[test]
fn a_blend_toggle_takes_its_place_in_the_blended_bucket() {
    const BLUE: [f32; 3] = [0.0, 0.0, 1.0];
    const RED: [f32; 3] = [1.0, 0.0, 0.0];
    let cache = tempfile::tempdir().unwrap();
    let frame = |r: &mut Renderer| r.render(&Scene::neutral(), 64, 64).unwrap();
    let mut r = planes(
        cache.path(),
        vec![alpha_plane(0, BLUE, true), alpha_plane(1, RED, false)],
    );
    let opaque_red = frame(&mut r);
    let mut m = material(&r, ShapeId(1));
    m.alpha = Some(Alpha {
        flags: 0x00ED,
        threshold: 0,
    });
    assert_eq!(
        r.set_material(ShapeId(1), m, &|_| None),
        Ok(EditKind::Cbuffer)
    );
    let edited = frame(&mut r);
    let fresh = |a: render3d::ParsedShape, b: render3d::ParsedShape| {
        frame(&mut planes(cache.path(), vec![a, b]))
    };
    assert_eq!(
        edited,
        fresh(alpha_plane(0, BLUE, true), alpha_plane(1, RED, true))
    );
    // The fixture shows the order: the other order, and the frame before the edit, are different pixels.
    assert_ne!(
        edited,
        fresh(alpha_plane(0, RED, true), alpha_plane(1, BLUE, true))
    );
    assert_ne!(edited, opaque_red);
}
