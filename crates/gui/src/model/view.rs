//! Pure maths for the expanded preview (M3a spec §6.1): pan/zoom in uv space, the difference heatmap, readouts.
use crate::model::preview::PreviewOut;
use engine::config::{stores_two_channels, Format, NormalFamily, Subtype};
use engine::image::Rgba32F;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Channel {
    #[default]
    Rgba,
    R,
    G,
    B,
    A,
    AlphaMask,
    NormalRgb,
    NormalAg,
    NormalRg,
    NormalBa,
}

impl Channel {
    /// The channel number the shader takes.
    pub fn shader_id(self) -> u32 {
        self as u32
    }
    /// The channel with this `shader_id`, `None` for a number that names none.
    pub fn from_id(id: u32) -> Option<Channel> {
        [
            Channel::Rgba,
            Channel::R,
            Channel::G,
            Channel::B,
            Channel::A,
            Channel::AlphaMask,
            Channel::NormalRgb,
            Channel::NormalAg,
            Channel::NormalRg,
            Channel::NormalBa,
        ]
        .into_iter()
        .find(|c| c.shader_id() == id)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewState {
    pub channel: Channel,
    /// Show the stored values as linear data (the "UNORM" view).
    pub view_linear: bool,
    pub heatmap: bool,
    /// The absolute mip index.
    pub mip: usize,
    /// Points per texel of the shown mip ([`ViewState::one_to_one`] is one screen pixel).
    pub zoom: f32,
    /// The zoom `set_mip` would have, where the range cut it: stepping back starts from it. None once the user zooms.
    pub uncut_zoom: Option<f32>,
    /// The uv at the viewport centre.
    pub center: [f32; 2],
    /// Exposure in EV for HDR formats, applied as `2^EV` before the tone map; 0 on every texture change.
    pub exposure: f32,
    /// The heatmap's full scale: the difference drawn white.
    pub full_scale: f32,
    /// The magnifier lens follows the cursor.
    pub lens: bool,
    /// Repeat the picture 3×3 to check seams.
    pub tile: bool,
    /// Name each face on a cube's cross ("Face labels", cube items only; Note DT16).
    pub face_labels: bool,
    /// Which face (0..6, +X..-Z) the source pane shows for a six-file cube; back to 0 on every texture change.
    pub source_face: usize,
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState {
            channel: Channel::Rgba,
            view_linear: false,
            heatmap: false,
            mip: 0,
            zoom: 1.0,
            uncut_zoom: None,
            center: [0.5, 0.5],
            exposure: 0.0,
            full_scale: FULL_SCALE_DEFAULT,
            lens: false,
            tile: false,
            face_labels: true,
            source_face: 0,
        }
    }
}

const ZOOM_RANGE: (f32, f32) = (1.0 / 64.0, 64.0);
pub const EXPOSURE_RANGE: (f32, f32) = (-8.0, 8.0);
/// About 25 codes of 255 is white.
pub const FULL_SCALE_DEFAULT: f32 = 0.1;
pub const FULL_SCALE_RANGE: (f32, f32) = (0.005, 0.5);
/// The lens: its width in points and its magnification over the view.
pub const LENS_PX: f32 = 160.0;
pub const LENS_ZOOM: f32 = 8.0;

/// What the shader multiplies an HDR value by before the tone map.
pub fn exposure_factor(ev: f32) -> f32 {
    ev.exp2()
}

/// Where `pos` sits in a pane at `min` of `size`, as 0..1 of each side.
pub fn pane_fraction(pos: [f32; 2], min: [f32; 2], size: [f32; 2]) -> [f32; 2] {
    [
        (pos[0] - min[0]) / size[0].max(1.0),
        (pos[1] - min[1]) / size[1].max(1.0),
    ]
}

/// The uv that is sampled for `uv`: itself inside the picture, wrapped into it over the 3×3 when tiled, `None` off
/// the picture. Mirrors the shader.
pub fn tile_uv(uv: [f32; 2], tile: bool) -> Option<[f32; 2]> {
    let (lo, hi) = if tile { (-1.0, 2.0) } else { (0.0, 1.0) };
    if uv.iter().any(|&u| !(lo..hi).contains(&u)) {
        return None;
    }
    Some(if tile { uv.map(|u| u - u.floor()) } else { uv })
}

impl ViewState {
    /// The uv under the point `s` (0..1 of the pane).
    pub fn uv_at(&self, viewport: [f32; 2], mip_size: (u32, u32), s: [f32; 2]) -> [f32; 2] {
        let (offset, scale) = self.uv_rect(viewport, mip_size);
        [offset[0] + s[0] * scale[0], offset[1] + s[1] * scale[1]]
    }

    /// The texel of the shown mip under the point `s` (0..1 of the pane); `None` off the picture.
    pub fn texel_at(
        &self,
        viewport: [f32; 2],
        mip_size: (u32, u32),
        s: [f32; 2],
    ) -> Option<(u32, u32)> {
        let uv = tile_uv(self.uv_at(viewport, mip_size, s), self.tile)?;
        let t = |u: f32, n: u32| ((u * n as f32) as u32).min(n.saturating_sub(1));
        Some((t(uv[0], mip_size.0), t(uv[1], mip_size.1)))
    }

    /// `(uv_offset, uv_scale)` of the lens at the point `s`: [`LENS_PX`] at [`LENS_ZOOM`]× the view, centred on the
    /// texel under the point. Off the picture the texel clamps to its edge; tiled, it wraps.
    pub fn lens_uv(
        &self,
        viewport: [f32; 2],
        mip_size: (u32, u32),
        s: [f32; 2],
    ) -> ([f32; 2], [f32; 2]) {
        let uv = self.uv_at(viewport, mip_size, s);
        let wrapped = if self.tile {
            uv.map(|u| u - u.floor())
        } else {
            uv
        };
        let size = [mip_size.0.max(1) as f32, mip_size.1.max(1) as f32];
        let centre = |u: f32, n: f32| ((u * n).floor().clamp(0.0, n - 1.0) + 0.5) / n;
        let c = [centre(wrapped[0], size[0]), centre(wrapped[1], size[1])];
        let scale = [
            LENS_PX / (LENS_ZOOM * self.zoom * size[0]),
            LENS_PX / (LENS_ZOOM * self.zoom * size[1]),
        ];
        ([c[0] - scale[0] / 2.0, c[1] - scale[1] / 2.0], scale)
    }

    /// `(uv_offset, uv_scale)` mapping the viewport's [0, 1]² to texture uv.
    pub fn uv_rect(&self, viewport: [f32; 2], mip_size: (u32, u32)) -> ([f32; 2], [f32; 2]) {
        let scale = [
            viewport[0] / (self.zoom * mip_size.0 as f32),
            viewport[1] / (self.zoom * mip_size.1 as f32),
        ];
        let offset = [
            self.center[0] - scale[0] / 2.0,
            self.center[1] - scale[1] / 2.0,
        ];
        (offset, scale)
    }

    /// Zoom by `factor` about `cursor_uv`: the texel under the cursor stays where it is on screen.
    pub fn zoom_at(&mut self, factor: f32, cursor_uv: [f32; 2]) {
        let z = (self.zoom * factor).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
        let f = self.zoom / z;
        for (c, cursor) in self.center.iter_mut().zip(cursor_uv) {
            *c = cursor + (*c - cursor) * f;
        }
        if z != self.zoom {
            self.uncut_zoom = None;
        }
        self.zoom = z;
    }

    /// Drag the picture by `delta` screen pixels.
    pub fn pan_pixels(&mut self, delta: [f32; 2], mip_size: (u32, u32)) {
        self.center[0] -= delta[0] / (self.zoom * mip_size.0 as f32);
        self.center[1] -= delta[1] / (self.zoom * mip_size.1 as f32);
    }

    /// Show the whole mip (all nine copies when tiled), centred.
    pub fn fit(&mut self, viewport: [f32; 2], mip_size: (u32, u32)) {
        self.fit_tiled(viewport, mip_size, self.tile);
    }

    /// `fit` with the tiling given (a cube fits its single cross whatever the stored tile setting is).
    pub fn fit_tiled(&mut self, viewport: [f32; 2], mip_size: (u32, u32), tile: bool) {
        let n = if tile { 3.0 } else { 1.0 };
        let z = (viewport[0] / (n * mip_size.0 as f32)).min(viewport[1] / (n * mip_size.1 as f32));
        if z.is_finite() && z > 0.0 {
            self.zoom = z.clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
            self.uncut_zoom = None;
        }
        self.center = [0.5, 0.5];
    }

    /// One screen pixel per texel, on a screen with `pixels_per_point`.
    pub fn one_to_one(&mut self, pixels_per_point: f32) {
        self.zoom = 1.0 / pixels_per_point;
        self.uncut_zoom = None;
    }

    /// Keep `mip` within the previewed mips: `first` up to, not including, `end`.
    pub fn clamp_mip(&mut self, first: usize, end: usize) {
        self.mip = self.mip.clamp(first, end.saturating_sub(1).max(first));
    }

    /// Switch to another mip, keeping the same part of the picture in view (the zoom is per texel of the shown mip).
    pub fn set_mip(&mut self, mip: usize, old_size: (u32, u32), new_size: (u32, u32)) {
        self.mip = mip;
        let from = self.uncut_zoom.unwrap_or(self.zoom);
        let z = from * old_size.0 as f32 / new_size.0.max(1) as f32;
        if z.is_finite() && z > 0.0 {
            self.zoom = z.clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
            self.uncut_zoom = (z != self.zoom).then_some(z);
        }
    }
}

/// What the channels of an encoded texture hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channels {
    /// R, G, B and A: whether the format stores it. A decode only fills in the others.
    pub stored: [bool; 4],
    /// Blue is not stored, and the game's shader rebuilds it from red and green.
    pub rebuilt_blue: bool,
}

/// The one answer to what a texture's channels hold, for the heatmap, the readout and the Encoded pane. `subtype`:
/// what it was encoded as, `None` where nothing says. Only a tangent-space normal has a blue to rebuild: a flow, a
/// model-space or dual-vector normal and a data map show the 0 the game samples.
pub fn channels_of(format: Format, subtype: Option<Subtype>) -> Channels {
    let two = stores_two_channels(format);
    Channels {
        stored: match format {
            Format::Bc4 | Format::R8 | Format::L16 => [true, false, false, false],
            _ if two => [true, true, false, false],
            f => [true, true, true, f.has_alpha()],
        },
        rebuilt_blue: two
            && subtype.is_some_and(|st| {
                st.info().rgb_normal() && st.normal_family() != Some(NormalFamily::ModelSpace)
            }),
    }
}

/// The channels of `format` that the texel decoded to `d` holds: a BC1 texel cut by its 1-bit alpha has no colour.
pub fn stored_in(d: [f32; 4], format: Format) -> [bool; 4] {
    if format == Format::Bc1 && d[3] == 0.0 {
        return [false, false, false, true];
    }
    channels_of(format, None).stored
}

/// |source − decoded| of a texel over the channels it holds ([`stored_in`]), 0 for the others.
pub fn stored_error(s: [f32; 4], d: [f32; 4], format: Format) -> [f32; 4] {
    let stored = stored_in(d, format);
    std::array::from_fn(|c| if stored[c] { (s[c] - d[c]).abs() } else { 0.0 })
}

/// [`stored_error`] of `channel` (RGB: the largest of the three), as a black → red → yellow → white ramp.
pub fn heatmap(
    source: &Rgba32F,
    decoded: &[[f32; 4]],
    format: Format,
    channel: Channel,
    full_scale: f32,
) -> (u32, u32, Vec<u8>) {
    let mut out = Vec::with_capacity(decoded.len() * 4);
    for (s, d) in source.px.iter().zip(decoded) {
        let e = stored_error(*s, *d, format);
        let t = (channel_error(e, channel) / full_scale.max(f32::MIN_POSITIVE)).clamp(0.0, 1.0);
        out.extend(ramp(t));
        out.push(255);
    }
    (source.width, source.height, out)
}

/// The error `channel` measures: that channel, alpha for the mask, the largest of R, G and B for RGBA.
pub fn channel_error(e: [f32; 4], channel: Channel) -> f32 {
    match channel {
        Channel::R => e[0],
        Channel::G => e[1],
        Channel::B => e[2],
        Channel::A | Channel::AlphaMask => e[3],
        Channel::NormalAg => e[3].max(e[1]),
        Channel::NormalRg => e[0].max(e[1]),
        Channel::NormalBa => e[2].max(e[3]),
        Channel::NormalRgb | Channel::Rgba => e[0].max(e[1]).max(e[2]),
    }
}

/// The heatmap colour of `t` (0..1 of full scale): black → red → yellow → white.
pub fn ramp(t: f32) -> [u8; 3] {
    let r = (t * 3.0).clamp(0.0, 1.0);
    let g = (t * 3.0 - 1.0).clamp(0.0, 1.0);
    let b = (t * 3.0 - 2.0).clamp(0.0, 1.0);
    [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8]
}

/// The heatmap of absolute mip `mip` of `out`, against the source it was encoded from. `None` when that mip has no
/// source side (a DDS input) or the sides disagree in size.
pub fn heatmap_of(
    out: &PreviewOut,
    mip: usize,
    channel: Channel,
    full_scale: f32,
) -> Option<(u32, u32, Vec<u8>)> {
    let i = mip.checked_sub(out.result.source.first_level)?;
    let src = out.result.source.levels.get(i)?;
    let dec = out.decoded_mip(i)?;
    (dec.len() == src.px.len()).then(|| heatmap(src, dec, out.result.format, channel, full_scale))
}

/// One line naming every mip left out because it is above the preview limit.
pub fn skipped_note(dims: &[(u32, u32)], first: usize) -> Option<String> {
    (first > 0).then(|| {
        let names: Vec<String> = dims[..first.min(dims.len())]
            .iter()
            .enumerate()
            .map(|(i, (w, h))| format!("mip {i} ({w}×{h})"))
            .collect();
        format!(
            "{} not previewed: above the preview limit",
            names.join(", ")
        )
    })
}

pub struct Readouts {
    pub lines: Vec<(String, String)>,
}

/// The readouts of M3a spec §6.4 for absolute mip `mip`. The validation lists index from the first mip kept.
pub fn readouts(out: &PreviewOut, mip: usize) -> Readouts {
    let r = &out.result;
    let v = &r.validation;
    let i = mip.saturating_sub(r.source.first_level);
    let mut lines = vec![];
    if let Some(last) = v.alpha.last() {
        lines.push(("Smallest-mip alpha".into(), last.min.to_string()));
    }
    if let Some(a) = v.alpha.get(i) {
        let share = 1.0 - a.eq255 as f64 / a.pixels.max(1) as f64;
        lines.push(("α ≠ 255".into(), format!("{:.1} %", share * 100.0)));
    }
    if let Some(c) = v.coverage.get(i) {
        lines.push(("Coverage".into(), format!("{:.1} %", c * 100.0)));
    }
    if let Some(n) = r.normal_len.get(i) {
        let text = if n.mean_err.is_nan() || n.max_err.is_nan() {
            "—".to_string()
        } else {
            format!("mean {:.4}, max {:.4}", n.mean_err, n.max_err)
        };
        lines.push(("Normal length error".into(), text));
    }
    if let Some(p) = v.bc6h_peak_ratio {
        lines.push(("BC6H peak ratio".into(), format!("{p:.3}")));
    }
    if let Some(p) = v.min_mip_psnr_db {
        lines.push(("Minimum mip PSNR".into(), format!("{p:.1} dB")));
    }
    Readouts { lines }
}
