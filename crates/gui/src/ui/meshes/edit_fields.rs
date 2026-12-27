//! The edit panel's Shader and Alpha tabs (spec §7, plan A17). Widgets only read the session; every change is
//! collected in an [`Act`] that `edit_panel::panel` applies after drawing.
use crate::look::Combo036 as _;
use crate::model::meshes::nif_edit::{
    clamp_mode_label, edit_slot_label, edit_slot_shown, NifEdit, Selection, CLAMP_MODE_LABELS,
};
use crate::model::meshes::pg_entries::pg_ignore;
use crate::model::meshes::{shader_type_name, MeshesModel, SHADER_TYPES};
use crate::pgp::alpha::{AlphaFlags, BLEND_MODES, DEFAULT_FLAGS, DEFAULT_THRESH, TEST_FUNCS};
use crate::ui::number_input::add_box;
use eframe::egui;
use nif::edit::validate::{
    type_flag_errors, type_flag_lock, type_slsf2_fix, Level, Target, Warning,
};
use nif::edit::{anchor_role, anchor_shape, merge_key, Anchor, Op, Outcome, Role};
use nif::fields::{Field, Value};
use nif::material::{SLSF1_NAMES, SLSF2_NAMES, SLSF2_TRUE_PBR};
use nif::model::ShapeModel;
use nif::props::LightingTrailer;
use render3d::material::{engine_blend, verified_blend};
use std::sync::Arc;

/// What the user did this frame; applied after the panel is drawn (the widgets only borrow the session).
#[derive(Default)]
pub(super) struct Act {
    /// Note IW: every edit of the frame, in widget order (two widgets can change in one frame).
    pub pushes: Vec<(Vec<Op>, Option<String>)>,
    /// Note HS15: a texture path committed this frame; its own slot, so the click that ended the typing keeps its edit.
    pub path: Option<(Vec<Op>, Option<String>)>,
    /// The refused path edit (its index) that a new text in its field replaces.
    pub refused_path: Option<usize>,
    /// A drag or a typed value ended: the next change is a new undo step.
    pub flush: bool,
    pub solo: Option<bool>,
    pub check: Option<bool>,
    pub keep_mine: Option<usize>,
    pub take_source: Option<usize>,
    pub revert: Option<usize>,
    pub open: Option<String>,
    /// Note GD2: the footer's Review… (the app opens Review).
    pub review: bool,
    pub reveal: bool,
    /// Note GD18: the footer's Diff… (Some(true): open the Diff view) or the view's Close (Some(false)).
    pub diff: Option<bool>,
    /// A click or drag on a curve: the scene time the clock jumps to (it pauses, B3's `Clock::scrub`).
    pub scrub: Option<f32>,
    /// The Preview selector picked free chains or a clip (v2 B7).
    pub playing: Option<crate::model::meshes::nif_edit::Playing>,
    /// Note CS: the line shown after `push` (a shader type change that also fixed a flag).
    pub notice: Option<(u32, String)>,
}

impl Act {
    pub(super) fn push(&mut self, ops: Vec<Op>, merge: Option<String>) {
        self.pushes.push((ops, merge));
    }
}

const LABEL_W: f32 = 132.0;
const SKINNED_HOVER: &str = "Set by the mesh; changing it breaks skinning.";
const PBR_HOVER: &str = "TruePBR marker: PGPatcher and CS rely on it.";
const BROWSE_LIMIT: usize = 200;

/// A row's name, painted: the control beside it carries the same name for AccessKit, so the name is one node.
pub(super) fn row_label(ui: &mut egui::Ui, text: &str) {
    let h = ui.spacing().interact_size.y;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(LABEL_W, h), egui::Sense::hover());
    ui.painter_at(rect).text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        text,
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().text_color(),
    );
}

/// A combo width that ends at the visible right edge (egui-ui-rules 3.5, 3.8): `want`, or what the row has left
/// after its label. Pair it with `.truncate()` so a long value cannot widen the combo again.
pub(super) fn fit_width(ui: &egui::Ui, want: f32) -> f32 {
    let right = ui.max_rect().right().min(ui.clip_rect().right()) - ui.spacing().item_spacing.x;
    want.min(right - ui.cursor().left()).max(40.0)
}

/// A warning's text colour: amber, red for errors.
fn level_color(ui: &egui::Ui, level: Level) -> egui::Color32 {
    match level {
        Level::Error => ui.visuals().error_fg_color,
        Level::Warn => ui.visuals().warn_fg_color,
    }
}

/// Warnings of `target` under their field: amber, red for errors, with "Fix" when the warning carries a fix.
pub(super) fn warnings(ui: &mut egui::Ui, e: &NifEdit, target: &Target, act: &mut Act) {
    for w in warnings_of(e, target) {
        let color = level_color(ui, w.level);
        ui.horizontal(|ui| {
            ui.add_space(LABEL_W);
            ui.add(egui::Label::new(egui::RichText::new(&w.text).color(color)).wrap());
            if let Some(fix) = &w.fix {
                // Note CS: a flag fix names what it does.
                let label = match fix {
                    Op::SetBits { value: 0, .. } => "Clear the flag",
                    Op::SetBits { .. } => "Set the flag",
                    _ => "Fix",
                };
                let r = ui.small_button(label);
                // Meshes UI T7 (rule 8.4): several rows can carry the same button; each is named after its warning.
                // T7 review Minor 3: with what it applies to, so the same text on two targets still differs.
                let name = format!("{label}: {} ({})", w.text, target_name(target));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
                if r.clicked() {
                    act.push(vec![fix.clone()], None);
                }
            }
        });
    }
}

/// A float field: a DragValue that pushes `SetField` (one op per drag, merged by `merge_key`).
fn float(
    ui: &mut egui::Ui,
    e: &NifEdit,
    act: &mut Act,
    at: &Anchor,
    name: &str,
    field: Field,
    v: f32,
) {
    float_named(ui, e, act, at, name, name, field, v);
}

/// Note OE: a number box of the NIF editor. Typed text is applied once, when the box is left (FN2), and `inf` and
/// `nan` are refused.
pub(super) fn number_box<N: egui::emath::Numeric>(x: &mut N) -> egui::DragValue<'_> {
    egui::DragValue::new(x)
        .custom_parser(crate::ui::number_input::parse_number)
        .update_while_editing(false)
}

/// [`number_box`] for a stored f32. It shows the shortest text that reads back as the same bits: egui parses the box's
/// own text again on blur, so a rounded text would rewrite the value by a click in and out (as PS4).
pub(super) fn exact_box(x: &mut f32) -> egui::DragValue<'_> {
    stored_box(x, |v| (v as f32).to_string())
}

/// A box over a stored f32, shown by `text`. A NaN reads "NaN" and stays until a number is typed: egui would clamp it
/// to infinity, and drops the typed text of a value that is not equal to itself, so the box holds infinity for it.
pub(super) fn stored_box(x: &mut f32, text: fn(f64) -> String) -> egui::DragValue<'_> {
    let nan = x.is_nan();
    egui::DragValue::from_get_set(move |new| {
        if let Some(v) = new {
            *x = v as f32;
        }
        match x.is_nan() {
            true => f64::INFINITY,
            false => f64::from(*x),
        }
    })
    .custom_formatter(move |v, _| match nan && v == f64::INFINITY {
        true => "NaN".to_string(),
        false => text(v),
    })
    .custom_parser(crate::ui::number_input::parse_number)
    .update_while_editing(false)
}

/// A drag step of 1 % of the value, at least `min`; `min` for a value that is no finite number.
pub(super) fn drag_speed(v: f32, min: f64) -> f64 {
    match v.is_finite() {
        true => (f64::from(v.abs()) * 0.01).max(min),
        false => min,
    }
}

/// [`float`] with a row label that differs from the accessible name (rows of several controllers share labels).
#[allow(
    clippy::too_many_arguments,
    reason = "the Ui, the edit state and act slot, the anchor, then the label, accessible name, field and value of one float row; each comes from the caller's own locals, so a struct would be built per row only to be taken apart here"
)]
pub(super) fn float_named(
    ui: &mut egui::Ui,
    e: &NifEdit,
    act: &mut Act,
    at: &Anchor,
    label: &str,
    name: &str,
    field: Field,
    v: f32,
) {
    ui.horizontal(|ui| {
        row_label(ui, label);
        let mut x = v;
        let speed = drag_speed(v, 0.01);
        let (r, typed) = add_box(ui, exact_box(&mut x).speed(speed));
        set_name(&r, egui::Role::SpinButton, name, Some(x as f64), None);
        take_focus(ui, &r, field);
        if typed && x.to_bits() != v.to_bits() {
            let op = Op::SetField {
                at: at.clone(),
                field,
                value: Value::F32(x.to_bits()),
                base: Value::F32(v.to_bits()),
            };
            let key = merge_key(&op);
            act.push(vec![op], Some(key));
        }
        if r.drag_stopped() || r.lost_focus() {
            act.flush = true;
        }
    });
    warnings(
        ui,
        e,
        &Target::Field {
            block: at.block,
            field,
        },
        act,
    );
}

/// Where a worklist fix's field waits for its widget (Note GD1).
pub(super) fn focus_id() -> egui::Id {
    egui::Id::unique("meshes-edit-focus")
}

/// A worklist fix asked for `field`, and no widget has taken the request yet.
pub(super) fn wants_focus(ui: &egui::Ui, field: Field) -> bool {
    ui.data(|d| d.get_temp::<Field>(focus_id())) == Some(field)
}

/// Focuses `r` and scrolls to it when it is the field a worklist fix asked for; the first match takes the request.
/// Note GD14: every widget kind a worklist row can name calls it (drag values, slider, combos, flag toggles).
pub(super) fn take_focus(ui: &egui::Ui, r: &egui::Response, field: Field) {
    if wants_focus(ui, field) {
        ui.data_mut(|d| d.remove::<Field>(focus_id()));
        r.request_focus();
        r.scroll_to_me(None);
    }
}

/// Gives `r` (after `ui.add`) the role `typ` and the accessible name `name`, with its numeric or text value.
pub(super) fn set_name(
    r: &egui::Response,
    typ: egui::Role,
    name: &str,
    value: Option<f64>,
    text: Option<String>,
) {
    let (name, enabled) = (name.to_string(), r.enabled());
    r.widget_info(move || {
        let mut i = egui::WidgetInfo::labeled(typ, enabled, name.clone());
        i.value = value;
        i.current_text_value.clone_from(&text);
        i
    });
}

/// The hover text of a colour picker disabled because a channel is outside 0-1 (C-P25).
pub(super) const OUT_OF_RANGE: &str = "Values outside 0-1: edit R, G and B directly.";

/// C-P17': NIF colours are sRGB but egui's `color_edit_button_rgb` takes linear, so the pickers get
/// `v.map(linear_from_gamma)` (= `lin`). This maps the picked linear colour back to sRGB; a channel whose shown byte
/// the picker kept was not touched and keeps its exact bits (the HSV round trip and popup bytes move it a little).
pub(super) fn from_picker(v: [f32; 3], lin: [f32; 3], picked: [f32; 3]) -> [f32; 3] {
    let byte = egui::ecolor::gamma_u8_from_linear_f32;
    std::array::from_fn(|ch| match byte(picked[ch]) == byte(lin[ch]) {
        true => v[ch],
        false => egui::ecolor::gamma_from_linear(picked[ch]),
    })
}

/// An RGB colour: a picker and the three exact floats. A real change pushes all three channels (an untouched
/// channel with its own bits, so −0.0 survives) as one merged step.
fn color(
    ui: &mut egui::Ui,
    e: &NifEdit,
    act: &mut Act,
    at: &Anchor,
    name: &str,
    field: fn(u8) -> Field,
    v: [f32; 3],
) {
    let mut x = v;
    let (mut done, mut changed) = (false, false);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let gap = ui.spacing().item_spacing.x;
    // Three numbers at their longest usual exact text (1/255 is 0.003921569) beside the swatch, or on a line of their
    // own. By the panel's width alone: a drag that changes a number's length must not move the box under the pointer.
    let number = super::text_width(ui, "0.003921569", &font) + 2.0 * ui.spacing().button_padding.x;
    let numbers = 3.0 * number.max(ui.spacing().interact_size.x) + 2.0 * gap;
    // The width in sight, as `fit_width` has it: another row can make the scrolled content wider than the panel.
    let right = ui.max_rect().right().min(ui.clip_rect().right()) - gap;
    // Scrolled sideways, the row starts left of what is in sight.
    let room = right - ui.cursor().left().max(ui.clip_rect().left());
    let one_line = LABEL_W + ui.spacing().interact_size.x + 2.0 * gap + numbers <= room;
    ui.horizontal_wrapped(|ui| {
        // The line ends only at `end_row`, never because a number got longer.
        ui.set_max_width(f32::from(u16::MAX));
        row_label(ui, name);
        // egui writes the picker's colour back through HSV every frame (not bit-exact): use it only on a change.
        let lin = v.map(egui::ecolor::linear_from_gamma);
        let mut picked = lin;
        // C-P25: disabled outside 0-1 (NaN included): the picker would clamp.
        let hdr = v.iter().any(|x| !(0.0..=1.0).contains(x));
        let (r, was, open) = ui
            .add_enabled_ui(!hdr, |ui| {
                // The id egui's colour button gives its popup (auto_id_with does not advance the id).
                let popup = ui.auto_id_with("popup");
                let was = egui::Popup::is_id_open(ui.ctx(), popup);
                let r = ui.color_edit_button_rgb(&mut picked);
                (r, was, egui::Popup::is_id_open(ui.ctx(), popup))
            })
            .inner;
        // The step ends when the popup closes, or a drag in it is released (like the key swatch).
        done |= (was && !open) || (open && ui.input(|i| i.pointer.any_released()));
        set_name(&r, egui::Role::ColorWell, name, None, None);
        let r = r.on_disabled_hover_text(OUT_OF_RANGE);
        if r.changed() {
            x = from_picker(v, lin, picked);
            changed = true;
        }
        if !one_line {
            ui.end_row();
            // Under the swatch, or further left in a narrow panel.
            ui.add_space(LABEL_W.min(room - numbers).max(0.0));
        }
        for (i, c) in ["R", "G", "B"].into_iter().enumerate() {
            let mut f = x[i];
            let (r, typed) = add_box(ui, exact_box(&mut f).speed(0.005));
            let n = format!("{name} {c}");
            set_name(&r, egui::Role::SpinButton, &n, Some(f as f64), None);
            take_focus(ui, &r, field(i as u8));
            if typed {
                x[i] = f;
                changed = true;
            }
            done |= r.drag_stopped() || r.lost_focus();
        }
    });
    if changed && x.iter().zip(&v).any(|(a, b)| a.to_bits() != b.to_bits()) {
        let ops: Vec<Op> = (0..3)
            .map(|i| Op::SetField {
                at: at.clone(),
                field: field(i as u8),
                value: Value::F32(x[i].to_bits()),
                base: Value::F32(v[i].to_bits()),
            })
            .collect();
        act.push(ops, Some(format!("Color|{}|{name}", at.block)));
    }
    act.flush |= done;
    warnings(
        ui,
        e,
        &Target::Field {
            block: at.block,
            field: field(0),
        },
        act,
    );
}

/// The trailer floats of a shader type, named, in file order (`Field::Trailer(n)`).
fn trailer_fields(t: &LightingTrailer) -> Vec<(String, f32)> {
    let v: Vec<f32> = match t {
        LightingTrailer::None => vec![],
        LightingTrailer::EnvMap { scale } => vec![*scale],
        LightingTrailer::SkinTint(c) | LightingTrailer::HairTint(c) => c.to_vec(),
        LightingTrailer::ParallaxOcc { max_passes, scale } => vec![*max_passes, *scale],
        LightingTrailer::MultiLayer {
            inner_thickness,
            refraction_scale,
            inner_texture_scale,
            envmap_strength,
        } => vec![
            *inner_thickness,
            *refraction_scale,
            inner_texture_scale[0],
            inner_texture_scale[1],
            *envmap_strength,
        ],
        LightingTrailer::SparkleSnow(s) => s.to_vec(),
        LightingTrailer::Eye {
            cubemap_scale,
            left_center,
            right_center,
        } => [[*cubemap_scale].as_slice(), left_center, right_center].concat(),
    };
    // Note GD1: the names live in `nif`, so the worklist's rows name a trailer field the same way.
    t.names().iter().map(|n| n.to_string()).zip(v).collect()
}

/// The selected shape, or a line saying why there is none.
pub(super) fn selected<'a>(
    ui: &mut egui::Ui,
    e: &'a NifEdit,
    what: &str,
) -> Option<&'a ShapeModel> {
    let Selection::Shape(b) = e.selection else {
        ui.label(format!("Select a shape card to edit its {what}."));
        return None;
    };
    let s = e.model.shape(b);
    if s.is_none() {
        ui.label("The selected shape is not in this NIF.");
    }
    s
}

pub(super) fn shader_tab(ui: &mut egui::Ui, m: &MeshesModel, e: &NifEdit, act: &mut Act) {
    let Some(shape) = selected(ui, e, "shader") else {
        return;
    };
    if pg_ignore(&e.model, shape) {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "PGPatcher skips this shape (PG_IGNORE).",
        );
    }
    let lit = shape
        .shader
        .and_then(|s| e.model.lighting.get(&s))
        .zip(anchor_role(&e.model, Some(shape.block), Role::Shader));
    let Some((l, at)) = lit else {
        ui.label("This shape has no BSLightingShaderProperty.");
        return;
    };
    let users = l.prop.users.len();
    if users > 1 {
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!(
                    "Shared by {users} shapes: shader edits change all of them."
                ))
                .color(ui.visuals().warn_fg_color),
            )
            .wrap(),
        );
    }
    let (lt, p) = (&l.lighting, &l.lighting.params);
    let pbr = lt.slsf2 & SLSF2_TRUE_PBR != 0;
    // Meshes UI T6 (Note CZ21): the texture slots first, as the shape's identity.
    texture_slots(ui, m, e, shape, l, act);
    ui.separator();

    ui.horizontal(|ui| {
        row_label(ui, "Shader type");
        let mut t = lt.shader_type;
        let shown = shader_type_name(t);
        let r = egui::ComboBox::from_id_salt("meshes-edit-shader-type")
            .width(200.0)
            .selected_text(&shown)
            .show_ui_036(ui, |ui| {
                for (i, n) in SHADER_TYPES.iter().enumerate() {
                    ui.selectable_value(&mut t, i as u32, *n);
                }
            })
            .response;
        let typ = egui::Role::ComboBox;
        set_name(&r, typ, "Shader type", None, Some(shown));
        take_focus(ui, &r, Field::ShaderType);
        let n = lt.shader_type;
        super::shared_hover(r, "shader-type-edit", n, || {
            format!("Shader type {n} in the NIF. Changing the type changes the trailer fields.")
        });
        if t != lt.shader_type {
            let mut ops = vec![Op::SetField {
                at: at.clone(),
                field: Field::ShaderType,
                value: Value::U32(t),
                base: Value::U32(lt.shader_type),
            }];
            // Note CS: the flags the new type needs change in the same undo step.
            let fixes = type_flag_errors(t, lt.slsf1);
            let mut notice: Vec<_> = fixes.iter().map(|f| f.3).collect();
            if !fixes.is_empty() {
                let mask = fixes.iter().fold(0, |a, f| a | f.0);
                let value = fixes.iter().fold(0, |a, f| a | f.1);
                ops.push(Op::SetBits {
                    at: at.clone(),
                    field: Field::Slsf1,
                    mask,
                    value,
                    base: lt.slsf1,
                });
            }
            // Note DJ: a leftover multi-layer parallax flag crashes an Environment Map shader.
            if let Some((mask, value, n)) = type_slsf2_fix(t, lt.slsf2) {
                ops.push(Op::SetBits {
                    at: at.clone(),
                    field: Field::Slsf2,
                    mask,
                    value,
                    base: lt.slsf2,
                });
                notice.push(n);
            }
            if !notice.is_empty() {
                act.notice = Some((at.block, notice.join(" ")));
            }
            act.push(ops, None);
        }
    });
    // Only under the shader whose change it tells of.
    if let Some((_, n)) = e.notice.as_ref().filter(|n| n.0 == at.block) {
        ui.horizontal(|ui| {
            ui.add_space(LABEL_W);
            ui.add(egui::Label::new(n).wrap());
        });
    }
    warnings(
        ui,
        e,
        &Target::Field {
            block: at.block,
            field: Field::ShaderType,
        },
        act,
    );

    let f = |ui: &mut egui::Ui, act: &mut Act, name: &str, field, v| {
        float(ui, e, act, &at, name, field, v)
    };
    f(ui, act, "UV offset U", Field::UvOffset(0), p.uv_offset[0]);
    f(ui, act, "UV offset V", Field::UvOffset(1), p.uv_offset[1]);
    f(ui, act, "UV scale U", Field::UvScale(0), p.uv_scale[0]);
    f(ui, act, "UV scale V", Field::UvScale(1), p.uv_scale[1]);
    color(
        ui,
        e,
        act,
        &at,
        "Emissive colour",
        Field::EmissiveColor,
        p.emissive_color,
    );
    f(
        ui,
        act,
        "Emissive multiple",
        Field::EmissiveMultiple,
        p.emissive_multiple,
    );
    ui.horizontal(|ui| {
        row_label(ui, "Texture wrap");
        let mut c = p.texture_clamp_mode;
        let shown = clamp_mode_label(c);
        let r = egui::ComboBox::from_id_salt(("meshes-edit-clamp", at.block))
            .width(200.0)
            .selected_text(&shown)
            .show_ui_036(ui, |ui| {
                for (i, n) in CLAMP_MODE_LABELS.iter().enumerate() {
                    ui.selectable_value(&mut c, i as u32, *n);
                }
                // A value outside 0-3 stays shown and selected, but cannot be picked again.
                if p.texture_clamp_mode as usize >= CLAMP_MODE_LABELS.len() {
                    ui.add_enabled(false, egui::Button::selectable(true, shown.clone()));
                }
            })
            .response;
        set_name(
            &r,
            egui::Role::ComboBox,
            "Texture wrap",
            None,
            Some(shown),
        );
        take_focus(ui, &r, Field::ClampMode);
        let clamp = p.texture_clamp_mode;
        super::shared_hover(r, "clamp-mode", clamp, || {
            format!("Clamp mode {clamp} in the NIF. Wrap repeats the texture past its edge; clamp stretches the edge pixel.")
        });
        if c != p.texture_clamp_mode {
            act.push(
                vec![Op::SetField {
                    at: at.clone(),
                    field: Field::ClampMode,
                    value: Value::U32(c),
                    base: Value::U32(p.texture_clamp_mode),
                }],
                None,
            );
        }
    });
    warnings(
        ui,
        e,
        &Target::Field {
            block: at.block,
            field: Field::ClampMode,
        },
        act,
    );
    f(ui, act, "Shader alpha", Field::Alpha, p.alpha);
    f(
        ui,
        act,
        "Refraction strength",
        Field::Refraction,
        p.refraction_strength,
    );
    let gloss = if pbr { "Specular level" } else { "Glossiness" };
    f(ui, act, gloss, Field::Glossiness, p.glossiness);
    color(
        ui,
        e,
        act,
        &at,
        "Specular colour",
        Field::SpecularColor,
        p.specular_color,
    );
    let strength = if pbr {
        "Roughness scale"
    } else {
        "Specular strength"
    };
    f(
        ui,
        act,
        strength,
        Field::SpecularStrength,
        p.specular_strength,
    );
    f(
        ui,
        act,
        "Lighting effect 1",
        Field::LightingEffect1,
        p.lighting_effect_1,
    );
    f(
        ui,
        act,
        "Lighting effect 2",
        Field::LightingEffect2,
        p.lighting_effect_2,
    );
    for (n, (name, v)) in trailer_fields(&p.trailer).into_iter().enumerate() {
        f(ui, act, &name, Field::Trailer(n as u8), v);
    }

    ui.separator();
    for (label, title, nifskope, field, v, names) in [
        (
            "SLSF1",
            "Shader flags 1",
            "SLSF1 in NifSkope.",
            Field::Slsf1,
            lt.slsf1,
            &SLSF1_NAMES,
        ),
        (
            "SLSF2",
            "Shader flags 2",
            "SLSF2 in NifSkope.",
            Field::Slsf2,
            lt.slsf2,
            &SLSF2_NAMES,
        ),
    ] {
        let section = egui::CollapsingHeader::new(format!("{title} (0x{v:08X})"))
            .id_salt(("meshes-edit-flags", e.session, label, at.block)) // final review Minor 1: per session
            // Meshes UI T6 (Note CZ21): closed by default, so the slots and the values come first; open when a flag
            // has a warning, so its Fix is in sight. shortcut: `default_open` acts on the first draw only, so a warning
            // that appears later on a closed list stays inside it (the Export footer still names a blocking one); open
            // it with `CollapsingState` on a new warning if users miss one.
            .default_open(has_warning(e, at.block, field))
            // Note GD14: a worklist fix for this list opens it; its first editable flag takes the focus
            .open(wants_focus(ui, field).then_some(true))
            .show(ui, |ui| {
                warnings(
                    ui,
                    e,
                    &Target::Field {
                        block: at.block,
                        field,
                    },
                    act,
                );
                for (bit, name) in names.iter().enumerate() {
                    let mask = 1u32 << bit;
                    let mut on = v & mask != 0;
                    let locked = match field {
                        Field::Slsf1 if bit == 1 => Some(SKINNED_HOVER),
                        Field::Slsf2 if bit == 23 => Some(PBR_HOVER),
                        Field::Slsf1 => type_flag_lock(lt.shader_type, bit as u32),
                        _ => None,
                    };
                    let pbr_meaning = if field == Field::Slsf2 {
                        render3d::pbr_bit_meaning(v, bit as u32)
                    } else {
                        None
                    };
                    let mut r = ui
                        .horizontal(|ui| {
                            let r = ui
                                .add_enabled(locked.is_none(), egui::Checkbox::new(&mut on, *name));
                            if let Some(m) = pbr_meaning {
                                ui.weak(format!("PBR: {m}"));
                            }
                            r
                        })
                        .inner;
                    if let Some(m) = pbr_meaning {
                        let (full, enabled, checked) =
                            (format!("{name} (PBR: {m})"), r.enabled(), on);
                        r.widget_info(move || {
                            egui::WidgetInfo::selected(
                                egui::Role::CheckBox,
                                enabled,
                                checked,
                                full.clone(),
                            )
                        });
                        r = r.on_hover_ui(|ui| {
                            ui.label(format!("With the PBR flag CS reads this bit as: {m}."));
                        });
                    }
                    if locked.is_none() {
                        take_focus(ui, &r, field);
                    }
                    if let Some(h) = locked {
                        r.on_disabled_hover_text(h);
                    } else if r.changed() {
                        act.push(
                            vec![Op::SetBits {
                                at: at.clone(),
                                field,
                                mask,
                                value: if on { mask } else { 0 },
                                base: v,
                            }],
                            None,
                        );
                    }
                }
            });
        section.header_response.on_hover_text(nifskope);
    }
}

/// What a warning applies to, in words, for a fix button's accessible name.
fn target_name(t: &Target) -> String {
    match t {
        Target::Field { field, .. } => crate::model::meshes::nif_edit::field_label(*field),
        Target::Slot { slot, .. } => format!("slot {}", slot + 1),
        Target::Extra { block } => format!("extra data block {block}"),
        Target::Block { block } => format!("block {block}"),
    }
}

/// The warnings `warnings` draws for `target` (T6 review Minor 1: one source for drawing and for `has_warning`).
fn warnings_of<'a>(e: &'a NifEdit, target: &'a Target) -> impl Iterator<Item = &'a Warning> + 'a {
    e.warnings
        .iter()
        .chain(&e.op_warnings)
        .chain(&e.pg_warnings)
        .filter(move |w| w.target == *target)
}

/// True when `field` of `block` has a warning (`warnings` draws a line for it).
fn has_warning(e: &NifEdit, block: u32, field: Field) -> bool {
    warnings_of(e, &Target::Field { block, field })
        .next()
        .is_some()
}

fn texture_slots(
    ui: &mut egui::Ui,
    m: &MeshesModel,
    e: &NifEdit,
    shape: &ShapeModel,
    l: &nif::model::LightingModel,
    act: &mut Act,
) {
    let Some((set, ts)) = l
        .texture_set
        .and_then(|t| e.model.texsets.get(&t).map(|s| (t, s)))
    else {
        return;
    };
    ui.separator();
    ui.strong("Texture slots");
    let users = e
        .model
        .shapes
        .iter()
        .filter(|s| {
            s.shader
                .and_then(|x| e.model.lighting.get(&x))
                .and_then(|l| l.texture_set)
                == Some(set)
        })
        .count();
    // A shared shader refuses path edits (P5): its own notice says so, so no "copy" promise here.
    if users > 1 && l.prop.users.len() <= 1 {
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!(
                    "Shared by {users} shapes: editing makes a copy for this shape."
                ))
                .color(ui.visuals().warn_fg_color),
            )
            .wrap(),
        );
    }
    let mut check = e.check_exists;
    if ui.checkbox(&mut check, "Check that files exist").changed() {
        act.check = Some(check);
    }
    let lt = &l.lighting;
    let anchor = anchor_shape(&e.model, shape.block);
    for (i, raw) in ts.raw.slots.iter().enumerate() {
        // Note GH7: the set editor's name where it has one; slots count from 1, the NIF's own index is on hover.
        let name = edit_slot_shown(lt.shader_type, lt.slsf1, lt.slsf2, i);
        let own = edit_slot_label(lt.shader_type, lt.slsf1, lt.slsf2, i);
        let n = i + 1;
        let text = nif::text::lossy(raw);
        let norm = nif::path::canon_texture(raw).norm;
        let mut commit = None;
        // A path the NIF can't take stays in its field to be corrected, with the reason under it.
        // By the shape the anchor means now: a refused edit keeps the block it was made for.
        let ours = |at: &Anchor| {
            at.role == Role::Shape
                && nif::edit::resolve(&e.model, at).is_ok_and(|(b, _)| b == shape.block)
        };
        let last = e.doc.ops.iter().rposition(|d| {
            matches!(&d.op, Op::SetTexturePath { at, slot, .. } if *slot == i as u32 && ours(at))
        });
        let refused = last.and_then(|k| match (&e.doc.ops[k].op, e.outcomes.get(k)) {
            (Op::SetTexturePath { path, .. }, Some(Outcome::Refused(why))) => Some((k, path, why)),
            _ => None,
        });
        let shown = refused.map_or(&text, |r| r.1);
        let slot_warnings = || {
            e.warnings.iter().filter(move |w| {
                w.target
                    == Target::Slot {
                        set,
                        slot: i as u32,
                    }
            })
        };
        ui.horizontal(|ui| {
            // Note GD6: a slot with a warning is named in the warning's colour.
            let t = egui::RichText::new(name).strong();
            let label = match slot_warnings()
                .map(|w| w.level)
                .max_by_key(|l| *l == Level::Error)
            {
                Some(level) => ui.label(t.color(level_color(ui, level))),
                None => ui.label(t),
            };
            label.on_hover_text(if own == name {
                format!("NIF texture index {i}")
            } else {
                format!("NIF texture index {i}; the shader form's own name: {own}")
            });
            for w in slot_warnings() {
                let color = level_color(ui, w.level);
                ui.label(egui::RichText::new(&w.text).small().color(color))
                    .on_hover_text(&w.text);
                if let Some(fix) = &w.fix {
                    let r = ui.small_button("Fix");
                    let name = format!("Fix slot {n}: {}", w.text);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
                    if r.clicked() {
                        // The warning is anchored on the set's first shape: the fix is for the one being edited.
                        let mut fix = fix.clone();
                        if let Op::SetTexturePath { at, .. } = &mut fix {
                            at.clone_from(&anchor);
                        }
                        act.push(vec![fix], None);
                    }
                }
            }
        });
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(
            row,
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                let mut open = None;
                super::open_button(ui, m, &norm, &mut open);
                if open.is_some() {
                    act.open = open;
                }
                let browse =
                    super::super::path_picker::menu(ui, "Browse", |ui| browse(ui, m, &mut commit));
                let bname = format!("Browse for {name} (slot {n})");
                browse.response.widget_info(move || {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, bname.clone())
                });
                path_field(
                    ui,
                    (e.session, shape.block),
                    i,
                    &format!("{name} path (slot {n})"),
                    shown,
                    &mut commit,
                );
            },
        );
        if let Some((_, _, why)) = refused {
            let why = egui::RichText::new(format!("Not applied: {why}")).small();
            ui.add(egui::Label::new(why.color(ui.visuals().error_fg_color)).wrap());
        }
        let Some(path) = commit.filter(|p| p != shown) else {
            continue;
        };
        act.refused_path = refused.map(|r| r.0);
        if path != text {
            act.path = Some((
                vec![Op::SetTexturePath {
                    at: anchor.clone(),
                    slot: i as u32,
                    path,
                    base: text.clone(),
                }],
                None,
            ));
        }
    }
    // Note GD6: a warning on a slot the set does not have (an empty RMAOS slot 5 past a short set) has no row above.
    for w in e.warnings.iter().filter(|w| {
        matches!(w.target, Target::Slot { set: s, slot } if s == set && slot as usize >= ts.raw.slots.len())
    }) {
        let color = level_color(ui, w.level);
        ui.add(egui::Label::new(egui::RichText::new(&w.text).color(color)).wrap());
    }
}

/// The raw path, edited in a buffer and committed on Enter or focus loss (Esc drops the buffer).
fn path_field(
    ui: &mut egui::Ui,
    // Shapes can share a texture set, but not what is typed.
    owner: (u64, u32),
    slot: usize,
    name: &str,
    text: &str,
    commit: &mut Option<String>,
) {
    let id = egui::Id::unique(("meshes-edit-slot", owner, slot));
    let mut buf = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| text.to_string());
    let r = ui.add(
        egui::TextEdit::singleline(&mut buf)
            .margin(crate::look::TEXT_EDIT_MARGIN)
            .id(id.with("field"))
            .desired_width(ui.available_width()),
    );
    set_name(&r, egui::Role::TextInput, name, None, Some(buf.clone()));
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            *commit = Some(buf);
        }
    } else if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, buf));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
}

/// The Browse popup's kept record: the filter and scan rev it answers, and its rows. Its `Clone` is the cost H08
/// removed (a deep copy of every name and the filter text), so a test build counts it.
#[cfg_attr(not(feature = "test-hooks"), derive(Clone))]
struct Rows {
    filter: String,
    rev: u64,
    names: Vec<String>,
}

#[cfg(feature = "test-hooks")]
impl Clone for Rows {
    fn clone(&self) -> Self {
        BROWSE_LIST_CLONES.with(|n| n.set(n.get() + 1));
        Rows {
            filter: self.filter.clone(),
            rev: self.rev,
            names: self.names.clone(),
        }
    }
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static BROWSE_LIST_CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Deep copies of the edit Browse list this thread made.
#[cfg(feature = "test-hooks")]
pub fn browse_list_clones() -> usize {
    BROWSE_LIST_CLONES.with(std::cell::Cell::get)
}

/// The Browse popup: a filter and the scanned winning textures that match it; a click picks `textures\…`.
fn browse(ui: &mut egui::Ui, m: &MeshesModel, commit: &mut Option<String>) {
    let fid = egui::Id::unique("meshes-edit-browse-filter");
    let cid = egui::Id::unique("meshes-edit-browse-list");
    let mut filter: String = ui.data(|d| d.get_temp(fid)).unwrap_or_default();
    let r = ui.add(
        egui::TextEdit::singleline(&mut filter)
            .margin(crate::look::TEXT_EDIT_MARGIN)
            .hint_text("Filter textures")
            .desired_width(320.0),
    );
    crate::ui::name_input(r, "Filter textures");
    // One query per filter and completed scan, not per frame (Note IW6).
    // Key: (filter, scan rev); the scan rev rises on a completed scan, which clears it. The whole record is one `Arc`,
    // so a frame that reads it copies neither the names nor the filter text (H08).
    let rev = m.scan_rev();
    let list = match ui.data(|d| d.get_temp::<Arc<Rows>>(cid)) {
        Some(l) if l.rev == rev && l.filter == filter => l,
        _ => {
            let l = Arc::new(Rows {
                filter: filter.clone(),
                rev,
                names: m.texture_paths(&filter, BROWSE_LIMIT),
            });
            ui.data_mut(|d| d.insert_temp(cid, l.clone()));
            l
        }
    };
    let list = &list.names;
    ui.data_mut(|d| d.insert_temp(fid, filter));
    if list.is_empty() {
        ui.weak("No scanned texture matches.");
    }
    egui::ScrollArea::vertical()
        .id_salt("meshes-edit-browse-scroll")
        .max_height(260.0)
        .show(ui, |ui| {
            for p in list {
                if ui.selectable_label(false, p.as_str()).clicked() {
                    let p = p.replace('/', "\\");
                    *commit = Some(if p.to_ascii_lowercase().starts_with("textures\\") {
                        p
                    } else {
                        format!("textures\\{p}")
                    });
                    ui.close();
                }
            }
        });
}

/// The display name of blend code `c` (11-15 read as ONE in the engine).
fn blend_name(c: u8) -> String {
    BLEND_MODES
        .get(c as usize)
        .map_or("One (invalid)".to_string(), |n| n.to_string())
}

pub(super) fn alpha_tab(ui: &mut egui::Ui, e: &NifEdit, act: &mut Act) {
    let Some(shape) = selected(ui, e, "alpha") else {
        return;
    };
    let on_shape = anchor_shape(&e.model, shape.block);
    let Some(a) = shape.alpha.and_then(|b| e.model.alphas.get(&b)) else {
        ui.label("This shape has no alpha settings.")
            .on_hover_text("The NIF has no NiAlphaProperty block for this shape.");
        if ui.button("Add alpha").clicked() {
            act.push(
                vec![Op::AddAlpha {
                    at: on_shape,
                    flags: DEFAULT_FLAGS,
                    threshold: DEFAULT_THRESH,
                }],
                None,
            );
        }
        return;
    };
    let users = a.prop.users.len();
    let shared = users > 1;
    if shared {
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!("Shared by {users} shapes: editing will split."))
                    .color(ui.visuals().warn_fg_color),
            )
            .wrap(),
        );
    }
    // Built only when an edit is pushed. After a split this shape's alpha is the block the split appends: the end
    // of the file.
    let at = || {
        let own = Anchor {
            block: a.prop.block,
            kind: "NiAlphaProperty".into(),
            shape: shape.name.as_deref().map(str::to_string),
            role: Role::Alpha,
        };
        match shared {
            true => Anchor {
                block: nif::header::Header::parse(&e.patched).map_or(0, |h| h.sizes.len() as u32),
                ..own
            },
            false => anchor_role(&e.model, Some(shape.block), Role::Alpha).unwrap_or(own),
        }
    };
    let edit = |act: &mut Act, op: Op, merge: Option<String>| {
        let ops = match shared {
            true => vec![
                Op::SplitAlpha {
                    at: on_shape.clone(),
                },
                op,
            ],
            false => vec![op],
        };
        act.push(ops, merge);
    };
    let flags = a.alpha.flags;
    let fl = AlphaFlags::from_raw(flags);
    let bits = |mask: u32, value: u32| Op::SetBits {
        at: at(),
        field: Field::AlphaFlags,
        mask,
        value,
        base: flags as u32,
    };
    let check = |ui: &mut egui::Ui, act: &mut Act, name: &str, bit: u32| {
        let mut on = flags as u32 & (1 << bit) != 0;
        let r = ui.checkbox(&mut on, name);
        take_focus(ui, &r, Field::AlphaFlags);
        if r.changed() {
            edit(act, bits(1 << bit, if on { 1 << bit } else { 0 }), None);
        }
    };
    let combo = |ui: &mut egui::Ui,
                 act: &mut Act,
                 name: &str,
                 shift: u32,
                 width: u32,
                 cur: u8,
                 n: u8,
                 label: &dyn Fn(u8) -> String| {
        ui.horizontal(|ui| {
            row_label(ui, name);
            let mut v = cur;
            let r = egui::ComboBox::from_id_salt(("meshes-edit-alpha", name))
                .width(180.0)
                .selected_text(label(cur))
                .show_ui_036(ui, |ui| {
                    for c in 0..n {
                        ui.selectable_value(&mut v, c, format!("{} ({c})", label(c)));
                    }
                })
                .response;
            set_name(&r, egui::Role::ComboBox, name, None, Some(label(cur)));
            take_focus(ui, &r, Field::AlphaFlags);
            if v != cur {
                let mask = ((1u32 << width) - 1) << shift;
                edit(act, bits(mask, (v as u32) << shift), None);
            }
        });
    };

    check(ui, act, "Blend", 0);
    combo(ui, act, "Source", 1, 4, fl.src, 16, &blend_name);
    combo(ui, act, "Destination", 5, 4, fl.dst, 16, &blend_name);
    if fl.blend {
        let ((_, _), mapped) = engine_blend(fl.src, fl.dst);
        if mapped {
            ui.weak("Shown as the engine draws it");
        }
        if !verified_blend(fl.src, fl.dst) {
            ui.weak("Not verified in game");
        }
    }
    check(ui, act, "Test", 9);
    combo(ui, act, "Function", 10, 3, fl.func, 8, &|c| {
        TEST_FUNCS[c as usize].to_string()
    });
    ui.weak("Shown as CS evaluates it (alpha ≥ threshold)");
    ui.horizontal(|ui| {
        row_label(ui, "Threshold");
        let mut t = a.alpha.threshold;
        let (r, typed) = add_box(
            ui,
            egui::Slider::new(&mut t, 0..=255)
                .custom_parser(crate::ui::number_input::parse_number)
                .update_while_editing(false),
        );
        set_name(&r, egui::Role::Slider, "Threshold", Some(t as f64), None);
        take_focus(ui, &r, Field::AlphaThreshold);
        // A drag or an arrow key says `changed` too; the text Esc left doesn't.
        if typed && t != a.alpha.threshold {
            let op = Op::SetField {
                at: at(),
                field: Field::AlphaThreshold,
                value: Value::U8(t),
                base: Value::U8(a.alpha.threshold),
            };
            let key = merge_key(&op);
            edit(act, op, Some(key));
        }
        act.flush |= r.drag_stopped() || r.lost_focus();
    });
    check(ui, act, "No sorter", 13);
    check(ui, act, "Clone unique", 14);
    check(ui, act, "Editor threshold", 15);
    ui.label(format!("Flags 0x{flags:04X} ({flags})"));
    let w = Target::Field {
        block: a.prop.block,
        field: Field::AlphaFlags,
    };
    warnings(ui, e, &w, act);
    if ui.button("Remove alpha").clicked() {
        act.push(vec![Op::RemoveAlpha { at: on_shape }], None);
    }
}
