//! The Archives view (Note IL4): a Skyrim SE archive's contents and the extract job (the Browse and extract tab), and
//! the Create tab. Runs every frame: it reads the model's cached rows, tree, totals, draft check and job state, does no
//! file I/O, and draws only the rows on screen.
use super::pack_dialog::{field_label, loose_rows, path_row, text_row};
use crate::model::archives::{
    count_text, counted, created_text, extracted_text, not_written_text, overwrite_text,
    ArchivesModel, Browse, CreateDraft, CreateFailure, ExtractRequest, Job, Opened, PageTab,
    RuleRow, SizeCell, EXCEPTED, NO_FILES, NO_FOLDER, NO_INPUT, SIZE_LABEL,
};
use crate::model::export::{fmt_duration, Pace};
use crate::model::picker::BUSY_HOVER;
use eframe::egui;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;
use vfs::archive::{ExtractReport, Mode, Progress, RuleKind, Scope};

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
/// The inner tabs: what each shows and its accessible name (rule 8.4: the Create button is "Create").
pub const TABS: [(PageTab, &str, &str); 2] = [
    (
        PageTab::Browse,
        "Browse and extract",
        "Browse and extract tab",
    ),
    (PageTab::Create, "Create", "Create tab"),
];
/// The Create tab's write button.
pub const CREATE_BUTTON: &str = "Create";
/// A path field before its folder is chosen.
pub const NOT_CHOSEN: &str = "(not chosen)";
/// The Largest archive field's hover.
pub const SIZE_HOVER: &str =
    "The game cannot load an archive over 2 GB. 2 leaves a small safety margin.";
/// Under the compression choice while LZ4 is chosen.
pub const STORED_LINE: &str =
    "Files under sound, music, scripts, interface, strings, seq and shadersfx are stored as \
                               they are, the way the game's own archives hold them.";
/// The accessible names of the Exclude and Except boxes.
pub const EXCLUDE_NAME: &str = "Exclude rules";
pub const EXCEPT_NAME: &str = "Exclude exceptions";
/// The button that picks one file to leave out.
pub const EXCLUDE_FILE: &str = "Exclude file…";
/// A refused Create's first and last lines.
pub const IN_THE_WAY: &str = "No archives or plugins were written. These files are in the way:";
pub const MOVE_THEM: &str = "They cannot be replaced: move them and create again.";
/// The running Create's Cancel, once pressed.
pub const CREATE_STOPPING_HOVER: &str = "The create is already stopping";

/// The Create tab's fields at most this wide, so each Choose… stays beside its path in a wide window.
const FORM_WIDTH: f32 = 760.0;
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
    Tab(PageTab),
    PickInput,
    PickDest,
    PickExclude,
    /// A picked file's Remove, by its place in the list.
    Remove(usize),
    Create,
    AnswerReplace(bool),
    /// A Create result's Open, by the archive's file name.
    OpenCreated(String),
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
    if m.tab == PageTab::Create {
        // Checks the draft only when a field changed since the last frame.
        m.refresh_check();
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

/// The Browse and extract tab under the bar: the footer, the tree and the file table, or the page's one line.
fn browse_page(
    ui: &mut egui::Ui,
    m: &mut ArchivesModel,
    act: &mut Option<Act>,
    filter: &mut Option<String>,
) {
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
                .show(ui, |ui| tree(ui, o, act));
            egui::CentralPanel::default().show(ui, |ui| files(ui, o, act, filter));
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
}

/// What this frame's click asks of the model, once the page is drawn.
fn apply(ui: &egui::Ui, m: &mut ArchivesModel, act: Option<Act>) {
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
        Some(Act::CloseResult) => m.dismiss_result(),
        Some(Act::Resolve(stop)) => m.resolve_close(stop),
        Some(Act::Tab(tab)) => m.set_tab(tab),
        Some(Act::PickInput) => {
            m.pick_create_input(ui.ctx());
        }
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

/// The heading and the inner tabs; in Browse and extract, Open archive… and the archive's path, its facts line and the
/// Extract buttons; then the job (on both tabs) and the close question.
fn bar(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>) {
    ui.heading(HEADING);
    ui.horizontal(|ui| {
        for (tab, text, name) in TABS {
            let on = m.tab == tab;
            let r = ui.add(egui::Button::selectable(on, text));
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
            if r.clicked() && !on {
                *act = Some(Act::Tab(tab));
            }
        }
    });
    if m.tab == PageTab::Browse {
        browse_bar(ui, m, act);
    }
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

/// Open archive… and the archive's path, its facts line and the Extract buttons.
fn browse_bar(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>) {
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
            let text = p.to_string_lossy();
            #[cfg(feature = "test-hooks")]
            let text = m
                .shown_archive_path
                .as_deref()
                .map_or(text, std::borrow::Cow::Borrowed);
            ui.add(egui::Label::new(text).truncate());
        }
    });
    if let Browse::Open(o) = &m.browse {
        ui.label(o.facts());
    }
    extract_buttons(ui, m, act);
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

/// The running job's progress line and Cancel, drawn on both tabs; the extract's result (in Browse and extract), or a
/// line pointing to the other tab's result.
fn job(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>) {
    match &m.job {
        Job::Idle => {}
        Job::Extracting { progress, pace, .. } => running(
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
            ui.horizontal(|ui| {
                if m.tab == PageTab::Browse && ui.button("Show the replacement question").clicked()
                {
                    *act = Some(Act::Tab(PageTab::Create));
                }
                if ui.button("Cancel").clicked() {
                    *act = Some(Act::Cancel);
                }
            });
        }
        Job::Creating {
            progress,
            pace,
            question: None,
            ..
        } => running(
            ui,
            m,
            act,
            (progress, pace),
            "Creating",
            "Stopping: the create ends at its next file, or once it has put the archives in place.",
            CREATE_STOPPING_HOVER,
        ),
        // One Close and one Open folder on screen: the other tab's result is a line and a way there.
        Job::Extracted { .. } if m.tab == PageTab::Create => other_result(
            ui,
            act,
            "The last extract's result is on the Browse and extract tab.",
            PageTab::Browse,
        ),
        Job::Created { .. } if m.tab == PageTab::Browse => other_result(
            ui,
            act,
            "The last create's result is on the Create tab.",
            PageTab::Create,
        ),
        // The Create tab draws its own result.
        Job::Created { .. } => {}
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
            if let Some(why) = m.extract_gate() {
                ui.label(why);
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

/// A running job's line (`<verb>: starting…`, `<verb> <done>/<total> · ETA m:ss`, or `stopping` once cancelled) and
/// its Cancel, off with `stopping_hover` once pressed.
fn running(
    ui: &mut egui::Ui,
    m: &ArchivesModel,
    act: &mut Option<Act>,
    (progress, pace): (&Progress, &Pace),
    verb: &str,
    stopping_line: &str,
    stopping_hover: &str,
) {
    let stopping = m.job_stopping();
    let line = if stopping {
        stopping_line.to_owned()
    } else if progress.files_done == 0 {
        // A count arrives only after a whole batch: none yet is not a stuck job.
        format!("{verb}: starting…")
    } else {
        let (done, total) = (progress.files_done, progress.files_total);
        match pace.eta(done, total, Instant::now()) {
            Some(eta) => format!("{verb} {done}/{total} · ETA {}", fmt_duration(eta)),
            None => format!("{verb} {done}/{total}"),
        }
    };
    ui.horizontal(|ui| {
        ui.label(line);
        let r = ui.add_enabled(!stopping, egui::Button::new("Cancel"));
        let r = if stopping {
            super::disabled_reason(r, stopping_hover)
        } else {
            r
        };
        if r.clicked() {
            *act = Some(Act::Cancel);
        }
    });
}

/// The other tab's unclosed result: a line, and a button that shows that tab.
fn other_result(ui: &mut egui::Ui, act: &mut Option<Act>, line: &str, tab: PageTab) {
    ui.horizontal(|ui| {
        ui.label(line);
        if ui.button("Show the result").clicked() {
            *act = Some(Act::Tab(tab));
        }
    });
}

/// The Create tab: its fields, the Create button and the last create's result, in one scroll area; the result's loose
/// rows are drawn only where they are on screen.
fn create_page(ui: &mut egui::Ui, m: &mut ArchivesModel, act: &mut Option<Act>) {
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    if let Job::Creating {
        question: Some(question),
        ..
    } = &m.job
    {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "These archives are already here. Create will replace or remove them:",
        );
        archive_rows(ui, m.foreign_rows());
        ui.horizontal(|ui| {
            let replace = ui.add_enabled(
                question.can_replace,
                egui::Button::new(question.replace_caption.as_str()),
            );
            if write_click(ui, &replace) {
                *act = Some(Act::AnswerReplace(true));
            }
            if ui.button("Keep them").clicked() {
                *act = Some(Act::AnswerReplace(false));
            }
        });
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("archives-create")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            // Edited out of the model, which keeps the check of the draft as it was at the frame's start.
            let mut d = std::mem::take(&mut m.create);
            create_form(ui, m, &mut d, act);
            m.create = d;
            let off = m.create_off();
            let r = ui.add_enabled(off.is_none(), egui::Button::new(CREATE_BUTTON));
            let r = match off {
                Some(why) => super::disabled_reason(r, why),
                None => r,
            };
            // Note FC5: a pointer or AccessKit click only, never Enter or Space.
            if write_click(ui, &r) {
                *act = Some(Act::Create);
            }
            created(ui, m, act, viewport);
        });
}

/// The fields, each on unless a job runs, so a picker answer always has a draft to land in.
fn create_form(ui: &mut egui::Ui, m: &ArchivesModel, d: &mut CreateDraft, act: &mut Option<Act>) {
    let warn = ui.visuals().warn_fg_color;
    let busy = m.picker.busy();
    let not_chosen = Path::new(NOT_CHOSEN);
    ui.add_enabled_ui(!m.job_running(), |ui| {
        ui.set_max_width(FORM_WIDTH);
        let input = d.input.as_deref().unwrap_or(not_chosen);
        if path_row(ui, "Folder", input, "Choose the folder to pack", busy) {
            *act = Some(Act::PickInput);
        }
        if let Some(note) = m.kept_note(d) {
            ui.colored_label(warn, note);
        }
        text_row(ui, "Name", &mut d.name, "the archive name");
        // An empty name before any folder is chosen is not news.
        if let Some(e) = m
            .name_error()
            .filter(|_| d.input.is_some() || !d.name.is_empty())
        {
            ui.colored_label(warn, e);
        }
        let dest = d.dest.as_deref().unwrap_or(not_chosen);
        if path_row(ui, "Destination", dest, "Choose where the archives go", busy) {
            *act = Some(Act::PickDest);
        }
        ui.horizontal(|ui| {
            let l = field_label(ui, SIZE_LABEL);
            ui.add(
                egui::TextEdit::singleline(&mut d.max_size_text)
                    .margin(crate::look::TEXT_EDIT_MARGIN)
                    .desired_width(64.0),
            )
            .labelled_by(l.id)
            .on_hover_text(SIZE_HOVER);
            ui.label("GB");
        });
        if let Some(e) = m.size_error() {
            ui.colored_label(warn, e);
        }
        ui.horizontal(|ui| {
            field_label(ui, "Compression");
            ui.radio_value(&mut d.mode, Mode::Lz4, "LZ4");
            ui.radio_value(&mut d.mode, Mode::Stored, "Not compressed");
        });
        if d.mode == Mode::Lz4 {
            ui.weak(STORED_LINE);
        }
        ui.checkbox(
            &mut d.loader_plugin,
            format!("Add a loader plugin ({}.esp)", d.name),
        );
        let n = &d.name;
        ui.weak(format!(
            "Fills {n}.bsa first; textures that do not fit go to {n} - Textures.bsa, then {n}1.bsa and so on."
        ));
        rule_boxes(ui, m, d);
        exclude_files(ui, m, d, act);
    });
}

/// Exclude and Except side by side, each about four lines tall with its own scroll bar, its rule error under it.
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
            "Exclude (one rule per line)",
            EXCLUDE_NAME,
            &mut d.exclude_text,
            "*.psd\nsource\\**",
            m.rule_rows(RuleKind::Exclude),
        ),
        (
            "Except (packed although a rule matches)",
            EXCEPT_NAME,
            &mut d.except_text,
            "thismodsupports.json",
            m.rule_rows(RuleKind::Except),
        ),
    ];
    ui.horizontal_top(|ui| {
        for (title, name, text, hint, rows) in boxes {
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
                            let r = ui.add(
                                egui::TextEdit::multiline(text)
                                    .margin(crate::look::TEXT_EDIT_MARGIN)
                                    .hint_text(hint)
                                    .desired_rows(4)
                                    .desired_width(f32::INFINITY),
                            );
                            super::name_input(r, name);
                        });
                    for row in rows {
                        rule_row(ui, row, warn);
                    }
                },
            );
        }
    });
    if let Some(status) = m.rule_status() {
        rule_row(ui, status, warn);
    }
}

/// A rule row or the count's status: a warning in the warning colour (the words say it too), the rest weak.
fn rule_row(ui: &mut egui::Ui, row: &RuleRow, warn: egui::Color32) {
    if row.warn {
        ui.colored_label(warn, row.text.as_str());
    } else {
        ui.weak(row.text.as_str());
    }
}

/// Exclude file…, then each picked file with its Remove (and a note when an Except rule matches it), then what the last
/// pick could not add.
fn exclude_files(ui: &mut egui::Ui, m: &ArchivesModel, d: &CreateDraft, act: &mut Option<Act>) {
    let busy = m.picker.busy();
    let off = if d.input.is_none() {
        Some(NO_INPUT)
    } else {
        busy.then_some(BUSY_HOVER)
    };
    let r = ui.add_enabled(off.is_none(), egui::Button::new(EXCLUDE_FILE));
    let r = match off {
        Some(why) => super::disabled_reason(r, why),
        None => r,
    };
    if r.clicked() {
        *act = Some(Act::PickExclude);
    }
    let enabled = ui.is_enabled();
    for (i, key) in d.exclude_files.iter().enumerate() {
        ui.horizontal(|ui| {
            let r = ui.button("Remove");
            // Rule 8.4: each Remove names its file.
            r.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, enabled, format!("Remove {key}"))
            });
            if r.clicked() {
                *act = Some(Act::Remove(i));
            }
            ui.add(egui::Label::new(key.as_str()).truncate());
        });
        if m.excepted(i) {
            ui.weak(EXCEPTED);
        }
    }
    if let Some(note) = &m.exclude_note {
        ui.weak(note.as_str());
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

/// The last create's result: each archive with its Open, the plugins, the removed files, the saving line and the
/// warnings, or why nothing was published; then Open folder and Close; then every loose file with its reason.
fn created(ui: &mut egui::Ui, m: &ArchivesModel, act: &mut Option<Act>, viewport: egui::Rect) {
    let Job::Created { options, result } = &m.job else {
        return;
    };
    ui.separator();
    let error = ui.visuals().error_fg_color;
    let warn = ui.visuals().warn_fg_color;
    let mut loose = &[][..];
    match result {
        Ok(r) => {
            let p = &r.pack;
            for a in &p.archives {
                ui.horizontal(|ui| {
                    let b = ui.button("Open");
                    // Rule 8.4: each Open names its archive.
                    b.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            format!("Open {}", a.file_name),
                        )
                    });
                    if b.clicked() {
                        *act = Some(Act::OpenCreated(a.file_name.clone()));
                    }
                    ui.add(egui::Label::new(created_text(a)).truncate());
                });
            }
            for plugin in &p.plugins {
                ui.label(format!("Wrote {plugin}"));
            }
            if let Some(summary) = m.replaced_summary.as_deref() {
                ui.label(summary);
            }
            for name in &p.removed {
                ui.label(format!("Removed {name}"));
            }
            if let Some(line) = r.saving_line() {
                ui.label(line);
            }
            // Not colour alone: the words say it too.
            for w in m.warning_rows() {
                ui.colored_label(warn, w.as_str());
            }
            loose = &p.loose;
        }
        Err(CreateFailure::Foreign(_)) => {
            ui.colored_label(error, IN_THE_WAY);
            archive_rows(ui, m.foreign_rows());
            ui.label(MOVE_THEM);
        }
        Err(CreateFailure::Declined(_)) => {
            ui.label("Nothing was written. You kept these archives:");
            archive_rows(ui, m.foreign_rows());
        }
        Err(CreateFailure::Cancelled) => {
            ui.colored_label(warn, "Cancelled");
        }
        Err(CreateFailure::Moved(message)) => {
            ui.colored_label(error, message.as_str());
        }
        Err(CreateFailure::NothingToPack {
            message, loose: l, ..
        }) => {
            ui.colored_label(error, message.as_str());
            for w in m.warning_rows() {
                ui.colored_label(warn, w.as_str());
            }
            loose = l;
        }
        Err(CreateFailure::Other { message, loose: l }) => {
            ui.colored_label(error, message.as_str());
            loose = l;
        }
    }
    ui.horizontal(|ui| {
        if ui.button("Open folder").clicked() {
            *act = Some(Act::OpenFolder(options.dest.clone()));
        }
        if ui.button("Close").clicked() {
            *act = Some(Act::CloseResult);
        }
    });
    let failed_empty = result.is_err() && loose.is_empty();
    if !failed_empty {
        loose_rows(ui, loose, viewport);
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
