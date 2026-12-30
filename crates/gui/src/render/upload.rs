//! Texture formats, layouts and uploads for the preview renderer. The pure helpers are testable without a GPU.
use eframe::egui_wgpu::wgpu;
use engine::config::Format;

/// The block format a mip is uploaded as. Always UNORM: the shader decides how to show the bytes (spec §6.1).
pub fn wgpu_format(format: Format) -> Option<wgpu::TextureFormat> {
    Some(match format {
        Format::Bc1 => wgpu::TextureFormat::Bc1RgbaUnorm,
        Format::Bc3 => wgpu::TextureFormat::Bc3RgbaUnorm,
        Format::Bc4 => wgpu::TextureFormat::Bc4RUnorm,
        Format::Bc5 => wgpu::TextureFormat::Bc5RgUnorm,
        Format::Bc6hUf16 => wgpu::TextureFormat::Bc6hRgbUfloat,
        Format::Bc7 => wgpu::TextureFormat::Bc7RgbaUnorm,
        Format::Rgba8 | Format::Rgb8 | Format::R8 | Format::L16 | Format::Rg8 | Format::Rgba16f => {
            return None
        }
    })
}

/// Bytes per row of blocks and the number of block rows of a `w` x `h` mip.
pub fn block_layout(format: Format, w: u32, h: u32) -> (u32, u32) {
    (
        w.div_ceil(4) * format.block_bytes().unwrap_or(0) as u32,
        h.div_ceil(4),
    )
}

/// BC upload needs the device feature, a first mip whose sides are multiples of 4 (a smaller mip may be 2x2 or 1x1)
/// and sides within the device's texture limit.
pub fn can_upload_bc(supports_bc: bool, max_dim: u32, first: (u32, u32)) -> bool {
    supports_bc
        && first.0 > 0
        && first.1 > 0
        && first.0.is_multiple_of(4)
        && first.1.is_multiple_of(4)
        && first.0 <= max_dim
        && first.1 <= max_dim
}

const F16_MAX: f32 = 65504.0;

/// RGBA `f16`, little-endian, for an `Rgba16Float` texture. Values past the f16 range clamp to it (they would be inf).
/// Note NC15: converted in chunks of [`F16_CHUNK`] values through half's slice conversion (F16C when the CPU has it),
/// with the same clamp and rounding as one `f16::from_f32` per value.
pub fn to_rgba16f(px: &[[f32; 4]]) -> Vec<u8> {
    let src = px.as_flattened();
    let mut out = vec![0u8; src.len() * 2];
    f32_to_f16_le(src, &mut out);
    out
}

/// Values per conversion chunk: scratch is 16 KiB of `f32` plus 8 KiB of `f16`.
const F16_CHUNK: usize = 4096;

/// `src` as little-endian `f16` into `out` (`2 * src.len()` bytes), clamped to the f16 range.
fn f32_to_f16_le(src: &[f32], out: &mut [u8]) {
    use half::slice::HalfFloatSliceExt;
    let mut clamped = [0f32; F16_CHUNK];
    let mut halves = [half::f16::ZERO; F16_CHUNK];
    for (s, o) in src.chunks(F16_CHUNK).zip(out.chunks_mut(F16_CHUNK * 2)) {
        let c = &mut clamped[..s.len()];
        for (d, &v) in c.iter_mut().zip(s) {
            *d = v.clamp(-F16_MAX, F16_MAX);
        }
        let h = &mut halves[..s.len()];
        h.convert_from_f32_slice(c);
        for (b, x) in o.as_chunks_mut::<2>().0.iter_mut().zip(h.iter()) {
            b.copy_from_slice(&x.to_le_bytes());
        }
    }
}

fn push_f16(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&half::f16::from_f32(v.clamp(-F16_MAX, F16_MAX)).to_le_bytes());
}

/// Note NC6: `px` (linear) as the sRGB codes its BC7 `_SRGB` form holds, texel by texel with alpha kept, in
/// [`to_rgba16f`]'s layout: what an `AsSrgbCodes` texture holds, so its sampler blends codes as BC7's does. The
/// preview worker makes these, so the UI thread only copies them into the texture.
pub fn srgb_codes_rgba16f(px: &[[f32; 4]]) -> Vec<u8> {
    use engine::ops::linear_to_srgb;
    let mut out = Vec::with_capacity(px.len() * 8);
    for p in px {
        for &v in &p[..3] {
            push_f16(&mut out, linear_to_srgb(v));
        }
        push_f16(&mut out, p[3]);
    }
    out
}

/// Side lengths of mip `level` below a base of `base`.
fn mip_size(base: (u32, u32), level: u32) -> (u32, u32) {
    ((base.0 >> level).max(1), (base.1 >> level).max(1))
}

/// How many leading entries of `dims` form a standard mip chain below `dims[0]`. A texture's mips are fixed by its
/// base size, so a chain that departs from that is cut there rather than failing validation.
fn chain_len(dims: &[(u32, u32)]) -> u32 {
    let Some(&base) = dims.first() else { return 0 };
    let full = 32 - base.0.max(base.1).leading_zeros();
    dims.iter()
        .take(full as usize)
        .enumerate()
        .take_while(|(i, d)| **d == mip_size(base, *i as u32))
        .count() as u32
}

fn texture_desc(
    label: &'static str,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    mips: u32,
) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    }
}

/// One mip's bytes: `rows` rows of `bytes_per_row`, copied over `extent` texels.
struct MipWrite<'a> {
    level: u32,
    data: &'a [u8],
    bytes_per_row: u32,
    rows: u32,
    extent: (u32, u32),
}

fn write_mip(queue: &wgpu::Queue, texture: &wgpu::Texture, m: MipWrite) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: m.level,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        m.data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(m.bytes_per_row),
            rows_per_image: Some(m.rows),
        },
        wgpu::Extent3d {
            width: m.extent.0,
            height: m.extent.1,
            depth_or_array_layers: 1,
        },
    );
}

/// An `Rgba16Float` texture holding `levels` (each `(w, h, pixels)`), the chain starting at `levels[0]`. Returns
/// the texture and the number of mips uploaded, or `None` when there is nothing valid to upload.
pub(super) fn rgba16f_chain(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &'static str,
    levels: &[(u32, u32, &[[f32; 4]])],
) -> Option<(wgpu::Texture, u32)> {
    let dims: Vec<(u32, u32)> = levels
        .iter()
        .take_while(|(w, h, px)| px.len() == *w as usize * *h as usize)
        .map(|&(w, h, _)| (w, h))
        .collect();
    rgba16f_texture(device, queue, label, &dims, |i| {
        std::borrow::Cow::Owned(to_rgba16f(levels[i].2))
    })
}

/// [`rgba16f_chain`] of levels already in its texel layout (`w * h * 8` bytes each): copied, not converted.
pub(super) fn rgba16f_bytes_chain(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &'static str,
    levels: &[(u32, u32, &[u8])],
) -> Option<(wgpu::Texture, u32)> {
    let dims: Vec<(u32, u32)> = levels
        .iter()
        .take_while(|(w, h, b)| b.len() == *w as usize * *h as usize * 8)
        .map(|&(w, h, _)| (w, h))
        .collect();
    rgba16f_texture(device, queue, label, &dims, |i| {
        std::borrow::Cow::Borrowed(levels[i].2)
    })
}

/// An `Rgba16Float` texture of the standard chain in `dims`, mip `i`'s bytes from `bytes(i)`.
fn rgba16f_texture<'a>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &'static str,
    dims: &[(u32, u32)],
    bytes: impl Fn(usize) -> std::borrow::Cow<'a, [u8]>,
) -> Option<(wgpu::Texture, u32)> {
    let mips = chain_len(dims);
    if mips == 0 {
        return None;
    }
    let texture = device.create_texture(&texture_desc(
        label,
        wgpu::TextureFormat::Rgba16Float,
        dims[0],
        mips,
    ));
    for (i, &(w, h)) in dims.iter().take(mips as usize).enumerate() {
        let data = bytes(i);
        let m = MipWrite {
            level: i as u32,
            data: &data,
            bytes_per_row: w * 8,
            rows: h,
            extent: (w, h),
        };
        write_mip(queue, &texture, m);
    }
    Some((texture, mips))
}

/// A BC texture from the encoded mips (`levels[i]` is `dims[i]`). The base must satisfy [`can_upload_bc`]. A copy
/// into a block-compressed texture covers whole blocks, so a 2x2 or 1x1 mip is written as its 4x4 block.
pub(super) fn bc_chain(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: Format,
    dims: &[(u32, u32)],
    levels: &[Vec<u8>],
) -> Option<(wgpu::Texture, u32)> {
    let usable: Vec<(u32, u32)> = dims
        .iter()
        .zip(levels)
        .take_while(|(&(w, h), data)| {
            let (row, rows) = block_layout(format, w, h);
            data.len() >= row as usize * rows as usize
        })
        .map(|(&d, _)| d)
        .collect();
    let mips = chain_len(&usable);
    if mips == 0 {
        return None;
    }
    let texture = device.create_texture(&texture_desc(
        "preview encoded",
        wgpu_format(format)?,
        usable[0],
        mips,
    ));
    for (i, &(w, h)) in usable.iter().take(mips as usize).enumerate() {
        let (row, rows) = block_layout(format, w, h);
        let m = MipWrite {
            level: i as u32,
            data: &levels[i][..row as usize * rows as usize],
            bytes_per_row: row,
            rows,
            extent: (w.div_ceil(4) * 4, h.div_ceil(4) * 4),
        };
        write_mip(queue, &texture, m);
    }
    Some((texture, mips))
}

/// A single-mip `Rgba8Unorm` texture.
pub(super) fn rgba8(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &'static str,
    w: u32,
    h: u32,
    rgba: &[u8],
) -> Option<wgpu::Texture> {
    if w == 0 || h == 0 || rgba.len() != w as usize * h as usize * 4 {
        return None;
    }
    let texture = device.create_texture(&texture_desc(
        label,
        wgpu::TextureFormat::Rgba8Unorm,
        (w, h),
        1,
    ));
    let m = MipWrite {
        level: 0,
        data: rgba,
        bytes_per_row: w * 4,
        rows: h,
        extent: (w, h),
    };
    write_mip(queue, &texture, m);
    Some(texture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba16f_clamps_to_the_f16_range() {
        let b = to_rgba16f(&[[1.0e6, -1.0e6, f32::INFINITY, f32::NAN]]);
        let h = |i: usize| half::f16::from_le_bytes([b[i * 2], b[i * 2 + 1]]);
        assert_eq!(h(0).to_f32(), 65504.0);
        assert_eq!(h(1).to_f32(), -65504.0);
        assert_eq!(h(2).to_f32(), 65504.0);
        assert!(h(3).is_nan());
    }

    /// Today's per-value conversion, kept as the reference the fast path must match byte for byte.
    fn f16_scalar(v: f32) -> [u8; 2] {
        half::f16::from_f32(v.clamp(-F16_MAX, F16_MAX)).to_le_bytes()
    }

    /// `to_rgba16f` as base 61dd649f had it (`push_f16` is unchanged since), the "before" of the timing harness.
    fn to_rgba16f_base_61dd649f(px: &[[f32; 4]]) -> Vec<u8> {
        let mut out = Vec::with_capacity(px.len() * 8);
        for p in px {
            for &v in p {
                push_f16(&mut out, v);
            }
        }
        out
    }

    fn to_rgba16f_scalar(px: &[[f32; 4]]) -> Vec<u8> {
        px.iter().flatten().flat_map(|&v| f16_scalar(v)).collect()
    }

    fn srgb_codes_rgba16f_scalar(px: &[[f32; 4]]) -> Vec<u8> {
        use engine::ops::linear_to_srgb;
        let mut out = Vec::with_capacity(px.len() * 8);
        for p in px {
            for &v in &p[..3] {
                out.extend_from_slice(&f16_scalar(linear_to_srgb(v)));
            }
            out.extend_from_slice(&f16_scalar(p[3]));
        }
        out
    }

    /// xorshift64: seeded, so a failure reproduces.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        /// Uniform in `lo..hi`.
        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            lo + (self.next() >> 40) as f32 / (1u64 << 24) as f32 * (hi - lo)
        }
    }

    fn fixture() -> Vec<[f32; 4]> {
        let edge = [
            0.0,
            -0.0,
            5.96e-8,
            -5.96e-8,
            2.98e-8,
            3.0e-8,
            6.1e-5,
            -6.1e-5,
            6.0e-5,
            1.0,
            -1.0,
            65504.0,
            -65504.0,
            65519.0,
            65520.0,
            -65520.0,
            1.0e6,
            -1.0e6,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
            -f32::NAN,
            f32::MIN_POSITIVE,
            f32::MAX,
            f32::MIN,
        ];
        let mut vals = edge.to_vec();
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        vals.extend((0..10_000).map(|_| rng.range(-2.0, 70_000.0)));
        // Padding the last pixel keeps the count a multiple of 4 (10 028 values), as the public interface needs. That is
        // not a multiple of the 4096-value chunk, so the last chunk is partial (and ends in a four-value F16C tail).
        vals.chunks(4)
            .map(|c| std::array::from_fn(|i| c.get(i).copied().unwrap_or(0.5)))
            .collect()
    }

    /// Bytes equal, except a NaN only has to stay a NaN (its payload is the CPU's choice).
    fn assert_same_f16(fast: &[u8], scalar: &[u8], src: &[f32]) {
        assert_eq!(fast.len(), scalar.len(), "length");
        for (i, (a, b)) in fast.chunks(2).zip(scalar.chunks(2)).enumerate() {
            if src[i].is_nan() {
                assert!(
                    half::f16::from_le_bytes([a[0], a[1]]).is_nan(),
                    "value {i} is NaN"
                );
            } else {
                assert_eq!(a, b, "value {i} = {:e}", src[i]);
            }
        }
    }

    #[test]
    fn fast_conversion_matches_scalar() {
        let px = fixture();
        let flat: Vec<f32> = px.iter().flatten().copied().collect();
        assert_same_f16(&to_rgba16f(&px), &to_rgba16f_scalar(&px), &flat);
    }

    /// Release timing for Note NC15: `cargo test --release -p sdc-gui -p sdc --lib time_f16_conversion -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing harness: run in release on a quiet machine"]
    fn time_f16_conversion() {
        let mut rng = Rng(0x1234_5678_9ABC_DEF1);
        let mut levels = Vec::new();
        let mut side = 4096usize;
        loop {
            levels.push(
                (0..side * side)
                    .map(|_| std::array::from_fn(|_| rng.range(-2.0, 70_000.0)))
                    .collect::<Vec<[f32; 4]>>(),
            );
            if side == 1 {
                break;
            }
            side /= 2;
        }
        for (name, convert) in [
            (
                "base 61dd649f",
                to_rgba16f_base_61dd649f as fn(&[[f32; 4]]) -> Vec<u8>,
            ),
            ("to_rgba16f", to_rgba16f),
        ] {
            let mut ms = Vec::new();
            for _ in 0..5 {
                let t = std::time::Instant::now();
                for l in &levels {
                    // The buffer itself goes to black_box, so its writes cannot be dropped.
                    let out = convert(l);
                    std::hint::black_box(out.as_slice());
                }
                ms.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            ms.sort_by(f64::total_cmp);
            eprintln!("{name} 4096^2 chain: median {:.1} ms, runs {ms:.1?}", ms[2]);
        }
    }

    #[test]
    fn srgb_codes_match_scalar() {
        let px = fixture();
        let flat: Vec<f32> = px
            .iter()
            .flat_map(|p| {
                use engine::ops::linear_to_srgb;
                [
                    linear_to_srgb(p[0]),
                    linear_to_srgb(p[1]),
                    linear_to_srgb(p[2]),
                    p[3],
                ]
            })
            .collect();
        assert_same_f16(
            &srgb_codes_rgba16f(&px),
            &srgb_codes_rgba16f_scalar(&px),
            &flat,
        );
    }
}
