//! Task 8 (items 1 and 15): the pixel readout, the lens, tiling, exposure and the heatmap's full scale, through the
//! model helpers (the preview itself needs a GPU).
use crate::support;
use engine::config::Format;
use engine::image::Rgba32F;
use engine::ops::HdrDisplay;
use engine::session::{PreviewResult, SourcePreview};
use sdc_gui::model::preview::{EncodedState, PreviewOut, SourceState};
use sdc_gui::model::readout::*;
use sdc_gui::model::view::*;
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use std::sync::Arc;

fn img(w: u32, h: u32, px: Vec<[f32; 4]>) -> Rgba32F {
    Rgba32F {
        width: w,
        height: h,
        px,
    }
}

fn out(
    first: usize,
    dims: Vec<(u32, u32)>,
    src: Vec<Rgba32F>,
    dec: Vec<Vec<[f32; 4]>>,
    format: Format,
) -> PreviewOut {
    PreviewOut {
        note: None,
        subtype: None,
        result: PreviewResult {
            rdo_skipped: false,
            source: SourcePreview {
                first_level: first,
                dims,
                levels: src,
                display: None,
            },
            format,
            srgb: true,
            display: None,
            faces: 1,
            levels: vec![],
            validation: Default::default(),
            warnings: vec![],
            normal_len: vec![],
        },
        decoded: dec.into(),
    }
}

#[test]
fn point_reads_match_full_decodes_without_filling_the_mip() {
    use sdc_gui::model::preview::Decoded;
    let mut m = AppModel::new(GuiSettings::default(), None, support::session());
    let (w, h) = (11, 7);
    use engine::dds::DdsPixelFormat as Dds;
    let layouts = Format::ALL.map(|f| (f, f.pixel_format(false)));
    for (format, fmt) in layouts.into_iter().chain([
        (Format::Rgba8, Dds::Rgba8 { srgb: true }),
        (Format::Rgba8, Dds::Bgrx8),
        (Format::Rgba8, Dds::La8),
        (Format::Rgba8, Dds::R16),
        (Format::Rgba16f, Dds::Rgba32f),
    ]) {
        let mut o = out(1, vec![(22, 14), (w, h)], vec![], vec![], format);
        o.result.srgb = false;
        let data: Vec<_> = (0..fmt.checked_level_size(w, h).unwrap())
            .map(|i| ((i * 37 + 13) % 119) as u8)
            .collect();
        let full = engine::decode::decode_level_rgba(fmt, w, h, &data).unwrap();
        o.result.levels = vec![data];
        o.decoded = Decoded::lazy(fmt, 1);
        let o = Arc::new(o);
        m.preview.encoded = EncodedState::Done(o.clone());
        for (x, y) in [(9, 6), (5, 2), (0, 4), (10, 0)] {
            let actual = m.preview_texel(1, (x, y)).encoded.unwrap();
            assert_eq!(actual, full[(y * w + x) as usize], "{format:?} at {x},{y}");
            assert_eq!(o.decoded.decoded_count(), 0, "{format:?} at {x},{y}");
        }
        assert_eq!(m.preview_texel(1, (w, 0)).encoded, None);
        assert_eq!(m.preview_texel(0, (0, 0)).encoded, None);
    }
}

fn opts() -> ReadoutOpts {
    ReadoutOpts {
        channel: Channel::Rgba,
        view_linear: false,
        display: None,
        normal: None,
        format: Some(Format::Bc7),
    }
}

const SRC: [[f32; 4]; 2] = [[0.0, 0.0, 0.0, 1.0], [0.5, 0.25, 1.0, 1.0]];
const DEC: [[f32; 4]; 2] = [[0.0, 0.0, 0.0, 1.0], [0.5, 0.3, 0.9, 1.0]];

fn sides() -> (Side<'static>, Side<'static>) {
    (
        Side {
            width: 2,
            height: 1,
            px: &SRC,
        },
        Side {
            width: 2,
            height: 1,
            px: &DEC,
        },
    )
}

#[test]
fn the_readout_shows_source_and_encoded_as_bytes_and_floats_with_the_error() {
    let (s, e) = sides();
    let r = texel_readout(Some(s), Some(e), 0, (1, 0), opts());
    assert_eq!(r.texel, (1, 0));
    assert_eq!(r.source, Some([0.5, 0.25, 1.0, 1.0]));
    assert_eq!(r.encoded, Some([0.5, 0.3, 0.9, 1.0]));
    let err = r.error.unwrap();
    assert!((err[1] - 0.05).abs() < 1e-6 && (err[2] - 0.1).abs() < 1e-6 && err[3] == 0.0);
    // RGBA: the largest RGB difference, as the heatmap measures it.
    assert!((r.max_error.unwrap() - 0.1).abs() < 1e-6);
    let text = r.lines().join("\n");
    assert!(text.contains("128"), "0.5 is code 128: {text}");
    assert!(text.contains("0.5000"), "{text}");
    assert!(text.contains("255"), "{text}");
    assert!(text.contains("max 0.1000"), "{text}");
}

#[test]
fn the_readout_names_its_colour_space_from_the_view() {
    let (s, e) = sides();
    let srgb = texel_readout(Some(s), Some(e), 0, (1, 0), opts());
    let (s, e) = sides();
    let unorm = texel_readout(
        Some(s),
        Some(e),
        0,
        (1, 0),
        ReadoutOpts {
            view_linear: true,
            ..opts()
        },
    );
    // The numbers are the stored values either way; the label says how the view reads them.
    assert_eq!(srgb.source, unorm.source);
    assert_ne!(srgb.space, unorm.space);
    assert!(srgb.space.contains("sRGB"), "{}", srgb.space);
    assert!(unorm.space.contains("UNORM"), "{}", unorm.space);
    let (s, e) = sides();
    let hdr = texel_readout(
        Some(s),
        Some(e),
        0,
        (1, 0),
        ReadoutOpts {
            display: Some(HdrDisplay::ToneMap),
            ..opts()
        },
    );
    assert!(hdr.space.contains("HDR"), "{}", hdr.space);
    assert!(!hdr.lines().join("\n").contains("128"), "no 0-255 for HDR");
}

/// Note NC6: the readout keeps the stored value and names it from the display mode of the response it reads. Codes
/// (0-255) show only where the stored value is the code its BC7 form holds. Catches a readout that calls every
/// half-float value "linear HDR" (the old rule): an sRGB-encoded diffuse in BC6H then lost its codes.
#[test]
fn the_readout_names_each_display_mode() {
    let read = |display: Option<HdrDisplay>, view_linear: bool| {
        let (s, e) = sides();
        let o = ReadoutOpts {
            display,
            view_linear,
            ..opts()
        };
        let r = texel_readout(Some(s), Some(e), 0, (1, 0), o);
        let text = r.lines().join("\n");
        (r.space, text.contains("128"))
    };
    // Encoded colour in range reads as its BC7 UNORM form: the same label and codes in the sRGB view. In the UNORM view
    // the label says the stored values are sRGB codes (final review finding 4, Note NC13).
    assert_eq!(
        read(Some(HdrDisplay::AsUnormCodes), false),
        read(None, false)
    );
    assert_eq!(
        read(Some(HdrDisplay::AsUnormCodes), true),
        ("stored sRGB codes, viewed as UNORM", true)
    );
    let (space, codes) = read(Some(HdrDisplay::AsRawLinear), false);
    assert!(
        space.contains("linear") && !space.contains("HDR"),
        "{space}"
    );
    assert!(codes, "raw values are the codes their BC7 form holds");
    let (space, codes) = read(Some(HdrDisplay::AsSrgbCodes), false);
    assert!(
        space.contains("linear") && !space.contains("HDR"),
        "{space}"
    );
    assert!(!codes, "a linear value is not its BC7 _SRGB code");
    let (space, codes) = read(Some(HdrDisplay::ToneMapEncoded), false);
    assert!(space.contains("sRGB-encoded HDR"), "{space}");
    assert!(!codes);
    let (space, codes) = read(Some(HdrDisplay::ToneMap), true);
    assert!(space.contains("linear HDR"), "{space}");
    assert!(!codes);
}

#[test]
fn channel_isolation_narrows_the_readout_to_that_channel() {
    let (s, e) = sides();
    let r = texel_readout(
        Some(s),
        Some(e),
        0,
        (1, 0),
        ReadoutOpts {
            channel: Channel::G,
            ..opts()
        },
    );
    assert!((r.max_error.unwrap() - 0.05).abs() < 1e-6);
    let text = r.lines().join("\n");
    assert!(text.contains("G "), "{text}");
    assert!(!text.contains("B "), "only G shows: {text}");
}

#[test]
fn a_missing_side_shows_a_dash() {
    let (s, _) = sides();
    let r = texel_readout(Some(s), None, 0, (1, 0), opts());
    assert_eq!(r.encoded, None);
    assert_eq!(r.error, None);
    assert!(r
        .lines()
        .iter()
        .any(|l| l.contains("Encoded") && l.contains('—')));
    // A texel outside the side's image is missing too.
    let (s, e) = sides();
    let r = texel_readout(Some(s), Some(e), 0, (5, 0), opts());
    assert_eq!((r.source, r.encoded), (None, None));
}

#[test]
fn the_model_reads_the_texel_at_the_shown_mip_from_the_result() {
    let mut m = AppModel::new(GuiSettings::default(), None, support::session());
    // Mip 0 was above the preview limit: the result starts at mip 1 (2x2), then mip 2 (1x1).
    let src1 = img(2, 2, vec![[0.1; 4], [0.2; 4], [0.3; 4], [0.4; 4]]);
    let src2 = img(1, 1, vec![[0.9; 4]]);
    let dec1 = vec![[0.1; 4], [0.25; 4], [0.3; 4], [0.4; 4]];
    let dec2 = vec![[0.8; 4]];
    let o = out(
        1,
        vec![(4, 4), (2, 2), (1, 1)],
        vec![src1, src2],
        vec![dec1, dec2],
        Format::Bc7,
    );
    m.preview.encoded = EncodedState::Done(Arc::new(o));
    m.view.mip = 1;
    m.view.fit([200.0, 200.0], (2, 2));
    // The upper right quarter of the pane is texel (1, 0) of the 2x2 mip.
    let t = m
        .view
        .texel_at([200.0, 200.0], (2, 2), [0.75, 0.25])
        .unwrap();
    assert_eq!(t, (1, 0));
    let r = m.preview_texel(1, t);
    assert_eq!(r.mip, 1);
    assert_eq!(r.source, Some([0.2; 4]));
    assert_eq!(r.encoded, Some([0.25; 4]));
    let r = m.preview_texel(2, (0, 0));
    assert_eq!(r.source, Some([0.9; 4]));
    assert_eq!(r.encoded, Some([0.8; 4]));
    // Mip 0 was not previewed: nothing to read.
    let r = m.preview_texel(0, (0, 0));
    assert_eq!((r.source, r.encoded), (None, None));
}

/// `x_n.png` as RGBA (hand-picked hair needs four channels): a flat normal with its flow pointing left, so a hair
/// read as one normal points into the surface. `hair` types it `hair_normal_flow`; it is expanded, Live encode off.
fn rgba_normal(dir: &std::path::Path, hair: bool) -> AppModel {
    image::ImageBuffer::from_fn(8, 8, |_, _| image::Rgba([128u8, 128, 0, 128]))
        .save(dir.join("x_n.png"))
        .unwrap();
    let toml = if hair {
        "[files.\"x_n.png\"]\nsubtype = \"hair_normal_flow\"\n"
    } else {
        ""
    };
    let mut m = support::flat_fixture(dir, &["x.png"], toml);
    assert!(!m.preview.live);
    is_ready_as(&m, hair);
    m.expand("x_n.png");
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    m
}

fn is_ready_as(m: &AppModel, hair: bool) {
    let i = m.item("x_n.png").unwrap();
    let st = i.job.as_ref().unwrap().profile.subtype;
    assert_eq!(
        st == engine::config::Subtype::HairNormalFlow,
        hair,
        "{st:?}"
    );
    assert!(
        !matches!(i.status, sdc_gui::model::items::ItemStatus::Error(_)),
        "{:?}",
        i.warnings
    );
}

fn retype(m: &mut AppModel, hair: bool) {
    let st = if hair { "hair_normal_flow" } else { "normal" };
    m.set_field("x_n.png", "subtype", serde_json::json!(st));
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    is_ready_as(m, hair);
}

fn normal_line(m: &AppModel) -> bool {
    m.preview_texel(0, (0, 0)).normal.is_some()
}

/// The debounce runs out: the source is asked for again. Its answer lands with the next `wait_idle`.
fn ask_for_the_source(m: &mut AppModel) {
    let t0 = std::time::Instant::now();
    m.tick(t0);
    m.tick(t0 + sdc_gui::model::preview::DEBOUNCE + std::time::Duration::from_millis(1));
}

/// Note PQ5: the result on show decides the normal readout, so a stale one keeps the mode it was made in after a retype
/// either way: a hair result's blue is flow X, not Z.
#[test]
fn a_stale_preview_keeps_the_readout_of_the_type_it_was_made_as() {
    // Per direction (made as hair, then as a normal): the normal line fresh, stale after the retype, and stale beside
    // the source read again under the new type.
    let read = |hair: bool| {
        let d = tempfile::tempdir().unwrap();
        let mut m = rgba_normal(d.path(), hair);
        m.encode_now();
        assert!(m.wait_idle(std::time::Duration::from_secs(120)));
        assert!(matches!(m.preview.encoded, EncodedState::Done(_)), "{hair}");
        let fresh = normal_line(&m);
        retype(&mut m, !hair);
        let stale = normal_line(&m);
        let old = match &m.preview.source {
            SourceState::Ready(s) => s.clone(),
            s => panic!("{s:?}"),
        };
        ask_for_the_source(&mut m);
        assert!(m.wait_idle(std::time::Duration::from_secs(120)));
        assert!(
            matches!(&m.preview.source, SourceState::Ready(s) if !Arc::ptr_eq(s, &old)),
            "premise: the source was read again"
        );
        assert!(
            matches!(m.preview.encoded, EncodedState::Stale(_)),
            "{hair}"
        );
        [fresh, stale, normal_line(&m)]
    };
    assert_eq!([read(true), read(false)], [[false; 3], [true; 3]]);
}

/// Note PQ5: before any encode, the source read on show decides: until the source is read again under the new type,
/// the readout keeps the type it was read for.
#[test]
fn a_source_read_keeps_the_readout_of_the_type_it_was_read_as() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rgba_normal(d.path(), true);
    assert!(matches!(m.preview.source, SourceState::Ready(_)));
    assert!(m.preview.encoded.shown().is_none());
    assert!(!normal_line(&m));
    retype(&mut m, false);
    assert!(!normal_line(&m), "the hair read is still on show");
    ask_for_the_source(&mut m);
    assert!(m.preview.working(), "premise: asked, not answered");
    assert!(!normal_line(&m), "asked for, but the hair read is on show");
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    assert!(normal_line(&m), "read again as a normal");
}

#[test]
fn the_normal_readout_gives_the_vector_its_length_and_the_angle_error() {
    let a = 10f32.to_radians();
    // Source (0, 0, 1); a two-channel encode stores x = sin 10°, y = 0, and z is rebuilt.
    let src = [0.5, 0.5, 1.0, 1.0];
    let enc = [0.5 + a.sin() / 2.0, 0.5, 0.0, 1.0];
    let n = normal_readout(Some(src), Some(enc), true);
    let e = n.encoded.unwrap();
    assert!((e[0] - a.sin()).abs() < 1e-5 && e[1].abs() < 1e-5 && (e[2] - a.cos()).abs() < 1e-5);
    assert!((n.length.unwrap() - 1.0).abs() < 1e-5);
    assert!(
        (n.angle_deg.unwrap() - 10.0).abs() < 1e-3,
        "{:?}",
        n.angle_deg
    );
    // A three-channel encode keeps its own z: (0, 0, 0) stored as 0.5 has length 0.
    let n = normal_readout(Some(src), Some([0.5, 0.5, 0.5, 1.0]), false);
    assert!(n.length.unwrap() < 1e-6);
    // The texel readout carries it for normal sub-types only.
    let (s, e) = sides();
    let r = texel_readout(
        Some(s),
        Some(e),
        0,
        (1, 0),
        ReadoutOpts {
            normal: Some(false),
            ..opts()
        },
    );
    assert!(r.normal.is_some());
    assert!(r.lines().iter().any(|l| l.contains("Normal")));
    let (s, e) = sides();
    assert!(texel_readout(Some(s), Some(e), 0, (1, 0), opts())
        .normal
        .is_none());
}

#[test]
fn the_cursor_maps_to_a_texel_under_zoom_and_pan() {
    let mut v = ViewState::default();
    v.fit([100.0, 100.0], (10, 10));
    // Zoom 10: each texel is 10 px. The pane's centre is between texels 4 and 5; just right of it is texel 5.
    assert_eq!(
        v.texel_at([100.0, 100.0], (10, 10), [0.51, 0.51]),
        Some((5, 5))
    );
    v.zoom_at(2.0, [0.5, 0.5]);
    // Zoom 20: the pane shows texels 2.5..7.5; its left edge is in texel 2.
    assert_eq!(
        v.texel_at([100.0, 100.0], (10, 10), [0.0, 0.5]),
        Some((2, 5))
    );
    v.pan_pixels([40.0, 0.0], (10, 10));
    // Dragging 40 px right moves the picture two texels right.
    assert_eq!(
        v.texel_at([100.0, 100.0], (10, 10), [0.0, 0.5]),
        Some((0, 5))
    );
    // Off the picture: no texel.
    v.pan_pixels([200.0, 0.0], (10, 10));
    assert_eq!(v.texel_at([100.0, 100.0], (10, 10), [0.0, 0.5]), None);
}

#[test]
fn both_panes_read_the_same_texel() {
    let mut v = ViewState::default();
    v.fit([100.0, 80.0], (64, 64));
    v.zoom_at(3.0, [0.3, 0.6]);
    // Side by side: the left pane at x 0, the right at x 106. The cursor in the left pane maps to the same place in
    // the right one, and both read one texel.
    let (left, right) = ([0.0, 0.0], [106.0, 0.0]);
    let size = [100.0, 80.0];
    let cursor = [37.0, 51.0];
    let s = pane_fraction(cursor, left, size);
    // The same place in the right pane: 106 px further right.
    let twin = [143.0, 51.0];
    let s2 = pane_fraction(twin, right, size);
    assert_eq!(s, s2);
    assert_eq!(
        v.texel_at(size, (64, 64), s),
        v.texel_at(size, (64, 64), s2)
    );
    // Split: one rect for both sides, so one fraction and one texel by construction.
}

#[test]
fn exposure_zero_is_unchanged_and_one_stop_doubles() {
    assert_eq!(exposure_factor(0.0), 1.0);
    assert_eq!(exposure_factor(1.0), 2.0);
    assert_eq!(exposure_factor(-1.0), 0.5);
    assert_eq!(ViewState::default().exposure, 0.0);
    assert_eq!(EXPOSURE_RANGE, (-8.0, 8.0));
}

#[test]
fn the_lens_shows_an_eighth_of_its_width_around_the_texel_and_stays_on_the_picture() {
    let mut v = ViewState::default();
    v.fit([100.0, 100.0], (100, 100));
    // Zoom 1: the lens is 160 px at 8x, so it shows 20 texels: 0.2 uv, centred on the texel's centre.
    let (off, scale) = v.lens_uv([100.0, 100.0], (100, 100), [0.503, 0.503]);
    assert!((scale[0] - 0.2).abs() < 1e-6 && (scale[1] - 0.2).abs() < 1e-6);
    let c = [off[0] + scale[0] / 2.0, off[1] + scale[1] / 2.0];
    assert!(
        (c[0] - 0.505).abs() < 1e-6 && (c[1] - 0.505).abs() < 1e-6,
        "{c:?}"
    );
    // Past the right edge the centre clamps to the last texel.
    let (off, scale) = v.lens_uv([100.0, 100.0], (100, 100), [1.5, 0.0]);
    let c = [off[0] + scale[0] / 2.0, off[1] + scale[1] / 2.0];
    assert!(
        (c[0] - 0.995).abs() < 1e-6 && (c[1] - 0.005).abs() < 1e-6,
        "{c:?}"
    );
    // Zoomed in 4x the lens magnifies 8x more: 5 texels.
    v.zoom = 4.0;
    let (_, scale) = v.lens_uv([100.0, 100.0], (100, 100), [0.5, 0.5]);
    assert!((scale[0] - 0.05).abs() < 1e-6);
    assert_eq!((LENS_PX, LENS_ZOOM), (160.0, 8.0));
}

#[test]
fn tiling_repeats_the_picture_three_by_three() {
    assert_eq!(tile_uv([0.25, 0.5], false), Some([0.25, 0.5]));
    assert_eq!(tile_uv([1.25, 0.5], false), None);
    assert_eq!(tile_uv([1.25, -0.5], true), Some([0.25, 0.5]));
    assert_eq!(tile_uv([-1.0, 1.999], true).map(|u| u[0]), Some(0.0));
    assert_eq!(tile_uv([2.0, 0.5], true), None);
    assert_eq!(tile_uv([0.5, -1.01], true), None);
    // Fit shows all nine copies; the texel under the cursor is read through the wrap.
    let mut v = ViewState {
        tile: true,
        ..Default::default()
    };
    v.fit([300.0, 300.0], (10, 10));
    assert!((v.zoom - 10.0).abs() < 1e-6);
    // The top left copy's texel (1, 1) is the picture's texel (1, 1).
    assert_eq!(
        v.texel_at([300.0, 300.0], (10, 10), [0.05, 0.05]),
        Some((1, 1))
    );
    // The lens wraps too: past the edge it is not clamped.
    let (off, scale) = v.lens_uv([300.0, 300.0], (10, 10), [0.05, 0.05]);
    let c = [off[0] + scale[0] / 2.0, off[1] + scale[1] / 2.0];
    assert!((c[0] - 0.15).abs() < 1e-6, "{c:?}");
}

#[test]
fn full_scale_sets_where_the_heatmap_ramp_ends() {
    let src = img(1, 1, vec![[0.5, 0.5, 0.5, 1.0]]);
    let dec = vec![[0.55, 0.5, 0.5, 1.0]];
    let (_, _, tight) = heatmap(&src, &dec, Format::Bc7, Channel::Rgba, 0.05);
    let (_, _, loose) = heatmap(&src, &dec, Format::Bc7, Channel::Rgba, 0.5);
    assert_eq!(
        &tight[..3],
        &[255, 255, 255],
        "0.05 off at full scale 0.05 is white"
    );
    assert_ne!(tight, loose);
    assert_eq!(ramp(0.0), [0, 0, 0]);
    assert_eq!(ramp(1.0), [255, 255, 255]);
    assert_eq!(ViewState::default().full_scale, FULL_SCALE_DEFAULT);
    assert_eq!(FULL_SCALE_DEFAULT, 0.1);
    assert_eq!(FULL_SCALE_RANGE, (0.005, 0.5));
}

/// Trace-debug #16: a single-mip DDS above the limit is refused, not decoded at full size.
#[test]
fn dds_preview_refuses_when_no_mip_fits_the_limit() {
    use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("big.dds");
    let desc = DdsDesc {
        width: 64,
        height: 64,
        format: Format::Rgba8,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    std::fs::write(&path, dds_bytes(&desc, &[vec![0; 64 * 64 * 4]]).unwrap()).unwrap();
    let Err(err) = sdc_gui::model::preview::dds_preview(&path, 16) else {
        panic!("refused");
    };
    assert!(err.contains("above the preview limit"), "{err}");
    // A chain that reaches the limit still previews from the first mip within it.
    assert!(sdc_gui::model::preview::dds_preview(&path, 64).is_ok());
}

/// AG55: |source − encoded| is over the channels the file holds. BC5 and RG8 decode blue as 0 and BC4 and R8 repeat red,
/// so a perfect encode reads as no error, and an error in a channel the file has still shows.
#[test]
fn the_error_leaves_out_channels_the_format_does_not_store() {
    let src = || img(3, 1, vec![[0.5, 0.4, 1.0, 1.0]; 3]);
    // Texel 0 is exact in what the format stores; then 0.05 off in red, and in green.
    let two = [
        [0.5, 0.4, 0.0, 1.0],
        [0.55, 0.4, 0.0, 1.0],
        [0.5, 0.45, 0.0, 1.0],
    ];
    let one = [
        [0.5, 0.5, 0.5, 1.0],
        [0.55, 0.55, 0.55, 1.0],
        [0.45, 0.45, 0.45, 1.0],
    ];
    for (format, dec) in [
        (Format::Bc5, two),
        (Format::Rg8, two),
        (Format::Bc4, one),
        (Format::R8, one),
    ] {
        let o = out(0, vec![(3, 1)], vec![src()], vec![dec.to_vec()], format);
        let (_, _, px) = heatmap_of(&o, 0, Channel::Rgba, 0.1).unwrap();
        assert_eq!(&px[..3], &[0, 0, 0], "{format:?}: an exact texel is black");
        for t in [1, 2] {
            let p = &px[t * 4..][..3];
            assert!(
                p[0] == 255 && (100..150).contains(&p[1]) && p[2] == 0,
                "{format:?}: half of full scale is orange: {p:?}"
            );
        }
        let (_, _, blue) = heatmap_of(&o, 0, Channel::B, 0.1).unwrap();
        assert_eq!(&blue[..3], &[0, 0, 0], "{format:?}: no blue to compare");
        let mut m = AppModel::new(GuiSettings::default(), None, support::session());
        m.preview.encoded = EncodedState::Done(Arc::new(o));
        let r = m.preview_texel(0, (0, 0));
        assert_eq!(r.max_error, Some(0.0), "{format:?}");
        // The two sides still show what they hold; the difference has a dash for a channel that isn't there.
        assert_eq!(r.source.unwrap()[2], 1.0);
        let lines = r.lines();
        let diff = lines.iter().find(|l| l.starts_with("|Δ|")).unwrap();
        assert!(diff.contains("R 0.0000") && diff.contains("B —"), "{diff}");
        for t in [1, 2] {
            let r = m.preview_texel(0, (t, 0));
            assert!((r.max_error.unwrap() - 0.05).abs() < 1e-6, "{format:?}");
        }
        m.view.channel = Channel::B;
        assert_eq!(m.preview_texel(0, (0, 0)).max_error, None, "{format:?}");
    }
    // Control: BC7 stores blue, so the same blue difference is a real error.
    let o = out(
        0,
        vec![(3, 1)],
        vec![src()],
        vec![two.to_vec()],
        Format::Bc7,
    );
    let (_, _, px) = heatmap_of(&o, 0, Channel::Rgba, 0.1).unwrap();
    assert_eq!(&px[..3], &[255, 255, 255]);
}

/// A BC1 texel cut by its 1-bit alpha decodes as transparent black: it holds no colour to compare.
#[test]
fn a_cut_bc1_texel_has_no_colour_error() {
    let src = img(2, 1, vec![[0.8, 0.6, 0.4, 0.0], [0.8, 0.6, 0.4, 1.0]]);
    let dec = vec![[0.0; 4], [0.0, 0.0, 0.0, 1.0]];
    let o = out(
        0,
        vec![(2, 1)],
        vec![src.clone()],
        vec![dec.clone()],
        Format::Bc1,
    );
    let (_, _, px) = heatmap_of(&o, 0, Channel::Rgba, 0.1).unwrap();
    assert_eq!(&px[..3], &[0, 0, 0], "cut");
    assert_eq!(&px[4..7], &[255, 255, 255], "opaque, and really wrong");
    // Only BC1 drops the colour with the alpha: a transparent BC7 texel keeps its own.
    let o = out(0, vec![(2, 1)], vec![src], vec![dec], Format::Bc7);
    let (_, _, px) = heatmap_of(&o, 0, Channel::Rgba, 0.1).unwrap();
    assert_eq!(&px[..3], &[255, 255, 255]);
}

/// The same through a real encode: a normal map in BC5.
#[test]
fn a_real_bc5_normal_has_no_white_heatmap() {
    const N: &str = "landscape/rock01_normal.png";
    let wait = std::time::Duration::from_secs(120);
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.set_field(N, "format", serde_json::json!("bc5"));
    assert!(m.wait_idle(wait));
    m.expand(N);
    m.encode_now();
    assert!(m.wait_idle(wait));
    let out = m.preview.encoded.shown().expect("encoded").clone();
    assert_eq!(out.result.format, Format::Bc5);
    let last = out.result.source.dims.len() - 1;
    for mip in [0, last] {
        let (_, _, px) = heatmap_of(&out, mip, Channel::Rgba, 0.5).unwrap();
        let worst = px.iter().skip(2).step_by(4).max();
        assert_eq!(worst, Some(&0), "mip {mip}: an error near 0.5");
    }
}

/// A one-mip 4x4 DDS of `format` at `path`.
fn dds_of(path: &std::path::Path, format: Format) {
    use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let desc = DdsDesc {
        width: 4,
        height: 4,
        format,
        srgb: false,
        // 24-bit colour has only a legacy form.
        header: match format {
            Format::Rgb8 => ResolvedHeader::Legacy,
            _ => ResolvedHeader::Dx10,
        },
    };
    let level = vec![128; format.pixel_format(false).level_size(4, 4)];
    std::fs::write(path, dds_bytes(&desc, &[level]).unwrap()).unwrap();
}

/// Whether the Encoded pane rebuilds blue for the picture of `key`, opened now.
fn rebuilds(m: &mut AppModel, key: &str) -> bool {
    m.expand(key);
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    let out = m.preview.encoded.shown();
    out.unwrap_or_else(|| panic!("{key}: {:?}", m.preview.encoded))
        .channels()
        .rebuilt_blue
}

/// A kept DDS has no job, so its name says whether its two channels are a normal's; no other format has a blue to
/// rebuild. An input name that changes what the file is read as changes an open picture.
#[test]
fn a_kept_dds_rebuilds_blue_only_for_a_two_channel_normal() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for f in Format::ALL {
        dds_of(&root.join(format!("{}/x_n.dds", f.id())), f);
    }
    for name in ["x_flow", "x_msn", "x", "x_cnr"] {
        dds_of(&root.join(format!("names/{name}.dds")), Format::Bc5);
    }
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    for f in Format::ALL {
        let key = format!("{}/x_n.dds", f.id());
        assert!(m.item(&key).unwrap().kept_dds(), "{key}");
        let want = matches!(f, Format::Bc5 | Format::Rg8);
        assert_eq!(rebuilds(&mut m, &key), want, "{key}");
    }
    for (name, want) in [
        ("x_flow", false),
        ("x_msn", false),
        ("x_cnr", true),
        ("x", false),
    ] {
        let key = format!("names/{name}.dds");
        assert_eq!(rebuilds(&mut m, &key), want, "{key}");
    }
    // `x.dds` is on show; now it is read as a normal.
    std::fs::write(
        root.join("sdc.toml"),
        "[inputs]\n\"names/x.dds\" = { as = \"names/y_n.dds\" }\n",
    )
    .unwrap();
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    let out = m.preview.encoded.shown().expect("read again");
    assert!(
        out.channels().rebuilt_blue,
        "read as a normal: {:?}",
        out.subtype
    );
}

/// A result keeps the type it was encoded as: a flow map in BC5 has no blue, a normal in BC5 has, and a stale normal
/// still does after it was retyped.
#[test]
fn a_result_rebuilds_blue_for_the_type_it_was_made_as() {
    const N: &str = "landscape/rock01_normal.png";
    let wait = std::time::Duration::from_secs(120);
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    let encoded = |m: &mut AppModel| {
        m.encode_now();
        assert!(m.wait_idle(wait));
        let out = m.preview.encoded.shown().unwrap();
        assert_eq!(out.result.format, Format::Bc5);
        out.channels().rebuilt_blue
    };
    m.set_field(N, "format", serde_json::json!("bc5"));
    assert!(m.wait_idle(wait));
    m.expand(N);
    assert!(m.wait_idle(wait));
    assert!(encoded(&mut m), "a normal");
    m.set_field(N, "subtype", serde_json::json!("flow"));
    assert!(m.wait_idle(wait));
    let stale = &m.preview.encoded;
    assert!(matches!(stale, EncodedState::Stale(o) if o.channels().rebuilt_blue));
    assert!(!encoded(&mut m), "a flow map");
}

/// Note RV2: an input name the engine refuses, here because another file has it, doesn't change what the file is read as.
#[test]
fn a_refused_input_name_rebuilds_no_blue() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for name in ["x_flow", "y_n"] {
        dds_of(&root.join(format!("{name}.dds")), Format::Bc5);
    }
    std::fs::write(
        root.join("sdc.toml"),
        "[inputs]\n\"x_flow.dds\" = { as = \"y_n.dds\" }\n",
    )
    .unwrap();
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    assert_eq!(m.read_as_of("x_flow.dds").as_deref(), Some("y_n.dds"));
    assert!(!rebuilds(&mut m, "x_flow.dds"), "still a flow map");
    assert!(rebuilds(&mut m, "y_n.dds"));
}

/// The readout measures what the heatmap does: a cut BC1 texel has an alpha to compare and no colour.
#[test]
fn the_readout_of_a_cut_bc1_texel_has_no_colour_error() {
    let src = img(2, 1, vec![[0.8, 0.6, 0.4, 0.25], [0.8, 0.6, 0.4, 1.0]]);
    let dec = vec![[0.0; 4], [0.8, 0.5, 0.4, 1.0]];
    let o = out(0, vec![(2, 1)], vec![src], vec![dec], Format::Bc1);
    let mut m = AppModel::new(GuiSettings::default(), None, support::session());
    m.preview.encoded = EncodedState::Done(Arc::new(o));
    let read = |m: &AppModel, x| {
        let r = m.preview_texel(0, (x, 0));
        let diff = r.lines().into_iter().find(|l| l.starts_with("|Δ|"));
        (r.max_error, diff.unwrap())
    };
    assert_eq!(
        read(&m, 0),
        (None, "|Δ|: R —  G —  B —  A 0.2500".to_string())
    );
    let (max, diff) = read(&m, 1);
    assert!((max.unwrap() - 0.1).abs() < 1e-6, "{max:?}");
    assert_eq!(
        diff,
        "|Δ|: R 0.0000  G 0.1000  B 0.0000  A 0.0000  max 0.1000"
    );
    m.view.channel = Channel::R;
    assert_eq!(read(&m, 0), (None, "|Δ|: R —".to_string()));
    assert_eq!(read(&m, 1).0, Some(0.0));
    m.view.channel = Channel::A;
    assert_eq!(read(&m, 0).0, Some(0.25));
}
