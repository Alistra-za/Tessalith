//! The set editor (M3b spec §4): one scrolling column (Note FB2), the name box, the slot rows (layout v2 A2) at full
//! width, then the Material / Also export tabs and groups. Drawing only: every change is a model call, made after drawing.
use super::columns::{border_of, bulk_menu, fit_name, status_colour, status_word, AMBER};
use super::sets_column::{DropState, Pending, SlotNote};
use super::settings_panel::{alpha_choice, RESIZE_OPTIONS};
use super::slot_commands::SlotCmdState;
use super::status::{dot, shared_stroke, Status};
use super::thumbs::ThumbCache;
use crate::model::bottom::{
    cached_set_reasons, flagged, hidden_reason_kinds, is_hidden, matches_nothing_row, no_files_yet,
    tile_ready, Problem, Reason, ReasonGo,
};
use crate::model::bulk::MenuAction;
use crate::model::fields::{
    bpp, channel_text, closed_format_label, field_hidden, field_lock, field_view, format_label,
    format_option_lock, landscape_bc1_lock, no_effect_reason, requested_pair, texture_encodings,
    BC3_STORAGE_LABEL, PARALLAX_HOVER, PLAN_WAIT,
};
use crate::model::format_rule::Retype;
use crate::model::items::{self, ItemKind, ItemStatus, TextureItem};
use crate::model::messages::Severity;
use crate::model::nav::SlotTarget;
use crate::model::out_size::{human, SizeEst};
use crate::model::pack_fills::{
    channel_helpers, channel_roles, fill_fields, fill_rows, has_direct_fill, FillRow,
};
use crate::model::pbr_export::{export_blocks, writes_entry};
use crate::model::sets::{
    editor_cells, is_json_set, link_only_rows, set_outputs, shows_json_panel, slot_clash_text,
    slot_of, slot_shown, views, LinkOnly, SetView, SlotCell, SlotCommand, SlotFill, SlotKind,
    SlotLink, SlotShown, DETAIL_NORMAL_HOVER,
};
use crate::model::slot_paths::{path_hints, PathState};
use crate::model::txst_map::record_fill_blocked;
use crate::model::{AppModel, SetTarget};
use crate::pgp::prefix::{lock_key, pgp_locked};
use crate::sets_doc::IntendedKey;
use eframe::egui;
use engine::config::{AlphaPolicy, ColorTag, Format, RawMap, ResizeMode, ResizeRelativeTo, Target};
use engine::events::RecipeReport;
use engine::pack::RecipeKind;
use engine::policy::{Provenance, ResolvedJob};
use engine::shader::Shader;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Note AN: the caption across a PGPatcher-locked slot card.
/// Review M2: a lock key on a set that writes no JSON.
pub const PGP_LOCK_UNWRITTEN: &str = "lock stored, not written (no PGPatcher entry)";

/// Note JI5: the slot row's alpha dropdown, wide enough for `Cutout + Blend` (the longest `alpha_label`) uncut plus
/// the combo's arrow. Measured by `slot_alpha::alpha_w_fits_the_longest_label`, which fails when the fonts say otherwise.
pub const ALPHA_W: f32 = 114.0;

/// Note NZ4: the slot row's size combo, wide enough for the largest DDS side ("16384×16384") uncut, and in narrow rows
/// (`WIDE_ROWS`) for "8192×8192". Measured by `slot_size::the_size_widths_fit_their_values`.
pub const SIZE_W: f32 = 106.0;
pub const SIZE_MIN: f32 = 92.0;

/// Note NZ3: the Slot column's title width in narrow rows: a longer title takes a second line. Note RI: the least width
/// of a cell that holds the file's name too.
const SLOT_W: f32 = 108.0;
/// The width of the rows from which no title wraps and the size combo has its full width. The fullest rows then still
/// give File more than `FILE_MIN` with the longest title, pinned ("🔒 Subsurface / Coat diffuse (slot 8)"), on one line.
const WIDE_ROWS: f32 = 820.0;
/// The Status cell: the dot's diameter, and what the ⓘ of a lock that is not written adds.
const STATUS_W: f32 = 8.0;
const LOCK_NOTE_W: f32 = 24.0;
/// The least width of the rows: Size, Alpha and Format on their second line. A centre with less scrolls sideways.
const ROWS_LEAST: f32 = SIZE_MIN + ALPHA_W + COMBO_W + 2.0 * SPACING;
/// The width of the Material tab below which its cards are set closer.
const NARROW_TAB: f32 = 400.0;

const THUMB: f32 = 56.0;
/// Owner A1-5 (Note DQ2): the hover of the packed row's title on an Advanced Skin set that keeps `_rmaos` because
/// `_rfaos` can't be built from its helpers.
pub const KEEPS_RMAOS: &str =
    "RMAOS, not RFAOS: RFAOS can't be built with the helpers as they are assigned now.";

/// The format combo (A5).
pub(super) const COMBO_W: f32 = 96.0;
/// The File cell is the stretchy one (it truncates); a Grid column sizes itself from its content, so it gets what the
/// row's other cells leave of the column, and at least this: about 20 characters. With less it goes under the slot's
/// name (Note RI).
const FILE_MIN: f32 = 100.0;
/// Between the row cells.
const SPACING: f32 = 4.0;
/// Seconds a single click waits for its second click (a little over egui's double-click delay).
const DOUBLE_CLICK_WAIT: f64 = 0.35;

enum Act {
    Select(String),
    Expand(String),
    Format(String, Format, ColorTag),
    /// Note JI5: the diffuse slot row's alpha type (item key, type), and its reset.
    Alpha(String, AlphaPolicy),
    ClearAlpha(String),
    /// Notes NZ4, PA4: the slot row's size (item key, the step of its own size), and its reset.
    Resize(String, ResizeMode),
    ClearResize(String),
    /// "Enable parallax" on a complex `_m` (DECISIONS AH2).
    Parallax(String, bool),
    /// Clear the `_m`'s own `alpha.parallax` (the reset next to a locked box).
    ParallaxReset(String),
    Fill(String, RawMap, Option<u8>),
    /// Note DY18: a packed channel's source (packed key, channel, helper item key; `None` = a value).
    ChannelHelper(String, u8, Option<String>),
    /// Note AN: read a locked slot's original textures (set id, slot) on a worker.
    AskOriginal(String, u8),
    /// F3a Task 8: a slot menu pick.
    Slot(MenuAction),
    /// Review E1: open the set a linked slot's file comes from (set id).
    OpenSet(String),
    /// Item 17: files from Explorer dropped on this set's slot card.
    FileDrop(String, SlotKind),
    /// Note AO7: take a member out of the set (set id, item), from a clashing slot card.
    RemoveMember(String, String),
    /// Note HH: the set stops sharing a helper (set id, item).
    StopSharing(String, String),
    /// Review E4: a status line reason's button.
    Reason(ReasonGo),
    /// Review E4: the status line's "+k more in Problems".
    Problems,
    /// Mark a row as intended or take the mark off: its key, on or off, and its name for the undo step.
    Mark(IntendedKey, bool, String),
}

/// Review E4: a Slot reason asks the empty slot's **Assign…** (by its id salt, `assign_id`) for focus; the row takes
/// it on its next draw, and a draw that does not take it drops it.
const ASSIGN_FOCUS: &str = "set-editor-assign-focus";

/// The reasons the status line names; the rest are "+k more in Problems".
const STATUS_REASONS: usize = 3;
/// Note RI5: a centre lower than this is short: the reasons, which don't scroll, take two lines there at most.
const SHORT_CENTRE: f32 = 400.0;

/// A slot row's id: by slot number, so the two kinds of a shared card are one row; the XPMF maps (no number) by kind.
fn slot_row_id(set_id: &str, slot: SlotKind) -> egui::Id {
    match slot.slot_number() {
        Some(n) => egui::Id::unique(("slot-row", set_id, n)),
        None => egui::Id::unique(("slot-row", set_id, slot)),
    }
}

/// Note RI5: how many of the reasons `names` fit on two lines with the rest of the status line, of `total` in all, and
/// the most width a reason's text gets: one always shows, cut where it must be. `mark` is the mark button's text.
fn reasons_that_fit(
    ui: &egui::Ui,
    names: &[String],
    total: usize,
    mark: Option<&str>,
) -> (usize, f32) {
    let s = ui.spacing();
    let (gap, pad) = (s.item_spacing.x, 2.0 * s.button_padding.x);
    // A pixel for the rounding of the places.
    let width = ui.available_width() - 1.0;
    let button = egui::TextStyle::Button.resolve(ui.style());
    let body = egui::TextStyle::Body.resolve(ui.style());
    let text = |font: &egui::FontId, t: &str| {
        super::paint_cached(ui.ctx(), super::font_key(ui, font).with(t), || {
            super::text_width(ui, t, font)
        })
    };
    let lead = super::status::DOT_SIZE + gap + text(&body, NOT_READY) + gap;
    for n in (1..=names.len()).rev() {
        let (mut x, mut lines) = (lead, 1);
        let mut put = |w: f32| {
            if x + w > width {
                // A text wider than a line wraps inside its button.
                lines += if w > width { 2 } else { 1 };
                x = 0.0;
            }
            x += w + gap;
        };
        for (i, name) in names[..n].iter().enumerate() {
            if i > 0 {
                put(text(&body, "·"));
            }
            put(text(&button, name) + pad);
        }
        if total > n {
            put(text(&body, &more_text(total - n)));
        }
        if let Some(t) = mark {
            put(text(&button, t) + pad);
        }
        if lines <= 2 {
            return (n, f32::INFINITY);
        }
    }
    (1, (width - lead - pad).max(0.0))
}

const NOT_READY: &str = "Not ready:";

fn more_text(n: usize) -> String {
    format!("+{n} more in Problems")
}

/// Two `shown` reasons with one text are told apart by their row's subject, in the words, the name and the hover; a unique
/// text keeps its plain name. A Slot reason has no row: its twin (the same set's same slot) is the same place.
fn reason_subject<'a>(shown: &[Reason], r: &'a Reason) -> Option<&'a str> {
    match &r.go {
        ReasonGo::Row(p) if shown.iter().filter(|o| o.text == r.text).count() > 1 => {
            Some(super::problems::row_subject(p))
        }
        _ => None,
    }
}

/// `text` for a button, in at most `lines` lines of `width`, ended with "…" where they can't hold it.
fn cut_to_lines(ui: &egui::Ui, text: String, width: f32, lines: usize) -> Arc<egui::Galley> {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = egui::text::LayoutJob::simple(text, font, egui::Color32::PLACEHOLDER, width);
    job.wrap.max_rows = lines;
    ui.painter().layout_job(job)
}

/// Review E4: the editor's first line, **Ready** or "Not ready:" and up to three reasons, each a button to its fix.
fn status_line(ui: &mut egui::Ui, model: &AppModel, v: &SetView) -> Option<Act> {
    let reasons = cached_set_reasons(model, v);
    let left_out = matches_nothing_row(model, v);
    let marked = left_out.as_ref().is_some_and(|p| p.intended);
    // A set the export blocks on has the card's red dot (`sets_column`), whatever its words say.
    let blocked = export_blocks(model).iter().any(|i| i.set_id == v.id);
    let mut act = None;
    let short = ui.available_height() < SHORT_CENTRE;
    ui.horizontal_wrapped(|ui| {
        // Note JP5 (B3-17): a set with no key and no row of its own; amber, as its card. A key-less set with a row
        // reads its reasons below.
        if no_files_yet(&flagged(model), v) {
            dot(
                ui,
                if blocked {
                    Status::Blocks
                } else {
                    Status::Warning
                },
            );
            ui.label(super::sets_column::NO_FILES_YET);
            return;
        }
        if reasons.is_empty() {
            dot(
                ui,
                if blocked {
                    Status::Blocks
                } else {
                    Status::Ready
                },
            );
            ui.label(if marked {
                "Ready: left out of the PGPatcher JSON, as intended."
            } else {
                "Ready: nothing in this set needs you."
            });
            act = left_out.and_then(|p| mark_button(ui, model, v, &p));
            return;
        }
        dot(
            ui,
            if blocked {
                Status::Blocks
            } else {
                Status::Warning
            },
        );
        ui.label(NOT_READY);
        let hidden = model.hidden_kinds();
        let shown = &reasons[..reasons.len().min(STATUS_REASONS)];
        let with_subject = |r: &Reason, t: &str| match reason_subject(shown, r) {
            Some(s) => format!("{t} ({s})"),
            None => t.to_string(),
        };
        let texts: Vec<String> = shown.iter().map(|r| with_subject(r, &r.text)).collect();
        let (count, text_w) = if short {
            let mark = left_out.as_ref().filter(|p| p.mark.is_some());
            let mark = mark.map(|p| mark_text(p.intended));
            reasons_that_fit(ui, &texts, reasons.len(), mark)
        } else {
            (shown.len(), f32::INFINITY)
        };
        // Note RJ14: two lines of the centre, or in a short one what `reasons_that_fit` leaves.
        let (text_w, lines) = if text_w.is_finite() {
            (text_w, 1)
        } else {
            let pad = 2.0 * ui.spacing().button_padding.x;
            (ui.available_width() - pad - 1.0, 2)
        };
        for (i, (r, text)) in shown.iter().zip(texts).take(count).enumerate() {
            if i > 0 {
                ui.weak("·");
            }
            let mut text = cut_to_lines(ui, text, text_w, lines);
            if let Some(s) = reason_subject(shown, r).filter(|_| text.elided) {
                // The cut takes the end, and the subject tells the reason from its twin.
                text = cut_to_lines(ui, format!("{s}: {}", r.text), text_w, lines);
            }
            let whole = !text.elided;
            let b = ui.button(egui::WidgetText::from(text));
            // Rule 3.4: a cut text is named by the whole one.
            let name = format!("{} — go to the fix", with_subject(r, &r.text));
            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            // Hiding never changes readiness, so a hidden kind's row is still a reason.
            let tip = match &r.go {
                ReasonGo::Row(p) if is_hidden(p, &hidden) => {
                    "Go to the control that fixes this.\nThis kind is hidden; this shows it again."
                }
                _ => "Go to the control that fixes this.",
            };
            let b = b.on_hover_ui(|ui| {
                if !whole {
                    ui.label(&r.text);
                }
                if let Some(s) = reason_subject(shown, r) {
                    ui.label(s);
                }
                ui.label(tip);
            });
            if b.clicked() {
                act = Some(Act::Reason(r.go.clone()));
            }
        }
        let more = reasons.len() - count;
        if more > 0 && ui.link(more_text(more)).clicked() {
            act = Some(Act::Problems);
        }
        let left_out_text = "Left out of the PGPatcher JSON, as intended.";
        if marked && !short {
            ui.label(left_out_text);
        }
        if let Some(a) = left_out.and_then(|p| mark_button(ui, model, v, &p)) {
            act = Some(a);
        }
        if marked && short {
            // In what the line has left; its hover has the whole text.
            let size = egui::vec2(
                ui.available_size_before_wrap().x,
                ui.spacing().interact_size.y,
            );
            let layout = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(size, layout, |ui| {
                ui.add(egui::Label::new(left_out_text).truncate())
            });
        }
    });
    act
}

/// The mark button's text on a row, by whether it is marked.
fn mark_text(marked: bool) -> &'static str {
    if marked {
        "Undo mark"
    } else {
        "That's intended"
    }
}

/// **That's intended** on the row `p`, which says that set `v` matches nothing, or **Undo mark** once it is marked: what
/// the row's own button in Problems does.
fn mark_button(ui: &mut egui::Ui, model: &AppModel, v: &SetView, p: &Problem) -> Option<Act> {
    let key = p.mark.as_ref()?;
    let row = super::problems::row_name(p);
    let (name, tip) = if p.intended {
        let name = format!("Undo mark for {}", v.id);
        (name, "Move this row back to Problems.")
    } else {
        (
            format!("That's intended: {row}"),
            "Keep it as it is: this set is left out of the PGPatcher JSON.",
        )
    };
    let off = model.mark_off_reason();
    let b = ui.add_enabled(off.is_none(), egui::Button::new(mark_text(p.intended)));
    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, off.is_none(), &name));
    super::off_or_tip(b, off.as_deref(), tip)
        .clicked()
        .then(|| Act::Mark(key.clone(), !p.intended, row))
}

/// The set `id` as the plan in force knows it. A click that waits for a field to commit asks when it acts: a plan that
/// lands meanwhile can give the set another key.
pub(super) fn target_now(model: &AppModel, id: &str) -> Option<SetTarget> {
    let views = views(model);
    let v = views.iter().find(|v| engine::sets::same_id(&v.id, id))?;
    Some(SetTarget::view(v))
}

/// A set as a **Go to set** was pressed for it.
#[derive(Clone)]
pub(super) struct SetRef {
    id: String,
    files: Vec<String>,
}

impl SetRef {
    pub(super) fn of(v: &SetView) -> Self {
        Self {
            id: v.id.clone(),
            files: v.members.clone(),
        }
    }

    pub(super) fn now(&self, model: &AppModel) -> Option<SetTarget> {
        model.set_again(&self.id, &self.files)
    }

    pub(super) fn resolve_or_notify(&self, model: &mut AppModel) -> Option<SetTarget> {
        let target = self.now(model);
        if target.is_none() {
            // A toast: the status line is the next plan's.
            let name = if self.id.is_empty() {
                "Unnamed set"
            } else {
                &self.id
            };
            model
                .messages
                .notify(Severity::Info, format!("{name} is gone"));
        }
        target
    }
}

/// **Go to set** waits a frame for a field to commit, and the set is looked up again then (`set_again`).
pub(super) fn go_to_set(
    ctx: &egui::Context,
    model: &mut AppModel,
    set: SetRef,
    slot: Option<SlotTarget>,
) {
    super::navigate(ctx, model, move |_, m| {
        if let Some(target) = set.resolve_or_notify(m) {
            m.go_to_target(target, slot);
        }
    });
}

/// Review E4: what a status line click asks for, applied after drawing.
fn status_act(ui: &egui::Ui, model: &mut AppModel, v: &SetView, act: Act) {
    match act {
        Act::Reason(ReasonGo::Slot(kind)) => {
            // The mesh has no slot rows: the next frame draws them, the reveal and the Assign… focus.
            let (set, id) = (v.id.clone(), slot_row_id(&v.id, kind).with("assign"));
            super::navigate(ui.ctx(), model, move |ctx, model| {
                let Some(target) = target_now(model, &set) else {
                    return;
                };
                model.set_preview_on(false);
                model.go_to_target(target, Some(SlotTarget::Slot(kind)));
                ctx.data_mut(|d| d.insert_temp(egui::Id::unique(ASSIGN_FOCUS), id));
            });
        }
        Act::Reason(ReasonGo::Row(p)) => {
            // The row it focuses must be in the list.
            if let Some(code) = p.code.filter(|_| is_hidden(&p, &model.hidden_kinds())) {
                model.set_kind_hidden(code, false);
            }
            model.open_set_problems(SetTarget::view(v));
            super::problems::focus_row(ui.ctx(), super::problems::row_id(&p));
        }
        Act::Problems => {
            // Show the editor's counted kinds before opening the set's filter.
            for code in hidden_reason_kinds(model, v) {
                model.set_kind_hidden(code, false);
            }
            model.open_set_problems(SetTarget::view(v));
        }
        Act::Mark(key, on, row) => model.mark_intended(key, on, &row),
        // `status_line` makes no other act.
        _ => {}
    }
}

/// How the set editor shares the view with the 3D preview panel.
#[derive(Debug, Clone, Copy, Default)]
pub struct View {
    /// The Preview button is offered: the app can draw the set on a mesh.
    pub switch: bool,
    /// The 3D panel shows this set: the slot rows are left out, the TruePBR settings stay.
    pub three_d: bool,
    /// The 3D preview's picked MATO record's `noiseUVScale`, where the XPMF card's Override starts (M8).
    pub noise_uv: Option<f32>,
}

pub fn draw(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    active: &crate::model::ResolvedSelection,
    thumbs: &mut ThumbCache,
    cmds: &mut SlotCmdState,
    drops: &mut DropState,
    view: View,
) {
    let selected = active.view();
    super::row_reveal::take(
        ui.ctx(),
        &mut model.nav,
        active.target.as_ref(),
        selected.filter(|_| !view.three_d).map(|v| v.id.as_str()),
    );
    let Some(v) = selected else {
        ui.weak("This set is no longer in the plan.");
        return;
    };
    // Review E4: the first line, in both views, above the scrolling column so it stays in sight.
    let status = if view.switch {
        super::set_preview::beside_button(ui, model, |ui, model| status_line(ui, model, v))
    } else {
        status_line(ui, model, v)
    };
    let assign_focus = egui::Id::unique(ASSIGN_FOCUS);
    if view.three_d {
        // 3D (AG132): the set's 3D view takes the rest of this pane (`ui::centre`); the TruePBR settings and the skin
        // card are in the TruePBR settings… window, as are the CS PBR section and the complex material card, so an edit
        // still shows live in 3D.
        // No Output files group here either: the viewport's share of the centre is pinned (`set_preview_layout`).
        head(ui, model, v, view);
        // No slot rows here: a waiting Assign… focus is dropped.
        ui.data_mut(|d| d.remove::<egui::Id>(assign_focus));
        if let Some(a) = status {
            status_act(ui, model, v, a);
        }
        return;
    }
    // `size_of` needs the model mutably, which the drawing below does not have.
    let sizes: HashMap<String, SizeEst> = v
        .members
        .iter()
        .filter_map(|k| model.size_of(k).map(|e| (k.clone(), e)))
        .collect();
    let mut acts: Vec<Act> = status.into_iter().collect();
    // Item 17: where a file from Explorer was dropped this frame, if one waits for a slot card.
    let drop_at = drops.file.as_ref().and_then(|f| f.pos);
    let off = model.sets_read_only_reason();
    let editable = off.is_none();
    let why = off.unwrap_or_default();
    // Note FB2 (amendment C): one column, as the texture settings panel: the name box, the slot rows at full width,
    // then the tabs and groups. Nothing sits beside the rows, so nothing can cover them. ui-rules 3.2 (CC21, Note JI7):
    // a bar drawn without hover. Note RI: sideways too, for a centre narrower than a card or the rows.
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    // The rows' width as it is beside the vertical bar, shown or not, so the bar can't change the layout that makes it
    // come and go. The bar senses its full width over the content's right edge: the Status dot keeps clear of it, or its
    // hover would go to the bar.
    let bar = &ui.spacing().scroll;
    let bar_w = bar.allocated_width() + bar.bar_width + bar.bar_outer_margin;
    let rows_w = (ui.available_width() - bar_w).max(ROWS_LEAST);
    let mut area = egui::ScrollArea::both()
        .id_salt("centre-set")
        .auto_shrink([false, false]);
    // Go to set's scroll to its row (`row_reveal`) still wins: egui applies this offset as the area begins and a
    // scroll request as it ends.
    if super::take_scroll_reset(ui.ctx()) {
        area = area.vertical_scroll_offset(0.0);
    }
    let out = area.show(ui, |ui| {
        head(ui, model, v, view);
        if v.is_group() {
            ui.label("This shader group has no 3D preview, JSON files or mesh lookup.");
        }
        outputs(ui, model, v);
        // The skin `_wet` and `_detail_n` cards belong to an Advanced skin set only.
        let cells = editor_cells(v);
        rows(
            ui,
            model,
            (v, &cells),
            (&mut *thumbs, &mut acts),
            drop_at,
            &sizes,
            rows_w,
        );
        slot_note(ui, drops, &v.id, doc_rev(model));
        unslotted(ui, model, (v, &cells), &sizes, rows_w, &mut acts);
        shared_rows(ui, model, v, thumbs, &why, &mut acts);
        ui.add_space(6.0);
        // A2: a normal button, not stretched across the justified column.
        ui.horizontal(|ui| {
            ui.add_enabled_ui(editable && !v.is_group(), |ui| {
                if ui.button("Slot commands…").clicked() {
                    cmds.open = Some(v.id.clone());
                }
            })
            .response
            .on_disabled_hover_text(if v.is_group() {
                crate::model::sets::GROUP_SLOTS
            } else {
                &why
            });
        });
        under_grid(ui, v);
        ui.add_space(6.0);
        if !v.is_group() {
            tabs(ui, model, v, view.noise_uv);
        }
    });
    #[cfg(feature = "test-hooks")]
    ui.data_mut(|d| {
        d.insert_temp(
            egui::Id::unique("set-editor-observed-offset"),
            out.state.clamped_offset().y,
        )
    });
    #[cfg(not(feature = "test-hooks"))]
    let _ = out;
    super::row_reveal::end(ui.ctx());
    // The slot rows took a waiting Assign… focus, or it has no Assign… to go to (a filled slot): either way it is gone.
    ui.data_mut(|d| d.remove::<egui::Id>(assign_focus));
    let (mut select, mut expand) = (None, None);
    for a in acts {
        let retry = model.last_plan_failed()
            && matches!(
                a,
                Act::Format(..)
                    | Act::Alpha(..)
                    | Act::Resize(..)
                    | Act::Parallax(..)
                    | Act::Fill(_, _, Some(_))
                    | Act::ChannelHelper(..)
            );
        match a {
            Act::Select(k) => select = Some(k),
            Act::Expand(k) => expand = Some(k),
            Act::Format(k, f, t) => model.set_format(&k, f, t),
            Act::Alpha(k, p) => model.set_alpha(&k, p),
            Act::ClearAlpha(k) => model.clear_alpha(&k),
            Act::Resize(k, mode) => model.set_own_size(&k, mode),
            Act::ClearResize(k) => model.clear_own_size(&k),
            Act::Parallax(k, on) => model.set_field(&k, "alpha.parallax", serde_json::json!(on)),
            Act::ParallaxReset(k) => model.clear_field(&k, "alpha.parallax"),
            Act::Fill(k, role, v) => model.set_pack_fill(&k, role, v),
            Act::ChannelHelper(k, c, h) => model.set_channel_helper(&k, c, h.as_deref()),
            Act::AskOriginal(set, n) => model.ask_original_textures(&set, n),
            Act::Slot(a) => super::slot_commands::run(model, cmds, drops, a),
            Act::OpenSet(id) => {
                // The link source owns a planned member output; a key-less view has no members.
                if let Some(key) = views(model)
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| s.key.clone())
                {
                    model.select_set(&key);
                }
            }
            Act::FileDrop(set, slot) => file_drop(model, drops, &set, slot),
            Act::StopSharing(set, item) => {
                let done = model.stop_sharing(&set, &item);
                answer(drops, set, done, doc_rev(model));
            }
            Act::RemoveMember(set, item) => {
                let done = model.remove_member(&set, &item);
                answer(drops, set, done, doc_rev(model));
            }
            a @ (Act::Reason(_) | Act::Problems | Act::Mark(..)) => status_act(ui, model, v, a),
        }
        // An identical document makes no undo step and starts no plan, but the user can still retry.
        if retry && model.last_plan_failed() {
            model.replan();
        }
    }
    select_or_expand(ui, model, &v.id, select, expand);
}

/// The least room for the output prefix beside the mesh's settings button: its arrow and a few letters.
const PREFIX_LEAST: f32 = 60.0;

/// The input name box (the set's one name, C14), the output prefix, the Match row (2D), the output name and the
/// delete-section warnings, then a separator above the 2D slot rows.
fn head(ui: &mut egui::Ui, model: &mut AppModel, v: &SetView, view: View) {
    let plus = !view.three_d && super::input_name::offers_add(model, v);
    ui.horizontal_wrapped(|ui| {
        // On the mesh the settings button keeps its place in the row, and the name gives way.
        let settings = view
            .three_d
            .then(|| super::set_preview::settings_button(ui, model, v))
            .flatten();
        let reserve = settings.as_ref().map_or(0.0, |b| b.width);
        super::input_name::picker(ui, model, v, !view.three_d, plus, reserve);
        if let Some(b) = &settings {
            super::set_preview::settings_toggle(ui, model, b);
        } else if plus {
            super::input_name::add_match(ui, model, v);
        }
        // The prefix error is a PGPatcher JSON fact: any JSON set shows it. The arrow names where files go, so only a
        // set whose files are written under the prefix draws it (review E13, C14).
        if shows_json_panel(v, model.target) {
            match (&v.prefix, &v.prefix_error) {
                // On the mesh it stays in the row: a row of its own would come off the mesh.
                (Some(p), _) if (v.pbr || model.renames_outputs(v)) && view.three_d => {
                    // Whole points: egui rounds a cell up to 1/32, and that would push the mesh's edge out.
                    let room = ui.available_size_before_wrap().x.floor();
                    if room >= PREFIX_LEAST {
                        let size = egui::vec2(room, ui.spacing().interact_size.y);
                        let line = egui::Layout::left_to_right(egui::Align::Center);
                        ui.allocate_ui_with_layout(size, line, |ui| {
                            let text = egui::RichText::new(format!("→ {p}")).weak();
                            ui.add(egui::Label::new(text).truncate());
                        });
                    }
                }
                (Some(p), _) if v.pbr || model.renames_outputs(v) => {
                    // One long word wrapped at the full row's width from where the arrow stands. Cut, it is whole on hover.
                    let text = egui::RichText::new(format!("→ {p}")).weak();
                    ui.add(egui::Label::new(text).truncate());
                }
                (Some(_), _) => {}
                (_, Some(e)) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                _ => {
                    ui.weak("");
                }
            };
        }
    });
    if !view.three_d {
        super::match_row::draw(ui, model, v);
    }
    // F3b: the set's output name, or why it is ignored.
    let mut clear_name = false;
    if let Some(n) = &v.output_name {
        ui.horizontal_wrapped(|ui| {
            if model.renames_outputs(v) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("Output name {n:?} is ignored on a PBR set; use Rename"),
                );
            } else {
                ui.weak(format!("Outputs named {n}"));
            }
            let off = model.sets_read_only_reason();
            let b = ui.add_enabled(off.is_none(), egui::Button::new("Clear").small());
            clear_name = super::off_hover(b, off.as_deref()).clicked();
        });
    }
    if clear_name {
        model.clear_output_name(&v.id);
    }
    // G6: a delete section that matches this set's textures deletes the shapes the set is for.
    for h in crate::model::sections::delete_hits(model)
        .iter()
        .filter(|h| engine::sets::same_id(&h.set_id, &v.id))
    {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!(
                    "⚠ Delete section {} deletes this set's shapes: {}",
                    h.section + 1,
                    h.why
                ),
            );
            if ui.small_button("Open the JSON editor").clicked() {
                super::after_commit(ui.ctx(), model, AppModel::open_json_editor);
            }
        });
    }
    if !view.three_d {
        ui.separator();
    }
}

/// The first line of an open Output files group: what its header counts (final wave Group 2, a proposed string).
pub const OUTPUTS_COUNT_NOTE: &str =
    "The count is of the files at these paths now, whichever export wrote them.";

struct OutputLine {
    visible: Arc<egui::RichText>,
    full: Arc<egui::RichText>,
    name: String,
    reveal: String,
}

/// Review E13: the files this set's own members write, in a group closed by default. Its header counts the files at
/// these paths now, whichever export wrote them (`stat_is_file` is cached with a TTL, so the closed header costs no
/// stat per frame); an open group says so, then lists each file with a Show in Explorer button once it exists. The
/// lines are built only while the group is open.
fn outputs(ui: &mut egui::Ui, model: &mut AppModel, v: &SetView) {
    let files = set_outputs(v);
    let n = files.len();
    let on_disk = files
        .iter()
        .filter(|(_, _, p)| model.stat_is_file(p))
        .count();
    let summary_key = egui::Id::unique(("output-summary", n, on_disk));
    let summary = super::paint_cached(ui.ctx(), summary_key, || {
        #[cfg(feature = "test-hooks")]
        super::paint_counts::Work::OutputSummary.built();
        let text = if n == 0 {
            "none".to_string()
        } else if on_disk == n {
            format!("{n}, all on disk")
        } else if on_disk == 0 {
            format!("{n}, none on disk")
        } else {
            format!("{on_disk} of {n} on disk")
        };
        Arc::new(egui::RichText::new(text).weak())
    });
    let id = ui.scope_id().with(("set-outputs", &v.id));
    let mut reveal = None;
    super::group::group_impl(
        ui,
        id,
        "Output files",
        (Some(summary), None),
        false,
        false,
        |ui| {
            if files.is_empty() {
                ui.weak("Nothing is written for this set.");
                return;
            }
            ui.weak(OUTPUTS_COUNT_NOTE);
            let root_key = egui::Id::unique((
                "output-root",
                model.root.as_ref().map(|p| p.as_os_str()),
                model.export_folder_ref().map(|p| p.as_os_str()),
            ));
            let root = super::paint_cached(ui.ctx(), root_key, || Arc::new(model.export_root()));
            for (kind, item, abs) in files {
                let member_name = kind
                    .is_none()
                    .then(|| model.item(item).map_or("File", |i| i.name.as_str()));
                let key = root_key.with((
                    abs.as_os_str(),
                    kind,
                    item,
                    member_name,
                    kind.and_then(|k| v.group_title(k)),
                    v.rfaos,
                    v.shader.as_ref().map(|s| &s.shader),
                ));
                let line = super::paint_cached(ui.ctx(), key, || {
                    #[cfg(feature = "test-hooks")]
                    super::paint_counts::Work::OutputLine.built();
                    let label = kind.map_or_else(
                        || member_name.unwrap_or("File"),
                        |k| v.row_title(k, &SlotShown::Own { item }),
                    );
                    let rel = abs.strip_prefix(root.as_path()).unwrap_or(abs);
                    let full = abs.display().to_string();
                    let visible = format!("{label}: {}", rel.to_string_lossy().replace('/', "\\"));
                    Arc::new(OutputLine {
                        visible: Arc::new(egui::RichText::new(visible)),
                        name: format!("{label}: {full}"),
                        reveal: format!("Show {full} in Explorer"),
                        full: Arc::new(egui::RichText::new(full)),
                    })
                });
                egui::Sides::new().shrink_left().truncate().show(
                    ui,
                    |ui| {
                        let r = ui
                            .add(
                                egui::Label::new(line.visible.clone())
                                    .truncate()
                                    .show_tooltip_when_elided(false),
                            )
                            .on_hover_text(line.full.clone());
                        // The name keeps the whole path when the line is cut short.
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Label, true, &line.name)
                        });
                    },
                    |ui| {
                        if model.stat_is_file(abs) {
                            let scroll = ui.spacing().scroll;
                            ui.add_space(
                                scroll.bar_width
                                    + scroll.bar_outer_margin
                                    + ui.spacing().item_spacing.x,
                            );
                            let r = ui.small_button("Show in Explorer");
                            // Named by the whole path: two outputs can share a file name (final wave Group 5).
                            r.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, &line.reveal)
                            });
                            if r.clicked() {
                                reveal = Some(abs.clone());
                            }
                        }
                    },
                );
            }
        },
    );
    if let Some(p) = reveal {
        if let Err(e) = model.reveal(&p) {
            model.status_line = e;
        }
    }
}

/// The set editor's tab (Note JI2): kept in egui memory only, never in gui.toml (spec 2.6, review finding 9).
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SetTab {
    #[default]
    Main,
    AlsoExport,
}

const TAB_ID: &str = "set-editor-tab";
/// Set with the tab by Review's link: the tab row scrolls to the top once, so the recipe is in view.
const SCROLL_ID: &str = "set-editor-tab-scroll";

pub(super) fn show_main_tab(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::unique(TAB_ID), SetTab::Main);
        d.remove::<bool>(egui::Id::unique(SCROLL_ID));
    });
}

/// Show set `id`'s editor on its main tab and ask for focus on its `field` (Fix path, Edit match…): Preview goes off so
/// the editor is drawn, and `pgp_fields` takes the one-shot request.
pub(super) fn focus_set_field(ctx: &egui::Context, model: &mut AppModel, id: &str, field: &str) {
    model.set_preview_on(false);
    show_main_tab(ctx);
    let at = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        d.insert_temp(
            egui::Id::unique(super::problems::FOCUS_FIELD),
            (id.to_string(), field.to_string(), at),
        )
    });
}

/// Open the set editor on its Also export tab, scrolled to it (Review's "Recipe settings…", Note JI2).
pub fn show_also_tab(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::unique(TAB_ID), SetTab::AlsoExport);
        d.insert_temp(egui::Id::unique(SCROLL_ID), true);
    });
}

/// The tabs under the slot rows (C6, R12; Note FB2): Material on a JSON set or Set on any other, then Also export
/// (Note JI2).
fn tabs(ui: &mut egui::Ui, model: &mut AppModel, v: &SetView, noise_uv: Option<f32>) {
    let json = shows_json_panel(v, model.target);
    let id = egui::Id::unique(TAB_ID);
    let was = ui.data(|d| d.get_temp::<SetTab>(id)).unwrap_or_default();
    let mut tab = was;
    let row = ui.horizontal(|ui| {
        ui.selectable_value(
            &mut tab,
            SetTab::Main,
            if json { "Material" } else { "Set" },
        );
        ui.selectable_value(&mut tab, SetTab::AlsoExport, "Also export");
        // C14 (Note FB2): the name box above names the set, so the Material tab has no name line; its JSON editor
        // button sits on the tab row. G3: the whole file, every set and the delete sections, in a centre tab (Note FB7).
        if json && tab == SetTab::Main {
            ui.add_space(8.0);
            if ui
                .small_button("PGPatcher JSON editor…")
                .accessible_name("Material: PGPatcher JSON editor…")
                .on_hover_text(
                    "Every set's entry and the delete sections of the PGPatcher JSON, in one view",
                )
                .clicked()
            {
                super::navigate(ui.ctx(), model, |_, m| m.open_json_editor());
            }
        }
    });
    // A request made on the frame the editor opens wins over `View::to_top`'s offset (the area applies it last).
    if ui
        .data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(SCROLL_ID)))
        .is_some()
    {
        row.response.scroll_to_me(Some(egui::Align::TOP));
    }
    if tab != was {
        // The box being typed in is drawn once more, and commits, before its tab goes.
        super::navigate(ui.ctx(), model, move |ctx, _| {
            ctx.data_mut(|d| d.insert_temp(id, tab));
        });
        tab = ui.data(|d| d.get_temp::<SetTab>(id)).unwrap_or_default();
    }
    ui.separator();
    if tab == SetTab::AlsoExport {
        super::also_tab::body(ui, model, v);
        return;
    }
    // Note RI4: by the centre's least width the EDID box and the Advanced skin rows are a little wider than the tab.
    if ui.available_width() < NARROW_TAB {
        let s = ui.spacing_mut();
        s.text_edit_width = 240.0;
        s.item_spacing.x = SPACING;
        s.indent = 12.0;
    }
    super::cs_pbr::card(ui, model, v);
    super::xpmf::card(ui, model, v, noise_uv);
    // K12: on a JSON set that is not PBR Landscape the CS PBR records sit between the visual and the Advanced TruePBR
    // settings; `pgp_panel` (a PBR Landscape set's) draws both halves itself.
    let split = json && !(model.target == Target::Cs && crate::model::sets::is_pbr_landscape(v));
    if split {
        super::pgp_fields::panel_main(
            ui,
            model,
            &super::pgp_fields::context_of(model, &v.id, Some(v)),
        );
        super::cs_pbr::section(ui, model, v);
        super::pgp_fields::advanced_of(ui, model, v);
    } else if json {
        super::cs_pbr::pgp_panel(ui, model, v);
    }
    if v.skin {
        super::skin_card::card(ui, model, v);
    }
    super::cm_card::section(ui, model, v);
    if !split {
        super::cs_pbr::section(ui, model, v);
    }
}

/// Item 17: a file from Explorer dropped on slot `slot` of `set`. The drop is taken (its folder is not opened); a
/// filled slot asks Replace / Cancel as a texture dragged onto the set does, anything refused is the error line.
fn file_drop(model: &mut AppModel, drops: &mut DropState, set: &str, slot: SlotKind) {
    let Some(f) = drops.file.take() else { return };
    let r = model.drop_file_on_slot(set, slot, &f.paths);
    let rev = doc_rev(model);
    let line = |text: String, error: bool| SlotNote {
        set: set.to_string(),
        text,
        error,
        rev,
    };
    drops.slot_note = match r.outcome {
        crate::model::sets::DropOutcome::Refused(why) => Some(line(why, true)),
        crate::model::sets::DropOutcome::AskReplace { kind, existing } => {
            if let Some(item) = r.item {
                drops.pending = Some(Pending::Replace {
                    item,
                    set: set.to_string(),
                    kind,
                    existing,
                    choice: crate::model::sets::DropChoice::Move,
                });
            }
            r.note.map(|n| line(n.into(), false))
        }
        // `drop_choice` with Move never asks the Share / Duplicate choice.
        _ => r.note.map(|n| line(n.into(), false)),
    };
}

/// The line under the slot cards after a ✕: why it was refused, or none once it went through.
fn answer(drops: &mut DropState, set: String, done: Result<(), String>, rev: u64) {
    match done {
        Ok(()) => drops.end_note(&set),
        Err(text) => {
            drops.slot_note = Some(SlotNote {
                set,
                text,
                error: true,
                rev,
            });
        }
    }
}

fn doc_rev(model: &AppModel) -> u64 {
    model
        .sets_doc
        .as_ref()
        .map_or(0, crate::sets_doc::SetsDoc::rev)
}

/// Item 17: the last file drop's error or note, or a refused ✕, under the slot cards of the set it was for.
fn slot_note(ui: &mut egui::Ui, drops: &DropState, set: &str, rev: u64) {
    let note = drops.slot_note.as_ref();
    // A refusal is about the document it was said over: an unpin or an Undo since may have lifted it.
    if let Some(n) = note.filter(|n| n.set == set && (!n.error || n.rev == rev)) {
        if n.error {
            ui.colored_label(ui.visuals().error_fg_color, &n.text);
        } else {
            ui.weak(&n.text);
        }
    }
}

/// The recipe lines and what matches nothing (the set's problems are on the status line, review E4).
fn under_grid(ui: &mut egui::Ui, v: &SetView) {
    if v.key.is_empty() {
        return;
    }
    for r in &v.recipes {
        ui.add_space(4.0);
        recipe(ui, r);
    }
    for m in &v.missing {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!("no file matches {}", m.text()),
        );
    }
}

fn recipe(ui: &mut egui::Ui, r: &RecipeReport) {
    let (word, color) = (status_word(r.status), status_colour(r.status, ui.visuals()));
    let file = r.output.rsplit('/').next().unwrap_or(&r.output);
    let line = egui::RichText::new(format!("{file}: {word}"));
    ui.label(match color {
        Some(c) => line.color(c),
        None => line,
    });
    if let Some(reason) = &r.reason {
        ui.label(egui::RichText::new(reason).small());
    }
    for (i, (name, p)) in ["R", "G", "B", "A"].iter().zip(&r.channels).enumerate() {
        if !p.is_empty() {
            let text = match r.subtype.definition().and_then(|d| d.neutral[i]) {
                Some(n) if p.starts_with("default:") => format!("{name}: neutral {n}"),
                _ => format!("{name}: {}", channel_text(p)),
            };
            ui.label(egui::RichText::new(text).small());
        }
    }
}

/// Note RI: how the slot rows stand in the width there is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum RowShape {
    /// Slot · thumbnail · File · Size · Alpha · Format · Status.
    Line,
    /// The file under the slot's name.
    Stacked,
    /// Thumbnail, name, file and status; Size, Alpha and Format on a second line.
    TwoLines,
}

/// The shape of rows `width` wide whose controls and status take `right` with the gaps between them. It asks nothing a shape
/// changes (what the rows drew, the scroll bar), so a width has one shape and the frame it comes in decides it.
fn row_shape(width: f32, right: f32) -> RowShape {
    let stacked = SLOT_W + THUMB + right + 2.0 * SPACING;
    if width >= stacked + FILE_MIN + SPACING {
        RowShape::Line
    } else if width >= stacked {
        RowShape::Stacked
    } else {
        RowShape::TwoLines
    }
}

/// Layout v2 A2, Notes NZ3, RI: one row per slot, in PGPatcher slot order, `width` wide.
fn rows(
    ui: &mut egui::Ui,
    model: &AppModel,
    (v, cells): (&SetView, &[SlotCell]),
    (thumbs, acts): (&mut ThumbCache, &mut Vec<Act>),
    drop_at: Option<egui::Pos2>,
    sizes: &HashMap<String, SizeEst>,
    width: f32,
) {
    let has_job = |c: &SlotCell| own_item(model, v, c).is_some_and(|i| i.job.is_some());
    let first_job = cells.iter().position(has_job);
    // Only the Diffuse row has an alpha combo (`row`).
    let alpha = cells
        .iter()
        .any(|c| c.kind == SlotKind::Diffuse && has_job(c));
    let packed = cells
        .iter()
        .any(|c| has_job(c) && own_item(model, v, c).is_some_and(|i| i.kind == ItemKind::Packed));
    // A packed output's channel names stand in the Alpha column (Note PA2).
    let alpha_w = if alpha || packed { ALPHA_W } else { 0.0 };
    let size_w = if first_job.is_some() { SIZE_MIN } else { 0.0 };
    let format_w = if packed { FILL_LINE_W } else { COMBO_W };
    let noted = cells.iter().any(|c| lock_unwritten(model, v, c.kind));
    let status_w = STATUS_W + if noted { LOCK_NOTE_W } else { 0.0 };
    let right = size_w + alpha_w + format_w + status_w + 3.0 * SPACING;
    let shape = row_shape(width, right);
    let wide = width >= WIDE_ROWS;
    // What the last frame's rows teach the next is kept per layout: a wide title next to a File cell sized without it would
    // be a frame too wide.
    let layout = (&v.id, shape, wide);
    // One Grid for every layout: egui draws a new one disabled for a pass, which would end what is being typed. The pass
    // that still has the other layout's column widths is not shown.
    let layout_id = egui::Id::unique(("slot-rows-layout", &v.id));
    let was = ui.data(|d| d.get_temp::<(RowShape, bool)>(layout_id));
    let changed = was.is_some_and(|w| w != (shape, wide));
    if was != Some((shape, wide)) {
        ui.data_mut(|d| d.insert_temp(layout_id, (shape, wide)));
    }
    if changed {
        ui.request_discard("another layout of the slot rows");
    }
    // The stretchy cell and its least width: the File cell, or the one that holds the slot's name and its file.
    let (columns, least, row_gap) = match shape {
        RowShape::Line => (7, FILE_MIN, 4.0),
        RowShape::Stacked => (6, SLOT_W, 4.0),
        RowShape::TwoLines => (1, SLOT_W, 8.0),
    };
    let gaps = (columns - 1) as f32 * SPACING;
    // It takes what the other columns leave: their widest content last frame, plus the spacing.
    let others_id = egui::Id::unique(("slot-rows-others", layout));
    let others = ui.data(|d| d.get_temp::<[f32; 6]>(others_id));
    let file_w = others.map_or(least, |w| (width - w.iter().sum::<f32>() - gaps).max(least));
    // The format cells' base widths (the combo at `COMBO_W`) of last frame: what a combo may widen into never reads
    // the widths a widened combo made, so a frame's widths do not feed back into themselves.
    let base_id = egui::Id::unique(("slot-rows-base", layout));
    let base = ui.data(|d| d.get_temp::<[f32; 6]>(base_id));
    let free = base.map_or(0.0, |b| {
        (width - b.iter().sum::<f32>() - gaps - least).max(0.0)
    });
    let room = RowRoom {
        shape,
        width,
        file_w,
        free,
        format_base: base.map_or(0.0, |b| b[4]),
        alpha_w,
        status_w,
        wide,
        headed: false,
    };
    let mut widths = [0.0f32; 6];
    let mut base_widths = [0.0f32; 6];
    // In a `Ui` of its own, so the discarded pass doesn't tell the scroll area how wide its rows were: the area would show
    // its sideways bar in the pass that is shown.
    let mut grid = ui.new_child(egui::UiBuilder::new());
    egui::Grid::new(("slot-rows", &v.id))
        .num_columns(columns)
        .striped(true)
        .spacing([SPACING, row_gap])
        .min_col_width(0.0)
        .show(&mut grid, |ui| {
            // The row takes the right-click; its labels are not selectable, so they do not take it.
            ui.style_mut().interaction.selectable_labels = false;
            // E17: the labels of the columns, in one line above the rows. No row with a format combo, no heading.
            if first_job.is_some() && shape != RowShape::TwoLines {
                heading(ui, "Slot");
                heading(ui, "");
                if shape == RowShape::Line {
                    heading(ui, "File");
                }
                heading(ui, "Size");
                heading(ui, if alpha { "Alpha" } else { "" });
                heading(ui, "Format");
                heading(ui, "");
                ui.end_row();
            }
            for (n, cell) in cells.iter().enumerate() {
                let size = cell.fill.item().and_then(|i| sizes.get(i));
                let room = RowRoom {
                    headed: first_job == Some(n),
                    ..room
                };
                let s = SlotRow::of(model, v, cell, size);
                let w = row(ui, &s, thumbs, acts, drop_at, room);
                for (a, b) in widths.iter_mut().zip(w.widths) {
                    *a = a.max(b);
                }
                for (a, b) in base_widths.iter_mut().zip(w.base_widths) {
                    *a = a.max(b);
                }
            }
        });
    let mut used = grid.min_rect();
    if changed {
        used.max.x = used.max.x.min(used.min.x + width);
    }
    ui.advance_cursor_after_rect(used);
    ui.data_mut(|d| {
        d.insert_temp(others_id, widths);
        d.insert_temp(base_id, base_widths);
    });
    link_only_rows_ui(ui, model, v, cells, acts);
}

/// The label of a column of the slot rows.
fn heading(ui: &mut egui::Ui, text: &str) {
    if text.is_empty() {
        ui.allocate_space(egui::Vec2::ZERO);
    } else {
        ui.label(egui::RichText::new(text).small());
    }
}

/// Note NS14: a stored `slotN` link or clear that no card displays gets a line with **Unlink** (or **Restore**), after
/// the shader's rows. The label truncates and the button stays inside the panel; each row's widgets are keyed by set
/// and slot, so a row that goes away does not hand its focus to the next slot's.
fn link_only_rows_ui(
    ui: &mut egui::Ui,
    model: &AppModel,
    v: &SetView,
    cells: &[SlotCell],
    acts: &mut Vec<Act>,
) {
    let mut rows = link_only_rows(v, cells).peekable();
    if rows.peek().is_none() {
        return;
    }
    let writes = writes_entry(model, v);
    for LinkOnly { n, path } in rows {
        let name = v.slot_name(n);
        let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
        let cleared = path.is_empty();
        ui.push_id(("slot-link-only", v.id.as_str(), n), |ui| {
            // The editor's scroll bar floats over the right edge: keep the button clear of it, as `shared_rows` does.
            let s = &ui.spacing().scroll;
            let gutter = s.bar_width + s.bar_outer_margin + ui.spacing().item_spacing.x;
            ui.set_max_width(ui.available_width() - gutter);
            egui::Sides::new().shrink_left().truncate().show(
                ui,
                |ui| {
                    let text = if cleared {
                        format!("Slot {n} ({name}): (cleared)")
                    } else {
                        format!("Slot {n} ({name}): {file} · linked")
                    };
                    let r = ui.add(egui::Label::new(text).truncate());
                    let gone = v.linked.get(&n).is_some_and(|l| l.broken.is_some());
                    if !cleared {
                        r.on_hover_ui(|ui| {
                            ui.label(if writes && !gone {
                                format!("PGPatcher reads {path} for this slot.")
                            } else {
                                format!("Stored as {path}.")
                            });
                        });
                    }
                },
                |ui| {
                    let (button, hover) = if cleared {
                        (
                            "Restore",
                            "Remove the clear. The slot goes back to what this set gives.",
                        )
                    } else {
                        (
                            "Unlink",
                            "Remove the link. The slot goes back to what this set gives.",
                        )
                    };
                    let off = model.slot_command_off(v, n);
                    let r = ui
                        .add_enabled(off.is_none(), egui::Button::new(button).small())
                        .on_hover_text(hover)
                        .on_disabled_hover_text(off.as_deref().unwrap_or_default());
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            r.enabled(),
                            format!("{button} slot {n} ({name})"),
                        )
                    });
                    if r.clicked() {
                        acts.push(Act::Slot(MenuAction::Slot {
                            set: v.id.clone(),
                            n,
                            cmd: SlotCommand::RemoveSlotKey,
                        }));
                    }
                },
            );
            if let Some(why) = v.linked.get(&n).and_then(|l| l.broken.as_ref()) {
                broken_line(ui, why);
            }
            path_hint(ui, model, v, n, acts);
            if !writes {
                let what = if cleared { "clear" } else { "link" };
                ui.weak(if record_fill_blocked(model, v, n) {
                    format!(
                        "This set writes no entry; the {what} keeps a record from filling slot {n}."
                    )
                } else {
                    "This set writes no entry.".to_string()
                });
            }
        });
    }
}
/// What a slot row has to size its cells by, from the rows' width and the last frame's widths (`rows`).
#[derive(Clone, Copy)]
struct RowRoom {
    shape: RowShape,
    /// The rows' width.
    width: f32,
    /// The width of the cell that holds the file's name.
    file_w: f32,
    /// What the row's cells can still take beyond their base widths before that cell goes under its least width.
    free: f32,
    /// The Format column's base width.
    format_base: f32,
    /// The Alpha and the Status column's widths where the controls have a line of their own.
    alpha_w: f32,
    status_w: f32,
    /// The rows are `WIDE_ROWS` wide.
    wide: bool,
    /// The first row with controls: where they have a line of their own, their headings stand over it.
    headed: bool,
}

/// The widths a row drew: its cells' (`widths`, the Format cell with its combo as drawn) and the same with every
/// format combo at `COMBO_W` (`base_widths`).
struct RowWidths {
    widths: [f32; 6],
    base_widths: [f32; 6],
}

/// The texture `cell`'s row is about: the fill's, but none under a link, which shows another set's file.
fn row_item<'a>(v: &SetView, cell: &'a SlotCell) -> Option<&'a str> {
    let linked = matches!(slot_shown(v, cell.kind), SlotShown::Linked(_));
    cell.fill.item().filter(|_| !linked)
}

/// The slot's own item when its row draws that item's controls: not a link, not a borrowed file (the one rule for the
/// heading, the format combo and the alpha combo).
fn own_item<'a>(model: &'a AppModel, v: &SetView, cell: &SlotCell) -> Option<&'a TextureItem> {
    let own = matches!(cell.fill, SlotFill::Own { .. });
    row_item(v, cell)
        .filter(|_| own)
        .and_then(|k| model.item(k))
}

fn pgp_keeps(v: &SetView, slot: SlotKind) -> bool {
    slot.game_slot().is_some_and(|n| pgp_locked(&v.settings, n))
}

/// A4: only a set that writes JSON gives PGPatcher the lock (review M2); otherwise the row has a note.
fn lock_unwritten(model: &AppModel, v: &SetView, slot: SlotKind) -> bool {
    pgp_keeps(v, slot) && !is_json_set(v, model.target)
}

/// What a Size or Format combo is keyed by (with its set) and named after: the slot of a row, the file of a member no
/// row shows (Note RJ17).
#[derive(Clone, Copy)]
struct CellNames<'a> {
    id: (&'a str, &'a str),
    name: &'a str,
}

/// A slot row as its cells read it.
struct SlotRow<'a> {
    model: &'a AppModel,
    v: &'a SetView,
    cell: &'a SlotCell,
    /// Review E1: what the exported JSON carries. A linked texture belongs to the other set, so a `Linked` row has no
    /// item: no thumbnail, format, alpha or status of its own, and no row to reveal.
    shown: SlotShown<'a>,
    title: &'a str,
    item_key: Option<&'a str>,
    item: Option<&'a TextureItem>,
    /// The set a borrowed file comes from.
    borrowed: Option<&'a str>,
    /// The slot's own item, while the row draws its controls.
    own_job: Option<(&'a TextureItem, &'a ResolvedJob)>,
    size: Option<&'a SizeEst>,
    /// PGPatcher keeps the slot's texture.
    lock_cross: bool,
    id: egui::Id,
}

impl<'a> SlotRow<'a> {
    fn of(
        model: &'a AppModel,
        v: &'a SetView,
        cell: &'a SlotCell,
        size: Option<&'a SizeEst>,
    ) -> Self {
        let slot = cell.kind;
        let shown = slot_shown(v, slot);
        let item_key = row_item(v, cell);
        let borrowed = match &cell.fill {
            SlotFill::Borrowed { from, .. } if item_key.is_some() => Some(from.as_str()),
            _ => None,
        };
        Self {
            model,
            v,
            cell,
            title: v.row_title(slot, &shown),
            shown,
            item_key,
            item: item_key.and_then(|k| model.item(k)),
            borrowed,
            own_job: own_item(model, v, cell).and_then(|i| Some((i, i.job.as_ref()?))),
            size,
            lock_cross: pgp_keeps(v, slot) && is_json_set(v, model.target),
            id: slot_row_id(&v.id, slot),
        }
    }

    /// Nothing to show: no file, no link, no record's path, and no PGPatcher lock, which is drawn on the thumbnail.
    fn is_empty(&self) -> bool {
        matches!(self.shown, SlotShown::Empty) && !self.lock_cross
    }

    /// The row's Size and Format: named for the slot.
    fn names(&self) -> CellNames<'a> {
        let slot = self
            .v
            .group_title(self.cell.kind)
            .unwrap_or_else(|| self.cell.kind.label());
        CellNames {
            id: (&self.v.id, slot),
            name: slot,
        }
    }
}

fn row(
    ui: &mut egui::Ui,
    s: &SlotRow,
    thumbs: &mut ThumbCache,
    acts: &mut Vec<Act>,
    drop_at: Option<egui::Pos2>,
    room: RowRoom,
) -> RowWidths {
    let (v, slot) = (s.v, s.cell.kind);
    // K1: a Grid cell cannot hold the whole row, so last frame's row rect takes the right-click (F3a Task 8) and the
    // Explorer drop (item 17). It is registered before the cells, so they keep their own clicks.
    if let Some(r) = ui.data(|d| d.get_temp::<egui::Rect>(s.id)) {
        let resp = ui.interact(r, s.id, egui::Sense::click());
        slot_menu(&resp, s.model, v, slot, acts);
        // The clipped rect: a row scrolled out of view takes no drop (trace-debug #51).
        if drop_at.is_some_and(|p| resp.interact_rect.contains(p)) {
            acts.push(Act::FileDrop(v.id.clone(), slot));
        }
    }
    let top = ui.cursor().min;
    let fills = s
        .own_job
        .filter(|(i, _)| i.kind == ItemKind::Packed)
        .map(|(i, _)| fill_rows(s.model, &i.key))
        .unwrap_or_default();
    let names_w = names_width(ui, &fills);
    let mut slot_w = 0.0;
    let named = |ui: &mut egui::Ui, w: f32, thumbs: &mut ThumbCache, acts: &mut Vec<Act>| {
        ui.vertical(|ui| {
            ui.set_width(w);
            title_cell(ui, s, Some(w));
            file_cell(ui, s, w, thumbs, acts);
        });
    };
    let ([size_w, alpha_w, format_w, format_base_w], status_w) = match room.shape {
        RowShape::Line => {
            slot_w = title_cell(ui, s, (!room.wide || s.v.is_group()).then_some(SLOT_W));
            thumbnail(ui, s, thumbs, acts);
            ui.vertical(|ui| {
                ui.set_width(room.file_w);
                file_cell(ui, s, room.file_w, thumbs, acts);
            });
            let controls = controls(ui, s, (fills, names_w), room, [0.0; 2], acts);
            (controls, status_cell(ui, s))
        }
        RowShape::Stacked => {
            if s.is_empty() {
                empty_cells(ui, s, room.file_w);
            } else {
                named(ui, room.file_w, thumbs, acts);
                thumbnail(ui, s, thumbs, acts);
            }
            let controls = controls(ui, s, (fills, names_w), room, [0.0; 2], acts);
            (controls, status_cell(ui, s))
        }
        RowShape::TwoLines => {
            ui.vertical(|ui| {
                ui.set_width(room.width);
                // A row without a file has one button, which stays beside the name: Assign… in line with the Format combos,
                // and Unlink at the right, as a link's file and set need the room.
                let button = s.item.is_none();
                let button_w = if button { COMBO_W + SPACING } else { 0.0 };
                let mut w = room.width - THUMB - button_w - room.status_w - 2.0 * SPACING;
                if button && !matches!(s.shown, SlotShown::Linked(_)) {
                    w = w.min((SIZE_MIN + room.alpha_w - THUMB).max(SLOT_W));
                }
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACING;
                    if s.is_empty() {
                        empty_cells(ui, s, w);
                    } else {
                        thumbnail(ui, s, thumbs, acts);
                        named(ui, w, thumbs, acts);
                    }
                    if button {
                        ui.vertical(|ui| {
                            ui.set_width(COMBO_W);
                            format_cell(ui, s, (vec![], 0.0), room, acts);
                        });
                    }
                    status_cell(ui, s);
                });
                if s.own_job.is_some() {
                    second_line(ui, s, (fills, names_w), room, acts);
                }
            });
            ([0.0; 4], 0.0)
        }
    };
    let rect = egui::Rect::from_min_max(top, ui.min_rect().max);
    ui.end_row();
    ui.data_mut(|d| d.insert_temp(s.id, rect));
    // A filled slot the shader cannot use stays at its place, outlined, and says why (F1 spec §5).
    if !s.cell.usable {
        ui.painter().rect_stroke(
            rect,
            2.0,
            egui::Stroke::new(2.0, AMBER),
            egui::StrokeKind::Outside,
        );
    }
    super::row_reveal::on_row(ui, &v.id, slot, s.item_key, rect);
    RowWidths {
        widths: [slot_w, THUMB, size_w, alpha_w, format_w, status_w],
        base_widths: [slot_w, THUMB, size_w, alpha_w, format_base_w, status_w],
    }
}

/// Note RI2: an empty slot's name in `w` and "empty" in the thumbnail's width, so the row is no taller than its name.
fn empty_cells(ui: &mut egui::Ui, s: &SlotRow, w: f32) {
    ui.vertical(|ui| {
        ui.set_width(w);
        title_cell(ui, s, Some(w));
    });
    ui.horizontal(|ui| {
        ui.set_width(THUMB);
        ui.weak("empty");
    });
}

/// Size, Alpha and Format on a line of their own, `room.width` wide, under their headings in the first such row.
fn second_line(
    ui: &mut egui::Ui,
    s: &SlotRow,
    fills: (Vec<FillRow>, f32),
    room: RowRoom,
    acts: &mut Vec<Act>,
) {
    let left = room.width - SIZE_MIN - 2.0 * SPACING;
    // The fill lines keep their width; their names keep theirs in what is left.
    let alpha_w = if fills.0.is_empty() {
        room.alpha_w
    } else {
        room.alpha_w.min(left - FILL_LINE_W)
    };
    let room = RowRoom {
        free: left - alpha_w - COMBO_W,
        format_base: COMBO_W,
        ..room
    };
    if room.headed {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SPACING;
            let alpha = if s.cell.kind == SlotKind::Diffuse {
                "Alpha"
            } else {
                ""
            };
            for (text, w) in [("Size", SIZE_MIN), (alpha, alpha_w), ("Format", COMBO_W)] {
                ui.vertical(|ui| {
                    ui.set_width(w);
                    heading(ui, text);
                });
            }
        });
    }
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = SPACING;
        controls(ui, s, fills, room, [SIZE_MIN, alpha_w], acts);
    });
}

/// The Slot cell: the title, dim when empty, wrapped at `wrap`. Returns its width.
fn title_cell(ui: &mut egui::Ui, s: &SlotRow, wrap: Option<f32>) -> f32 {
    let (model, v, cell, slot, title) = (s.model, s.v, s.cell, s.cell.kind, s.title);
    let locked = v.locked(slot);
    let text = if locked {
        format!("🔒 {title}")
    } else {
        title.to_string()
    };
    let text = egui::RichText::new(text);
    let text = if s.shown.is_filled() {
        text.strong()
    } else {
        text.weak()
    };
    // Laid out first: the cell is as tall as the title, or the Grid would centre a wrapped one by its first line.
    let (mode, max) = match wrap {
        None => (egui::TextWrapMode::Extend, f32::INFINITY),
        Some(w) => (egui::TextWrapMode::Wrap, w),
    };
    let text = egui::WidgetText::from(text).into_galley(ui, Some(mode), max, egui::TextStyle::Body);
    let title_size = egui::vec2(
        text.size().x,
        text.size().y.max(ui.spacing().interact_size.y),
    );
    let row_layout = egui::Layout::left_to_right(egui::Align::Center);
    let t = ui
        .allocate_ui_with_layout(title_size, row_layout, |ui| {
            ui.add(egui::Label::new(text).extend())
        })
        .inner;
    let slot_w = t.rect.width();
    let t = if locked {
        t.on_hover_text("Slot pinned (sdc): right-click to unpin")
    } else {
        t
    };
    // Note GI (X16): CS does not draw the projected detail normal in this build.
    let landscape = crate::model::xpmf_json::is_landscape(v);
    if slot == SlotKind::DetailNormal && landscape {
        t.clone().on_hover_text(DETAIL_NORMAL_HOVER);
    }
    // Owner A1-5 (Note DQ2): an Advanced Skin set with no RFAOS source keeps RMAOS; the title says why (the disabled
    // RFAOS option's hover is gone with the combo), in its AccessKit description too (rule 8).
    if slot == SlotKind::Rmaos
        && model.target == Target::Cs
        && v.shader
            .as_ref()
            .is_some_and(|p| p.shader == Shader::AdvancedSkin)
        && s.item
            .and_then(|i| i.job.as_ref())
            .and_then(|j| j.pack.as_ref())
            .is_some_and(|pk| pk.kind == RecipeKind::Rmaos)
        && s.item_key
            .is_some_and(|k| model.rfaos_unbuildable(k).is_some())
    {
        t.clone().on_hover_text(KEEPS_RMAOS);
        ui.ctx()
            .accesskit_node_builder(t.id, |b| b.set_description(KEEPS_RMAOS));
    }
    if let (false, Some(p)) = (cell.usable, &v.shader) {
        let what = slot
            .game_slot()
            .map_or_else(|| "this map".to_string(), |n| format!("slot {n}"));
        t.on_hover_text(format!(
            "{title}: the {} shader does not use {what}",
            p.shader.label(),
        ));
    }
    slot_w
}

/// The thumbnail: a click selects the texture, a double click expands it.
fn thumbnail(ui: &mut egui::Ui, s: &SlotRow, thumbs: &mut ThumbCache, acts: &mut Vec<Act>) {
    let (model, v, slot, title, item) = (s.model, s.v, s.cell.kind, s.title, s.item);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(THUMB, THUMB), egui::Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Image, true, format!("{title} thumbnail"))
    });
    slot_menu(&resp, model, v, slot, acts);
    // A PGPatcher-locked slot has one hover, the lock's, in place of the thumbnail's path.
    let resp = if s.lock_cross {
        pgp_lock_hover(resp, model, v, slot, acts)
    } else {
        resp
    };
    if ui.is_rect_visible(rect) {
        thumbs.paint(ui, item, rect, 2.0);
        if let Some(i) = item {
            ui.painter().rect_stroke(
                rect,
                2.0,
                egui::Stroke::new(1.0, border_of(ui, &i.status)),
                egui::StrokeKind::Inside,
            );
        }
        if s.lock_cross {
            pgp_lock_mark(ui, rect, resp.id.with("pgp-lock"));
        }
    }
    if let Some(i) = item.filter(|_| s.borrowed.is_none()) {
        let resp = if s.lock_cross {
            resp
        } else {
            resp.on_hover_text(&i.key)
        };
        if resp.double_clicked() {
            acts.push(Act::Expand(i.key.clone()));
        } else if resp.clicked() {
            acts.push(Act::Select(i.key.clone()));
        }
    }
}

/// The file's name, `w` wide (cut in the middle, the whole of it on hover), and a line of its weight, or "empty"; a
/// clashing slot lists both members under it.
fn file_cell(ui: &mut egui::Ui, s: &SlotRow, w: f32, thumbs: &mut ThumbCache, acts: &mut Vec<Act>) {
    let (model, v, cell, slot, shown) = (s.model, s.v, s.cell, s.cell.kind, &s.shown);
    match (shown, s.item) {
        (SlotShown::Linked(link), _) => linked_cell(ui, model, v, slot, link, acts),
        (_, Some(i)) => {
            let estimate = s.size;
            let size = s
                .size
                .map(|e| format!("{}×{} · {}", e.width, e.height, human(e.file_bytes())));
            let hover = match &size {
                Some(s) => format!("{}\n{s}", i.name),
                None => i.name.clone(),
            };
            let cut = fit_name(ui, "slot-files", &i.name, w);
            ui.add(egui::Label::new(egui::RichText::new(&*cut).small()).truncate())
                .on_hover_text(hover)
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &i.name));
            // The Size column holds an own file's dimensions.
            let line = match (size, estimate) {
                (Some(_), Some(e)) if s.own_job.is_some() => Some(human(e.file_bytes())),
                (s, _) => s,
            };
            if let Some(s) = line {
                ui.add(egui::Label::new(egui::RichText::new(s).small()).truncate());
            }
            if matches!(shown, SlotShown::Cleared { .. }) {
                let off = slot.game_slot().and_then(|n| model.slot_command_off(v, n));
                cleared_cell(ui, v, slot, &i.name, off.as_deref(), acts);
            }
        }
        // Note HG: a slot the set's record names that no set in the project writes counts as supplied.
        (_, None) => match slot.slot_number().and_then(|n| v.record_supplied.get(&n)) {
            Some(path) => {
                let name = path.rsplit('/').next().unwrap_or(path);
                ui.add(
                    egui::Label::new(egui::RichText::new(format!("From record: {name}")).weak())
                        .truncate(),
                )
                .on_hover_text(path);
            }
            None => {
                ui.weak("empty");
            }
        },
    }
    // Note AO7: both kinds of a shared slot (slot 7: `_cnr` and `_f`) are a conflict, not a silent pick: the row
    // names and shows both, and either can be taken out of the set here.
    if slot_clash_text(cell).is_some() {
        clash_rows(ui, model, v, cell, thumbs, acts);
    }
}

/// The `name` cell of slot row `s`. Note RI6: its ids hang on the slot, whatever the layout, so what is being typed there,
/// the focus and an open list outlive a change of layout.
fn input_cell<R>(
    ui: &mut egui::Ui,
    s: &SlotRow,
    name: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let cell = egui::UiBuilder::new()
        .scope_id(s.id.with(name))
        .layout(egui::Layout::top_down(egui::Align::Min));
    ui.scope_builder(cell, add)
}

/// Size, Alpha and Format, each a cell of the layout they are drawn in, Size and Alpha at least `least` wide. Returns
/// their widths, and Format's with its combo at `COMBO_W`.
fn controls(
    ui: &mut egui::Ui,
    s: &SlotRow,
    (fills, names_w): (Vec<FillRow>, f32),
    room: RowRoom,
    least: [f32; 2],
    acts: &mut Vec<Act>,
) -> [f32; 4] {
    let size = input_cell(ui, s, "size", |ui| {
        ui.set_min_width(least[0]);
        if let Some(own) = s.own_job {
            ui.spacing_mut().combo_width = if room.wide { SIZE_W } else { SIZE_MIN };
            size_cell(ui, s.model, s.names(), own, s.size, acts);
        }
    });
    let alpha = input_cell(ui, s, "alpha", |ui| {
        ui.set_min_width(least[1]);
        if let Some(own) = s.own_job.filter(|_| s.cell.kind == SlotKind::Diffuse) {
            alpha_cell(ui, s.model, (&s.v.id, None), own, acts);
        }
        // A packed output is never the Diffuse, so its channel names have the cell to themselves (Note PA2).
        if !fills.is_empty() {
            ui.allocate_space(egui::vec2(names_w + NAME_GAP - SPACING, 0.0));
        }
    });
    let [size_w, alpha_w] = [size, alpha].map(|r| r.response.rect.width());
    let (format_w, base_w) = format_cell(ui, s, (fills, names_w), room, acts);
    [size_w, alpha_w, format_w, base_w]
}

/// Format, or Assign… on an empty slot (R13: the slot's own menu); a packed output's fills under it. Returns the cell's
/// width, and the same with the combo at `COMBO_W`.
fn format_cell(
    ui: &mut egui::Ui,
    s: &SlotRow,
    (fills, names_w): (Vec<FillRow>, f32),
    room: RowRoom,
    acts: &mut Vec<Act>,
) -> (f32, f32) {
    let (model, v, slot) = (s.model, s.v, s.cell.kind);
    // The widest thing in the cell that is not the format combo (`RowRoom::format_base`).
    let mut other_w = 0.0f32;
    let mut combo_drawn = false;
    let format_w = input_cell(ui, s, "format", |ui| {
        if let (SlotShown::Linked(_), Some(n)) = (&s.shown, slot.game_slot()) {
            // Review E1: the link is what the slot gives; Unlink removes the stored `slotN` and nothing else, so
            // what is under it shows again (ruling 3b-W1: a borrow line stays). Refused like the slot menu's
            // entries: a read-only `sdc-project.toml`, a pinned slot.
            let off = model.slot_command_off(v, n);
            let r = ui
                .add_enabled(off.is_none(), egui::Button::new("Unlink"))
                .on_hover_text("Remove the link. The slot goes back to what this set gives.")
                .on_disabled_hover_text(off.as_deref().unwrap_or_default());
            other_w = other_w.max(r.rect.width());
            r.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    r.enabled(),
                    format!("Unlink {}", v.slot_label(slot)),
                )
            });
            if r.clicked() {
                acts.push(Act::Slot(MenuAction::Slot {
                    set: v.id.clone(),
                    n,
                    cmd: SlotCommand::RemoveSlotKey,
                }));
            }
        } else if s.item.is_none() {
            // Review E4: salted by the row, so a status line reason can ask this button for focus.
            let assign_id = s.id.with("assign");
            let menu = ui
                .push_id(assign_id, |ui| {
                    crate::look::menu_button_036(ui, "Assign…", |ui| {
                        // C14: the slot label once ("Emissive (slot 3)").
                        let (entries, links) = model.slot_menu_of(v, slot);
                        bulk_menu(ui, v.slot_label(slot), &entries, &links)
                    })
                })
                .inner;
            other_w = other_w.max(menu.response.rect.width());
            let focus_key = egui::Id::unique(ASSIGN_FOCUS);
            if ui.data(|d| d.get_temp::<egui::Id>(focus_key)) == Some(assign_id) {
                ui.data_mut(|d| d.remove::<egui::Id>(focus_key));
                menu.response.request_focus();
            }
            if let Some(Some(a)) = menu.inner {
                acts.push(Act::Slot(a));
            }
        }
        let Some(own) = s.own_job else { return };
        // Its cell's slack: the column is `format_base` wide whatever this combo does.
        let slack = (room.format_base - COMBO_W).max(0.0);
        combo_drawn = true;
        format_combo(ui, model, s.names(), own, room.free + slack, acts);
        if !fills.is_empty() {
            let why = model.toml_read_only_reason();
            let used = packed_controls(
                ui,
                model,
                &own.0.key,
                (fills, names_w),
                why.as_deref(),
                acts,
            );
            other_w = other_w.max(used);
        }
    })
    .response
    .rect
    .width();
    // A row with no combo has none to widen.
    let base_w = if combo_drawn {
        other_w.max(COMBO_W)
    } else {
        format_w
    };
    (format_w, base_w)
}

/// A texture's format, as a combo `COMBO_W` wide and up to `free` wider for a value that needs it.
fn format_combo(
    ui: &mut egui::Ui,
    model: &AppModel,
    n: CellNames<'_>,
    (i, job): (&TextureItem, &ResolvedJob),
    free: f32,
    acts: &mut Vec<Act>,
) {
    let current = requested_pair(&job.profile);
    let marked = job.profile.stores_bc3_colour_as_bc1();
    let lock = model
        .fix_off()
        .or(field_lock(model.target, &job.profile, "format")
            .or_else(|| model.row_owns(&i.key).format_off)
            .map(str::to_string));
    // Note SG: picking the shown format stores it, as it may be automatic.
    let mut picked = None;
    // E17: a value reads in full where the row has room: the combo takes what its cell and the File cell
    // leave, up to the painted value. The values are short fixed strings; `truncate` is the floor's answer.
    let key = button_fit_key(ui).with(("slot-format", current, marked));
    // `full`: what the hover gives where the closed text leaves something out (Note PA6).
    let (value, want, full) = super::paint_cached(ui.ctx(), key, || {
        #[cfg(feature = "test-hooks")]
        super::paint_counts::Work::Format.built();
        let (text, full) = if marked {
            (BC3_STORAGE_LABEL.to_string(), BC3_STORAGE_LABEL.to_string())
        } else {
            (
                closed_format_label(current.0, current.1),
                format_label(current.0, current.1),
            )
        };
        let want = combo_want(ui, &text);
        let text = Arc::new(egui::RichText::new(text));
        (text, want, Arc::<str>::from(full))
    });
    let w = combo_w(free, want, COMBO_W);
    ui.add_enabled_ui(lock.is_none(), |ui| {
        let r = super::helper_panel::combo(ui, ("slot-format", n.id), value.clone(), w, |ui| {
            // Note NC5: a format the source cannot take is shown off, with its reason.
            let alpha = i.analysis.as_ref().map(|a| a.alpha);
            let retype = model.retype_for(&i.key);
            let target = model.type_mode();
            let mut list: Vec<_> = texture_encodings(
                target,
                job,
                i.analysis.as_deref(),
                i.source.as_ref(),
                retype != Retype::No,
            )
            .into_iter()
            .map(|(e, label)| (bpp(e.0, Some(&job.profile)), e, label))
            .collect();
            list.sort_by_key(|x| x.0);
            for (bits, e, label) in list {
                let st = job.profile.subtype;
                // The current pair stays in the list even when the document's Mode rules it out.
                let invalid = label.ends_with(crate::model::fields::NOT_VALID);
                let b = super::settings_panel::format_button(current == e, label, bits);
                if invalid {
                    ui.add_enabled(false, b);
                    continue;
                }
                match format_option_lock(target.base, st, i.source.as_ref(), alpha, e.0)
                    .or_else(|| {
                        landscape_bc1_lock(job, i.analysis.as_deref(), e.0).map(String::from)
                    })
                    .or_else(|| retype.off(e.0).map(String::from))
                {
                    Some(why) => {
                        ui.add_enabled(false, b).on_disabled_hover_text(why);
                    }
                    None => {
                        if ui.add(b).clicked() {
                            picked = Some(e);
                        }
                    }
                }
            }
        });
        let r = super::name_input(r, &format!("{} format", n.name));
        // A value that is cut, by its label or for want of room, has its full text on hover (rule 3.4), and on a
        // disabled combo it leads the reason's line (as the pickers' hover does).
        if w + 0.01 < want || value.text() != &*full {
            // what the hover shows, for a screen reader too (final wave Group 5)
            ui.ctx()
                .accesskit_node_builder(r.id, |b| b.set_description(&*full));
            let why = lock.as_deref();
            r.on_hover_ui(|ui| {
                ui.label(&*full);
            })
            .on_disabled_hover_ui(|ui| {
                if let Some(why) = why {
                    ui.label(format!("{full}\n{why}"));
                } else {
                    ui.label(&*full);
                }
            });
        }
    })
    .response
    .on_disabled_hover_text(lock.unwrap_or_default());
    if let Some((f, t)) = picked {
        acts.push(Act::Format(i.key.clone(), f, t));
    }
}

/// Status: the texture's dot (K3), with the short lines (K4: the title's hovers keep the long forms) on its hover.
/// Returns its width.
fn status_cell(ui: &mut egui::Ui, s: &SlotRow) -> f32 {
    let (model, v, cell, slot) = (s.model, s.v, s.cell, s.cell.kind);
    ui.horizontal(|ui| {
        let mut lines = vec![];
        if let Some(from) = s.borrowed {
            lines.push(format!("borrowed from {from}"));
            if slot == SlotKind::Normal && model.target == Target::Cs {
                lines.push("If that set has several normals, the roughness bake can use a different one from the file shown here.".into());
            }
        }
        if let (false, Some(p)) = (cell.usable, &v.shader) {
            lines.push(format!("not used by {}", p.shader.label()));
        }
        if let Some(i) = s.item {
            let status = match i.status {
                ItemStatus::Failed(_) | ItemStatus::Error(_) => Status::Blocks,
                _ if tile_ready(model, i) => Status::Ready,
                _ => Status::Warning,
            };
            let r = dot(ui, status);
            if !lines.is_empty() {
                r.on_hover_text(lines.join("\n"));
            }
        }
        if lock_unwritten(model, v, slot) {
            let r = ui
                .add(egui::Label::new(egui::RichText::new("ⓘ").weak()))
                .on_hover_text(PGP_LOCK_UNWRITTEN);
            ui.ctx()
                .accesskit_node_builder(r.id, |b| b.set_value(PGP_LOCK_UNWRITTEN));
        }
    })
    .response
    .rect
    .width()
}

/// The ↺ of a slot row's own value: under its combo, so it takes no width. True when clicked.
fn cell_reset(
    ui: &mut egui::Ui,
    off: Option<&str>,
    name: impl Fn() -> String,
    hover: &str,
) -> bool {
    let r = ui.add_enabled(off.is_none(), egui::Button::new("↺").small());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), name()));
    r.on_hover_text(hover)
        .on_disabled_hover_text(off.unwrap_or_default())
        .clicked()
}

/// Notes NZ4, PA4: the size the texture is written at, as a combo of the steps of the texture's own size. It writes the
/// texture panel's Resize and Relative to, and waits and locks for the same reasons as Resize. The caller sets its width
/// (`spacing.combo_width`).
fn size_cell(
    ui: &mut egui::Ui,
    model: &AppModel,
    n: CellNames<'_>,
    (i, job): (&TextureItem, &ResolvedJob),
    size: Option<&SizeEst>,
    acts: &mut Vec<Act>,
) {
    let p = &job.profile;
    let own = model.row_owns(&i.key);
    let reset_off = no_effect_reason(p, "resize")
        .map(String::from)
        .or_else(|| model.fix_off());
    let off = reset_off.clone().or_else(|| own.size_off.map(String::from));
    let dims = size.map(|e| (e.width, e.height));
    let key = button_fit_key(ui).with(("slot-size", dims));
    let (text, want) = match dims {
        Some(d) => super::paint_cached(ui.ctx(), key, || {
            let text = size_text(d);
            let want = combo_want(ui, &text);
            (Arc::new(egui::RichText::new(text)), want)
        }),
        None => {
            let t = super::settings_panel::size_unknown_text(model.dims_pending_for(&i.key));
            (Arc::new(egui::RichText::new(t)), f32::INFINITY)
        }
    };
    let w = ui.spacing().combo_width;
    // A cut value is whole on the hover.
    let cut = (w + 0.01 < want).then(|| text.clone());
    let mut picked = None;
    ui.add_enabled_ui(off.is_none(), |ui| {
        let r = super::helper_panel::combo(ui, ("slot-size", n.id), text, w, |ui| {
            picked = size_options(ui, model, &i.key, job, dims)
        });
        let r = super::name_input(r, &format!("{} size", n.name));
        let why = off.as_deref().unwrap_or_default();
        match cut {
            Some(t) => {
                ui.ctx()
                    .accesskit_node_builder(r.id, |b| b.set_description(t.text()));
                r.on_hover_ui(|ui| {
                    ui.label(t.clone());
                })
                .on_disabled_hover_ui(|ui| {
                    ui.label(format!("{}\n{why}", t.text()));
                });
            }
            None => {
                r.on_disabled_hover_text(why);
            }
        }
    });
    if let Some(mode) = picked {
        acts.push(Act::Resize(i.key.clone(), mode));
    }
    if own.resize
        && cell_reset(
            ui,
            reset_off.as_deref(),
            || format!("Reset {} size", n.name),
            "Go back to the inherited size",
        )
    {
        acts.push(Act::ClearResize(i.key.clone()));
    }
}

fn size_text((w, h): (u32, u32)) -> String {
    format!("{w}×{h}")
}

/// The open size list (Note PA4): the steps of the texture's own size, each size once, by the smallest reduction that
/// gives it. `now`, the size the plan writes, is the selected one; measured from another slot it can lie below Eighth,
/// and then it gets an entry of its own. With `now` unknown every step is listed by name, and one is selected only where
/// `resize` is measured from the texture itself. A value the engine refuses is off with its reason; while it is the
/// current one, it is the selected entry, so that None can be picked to end the refusal. The pick, when it is not the
/// current size or the plan failed.
fn size_options(
    ui: &mut egui::Ui,
    model: &AppModel,
    key: &str,
    job: &ResolvedJob,
    now: Option<(u32, u32)>,
) -> Option<ResizeMode> {
    let p = &job.profile;
    let mut picked = None;
    let mut sizes: Vec<(u32, u32)> = vec![];
    let refused = model.resize_refused(key, p.resize).is_some();
    for (mode, name) in RESIZE_OPTIONS {
        let dims = model.resized_to(key, mode);
        let twin = dims.is_some_and(|d| sizes.contains(&d));
        let on = match (now, dims) {
            _ if refused => p.resize == mode,
            (Some(now), Some(d)) => d == now && !twin,
            _ => p.resize == mode && p.resize_relative_to == ResizeRelativeTo::Own,
        };
        sizes.extend(dims);
        if let Some(why) = model.resize_refused(key, mode) {
            let b = egui::Button::selectable(on, name);
            ui.add_enabled(false, b).on_disabled_hover_text(why);
            continue;
        }
        if twin {
            continue;
        }
        let text = dims.map_or_else(
            || name.to_string(),
            |d| format!("{name} · {}", size_text(d)),
        );
        if ui.selectable_label(on, text).clicked() && (model.last_plan_failed() || !on) {
            picked = Some(mode);
        }
    }
    if let Some(d) = now.filter(|d| !refused && !sizes.is_empty() && !sizes.contains(d)) {
        let _ = ui.selectable_label(true, size_text(d));
    }
    picked
}

/// Note JI5: the diffuse's alpha type: the proposal while it asks, with Confirm under it, else the resolved type (a
/// preset's shows too) and its ↺. An edit waits for the plan, as the texture panel's rows do (Note FS1). `file` names it
/// on a member no slot row shows.
fn alpha_cell(
    ui: &mut egui::Ui,
    model: &AppModel,
    (set, file): (&str, Option<&str>),
    (i, job): (&TextureItem, &ResolvedJob),
    acts: &mut Vec<Act>,
) {
    let proposal = items::alpha_asked(i);
    let shown = proposal.unwrap_or(job.profile.alpha.policy);
    let off = model.fix_off();
    let why = off.as_deref().unwrap_or_default();
    let mut picked = None;
    ui.add_enabled_ui(off.is_none(), |ui| {
        // The dropdown is as wide as its longest label.
        ui.spacing_mut().combo_width = ALPHA_W;
        picked = alpha_choice(
            ui,
            egui::Id::unique(("slot-alpha", set, file.map(|_| &i.key))),
            shown,
            proposal.is_some(),
            model.last_plan_failed(),
            why,
            file.unwrap_or("Slot"),
        );
    });
    if let Some(p) = picked {
        acts.push(Act::Alpha(i.key.clone(), p));
    }
    if model.row_owns(&i.key).alpha
        && cell_reset(
            ui,
            off.as_deref(),
            || file.map_or("Reset slot alpha".into(), |f| format!("Reset {f} alpha")),
            "Go back to the inherited alpha",
        )
    {
        acts.push(Act::ClearAlpha(i.key.clone()));
    }
}

/// Note RG2: why the texture a slot follows is no file the export writes, and what that does to the set.
fn broken_line(ui: &mut egui::Ui, why: &str) {
    let text = egui::RichText::new(why)
        .small()
        .color(ui.visuals().warn_fg_color);
    ui.add(egui::Label::new(text).truncate())
        .on_hover_text(format!(
            "{why}. The set is left out of the PGPatcher JSON until you unlink this slot or pick another file."
        ));
}

/// Note RG6: under a slot path that names none of the project's files, the one of that name and **Use {path}**.
fn path_hint(ui: &mut egui::Ui, model: &AppModel, v: &SetView, n: u8, acts: &mut Vec<Act>) {
    let hints = path_hints(model);
    let Some(h) = hints.get(&v.id).and_then(|s| s.get(&n)) else {
        return;
    };
    let line = match h.state {
        PathState::Missing(_) => Some(format!("No file at {}.", h.stored)),
        PathState::Unchecked => Some("Not checked against the other mods.".into()),
        PathState::Looking | PathState::Ours => None,
    };
    if let Some(line) = line {
        let text = egui::RichText::new(line)
            .small()
            .color(ui.visuals().warn_fg_color);
        ui.add(egui::Label::new(text).truncate()).on_hover_ui(|ui| {
            ui.label(h.problem(n).unwrap_or_default());
        });
    }
    let text = format!("This project writes {} at {}.", h.name, h.now);
    ui.add(egui::Label::new(egui::RichText::new(text).small()).truncate());
    let off = model.slot_command_off(v, n);
    let b = egui::Button::new(format!("Use {}", h.now))
        .small()
        .truncate();
    let r = ui
        .add_enabled(off.is_none(), b)
        .on_hover_text(format!(
            "Link slot {n} to {}. It follows the file from then on.",
            h.now
        ))
        .on_disabled_hover_text(off.as_deref().unwrap_or_default());
    if r.clicked() {
        acts.push(Act::Slot(MenuAction::UsePath {
            set: v.id.clone(),
            n,
            offer: h.clone(),
        }));
    }
}

/// Review E1: the File cell of a slot the set's JSON entry fills with a path (`slotN`): the file, then the set it comes
/// from (a button that opens it), "from this set" or "set by path"; under it, each own file of the same card the link
/// replaces.
fn linked_cell(
    ui: &mut egui::Ui,
    model: &AppModel,
    v: &SetView,
    kind: SlotKind,
    link: &SlotLink,
    acts: &mut Vec<Act>,
) {
    let file = link.path.rsplit('\\').next().unwrap_or(&link.path);
    if let Some(why) = &link.broken {
        ui.add(egui::Label::new(egui::RichText::new(file).small()).truncate())
            .on_hover_text(format!("Stored as {}.", link.path));
        broken_line(ui, why);
        return;
    }
    let sentence = || format!("PGPatcher reads {} for this slot.", link.path);
    let hover = |ui: &mut egui::Ui| {
        ui.label(sentence());
    };
    // The label shows the file name; its description holds the whole path the hover shows (final wave Group 5).
    let described = |r: &egui::Response| {
        r.ctx
            .accesskit_node_builder(r.id, |b| b.set_description(sentence()));
    };
    // The set link keeps its size on the right, but takes at most half of the cell and truncates (its full text on
    // hover); the file name truncates on the left in what is left and keeps its text on hover.
    let half = ((ui.available_width() - ui.spacing().item_spacing.x) / 2.0).floor();
    egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| match &link.from {
            Some(from) if *from != v.id => {
                let r = ui.add(egui::Label::new(egui::RichText::new(file).small()).truncate());
                described(&r);
                r.on_hover_ui(hover);
            }
            own => {
                let by = own.as_ref().map_or("set by path", |_| "from this set");
                let r = ui.add(
                    egui::Label::new(egui::RichText::new(format!("{file} · {by}")).small())
                        .truncate(),
                );
                described(&r);
                r.on_hover_ui(hover);
            }
        },
        |ui| {
            let from = link.from.as_ref().filter(|f| **f != v.id);
            if let (Some(from), Some(short)) = (from, &link.from_short) {
                ui.set_max_width(half);
                // Sides lays its right side out right to left and `horizontal` keeps that direction, so the link is
                // added first and the separator lands on its left (final wave Group 8, ledger 68). The link truncates
                // in what the separator leaves of the half.
                ui.horizontal(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    let sep = egui::RichText::new(" · ").small();
                    let sep_w = egui::WidgetText::from(sep.clone())
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::TextStyle::Small,
                        )
                        .size()
                        .x;
                    let room =
                        (ui.available_width() - sep_w - ui.spacing().item_spacing.x).max(0.0);
                    let r = ui
                        .scope(|ui| {
                            ui.set_max_width(room);
                            ui.add(egui::Link::new(
                                egui::RichText::new(format!("from set {short}")).small(),
                            ))
                        })
                        .inner;
                    let r = r.on_hover_ui(|ui| {
                        ui.label(format!("from set {short}"));
                        ui.label("Open the set this file comes from.");
                    });
                    // Two slots linked from one set name the slot, so their names differ (egui-ui-rules 8.4); the
                    // hover's sentence is its description (final wave Group 5).
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Link,
                            true,
                            format!("Open set {short} ({})", v.slot_label(kind)),
                        )
                    });
                    ui.ctx().accesskit_node_builder(r.id, |b| {
                        b.set_description("Open the set this file comes from.")
                    });
                    if r.clicked() {
                        acts.push(Act::OpenSet(from.clone()));
                    }
                    ui.label(sep);
                });
            }
        },
    );
    let n = kind.game_slot().unwrap_or_default();
    path_hint(ui, model, v, n, acts);
    // An own `_f` under a link to a `_cnr` goes nowhere: the JSON's slot 7 is the link.
    for other in v
        .slots
        .keys()
        .filter(|k| **k != kind && k.shares_card(kind))
    {
        if let SlotShown::Replaced { item, .. } = slot_shown(v, *other) {
            let own = model.item(item).map_or_else(
                || item.rsplit('/').next().unwrap_or(item).to_string(),
                |i| i.name.clone(),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "{own} still converts to DDS. The JSON uses the linked file for slot {n}."
                    ))
                    .small(),
                )
                .truncate(),
            )
            .on_hover_ui(|ui| {
                ui.label(format!("Unlink to use {own} in slot {n}."));
            });
        }
    }
}

/// Review E1: under the own file's name, a slot the set cleared (`slotN = ""`): the file is converted but the JSON
/// leaves it out. **Use this file** removes the stored `slotN = ""` and nothing else (`RemoveSlotKey`, ruling 3b-W1),
/// so the own or shared file it names fills the slot again; `off` is the slot menu's reason for refusing it.
fn cleared_cell(
    ui: &mut egui::Ui,
    v: &SetView,
    kind: SlotKind,
    name: &str,
    off: Option<&str>,
    acts: &mut Vec<Act>,
) {
    ui.add(
        egui::Label::new(
            egui::RichText::new("Left out of the JSON: you cleared this slot.").small(),
        )
        .truncate(),
    );
    let Some(n) = kind.game_slot() else { return };
    let r = ui
        .add_enabled(off.is_none(), egui::Button::new("Use this file").small())
        .on_disabled_hover_text(off.unwrap_or_default());
    r.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            r.enabled(),
            format!("Use {name} for {}", v.slot_label(kind)),
        )
    });
    if r.clicked() {
        acts.push(Act::Slot(MenuAction::Slot {
            set: v.id.clone(),
            n,
            cmd: SlotCommand::RemoveSlotKey,
        }));
    }
}

/// What the PGPatcher lock reads and is named: the caption under the padlock and its AccessKit name.
const PGP_LOCK_CAPTION: &str = "kept by PGPatcher";

/// Note FC9 (AN6, supersedes the red ✕): a PGPatcher-locked slot is a grey padlock over a dimmed thumbnail with the
/// caption `kept by PGPatcher`. It is not an error, so it takes no status colour. The caption is painted (it must not
/// move the row), so a node of its own carries the name.
fn pgp_lock_mark(ui: &egui::Ui, rect: egui::Rect, id: egui::Id) {
    let grey = ui.visuals().weak_text_color();
    // Clipped to the thumbnail; below the width the caption needs only the padlock is drawn (the name stays).
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(
        rect,
        2.0,
        ui.visuals().extreme_bg_color.gamma_multiply(0.45),
    );
    let caption = rect.width() >= 50.0;
    let lift = if caption { 9.0 } else { 0.0 };
    super::input_name::paint_lock(&p, rect.center() - egui::vec2(0.0, lift), grey);
    if caption {
        let font = egui::FontId::proportional(9.0);
        for (i, line) in ["kept by", "PGPatcher"].into_iter().enumerate() {
            p.text(
                rect.center() + egui::vec2(0.0, 1.0 + 10.0 * i as f32),
                egui::Align2::CENTER_TOP,
                line,
                font.clone(),
                grey,
            );
        }
    }
    ui.ctx().accesskit_node_builder(id, |b| {
        b.set_role(egui::accesskit::Role::Label);
        b.set_label(PGP_LOCK_CAPTION);
        b.set_value(PGP_LOCK_CAPTION);
    });
}

/// Note AN: the locked card's one hover: the lock, then (with a scan) the textures the matched meshes have in that slot,
/// read on a worker ("…" until it lands).
fn pgp_lock_hover(
    resp: egui::Response,
    model: &AppModel,
    v: &SetView,
    slot: SlotKind,
    acts: &mut Vec<Act>,
) -> egui::Response {
    // Only a PGPatcher slot is locked (`lock_cross`).
    let Some(n) = slot.game_slot() else {
        return resp;
    };
    resp.on_hover_ui(|ui| {
        ui.label(format!(
            "Kept by PGPatcher ({}): the mesh's original texture is used here",
            lock_key(n).unwrap_or_default()
        ));
        match model.original_textures(&v.id, n) {
            Some(Some(paths)) if !paths.is_empty() => {
                for p in paths.iter() {
                    ui.monospace(p);
                }
            }
            Some(Some(_)) => {
                ui.weak("The scan has no mesh with this set's diffuse");
            }
            // The read runs on a worker (AN6); it lands on a later frame.
            Some(None) => {
                ui.weak("…");
                acts.push(Act::AskOriginal(v.id.clone(), n));
            }
            None => {}
        }
    })
}

/// F3a Task 8: the slot menu of card `slot` (the model's list, drawn as the bulk menus are).
fn slot_menu(
    resp: &egui::Response,
    model: &AppModel,
    v: &SetView,
    slot: SlotKind,
    acts: &mut Vec<Act>,
) {
    // The XPMF maps have no slot commands, lock or borrow: no menu.
    if !matches!(slot, SlotKind::Group(..) | SlotKind::Extra(_)) && slot.slot_number().is_none() {
        return;
    }
    resp.context_menu(|ui| {
        let (entries, links) = model.slot_menu_of(v, slot);
        if let Some(a) = bulk_menu(ui, v.slot_label(slot), &entries, &links) {
            acts.push(Act::Slot(a));
        }
    });
}

/// A click selects a texture, which replaces this view by its settings, so the second click of a double click
/// would land on something else. The selection therefore waits out the double-click delay; a double click
/// meanwhile expands the texture instead. The pending click is set `set`'s and lives only while its view is drawn
/// every pass: another set's view never sees it, and a pass without this view drops it (trace-debug #53).
fn select_or_expand(
    ui: &egui::Ui,
    model: &mut AppModel,
    set: &str,
    clicked: Option<String>,
    expand: Option<String>,
) {
    type Pending = (String, f64, u64);
    let id = egui::Id::unique(("set-editor-pending-select", set));
    let (now, pass) = (ui.input(|i| i.time), ui.ctx().cumulative_pass_nr());
    if let Some(k) = expand {
        ui.data_mut(|d| d.remove::<Pending>(id));
        model.expand(&k);
        return;
    }
    if let Some(k) = clicked {
        ui.data_mut(|d| d.insert_temp(id, (k, now, pass)));
    }
    let Some((k, at, seen)) = ui.data(|d| d.get_temp::<Pending>(id)) else {
        return;
    };
    let left = DOUBLE_CLICK_WAIT - (now - at);
    // A click left pending while this view was not drawn (another selection took over) is stale: drop it.
    if left <= 0.0 || seen + 1 < pass {
        ui.data_mut(|d| d.remove::<Pending>(id));
        // A plan can have dropped the texture meanwhile.
        if seen + 1 >= pass && model.item(&k).is_some() {
            model.select_item(&k);
            // The rows show with Preview saved on only where nothing can draw a picture either.
            model.collapse();
        }
    } else {
        ui.data_mut(|d| d.insert_temp(id, (k, at, pass)));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
}

/// `text` when `fits(text)`, else "…" and the longest end of `text` for which `fits` holds with the "…" (at least one
/// character, fitting or not): a file name keeps its suffix (ruling A2-1). `header::elide_middle` is the other cut.
pub fn front_cut(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.to_string();
    }
    let mut cut = String::new();
    // Every end, longest first; the last one is a single character.
    for (at, _) in text.char_indices().skip(1) {
        cut.clear();
        cut.push('…');
        cut.push_str(&text[at..]);
        if fits(&cut) {
            return cut;
        }
    }
    let last = text.chars().last().map(String::from).unwrap_or_default();
    format!("…{last}")
}

/// A format combo's width: its minimum `min`, plus the free room up to what the painted value `want`s.
pub(super) fn combo_w(free: f32, want: f32, min: f32) -> f32 {
    min + free.max(0.0).min((want - min).max(0.0))
}

/// What a `ComboBox` button spends beside its text: the arrow and the padding (probe P2b: 26.0).
fn combo_chrome(ui: &egui::Ui) -> f32 {
    let s = ui.spacing();
    s.icon_width + s.icon_spacing + 2.0 * s.button_padding.x
}

/// `text`'s width in the `Button` font.
fn button_text_w(ui: &egui::Ui, text: &str) -> f32 {
    super::text_width(ui, text, &egui::TextStyle::Button.resolve(ui.style()))
}

/// The width a combo wants to paint `text` in full: the text and the chrome.
fn combo_want(ui: &egui::Ui, text: &str) -> f32 {
    button_text_w(ui, text) + combo_chrome(ui)
}

fn button_fit_key(ui: &egui::Ui) -> egui::Id {
    egui::Id::unique((
        egui::TextStyle::Button.resolve(ui.style()),
        ui.pixels_per_point().to_bits(),
        combo_chrome(ui).to_bits(),
    ))
}

struct RoleLabel {
    role: RawMap,
    id: String,
    text: Arc<egui::RichText>,
    width: f32,
    source: String,
    fill: String,
    reset: String,
}

fn role_label(ui: &egui::Ui, role: RawMap) -> Arc<RoleLabel> {
    let small = egui::TextStyle::Small.resolve(ui.style());
    let key = egui::Id::unique(("fill-role", role, &small, ui.pixels_per_point().to_bits()));
    super::paint_cached(ui.ctx(), key, || {
        let id = role.id();
        let text = if role == RawMap::Ao { "AO" } else { id };
        Arc::new(RoleLabel {
            role,
            width: super::text_width(ui, text, &small),
            text: Arc::new(egui::RichText::new(text).small()),
            source: format!("{text} channel source"),
            fill: format!("{text} fill"),
            reset: format!("Reset {text} fill"),
            id: id.to_owned(),
        })
    })
}

/// A packed output's fill rows. They write `sdc.toml`, so they are disabled, with the reason on hover, while it is
/// read-only. The recipe has no control of its own (owner A1-1): the shader and the maps decide it, and a written
/// `packing.recipe` is cleared by its Problems row.
///
/// Ruling A2-3 (probe P2d): the channel lines are drawn in a child that is not bounded by the Format column, so the
/// pickers keep their width at the floor. Format is the last control column (Note NZ3): the cell takes the lines' whole
/// width, which keeps them clear of the Status dot. The channel names, `names_w` wide, stand left of the cell (Note
/// PA2). Returns the cell's width.
fn packed_controls(
    ui: &mut egui::Ui,
    model: &AppModel,
    key: &str,
    (rows, names_w): (Vec<FillRow>, f32),
    why: Option<&str>,
    acts: &mut Vec<Act>,
) -> f32 {
    let mut cell_w = 0.0;
    ui.add_enabled_ui(why.is_none(), |ui| {
        let top = ui.cursor().min;
        // Any rect larger than the window: the child's `min_rect` is what counts.
        let mut lines = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_size(top, egui::vec2(2000.0, 2000.0)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        fill_controls(
            &mut lines,
            model,
            key,
            rows,
            Names::Left(names_w),
            why,
            acts,
        );
        let used = lines.min_rect();
        cell_w = used.width();
        ui.allocate_space(used.size());
    })
    .response
    .on_disabled_hover_text(why.unwrap_or_default());
    cell_w
}

/// Ruling A2-4 (DY18 superseded; probe P2b): the width of a fill row's source picker, one for every channel line
/// (egui-ui-rules 3.5: `ComboBox::width` is only a minimum). `…_roughness.png` is 100.1 px of Button-font text, so
/// 126.1 px of combo (26.0 of arrow and padding); a pixel of fit margin and a few of rule 3.7's make 130. A longer
/// name is cut at the front (`front_cut`), full on hover.
const SOURCE_W: f32 = 130.0;
/// Note PA2: the number box of a "value" line, and its picker, which leaves the box the rest of `SOURCE_W`, so both
/// kinds of line end at one x. The box is egui's own width for a `DragValue`, which holds "255".
const FILL_W: f32 = 40.0;
const VALUE_W: f32 = SOURCE_W - SPACING - FILL_W;
/// The widest fill line: a "value" line with its ↺.
const FILL_LINE_W: f32 = SOURCE_W + SPACING + 20.0;
/// Between a channel name and its picker, where the names stand left of the column (Note PA2).
const NAME_GAP: f32 = 6.0;

/// `channel_helpers` of `packed`, cached by the items' revision (review M1: an open popup draws every frame).
fn cached_helpers(
    ctx: &egui::Context,
    model: &AppModel,
    packed: &str,
) -> Vec<(String, String, engine::helper::HelperRole)> {
    type Slot = (
        String,
        u64,
        Vec<(String, String, engine::helper::HelperRole)>,
    );
    let id = egui::Id::unique("fill-source-helpers");
    let rev = model.items_rev();
    if let Some((k, r, v)) = ctx.data(|d| d.get_temp::<Slot>(id)) {
        if k == packed && r == rev {
            return v;
        }
    }
    let v = channel_helpers(model, packed);
    ctx.data_mut(|d| d.insert_temp(id, (packed.to_string(), rev, v.clone())));
    v
}

/// The source picker of one channel: "Source: <file>" or "Source: value", listing the set's greyscale helpers and
/// "Value". A pick other than the current source becomes `Act::ChannelHelper`; it waits for the plan, whose source it is
/// compared with (Note FS1).
fn source_picker(
    ui: &mut egui::Ui,
    model: &AppModel,
    packed: &str,
    label: &RoleLabel,
    current: Option<(&str, &str)>,
    acts: &mut Vec<Act>,
) -> egui::Response {
    let off = model.fix_off();
    let channel = model
        .item(packed)
        .and_then(|i| i.job.as_ref()?.pack.as_ref())
        .and_then(|p| {
            channel_roles(p.kind)
                .iter()
                .position(|r| *r == Some(label.role))
        });
    let file = current.map_or("value", |(_, f)| f);
    // The AccessKit value keeps the whole name (A2-2); the painted text is the file alone, cut at the front so the
    // suffix shows when it does not fit (A2-1).
    let key = button_fit_key(ui).with(("fill-picker", file, current.is_some()));
    let (painted, shown) = super::paint_cached(ui.ctx(), key, || {
        #[cfg(feature = "test-hooks")]
        super::paint_counts::Work::Picker.built();
        let room = SOURCE_W - combo_chrome(ui) - 1.0;
        let text = if current.is_some() {
            front_cut(file, |s| button_text_w(ui, s) <= room)
        } else {
            file.to_string()
        };
        (
            Arc::new(egui::RichText::new(text)),
            Arc::new(format!("Source: {file}")),
        )
    });
    let w = if current.is_some() { SOURCE_W } else { VALUE_W };
    let open = |ui: &mut egui::Ui| {
        let now = current.map(|(k, _)| k);
        let helpers = cached_helpers(ui.ctx(), model, packed);
        // Review I1: only a helper's `helper.fills` can give the channel up; a file the engine does not
        // report as a helper keeps it whatever the picker writes.
        let stuck = current.filter(|(k, _)| !helpers.iter().any(|(h, ..)| h == k));
        for (k, file, _) in helpers {
            if ui
                .selectable_label(now == Some(k.as_str()), &file)
                .clicked()
                && (model.last_plan_failed() || now != Some(k.as_str()))
            {
                if let Some(c) = channel {
                    acts.push(Act::ChannelHelper(packed.into(), c as u8, Some(k)));
                }
            }
        }
        let why =
            stuck.map(|(_, f)| format!("{f} is not a helper; it feeds this channel by its name"));
        let value = ui
            .add_enabled(
                why.is_none(),
                egui::Button::selectable(now.is_none(), "Value"),
            )
            .on_disabled_hover_text(why.unwrap_or_default());
        if value.clicked() && (model.last_plan_failed() || now.is_some()) {
            if let Some(c) = channel {
                acts.push(Act::ChannelHelper(packed.into(), c as u8, None));
            }
        }
    };
    let r = ui
        .add_enabled_ui(off.is_none(), |ui| {
            let id = ("fill-source", packed, &label.id);
            super::helper_panel::combo(ui, id, painted, w, open)
        })
        .inner;
    super::helper_panel::named(&r, egui::Role::ComboBox, &label.source, Some(&shown));
    // Every picker has the whole name on hover; a disabled one says the name, then why it is off (A2-6).
    let name = if current.is_some() {
        file
    } else {
        "No file: the box sets this channel (0 to 255)."
    };
    r.ctx
        .accesskit_node_builder(r.id, |b| b.set_description(name));
    let r = r.on_hover_ui(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.label(name);
    });
    match off {
        Some(why) => r.on_disabled_hover_ui(|ui| {
            ui.set_max_width(ui.spacing().tooltip_width);
            ui.label(format!("{name}\n{why}"));
        }),
        None => r,
    }
}

/// The width of the widest channel name of `rows`.
fn names_width(ui: &egui::Ui, rows: &[FillRow]) -> f32 {
    rows.iter()
        .map(|r| match r {
            FillRow::ReadOnly(_) => 0.0,
            FillRow::FromFile { role, .. } | FillRow::Value { role, .. } => {
                role_label(ui, *role).width
            }
        })
        .fold(0.0f32, f32::max)
        .ceil()
}

/// Where `fill_controls` draws the channel names.
#[derive(Clone, Copy, PartialEq)]
enum Names {
    /// At the start of each line, in one width, so the pickers share an x (ruling A2-3).
    Inline,
    /// Right-aligned `NAME_GAP` left of the lines, outside the `Ui`: the caller keeps `names_width`, given here, free.
    Left(f32),
}

/// The value the channel `role` of the packed output `key` has once the plan that is out lands, where `shown` is the
/// landed one: what a number typed meanwhile is compared with. `None` where only that plan can tell: a value of the
/// output's own that counted is gone from the document, or a change for every texture is out.
fn fill_in_effect(model: &AppModel, key: &str, role: RawMap, shown: u8) -> Option<u8> {
    let Some(job) = model.item(key).and_then(|i| i.job.as_ref()) else {
        return Some(shown);
    };
    if !model.plan_wait() {
        return Some(shown);
    }
    let name = items::virtual_key(key, job);
    let was_own = |f: &String| job.provenance.get(f) == Some(&Provenance::ProjectFile);
    // One from the texture's type or the defaults wins over the output's own inverse, which then doesn't count.
    let inherited =
        has_direct_fill(job, role) && !fill_fields(role).next().is_some_and(|f| was_own(&f));
    let counted = if inherited { 1 } else { 2 };
    // The channel's own field, which wins, then the one it takes inverted.
    for (i, field) in fill_fields(role).take(counted).enumerate() {
        let doc = model.project.as_ref();
        let v = doc.and_then(|d| d.effective_value(&name, &field)?.as_u64());
        if let Some(v) = v.and_then(|v| u8::try_from(v).ok()) {
            return if i == 0 {
                Some(v)
            } else {
                (255 - v == shown).then_some(shown)
            };
        }
    }
    let gone = fill_fields(role).take(counted).any(|f| was_own(&f));
    (!gone && !model.plan_behind(&HashSet::new(), key)).then_some(shown)
}

/// One line per channel that a fill can stand in for (`rows`, `fill_rows` of `key`): its role, the source picker (Note
/// DY18), and while the channel has no source a value box with a reset.
fn fill_controls(
    ui: &mut egui::Ui,
    model: &AppModel,
    key: &str,
    rows: Vec<FillRow>,
    names: Names,
    why: Option<&str>,
    acts: &mut Vec<Act>,
) {
    ui.spacing_mut().item_spacing.x = SPACING;
    let lab_w = match names {
        Names::Inline => names_width(ui, &rows),
        Names::Left(w) => w,
    };
    // The label is drawn in a child of its own rect (a `scope_builder` advanced the cursor again, probe P2d).
    let role_cell = |ui: &mut egui::Ui, label: &RoleLabel| {
        let size = egui::vec2(lab_w, ui.spacing().interact_size.y);
        let (r, align) = match names {
            Names::Inline => {
                let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                (r, egui::Layout::left_to_right(egui::Align::Center))
            }
            Names::Left(_) => {
                let right_top = ui.max_rect().left_top() - egui::vec2(NAME_GAP, 0.0);
                let r = egui::Rect::from_min_size(right_top - egui::vec2(lab_w, 0.0), size);
                (r, egui::Layout::right_to_left(egui::Align::Center))
            }
        };
        let mut cell = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(align));
        cell.label(label.text.clone());
    };
    for row in rows {
        match row {
            FillRow::ReadOnly(text) => {
                ui.add(egui::Label::new(text).truncate());
            }
            FillRow::FromFile {
                role,
                file,
                key: src,
                ..
            } => {
                ui.horizontal(|ui| {
                    let label = role_label(ui, role);
                    role_cell(ui, &label);
                    source_picker(ui, model, key, &label, Some((&src, &file)), acts);
                });
            }
            FillRow::Value {
                role,
                shown,
                own_key,
                off,
            } => {
                let now = fill_in_effect(model, key, role, shown);
                let why_value = why.or(off).or(now.is_none().then_some(PLAN_WAIT));
                ui.horizontal(|ui| {
                    let label = role_label(ui, role);
                    role_cell(ui, &label);
                    source_picker(ui, model, key, &label, None, acts);
                    let mut v = now.unwrap_or(shown);
                    // The lines run past the scope that `packed_controls` disables them under, so the box and Reset
                    // each answer for themselves with the reason (a scope's response covers the box, as a DragValue's
                    // `settled_drag` does not hand its own back).
                    // Note RI6: its id is the channel's own, so a value that is being typed stays in its box.
                    let id = egui::Id::unique(("fill-value", key, role));
                    let own_id = egui::UiBuilder::new().scope_id(id);
                    let drag = ui.scope_builder(own_id, |ui| {
                        if off.is_some() || now.is_none() {
                            ui.disable();
                        }
                        super::number_input::settled_drag(
                            ui,
                            &mut v,
                            model.last_plan_failed(),
                            0..=255,
                            &label.fill,
                            model.edit_busy(),
                            key,
                        )
                    });
                    if let Some(why) = why_value {
                        drag.response.on_disabled_hover_text(why);
                    }
                    if drag.inner && why_value.is_none() {
                        acts.push(Act::Fill(key.to_string(), role, Some(v)));
                    }
                    if own_key && cell_reset(ui, why, || label.reset.clone(), "Remove this fill") {
                        acts.push(Act::Fill(key.to_string(), role, None));
                    }
                });
            }
        }
    }
}

/// Members no slot card shows (a type without a card, as the Environment Map mask; a second file of one slot; an own
/// file a shared one or a link displaces) get their controls here, under the cards: Size, Alpha on a diffuse, and Format (Note
/// RJ17), the complex `_m` (packed or loose) its "Enable parallax" box (DECISIONS AH2), a packed output its fill rows.
fn unslotted(
    ui: &mut egui::Ui,
    model: &AppModel,
    (v, cells): (&SetView, &[SlotCell]),
    sizes: &HashMap<String, SizeEst>,
    width: f32,
    acts: &mut Vec<Act>,
) {
    let clash = |c: &SlotCell| v.slots.get(&c.clash?)?.item();
    let shown: Vec<&str> = (cells.iter())
        .flat_map(|c| [row_item(v, c), clash(c)])
        .flatten()
        .collect();
    if v.members.iter().all(|m| shown.contains(&m.as_str())) {
        return;
    }
    let (why, wait) = (model.toml_read_only_reason(), model.fix_off());
    let members: Vec<&TextureItem> = v.members.iter().filter_map(|m| model.item(m)).collect();
    let mut named: HashMap<&str, usize> = HashMap::new();
    for i in &members {
        *named.entry(&i.name).or_default() += 1;
    }
    for item in (members.iter().copied()).filter(|i| !shown.contains(&i.key.as_str())) {
        let parallax = item
            .job
            .as_ref()
            .filter(|j| !field_hidden(&j.profile, "alpha.parallax"))
            .and_then(|j| field_view(model.target, j, "alpha.parallax"))
            .map(|mut f| {
                let row = model.row_owns(&item.key).parallax;
                f.edited = row.own;
                f.lock = f.lock.or(row.off);
                f
            });
        let fills = match item.kind {
            ItemKind::Packed => fill_rows(model, &item.key),
            _ => vec![],
        };
        if item.job.is_none() && fills.is_empty() {
            continue;
        }
        // Each input has a name of its own (rule 8.4).
        let twin = named[item.name.as_str()] > 1;
        let name = if twin { &item.key } else { &item.name };
        ui.add_space(6.0);
        ui.label(egui::RichText::new(name).strong());
        if let Some(job) = &item.job {
            let n = CellNames {
                id: (&v.id, &item.key),
                name,
            };
            let own = (item, job);
            let size_w = if width >= WIDE_ROWS { SIZE_W } else { SIZE_MIN };
            let diffuse = slot_of(item) == Some(SlotKind::Diffuse);
            let alpha_w = if diffuse { ALPHA_W + SPACING } else { 0.0 };
            let free = (width - size_w - alpha_w - COMBO_W - 2.0 * SPACING).max(0.0);
            // Each in a column of its own: its ↺ goes under it.
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = SPACING;
                ui.vertical(|ui| {
                    ui.spacing_mut().combo_width = size_w;
                    size_cell(ui, model, n, own, sizes.get(&item.key), acts);
                });
                if diffuse {
                    ui.vertical(|ui| alpha_cell(ui, model, (&v.id, Some(name)), own, acts));
                }
                ui.vertical(|ui| format_combo(ui, model, n, own, free, acts));
            });
        }
        if parallax.is_none() && fills.is_empty() {
            continue;
        }
        ui.add_enabled_ui(why.is_none(), |ui| {
            if let Some(f) = &parallax {
                ui.horizontal(|ui| {
                    let mut on = f.value.as_bool().unwrap_or(false);
                    if model.last_plan_failed() {
                        on = model.row_owns(&item.key).parallax_pick.unwrap_or(on);
                    }
                    // Note FS1: behind a plan the box still shows the value before the edit.
                    let off = wait.as_deref().or(f.lock);
                    let r = ui
                        .add_enabled(off.is_none(), egui::Checkbox::new(&mut on, f.label))
                        .on_hover_text(PARALLAX_HOVER)
                        .on_disabled_hover_text(off.unwrap_or_default());
                    if r.changed() {
                        acts.push(Act::Parallax(item.key.clone(), on));
                    }
                    // A locked box the texture's own entry ticked (no source alpha) cannot be unticked: reset it.
                    if f.edited
                        && cell_reset(
                            ui,
                            None,
                            || format!("Reset {name} {}", f.label),
                            "Use the inherited value",
                        )
                    {
                        acts.push(Act::ParallaxReset(item.key.clone()));
                    }
                });
            }
            if !fills.is_empty() {
                let why = why.as_deref();
                fill_controls(ui, model, &item.key, fills, Names::Inline, why, acts)
            }
        })
        .response
        .on_disabled_hover_text(why.clone().unwrap_or_default());
    }
}

/// Notes HH7, JW3: each shared helper shows its thumbnail, link mark and name inside a neutral outline.
/// A click on the row selects the helper, and the `✕` stops sharing it.
/// `why` is the read-only reason (empty when the project takes edits), which turns off only the ✕.
fn shared_rows(
    ui: &mut egui::Ui,
    model: &AppModel,
    v: &SetView,
    thumbs: &mut ThumbCache,
    why: &str,
    acts: &mut Vec<Act>,
) {
    for i in v.shared_helpers.iter().filter_map(|k| model.item(k)) {
        ui.add_space(4.0);
        // Keyed by the file, so the ✕'s id does not depend on what the rows above drew.
        // A click anywhere on the row selects the helper; the ✕ (registered later) keeps its own clicks.
        let row = egui::UiBuilder::new()
            .id_salt(("shared-helper", &i.key))
            .sense(egui::Sense::click());
        let row = ui.scope_builder(row, |ui| {
            // The editor's scroll bar floats over the right edge: keep the ✕ clear of it.
            let s = &ui.spacing().scroll;
            let gutter = s.bar_width + s.bar_outer_margin + ui.spacing().item_spacing.x;
            ui.set_max_width(ui.available_width() - gutter);
            egui::Sides::new().shrink_left().truncate().show(
                ui,
                |ui| {
                    if let Some(t) = thumbs.get(ui.ctx(), i) {
                        ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(20.0, 20.0)));
                    }
                    let (mark, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(12.0), egui::Sense::hover());
                    super::sets_column::link_mark(
                        ui.painter(),
                        mark,
                        ui.visuals().strong_text_color(),
                    );
                    // truncate() shows the full name on hover; not selectable, so a click reaches the row.
                    ui.add(
                        egui::Label::new(format!("{} (shared)", i.name))
                            .truncate()
                            .selectable(false),
                    );
                },
                |ui| {
                    // Only the edit is off on a read-only project; selecting the helper is not an edit.
                    let x = ui
                        .add_enabled(why.is_empty(), egui::Button::new("✕").small())
                        .on_hover_text("Stop sharing: this set no longer reads the file")
                        .on_disabled_hover_text(why);
                    let label = format!("Stop sharing {}", i.name);
                    ui.ctx()
                        .accesskit_node_builder(x.id, |b| b.set_label(label));
                    x.clicked()
                },
            )
        });
        let (_, stop) = row.inner;
        if stop {
            acts.push(Act::StopSharing(v.id.clone(), i.key.clone()));
        } else if row.response.clicked() {
            acts.push(Act::Select(i.key.clone()));
        }
        ui.painter().rect_stroke(
            row.response.rect.expand(2.0),
            2.0,
            shared_stroke(ui.visuals(), 1.0),
            egui::StrokeKind::Inside,
        );
    }
}

/// Note AO7: a row whose PGPatcher slot holds two members: a red line naming both files, then a line per member with
/// ✕, which takes it out of the set, its thumbnail and its file name (click selects, double-click expands).
fn clash_rows(
    ui: &mut egui::Ui,
    model: &AppModel,
    v: &SetView,
    cell: &SlotCell,
    thumbs: &mut ThumbCache,
    acts: &mut Vec<Act>,
) {
    let item_of = |fill: Option<&SlotFill>| model.item(fill?.item()?);
    let both: Vec<&TextureItem> = [Some(&cell.fill), cell.clash.and_then(|k| v.slots.get(&k))]
        .into_iter()
        .filter_map(item_of)
        .collect();
    let names: Vec<&str> = both.iter().map(|i| i.name.as_str()).collect();
    ui.colored_label(
        ui.visuals().error_fg_color,
        format!(
            "{} both use slot {}: remove one",
            names.join(" and "),
            // A clash is two kinds of one PGPatcher slot, so it has a number.
            cell.kind.slot_number().unwrap_or_default()
        ),
    );
    for i in both {
        // The remove button first: the File cell is narrow, and the name truncates after it.
        ui.horizontal(|ui| {
            let x = ui
                .small_button("✕")
                .on_hover_text("Take it out of this set");
            let label = format!("Remove {}", i.name);
            ui.ctx()
                .accesskit_node_builder(x.id, |b| b.set_label(label));
            if x.clicked() {
                acts.push(Act::RemoveMember(v.id.clone(), i.key.clone()));
            }
            if let Some(t) = thumbs.get(ui.ctx(), i) {
                ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(20.0, 20.0)));
            }
            let cut = fit_name(ui, "clash-files", &i.name, ui.available_width());
            let r = ui
                .add(
                    egui::Label::new(egui::RichText::new(&*cut).small())
                        .truncate()
                        .sense(egui::Sense::click()),
                )
                .on_hover_text(&i.key);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &i.name));
            if r.double_clicked() {
                acts.push(Act::Expand(i.key.clone()));
            } else if r.clicked() {
                acts.push(Act::Select(i.key.clone()));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::model::sets::{views, SET_VIEWS_CLONES};
    use crate::model::{AppModel, Selection};
    use eframe::egui;
    use std::sync::Arc;
    use std::time::Duration;

    use super::{combo_w, front_cut};

    #[test]
    fn a_disabled_fill_reset_shows_its_reason() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let d = tempfile::tempdir().unwrap();
        for name in ["rock.png", "rock_roughness.png"] {
            image::RgbImage::from_pixel(16, 16, image::Rgb([90, 90, 90]))
                .save(d.path().join(name))
                .unwrap();
        }
        let session = Arc::new(engine::session::Session::new().unwrap());
        let mut m = AppModel::new(Default::default(), None, session);
        m.open_folder(d.path().to_path_buf());
        assert!(m.wait_idle(Duration::from_secs(60)));
        let key = "rock_rmaos";
        m.set_pack_fill(key, super::RawMap::Ao, Some(99));
        assert!(m.wait_idle(Duration::from_secs(60)));
        // A read-only document drops its own fill keys. Exercise the row with the refusal and a saved fill together.
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                crate::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .build_ui(|ui| {
                super::packed_controls(
                    ui,
                    &m,
                    key,
                    (crate::model::pack_fills::fill_rows(&m, key), 60.0),
                    Some("read-only fill"),
                    &mut vec![],
                );
            });
        h.ctx.global_style_mut(|s| {
            s.interaction.tooltip_delay = 0.0;
            s.interaction.show_tooltips_only_when_still = false;
        });
        h.run();
        let reset = h.get_by_label("Reset AO fill");
        assert!(reset.accesskit_node().is_disabled());
        reset.hover();
        h.run_steps(4);
        h.get_by_label("read-only fill");
    }

    #[test]
    fn combo_w_takes_free_room_up_to_its_want() {
        assert_eq!(combo_w(0.0, 200.0, 96.0), 96.0);
        assert_eq!(combo_w(-5.0, 200.0, 96.0), 96.0, "no room: the minimum");
        assert_eq!(combo_w(50.0, 200.0, 96.0), 146.0, "part of the room");
        assert_eq!(combo_w(500.0, 200.0, 96.0), 200.0, "no wider than it wants");
        assert_eq!(combo_w(500.0, 80.0, 96.0), 96.0, "never under the minimum");
    }

    #[test]
    fn front_cut_keeps_the_end() {
        let at_most = |n: usize| move |s: &str| s.chars().count() <= n;
        assert_eq!(
            front_cut("rock01_roughness.png", at_most(40)),
            "rock01_roughness.png"
        );
        assert_eq!(
            front_cut("rock01_roughness.png", at_most(15)),
            "…_roughness.png"
        );
        assert_eq!(
            front_cut("rock01_roughness.png", at_most(16)),
            "…1_roughness.png",
            "the longest end that fits"
        );
        assert_eq!(front_cut("rock01_ao.png", at_most(13)), "rock01_ao.png");
        assert_eq!(
            front_cut("rock01_ao.png", at_most(1)),
            "…g",
            "at least one character"
        );
    }

    /// Trace fix 10: a set-editor frame (`set_editor_shown`, `set_editor::draw`, the input-name picker) reads the cached
    /// views and deep-clones none of them.
    #[test]
    fn a_set_editor_frame_does_not_clone_the_set_views() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path().join("textures/landscape");
        std::fs::create_dir_all(&r).unwrap();
        for n in ["rock01.png", "rock01_normal.png"] {
            image::RgbImage::from_pixel(16, 16, image::Rgb([90, 90, 90]))
                .save(r.join(n))
                .unwrap();
        }
        let session = Arc::new(engine::session::Session::new().expect("a session"));
        let mut m = AppModel::new(crate::settings::GuiSettings::default(), None, session);
        m.open_folder(d.path().join("textures"));
        assert!(m.wait_idle(Duration::from_secs(60)));
        let key = views(&m).first().expect("a set").key.clone();
        m.selection = Selection::Set(key);
        let ctx = egui::Context::default();
        let mut state = crate::ui::State::default();
        let mut frame = |m: &mut AppModel| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 900.0),
                )),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| crate::ui::draw_with(ui, m, &mut state))
                .drop_without_applying_deltas();
        };
        frame(&mut m);
        SET_VIEWS_CLONES.with(|c| c.set(0));
        frame(&mut m);
        frame(&mut m);
        assert_eq!(SET_VIEWS_CLONES.with(|c| c.get()), 0);
    }
}
