//! GUI tweaks G3–G6: the TruePBR JSON editor, a centre-column tab (or its own window when popped out, Note FB7) over
//! the whole PGPatcher JSON: every PBR set's entry and the delete sections, each in its own pill, each key a small
//! pill of its own. It edits the same settings as the set editor's TruePBR box (`AppModel::set_json_value`), so the
//! two always agree. Drawing only.
use super::columns::{AMBER, RED};
use super::path_picker;
use super::pgp_fields::{
    alpha_default, context_of, control, disabled_reason, edit_key, kept_line, kept_unused, Ctx,
};
use super::set_editor::SetRef;
use crate::look::Combo036 as _;
use crate::model::pbr_export::{json_issues, json_name, written_json_entries, JsonIssues};
use crate::model::sections::{
    delete_hits, match_warnings, names_drive, not_written_reason, DeleteHit,
};
use crate::model::sets::{free_slots, SetView};
use crate::model::AppModel;
use crate::pgp::prefix::{active_matches, match_toggle, stored_set_match, MATCH_KEYS};
use crate::pgp::schema::{grass_ignores, spec, KeyKind, KeySpec, NumRange, KEYS};
use crate::pgp::settings::{start_number, start_rgb, Settings};
use crate::pgp::writer::{document, to_text, EntryInput, FIXED_NUMBERS};
use eframe::egui;
use engine::config::Target;
use engine::sets::{fold_id, same_id};
use serde_json::{json, Value};
#[cfg(feature = "test-hooks")]
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

pub const WINDOW_TITLE: &str = "PGPatcher JSON";
const ENTRY_RADIUS: u8 = 12;
const PILL_RADIUS: u8 = 10;
/// The slot names of `match1`–`match8` in a delete section, which has no set to name them (`SetView::slot_name`).
pub(crate) const SLOT_NAMES: [&str; 8] = [
    "diffuse",
    "normal",
    "glow",
    "parallax",
    "cubemap",
    "env mask",
    "multilayer",
    "backlight",
];

/// Whose key an edit changes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Owner {
    Set(String),
    Section(usize),
}

impl Owner {
    fn salt(&self) -> String {
        match self {
            Owner::Set(id) => format!("set:{id}"),
            Owner::Section(i) => format!("section:{i}"),
        }
    }
}

/// How a texture match matches: exactly in slot N (1-based), or anywhere in the diffuse path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Exact(u8),
    Contains,
}

impl Mode {
    fn key(self) -> String {
        match self {
            Mode::Exact(n) => format!("match{n}"),
            Mode::Contains => "path_contains".into(),
        }
    }

    /// `set`: the set whose entry this is; `None` in a delete section.
    fn label(self, set: Option<&SetView>) -> String {
        match self {
            Mode::Exact(n) => {
                let name = set.map_or(SLOT_NAMES[n as usize - 1], |v| v.slot_name(n));
                format!("Match: exact, slot {n} ({name})")
            }
            Mode::Contains => "path contains".into(),
        }
    }
}

enum Act {
    /// Fold or unfold a set's entry.
    Fold(String),
    Edit(Owner, String, Option<Value>),
    /// Set id and the name of a row no reader takes.
    RemoveUnknown(String, String),
    /// Several keys as one undo step (trace-debug #56).
    Edits(Owner, Vec<(String, Option<Value>)>),
    AddSection,
    RemoveSection(usize),
    Select(SetRef),
    /// A key added from the + menu was removed before it had a value.
    Unpend(Owner, String),
    /// A key (or a match mode switched on a pill with no path) waits for its value.
    Pend(Owner, String),
}

/// The JSON name field's width; it is never squeezed (AG126).
const NAME_FIELD_WIDTH: f32 = 160.0;
/// The JSON name field's label (and how tests find the row).
pub const NAME_LABEL: &str = "JSON name:";

/// Note BH7: the PGPatcher JSON name, the editor's top field (it was in the header). The default shows as hint text;
/// empty restores it. One undo step per committed edit (`AppModel::set_json_name`), on focus loss.
fn name_field(ui: &mut egui::Ui, model: &mut AppModel) {
    let id = draft_id(ui, "json-name");
    let mut t = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| {
        model
            .sets_doc
            .as_ref()
            .and_then(|d| d.json_name())
            .unwrap_or_default()
    });
    let off = model.sets_read_only_reason();
    let editable = off.is_none();
    let why = off.unwrap_or_default();
    // Note FB1: no path to show until a folder is chosen (`sdc-out` is only a name).
    let path = match model.export_folder_chosen() {
        Some(root) => format!(
            "{}\\PBRNIFPatcher\\{}.json",
            root.display(),
            json_name(model)
        ),
        None => crate::model::review::NO_EXPORT_FOLDER.to_string(),
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(NAME_LABEL);
        let edit = egui::TextEdit::singleline(&mut t)
            .hint_text(json_name(model))
            .desired_width(NAME_FIELD_WIDTH);
        let r = ui.add_enabled(editable, |ui: &mut egui::Ui| {
            crate::look::text_box(ui, edit)
        });
        let r = super::name_input(r, "JSON file name")
            .on_hover_text(if model.export_folder_chosen().is_some() {
                format!("The PGPatcher JSON is written to {path}")
            } else {
                path.clone()
            })
            .on_disabled_hover_text(why);
        ui.weak(&path);
        if r.changed() {
            ui.data_mut(|d| d.insert_temp(id, t.clone()));
        }
        if r.lost_focus() {
            ui.data_mut(|d| d.remove::<String>(id));
            // Only typed text is written: a stored name keeps its spaces when the box is merely left.
            let stored = model.sets_doc.as_ref().and_then(|d| d.json_name());
            // Esc cancels (AG10/AG11, trace-debug #57): egui drops the focus on it.
            if t != stored.unwrap_or_default() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                model.set_json_name(&t);
            }
        }
    });
}

fn show_set(ctx: &egui::Context, model: &mut AppModel, set: SetRef) {
    super::set_editor::go_to_set(ctx, model, set, None);
}

#[derive(Clone, Copy, PartialEq)]
struct LayoutKey {
    content: u64,
    pending: u64,
    width: f32,
    pixels_per_point: f32,
    folded: bool,
    read_only: bool,
}

#[derive(Clone, Copy)]
struct Measurement {
    key: LayoutKey,
    height: f32,
    passes: u8,
    settled: bool,
    active: bool,
}

/// The editor, in the centre column or in its popped-out window (Note FB7).
pub fn view(ui: &mut egui::Ui, model: &mut AppModel) {
    let epoch = model.folder_epoch;
    ui.data_mut(|d| d.insert_temp(epoch_id(), epoch));
    let nav_id = egui::Id::unique("json-editor-nav");
    let mut nav = ui.data(|d| d.get_temp::<Nav>(nav_id)).unwrap_or_default();
    // Show is below the fields. Start its commit before they draw so each can observe focus loss.
    if let Some((pass, target)) = nav.show.take() {
        if pass + 1 == ui.ctx().cumulative_pass_nr() {
            show_set(ui.ctx(), model, target);
        }
    }
    let editing = ui.ctx().text_edit_focused();
    let mut acts: Vec<Act> = vec![];
    let read_only = model.sets_read_only_reason();
    ui.horizontal_wrapped(|ui| {
        ui.heading(WINDOW_TITLE);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            super::centre_tabs::controls(ui, model, crate::model::CentreTab::Json);
            if model.target != Target::Cs {
                return;
            }
            let r = ui
                .add_enabled(
                    read_only.is_none(),
                    egui::Button::new("+ Add a delete section"),
                )
                .on_hover_text("An entry of its own that deletes the shapes it matches");
            if r.clicked() {
                acts.push(Act::AddSection);
            }
        });
    });
    if model.root.is_some() {
        name_field(ui, model);
    }
    if let Some(why) = &read_only {
        ui.colored_label(ui.visuals().warn_fg_color, why);
    }
    if model.target != Target::Cs {
        ui.weak("The PGPatcher JSON is written in cs mode only.");
        return;
    }
    let built = built(ui, model);
    let (entries, issues) = (&built.entries, &built.issues);
    let sections = model.sections();
    ui.weak(format!(
        "{} set entr{} · {} delete section{}. Edits here and in a set's TruePBR settings are the same edits.",
        entries.len(),
        if entries.len() == 1 { "y" } else { "ies" },
        sections.len(),
        if sections.len() == 1 { "" } else { "s" },
    ));
    let spots = &built.spots;
    let (prev, next, mut shown) = toolbar(ui, &mut nav, issues, entries, spots);
    // Trace #19: egui matches plain F8 with an extra Shift, so Shift+F8 is consumed first.
    let key_prev = ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F8));
    let key_next = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F8));
    let dir = if prev || key_prev {
        Some(false)
    } else if next || key_next {
        Some(true)
    } else {
        None
    };
    if let Some(spot) = dir.and_then(|fwd| step(spots, &nav.current, fwd)) {
        // `shown` was made under the search the jump may clear, so the rows follow it.
        if jump(&mut nav, entries, spot) {
            shown = (0..entries.len()).collect();
        }
    }
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    json_text(ui, &built.text);
    ui.separator();
    let mut measuring = false;
    egui::ScrollArea::vertical()
        .id_salt("json-editor-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Keep fields out of the floating bar's hover strip, even when a pill wraps.
            ui.set_max_width((ui.available_width() - ui.spacing().scroll.bar_width).max(0.0));
            ui.add_enabled_ui(read_only.is_none(), |ui| {
                if entries.is_empty() {
                    ui.weak("No PBR set has an entry yet.");
                }
                general_box(ui, issues, &mut nav);
                // Tab needs the actual widget order. Shift+Tab applies its focus on the following pass.
                let tab = ui.input(|i| i.key_pressed(egui::Key::Tab));
                let tabbing = std::mem::replace(&mut nav.tab, tab) || tab;
                let requested = super::pgp_fields::focus_request(ui.ctx());
                let pixels_per_point = ui.ctx().pixels_per_point();
                for &i in &shown {
                    let v = &entries[i].0;
                    let id = ui.scope_id().with(("json-entry", epoch, &v.id, &v.key));
                    let top = ui.cursor().top();
                    let key = LayoutKey {
                        content: built.layout_keys[i],
                        pending: ui
                            .data(|d| d.get_temp(pending_layout_id(epoch, &v.id)))
                            .unwrap_or_default(),
                        width: ui.available_width(),
                        pixels_per_point,
                        folded: nav.closed.contains(&v.id),
                        read_only: read_only.is_some(),
                    };
                    let previous = ui
                        .data(|d| d.get_temp::<Measurement>(id))
                        .filter(|m| m.key == key);
                    let jump = matches!(&nav.scroll, Some(Spot::Entry(s)) if *s == v.id)
                        || requested.as_ref().is_some_and(|(s, _)| *s == v.id);
                    // The previous pass's owner must still see focus loss, popup close or drag release.
                    if let Some(m) = previous.filter(|m| {
                        m.settled
                            && !m.active
                            && !tabbing
                            && !jump
                            && (top > ui.clip_rect().bottom()
                                || top + m.height < ui.clip_rect().top())
                    }) {
                        ui.skip_ahead_auto_ids(1);
                        ui.add_space(m.height);
                        continue;
                    }
                    let layer = ui.layer_id();
                    let popups = |ui: &egui::Ui| {
                        ui.ctx().viewport(|v| {
                            v.this_pass
                                .layers
                                .get(&layer)
                                .map_or(0, |l| l.open_popups.len())
                        })
                    };
                    let before = popups(ui);
                    let row = ui.scope_builder(egui::UiBuilder::new().scope_id(id), |ui| {
                        set_entry(ui, model, v, &built.lines, &mut nav, &mut acts);
                    });
                    ui.add_space(6.0);
                    let owned = |id| {
                        ui.ctx()
                            .viewport(|v| v.this_pass.widgets.get(id).copied())
                            .filter(|w| {
                                w.layer_id == layer && row.response.rect.contains(w.rect.center())
                            })
                    };
                    let focus = ui.memory(|m| m.focused()).and_then(owned);
                    if let Some(w) = focus.filter(|_| tabbing) {
                        ui.scroll_to_rect(w.rect, None);
                    }
                    let active = focus.is_some()
                        || ui.ctx().dragged_id().and_then(owned).is_some()
                        || popups(ui) > before;
                    let height = ui.cursor().top() - top;
                    // Pills wrap using the previous pass's widths. Confirm the resulting height (TL1).
                    // A release can still show a clamp warning. Give the idle controls another pass.
                    // Bound retries so jitter cannot keep repainting and pulling the wheel back to a jump.
                    let passes = previous.map_or(1, |m| m.passes.saturating_add(1));
                    let settled = previous.is_some_and(|m| {
                        (active || !m.active) && (passes >= 6 || (m.height - height).abs() < 0.5)
                    });
                    measuring |= !settled;
                    ui.data_mut(|d| {
                        d.insert_temp(
                            id,
                            Measurement {
                                key,
                                height,
                                passes,
                                settled,
                                active,
                            },
                        )
                    });
                }
                if !sections.is_empty() {
                    ui.label(egui::RichText::new("Delete sections").strong());
                }
                for (i, s) in sections.iter().enumerate() {
                    section_entry(ui, model, i, s, &built.hits, &mut acts);
                    ui.add_space(6.0);
                }
            });
        });
    if measuring {
        ui.ctx().request_repaint();
    } else {
        nav.scroll = None;
    }
    // Trace-debug #12: sections are addressed by index, so removals run last (a stable sort keeps the rest in order);
    // otherwise a focus-loss edit pushed after a Remove lands on the shifted neighbour.
    acts.sort_by_key(|a| matches!(a, Act::RemoveSection(_)));
    for a in acts {
        match a {
            // Note NA2: a switch turned on here brings its companion values, as in the set editor.
            Act::Edit(Owner::Set(id), k, v) => model.set_json_from_control(&id, vec![(k, v)]),
            Act::Edit(Owner::Section(i), k, v) => model.set_section_value(i, &k, v),
            Act::RemoveUnknown(id, k) => model.remove_unknown_key(&id, &k),
            Act::Edits(Owner::Set(id), e) => model.set_json_from_control(&id, e),
            Act::Edits(Owner::Section(i), e) => model.set_section_values(i, e),
            Act::AddSection => model.add_section(""),
            Act::RemoveSection(i) => {
                // Trace #21: pending keys are held per section index, so the later sections' move up with them.
                let n = sections.len();
                for j in i..n {
                    let next = if j + 1 < n {
                        pending(ui, &Owner::Section(j + 1))
                    } else {
                        Vec::new()
                    };
                    set_pending(ui, &Owner::Section(j), next);
                    // What a match box holds but has not stored (a refused path) moves up with its section.
                    for mode in (1..=8).map(Mode::Exact).chain([Mode::Contains]) {
                        let id = |s: usize| {
                            let salt = Owner::Section(s).salt();
                            draft_id(ui, ("json-match", salt, mode.key()))
                        };
                        // Taken before `data_mut`: `draft_id` reads egui's data itself.
                        let (to, from) = (id(j), id(j + 1));
                        ui.data_mut(|d| match d.get_temp::<String>(from).filter(|_| j + 1 < n) {
                            Some(t) => {
                                d.insert_temp(to, t);
                            }
                            None => d.remove::<String>(to),
                        });
                    }
                }
                model.remove_section(i);
            }
            Act::Select(target) if editing => {
                nav.show = Some((ui.ctx().cumulative_pass_nr(), target));
                ui.ctx().request_repaint();
            }
            Act::Select(target) => show_set(ui.ctx(), model, target),
            Act::Fold(id) => {
                if !nav.closed.remove(&id) {
                    nav.closed.insert(id);
                }
            }
            Act::Unpend(owner, key) => {
                let left = pending(ui, &owner)
                    .into_iter()
                    .filter(|k| *k != key)
                    .collect();
                set_pending(ui, &owner, left);
            }
            Act::Pend(owner, key) => {
                let w = pending(ui, &owner);
                add_pending(ui, &owner, &w, &key);
            }
        }
    }
    ui.data_mut(|d| d.insert_temp(nav_id, nav));
}

/// The file as it would be written now (every written set as if exported), built once per revision (`built`).
fn json_text(ui: &mut egui::Ui, text: &Arc<String>) {
    egui::CollapsingHeader::new("JSON text")
        .id_salt("json-editor-text")
        .show(ui, |ui| {
            if ui.small_button("Copy").clicked() {
                ui.ctx().copy_text(text.to_string());
            }
            egui::ScrollArea::vertical()
                .id_salt("json-editor-text-scroll")
                .max_height(240.0)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(text.as_str()).monospace()).wrap());
                });
        });
}

fn entry_frame(ui: &egui::Ui, stroke: egui::Color32) -> egui::Frame {
    egui::Frame::group(ui.style())
        .corner_radius(ENTRY_RADIUS)
        .stroke(egui::Stroke::new(1.5, stroke))
}

/// One key as a small rounded pill.
fn pill<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    // A frame never wraps in `horizontal_wrapped` (it is placed at the cursor and drawn past the edge): start a new
    // row when this pill's width last frame no longer fits what is left of this one.
    let width_id = ui.next_auto_id().with("pill-width");
    let row_start = ui.cursor().min.x <= ui.max_rect().min.x + 0.5;
    let last = ui.data(|d| d.get_temp::<f32>(width_id));
    // Not `available_width`: in a wrapping layout it is the next row's width once the cursor is past the edge.
    let left = ui.max_rect().right() - ui.cursor().min.x;
    let move_down = ui.layout().main_wrap && !row_start && last.is_some_and(|w| w > left);
    if move_down {
        ui.end_row();
    }
    let r = egui::Frame::new()
        .corner_radius(PILL_RADIUS)
        .fill(ui.visuals().faint_bg_color)
        .stroke(egui::Stroke::new(
            1.0,
            ui.visuals().widgets.noninteractive.bg_stroke.color,
        ))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            if row_start || move_down {
                ui.horizontal_wrapped(|ui| {
                    let top = ui.cursor().top();
                    let inner = add(ui);
                    // The colour control can wrap its mesh button inside a child scope without moving this cursor down.
                    let wrapped = ui.cursor().top() > top
                        || ui.min_rect().height() > 1.5 * ui.spacing().interact_size.y;
                    (inner, wrapped)
                })
                .inner
            } else {
                (ui.horizontal(add).inner, false)
            }
        });
    let (inner, wrapped) = r.inner;
    // A wrapped pill's shorter lines could fit beside its neighbour and send it back and forth.
    let width = if wrapped {
        ui.max_rect().width()
    } else {
        r.response.rect.width()
    };
    ui.data_mut(|d| d.insert_temp(width_id, width));
    inner
}

fn remove_button(ui: &mut egui::Ui) -> bool {
    ui.small_button("×")
        .on_hover_text("Remove this key")
        .clicked()
}

/// Where [`view`] leaves the opened folder's epoch for [`draft_id`].
fn epoch_id() -> egui::Id {
    egui::Id::unique("json-epoch")
}

/// The id of what is typed and not yet written. The opened folder is part of it: a draft typed in one project is never
/// written into another.
fn draft_id(ui: &egui::Ui, of: impl std::hash::Hash + std::fmt::Debug) -> egui::Id {
    let epoch: u64 = ui.data(|d| d.get_temp(epoch_id())).unwrap_or_default();
    egui::Id::unique((of, epoch))
}

/// Keys added from the + menu that have no value yet (a text key cannot be stored empty).
fn pending(ui: &egui::Ui, owner: &Owner) -> Vec<String> {
    let id = draft_id(ui, ("json-pending", owner.salt()));
    ui.data(|d| d.get_temp::<Vec<String>>(id))
        .unwrap_or_default()
}

fn pending_layout_id(epoch: u64, set: &str) -> egui::Id {
    egui::Id::unique(("json-pending-layout", epoch, set))
}

fn set_pending(ui: &egui::Ui, owner: &Owner, keys: Vec<String>) {
    let id = draft_id(ui, ("json-pending", owner.salt()));
    // Skipped entries need the pending keys without cloning their strings or formatting an owner salt.
    if let Owner::Set(set) = owner {
        let epoch = ui.data(|d| d.get_temp(epoch_id())).unwrap_or_default();
        let layout = pending_layout_id(epoch, set);
        ui.data_mut(|d| {
            if keys.is_empty() {
                d.remove::<u64>(layout);
            } else {
                d.insert_temp(layout, egui::util::hash(&keys));
            }
        });
    }
    ui.data_mut(|d| d.insert_temp(id, keys));
}

fn text_of<'a>(s: &'a Settings, key: &str) -> Option<&'a str> {
    s.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

/// A text box named `name`, committed on Enter or focus loss: the new text, when it changed.
fn text_box(
    ui: &mut egui::Ui,
    id: egui::Id,
    name: &str,
    current: &str,
    mut width: f32,
) -> Option<String> {
    // A following pill needs the full field width for measurement. Only a fresh row can wrap inside.
    if ui.layout().main_wrap && ui.cursor().left() + width > ui.max_rect().right() {
        ui.end_row();
        width = width.min(ui.max_rect().width());
    }
    let mut t = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| current.to_string());
    let r = super::name_input(
        crate::look::text_box(
            ui,
            egui::TextEdit::singleline(&mut t)
                .desired_width(width)
                .min_size(egui::vec2(width, 0.0)),
        ),
        name,
    );
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, t.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        // Esc cancels (AG10/AG11, trace-debug #57).
        if t.trim() != current.trim() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            return Some(t.trim().to_string());
        }
    }
    None
}

/// A known-paths list for a picker, cached while the scan and the plan stay the same.
fn known(
    ui: &egui::Ui,
    model: &AppModel,
    which: &str,
    make: impl FnOnce() -> Vec<String>,
) -> Arc<Vec<String>> {
    // `set_known` moves `evidence_rev`: a revision, not the Arc's address, which a new list can reuse.
    let key = (model.evidence_rev as usize, model.items_rev());
    path_picker::cached(ui, which, key, make)
}

/// The edits that store `path` under `mode` for `owner` (a set's `match1` of its derived path stays derived).
fn store(owner: &Owner, mode: Mode, path: &str, derived: &str) -> (String, Option<Value>) {
    match (owner, mode) {
        (Owner::Set(_), Mode::Exact(n)) => {
            (format!("match{n}"), stored_set_match(n, path, derived))
        }
        (_, m) => {
            let t = path.trim().replace('/', "\\");
            (m.key(), (!t.is_empty()).then(|| json!(t)))
        }
    }
}

/// The edits that store a path picked from a known-paths list. The lists use `/`; the app's own pick is stored in
/// PGPatcher's `\` (wave 2 #8), while a typed `/` still blocks (P26).
fn picked(owner: &Owner, mode: Mode, path: &str, derived: &str) -> (String, Option<Value>) {
    store(owner, mode, &path.replace('/', "\\"), derived)
}

/// The edit that removes `mode` for `owner` (a set's slot 1 match turns off as `match1 = ""`).
fn unstore(owner: &Owner, mode: Mode) -> (String, Option<Value>) {
    match (owner, mode) {
        (Owner::Set(_), Mode::Exact(n)) => match_toggle(n, false, ""),
        (_, m) => (m.key(), None),
    }
}

/// A texture match pill: how it matches (a drop-down: exact in a slot, or path contains), the path, a picker of
/// known paths for that kind of match, and ×.
#[allow(
    clippy::too_many_arguments,
    reason = "the Ui and the model it reads, then the set and owner, mode, path and derived text of one pill, the modes already taken, and the act queue it pushes to; they come from the row loop's own locals, so a struct would be built per pill only to be taken apart here"
)]
fn match_pill(
    ui: &mut egui::Ui,
    model: &AppModel,
    set: Option<&SetView>,
    owner: &Owner,
    mode: Mode,
    path: &str,
    derived: &str,
    taken: &[Mode],
    acts: &mut Vec<Act>,
) {
    pill(ui, |ui| {
        let mut picked_mode = mode;
        let r = egui::ComboBox::from_id_salt(("json-mode", owner.salt(), mode.key()))
            .selected_text(egui::RichText::new(mode.label(set)).small())
            .show_ui_036(ui, |ui| {
                // PGPatcher deprecates `path_contains`; a set keeps one it already has, and a delete section still
                // needs it to catch a whole folder (Note IZ2).
                let contains = (matches!(owner, Owner::Section(_)) || mode == Mode::Contains)
                    .then_some(Mode::Contains);
                for m in (1..=8u8).map(Mode::Exact).chain(contains) {
                    let free = m == mode || !taken.contains(&m);
                    ui.add_enabled_ui(free, |ui| {
                        ui.selectable_value(&mut picked_mode, m, m.label(set));
                    });
                }
            })
            .response;
        super::name_input(r, "Match type")
            .on_hover_text("Exact: a mesh's texture in this slot is exactly this path. Path contains: the diffuse path contains this text.");
        if picked_mode != mode && path.is_empty() {
            // Trace #20: a pill with no path yet is pending; the new mode takes its place (a store of "" is a no-op).
            acts.push(Act::Unpend(owner.clone(), mode.key()));
            acts.push(Act::Pend(owner.clone(), picked_mode.key()));
            let (k, v) = unstore(owner, mode);
            acts.push(Act::Edit(owner.clone(), k, v));
        } else if picked_mode != mode {
            let edits = vec![
                unstore(owner, mode),
                store(owner, picked_mode, path, derived),
            ];
            acts.push(Act::Edits(owner.clone(), edits));
        }
        let id = draft_id(ui, ("json-match", owner.salt(), mode.key()));
        let section = matches!(owner, Owner::Section(_)) && mode != Mode::Contains;
        let typed = text_box(ui, id, "Match path", path, 260.0);
        if let Some(t) = typed.as_ref().filter(|t| section && names_drive(t)) {
            ui.data_mut(|d| d.insert_temp(id, t.clone()));
        }
        if section
            && ui
                .data(|d| d.get_temp::<String>(id))
                .is_some_and(|t| names_drive(&t))
        {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "A path with a drive is not stored",
            );
        }
        if let Some(t) = typed.filter(|t| !(section && names_drive(t))) {
            let (k, v) = if t.is_empty() {
                acts.push(Act::Unpend(owner.clone(), mode.key()));
                unstore(owner, mode)
            } else {
                store(owner, mode, &t, derived)
            };
            acts.push(Act::Edit(owner.clone(), k, v));
        }
        if matches!(owner, Owner::Set(_)) && mode == Mode::Exact(1) && path == derived {
            ui.weak("derived from the set")
                .on_hover_text("Derived: the diffuse's own path; type another to change it");
        }
        let hover = match mode {
            Mode::Exact(_) => "Pick an exact texture path the scan found in this slot",
            Mode::Contains => "Pick a texture path; any diffuse path containing it matches",
        };
        path_picker::menu(ui, "▾", |ui| {
            let list = match mode {
                Mode::Exact(n) => known(ui, model, &format!("slot{n}"), || {
                    model.known_textures(Some(n - 1))
                }),
                Mode::Contains => known(ui, model, "any", || model.known_textures(None)),
            };
            if let Some(p) = path_picker::list(ui, ("json-pick", owner.salt(), mode.key()), &list) {
                let (k, v) = picked(owner, mode, &p, derived);
                acts.push(Act::Edit(owner.clone(), k, v));
                ui.close();
            }
        })
        .response
        .on_hover_text(hover);
        if remove_button(ui) {
            acts.push(Act::Unpend(owner.clone(), mode.key()));
            let (k, v) = unstore(owner, mode);
            acts.push(Act::Edit(owner.clone(), k, v));
        }
    });
}

/// The `nif_filter` pill: the text, a picker of known mesh folders, and ×.
fn nif_pill(ui: &mut egui::Ui, model: &AppModel, owner: &Owner, value: &str, acts: &mut Vec<Act>) {
    pill(ui, |ui| {
        ui.label(egui::RichText::new("mesh path contains").small())
            .on_hover_text("nif_filter: only meshes whose path contains this text");
        let id = draft_id(ui, ("json-nif", owner.salt()));
        if let Some(t) = text_box(ui, id, "Mesh path contains", value, 220.0) {
            let t = t.replace('/', "\\");
            acts.push(Act::Edit(
                owner.clone(),
                "nif_filter".into(),
                (!t.is_empty()).then(|| json!(t)),
            ));
        }
        path_picker::menu(ui, "▾", |ui| {
            // The list's search reads `\` as `/`, so the rows keep `/`; the pick is stored with `\`.
            let key = (model.evidence_rev as usize, 0);
            let dirs = path_picker::cached(ui, "json-mesh-dirs", key, || {
                model.known_mesh_dirs().to_vec()
            });
            if let Some(p) = path_picker::list(ui, ("json-nif-pick", owner.salt()), &dirs) {
                acts.push(Act::Edit(
                    owner.clone(),
                    "nif_filter".into(),
                    Some(json!(p.replace('/', "\\"))),
                ));
                ui.close();
            }
        })
        .response
        .on_hover_text("Pick a mesh folder the scan found");
        if remove_button(ui) {
            acts.push(Act::Unpend(owner.clone(), "nif_filter".into()));
            acts.push(Act::Edit(owner.clone(), "nif_filter".into(), None));
        }
    });
}

/// Review C15: a "Lock x" key says what it does; the schema's own label and the raw key are on hover.
fn key_label(k: &KeySpec) -> String {
    match k.label.strip_prefix("Lock ") {
        Some(what) => format!("Keep the original texture (PGPatcher won't replace it): {what}"),
        None => k.label.to_string(),
    }
}

/// A schema key's pill on a set: the same control as the TruePBR box.
fn key_pill(ui: &mut egui::Ui, k: &KeySpec, c: &Ctx, set: &str, acts: &mut Vec<Act>) {
    let key = edit_key(k.key);
    pill(ui, |ui| {
        if k.kind == KeyKind::Slot {
            // A slot command: set in the Slot commands dialog, shown here as written.
            let val = c.own.get(key).map(Value::to_string).unwrap_or_default();
            ui.label(egui::RichText::new(format!("{}: {val}", k.label)).small())
                .on_hover_text("A slot command; change it with Slot commands…");
            let locked = key
                .strip_prefix("slot")
                .and_then(|n| n.parse::<u8>().ok())
                .is_some_and(|n| c.locks.contains(&n));
            if locked {
                ui.label(egui::RichText::new("locked").small())
                    .on_hover_text("The slot is locked; unlock it to change its command");
            } else if c.read_only.is_none() && remove_button(ui) {
                acts.push(Act::Edit(
                    Owner::Set(set.to_string()),
                    key.to_string(),
                    None,
                ));
            }
            return;
        }
        if !matches!(k.kind, KeyKind::OnlyTrue | KeyKind::Object) {
            ui.label(egui::RichText::new(key_label(k)).small())
                .on_hover_text(format!("{} ({})", k.label, k.key));
        }
        let reason = disabled_reason(k, c);
        let mut edits = vec![];
        let r = ui.add_enabled_ui(reason.is_none(), |ui| {
            control(ui, k, c.own.get(key).cloned(), c, &mut edits);
        });
        if let Some(why) = reason {
            r.response.on_disabled_hover_text(why);
        }
        // Note FM33: the same rule as the set editor's cards.
        if kept_unused(k, c) {
            kept_line(ui, "The feature is off, so the writer skips this value");
        }
        if c.read_only.is_none() && remove_button(ui) {
            acts.push(Act::Unpend(Owner::Set(set.to_string()), k.key.to_string()));
            edits.push((key.to_string(), None));
        }
        acts.extend(
            edits
                .into_iter()
                .map(|(k, v)| Act::Edit(Owner::Set(set.to_string()), k, v)),
        );
    });
}

/// The match and filter keys a pill of their own draws.
fn is_match_key(key: &str) -> bool {
    key == "path_contains"
        || key == "nif_filter"
        || MATCH_KEYS.contains(&key)
        // Never offered (Note V2), and the writer's own.
        || key == "match_diffuse"
        || key == "match_normal"
}

/// The keys a set has, other than the matches: in schema order.
fn set_keys(own: &Settings) -> Vec<&'static KeySpec> {
    KEYS.iter()
        .filter(|k| !is_match_key(k.key))
        .filter(|k| own.contains_key(edit_key(k.key)))
        .collect()
}

/// The value a key added from the + menu starts with (`None`: a text key, which waits for its text).
fn start_value(k: &KeySpec) -> Option<Value> {
    match k.kind {
        KeyKind::OnlyTrue | KeyKind::Object | KeyKind::Tri => Some(json!(true)),
        KeyKind::Number(NumRange::Int(_)) => Some(json!(alpha_default(k.key))),
        // Note NA1: a number starts where it does something (`start_number`), else at its fixed default, else 0.
        KeyKind::Number(_) => Some(json!(start_number(k.key)
            .or_else(|| {
                FIXED_NUMBERS
                    .iter()
                    .find(|(d, _)| *d == k.key)
                    .map(|(_, x)| *x)
            })
            .unwrap_or(0.0))),
        // AG133: floats; the fuzz colour starts from its default, the others from white.
        KeyKind::Rgb | KeyKind::Rgba => Some(json!(start_rgb(k.key))),
        KeyKind::Text | KeyKind::Slot => None,
    }
}

fn set_entry(
    ui: &mut egui::Ui,
    model: &AppModel,
    v: &SetView,
    lines: &IssueLines,
    nav: &mut Nav,
    acts: &mut Vec<Act>,
) {
    let owner = Owner::Set(v.id.clone());
    let (errors, warnings, mine) = lines.of_set(&v.id);
    let open = !nav.closed.contains(&v.id);
    let stroke = if !errors.is_empty() {
        RED
    } else if !mine.is_empty() || !warnings.is_empty() {
        AMBER
    } else {
        ui.visuals().widgets.noninteractive.bg_stroke.color
    };
    let framed = entry_frame(ui, stroke).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let mut title = egui::RichText::new(&v.id).strong();
            if !mine.is_empty() {
                title = title.strikethrough().color(ui.visuals().warn_fg_color);
            }
            if ui
                .small_button(if open { "Collapse" } else { "Expand" })
                .clicked()
            {
                acts.push(Act::Fold(v.id.clone()));
            }
            ui.label(title);
            if let Some(p) = &v.prefix {
                ui.weak(format!("→ {p}"));
            }
            if ui
                .small_button("Show")
                .on_hover_text("Select this set in the main window")
                .clicked()
            {
                acts.push(Act::Select(SetRef::of(v)));
            }
        });
        for line in mine {
            ui.colored_label(ui.visuals().warn_fg_color, line);
        }
        issue_lines(ui, errors.iter(), warnings.iter());
        if !open {
            return;
        }
        let c = context_of(model, &v.id, Some(v));
        let derived = v.derived_match.clone().unwrap_or_default();
        let active = active_matches(&c.own, &derived);
        let mut taken: Vec<Mode> = active.iter().map(|(n, _)| Mode::Exact(*n)).collect();
        let contains = text_of(&c.own, "path_contains").map(str::to_string);
        if contains.is_some() {
            taken.push(Mode::Contains);
        }
        let waiting = pending(ui, &owner);
        ui.horizontal_wrapped(|ui| {
            for (n, path) in &active {
                match_pill(
                    ui,
                    model,
                    Some(v),
                    &owner,
                    Mode::Exact(*n),
                    path,
                    &derived,
                    &taken,
                    acts,
                );
            }
            // Trace #18: an exact slot with no known path is a pending pill, not an invisible `matchN = ""`.
            // Slot 1 too: a pill switched to slot 1 (turned off, `match1 = ""`) would otherwise vanish.
            for n in (1..=8u8).filter(|n| {
                waiting.contains(&format!("match{n}")) && !taken.contains(&Mode::Exact(*n))
            }) {
                match_pill(
                    ui,
                    model,
                    Some(v),
                    &owner,
                    Mode::Exact(n),
                    "",
                    &derived,
                    &taken,
                    acts,
                );
            }
            if contains.is_some() || waiting.iter().any(|k| k == "path_contains") {
                let p = contains.clone().unwrap_or_default();
                match_pill(
                    ui,
                    model,
                    Some(v),
                    &owner,
                    Mode::Contains,
                    &p,
                    &derived,
                    &taken,
                    acts,
                );
            }
            let nif = text_of(&c.own, "nif_filter").map(str::to_string);
            if nif.is_some() || waiting.iter().any(|k| k == "nif_filter") {
                nif_pill(ui, model, &owner, nif.as_deref().unwrap_or(""), acts);
            }
            for k in set_keys(&c.own) {
                key_pill(ui, k, &c, &v.id, acts);
            }
            for key in waiting.iter().filter(|k| !is_match_key(k)) {
                if let Some(k) = spec(key).filter(|_| !c.own.contains_key(key.as_str())) {
                    key_pill(ui, k, &c, &v.id, acts);
                }
            }
            // Hand-written keys sdc does not know: shown, and removable.
            for (k, val) in c.own.iter().filter(|(k, _)| {
                let switch = matches!(k.as_str(), "glint_on" | "fuzz_on");
                spec(k).is_none() && !switch && !is_match_key(k)
            }) {
                pill(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!("{k}: {val}"))
                            .small()
                            .color(ui.visuals().warn_fg_color),
                    )
                    .on_hover_text("A key Tessalith does not know; it is kept as written");
                    if remove_button(ui) {
                        acts.push(Act::RemoveUnknown(v.id.clone(), k.clone()));
                    }
                });
            }
            add_set_key_menu(ui, v, &c, &owner, &taken, &waiting, acts);
        });
    });
    if nav.scroll == Some(Spot::Entry(v.id.clone())) {
        ui.scroll_to_rect(framed.response.rect, Some(egui::Align::Center));
    }
    // A pending key that now has a value is no longer pending (read again: the + menu may have added one).
    let left: Vec<String> = pending(ui, &owner)
        .into_iter()
        .filter(|k| {
            // A stored empty match (slot 1 turned off, `match1 = ""`) has no pill, so it keeps waiting.
            !v.settings.contains_key(edit_key(k))
                || (is_match_key(k)
                    && matches!(v.settings.get(edit_key(k)), Some(Value::String(s)) if s.is_empty()))
        })
        .collect();
    set_pending(ui, &owner, left);
}

fn add_set_key_menu(
    ui: &mut egui::Ui,
    v: &SetView,
    c: &Ctx,
    owner: &Owner,
    taken: &[Mode],
    waiting: &[String],
    acts: &mut Vec<Act>,
) {
    crate::look::menu_button_036(ui, "+ key", |ui| {
        crate::look::menu_button_036(ui, "Match", |ui| {
            let addable = free_slots(v);
            for n in 1..=8u8 {
                if taken.contains(&Mode::Exact(n)) {
                    continue;
                }
                if ui.button(Mode::Exact(n).label(Some(v))).clicked() {
                    // Slot 2 always waits for a typed path here, though + starts it from the set's.
                    let path = addable
                        .iter()
                        .find(|a| a.n == n && n != 2)
                        .map(|a| a.path.clone())
                        .unwrap_or_default();
                    if n != 1 && path.is_empty() {
                        add_pending(ui, owner, waiting, &format!("match{n}"));
                    } else {
                        let (k, val) = match_toggle(n, true, &path);
                        acts.push(Act::Edit(owner.clone(), k, val));
                    }
                    ui.close();
                }
            }
            if !c.own.contains_key("nif_filter")
                && ui.button("mesh path contains (nif_filter)").clicked()
            {
                add_pending(ui, owner, waiting, "nif_filter");
                ui.close();
            }
        });
        ui.separator();
        for k in KEYS.iter().filter(|k| {
            !is_match_key(k.key) && k.kind != KeyKind::Slot && !c.own.contains_key(edit_key(k.key))
        }) {
            // PBR grass: a key grass ignores would be stored but never shown, and come back on a switch to pbr.
            if c.grass && grass_ignores(k.key) {
                continue;
            }
            // A sub-key of glint or fuzz is offered while the feature is on.
            if let Some((obj, _)) = k.key.split_once('.') {
                if c.own.get(&format!("{obj}_on")).and_then(Value::as_bool) != Some(true) {
                    continue;
                }
            }
            let reason = disabled_reason(k, c);
            let r = ui
                .add_enabled(reason.is_none(), egui::Button::new(key_label(k)))
                .on_hover_text(format!("{} ({})", k.label, k.key));
            let r = super::off_hover(r, reason.as_deref());
            if r.clicked() {
                match start_value(k) {
                    Some(val) => acts.push(Act::Edit(
                        owner.clone(),
                        edit_key(k.key).to_string(),
                        Some(val),
                    )),
                    None => add_pending(ui, owner, waiting, k.key),
                }
                ui.close();
            }
        }
    });
}

fn add_pending(ui: &egui::Ui, owner: &Owner, waiting: &[String], key: &str) {
    let mut w = waiting.to_vec();
    if !w.iter().any(|k| k == key) {
        w.push(key.to_string());
    }
    set_pending(ui, owner, w);
}

fn section_entry(
    ui: &mut egui::Ui,
    model: &AppModel,
    i: usize,
    s: &Settings,
    hits: &[DeleteHit],
    acts: &mut Vec<Act>,
) {
    let owner = Owner::Section(i);
    entry_frame(ui, RED).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(format!("Delete section {}", i + 1)).strong());
            if ui
                .small_button("Remove")
                .on_hover_text("Remove this section")
                .clicked()
            {
                acts.push(Act::RemoveSection(i));
            }
        });
        if let Some(why) = not_written_reason(s) {
            ui.colored_label(ui.visuals().warn_fg_color, why);
        }
        for why in match_warnings(s) {
            ui.colored_label(ui.visuals().warn_fg_color, why);
        }
        for h in hits.iter().filter(|h| h.section == i) {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("⚠ Deletes shapes of set {}: {}", h.set_id, h.why),
            );
        }
        let mut taken: Vec<Mode> = (1..=8u8)
            .filter(|n| s.contains_key(&format!("match{n}")))
            .map(Mode::Exact)
            .collect();
        if s.contains_key("path_contains") {
            taken.push(Mode::Contains);
        }
        let waiting = pending(ui, &owner);
        ui.horizontal_wrapped(|ui| {
            for m in taken.clone() {
                let p = text_of(s, &m.key()).unwrap_or("").to_string();
                match_pill(ui, model, None, &owner, m, &p, "", &taken, acts);
            }
            for key in waiting
                .iter()
                .filter(|k| is_match_key(k) && *k != "nif_filter")
            {
                let m = if key == "path_contains" {
                    Mode::Contains
                } else {
                    Mode::Exact(key[5..].parse().unwrap_or(1))
                };
                if !taken.contains(&m) {
                    match_pill(ui, model, None, &owner, m, "", "", &taken, acts);
                }
            }
            let nif = text_of(s, "nif_filter").map(str::to_string);
            if nif.is_some() || waiting.iter().any(|k| k == "nif_filter") {
                nif_pill(ui, model, &owner, nif.as_deref().unwrap_or(""), acts);
            }
            pill(ui, |ui| {
                ui.label(egui::RichText::new("delete: true").small())
                    .on_hover_text("PGPatcher deletes every trishape this section matches");
            });
            crate::look::menu_button_036(ui, "+ key", |ui| {
                for n in 1..=8u8 {
                    if !taken.contains(&Mode::Exact(n))
                        && ui.button(Mode::Exact(n).label(None)).clicked()
                    {
                        add_pending(ui, &owner, &waiting, &format!("match{n}"));
                        ui.close();
                    }
                }
                if !taken.contains(&Mode::Contains) && ui.button("path contains").clicked() {
                    add_pending(ui, &owner, &waiting, "path_contains");
                    ui.close();
                }
                if nif.is_none() && ui.button("mesh path contains (nif_filter)").clicked() {
                    add_pending(ui, &owner, &waiting, "nif_filter");
                    ui.close();
                }
            });
        });
    });
    let left: Vec<String> = pending(ui, &owner)
        .into_iter()
        .filter(|k| !s.contains_key(k.as_str()))
        .collect();
    set_pending(ui, &owner, left);
}

#[cfg(feature = "test-hooks")]
thread_local! {
    // Per thread: tests run side by side, each drawing on its own thread.
    static BUILDS: Cell<usize> = const { Cell::new(0) };
}

/// How often this thread's editor rebuilt its JSON text and issues (tests: once per revision, not once per frame).
#[cfg(feature = "test-hooks")]
pub fn cache_builds() -> usize {
    BUILDS.get()
}

/// Everything the editor derives from the model, rebuilt only when `AppModel::json_key` changes (DECISIONS AG109).
#[derive(Clone)]
struct Built {
    key: (crate::model::ViewKey, u64, u64, String),
    entries: Arc<Vec<(SetView, EntryInput)>>,
    text: Arc<String>,
    issues: Arc<JsonIssues>,
    lines: Arc<IssueLines>,
    hits: Arc<Vec<DeleteHit>>,
    layout_keys: Arc<Vec<u64>>,
    spots: Arc<Vec<Spot>>,
}

fn built(ui: &egui::Ui, model: &AppModel) -> Built {
    let id = egui::Id::unique("json-editor-built");
    let key = model.json_key();
    if let Some(b) = ui
        .data(|d| d.get_temp::<Built>(id))
        .filter(|b| b.key == key)
    {
        return b;
    }
    #[cfg(feature = "test-hooks")]
    BUILDS.set(BUILDS.get() + 1);
    // Only the entries the file gets: the statics rule's dropped sets are left out, as export does (design §5.1).
    let entries = written_json_entries(model);
    let mut inputs: Vec<EntryInput> = entries.iter().map(|(_, e)| e.clone()).collect();
    inputs.extend(
        model
            .sections()
            .iter()
            .filter(|s| crate::model::sections::written(s))
            .map(|s| EntryInput {
                settings: s.clone(),
                section: true,
                ..EntryInput::default()
            }),
    );
    let ids: Vec<&str> = entries.iter().map(|(v, _)| v.id.as_str()).collect();
    let issues = json_issues(model, &ids);
    let hits = delete_hits(model);
    let lines = IssueLines::of(&issues, &hits);
    // Both stored and resolved settings matter: an automatic feature can change a pill's unused label.
    let layout_keys = entries
        .iter()
        .map(|(v, e)| {
            egui::util::hash((
                &v.prefix,
                &v.settings,
                &e.settings,
                &v.derived_match,
                &v.locks,
                v.slot_names() as u8,
                v.rfaos,
                lines.of_set(&v.id),
            ))
        })
        .collect();
    let b = Built {
        key,
        text: Arc::new(to_text(&document(&inputs))),
        spots: Arc::new(error_spots(&entries, &issues, &lines)),
        lines: Arc::new(lines),
        hits,
        layout_keys: Arc::new(layout_keys),
        issues: Arc::new(issues),
        entries: Arc::new(entries),
    };
    ui.data_mut(|d| d.insert_temp(id, b.clone()));
    b
}

/// A place Next error can go to: the General box, or a set's entry.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Spot {
    General,
    Entry(String),
}

/// The editor's view state: the search text, the folded entries and where Next error is.
#[derive(Clone, Default)]
struct Nav {
    tab: bool,
    query: String,
    closed: BTreeSet<String>,
    current: Option<Spot>,
    /// Scroll to this at the next draw.
    scroll: Option<Spot>,
    /// The clicked Show target, valid only on the editor's next consecutive pass.
    show: Option<(u64, SetRef)>,
}

type Entries = [(SetView, EntryInput)];

/// The editor's issue lines by set, each list in the order the issues came, found by the set id folded as `same_id`
/// folds it (two entries of one id show the same lines).
#[derive(Default)]
struct IssueLines {
    errors: HashMap<String, Vec<String>>,
    warnings: HashMap<String, Vec<String>>,
    deletes: HashMap<String, Vec<String>>,
}

impl IssueLines {
    fn of(issues: &JsonIssues, hits: &[DeleteHit]) -> Self {
        let by_id = |l: &[(String, String)]| {
            let mut m: HashMap<String, Vec<String>> = HashMap::new();
            for (id, text) in l {
                m.entry(fold_id(id)).or_default().push(text.clone());
            }
            m
        };
        let mut deletes = HashMap::<String, Vec<String>>::new();
        for h in hits {
            deletes.entry(fold_id(&h.set_id)).or_default().push(format!(
                "⚠ Delete section {} deletes the shapes this set is for: {}",
                h.section + 1,
                h.why
            ));
        }
        IssueLines {
            errors: by_id(&issues.errors),
            warnings: by_id(&issues.warnings),
            deletes,
        }
    }

    /// Errors, warnings and delete-section lines for set `id`.
    fn of_set(&self, id: &str) -> (&[String], &[String], &[String]) {
        fn get<'a>(m: &'a HashMap<String, Vec<String>>, key: &str) -> &'a [String] {
            m.get(key).map_or(&[], Vec::as_slice)
        }
        let key = fold_id(id);
        (
            get(&self.errors, &key),
            get(&self.warnings, &key),
            get(&self.deletes, &key),
        )
    }
}

/// The spots with an error, in the order they are shown (never filtered, AG108).
fn error_spots(entries: &Entries, issues: &JsonIssues, lines: &IssueLines) -> Vec<Spot> {
    let general = (!issues.general_errors.is_empty()).then_some(Spot::General);
    general
        .into_iter()
        .chain(
            entries
                .iter()
                .filter(|(v, _)| lines.errors.contains_key(&fold_id(&v.id)))
                .map(|(v, _)| Spot::Entry(v.id.clone())),
        )
        .collect()
}

/// The spot after (or before) `cur`, wrapping; the first (or last) when `cur` is none or gone.
fn step(spots: &[Spot], cur: &Option<Spot>, forward: bool) -> Option<Spot> {
    let n = spots.len();
    let at = cur.as_ref().and_then(|c| spots.iter().position(|s| s == c));
    let i = match (at, forward) {
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
        (None, true) => 0,
        (None, false) => n.checked_sub(1)?,
    };
    spots.get(i).cloned()
}

/// Go to `spot`: unfold it, scroll to it, and drop a search that hides it. Whether the search was dropped.
fn jump(nav: &mut Nav, entries: &Entries, spot: Spot) -> bool {
    let mut cleared = false;
    if let Spot::Entry(id) = &spot {
        nav.closed.remove(id);
        let q = folded_query(&nav.query);
        let hidden = entries
            .iter()
            .any(|(v, e)| same_id(&v.id, id) && !matches(v, e, q.as_deref()));
        if hidden {
            nav.query.clear();
            cleared = true;
        }
    }
    nav.scroll = Some(spot.clone());
    nav.current = Some(spot);
    cleared
}

/// The search text as `matches` reads it: trimmed and lower case, `None` when empty (every entry shows).
fn folded_query(query: &str) -> Option<String> {
    let q = query.trim().to_lowercase();
    (!q.is_empty()).then_some(q)
}

/// Whether `s` holds `q`, a lower-case search text, ignoring case. Plain ASCII on both sides, the usual case, is
/// compared in place; anything else folds as `str::to_lowercase` does.
fn holds_folded(s: &str, q: &str) -> bool {
    if s.is_ascii() && q.is_ascii() {
        return s
            .as_bytes()
            .windows(q.len())
            .any(|w| w.eq_ignore_ascii_case(q.as_bytes()));
    }
    s.to_lowercase().contains(q)
}

/// Whether the entry shows under the search text `q` (`folded_query`): a case-insensitive substring of the set's name or
/// of any path in it. The name is tested before any path is built.
fn matches(v: &SetView, e: &EntryInput, q: Option<&str>) -> bool {
    let Some(q) = q else {
        return true;
    };
    holds_folded(&v.id, q)
        || active_matches(&e.settings, &e.derived_match)
            .iter()
            .any(|(_, p)| holds_folded(p, q))
        || e.slots.values().any(|p| holds_folded(p, q))
        || e.settings
            .iter()
            .filter(|(k, _)| k.starts_with("match") || is_match_key(k) || k.starts_with("slot"))
            .filter_map(|(_, val)| val.as_str())
            .any(|p| holds_folded(p, q))
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// The counts, Prev / Next error, and the search box. Returns whether Prev and Next were clicked, and the entries
/// (indices) the search leaves shown, matched once for the count and the rows.
fn toolbar(
    ui: &mut egui::Ui,
    nav: &mut Nav,
    issues: &JsonIssues,
    entries: &Entries,
    spots: &[Spot],
) -> (bool, bool, Vec<usize>) {
    let (errors, warnings) = (issues.error_count(), issues.warning_count());
    let mut clicked = (false, false);
    let mut shown = vec![];
    ui.horizontal_wrapped(|ui| {
        let text = format!(
            "{}, {}",
            plural(errors, "error"),
            plural(warnings, "warning")
        );
        let text = egui::RichText::new(text).strong();
        ui.label(match (errors, warnings) {
            (0, 0) => text.weak(),
            (0, _) => text.color(ui.visuals().warn_fg_color),
            _ => text.color(ui.visuals().error_fg_color),
        });
        let on = !spots.is_empty();
        clicked.0 = ui
            .add_enabled(on, egui::Button::new("Prev"))
            .on_hover_text("The previous entry with an error (Shift+F8)")
            .clicked();
        clicked.1 = ui
            .add_enabled(on, egui::Button::new("Next error"))
            .on_hover_text("The next entry with an error, wrapping at the end (F8)")
            .clicked();
        super::name_input(
            crate::look::text_box(
                ui,
                egui::TextEdit::singleline(&mut nav.query)
                    .hint_text("Search sets and paths")
                    .desired_width(220.0),
            ),
            "Search sets and paths",
        );
        let q = folded_query(&nav.query);
        shown = entries
            .iter()
            .enumerate()
            .filter(|(_, (v, e))| matches(v, e, q.as_deref()))
            .map(|(i, _)| i)
            .collect();
        ui.weak(format!("showing {} of {}", shown.len(), entries.len()));
    });
    (clicked.0, clicked.1, shown)
}

/// Errors and warnings that belong to no entry.
fn general_box(ui: &mut egui::Ui, issues: &JsonIssues, nav: &mut Nav) {
    if issues.general_errors.is_empty() && issues.general_warnings.is_empty() {
        return;
    }
    let stroke = if issues.general_errors.is_empty() {
        AMBER
    } else {
        RED
    };
    let r = entry_frame(ui, stroke).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(egui::RichText::new("General").strong());
        issue_lines(
            ui,
            issues.general_errors.iter(),
            issues.general_warnings.iter(),
        );
    });
    if nav.scroll == Some(Spot::General) {
        ui.scroll_to_rect(r.response.rect, Some(egui::Align::Center));
    }
    ui.add_space(6.0);
}

/// Red lines for errors, amber for warnings.
fn issue_lines<'a>(
    ui: &mut egui::Ui,
    errors: impl Iterator<Item = &'a String>,
    warnings: impl Iterator<Item = &'a String>,
) {
    for t in errors {
        ui.colored_label(ui.visuals().error_fg_color, format!("✖ {t}"));
    }
    for t in warnings {
        ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {t}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use egui_kittest::{kittest::Queryable, Harness};

    fn editor(width: f32, read_only: bool) -> Harness<'static, AppModel> {
        use std::fmt::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("textures");
        std::fs::create_dir(&root).unwrap();
        let mut toml = String::new();
        for i in 0..10 {
            let file = format!("p{i}.png");
            image::RgbImage::new(16, 16).save(root.join(&file)).unwrap();
            writeln!(toml, "[files.'{file}']\nsubtype = 'pbr_albedo'").unwrap();
        }
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
        let session = Arc::new(engine::session::Session::new().unwrap());
        let mut m = AppModel::new(Default::default(), None, session);
        m.open_folder(root);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        m.edit_docs("Pills", None, true, |_, doc| {
            doc.set_value("p0", "emissive", Some(json!(true)));
            doc.set_value("p0", "emissive_color", Some(json!([1, 1, 1])));
            doc.set_value("p0", "subsurface_foliage", Some(json!(true)));
        });
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        if read_only {
            std::fs::write(dir.path().join("sdc.toml"), "[").unwrap();
            m.project = Some(crate::project::ProjectDoc::open(dir.path()));
            assert!(m.sets_read_only_reason().is_some());
        }
        Harness::builder()
            .with_size(egui::vec2(width, 620.0))
            .with_context_setup(|ctx| {
                crate::fonts::install_system_fonts(ctx).unwrap();
            })
            .build_ui_state(
                move |ui, m| {
                    let _keep = &dir;
                    if let Some(key) =
                        ui.data_mut(|d| d.remove_temp::<String>(egui::Id::unique("pending-test")))
                    {
                        set_pending(ui, &Owner::Set("p9".into()), vec![key]);
                    }
                    view(ui, m);
                },
                m,
            )
    }

    #[test]
    fn layout_colour_stays_wrapped_and_releases_the_wheel() {
        let mut h = editor(540.0, true);
        h.get_by_label("Next error").click();
        h.run_steps(16);
        let top = h.get_by_label("p1").rect().top();
        h.step();
        assert_eq!(top, h.get_by_label("p1").rect().top());
        h.run();
        h.hover_at(egui::pos2(450.0, 550.0));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -240.0),
            source: egui::MouseWheelSource::Wheel,
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        });
        h.run_steps(20);
        assert!(h.get_by_label("p1").rect().top() < top - 100.0);
    }

    #[test]
    fn layout_release_needs_an_idle_measurement() {
        let mut h = editor(800.0, false);
        h.run();
        // A clamp warning can survive the release pass at exactly the active height.
        h.ctx.data_mut(|d| {
            for m in d.iter_mut_temp_by_type::<Measurement>() {
                m.active = true;
            }
        });
        h.step();
        assert!(h.ctx.data(|d| d
            .iter_temp_by_type::<Measurement>()
            .any(|m| !m.settled && !m.active)));
        h.run();
        assert!(h
            .ctx
            .data(|d| d.iter_temp_by_type::<Measurement>().all(|m| m.settled)));
    }

    #[test]
    fn layout_pending_key_remeasures_only_its_offscreen_entry() {
        use super::super::pgp_fields::context_builds;
        let mut h = editor(800.0, false);
        h.run();
        let before = context_builds();
        h.step();
        let visible = context_builds() - before;
        for key in ["rename", "nif_filter", "match2"] {
            h.ctx
                .data_mut(|d| d.insert_temp(egui::Id::unique("pending-test"), key.to_owned()));
            let before = context_builds();
            h.step();
            assert_eq!(context_builds() - before, visible + 1, "{key}");
            h.run();
        }
    }

    #[test]
    fn layout_jitter_stops_holding_the_scroll_target() {
        let mut h = editor(800.0, false);
        h.run();
        let id = egui::Id::unique("json-editor-nav");
        h.ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Nav>(id).scroll = Some(Spot::Entry("p0".into()))
        });
        for _ in 0..12 {
            h.ctx.data_mut(|d| {
                for m in d.iter_mut_temp_by_type::<Measurement>() {
                    m.height += 1.0;
                }
            });
            h.step();
        }
        assert!(h
            .ctx
            .data(|d| d.get_temp::<Nav>(id).unwrap().scroll.is_none()));
        assert!(h
            .ctx
            .data(|d| d.iter_temp_by_type::<Measurement>().all(|m| m.settled)));
    }

    /// Trace-debug wave 2 #8: the picker lists `textures/...` with `/`; a pick stores PGPatcher's `\`, and slot 1's
    /// own diffuse picked from the list stays derived.
    #[test]
    fn exact_pick_on_set_stores_backslashes() {
        let set = Owner::Set("landscape/rock01".into());
        let derived = r"landscape\rock01";
        assert_eq!(
            picked(&set, Mode::Exact(2), "textures/architecture/x_n", derived),
            ("match2".into(), Some(json!(r"textures\architecture\x_n")))
        );
        assert_eq!(
            picked(&set, Mode::Exact(1), "textures/landscape/rock01", derived),
            ("match1".into(), None)
        );
    }
}
