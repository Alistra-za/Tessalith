//! `[layout]` in `gui.toml`: the window and the arrangement the app comes back to (DECISIONS AG3, AG17).
//! Every field is read on its own: a value of the wrong shape or range is ignored, never a whole-file failure.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What `[layout.widths]` may name: the Textures and Sets columns, the Meshes tree and the 2D preview's settings
/// panel (fixed at 280 pt today, so its saved width changes nothing yet). The set 3D side panel (AG78) and the
/// Advanced drawer (Note JI7) are gone: an old `set-3d` or `advanced` width is ignored like any unknown name.
pub const WIDTH_IDS: [&str; 4] = ["textures", "sets", "meshes-tree", "preview-settings"];
/// The one Textures filter that is saved and restored, by its `gui.toml` name.
pub const HIDE_HELPERS: &str = "hide-helpers";
/// The Textures filter names the loader accepts, so an old file loads without an error. Only [`HIDE_HELPERS`] is
/// restored; the status pills are read and ignored (review E19).
pub const FILTER_NAMES: [&str; 5] = [
    "needs-decision",
    "warnings",
    "failed",
    "not-in-set",
    HIDE_HELPERS,
];
/// The Sets column pill names the loader accepts from an old file; they are read and ignored (review E19).
pub const SETS_FILTER_NAMES: [&str; 3] = ["attention", "ready", "no-json"];
/// The widths (points) panel `name` can be saved at; any other is ignored. A side column can be drawn at its own least
/// width, less the part of a pixel egui rounds away.
pub fn width_range(name: &str) -> std::ops::RangeInclusive<f32> {
    use crate::ui::columns::{SETS_MIN, TEXTURES_MIN};
    let least = match name {
        "textures" => TEXTURES_MIN - 1.0,
        "sets" => SETS_MIN - 1.0,
        _ => 200.0,
    };
    least..=8000.0
}

/// Reads `T` out of any TOML value; a value of the wrong shape gives `T::default()` instead of failing the file.
pub(super) fn lenient<
    'de,
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
>(
    d: D,
) -> Result<T, D::Error> {
    Ok(toml::Value::deserialize(d)?.try_into().unwrap_or_default())
}

fn lenient_strings<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(match toml::Value::deserialize(d)? {
        toml::Value::Array(a) => a
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => vec![],
    })
}

fn lenient_widths<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, f32>, D::Error> {
    let toml::Value::Table(t) = toml::Value::deserialize(d)? else {
        return Ok(BTreeMap::new());
    };
    Ok(t.into_iter()
        .filter_map(|(k, v)| {
            let w = v.as_float().or_else(|| v.as_integer().map(|i| i as f64))?;
            Some((k, w as f32))
        })
        .collect())
}

fn lenient_one<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    Ok(toml::Value::deserialize(d)?
        .try_into::<f32>()
        .unwrap_or(1.0))
}

fn lenient_any<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(toml::Value::deserialize(d)?
        .try_into()
        .unwrap_or_else(|_| "any".into()))
}

fn lenient_name<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(toml::Value::deserialize(d)?
        .try_into()
        .unwrap_or_else(|_| "name".into()))
}

fn lenient_tile<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    Ok(toml::Value::deserialize(d)?
        .try_into::<f32>()
        .unwrap_or(96.0))
}

fn one() -> f32 {
    1.0
}

/// `[layout.window]`: the inner size and outer position in egui points, and the scale they were taken at (monitors
/// are checked in pixels: points times `ppp`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowSettings {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default = "one", deserialize_with = "lenient_one")]
    pub ppp: f32,
    #[serde(default, deserialize_with = "lenient")]
    pub maximized: bool,
}

/// `[layout.look]`: the 3D panel's View controls. A field that is missing or invalid keeps the default look.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LookSettings {
    /// The key of the studio HDRI toggle before the HDRI came from a file: read and ignored (`hdri = true` loads as
    /// Solid), never written.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub hdri: Option<bool>,
    /// What is behind the model: `solid` or `hdri`; none or an unknown name is Solid.
    #[serde(deserialize_with = "lenient")]
    pub mode: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub grey: Option<f32>,
    /// The solid background colour, sRGB 0..=1 per channel (GUI suggestions item 2). `grey` is read only when this is
    /// missing (a gui.toml from before), and never written.
    #[serde(deserialize_with = "lenient")]
    pub bg: Option<[f32; 3]>,
    #[serde(deserialize_with = "lenient")]
    pub sun: Option<f32>,
    #[serde(deserialize_with = "lenient")]
    pub point: Option<f32>,
    #[serde(deserialize_with = "lenient")]
    pub radius: Option<f32>,
    /// The sun's turn about the vertical, radians (Task 10, AG74). The HDRI backdrop and its ambient turn with it (AU4).
    #[serde(deserialize_with = "lenient")]
    pub sun_yaw: Option<f32>,
    /// "Accurate (deferred)" (v2 D8); None = on.
    #[serde(deserialize_with = "lenient")]
    pub deferred: Option<bool>,
    /// "Effects" (Note KM); None = on.
    #[serde(deserialize_with = "lenient")]
    pub effects: Option<bool>,
}

impl LookSettings {
    /// Every field into its range; a value that is not a finite number is dropped.
    fn clamp(&mut self) {
        let fix = |v: &mut Option<f32>, (lo, hi): (f32, f32)| {
            *v = v.filter(|f| f.is_finite()).map(|f| f.clamp(lo, hi));
        };
        fix(&mut self.grey, (0.0, 1.0));
        self.bg = self
            .bg
            .filter(|c| c.iter().all(|f| f.is_finite()))
            .map(|c| c.map(|f| f.clamp(0.0, 1.0)));
        // The legacy `hdri` flag is read and dropped, so a look saved back unchanged (`look_now`) never writes it.
        self.hdri = None;
        // A legacy `grey` becomes `bg` on load, so a look saved back unchanged (`look_now`) never writes `grey`.
        self.bg = self.bg.or(self.grey.take().map(|g| [g; 3]));
        fix(&mut self.sun, (0.0, 4.0));
        fix(&mut self.point, (0.0, 4.0));
        fix(&mut self.radius, (0.1, 10.0));
        self.sun_yaw = self
            .sun_yaw
            .filter(|f| f.is_finite())
            .map(|f| f.rem_euclid(std::f32::consts::TAU));
    }
}

/// `[layout]`. Not the zoom, the selection or the open folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutSettings {
    /// Dropped when it is not a whole, sensible rectangle.
    #[serde(deserialize_with = "lenient")]
    pub window: Option<WindowSettings>,
    /// Panel widths in points, by [`WIDTH_IDS`] name.
    #[serde(deserialize_with = "lenient_widths")]
    pub widths: BTreeMap<String, f32>,
    /// The height in points the user dragged the bottom panel to (Note RB); none before any drag.
    #[serde(deserialize_with = "lenient")]
    pub bottom_height: Option<f32>,
    /// The Meshes view instead of the Textures view.
    #[serde(deserialize_with = "lenient")]
    pub meshes_view: bool,
    /// The Textures filters that are kept, by [`FILTER_NAMES`] name: only `hide-helpers` is saved and restored. The
    /// status pills in an old file are read and ignored, and the next save drops them (review E19).
    #[serde(deserialize_with = "lenient_strings")]
    pub filters: Vec<String>,
    /// The Textures combo filters: a sub-type id, a format id (none: Any), and the set membership one
    /// (`any`, `in`, `not-in`).
    #[serde(deserialize_with = "lenient")]
    pub filter_subtype: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub filter_format: Option<String>,
    #[serde(deserialize_with = "lenient_any")]
    pub filter_set: String,
    /// The Textures sort (`name`, `size`, `status`) and tile size in points.
    #[serde(deserialize_with = "lenient_name")]
    pub sort: String,
    #[serde(deserialize_with = "lenient_tile")]
    pub tile: f32,
    /// The Sets column pills of an old file, by [`SETS_FILTER_NAMES`] name: read and ignored, never saved (review
    /// E19). Its shader filter below (a `Shader` id; none: Any) is kept; its search is not saved (R17).
    #[serde(
        deserialize_with = "lenient_strings",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub sets_filters: Vec<String>,
    #[serde(deserialize_with = "lenient")]
    pub sets_shader: Option<String>,
    /// The preview channel, as `Channel::shader_id`.
    #[serde(deserialize_with = "lenient")]
    pub preview_channel: u8,
    /// The Meshes view's 3D look and the set preview's.
    #[serde(deserialize_with = "lenient")]
    pub look: Option<LookSettings>,
    #[serde(deserialize_with = "lenient")]
    pub set_look: Option<LookSettings>,
    /// The HDRI file behind both 3D panels' "HDRI file…" background: one path for the two panels.
    #[serde(deserialize_with = "lenient")]
    pub hdri_file: Option<std::path::PathBuf>,
    /// The 3D view settings window: x, y, width, height in points (AG132).
    #[serde(deserialize_with = "lenient")]
    pub settings_window: Option<[f32; 4]>,
    /// The 3D panels whose Details footer is open, by [`DETAILS_NAMES`] name.
    #[serde(deserialize_with = "lenient_strings")]
    pub details: Vec<String>,
}

/// What `[layout] details` may name: the Meshes view's 3D panel and the set preview.
pub const DETAILS_NAMES: [&str; 2] = ["meshes-3d-details", "set-3d-details"];

impl Default for LayoutSettings {
    fn default() -> Self {
        LayoutSettings {
            window: None,
            widths: BTreeMap::new(),
            bottom_height: None,
            meshes_view: false,
            filters: vec![],
            filter_subtype: None,
            filter_format: None,
            filter_set: "any".into(),
            sort: "name".into(),
            tile: 96.0,
            sets_filters: vec![],
            sets_shader: None,
            preview_channel: 0,
            look: None,
            set_look: None,
            hdri_file: None,
            settings_window: None,
            details: vec![],
        }
    }
}

impl LayoutSettings {
    /// Ignores, field by field, what the app could not use: an unknown or out-of-range value goes back to its default.
    pub fn sanitize(&mut self) {
        let sane = |v: f32, lo: f32, hi: f32| v.is_finite() && (lo..=hi).contains(&v);
        self.window = self.window.filter(|w| {
            sane(w.w, 200.0, 16000.0)
                && sane(w.h, 200.0, 16000.0)
                && sane(w.x, -32000.0, 32000.0)
                && sane(w.y, -32000.0, 32000.0)
                && sane(w.ppp, 0.5, 8.0)
        });
        self.widths
            .retain(|k, w| WIDTH_IDS.contains(&k.as_str()) && width_range(k).contains(w));
        self.bottom_height = self.bottom_height.filter(|h| sane(*h, 100.0, 8000.0));
        let mut seen: Vec<String> = vec![];
        self.filters.retain(|f| {
            let keep = FILTER_NAMES.contains(&f.as_str()) && !seen.contains(f);
            seen.push(f.clone());
            keep
        });
        let mut seen: Vec<String> = vec![];
        self.sets_filters.retain(|f| {
            let keep = SETS_FILTER_NAMES.contains(&f.as_str()) && !seen.contains(f);
            seen.push(f.clone());
            keep
        });
        self.sets_shader = self
            .sets_shader
            .take()
            .filter(|s| engine::shader::Shader::ALL.iter().any(|k| k.id() == s));
        if !["any", "in", "not-in"].contains(&self.filter_set.as_str()) {
            self.filter_set = "any".into();
        }
        if !["name", "size", "status"].contains(&self.sort.as_str()) {
            self.sort = "name".into();
        }
        self.tile = if self.tile.is_finite() && (64.0..=192.0).contains(&self.tile) {
            self.tile
        } else {
            96.0
        };
        if self.preview_channel > 5 {
            self.preview_channel = 0;
        }
        for l in [&mut self.look, &mut self.set_look].into_iter().flatten() {
            l.clamp();
        }
        self.settings_window = self.settings_window.filter(|[x, y, w, h]| {
            sane(*x, -32000.0, 32000.0)
                && sane(*y, -32000.0, 32000.0)
                && sane(*w, 100.0, 16000.0)
                && sane(*h, 60.0, 16000.0)
        });
        let mut seen: Vec<String> = vec![];
        self.details.retain(|d| {
            let keep = DETAILS_NAMES.contains(&d.as_str()) && !seen.contains(d);
            seen.push(d.clone());
            keep
        });
    }
}
