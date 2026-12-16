//! The Slot commands dialog (M3b spec §4.2): per slot 1–8, from this set / a path / clear, and the slot pin (F3a
//! Task 8).
use super::dialogs::{dialog, Role};
use crate::look::Combo036 as _;
use crate::model::bulk::MenuAction;
use crate::model::sets::{slot_gives, slot_name, views, SlotCommand, SLOT_LOCKED};
use crate::model::AppModel;
use eframe::egui;
use engine::sets::same_id;
use serde_json::Value;

#[derive(Debug, Default)]
pub struct SlotCmdState {
    /// The set whose dialog is open.
    pub open: Option<String>,
    /// Per slot: the text being typed for a Path, and the last refusal.
    pub text: [String; 8],
    pub error: [Option<String>; 8],
    /// Per slot: a choice made in the combo that is not written yet (Path waits for Apply).
    pub mode: [Option<usize>; 8],
    /// Per slot: the box was prefilled from the stored path once, so emptying it does not refill it.
    pub filled: [bool; 8],
}

const CHOICES: [&str; 3] = ["From this set", "Path", "Clear"];

pub fn draw(ctx: &egui::Context, model: &mut AppModel, st: &mut SlotCmdState) {
    let Some(set) = st.open.clone() else { return };
    let entry = model
        .sets_doc
        .as_ref()
        .and_then(|d| d.entries().iter().find(|e| same_id(&e.id, &set)).cloned())
        .unwrap_or_default();
    let (settings, locks) = (entry.settings, entry.lock);
    let all = views(model);
    let view = all.iter().find(|v| same_id(&v.id, &set));
    let name = |n| view.map_or_else(|| slot_name(None, n), |v| v.slot_name(n));
    let off = model.sets_read_only_reason();
    let editable = off.is_none();
    let why = off.unwrap_or_default();
    let given: Vec<String> = (1..=8u8).map(|n| slot_gives(model, &set, n)).collect();
    let mut apply: Vec<(u8, SlotCommand)> = vec![];
    let mut lock: Vec<(u8, bool)> = vec![];
    let title = format!("Slot commands: {set}");
    // A2: Enter does nothing here, so Close is Plain; Esc and a click outside close it.
    let buttons = [("Close", Role::Plain, true)];
    let (k, clicked) = dialog(ctx, "slot-commands", true, 640.0, &title, &buttons, |ui| {
        ui.label("A path is relative to Data\\ and ends in .dds; textures\\ is added when missing (except for the cubemap). Base-game files in a BSA work too.");
        ui.add_space(6.0);
        egui::Grid::new("slot-cmd-grid")
            .num_columns(5)
            .show(ui, |ui| {
                for n in 1..=8u8 {
                    let i = usize::from(n - 1);
                    ui.label(format!("Slot {n} ({})", name(n)));
                    ui.weak(&given[i]);
                    let locked = locks.contains(&n);
                    let mut on = locked;
                    let r = ui.add_enabled(editable, egui::Checkbox::new(&mut on, "🔒"));
                    // Review C15: named for what it does, and for which slot (eight boxes share the icon).
                    r.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::CheckBox,
                            editable,
                            on,
                            format!("Pin slot {n} (always use this file)"),
                        )
                    });
                    if r.on_hover_text(
                        "Pinned (locked): drops, slot commands and bulk edits leave this slot as it is",
                    )
                    .on_disabled_hover_text(&why)
                    .changed()
                    {
                        lock.push((n, on));
                    }
                    // A locked slot's commands are off, with the reason on hover.
                    let why = if editable && locked {
                        SLOT_LOCKED.to_string()
                    } else {
                        why.clone()
                    };
                    let editable = editable && !locked;
                    let current = match settings.get(&format!("slot{n}")) {
                        None => 0,
                        Some(Value::String(s)) if s.is_empty() => 2,
                        Some(_) => 1,
                    };
                    if !st.filled[i] {
                        st.filled[i] = true;
                        if let Some(Value::String(s)) = settings.get(&format!("slot{n}")) {
                            st.text[i].clone_from(s);
                        }
                    }
                    let mut choice = st.mode[i].unwrap_or(current);
                    let before = choice;
                    ui.add_enabled_ui(editable, |ui| {
                        let r = egui::ComboBox::from_id_salt(("slot-cmd", n))
                            .selected_text(CHOICES[choice])
                            .show_ui_036(ui, |ui| {
                                for (c, name) in CHOICES.iter().enumerate() {
                                    ui.selectable_value(&mut choice, c, *name);
                                }
                            })
                            .response;
                        super::name_input(r, &format!("Slot {n} command"));
                    })
                    .response
                    .on_disabled_hover_text(&why);
                    if choice != before {
                        st.error[i] = None;
                        if choice == 1 {
                            st.mode[i] = Some(1);
                        } else {
                            st.mode[i] = None;
                            apply.push((
                                n,
                                if choice == 0 {
                                    SlotCommand::FromSet
                                } else {
                                    SlotCommand::Clear
                                },
                            ));
                        }
                    }
                    ui.vertical(|ui| {
                        if choice == 1 {
                            ui.add_enabled_ui(editable, |ui| {
                                let edit = egui::TextEdit::singleline(&mut st.text[i])
                                    .margin(crate::look::TEXT_EDIT_MARGIN);
                                let r = super::name_input(crate::look::text_box(ui, edit),&format!("Slot {n} path"));
                                let enter =
                                    r.lost_focus() && ui.input(|k| k.key_pressed(egui::Key::Enter));
                                if ui.small_button("Apply").clicked() || enter {
                                    apply.push((n, SlotCommand::Path(st.text[i].clone())));
                                }
                            })
                            .response
                            .on_disabled_hover_text(&why);
                        }
                        if let Some(e) = &st.error[i] {
                            ui.colored_label(ui.visuals().error_fg_color, e);
                        }
                    });
                    ui.end_row();
                }
            });
    });
    for (n, on) in lock {
        st.error[usize::from(n - 1)] = model.set_slot_lock(&set, n, on).err();
    }
    for (n, cmd) in apply {
        let i = usize::from(n - 1);
        let is_path = matches!(cmd, SlotCommand::Path(_));
        st.error[i] = model.set_slot_command(&set, n, cmd).err();
        if is_path && st.error[i].is_none() {
            st.mode[i] = None;
        }
    }
    if clicked.is_some() || k.cancel {
        *st = SlotCmdState::default();
    }
}

/// F3a Task 8: run a slot menu pick. "Path…" opens this window on that slot to type the path; a refused command
/// opens it with the reason on that slot's row. Any other pick runs as is.
pub fn run(model: &mut AppModel, st: &mut SlotCmdState, a: MenuAction) {
    let (set, n) = match &a {
        MenuAction::Slot { set, n, .. }
        | MenuAction::SlotPath { set, n }
        | MenuAction::SlotLink { set, n, .. }
        | MenuAction::SlotLock { set, n, .. } => (set.clone(), *n),
        _ => {
            model.menu_picked(a);
            return;
        }
    };
    let path = matches!(a, MenuAction::SlotPath { .. });
    let err = model.run_menu(a);
    if !path && err.is_none() {
        return;
    }
    if st.open.as_deref() != Some(set.as_str()) {
        *st = SlotCmdState::default();
        st.open = Some(set);
    }
    let i = usize::from(n.clamp(1, 8) - 1);
    if path {
        st.mode[i] = Some(1);
    }
    st.error[i] = err;
}
