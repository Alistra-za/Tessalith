//! Modal dialogs for `model.dialog` (M3a spec §2.1).
use crate::model::recent::Fault;
use crate::model::set_json_copy::{ticked, JsonRow};
use crate::model::{AfterExport, AppModel, Dialog, DocKind};
use eframe::egui;

pub fn draw(ctx: &egui::Context, model: &mut AppModel) {
    super::actions::draw(ctx, model);
    let dialog = model.dialog.clone();
    if !matches!(dialog, Some(Dialog::Rename(_))) {
        model.clear_rename_cache();
    }
    let Some(dialog) = dialog else {
        return;
    };
    match dialog {
        Dialog::CloseUnsaved => close_unsaved(ctx, model),
        Dialog::NifUnsaved { why, edit } => nif_unsaved(ctx, model, &why, edit),
        Dialog::PresetUnsaved => preset_unsaved(ctx, model),
        Dialog::OpenUnsaved(root) => open_unsaved(ctx, model, root),
        Dialog::ReloadUnsaved => reload_unsaved(ctx, model),
        Dialog::ExportRunning(action) => export_running(ctx, model, action),
        Dialog::ExternalChange(which) => external_change(ctx, model, Some(which)),
        Dialog::RenameConflict => external_change(ctx, model, None),
        Dialog::Error(msg) => error(ctx, model, &msg),
        Dialog::FolderFault(p, fault) => folder_fault(ctx, model, &p, &fault),
        Dialog::CopySettings { from, to, fields } => copy_settings(ctx, model, &from, &to, fields),
        Dialog::CopySetJson {
            source,
            paste,
            to,
            rows,
        } => copy_set_json(ctx, model, &source, paste, &to, rows),
        Dialog::ConfirmResetAll(keys) => confirm_reset_all(ctx, model, &keys),
        Dialog::Rename(d) => super::rename_dialog::draw(ctx, model, d),
        Dialog::MakeMarker => super::marker_dialog::draw(ctx, model),
        Dialog::About => super::about::draw(ctx, model),
        Dialog::Pack | Dialog::PackRunning if pack_waits(ctx) => {}
        Dialog::Pack => super::pack_dialog::draw(ctx, model),
        Dialog::PackRunning => super::pack_dialog::close_question(ctx, model),
    }
}

fn pack_waits_id() -> egui::Id {
    egui::Id::unique("dialogs-pack-waits")
}

/// `SdcApp::ui` says once per frame, before any view draws, whether the Pack dialog waits under the Archives close
/// question (tB3 I4, Note IQ6): it is then not drawn in any view, and its state stays in the model. Written only when
/// it changes, so a steady frame stores nothing.
pub fn set_pack_waits(ctx: &egui::Context, waits: bool) {
    if pack_waits(ctx) != waits {
        ctx.data_mut(|d| d.insert_temp(pack_waits_id(), waits));
    }
}

fn pack_waits(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(pack_waits_id()))
        .unwrap_or(false)
}

/// A dialog's list is at most this share of the window height, so the footer stays on screen (CE19).
pub const DIALOG_LIST_SHARE: f32 = 0.6;

/// What the keys (and a click outside) did to a dialog this frame (item 4, DECISIONS AG11).
#[derive(Debug, Clone, Copy, Default)]
pub struct Keys {
    /// Esc, or a click outside when the dialog allows it: the dialog's Cancel.
    pub cancel: bool,
    /// Enter, while no widget has the keyboard focus (a focused button takes Enter itself) and not on the frame the
    /// dialog opened: the dialog's safe default.
    pub enter: bool,
    /// The footer click this frame came only from Enter or Space on the focused button: neither a pointer click nor
    /// an AccessKit Click reached it. Set by [`dialog_hover`]; a Plain button that writes ignores such a click (FC5).
    pub key_click: bool,
}

/// A modal dialog. `outside`: whether a click outside cancels it; false where a stray click could lose typed input
/// or an open choice. `fade_in`: egui's 0.2 s fade; false for overlays opened from the keyboard (Note CF3). The caller
/// decides what `Keys` mean for each dialog.
pub fn modal_keys(
    ctx: &egui::Context,
    id: &str,
    outside: bool,
    fade_in: bool,
    add: impl FnOnce(&mut egui::Ui),
) -> Keys {
    let modal = egui::Modal::new(egui::Id::unique(id));
    let area = egui::Modal::default_area(egui::Id::unique(id)).fade_in(fade_in);
    let shown = modal.area(area).show(ctx, |ui| {
        ui.set_max_width(420.0);
        add(ui);
    });
    let was_open = opened_before(ctx, id);
    let outside_click = shown.backdrop_response.clicked();
    Keys {
        cancel: shown.should_close() && (outside || !outside_click),
        enter: shown.is_top_modal
            && was_open
            && ctx.memory(|m| m.focused().is_none())
            && ctx.input(|i| i.key_pressed(egui::Key::Enter)),
        key_click: false,
    }
}

/// Whether dialog `id` was drawn the frame before this one; call once per frame it is drawn. False on the frame it
/// opens, so the Enter that opened it (a palette pick) is not also the dialog's Enter.
fn opened_before(ctx: &egui::Context, id: &str) -> bool {
    let (seen, frame) = (
        egui::Id::unique(("modal-seen", id)),
        ctx.cumulative_frame_nr(),
    );
    let was_open = ctx
        .data(|d| d.get_temp::<u64>(seen))
        .is_some_and(|f| f + 1 >= frame);
    ctx.data_mut(|d| d.insert_temp(seen, frame));
    was_open
}

/// A footer button's part in a dialog (layout v2 A7, R18).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Plain,
    /// Outlined in red: it drops, overwrites, stops or deletes something.
    Destructive,
    /// The one button Enter presses, filled with the accent. A dialog whose Enter does nothing has none.
    Default,
}

/// A7 / R18: left-to-right footer order: Plain buttons as given, then Destructive ones, then the one Default.
pub fn footer_order(roles: &[Role]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..roles.len()).collect();
    order.sort_by_key(|&i| match roles[i] {
        Role::Plain => 0,
        Role::Destructive => 1,
        Role::Default => 2,
    });
    order
}

/// The one dialog frame (A7): title strip (heading + separator), body, separator, right-aligned footer, exactly
/// `width` px wide (the right-to-left footer fills the row). The Default is filled with `visuals.selection.bg_fill`; a Destructive one has a 1.5 px `RED`
/// outline. `buttons` are (label, role, enabled); a disabled one is drawn disabled and never clicked. Built on
/// [`modal_keys`]: returns its Keys and the index into `buttons` that was clicked. The caller maps Enter to its
/// Default (the button Enter pressed before A7; Enter semantics are unchanged, DECISIONS AG11).
pub fn dialog(
    ctx: &egui::Context,
    id: &str,
    outside: bool,
    width: f32,
    title: &str,
    buttons: &[(&str, Role, bool)],
    body: impl FnOnce(&mut egui::Ui),
) -> (Keys, Option<usize>) {
    dialog_hover(ctx, id, outside, width, title, buttons, &[], body)
}

/// [`dialog`] with a hover reason for each button while it is disabled (`hovers[i]`, by the index into `buttons`).
#[allow(
    clippy::too_many_arguments,
    reason = "the context and dialog id, the outside-click flag, the width and title, the button row with its hovers, and the body closure; each caller supplies them from its own state, and a struct would be built per call only to be taken apart here"
)]
pub fn dialog_hover(
    ctx: &egui::Context,
    id: &str,
    outside: bool,
    width: f32,
    title: &str,
    buttons: &[(&str, Role, bool)],
    hovers: &[Option<&str>],
    body: impl FnOnce(&mut egui::Ui),
) -> (Keys, Option<usize>) {
    let footer = Footer {
        buttons,
        hovers,
        describe: false,
    };
    footer_dialog(ctx, id, outside, width, title, footer, body)
}

/// A footer for [`footer_dialog`]: the buttons and their disabled hovers as [`dialog_hover`] takes them.
pub struct Footer<'a> {
    pub buttons: &'a [(&'a str, Role, bool)],
    pub hovers: &'a [Option<&'a str>],
    /// A disabled button's hover is also its AccessKit description (Pack's dialog, Note IK9). Opt-in: the other
    /// dialogs keep hover-only reasons.
    pub describe: bool,
}

/// [`dialog_hover`] with its footer in one value, for a dialog that opts in to [`Footer::describe`].
pub fn footer_dialog(
    ctx: &egui::Context,
    id: &str,
    outside: bool,
    width: f32,
    title: &str,
    footer: Footer<'_>,
    body: impl FnOnce(&mut egui::Ui),
) -> (Keys, Option<usize>) {
    let Footer {
        buttons,
        hovers,
        describe,
    } = footer;
    debug_assert!(
        buttons.iter().filter(|b| b.1 == Role::Default).count() <= 1,
        "a dialog has at most one Enter default"
    );
    let mut clicked = None;
    let mut key_click = false;
    let mut keys = modal_keys(ctx, id, outside, true, |ui| {
        ui.set_max_width(width);
        ui.heading(title);
        ui.separator();
        body(ui);
        ui.separator();
        // K5: right-to-left, so the buttons go in reversed; a long row wraps instead of widening the dialog.
        // I1: rows start one button tall, as `horizontal_wrapped` seeds them. `with_layout` seeded them with last
        // frame's leftover height, and a wrapped footer then doubled the modal's height every frame.
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
            egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
            |ui| {
                let mut draw = |ui: &mut egui::Ui, i: usize| {
                    if let Some(key) = footer_button(ui, buttons[i], hovers.get(i), describe) {
                        clicked = Some(i);
                        key_click = key;
                    }
                };
                // One button needs no ordering: About draws its footer every frame, so it allocates nothing.
                if buttons.len() == 1 {
                    draw(ui, 0);
                } else {
                    let roles: Vec<Role> = buttons.iter().map(|b| b.1).collect();
                    for i in footer_order(&roles).into_iter().rev() {
                        draw(ui, i);
                    }
                }
            },
        );
    });
    keys.key_click = key_click;
    (keys, clicked)
}

/// Draws one footer button. `Some(key_click)` when it was clicked: `key_click` is true when only Enter or Space on the
/// focused button made the click, not a pointer or an AccessKit Click.
fn footer_button(
    ui: &mut egui::Ui,
    (label, role, enabled): (&str, Role, bool),
    hover: Option<&Option<&str>>,
    describe: bool,
) -> Option<bool> {
    let b = egui::Button::new(label);
    let b = match role {
        Role::Plain => b,
        Role::Destructive => b.stroke(egui::Stroke::new(1.5, super::status::RED)),
        Role::Default => b.fill(ui.visuals().selection.bg_fill),
    };
    let mut r = ui.add_enabled(enabled, b);
    if let Some(Some(h)) = hover {
        r = if describe && !enabled {
            // As the drawer's: the reason on hover and as the AccessKit description.
            super::disabled_reason(r, h)
        } else {
            r.on_disabled_hover_text(*h)
        };
    }
    // Note FC5: a Destructive button needs a pointer or AccessKit click (as CZ4's NIF guard did).
    let key_click = !super::pointer_click(ui, &r);
    (r.clicked() && !(role == Role::Destructive && key_click)).then_some(key_click)
}

/// `name` cut in the middle for a button label: its first 20 and last 16 characters around `…` when it is longer
/// than 40. The body line above the buttons carries the whole name (I1).
pub fn short_name(name: &str) -> String {
    let n = name.chars().count();
    if n <= 40 {
        return name.to_string();
    }
    let head: String = name.chars().take(20).collect();
    let tail: String = name.chars().skip(n - 16).collect();
    format!("{head}…{tail}")
}

/// The weak line under a body that names the files an unsaved-changes question is about.
/// Only the documents with unsaved changes (Note FI4).
fn files_hint(ui: &mut egui::Ui, model: &AppModel) {
    let toml = model.project_user_dirty();
    let sets = model.sets_doc.as_ref().is_some_and(|s| s.user_dirty());
    let files: Vec<&str> = [(toml, "sdc.toml"), (sets, "sdc-project.toml")]
        .into_iter()
        .filter_map(|(dirty, f)| dirty.then_some(f))
        .collect();
    ui.weak(files.join(", "));
}

/// F3a D4: the copy checklist, every field ticked to start. The ticks live in the dialog itself.
fn copy_settings(
    ctx: &egui::Context,
    model: &mut AppModel,
    from: &str,
    to: &[String],
    mut fields: Vec<(String, bool)>,
) {
    let source = model.item(from);
    let name = source.map_or(from, |i| i.name.as_str());
    let title = format!("Copy settings from {name} to {} selected", to.len());
    let job = source.and_then(|i| i.job.as_ref());
    let project = model.project.as_ref();
    // Note NH7: either plan can land while the dialog is open and change what the source can copy.
    let mut rows: Vec<_> = fields
        .iter_mut()
        .filter_map(|(field, on)| {
            // Note PU: the key of a source that is gone can read as another texture's.
            source?;
            let value =
                crate::model::bulk::copy_value(project?, job, source?.settings_key(), field)?;
            let value = match value {
                serde_json::Value::String(s) => s,
                v => v.to_string(),
            };
            Some((field.as_str(), on, value))
        })
        .collect();
    // Apply's enabled state is read before the body: a Check none shows on the next frame.
    let any = rows.iter().any(|(_, on, _)| **on);
    // R18: Enter does nothing here, so neither button is the Default.
    let buttons = [("Cancel", Role::Plain, true), ("Apply", Role::Plain, any)];
    let (k, clicked) = dialog(ctx, "copy-settings", false, 420.0, &title, &buttons, |ui| {
        if source.is_none() {
            let gone = crate::model::bulk::GONE;
            ui.label(format!("{name} is {gone}, so there is nothing to copy."));
            return;
        }
        ui.horizontal(|ui| {
            if ui.button("Check all").clicked() {
                rows.iter_mut().for_each(|(_, on, _)| **on = true);
            }
            if ui.button("Check none").clicked() {
                rows.iter_mut().for_each(|(_, on, _)| **on = false);
            }
        });
        for (field, on, value) in &mut rows {
            ui.push_id(*field, |ui| {
                ui.checkbox(
                    on,
                    format!("{}: {value}", crate::model::bulk::field_label(field)),
                );
            });
        }
    });
    let ticked: Vec<String> = rows
        .into_iter()
        .filter(|(_, on, _)| **on)
        .map(|(field, _, _)| field.to_owned())
        .collect();
    copy_tail(
        model,
        (clicked, k.cancel, !ticked.is_empty()),
        |m| m.apply_copy_settings(from, to, &ticked),
        |d| {
            if let Dialog::CopySettings { fields: kept, .. } = d {
                *kept = fields;
            }
        },
    );
}

/// What a copy checklist does after its frame: Apply (with something ticked) applies, Cancel and Esc close, anything
/// else keeps the ticks in the open dialog. `press` is the clicked button, whether Esc was pressed and whether
/// anything is ticked.
fn copy_tail(
    model: &mut AppModel,
    press: (Option<usize>, bool, bool),
    apply: impl FnOnce(&mut AppModel),
    keep: impl FnOnce(&mut Dialog),
) {
    let (clicked, cancel, any) = press;
    if clicked == Some(1) && any {
        apply(model);
    } else if clicked == Some(0) || cancel {
        model.dialog = None;
    } else if let Some(d) = model.dialog.as_mut() {
        keep(d);
    }
}

/// The JSON copy (or paste) checklist, every row ticked to start, grouped under the group headings. The ticks live in
/// the dialog itself. Enter does nothing here.
fn copy_set_json(
    ctx: &egui::Context,
    model: &mut AppModel,
    source: &str,
    paste: bool,
    to: &[String],
    mut rows: Vec<(JsonRow, bool)>,
) {
    let verb = if paste { "Paste" } else { "Copy" };
    let title = format!(
        "{verb} JSON settings from {source} to {} selected",
        to.len()
    );
    // Apply's enabled state is read before the body: a Check none shows on the next frame.
    let any = rows.iter().any(|r| r.1);
    let buttons = [("Cancel", Role::Plain, true), ("Apply", Role::Plain, any)];
    let list_height = ctx.content_rect().height() * DIALOG_LIST_SHARE;
    let (k, clicked) = dialog(ctx, "copy-set-json", false, 420.0, &title, &buttons, |ui| {
        ui.horizontal(|ui| {
            if ui.button("Check all").clicked() {
                rows.iter_mut().for_each(|r| r.1 = true);
            }
            if ui.button("Check none").clicked() {
                rows.iter_mut().for_each(|r| r.1 = false);
            }
        });
        // ui-rules 3.2: a bar drawn without hover, so a list that overflows says so.
        ui.spacing_mut().scroll = crate::look::thin_scroll();
        egui::ScrollArea::vertical()
            .id_salt("copy-set-json-rows")
            .max_height(list_height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let mut group = None;
                for (row, on) in rows.iter_mut() {
                    if group != Some(row.group) {
                        ui.strong(row.group.heading());
                        group = Some(row.group);
                    }
                    let value = row.value_text();
                    let r = ui.checkbox(on, format!("{}: {value}", row.label));
                    super::name_input(
                        r,
                        &format!("{}: {}: {value}", row.group.heading(), row.label),
                    );
                }
            });
    });
    let chosen = ticked(&rows);
    copy_tail(
        model,
        (clicked, k.cancel, any),
        |m| m.apply_copy_set_json(source, paste, to, &chosen),
        |d| {
            if let Dialog::CopySetJson { rows: kept, .. } = d {
                *kept = rows;
            }
        },
    );
}

/// F3a D4: Reset all asks first; it names how many textures lose their settings.
fn confirm_reset_all(ctx: &egui::Context, model: &mut AppModel, keys: &[String]) {
    let title = format!(
        "Reset all settings of {}?",
        crate::model::code_text::counted(keys.len(), "texture", "textures")
    );
    // shortcut: one look-up per texture while the question is open; keep the answer in the dialog if a huge selection
    // makes it slow.
    let packed = |k: &String| {
        let job = model.item(k).and_then(|i| i.job.as_ref());
        job.is_some_and(|j| crate::model::helpers::packed_flow(j).is_some())
    };
    let packed = keys.iter().any(packed);
    let buttons = [
        ("Reset", Role::Destructive, true),
        ("Cancel", Role::Default, true),
    ];
    let (k, clicked) = dialog(
        ctx,
        "confirm-reset-all",
        true,
        420.0,
        &title,
        &buttons,
        |ui| {
            ui.label(
            "Their entries in sdc.toml are removed; acknowledged warnings are kept. Settings in \
             sdc-project.toml are not touched. Undo brings everything back.",
        );
            if packed {
                ui.label(
                    "A normal with a hair flow packed into it keeps its own texture type and alpha settings.",
                );
            }
        },
    );
    if clicked == Some(0) {
        model.reset_all_settings(keys);
    } else if clicked == Some(1) || k.cancel || k.enter {
        model.dialog = None;
    }
}

/// Note FC5 (supersedes AG11/CE3's Enter = Save): Enter is Cancel, back to the app; Save and Don't save need a click.
/// Shown while a clicked Recent folder has not answered (Note RJ6).
pub(super) const LOOKING: &str = "Looking for the folder…";

const UNSAVED_BUTTONS: [(&str, Role, bool); 3] = [
    ("Save", Role::Plain, true),
    ("Don't save", Role::Destructive, true),
    ("Cancel", Role::Default, true),
];

fn close_unsaved(ctx: &egui::Context, model: &mut AppModel) {
    let buttons = UNSAVED_BUTTONS;
    let (k, clicked) = dialog(
        ctx,
        "close-unsaved",
        true,
        420.0,
        "Unsaved changes",
        &buttons,
        |ui| {
            ui.label("Your edits are not saved.");
            files_hint(ui, model);
            if let Some(form) = model.covered_form_of_documents() {
                ui.label(format!(
                    "Don't save also closes the open {form} dialog without applying it."
                ));
            }
        },
    );
    if clicked == Some(0) {
        model.dialog = None;
        // A failed save raises its own dialog (changed on disk, or an error) and the window stays open.
        if model.save().is_ok() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            model.save_failed_at_close = true;
        }
    } else if clicked == Some(1) {
        // Dropping the edits makes the close request pass `request_close`.
        model.drop_edits_to_close();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    } else if clicked == Some(2) || k.cancel || k.enter {
        model.keep_open();
    }
}

/// Note KO: Enter and Esc keep the window; only the button loses the edit.
fn nif_unsaved(ctx: &egui::Context, model: &mut AppModel, why: &str, edit: u64) {
    let buttons = [
        ("Close without saving", Role::Destructive, true),
        ("Keep open", Role::Default, true),
    ];
    let (k, clicked) = dialog(
        ctx,
        "nif-unsaved",
        true,
        420.0,
        "NIF edit not saved",
        &buttons,
        |ui| {
            ui.label(why);
        },
    );
    if clicked == Some(0) {
        model.dialog = None;
        model.lose_nif_edit = Some(edit);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    } else if clicked == Some(1) || k.cancel || k.enter {
        model.keep_open();
    }
}

/// Note RN3: Enter and Esc keep the window; only the button lets the close lose the draft.
fn preset_unsaved(ctx: &egui::Context, model: &mut AppModel) {
    let id = model.presets_model().id();
    let name = if id.is_empty() {
        "the new preset".to_string()
    } else {
        id
    };
    let buttons = [
        ("Close without saving", Role::Destructive, true),
        ("Keep open", Role::Default, true),
    ];
    let (k, clicked) = dialog(
        ctx,
        "preset-unsaved",
        true,
        420.0,
        "Preset not saved",
        &buttons,
        |ui| {
            ui.label(format!("Your changes to {name} are not saved."));
        },
    );
    if clicked == Some(0) {
        model.approve_preset_close();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    } else if clicked == Some(1) || k.cancel || k.enter {
        model.keep_open();
    }
}

/// Trace-debug #10: Enter and Esc cancel; only the button drops the edits.
fn reload_unsaved(ctx: &egui::Context, model: &mut AppModel) {
    let buttons = [
        ("Discard and reload", Role::Destructive, true),
        ("Cancel", Role::Default, true),
    ];
    let (k, clicked) = dialog(
        ctx,
        "reload-unsaved",
        true,
        420.0,
        "Unsaved changes",
        &buttons,
        |ui| {
            ui.label("Reload drops your unsaved edits and Undo.");
            files_hint(ui, model);
        },
    );
    if clicked == Some(0) {
        model.reload_documents();
    } else if clicked == Some(1) || k.cancel || k.enter {
        model.dialog = None;
    }
}

/// `which`: the file that changed; none where the question is about both (`Dialog::RenameConflict`).
fn external_change(ctx: &egui::Context, model: &mut AppModel, which: Option<DocKind>) {
    let file = which.map_or("A project file", DocKind::file);
    let title = format!("{file} changed on disk");
    let (reload, overwrite) = match which {
        Some(_) => ("Reload from disk", "Overwrite with my changes"),
        None => ("Reload both files", "Overwrite both files"),
    };
    let buttons = [
        (reload, Role::Plain, true),
        (overwrite, Role::Destructive, true),
        ("Cancel", Role::Default, true),
    ];
    let (k, clicked) = dialog(
        ctx,
        "external-change",
        true,
        420.0,
        &title,
        &buttons,
        |ui| {
            if which.is_some() {
                ui.label("Another program changed the file after it was opened.");
                return;
            }
            ui.label("Another program changed sdc.toml or sdc-project.toml after it was opened.");
            ui.label(
                "Your unsaved changes in the two files can belong together, so this is for both. Reload drops all of \
                 them, and Undo.",
            );
        },
    );
    // Enter keeps the edits in memory and the file on disk as they are; it is never Overwrite (AG11).
    match (clicked, which) {
        (Some(n @ (0 | 1)), Some(which)) => model.resolve_external_change(which, n == 1),
        (Some(n @ (0 | 1)), None) => model.resolve_rename_conflict(n == 1),
        _ if clicked.is_some() || k.cancel || k.enter => model.dialog = None,
        _ => {}
    }
}

fn error(ctx: &egui::Context, model: &mut AppModel, msg: &str) {
    let (k, clicked) = dialog(
        ctx,
        "error",
        true,
        420.0,
        "Error",
        &[("OK", Role::Default, true)],
        |ui| {
            ui.label(msg);
        },
    );
    if clicked.is_some() || k.cancel || k.enter {
        model.dialog = None;
    }
}

/// Note RJ6: a folder that can't be opened, and why.
fn folder_fault(ctx: &egui::Context, model: &mut AppModel, p: &std::path::Path, fault: &Fault) {
    let listed = model.settings.recent.iter().any(|r| r == p);
    let buttons = [
        ("Remove from Recent", Role::Plain, true),
        ("OK", Role::Default, true),
    ];
    let buttons = if listed { &buttons[..] } else { &buttons[1..] };
    let (title, why) = match fault {
        Fault::Gone => (
            fault.text(),
            "It was moved, renamed or deleted, or its drive isn't connected.",
        ),
        Fault::Other(e) => ("Can't open the folder", e.as_str()),
    };
    let (k, clicked) = dialog(ctx, "folder-fault", true, 420.0, title, buttons, |ui| {
        ui.label(p.display().to_string());
        ui.label(why);
    });
    if clicked.is_some() || k.cancel || k.enter {
        model.dialog = None;
        if listed && clicked == Some(0) {
            model.remove_recent(p);
        }
    }
}

fn open_unsaved(ctx: &egui::Context, model: &mut AppModel, root: std::path::PathBuf) {
    let buttons = UNSAVED_BUTTONS;
    let (k, clicked) = dialog(
        ctx,
        "open-unsaved",
        true,
        420.0,
        "Unsaved changes",
        &buttons,
        |ui| {
            ui.label("Your edits are not saved. Opening another folder would lose them.");
            files_hint(ui, model);
            if model.recent.opening().is_some() {
                ui.weak(LOOKING);
            }
        },
    );
    if clicked == Some(0) {
        model.answer_open_unsaved(ctx, root, true);
    } else if clicked == Some(1) {
        model.answer_open_unsaved(ctx, root, false);
    } else if clicked == Some(2) || k.cancel || k.enter {
        model.recent.cancel_click();
        model.dialog = None;
    }
}

fn export_running(ctx: &egui::Context, model: &mut AppModel, action: AfterExport) {
    let (question, stop) = match &action {
        AfterExport::Close => ("Stop it and close?", "Stop the export and close"),
        AfterExport::Open(_) => (
            "Stop it and open the other folder?",
            "Stop the export and open the folder",
        ),
    };
    let buttons = [
        (stop, Role::Destructive, true),
        ("Keep exporting", Role::Default, true),
    ];
    let (k, clicked) = dialog(
        ctx,
        "export-running",
        true,
        420.0,
        "An export is running",
        &buttons,
        |ui| {
            ui.label(question);
        },
    );
    if clicked == Some(0) {
        model.resolve_export_running(action, true);
    } else if clicked == Some(1) || k.cancel || k.enter {
        model.resolve_export_running(action, false);
    }
}
