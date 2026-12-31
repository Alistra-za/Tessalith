//! The 3D panel of the Meshes view (plan B Task B8): draws `Viewport3d`, turns drag / scroll / double-click into
//! orbit changes and uploads a new frame into an egui texture when its id changes (P0 CPU path).
use crate::model::code_text::counted;
use crate::model::meshes::LE_WARNING;
use crate::model::picker::{self, PickerPurpose};
use crate::model::viewport3d::{
    off_line, BgMode, Clock, Look, V3State, Viewport3d, DEFERRED_LABEL, FEATURES_LABEL, FRAME_LABEL,
};
use eframe::egui;
use render3d::ShapeStatus;

/// A missing texture's colour, as the frame shows it (AU3).
const MAGENTA: egui::Color32 = egui::Color32::from_rgb(255, 0, 255);
/// `MAGENTA` as text on the light window: 2.9:1 as it is, 6.6:1 like this (Note KH1).
const MAGENTA_LIGHT: egui::Color32 = egui::Color32::from_rgb(160, 0, 160);
/// The tallest the problem list above the frame gets; it scrolls past that.
const PROBLEMS_MAX: f32 = 100.0;
/// The View menu's width.
const LOOK_WIDTH: f32 = 520.0;
pub const MAX_LISTED: usize = 50;

/// Copy image's clipboard: egui-winit applies the command, so this is always `Ok`. An image the OS refuses is not
/// shown to the user, and no logger is installed to keep the error (Note NX2).
fn clipboard(ctx: &egui::Context) -> impl FnOnce(usize, usize, &[u8]) -> Result<(), String> + '_ {
    |w, h, rgba| {
        ctx.copy_image(egui::ColorImage::from_rgba_unmultiplied([w, h], rgba));
        Ok(())
    }
}

/// The 3D panel's keys (`ui::actions` area View3d): Home recentres, V cycles the debug view, Ctrl+Shift+C copies.
/// Not while a text field, a dialog or a popup has them.
fn keys(ctx: &egui::Context, v: &mut Viewport3d) {
    let blocked = ctx.egui_wants_keyboard_input()
        || egui::Popup::is_any_open(ctx)
        || ctx.memory(|m| m.top_modal_layer().is_some());
    if blocked {
        return;
    }
    let pressed = |id: &str| {
        let keys = super::actions::action(id).map_or(&[][..], |a| a.keys);
        ctx.input_mut(|i| keys.iter().any(|s| i.consume_key(s.mods, s.key)))
    };
    // The modifier key first: egui ignores an extra Shift when it matches a plain key.
    if pressed("3d-copy") {
        v.copy_image(clipboard(ctx));
    }
    if pressed("3d-reset") {
        v.orbit.reset();
    }
    if pressed("3d-debug") {
        let next = v.debug().next(&v.offered());
        v.set_debug(next);
    }
}

/// The Meshes view's 3D panel (AG132): one toolbar line and the warnings above, the frame in all the height left,
/// and the collapsed Details footer under it. The set preview composes the same parts (`ui::set_preview`). Returns the
/// frame's response (None for an LE mesh, which draws none), for the Meshes view's right-click menu (Note GH9).
pub fn show(ui: &mut egui::Ui, v: &mut Viewport3d) -> Option<egui::Response> {
    prelude(ui.ctx(), v);
    super::panel_ids::top(ui, "meshes-3d-bar")
        .frame(egui::Frame::new())
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| toolbar(ui, v));
            warnings(ui, v);
        });
    super::panel_ids::bottom(ui, "meshes-3d-details")
        .frame(egui::Frame::new())
        .resizable(false)
        .show(ui, |ui| {
            details_footer(ui, MESHES_DETAILS, |ui| details(ui, v))
        });
    let resp = (!le_mesh(v)).then(|| image(ui, v));
    if v.busy() || v.clock.is_some_and(|c| c.playing) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
    }
    resp
}

/// The animation controls of the NIF edit preview (v2 B3): Play or Pause, Loop, Speed and the Time slider.
pub fn clock_controls(ui: &mut egui::Ui, v: &mut Viewport3d) {
    let Some(c) = v.clock.as_mut() else { return };
    // Two rows, the first wrapped: at 1100 px the centre column is about 150 px wide (rule 3.1).
    ui.horizontal_wrapped(|ui| {
        let (label, hover) = if c.playing {
            ("Pause", "Pause the animation")
        } else {
            (
                "Play",
                "Play the moving parts, the shader and alpha controllers and the particles",
            )
        };
        if ui.button(label).on_hover_text(hover).clicked() {
            if c.playing {
                c.playing = false;
            } else {
                c.play();
            }
        }
        ui.checkbox(&mut c.looping, "Loop")
            .on_hover_text("Start again at the end");
        let speed = ui.label("Speed");
        let mut rate = c.rate;
        let (r, typed) = super::number_input::add_box(
            ui,
            egui::DragValue::new(&mut rate)
                .range(Clock::RATE_RANGE.0..=Clock::RATE_RANGE.1)
                .speed(0.01)
                .suffix("×")
                .custom_parser(super::number_input::parse_number)
                .update_while_editing(false),
        );
        r.labelled_by(speed.id)
            .on_hover_text("Playback speed; 1× is game speed");
        if typed {
            c.rate = rate;
        }
    });
    ui.horizontal(|ui| {
        // egui drops typed text when the value moves, and a playing clock moves it: the box holds its value while it
        // is typed in. In hundredths, as shown, so that leaving it untyped is no scrub.
        let held = ui.scope_id().with("time-held");
        let now = ((c.t * 100.0).round() / 100.0).clamp(c.range.0, c.range.1);
        let shown = ui.data(|d| d.get_temp::<f32>(held)).unwrap_or(now);
        let mut t = shown;
        // 110: room for the value box and the "Time" text.
        ui.spacing_mut().slider_width = (ui.available_width() - 110.0).max(24.0);
        let (r, typed) = super::number_input::add_box(
            ui,
            egui::Slider::new(&mut t, c.range.0..=c.range.1)
                .fixed_decimals(2)
                .suffix(" s")
                .text("Time")
                .custom_parser(super::number_input::parse_number)
                .update_while_editing(false),
        );
        // `lost_focus` holds for the two passes in which egui reads the text.
        let typing = r.has_focus() && ui.ctx().text_edit_focused();
        // Read outside data_mut: both take the context's lock.
        let keep = typing || r.lost_focus();
        ui.data_mut(|d| {
            if keep {
                d.insert_temp(held, if typed { t } else { shown });
            } else {
                d.remove::<f32>(held);
            }
        });
        // egui calls reading the box's own text back a change.
        if typed && t != shown {
            c.scrub(t);
        }
    });
}

/// The panel's keys: first, before the panel's widgets.
pub fn prelude(ctx: &egui::Context, v: &mut Viewport3d) {
    keys(ctx, v);
}

/// The toolbar's 3D part, on the caller's line: View ▾ (debug views, background, lights, Reset view), Copy image
/// and the render status.
pub fn toolbar(ui: &mut egui::Ui, v: &mut Viewport3d) {
    // The View menu holds sliders, a hex box and the colour popup: it keeps its own open state, so the popup does
    // not close it (Note GK).
    super::columns::combo_menu(ui, "viewport3d-view", VIEW_MENU, |ui| look_controls(ui, v))
        .on_hover_text(
            "Debug view, background, lights, deferred, effects, collision and Reset view",
        );
    let copy = ui
        .add_enabled(v.frame.is_some(), egui::Button::new("Copy image"))
        .on_hover_text(format!(
            "Copy the 3D view to the clipboard ({})",
            super::actions::keys_text("3d-copy")
        ))
        .on_disabled_hover_text("Nothing rendered yet");
    if copy.clicked() {
        v.copy_image(clipboard(ui.ctx()));
    }
    if let Some(s) = &v.status {
        ui.weak(s);
    }
    if v.show_spinner(std::time::Instant::now()) {
        super::name_input(ui.spinner(), "Working");
    }
}

/// The View menu's button.
pub const VIEW_MENU: &str = "View ▾";

/// What needs attention, kept above the frame (never in Details): the notice, a failed preview,
/// an LE mesh, render and compile errors, failed shaders and missing textures.
pub fn warnings(ui: &mut egui::Ui, v: &mut Viewport3d) {
    for notice in [&mut v.notice, &mut v.profile_notice] {
        if let Some(n) = notice.as_deref() {
            let dismiss = ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, n);
                ui.small_button("Dismiss").clicked()
            });
            if dismiss.inner {
                *notice = None;
            }
        }
    }
    match v.state.clone() {
        V3State::Error(e) => {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        V3State::Ready | V3State::Rendering => {}
    }
    if le_mesh(v) {
        ui.colored_label(ui.visuals().warn_fg_color, LE_WARNING);
    }
    problems(ui, v);
}

/// An LE mesh is not drawn (its warning says why).
pub fn le_mesh(v: &Viewport3d) -> bool {
    v.report.as_ref().is_some_and(|r| r.le_mesh)
}

/// The Details footer's 3D part: the Community Shaders toggle, what is off in the preview, the adapter and the
/// renderer's notes.
pub fn details(ui: &mut egui::Ui, v: &mut Viewport3d) {
    let mut on = v.features_on;
    if ui.checkbox(&mut on, FEATURES_LABEL).changed() {
        v.set_features(on);
    }
    footer(ui, v);
    if let Some(r) = v.report.as_ref().filter(|r| !r.warnings.is_empty()) {
        egui::CollapsingHeader::new(counted(r.warnings.len(), "note", "notes"))
            .id_salt("viewport3d-warnings")
            .show(ui, |ui| {
                for w in r.warnings.iter().take(MAX_LISTED) {
                    ui.weak(w);
                }
            });
    }
}

/// The Meshes view's and the set preview's Details footers: their open state is remembered in `gui.toml` (AG132).
pub const MESHES_DETAILS: &str = "meshes-3d-details";
pub const SET_DETAILS: &str = "set-3d-details";

/// A "Details" section, collapsed until opened; its state is kept in egui memory under `id` (and saved with the
/// layout).
pub fn details_footer(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    let key = egui::Id::unique(id);
    let open = details_open(ui.ctx(), id);
    let r = egui::CollapsingHeader::new("Details")
        .id_salt(key)
        .open(Some(open))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(key.with("scroll"))
                .max_height(DETAILS_MAX)
                .show(ui, add);
        });
    if r.header_response.clicked() {
        set_details_open(ui.ctx(), id, !open);
    }
}

/// The tallest an open Details footer gets; it scrolls past that.
const DETAILS_MAX: f32 = 220.0;

/// Whether the Details footer `id` is open (closed until the user opens it).
pub fn details_open(ctx: &egui::Context, id: &str) -> bool {
    ctx.data_mut(|d| d.get_persisted::<bool>(egui::Id::unique(id).with("open")))
        .unwrap_or(false)
}

pub fn set_details_open(ctx: &egui::Context, id: &str, open: bool) {
    ctx.data_mut(|d| d.insert_persisted(egui::Id::unique(id).with("open"), open));
}

/// The "View" section: debug view, background and lights. A look change only re-renders (the model sends a new
/// `Render`).
fn look_controls(ui: &mut egui::Ui, v: &mut Viewport3d) {
    ui.set_max_width(LOOK_WIDTH);
    ui.vertical(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Debug view");
                let mut d = v.debug();
                for o in v.offered() {
                    let r = ui.radio_value(&mut d, o, o.label());
                    if let Some(n) = v.stand_in(o) {
                        r.on_hover_text(format!("Some shapes show a stand-in: {n}"));
                    }
                }
                v.set_debug(d);
                ui.weak(format!("({})", super::actions::keys_text("3d-debug")));
            });
            let mut on = v.look.deferred;
            if ui
                .checkbox(&mut on, DEFERRED_LABEL)
                .on_hover_text("Opaque shapes draw through Community Shaders' deferred pass, as in game. Off: the faster forward path.")
                .changed()
            {
                v.set_deferred(on);
            }
            ui.checkbox(&mut v.look.effects, "Effects")
                .on_hover_text("Particles, and smoke, haze, glow and flame shapes");
            ui.checkbox(&mut v.look.collision, "Collision").on_hover_text(
                "What Havok has in the mesh. Blue stands still, orange follows its node, green is moved by physics, purple is a trigger",
            );
            let file = v.hdri_file().map(std::path::Path::to_path_buf);
            let picker = v.picker.clone();
            // A background choice made this frame: a chosen file still decoding then leaves the mode alone (Note IH2).
            let mut acted = false;
            let l = &mut v.look;
            ui.horizontal_wrapped(|ui| {
                ui.label("Background");
                acted |= ui.radio_value(&mut l.mode, BgMode::Solid, "Solid").clicked();
                acted |= ui
                    .radio_value(&mut l.mode, BgMode::Gradient, "Gradient")
                    .on_hover_text("Black fading to grey, with a floor that takes the shadows")
                    .clicked();
                // With no file known the radio asks for one, so it waits while a file dialog is open; the mode
                // switches when the file is good.
                let off = picker.off().filter(|_| file.is_none());
                let r = ui
                    .add_enabled(
                        off.is_none(),
                        egui::RadioButton::new(l.mode == BgMode::Hdri, "HDRI file…"),
                    )
                    .on_disabled_hover_text(off.unwrap_or_default());
                if r.clicked() {
                    acted = true;
                    if file.is_some() {
                        l.mode = BgMode::Hdri;
                    } else {
                        picker.request(
                            ui.ctx(),
                            PickerPurpose::HdriFile,
                            None,
                            picker::hdri_spec(None),
                        );
                    }
                }
                if let Some(p) = &file {
                    let name = p.file_name().map_or_else(
                        || p.display().to_string(),
                        |n| n.to_string_lossy().into_owned(),
                    );
                    ui.add(egui::Label::new(egui::RichText::new(name).weak()).truncate())
                        .on_hover_text(p.display().to_string());
                    let change = picker::button(ui, &picker, egui::Button::new("Change…"));
                    if change {
                        acted = true;
                        let start = p.parent().map(std::path::Path::to_path_buf);
                        picker.request(
                            ui.ctx(),
                            PickerPurpose::HdriFile,
                            None,
                            picker::hdri_spec(start),
                        );
                    }
                }
                if l.mode == BgMode::Solid {
                    // GUI suggestions item 2: one sRGB colour; the swatch's square and the hex box replace the grey slider.
                    let id = egui::Id::unique("viewport3d-bg");
                    let shown = l.bg.map(super::color::unit_to_u8);
                    if let Some(rgb) = super::color::color_field(ui, id, "Background", shown) {
                        l.bg = rgb.map(super::color::u8_to_unit);
                    }
                }
            });
            // One slider per row: wrapped on one line, a label could land beside the next slider (Note GK).
            ui.add(
                egui::Slider::new(&mut l.sun, Look::SUN_RANGE.0..=Look::SUN_RANGE.1)
                    .text("Sun brightness"),
            );
            ui.add(
                egui::Slider::new(&mut l.point, Look::POINT_RANGE.0..=Look::POINT_RANGE.1)
                    .text("Point light brightness"),
            );
            ui.add(
                egui::Slider::new(&mut l.radius, Look::RADIUS_RANGE.0..=Look::RADIUS_RANGE.1)
                    .logarithmic(true)
                    .text("Point light radius (x model size)"),
            );
            if ui
                .small_button("Reset view")
                .on_hover_text("Lights, background and camera back to the defaults")
                .clicked()
            {
                *l = Look {
                    deferred: l.deferred,
                    effects: l.effects,
                    collision: l.collision,
                    ..Look::default()
                };
                v.orbit.reset();
                acted = true;
            }
            ui.weak("Drag: orbit · middle or Shift+drag: pan · Shift+right drag: turn the sun · wheel: zoom · double-click or Home: recentre");
            if v.look.mode == BgMode::Hdri {
                ui.weak("The HDRI is the background and the ambient light; Shift+right drag turns it with the sun.");
            }
            if acted {
                v.background_action();
            }
        });
}

/// Where a panel keeps its frame texture.
pub fn frame_cache_id(panel: &str) -> egui::Id {
    egui::Id::unique(("viewport3d-frame", panel))
}

/// The frame, sized to the space left; asks the model for a frame of that size (physical pixels).
pub fn image(ui: &mut egui::Ui, v: &mut Viewport3d) -> egui::Response {
    let avail = ui.available_size();
    let size = egui::vec2(avail.x.max(1.0), avail.y.max(64.0));
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    let shift = ui.input(|i| i.modifiers.shift);
    let d = resp.drag_delta();
    if resp.double_clicked() {
        v.orbit.reset();
    } else if resp.dragged_by(egui::PointerButton::Middle)
        || (shift && resp.dragged_by(egui::PointerButton::Primary))
    {
        v.orbit.pan(d.x, d.y);
    } else if shift && resp.dragged_by(egui::PointerButton::Secondary) {
        v.look.rotate_sun(d.x);
    } else if resp.dragged() {
        v.orbit.drag(d.x, d.y);
    }
    if resp.hovered() {
        let s = ui.input(|i| i.smooth_scroll_delta.y);
        if s != 0.0 {
            v.orbit.zoom((-s * 0.002).exp());
        }
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, FRAME_LABEL));
    let ppp = ui.ctx().pixels_per_point();
    v.request_frame(
        (rect.width() * ppp).round() as u32,
        (rect.height() * ppp).round() as u32,
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, egui::Color32::BLACK);
    let Some(frame) = v.frame.clone() else {
        return resp;
    };
    let id = frame_cache_id(v.panel);
    let cached: Option<(u64, egui::TextureHandle)> = ui.ctx().data(|d| d.get_temp(id));
    let tex = match cached {
        Some((fid, t)) if fid == frame.id => t,
        old => {
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [frame.width as usize, frame.height as usize],
                &frame.rgba,
            );
            let t = match old {
                Some((_, mut t)) => {
                    t.set(img, egui::TextureOptions::LINEAR);
                    t
                }
                None => ui
                    .ctx()
                    .load_texture("viewport3d", img, egui::TextureOptions::LINEAR),
            };
            ui.ctx()
                .data_mut(|d| d.insert_temp(id, (frame.id, t.clone())));
            t
        }
    };
    painter.image(
        tex.id(),
        rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
    resp
}

/// The shapes whose shader failed.
pub(super) fn failed_shapes(ui: &mut egui::Ui, v: &Viewport3d) {
    for i in &v.shapes {
        if let ShapeStatus::Failed { error, .. } = &i.status {
            let kept = if matches!(
                i.status,
                ShapeStatus::Failed {
                    showing_previous: true,
                    ..
                }
            ) {
                " (previous look kept)"
            } else {
                ""
            };
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("{}: shader failed: {error}{kept}", i.name),
            );
        }
    }
}

/// Says how many lines of a list that stops at [`MAX_LISTED`] are not shown.
pub(super) fn more(ui: &mut egui::Ui, n: usize, one: &str, many: &str) {
    if n > MAX_LISTED {
        ui.weak(format!("and {}", counted(n - MAX_LISTED, one, many)));
    }
}

fn problems(ui: &mut egui::Ui, v: &mut Viewport3d) {
    let Some(r) = &v.report else {
        if let Some(e) = &v.render_error {
            ui.colored_label(ui.visuals().error_fg_color, format!("Render error: {e}"));
        }
        return;
    };
    let mut show = None;
    egui::ScrollArea::vertical()
        .id_salt("viewport3d-problems")
        .max_height(PROBLEMS_MAX)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if let Some(e) = &v.render_error {
                ui.colored_label(ui.visuals().error_fg_color, format!("Render error: {e}"));
            }
            for e in r.compile_errors.iter().take(MAX_LISTED) {
                ui.colored_label(ui.visuals().error_fg_color, format!("Compile error: {e}"));
            }
            more(
                ui,
                r.compile_errors.len(),
                "more compile error",
                "more compile errors",
            );
            for e in r.errors.iter().take(MAX_LISTED) {
                ui.colored_label(ui.visuals().error_fg_color, format!("Error: {e}"));
            }
            more(ui, r.errors.len(), "more error", "more errors");
            // Nothing is drawn and nothing failed: the notes say why (Note KP).
            let shown = |s: &render3d::ShapeInfo| s.status != ShapeStatus::Hidden;
            let empty = r.shapes == 0
                && r.errors.is_empty()
                && r.compile_errors.is_empty()
                && !v.shapes.iter().any(shown);
            for w in r.warnings.iter().filter(|_| empty).take(MAX_LISTED) {
                ui.colored_label(ui.visuals().warn_fg_color, w);
            }
            if empty {
                more(ui, r.warnings.len(), "more note", "more notes");
            }
            // A recompile after a toggle can fail on a loaded mesh; the old look stays, so say why.
            if v.is_mesh() || v.nif_view {
                failed_shapes(ui, v);
            }
            for (i, t) in r.missing_textures.iter().take(MAX_LISTED).enumerate() {
                ui.horizontal_wrapped(|ui| {
                    let ink = match ui.visuals().dark_mode {
                        true => MAGENTA,
                        false => MAGENTA_LIGHT,
                    };
                    ui.colored_label(ink, format!("Missing texture: {t}"));
                    if let Some(Some(k)) = v.missing_items.get(i) {
                        if ui
                            .small_button("Open in Textures")
                            .on_hover_text(format!("Select {k} in the Textures view"))
                            .clicked()
                        {
                            show = Some(k.clone());
                        }
                    }
                });
            }
            let n = r.missing_textures.len();
            more(ui, n, "more missing texture", "more missing textures");
            // Note GH1: the Meshes view's NIF edit moves the paths PGPatcher supplies here, as one weak line.
            if !r.supplied_textures.is_empty() {
                ui.weak(super::meshes::pg_supplied_line(r.supplied_textures.len()))
                    .on_hover_text(r.supplied_textures.join("\n"));
            }
        });
    if show.is_some() {
        v.show_in_textures = show;
    }
}

/// The "Off in this preview" line (Note GT4): one row, cut with an ellipsis, the whole list on hover. The label's
/// text, and so its accessible name, stays complete.
pub fn off_label(ui: &mut egui::Ui, text: egui::RichText) {
    ui.add(egui::Label::new(text).truncate());
}

fn footer(ui: &mut egui::Ui, v: &Viewport3d) {
    if let Some(off) = off_line(&v.off_in_preview) {
        off_label(ui, egui::RichText::new(off).weak());
    }
    ui.horizontal_wrapped(|ui| {
        if let Some((name, warp)) = &v.adapter {
            if *warp {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("· {name} (software renderer)"),
                );
            } else {
                ui.weak(format!("· {name}"));
            }
        }
    });
}
