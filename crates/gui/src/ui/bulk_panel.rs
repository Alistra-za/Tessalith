//! The centre panel for two or more textures or sets (M6 Track F3a, design §3-4). Drawing only: every edit is a
//! model call, made after drawing.
use super::group::{collapsing_group, GroupHead};
use super::settings_panel::{
    column_widths, control_slot, editor, field_label, likely_buttons, name_reset, offered_groups,
    own_name_after_link, reach_combo, set_group_open, subtype_label, switch_hover, type_options,
    waiting_button, RowEdit, NO_REACH_HOVER,
};
use crate::look::Combo036 as _;
use crate::model::bulk::{
    is_value_dependent, type_reach, BulkField, BulkOp, BulkView, GreenReach, EFFORT_RUNGS,
};
use crate::model::fields::{
    effort_field, field_help, FieldView, BULK_FILTER_HELP, EFFORT_FIELDS, VARIANCE_BAKE,
};
use crate::model::labels::{type_hover, variance_bake_help, GREEN_TO_DIRECTX, GREEN_TO_OPENGL};
use crate::model::panel_groups::{self, PanelGroup};
use crate::model::sets::SlotKind;
use crate::model::AppModel;
use eframe::egui;
use engine::config::{GreenConvention, Subtype};
use engine::policy::ResolvedJob;
use serde::Deserialize as _;
use serde_json::Value;
use std::fmt::Write as _;

enum Act {
    /// Note NS9: a rung picked on the Effort row over mixed formats.
    Effort(String),
    Kind(Option<SlotKind>),
    Edit(&'static str, RowEdit),
    Reencode(Vec<String>),
    Decide(Vec<String>, Subtype),
    SetGroupOpen(PanelGroup, bool),
    Green(GreenConvention),
}

/// "{m} other selected textures already have a type." (the card's line under Apply).
fn typed_peers_line(m: usize) -> String {
    if m == 1 {
        "1 other selected texture already has a type.".into()
    } else {
        format!("{m} other selected textures already have a type.")
    }
}

/// The picker's stored pick: the folder and the new selection it was made under (`folder_epoch`, since another project
/// can hold the same relative names, and `new_selections`, since a cleared selection abandons it), the textures it was
/// made for, and the type.
type Pick = ((u64, u64), Vec<String>, Option<Subtype>);

/// Task 10 (3d-R3): the selected textures that wait for a type, asked once for all of them. `typed` counts the
/// selected textures that already have one. Drawn only when some selected texture asks.
fn undecided_card(
    ui: &mut egui::Ui,
    model: &AppModel,
    keys: &[String],
    typed: usize,
    offered: &[Subtype],
    likely: &[(Subtype, String)],
) -> Option<Act> {
    if keys.is_empty() {
        return None;
    }
    let n = keys.len();
    ui.add_space(4.0);
    ui.label(if n == 1 {
        "What kind is this texture?".to_string()
    } else {
        format!("What kind are these {n} textures?")
    });
    let id = ui.scope_id().with("bulk-undecided-type");
    let pick_owner = (model.folder_epoch, model.new_selections);
    // The pick belongs to this folder, this set of textures and a type every one of them is offered (offered;
    // complex_grass depends on the texture): another folder, selection, target or grass context shows no pick and
    // leaves Apply off. It is compared in place, and a frame with no pick stores no key list, so a stable frame copies
    // none.
    let mut chosen: Option<Subtype> = ui
        .data_mut(|d| {
            let (epoch, ks, st) = d.get_temp_mut_or_default::<Pick>(id);
            (*epoch == pick_owner && ks == keys)
                .then_some(*st)
                .flatten()
        })
        .filter(|st| offered.contains(st));
    if let Some(st) = likely_buttons(ui, likely) {
        chosen = Some(st);
    }
    let name = format!("Type for {n} texture{}", if n == 1 { "" } else { "s" });
    let shown = chosen.map_or_else(|| "Choose a type".to_string(), subtype_label);
    ui.horizontal(|ui| {
        let r = egui::ComboBox::from_id_salt(id)
            .selected_text(&shown)
            .show_ui_036(ui, |ui| {
                // The list starts from the grass one, since `complex_grass` is the one type
                // that depends on the texture; `offered` keeps what every selected texture is offered.
                let groups: Vec<(&str, Vec<Subtype>)> = offered_groups(model.type_mode(), true)
                    .into_iter()
                    .map(|(h, ms)| {
                        (
                            h,
                            ms.into_iter()
                                .filter(|st| st.is_custom() || offered.contains(st))
                                .collect(),
                        )
                    })
                    .filter(|(_, ms): &(&str, Vec<Subtype>)| !ms.is_empty())
                    .collect();
                for (heading, members) in &groups {
                    ui.label(egui::RichText::new(*heading).weak());
                    for &st in members {
                        if super::type_picker::choice(
                            ui,
                            st,
                            chosen == Some(st),
                            crate::model::labels::type_info(st).label,
                            model.type_mode().lock(st),
                        ) {
                            chosen = Some(st);
                        }
                    }
                }
            })
            .response;
        super::helper_panel::named(&r, egui::Role::ComboBox, &name, Some(&shown));
        if let Some(st) = chosen.filter(|s| s.is_custom()) {
            r.on_hover_text(type_hover(st));
        }
    });
    ui.data_mut(|d| {
        let stored = d.get_temp_mut_or_default::<Pick>(id);
        if chosen.is_none() {
            if stored.2.is_some() {
                *stored = Pick::default();
            }
        } else if stored.0 != pick_owner || stored.1 != keys || stored.2 != chosen {
            *stored = (pick_owner, keys.to_vec(), chosen);
        }
    });
    let off = model.fix_off().or_else(|| {
        chosen
            .is_none()
            .then(|| "Pick a type from the list first".to_string())
    });
    let r = ui.add_enabled(off.is_none(), egui::Button::new(format!("Apply to {n}")));
    let r = super::off_hover(r, off.as_deref());
    let act = (r.clicked() && off.is_none())
        .then_some(chosen)
        .flatten()
        .map(|st| Act::Decide(keys.to_vec(), st));
    if typed > 0 {
        ui.weak(typed_peers_line(typed));
    }
    ui.add_space(4.0);
    if act.is_some() {
        ui.data_mut(|d| d.remove::<Pick>(id));
    }
    act
}

/// Note FI3: re-encode the selection's skipped DDS files (the S6 `reencode` selector, a plan-time field, so not a
/// `FIELDS` row). Files another input already writes, or whose entry takes no edit, are left out, named on hover.
fn reencode_row(ui: &mut egui::Ui, model: &AppModel, view: &BulkView, acts: &mut Vec<Act>) {
    let (ok, blocked, refused) = &view.reencode;
    let (left_out, names) = &view.left_out;
    let (k, j) = (ok.len(), blocked.len() + refused.len());
    if k == 0 && j == 0 {
        return;
    }
    // As the texture panel's button: while the last edit is planned, the split does not know its files.
    let off = model.fix_off();
    ui.horizontal(|ui| {
        let (text, off) = if k == 0 {
            let why = if refused.is_empty() {
                left_out
            } else {
                names
            };
            ("Re-encode DDS files".to_string(), Some(why.as_str()))
        } else {
            let s = if k == 1 { "" } else { "s" };
            (format!("Re-encode {k} DDS file{s}"), off.as_deref())
        };
        let r = ui
            .add_enabled(off.is_none(), egui::Button::new(text))
            .on_hover_text(
                "Decode them and encode them again with this project's settings. Block-compressed files lose some quality.",
            );
        let r = super::off_hover(r, off);
        if r.clicked() {
            acts.push(Act::Reencode(ok.clone()));
        }
        if k > 0 && j > 0 {
            ui.weak(format!("({left_out})")).on_hover_text(names);
        }
    });
}

pub fn draw(ui: &mut egui::Ui, model: &mut AppModel, to_top: bool) {
    let mut acts = vec![];
    // Chips and rows come from one cached view (F3a: nothing recomputed per frame).
    let view = model.bulk_view();
    // The cached view holds chips only for two or more selected sets, and its All chip counts them.
    let chips = &view.chips;
    let set_count = chips.first().map_or(0, |c| c.sets_with);
    if set_count >= 2 {
        ui.heading(format!("{set_count} sets selected"));
        ui.horizontal_wrapped(|ui| {
            for c in chips {
                let on = model.bulk.kind == c.kind;
                if ui
                    .selectable_label(on, format!("{} ({})", c.label, c.members.len()))
                    .clicked()
                {
                    acts.push(Act::Kind(c.kind));
                }
            }
        });
        if let Some(c) = chips
            .iter()
            .find(|c| c.kind == model.bulk.kind && c.sets_with < set_count)
        {
            ui.weak(format!("applies to {} of {set_count} sets", c.sets_with));
        }
    }
    let keys = &view.keys;
    // A kind chip of two sets can hold one texture (final fix wave A7).
    ui.heading(format!(
        "{} selected",
        crate::model::code_text::counted(keys.len(), "texture", "textures")
    ));
    if let Some(r) = &model.bulk.report {
        ui.weak(r);
    }
    reencode_row(ui, model, &view, &mut acts);
    if let Some(a) = undecided_card(
        ui,
        model,
        &view.undecided.0,
        view.undecided.1,
        &view.offered_to_all,
        &view.likely,
    ) {
        acts.push(a);
    }
    // Options come from the active texture's job, else the first target's (design §3.2).
    let job = model.bulk_job(keys).cloned();
    match job {
        None => {
            ui.weak("None of the selected textures has settings of its own.");
        }
        Some(job) => {
            let read_only = model.toml_read_only_reason();
            if let Some(why) = &read_only {
                ui.colored_label(ui.visuals().warn_fg_color, why);
            }
            let target = model.type_mode();
            let rows = &view.rows;
            // Slider state is per selection, not shared by every bulk selection.
            let id = format!(
                "bulk-{}-{}",
                keys.len(),
                keys.first().map_or("", String::as_str)
            );
            // ui-rules 3.2 (Note JI7): a bar drawn without hover, so a panel taller than the window says so.
            ui.spacing_mut().scroll = crate::look::thin_scroll();
            let mut area = egui::ScrollArea::vertical()
                .id_salt("centre-bulk")
                .auto_shrink([false, false]);
            if to_top {
                area = area.vertical_scroll_offset(0.0);
            }
            // One row of the grid. Note JI4: the Effort row's choices are those of a texture that reads its field
            // (the BC3 row's Custom entry is that texture's pair).
            let draw_row = |ui: &mut egui::Ui, r: &BulkField, acts: &mut Vec<Act>| {
                let reader = EFFORT_FIELDS
                    .contains(&r.field)
                    .then(|| {
                        keys.iter().find_map(|k| {
                            model
                                .item(k)
                                .and_then(|i| i.job.as_ref())
                                .filter(|j| effort_field(&j.profile) == Some(r.field))
                        })
                    })
                    .flatten();
                let job = reader.unwrap_or(&job);
                match row(ui, &id, model, job, target, r, &view) {
                    Some(RowEdit::Set(v)) if r.formats_differ => {
                        acts.push(Act::Effort(v.as_str().unwrap_or_default().to_string()));
                    }
                    Some(e) => acts.push(Act::Edit(r.field, e)),
                    None => {}
                }
            };
            let read_only = read_only.is_some();
            area.show(ui, |ui| {
                // The first screen: rows in no group, greyed by a read-only `sdc.toml` (LM11).
                ui.add_enabled_ui(!read_only, |ui| {
                    egui::Grid::new("bulk-first-screen")
                        .num_columns(4)
                        // Note RH6: a grid gives the ↺ column 40 px or more, which widens the panel past its edge.
                        .min_col_width(0.0)
                        .show(ui, |ui| {
                            for f in panel_groups::FIRST_SCREEN {
                                for r in rows.iter().filter(|r| r.field == f) {
                                    draw_row(ui, r, &mut acts);
                                }
                            }
                        });
                    green_row(ui, model, &view.green, &mut acts);
                });
                // Each header sits outside the disabled scope (R1-1, FK3): only its rows are greyed.
                for (g, summary) in &view.groups {
                    let g = *g;
                    let open = panel_groups::is_open(&model.settings, g);
                    let head = GroupHead {
                        title: g.title(),
                        summary: &summary.text,
                        summary_hover: summary.hover.as_deref(),
                        changed: summary.changed,
                        problem: None,
                    };
                    let r = collapsing_group(ui, g.id(), &head, open, false, |ui| {
                        if read_only {
                            ui.disable();
                        }
                        egui::Grid::new(("bulk-grid", g.id()))
                            .num_columns(4)
                            .min_col_width(0.0)
                            .show(ui, |ui| {
                                for r in rows
                                    .iter()
                                    .filter(|r| panel_groups::panel_group(r.field) == Some(g))
                                {
                                    draw_row(ui, r, &mut acts);
                                }
                            });
                    });
                    if r.toggled {
                        acts.push(Act::SetGroupOpen(g, !open));
                    }
                }
            });
        }
    }
    for a in acts {
        match a {
            Act::Kind(k) => model.bulk.kind = k,
            Act::Reencode(ks) => model.set_reencode(&ks, true),
            Act::Decide(ks, st) => model.decide_many(&ks, st),
            // The row already shows why a refusal happened (its buttons are off with the reason).
            Act::Green(g) => {
                let _ = model.decide_many_green(keys, g);
            }
            Act::SetGroupOpen(g, open) => set_group_open(model, g, open),
            Act::Effort(rung) => model.apply_bulk_effort(keys, &rung),
            Act::Edit(f, RowEdit::Set(v)) => model.apply_bulk_edit(keys, f, BulkOp::Set(v)),
            Act::Edit(f, RowEdit::Clear) => model.apply_bulk_edit(keys, f, BulkOp::Clear),
        }
    }
}

/// A3: the Green row, right under Format. "Green: OpenGL", the two buttons that write a convention on every selected
/// texture that takes green, and the reach note with the skip reasons on hover. Drawn only when some texture takes
/// green; every string comes from the cached view (`GreenReach`).
fn green_row(ui: &mut egui::Ui, model: &AppModel, green: &GreenReach, acts: &mut Vec<Act>) {
    if green.label.is_empty() {
        return;
    }
    let off = model.fix_off().or_else(|| {
        let waits = green.wait.filter(|_| green.takes.is_empty());
        waits.map(String::from)
    });
    // Wrapped, not a grid row: two long buttons in the first-screen grid would widen its columns past the panel.
    ui.horizontal_wrapped(|ui| {
        ui.label(green.label.as_str());
        for (text, g) in [
            (
                if green.custom {
                    "Treat as OpenGL (flip normal Y)"
                } else {
                    GREEN_TO_OPENGL
                },
                GreenConvention::Opengl,
            ),
            (GREEN_TO_DIRECTX, GreenConvention::Directx),
        ] {
            if waiting_button(ui, &off, text).clicked() {
                acts.push(Act::Green(g));
            }
        }
        // The hover stays reachable when a read-only `sdc.toml` greys the row.
        ui.label(egui::RichText::new(green.note.as_str()).small())
            .on_hover_text(green.hover.as_str())
            .on_disabled_hover_text(green.hover.as_str());
    });
}

/// The open Texture type list's options, for the view they were counted from.
type TypeList = (
    std::sync::Arc<BulkView>,
    std::sync::Arc<Vec<(Value, String, bool)>>,
);

/// The bulk Texture type list: `editor`'s, naming on each type that some texture the row writes would refuse how many
/// take it (backlog L48). Counted when the list opens.
fn type_combo(
    ui: &mut egui::Ui,
    id: egui::Id,
    model: &AppModel,
    target: crate::model::Mode<'_>,
    bulk: &std::sync::Arc<BulkView>,
    r: &BulkField,
    mixed: bool,
) -> (Option<Value>, egui::Response) {
    let current = r
        .value
        .as_ref()
        .and_then(|v| Subtype::deserialize(v).ok())
        .map(|s| target.bind(s));
    let shown = match current {
        Some(st) => egui::RichText::new(subtype_label(st)),
        None if mixed => egui::RichText::new("— mixed").weak(),
        None => egui::RichText::new("— not set").weak(),
    };
    let mut picked = None;
    let combo = egui::ComboBox::from_id_salt(id).selected_text(shown);
    let open = combo.show_ui_036(ui, |ui| {
        let kept = ui.data(|d| d.get_temp::<TypeList>(id));
        let kept = kept.filter(|k| std::sync::Arc::ptr_eq(&k.0, bulk));
        let options = kept.map(|k| k.1).unwrap_or_else(|| {
            let options = type_options(target, current);
            let types: Vec<Subtype> = (options.iter())
                .filter_map(|(v, _)| Subtype::deserialize(v).ok())
                .collect();
            let mut reach = type_reach(model, &bulk.keys, &types).into_iter();
            let options: Vec<(Value, String, bool)> = (options.into_iter())
                .map(|(v, mut label)| {
                    let k = (!v.is_null()).then(|| reach.next()).flatten();
                    if let Some(k) = k.filter(|k| *k < r.applies) {
                        let _ = write!(label, " ({k} of {})", r.total);
                    }
                    (v, label, k != Some(0))
                })
                .collect();
            let options = std::sync::Arc::new(options);
            ui.data_mut(|d| d.insert_temp(id, (bulk.clone(), options.clone())));
            options
        });
        for (v, label, reached) in options.iter() {
            // A null value is a group heading.
            let Ok(st) = Subtype::deserialize(v) else {
                ui.label(egui::RichText::new(label).weak());
                continue;
            };
            let st = target.bind(st);
            let lock = target
                .lock(st)
                .or_else(|| (!*reached).then_some(NO_REACH_HOVER));
            if super::type_picker::choice(ui, st, current == Some(st), label, lock)
                && current != Some(st)
            {
                picked = Some(v.clone());
            }
        }
    });
    if open.inner.is_none() {
        ui.data_mut(|d| d.remove::<TypeList>(id));
    }
    let response = if let Some(st) = current.filter(|s| s.is_custom()) {
        open.response.on_hover_text(type_hover(st))
    } else {
        open.response
    };
    (picked, response)
}

/// One bulk row: the label; the editor (its mixed state, disabled when the field applies to none); the note, with
/// the skip reasons on hover; and a reset when some texture sets the field itself.
fn row(
    ui: &mut egui::Ui,
    id: &str,
    model: &AppModel,
    job: &ResolvedJob,
    target: crate::model::Mode<'_>,
    r: &BulkField,
    bulk: &std::sync::Arc<BulkView>,
) -> Option<RowEdit> {
    let mut edit = None;
    let busy = model.edit_busy();
    let rung_hover = |rung: &str| {
        EFFORT_RUNGS
            .iter()
            .position(|r| *r == rung)
            .and_then(|i| bulk.effort_hover.get(i))
            .cloned()
            .unwrap_or_default()
    };
    let help = if r.field == VARIANCE_BAKE {
        Some(variance_bake_help(bulk.coats_only))
    } else if r.field == "mips.filter" {
        Some(BULK_FILTER_HELP)
    } else {
        field_help(r.field)
    };
    // Note RH6: the columns of the single panel (HI1), which leave the note its room.
    let label = field_label(ui, true, r.label, help);
    {
        let view = FieldView {
            field: r.field,
            label: r.label,
            value: r.value.clone().unwrap_or(Value::Null),
            provenance: String::new(),
            edited: r.edited > 0,
            lock: None,
        };
        let width = column_widths(ui).1;
        let (set, control) = control_slot(ui, width, |ui| {
            ui.add_enabled_ui(r.applies > 0, |ui| {
                let mixed = r.value.is_none() && r.applies > 0;
                // Note NS9: mixed formats offer the shared rungs, each with its own reach.
                if r.formats_differ {
                    return reach_combo(
                        ui,
                        egui::Id::unique((id, r.field)),
                        r.field,
                        &view.value,
                        &r.option_reach,
                        r.total,
                        (mixed, busy, Some(&rung_hover)),
                    );
                }
                if r.field == "subtype" {
                    let list = egui::Id::unique((id, r.field));
                    return type_combo(ui, list, model, target, bulk, r, mixed);
                }
                // E14: a value-dependent row lists every option with how many textures a pick reaches.
                // With no option to list the combo is drawn off, never the editor with one texture's locks.
                if is_value_dependent(r.field) {
                    return ui
                        .add_enabled_ui(!r.option_reach.is_empty(), |ui| {
                            reach_combo(
                                ui,
                                egui::Id::unique((id, r.field)),
                                r.field,
                                &view.value,
                                &r.option_reach,
                                r.total,
                                (mixed, busy, None),
                            )
                        })
                        .inner;
                }
                editor(ui, id, target, job, busy, &view, mixed)
            })
            .inner
        });
        // Review finding 16: a combo's text is its value, so the control takes the row's label as its name; the
        // threshold slider keeps its own (E28).
        let control = own_name_after_link(control.labelled_by(label.id), r.field);
        switch_hover(control, r.field, help);
        if let Some(v) = set {
            edit = Some(RowEdit::Set(v));
        }
    }
    // E14: the note names options and counts, so it can outgrow its cell: truncated, the whole text on hover with the
    // skip reasons under it (rule 3.4). Note RH6: a grid offers a cell no more than its column's last width, so the
    // note asks for the row's free width itself. In a narrow window it gives way to the ↺ after it, which must stay in
    // sight.
    let text = r.hover.lines().next().unwrap_or_default();
    let s = ui.spacing();
    let size_y = s.interact_size.y;
    let right = ui.clip_rect().right().min(ui.max_rect().right());
    let reset = size_y + 2.0 * s.button_padding.x;
    let width = (right - ui.cursor().min.x - s.item_spacing.x - reset).max(0.0);
    let note = ui
        .allocate_ui(egui::vec2(width, size_y), |ui| {
            ui.set_max_width(width);
            ui.add(
                egui::Label::new(egui::RichText::new(text).small())
                    .truncate()
                    .show_tooltip_when_elided(false),
            )
        })
        .inner;
    if !text.is_empty() {
        note.on_hover_text(r.hover.as_str())
            .on_disabled_hover_text(r.hover.as_str());
    }
    if r.edited > 0
        && name_reset(ui.small_button("↺"), r.label)
            .on_hover_text("Use the inherited value on every selected texture")
            .clicked()
    {
        edit = Some(RowEdit::Clear);
    }
    ui.end_row();
    edit
}
