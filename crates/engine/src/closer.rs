//! Note XJ. Compare a fixed sample of the source before any export edits.
use crate::config::{ColorContent, Format, Profile, Subtype};
use crate::dds::DdsPixelFormat;
use crate::decode::{decode_level, Decoded};
use crate::encode::{encode_level, EncodeCtx};
use crate::image::{Rgba32F, SourceInfo};
use crate::ops::{encoded_colour, SourceTransfer};
use crate::quantize::{unorm8, EncoderInput};
use serde::{Deserialize, Serialize};
use texcore::transfer::{linear_to_srgb, srgb_to_linear};

const BLOCKS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Winner {
    Bc7,
    Bc6h,
    AboveOne,
}

impl Winner {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Bc7 => "BC7 matched or beat BC6H on the source sample",
            Self::Bc6h => "BC6H was closer on the source sample",
            Self::AboveOne => "BC7 would clip values above 1",
        }
    }
}

// The parent entry already keys the decoded image and read hints. A change to the
// sampling pattern, fixed encoder settings or scoring needs a new trial version.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Trial {
    version: u8,
    cpu: u32,
    target: u8,
    encoded: bool,
    linear_content: bool,
    linear_source: bool,
    straight: bool,
    pub winner: Winner,
}

impl Trial {
    pub fn applies(self, st: Subtype) -> bool {
        self.encoded == encoded_colour(st)
    }

    pub fn request(p: &Profile, info: &SourceInfo, unpremultiplied: bool) -> Self {
        #[cfg(target_arch = "x86_64")]
        let cpu = std::arch::x86_64::__cpuid(0).ebx;
        #[cfg(not(target_arch = "x86_64"))]
        let cpu = 0;
        Self {
            version: 1,
            cpu,
            target: encoders_sys::ispc_target() as u8,
            encoded: encoded_colour(p.subtype),
            straight: unpremultiplied && p.alpha.exr_straight,
            linear_content: p.color.content == ColorContent::Linear,
            linear_source: p.color.content == ColorContent::Linear
                || SourceTransfer::for_profile(info, p) == SourceTransfer::Linear,
            winner: Winner::Bc7,
        }
    }

    pub fn cached(self, previous: Option<Self>) -> Option<Self> {
        previous.filter(|old| {
            Self {
                winner: old.winner,
                ..self
            } == *old
        })
    }

    pub fn measure(mut self, img: &Rgba32F, mut p: Profile) -> Self {
        let (w, h, source) = sample(img, self.straight);
        let ctx = EncodeCtx::default();
        let mut score = |format, input| {
            p.format = format;
            let payload = encode_level(&input, w, h, &p, &ctx).expect("uncancellable colour trial");
            let fmt = if format == Format::Bc7 {
                DdsPixelFormat::Bc7 {
                    srgb: !self.encoded,
                }
            } else {
                DdsPixelFormat::Bc6hUf16
            };
            decode_level(fmt, w, h, &payload).expect("encoded trial level")
        };
        let srgb = |v: f32| {
            if self.linear_source {
                linear_to_srgb(v)
            } else {
                v
            }
        };
        // With explicitly linear content even BC7 stores linear samples.
        let encoded_six = self.encoded && !self.linear_content;
        let bytes = source
            .iter()
            .map(|rgb| {
                let [r, g, b] = rgb.map(|v| unorm8(if self.linear_content { v } else { srgb(v) }));
                [r, g, b, 255]
            })
            .collect();
        let Decoded::Ldr(seven) = score(Format::Bc7, EncoderInput::Ldr(bytes)) else {
            unreachable!()
        };
        let halves = source
            .iter()
            .map(|rgb| {
                let [r, g, b] = rgb.map(|v| {
                    half::f16::from_f32(if encoded_six {
                        srgb(v)
                    } else if self.linear_source {
                        v
                    } else {
                        srgb_to_linear(v)
                    })
                    .to_bits()
                });
                [r, g, b, 0x3c00]
            })
            .collect();
        let Decoded::Hdr(six) = score(Format::Bc6hUf16, EncoderInput::Hdr(halves)) else {
            unreachable!()
        };
        let mut err6 = 0.;
        let mut err7 = 0.;
        for ((rgb, b7), b6) in source.iter().zip(seven).zip(six) {
            for i in 0..3 {
                let want = srgb(rgb[i]);
                let got = if encoded_six {
                    b6[i]
                } else {
                    linear_to_srgb(b6[i])
                };
                err6 += f64::from(got - want).powi(2);
                let seven = f32::from(b7[i]) / 255.;
                let got = if self.linear_content {
                    linear_to_srgb(seven)
                } else {
                    seven
                };
                err7 += f64::from(got - want).powi(2);
            }
        }
        if err6 < err7 {
            self.winner = Winner::Bc6h
        }
        self
    }
}

// One whole block per equal interval in raster order. Fixed jitter avoids
// always sampling the same columns on power-of-two images. Repeat edge pixels.
fn sample(img: &Rgba32F, straight: bool) -> (u32, u32, Vec<[f32; 3]>) {
    let bw = img.width.div_ceil(4);
    let blocks = u64::from(bw) * u64::from(img.height.div_ceil(4));
    let n = blocks.min(BLOCKS as u64) as usize;
    let cols = if n == BLOCKS { 64 } else { bw as usize };
    let w = 4 * cols;
    let mut px = vec![[0.; 3]; 16 * n];
    let mut seed = 0x47111923u32;
    for i in 0..n {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let k = if blocks <= BLOCKS as u64 {
            i as u64
        } else {
            ((i as u64 * 65536 + u64::from(seed >> 16)) * blocks) / (BLOCKS as u64 * 65536)
        };
        let x = (k % u64::from(bw)) as u32 * 4;
        let y = (k / u64::from(bw)) as u32 * 4;
        for dy in 0..4 {
            let start = (i / cols * 4 + dy) * w + i % cols * 4;
            for dx in 0..4 {
                let [r, g, b, a] = img.at(
                    (x + dx).min(img.width - 1),
                    (y + dy as u32).min(img.height - 1),
                );
                // Undo the EXR reader's RGB / A for a straight read (NC16).
                let scale = if straight && a > 0. { a } else { 1. };
                px[start + dx as usize] = [r, g, b].map(|v| {
                    let v = v * scale;
                    if v.is_finite() {
                        v.clamp(0., 1.)
                    } else {
                        0.
                    }
                });
            }
        }
    }
    (w as u32, (px.len() / w) as u32, px)
}
