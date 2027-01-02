use crate::support;
use eframe::egui_wgpu::wgpu;
use eframe::egui_wgpu::{RenderState, RendererOptions};
use engine::config::{Format, Subtype};
use engine::image::Rgba32F;
use engine::ops::HdrDisplay;
use engine::session::{PreviewResult, SourcePreview};
use sdc_gui::model::preview::{PreviewOut, SourceOut};
use sdc_gui::render::*;

#[test]
fn formats_map_to_unorm_block_formats() {
    assert_eq!(
        wgpu_format(Format::Bc7),
        Some(wgpu::TextureFormat::Bc7RgbaUnorm)
    );
    assert_eq!(
        wgpu_format(Format::Bc5),
        Some(wgpu::TextureFormat::Bc5RgUnorm)
    );
    assert_eq!(
        wgpu_format(Format::Bc4),
        Some(wgpu::TextureFormat::Bc4RUnorm)
    );
    assert_eq!(
        wgpu_format(Format::Bc6hUf16),
        Some(wgpu::TextureFormat::Bc6hRgbUfloat)
    );
}

#[test]
fn block_layout_rounds_up_to_whole_blocks() {
    assert_eq!(block_layout(Format::Bc7, 64, 32), (256, 8));
    assert_eq!(block_layout(Format::Bc1, 2, 2), (8, 1));
    assert_eq!(block_layout(Format::Bc4, 1, 1), (8, 1));
}

#[test]
fn bc_upload_needs_support_whole_blocks_and_limits() {
    assert!(can_upload_bc(true, 16384, (4096, 4096)));
    assert!(!can_upload_bc(false, 16384, (4096, 4096)));
    assert!(!can_upload_bc(true, 16384, (2, 2)));
    assert!(!can_upload_bc(true, 4096, (8192, 8192)));
}

#[test]
fn rgba16f_packs_little_endian_halves() {
    let b = to_rgba16f(&[[1.0, 0.5, 0.0, 1.0]]);
    assert_eq!(b, vec![0x00, 0x3c, 0x00, 0x38, 0x00, 0x00, 0x00, 0x3c]);
}

/// Compiles the shader on a real adapter when one exists; skips (passes) without one.
#[test]
fn the_shader_compiles_on_any_available_adapter() {
    let Some(rs) = render_state() else { return };
    let device = &rs.device;
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("preview"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../src/render/preview.wgsl").into()),
    });
    assert!(block_on(scope.pop()).is_none());
}

/// A minimal executor: wgpu's native futures complete on the first poll after the backend call.
fn block_on<F: std::future::Future>(f: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    let mut f = std::pin::pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

// ---- Drawing on a real device. Each of these returns early when there is no adapter. ----

/// A headless render state built with the wgpu setup `main` hands to eframe, shared by every test: creating
/// all-backend instances on several threads at once deadlocks inside Vulkan + GL init, so a process gets one.
fn render_state() -> Option<&'static RenderState> {
    static RS: std::sync::OnceLock<Option<RenderState>> = std::sync::OnceLock::new();
    RS.get_or_init(|| {
        let instance = wgpu::Instance::default();
        block_on(RenderState::create(
            &wgpu_configuration(),
            &instance,
            None,
            RendererOptions::default(),
        ))
        // Straight to stderr: libtest captures `eprintln!` and drops it for a passing test.
        .inspect_err(|e| {
            let _ = std::io::Write::write_fmt(
                &mut std::io::stderr(),
                format_args!("skipped: no GPU adapter: {e}\n"),
            );
        })
        .ok()
    })
    .as_ref()
}

const SIDE: u32 = 8;
/// The pixel in the middle of the 8x8 target.
const MIDDLE: usize = 4 * SIDE as usize + 4;

/// Draws `slot` into an 8x8 target and returns its pixels as RGBA.
fn draw(rs: &RenderState, r: &PreviewRenderer, slot: Slot, params: Params) -> Vec<[u8; 4]> {
    let all = eframe::egui::Rect::from_min_size(
        Default::default(),
        eframe::egui::Vec2::splat(SIDE as f32),
    );
    draw_in(rs, r, slot, params, all)
}

/// [`draw`] with `at` as the viewport.
fn draw_in(
    rs: &RenderState,
    r: &PreviewRenderer,
    slot: Slot,
    params: Params,
    at: eframe::egui::Rect,
) -> Vec<[u8; 4]> {
    let (device, queue) = (&rs.device, &rs.queue);
    let size = wgpu::Extent3d {
        width: SIDE,
        height: SIDE,
        depth_or_array_layers: 1,
    };
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test target"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: rs.target_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test readback"),
        size: 256 * SIDE as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    r.write_params(queue, slot, &params);
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let view = target.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("test pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_viewport(at.min.x, at.min.y, at.width(), at.height(), 0.0, 1.0);
        r.draw(&mut pass, slot, &params, at.width());
    }
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(SIDE),
            },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    readback
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let bgra = rs.target_format == wgpu::TextureFormat::Bgra8Unorm;
    let data = readback.slice(..).get_mapped_range().unwrap();
    let mut out = Vec::new();
    for y in 0..SIDE as usize {
        for x in 0..SIDE as usize {
            let o = y * 256 + x * 4;
            let p = [data[o], data[o + 1], data[o + 2], data[o + 3]];
            out.push(if bgra { [p[2], p[1], p[0], p[3]] } else { p });
        }
    }
    out
}

fn params() -> Params {
    Params {
        uv_offset: [0.0, 0.0],
        uv_scale: [1.0, 1.0],
        mip: 0.0,
        channel: 0,
        view_linear: 0,
        display: DISPLAY_CODES,
        exposure: 1.0,
        tile: 0,
        lens: 0,
        part: WHOLE,
    }
}

fn near(got: [u8; 4], want: [u8; 4]) {
    for i in 0..4 {
        assert!(
            (got[i] as i32 - want[i] as i32).abs() <= 3,
            "got {got:?}, want {want:?}"
        );
    }
}

/// An encoded preview of `w` x `h` made of one mip of `block` repeated, of no known type; `decoded` is what the CPU
/// decode gives.
fn encoded(format: Format, w: u32, h: u32, block: &[u8], decoded: [f32; 4]) -> PreviewOut {
    let blocks = (w.div_ceil(4) * h.div_ceil(4)) as usize;
    PreviewOut {
        note: None,
        subtype: None,
        result: PreviewResult {
            rdo_skipped: false,
            source: SourcePreview {
                first_level: 0,
                dims: vec![(w, h)],
                levels: vec![],
                display: None,
            },
            format,
            srgb: false,
            display: None,
            faces: 1,
            levels: vec![block.repeat(blocks)],
            validation: Default::default(),
            warnings: vec![],
            normal_len: vec![],
        },
        decoded: vec![vec![decoded; (w * h) as usize]].into(),
    }
}

/// A BC4 block: red endpoints 128 and 0, every index 0, so every texel is 128.
const BC4_128: [u8; 8] = [128, 0, 0, 0, 0, 0, 0, 0];

#[test]
fn bc5_shows_a_reconstructed_blue_on_both_upload_paths() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let block: Vec<u8> = [BC4_128, BC4_128].concat();
    let grey = 128.0 / 255.0;
    // 4x4 is a whole block: BC when the device supports it.
    let mut out = encoded(Format::Bc5, 4, 4, &block, [grey, grey, 0.0, 1.0]);
    out.subtype = Some(Subtype::PbrNormal);
    let path = r.set_encoded(rs, &out);
    if r.supports_bc() {
        assert_eq!(path, UploadPath::Bc);
    } else {
        assert!(matches!(path, UploadPath::CpuDecoded(m) if m.contains("no BC texture support")));
    }
    // x = y = 128/255 * 2 - 1 is about 0, so the rebuilt z is about 1, shown as 255.
    let want = [128, 128, 255, 255];
    near(draw(rs, &r, Slot::Encoded, params())[MIDDLE], want);
    // 2x2 is not a multiple of 4: the CPU decode, drawn the same.
    let mut out = encoded(Format::Bc5, 2, 2, &block, [grey, grey, 0.0, 1.0]);
    out.subtype = Some(Subtype::PbrNormal);
    let path = r.set_encoded(rs, &out);
    assert!(matches!(path, UploadPath::CpuDecoded(_)));
    if r.supports_bc() {
        assert_eq!(
            path,
            UploadPath::CpuDecoded("Mip size not a multiple of 4: showing a CPU decode")
        );
    }
    near(draw(rs, &r, Slot::Encoded, params())[MIDDLE], want);
}

/// Controller ruling (M6 Task 11): an RG8 normal rebuilds Z the way BC5 does.
#[test]
fn rg8_shows_a_reconstructed_blue_like_bc5() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let grey = 128.0 / 255.0;
    // `encoded` repeats its block once per 4x4 block: 4 texels of (128, 128) each time. RG8 always takes the CPU decode.
    let mut out = encoded(Format::Rg8, 4, 4, &[128; 8], [grey, grey, 0.0, 1.0]);
    out.subtype = Some(Subtype::PbrNormal);
    assert!(matches!(r.set_encoded(rs, &out), UploadPath::CpuDecoded(_)));
    near(
        draw(rs, &r, Slot::Encoded, params())[MIDDLE],
        [128, 128, 255, 255],
    );
}

/// Only a tangent-space normal has a blue to rebuild: a neutral texel of a flow map, of a two-channel data map and of a
/// model-space normal shows the blue 0 the game samples, as the Source pane does, on both upload paths.
#[test]
fn a_two_channel_map_that_is_no_normal_keeps_its_blue_0() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let block: Vec<u8> = [BC4_128, BC4_128].concat();
    let grey = 128.0 / 255.0;
    for subtype in [
        Some(Subtype::Flow),
        Some(Subtype::GenericTwoChannel),
        Some(Subtype::Msn),
        None,
    ] {
        for (format, side, block) in [
            (Format::Bc5, 4, &block[..]),
            (Format::Bc5, 2, &block[..]),
            (Format::Rg8, 4, &[128; 8][..]),
        ] {
            let mut out = encoded(format, side, side, block, [grey, grey, 0.0, 1.0]);
            out.subtype = subtype;
            r.set_encoded(rs, &out);
            near(
                draw(rs, &r, Slot::Encoded, params())[MIDDLE],
                [128, 128, 0, 255],
            );
        }
    }
}

#[test]
fn bc4_is_grey_and_channels_can_be_isolated() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let grey = 128.0 / 255.0;
    let out = encoded(Format::Bc4, 4, 4, &BC4_128, [grey, grey, grey, 1.0]);
    r.set_encoded(rs, &out);
    near(
        draw(rs, &r, Slot::Encoded, params())[MIDDLE],
        [128, 128, 128, 255],
    );
    // BC4 has no alpha: it reads as opaque, which the alpha view shows as white.
    let alpha = Params {
        channel: 4,
        ..params()
    };
    near(
        draw(rs, &r, Slot::Encoded, alpha)[MIDDLE],
        [255, 255, 255, 255],
    );
}

#[test]
fn the_source_chain_draws_and_a_linear_view_re_encodes_to_srgb() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let level = |w: u32, h: u32, v: f32| Rgba32F {
        width: w,
        height: h,
        px: vec![[v, v, v, 1.0]; (w * h) as usize],
    };
    let src = SourcePreview {
        first_level: 0,
        dims: vec![(2, 2), (1, 1)],
        levels: vec![level(2, 2, 0.5), level(1, 1, 0.25)],
        display: None,
    };
    assert!(r.set_source(rs, &SourceOut::new(src)));
    near(
        draw(rs, &r, Slot::Source, params())[MIDDLE],
        [128, 128, 128, 255],
    );
    // 0.5 linear is 0.735 in sRGB.
    let linear = Params {
        view_linear: 1,
        ..params()
    };
    near(
        draw(rs, &r, Slot::Source, linear)[MIDDLE],
        [188, 188, 188, 255],
    );
    // Mip 1 holds 0.25.
    let mip1 = Params {
        mip: 1.0,
        ..params()
    };
    near(draw(rs, &r, Slot::Source, mip1)[MIDDLE], [64, 64, 64, 255]);
    // A cleared slot draws nothing.
    r.clear(Slot::Source);
    near(draw(rs, &r, Slot::Source, params())[MIDDLE], [0, 0, 0, 0]);
}

#[test]
fn the_heatmap_is_shown_as_is_and_the_alpha_mask_blends_over_a_checkerboard() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    assert!(r.set_heatmap(rs, 1, 1, &[255, 0, 0, 255]));
    near(
        draw(rs, &r, Slot::Heatmap, params())[MIDDLE],
        [255, 0, 0, 255],
    );
    // A fully transparent texel shows only the checkerboard: grey 0.35 or 0.65.
    assert!(r.set_heatmap(rs, 1, 1, &[255, 0, 0, 0]));
    let mask = Params {
        channel: 5,
        ..params()
    };
    let px = draw(rs, &r, Slot::Heatmap, mask)[MIDDLE];
    assert!(px[0] == px[1] && px[1] == px[2], "{px:?}");
    assert!(
        [89, 166].iter().any(|&v| (px[0] as i32 - v).abs() <= 3),
        "{px:?}"
    );
}

#[test]
fn the_wgpu_setup_asks_for_bc_and_the_adapters_limits() {
    let Some(rs) = render_state() else { return };
    let adapter = &rs.adapter;
    let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = wgpu_configuration().wgpu_setup else {
        panic!("a new device is requested");
    };
    let d = (setup.device_descriptor)(adapter);
    assert_eq!(
        d.required_features
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
        adapter
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    );
    assert_eq!(d.required_limits, adapter.limits());
}

#[test]
fn a_bc_chain_down_to_one_texel_uploads_every_mip() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    if !r.supports_bc() {
        eprintln!("skipped: this adapter has no BC texture support");
        return;
    }
    // 8x8 down to 1x1: the 2x2 and 1x1 mips are each written as a whole 4x4 block.
    let dims = vec![(8, 8), (4, 4), (2, 2), (1, 1)];
    let mut out = encoded(Format::Bc4, 8, 8, &BC4_128, [0.0; 4]);
    out.result.levels = dims
        .iter()
        .map(|&(w, h)| BC4_128.repeat((w as usize).div_ceil(4) * (h as usize).div_ceil(4)))
        .collect();
    out.result.source.dims = dims;
    assert_eq!(r.set_encoded(rs, &out), UploadPath::Bc);
    for mip in [0.0, 1.0, 2.0, 3.0] {
        let p = Params { mip, ..params() };
        near(draw(rs, &r, Slot::Encoded, p)[MIDDLE], [128, 128, 128, 255]);
    }
}

/// The tone map is for colour: the alpha view and the alpha mask of a float texture show the alpha it holds, on both
/// panes (T104).
#[test]
fn a_tone_mapped_texture_keeps_its_alpha() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let texel = |a: f32| [4.0, 4.0, 4.0, a];
    let view = |channel: u32, display: HdrDisplay| Params {
        channel,
        ..params().with_display(Some(display), false)
    };
    for display in [HdrDisplay::ToneMap, HdrDisplay::ToneMapEncoded] {
        for a in [0.0, 0.5, 1.0] {
            let src = SourcePreview {
                first_level: 0,
                dims: vec![(1, 1)],
                levels: vec![Rgba32F {
                    width: 1,
                    height: 1,
                    px: vec![texel(a)],
                }],
                display: Some(display),
            };
            assert!(r.set_source(rs, &SourceOut::new(src)));
            let out = encoded(Format::Rgba16f, 4, 4, &[0; 8], texel(a));
            r.set_encoded(rs, &out);
            for slot in [Slot::Source, Slot::Encoded] {
                let grey = (a * 255.0f32).round() as u8;
                near(
                    draw(rs, &r, slot, view(4, display))[MIDDLE],
                    [grey, grey, grey, 255],
                );
                // The colour is drawn whole, whatever the alpha.
                let rgb = draw(rs, &r, slot, view(0, display))[MIDDLE];
                assert!(rgb[0] > 200 && rgb[3] == 255, "{slot:?} {a}: {rgb:?}");
            }
            // The mask: a clear texel shows the checkerboard's grey (0.35 or 0.65), an opaque one the colour.
            let mask = draw(rs, &r, Slot::Encoded, view(5, display))[MIDDLE][0];
            assert!(
                if a == 0.0 { mask < 170 } else { mask > 150 },
                "{a}: {mask}"
            );
        }
    }
}

/// Item 15: exposure multiplies before the tone map. EV 0 (factor 1) is the old output; EV +1 (factor 2) shows 0.5 as
/// EV 0 shows 1.0.
#[test]
fn exposure_scales_hdr_values_before_the_tone_map() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let level = |w: u32, h: u32, v: f32| Rgba32F {
        width: w,
        height: h,
        px: vec![[v, v, v, 1.0]; (w * h) as usize],
    };
    let src = SourcePreview {
        first_level: 0,
        dims: vec![(2, 2), (1, 1)],
        levels: vec![level(2, 2, 1.0), level(1, 1, 0.5)],
        display: None,
    };
    assert!(r.set_source(rs, &SourceOut::new(src)));
    let hdr = |mip: f32, exposure: f32| Params {
        mip,
        display: DISPLAY_TONE_MAP,
        exposure,
        ..params()
    };
    // 1.0 tone-maps to 0.5 linear, 0.735 in sRGB: 188, as before exposure existed.
    let one = draw(rs, &r, Slot::Source, hdr(0.0, 1.0))[MIDDLE];
    near(one, [188, 188, 188, 255]);
    // Mip 1 holds 0.5: one stop up it shows exactly as 1.0 does.
    near(draw(rs, &r, Slot::Source, hdr(1.0, 2.0))[MIDDLE], one);
    // And it is brighter than 0.5 at EV 0.
    assert!(draw(rs, &r, Slot::Source, hdr(1.0, 1.0))[MIDDLE][0] < one[0] - 10);
    // Fix round 1: a negative value stays black (unclamped, -2 / (1 - 2) would draw as +2).
    let neg = SourcePreview {
        first_level: 0,
        dims: vec![(1, 1)],
        levels: vec![level(1, 1, -2.0)],
        display: None,
    };
    assert!(r.set_source(rs, &SourceOut::new(neg)));
    for exposure in [1.0, 0.25] {
        near(
            draw(rs, &r, Slot::Source, hdr(0.0, exposure))[MIDDLE],
            [0, 0, 0, 255],
        );
    }
}

/// Note NC6: an sRGB-encoded HDR sample (`ToneMapEncoded`) is decoded to linear before the tone map, with exposure.
/// The stored 1.8247963 is the extended sRGB of 4.0, so it shows as a linear 4.0 does (231), in either view position;
/// one stop down it shows as 2.0. Tone-mapping the stored value as linear gives 212, and a decode after the tone map
/// another value again.
#[test]
fn render_preview_tone_map_encoded_decodes_before_the_tone_map() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let flat = |v: f32| SourcePreview {
        first_level: 0,
        dims: vec![(1, 1)],
        levels: vec![Rgba32F {
            width: 1,
            height: 1,
            px: vec![[v, v, v, 1.0]],
        }],
        display: None,
    };
    let tone_map = |exposure: f32| Params {
        exposure,
        ..params().with_display(Some(HdrDisplay::ToneMap), false)
    };
    let encoded = |exposure: f32, view_linear: bool| Params {
        exposure,
        ..params().with_display(Some(HdrDisplay::ToneMapEncoded), view_linear)
    };
    assert!(r.set_source(rs, &SourceOut::new(flat(4.0))));
    let four = draw(rs, &r, Slot::Source, tone_map(1.0))[MIDDLE];
    near(four, [231, 231, 231, 255]);
    assert!(r.set_source(rs, &SourceOut::new(flat(2.0))));
    let two = draw(rs, &r, Slot::Source, tone_map(1.0))[MIDDLE];
    assert!(r.set_source(rs, &SourceOut::new(flat(1.824_796_3))));
    for view_linear in [false, true] {
        near(
            draw(rs, &r, Slot::Source, encoded(1.0, view_linear))[MIDDLE],
            four,
        );
    }
    near(draw(rs, &r, Slot::Source, encoded(0.5, false))[MIDDLE], two);
}

/// The stored (sRGB) 16-bit codes of the flat source the BC6H previews use: 0.5, 0.3 and 0.7.
const MID16: [u16; 3] = [32768, 19661, 45875];

/// A flat 64 x 64 16-bit `MID16` source at `rel` under `in/textures`, planned under cs with `sets` and previewed by the
/// engine as the GUI's encode worker does: the result the Encoded pane draws.
fn previewed(rel: &str, sets: &[&str]) -> PreviewOut {
    previewed_from(
        rel,
        sets,
        image::ImageBuffer::from_pixel(64, 64, image::Rgb(MID16)),
    )
}

/// `previewed` of the 16-bit source `img`.
fn previewed_from(
    rel: &str,
    sets: &[&str],
    img: image::ImageBuffer<image::Rgb<u16>, Vec<u16>>,
) -> PreviewOut {
    use engine::api::{BatchRequest, CancelToken};
    use engine::events::{NullSink, Reporter};
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in/textures").join(rel);
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    img.save(&src).unwrap();
    let mut req = BatchRequest::new(
        vec![d.path().join("in")],
        d.path().join("out"),
        engine::config::Target::Cs,
    );
    req.recursive = true;
    req.accept = engine::policy::AcceptSuggestions::High;
    req.overrides = sets
        .iter()
        .map(|s| engine::overrides::parse_set(s).unwrap())
        .collect();
    let s = support::session();
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "t");
    let plan = s.plan(req, &rep, &CancelToken::default()).unwrap();
    let job = plan.jobs.into_iter().next().expect("one job");
    assert_eq!(
        job.status,
        engine::policy::JobStatus::Ready,
        "{sets:?}: {:?}",
        job.warnings
    );
    let r = s.preview(&job, 64, &CancelToken::default()).unwrap();
    PreviewOut {
        note: None,
        subtype: Some(job.profile.subtype),
        decoded: sdc_gui::model::preview::Decoded::of(&r),
        result: r,
    }
    .decode_if_cpu_path()
}

/// The Encoded pane's centre pixel of `out` with the sRGB view and with the UNORM view, drawn with the params the pane
/// builds from the result's own display mode.
fn encoded_views(rs: &RenderState, r: &mut PreviewRenderer, out: &PreviewOut) -> [[u8; 4]; 2] {
    let path = r.set_encoded(rs, out);
    assert!(!matches!(path, UploadPath::Skipped(_)), "{path:?}");
    [false, true].map(|view_linear| {
        let p = params().with_display(out.result.display, view_linear);
        draw(rs, r, Slot::Encoded, p)[MIDDLE]
    })
}

/// `bc6h` within 2 display levels (hand value) of `bc7` in R, G and B, in each view.
fn same_pixels(what: &str, bc7: [[u8; 4]; 2], bc6h: [[u8; 4]; 2]) {
    for (view, (a, b)) in ["sRGB", "UNORM"].iter().zip(bc7.iter().zip(&bc6h)) {
        for c in 0..3 {
            assert!(
                (a[c] as i32 - b[c] as i32).abs() <= 2,
                "{what}, {view} view: BC7 {a:?}, BC6H {b:?}"
            );
        }
    }
}

/// Note NC6: a diffuse in BC6H (sRGB-encoded halves) previews as its BC7 UNORM form in both view positions. A stored
/// 0.5 shows near 128 in the sRGB view and 188 in the UNORM view; the old tone map showed it near 156 in both.
#[test]
fn render_preview_bc6h_diffuse_matches_bc7() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let bc7 = previewed(
        "a/wall.png",
        &["subtype=diffuse", "format=bc7", "color.tag=unorm"],
    );
    let bc6h = previewed(
        "a/wall.png",
        &["subtype=diffuse", "format=bc6h_uf16", "color.tag=n/a"],
    );
    let want = encoded_views(rs, &mut r, &bc7);
    // Premise, the mid-tone references: red is a stored 0.5.
    assert!((want[0][0] as i32 - 128).abs() <= 2, "{want:?}");
    assert!((want[1][0] as i32 - 188).abs() <= 2, "{want:?}");
    same_pixels("diffuse", want, encoded_views(rs, &mut r, &bc6h));
}

/// Note NC6: a PBR albedo in BC6H (linear halves) previews as its BC7 `_SRGB` form in both view positions: the stored
/// 0.214 shows near code 128 in the sRGB view, not 55.
#[test]
fn render_preview_bc6h_pbr_albedo_matches_bc7_srgb() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let bc7 = previewed(
        "pbr/wall.png",
        &["subtype=pbr_albedo", "format=bc7", "color.tag=srgb"],
    );
    let bc6h = previewed(
        "pbr/wall.png",
        &["subtype=pbr_albedo", "format=bc6h_uf16", "color.tag=n/a"],
    );
    let want = encoded_views(rs, &mut r, &bc7);
    assert!((want[0][0] as i32 - 128).abs() <= 2, "{want:?}");
    same_pixels("pbr_albedo", want, encoded_views(rs, &mut r, &bc6h));
}

/// Note NC6 fix round 1: shrunk, linear PBR halves blend as the codes their BC7 `_SRGB` form holds. Columns alternate
/// linear 0 and 1 across 64 texels drawn into 8 px, so the linear sampler takes half of each at every pixel: codes 0
/// and 255 blend to 128 in the sRGB view (188 in the UNORM view). Blending the linear values first gives 188 (and 222),
/// on the Source pane and on the Encoded pane alike.
#[test]
fn render_preview_srgb_codes_blend_as_codes_when_shrunk() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let (w, h) = (64u32, 4u32);
    let stripes: Vec<[f32; 4]> = (0..w * h)
        .map(|i| {
            let v = (i % w % 2) as f32;
            [v, v, v, 1.0]
        })
        .collect();
    let display = Some(HdrDisplay::AsSrgbCodes);
    let src = SourcePreview {
        first_level: 0,
        dims: vec![(w, h)],
        levels: vec![Rgba32F {
            width: w,
            height: h,
            px: stripes.clone(),
        }],
        display,
    };
    assert!(r.set_source(rs, &SourceOut::new(src)));
    let mut out = encoded(Format::Rgba16f, w, h, &[0; 8], [0.0; 4]);
    out.decoded = vec![stripes].into();
    out.result.display = display;
    // As the worker hands it over.
    let out = out.decode_if_cpu_path();
    r.set_encoded(rs, &out);
    for (view_linear, want) in [(false, 128), (true, 188)] {
        let p = params().with_display(display, view_linear);
        for slot in [Slot::Source, Slot::Encoded] {
            let px = draw(rs, &r, slot, p)[MIDDLE];
            assert!(
                (px[0] as i32 - want).abs() <= 3,
                "{slot:?}, view_linear {view_linear}: {px:?}, want {want}"
            );
        }
    }
}

/// Note NC6 fix round 1: the same for a real BC6H albedo, the result a BC-capable device could upload as BC6H and
/// sample as linear halves. Stored columns alternate 0 and 1 (codes 0 and 255), so shrunk to 8 px the sRGB view shows
/// near 128, as the BC7 `_SRGB` form's blend does, not the 188 of blended linear values.
#[test]
fn render_preview_bc6h_albedo_blends_as_codes_when_shrunk() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let stripes =
        image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgb([(x % 2) as u16 * 65535; 3]));
    let bc6h = previewed_from(
        "pbr/wall.png",
        &["subtype=pbr_albedo", "format=bc6h_uf16", "color.tag=n/a"],
        stripes,
    );
    assert_eq!(bc6h.result.display, Some(HdrDisplay::AsSrgbCodes));
    let [srgb, unorm] = encoded_views(rs, &mut r, &bc6h);
    assert!(
        (srgb[0] as i32 - 128).abs() <= 3,
        "sRGB view: {srgb:?}, want 128"
    );
    assert!(
        (unorm[0] as i32 - 188).abs() <= 3,
        "UNORM view: {unorm:?}, want 188"
    );
}

/// Note NC6 fix round 2: the UI thread uploads the codes the worker made and converts nothing. A source whose
/// prepared codes say 0.25 shows 0.25 (64), not the code of its stored 0.214 (128); a response handed over without
/// its codes does not go up at all, where converting it here would stall the frame.
#[test]
fn render_preview_uploads_the_codes_it_is_handed() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    let display = Some(HdrDisplay::AsSrgbCodes);
    let stored = [0.214, 0.214, 0.214, 1.0];
    let preview = || SourcePreview {
        first_level: 0,
        dims: vec![(4, 4)],
        levels: vec![Rgba32F {
            width: 4,
            height: 4,
            px: vec![stored; 16],
        }],
        display,
    };
    let src = SourceOut {
        preview: preview(),
        codes: vec![to_rgba16f(&[[0.25, 0.25, 0.25, 1.0]; 16])],
    };
    assert!(r.set_source(rs, &src));
    let p = params().with_display(display, false);
    near(draw(rs, &r, Slot::Source, p)[MIDDLE], [64, 64, 64, 255]);
    let bare = SourceOut {
        preview: preview(),
        codes: vec![],
    };
    assert!(!r.set_source(rs, &bare), "a source without its codes");

    let mut out = encoded(Format::Rgba16f, 4, 4, &[0; 8], stored);
    out.result.display = display;
    assert!(
        matches!(r.set_encoded(rs, &out), UploadPath::Skipped(_)),
        "an encode without its codes"
    );
    let out = out.decode_if_cpu_path();
    assert!(matches!(r.set_encoded(rs, &out), UploadPath::CpuDecoded(_)));
    near(draw(rs, &r, Slot::Encoded, p)[MIDDLE], [128, 128, 128, 255]);
}

/// Item 1: the lens draws only the circle inscribed in its rect.
#[test]
fn the_lens_is_a_circle() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    assert!(r.set_heatmap(rs, 1, 1, &[255, 0, 0, 255]));
    let lens = Params {
        lens: 1,
        ..params()
    };
    let px = draw(rs, &r, Slot::Heatmap, lens);
    near(px[MIDDLE], [255, 0, 0, 255]);
    near(px[0], [0, 0, 0, 0]);
}

/// A lens that hangs over the window's edge is drawn as the part inside the window: still a circle about the cursor, with
/// its texels as large as in a whole one.
#[test]
fn a_lens_over_the_edge_keeps_its_centre() {
    use eframe::egui::{pos2, vec2, Rect};
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    // Red on the left of the middle, green on the right.
    let half = |x: usize| {
        if x < 4 {
            [255, 0, 0, 255]
        } else {
            [0, 255, 0, 255]
        }
    };
    let rgba: Vec<u8> = (0..64).flat_map(|i| half(i % 8)).collect();
    assert!(r.set_heatmap(rs, 8, 8, &rgba));
    let lens = Params {
        lens: 1,
        ..params()
    };
    // The window is the 8x8 target. The lens, 8 wide, hangs 2 over the right edge, then 3 over the bottom.
    let window = Rect::from_min_size(pos2(0.0, 0.0), vec2(8.0, 8.0));
    let (cut, p) = lens
        .cut_to(Rect::from_min_size(pos2(2.0, 0.0), vec2(8.0, 8.0)), window)
        .unwrap();
    assert_eq!(cut, Rect::from_min_max(pos2(2.0, 0.0), pos2(8.0, 8.0)));
    let px = draw_in(rs, &r, Slot::Heatmap, p, cut);
    let at = |px: &[[u8; 4]], x: usize, y: usize| px[y * SIDE as usize + x];
    // The colours meet at the cursor (x 6), and the corner is outside the circle.
    near(at(&px, 5, 4), [255, 0, 0, 255]);
    near(at(&px, 6, 4), [0, 255, 0, 255]);
    near(at(&px, 2, 0), [0, 0, 0, 0]);
    near(at(&px, 6, 0), [0, 255, 0, 255]);
    let (cut, p) = lens
        .cut_to(Rect::from_min_size(pos2(0.0, 3.0), vec2(8.0, 8.0)), window)
        .unwrap();
    let px = draw_in(rs, &r, Slot::Heatmap, p, cut);
    near(at(&px, 3, 7), [255, 0, 0, 255]);
    near(at(&px, 4, 7), [0, 255, 0, 255]);
    near(at(&px, 0, 3), [0, 0, 0, 0]);
    near(at(&px, 0, 7), [255, 0, 0, 255]);
    // 2 over the left edge: the cut starts inside the rect.
    let (cut, p) = lens
        .cut_to(Rect::from_min_size(pos2(-2.0, 0.0), vec2(8.0, 8.0)), window)
        .unwrap();
    let px = draw_in(rs, &r, Slot::Heatmap, p, cut);
    near(at(&px, 1, 4), [255, 0, 0, 255]);
    near(at(&px, 2, 4), [0, 255, 0, 255]);
    near(at(&px, 0, 0), [255, 0, 0, 255]);
    near(at(&px, 5, 0), [0, 0, 0, 0]);
    // 3 over the top, with the colours one above the other.
    let rgba: Vec<u8> = (0..64).flat_map(|i| half(i / 8)).collect();
    assert!(r.set_heatmap(rs, 8, 8, &rgba));
    let (cut, p) = lens
        .cut_to(Rect::from_min_size(pos2(0.0, -3.0), vec2(8.0, 8.0)), window)
        .unwrap();
    let px = draw_in(rs, &r, Slot::Heatmap, p, cut);
    near(at(&px, 4, 0), [255, 0, 0, 255]);
    near(at(&px, 4, 1), [0, 255, 0, 255]);
    near(at(&px, 0, 0), [255, 0, 0, 255]);
    near(at(&px, 0, 4), [0, 0, 0, 0]);
    // Off the window there is nothing to draw.
    assert!(lens
        .cut_to(window.translate(vec2(9.0, 0.0)), window)
        .is_none());
}

/// 1:1 draws each texel on one pixel, also where the pixel centres lie on the texels' edges: a mip of one texel in the middle
/// of an even pane, and an even picture in an odd one.
#[test]
fn one_to_one_draws_a_texel_once() {
    use eframe::egui::{pos2, vec2, Rect};
    let Some(rs) = render_state() else { return };
    let mut v = sdc_gui::model::view::ViewState::default();
    v.one_to_one(1.0);
    for (pane, n) in [(8, 1u32), (6, 1), (7, 1), (7, 2), (7, 4), (5, 4), (8, 4)] {
        let mut r = PreviewRenderer::new(rs);
        let rgba: Vec<u8> = (0..n * n)
            .flat_map(|i| [60 * (i % n) as u8 + 60, 60 * (i / n) as u8 + 60, 0, 255])
            .collect();
        assert!(r.set_heatmap(rs, n, n, &rgba));
        let (uv_offset, uv_scale) = v.uv_rect([pane as f32; 2], (n, n));
        let p = Params {
            uv_offset,
            uv_scale,
            ..params()
        };
        let at = Rect::from_min_size(pos2(0.0, 0.0), vec2(pane as f32, pane as f32));
        let mut drawn: Vec<_> = draw_in(rs, &r, Slot::Heatmap, p, at)
            .into_iter()
            .filter(|p| p[3] != 0)
            .collect();
        drawn.sort();
        let mut want: Vec<[u8; 4]> = rgba.chunks(4).map(|c| c.try_into().unwrap()).collect();
        want.sort();
        assert_eq!(drawn, want, "{n} texels in {pane} pixels");
    }
}

/// Item 15: tiling repeats the picture over uv −1..2.
#[test]
fn tiling_draws_the_neighbouring_copies() {
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    assert!(r.set_heatmap(rs, 1, 1, &[0, 255, 0, 255]));
    // The rect shows uv −1..2: the corner pixel is in the top left copy.
    let wide = Params {
        uv_offset: [-1.0, -1.0],
        uv_scale: [3.0, 3.0],
        ..params()
    };
    near(draw(rs, &r, Slot::Heatmap, wide)[0], [0, 0, 0, 0]);
    let tiled = Params { tile: 1, ..wide };
    let px = draw(rs, &r, Slot::Heatmap, tiled);
    near(px[0], [0, 255, 0, 255]);
    near(px[MIDDLE], [0, 255, 0, 255]);
}

/// DECISIONS Note AQ: an sRGB colour map's source pane and its encoded pane show the same stored values. Rock01 is a
/// PBR albedo (sRGB colour, filtered in linear light) encoded to lossless RGBA8, so the two sides differ only by
/// rounding.
#[test]
fn an_srgb_colour_source_shows_like_its_lossless_encode() {
    use sdc_gui::model::preview::{EncodedState, SourceState};
    use std::time::Duration;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    const ROCK: &str = "landscape/rock01.png";
    m.set_field(ROCK, "format", serde_json::json!("rgba8"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.expand(ROCK);
    m.encode_now();
    assert!(m.wait_idle(Duration::from_secs(120)));
    let SourceState::Ready(src) = &m.preview.source else {
        panic!("no source")
    };
    let EncodedState::Done(out) = &m.preview.encoded else {
        panic!("not encoded")
    };
    assert_eq!(out.result.format, Format::Rgba8);
    // The images the readout, the heatmap and the lens compare.
    let worst = |a: &[[f32; 4]], b: &[[f32; 4]]| {
        a.iter()
            .zip(b)
            .flat_map(|(s, e)| (0..3).map(move |c| (s[c] - e[c]).abs()))
            .fold(0f32, f32::max)
    };
    assert_eq!(out.result.source.first_level, 0);
    let left = &out.result.source.levels[0].px;
    let right = out.decoded_mip(0).unwrap();
    assert!(
        worst(left, right) <= 1.0 / 255.0,
        "{}",
        worst(left, right) * 255.0
    );
    assert!(worst(&src.levels[0].px, out.decoded_mip(0).unwrap()) <= 1.0 / 255.0);
    let Some(rs) = render_state() else { return };
    let mut r = PreviewRenderer::new(rs);
    assert!(r.set_source(rs, src));
    r.set_encoded(rs, out);
    for view_linear in [0, 1] {
        let p = Params {
            view_linear,
            ..params()
        };
        let (s, e) = (
            draw(rs, &r, Slot::Source, p),
            draw(rs, &r, Slot::Encoded, p),
        );
        for (s, e) in s.iter().zip(&e) {
            for c in 0..3 {
                assert!(
                    (s[c] as i32 - e[c] as i32).abs() <= 2,
                    "view_linear {view_linear}: source {s:?}, encoded {e:?}"
                );
            }
        }
    }
}

/// Note AQ: a normal map's source side is stored values too (0..1, not the working −1..1 vectors), so it matches
/// the decoded encode of the flat (128, 128, 255) normal.
#[test]
fn a_normal_source_is_in_stored_values() {
    use sdc_gui::model::preview::EncodedState;
    use std::time::Duration;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    m.expand("landscape/rock01_normal.png");
    m.encode_now();
    assert!(m.wait_idle(Duration::from_secs(120)));
    let EncodedState::Done(out) = &m.preview.encoded else {
        panic!("not encoded")
    };
    assert_eq!(out.result.source.first_level, 0);
    let source = &out.result.source.levels[0].px;
    for (s, e) in source.iter().zip(out.decoded_mip(0).unwrap()) {
        for c in 0..2 {
            assert!(
                (s[c] - e[c]).abs() <= 2.0 / 255.0,
                "source {s:?}, encoded {e:?}"
            );
        }
    }
}

#[test]
fn vector_views_read_the_selected_pair_and_ignore_coverage() {
    use sdc_gui::model::view::Channel;
    let Some(rs) = render_state() else { return };
    let mut renderer = PreviewRenderer::new(rs);
    let src = SourcePreview {
        first_level: 0,
        dims: vec![(1, 1)],
        levels: vec![Rgba32F {
            width: 1,
            height: 1,
            px: vec![[0.8, 0.5, 0.9, 0.0]],
        }],
        display: None,
    };
    assert!(renderer.set_source(rs, &SourceOut::new(src)));
    for (channel, want) in [
        (Channel::NormalRgb, [204, 128, 230, 255]),
        (Channel::NormalRg, [204, 128, 230, 255]),
        (Channel::NormalAg, [0, 128, 128, 255]),
        (Channel::NormalBa, [207, 28, 128, 255]),
        (Channel::Rgba, [204, 128, 230, 255]),
        (Channel::A, [0, 0, 0, 255]),
    ] {
        near(
            draw(
                rs,
                &renderer,
                Slot::Source,
                Params {
                    channel: channel.shader_id(),
                    ..params()
                },
            )[MIDDLE],
            want,
        );
    }
}
