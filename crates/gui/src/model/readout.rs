//! Stored texels under the cursor, read from CPU memory (Notes AG54–AG56, FY2).
use crate::model::preview::{PreviewOut, SourceState};
use crate::model::view::{channel_error, stored_error, stored_in, Channel};
use crate::model::AppModel;
use engine::config::{Format, NormalFamily};
use engine::ops::HdrDisplay;

/// One side's image at the shown mip.
#[derive(Clone, Copy)]
pub struct Side<'a> {
    pub width: u32,
    pub height: u32,
    pub px: &'a [[f32; 4]],
}

impl Side<'_> {
    fn at(&self, (x, y): (u32, u32)) -> Option<[f32; 4]> {
        (x < self.width && y < self.height)
            .then(|| self.px.get((y * self.width + x) as usize).copied())
            .flatten()
    }
}

#[derive(Clone, Copy)]
pub struct ReadoutOpts {
    pub channel: Channel,
    /// The UNORM view: the stored values are read as linear data.
    pub view_linear: bool,
    /// How the pane shows the response read (Note NC6); `None` for a format that is not half-float.
    pub display: Option<HdrDisplay>,
    /// A normal sub-type: `Some(rebuilt)`, whether the encoded z is rebuilt as the shader does (`Channels::rebuilt_blue`).
    pub normal: Option<bool>,
    /// The encoded side's format, `None` before any encode: the error counts only what it stores.
    pub format: Option<Format>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NormalReadout {
    pub source: Option<[f32; 3]>,
    pub encoded: Option<[f32; 3]>,
    /// The encoded vector's length.
    pub length: Option<f32>,
    /// The angle between the source and encoded vectors, in degrees.
    pub angle_deg: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PixelReadout {
    pub texel: (u32, u32),
    pub mip: usize,
    pub source: Option<[f32; 4]>,
    pub encoded: Option<[f32; 4]>,
    /// |source − encoded| per channel, 0 for one the texel does not hold (`stored_in`).
    pub error: Option<[f32; 4]>,
    /// The error the channel measures, as the heatmap does; `None` where the texel holds nothing of it.
    pub max_error: Option<f32>,
    pub normal: Option<NormalReadout>,
    /// What the numbers are.
    pub space: &'static str,
    channels: &'static [usize],
    /// The channels the encoded texel holds.
    stored: [bool; 4],
    /// The values are the 0-255 codes of a BC7 form, so the readout gives the code beside each.
    codes: bool,
}

/// The decoded image of absolute mip `mip` of `out`.
fn decoded_side(out: &PreviewOut, mip: usize) -> Option<Side<'_>> {
    let (width, height) = out.result.source.dims.get(mip).copied()?;
    let px = out.decoded_mip(mip.checked_sub(out.result.source.first_level)?)?;
    Some(Side { width, height, px })
}

fn encoded_texel(out: &PreviewOut, mip: usize, (x, y): (u32, u32)) -> Option<[f32; 4]> {
    let r = &out.result;
    let &(w, h) = r.source.dims.get(mip)?;
    let i = mip.checked_sub(r.source.first_level)?;
    if x >= w || y >= h {
        return None;
    }
    // OnceLock::get never waits for a heatmap worker. Cubes use the full cross layout.
    if out.decoded.mips.get(i)?.get().is_some() || r.faces == 6 {
        return decoded_side(out, mip)?.at((x, y));
    }
    let fmt = out.decoded.fmt?;
    let data = r.levels.get(i)?;
    // A short mip is black throughout, even where a complete block would fit (decode_chain).
    if data.len() < fmt.checked_level_size(w, h)? {
        return Some([0.0, 0.0, 0.0, 1.0]);
    }
    let side = if fmt.block_bytes().is_some() { 4 } else { 1 };
    let bytes = fmt.level_size(side, side);
    let block = (y / side) as usize * w.div_ceil(side) as usize + (x / side) as usize;
    let start = block * bytes;
    let px =
        engine::decode::decode_level_rgba(fmt, side, side, &data[start..start + bytes]).ok()?;
    Some(px[((y % side) * side + x % side) as usize])
}

const NAMES: [&str; 4] = ["R", "G", "B", "A"];

fn channels(c: Channel) -> &'static [usize] {
    match c {
        Channel::Rgba => &[0, 1, 2, 3],
        Channel::R => &[0],
        Channel::G => &[1],
        Channel::B => &[2],
        Channel::A | Channel::AlphaMask => &[3],
    }
}

fn len3(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// The source and encoded normals of a texel (stored 0..1 to −1..1), the encoded length and the angle error.
pub fn normal_readout(
    source: Option<[f32; 4]>,
    encoded: Option<[f32; 4]>,
    two_channel: bool,
) -> NormalReadout {
    let unpack = |p: [f32; 4]| [p[0] * 2.0 - 1.0, p[1] * 2.0 - 1.0, p[2] * 2.0 - 1.0];
    let src = source.map(unpack);
    let enc = encoded.map(|p| {
        let mut v = unpack(p);
        if two_channel {
            v[2] = (1.0 - v[0] * v[0] - v[1] * v[1]).max(0.0).sqrt();
        }
        v
    });
    let angle = src.zip(enc).and_then(|(a, b)| {
        let l = len3(a) * len3(b);
        (l > 1e-12).then(|| {
            let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            (dot / l).clamp(-1.0, 1.0).acos().to_degrees()
        })
    });
    NormalReadout {
        source: src,
        encoded: enc,
        length: enc.map(len3),
        angle_deg: angle,
    }
}

/// The readout of `texel` at absolute mip `mip`, from each side's image at that mip.
pub fn texel_readout(
    source: Option<Side>,
    encoded: Option<Side>,
    mip: usize,
    texel: (u32, u32),
    o: ReadoutOpts,
) -> PixelReadout {
    readout(
        source.and_then(|s| s.at(texel)),
        encoded.and_then(|e| e.at(texel)),
        mip,
        texel,
        o,
    )
}

fn readout(
    s: Option<[f32; 4]>,
    e: Option<[f32; 4]>,
    mip: usize,
    texel: (u32, u32),
    o: ReadoutOpts,
) -> PixelReadout {
    let stored = (e.zip(o.format)).map_or([true; 4], |(e, f)| stored_in(e, f));
    let error = (s.zip(e).zip(o.format)).map(|((s, e), f)| stored_error(s, e, f));
    // As `channel_error`: RGBA measures the colour alone.
    let measured = match o.channel {
        Channel::Rgba => stored[..3].contains(&true),
        c => channels(c).iter().any(|&c| stored[c]),
    };
    // Note NC6: the stored value, named from the mode it is shown in; codes (0-255) only where it is the code its BC7
    // form holds.
    let (space, codes) = match o.display {
        Some(HdrDisplay::ToneMap) => ("linear HDR values", false),
        Some(HdrDisplay::ToneMapEncoded) => ("sRGB-encoded HDR values", false),
        Some(HdrDisplay::AsSrgbCodes) => ("stored values, linear", false),
        Some(HdrDisplay::AsRawLinear) => ("stored values, linear", true),
        // Note NC13: in-range encoded colour holds sRGB codes, whichever view reads them.
        Some(HdrDisplay::AsUnormCodes) if o.view_linear => {
            ("stored sRGB codes, viewed as UNORM", true)
        }
        None if o.view_linear => ("stored values, read as linear (UNORM)", true),
        None | Some(HdrDisplay::AsUnormCodes) => ("stored values, sRGB-encoded", true),
    };
    PixelReadout {
        texel,
        mip,
        source: s,
        encoded: e,
        error,
        max_error: error
            .filter(|_| measured)
            .map(|e| channel_error(e, o.channel)),
        normal: o.normal.map(|two| normal_readout(s, e, two)),
        space,
        channels: channels(o.channel),
        stored,
        codes,
    }
}

fn vec3(v: Option<[f32; 3]>) -> String {
    v.map_or("—".into(), |v| {
        format!("({:.3}, {:.3}, {:.3})", v[0], v[1], v[2])
    })
}

impl PixelReadout {
    /// The readout as lines: the texel and colour space, each side, the error, and the normal.
    pub fn lines(&self) -> Vec<String> {
        let (x, y) = self.texel;
        let mut out = vec![format!(
            "Texel ({x}, {y}) at mip {}: {}",
            self.mip, self.space
        )];
        let side = |name: &str, p: Option<[f32; 4]>| match p {
            None => format!("{name}: —"),
            Some(p) => {
                let parts: Vec<String> = self
                    .channels
                    .iter()
                    .map(|&c| {
                        if self.codes {
                            let code = (p[c].clamp(0.0, 1.0) * 255.0).round() as u8;
                            format!("{} {code} {:.4}", NAMES[c], p[c])
                        } else {
                            format!("{} {:.4}", NAMES[c], p[c])
                        }
                    })
                    .collect();
                format!("{name}: {}", parts.join("  "))
            }
        };
        out.push(side("Source", self.source));
        out.push(side("Encoded", self.encoded));
        out.push(match self.error {
            Some(e) => {
                let parts: Vec<String> = self
                    .channels
                    .iter()
                    .map(|&c| match self.stored[c] {
                        true => format!("{} {:.4}", NAMES[c], e[c]),
                        false => format!("{} —", NAMES[c]),
                    })
                    .collect();
                let max = self.max_error.map(|m| format!("  max {m:.4}"));
                format!("|Δ|: {}{}", parts.join("  "), max.unwrap_or_default())
            }
            None => "|Δ|: —".into(),
        });
        if let Some(n) = &self.normal {
            out.push(format!(
                "Normal: source {}  encoded {}  length {}  angle error {}",
                vec3(n.source),
                vec3(n.encoded),
                n.length.map_or("—".into(), |l| format!("{l:.4}")),
                n.angle_deg.map_or("—".into(), |a| format!("{a:.2}°")),
            ));
        }
        out
    }
}

impl AppModel {
    /// The readout of `texel` at absolute mip `mip` of the expanded preview, under the current view. The source
    /// side is the one the result was encoded from (the loaded source before any encode).
    pub fn preview_texel(&self, mip: usize, texel: (u32, u32)) -> PixelReadout {
        let shown = self.preview.encoded.shown();
        let source = match shown {
            Some(o) => {
                let s = &o.result.source;
                mip.checked_sub(s.first_level).and_then(|i| s.levels.get(i))
            }
            None => match &self.preview.source {
                SourceState::Ready(s) => {
                    mip.checked_sub(s.first_level).and_then(|i| s.levels.get(i))
                }
                _ => None,
            },
        }
        .map(|l| Side {
            width: l.width,
            height: l.height,
            px: &l.px,
        });
        let encoded = shown.and_then(|o| encoded_texel(o, mip, texel));
        let format = shown.map(|o| o.result.format);
        let job = self
            .expanded
            .as_deref()
            .and_then(|k| self.item(k))
            .and_then(|i| i.job.as_ref());
        // Note PQ5: a dual-vector normal's blue is not Z; what is on show decides, as a stale result can be of another
        // type than the landed job.
        let single = self.preview.shows_single_normal().unwrap_or_else(|| {
            job.is_some_and(|j| {
                matches!(
                    j.profile.subtype.normal_family(),
                    Some(NormalFamily::Tangent(_) | NormalFamily::ModelSpace)
                )
            })
        });
        let normal = single.then_some(shown.is_some_and(|o| o.channels().rebuilt_blue));
        // The mode of the response read: the result on show (its source side included), else the source read.
        let display = match (shown, &self.preview.source) {
            (Some(o), _) => o.result.display,
            (None, SourceState::Ready(s)) => s.display,
            (None, _) => None,
        };
        readout(
            source.and_then(|s| s.at(texel)),
            encoded,
            mip,
            texel,
            ReadoutOpts {
                channel: self.view.channel,
                view_linear: self.view.view_linear,
                display,
                normal,
                format,
            },
        )
    }

    /// The images of the left and right sides at absolute mip `mip`: the source and the current encode.
    pub fn compare_sides(&self, mip: usize) -> (Option<Side<'_>>, Option<Side<'_>>) {
        let shown = self.preview.encoded.shown();
        let right = shown.and_then(|o| decoded_side(o, mip));
        let left = shown.and_then(|o| {
            let s = &o.result.source;
            let l = s.levels.get(mip.checked_sub(s.first_level)?)?;
            Some(Side {
                width: l.width,
                height: l.height,
                px: &l.px,
            })
        });
        (left, right)
    }
}
