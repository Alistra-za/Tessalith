//! The Match row under the set editor's name box: the slots PGPatcher matches the set's entry on, each with its path, a
//! list of known textures and an ×. Drawing only: every change is a model call, made after drawing. + stands beside the
//! name box (`input_name::add_match`).
use super::{input_name, path_picker, pgp_fields};
use crate::model::sets::{shows_json_panel, SetView, SlotMatch};
use crate::model::AppModel;
use crate::pgp::prefix::{
    match_toggle, match_value, matches_paths, stored_set_match, strip_lead, EMPTY_ROW, MATCH_KEYS,
    NO_MATCH,
};
use eframe::egui;
use serde_json::Value;

/// How the matches combine (the hover of the row's label).
const ANY: &str = "The entry applies when any of these matches.";
/// The path box's width: as its path needs, within these.
const BOX_MIN: f32 = 120.0;
const BOX_MAX: f32 = 360.0;
/// What a text box needs beside its text: `look::TEXT_EDIT_MARGIN` and the cursor.
const BOX_PAD: f32 = 10.0;

enum Act {
    /// The path typed for slot `n`, as stored.
    Typed(u8, Option<Value>),
    /// A path picked for slot `n`, or its ×: an undo step of its own.
    Click(u8, Option<Value>),
    /// The × of the Diffuse row that is in no document.
    Unpend,
}

/// A path being typed. It belongs to the box it was typed in: one that another project or a changed match put there, or
/// that comes back after a frame without it, starts from the stored path.
#[derive(Clone, Default)]
struct Draft {
    text: String,
    stored: String,
    epoch: u64,
    /// The last pass that drew the box.
    pass: u64,
}

/// The matches of `v`, while its editor draws the TruePBR panel.
pub(super) fn draw(ui: &mut egui::Ui, model: &mut AppModel, v: &SetView) {
    if !shows_json_panel(v, model.target) {
        return;
    }
    let off = model.sets_read_only_reason();
    let rows = model.match_rows(v);
    let mut acts = vec![];
    let r = ui.add_enabled_ui(off.is_none(), |ui| {
        // The editor's scroll bar floats over the right edge: keep the last × clear of it.
        let s = &ui.spacing().scroll;
        let gutter = s.bar_width + s.bar_outer_margin + ui.spacing().item_spacing.x;
        // The visible edge: a long word in the header row above widens `max_rect` past it.
        let right = ui.max_rect().right().min(ui.clip_rect().right()) - gutter;
        let room = (right - ui.cursor().left()).max(0.0);
        let size = egui::vec2(room, ui.spacing().interact_size.y);
        // Top, not centre: a block with an `EMPTY_ROW` line is taller than its neighbours.
        let wrapped = egui::Layout::left_to_right(egui::Align::TOP).with_main_wrap(true);
        ui.allocate_ui_with_layout(size, wrapped, |ui| {
            // Wider between the blocks than in them, so an × reads with its own slot.
            let gap = ui.spacing().item_spacing.x;
            ui.spacing_mut().item_spacing.x = 2.0 * gap;
            text_block(ui, egui::RichText::new("Match")).on_hover_text(ANY);
            for m in &rows {
                block(ui, model, v, m, (room, gap), &mut acts);
            }
            if rows.iter().all(|m| m.path.is_empty()) && !matches_paths(&v.settings) {
                text_block(
                    ui,
                    egui::RichText::new(NO_MATCH).color(ui.visuals().warn_fg_color),
                );
            }
        });
    });
    if let Some(why) = off {
        r.response.on_disabled_hover_text(why);
    }
    for a in acts {
        match a {
            Act::Typed(n, value) => model.set_json_value(&v.id, &format!("match{n}"), value),
            Act::Click(n, value) => model.toggle_match(&v.id, &format!("match{n}"), value),
            Act::Unpend => {
                model.pending_diffuse.remove(&v.id);
            }
        }
    }
}

fn derived(v: &SetView) -> &str {
    v.derived_match.as_deref().unwrap_or("")
}

fn width(ui: &egui::Ui, text: &str, style: egui::TextStyle) -> f32 {
    super::text_width(ui, text, &style.resolve(ui.style()))
}

/// `text` as one block of the wrapped row, on the line of the path boxes beside it.
fn text_block(ui: &mut egui::Ui, text: egui::RichText) -> egui::Response {
    let w = width(ui, text.text(), egui::TextStyle::Body);
    let size = egui::vec2(w, ui.spacing().interact_size.y);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| ui.label(text))
        .inner
}

/// One match: slot name, path box, ▾, ×. Its width is known before it is drawn, so the row wraps it as a whole; `room` is
/// the row's width and `gap` the space between the block's controls.
fn block(
    ui: &mut egui::Ui,
    model: &AppModel,
    v: &SetView,
    m: &SlotMatch,
    (room, gap): (f32, f32),
    acts: &mut Vec<Act>,
) {
    let button =
        |t: &str| width(ui, t, egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.x;
    let chrome = width(ui, &m.slot, egui::TextStyle::Body)
        + button(input_name::DROPDOWN)
        + button("×")
        + 3.0 * gap;
    // By the stored path, so the blocks stand still while the user types.
    let want = if m.path.is_empty() {
        BOX_MAX
    } else {
        width(ui, &m.path, egui::TextStyle::Body) + BOX_PAD
    };
    let box_w = want.min(room - chrome).clamp(BOX_MIN, BOX_MAX);
    let id = egui::Id::unique(("match-row", m.n, &v.id));
    let size = egui::vec2(chrome + box_w, ui.spacing().interact_size.y);
    let column = egui::Layout::top_down(egui::Align::Min);
    ui.allocate_ui_with_layout(size, column, |ui| {
        // Ids of the slot's own: focus stays with it when a row before it comes or goes.
        ui.scope_builder(egui::UiBuilder::new().scope_id(id), |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.horizontal(|ui| {
                ui.label(&m.slot);
                path_box(ui, model, v, m, id.with("path"), box_w, acts);
                textures(ui, model, v, m, acts);
                let x = super::name_input(
                    ui.small_button("×"),
                    &format!("Stop matching on {}", m.slot),
                );
                if x.on_hover_text("Stop matching on this slot").clicked() {
                    acts.push(if m.n == 1 && m.path.is_empty() {
                        Act::Unpend
                    } else {
                        Act::Click(m.n, match_toggle(m.n, false, &m.path).1)
                    });
                }
            });
            if m.path.is_empty() {
                ui.colored_label(ui.visuals().warn_fg_color, EMPTY_ROW);
            }
        });
    });
}

fn path_box(
    ui: &mut egui::Ui,
    model: &AppModel,
    v: &SetView,
    m: &SlotMatch,
    id: egui::Id,
    w: f32,
    acts: &mut Vec<Act>,
) {
    let pass = ui.ctx().cumulative_pass_nr();
    // Taken out and put back, so a box that keeps its draft copies no text on a pass without an edit.
    let kept = ui
        .data_mut(|d| d.remove_temp::<Draft>(id))
        .filter(|d| d.stored == m.path && d.epoch == model.folder_epoch && d.pass + 1 >= pass);
    let typed = kept.is_some();
    let mut draft = kept.unwrap_or_else(|| Draft {
        text: m.path.clone(),
        ..Draft::default()
    });
    let size = egui::vec2(w, ui.spacing().interact_size.y);
    // `text_box` has no sized form: this gives the box exactly `size`, as `add_sized` does.
    let sized = egui::Layout::centered_and_justified(ui.layout().main_dir());
    let r = ui
        .allocate_ui_with_layout(size, sized, |ui| {
            crate::look::text_box(ui, egui::TextEdit::singleline(&mut draft.text).id(id))
        })
        .inner;
    let r = super::name_input(r, &format!("{} match path", m.slot));
    pgp_fields::take_focus(ui, &r, &v.id, MATCH_KEYS[usize::from(m.n - 1)]);
    let keep = (typed || r.changed()) && !r.lost_focus();
    // Committed on Enter or focus loss; an untouched box, or a path that is the same (`.dds` and a leading `textures\`
    // aside), is no edit (F1 Review Focus 4).
    if r.lost_focus() {
        let text = &draft.text;
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if !esc && *text != m.path && match_value(strip_lead(text)) != match_value(&m.path) {
            acts.push(Act::Typed(m.n, stored_set_match(m.n, text, derived(v))));
        }
    }
    if !draft.text.is_empty() {
        r.on_hover_ui(|ui| {
            ui.label(&draft.text);
        });
    }
    if keep {
        if !typed {
            draft.stored.clone_from(&m.path);
            draft.epoch = model.folder_epoch;
        }
        draft.pass = pass;
        ui.data_mut(|d| d.insert_temp(id, draft));
    }
}

/// The ▾ of a match: the textures known in its slot. A pick sets the match and renames nothing.
fn textures(ui: &mut egui::Ui, model: &AppModel, v: &SetView, m: &SlotMatch, acts: &mut Vec<Act>) {
    let menu = path_picker::menu(ui, input_name::DROPDOWN, |ui| {
        let key = (model.evidence_rev as usize, model.items_rev());
        let list = path_picker::cached(ui, &format!("match-row-{}", m.n), key, || {
            input_name::match_textures(model, Some(m.n - 1))
        });
        if let Some(p) = path_picker::list(ui, ("match-row", &v.id, m.n), &list, false) {
            let value = stored_set_match(m.n, &p.replace('/', "\\"), derived(v));
            acts.push(Act::Click(m.n, value));
            ui.close();
        }
    });
    super::name_input(menu.response, &format!("Textures for {}", m.slot))
        .on_hover_text("Pick a texture used in this slot. This renames nothing.");
}
