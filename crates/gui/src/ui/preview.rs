//! The expanded preview (M3a spec §6): the toolbar, two linked viewports (source left, encoded right), the notes and
//! readouts under them, and the compact settings strip beside them.
//! All state lives in the model (`AppModel::view`, `AppModel::preview`); this file maps input to model calls.
use crate::look::Combo036 as _;
use crate::model::cube_cross::FACE_LABELS;
use crate::model::items::ItemKind;
use crate::model::preview::NO_GPU;
use crate::model::preview::{EncodedState, PreviewOut, SourceState, ViewControls, RDO_SKIPPED};
use crate::model::view::{self, readouts, skipped_note, Channel, ViewState};
use crate::model::AppModel;
use crate::render::{self, Params, Slot, UploadPath};
use crate::ui::columns::{strip_button, STRIP_WIDTH};
use crate::ui::settings_panel;
use eframe::egui::{self, Align, Color32, Layout as UiLayout, Rect, RichText, Sense, UiBuilder};
use engine::cube::layout::HCROSS;
use engine::ops::HdrDisplay;
use std::sync::Arc;

/// The width of the preview strip's settings panel.
pub const SETTINGS_WIDTH: f32 = 280.0;
/// The narrowest the viewports get (A10): below it the settings collapse to a strip.
pub const PREVIEW_MIN: f32 = 480.0;
/// From this window width the settings start open (Note FC8).
pub const WIDE_WINDOW: f32 = 1280.0;
/// Why Heatmap, Lens and Tile 3×3 are off for a cube (the cross is 4×3 faces, with no source image of that shape).
const NOT_FOR_CUBES: &str = "Not for cubes";
/// Why Lens and Tile 3×3 are off while `AppModel::kept_dds_unread`.
const NO_PICTURE: &str = "No picture yet";
const GAP: f32 = 6.0;
/// The narrowest Source and Encoded stand side by side; under it Encoded is below Source. The default columns leave
/// them 157 px in the smallest window.
const PANE_MIN: f32 = 150.0;
/// The lowest one stands below the other; in less height they stand side by side at any width.
const PANE_LOW: f32 = 48.0;
/// The least height the two get (Note RA11): the notes below them scroll for it.
const PICTURE_MIN: f32 = 72.0;
/// What a pane's title takes of its first line.
const TITLE_ROOM: f32 = 80.0;
const PANE_BG: Color32 = Color32::from_gray(38);
const CHANNELS: [(Channel, &str); 6] = [
    (Channel::Rgba, "RGBA"),
    (Channel::R, "R"),
    (Channel::G, "G"),
    (Channel::B, "B"),
    (Channel::A, "A"),
    (Channel::AlphaMask, "α-mask"),
];

/// What `app.rs` has put on the GPU. Without a renderer (a test, or no usable adapter) the viewports draw a
/// placeholder with the state text instead.
#[derive(Default)]
pub struct GpuStatus {
    pub renderer: bool,
    pub source: bool,
    pub encoded: Option<UploadPath>,
    pub heatmap: bool,
}

/// Drawing state that is not part of the model.
#[derive(Default)]
pub struct PreviewUi {
    /// The item the view was last fitted for, and whether that fit was for its cross: a newly expanded texture starts
    /// fitted, and a cube refits once its cross lands (Note NW13).
    fitted_for: Option<(String, bool)>,
    /// The zoom and centre that fit left: a view that differs was changed by the user.
    fit_view: Option<(f32, [f32; 2])>,
    /// The pixel readout of the texel under the cursor, shown in the notes strip (laid out before the viewports).
    readout: Option<Vec<String>>,
    /// The height of the notes without the readout, as last drawn.
    notes_rest: f32,
    /// The settings were opened from their strip, or the preview started in a wide window: they stay open until the
    /// preview closes (A10, Note FC8).
    settings_open: bool,
    /// The first frame of this preview has drawn (it decides the settings' start).
    started: bool,
}

/// The facts about the expanded texture's mips that the toolbar, the viewports and the notes share.
struct Info {
    dims: Vec<(u32, u32)>,
    /// First previewed mip, and one past the last.
    first: usize,
    end: usize,
    /// The result on show, and the source chain (None for a DDS input).
    shown: Option<Arc<PreviewOut>>,
    has_source: bool,
    /// On either side of a pending edit the fourth channel can be vector or scalar data.
    raw_alpha: bool,
    definition: Option<&'static engine::type_file::TypeDef>,
    /// The result on show is a cube: the encoded pane draws its cross (4×3 faces), and `size_of` is the cross's size.
    cross: bool,
    /// `AppModel::shows_cube`.
    cube_item: bool,
    /// The item is a six-file cube: the source pane has a face selector.
    six_files: bool,
}

impl Info {
    fn vectors(&self) -> &'static [Channel] {
        use engine::type_file::Layout;
        match self.definition.map(|d| d.layout) {
            Some(Layout::NormalRgb) => &[Channel::NormalRgb],
            Some(Layout::NormalAg) => &[Channel::NormalAg],
            Some(Layout::TwoVectors) => &[Channel::NormalRg, Channel::NormalBa],
            _ => &[],
        }
    }

    fn new(model: &AppModel, key: &str) -> Info {
        let shown = model.preview.encoded.shown().cloned();
        let job = model.item(key).and_then(|i| i.job.as_ref());
        let has_source =
            matches!(&model.preview.source, SourceState::Ready(s) if !s.levels.is_empty());
        let (dims, first, end) = model.preview_mips();
        Info {
            dims,
            first,
            end,
            cross: shown.as_ref().is_some_and(|o| o.result.faces == 6),
            cube_item: model.shows_cube(),
            six_files: job
                .and_then(|j| j.cube.as_ref())
                .is_some_and(|c| c.sources.len() == 6),
            definition: job
                .map(|j| j.profile.subtype)
                .or_else(|| shown.as_ref()?.subtype)
                .and_then(|st| st.definition()),
            raw_alpha: job.is_some_and(|j| j.profile.subtype.is_custom())
                || shown
                    .as_ref()
                    .and_then(|o| o.subtype)
                    .is_some_and(|st| st.is_custom()),
            shown,
            has_source,
        }
    }

    fn known(&self) -> bool {
        self.end > self.first && self.end <= self.dims.len()
    }

    /// The size of mip `mip` of what the viewports show: a cube's cross is 4×3 faces.
    fn size_of(&self, mip: usize) -> (u32, u32) {
        let (w, h) = self.face_of(mip);
        if self.cross {
            (4 * w, 3 * h)
        } else {
            (w, h)
        }
    }

    /// The size of mip `mip` as the source side has it (a cube's face).
    fn face_of(&self, mip: usize) -> (u32, u32) {
        self.dims.get(mip).copied().unwrap_or((1, 1))
    }

    /// The error heatmap needs the source the result was encoded from, and a 2D result.
    fn heatmap_possible(&self) -> bool {
        !self.cube_item
            && self
                .shown
                .as_ref()
                .is_some_and(|o| !o.result.source.levels.is_empty())
    }
}

/// The view as drawn: a cube's cross never tiles (Note DT23), and the stored `tile` is never written for it.
fn masked(view: &ViewState, info: &Info) -> ViewState {
    ViewState {
        tile: view.tile && !info.cube_item,
        ..view.clone()
    }
}

/// What the toolbar asks the viewports to do (they know the viewport size).
#[derive(Default)]
struct Requests {
    fit: bool,
    one_to_one: bool,
}

pub fn draw(ui: &mut egui::Ui, model: &mut AppModel, state: &mut PreviewUi, gpu: &GpuStatus) {
    let Some(key) = model.expanded.clone() else {
        return;
    };
    let info = Info::new(model, &key);
    if model.view.channel.shader_id() >= Channel::NormalRgb.shader_id()
        && !info.vectors().contains(&model.view.channel)
    {
        model.view.channel = Channel::Rgba;
    }
    if info.raw_alpha && model.view.channel == Channel::AlphaMask {
        model.view.channel = Channel::A;
    }
    if info.known() {
        model.view.clamp_mip(info.first, info.end);
    }
    // Note FC8 (supersedes CE16's collapsed default): a window WIDE_WINDOW or wider starts with the settings open.
    if !std::mem::replace(&mut state.started, true) {
        state.settings_open = ui.ctx().content_rect().width() >= WIDE_WINDOW;
    }
    // A10: the settings start as a strip where they would leave the viewports less than PREVIEW_MIN.
    let settings = state.settings_open || ui.available_width() - SETTINGS_WIDTH >= PREVIEW_MIN;
    // Before the settings: it spans the centre, so Preview stands where it does over a set (Note RA12).
    let requests = toolbar_panel(ui, model, &info, view_controls(model, &info, gpu));
    if settings {
        // Open settings that leave no room for two panes give way to one (Note RA11).
        let width = SETTINGS_WIDTH.min(ui.available_width() - PANE_MIN);
        super::panel_ids::right(ui, "preview-settings")
            .exact_size(width)
            .show(ui, |ui| {
                // I2: both axes, so settings wider than the panel scroll inside it instead of moving its left edge
                // under the toolbar (egui cuts an over-wide right panel from the left). Thin bars show without hover.
                // Its combos have one exact width (Note HI3).
                ui.spacing_mut().scroll = crate::look::thin_scroll();
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        settings_panel::draw(ui, model, &key, settings_panel::Surface::Strip)
                    });
            });
    } else {
        // Its own id: a strip under "preview-settings" would store 24 px as that panel's width (A6).
        super::panel_ids::right(ui, "preview-settings-strip")
            .resizable(false)
            .exact_size(STRIP_WIDTH)
            .frame(egui::Frame::new().fill(ui.visuals().panel_fill))
            .show(ui, |ui| {
                let r = strip_button(ui, "Settings");
                // Rule 8.1: the popped-out Settings window's heading can be on screen too, so the strip has a name
                // of its own (rule 8.3: set after the strip's own).
                let enabled = r.enabled();
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, enabled, "Preview settings")
                });
                if r.on_hover_text("Show the texture settings").clicked() {
                    state.settings_open = true;
                }
            });
    }
    let margin = egui::Frame::side_top_panel(ui.style())
        .total_margin()
        .sum()
        .y;
    let room = (ui.available_height() - PICTURE_MIN - margin).max(0.0);
    let before = panel_height(ui, "preview-notes");
    super::panel_ids::bottom(ui, "preview-notes").show(ui, |ui| {
        ui.spacing_mut().scroll = crate::look::thin_scroll();
        // Both heights: the panel offers what it was last frame, and the notes may have grown.
        let out = egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .max_height(room)
            .min_scrolled_height(room)
            .show(ui, |ui| {
                let lines = room - state.notes_rest;
                notes(ui, model, &info, gpu, state.readout.as_deref(), lines)
            });
        let rest = out.content_size.y - out.inner;
        if (rest - state.notes_rest).abs() > 0.5 {
            state.notes_rest = rest;
            ui.ctx().request_repaint();
        }
    });
    // It starts where last frame's height put it.
    if panel_height(ui, "preview-notes") != before {
        ui.ctx().request_repaint();
    }
    let rect = ui.available_rect_before_wrap();
    if viewports(ui, model, &info, gpu, rect, requests, state, &key) {
        model.collapse();
    }
}

fn channel_help(c: Channel) -> &'static str {
    match c {
        Channel::Rgba => "All channels",
        Channel::NormalRgb => "Normal RGB",
        Channel::NormalAg => "Normal AG",
        Channel::NormalRg => "Normal RG",
        Channel::NormalBa => "Normal BA",
        Channel::R => "Red channel as grey",
        Channel::G => "Green channel as grey",
        Channel::B => "Blue channel as grey",
        Channel::A => "Alpha channel as grey",
        Channel::AlphaMask => "Alpha as a mask over a checkerboard",
    }
}

/// Note NC6: the shared controls from the response each pane draws. Without a renderer (a test, or before the GPU is
/// up) a pane counts as drawing the response it holds; with one, a pane whose texture did not upload draws none, and
/// the Encoded pane draws none while the heatmap covers it.
fn view_controls(model: &AppModel, info: &Info, gpu: &GpuStatus) -> ViewControls {
    let up = |ok: bool| !gpu.renderer || ok;
    let source = match &model.preview.source {
        SourceState::Ready(s) if info.has_source && up(gpu.source) => Some(s.display),
        _ => None,
    };
    let uploaded = matches!(
        gpu.encoded,
        Some(UploadPath::Bc | UploadPath::CpuDecoded(_))
    );
    let encoded = info
        .shown
        .as_ref()
        .filter(|_| !heat_drawn(model, info, gpu) && up(uploaded))
        .map(|o| o.result.display);
    ViewControls::of(source, encoded)
}

/// The Encoded pane shows the heatmap, not the encode: it is on, its texture landed, and the item is not a cube.
fn heat_drawn(model: &AppModel, info: &Info, gpu: &GpuStatus) -> bool {
    model.view.heatmap && gpu.heatmap && !info.cube_item
}

fn toolbar_panel(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    info: &Info,
    controls: ViewControls,
) -> Requests {
    let before = panel_height(ui, "preview-toolbar");
    // No margin but the one above the panes: Preview is in the centre's own corner.
    let frame = egui::Frame::new().inner_margin(egui::Margin {
        bottom: 2,
        ..egui::Margin::ZERO
    });
    let requests = super::panel_ids::top(ui, "preview-toolbar")
        .frame(frame)
        .show(ui, |ui| toolbar(ui, model, info, controls))
        .inner;
    // The panel clips to last frame's height: a row the toolbar just gained (first draw) shows next frame.
    if panel_height(ui, "preview-toolbar") != before {
        ui.ctx().request_repaint();
    }
    requests
}

fn panel_height(ui: &egui::Ui, name: &str) -> Option<f32> {
    super::panel_ids::panel_rect(ui.ctx(), name).map(|r| r.height())
}

fn toolbar(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    info: &Info,
    controls: ViewControls,
) -> Requests {
    let mut requests = Requests::default();
    super::set_preview::beside_button(ui, model, |ui, model| {
        ui.horizontal_wrapped(|ui| toolbar_row(ui, model, info, controls, &mut requests));
    });
    requests
}

/// The wrapped flow: Channels, View and Encode, each after a small caption, then the sRGB / UNORM choice and the
/// mip control (K9, K10: captions and separators in one flow, so a cluster can wrap like any other widgets).
fn toolbar_row(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    info: &Info,
    controls: ViewControls,
    requests: &mut Requests,
) {
    // A caption or the mip label never breaks across rows: the flow wraps whole widgets.
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    caption_label(ui, "Channels");
    for (channel, name) in CHANNELS
        .into_iter()
        .chain(info.vectors().iter().map(|&c| (c, channel_help(c))))
    {
        let lane = info.definition.and_then(|d| match channel {
            Channel::R | Channel::G | Channel::B | Channel::A => {
                crate::model::labels::lane(d, channel.shader_id() as usize - 1)
            }
            _ => None,
        });
        let name = lane.as_deref().unwrap_or(name);
        if info.raw_alpha && channel == Channel::AlphaMask {
            continue;
        }
        if ui
            .selectable_label(model.view.channel == channel, name)
            .on_hover_text(channel_help(channel))
            .clicked()
        {
            model.view.channel = channel;
        }
    }
    // Note NC6: one pair of view buttons and one exposure for both panes, from the responses they draw.
    ui.separator();
    view_cluster(ui, model, info, requests, controls.exposure);
    ui.separator();
    encode_cluster(ui, model);
    ui.separator();
    // Real HDR is tone-mapped for display: the sRGB / UNORM choice does not apply to it.
    // One widget per `add_enabled`, so each wraps on its own in the flow (a nested scope's first widget never wraps).
    let linear = model.view.view_linear;
    for (text, value) in [("sRGB", false), ("UNORM", true)] {
        if ui
            .add_enabled(
                controls.view_buttons,
                egui::Button::selectable(linear == value, text),
            )
            .on_disabled_hover_text("HDR is tone-mapped for display")
            .clicked()
        {
            model.view.view_linear = value;
        }
    }
    mip_control(ui, &mut model.view, info);
}

fn caption_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small());
}

/// Heatmap, Lens, Tile 3×3, the cube's face labels, Fit, 1:1 and, while a pane is tone-mapped, the exposure.
fn view_cluster(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    info: &Info,
    requests: &mut Requests,
    exposure: bool,
) {
    caption_label(ui, "View");
    // `add_enabled`, not `add_enabled_ui`: a nested scope's first widget never wraps, so it would run under Preview.
    let heatmap = egui::Button::selectable(model.view.heatmap, "Heatmap");
    if ui
        .add_enabled(info.heatmap_possible(), heatmap)
        .on_disabled_hover_text(if info.cube_item {
            NOT_FOR_CUBES
        } else {
            "Needs an encoded result with a source image"
        })
        .clicked()
    {
        model.view.heatmap = !model.view.heatmap;
    }
    let lens = egui::Button::selectable(model.view.lens, "Lens");
    let unread = model.kept_dds_unread();
    let off = if unread { NO_PICTURE } else { NOT_FOR_CUBES };
    if ui
        .add_enabled(!info.cube_item && !unread, lens)
        .on_hover_text(format!(
            "A magnifier circle at 8x that follows the cursor ({})",
            super::actions::keys_text("lens")
        ))
        .on_disabled_hover_text(off)
        .clicked()
    {
        model.view.lens = !model.view.lens;
    }
    let tile = egui::Button::selectable(model.view.tile, "Tile 3×3");
    if ui
        .add_enabled(!info.cube_item && !unread, tile)
        .on_hover_text(format!(
            "Repeat the picture 3×3 to check the seams ({})",
            super::actions::keys_text("tile")
        ))
        .on_disabled_hover_text(off)
        .clicked()
    {
        model.view.tile = !model.view.tile;
    }
    // Not on a blocked cube (no cross to name).
    if info.cube_item && !matches!(model.preview.source, SourceState::Failed(_)) {
        let on = model.view.face_labels;
        let r = ui
            .add(egui::Button::selectable(on, "Face labels"))
            .on_hover_text(
                "Name each face on the cross: +X east, −X west, +Y north, −Y south, +Z up, −Z down",
            );
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, r.enabled(), on, "Face labels")
        });
        if r.clicked() {
            model.view.face_labels = !on;
        }
    }
    requests.fit = ui
        .button("Fit")
        .on_hover_text("Zoom to fit the viewport")
        .clicked();
    requests.one_to_one = ui
        .button("1:1")
        .on_hover_text("One image pixel per screen pixel")
        .clicked();
    if exposure {
        // The flow does not wrap a scope: it takes the next row where this one has no room for the slider and its box.
        if ui.available_size_before_wrap().x < 170.0 {
            ui.end_row();
        }
        // Scoped: the mip slider after it keeps egui's width.
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = 90.0;
            let (lo, hi) = view::EXPOSURE_RANGE;
            let r = ui
                .add(
                    egui::Slider::new(&mut model.view.exposure, lo..=hi)
                        .step_by(0.1)
                        .suffix(" EV"),
                )
                .on_hover_text("Exposure: scales the HDR values by 2^EV before the tone map");
            let ev = f64::from(model.view.exposure);
            r.widget_info(|| egui::WidgetInfo::slider(r.enabled(), ev, "Exposure"));
        });
    }
}

/// Live encode and Encode now.
fn encode_cluster(ui: &mut egui::Ui, model: &mut AppModel) {
    caption_label(ui, "Encode");
    let mut live = model.preview.live;
    if ui
        .checkbox(&mut live, "Live encode")
        .on_hover_text("Encode after every edit. Off: press Encode now.")
        .changed()
    {
        model.set_live(live);
    }
    if encode_button(ui, model) {
        model.encode_now();
    }
}

/// The mip label (`mip k (w×h)`) and, when there is a choice, the slider.
fn mip_control(ui: &mut egui::Ui, view: &mut ViewState, info: &Info) {
    if !info.known() {
        ui.weak("no mips yet");
        return;
    }
    let (w, h) = info.face_of(view.mip);
    let per_face = if info.cube_item { " per face" } else { "" };
    ui.label(format!("mip {} ({w}×{h}{per_face})", view.mip));
    if info.end - info.first > 1 {
        let mut mip = view.mip;
        // The flow does not wrap a slider: it takes what is left of the row, or the next row where that is under 40 pt.
        let mut room = ui.available_size_before_wrap().x;
        if room < 40.0 {
            ui.end_row();
            room = ui.available_size_before_wrap().x;
        }
        ui.spacing_mut().slider_width = room.clamp(40.0, 100.0);
        let r = super::name_input(
            ui.add(
                egui::Slider::new(&mut mip, info.first..=info.end - 1)
                    .step_by(1.0)
                    .show_value(false),
            ),
            "Mip level",
        );
        paint_ticks(ui, r.rect, info.first, info.end, mip);
        if r.changed() {
            view.set_mip(mip, info.size_of(view.mip), info.size_of(mip));
        }
    }
}

const ENCODE_WAITS: &str = "Waits until sdc.toml is fixed and the folder is planned again";

/// True when the button was pressed. Present (disabled) even when nothing can be encoded, so the toolbar keeps its shape.
/// The toolbar's is the preview's one filled push button while it can encode (A9).
fn encode_button(ui: &mut egui::Ui, model: &AppModel) -> bool {
    let enabled = can_encode(model);
    let mut b = egui::Button::new("Encode now");
    if enabled {
        b = b.fill(ui.visuals().selection.bg_fill);
    }
    let r = ui.add_enabled(enabled, b);
    if model.preview.stopped() {
        return r.on_disabled_hover_text(ENCODE_WAITS).clicked();
    }
    r.clicked()
}

fn can_encode(model: &AppModel) -> bool {
    if !model.gpu_available || model.preview.stopped() {
        return false;
    }
    let encoding = matches!(model.preview.encoded, EncodedState::Encoding { .. });
    let job = model
        .expanded
        .as_deref()
        .and_then(|k| model.item(k))
        .is_some_and(|i| i.kind != ItemKind::Dds && i.job.is_some());
    job && !encoding && matches!(model.preview.source, SourceState::Ready(_))
}

/// `room`: what the readout can reserve. Returns the height it took.
fn notes(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    info: &Info,
    gpu: &GpuStatus,
    readout: Option<&[String]>,
    room: f32,
) -> f32 {
    if model.view.heatmap && info.heatmap_possible() {
        let updating = model.heatmap_updating();
        legend(
            ui,
            &mut model.view.full_scale,
            "Heatmap |Δ| Source vs Encoded",
            updating,
        );
    }
    // A fixed height (the five lines of a normal map), so the viewports do not move as the pointer enters them;
    // otherwise a pointer near their bottom edge would flip the strip on and off every frame. Less where the notes have
    // no room for it: they then fill all they get, with or without a readout, so nothing moves either.
    let readout = ui.scope(|ui| {
        let line = ui.text_style_height(&egui::TextStyle::Small) + ui.spacing().item_spacing.y;
        ui.set_min_height((5.0 * line).min(room).max(0.0));
        match readout {
            Some(lines) => {
                for l in lines {
                    // One line each (cut, not wrapped), so the height stays put.
                    ui.add(egui::Label::new(RichText::new(l).monospace().small()).truncate());
                }
            }
            None => {
                ui.label(RichText::new("Point at the picture for the texel readout").small());
            }
        }
    });
    let readout = readout.response.rect.height();
    let mut lines: Vec<String> = vec![];
    lines.extend(skipped_note(&info.dims, info.first));
    if let Some(UploadPath::CpuDecoded(why) | UploadPath::Skipped(why)) = gpu.encoded {
        if !why.is_empty() {
            lines.push(why.to_string());
        }
    }
    if let Some(notice) = &model.preview.notice {
        lines.extend(notice.lines().map(str::to_string));
    }
    for line in lines {
        ui.label(RichText::new(line).small());
    }
    let Some(out) = &info.shown else {
        return readout;
    };
    if out.result.rdo_skipped {
        ui.label(RichText::new(RDO_SKIPPED).small());
    }
    ui.horizontal_wrapped(|ui| {
        for (name, value) in readouts(out, model.view.mip).lines {
            ui.label(RichText::new(name).weak());
            ui.label(value);
            ui.add_space(8.0);
        }
    });
    readout
}

/// The heatmap's colour bar from 0 to the full scale, with ticks, and the full-scale slider (log, 0.005 to 0.5).
fn legend(ui: &mut egui::Ui, full_scale: &mut f32, label: &str, updating: bool) {
    const STEPS: usize = 32;
    // A slider doesn't wrap by itself.
    let wide = ui.available_width() >= 540.0;
    ui.horizontal_wrapped(|ui| {
        if updating {
            ui.label(RichText::new(format!("{label} updating…")).small());
        } else {
            ui.label(RichText::new(label).small());
        }
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.max_rect().width().min(160.0), 22.0),
            Sense::hover(),
        );
        let bar = Rect::from_min_size(rect.min, egui::vec2(rect.width(), 10.0));
        let w = bar.width() / STEPS as f32;
        for i in 0..STEPS {
            let [r, g, b] = view::ramp((i as f32 + 0.5) / STEPS as f32);
            let cell = Rect::from_min_size(
                egui::pos2(bar.min.x + w * i as f32, bar.min.y),
                egui::vec2(w + 0.5, bar.height()),
            );
            ui.painter()
                .rect_filled(cell, 0.0, Color32::from_rgb(r, g, b));
        }
        let text = ui.visuals().text_color();
        for (f, align) in [
            (0.0, egui::Align2::LEFT_TOP),
            (0.5, egui::Align2::CENTER_TOP),
            (1.0, egui::Align2::RIGHT_TOP),
        ] {
            let x = bar.min.x + bar.width() * f;
            ui.painter().vline(
                x,
                bar.bottom()..=bar.bottom() + 3.0,
                egui::Stroke::new(1.0, text),
            );
            ui.painter().text(
                egui::pos2(x, bar.bottom() + 2.0),
                align,
                format!("{:.3}", *full_scale * f),
                egui::FontId::proportional(9.0),
                text,
            );
        }
        if wide {
            full_scale_slider(ui, full_scale);
        }
    });
    if !wide {
        ui.horizontal(|ui| full_scale_slider(ui, full_scale));
    }
}

fn full_scale_slider(ui: &mut egui::Ui, full_scale: &mut f32) {
    // The number and the text stand beside the rail.
    ui.spacing_mut().slider_width = (ui.available_width() - 120.0).clamp(20.0, 100.0);
    let (lo, hi) = view::FULL_SCALE_RANGE;
    ui.add(
        egui::Slider::new(full_scale, lo..=hi)
            .logarithmic(true)
            .max_decimals(3)
            .text("full scale"),
    )
    .on_hover_text("The difference drawn white; 0.1 is about 25 codes of 255");
}

/// Draws the two viewports and handles their input. True when the preview should collapse (a double-click).
#[allow(
    clippy::too_many_arguments,
    reason = "the Ui and the model it edits, the item info and GPU status it reads, the pane rect and the frame's requests, the preview state and the item key; each comes from a different owner per frame, so a struct would be built per frame only to be taken apart here"
)]
fn viewports(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    info: &Info,
    gpu: &GpuStatus,
    rect: Rect,
    requests: Requests,
    state: &mut PreviewUi,
    key: &str,
) -> bool {
    // Whole screen pixels: egui rounds the viewport to them, and a picture stretched to it would not be 1:1.
    let ppp = ui.pixels_per_point();
    let whole = |v: egui::Vec2| (v * ppp + egui::Vec2::splat(0.01)).floor() / ppp;
    let rect = Rect::from_min_max(
        ((rect.min.to_vec2() * ppp - egui::Vec2::splat(0.01)).ceil() / ppp).to_pos2(),
        whole(rect.max.to_vec2()).to_pos2(),
    );
    let gap = (GAP * ppp).round() / ppp;
    let half = whole((rect.size() - egui::Vec2::splat(gap)) / 2.0).max(egui::Vec2::splat(1.0));
    let (pane, step) = if half.x >= PANE_MIN || half.y < PANE_LOW {
        (
            egui::vec2(half.x, rect.height()),
            egui::vec2(half.x + gap, 0.0),
        )
    } else {
        (
            egui::vec2(rect.width(), half.y),
            egui::vec2(0.0, half.y + gap),
        )
    };
    let left = Rect::from_min_size(rect.min, pane);
    let right = left.translate(step);
    let responses = [
        ui.allocate_rect(left, Sense::click_and_drag()),
        ui.allocate_rect(right, Sense::click_and_drag()),
    ];

    let size = [left.width(), left.height()];
    let mip = model.view.mip;
    let mip_size = info.size_of(mip);
    if info.known() {
        let touched = state
            .fit_view
            .is_some_and(|v| v != (model.view.zoom, model.view.center));
        if fit_due(
            state.fitted_for.as_ref(),
            key,
            info.cross,
            requests.fit,
            touched,
        ) {
            model
                .view
                .fit_tiled(size, mip_size, model.view.tile && !info.cube_item);
            state.fitted_for = Some((key.to_string(), info.cross));
            state.fit_view = Some((model.view.zoom, model.view.center));
        } else {
            // A cross that arrived over the user's own zoom or pan is not fitted over it, and not asked again.
            if let Some(f) = state.fitted_for.as_mut().filter(|_| info.cross) {
                f.1 = true;
            }
            if requests.one_to_one {
                model.view.one_to_one(ppp);
            }
        }
        interact(ui, &mut model.view, &responses, size, mip_size);
    }
    let mut encode = false;
    let mut face_pick = None;
    let left_draw = draw_source_pane(ui, model, info, gpu, left, size, &mut face_pick);
    let right_draw = draw_encoded_pane(ui, model, info, gpu, right, size, &mut encode);
    if let Some(face) = face_pick {
        model.set_source_face(face);
    }
    // The cursor as a fraction of the pane it is over: both panes share it.
    let hover = responses
        .iter()
        .find_map(|r| r.hover_pos().map(|p| (r.rect.min, p)))
        // No texel readout on a cube: the cross and the source side (a face, or the input image) do not share texels (Note DT17).
        .filter(|_| info.known() && !info.cross)
        .map(|(min, p)| view::pane_fraction([p.x, p.y], [min.x, min.y], size));
    let readout = hover.and_then(|s| {
        let t = masked(&model.view, info).texel_at(size, mip_size, s)?;
        Some(model.preview_texel(mip, t).lines())
    });
    if readout != state.readout {
        state.readout = readout;
        ui.ctx().request_repaint();
    }
    if let (true, Some(s)) = (model.view.lens && !info.cube_item, hover) {
        let (uv_offset, uv_scale) = masked(&model.view, info).lens_uv(size, mip_size, s);
        for (pane, drawn) in [(left, left_draw), (right, right_draw)] {
            let centre = pane.min + egui::vec2(s[0] * size[0], s[1] * size[1]);
            lens(ui, centre, pane, drawn, uv_offset, uv_scale);
        }
    }
    if encode {
        model.encode_now();
    }
    responses.iter().any(|r| r.double_clicked())
}

/// The magnifier in one pane: the pane's own slot drawn again at `centre` through the lens uv rect (a circle,
/// nearest sampling; its own uniform block), clipped to the pane, with a rim and a centre crosshair.
fn lens(
    ui: &mut egui::Ui,
    centre: egui::Pos2,
    visible: Rect,
    drawn: Option<(Slot, Params)>,
    uv_offset: [f32; 2],
    uv_scale: [f32; 2],
) {
    let Some((slot, params)) = drawn else {
        return;
    };
    let r = Rect::from_center_size(centre, egui::Vec2::splat(view::LENS_PX));
    let params = Params {
        uv_offset,
        uv_scale,
        lens: 1,
        ..params
    };
    let clip = visible.intersect(ui.clip_rect());
    let painter = ui.painter().with_clip_rect(clip);
    painter.circle_filled(centre, view::LENS_PX / 2.0, PANE_BG);
    // The lens's own rect, clipped to the pane.
    ui.scope(|ui| {
        ui.set_clip_rect(clip);
        render::paint(ui, r, slot, params);
    });
    let stroke = egui::Stroke::new(1.0, Color32::from_gray(220));
    painter.circle_stroke(
        centre,
        view::LENS_PX / 2.0,
        egui::Stroke::new(1.5, Color32::from_gray(200)),
    );
    let arm = 6.0;
    painter.hline(centre.x - arm..=centre.x + arm, centre.y, stroke);
    painter.vline(centre.x, centre.y - arm..=centre.y + arm, stroke);
}

/// Scroll or pinch zooms about the pointer; dragging pans. Both viewports share the one view.
fn interact(
    ui: &egui::Ui,
    view: &mut ViewState,
    responses: &[egui::Response],
    size: [f32; 2],
    mip_size: (u32, u32),
) {
    for r in responses {
        if r.dragged_by(egui::PointerButton::Primary) {
            let d = r.drag_delta();
            view.pan_pixels([d.x, d.y], mip_size);
        }
        if !r.hovered() {
            continue;
        }
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
        let factor = pinch * (scroll * 0.002).exp();
        let Some(p) = r.hover_pos().filter(|_| (factor - 1.0).abs() > 1e-4) else {
            continue;
        };
        let min = r.rect.min;
        let s = view::pane_fraction(
            [p.x, p.y],
            [min.x, min.y],
            [r.rect.width(), r.rect.height()],
        );
        let cursor_uv = view.uv_at(size, mip_size, s);
        view.zoom_at(factor, cursor_uv);
    }
}

/// The params of a pane showing a response whose display mode is `display` (Note NC6).
fn params_for(
    view: &ViewState,
    size: [f32; 2],
    mip_size: (u32, u32),
    mip_in_texture: usize,
    display: Option<HdrDisplay>,
) -> Params {
    let (uv_offset, uv_scale) = view.uv_rect(size, mip_size);
    Params {
        uv_offset,
        uv_scale,
        mip: mip_in_texture as f32,
        channel: view.channel.shader_id(),
        view_linear: 0,
        display: render::DISPLAY_CODES,
        exposure: view::exposure_factor(view.exposure),
        tile: view.tile as u32,
        lens: 0,
        part: render::WHOLE,
    }
    .with_display(display, view.view_linear)
}

/// Draws a slot into `viewport`, clipped to it.
fn paint_clipped(ui: &mut egui::Ui, viewport: Rect, slot: Slot, params: Params) {
    ui.scope(|ui| {
        ui.set_clip_rect(viewport.intersect(ui.clip_rect()));
        render::paint(ui, viewport, slot, params);
    });
}

/// The screen rect of the picture (uv `[0, 1]²`, or `[-1, 2)²` with Tile 3×3, as the shader shows it) and that uv rect.
pub fn picture_rects(
    view: &ViewState,
    viewport: Rect,
    size: [f32; 2],
    mip_size: (u32, u32),
) -> (Rect, Rect) {
    let (lo, hi) = if view.tile { (-1.0, 2.0) } else { (0.0, 1.0) };
    let (offset, scale) = view.uv_rect(size, mip_size);
    let at = |u: f32, i: usize| viewport.min[i] + (u - offset[i]) / scale[i] * size[i];
    (
        Rect::from_min_max(
            egui::pos2(at(lo, 0), at(lo, 1)),
            egui::pos2(at(hi, 0), at(hi, 1)),
        ),
        Rect::from_min_max(egui::pos2(lo, lo), egui::pos2(hi, hi)),
    )
}

fn draw_source_pane(
    ui: &mut egui::Ui,
    model: &AppModel,
    info: &Info,
    gpu: &GpuStatus,
    viewport: Rect,
    size: [f32; 2],
    face_pick: &mut Option<usize>,
) -> Option<(Slot, Params)> {
    ui.painter().rect_filled(viewport, 0.0, PANE_BG);
    let text = match &model.preview.source {
        SourceState::Loading => Some("Loading source…".to_string()),
        SourceState::Failed(e) => Some(e.clone()),
        SourceState::Ready(_) if !info.has_source => Some("No source image".to_string()),
        SourceState::Ready(_) if !gpu.renderer => Some("No GPU preview".to_string()),
        SourceState::Ready(_) if !gpu.source => {
            Some("This source is too large for this GPU".to_string())
        }
        SourceState::Ready(_) => None,
    };
    let mut drawn = None;
    if let (None, SourceState::Ready(s)) = (&text, &model.preview.source) {
        let mip = model.view.mip;
        // Beside a cross the source side keeps its own size: the face, or for a single-image cube the input image,
        // whose chain has its own mips (counted from the encoded result's first one).
        let single = info.cube_item && !info.six_files;
        let (own, in_texture) = match s.levels.get(mip.saturating_sub(info.first)) {
            Some(l) if single => ((l.width, l.height), mip.saturating_sub(info.first)),
            _ if single => (info.face_of(mip), s.levels.len().saturating_sub(1)),
            _ => (info.face_of(mip), mip.saturating_sub(s.first_level)),
        };
        // The source read's own mode: it may be newer or older than the encoded result's (Note NC6).
        let params = params_for(&masked(&model.view, info), size, own, in_texture, s.display);
        paint_clipped(ui, viewport, Slot::Source, params);
        drawn = Some((Slot::Source, params));
    }
    pane_overlay(ui, viewport, "Source", None, text.as_deref(), false);
    if info.six_files && text.is_none() {
        *face_pick = face_selector(ui, viewport, model.view.source_face);
    }
    drawn
}

/// The source pane's face selector for a six-file cube: six small buttons, +X to -Z, at the pane's top right, or a list
/// where they don't fit in the pane. The face shown is the processed one, the image of that face's cell in the cross
/// (Note DT20).
fn face_selector(ui: &mut egui::Ui, visible: Rect, current: usize) -> Option<usize> {
    let w = 26.0;
    let x = (visible.max.x - 6.0 * (w + 2.0) - 6.0).max(visible.min.x + TITLE_ROOM);
    // In a narrow pane the row wraps to more lines.
    let width = visible.max.x - 6.0 - x;
    let per_row = (width / (w + 2.0)).floor();
    let height = 20.0 * (6.0 / per_row).ceil();
    if per_row < 1.0 || 4.0 + height > visible.height() {
        return face_list(ui, visible, current);
    }
    let rect = Rect::from_min_size(
        egui::pos2(x, visible.min.y + 4.0),
        egui::vec2(width, height),
    );
    let mut pick = None;
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(UiLayout::left_to_right(Align::Center).with_main_wrap(true)),
        |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
            for (i, label) in FACE_LABELS.iter().enumerate() {
                let short: String = label.chars().take(2).collect();
                let r = ui
                    .add_sized(
                        [w, 18.0],
                        egui::Button::selectable(current == i, RichText::new(short).small()),
                    )
                    .on_hover_text(format!("Show the {label} face of the source"));
                let name = format!("Source face {label}");
                let on = current == i;
                r.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, r.enabled(), on, &name)
                });
                if r.clicked() {
                    pick = Some(i);
                }
            }
        },
    );
    pick
}

/// [`face_selector`] as a list: beside the pane's title, or under it in a pane too narrow for both.
fn face_list(ui: &mut egui::Ui, visible: Rect, current: usize) -> Option<usize> {
    let beside = visible.width() >= TITLE_ROOM + 60.0;
    let at = if beside {
        egui::vec2(TITLE_ROOM, 4.0)
    } else {
        egui::vec2(4.0, 22.0)
    };
    let rect = Rect::from_min_max(
        visible.min + at,
        egui::pos2(visible.max.x - 4.0, visible.min.y + at.y + 20.0),
    );
    let mut face = current;
    ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        ui.spacing_mut().interact_size.y = 18.0;
        let short: String = FACE_LABELS[current].chars().take(2).collect();
        let r = egui::ComboBox::from_id_salt("source-face")
            .width(rect.width())
            .truncate()
            .selected_text(RichText::new(short).small())
            .show_ui_036(ui, |ui| {
                for (i, label) in FACE_LABELS.iter().enumerate() {
                    ui.selectable_value(&mut face, i, *label);
                }
            })
            .response;
        super::name_input(r, "Source face").on_hover_text("The face of the source shown");
    });
    (face != current).then_some(face)
}

/// The face names at each cell's top-left of the cross drawn in `pic`; left out once a cell is too small to hold one.
fn face_labels(ui: &egui::Ui, pic: Rect, visible: Rect) {
    let cell = egui::vec2(pic.width() / 4.0, pic.height() / 3.0);
    if cell.x < 48.0 {
        return;
    }
    let painter = ui
        .painter()
        .with_clip_rect(visible.intersect(ui.clip_rect()));
    for (text, &(col, row)) in FACE_LABELS.iter().zip(&HCROSS) {
        let pos =
            pic.min + egui::vec2(col as f32 * cell.x, row as f32 * cell.y) + egui::vec2(3.0, 3.0);
        let galley = painter.layout_no_wrap(
            text.to_string(),
            egui::FontId::proportional(11.0),
            Color32::from_gray(235),
        );
        painter.rect_filled(
            Rect::from_min_size(pos, galley.size()).expand(2.0),
            2.0,
            Color32::from_black_alpha(150),
        );
        painter.galley(pos, galley, Color32::from_gray(235));
    }
}

fn draw_encoded_pane(
    ui: &mut egui::Ui,
    model: &AppModel,
    info: &Info,
    gpu: &GpuStatus,
    viewport: Rect,
    size: [f32; 2],
    encode: &mut bool,
) -> Option<(Slot, Params)> {
    ui.painter().rect_filled(viewport, 0.0, PANE_BG);
    let heat = heat_drawn(model, info, gpu);
    let (badge, text, offer_encode) = match &model.preview.encoded {
        // A blocked item has no encode to offer: its reason shows here too (an odd-sized cube face says so).
        EncodedState::NotEncoded => match &model.preview.source {
            SourceState::Failed(e) => (None, Some(e.clone()), false),
            _ => (None, Some("Not encoded".to_string()), true),
        },
        EncodedState::Encoding { previous } => match previous {
            Some(_) => (Some("encoding…"), None, false),
            None => (None, Some("encoding…".to_string()), false),
        },
        EncodedState::Stale(_) => (Some("stale"), None, false),
        EncodedState::Done(_) => (None, None, false),
        EncodedState::Failed(e) => (None, Some(e.clone()), false),
    };
    let uploaded = matches!(
        gpu.encoded,
        Some(UploadPath::Bc | UploadPath::CpuDecoded(_))
    );
    let mut text = text;
    let mut offer_encode = offer_encode;
    if !model.gpu_available {
        text = Some(NO_GPU.to_string());
        offer_encode = false;
    }
    if text.is_none() && info.shown.is_some() {
        if !gpu.renderer {
            text = Some("No GPU preview".to_string());
        } else if !uploaded && !heat {
            text = Some("No preview of this result".to_string());
        }
    }
    let mut drawn = None;
    if gpu.renderer && info.shown.is_some() {
        let mip = model.view.mip;
        if heat {
            let mut params =
                params_for(&masked(&model.view, info), size, info.size_of(mip), 0, None);
            params.channel = 0;
            params.view_linear = 0;
            paint_clipped(ui, viewport, Slot::Heatmap, params);
            drawn = Some((Slot::Heatmap, params));
        } else if let (true, Some(out)) = (uploaded, &info.shown) {
            let first = out.result.source.first_level;
            // The result's own mode, kept while it is stale (Note NC6).
            let params = params_for(
                &masked(&model.view, info),
                size,
                info.size_of(mip),
                mip.saturating_sub(first),
                out.result.display,
            );
            paint_clipped(ui, viewport, Slot::Encoded, params);
            drawn = Some((Slot::Encoded, params));
            if info.cross && model.view.face_labels {
                let (pic, _) = picture_rects(
                    &masked(&model.view, info),
                    viewport,
                    size,
                    info.size_of(mip),
                );
                face_labels(ui, pic, viewport);
            }
        }
    }
    if drawn.is_some() && matches!(model.preview.encoded, EncodedState::Encoding { .. }) {
        ui.painter()
            .rect_filled(viewport, 0.0, Color32::from_black_alpha(128));
    }
    let title = if heat { "Difference" } else { "Encoded" };
    let button = offer_encode && can_encode(model);
    if pane_overlay(ui, viewport, title, badge, text.as_deref(), button) {
        *encode = true;
    }
    drawn
}

/// The pane's title and badge in its corner and, when there is nothing to draw, a centred message (with an
/// **Encode now** button when asked). True when that button was pressed.
fn pane_overlay(
    ui: &mut egui::Ui,
    visible: Rect,
    title: &str,
    badge: Option<&str>,
    message: Option<&str>,
    button: bool,
) -> bool {
    let corner = Rect::from_min_size(
        visible.min + egui::vec2(6.0, 4.0),
        egui::vec2(visible.width(), 20.0),
    );
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(corner)
            .layout(UiLayout::left_to_right(Align::Center)),
        |ui| {
            ui.label(RichText::new(title).small().strong());
            if let Some(b) = badge {
                ui.label(
                    RichText::new(b)
                        .small()
                        .color(super::columns::AMBER)
                        .background_color(Color32::from_black_alpha(120)),
                );
            }
        },
    );
    let mut pressed = false;
    if message.is_some() || button {
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(visible.shrink(12.0))
                .layout(UiLayout::top_down(Align::Center)),
            |ui| {
                ui.add_space(visible.height() * 0.35);
                if let Some(m) = message {
                    ui.label(m);
                }
                if button {
                    pressed = ui.button("Encode now").clicked();
                }
            },
        );
    }
    pressed
}

/// The x of each mip's stop along a slider whose widget spans `left..=right` (the handle's travel is inset by
/// its radius, about two fifths of the slider's height; `radius`).
fn tick_xs(left: f32, right: f32, radius: f32, count: usize) -> Vec<f32> {
    let (a, b) = (left + radius, right - radius);
    match count {
        0 => vec![],
        1 => vec![(a + b) / 2.0],
        n => (0..n)
            .map(|i| a + (b - a) * i as f32 / (n - 1) as f32)
            .collect(),
    }
}

/// A short tick under the slider's track for each mip, the current one drawn longer and in the accent colour.
fn paint_ticks(ui: &egui::Ui, rect: Rect, first: usize, end: usize, current: usize) {
    let radius = rect.height() / 2.5;
    let weak = ui.visuals().weak_text_color();
    let accent = ui.visuals().selection.bg_fill;
    for (i, x) in tick_xs(rect.left(), rect.right(), radius, end - first)
        .into_iter()
        .enumerate()
    {
        let is_current = first + i == current;
        let (len, stroke) = if is_current {
            (5.0, egui::Stroke::new(2.0, accent))
        } else {
            (3.0, egui::Stroke::new(1.0, weak))
        };
        let y = rect.bottom();
        ui.painter()
            .line_segment([egui::pos2(x, y - len), egui::pos2(x, y)], stroke);
    }
}

/// Whether the view fits now: a new texture, the Fit button, or a cube whose cross has arrived since it was fitted
/// (the face and the cross differ in size), unless the user has zoomed or panned since the last fit (`touched`;
/// Note NW13). One string compare a frame.
fn fit_due(
    fitted: Option<&(String, bool)>,
    key: &str,
    cross: bool,
    requested: bool,
    touched: bool,
) -> bool {
    requested || fitted.is_none_or(|(k, for_cross)| k != key || (cross && !for_cross && !touched))
}

#[cfg(test)]
mod tests {
    use super::{fit_due, tick_xs};

    #[test]
    fn a_cube_refits_when_its_cross_arrives() {
        let seen = |cross| Some(("k".to_string(), cross));
        assert!(
            fit_due(seen(false).as_ref(), "k", true, false, false),
            "a cross arrived over an untouched view"
        );
        assert!(
            !fit_due(seen(false).as_ref(), "k", true, false, true),
            "a cross does not fit over the user's zoom or pan"
        );
        assert!(
            !fit_due(seen(true).as_ref(), "k", true, false, false),
            "fitted for it"
        );
        assert!(
            !fit_due(seen(false).as_ref(), "k", false, false, false),
            "no cross yet"
        );
        assert!(
            fit_due(seen(true).as_ref(), "other", true, false, true),
            "a new key fits whatever the old view was"
        );
        assert!(
            fit_due(None, "k", false, false, false),
            "nothing fitted yet"
        );
        assert!(
            fit_due(seen(true).as_ref(), "k", true, true, true),
            "Fit pressed"
        );
    }

    #[test]
    fn ticks_are_evenly_spaced_between_the_handle_ends() {
        let xs = tick_xs(0.0, 100.0, 10.0, 5);
        assert_eq!(xs, vec![10.0, 30.0, 50.0, 70.0, 90.0]);
        assert_eq!(tick_xs(0.0, 100.0, 10.0, 2), vec![10.0, 90.0]);
        assert_eq!(tick_xs(0.0, 100.0, 10.0, 1), vec![50.0]);
        assert!(tick_xs(0.0, 100.0, 10.0, 0).is_empty());
    }
}
