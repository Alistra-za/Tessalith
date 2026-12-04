//! Generated streams and explicit inputs for the core. The prototype's mip driver is test-only here.

use crate::core::{run_unit, Stats, Unit};
use crate::{decode, Cancelled, Format, Spec};

#[path = "smooth.rs"]
mod smooth;

pub(crate) const SEED: u64 = 20261129;
const GRID: usize = 65_536;

pub struct Lcg(pub u64);
impl Lcg {
    pub fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }
}

/// (blocks, lambda, offset, independent, cut, exact mask); blocks are a multiple of 64.
const SHAPES: [(usize, f32, usize, bool, u8, u8); 3] = [
    (4224, 0.25, 148, true, 0, 0),
    (1024, 2.0, 128, false, 128, 0b0010),
    (2048, 0.05, 60_000, true, 0, 0),
];

fn gen_block(r: &mut Lcg, bb: usize, bc7: bool) -> [u8; 16] {
    let mut b = [0u8; 16];
    for x in b.iter_mut().take(bb) {
        *x = r.next() as u8;
    }
    if bc7 {
        b[0] |= 1;
    }
    b
}

pub(crate) fn decode_px(fmt: Format, b: &[u8]) -> [[u8; 4]; 16] {
    let mut out = [[0u8, 0, 0, 255]; 16];
    let colour = |b: &[u8], out: &mut [[u8; 4]; 16]| {
        let (pal, _) = decode::bc1_palettes(b);
        for (t, o) in out.iter_mut().enumerate() {
            let s = decode::bc1_sel(b, t);
            for c in 0..3 {
                o[c] = pal[0][s][c] as u8;
            }
        }
    };
    match fmt {
        Format::Bc7 => {
            let mut d = [[0u8; 4]; 16];
            decode::bc7(b, &mut d);
            out = d;
        }
        Format::Bc1 => colour(b, &mut out),
        Format::Bc3 => {
            colour(&b[8..], &mut out);
            let pal = decode::bc3_alpha_palette(b[0], b[1]);
            for (t, o) in out.iter_mut().enumerate() {
                o[3] = pal[decode::bc4_sel(b, t)];
            }
        }
    }
    out
}

pub(crate) struct Stream {
    pub(crate) data: Vec<u8>,
    pub(crate) px: Vec<[[u8; 4]; 16]>,
    pub(crate) scale: Vec<[f32; 2]>,
    pub(crate) opaque: Vec<bool>,
    pub(crate) cut_base: Vec<u8>,
    pub(crate) chan_base: Vec<[u16; 4]>,
    pub(crate) spec: Spec,
    pub(crate) row_blocks: usize,
    pub(crate) offset: usize,
    pub(crate) independent: bool,
}

impl Stream {
    /// Port of the prototype's `level::units`: each encoded block belongs to the grid cell holding its first byte.
    pub(crate) fn units(&self) -> Vec<std::ops::Range<usize>> {
        let n = self.px.len();
        if !self.independent {
            return std::iter::once(0..n).collect();
        }
        let bb = self.spec.format.block_bytes();
        let mut out = Vec::new();
        let mut start = 0;
        for b in 1..n {
            if (self.offset + b * bb) / GRID != (self.offset + start * bb) / GRID {
                out.push(start..b);
                start = b;
            }
        }
        out.push(start..n);
        out
    }

    pub(crate) fn unit<'a>(&'a self, data: &'a mut [u8], r: std::ops::Range<usize>) -> Unit<'a> {
        Unit {
            blocks: data,
            px: &self.px[r.clone()],
            scale: &self.scale[r.clone()],
            opaque: &self.opaque[r.clone()],
            cut_base: &self.cut_base[r.clone()],
            chan_base: &self.chan_base[r],
            row_blocks: self.row_blocks,
        }
    }

    pub(crate) fn run(
        &self,
        data: &mut [u8],
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<u64, Cancelled> {
        let bb = self.spec.format.block_bytes();
        let mut modified = 0;
        for r in self.units() {
            let bytes = &mut data[r.start * bb..r.end * bb];
            let Stats {
                modified: count, ..
            } = run_unit(&mut self.unit(bytes, r), &self.spec, cancelled)?;
            modified += count;
        }
        Ok(modified)
    }

    /// Input bytes in the prototype's `cv::write` RDOCV2 layout, excluding the output digest.
    pub(crate) fn vector_input(&self) -> Vec<u8> {
        let (code, source_bytes, far_bytes) = match self.spec.format {
            Format::Bc1 => (1, 2048u32, 16384u32),
            Format::Bc3 => (3, 2048, 16384),
            Format::Bc7 => (7, 8192, 0),
        };
        let mut out = vec![
            code,
            self.spec.opaque_alpha_min.unwrap_or(0),
            self.spec.cut.unwrap_or(0),
            self.spec.exact_mask,
        ];
        out.extend(self.spec.lambda.to_bits().to_le_bytes());
        out.extend((self.px.len() as u32).to_le_bytes());
        out.extend((self.spec.format.block_bytes() as u32).to_le_bytes());
        out.extend((self.offset as u64).to_le_bytes());
        out.extend([
            self.independent as u8,
            32,
            (self.spec.format == Format::Bc7) as u8,
            0,
        ]);
        out.extend(source_bytes.to_le_bytes());
        out.extend(far_bytes.to_le_bytes());
        out.extend([0; 4]); // spatial2 off, followed by three padding bytes.
        out.extend((self.row_blocks as u32).to_le_bytes());
        let units = self.units();
        out.extend((units.len() as u32).to_le_bytes());
        for r in units {
            out.extend((r.start as u32).to_le_bytes());
            out.extend((r.end as u32).to_le_bytes());
        }
        out.extend_from_slice(&self.data);
        out.extend(self.px.iter().flatten().flatten());
        for scales in &self.scale {
            for scale in scales {
                out.extend(scale.to_le_bytes());
            }
        }
        out.extend(self.opaque.iter().map(|&v| v as u8));
        out.extend_from_slice(&self.cut_base);
        for mask in self.chan_base.iter().flatten() {
            out.extend(mask.to_le_bytes());
        }
        out
    }
}

/// Port of the input preparation in the prototype's `level::inputs_from`, using already gathered pixels.
pub(crate) fn prepare(
    spec: Spec,
    row_blocks: usize,
    offset: usize,
    independent: bool,
    data: Vec<u8>,
    px: Vec<[[u8; 4]; 16]>,
) -> Stream {
    let n = px.len();
    let bb = spec.format.block_bytes();
    let pw = row_blocks * 4;
    let ph = (n / row_blocks) * 4;
    let mut img = vec![[0; 4]; pw * ph];
    for (i, p) in px.iter().enumerate() {
        let (x0, y0) = ((i % row_blocks) * 4, (i / row_blocks) * 4);
        for (t, &v) in p.iter().enumerate() {
            img[(y0 + t / 4) * pw + x0 + t % 4] = v;
        }
    }
    let us = smooth::ultrasmooth_map(&img, pw, ph);
    let lam = spec.lambda;
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let colour_limit = lerp(
        15.0,
        50.0,
        (lam / if spec.format == Format::Bc7 { 4.0 } else { 8.0 }).min(1.0),
    );
    let alpha_limit = lerp(10.0, 30.0, (lam / 4.0).min(1.0));
    let scale = px
        .iter()
        .zip(&us)
        .map(|(p, &u)| {
            let u = if u > 0.0 {
                colour_limit.max(u * lam.min(3.0))
            } else {
                -1.0
            };
            let channels = if spec.format == Format::Bc7 { 4 } else { 3 };
            let color =
                smooth::block_scale(smooth::block_max_std_dev(p, channels), colour_limit, u);
            if spec.format == Format::Bc3 {
                let alpha = smooth::block_scale(
                    smooth::std_dev(p.iter().map(|p| p[3] as u32)),
                    alpha_limit,
                    -1.0,
                );
                [alpha, color]
            } else {
                [color, 0.0]
            }
        })
        .collect();
    let opaque = px.iter().map(|p| p.iter().all(|t| t[3] == 255)).collect();
    let mut cut_base = vec![0; n];
    let mut chan_base = vec![[0; 4]; n];
    if spec.cut.is_some() || spec.exact_mask != 0 {
        for (b, blk) in data.chunks_exact(bb).enumerate() {
            let decoded = decode_px(spec.format, blk);
            if let Some(cut) = spec.cut {
                cut_base[b] = decoded
                    .iter()
                    .zip(&px[b])
                    .filter(|(d, p)| (d[3] >= cut) != (p[3] >= cut))
                    .count() as u8;
            }
            if spec.format == Format::Bc7 && blk[0] != 0 {
                for c in 0..4 {
                    if spec.exact_mask & (1 << c) == 0 {
                        continue;
                    }
                    for (t, (d, p)) in decoded.iter().zip(&px[b]).enumerate() {
                        if matches!(p[c], 0 | 255) && d[c] == p[c] {
                            chan_base[b][c] |= 1 << t;
                        }
                    }
                }
            }
        }
    }
    Stream {
        data,
        px,
        scale,
        opaque,
        cut_base,
        chan_base,
        spec,
        row_blocks,
        offset,
        independent,
    }
}

fn next_block(r: &mut Lcg, pool: &[[u8; 16]; 24], bb: usize, bc7: bool) -> [u8; 16] {
    if r.next() % 10 >= 7 {
        return gen_block(r, bb, bc7);
    }
    let mut b = pool[(r.next() % 24) as usize];
    let k = r.next() % 3;
    for _ in 0..k {
        let at = (r.next() as usize) % bb;
        b[at] = r.next() as u8;
    }
    if bc7 {
        b[0] |= 1;
    }
    b
}

/// Port of the prototype's `cv::write`. The removed BC5 rows consume their LCG draws so BC7 keeps its recorded seed state.
pub(crate) fn prototype_vectors() -> Vec<Stream> {
    let mut r = Lcg(SEED);
    let mut out = Vec::new();
    for format in [
        Some(Format::Bc1),
        Some(Format::Bc3),
        None,
        Some(Format::Bc7),
    ] {
        let bc7 = format == Some(Format::Bc7);
        let bb = format.map_or(16, Format::block_bytes);
        for (shape, (n, lambda, offset, independent, cut, mask)) in SHAPES.into_iter().enumerate() {
            let pool = std::array::from_fn(|_| gen_block(&mut r, bb, bc7));
            let Some(format) = format else {
                for _ in 0..n {
                    next_block(&mut r, &pool, bb, false);
                    for _ in 0..64 {
                        r.next();
                    }
                }
                continue;
            };
            let mut data = Vec::with_capacity(n * bb);
            let mut px = Vec::with_capacity(n);
            for _ in 0..n {
                let b = next_block(&mut r, &pool, bb, bc7);
                data.extend(&b[..bb]);
                let mut p = decode_px(format, &b[..bb]);
                for t in &mut p {
                    for v in &mut *t {
                        *v = (*v as i32 + (r.next() % 7) as i32 - 3).clamp(0, 255) as u8;
                    }
                    if format == Format::Bc1 || (bc7 && shape == 0) {
                        t[3] = 255;
                    }
                }
                px.push(p);
            }
            let spec = Spec {
                format,
                lambda,
                opaque_alpha_min: Some(254),
                cut: (format != Format::Bc1 && cut != 0).then_some(cut),
                exact_mask: if bc7 { mask } else { 0 },
                exact_alpha: false,
            };
            out.push(prepare(spec, 64, offset, independent, data, px));
        }
    }
    out
}

pub(crate) fn mode6(
    r: [u8; 2],
    g: [u8; 2],
    b: [u8; 2],
    a: [u8; 2],
    p: [u8; 2],
    idx: u64,
) -> [u8; 16] {
    let mut v: u128 = 1 << 6;
    let mut at = 7;
    for c in [r, g, b, a] {
        for e in c {
            v |= ((e & 0x7f) as u128) << at;
            at += 7;
        }
    }
    v |= ((p[0] & 1) as u128) << 63;
    v |= ((p[1] & 1) as u128) << 64;
    v |= ((idx & ((1u64 << 63) - 1)) as u128) << 65;
    v.to_le_bytes()
}

pub(crate) fn alpha_fixture(format: Format) -> Stream {
    let blocks = match format {
        Format::Bc7 => bc7_fixture(),
        Format::Bc3 => bc3_fixture(),
        Format::Bc1 => unreachable!("BC1 has no data alpha"),
    };
    let mut r = Lcg(0xa1);
    let px = blocks
        .as_chunks::<16>()
        .0
        .iter()
        .map(|b| {
            let mut p = decode_px(format, b);
            for t in &mut p {
                assert!((1..255).contains(&t[3]));
                t[3] = (t[3] as i32 + (r.next() % 5) as i32 - 2).clamp(1, 254) as u8;
            }
            p
        })
        .collect();
    let spec = Spec {
        format,
        lambda: 8.0,
        opaque_alpha_min: Some(254),
        cut: None,
        exact_mask: 0,
        exact_alpha: false,
    };
    prepare(spec, BW, 0, false, blocks, px)
}

const BW: usize = 32;
const BH: usize = 32;

/// Encoder-produced BC1 and BC3 blocks and generated BC7 modes, with flat tiles, repeats and near-repeats.
pub(crate) fn invariant_vectors() -> impl Iterator<Item = Stream> {
    [Format::Bc1, Format::Bc3, Format::Bc7]
        .into_iter()
        .map(|format| {
            let bb = format.block_bytes();
            let mut r = Lcg(173);
            let pool: [[u8; 16]; 8] = std::array::from_fn(|tile| {
                let mut block = [0; 16];
                if format == Format::Bc7 {
                    for v in &mut block {
                        *v = r.next() as u8;
                    }
                    let mask = (2u16 << tile) - 1;
                    block[0] = (u16::from(block[0]) & !mask | (1 << tile)) as u8;
                } else {
                    let p = std::array::from_fn(|t| {
                        let i = if tile % 3 == 0 { 0 } else { t as u8 };
                        [37 + 5 * i, 101 + 3 * i, 172 - 4 * i, 46 + 10 * i]
                    });
                    let colour = bcenc::bc1_encode_block(&p, false, false);
                    if format == Format::Bc3 {
                        block[..8].copy_from_slice(&bcenc::bc4_encode_alpha(
                            &p.map(|t| t[3]),
                            2,
                            128,
                        ));
                        block[8..].copy_from_slice(&colour);
                    } else {
                        block[..8].copy_from_slice(&colour);
                    }
                }
                block
            });
            let mut px = Vec::new();
            let mut data = Vec::new();
            for i in 0..512 {
                let mut b = pool[(r.next() % 8) as usize];
                if i % 3 == 2 {
                    b[bb - 1] ^= 1 << (r.next() % 8);
                }
                let mut p = decode_px(format, &b[..bb]);
                for t in &mut p {
                    t[0] = t[0].saturating_add((r.next() % 3) as u8);
                }
                data.extend(&b[..bb]);
                px.push(p);
            }
            let spec = Spec {
                format,
                lambda: 16.0,
                opaque_alpha_min: Some(254),
                cut: (format != Format::Bc1).then_some(128),
                exact_mask: 0,
                exact_alpha: false,
            };
            prepare(spec, 16, 65_491, true, data, px)
        })
}

/// BC7 fixture: blocks drawn from 8 mode 6 bases with one to three index nibbles changed. Bases 0-3 have one constant
/// mid alpha (equal alpha endpoints and p-bits), so their index spans trade colour only; bases 4-7 have mid alpha
/// gradients of different ranges.
fn bc7_fixture() -> Vec<u8> {
    let mut r = Lcg(0x1c);
    let bases: Vec<[u8; 16]> = (0..8)
        .map(|j| {
            let e = |r: &mut Lcg| [(r.next() % 128) as u8, (r.next() % 128) as u8];
            let (cr, cg, cb) = (e(&mut r), e(&mut r), e(&mut r));
            let idx = (r.next() as u64) << 32 | r.next() as u64;
            if j < 4 {
                mode6(cr, cg, cb, [0x40, 0x40], [0, 0], idx)
            } else {
                mode6(
                    cr,
                    cg,
                    cb,
                    [0x20 + 4 * j as u8, 0x58 - 2 * j as u8],
                    [(j & 1) as u8, 1],
                    idx,
                )
            }
        })
        .collect();
    let mut blocks = Vec::with_capacity(BW * BH * 16);
    for _ in 0..BW * BH {
        let mut v = u128::from_le_bytes(bases[(r.next() % 8) as usize]);
        for _ in 0..1 + r.next() % 3 {
            let t = 1 + (r.next() % 15); // texels 1..15: 4-bit indices at 65 + 3 + 4 (t - 1)
            let at = 68 + 4 * (t - 1);
            v ^= ((1 + r.next() % 15) as u128) << at;
        }
        blocks.extend_from_slice(&v.to_le_bytes());
    }
    blocks
}

/// BC3 fixture: alpha halves from 6 bases (mid endpoints, eight-value mode) and colour halves from 6 bases (four-colour
/// mode), each with one or two selector bytes changed.
fn bc3_fixture() -> Vec<u8> {
    let mut r = Lcg(0x3c);
    let abases: Vec<[u8; 8]> = (0..6)
        .map(|j| {
            let mut b = [0u8; 8];
            b[0] = 150 + 10 * j as u8;
            b[1] = 40 + 7 * j as u8;
            for x in &mut b[2..] {
                *x = r.next() as u8;
            }
            b
        })
        .collect();
    let cbases: Vec<[u8; 8]> = (0..6)
        .map(|_| {
            let (mut c0, mut c1) = (r.next() as u16, r.next() as u16);
            if c0 == c1 {
                c0 ^= 0x0841;
            }
            if c0 < c1 {
                std::mem::swap(&mut c0, &mut c1);
            }
            let mut b = [0u8; 8];
            b[..2].copy_from_slice(&c0.to_le_bytes());
            b[2..4].copy_from_slice(&c1.to_le_bytes());
            for x in &mut b[4..] {
                *x = r.next() as u8;
            }
            b
        })
        .collect();
    let mut blocks = Vec::with_capacity(BW * BH * 16);
    for _ in 0..BW * BH {
        let mut a = abases[(r.next() % 6) as usize];
        let mut c = cbases[(r.next() % 6) as usize];
        for _ in 0..1 + r.next() % 2 {
            a[2 + (r.next() % 6) as usize] ^= 1 + (r.next() % 255) as u8;
            c[4 + (r.next() % 4) as usize] ^= 1 + (r.next() % 255) as u8;
        }
        blocks.extend_from_slice(&a);
        blocks.extend_from_slice(&c);
    }
    blocks
}
