//! "Pack textures into BSAs" (Note IK9). The draft is `model.pack.draft`; Pack runs `vfs::pack` on a thread
//! (`model::pack`), and the dialog shows its progress, then what it wrote or why it stopped. Keys: while editing Esc
//! closes and Enter does nothing (Note FC5: Pack writes, so it needs a pointer or AccessKit click, never Enter or
//! Space on its focused button); while running only Cancel acts (it stops the job, the dialog stays until it ends, and Cancel is off once
//! Pack is stopping);
//! the question about archives of an earlier Pack (Note RQ2) takes Enter and Esc as Don't replace;
//! once done Enter and Esc close, which acknowledges the result.
use super::dialogs::{dialog, footer_dialog, Footer, Role, DIALOG_LIST_SHARE};
use crate::model::code_text::counted;
use crate::model::export::fmt_duration;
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

/// The running Cancel's reason once Pack is stopping.
pub const STOPPING_HOVER: &str = "Pack is already stopping";

/// Pack's footers: a disabled button's reason is on hover and is its AccessKit description (Note IK9).
fn described<'a>(
    buttons: &'a [(&'a str, Role, bool)],
    hovers: &'a [Option<&'a str>],
) -> Footer<'a> {
    Footer {
        buttons,
        hovers,
        describe: true,
    }
}

/// What the footer clicked or the body asked for this frame.
enum Act {
    Close,
    Pack,
    Keep,
    Cancel,
    OpenFolder,
    Pick { input: bool },
}

pub fn draw(ctx: &egui::Context, model: &mut AppModel) {
    let mut act = None;
    match model.pack_state() {
        PackState::Editing => editing(ctx, model, &mut act),
        PackState::Asking(found) => {
            let replace = format!("Replace {}", counted(found.len(), "archive", "archives"));
            let buttons = [
                (replace.as_str(), Role::Destructive, true),
                ("Don't replace", Role::Default, true),
            ];
            let (k, clicked) = dialog(ctx, "pack", false, WIDTH, TITLE, &buttons, |ui| {
                let rows = found.iter().map(|a| a.row.as_str());
                question_body(ui, &model.pack.draft.dest, rows);
            });
            if clicked == Some(0) {
                act = Some(Act::Pack);
            } else if clicked == Some(1) || k.cancel || k.enter {
                act = Some(Act::Keep);
            }
        }
        PackState::Checking(_) => {
            let buttons = [("Cancel", Role::Plain, true)];
            let (k, clicked) = dialog(ctx, "pack", false, WIDTH, TITLE, &buttons, |ui| {
                ui.label(crate::model::archives::CHECKING);
            });
            if clicked == Some(0) || k.cancel {
                act = Some(Act::Cancel);
            }
        }
        PackState::Running { progress, pace } => {
            let line = if model.pack.stopping() {
                "Stopping: Pack ends at its next file, or once it has put the archives in place."
                    .to_owned()
            } else if progress.files_done == 0 {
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
            // Once stopping, a second Cancel could do nothing more (ui-rules: a control that cannot act is off).
            let stopping = model.pack.stopping();
            let buttons = [("Cancel", Role::Plain, !stopping)];
            let hovers = [stopping.then_some(STOPPING_HOVER)];
            let footer = described(&buttons, &hovers);
            let (_, clicked) = footer_dialog(ctx, "pack", false, WIDTH, TITLE, footer, |ui| {
                ui.label(line);
                ui.weak(
                    "Cancel stops it before the archives are put in place; once that has started, it finishes.",
                );
            });
            if clicked == Some(0) {
                act = Some(Act::Cancel);
            }
        }
        PackState::Done(result) => {
            let off = model.pack.open_folder_off();
            let buttons = [
                ("Close", Role::Default, true),
                ("Open folder", Role::Plain, off.is_none()),
            ];
            let height = ctx.content_rect().height() * DIALOG_LIST_SHARE;
            let hovers = [None, off];
            let footer = described(&buttons, &hovers);
            let (k, clicked) = footer_dialog(ctx, "pack", false, WIDTH, TITLE, footer, |ui| {
                result_body(ui, result, height)
            });
            if clicked == Some(0) || k.cancel || k.enter {
                act = Some(Act::Close);
            } else if clicked == Some(1) {
                act = Some(Act::OpenFolder);
            }
        }
    }
    match act {
        Some(Act::Close) => model.close_pack_result(),
        Some(Act::Pack) => model.pack_clicked(),
        Some(Act::Keep) => model.keep_packed(),
        Some(Act::Cancel) => model.cancel_pack(),
        Some(Act::OpenFolder) => model.open_pack_folder(),
        Some(Act::Pick { input }) => {
            model.pick_pack_folder(ctx, input);
        }
        None => {}
    }
}

/// `Dialog::PackRunning`, the window's close request while Pack runs (as `dialogs::export_running`). Enter and Esc
/// keep packing; only a click stops it.
pub fn close_question(ctx: &egui::Context, model: &mut AppModel) {
    let buttons = [
        ("Stop the pack and close", Role::Destructive, true),
        ("Keep packing", Role::Default, true),
    ];
    let (k, clicked) = dialog(
        ctx,
        "pack-running",
        true,
        420.0,
        "Pack is running",
        &buttons,
        |ui| {
            ui.label(
                "Stop it and close? Pack stops before it puts the archives in place; if it has started that, it \
                 finishes first, then the window closes.",
            );
        },
    );
    if clicked == Some(0) {
        model.resolve_pack_running(true);
    } else if clicked == Some(1) || k.cancel || k.enter {
        model.resolve_pack_running(false);
    }
}

/// The label column, so the four rows' values start at one x.
pub(super) fn field_label(ui: &mut egui::Ui, text: &str) -> egui::Response {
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
pub(super) fn path_row(
    ui: &mut egui::Ui,
    what: &str,
    path: &std::path::Path,
    choose: &str,
    off: Option<&str>,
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
            let r = super::name_input(
                ui.add_enabled(off.is_none(), egui::Button::new("Choose…")),
                choose,
            );
            if let Some(why) = off {
                super::disabled_reason(r, why);
                false
            } else {
                r.clicked()
            }
        },
    );
    clicked
}

/// A labelled one-line text field, linked to its label.
pub(super) fn text_row(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    ui.horizontal(|ui| {
        let l = field_label(ui, label);
        crate::look::text_box(
            ui,
            egui::TextEdit::singleline(value)
                .hint_text(hint)
                .desired_width(260.0),
        )
        .labelled_by(l.id);
    });
}

fn editing(ctx: &egui::Context, model: &mut AppModel, act: &mut Option<Act>) {
    let off = model.picker.off();
    // Pack's enabled state is read before the body: an edit shows on the next frame.
    let problem = model.pack.draft.problem();
    let mut d = std::mem::take(&mut model.pack.draft);
    let mut pick = None;
    // Note FC5: Enter never starts a write, so Pack is not the Enter default.
    let buttons = [
        ("Cancel", Role::Plain, true),
        ("Pack", Role::Plain, problem.is_none()),
    ];
    let hovers = [None, problem.as_deref()];
    let (k, clicked) = footer_dialog(
        ctx,
        "pack",
        false,
        WIDTH,
        TITLE,
        described(&buttons, &hovers),
        |ui| {
            let warn = ui.visuals().warn_fg_color;
            if path_row(ui, "Folder", &d.input, "Choose the folder to pack", off) {
                pick = Some(true);
            }
            text_row(ui, "Name", &mut d.name, "the archive name");
            if let Some(e) = d.name_error() {
                ui.colored_label(warn, e);
            }
            if path_row(
                ui,
                "Destination",
                &d.dest,
                "Choose the destination folder",
                off,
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
                ui.colored_label(warn, e);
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
    // FC5's rule for a button that writes: egui turns Enter or Space on a focused button into a click, and that click
    // never starts Pack. The footer reads the source from Pack's own click (`Keys::key_click`), so a pointer or
    // AccessKit click starts it even when a key is pressed in the same frame.
    if clicked == Some(0) || k.cancel {
        *act = Some(Act::Close);
    } else if clicked == Some(1) && !k.key_click {
        *act = Some(Act::Pack);
    } else if let Some(input) = pick {
        *act = Some(Act::Pick { input });
    }
}

/// The question about the archives of an earlier Pack in `dest`, one row each (Note RQ2).
fn question_body<'a>(
    ui: &mut egui::Ui,
    dest: &std::path::Path,
    rows: impl ExactSizeIterator<Item = &'a str>,
) {
    ui.label(format!(
        "{} already holds {} that Tessalith packed under this name:",
        dest.display(),
        counted(rows.len(), "archive", "archives")
    ));
    let height = ui.ctx().content_rect().height() * DIALOG_LIST_SHARE;
    ui.scope(|ui| {
        // ui-rules 3.2: a bar drawn without hover.
        ui.spacing_mut().scroll = crate::look::thin_scroll();
        // One line each, so only the rows in view are built; a cut one has all of it on hover.
        let (n, line) = (rows.len(), ui.text_style_height(&egui::TextStyle::Body));
        egui::ScrollArea::vertical()
            .id_salt("pack-question")
            .max_height(height)
            // As in `result_body`: the area does not grow over the next frames.
            .min_scrolled_height(height)
            .auto_shrink([false, true])
            .show_rows(ui, line, n, |ui, shown| {
                for row in rows.skip(shown.start).take(shown.len()) {
                    ui.add(egui::Label::new(row).truncate());
                }
            });
    });
    ui.label(
        "They can be another mod's. Pack replaces them, and removes one this folder no longer needs.",
    );
}

/// The whole result in one scroll area at most `height` tall, so the footer stays on screen whatever the report
/// holds; the loose rows are drawn only where they are on screen.
fn result_body(ui: &mut egui::Ui, result: &Result<PackReport, PackFailure>, height: f32) {
    // ui-rules 3.2: a bar drawn without hover, so a body that overflows says so.
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    egui::ScrollArea::vertical()
        .id_salt("pack-result")
        .max_height(height)
        // A body that needs the bar takes the whole height at once; without this the area grew from egui's 64 pt
        // minimum a few points a frame, and the footer moved under a click.
        .min_scrolled_height(height)
        .auto_shrink([false, true])
        .show_viewport(ui, |ui, viewport| {
            let loose = match result {
                Ok(r) => {
                    summary(ui, r);
                    &r.loose[..]
                }
                Err(f) => {
                    // DT34: the failure is in the body, not only in a toast behind the backdrop.
                    let red = ui.visuals().error_fg_color;
                    ui.colored_label(red, format!("Pack stopped: {}", f.message));
                    if f.loose.is_empty() {
                        return;
                    }
                    &f.loose[..]
                }
            };
            loose_rows(ui, loose, viewport);
        });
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
    let warn = ui.visuals().warn_fg_color;
    for w in &r.warnings {
        ui.colored_label(warn, format!("Warning: {w}"));
    }
}

/// Every loose file with its reason, one fixed-height row each. The block takes its whole height in the scroll area;
/// only the rows inside `viewport` (the visible part, in content coordinates) are drawn, as `show_rows` does.
pub(super) fn loose_rows(ui: &mut egui::Ui, loose: &[Loose], viewport: egui::Rect) {
    ui.label(format!("Loose: {}", counted(loose.len(), "file", "files")));
    let n = loose.len();
    if n == 0 {
        return;
    }
    let row = ui.text_style_height(&egui::TextStyle::Body);
    let gap = ui.spacing().item_spacing.y;
    let stride = row + gap;
    let origin = ui.max_rect().top();
    let (block, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), n as f32 * stride - gap),
        egui::Sense::hover(),
    );
    let base = block.top() - origin;
    if viewport.max.y <= base {
        // The block starts below the visible part.
        return;
    }
    let first = (((viewport.min.y - base) / stride).floor().max(0.0) as usize).min(n);
    let last = ((((viewport.max.y - base) / stride).ceil().max(0.0)) as usize + 1).min(n);
    if first >= last {
        return;
    }
    let top = block.top() + first as f32 * stride;
    let rect = egui::Rect::from_x_y_ranges(block.x_range(), top..=block.bottom());
    let mut rows = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    rows.skip_ahead_auto_ids(first);
    for l in &loose[first..last] {
        rows.add(egui::Label::new(format!("{} ({})", l.rel.display(), l.reason)).truncate());
    }
}
