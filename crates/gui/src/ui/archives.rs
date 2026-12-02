//! The Archives view (Note IL4): a Skyrim SE archive's contents. Runs every frame: it reads the model's cached rows,
//! tree and totals, and draws only the rows on screen.
use crate::model::archives::{counted, ArchivesModel, Browse, Opened, SizeCell};
use eframe::egui;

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

const TREE_MIN: f32 = 160.0;
const TREE_DEFAULT: f32 = 260.0;
/// The file table keeps at least this much beside the tree.
const TABLE_MIN: f32 = 360.0;
/// Each tree level's indent.
const INDENT: f32 = 12.0;
/// The Size, Packed and Stored as columns.
const SIZE_W: f32 = 76.0;
const STORED_W: f32 = 64.0;
/// The Name and Folder columns together keep at least this.
const NAMES_MIN: f32 = 200.0;
/// Rule 3.7: room left at the right of a row, so a row never fills its column exactly.
const ROW_MARGIN: f32 = 8.0;

/// What a pointer click asks of the model, applied once the page is drawn.
enum Act {
    Pick,
    Folder(Option<usize>),
    Click(usize, bool, bool),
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
            let max = (ui.available_width() - TABLE_MIN).max(TREE_MIN);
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
        None => {}
    }
}

/// The heading, Open archive… and the archive's path, then its facts line.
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
}

/// A fixed-width cell of a row, clipped to its width.
fn cell<R>(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let h = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(
        egui::vec2(width, h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_max_width(width);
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
    let gap = ui.spacing().item_spacing.x;
    let bar = ui.spacing().scroll.allocated_width();
    let fixed = 2.0 * SIZE_W + STORED_W + 4.0 * gap + bar + ROW_MARGIN;
    let flexible = (ui.available_width() - fixed).max(NAMES_MIN);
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
    egui::ScrollArea::vertical()
        .id_salt("archives-files-scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, o.rows().len(), |ui, range| {
            for &i in &o.rows()[range] {
                let item = &items[i];
                ui.horizontal(|ui| {
                    let on = o.selected.contains(&i);
                    let b = cell(ui, name_w, |ui| {
                        ui.add(egui::Button::selectable(on, item.name.as_str()))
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
                    if b.clicked() {
                        let mods = ui.input(|input| input.modifiers);
                        *act = Some(Act::Click(i, mods.command, mods.shift));
                    }
                    cell(ui, folder_w, |ui| {
                        ui.add(egui::Label::new(folders[item.folder as usize].as_str()).truncate())
                    });
                    let human = crate::model::out_size::human;
                    let picks: [fn(vfs::archive::Sizes) -> u64; 2] = [|s| s.decoded, |s| s.stored];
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
                });
            }
        });
}
