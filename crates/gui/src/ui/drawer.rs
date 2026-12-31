//! The Files tab of the bottom panel (M3a spec 2.5, layout v2 A1): progress and the report of the last export, by file.
//! Open export folder, Show in Explorer, the progress line with pace, the Not written section (Note LY), the Old names
//! section (Note RF) and a virtualised Files list with filters.
//! DECISIONS AG34-AG37, CA16. A file's warnings show on hover of its row (R9).
use crate::model::bottom::open_export_warnings;
use crate::model::code_text::counted;
use crate::model::export::{cli_command, warning_line, FileFilter, FilesIndex};
use crate::model::picker::{self, PickerKind, PickerPurpose, PickerSpec};
use crate::model::shell::StatCache;
use crate::model::AppModel;
use eframe::egui;
use std::path::Path;
use std::time::{Duration, Instant};

/// The drawer's own drawing state.
#[derive(Default)]
pub struct DrawerState {
    /// The Files tab's filters; both on means both must hold.
    pub filter: FileFilter,
    /// The cached indices of the filtered rows.
    pub index: FilesIndex,
    /// Cached "is the export folder / this file on disk" answers (AG39).
    pub stats: StatCache,
    /// The `model.drawer_epoch` `stats` belongs to.
    pub epoch: u64,
}

/// The Files tab: the toolbar, the two filters and the list of the last export's files. What is above the list can be
/// taller than the panel, so the tab scrolls as a whole; the list takes the room left, at least four rows.
pub fn files_tab(ui: &mut egui::Ui, model: &mut AppModel, state: &mut DrawerState) {
    let (mut picked, mut reveal) = (None, None);
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    egui::ScrollArea::vertical()
        .id_salt("files-tab")
        .auto_shrink([false, false])
        .min_scrolled_height(0.0)
        .show_viewport(ui, |ui, viewport| {
            let top = ui.cursor().top();
            toolbar(ui, model);
            ui.separator();
            ui.horizontal(|ui| {
                let counts = state.index.counts(model, state.filter);
                let f = &mut state.filter;
                for (on, text, n, hover) in [
                    (
                        &mut f.failed_only,
                        "Failed only",
                        counts.map(|c| c.0),
                        "Only files that failed or failed validation",
                    ),
                    (
                        &mut f.has_warnings,
                        "Has warnings",
                        counts.map(|c| c.1),
                        "Only files with warnings not marked as intended",
                    ),
                ] {
                    let text = n.map_or_else(|| text.to_string(), |n| format!("{text} {n}"));
                    let pill = egui::Button::selectable(*on, text)
                        .corner_radius(10)
                        .frame_when_inactive(true);
                    if ui.add(pill).on_hover_text(hover).clicked() {
                        *on = !*on;
                    }
                }
            });
            // 1 px less, so rounding never gives a tab that fits a scroll bar.
            let left = viewport.height() - (ui.cursor().top() - top) - 1.0;
            let row = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
            let height = left.max(4.0 * row);
            files(ui, model, state, height, &mut picked, &mut reveal);
        });
    if let Some((also, key)) = picked {
        // Note IN12: from Archives the selected texture is shown in Textures, as a Problems file click does.
        super::navigate(ui.ctx(), model, move |ctx, m| {
            let selected = if also {
                m.select_source(Path::new(&key))
            } else {
                m.select_job(&key)
            };
            if selected && super::header::archives_view_active(ctx) {
                super::header::set_meshes_view(ctx, false);
            }
        });
    }
    if let Some(p) = reveal {
        let _ = model.reveal(&p);
    }
}

/// The header line: counts, then Cancel / Open export folder / Close / Save report / Copy CLI command.
fn toolbar(ui: &mut egui::Ui, model: &mut AppModel) {
    let (finished, total) = model.export.progress();
    let running = model.export.running.is_some();
    let (mut cancel, mut close, mut save, mut copy, mut open) = (false, false, false, false, false);
    let mut pack = false;
    ui.horizontal_wrapped(|ui| {
        if running {
            super::name_input(
                ui.add(
                    egui::ProgressBar::new(finished as f32 / total.max(1) as f32)
                        .desired_width(120.0)
                        .animate(false),
                ),
                "Export progress",
            );
            // `done/total · elapsed · files/s · ETA`; the clock moves between events, so ask for a repaint.
            let line = match &model.export.pace {
                Some(p) => p.line(finished, total, Instant::now()),
                None => format!("{finished}/{total}"),
            };
            ui.label(format!("Exporting: {line}"));
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
        // Note FI14 (rule 1.7): no counts of nothing before an export.
        if let Some(r) = &model.export.result {
            ui.label(crate::model::export::result_line(r));
        }
        if let Some(e) = &model.export.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    });
    // Spec C8: above Export details.
    not_written_section(ui, model);
    old_names_section(ui, model);
    // Audit 08c-4: the Export details list can run to hundreds of lines ("not in JSON: …"), so it scrolls inside a capped area.
    if !model.export.notes.is_empty() {
        egui::CollapsingHeader::new(format!("Export details ({})", model.export.notes.len()))
            .id_salt("export_notes")
            .default_open(true)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("export_notes_scroll")
                    .max_height(96.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for n in &model.export.notes {
                            ui.label(egui::RichText::new(n).small());
                        }
                    });
            });
    }
    let state = model.export_folder_state(ui.ctx());
    let destination = model.cli_output();
    ui.horizontal(|ui| {
        if running {
            cancel = ui.button("Cancel").clicked();
        }
        let off = model.picker.off();
        let r = ui.add_enabled(!running && off.is_none(), egui::Button::new("Save report…"));
        save = (if let Some(why) = off {
            r.on_disabled_hover_text(why)
        } else {
            r
        })
        .clicked();
        let blocked = if model.root.is_none() {
            Some("Open a project first")
        } else if destination.is_none() {
            Some("Choose an export folder first")
        } else {
            None
        };
        let r = ui.add_enabled(blocked.is_none(), egui::Button::new("Copy CLI command"));
        copy = match blocked {
            Some(why) => super::disabled_reason(r, why),
            None => r.on_hover_text(
                "Export the saved project with sdc export, including set edits and the last mesh scan",
            ),
        }.clicked();
        let r = super::header::open_folder_button(ui, state.folder.is_ok(), state.label)
            .accessible_name(format!("Files: {}", state.label));
        open = match &state.folder {
            Ok(p) => r.on_hover_text(p.display().to_string()).clicked(),
            Err(why) => {
                super::disabled_reason(r, why);
                false
            }
        };
        // Note IK9: packs the export folder's textures into BSAs.
        let blocked = model.pack_blocked(&state);
        let r = ui.add_enabled(blocked.is_none(), egui::Button::new("Pack…"));
        pack = match blocked {
            None => r
                .on_hover_text("Pack the textures in the export folder into BSAs")
                .clicked(),
            Some(why) => {
                super::disabled_reason(r, why);
                false
            }
        };
        close = ui.button("Close").clicked();
    });
    if pack {
        model.open_pack_dialog();
    }
    if cancel {
        model.cancel_export();
    }
    if close {
        model.collapse_bottom();
    }
    if open {
        let _ = model.open_export_folder(ui.ctx());
    }
    if copy {
        if let (Some(root), Some(out)) = (&model.root, destination) {
            let cmd = cli_command(root, &out, model.settings.validate_exports);
            ui.ctx().copy_text(cmd);
        }
    }
    if save {
        let kind = PickerKind::Save {
            file_name: "sdc-report.jsonl",
            filters: &[("JSON Lines", &["jsonl"]), ("Markdown", &["md"])],
            dir: None,
        };
        // Spec C11: the export this report is for; a newer one by the time the dialog answers refuses the save.
        let generation = model.drawer_epoch;
        model.pick(
            ui.ctx(),
            PickerPurpose::SaveReport { generation },
            PickerSpec {
                kind,
                ..PickerSpec::folder()
            },
        );
    }
}

/// The hover of a row whose file could not be hashed, so no overwrite can be bound to its bytes.
const UNREADABLE_HOVER: &str = "This file could not be read, so it cannot be overwritten from here";
/// The hover of a row that is a link (FS-C6, FS-C58).
const LINK_HOVER: &str = "Tessalith never replaces a link";
const NO_TICK_HOVER: &str = "Tick the files to overwrite first";
/// Note RD: the hover of `_sdc/generated.json`'s row while an export runs.
const WAITS_HOVER: &str = "Available when the export ends";

/// Note LY (spec C8): the files the last export did not write because they were not Tessalith's, with the one row
/// that stands from the load on: a linked `_sdc/generated.json` (FS-C58). Drawn when something is listed, while the
/// export runs too (Note RD), above Export details. A row is ticked to approve the bytes it showed; **Overwrite** runs
/// the same export again with those approvals, after the running one, which **Undo** takes back; **Keep** clears the
/// list. Enter presses neither (rule 5.2). Every frame while the drawer is open: the rows' texts are cached
/// (`NotWrittenTexts`) and only the rows on screen are laid out (rule 9.2).
pub fn not_written_section(ui: &mut egui::Ui, model: &mut AppModel) {
    let x = &mut model.export;
    let in_flight = x.in_flight();
    x.not_written_texts.refresh(
        &x.not_written,
        x.list_rev,
        in_flight,
        model.sets_doc.as_ref(),
    );
    let listed = model.export.not_written.len();
    let stale = model.not_written_stale_text().filter(|_| listed > 0);
    // FS-C70: a stale list shows none of its rows, so its own row for a linked sidecar cannot stand in for this one.
    let standing = (model.export.not_written_texts)
        .standing(stale.is_none())
        .is_some();
    // The linked sidecar counts once, whether the list's row or the standing row stands for it.
    let n = model.export.not_written_texts.files(listed);
    if n == 0 {
        return;
    }
    let (mut overwrite, mut keep, mut undo) = (false, false, false);
    egui::CollapsingHeader::new(format!("Not written ({n})"))
        .id_salt("export_not_written")
        .default_open(true)
        .show(ui, |ui| {
            if let Some(why) = stale {
                ui.label(why);
            } else if listed > 0 {
                select_all(ui, &mut model.export, in_flight);
            }
            // A stale list shows no rows to tick; the standing row is about the disk, not the export.
            let rows = if stale.is_some() { 0 } else { listed };
            not_written_rows(ui, &mut model.export, rows, standing, in_flight);
            if listed > 0 {
                let (_, ticked) = model.export.not_written_texts.counts();
                let archives = super::header::archives_view_active(ui.ctx());
                (overwrite, keep) = not_written_buttons(ui, ticked, listed, stale, archives);
            }
            // The next poll drops one the project's change made void.
            let waiting = model.export.queued_overwrite().filter(|_| stale.is_none());
            if let Some(n) = waiting {
                ui.horizontal(|ui| {
                    let files = counted(n, "file", "files");
                    ui.label(format!("Overwrites {files} when this export ends"));
                    undo = ui
                        .button("Undo")
                        .accessible_name("Undo overwrite")
                        .clicked();
                });
            }
        });
    if undo {
        model.undo_queued_overwrite();
    }
    if overwrite {
        if let Err(e) = model.overwrite_not_written() {
            model
                .messages
                .notify(crate::model::messages::Severity::Warning, e);
        }
    }
    if keep {
        model.keep_not_written();
    }
}

/// "Select all": ticks every row whose box is on, or clears every tick once they all are; an unreadable row is
/// never ticked. Reads the kept counts (FS-C72); only a click walks the rows, to set their ticks.
fn select_all(ui: &mut egui::Ui, x: &mut crate::model::export::ExportModel, in_flight: bool) {
    let (tickable, ticked) = x.not_written_texts.counts();
    let mut all = tickable > 0 && ticked == tickable;
    let r = ui.add_enabled(tickable > 0, egui::Checkbox::new(&mut all, "Select all"));
    let r = super::name_input(r, "Select all files not written");
    if tickable == 0 {
        let why = if x.not_written_texts.any_waiting() {
            WAITS_HOVER
        } else {
            UNREADABLE_HOVER
        };
        super::disabled_reason(r, why);
    } else if r.changed() {
        for row in x.not_written.iter_mut() {
            row.selected = all && row.tickable(in_flight);
        }
        x.not_written_texts.tick_all(all);
    }
}

/// The rows, `listed` of the list then the standing row, each exactly one row tall in a capped scroll area.
fn not_written_rows(
    ui: &mut egui::Ui,
    x: &mut crate::model::export::ExportModel,
    listed: usize,
    standing: bool,
    in_flight: bool,
) {
    let row_h = ui.spacing().interact_size.y;
    let total = listed + usize::from(standing);
    if total == 0 {
        return;
    }
    ui.scope(|ui| {
        ui.spacing_mut().scroll = crate::look::thin_scroll();
        egui::ScrollArea::vertical()
            .id_salt("export_not_written_scroll")
            .max_height(160.0)
            .auto_shrink([false, true])
            .show_rows(ui, row_h, total, |ui, range| {
                for i in range {
                    let size = egui::vec2(ui.available_width(), row_h);
                    let layout = egui::Layout::left_to_right(egui::Align::Center);
                    if i < listed {
                        let Some(t) = x.not_written_texts.row(i, &x.not_written, &x.same_name)
                        else {
                            continue;
                        };
                        let row = &mut x.not_written[i];
                        let hover = if row.entry.reason == engine::publish::NotWrittenReason::Link {
                            LINK_HOVER
                        } else if row.approvable() {
                            WAITS_HOVER
                        } else {
                            UNREADABLE_HOVER
                        };
                        let enabled = if row.tickable(in_flight) {
                            Ok(())
                        } else {
                            Err(hover)
                        };
                        let changed = ui
                            .allocate_ui_with_layout(size, layout, |ui| {
                                not_written_row(ui, t, &mut row.selected, enabled)
                            })
                            .inner;
                        if changed {
                            x.not_written_texts.tick(row.selected);
                        }
                    } else if let Some(t) = x.not_written_texts.standing(false) {
                        // Past `listed` only when the section decided the standing row shows.
                        ui.allocate_ui_with_layout(size, layout, |ui| {
                            not_written_row(ui, t, &mut false, Err(LINK_HOVER));
                        });
                    }
                }
            });
    });
}

/// One row: the box (disabled with `enabled`'s reason), the path cut at the end, and the reason on the right in weak
/// text, its hover the whole entry (rule 3.3: `Sides` lays the reason out first, the path takes what is left). Returns
/// whether the box changed.
fn not_written_row(
    ui: &mut egui::Ui,
    t: &crate::model::export::NotWrittenText,
    selected: &mut bool,
    enabled: Result<(), &str>,
) -> bool {
    let half = ui.available_width() / 2.0;
    let (changed, ()) = egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            let r = ui.add_enabled(enabled.is_ok(), egui::Checkbox::without_text(selected));
            let r = super::name_input(r, &t.name);
            let changed = r.changed();
            if let Err(why) = enabled {
                super::disabled_reason(r, why);
            }
            ui.add(egui::Label::new(&t.shown).truncate());
            changed
        },
        |ui| {
            // Clear of the scroll bar (mistakes/gui.md 2026-11-09).
            let scroll = ui.spacing().scroll;
            ui.add_space(scroll.bar_width + scroll.bar_outer_margin + ui.spacing().item_spacing.x);
            ui.set_max_width(half);
            ui.add(
                egui::Label::new(egui::RichText::new(&t.reason).weak())
                    .truncate()
                    .show_tooltip_when_elided(false),
            )
            .on_hover_ui(|ui| {
                ui.label(&t.whole);
            });
        },
    );
    changed
}

/// **Overwrite {k} selected file(s)** (disabled at 0 and when stale) and **Keep these {n} file(s)** (disabled when
/// stale), each a pointer click only (`pointer_click`). `k` is the kept count of ticked rows (FS-C72), `n` the list's
/// length. Returns (overwrite, keep). Overwrite starts a project export, which Archives keeps out (Note IN12), so it
/// is not drawn there (`archives`).
fn not_written_buttons(
    ui: &mut egui::Ui,
    k: usize,
    n: usize,
    stale: Option<&str>,
    archives: bool,
) -> (bool, bool) {
    let mut out = (false, false);
    ui.horizontal(|ui| {
        if !archives {
            let text = format!(
                "Overwrite {}",
                counted(k, "selected file", "selected files")
            );
            let b = egui::Button::new(text).stroke(egui::Stroke::new(1.5, super::status::RED));
            let off = stale.or((k == 0).then_some(NO_TICK_HOVER));
            let r = ui.add_enabled(off.is_none(), b);
            out.0 = pointer_click(ui, r, off);
        }
        let text = if n == 1 {
            "Keep this file".to_string()
        } else {
            format!("Keep these {n} files")
        };
        let r = ui.add_enabled(stale.is_none(), egui::Button::new(text));
        out.1 = pointer_click(ui, r, stale);
    });
    out
}

/// FS-C69: [`super::pointer_click`] on `r`; `off` is the disabled reason, shown on hover.
fn pointer_click(ui: &egui::Ui, r: egui::Response, off: Option<&str>) -> bool {
    let r = match off {
        Some(why) => super::disabled_reason(r, why),
        None => r,
    };
    super::pointer_click(ui, &r)
}

const OLD_NAMES: &str =
    "These files have a new name or place now and are still in the export folder. Another mod, \
                         mesh or plugin may still use them; delete them yourself when you're sure.";

/// Note RF: the old files of this session's exports, a list and nothing more. Only the rows on screen are
/// laid out, their texts built when the list was.
pub fn old_names_section(ui: &mut egui::Ui, model: &mut AppModel) {
    let rows = &model.old_names.rows;
    if rows.is_empty() {
        return;
    }
    let mut reveal = None;
    egui::CollapsingHeader::new(format!("Old names ({})", rows.len()))
        .id_salt("export_old_names")
        .show(ui, |ui| {
            ui.label(OLD_NAMES);
            let row_h = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical()
                .id_salt("export_old_names_scroll")
                .max_height(160.0)
                .auto_shrink([false, true])
                .show_rows(ui, row_h, rows.len(), |ui, range| {
                    for r in &rows[range] {
                        let size = egui::vec2(ui.available_width(), row_h);
                        let layout = egui::Layout::left_to_right(egui::Align::Center);
                        ui.allocate_ui_with_layout(size, layout, |ui| {
                            if old_name_row(ui, r) {
                                reveal = Some(r.path.clone());
                            }
                        });
                    }
                });
        });
    if reveal.is_some_and(|p| model.reveal(&p).is_err()) {
        model.recheck_old_names();
    }
}

/// The old path, and on the right its new name with the size, and the button. Whether the button was clicked.
fn old_name_row(ui: &mut egui::Ui, r: &crate::model::old_names::OldRow) -> bool {
    let half = ui.available_width() / 2.0;
    let ((), clicked) = egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            ui.add(egui::Label::new(&r.shown).truncate());
        },
        |ui| {
            // First: from right to left it starts the row at the right edge again (mistakes/gui.md 2026-12-25).
            ui.set_max_width(half);
            // Clear of the scroll bar (mistakes/gui.md 2026-11-09).
            let scroll = ui.spacing().scroll;
            ui.add_space(scroll.bar_width + scroll.bar_outer_margin + ui.spacing().item_spacing.x);
            let b = ui.add(egui::Button::new("Show in Explorer").small());
            ui.add(egui::Label::new(egui::RichText::new(&r.now).weak()).truncate());
            super::name_input(b, &r.button).clicked()
        },
    );
    clicked
}

/// The report text for `path`: `.md` is the Markdown report, anything else the JSON Lines event stream.
pub fn report_text(model: &AppModel, path: &Path) -> String {
    let markdown = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"));
    if markdown {
        model.export.to_markdown()
    } else {
        model.export.to_jsonl()
    }
}

/// Write the report on the calling thread (tests; the app writes it on a worker, `AppModel::save_report`), bound to
/// what is at `path` now, through `picker::write_report_file`.
pub fn write_report(model: &AppModel, path: &Path) -> std::io::Result<()> {
    let observed = engine::publish::observe(path);
    picker::write_report_file(path, &report_text(model, path), &observed)
        .map_err(std::io::Error::other)
}

/// The hover of a Files row's "n warnings": one `warning_line` per warning, the marked ones last under `MARKED_LINE`
/// (final fix wave A6).
pub fn warnings_hover(model: &AppModel, r: &crate::model::export::Row) -> String {
    use crate::model::bottom::{export_warning_marked, with_marked};
    let (done, open): (Vec<_>, Vec<_>) = r
        .warnings
        .iter()
        .partition(|w| export_warning_marked(model, r, w));
    let lines = |ws: Vec<&engine::codes::Warning>| ws.into_iter().map(warning_line).collect();
    with_marked(lines(open), lines(done)).join("\n")
}

/// The Files tab: only the rows on screen are laid out (`show_rows`), over the cached filtered index.
fn files(
    ui: &mut egui::Ui,
    model: &AppModel,
    state: &mut DrawerState,
    height: f32,
    picked: &mut Option<(bool, String)>,
    reveal: &mut Option<std::path::PathBuf>,
) {
    let filter = state.filter;
    let n = state.index.len(model, filter);
    if n == 0 {
        ui.weak(if model.export.rows.is_empty() {
            "Not exported yet."
        } else {
            "No files match the filters."
        });
        return;
    }
    let row_h = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .min_scrolled_height(height)
        .max_height(height)
        .show_rows(ui, row_h, n, |ui, range| {
            for i in range {
                let Some(r) = state.index.row(model, filter, i) else {
                    continue;
                };
                ui.horizontal(|ui| {
                    let label = r.label();
                    if ui.selectable_label(false, label.as_ref()).clicked() {
                        *picked = Some((
                            r.also,
                            if r.also {
                                r.path.clone()
                            } else {
                                r.job_key.clone()
                            },
                        ));
                    }
                    ui.label(r.state.label());
                    if !r.warnings.is_empty() {
                        // shortcut: the drawer scans the marks per visible warning. A marked code can
                        // cost two item scans, but scrolling draws only the visible rows. Cache these
                        // counts in FilesIndex if a profile shows the scans slowing scrolling.
                        let n = open_export_warnings(model, r);
                        let label = if n > 0 {
                            ui.label(counted(n, "warning", "warnings"))
                        } else {
                            let k = r.warnings.len() - n;
                            ui.weak(format!("{k} marked"))
                        };
                        label.on_hover_ui(|ui| {
                            ui.label(warnings_hover(model, r));
                        });
                    }
                    // The written output once it exists, otherwise the source.
                    let now = Instant::now();
                    let target = model.row_reveal_path(r, &mut |p| state.stats.is_file(p, now));
                    let b = ui.add_enabled(
                        target.is_some(),
                        egui::Button::new("Show in Explorer").small(),
                    );
                    let b = match &target {
                        Some(_) => b.on_hover_text(
                            "Select the file in Explorer: the output once written, else the source",
                        ),
                        None => {
                            b.on_disabled_hover_text("Neither the output nor the source is on disk")
                        }
                    };
                    b.widget_info(|| {
                        let name = format!("Show in Explorer: {label}");
                        egui::WidgetInfo::labeled(egui::Role::Button, b.enabled(), name)
                    });
                    if b.clicked() {
                        *reveal = target.map(std::path::Path::to_path_buf);
                    }
                });
            }
        });
}
