//! "Pack textures into BSAs" (Note IK9). The draft is `model.pack.draft`; Pack runs `vfs::pack` on a thread
//! (`model::pack`), and the dialog shows its progress, then what it wrote or why it stopped. Keys: while editing Esc
//! closes and Enter does nothing (Note FC5: Pack writes, so it needs a click); while running only Cancel acts (it stops
//! the job, the dialog stays until it ends); once done Enter and Esc close.
use super::dialogs::{dialog_hover, Role, DIALOG_LIST_SHARE};
use crate::model::code_text::counted;
use crate::model::export::fmt_duration;
use crate::model::picker::BUSY_HOVER;
use crate::model::{AppModel, PackFailure, PackState};
use eframe::egui;
use std::fmt::Write as _;
use std::time::Instant;
use vfs::pack::{Loose, PackReport};

pub const TITLE: &str = "Pack textures into BSAs";
const WIDTH: f32 = 560.0;
/// The label column of the Folder, Name, Destination and Max size rows.
const LABEL_WIDTH: f32 = 80.0;
/// A path longer than this is cut in the middle; the row's room at `WIDTH`, less a Choose… button.
const PATH_CHARS: usize = 60;

/// What the footer clicked or the body asked for this frame.
enum Act {
    Close,
    Pack,
    Cancel,
    OpenFolder,
    Pick { input: bool },
}

pub fn draw(ctx: &egui::Context, model: &mut AppModel) {
    let mut act = None;
    match model.pack_state() {
        PackState::Editing => editing(ctx, model, &mut act),
        PackState::Running { progress, pace } => {
            let line = if progress.files_done == 0 {
                // Pack reports a file only after its batch is compressed: no count is not a stuck pack.
                "Packing: starting…".to_owned()
            } else {
                let (done, total) = (progress.files_done, progress.files_total);
                let mut s = format!("Packing {done}/{total}");
                if let Some(eta) = pace.eta(done, total, Instant::now()) {
                    let _ = write!(s, " · ETA {}", fmt_duration(eta));
                }
                s
            };
            let buttons = [("Cancel", Role::Plain, true)];
            let (_, clicked) = dialog_hover(
                ctx,
                "pack",
                false,
                WIDTH,
                TITLE,
                &buttons,
                &[],
                |ui| {
                    ui.label(line);
                    ui.weak("Cancel stops it before the archives are put in place; once that has started, it finishes.");
                },
            );
            if clicked == Some(0) {
                act = Some(Act::Cancel);
            }
        }
        PackState::Done(result) => {
            let buttons = [
                ("Close", Role::Default, true),
                ("Open folder", Role::Plain, model.pack.dest_exists()),
            ];
            let (k, clicked) = dialog_hover(
                ctx,
                "pack",
                false,
                WIDTH,
                TITLE,
                &buttons,
                &[],
                |ui| match result {
                    Ok(r) => summary(ui, r),
                    Err(f) => failure(ui, f),
                },
            );
            if clicked == Some(0) || k.cancel || k.enter {
                act = Some(Act::Close);
            } else if clicked == Some(1) {
                act = Some(Act::OpenFolder);
            }
        }
    }
    match act {
        Some(Act::Close) => model.dialog = None,
        Some(Act::Pack) => model.start_pack(),
        Some(Act::Cancel) => model.cancel_pack(),
        Some(Act::OpenFolder) => model.open_pack_folder(),
        Some(Act::Pick { input }) => {
            model.pick_pack_folder(ctx, input);
        }
        None => {}
    }
}

/// The label column, so the four rows' values start at one x.
fn field_label(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(LABEL_WIDTH, ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(LABEL_WIDTH);
            ui.label(text)
        },
    )
    .inner
}

/// A path row: the path cut in the middle so its last folders show (`header::elide_middle`), the whole path on hover
/// and in its name, and its Choose… button.
fn path_row(
    ui: &mut egui::Ui,
    what: &str,
    path: &std::path::Path,
    choose: &str,
    busy: bool,
) -> bool {
    let full = path.display().to_string();
    let (_, clicked) = egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            field_label(ui, what);
            let shown = super::header::elide_middle(&full, PATH_CHARS);
            let r = ui.add(egui::Label::new(shown).truncate());
            super::name_input(r, &format!("{what}: {full}")).on_hover_ui(|ui| {
                ui.label(&full);
            });
        },
        |ui| {
            let r = ui.add_enabled(!busy, egui::Button::new("Choose…"));
            super::name_input(r, choose)
                .on_disabled_hover_text(BUSY_HOVER)
                .clicked()
        },
    );
    clicked
}

/// A labelled one-line text field, linked to its label.
fn text_row(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    ui.horizontal(|ui| {
        let l = field_label(ui, label);
        ui.add(
            egui::TextEdit::singleline(value)
                .margin(crate::look::TEXT_EDIT_MARGIN)
                .hint_text(hint)
                .desired_width(260.0),
        )
        .labelled_by(l.id);
    });
}

fn editing(ctx: &egui::Context, model: &mut AppModel, act: &mut Option<Act>) {
    let busy = model.picker.busy();
    // Pack's enabled state is read before the body: an edit shows on the next frame.
    let problem = model.pack.draft.problem();
    let mut d = std::mem::take(&mut model.pack.draft);
    let mut pick = None;
    // Note FC5: Enter never starts a write, so Pack is not the Enter default; it needs a click.
    let buttons = [
        ("Cancel", Role::Plain, true),
        ("Pack", Role::Plain, problem.is_none()),
    ];
    let (k, clicked) = dialog_hover(
        ctx,
        "pack",
        false,
        WIDTH,
        TITLE,
        &buttons,
        &[None, problem.as_deref()],
        |ui| {
            if path_row(ui, "Folder", &d.input, "Choose the folder to pack", busy) {
                pick = Some(true);
            }
            text_row(ui, "Name", &mut d.name, "the archive name");
            if let Some(e) = d.name_error() {
                ui.colored_label(super::status::AMBER, e);
            }
            if path_row(
                ui,
                "Destination",
                &d.dest,
                "Choose the destination folder",
                busy,
            ) {
                pick = Some(false);
            }
            text_row(
                ui,
                "Max size",
                &mut d.max_size_text,
                "bytes, or a number with K, M or G",
            );
            if let Some(e) = d.size_error() {
                ui.colored_label(super::status::AMBER, e);
            }
            ui.checkbox(
                &mut d.keep_main_free,
                format!("Leave {}.bsa free for meshes and scripts", d.name),
            );
            ui.checkbox(
                &mut d.loader_plugin,
                format!("Add a loader plugin ({}.esp)", d.name),
            );
            ui.weak(
                "Only the .dds files under textures\\ are packed; everything else stays loose.",
            );
        },
    );
    model.pack.draft = d;
    if clicked == Some(0) || k.cancel {
        *act = Some(Act::Close);
    } else if clicked == Some(1) {
        *act = Some(Act::Pack);
    } else if let Some(input) = pick {
        *act = Some(Act::Pick { input });
    }
}

fn summary(ui: &mut egui::Ui, r: &PackReport) {
    for a in &r.archives {
        let mib = a.bytes as f64 / (1024.0 * 1024.0);
        let size = if mib >= 1.0 {
            format!("{mib:.1} MiB")
        } else {
            format!("{:.1} KiB", a.bytes as f64 / 1024.0)
        };
        ui.label(format!(
            "{}  {size}  {}",
            a.file_name,
            counted(a.files, "file", "files")
        ));
    }
    for p in &r.plugins {
        ui.label(format!("Wrote {p}"));
    }
    for name in &r.removed {
        ui.label(format!("Removed {name}"));
    }
    if let Some(line) = r.saving_line() {
        ui.label(line);
    }
    // Not colour alone: the words say it too.
    for w in &r.warnings {
        ui.colored_label(super::status::AMBER, format!("Warning: {w}"));
    }
    loose_list(ui, &r.loose);
}

/// DT34: the failure is in the body, not only in a toast behind the backdrop.
fn failure(ui: &mut egui::Ui, f: &PackFailure) {
    ui.colored_label(super::status::RED, format!("Pack stopped: {}", f.message));
    if !f.loose.is_empty() {
        loose_list(ui, &f.loose);
    }
}

/// Every loose file with its reason, the rows on screen only.
fn loose_list(ui: &mut egui::Ui, loose: &[Loose]) {
    ui.label(format!("Loose: {}", counted(loose.len(), "file", "files")));
    if loose.is_empty() {
        return;
    }
    let height = ui.ctx().content_rect().height() * DIALOG_LIST_SHARE / 2.0;
    let row = ui.text_style_height(&egui::TextStyle::Body);
    // ui-rules 3.2: a bar drawn without hover, so a list that overflows says so.
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    egui::ScrollArea::vertical()
        .id_salt("pack-loose")
        .max_height(height)
        .auto_shrink([false, true])
        .show_rows(ui, row, loose.len(), |ui, range| {
            for l in &loose[range] {
                ui.add(egui::Label::new(format!("{} ({})", l.rel.display(), l.reason)).truncate());
            }
        });
}
