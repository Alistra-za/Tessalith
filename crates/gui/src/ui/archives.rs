//! The Archives view (Note IL4): a Skyrim SE archive's contents, and the extract job. Runs every frame: it reads the
//! model's cached rows, tree, totals and job state, does no file I/O, and draws only the rows on screen.
use crate::model::archives::{
    count_text, counted, extracted_text, not_written_text, overwrite_text, ArchivesModel, Browse,
    ExtractRequest, Job, Opened, SizeCell, NO_FILES, NO_FOLDER,
};
use crate::model::export::fmt_duration;
use eframe::egui;
use std::sync::Arc;
use std::time::Instant;
use vfs::archive::{ExtractReport, Scope};

/// The view's heading.
pub const HEADING: &str = "Archives";
/// What the empty view says.
pub const EMPTY_TEXT: &str = "Open a Skyrim SE archive (.bsa) to see what is inside.";
/// The button that opens the file dialog.
pub const OPEN_BUTTON: &str = "Open archive…";
/// What the page says while the reader opens the archive.
pub const OPENING_TEXT: &str = "Reading the archive…";
/// The filter box's accessible name.
pub const FILTER_NAME: &str = "Filter files";
/// The hover of a size the reader could not read.
pub const UNKNOWN_HOVER: &str = "This file's size could not be read";
/// The running job's Cancel, once pressed.
pub const STOPPING_HOVER: &str = "The extract is already stopping";
/// The close question, drawn on the page while the window's close waits for a job.
pub const CLOSE_QUESTION: &str = "An archive job is still running.";
/// The three Extract buttons: without an extract folder, then with one (no dialog, so no "…").
pub const EXTRACT_BUTTONS: [(&str, &str); 3] = [
    ("Extract all…", "Extract all"),
    ("Extract folder…", "Extract folder"),
    ("Extract selected…", "Extract selected"),
];

const TREE_MIN: f32 = 160.0;
const TREE_DEFAULT: f32 = 260.0;
/// Each tree level's indent.
const INDENT: f32 = 12.0;
/// The Size, Packed and Stored as columns.
const SIZE_W: f32 = 76.0;
const STORED_W: f32 = 64.0;
/// The Name and Folder columns together keep at least this.
const NAMES_MIN: f32 = 200.0;
/// Rule 3.7: room left at the right of a row, so a row never fills its column exactly.
const ROW_MARGIN: f32 = 8.0;

/// The width of the Size, Packed and Stored as columns, the four gaps between the five columns, the table's scroll bar
/// (`look::thin_scroll`, which `files` sets) and the row margin.
fn fixed_width(ui: &egui::Ui) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    let bar = crate::look::thin_scroll().allocated_width();
    2.0 * SIZE_W + STORED_W + 4.0 * gap + bar + ROW_MARGIN
}

/// Rule 2.3: what the file table keeps beside the tree, so every column keeps its minimum: the columns, and the central
/// panel's frame around them.
fn table_min(ui: &egui::Ui) -> f32 {
    let frame = egui::Frame::central_panel(ui.style()).total_margin();
    fixed_width(ui) + NAMES_MIN + frame.sum().x
}

/// What a pointer click asks of the model, applied once the page is drawn.
enum Act {
    Pick,
    Folder(Option<usize>),
    Click(usize, bool, bool),
    Extract(Scope),
    Cancel,
    Overwrite,
    OpenFolder(std::path::PathBuf),
    CloseResult,
    /// The close question's answer: Stop and close (true) or Keep going.
    Resolve(bool),
}

/// Note FC5: a pointer click, or an AccessKit Click on this button. egui also turns Enter or Space on a focused button
/// into a click; a button that leads to a write ignores that one (`dialogs::Keys::key_click`'s rule).
pub(super) fn write_click(ui: &egui::Ui, r: &egui::Response) -> bool {
    r.clicked()
        && (r.clicked_by(egui::PointerButton::Primary)
            || ui.input(|i| i.has_accesskit_action_request(r.id, egui::accesskit::Action::Click)))
}

/// The centre of the Archives view, under the shared header.
pub fn show(ui: &mut egui::Ui, m: &mut ArchivesModel) {
    let mut act = None;
    // The filter's new text, kept apart from `act` so a click in the same frame cannot drop it.
    let mut filter = None;
    super::panel_ids::top(ui, "archives-bar").show(ui, |ui| bar(ui, m, &mut act));
    match &mut m.browse {
        Browse::Open(o) => {
            // Rule 2.1: the footer before the tree, so it spans the page.
            super::panel_ids::bottom(ui, "archives-footer")
                .resizable(false)
                .show(ui, |ui| ui.label(o.footer()));
            let max = (ui.available_width() - table_min(ui)).max(TREE_MIN);
            super::panel_ids::left(ui, "archives-tree")
                .default_size(TREE_DEFAULT)
                .size_range(TREE_MIN..=max)
                .show(ui, |ui| tree(ui, o, &mut act));
            egui::CentralPanel::default().show(ui, |ui| files(ui, o, &mut act, &mut filter));
        }
        other => {
            // Rule 2.6: the footer and the tree are not drawn; keep the ids after them where they were.
            ui.skip_ahead_auto_ids(2);
            egui::CentralPanel::default().show(ui, |ui| match other {
                Browse::Empty => {
                    ui.label(EMPTY_TEXT);
                }
                Browse::Opening(_) => {
                    ui.label(OPENING_TEXT);
                }
                Browse::Failed { message, .. } => {
                    ui.colored_label(ui.visuals().error_fg_color, message.as_str());
                }
                Browse::Open(_) => {}
            });
        }
    }
    if let Some(text) = filter {
        m.set_filter(text);
    }
    match act {
        Some(Act::Pick) => {
            m.pick_archive(ui.ctx());
        }
        Some(Act::Folder(row)) => m.select_folder(row),
        Some(Act::Click(item, ctrl, shift)) => m.click_row(item, ctrl, shift),
        Some(Act::Extract(scope)) => m.request_extract(ui.ctx(), scope),
        Some(Act::Cancel) => m.cancel_job(),
        Some(Act::Overwrite) => m.overwrite_listed(),
        Some(Act::OpenFolder(dest)) => m.open_folder_request = Some(dest),
        Some(Act::CloseResult) => m.close_result(),
        Some(Act::Resolve(stop)) => m.resolve_close(stop),
        None => {}
    }
}

/// The heading, Open archive… and the archive's path, its facts line, the Extract buttons, then the job.
fn bar(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>) {
    ui.heading(HEADING);
    ui.horizontal(|ui| {
        if crate::model::picker::button(ui, &m.picker, egui::Button::new(OPEN_BUTTON)) {
            *act = Some(Act::Pick);
        }
        let path = match &m.browse {
            Browse::Empty => None,
            Browse::Opening(p) | Browse::Failed { path: p, .. } => Some(p.as_path()),
            Browse::Open(o) => Some(o.archive.path()),
        };
        if let Some(p) = path {
            ui.add(egui::Label::new(p.to_string_lossy()).truncate());
        }
    });
    if let Browse::Open(o) = &m.browse {
        ui.label(o.facts());
    }
    extract_buttons(ui, m, act);
    job(ui, m, act);
    if m.close_question {
        ui.horizontal(|ui| {
            ui.colored_label(ui.visuals().warn_fg_color, CLOSE_QUESTION);
            let stop = ui.add(
                egui::Button::new("Stop and close")
                    .stroke(egui::Stroke::new(1.5, super::status::RED)),
            );
            if stop.clicked() {
                *act = Some(Act::Resolve(true));
            }
            if ui.button("Keep going").clicked() {
                *act = Some(Act::Resolve(false));
            }
        });
    }
}

/// Extract all…, Extract folder… and Extract selected…: each on only when its picker answer (or, with an extract
/// folder set, its click) would start a job; the reason on hover and as the AccessKit description.
fn extract_buttons(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>) {
    let problem = m.extract_problem();
    let open = match &m.browse {
        Browse::Open(o) => Some(o),
        _ => None,
    };
    let dest = m.extract_dest.is_some();
    ui.horizontal(|ui| {
        for (k, (asks, starts)) in EXTRACT_BUTTONS.into_iter().enumerate() {
            let own = match (k, open) {
                (1, Some(o)) if o.folder.is_none() => Some(NO_FOLDER),
                (2, Some(o)) if o.selected.is_empty() => Some(NO_FILES),
                _ => None,
            };
            let off = problem.or(own);
            let r = ui.add_enabled(
                off.is_none(),
                egui::Button::new(if dest { starts } else { asks }),
            );
            let r = match off {
                Some(why) => super::disabled_reason(r, why),
                None => r,
            };
            if !write_click(ui, &r) {
                continue;
            }
            // Built on the click only: the scope is the page's state at that moment.
            let scope = match (k, open) {
                (0, _) => Some(Scope::All),
                (1, Some(o)) => o.folder.map(|f| Scope::Folder(o.tree[f].path.clone())),
                (2, Some(o)) => Some(Scope::Items(o.selected.iter().copied().collect())),
                _ => None,
            };
            *act = scope.map(Act::Extract);
        }
    });
}

/// The running job's progress and Cancel, or the last result.
fn job(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>) {
    match &m.job {
        Job::Idle => {}
        Job::Extracting { progress, pace, .. } => {
            let stopping = m.job_stopping();
            let line = if stopping {
                "Stopping: the extract ends before its next batch of files.".to_owned()
            } else if progress.files_done == 0 {
                // A count arrives only after a whole batch is written: none yet is not a stuck job.
                "Extracting: starting…".to_owned()
            } else {
                let (done, total) = (progress.files_done, progress.files_total);
                match pace.eta(done, total, Instant::now()) {
                    Some(eta) => format!("Extracting {done}/{total} · ETA {}", fmt_duration(eta)),
                    None => format!("Extracting {done}/{total}"),
                }
            };
            ui.horizontal(|ui| {
                ui.label(line);
                let r = ui.add_enabled(!stopping, egui::Button::new("Cancel"));
                let r = if stopping {
                    super::disabled_reason(r, STOPPING_HOVER)
                } else {
                    r
                };
                if r.clicked() {
                    *act = Some(Act::Cancel);
                }
            });
        }
        Job::Extracted {
            request,
            cancelled,
            result,
        } => {
            // Overwrite reads the result's own archive: name it when the page shows no archive or another one.
            let shown =
                matches!(&m.browse, Browse::Open(o) if Arc::ptr_eq(&o.archive, &request.archive));
            if !shown {
                let from = format!("From {}", request.archive.path().display());
                ui.add(egui::Label::new(from).truncate());
            }
            match result {
                Ok(r) => report(ui, request, *cancelled, r),
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, e.as_str());
                }
            }
            ui.horizontal(|ui| {
                let k = m.offered();
                if k > 0 {
                    let r = ui.button(overwrite_text(k));
                    if write_click(ui, &r) {
                        *act = Some(Act::Overwrite);
                    }
                }
                if ui.button("Open folder").clicked() {
                    *act = Some(Act::OpenFolder(request.dest.clone()));
                }
                if ui.button("Close").clicked() {
                    *act = Some(Act::CloseResult);
                }
            });
        }
    }
}

/// What a finished extract did, then every file it did not write, in a list at most `DIALOG_LIST_SHARE` of the
/// window tall, drawn only where it is on screen.
fn report(ui: &mut egui::Ui, request: &ExtractRequest, cancelled: bool, r: &ExtractReport) {
    ui.label(extracted_text(r, &request.dest));
    if r.replaced != 0 || r.unchanged != 0 || cancelled {
        ui.horizontal(|ui| {
            if r.replaced != 0 {
                ui.label(count_text("Replaced", r.replaced));
            }
            if r.unchanged != 0 {
                ui.label(count_text("Unchanged", r.unchanged));
            }
            if cancelled {
                // Not colour alone: the word says it too.
                ui.colored_label(ui.visuals().warn_fg_color, "Cancelled");
            }
        });
    }
    let n = r.not_written.len();
    if n == 0 {
        return;
    }
    ui.label(counted("Not written", n));
    let height = ui.ctx().content_rect().height() * super::dialogs::DIALOG_LIST_SHARE;
    let row_h = ui.text_style_height(&egui::TextStyle::Body);
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    egui::ScrollArea::vertical()
        .id_salt("archives-not-written")
        .max_height(height)
        // As Pack's result: a list that needs the bar takes the whole height at once, so the buttons under it do not
        // move from frame to frame.
        .min_scrolled_height(height)
        .auto_shrink([false, true])
        .show_rows(ui, row_h, n, |ui, range| {
            for nw in &r.not_written[range] {
                ui.add(egui::Label::new(not_written_text(nw, &request.dest)).truncate());
            }
        });
}

/// A cell of a row exactly `width` wide, whatever its text, clipped to that width.
fn cell<R>(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let h = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(
        egui::vec2(width, h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            // The parent moves on by the child's `min_rect`: a minimum as wide as the column keeps the next cell under
            // its heading.
            ui.set_width(width);
            ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
            add(ui)
        },
    )
    .inner
}

/// "All folders", then one row per tree row on screen.
fn tree(ui: &mut egui::Ui, o: &Opened, act: &mut Option<Act>) {
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    let row_h = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical()
        .id_salt("archives-tree-scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, o.tree.len() + 1, |ui, range| {
            for r in range {
                let Some(f) = r.checked_sub(1).map(|t| &o.tree[t]) else {
                    let on = o.folder.is_none();
                    let total = o.archive.items().len();
                    if ui
                        .add(egui::Button::selectable(on, counted("All folders", total)))
                        .clicked()
                    {
                        *act = Some(Act::Folder(None));
                    }
                    continue;
                };
                let on = o.folder == Some(r - 1);
                ui.horizontal(|ui| {
                    ui.add_space(INDENT * f.depth as f32);
                    let b = ui.add(egui::Button::selectable(on, counted(&f.label, f.files)));
                    // Rule 8.1: the label is the last part; the name is the whole path, so two `a` folders differ.
                    b.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            true,
                            on,
                            counted(&f.path, f.files),
                        )
                    });
                    if b.clicked() {
                        *act = Some(Act::Folder(Some(r - 1)));
                    }
                });
            }
        });
}

/// The filter box, then the table of the rows on screen.
fn files(ui: &mut egui::Ui, o: &mut Opened, act: &mut Option<Act>, filter: &mut Option<String>) {
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    // Edited out of place, so the rows are rebuilt by `set_filter` and never by a frame.
    let mut text = std::mem::take(&mut o.filter);
    let r = ui.add(
        egui::TextEdit::singleline(&mut text)
            .margin(crate::look::TEXT_EDIT_MARGIN)
            .hint_text("Filter: part of a path")
            .desired_width(f32::INFINITY),
    );
    let r = super::name_input(r, FILTER_NAME);
    if r.changed() {
        *filter = Some(text);
    } else {
        o.filter = text;
    }
    let flexible = (ui.available_width() - fixed_width(ui)).max(NAMES_MIN);
    let (name_w, folder_w) = (flexible * 0.55, flexible * 0.45);
    let widths = [name_w, folder_w, SIZE_W, SIZE_W, STORED_W];
    ui.horizontal(|ui| {
        for (w, title) in widths
            .into_iter()
            .zip(["Name", "Folder", "Size", "Packed", "Stored as"])
        {
            cell(ui, w, |ui| ui.strong(title));
        }
    });
    let row_h = ui.spacing().interact_size.y;
    let items = o.archive.items();
    let folders = o.archive.folders();
    // A click on a cell's text reaches the row (selectable labels would take it).
    ui.style_mut().interaction.selectable_labels = false;
    egui::ScrollArea::vertical()
        .id_salt("archives-files-scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, o.rows().len(), |ui, range| {
            for &i in &o.rows()[range] {
                let item = &items[i];
                // The whole row takes a click, registered before its cells so the name button keeps its own; not
                // focusable, so Tab still stops once per row, on the name button.
                let row = egui::UiBuilder::new()
                    .id_salt(("archives-row", i))
                    .sense(egui::Sense::CLICK);
                let row = ui.scope_builder(row, |ui| {
                    ui.horizontal(|ui| {
                        let on = o.selected.contains(&i);
                        let b = cell(ui, name_w, |ui| {
                            ui.add(
                                egui::Button::selectable(
                                    on,
                                    (item.name.as_str(), egui::Atom::grow()),
                                )
                                .truncate()
                                .min_size(egui::vec2(ui.available_width(), 0.0)),
                            )
                        });
                        // Rule 8.4: the stored name, which no other row has, names the row.
                        b.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::Button,
                                true,
                                on,
                                o.archive.stored_name(i),
                            )
                        });
                        let clicked = b.clicked();
                        cell(ui, folder_w, |ui| {
                            ui.add(
                                egui::Label::new(folders[item.folder as usize].as_str()).truncate(),
                            )
                        });
                        let human = crate::model::out_size::human;
                        let picks: [fn(vfs::archive::Sizes) -> u64; 2] =
                            [|s| s.decoded, |s| s.stored];
                        for pick in picks {
                            cell(ui, SIZE_W, |ui| match o.sizes[i] {
                                SizeCell::Ready(s) => {
                                    ui.label(human(pick(s)));
                                }
                                SizeCell::Pending => {
                                    ui.label("…");
                                }
                                SizeCell::Failed => {
                                    ui.label("?").on_hover_text(UNKNOWN_HOVER);
                                }
                            });
                        }
                        cell(ui, STORED_W, |ui| {
                            ui.label(if item.compressed { "LZ4" } else { "as is" })
                        });
                        clicked
                    })
                });
                if row.inner.inner || row.response.clicked() {
                    let mods = ui.input(|input| input.modifiers);
                    *act = Some(Act::Click(i, mods.command, mods.shift));
                }
            }
        });
}
