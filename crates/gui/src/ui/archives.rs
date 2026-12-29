//! The Archives view (Note IL4): a Skyrim SE archive's contents and the extract job (the Browse and extract tab), and
//! the Create tab. Runs every frame: it reads the model's cached rows, tree, totals, draft check and job state, does no
//! file I/O, and draws only the rows on screen.
use super::pack_dialog::loose_rows;
use crate::model::archives::{
    ArchivesModel, Browse, Column, CreateDraft, CreateFailure, Job, Mark, Opened, PageTab,
    Question, QuestionRow, RecentRow, RuleRow, SizeCell, EXCEPTED, NO_INPUT, OVERWRITE_FIRST,
    SIZE_LABEL,
};
use crate::model::export::{fmt_duration, Pace};
use eframe::egui;
use std::path::Path;
use std::time::Instant;
use vfs::archive::{Mode, Progress, RuleKind, Scope};

/// What a focused accent write button shows for 3 s after Enter or Space, which never start a write (Note IN13).
pub const CLICK_TO_RUN: &str = "Click to run: Enter does not start a write";
/// How long `CLICK_TO_RUN` shows, in seconds of the frame clock.
const HINT_SECS: f64 = 3.0;
/// The empty page's heading, in the dashed drop outline.
pub const DROP_HEADING: &str = "Drop a .bsa here";
/// The empty page's line under the button.
pub const EMPTY_LINE: &str =
    "See what a mod ships, take files out, or pack your own mod folder on the Create tab.";
/// The button that opens the file dialog.
pub const OPEN_BUTTON: &str = "Open archive…";
/// The same button on the block a failed open leaves.
pub const OPEN_ANOTHER: &str = "Open another…";
/// Why a recent archive's link is off while a Create runs.
pub const RECENT_WAITS: &str =
    "Tessalith is still looking for this archive. You can open it after that, or once Create has ended.";
/// What the page says while the reader opens the archive.
pub const OPENING_TEXT: &str = "Reading the archive…";
/// The filter box's accessible name.
pub const FILTER_NAME: &str = "Filter files";
/// The file table's accessible name: the one widget that takes the table's keys.
pub const TABLE_NAME: &str = "Archive files table";
/// The hover of a size the reader could not read.
pub const UNKNOWN_HOVER: &str = "This file's size could not be read";
/// The running job's Cancel, once pressed.
pub const STOPPING_HOVER: &str = "The extract is already stopping";
/// The close question, drawn on the page while the window's close waits for a job.
pub const CLOSE_QUESTION: &str = "An archive job is still running.";
/// The destination button's accessible name is this and the folder.
pub const DEST_NAME: &str = "Extract destination: ";
/// The tick beside the destination.
pub const OPEN_WHEN_DONE: &str = "Open folder when done";
/// The inner tabs: what each shows and its accessible name (rule 8.4: no tab shares the name of Create archives).
pub const TABS: [(PageTab, &str, &str); 2] = [
    (
        PageTab::Browse,
        "Browse and extract",
        "Browse and extract tab",
    ),
    (PageTab::Create, "Create", "Create tab"),
];
/// The Create tab's write button.
pub const CREATE_BUTTON: &str = "Create archives";
/// A path field before its folder is chosen.
pub const NOT_CHOSEN: &str = "(not chosen)";
/// The Split archives at field's hover.
pub const SIZE_HOVER: &str =
    "The game cannot load an archive over 2 GiB. 2 leaves a small safety margin.";
/// Under the compression choice while LZ4 is chosen.
pub const STORED_LINE: &str =
    "Sound, music, scripts and interface files are never compressed, as in the game's own archives.";
/// The accessible names of the leave-out and still-pack boxes.
pub const EXCLUDE_NAME: &str = "Leave-out patterns";
pub const EXCEPT_NAME: &str = "Still-pack patterns";
/// The button that picks one file to leave out.
pub const EXCLUDE_FILE: &str = "Leave out a file…";
/// The Options section's disclosure button.
pub const OPTIONS_NAME: &str = "Options";
/// The link under the Mod folder row while the open project's export folder exists.
pub const USE_EXPORT: &str = "Use the open project's export folder";
/// Under the Mod folder row.
pub const FOLDER_HINT: &str = "The folder that holds meshes, textures, scripts and so on";
/// Under the pattern boxes.
pub const RULE_EXAMPLES: &str = "For example *.psd or source\\** under Leave out; under But still pack, thismodsupports.json packs that file although a pattern matches it. Files left out are listed after packing.";
/// A refused Create's last line (its first is the band's headline, `IN_THE_WAY`).
pub const MOVE_THEM: &str = "They cannot be replaced: move them and create again.";
/// The running Create's Cancel, once pressed.
pub const CREATE_STOPPING_HOVER: &str = "The create is already stopping";

/// The Create tab's fields at most this wide, so each Choose… stays beside its path in a wide window.
const FORM_WIDTH: f32 = 760.0;
/// The page width from which Create's archives show in a second column beside the form (Note IN18).
pub const WIDE_AT: f32 = FORM_WIDTH + 360.0;
/// Between the form and the second column.
const COLUMN_GAP: f32 = 24.0;
/// The second column's heading.
pub const WILL_WRITE: &str = "Will write";
/// The Create form's label column, as wide as Pack's: a longer label wraps, so every value starts at one x.
const LABEL_COLUMN: f32 = 80.0;
const TREE_MIN: f32 = 160.0;
const TREE_DEFAULT: f32 = 260.0;
/// Each tree level's indent.
const INDENT: f32 = 12.0;
/// The Size, Packed and Compressed columns; Compressed holds "not compressed" and its heading with the sort arrow.
const SIZE_W: f32 = 76.0;
const COMPRESSED_W: f32 = 112.0;
/// The Name column's cap.
const NAME_MAX_W: f32 = 480.0;
/// Name and Folder together stop here: Size sits within about this far of the names in any window, and the surplus
/// stays after the last column.
const NAMES_MAX_W: f32 = 800.0;
/// The Name and Folder columns together keep at least this.
const NAMES_MIN: f32 = 200.0;
/// A pill's side padding, as the Sets pills have it.
const PILL_PAD_X: i8 = 6;
/// Rule 3.7: room left at the right of a row, so a row never fills its column exactly.
const ROW_MARGIN: f32 = 8.0;
/// The details overlay is at most this share of the window's content height, so the tree and table stay in view.
const DETAILS_SHARE: f32 = 0.4;
/// The dismiss button's accessible name; it reads "x".
pub const DISMISS_NAME: &str = "Dismiss result";

/// The width of the Size, Packed and Compressed columns, the four gaps between the five columns, the table's scroll bar
/// (`look::thin_scroll`, which `files` sets) and the row margin.
fn fixed_width(ui: &egui::Ui) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    let bar = crate::look::thin_scroll().allocated_width();
    2.0 * SIZE_W + COMPRESSED_W + 4.0 * gap + bar + ROW_MARGIN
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
    OpenRecent(std::path::PathBuf),
    Folder(Option<usize>),
    Click(usize, bool, bool),
    Sort(Column),
    /// Ctrl+A in the table.
    SelectAll,
    /// Up, Down, Home or End in the table: rows to move (`isize::MIN` and `MAX` for the ends), and whether Shift extends.
    Cursor(isize, bool),
    /// Escape in the table.
    ClearSelection,
    /// Enter in the table.
    EnterFolder,
    /// The Extract click, with the scope it was drawn with.
    Extract(Scope),
    PickExtractDest,
    OpenWhenDone(bool),
    Cancel,
    CancelCheck,
    Overwrite,
    OpenFolder(std::path::PathBuf),
    CloseResult,
    /// The kept recovery report's x.
    DismissReport,
    ToggleDetails,
    ToggleOptions,
    /// The close question's answer: Stop and close (true) or Keep going.
    Resolve(bool),
    Tab(PageTab),
    PickInput,
    UseExport,
    PickDest,
    PickExclude,
    /// A picked file's Remove, by its place in the list.
    Remove(usize),
    Create,
    AnswerReplace(bool),
    /// A Create result's Open, by the archive's file name.
    OpenCreated(String),
}

/// The page's accent button (Note IN13): the accent fill, two rows tall, for the one control the state is about.
fn accent(ui: &egui::Ui, text: impl Into<String>) -> egui::Button<'static> {
    // Strong: the plain text colour is 3.6:1 on the accent in the dark theme (Note KH1).
    super::accent_fill(ui, egui::Button::new(egui::RichText::new(text).strong()))
        .min_size(egui::vec2(0.0, super::accent_height(ui)))
}

/// A count in the Sets pills' frame: a rounded outline, small text (`sets_column::status_pill`).
fn pill(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .corner_radius(8.0)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .inner_margin(egui::Margin::symmetric(PILL_PAD_X, 1))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).small());
        });
}

/// An accent write button's click: a pointer or AccessKit click only (Note FC5), with its focus ring. Enter or Space on
/// it writes nothing and shows `CLICK_TO_RUN` beside it for 3 s (decision 10), on the frame clock; only the hint's
/// expiry asks for a repaint.
fn accent_write_click(ui: &mut egui::Ui, r: &egui::Response) -> bool {
    super::accent_focus_ring(ui, r);
    let id = r.id.with("click-to-run");
    let now = ui.input(|i| i.time);
    let clicked = super::pointer_click(ui, r);
    if clicked {
        ui.data_mut(|d| d.remove_temp::<f64>(id));
    } else if r.clicked() {
        ui.data_mut(|d| d.insert_temp(id, now + HINT_SECS));
    }
    let until = ui.data(|d| d.get_temp::<f64>(id));
    if let Some(until) = until.filter(|&u| u > now) {
        // One label that never wraps, so it takes one automatic id on every row width; it moves whole to the next row.
        ui.add(egui::Label::new(CLICK_TO_RUN).wrap_mode(egui::TextWrapMode::Extend));
        ui.ctx().request_repaint_after_secs((until - now) as f32);
    } else {
        // The label takes one automatic id on every path: the widgets after this one keep theirs (and their focus)
        // when it goes.
        ui.skip_ahead_auto_ids(1);
        if until.is_some() {
            ui.data_mut(|d| d.remove_temp::<f64>(id));
        }
    }
    clicked
}

/// Whether the light theme draws helper copy in the normal text colour: a faded section, where the weak colour would
/// be faded a second time and read at about 2:1.
fn quiet_is_normal(ui: &egui::Ui) -> bool {
    !ui.visuals().dark_mode && !ui.is_enabled()
}

fn quiet_color(ui: &egui::Ui) -> egui::Color32 {
    if quiet_is_normal(ui) {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    }
}

/// `ui.weak`, except in a faded section of the light theme (Note IN20).
fn quiet(ui: &mut egui::Ui, text: impl Into<egui::RichText>) -> egui::Response {
    if quiet_is_normal(ui) {
        ui.label(text.into().color(ui.visuals().text_color()))
    } else {
        ui.weak(text)
    }
}

/// Whether a form section is on. While a replace question is up the whole form is already faded by its own guard,
/// and in the light theme a second fade from the running job would take the text under 3:1.
fn form_on(ui: &egui::Ui, m: &ArchivesModel) -> bool {
    !(m.job_running() || m.create_checking()) || (!ui.visuals().dark_mode && !ui.is_enabled())
}

/// The centre of the Archives view, under the shared header.
pub fn show(ui: &mut egui::Ui, m: &mut ArchivesModel) {
    m.repaint = ui.ctx().clone();
    let mut act = None;
    // The filter's new text, kept apart from `act` so a click in the same frame cannot drop it.
    let mut filter = None;
    if m.tab == PageTab::Create {
        // Checks the draft only when a field changed since the last frame.
        m.refresh_check();
        question_keys(ui.ctx(), m);
    }
    super::panel_ids::top(ui, "archives-bar").show(ui, |ui| bar(ui, m, &mut act));
    if m.tab == PageTab::Create {
        // Rule 2.6: the footer and the tree are not drawn; keep the ids after them where they were.
        ui.skip_ahead_auto_ids(2);
        egui::CentralPanel::default().show(ui, |ui| create_page(ui, m, &mut act));
    } else {
        browse_page(ui, m, &mut act, &mut filter);
    }
    if let Some(text) = filter {
        m.set_filter(text);
    }
    apply(ui, m, act);
}

/// The Browse and extract tab under the bar: the footer, the tree and the file table, or the block of the page's state.
fn browse_page(
    ui: &mut egui::Ui,
    m: &mut ArchivesModel,
    act: &mut Option<Act>,
    filter: &mut Option<String>,
) {
    let (recent, off) = (&m.recent, m.picker.off());
    let creating = matches!(m.job, Job::Creating { .. });
    match &mut m.browse {
        Browse::Open(o) => {
            // Rule 2.1: the footer before the tree, so it spans the page.
            super::panel_ids::bottom(ui, "archives-footer")
                .resizable(false)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        pill(ui, o.files_pill());
                        pill(ui, o.selected_pill());
                    });
                });
            let max = (ui.available_width() - table_min(ui)).max(TREE_MIN);
            super::panel_ids::left(ui, "archives-tree")
                .default_size(TREE_DEFAULT)
                .size_range(TREE_MIN..=max)
                .show(ui, |ui| tree(ui, o, act));
            egui::CentralPanel::default().show(ui, |ui| files(ui, o, act, filter));
        }
        other => {
            // Rule 2.6: the footer and the tree are not drawn; keep the ids after them where they were.
            ui.skip_ahead_auto_ids(2);
            egui::CentralPanel::default().show(ui, |ui| match other {
                Browse::Empty => empty_state(ui, recent, creating, off, act),
                Browse::Opening(_) => {
                    ui.label(OPENING_TEXT);
                }
                Browse::Failed { message, path } => failed_state(ui, message, path, off, act),
                Browse::Open(_) => {}
            });
        }
    }
}

/// The block's inner width.
const BLOCK_WIDTH: f32 = 440.0;
/// Space between the block's outline and its content.
const BLOCK_PAD: i8 = 24;

/// `add` in a block with a dashed outline, the page's drop target: centred across, and down the page while it fits,
/// else scrolling. The block's height comes from the last frame: until it is stored the spacer is half the room, so
/// the first frame sits low and the next one centres it.
fn drop_block(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let height_id = ui.scope_id().with("drop-block-height");
    let (room, last) = (
        ui.available_height(),
        ui.data(|d| d.get_temp::<f32>(height_id)).unwrap_or(0.0),
    );
    ui.scope(|ui| {
        ui.spacing_mut().scroll = crate::look::thin_scroll();
        egui::ScrollArea::vertical()
            .id_salt("archives-empty")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(((room - last) / 2.0).max(0.0));
                let top = ui.cursor().top();
                ui.vertical_centered(|ui| {
                    let frame = egui::Frame::new().inner_margin(egui::Margin::same(BLOCK_PAD));
                    let rect = frame
                        .show(ui, |ui| {
                            ui.set_width(BLOCK_WIDTH.min(ui.available_width()));
                            ui.vertical_centered(add);
                        })
                        .response
                        .rect;
                    let [lt, rt, rb, lb] = [
                        rect.left_top(),
                        rect.right_top(),
                        rect.right_bottom(),
                        rect.left_bottom(),
                    ];
                    let stroke = egui::Stroke::new(1.5, ui.visuals().weak_text_color());
                    ui.painter().extend(egui::Shape::dashed_line(
                        &[lt, rt, rb, lb, lt],
                        stroke,
                        6.0,
                        5.0,
                    ));
                });
                let height = ui.min_rect().bottom() - top;
                if (height - last).abs() > 0.5 {
                    ui.data_mut(|d| d.insert_temp(height_id, height));
                    ui.ctx().request_repaint();
                }
            });
    });
}

/// The accent button that asks for a file, the page's one action while no archive is open (Note IN13).
fn open_button(ui: &mut egui::Ui, text: &str, off: Option<&str>, act: &mut Option<Act>) {
    let r = ui.add_enabled(off.is_none(), accent(ui, text));
    super::accent_focus_ring(ui, &r);
    if r.on_disabled_hover_text(off.unwrap_or_default()).clicked() {
        *act = Some(Act::Pick);
    }
}

/// No archive yet (Note IN14): the drop target, Open archive…, what the page is for, then the recent archives, each
/// as the file's name with its folder beside it. While a Create runs (`creating`), `ArchivesModel::open` looks at the
/// archive's folder on the window's thread, so a link whose archive may be on an offline share is off then.
fn empty_state(
    ui: &mut egui::Ui,
    recent: &[RecentRow],
    creating: bool,
    off: Option<&str>,
    act: &mut Option<Act>,
) {
    drop_block(ui, |ui| {
        ui.label(egui::RichText::new(DROP_HEADING).heading());
        ui.add_space(ui.spacing().item_spacing.y);
        open_button(ui, OPEN_BUTTON, off, act);
        ui.add_space(ui.spacing().item_spacing.y);
        ui.add(egui::Label::new(EMPTY_LINE).halign(egui::Align::Center));
        if recent.is_empty() {
            return;
        }
        ui.add_space(ui.spacing().item_spacing.y * 2.0);
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            for row in recent {
                // An id of the path: a missing archive above can leave the list while this link has the focus.
                let id = egui::Id::unique(("recent-archive", &row.path));
                ui.scope_builder(egui::UiBuilder::new().scope_id(id), |ui| {
                    ui.horizontal(|ui| {
                        let on = row.answered || !creating;
                        let link = ui.add_enabled(on, egui::Link::new(&row.name));
                        let link = if on {
                            link.on_hover_text(row.path.to_string_lossy())
                        } else {
                            super::disabled_reason(link, RECENT_WAITS)
                        };
                        if link.clicked() {
                            *act = Some(Act::OpenRecent(row.path.clone()));
                        }
                        ui.add(
                            egui::Label::new(egui::RichText::new(&row.folder).weak()).truncate(),
                        );
                    });
                });
            }
        });
    });
}

/// An open that failed (Note IN14): the empty page's block, smaller, with the reason, the path and Open another….
fn failed_state(
    ui: &mut egui::Ui,
    message: &str,
    path: &Path,
    off: Option<&str>,
    act: &mut Option<Act>,
) {
    drop_block(ui, |ui| {
        ui.add(
            egui::Label::new(egui::RichText::new(message).color(ui.visuals().error_fg_color))
                .halign(egui::Align::Center),
        );
        ui.add(egui::Label::new(path.to_string_lossy()).truncate());
        ui.add_space(ui.spacing().item_spacing.y);
        open_button(ui, OPEN_ANOTHER, off, act);
    });
}

/// What this frame's click asks of the model, once the page is drawn.
fn apply(ui: &egui::Ui, m: &mut ArchivesModel, act: Option<Act>) {
    match act {
        Some(Act::Pick) => {
            m.pick_archive(ui.ctx());
        }
        Some(Act::OpenRecent(path)) => m.open(path),
        Some(Act::Folder(row)) => m.select_folder(row),
        Some(Act::Click(item, ctrl, shift)) => m.click_row(item, ctrl, shift),
        Some(Act::Sort(column)) => m.sort_by_column(column),
        Some(Act::SelectAll) => {
            m.select_all_shown();
            ui.ctx().request_repaint();
        }
        Some(Act::Cursor(delta, extend)) => {
            m.move_cursor(delta, extend);
            ui.ctx().request_repaint();
        }
        Some(Act::ClearSelection) => {
            m.clear_selection();
            ui.ctx().request_repaint();
        }
        Some(Act::EnterFolder) => {
            m.enter_cursor_folder();
            ui.ctx().request_repaint();
        }
        Some(Act::Extract(scope)) => m.request_extract(scope),
        Some(Act::PickExtractDest) => {
            m.pick_extract_folder(ui.ctx());
        }
        Some(Act::OpenWhenDone(on)) => m.open_when_done = on,
        Some(Act::Cancel) => m.cancel_job(),
        Some(Act::CancelCheck) => m.cancel_check(),
        Some(Act::Overwrite) => m.overwrite_listed(),
        Some(Act::OpenFolder(dest)) => m.open_folder_request = Some(dest),
        Some(Act::CloseResult) => m.dismiss_result(),
        Some(Act::DismissReport) => m.dismiss_kept_report(),
        Some(Act::ToggleDetails) => m.toggle_details(),
        Some(Act::ToggleOptions) => m.options_open = !m.options_open,
        Some(Act::Resolve(stop)) => m.resolve_close(stop),
        Some(Act::Tab(tab)) => m.set_tab(tab),
        Some(Act::PickInput) => {
            m.pick_create_input(ui.ctx());
        }
        Some(Act::UseExport) => m.use_project_export(),
        Some(Act::PickDest) => {
            m.pick_create_dest(ui.ctx());
        }
        Some(Act::PickExclude) => {
            m.pick_create_exclude(ui.ctx());
        }
        Some(Act::Remove(i)) => m.remove_picked(i),
        // `SdcApp::ui` takes it: the rules are saved before the run starts.
        Some(Act::Create) => m.create_request = true,
        Some(Act::AnswerReplace(replace)) => m.answer_replace(replace),
        Some(Act::OpenCreated(name)) => m.open_created(&name),
        None => {}
    }
}

/// The inner tabs, drawn as the header's view tabs; in Browse and extract, `browse_bar`'s rows; on Create, the running job's row and the other tab's result line; then the close
/// question. An open archive's file name is the heading on Browse; there is no generic "Archives" title.
fn bar(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>) {
    if let (Browse::Open(o), PageTab::Browse) = (&m.browse, m.tab) {
        ui.heading(o.file_name());
    } else {
        // The heading takes one automatic id; the tab row keeps its ids (and the focused tab its focus) without it.
        ui.skip_ahead_auto_ids(1);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (tab, text, name) in TABS {
            let on = m.tab == tab;
            let r = super::header::view_tab(ui, on, text, name);
            if r.clicked() && !on {
                *act = Some(Act::Tab(tab));
            }
        }
    });
    if m.tab == PageTab::Browse {
        browse_bar(ui, m, act);
    } else if !matches!(m.job, Job::Idle | Job::Created { .. }) && !m.asked() {
        fixed_row(ui, |ui| status(ui, m, act));
    }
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
            let keep = ui.button("Keep going");
            if keep.clicked() {
                *act = Some(Act::Resolve(false));
            }
            ui.data_mut(|d| d.insert_temp(close_stops_slot(), [Some(stop.id), Some(keep.id)]));
            // The prompt takes the keyboard when it comes up: Enter keeps going, never the question's default.
            let slot = egui::Id::unique("archives-close-focus");
            if ui.data(|d| d.get_temp::<bool>(slot)).is_none() {
                ui.data_mut(|d| d.insert_temp(slot, true));
                ui.memory_mut(|m| m.request_focus(keep.id));
            }
        });
    } else {
        ui.data_mut(|d| {
            d.remove_temp::<bool>(egui::Id::unique("archives-close-focus"));
            d.remove_temp::<[Option<egui::Id>; 2]>(close_stops_slot());
        });
    }
}

/// Where the window's close prompt leaves the ids of Stop and close and Keep going for `question_keys`.
fn close_stops_slot() -> egui::Id {
    egui::Id::unique("archives-close-stops")
}

/// Open archive… and the archive's path while one is opening or open, the Extract row once it is open, and the status
/// row. Before any archive is open (Note IN14) the page's block holds Open archive…, and the status row is drawn only
/// for a job that is still running or still shows a result.
fn browse_bar(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>) {
    let open = matches!(m.browse, Browse::Open(_));
    if open || matches!(m.browse, Browse::Opening(_)) {
        ui.horizontal(|ui| {
            // The accent while the archive is still opening: Open archive… is then the page's one action. It opens a
            // picker and takes Enter and Space like any button, so it needs no click-to-run hint.
            let button = if open {
                egui::Button::new(OPEN_BUTTON)
            } else {
                accent(ui, OPEN_BUTTON)
            };
            let off = m.picker.off();
            let r = ui.add_enabled(off.is_none(), button);
            ui.data_mut(|d| {
                d.get_temp_mut_or_default::<[Option<egui::Id>; 2]>(bypass_ids())[0] = Some(r.id)
            });
            if !open {
                super::accent_focus_ring(ui, &r);
            }
            if r.on_disabled_hover_text(off.unwrap_or_default()).clicked() {
                *act = Some(Act::Pick);
            }
            let path = match &m.browse {
                Browse::Opening(p) => p.as_path(),
                Browse::Open(o) => o.archive.path(),
                Browse::Empty | Browse::Failed { .. } => return,
            };
            let text = path.to_string_lossy();
            #[cfg(feature = "test-hooks")]
            let text = m
                .shown_archive_path
                .as_deref()
                .map_or(text, std::borrow::Cow::Borrowed);
            ui.add(egui::Label::new(text).truncate());
        });
        if open {
            extract_row(ui, m, act);
        }
    } else if matches!(m.job, Job::Idle) {
        return;
    }
    let row = fixed_row(ui, |ui| status(ui, m, act));
    if matches!(m.job, Job::Extracted { .. }) && m.details_open() {
        details_overlay(ui, m, row);
    }
}

/// Where `extract_row` leaves the Extract button's id for the table's Tab.
fn extract_stop() -> egui::Id {
    egui::Id::unique("archives-extract-stop")
}

/// Where `browse_bar` and `extract_row` leave the ids of Open archive… and the destination button, the two stops
/// either side of Extract's native place in the tab order.
fn bypass_ids() -> egui::Id {
    egui::Id::unique("archives-extract-bypass")
}

/// Extract also sits in egui's own order, between Open archive… and the destination, which would end the walk there.
/// Focus that a key brings from either of them moves on to the other side of it; a click and a screen reader's Focus
/// stay.
fn pass_extract_by(ui: &egui::Ui, extract: egui::Id) {
    let [open, dest] = ui
        .data(|d| d.get_temp::<[Option<egui::Id>; 2]>(bypass_ids()))
        .unwrap_or_default();
    let (gained, from_open, from_dest) = ui.memory(|m| {
        (
            m.has_focus(extract) && !m.had_focus_last_frame(extract),
            open.is_some_and(|o| m.had_focus_last_frame(o)),
            dest.is_some_and(|d| m.had_focus_last_frame(d)),
        )
    });
    let asked_for = ui.input(|i| {
        i.pointer.any_down()
            || i.pointer.any_released()
            || i.events.iter().any(|e| {
                matches!(e, egui::Event::AccessKitActionRequest(r)
                    if r.action == egui::accesskit::Action::Focus && r.target_node == extract.accesskit_id())
            })
    });
    if !gained || asked_for {
        return;
    }
    if let (true, Some(to)) = (from_open, dest) {
        ui.memory_mut(|m| m.request_focus(to));
    } else if let (true, Some(to)) = (from_dest, open) {
        ui.memory_mut(|m| m.request_focus(to));
    }
}

/// The one Extract button, "to", the destination button and the Open folder when done tick (Note IN8). The button's
/// text is the scope it writes; it is off, with the reason beside it, when no file is shown.
fn extract_row(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>) {
    let off = m.extract_problem();
    ui.horizontal_wrapped(|ui| {
        // The accent only with an archive open; before that Open archive… has it, and this one is off.
        let extract = if matches!(m.browse, Browse::Open(_)) {
            accent(ui, m.extract_label())
        } else {
            egui::Button::new(m.extract_label())
        };
        // egui lands a Shift+Tab a frame late and a Tab as the button registers: asked before and after, so the
        // ring is never painted on a stop the walk passes.
        if let Some(id) = ui
            .data(|d| d.get_temp::<Option<egui::Id>>(extract_stop()))
            .flatten()
            .filter(|_| off.is_none())
        {
            pass_extract_by(ui, id);
        }
        let r = ui.add_enabled(off.is_none(), extract);
        if off.is_none() {
            pass_extract_by(ui, r.id);
        }
        // The table's Tab goes to this button (the page draws it above the table), while it can take focus.
        // Updated in place: a fresh insert would box a value every frame.
        ui.data_mut(|d| {
            *d.get_temp_mut_or_default::<Option<egui::Id>>(extract_stop()) =
                off.is_none().then_some(r.id)
        });
        let r = match off {
            Some(why) => super::disabled_reason(r, why),
            None => r,
        };
        // Built on the click only: the scope is the page's state at that moment.
        if accent_write_click(ui, &r) {
            *act = m.extract_scope().map(Act::Extract);
        }
        // Labels that never wrap: a wrapped one takes an automatic id per row, and the ids after it (the destination's
        // focus) would move with the row width.
        if let Some(why) = m.extract_no_files() {
            ui.add(egui::Label::new(why).wrap_mode(egui::TextWrapMode::Extend));
        }
        if let Some(dest) = m.extract_dest_ref() {
            ui.add(egui::Label::new("to").wrap_mode(egui::TextWrapMode::Extend));
            let text = dest.to_string_lossy();
            let b = egui::Button::new(text.as_ref()).truncate();
            let off = m.picker.off();
            let r = ui.add_enabled(off.is_none(), b);
            ui.data_mut(|d| {
                d.get_temp_mut_or_default::<[Option<egui::Id>; 2]>(bypass_ids())[1] = Some(r.id)
            });
            r.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    off.is_none(),
                    format!("{DEST_NAME}{text}"),
                )
            });
            if r.on_disabled_hover_text(off.unwrap_or_default()).clicked() {
                *act = Some(Act::PickExtractDest);
            }
        }
        let mut when_done = m.open_when_done;
        if ui.checkbox(&mut when_done, OPEN_WHEN_DONE).changed() {
            *act = Some(Act::OpenWhenDone(when_done));
        }
    });
}
/// A row `interact_size.y` tall whatever it holds, so nothing under it moves when its content changes. Returns its rect.
fn fixed_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
    add(&mut row);
    rect
}

/// The status row (Note IN7): the archive's facts line while idle, the running job's bar with Cancel, or the result's
/// band; the other tab's result is a line and a way there.
fn status(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>) {
    match &m.job {
        Job::Idle => {
            if let (PageTab::Browse, Browse::Open(o)) = (m.tab, &m.browse) {
                egui::Sides::new().shrink_left().truncate().show(
                    ui,
                    |ui| facts_label(ui, o),
                    |ui| details_label(ui, o),
                );
            }
        }
        Job::Extracting { progress, pace, .. } => progress_row(
            ui,
            m,
            act,
            (progress, pace),
            "Extracting",
            "Stopping: the extract ends before its next batch of files.",
            STOPPING_HOVER,
        ),
        Job::Creating {
            question: Some(_), ..
        } => {
            if m.tab == PageTab::Browse && ui.button("Show the replacement question").clicked() {
                *act = Some(Act::Tab(PageTab::Create));
            }
        }
        Job::Creating {
            progress,
            pace,
            question: None,
            ..
        } => progress_row(
            ui,
            m,
            act,
            (progress, pace),
            "Creating",
            "Stopping: the create ends at its next file, or once it has put the archives in place.",
            CREATE_STOPPING_HOVER,
        ),
        // One band on screen: the other tab's result is a line and a way there.
        Job::Extracted { .. } if m.tab == PageTab::Create => other_result(
            ui,
            act,
            "The last extract's result is on the Browse and extract tab.",
            PageTab::Browse,
        ),
        // The archive's facts stay in view while a result waits on the other tab.
        Job::Created { .. } if m.tab == PageTab::Browse => match &m.browse {
            Browse::Open(o) => {
                egui::Sides::new().shrink_left().truncate().show(
                    ui,
                    |ui| facts_label(ui, o),
                    |ui| {
                        show_result_button(ui, act, PageTab::Create);
                        details_label(ui, o);
                    },
                );
            }
            _ => other_result(
                ui,
                act,
                "The last create's result is on the Create tab.",
                PageTab::Create,
            ),
        },
        Job::Extracted { .. } | Job::Created { .. } => band(ui, m, act),
    }
}

/// The result band: its mark, its headline, then Overwrite (an extract that offers rows), Open folder, the details
/// toggle and the dismiss x.
fn band(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>) {
    let (Some((mark, headline)), Some(dest)) = (m.result_headline(), result_dest(m)) else {
        return;
    };
    egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            mark_dot(ui, mark);
            ui.add(egui::Label::new(headline).truncate());
        },
        |ui| {
            let x = ui.button("x");
            x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, DISMISS_NAME));
            if x.clicked() {
                *act = Some(Act::CloseResult);
            }
            // An offer's details stay open while Overwrite can act.
            if let (Some(toggle), 0) = (m.details_toggle(), m.offered()) {
                let open = m.details_open();
                if disclosure(ui, toggle, open).clicked() {
                    *act = Some(Act::ToggleDetails);
                }
            }
            if m.dest_is_folder && ui.button("Open folder").clicked() {
                *act = Some(Act::OpenFolder(dest.to_path_buf()));
            }
            if let Some(caption) = m.overwrite_caption() {
                let r = ui.button(caption);
                if super::pointer_click(ui, &r) {
                    *act = Some(Act::Overwrite);
                }
            }
        },
    );
}

/// The name of the kept recovery report's x.
pub const DISMISS_REPORT_NAME: &str = "Dismiss the recovery report";

/// A recovery report that a later job took the result band from (ruling C12): its first line with a failed mark and
/// its x, then the whole report, which names where the old archives were kept.
fn kept_report(ui: &mut egui::Ui, text: &str, scroll: bool, act: &mut Option<Act>) {
    let top = ui.cursor().top();
    egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            mark_dot(ui, Mark::Failed);
            let first = text.lines().next().unwrap_or_default();
            ui.add(egui::Label::new(first).truncate());
        },
        |ui| {
            let x = ui.button("x");
            x.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, DISMISS_REPORT_NAME)
            });
            if x.clicked() {
                *act = Some(Act::DismissReport);
            }
        },
    );
    let r = ui.label(text);
    recovery_report_drawn(ui, &r, top, scroll);
}

/// Where the result's files went.
fn result_dest(m: &ArchivesModel) -> Option<&Path> {
    match &m.job {
        Job::Extracted { request, .. } => Some(&request.dest),
        Job::Created { options, .. } => Some(&options.dest),
        _ => None,
    }
}

/// The mark's colour: only the status module's.
pub fn mark_color(mark: Mark) -> egui::Color32 {
    match mark {
        Mark::Done => super::status::GREEN,
        Mark::Partial => super::status::AMBER,
        Mark::Failed => super::status::RED,
    }
}

/// A dot in the mark's colour; its accessible name carries the meaning, so colour is not the only carrier.
fn mark_dot(ui: &mut egui::Ui, mark: Mark) {
    let name = match mark {
        Mark::Done => "Result: done",
        Mark::Partial => "Result: done with problems",
        Mark::Failed => "Result: failed",
    };
    let size = egui::Vec2::splat(super::status::DOT_SIZE);
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().circle_filled(
        rect.center(),
        super::status::DOT_SIZE / 2.0,
        mark_color(mark),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, name));
}

/// An extract result's details under the status row, over the tree and the table: an overlay at most
/// `DETAILS_SHARE` of the window tall, scrolling inside.
fn details_overlay(ui: &egui::Ui, m: &ArchivesModel, row: egui::Rect) {
    let ctx = ui.ctx();
    egui::Area::new(ui.scope_id().with("archives-details"))
        .order(egui::Order::Foreground)
        .fixed_pos(row.left_bottom())
        .show(ctx, |ui| {
            let frame = egui::Frame::popup(ui.style());
            let margin = frame.total_margin().sum();
            let cap = ctx.content_rect().height() * DETAILS_SHARE - margin.y;
            frame.show(ui, |ui| {
                ui.set_width(row.width() - margin.x);
                ui.spacing_mut().scroll = crate::look::thin_scroll();
                extract_details(ui, m, cap);
            });
        });
}

/// What the overlay holds: the Overwrite reason and the offer's source and destination, the replaced count, then every
/// file the extract did not write, in a list drawn only where it is on screen; or a failure's whole text.
fn extract_details(ui: &mut egui::Ui, m: &ArchivesModel, cap: f32) {
    let Job::Extracted { result, .. } = &m.job else {
        return;
    };
    match result {
        Ok(_) => {}
        Err(text) => {
            egui::ScrollArea::vertical()
                .id_salt("archives-failure-text")
                .max_height(cap)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.colored_label(ui.visuals().error_fg_color, text.as_str());
                });
            return;
        }
    };
    // The lines above the list scroll with it when a short window cannot hold them and three rows.
    egui::ScrollArea::vertical()
        .id_salt("archives-extract-details")
        .max_height(cap)
        .auto_shrink([false, true])
        .show(ui, |ui| extract_report(ui, m, cap));
}

fn extract_report(ui: &mut egui::Ui, m: &ArchivesModel, cap: f32) {
    if m.extract_gate().is_some() {
        ui.label(OVERWRITE_FIRST);
    }
    for line in m.details_lines() {
        ui.add(egui::Label::new(line.as_str()).truncate());
    }
    let (heading, rows) = m.not_written_text();
    if rows.is_empty() {
        return;
    }
    ui.label(heading);
    let row_h = ui.text_style_height(&egui::TextStyle::Body);
    let room = (cap - ui.min_rect().height() - ui.spacing().item_spacing.y).max(3.0 * row_h);
    egui::ScrollArea::vertical()
        .id_salt("archives-not-written")
        .max_height(room)
        .auto_shrink([false, true])
        .show_rows(ui, row_h, rows.len(), |ui, range| {
            for row in &rows[range] {
                ui.add(egui::Label::new(row.as_str()).truncate());
            }
        });
}

/// A running job's bar text: `<verb>: starting…` before the first count, then `<verb> <done>/<total>` and ` · ETA
/// m:ss` while the pace has an estimate; the stopping line once it is stopping.
pub fn progress_text(
    verb: &str,
    progress: &Progress,
    pace: &Pace,
    now: Instant,
    stopping: Option<&str>,
) -> String {
    if let Some(line) = stopping {
        return line.to_owned();
    }
    // A count arrives only after a whole batch: none yet is not a stuck job.
    if progress.files_done == 0 {
        return format!("{verb}: starting…");
    }
    let (done, total) = (progress.files_done, progress.files_total);
    match pace.eta(done, total, now) {
        Some(eta) => format!("{verb} {done}/{total} · ETA {}", fmt_duration(eta)),
        None => format!("{verb} {done}/{total}"),
    }
}

/// A running job's bar, with its Cancel at the row's right end (off with `stopping_hover` once pressed).
fn progress_row(
    ui: &mut egui::Ui,
    m: &ArchivesModel,
    act: &mut Option<Act>,
    (progress, pace): (&Progress, &Pace),
    verb: &str,
    stopping_line: &str,
    stopping_hover: &str,
) {
    let stopping = m.job_stopping();
    let text = progress_text(
        verb,
        progress,
        pace,
        Instant::now(),
        stopping.then_some(stopping_line),
    );
    let fraction = if progress.files_total == 0 {
        0.0
    } else {
        progress.files_done as f32 / progress.files_total as f32
    };
    egui::Sides::new().shrink_left().show(
        ui,
        |ui| {
            ui.add(
                egui::ProgressBar::new(fraction)
                    .desired_width(ui.available_width())
                    .text(text),
            );
        },
        |ui| {
            let r = ui.add_enabled(!stopping, egui::Button::new("Cancel"));
            let r = if stopping {
                super::disabled_reason(r, stopping_hover)
            } else {
                r
            };
            if r.clicked() {
                *act = Some(Act::Cancel);
            }
        },
    );
}

/// The other tab's unclosed result: a line, and a button that shows that tab.
fn other_result(ui: &mut egui::Ui, act: &mut Option<Act>, line: &str, tab: PageTab) {
    egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            ui.add(egui::Label::new(line).truncate());
        },
        |ui| show_result_button(ui, act, tab),
    );
}

fn show_result_button(ui: &mut egui::Ui, act: &mut Option<Act>, tab: PageTab) {
    if ui.button("Show the result").clicked() {
        *act = Some(Act::Tab(tab));
    }
}

/// The open archive's facts line; hovering it shows the archive's full path.
fn facts_label(ui: &mut egui::Ui, o: &Opened) {
    ui.add(egui::Label::new(o.facts()).truncate())
        .on_hover_ui(|ui| {
            ui.label(o.archive.path().to_string_lossy());
        });
}

/// The **Details** control: hovering it shows the archive's flags.
fn details_label(ui: &mut egui::Ui, o: &Opened) {
    // Weak, as it only answers a hover (Note KF).
    ui.add(egui::Label::new(egui::RichText::new("Details").weak()).sense(egui::Sense::hover()))
        .on_hover_text(o.details());
}

/// The Create tab: its fields, the Create button and the last create's result, in one scroll area; the result's loose
/// rows are drawn only where they are on screen.
fn create_page(ui: &mut egui::Ui, m: &mut ArchivesModel, act: &mut Option<Act>) {
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    let (quiet, close) = (m.modal_above(), m.close_question);
    if let Job::Creating {
        question: Some(question),
        ..
    } = &m.job
    {
        question_panel(ui, question, act, quiet, close);
    }
    // The whole form is off while a question is up, its scroll area too: the wheel moves nothing under the panel.
    let asked = m.asked();
    ui.add_enabled_ui(!asked, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("archives-create")
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                if matches!(m.job, Job::Created { .. }) {
                    band(ui, m, act);
                }
                if let Some(text) = m.kept_report_apart() {
                    kept_report(ui, text, m.scroll_to_report, act);
                }
                let wide = is_wide(ui.available_width());
                // Edited out of the model, which keeps the check of the draft as it was at the frame's start.
                let mut d = std::mem::take(&mut m.create);
                create_columns(ui, m, &mut d, act, viewport, wide);
                m.create = d;
                if !wide {
                    created(ui, m, act, viewport, false);
                }
                m.scroll_to_report = false;
            });
    });
    if ui
        .data_mut(|d| d.remove_temp::<bool>(report_seen_slot()))
        .is_some()
    {
        m.report_drawn();
    }
}

/// Where `recovery_report_drawn` leaves that the report was on screen.
fn report_seen_slot() -> egui::Id {
    egui::Id::unique("archives-report-seen")
}

/// Called with the recovery report's text as drawn and the top of the row it starts with (its own when it has none):
/// scrolls there when a close asks, and notes whether the whole text is on screen, or a page of it when it is longer.
fn recovery_report_drawn(ui: &egui::Ui, r: &egui::Response, top: f32, scroll: bool) {
    if scroll {
        ui.scroll_to_rect_animation(
            r.rect.with_min_y(top),
            Some(egui::Align::Min),
            egui::style::ScrollAnimation::none(),
        );
    }
    let page = (ui.clip_rect().height() - (r.rect.top() - top)).max(ui.spacing().interact_size.y);
    let shown = ui.clip_rect().intersect(r.rect).height();
    // egui's scroll rounds to a pixel (the 1.0), and leaves the item spacing above a text longer than the page.
    let wanted = r.rect.height().min(page - ui.spacing().item_spacing.y);
    if shown + 1.0 >= wanted {
        ui.data_mut(|d| d.insert_temp(report_seen_slot(), true));
    }
}

/// The one way to decline the replace question; Escape does the same.
pub const DONT_REPLACE: &str = "Don't replace";
/// Why Replace is off while a row's time could not be read.
const REPLACE_NEEDS_TIME: &str = "Replace needs every archive's date and time to show.";

/// Where the question's two buttons leave their ids for `question_keys`: Replace (while it is on) and Don't replace.
fn question_stops_slot() -> egui::Id {
    egui::Id::unique("archives-question-stops")
}

/// Tab inside the replace question, read before the bar and the form register their controls: a control that holds
/// the focus queues the move to its neighbour when it registers, and a request made after that leaves the queued move
/// standing for the next pass. The app calls it before the shared header registers too. With a modal layer open
/// neither the question nor the close prompt reads a key; with the close prompt up its two buttons own Tab (review
/// B-02) and the question reads none. A Tab on the pass a prompt or question lands is claimed before its buttons have
/// ids, so a focused header tab cannot queue its neighbour (review T23-R2-01).
pub fn question_keys(ctx: &egui::Context, m: &ArchivesModel) {
    if m.modal_above() {
        return;
    }
    let slot = if m.close_question {
        close_stops_slot()
    } else if m.tab == PageTab::Create && m.asked() {
        question_stops_slot()
    } else {
        return;
    };
    let [first, last] = ctx
        .data(|d| d.get_temp::<[Option<egui::Id>; 2]>(slot))
        .unwrap_or_default();
    question_tabs(ctx, first, last);
}

/// The replace question (IL9, Note IN19): the destination folder, a row for each archive and the two answers, above the
/// form, which stays below it dimmed and off while the job waits. Don't replace takes the focus when each question
/// comes up, answers on Enter, and on Escape while one of the two buttons holds the focus (or held it on the pass
/// before, which Escape's own focus loss hides); Tab never leaves the two buttons. While a modal layer is open
/// (`quiet`) or the window's close prompt is up (`close`), the panel reads no key and takes no focus, and with the
/// close prompt up its buttons are off, so the prompt has the keyboard; the focus comes back to Don't replace when that
/// prompt is answered.
fn question_panel(
    ui: &mut egui::Ui,
    q: &Question,
    act: &mut Option<Act>,
    quiet: bool,
    close: bool,
) {
    let focused_for = egui::Id::unique("archives-question-focus");
    let owed_slot = egui::Id::unique("archives-question-focus-owed");
    let held_slot = egui::Id::unique("archives-question-held");
    let close_slot = egui::Id::unique("archives-question-close");
    let live = !quiet && !close;
    let was_close = ui.data(|d| d.get_temp::<bool>(close_slot)).unwrap_or(false);
    if was_close != close {
        ui.data_mut(|d| d.insert_temp(close_slot, close));
        if was_close {
            ui.data_mut(|d| d.insert_temp(owed_slot, true));
        }
    }
    // Escape clears the focus before the pass runs, so the buttons' focus on the pass before counts, but only for this
    // question: a new one that lands on an Escape frame has not been seen.
    let held_before = ui
        .data(|d| d.get_temp::<(u64, bool)>(held_slot))
        .is_some_and(|(serial, held)| held && serial == q.serial);
    let mut holds_focus = false;
    ui.add_enabled_ui(!close, |ui| {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(q.headline.as_str()).strong());
            question_rows(ui, q);
            ui.horizontal(|ui| {
                // The one accent action, outlined red like Stop and close: it replaces files.
                let replace = ui.add_enabled(
                    q.can_replace,
                    accent(ui, q.replace_caption.as_str())
                        .stroke(egui::Stroke::new(1.5, super::status::RED)),
                );
                let replace = if q.can_replace {
                    replace
                } else {
                    super::disabled_reason(replace, REPLACE_NEEDS_TIME)
                };
                if live && accent_write_click(ui, &replace) {
                    *act = Some(Act::AnswerReplace(true));
                }
                let no = ui.button(DONT_REPLACE);
                // Under a modal layer (a native picker included) a key reaches a focused button as a click.
                if live && no.clicked() {
                    *act = Some(Act::AnswerReplace(false));
                }
                // Sampled before the default focus below, which would otherwise answer for the user's.
                holds_focus = no.has_focus() || (q.can_replace && replace.has_focus());
                // Under a modal layer or the close prompt the focus is not ours to take, and the claim on it
                // (a new question, the prompt answered) waits for the first pass that is.
                if live {
                    let take = ui.data_mut(|d| {
                        let last = d.get_temp::<u64>(focused_for);
                        d.insert_temp(focused_for, q.serial);
                        let owed = d.remove_temp::<bool>(owed_slot).unwrap_or(false);
                        last != Some(q.serial) || owed
                    });
                    if take {
                        ui.memory_mut(|m| m.request_focus(no.id));
                    }
                }
                let held = no.has_focus() || (q.can_replace && replace.has_focus());
                ui.data_mut(|d| {
                    *d.get_temp_mut_or_default::<[Option<egui::Id>; 2]>(question_stops_slot()) =
                        [q.can_replace.then_some(replace.id), Some(no.id)];
                    d.insert_temp(held_slot, (q.serial, held));
                });
            });
        });
    });
    if live
        && (held_before || holds_focus)
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        *act = Some(Act::AnswerReplace(false));
    }
}

/// What a row's measured height depends on besides the question, its width and its font: the display scale, the row
/// gap, the font's own row height and widest glyph.
type RowGeometry = [u64; 4];

/// The rows' tops for one question at one width and font (the last entry is the total) and each row's text for the
/// accessibility tree, laid out once. A fallback font can change a wrapped row while the geometry stays.
struct QuestionLayout {
    key: (u64, i32, egui::FontId, RowGeometry),
    fonts: egui::FontDefinitions,
    tops: Vec<f32>,
    texts: Vec<String>,
}

/// Whether nothing set other fonts since `kept` was cloned: what a clone shares can't be freed and its place used again.
fn same_fonts(kept: &egui::FontDefinitions, now: &egui::FontDefinitions) -> bool {
    let (a, b) = (&kept.font_data, &now.font_data);
    let same =
        |(a, b): ((&String, _), (&String, _))| a.0 == b.0 && std::sync::Arc::ptr_eq(a.1, b.1);
    kept.families == now.families && a.len() == b.len() && a.iter().zip(b).all(same)
}

/// One row as a single label: name, size and date, fate and reason, with a foreign reason in the warning colour and
/// each peer record that also lists the archive on a line of its own.
fn question_job(
    row: &QuestionRow,
    font: &egui::FontId,
    [text, weak, warn]: [egui::Color32; 3],
    width: f32,
) -> egui::text::LayoutJob {
    let format = |color| egui::TextFormat::simple(font.clone(), color);
    let mut job = egui::text::LayoutJob::default();
    for (part, color) in [
        (row.name.as_str(), text),
        (" · ", weak),
        (row.facts.as_str(), weak),
        (" · ", weak),
        (row.fate, text),
        (" · ", weak),
        (row.reason.as_str(), if row.foreign { warn } else { weak }),
    ] {
        job.append(part, 0.0, format(color));
    }
    for peer in &row.peers {
        job.append("\n", 0.0, format(weak));
        job.append(peer, 0.0, format(weak));
    }
    job.wrap.max_width = width;
    job
}

/// The rows of the question in a list. Their heights are measured once per question, width, font and geometry, and only
/// the rows that meet the viewport are laid out and painted. Every row, painted or not, is a widget under an id of its
/// own row number, so the accessibility tree lists every archive and a row keeps its id as the list scrolls.
fn question_rows(ui: &mut egui::Ui, q: &Question) {
    let height = ui.ctx().content_rect().height() * super::dialogs::DIALOG_LIST_SHARE;
    egui::ScrollArea::vertical()
        .id_salt("archive-replacement-rows")
        .max_height(height)
        .auto_shrink([false, true])
        .show_viewport(ui, |ui, viewport| {
            let gap = ui.spacing().item_spacing.y;
            let width = ui.available_width();
            let font = egui::TextStyle::Body.resolve(ui.style());
            let colors = [
                ui.visuals().text_color(),
                ui.visuals().weak_text_color(),
                ui.visuals().warn_fg_color,
            ];
            let [row_height, glyph] = ui.fonts_mut(|f| {
                [
                    f.row_height(&font).to_bits() as u64,
                    f.glyph_width(&font, 'W').to_bits() as u64,
                ]
            });
            let geometry = [
                ui.ctx().pixels_per_point().to_bits() as u64,
                gap.to_bits() as u64,
                row_height,
                glyph,
            ];
            let key = (q.serial, width.round() as i32, font.clone(), geometry);
            let slot = egui::Id::unique("archives-question-layout");
            let kept: Option<std::sync::Arc<QuestionLayout>> = ui.data(|d| d.get_temp(slot));
            let layout = match kept {
                Some(k) if k.key == key && ui.fonts(|f| same_fonts(&k.fonts, f.definitions())) => k,
                _ => {
                    let mut tops = Vec::with_capacity(q.rows.len() + 1);
                    let mut texts = Vec::with_capacity(q.rows.len());
                    let mut y = 0.0;
                    for row in &q.rows {
                        tops.push(y);
                        let galley = ui
                            .painter()
                            .layout_job(question_job(row, &font, colors, width));
                        texts.push(galley.text().to_owned());
                        y += galley.size().y + gap;
                    }
                    tops.push(y);
                    let built = std::sync::Arc::new(QuestionLayout {
                        key,
                        fonts: ui.fonts(|f| f.definitions().clone()),
                        tops,
                        texts,
                    });
                    ui.data_mut(|d| d.insert_temp(slot, built.clone()));
                    built
                }
            };
            let n = q.rows.len();
            let first = layout
                .tops
                .partition_point(|&t| t <= viewport.min.y)
                .saturating_sub(1)
                .min(n);
            let last = layout.tops.partition_point(|&t| t < viewport.max.y).min(n);
            let (_, content) = ui.allocate_space(egui::vec2(width, layout.tops[n]));
            let enabled = ui.is_enabled();
            // Like a label's: the text can be selected and copied, and the drag does not take the Tab focus.
            let mut select = egui::Sense::click_and_drag();
            select -= egui::Sense::FOCUSABLE;
            for i in 0..n {
                let rect = egui::Rect::from_min_size(
                    content.min + egui::vec2(0.0, layout.tops[i]),
                    egui::vec2(width, layout.tops[i + 1] - layout.tops[i] - gap),
                );
                let painted = (first..last).contains(&i);
                let sense = if painted {
                    select
                } else {
                    egui::Sense::hover()
                };
                let response = ui.interact(rect, ui.scope_id().with(i), sense);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Label, enabled, layout.texts[i].as_str())
                });
                if painted {
                    let galley = ui
                        .painter()
                        .layout_job(question_job(&q.rows[i], &font, colors, width));
                    egui::text_selection::LabelSelectionState::label_text_selection(
                        ui,
                        &response,
                        rect.min,
                        galley,
                        colors[0],
                        egui::Stroke::NONE,
                    );
                }
            }
        });
}

/// Tab and Shift+Tab move between Replace (while it is on) and Don't replace and stop there. It runs before the
/// buttons are drawn and clears the move egui read from the key, so neither a fresh focus record nor a Tab on every
/// frame in a row can carry the focus out. A Tab with neither button focused (after a click elsewhere) lands on one.
fn question_tabs(ctx: &egui::Context, replace: Option<egui::Id>, no: Option<egui::Id>) {
    use egui::{Key, Modifiers as M};
    // Shift first: a pattern without Shift also matches the key pressed with it.
    let back = ctx.input_mut(|i| i.consume_key(M::SHIFT, Key::Tab));
    if !back && !ctx.input_mut(|i| i.consume_key(M::NONE, Key::Tab)) {
        return;
    }
    let Some(no) = no else {
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        return;
    };
    let to = ctx.memory(|m| {
        if m.has_focus(no) {
            replace.unwrap_or(no)
        } else if replace.is_some_and(|r| m.has_focus(r)) {
            no
        } else if back {
            replace.unwrap_or(no)
        } else {
            no
        }
    });
    ctx.memory_mut(|m| {
        m.move_focus(egui::FocusDirection::None);
        m.request_focus(to);
    });
}

fn is_wide(width: f32) -> bool {
    width >= WIDE_AT
}

/// The form, and when `wide` a second column beside it. The form sits under the same two ancestor uis at every width:
/// its widgets' automatic ids come from them, so crossing the threshold must not change them (the focused Name keeps
/// its focus).
fn create_columns(
    ui: &mut egui::Ui,
    m: &ArchivesModel,
    d: &mut CreateDraft,
    act: &mut Option<Act>,
    viewport: egui::Rect,
    wide: bool,
) {
    let content_top = ui.max_rect().top();
    ui.horizontal_top(|ui| {
        let form_width = if wide {
            FORM_WIDTH
        } else {
            ui.available_width()
        };
        ui.allocate_ui_with_layout(
            egui::vec2(form_width, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(form_width);
                create_form(ui, m, d, act, wide);
            },
        );
        if !wide {
            return;
        }
        ui.add_space(COLUMN_GAP);
        let width = (ui.available_width() - ROW_MARGIN).max(0.0);
        ui.allocate_ui_with_layout(
            egui::vec2(width, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(width);
                if matches!(m.job, Job::Created { .. }) && m.details_open() {
                    // `loose_rows` measures from the top of the ui it is given; the viewport is the page's.
                    let shift = egui::vec2(0.0, content_top - ui.max_rect().top());
                    created(ui, m, act, viewport.translate(shift), true);
                } else {
                    will_write_column(ui, m, d);
                }
            },
        );
    });
}

/// What the form will write, from its Name and Destination; the plugin line only while the loader tick asks for it.
fn will_write_column(ui: &mut egui::Ui, m: &ArchivesModel, d: &CreateDraft) {
    ui.label(egui::RichText::new(WILL_WRITE).strong());
    let Some(w) = m.will_write_for(d) else {
        ui.skip_ahead_auto_ids(2);
        return;
    };
    ui.add(egui::Label::new(w.archive.as_str()).wrap());
    if d.loader_plugin {
        ui.add(egui::Label::new(w.plugin.as_str()).wrap());
    } else {
        ui.skip_ahead_auto_ids(1);
    }
    ui.add(egui::Label::new(w.more.as_str()).wrap());
}

/// Each field is on unless a job runs, so a picker answer always has a draft to land in. In the wide layout (`wide`)
/// the output line is not drawn: the second column says it in full.
fn create_form(
    ui: &mut egui::Ui,
    m: &ArchivesModel,
    d: &mut CreateDraft,
    act: &mut Option<Act>,
    wide: bool,
) {
    let warn = ui.visuals().warn_fg_color;
    let off = m.picker.off();
    let not_chosen = Path::new(NOT_CHOSEN);
    ui.add_enabled_ui(form_on(ui, m), |ui| {
        ui.set_max_width(ui.available_width().min(FORM_WIDTH));
        ui.label(egui::RichText::new("Mod folder").strong());
        let input = d.input.as_deref().unwrap_or(not_chosen);
        if path_row(ui, None, "Folder", input, "Choose the folder to pack", off) {
            *act = Some(Act::PickInput);
        }
        quiet(ui, FOLDER_HINT);
        if m.project_export_link().is_some() {
            if ui
                .add_enabled(off.is_none(), egui::Link::new(USE_EXPORT))
                .clicked()
            {
                *act = Some(Act::UseExport);
            }
        } else {
            // The link takes one automatic id; the fields after it keep theirs (and their focus) when it comes and goes.
            ui.skip_ahead_auto_ids(1);
        }
        if let Some(note) = m.kept_note(d) {
            ui.colored_label(warn, note);
        }
        // Left by the rule box of a pass of this frame that was discarded: a text edit that changed no accepted rule
        // leaves the survey key as it was, so only this tells that the sentences were drawn before the edit. egui may
        // discard more than once, so it holds for every pass of the frame and no longer.
        let frame = ui.ctx().cumulative_frame_nr();
        let edited =
            ui.data(|data| data.get_temp::<u64>(egui::Id::unique(OUTCOME_HIDDEN))) == Some(frame);
        if edited {
            ui.ctx().request_repaint();
        }
        let (folder_line, left_out_line) = if edited {
            (None, None)
        } else {
            m.outcome_text(d)
        };
        match folder_line {
            Some(row) => {
                let color = if row.warn { warn } else { quiet_color(ui) };
                ui.label(egui::RichText::new(row.text.as_str()).color(color));
            }
            // Each sentence's label takes one auto id when it is there, so the fields after it keep theirs (and their
            // focus) when it comes and goes.
            None => ui.skip_ahead_auto_ids(1),
        }
        ui.add_space(ui.spacing().item_spacing.y);
        ui.label(egui::RichText::new("Output").strong());
        ui.horizontal(|ui| {
            let l = field_label(ui, "Name", LABEL_COLUMN);
            crate::look::text_box(
                ui,
                egui::TextEdit::singleline(&mut d.name)
                    .margin(crate::look::TEXT_EDIT_MARGIN)
                    .hint_text("the archive name")
                    .desired_width(260.0),
            )
            .labelled_by(l.id);
        });
        // An empty name before any folder is chosen is not news.
        if let Some(e) = m
            .name_error()
            .filter(|_| d.input.is_some() || !d.name.is_empty())
        {
            ui.colored_label(warn, e);
        }
        let dest = d.dest.as_deref().unwrap_or(not_chosen);
        let dest_row = path_row(
            ui,
            Some("Destination"),
            "Destination",
            dest,
            "Choose where the archives go",
            off,
        );
        if dest_row {
            *act = Some(Act::PickDest);
        }
        if let Some(tick) = m.loader_tick_for(d) {
            ui.checkbox(&mut d.loader_plugin, tick.as_ref());
        }
        if !wide {
            if let Some(line) = m.output_line_for(d) {
                quiet(ui, line.as_ref());
            }
        }
        if let Some(note) = m.spelling_note_for(d) {
            quiet(ui, note);
        }
        match left_out_line {
            Some(line) => {
                ui.label(egui::RichText::new(line).color(quiet_color(ui)));
            }
            None => ui.skip_ahead_auto_ids(1),
        }
    });
    create_button(ui, m, d, act);
    ui.add_enabled_ui(form_on(ui, m), |ui| {
        ui.set_max_width(ui.available_width().min(FORM_WIDTH));
        options(ui, m, d, act);
    });
}

fn create_button(ui: &mut egui::Ui, m: &ArchivesModel, d: &CreateDraft, act: &mut Option<Act>) {
    let off = m.create_off_for(d);
    ui.scope(|ui| {
        ui.set_max_width(ui.available_width().min(FORM_WIDTH));
        egui::Sides::new().height(super::accent_height(ui)).show(
            ui,
            |_| {},
            |ui| {
                let r = ui.add_enabled(off.is_none(), accent(ui, CREATE_BUTTON));
                let r = match off {
                    Some(why) => super::disabled_reason(r, why),
                    None => r,
                };
                // Note FC5: a pointer or AccessKit click only, never Enter or Space (which show the hint).
                if accent_write_click(ui, &r) {
                    *act = Some(Act::Create);
                }
                if m.create_checking() {
                    if ui.button("Cancel").clicked() {
                        *act = Some(Act::CancelCheck);
                    }
                    ui.label(crate::model::archives::CHECKING);
                }
            },
        );
    });
}

/// Folded, the summary line, and the first error that a folded field would otherwise hide.
fn options(ui: &mut egui::Ui, m: &ArchivesModel, d: &mut CreateDraft, act: &mut Option<Act>) {
    let warn = ui.visuals().warn_fg_color;
    let open = m.options_open;
    ui.horizontal(|ui| {
        if disclosure(ui, OPTIONS_NAME, open).clicked() {
            *act = Some(Act::ToggleOptions);
        }
        if !open {
            quiet(ui, m.options_summary());
        }
    });
    if !open {
        let hidden = m
            .size_error()
            .or_else(|| m.exclude_error())
            .or_else(|| m.except_error());
        if let Some(e) = hidden {
            ui.colored_label(warn, e);
        }
        return;
    }
    ui.horizontal(|ui| {
        let l = field_label(ui, SIZE_LABEL, LABEL_COLUMN);
        crate::look::text_box(
            ui,
            egui::TextEdit::singleline(&mut d.max_size_text)
                .margin(crate::look::TEXT_EDIT_MARGIN)
                .desired_width(64.0),
        )
        .labelled_by(l.id)
        .on_hover_text(SIZE_HOVER);
        ui.label("GiB");
    });
    // The line is always there, so a message does not push the controls below it down.
    ui.colored_label(warn, m.size_error().unwrap_or_default());
    ui.horizontal(|ui| {
        field_label(ui, "Compression", LABEL_COLUMN);
        ui.radio_value(&mut d.mode, Mode::Lz4, "LZ4");
        ui.radio_value(&mut d.mode, Mode::Stored, "Not compressed");
    });
    if d.mode == Mode::Lz4 {
        quiet(ui, STORED_LINE);
    }
    rule_boxes(ui, m, d);
    exclude_files(ui, m, d, act);
}

/// A toggle for a section or a result's details: an open one has an outline. Not `selectable`, whose fill is the
/// accent the page's one action holds, so the selected class is cleared (it still names the state to AccessKit).
fn disclosure(ui: &mut egui::Ui, text: &str, open: bool) -> egui::Response {
    let mut b = egui::Button::new(text).selected(open);
    egui::class::HasClasses::set_class(&mut b, egui::Button::CLASS_SELECTED, false);
    if open {
        b = b.stroke(egui::Stroke::new(1.0, ui.visuals().selection.stroke.color));
    }
    ui.add(b)
}

/// A field's label in a cell `width` wide; a longer text wraps, so every value starts at one x.
fn field_label(ui: &mut egui::Ui, text: &str, width: f32) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(width, ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(width);
            ui.add(egui::Label::new(text).wrap())
        },
    )
    .inner
}

/// A path row: the path is cut in the middle only as far as the room left by `Sides` needs, its whole text is on hover
/// and in its accessible name.
fn path_row(
    ui: &mut egui::Ui,
    label: Option<&str>,
    what: &str,
    path: &Path,
    choose: &str,
    off: Option<&str>,
) -> bool {
    let full = path.display().to_string();
    let id = ui.scope_id().with(what);
    let (_, clicked) = egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            if let Some(label) = label {
                field_label(ui, label, LABEL_COLUMN);
            }
            let shown = fit_path(ui, id, &full, ui.available_width());
            let r = ui.add(egui::Label::new(shown.as_ref()).truncate());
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

/// The most characters of `full` that `elide_middle` can keep while `too_wide` still says the result fits: all of
/// them (`Some(total)`) when `full` fits, `Some(0)` when only the ellipsis does, `None` when not even that does. Each
/// step halves `over - fits`, so it ends for every length.
fn fit_chars(full: &str, too_wide: impl Fn(&str) -> bool) -> Option<usize> {
    let total = full.chars().count();
    if total == 0 || !too_wide(full) {
        return Some(total);
    }
    if too_wide("…") {
        return None;
    }
    let (mut fits, mut over) = (0, total);
    while over - fits > 1 {
        let mid = (fits + over) / 2;
        if too_wide(&super::header::elide_middle(full, mid)) {
            over = mid;
        } else {
            fits = mid;
        }
    }
    Some(fits)
}

/// `full` cut in the middle (`header::elide_middle`) to fit `room`. The count is kept for the path, width and body font
/// it was measured for, so a steady frame lays out no text.
fn fit_path<'a>(
    ui: &egui::Ui,
    id: egui::Id,
    full: &'a str,
    room: f32,
) -> std::borrow::Cow<'a, str> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut hasher = DefaultHasher::new();
    full.hash(&mut hasher);
    font.hash(&mut hasher);
    let key = (hasher.finish(), room.floor() as i32);
    let cached = ui.data(|d| d.get_temp::<((u64, i32), Option<usize>)>(id));
    let chars = match cached {
        Some((k, chars)) if k == key => chars,
        _ => {
            let chars = fit_chars(full, |s| is_cut(ui, s, egui::TextStyle::Body, room));
            ui.data_mut(|d| d.insert_temp(id, (key, chars)));
            chars
        }
    };
    fitted(full, chars)
}

/// `full` as `fit_chars` says it is shown; nothing when not even the ellipsis fits.
fn fitted(full: &str, chars: Option<usize>) -> std::borrow::Cow<'_, str> {
    match chars {
        None => std::borrow::Cow::Borrowed(""),
        Some(n) if n >= full.chars().count() => std::borrow::Cow::Borrowed(full),
        Some(n) => std::borrow::Cow::Owned(super::header::elide_middle(full, n)),
    }
}

/// The frame-data slot that carries a rule-box edit across the discarded passes of its frame (see `create_form`).
const OUTCOME_HIDDEN: &str = "archives-outcome-hidden";

/// A box's rows are its text's only once `refresh_check` has caught up with an edit.
fn rule_boxes(ui: &mut egui::Ui, m: &ArchivesModel, d: &mut CreateDraft) {
    let warn = ui.visuals().warn_fg_color;
    let gap = ui.spacing().item_spacing.x;
    // Rule 3.7: the two boxes leave a margin, so they never fill the row exactly.
    let width = ((ui.available_width() - gap - ROW_MARGIN) / 2.0).max(120.0);
    let tall = ui.text_style_height(&egui::TextStyle::Body) * 4.0
        + crate::look::TEXT_EDIT_MARGIN.sum().y
        + 4.0;
    let boxes = [
        (
            "Leave out (one pattern per line)",
            EXCLUDE_NAME,
            &mut d.exclude_text,
            &mut d.exclude_edited,
            RuleKind::Exclude,
        ),
        (
            "But still pack",
            EXCEPT_NAME,
            &mut d.except_text,
            &mut d.except_edited,
            RuleKind::Except,
        ),
    ];
    // The still-pack count is of the files a leave-out pattern matched, so it needs both texts' rows.
    let exclude_current = std::cell::Cell::new(true);
    ui.horizontal_top(|ui| {
        for (title, name, text, edited, kind) in boxes {
            ui.allocate_ui_with_layout(
                egui::vec2(width, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(width);
                    ui.label(title);
                    egui::ScrollArea::vertical()
                        .id_salt(name)
                        .max_height(tall)
                        .show(ui, |ui| {
                            let r = crate::look::text_box(
                                ui,
                                egui::TextEdit::multiline(text)
                                    .margin(crate::look::TEXT_EDIT_MARGIN)
                                    .desired_rows(4)
                                    .desired_width(f32::INFINITY),
                            );
                            // Latched until a save takes it: a discarded pass of this frame, and every later frame,
                            // draws the box with no change (Note IQ7).
                            *edited |= super::name_input(r, name).changed();
                        });
                    // The rows are the old text's until `refresh_check` runs on the next frame.
                    let current = m.rows_current(kind, text);
                    if kind == RuleKind::Exclude {
                        exclude_current.set(current);
                    }
                    if current && exclude_current.get() {
                        for row in m.rule_rows(kind) {
                            rule_row(ui, row, warn);
                        }
                    } else {
                        ui.ctx().request_repaint();
                    }
                },
            );
        }
    });
    // The sentences above the boxes were drawn before this edit, from the old rules: draw the frame again once
    // `refresh_check` has caught up, when they are not shown (Note IN17).
    if !(m.rows_current(RuleKind::Exclude, &d.exclude_text)
        && m.rows_current(RuleKind::Except, &d.except_text))
    {
        ui.ctx().request_discard("a rule box was edited");
        let frame = ui.ctx().cumulative_frame_nr();
        ui.data_mut(|data| data.insert_temp(egui::Id::unique(OUTCOME_HIDDEN), frame));
    }
    quiet(ui, RULE_EXAMPLES);
}

/// A rule row or the count's status: a warning in the warning colour (the words say it too), the rest weak.
fn rule_row(ui: &mut egui::Ui, row: &RuleRow, warn: egui::Color32) {
    if row.warn {
        ui.colored_label(warn, row.text.as_str());
    } else {
        quiet(ui, row.text.as_str());
    }
}

/// The files picked for this run only (they are never saved), apart from the patterns.
fn exclude_files(ui: &mut egui::Ui, m: &ArchivesModel, d: &CreateDraft, act: &mut Option<Act>) {
    ui.label(egui::RichText::new("Left out this run").small());
    let off = if d.input.is_none() {
        Some(NO_INPUT)
    } else {
        m.picker.off()
    };
    let r = ui.add_enabled(off.is_none(), egui::Button::new(EXCLUDE_FILE));
    let r = match off {
        Some(why) => super::disabled_reason(r, why),
        None => r,
    };
    if r.clicked() {
        *act = Some(Act::PickExclude);
    }
    for (i, key) in d.exclude_files.iter().enumerate() {
        ui.horizontal(|ui| {
            let r = super::name_input(ui.button("×"), &format!("Stop leaving out {key}"));
            if r.clicked() {
                *act = Some(Act::Remove(i));
            }
            ui.add(egui::Label::new(key.as_str()).truncate());
        });
        if m.excepted(i) {
            quiet(ui, EXCEPTED);
        }
    }
    if let Some(note) = &m.exclude_note {
        ui.colored_label(ui.visuals().warn_fg_color, note.as_str());
    }
}

fn archive_rows(ui: &mut egui::Ui, rows: &[String]) {
    let height = ui.ctx().content_rect().height() * super::dialogs::DIALOG_LIST_SHARE;
    let row_height = ui.text_style_height(&egui::TextStyle::Body);
    egui::ScrollArea::vertical()
        .id_salt("archive-replacement-rows")
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, true])
        .show_rows(ui, row_height, rows.len(), |ui, range| {
            for row in &rows[range] {
                ui.add(egui::Label::new(row.as_str()).truncate());
            }
        });
}

/// The last create's result while its details are open, under the form or (`wide`) in the second column.
fn created(
    ui: &mut egui::Ui,
    m: &ArchivesModel,
    act: &mut Option<Act>,
    viewport: egui::Rect,
    wide: bool,
) {
    let Job::Created { result, .. } = &m.job else {
        return;
    };
    if !m.details_open() {
        return;
    }
    if !wide {
        ui.separator();
    }
    let error = ui.visuals().error_fg_color;
    let warn = ui.visuals().warn_fg_color;
    let mut loose = &[][..];
    match result {
        Ok(r) => {
            let p = &r.pack;
            if wide {
                for w in m.warning_rows() {
                    ui.colored_label(warn, w.as_str());
                }
            }
            for (a, text) in p.archives.iter().zip(m.created_rows()) {
                if wide {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(text.as_str()).wrap());
                        open_created(ui, &a.file_name, act);
                    });
                } else {
                    ui.horizontal(|ui| {
                        open_created(ui, &a.file_name, act);
                        ui.add(egui::Label::new(text.as_str()).truncate());
                    });
                }
            }
            for row in m.wrote_rows() {
                ui.label(row.as_str());
            }
            if let Some(summary) = m.replaced_summary.as_deref() {
                ui.label(summary);
            }
            for row in m.removed_rows() {
                ui.label(row.as_str());
            }
            if let Some(line) = m.saving_row() {
                ui.label(line);
            }
            if !wide {
                for w in m.warning_rows() {
                    ui.colored_label(warn, w.as_str());
                }
            }
            loose = &p.loose;
        }
        Err(CreateFailure::Foreign(_)) => {
            archive_rows(ui, m.foreign_rows());
            ui.label(MOVE_THEM);
        }
        Err(CreateFailure::Declined(_)) => archive_rows(ui, m.foreign_rows()),
        Err(CreateFailure::Cancelled) => {}
        // The headline holds the first line; the whole text is here.
        Err(CreateFailure::Moved(message)) => {
            let r = ui.colored_label(error, message.as_str());
            recovery_report_drawn(ui, &r, r.rect.top(), m.scroll_to_report);
        }
        Err(CreateFailure::NothingToPack {
            message, loose: l, ..
        }) => {
            if message.lines().nth(1).is_some() {
                ui.colored_label(error, message.as_str());
            }
            for w in m.warning_rows() {
                ui.colored_label(warn, w.as_str());
            }
            loose = l;
        }
        Err(CreateFailure::Other { message }) => {
            if message.lines().nth(1).is_some() {
                ui.colored_label(error, message.as_str());
            }
        }
    }
    let failed_empty = result.is_err() && loose.is_empty();
    if !failed_empty {
        loose_rows(ui, loose, viewport);
    }
}

fn open_created(ui: &mut egui::Ui, file_name: &str, act: &mut Option<Act>) {
    let b = ui.button("Open");
    // Rule 8.4: each Open names its archive.
    b.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Open {file_name}"))
    });
    if b.clicked() {
        *act = Some(Act::OpenCreated(file_name.to_owned()));
    }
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
                    if ui
                        .add(egui::Button::selectable(on, o.all_text.as_str()))
                        .clicked()
                    {
                        *act = Some(Act::Folder(None));
                    }
                    continue;
                };
                let on = o.folder == Some(r - 1);
                ui.horizontal(|ui| {
                    ui.add_space(INDENT * f.depth as f32);
                    let b = ui.add(egui::Button::selectable(on, f.text.as_str()));
                    // Rule 8.1: the label is the last part; the name is the whole path, so two `a` folders differ.
                    b.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, true, on, f.name.as_str())
                    });
                    if b.clicked() {
                        *act = Some(Act::Folder(Some(r - 1)));
                    }
                });
            }
        });
}

/// The part of `folder` below the selected tree folder; empty for a file directly in it. With none selected the stored
/// folder as it is, whatever it starts with. A tree path and the folders below it are cut at the same byte offsets
/// (`game_path` keeps them), and only the one separator after the prefix goes.
fn below_selection<'a>(o: &Opened, folder: &'a str) -> &'a str {
    let Some(f) = o.folder else {
        return folder;
    };
    let rest = folder.get(o.tree[f].path.len()..).unwrap_or("");
    rest.strip_prefix(['\\', '/']).unwrap_or(rest)
}

/// Whether `text` in `style`'s font is wider than `width`. It lays the text out, so a caller on every frame keeps its answer.
fn is_cut(ui: &egui::Ui, text: &str, style: egui::TextStyle, width: f32) -> bool {
    let font = style.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, egui::Color32::PLACEHOLDER);
    galley.size().x > width
}

/// The filter box, then the table of the rows on screen.
fn files(ui: &mut egui::Ui, o: &mut Opened, act: &mut Option<Act>, filter: &mut Option<String>) {
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    // Edited out of place, so the rows are rebuilt by `set_filter` and never by a frame.
    let mut text = std::mem::take(&mut o.filter);
    let r = crate::look::text_box(
        ui,
        egui::TextEdit::singleline(&mut text)
            .margin(crate::look::TEXT_EDIT_MARGIN)
            .hint_text("Filter: part of a path")
            .desired_width(f32::INFINITY),
    );
    let r = super::name_input(r, FILTER_NAME);
    let filter_id = r.id;
    let table_id = ui.scope_id().with("archives-table");
    if r.changed() {
        *filter = Some(text);
    } else {
        o.filter = text;
    }
    // One focusable widget around the headings and rows, registered before them so Tab goes Filter, table (the rows are
    // not tab stops; a heading is, after the table), and a row click gives it the focus (review A3).
    let table = ui.interact(
        ui.available_rect_before_wrap(),
        table_id,
        egui::Sense::click(),
    );
    table.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListBox, true, TABLE_NAME));
    if let Some(cursor) = o.cursor() {
        // The table is one tab stop, so a screen reader reads the cursor file from the table's value.
        table.ctx.accesskit_node_builder(table.id, |n| {
            n.set_value(o.archive.stored_name(cursor));
        });
    }
    // Not on the frame it gained the focus: the Tab that brought it here is still in this frame's input.
    if table.has_focus() && !table.gained_focus() {
        table_keys(ui, table_id, filter_id, act);
    }
    let page_w = ui.available_width();
    let flexible = (page_w - fixed_width(ui)).max(NAMES_MIN);
    let names = flexible.min(NAMES_MAX_W);
    let name_w = (names * 0.55).min(NAME_MAX_W);
    let folder_w = names - name_w;
    let widths = [name_w, folder_w, SIZE_W, SIZE_W, COMPRESSED_W];
    // Headings and rows scroll sideways together (the filter stays put), so a window narrower than the columns'
    // minimums still reaches Compressed; the rows keep their own vertical scroll below the headings. The scroll's
    // content starts at the viewport's width, so the table sets its own: the page, or the columns when they are wider.
    let table_w = page_w.max(names + fixed_width(ui));
    egui::ScrollArea::horizontal()
        .id_salt("archives-files-hscroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(table_w);
            file_table(ui, o, act, table_id, widths);
        });
    if table.has_focus() {
        ui.painter().rect_stroke(
            table.rect,
            0.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
}

/// The headings, then the rows on screen, in the columns `widths` (Name, Folder, Size, Packed, Compressed).
fn file_table(
    ui: &mut egui::Ui,
    o: &mut Opened,
    act: &mut Option<Act>,
    table_id: egui::Id,
    widths: [f32; 5],
) {
    let [name_w, folder_w, ..] = widths;
    let mut heads = [None; 5];
    ui.horizontal(|ui| {
        for (c, w) in Column::ALL.into_iter().zip(widths) {
            let b = cell(ui, w, |ui| {
                let text = (
                    egui::RichText::new(o.heading(c)).strong(),
                    egui::Atom::grow(),
                );
                ui.add(
                    egui::Button::new(text)
                        .frame(false)
                        .truncate()
                        .min_size(egui::vec2(ui.available_width(), 0.0)),
                )
            });
            heads[c as usize] = Some(b.id);
            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, c.sort_name()));
            if o.sort.0 == c {
                // The arrow is painted; a screen reader gets the direction as the description.
                let direction = if o.sort.1 {
                    "Sorted descending"
                } else {
                    "Sorted ascending"
                };
                b.ctx
                    .accesskit_node_builder(b.id, |n| n.set_description(direction));
            }
            if b.clicked() {
                *act = Some(Act::Sort(c));
                // A heading belongs to the table: a click keeps its keys, a key-press on the heading does not move focus.
                if super::pointer_click(ui, &b) {
                    ui.memory_mut(|m| m.request_focus(table_id));
                }
            }
        }
    });
    tab_chain(ui, table_id, heads);
    let reveal = o.take_reveal();
    // The height a row really takes (its name button), not just the minimum: show_rows places rows by this, and a
    // smaller figure drifts the last rows out of the scroll range.
    let row_h =
        ui.spacing().interact_size.y.max(
            ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y,
        );
    let items = o.archive.items();
    let folders = o.archive.folders();
    // A click on a cell's text reaches the row (selectable labels would take it).
    ui.style_mut().interaction.selectable_labels = false;
    // No gap before a name's trailing spacer, so the room the text has is exactly the cell less the button's padding
    // (`is_cut` measures against it). Set once: a per-row change would clone the style for every row.
    ui.spacing_mut().icon_spacing = 0.0;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("archives-files-scroll")
        .auto_shrink([false, false]);
    if let Some(at) = reveal {
        // The cursor row may not be drawn: set the offset from the row's place, once, by the key that moved it.
        let state = egui::scroll_area::State::load(
            ui.ctx(),
            ui.make_persistent_id(egui::IdSalt::new("archives-files-scroll")),
        );
        let offset = state.map_or(0.0, |s| s.clamped_offset().y);
        let step = row_h + ui.spacing().item_spacing.y;
        let (top, view) = (at as f32 * step, ui.available_height());
        let bottom = top + row_h;
        if top < offset {
            area = area.vertical_scroll_offset(top);
        } else if bottom > offset + view {
            area = area.vertical_scroll_offset(bottom - view);
        }
    }
    area.show_rows(ui, row_h, o.rows().len(), |ui, range| {
        for &i in &o.rows()[range] {
            let item = &items[i];
            // The whole row takes a click, registered before its cells so the name button keeps its own; neither is
            // focusable, the table is.
            let row = egui::UiBuilder::new()
                .id_salt(("archives-row", i))
                .sense(egui::Sense::CLICK);
            let row = ui.scope_builder(row, |ui| {
                ui.horizontal(|ui| {
                    let on = o.selected.contains(&i);
                    let b = cell(ui, name_w, |ui| {
                        ui.add(
                            egui::Button::selectable(on, (item.name.as_str(), egui::Atom::grow()))
                                .truncate()
                                // Not a tab stop: the table is, once.
                                .sense(egui::Sense::CLICK)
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
                    let pad = 2.0 * ui.spacing().button_padding.x;
                    if b.hovered() && is_cut(ui, &item.name, egui::TextStyle::Button, name_w - pad)
                    {
                        b.clone().on_hover_text(o.archive.stored_name(i));
                    }
                    let clicked = b.clicked();
                    let full = folders[item.folder as usize].as_str();
                    let mut folder_cell = egui::Rect::NOTHING;
                    cell(ui, folder_w, |ui| {
                        folder_cell = ui.max_rect();
                        let shown = below_selection(o, full);
                        // Cut in the middle: long folders differ at their end (Note KF).
                        let font = egui::TextStyle::Body.resolve(ui.style());
                        let fit = super::meshes::fit_cached(
                            ui,
                            "archive-folders",
                            shown,
                            &font,
                            folder_w,
                        );
                        let r = ui.add(
                            egui::Label::new(&*fit)
                                .truncate()
                                .show_tooltip_when_elided(false),
                        );
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, shown));
                        if r.hovered() && *fit != *shown {
                            r.on_hover_text(o.archive.stored_name(i));
                        }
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
                    cell(ui, COMPRESSED_W, |ui| {
                        ui.label(if item.compressed {
                            "LZ4"
                        } else {
                            "not compressed"
                        })
                    });
                    (clicked, folder_cell)
                })
            });
            let (clicked, folder_cell) = row.inner.inner;
            if clicked || row.response.clicked() {
                let mods = ui.input(|input| input.modifiers);
                *act = Some(Act::Click(i, mods.command, mods.shift));
                ui.memory_mut(|m| m.request_focus(table_id));
            }
            if o.cursor() == Some(i) {
                ui.painter().rect_stroke(
                    row.response.rect,
                    2.0,
                    ui.visuals().selection.stroke,
                    egui::StrokeKind::Inside,
                );
            }
            // A double-click on the Folder cell enters that folder.
            if row.response.double_clicked()
                && ui
                    .input(|input| input.pointer.interact_pos())
                    .is_some_and(|p| folder_cell.contains(p))
            {
                *act = Some(Act::Folder(Some(o.folder_row(i))));
            }
        }
    });
}

/// Tab through the stops egui's registration order gets wrong: Extract is drawn above the table and the headings after
/// it, so while Extract is on the walk is Filter, table, Extract, the five headings (the table's own handler does
/// Filter and Extract). Each stop claims Tab only while it holds the focus and held it last frame too, so the Tab that
/// brought it there is not read twice.
fn tab_chain(ui: &egui::Ui, table_id: egui::Id, heads: [Option<egui::Id>; 5]) {
    use egui::{Key, Modifiers as M};
    let Some(extract) = ui
        .data(|d| d.get_temp::<Option<egui::Id>>(extract_stop()))
        .flatten()
    else {
        // Extract is off: a heading that still holds the Tab claim would trap Tab and Shift+Tab.
        ui.memory_mut(|m| {
            for id in heads.into_iter().flatten() {
                m.set_focus_lock_filter(id, egui::EventFilter::default());
            }
        });
        return;
    };
    let held = |id: egui::Id| ui.memory(|m| m.has_focus(id) && m.had_focus_last_frame(id));
    let claim = |id: egui::Id| {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: true,
                    ..Default::default()
                },
            )
        })
    };
    let go = |to: egui::Id| ui.memory_mut(|m| m.request_focus(to));
    // Shift first: a pattern without Shift also matches the key pressed with it.
    let back = |ui: &egui::Ui| ui.input_mut(|i| i.consume_key(M::SHIFT, Key::Tab));
    let forward = |ui: &egui::Ui| ui.input_mut(|i| i.consume_key(M::NONE, Key::Tab));
    if held(extract) {
        claim(extract);
        if back(ui) {
            go(table_id);
        } else if let (true, Some(first)) = (forward(ui), heads[0]) {
            go(first);
        }
    } else if let Some(first) = heads[0].filter(|&h| held(h)) {
        claim(first);
        if back(ui) {
            go(extract);
        } else if let (true, Some(second)) = (forward(ui), heads[1]) {
            go(second);
        }
    }
}

/// The table's keys, read only while it has the focus, so typing in Filter or a Create box never reaches them. The
/// table claims Up, Down and Escape from egui's focus moves; with Extract on, it also claims Tab, which goes to
/// Extract (the page draws that button above the table, so egui's own order would wrap round), and Shift+Tab, which
/// goes back to Filter. Enter only enters a folder: no write (Note FC5).
fn table_keys(ui: &egui::Ui, table_id: egui::Id, filter_id: egui::Id, act: &mut Option<Act>) {
    use egui::{Key, Modifiers as M};
    let extract = ui
        .data(|d| d.get_temp::<Option<egui::Id>>(extract_stop()))
        .flatten();
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            table_id,
            egui::EventFilter {
                tab: extract.is_some(),
                horizontal_arrows: false,
                vertical_arrows: true,
                escape: true,
            },
        )
    });
    // Shift first: a pattern without Shift also matches the key pressed with it.
    if let Some(extract) = extract {
        if ui.input_mut(|i| i.consume_key(M::SHIFT, Key::Tab)) {
            ui.memory_mut(|m| m.request_focus(filter_id));
        } else if ui.input_mut(|i| i.consume_key(M::NONE, Key::Tab)) {
            ui.memory_mut(|m| m.request_focus(extract));
        }
    }
    let pressed = ui.input_mut(|i| {
        if i.consume_key(M::COMMAND, Key::A) {
            return Some(Act::SelectAll);
        }
        let moves = [
            (Key::ArrowUp, -1),
            (Key::ArrowDown, 1),
            (Key::Home, isize::MIN),
            (Key::End, isize::MAX),
        ];
        for (key, delta) in moves {
            if i.consume_key(M::SHIFT, key) {
                return Some(Act::Cursor(delta, true));
            }
            if i.consume_key(M::NONE, key) {
                return Some(Act::Cursor(delta, false));
            }
        }
        if i.consume_key(M::NONE, Key::Escape) {
            return Some(Act::ClearSelection);
        }
        i.consume_key(M::NONE, Key::Enter)
            .then_some(Act::EnterFolder)
    });
    // One key a frame, and a click of the same frame wins: the page carries one Act per frame.
    if act.is_none() {
        *act = pressed;
    }
}

#[cfg(test)]
mod tests {
    use super::{fit_chars, fitted, is_wide, progress_text, FORM_WIDTH, WIDE_AT};
    use crate::model::export::{fmt_duration, Pace};
    use std::time::{Duration, Instant};
    use vfs::archive::Progress;

    /// T17-01: every length ends, even when nothing fits.
    #[test]
    fn fitting_a_path_ends_for_every_length() {
        for len in 0..=6 {
            let path: String = "C:\\abc".chars().take(len).collect();
            let chars = fit_chars(&path, |_| true);
            assert_eq!(chars, if len == 0 { Some(0) } else { None }, "{path:?}");
        }
        // Width 7 per character in a 40 px room: 5 characters fit.
        let path = "D:\\Mods\\Skyrim\\Collection";
        let chars = fit_chars(path, |s| s.chars().count() * 7 > 40);
        assert_eq!(chars, Some(5));
        assert_eq!(fit_chars(path, |_| false), Some(path.chars().count()));
    }
    /// The switch is exactly at the form's width plus 360, not a point either side.
    #[test]
    fn the_second_column_starts_at_exactly_form_width_plus_360() {
        assert_eq!(WIDE_AT, FORM_WIDTH + 360.0);
        assert!(is_wide(WIDE_AT));
        assert!(!is_wide(WIDE_AT - 0.5));
        assert!(is_wide(WIDE_AT + 0.5));
    }

    /// T17-R2-01: what a row of `room` points shows of `full`; `界` is 14 points wide and `…` 10.
    fn shown(full: &str, room: usize) -> String {
        let width =
            |s: &str| -> usize { s.chars().map(|c| if c == '…' { 10 } else { 14 }).sum() };
        fitted(full, fit_chars(full, |s| width(s) > room)).into_owned()
    }

    #[test]
    fn a_room_that_holds_only_the_ellipsis_shows_it_and_a_narrower_one_shows_nothing() {
        assert_eq!(shown("界", 14), "界");
        assert_eq!(shown("界", 12), "…");
        assert_eq!(shown("界", 8), "");
        assert_eq!(shown("D:\\Mods\\Skyrim", 12), "…");
        assert_eq!(shown("D:\\Mods\\Skyrim", 8), "");
        assert_eq!(shown("", 0), "");
    }

    fn at(done: usize) -> Progress {
        Progress {
            files_done: done,
            files_total: 10,
            ..Progress::default()
        }
    }

    /// A pin of the text `running` built before: the bar carries it now. `now` is built forward from `t0`, so no
    /// clock reads.
    #[test]
    fn the_progress_text_shows_the_eta_once_a_pace_exists() {
        let t0 = Instant::now();
        let mut pace = Pace::new(t0);
        for s in 1..=3 {
            pace.finished(t0 + Duration::from_secs(s));
        }
        let now = t0 + Duration::from_secs(4);
        let eta = pace
            .eta(3, 10, now)
            .expect("three finishes in four seconds");
        assert_eq!(
            progress_text("Extracting", &at(3), &pace, now, None),
            format!("Extracting 3/10 · ETA {}", fmt_duration(eta))
        );
        // Below `ETA_MIN_FILES` and `ETA_MIN_TIME` there is no estimate yet.
        let early = Pace::new(t0);
        let soon = t0 + Duration::from_secs(1);
        assert_eq!(
            progress_text("Extracting", &at(1), &early, soon, None),
            "Extracting 1/10"
        );
        assert_eq!(
            progress_text("Creating", &at(0), &early, soon, None),
            "Creating: starting…"
        );
        assert_eq!(
            progress_text("Extracting", &at(3), &pace, now, Some("Stopping: soon.")),
            "Stopping: soon."
        );
    }

    #[test]
    fn other_fonts_are_never_taken_for_the_kept_ones() {
        let mut now = eframe::egui::FontDefinitions::default();
        let data = eframe::egui::FontData::from_static(&[]);
        let data = std::sync::Arc::new(data);
        now.font_data.insert("a".into(), data);
        let kept = now.clone();
        assert!(super::same_fonts(&kept, &now));
        let first = now.font_data.values_mut().next().unwrap();
        std::sync::Arc::make_mut(first).tweak.scale = 2.0;
        assert!(!super::same_fonts(&kept, &now));
        let mut other = kept.clone();
        other.families.clear();
        assert!(!super::same_fonts(&kept, &other));
        other = kept.clone();
        other.font_data.pop_last();
        assert!(!super::same_fonts(&kept, &other));
    }
}
