//! One type picker (owner amendment J, Note FB9) for Problems' "Set type…" and the texture panel's Sub-type: a popup
//! anchored to its button, the suggestion pinned on top, a search box focused on open, the grouped list below.
use super::settings_panel::subtype_groups;
use crate::model::labels::{type_hover, type_info};
use eframe::egui;
use engine::config::Subtype;

/// Which control the picker serves. Not `PickerKind`: `model::picker` names its file pickers that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeKind {
    /// Deciding an undecided texture (Problems): the types the target offers.
    SetType,
    /// The texture panel's Sub-type field: the current type stays listed even where the target no longer offers it.
    SubType,
}

/// The list's height before it scrolls.
pub const LIST_HEIGHT: f32 = 320.0;

pub(super) fn choice(
    ui: &mut egui::Ui,
    st: Subtype,
    selected: bool,
    label: &str,
    lock: Option<&str>,
) -> bool {
    let button = egui::Button::selectable(selected, label).truncate();
    let r = ui
        .add_enabled(lock.is_none(), button)
        .accessible_name(label)
        .on_hover_ui(|ui| {
            ui.label(type_hover(st));
        });
    match lock {
        Some(why) => r.on_disabled_hover_ui(|ui| {
            ui.label(format!("{}\n{why}", type_hover(st)));
        }),
        None => r,
    }
    .clicked()
}

fn type_row(ui: &mut egui::Ui, st: Subtype, selected: bool, label: &str) -> egui::Response {
    let mut text = egui::text::LayoutJob::default();
    for span in [
        egui::RichText::new(format!("{label}\n")),
        egui::RichText::new(type_info(st).description).small(),
    ] {
        span.append_to(
            &mut text,
            ui.style(),
            egui::TextStyle::Button.into(),
            egui::Align::Center,
        );
    }
    ui.add(egui::Button::selectable(selected, text).wrap())
        .accessible_name(label)
        .on_hover_text(type_hover(st))
}

/// The picker on `anchor`: a click on it opens or closes the popup `id`. Returns the type picked this frame. Esc, a
/// click outside or a pick closes it; Esc does nothing else (owner amendment G). `grass` also offers `complex_grass`
/// (`engine::policy::grass_context`, Note FC10).
#[allow(
    clippy::too_many_arguments,
    reason = "the Ui, popup id and anchor button, then the current and suggested type, the kind, target and grass flag that decide which types are offered; each comes from the caller's row, so a struct would be built per picker only to be taken apart here"
)]
pub fn show<'a>(
    ui: &mut egui::Ui,
    id: egui::Id,
    anchor: &egui::Response,
    current: Option<Subtype>,
    suggested: Option<Subtype>,
    kind: TypeKind,
    target: impl Into<crate::model::Mode<'a>>,
    grass: bool,
) -> Option<Subtype> {
    let mode = target.into();
    let query_id = id.with("query");
    let results = id.with("installed");
    let was_open = egui::Popup::is_id_open(ui.ctx(), id);
    let mut picked = None;
    egui::Popup::from_toggle_button_response(anchor)
        .id(id)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .width(260.0)
        .show(|ui| {
            let mut q: String = ui.data(|d| d.get_temp(query_id)).unwrap_or_default();
            let hint = "Search types";
            let r = crate::look::text_box(
                ui,
                egui::TextEdit::singleline(&mut q)
                    .id(query_id.with("edit"))
                    .hint_text(hint),
            );
            let name = match kind {
                TypeKind::SetType => "Search the types to set",
                TypeKind::SubType => "Search the types",
            };
            r.widget_info(|| {
                let mut i = egui::WidgetInfo::text_edit(true, "", &q, hint);
                i.label = Some(name.to_string());
                i
            });
            if !was_open {
                r.request_focus();
            }
            if r.changed() {
                ui.data_mut(|d| d.insert_temp(query_id, q.clone()));
            }
            let needle = q.trim().to_lowercase().replace('_', " ");
            let hit = |s: Subtype| {
                let info = type_info(s);
                needle.is_empty()
                    || [info.label, info.description, s.id()]
                        .iter()
                        .any(|text| text.to_lowercase().replace('_', " ").contains(&needle))
            };
            // A suggestion the target doesn't offer is not pinned: picking it would be refused.
            if let Some(s) = suggested.filter(|s| hit(*s) && mode.offered(*s, grass)) {
                let text = format!("{} (suggested)", type_info(s).label);
                if type_row(ui, s, current == Some(s), &text).clicked() {
                    picked = Some(s);
                }
                ui.separator();
            }
            let groups = subtype_groups(|s| {
                mode.offered(s, grass) || (kind == TypeKind::SubType && current == Some(s))
            });
            // ui-rules 3.2: a bar drawn without hover, so a list that overflows says so.
            ui.spacing_mut().scroll = crate::look::thin_scroll();
            egui::ScrollArea::vertical()
                .id_salt(id.with("list"))
                .max_height(LIST_HEIGHT)
                .show(ui, |ui| {
                    let mut any = false;
                    for (heading, members) in groups {
                        let shown: Vec<Subtype> = members.into_iter().filter(|s| hit(*s)).collect();
                        if shown.is_empty() {
                            continue;
                        }
                        any = true;
                        ui.label(egui::RichText::new(heading).weak());
                        for s in shown {
                            if type_row(ui, s, current == Some(s), type_info(s).label).clicked() {
                                picked = Some(s);
                            }
                        }
                    }
                    if !mode.installed.is_empty() {
                        // Search only on a new query or directory revision. Keep off-screen rows out of layout.
                        type Hits = (u64, String, std::sync::Arc<Vec<Subtype>>);
                        let shown = ui
                            .data(|d| d.get_temp::<Hits>(results))
                            .filter(|(rev, q, _)| *rev == mode.revision && *q == needle)
                            .map(|v| v.2)
                            .unwrap_or_else(|| {
                                let list = std::sync::Arc::new(
                                    mode.installed
                                        .iter()
                                        .copied()
                                        .filter(|s| hit(*s))
                                        .collect::<Vec<_>>(),
                                );
                                ui.data_mut(|d| {
                                    d.insert_temp(
                                        results,
                                        (mode.revision, needle.clone(), list.clone()),
                                    )
                                });
                                list
                            });
                        if !shown.is_empty() {
                            any = true;
                            ui.weak("Your types");
                            let height = ui.spacing().interact_size.y.max(
                                ui.text_style_height(&egui::TextStyle::Button)
                                    + 2. * ui.spacing().button_padding.y,
                            );
                            let stride = height + ui.spacing().item_spacing.y;
                            let top = ui.cursor().top();
                            let first = ((ui.clip_rect().top() - top) / stride) as usize;
                            let end = (((ui.clip_rect().bottom() - top) / stride).ceil() as usize)
                                .min(shown.len());
                            let start = first.min(end);
                            ui.add_space(start as f32 * stride);
                            ui.skip_ahead_auto_ids(start);
                            for &st in &shown[start..end] {
                                if choice(
                                    ui,
                                    st,
                                    current == Some(st),
                                    type_info(st).label,
                                    mode.lock(st),
                                ) {
                                    picked = Some(st);
                                }
                            }
                            ui.add_space((shown.len() - end) as f32 * stride);
                        }
                    }
                    if !any {
                        ui.weak("No type matches");
                    }
                });
        });
    if picked.is_some() {
        egui::Popup::close_id(ui.ctx(), id);
    }
    if !egui::Popup::is_id_open(ui.ctx(), id) {
        ui.data_mut(|d| {
            d.remove::<String>(query_id);
            d.remove::<(u64, String, std::sync::Arc<Vec<Subtype>>)>(results);
        });
    }
    picked
}
