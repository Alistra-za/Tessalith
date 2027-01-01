use crate::support;
use engine::config::Target;
use engine::ops::HdrDisplay;
use sdc_gui::model::preview::*;
use sdc_gui::model::*;
use std::time::{Duration, Instant};
use support::*;

fn settle(m: &mut AppModel) {
    assert!(m.wait_idle(Duration::from_secs(120)));
}

#[test]
fn encoding_is_off_by_default_and_encode_now_encodes_once() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    assert!(!m.preview.live);
    m.expand("landscape/rock01_rmaos");
    settle(&mut m);
    assert!(matches!(m.preview.source, SourceState::Ready(_)));
    assert!(matches!(m.preview.encoded, EncodedState::NotEncoded));
    m.tick(Instant::now() + Duration::from_secs(5));
    settle(&mut m);
    assert!(
        matches!(m.preview.encoded, EncodedState::NotEncoded),
        "live off: nothing encodes by itself"
    );
    m.encode_now();
    settle(&mut m);
    let EncodedState::Done(out) = &m.preview.encoded else {
        panic!("not done")
    };
    assert_eq!(out.result.source.first_level, 0);
    assert_eq!(out.decoded.len(), out.result.levels.len());
    assert!(!m.view.heatmap);
    assert_eq!(out.decoded.decoded_count(), 0);
    assert!(m.preview_texel(0, (0, 0)).encoded.is_some());
    assert_eq!(out.decoded.decoded_count(), 0);
    assert!(out.decoded_mip(0).is_some());
    assert_eq!(out.decoded.decoded_count(), 1);
}

#[test]
fn an_edit_makes_the_result_stale_and_live_re_encodes_after_the_debounce() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.expand("landscape/rock01_rmaos");
    m.encode_now();
    settle(&mut m);
    m.set_field(
        "landscape/rock01_rmaos",
        "encoder.effort",
        serde_json::json!("fast"),
    );
    settle(&mut m);
    assert!(matches!(m.preview.encoded, EncodedState::Stale(_)));
    m.set_live(true);
    let t0 = Instant::now();
    m.tick(t0);
    assert!(
        !matches!(m.preview.encoded, EncodedState::Encoding { .. }),
        "debounced"
    );
    m.tick(t0 + DEBOUNCE + Duration::from_millis(1));
    assert!(matches!(
        m.preview.encoded,
        EncodedState::Encoding { previous: Some(_) }
    ));
    settle(&mut m);
    assert!(matches!(m.preview.encoded, EncodedState::Done(_)));
}

#[test]
fn mode_change_cancels_and_drops_a_preview_of_a_vanished_job() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let set = m
        .item("landscape/rock01_rmaos")
        .unwrap()
        .set_key
        .clone()
        .unwrap();
    m.expand("landscape/rock01_rmaos");
    m.encode_now();
    // Switch target while the encode may still be running: vanilla builds no _rmaos.
    m.set_target(Target::Vanilla);
    settle(&mut m);
    assert!(m.item("landscape/rock01_rmaos").is_none());
    assert_eq!(m.expanded, None);
    assert_eq!(m.preview.item, None);
    assert!(matches!(m.preview.encoded, EncodedState::NotEncoded));
    assert_eq!(m.selection, Selection::Set(set));
}

#[test]
fn the_size_limit_skips_large_mips() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.gpu_max_dim = 16;
    m.expand("landscape/rock01_rmaos");
    m.encode_now();
    settle(&mut m);
    let EncodedState::Done(out) = &m.preview.encoded else {
        panic!("not done")
    };
    assert_eq!(out.result.source.first_level, 2, "64 and 32 are above 16");
}

#[test]
fn items_without_a_job_preview_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.expand("landscape/rock01_roughness.png");
    assert_eq!(m.preview.notice.as_deref(), Some("Nothing to preview"));
    assert!(!m.busy(), "nothing was started");
    // An unresolved job previews its current settings.
    m.expand("landscape/leaf.png");
    assert_eq!(
        m.preview.notice.as_deref(),
        Some("Preview of the suggested settings")
    );
    settle(&mut m);
    assert!(matches!(m.preview.source, SourceState::Ready(_)));
}

#[test]
fn a_dds_input_previews_its_own_bytes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    export_through(&mut m);
    settle(&mut m);
    let dds = walk(&d.path().join("export"))
        .into_iter()
        .find(|p| p.extension().is_some_and(|e| e == "dds"))
        .expect("the export wrote a .dds");
    let root = d.path().join("textures/landscape");
    std::fs::copy(&dds, root.join("stored.dds")).unwrap();
    m.open_folder(d.path().join("textures"));
    settle(&mut m);
    m.expand("landscape/stored.dds");
    settle(&mut m);
    let EncodedState::Done(out) = &m.preview.encoded else {
        panic!("not done: {:?}", m.preview.encoded)
    };
    assert!(!out.result.levels.is_empty());
    assert_eq!(out.decoded.len(), out.result.levels.len());
    assert!(out.result.source.levels.is_empty(), "no source side");
    assert_eq!(
        m.preview.notice.as_deref(),
        Some("DDS input: no source image")
    );
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[test]
fn a_result_for_a_collapsed_texture_is_dropped() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.expand("landscape/rock01_rmaos");
    m.encode_now();
    m.collapse();
    assert!(!m.busy(), "collapsing cancels the work");
    assert!(
        m.poll_until_stale_drop(StaleKind::Encode, Duration::from_secs(30)),
        "the collapsed texture's reply never came"
    );
    assert_eq!(m.preview.item, None);
    assert!(matches!(m.preview.encoded, EncodedState::NotEncoded));
}

#[test]
fn live_encode_is_saved_and_encodes_on_expand() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let path = d.path().join("gui.toml");
    m.settings_path = Some(path.clone());
    m.set_live(true);
    assert!(sdc_gui::settings::GuiSettings::load(&path).0.live_encode);
    m.expand("landscape/rock01_rmaos");
    settle(&mut m);
    assert!(matches!(m.preview.encoded, EncodedState::NotEncoded));
    let t0 = Instant::now();
    m.tick(t0);
    m.tick(t0 + DEBOUNCE);
    assert!(matches!(m.preview.encoded, EncodedState::Encoding { .. }));
    settle(&mut m);
    assert!(matches!(m.preview.encoded, EncodedState::Done(_)));
}

#[test]
fn the_gpu_limit_lowers_the_preview_limit() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    assert_eq!(m.preview_limit(), 4096, "a constant 4096 on a big GPU");
    m.gpu_max_dim = 8192;
    assert_eq!(m.preview_limit(), 4096, "a bigger GPU does not raise it");
    m.gpu_max_dim = 32;
    assert_eq!(m.preview_limit(), 32);
    m.expand("landscape/rock01_rmaos");
    settle(&mut m);
    let SourceState::Ready(src) = &m.preview.source else {
        panic!("no source")
    };
    assert_eq!(src.first_level, 1, "64 px does not fit 32 px");
    assert_eq!(
        m.preview.notice.as_deref(),
        Some("This GPU shows at most 32 px: previewing from the first mip that fits")
    );
    m.encode_now();
    settle(&mut m);
    let EncodedState::Done(out) = &m.preview.encoded else {
        panic!("not done")
    };
    assert_eq!(out.result.source.first_level, 1);
}

#[test]
fn a_gpu_limit_that_changes_nothing_adds_no_notice() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.gpu_max_dim = 1024;
    m.expand("landscape/rock01_rmaos");
    settle(&mut m);
    assert!(m.preview.notice.is_none(), "{:?}", m.preview.notice);
}

/// Writes a 16x16 full-chain DDS of `pf` with every texel `px` (raw level bytes per texel).
fn raw_dds(path: &std::path::Path, dxgi: u32, bpp: u32, texel: &[u8]) {
    let mut levels = vec![];
    let mut s = 16u32;
    loop {
        levels.extend(
            std::iter::repeat_n(texel, (s * s) as usize)
                .flatten()
                .copied(),
        );
        if s == 1 {
            break;
        }
        s /= 2;
    }
    let mut hd = [0u32; 31];
    hd[0] = 124;
    hd[1] = 0x1 | 0x2 | 0x4 | 0x8 | 0x1000 | 0x2_0000;
    hd[2] = 16;
    hd[3] = 16;
    hd[4] = 16 * bpp;
    hd[5] = 1;
    hd[6] = 5;
    hd[18] = 32;
    hd[19] = 0x4;
    hd[20] = u32::from_le_bytes(*b"DX10");
    hd[26] = 0x1000 | 0x8 | 0x40_0000;
    let mut b = b"DDS ".to_vec();
    for v in hd {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for v in [dxgi, 3, 0, 1, 0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend(levels);
    std::fs::write(path, b).unwrap();
}

/// DECISIONS S5: N11 ends. sdc's own rgba8 and a third-party BGRX8 preview from the CPU decode.
#[test]
fn uncompressed_dds_inputs_preview_from_the_cpu_decode() {
    for (name, dxgi, bpp, texel, want) in [
        (
            "own.dds",
            87u32,
            4u32,
            vec![30u8, 20, 10, 40],
            [10.0f32, 20.0, 30.0, 40.0],
        ),
        (
            "third.dds",
            88,
            4,
            vec![30, 20, 10, 0],
            [10.0, 20.0, 30.0, 255.0],
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = support::mod_folder(d.path());
        raw_dds(&root.join("landscape").join(name), dxgi, bpp, &texel);
        let mut m = opened(d.path());
        m.expand(&format!("landscape/{name}"));
        settle(&mut m);
        let EncodedState::Done(out) = &m.preview.encoded else {
            panic!("{name}: {:?}", m.preview.encoded)
        };
        let px = out.decoded_mip(0).unwrap()[0];
        for c in 0..4 {
            assert!((px[c] * 255.0 - want[c]).abs() < 0.5, "{name} c{c}: {px:?}");
        }
    }
}

/// The red code of a tile of a 16x16 float DDS whose texels are `[v, -3, 0, 1]`; also checks the pane's format.
fn float_tile_red(f32s: bool, v: f32) -> u8 {
    let texel: Vec<u8> = if f32s {
        [v, -3.0, 0.0, 1.0]
            .iter()
            .flat_map(|c| c.to_le_bytes())
            .collect()
    } else {
        [v, -3.0, 0.0, 1.0]
            .iter()
            .flat_map(|c| half::f16::from_f32(*c).to_le_bytes())
            .collect()
    };
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("hdr.dds");
    raw_dds(
        &p,
        if f32s { 2 } else { 10 },
        if f32s { 16 } else { 8 },
        &texel,
    );
    // The main preview reads it as an HDR format, so the shader tone-maps it.
    assert!(dds_preview(&p, 64).unwrap().result.format.is_hdr());
    let t = dds_thumbnail(&p).unwrap();
    // Negative green is 0 before the map; alpha is untouched.
    assert_eq!((t.rgba[1], t.rgba[3]), (0, 255), "f32 {f32s}");
    t.rgba[0]
}

/// Note FM31: an HDR DDS tile maps `x / (1 + x)` then sRGB, so values above 1
/// stay apart; an LDR tile keeps its stored codes.
#[test]
fn hdr_preview_tone_maps_values_above_one() {
    for f32s in [true, false] {
        let codes: Vec<u8> = [1.0, 4.0, 16.0]
            .iter()
            .map(|v| float_tile_red(f32s, *v))
            .collect();
        // x / (1 + x) gives 0.5, 0.8, 0.941; sRGB-encoded: 188, 231, 248.
        assert_eq!(codes, [188, 231, 248], "f32 {f32s}");
    }
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("ldr.dds");
    raw_dds(&p, 87, 4, &[30u8, 20, 200, 40]);
    let t = dds_thumbnail(&p).unwrap();
    assert_eq!(t.rgba[..4], [200, 20, 30, 40], "a BGRA8 tile is as stored");
}

/// Fix round 1: a 4x4 BC6H UF16 DDS (one mip, one mode-3 block: 10-bit endpoints, every texel `v10` in all three
/// channels). Whatever float that decodes to is above 1, which the test checks.
fn bc6h_dds(path: &std::path::Path, v10: u128) {
    let block: u128 = 3 | (v10 << 5) | (v10 << 15) | (v10 << 25);
    let mut hd = [0u32; 31];
    hd[0] = 124;
    hd[1] = 0x1 | 0x2 | 0x4 | 0x1000 | 0x8_0000;
    hd[2] = 4;
    hd[3] = 4;
    hd[4] = 16;
    hd[5] = 1;
    hd[6] = 1;
    hd[18] = 32;
    hd[19] = 0x4;
    hd[20] = u32::from_le_bytes(*b"DX10");
    hd[26] = 0x1000;
    let mut b = b"DDS ".to_vec();
    for v in hd {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for v in [95u32, 3, 0, 1, 0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&block.to_le_bytes());
    std::fs::write(path, b).unwrap();
}

/// Fix round 1: a BC6H tile is tone-mapped too (the decode's float is above 1, so a clamp would give 255).
#[test]
fn a_bc6h_tile_is_tone_mapped() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("bc6h.dds");
    bc6h_dds(&p, 548);
    let out = dds_preview(&p, 64).unwrap();
    assert!(out.result.format.is_hdr());
    let x = out.decoded_mip(0).unwrap()[0][0];
    assert!(x > 1.5 && x.is_finite(), "decoded {x}");
    let m = x / (1.0 + x);
    let want = 255.0 * (1.055 * m.powf(1.0 / 2.4) - 0.055);
    let tile = dds_thumbnail(&p).unwrap();
    assert!(tile.rgba[0] < 255, "not clamped: {:?}", &tile.rgba[..4]);
    assert!(
        (f32::from(tile.rgba[0]) - want).abs() <= 1.0,
        "{:?} vs {want}",
        &tile.rgba[..4]
    );
}

/// Note NC6: a bare BC6H DDS has no sub-type, so its result carries the tone map (FM31, as
/// `a_bc6h_tile_is_tone_mapped` expects of its tile); an LDR DDS carries none.
#[test]
fn a_bare_bc6h_dds_is_tone_mapped() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("bc6h.dds");
    bc6h_dds(&p, 548);
    let out = dds_preview(&p, 64).unwrap();
    assert_eq!(out.result.display, Some(HdrDisplay::ToneMap));
    assert_eq!(out.result.source.display, None, "no source side");
    let p = d.path().join("ldr.dds");
    raw_dds(&p, 87, 4, &[30u8, 20, 200, 40]);
    assert_eq!(dds_preview(&p, 64).unwrap().result.display, None);
}

// ---- Note NC6: each pane shows the display mode of the response it shows. ----

const WALL: &str = "a/wall.png";
pub(crate) const LAMP: &str = "a/lamp.hdr";

/// `dir/textures` with a flat opaque 16-bit `a/wall.png` (stored 0.5, 0.3, 0.7) and `sdc_toml`, opened with Live encode
/// off: a full plan.
fn wall(dir: &std::path::Path, sdc_toml: &str) -> AppModel {
    let root = dir.join("textures");
    png16(&root.join("a"), "wall.png", [32768, 19661, 45875]);
    opened_with(dir, sdc_toml)
}

fn opened_with(dir: &std::path::Path, sdc_toml: &str) -> AppModel {
    let root = dir.join("textures");
    std::fs::write(root.join("sdc.toml"), sdc_toml).unwrap();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(dir.join("export")),
        ..Default::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.open_folder(root);
    settle(&mut m);
    assert!(!m.preview.live);
    m
}

/// The display mode of the result the Encoded pane shows (`None`: nothing shown).
fn encoded_display(m: &AppModel) -> Option<Option<HdrDisplay>> {
    m.preview.encoded.shown().map(|o| o.result.display)
}

/// The display mode of the source the Source pane shows (`None`: not loaded).
fn source_display(m: &AppModel) -> Option<Option<HdrDisplay>> {
    match &m.preview.source {
        SourceState::Ready(s) => Some(s.display),
        _ => None,
    }
}

/// Past the debounce after an edit, so the source is read again; then idle.
fn refresh_source(m: &mut AppModel) {
    let t = Instant::now();
    m.tick(t);
    m.tick(t + DEBOUNCE + Duration::from_millis(1));
    settle(m);
}

/// A BC6H diffuse's result shows as its BC7 UNORM form (`AsUnormCodes`) and keeps that mode while it is stale after a
/// switch to BC7, until the BC7 result lands. Opened as BC6H, so the full plan's job; the switch is the fast re-plan.
#[test]
fn a_stale_result_keeps_its_own_display() {
    use engine::config::{ColorTag, Format};
    let d = tempfile::tempdir().unwrap();
    let mut m = wall(
        d.path(),
        "[files.\"a/wall.png\"]\nsubtype = \"diffuse\"\nformat = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\n",
    );
    m.expand(WALL);
    settle(&mut m);
    assert_eq!(source_display(&m), Some(Some(HdrDisplay::AsUnormCodes)));
    m.encode_now();
    settle(&mut m);
    assert_eq!(encoded_display(&m), Some(Some(HdrDisplay::AsUnormCodes)));
    m.set_format(WALL, Format::Bc7, ColorTag::Unorm);
    settle(&mut m);
    refresh_source(&mut m);
    let EncodedState::Stale(out) = &m.preview.encoded else {
        panic!("stale: {:?}", m.preview.encoded)
    };
    assert_eq!(out.result.format, Format::Bc6hUf16);
    assert_eq!(out.result.display, Some(HdrDisplay::AsUnormCodes));
    assert_eq!(source_display(&m), Some(None), "the BC7 job's source");
    m.encode_now();
    settle(&mut m);
    assert!(matches!(m.preview.encoded, EncodedState::Done(_)));
    assert_eq!(encoded_display(&m), Some(None));
}

/// With Live encode off, a switch from BC7 to BC6H reads the source again and that response carries its own mode
/// (`AsUnormCodes`), while nothing is encoded. The switch is the fast re-plan; the open is the full plan.
#[test]
fn a_source_refresh_with_live_encode_off_carries_its_mode() {
    use engine::config::{ColorTag, Format};
    let d = tempfile::tempdir().unwrap();
    let mut m = wall(d.path(), "[files.\"a/wall.png\"]\nsubtype = \"diffuse\"\n");
    m.expand(WALL);
    settle(&mut m);
    assert_eq!(source_display(&m), Some(None), "premise: BC7");
    m.set_format(WALL, Format::Bc6hUf16, ColorTag::NotApplicable);
    settle(&mut m);
    assert_eq!(
        m.item(WALL).unwrap().job.as_ref().unwrap().profile.format,
        Format::Bc6hUf16
    );
    refresh_source(&mut m);
    assert_eq!(source_display(&m), Some(Some(HdrDisplay::AsUnormCodes)));
    assert!(matches!(m.preview.encoded, EncodedState::NotEncoded));
}

/// The shared controls follow both panes: a float glow peaking at 4 in BC6H (its source tone-mapped, `ToneMapEncoded`)
/// beside its stale BC7 encode (not tone-mapped) offers the sRGB / UNORM buttons and the exposure slider at once.
/// The old rule read the shown result's format alone, so the exposure was missing.
#[test]
fn controls_follow_both_panes() {
    use eframe::egui::{self, accesskit::Role};
    use egui_kittest::kittest::{NodeT, Queryable};
    use engine::config::{ColorTag, Format};
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    image::DynamicImage::ImageRgb32F(image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgb([4.0 * x as f32 / 63.0, 2.0 * y as f32 / 63.0, 0.25f32])
    }))
    .save(root.join(LAMP))
    .unwrap();
    let mut m = opened_with(
        d.path(),
        "[files.\"a/lamp.hdr\"]\nsubtype = \"glow\"\nalpha.policy = \"remove\"\n",
    );
    m.expand(LAMP);
    m.encode_now();
    settle(&mut m);
    m.set_format(LAMP, Format::Bc6hUf16, ColorTag::NotApplicable);
    settle(&mut m);
    refresh_source(&mut m);
    // Premise: each pane shows its own response.
    assert!(matches!(m.preview.encoded, EncodedState::Stale(_)));
    assert_eq!(encoded_display(&m), Some(None));
    assert_eq!(source_display(&m), Some(Some(HdrDisplay::ToneMapEncoded)));
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    let bar = support::panel(&h.ctx, "preview-toolbar");
    let in_bar = |role: Role, label: &str| {
        h.query_all_by_role(role)
            .filter(|n| bar.contains_rect(n.rect()))
            .filter(|n| n.accesskit_node().label().as_deref() == Some(label))
            .map(|n| !n.accesskit_node().is_disabled())
            .collect::<Vec<bool>>()
    };
    assert_eq!(in_bar(Role::Slider, "Exposure"), [true], "exposure shows");
    assert_eq!(in_bar(Role::Button, "sRGB"), [true], "sRGB is enabled");
    assert_eq!(in_bar(Role::Button, "UNORM"), [true], "UNORM is enabled");
}

/// `dir/textures/a/lamp.hdr`, a float glow peaking at 4, opened with `files` as its `[files]` entry (after the subtype
/// and alpha lines), Live encode off.
pub(crate) fn lamp(dir: &std::path::Path, files: &str) -> AppModel {
    let root = dir.join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    image::DynamicImage::ImageRgb32F(image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgb([4.0 * x as f32 / 63.0, 2.0 * y as f32 / 63.0, 0.25f32])
    }))
    .save(root.join(LAMP))
    .unwrap();
    let toml =
        format!("[files.\"a/lamp.hdr\"]\nsubtype = \"glow\"\nalpha.policy = \"remove\"\n{files}");
    opened_with(dir, &toml)
}

/// The toolbar as `ui::preview::draw` shows it with `gpu`: (the Exposure slider shows, sRGB is enabled).
fn controls_with(m: AppModel, gpu: sdc_gui::ui::preview::GpuStatus) -> (bool, bool) {
    use eframe::egui::{self, accesskit::Role};
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut ui_state = sdc_gui::ui::preview::PreviewUi::default();
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            move |ui, m: &mut AppModel| sdc_gui::ui::preview::draw(ui, m, &mut ui_state, &gpu),
            m,
        );
    h.run();
    let bar = support::panel(&h.ctx, "preview-toolbar");
    let in_bar = |role: Role, label: &str| {
        h.query_all_by_role(role)
            .filter(|n| bar.contains_rect(n.rect()))
            .filter(|n| n.accesskit_node().label().as_deref() == Some(label))
            .map(|n| !n.accesskit_node().is_disabled())
            .collect::<Vec<bool>>()
    };
    let srgb = in_bar(Role::Button, "sRGB");
    assert_eq!(srgb.len(), 1, "one sRGB button");
    (!in_bar(Role::Slider, "Exposure").is_empty(), srgb[0])
}

/// A renderer with both panes' textures up, and the heatmap's when `heatmap`.
fn all_drawn(heatmap: bool) -> sdc_gui::ui::preview::GpuStatus {
    sdc_gui::ui::preview::GpuStatus {
        renderer: true,
        source: true,
        encoded: Some(sdc_gui::render::UploadPath::Bc),
        heatmap,
    }
}

/// Note NC6 fix round 1: the controls follow what the panes draw. A tone-mapped glow source beside its stale BC7
/// encode offers both controls; with the heatmap drawn over the Encoded pane, only the tone-mapped source is left, so
/// the sRGB / UNORM buttons grey. Counting the hidden BC7 encode left them enabled.
#[test]
fn a_heatmap_hides_its_encode_from_the_controls() {
    use engine::config::{ColorTag, Format};
    let d = tempfile::tempdir().unwrap();
    let mut m = lamp(d.path(), "");
    m.expand(LAMP);
    m.encode_now();
    settle(&mut m);
    m.set_format(LAMP, Format::Bc6hUf16, ColorTag::NotApplicable);
    settle(&mut m);
    refresh_source(&mut m);
    assert_eq!(encoded_display(&m), Some(None), "premise: stale BC7");
    assert_eq!(source_display(&m), Some(Some(HdrDisplay::ToneMapEncoded)));
    m.view.heatmap = true;
    assert_eq!(controls_with(m, all_drawn(true)), (true, false));
}

/// Note NC6 fix round 1, the reverse: an SDR source beside the glow's stale BC6H encode (tone-mapped). With the
/// heatmap drawn, or with the encode's texture not uploaded, nothing tone-mapped is on screen, so the exposure goes;
/// with both drawn it shows. Counting the hidden encode kept the exposure.
#[test]
fn a_hidden_or_failed_encode_drops_the_exposure() {
    use engine::config::{ColorTag, Format};
    let stale_hdr_beside_sdr = |dir: &std::path::Path| {
        let mut m = lamp(dir, "format = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\n");
        m.expand(LAMP);
        m.encode_now();
        settle(&mut m);
        m.set_format(LAMP, Format::Bc7, ColorTag::Unorm);
        settle(&mut m);
        refresh_source(&mut m);
        assert_eq!(
            encoded_display(&m),
            Some(Some(HdrDisplay::ToneMapEncoded)),
            "premise: stale BC6H"
        );
        assert_eq!(source_display(&m), Some(None));
        m
    };
    let d = tempfile::tempdir().unwrap();
    let mut m = stale_hdr_beside_sdr(&d.path().join("heat"));
    m.view.heatmap = true;
    assert_eq!(controls_with(m, all_drawn(true)), (false, true), "heatmap");
    let m = stale_hdr_beside_sdr(&d.path().join("both"));
    assert_eq!(
        controls_with(m, all_drawn(false)),
        (true, true),
        "both drawn"
    );
    let failed = sdc_gui::ui::preview::GpuStatus {
        encoded: Some(sdc_gui::render::UploadPath::Skipped("too large")),
        ..all_drawn(false)
    };
    let m = stale_hdr_beside_sdr(&d.path().join("failed"));
    assert_eq!(controls_with(m, failed), (false, true), "failed upload");
}

/// Note NC6 fix round 1: removing a float albedo's `[files]` linear content changes only provenance: the profile
/// stays linear through the `float-source` fact, but the mode goes from `AsRawLinear` to `AsSrgbCodes`. With Live
/// encode off the encode turns stale and the source is read again with the new mode. A signature of the profile and
/// inputs alone left the old preview current.
#[test]
fn removing_an_explicit_linear_refreshes_the_preview() {
    const ALB: &str = "a/alb.tif";
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    image::DynamicImage::ImageRgb32F(image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgb([0.1 + 0.4 * x as f32 / 63.0, 0.3 * y as f32 / 63.0, 0.2f32])
    }))
    .save(root.join(ALB))
    .unwrap();
    let mut m = opened_with(
        d.path(),
        "[files.\"a/alb.tif\"]\nsubtype = \"pbr_albedo\"\nformat = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\n\
         color.content = \"linear\"\n",
    );
    m.expand(ALB);
    m.encode_now();
    settle(&mut m);
    assert_eq!(encoded_display(&m), Some(Some(HdrDisplay::AsRawLinear)));
    assert_eq!(source_display(&m), Some(Some(HdrDisplay::AsRawLinear)));
    let profile = m.item(ALB).unwrap().job.as_ref().unwrap().profile.clone();
    m.clear_field(ALB, "color.content");
    settle(&mut m);
    assert_eq!(
        m.item(ALB).unwrap().job.as_ref().unwrap().profile,
        profile,
        "premise: the profile is unchanged"
    );
    refresh_source(&mut m);
    assert!(
        matches!(m.preview.encoded, EncodedState::Stale(_)),
        "the encode is stale, not {}",
        match m.preview.encoded {
            EncodedState::Done(_) => "Done",
            _ => "another state",
        }
    );
    assert_eq!(source_display(&m), Some(Some(HdrDisplay::AsSrgbCodes)));
}

/// Note NC6 fix round 2: the worker hands over an `AsSrgbCodes` response with its upload-ready codes, every level of
/// both sides, so the UI thread converts nothing; the stored samples stay for the readout and the heatmap. A
/// tone-mapped glow carries none (no second buffer where no codes are drawn).
#[test]
fn srgb_codes_arrive_ready_for_upload() {
    use sdc_gui::render::srgb_codes_rgba16f;
    const ALB: &str = "a/alb.tif";
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    std::fs::create_dir_all(root.join("a")).unwrap();
    image::DynamicImage::ImageRgb32F(image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgb([0.1 + 0.4 * x as f32 / 63.0, 0.3 * y as f32 / 63.0, 0.2f32])
    }))
    .save(root.join(ALB))
    .unwrap();
    let mut m = opened_with(
        d.path(),
        "[files.\"a/alb.tif\"]\nsubtype = \"pbr_albedo\"\nformat = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\n",
    );
    m.expand(ALB);
    m.encode_now();
    settle(&mut m);
    assert_eq!(source_display(&m), Some(Some(HdrDisplay::AsSrgbCodes)));
    assert_eq!(encoded_display(&m), Some(Some(HdrDisplay::AsSrgbCodes)));
    let SourceState::Ready(src) = &m.preview.source else {
        panic!("no source")
    };
    let source: Vec<Vec<u8>> = src
        .levels
        .iter()
        .map(|l| srgb_codes_rgba16f(&l.px))
        .collect();
    assert!(src.levels.len() > 1, "premise: a chain");
    assert!(
        src.codes == source,
        "the source's codes are its levels' codes"
    );
    let out = m.preview.encoded.shown().expect("an encode");
    for i in 0..out.decoded.len() {
        let want = srgb_codes_rgba16f(out.decoded_mip(i).unwrap());
        assert!(out.upload_codes(i) == Some(&want[..]), "encoded mip {i}");
    }

    let d = tempfile::tempdir().unwrap();
    let mut m = lamp(d.path(), "format = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\n");
    m.expand(LAMP);
    m.encode_now();
    settle(&mut m);
    assert_eq!(source_display(&m), Some(Some(HdrDisplay::ToneMapEncoded)));
    let SourceState::Ready(src) = &m.preview.source else {
        panic!("no source")
    };
    assert!(src.codes.is_empty(), "a tone-mapped source has no codes");
    assert_eq!(m.preview.encoded.shown().unwrap().upload_codes(0), None);
}

/// Trace #32: Encode now during an export says it waits, so it encodes once the export is done (Live encode off).
#[test]
fn encode_now_during_an_export_runs_when_the_export_ends() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.expand("landscape/rock01_rmaos");
    settle(&mut m);
    m.export.running = Some(Default::default());
    m.encode_now();
    let t0 = Instant::now();
    m.tick(t0 + DEBOUNCE * 2);
    assert!(
        matches!(m.preview.encoded, EncodedState::NotEncoded),
        "waits while the export runs"
    );
    assert!(m.preview.notice.is_some(), "the notice says it waits");
    m.export.running = None;
    m.tick(t0 + DEBOUNCE * 3);
    m.tick(t0 + DEBOUNCE * 5);
    settle(&mut m);
    assert!(matches!(m.preview.encoded, EncodedState::Done(_)));
    assert!(m.preview.notice.is_none(), "and goes once it has run");
}

/// Note NW13: the "suggested settings" notice that Encode now's wait replaced comes back when the wait ends.
#[test]
fn the_suggested_notice_returns_after_an_encode_waited_for_the_export() {
    const SUGGESTED: &str = "Preview of the suggested settings";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.expand("landscape/leaf.png");
    assert_eq!(m.preview.notice.as_deref(), Some(SUGGESTED));
    m.export.running = Some(Default::default());
    m.encode_now();
    assert_eq!(
        m.preview.notice.as_deref(),
        Some("Preview encoding waits for the export to finish")
    );
    m.export.running = None;
    let t0 = Instant::now();
    m.tick(t0 + DEBOUNCE * 2);
    m.tick(t0 + DEBOUNCE * 3);
    m.tick(t0 + DEBOUNCE * 5);
    assert_eq!(m.preview.notice.as_deref(), Some(SUGGESTED));
}

/// Note NW13: pressing Encode now again once the export is done, before the debounce, also puts the notice back.
#[test]
fn encode_now_after_the_export_restores_the_suggested_notice_too() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.expand("landscape/leaf.png");
    m.export.running = Some(Default::default());
    m.encode_now();
    m.export.running = None;
    m.encode_now();
    assert_eq!(
        m.preview.notice.as_deref(),
        Some("Preview of the suggested settings")
    );
}

/// Note HF3 guard: a no-set texture asks nothing, so the wait ends with no notice.
#[test]
fn a_no_set_texture_has_no_notice_after_the_wait() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.remove_member("landscape/leaf", "landscape/leaf.png")
        .expect("removed");
    settle(&mut m);
    m.expand("landscape/leaf.png");
    m.export.running = Some(Default::default());
    m.encode_now();
    m.export.running = None;
    let t0 = Instant::now();
    m.tick(t0 + DEBOUNCE * 2);
    m.tick(t0 + DEBOUNCE * 3);
    m.tick(t0 + DEBOUNCE * 5);
    assert_eq!(m.preview.notice, None);
}

/// The labels of the expanded preview's toolbar controls, sorted.
fn toolbar_controls(m: AppModel) -> (Vec<String>, Vec<(String, eframe::egui::Pos2)>) {
    use eframe::egui::{self, accesskit::Role};
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    let bar = support::panel(&h.ctx, "preview-toolbar");
    let mut out = vec![];
    for role in [
        Role::Button,
        Role::CheckBox,
        Role::SpinButton,
        Role::Slider,
        Role::ComboBox,
    ] {
        for n in h.query_all_by_role(role) {
            if bar.contains_rect(n.rect()) {
                if let Some(l) = n.accesskit_node().label() {
                    out.push(l);
                }
            }
        }
    }
    out.sort();
    // The pane captions: where the source and the encoded pane start.
    let mut panes = vec![];
    for c in &h.output().shapes {
        if let egui::Shape::Text(t) = &c.shape {
            if matches!(t.galley.text(), "Source" | "Encoded") {
                panes.push((t.galley.text().to_string(), t.pos));
            }
        }
    }
    (out, panes)
}

/// egui-ui-rules: at the doc-shot and narrower widths no toolbar control is cut off by the panel's edge (the flow
/// wraps whole widgets).
#[test]
fn no_toolbar_control_is_clipped_at_narrow_widths() {
    use eframe::egui::{self, accesskit::Role};
    use egui_kittest::kittest::{NodeT, Queryable};
    for width in [960.0, 1100.0, 1280.0, 1600.0] {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened(d.path());
        m.expand("landscape/rock01_rmaos");
        settle(&mut m);
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(width, 810.0))
            .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
        h.run();
        let bar = support::panel(&h.ctx, "preview-toolbar");
        for role in [Role::Button, Role::CheckBox, Role::Slider] {
            for n in h.query_all_by_role(role) {
                let r = n.rect();
                let inside_row =
                    bar.x_range().contains(r.min.x) && r.min.y >= bar.min.y && r.max.y <= bar.max.y;
                if inside_row {
                    assert!(
                        r.max.x <= bar.max.x + 0.5,
                        "{width}: {:?} {r:?} runs past the toolbar {bar:?}",
                        n.accesskit_node().label()
                    );
                }
            }
        }
    }
}

/// Note FM26: the preview offers the side-by-side pair with Heatmap, Lens and Tile 3×3, and the HDR
/// exposure only for an HDR texture. Pin, Compare, Split and the Range overlay are gone.
#[test]
fn preview_offers_side_by_side_heatmap_lens_tile_and_exposure_only() {
    let base = [
        "1:1",
        "A",
        "B",
        "Encode now",
        "Fit",
        "G",
        "Heatmap",
        "Lens",
        "Live encode",
        "Preview",
        "R",
        "RGBA",
        "Tile 3×3",
        "UNORM",
        "sRGB",
        "α-mask",
    ];
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.expand("landscape/rock01_rmaos");
    settle(&mut m);
    m.encode_now();
    settle(&mut m);
    let (got, panes) = toolbar_controls(m);
    // The mip slider of a texture with mips: E28 (Task 2) named it "Mip level"; on 0.36.2 it had no name, so the list
    // left it out.
    let mut want: Vec<&str> = base.to_vec();
    want.push("Mip level");
    want.sort();
    assert_eq!(got, want);
    // Side by side is the only layout: the Source pane starts left of the Encoded one, on the same row.
    let at = |name: &str| panes.iter().find(|(n, _)| n == name).map(|(_, p)| *p);
    let (src, enc) = (
        at("Source").expect("Source pane"),
        at("Encoded").expect("Encoded pane"),
    );
    assert!(enc.x > src.x + 100.0, "{src:?} {enc:?}");
    assert_eq!(src.y, enc.y);

    // An HDR texture adds the exposure slider and nothing else (the exact set, so a dropped or new control shows).
    let d = tempfile::tempdir().unwrap();
    let root = support::mod_folder(d.path());
    raw_dds(
        &root.join("landscape").join("sky.dds"),
        10,
        8,
        &[0, 0x3C, 0, 0x3C, 0, 0x3C, 0, 0x3C],
    );
    let mut m = opened(d.path());
    m.expand("landscape/sky.dds");
    settle(&mut m);
    let (got, _) = toolbar_controls(m);
    let mut want: Vec<&str> = base.to_vec();
    // egui 0.37: a slider's number box shares the slider's name, so the exposure slider lists "Exposure" twice.
    want.extend(["Mip level", "Exposure", "Exposure"]);
    want.sort();
    assert_eq!(got, want);
}

/// Note PC4, PC6: Max reached by a bulk edit, by Copy settings and by the CLI's `--set` gives one data map the same
/// route, record and preview bytes, and Default takes it back, for a map with no alpha and for one with data in alpha.
/// The route follows the profile, not only the source: a varying-alpha `rmaos` moves between the signed route and the
/// stock one as its alpha policy does (`data` and `remove` are both on it, `cutout` is not). Catches a route decided
/// from another job than the one shown, and an edit that leaves the fact of the plan before.
#[test]
fn one_route_everywhere() {
    one_route_everywhere_for(true);
    one_route_everywhere_for(false);
}

/// `varying`: the three copies of the map carry data in alpha.
fn one_route_everywhere_for(varying: bool) {
    use engine::encode::{route, Bc7Route};
    use image::{ImageBuffer, Rgba};
    use sdc_gui::model::bulk::BulkOp;
    use serde_json::json;
    const A: &str = "landscape/a.png";
    const B: &str = "landscape/b.png";
    const C: &str = "landscape/c.png";
    const V: &str = "landscape/v.png";
    const EFFORT: &str = "encoder.effort";
    let texel = |x: u32, y: u32| {
        let k = (7 * x + 5 * y) % 16;
        if (x + 2 * y) % 10 < 5 {
            [20 + 8 * k, 170 - 8 * k, 60].map(|c| c as u8)
        } else {
            [110 + 8 * k, 250 - 8 * k, 150 + 2 * k].map(|c| c as u8)
        }
    };
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("textures/landscape");
    std::fs::create_dir_all(&dir).unwrap();
    for n in ["a.png", "b.png", "c.png"] {
        ImageBuffer::from_fn(64, 64, |x, y| {
            let [r, g, b] = texel(x, y);
            Rgba([r, g, b, if varying { (40 + 2 * y) as u8 } else { 255 }])
        })
        .save(dir.join(n))
        .unwrap();
    }
    ImageBuffer::from_fn(64, 64, |x, y| {
        let [r, g, b] = texel(x, y);
        Rgba([r, g, b, (40 + 2 * x) as u8])
    })
    .save(dir.join("v.png"))
    .unwrap();
    let mut m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    for key in [A, B, C] {
        m.set_field(key, "subtype", json!("generic_data"));
        m.set_field(
            key,
            "alpha.policy",
            json!(if varying { "data" } else { "remove" }),
        );
    }
    m.set_field(V, "subtype", json!("rmaos"));
    settle(&mut m);

    fn job(m: &AppModel, key: &str) -> engine::policy::ResolvedJob {
        m.item(key).unwrap().job.clone().unwrap()
    }
    fn previewed(m: &mut AppModel, key: &str) -> Vec<Vec<u8>> {
        m.expand(key);
        m.encode_now();
        settle(m);
        match &m.preview.encoded {
            EncodedState::Done(out) => out.result.levels.clone(),
            _ => panic!("{key}: not encoded"),
        }
    }
    // Exports what changed; the recorded name of `key`'s output.
    fn exported(m: &mut AppModel, key: &str) -> String {
        m.export_clicked();
        assert!(m.review.is_none(), "{:?}", m.review_gate());
        settle(m);
        let root = m.export_root().join("textures");
        let records = engine::manifest::Manifest::at(&root).read().unwrap();
        let record = &records[&key.replace(".png", ".dds")];
        record.raw["encoders"]["bc7e_fixes"]
            .as_str()
            .unwrap()
            .into()
    }

    let stock = previewed(&mut m, A);
    assert_eq!(route(&job(&m, A)), Bc7Route::Std);
    m.apply_bulk_edit(&[A.to_string()], EFFORT, BulkOp::Set(json!("max")));
    settle(&mut m);
    m.apply_copy_settings(A, &[B.to_string()], &[EFFORT.to_string()]);
    settle(&mut m);
    let signed = previewed(&mut m, A);
    assert_ne!(signed, stock);
    assert_eq!(previewed(&mut m, B), signed, "Copy settings");
    for key in [A, B] {
        assert_eq!(route(&job(&m, key)), Bc7Route::PdmSigned, "{key}");
        assert_eq!(exported(&mut m, key), "bc7e-r2-pdm", "{key}");
    }

    // The CLI's request for the third copy of the map.
    let out = d.path().join("cli");
    let mut req = engine::api::BatchRequest::new(vec![dir.clone()], out.clone(), Target::Cs);
    let policy = format!("alpha.policy={}", if varying { "data" } else { "remove" });
    req.overrides = [
        "subtype=generic_data",
        policy.as_str(),
        "file:c.png.encoder.effort=max",
    ]
    .map(|s| engine::overrides::parse_set(s).unwrap())
    .into();
    req.accept = engine::policy::AcceptSuggestions::High;
    let rep = engine::events::Reporter::new(
        std::sync::Arc::new(engine::events::VecSink::default()),
        "cli",
    );
    let cancel = engine::api::CancelToken::default();
    let e = engine::api::Engine::new().unwrap();
    let plan = e.plan(req, &rep, &cancel).unwrap();
    let cli = plan
        .jobs
        .iter()
        .find(|j| j.input.ends_with("c.png"))
        .unwrap()
        .clone();
    e.run(plan, &rep, &cancel).unwrap();
    assert_eq!(route(&cli), Bc7Route::PdmSigned);
    let payloads = |path: &std::path::Path| -> Vec<Vec<u8>> {
        let dds = engine::dds::read_dds(&std::fs::read(path).unwrap()).unwrap();
        let level = |l: &(u32, u32, std::ops::Range<usize>)| dds.data[l.2.clone()].to_vec();
        dds.levels.iter().map(level).collect()
    };
    assert_eq!(payloads(&cli.output), signed, "the CLI");
    let root = cli.output.ancestors().find(|a| a.join("_sdc").is_dir());
    let records = engine::manifest::Manifest::at(root.unwrap())
        .read()
        .unwrap();
    let names: Vec<_> = records
        .iter()
        .filter(|(key, _)| key.ends_with("c.dds"))
        .map(|(_, r)| r.raw["encoders"]["bc7e_fixes"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["bc7e-r2-pdm"], "the CLI's record");
    assert_eq!(payloads(&job(&m, A).output), signed, "the GUI's export");

    m.apply_bulk_edit(&[A.to_string()], EFFORT, BulkOp::Set(json!("default")));
    settle(&mut m);
    assert_eq!(route(&job(&m, A)), Bc7Route::Std, "back to Default");
    assert_eq!(previewed(&mut m, A), stock, "back to Default");

    m.set_field(V, EFFORT, json!("max"));
    settle(&mut m);
    let mut seen = vec![];
    for (policy, want, name) in [
        ("data", Bc7Route::PdmSigned, "bc7e-r2-pdm"),
        ("cutout", Bc7Route::Pdm, "bc7e-r1-pdm"),
        ("remove", Bc7Route::PdmSigned, "bc7e-r2-pdm"),
        ("data", Bc7Route::PdmSigned, "bc7e-r2-pdm"),
    ] {
        m.set_field(V, "alpha.policy", json!(policy));
        settle(&mut m);
        assert_eq!(route(&job(&m, V)), want, "{policy}");
        let shown = previewed(&mut m, V);
        seen.push(shown.clone());
        assert_eq!(exported(&mut m, V), name, "{policy}");
        assert_eq!(payloads(&job(&m, V).output), shown, "{policy}");
    }
    assert_ne!(seen[0], seen[1], "the stock estimate on the same map");
    assert_eq!(seen[0], seen[3], "back to data");
}

/// Note NR12: the route reads no shader pick, so a Landscape pick leaves a Default `pbr_normal`'s direction weights
/// and its profile alone, and the open preview's weighted encode stays shown. A set edit sends no partial plan, so the
/// full plan is the one that lands the pick.
#[test]
fn a_shader_pick_leaves_the_a1_route_and_the_open_preview() {
    use engine::config::{Effort, Subtype};
    use engine::encode::{route, Bc7Route};
    use engine::shader::Shader;
    const NORMAL: &str = "landscape/rock01_normal.png";
    let job = |m: &AppModel| m.item(NORMAL).unwrap().job.clone().unwrap();
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    // Only BC7 takes the weights, and BC5 is the PBR default (Note SG).
    m.set_field(NORMAL, "format", serde_json::json!("bc7"));
    settle(&mut m);
    let before = job(&m);
    assert_eq!(
        (before.profile.subtype, before.profile.encoder.effort),
        (Subtype::PbrNormal, Effort::Default)
    );
    assert_eq!(
        route(&before),
        Bc7Route::Nm,
        "premise: the PBR pick weights it"
    );
    m.expand(NORMAL);
    m.encode_now();
    settle(&mut m);
    assert!(matches!(m.preview.encoded, EncodedState::Done(_)));
    m.set_live(true);
    m.set_shader("landscape/rock01", Some(Shader::Landscape.into()));
    assert!(!m.partial_pending, "a set edit sends no partial");
    settle(&mut m);
    let now = job(&m);
    assert_eq!(route(&now), Bc7Route::Nm, "the route reads no pick");
    assert_eq!(now.profile, before.profile, "premise");
    let t = Instant::now();
    m.tick(t);
    m.tick(t + DEBOUNCE + Duration::from_millis(1));
    assert!(
        matches!(m.preview.encoded, EncodedState::Done(_)),
        "the weighted encode stays shown"
    );
}
