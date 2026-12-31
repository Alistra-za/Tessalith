//! The Meshes view (plan A Task 12): a flat list of meshes (Note GC) | shapes of the selected NIF. Draws `MeshesModel`; every store read happens in the model on a click, never here.
use crate::look::Combo036 as _;
use crate::model::code_text::counted;
use crate::model::meshes::export::DocBadge;
use crate::model::meshes::nif_edit::{Selection, ANIM_INVALID, EDIT_HIDDEN};
use crate::model::meshes::pg_entries::{
    is_error, is_warning, INSTANCE_UNREADABLE, IN_GAME_SCOPE, NO_INSTANCE, PGP_ENV_SCALE,
    READING_JSON,
};
use crate::model::meshes::{
    alpha_line, display_path, overridden_text, plugins_line, shader_type_name, slot_name, Banner,
    MeshesModel, ScanTarget, LE_WARNING,
};
use crate::model::picker::{PickerPurpose, PickerSpec};
use eframe::egui;
use modscan::plugin_store::record_label;
use modscan::store::{NifRow, ShapeView, TexResolution, KIND_BSA, KIND_DATA};
use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::Arc;

// Meshes UI T7: status colours come from `ui::status` (rule 4.1); blue is the "derived" chip, not a status.
/// The left column's narrowest width.
const TREE_MIN: f32 = 200.0;
/// The NIF column's width before the user drags it.
const TREE_DEFAULT: f32 = 420.0;
/// The NIF edit panel's narrowest width, and the 3D view's narrowest beside it.
const EDIT_MIN: f32 = 300.0;
const EDIT_CENTRE_MIN: f32 = 240.0;
/// A side panel's frame adds its inner margin (`Frame::side_top_panel`, 8 + 8) to the width its range sets.
const PANEL_MARGIN_X: f32 = 16.0;
/// The edit panel's starting width.
const EDIT_DEFAULT: f32 = 380.0;
/// The left column's widest share of the window (T7 review Minor 1).
const TREE_MAX_SHARE: f32 = 0.4;

/// The In game / Source toggle's labels, the same in and out of Edit (Note GH1, rule 4.6).
pub const IN_GAME: &str = "In game";
pub const SOURCE: &str = "Source";
/// The Source side's hover while editing.
const EDITED_SOURCE: &str = "The edited source NIF, before PGPatcher";

/// Note GH1: the weak line for `n` source paths PGPatcher's JSON replaces at run time; it names the toggle as drawn.
pub fn pg_supplied_line(n: usize) -> String {
    let (s, verb) = if n == 1 { ("", "is") } else { ("s", "are") };
    format!("{n} texture path{s} {verb} replaced by PGPatcher at run time: switch to {IN_GAME} to see them")
}

// Test-hook counters, one per cost the frame must not pay again (thread-local, like `edit_panel`'s): each is bumped
// where the cost is, so a change that brings the cost back fails the test that reads it.
#[cfg(feature = "test-hooks")]
thread_local! {
    static WINNER_TEXTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FALLBACK_TEXTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PICKER_FOLDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PATH_FITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(feature = "test-hooks")]
fn bump(c: &'static std::thread::LocalKey<std::cell::Cell<usize>>) {
    c.with(|n| n.set(n.get() + 1));
}

/// Winning-mod lines this thread formatted (`winning_mods`, one per resolved slot).
#[cfg(feature = "test-hooks")]
pub fn winner_texts() -> usize {
    WINNER_TEXTS.with(std::cell::Cell::get)
}

/// Fallback kind titles this thread formatted for a shape card (`shapes_column`, one per card without a scanned card).
#[cfg(feature = "test-hooks")]
pub fn fallback_texts() -> usize {
    FALLBACK_TEXTS.with(std::cell::Cell::get)
}

/// Mod names this thread lower-cased for the picker's filter.
#[cfg(feature = "test-hooks")]
pub fn picker_folds() -> usize {
    PICKER_FOLDS.with(std::cell::Cell::get)
}

/// Paths this thread fitted to a width with `fit_middle` (a cache miss, once a row's text is cached).
#[cfg(feature = "test-hooks")]
pub fn path_fits() -> usize {
    PATH_FITS.with(std::cell::Cell::get)
}

/// Origin-name lookups this thread made for the rows' chips: one per row once indexed, one per name compared before.
#[cfg(feature = "test-hooks")]
pub fn mod_name_compares() -> usize {
    crate::model::meshes::mod_kind_probes()
}

mod curve;
mod edit_ctrl;
mod edit_extra;
mod edit_fields;
mod edit_panel;
#[cfg(feature = "physics")]
mod physics;
#[cfg(feature = "test-hooks")]
pub use edit_panel::{draft_text_builds, layout_rects, writes_builds, EditPanelRects};
mod skin_preview;
#[cfg(feature = "test-hooks")]
pub use skin_preview::{project_browse, project_filters};
mod txst_preview;
use crate::model::meshes::skin_preview::has_skin_card;
use skin_preview::SkinAct;
/// Problems listed under "Scan details"; the count is always shown.
const MAX_LISTED: usize = 200;

fn undo_ids() -> (egui::Id, egui::Id) {
    (
        egui::Id::unique("nif-undo-target"),
        egui::Id::unique("nif-undo-request"),
    )
}

/// The NIF history the shared Undo / Redo act on (Note GD4): what each can do, and the name of the step it would
/// undo or redo ("Set shader type").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoTarget {
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_label: Option<String>,
    pub redo_label: Option<String>,
}

/// A20 (owner option 1): which history the shared Undo / Redo (header, palette, Ctrl+Z / Ctrl+Y) act on now.
/// `Some` with the NIF history's state while a NIF edit is open in the Meshes view, `None` for Textures.
pub fn undo_target(ctx: &egui::Context) -> Option<UndoTarget> {
    if !super::header::meshes_view_active(ctx) {
        return None;
    }
    ctx.data(|d| d.get_temp::<Option<UndoTarget>>(undo_ids().0))
        .flatten()
}

/// Undoes (or redoes) the NIF edit when it is the [`undo_target`]; false means the Textures history is.
pub fn request_undo(ctx: &egui::Context, undo: bool) -> bool {
    if undo_target(ctx).is_none() {
        return false;
    }
    // Run at the next `show` (this frame's for the header and the keys, the next for the palette).
    ctx.data_mut(|d| d.insert_temp(undo_ids().1, undo));
    ctx.request_repaint();
    true
}

/// A hover sentence that depends on a value: built once per (`kind`, `value`), whatever widget shows it, and kept in
/// the context's temp data, so the entries are bounded by the distinct values seen.
pub(crate) fn shared_text(
    ctx: &egui::Context,
    kind: &'static str,
    value: impl std::hash::Hash + std::fmt::Debug,
    make: impl FnOnce() -> String,
) -> std::sync::Arc<str> {
    let id = egui::Id::NULL.with(("meshes-hover", kind, value));
    ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(id, || std::sync::Arc::<str>::from(make()))
            .clone()
    })
}

/// `shared_text` as the tooltip (lazy, rule 9.3) and the AccessKit description of `r`; `on_hover_ui` sets no
/// description. A static sentence uses `on_hover_text`, which sets both.
pub(crate) fn shared_hover(
    r: egui::Response,
    kind: &'static str,
    value: impl std::hash::Hash + std::fmt::Debug,
    make: impl FnOnce() -> String,
) -> egui::Response {
    let text = shared_text(&r.ctx, kind, value, make);
    r.ctx
        .accesskit_node_builder(r.id, |n| n.set_description(&*text));
    r.on_hover_ui(move |ui| {
        ui.label(&*text);
    })
}

pub fn show(ui: &mut egui::Ui, m: &mut MeshesModel) {
    let (target, request) = undo_ids();
    match ui.ctx().data_mut(|d| d.remove_temp::<bool>(request)) {
        Some(true) => {
            m.undo_edit();
        }
        Some(false) => {
            m.redo_edit();
        }
        None => {}
    }
    draw(ui, m);
    // After the draw: the panel may have opened or closed the edit.
    let state = m.edit.as_ref().map(|e| UndoTarget {
        can_undo: e.history.can_undo(),
        can_redo: e.history.can_redo(),
        undo_label: e.history.undo_label().map(str::to_string),
        redo_label: e.history.redo_label().map(str::to_string),
    });
    ui.ctx().data_mut(|d| d.insert_temp(target, state));
}

fn draw(ui: &mut egui::Ui, m: &mut MeshesModel) {
    if bar_has_content(m) {
        super::panel_ids::top(ui, "meshes-bar").show(ui, |ui| bar(ui, m));
    }
    // Meshes UI T7 (rule 2.3): the column leaves the 3D view its minimum, and the edit panel its own while editing;
    // on a window too small for all three the minimum wins.
    // The width the edit panel wants, not the one a narrow window left it: the column would take the difference and keep
    // it. Only while it is dragged is that the drawn width.
    // shortcut: this cap is one frame stale during the drag; use the panel's response if the 3D view's dip below its
    // minimum for that frame shows.
    let moving = super::panel_ids::panel_id(ui.ctx(), "meshes-edit")
        .and_then(|id| ui.ctx().read_response(super::panel_ids::resize_id(id)))
        .is_some_and(|r| r.dragged() || r.drag_stopped());
    let drawn = super::panel_ids::panel_rect(ui.ctx(), "meshes-edit").filter(|_| moving);
    let edit_w = drawn
        .map(|r| r.width())
        .or_else(|| super::chosen_width(ui.ctx(), "meshes-edit"))
        .unwrap_or(EDIT_DEFAULT)
        .max(EDIT_MIN);
    let others = EDIT_CENTRE_MIN + if m.edit.is_some() { edit_w } else { 0.0 };
    // T7 review Minor 1 (controller ruling): also at most ~40% of the width, so the 3D view gets the slack.
    let avail = ui.available_width();
    let max = (avail - others - PANEL_MARGIN_X)
        .min(TREE_MAX_SHARE * avail)
        .max(TREE_MIN);
    let panel = super::panel_ids::left(ui, "meshes-tree").size_range(TREE_MIN..=max);
    let mut pick = None;
    super::chosen_width_panel(ui, "meshes-tree", TREE_DEFAULT, panel, |ui| {
        pick = tree(ui, m)
    });
    if m.edit.is_some() {
        // The 3D view keeps at least EDIT_CENTRE_MIN; when the window is too small the panel's minimum wins.
        let max = (ui.available_width() - EDIT_CENTRE_MIN - PANEL_MARGIN_X).max(EDIT_MIN);
        let panel = super::panel_ids::right(ui, "meshes-edit").size_range(EDIT_MIN..=max);
        super::chosen_width_panel(ui, "meshes-edit", EDIT_DEFAULT, panel, |ui| {
            edit_panel::panel(ui, m)
        });
    } else {
        ui.skip_ahead_auto_ids(1);
    }
    // Note HS15: after the edit panel, so a field the click ended the typing in commits to the shape it belongs to.
    if let Some(s) = pick {
        m.select_edit(s);
    }
    egui::CentralPanel::default().show(ui, |ui| detail(ui, m));
    scan_dialogs(ui.ctx(), m);
}

fn chip(ui: &mut egui::Ui, color: egui::Color32, text: &str) -> egui::Response {
    ui.label(egui::RichText::new(text).small().color(color))
}

/// The hover of In game / Source while the scan's result is not there.
pub const SIDE_WAITS: &str = "The scan has not finished. Scan again to switch sides.";
/// The same hover while the scan runs.
pub const SIDE_SCANNING: &str = "The scan is running. The sides can be switched when it ends.";
/// The disabled Scan row's name when no source is chosen.
pub const SCAN_NEEDS_SOURCE: &str = "Scan: choose an instance first";
/// The disabled Scan row's name when the instance's profile is empty or not listed.
pub const SCAN_NEEDS_PROFILE: &str = "Scan: choose a profile first";
/// The hover of Choose… and Scan a folder… while a scan runs.
pub const SCAN_RUNNING_HOVER: &str = "A scan is running. Wait for it, or cancel it.";

/// The header's "MO2…" button (Note AM): a popup with the instance and its Choose…, the profiles, Scan a folder…
/// and Scan or Cancel. A click inside keeps it open; a click outside or Esc closes it.
pub fn mo2_button(ui: &mut egui::Ui, m: &mut MeshesModel) -> egui::Response {
    let hover = m.source_text();
    super::path_picker::menu(ui, "MO2…", |ui| mo2_menu(ui, m))
        .response
        .on_hover_text(hover)
}

/// What the "MO2…" button's popup holds.
pub(super) fn mo2_menu(ui: &mut egui::Ui, m: &mut MeshesModel) {
    let (idle, off) = (!m.scanning(), m.picker.off());
    let pick = |ui: &mut egui::Ui, label: &str| {
        let r = ui.add_enabled(idle && off.is_none(), egui::Button::new(label));
        (if let Some(why) = off {
            r.on_disabled_hover_text(why)
        } else if !idle {
            r.on_disabled_hover_text(SCAN_RUNNING_HOVER)
        } else {
            r
        })
        .clicked()
    };
    ui.horizontal(|ui| {
        let shown = match &m.target {
            Some(ScanTarget::Mo2 { root, .. }) => format!("Instance: {}", root.display()),
            _ => "Instance: none".into(),
        };
        ui.label(shown);
        if pick(ui, "Choose…") {
            m.picker.request(
                ui.ctx(),
                PickerPurpose::ChooseMo2,
                None,
                PickerSpec::folder(),
            );
        }
    });
    if let Some(ScanTarget::Mo2 { root, profile }) = m.target.clone() {
        ui.label("Profile:");
        let mut picked = None;
        ui.add_enabled_ui(idle, |ui| {
            for p in m.profiles() {
                if ui.selectable_label(*p == profile, p).clicked() && *p != profile {
                    picked = Some(p.clone());
                }
            }
        });
        if let Some(p) = picked {
            m.use_instance(root, p);
        }
    }
    ui.separator();
    if pick(ui, "Scan a folder…") {
        m.picker.request(
            ui.ctx(),
            PickerPurpose::ScanFolder,
            None,
            PickerSpec::folder(),
        );
    }
    if m.scanning() {
        if ui.button("Cancel").clicked() {
            m.cancel_scan();
        }
    } else {
        // The row's name is its text, so the disabled rows are named for what is missing.
        let (label, why) = match &m.target {
            None => (
                SCAN_NEEDS_SOURCE,
                Some("Choose an MO2 instance, or scan a folder, then scan."),
            ),
            Some(ScanTarget::Mo2 { profile, .. })
                if profile.is_empty()
                    || !m.profiles().iter().any(|p| p.eq_ignore_ascii_case(profile)) =>
            {
                (
                    SCAN_NEEDS_PROFILE,
                    Some("Pick one of the instance's profiles above, then scan."),
                )
            }
            Some(_) => ("Scan", None),
        };
        let r = ui.add_enabled(
            why.is_none(),
            egui::Button::new(egui::RichText::new(label).strong()),
        );
        let r = match why {
            Some(why) => r.on_disabled_hover_text(why),
            None => r,
        };
        if r.clicked() {
            m.request_scan();
        }
    }
}

/// The scan's progress and ETA with its Cancel, while a scan runs: shared by the Meshes view's bar and the Textures
/// view's scan row.
pub fn scan_controls(ui: &mut egui::Ui, m: &mut MeshesModel) {
    ui.horizontal_wrapped(|ui| {
        if m.scanning() {
            super::name_input(ui.spinner(), "Scanning mods");
            if let (Some((_, done, total)), Some(text)) =
                (m.progress, m.scan_line(std::time::Instant::now()))
            {
                let frac = if total == 0 {
                    0.0
                } else {
                    done as f32 / total as f32
                };
                ui.add(egui::ProgressBar::new(frac).desired_width(260.0).text(text));
            }
            if ui.button("Cancel").clicked() {
                m.cancel_scan();
            }
        }
    });
}

/// The Textures view draws its scan row only when it has something to show (Note AM: the source moved to MO2…).
pub fn scan_row_shown(m: &MeshesModel) -> bool {
    m.scanning() || !m.status.is_empty() || m.error.is_some()
}

/// The Textures view's scan row: the progress, the status, and an error. The details, banners and plugin references
/// stay in the Meshes view.
pub fn scan_row(ui: &mut egui::Ui, m: &mut MeshesModel) {
    if m.scanning() {
        scan_controls(ui, m);
    }
    if !m.status.is_empty() {
        ui.weak(&m.status);
    }
    if let Some(e) = m.error.clone() {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(ui.visuals().error_fg_color, e);
            if ui.small_button("Dismiss").clicked() {
                m.error = None;
            }
        });
    }
}

/// Whether `bar` draws anything; an empty bar strip is not drawn (layout v2 ask). Keep in step with `bar`.
fn bar_has_content(m: &MeshesModel) -> bool {
    let details = m.report.as_ref().is_some_and(|r| {
        !r.notes.is_empty()
            || !r.missing_mods.is_empty()
            || !r.problems.is_empty()
            || r.plugins.is_some()
    });
    m.scanning() || !m.status.is_empty() || details || m.error.is_some() || m.banner.is_some()
}

fn bar(ui: &mut egui::Ui, m: &mut MeshesModel) {
    if m.scanning() {
        scan_controls(ui, m);
    }
    if !m.status.is_empty() {
        ui.label(&m.status);
    }
    if let Some(r) = &m.report {
        if !r.notes.is_empty()
            || !r.missing_mods.is_empty()
            || !r.problems.is_empty()
            || r.plugins.is_some()
        {
            egui::CollapsingHeader::new("Scan details")
                .id_salt("meshes-scan-details")
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(160.0)
                        .show(ui, |ui| {
                            if let Some(p) = &r.plugins {
                                ui.label(plugins_line(p));
                                for (plugin, msg) in p.problems.iter().take(MAX_LISTED) {
                                    ui.label(format!("Plugin {plugin}: {msg}"));
                                }
                                if p.problems.len() > MAX_LISTED {
                                    ui.label(format!(
                                        "… and {}",
                                        counted(
                                            p.problems.len() - MAX_LISTED,
                                            "more plugin problem",
                                            "more plugin problems"
                                        )
                                    ));
                                }
                            }
                            for n in &r.notes {
                                ui.label(format!("Note: {n}"));
                            }
                            for n in &r.missing_mods {
                                ui.label(format!("Missing mod folder: {n}"));
                            }
                            for (at, msg) in r.problems.iter().take(MAX_LISTED) {
                                ui.label(format!("{at}: {msg}"));
                            }
                            if r.problems.len() > MAX_LISTED {
                                ui.label(format!("… and {} more", r.problems.len() - MAX_LISTED));
                            }
                        });
                });
        }
    }
    if let Some(e) = m.error.clone() {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(ui.visuals().error_fg_color, e);
            if ui.small_button("Dismiss").clicked() {
                m.error = None;
            }
        });
    }
    if let Some(b) = m.banner.clone() {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(ui.visuals().warn_fg_color, b.text());
            match b {
                Banner::PgpRunning => {
                    if ui.button("Retry").clicked() {
                        m.request_scan();
                    }
                }
                Banner::PgpIncomplete(_) => {}
            }
        });
    }
}

/// Whether the button about to be added to this cell is drawn on a fill: it is pointed at or has the focus.
fn row_filled(ui: &egui::Ui) -> bool {
    let id = ui.next_auto_id();
    ui.rect_contains_pointer(ui.max_rect()) || ui.memory(|m| m.has_focus(id))
}

/// A NIF row's text: the path with its `meshes/` dimmed, so a row like `!ube/…` reads as a path (review C17).
/// `filled`: the row is chosen or `row_filled`; the dimmed colour is under 4.5:1 on those fills (Note KH1).
fn nif_label(ui: &egui::Ui, path: &str, filled: bool) -> egui::text::LayoutJob {
    let rest = display_path(path);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    // PLACEHOLDER takes the widget's own text colour, so a selected row keeps egui's selected colour.
    let start = match filled {
        true => egui::Color32::PLACEHOLDER,
        false => ui.visuals().weak_text_color(),
    };
    job.append(
        &path[..path.len() - rest.len()],
        0.0,
        egui::TextFormat::simple(font.clone(), start),
    );
    job.append(
        rest,
        0.0,
        egui::TextFormat::simple(font, egui::Color32::PLACEHOLDER),
    );
    job
}

/// The laid-out width of `text` on one line.
fn text_width(ui: &egui::Ui, text: &str, font: &egui::FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE)
        .size()
        .x
}

/// `text` as it is when it fits `width`, else cut in the middle (`elide_middle`) to the longest that fits: a binary
/// search on the character count, one layout per probe (review E23). The width is not strictly monotonic in the
/// count at `elide_middle`'s fallback edge, so the best fit probed is kept; `…` when not even one character fits.
pub(super) fn fit_middle(ui: &egui::Ui, text: &str, font: &egui::FontId, width: f32) -> String {
    #[cfg(feature = "test-hooks")]
    bump(&PATH_FITS);
    if text_width(ui, text, font) <= width {
        return text.to_string();
    }
    let (mut lo, mut hi) = (1, text.chars().count());
    let mut best: Option<String> = None;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let cut = crate::ui::header::elide_middle(text, mid);
        if text_width(ui, &cut, font) <= width {
            best = Some(cut);
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    best.unwrap_or_else(|| "…".to_string())
}

/// The fitted paths the list kept, in the context's temp data. Keyed by the path, under a stamp of width, font, display
/// scale and font-definitions generation: a changed stamp clears every entry, and so does reaching `FIT_CACHE_MAX`
/// paths, so the cache stays bounded however far the list scrolls (Note IX).
#[derive(Clone, Default)]
struct FitCache {
    stamp: Option<(u32, egui::FontId, u32, u64)>,
    fits: HashMap<String, Arc<str>>,
}

/// More than a screenful of rows, far fewer than a scan's.
const FIT_CACHE_MAX: usize = 1024;

/// `fit_middle` of `text`, kept: a settled frame fits no path, and the shown label is what `fit_middle` returns.
/// One cache per `list`: each has its own width.
pub(super) fn fit_cached(
    ui: &egui::Ui,
    list: &'static str,
    text: &str,
    font: &egui::FontId,
    width: f32,
) -> Arc<str> {
    let stamp = (
        width.to_bits(),
        font.clone(),
        ui.pixels_per_point().to_bits(),
        crate::fonts::generation(ui.ctx()),
    );
    let id = egui::Id::unique(("fitted-paths", list));
    // The layout runs outside the data lock: it takes the context's own.
    let kept = ui.data_mut(|d| {
        let c = d.get_temp_mut_or_insert_with(id, FitCache::default);
        if c.stamp.as_ref() != Some(&stamp) {
            c.fits.clear();
            c.stamp = Some(stamp);
        }
        c.fits.get(text).cloned()
    });
    kept.unwrap_or_else(|| {
        let fit: Arc<str> = fit_middle(ui, text, font, width).into();
        ui.data_mut(|d| {
            let c = d.get_temp_mut_or_insert_with(id, FitCache::default);
            if c.fits.len() >= FIT_CACHE_MAX {
                c.fits.clear();
            }
            c.fits.insert(text.to_owned(), fit.clone());
        });
        fit
    })
}

/// `text` on one line, cut in the middle where it does not fit, so a path keeps its file name. The whole text is its
/// name, and its hover when cut (rule 3.4).
pub(super) fn middle_label(
    ui: &mut egui::Ui,
    list: &'static str,
    text: &str,
    style: egui::TextStyle,
    strong: bool,
) {
    let font = style.resolve(ui.style());
    let shown = fit_cached(ui, list, text, &font, ui.available_width());
    let t = egui::RichText::new(&*shown).font(font);
    let label = egui::Label::new(if strong { t.strong() } else { t });
    let r = ui.add(label.truncate().show_tooltip_when_elided(false));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    if *shown != *text {
        r.on_hover_ui(|ui| {
            ui.label(text);
        });
    }
}

/// The width the Mod column needs for the longest mod name, cached by scan and font size (the names change only with
/// a scan).
fn widest_mod(ui: &egui::Ui, m: &MeshesModel, font: &egui::FontId) -> f32 {
    let key = ui.scope_id().with("meshes-mod-w");
    let stamp = (m.mods_rev, font.clone(), ui.pixels_per_point().to_bits());
    if let Some((s, w)) = ui.data_mut(|d| d.get_temp::<((u64, egui::FontId, u32), f32)>(key)) {
        if s == stamp {
            return w;
        }
    }
    let w = m
        .mods
        .iter()
        .map(|r| text_width(ui, &r.name, font))
        .fold(0.0, f32::max);
    ui.data_mut(|d| d.insert_temp(key, (stamp, w)));
    w
}

/// A filter over the list: framed while off too, else it reads as plain text (rule 6.5).
fn filter_button<'a>(on: bool, text: impl egui::IntoAtoms<'a>) -> egui::Button<'a> {
    egui::Button::selectable(on, text).frame_when_inactive(true)
}

/// One cell of a list row: `width` wide, its text cut to fit (rule 3.6), drawn left to right.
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

/// Note GC (owner, supersedes GUI tweaks G9's mods tree): one flat list of meshes, Path | Mod | status chips, with
/// one search box and the filter chips over it.
fn tree(ui: &mut egui::Ui, m: &mut MeshesModel) -> Option<Selection> {
    // Meshes UI T7 (rule 3.2): thin bars that stay visible without hover, for every list in this column.
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    // Rule 3.6: long paths and mod names are cut, not let widen the column.
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    // Meshes UI T2 (owner decision 2): while Edit is open the column stays on the shapes, the only way to pick one.
    let locked = m.edit.is_some();
    let can = m.selected_row().is_some() && !locked;
    if locked {
        m.shapes_col = true;
    } else if !can {
        m.shapes_col = false;
    }
    // Note GH4: the column is named for what it lists, never for the view tab; the toggle names the file it opens.
    let toggle = match m.selected_row() {
        Some(n) => format!(
            "Shapes of {}",
            display_path(&n.path)
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
        ),
        None => "Shapes".to_string(),
    };
    ui.horizontal(|ui| {
        ui.heading("NIFs");
        let on = m.shapes_col;
        let r = ui.add_enabled(can, egui::Button::selectable(on, toggle));
        let r = r.on_disabled_hover_text(if locked {
            "Close Edit to see the mesh list"
        } else {
            "Select a mesh first"
        });
        let r = r.on_hover_text("Show the shape list instead of the mesh list");
        if r.clicked() {
            m.shapes_col = !on;
        }
    });
    if m.shapes_col {
        return shapes_column(ui, m);
    }
    if m.poll_rows() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
    }
    if m.mods.is_empty() {
        // A panel shrinks to what it holds.
        ui.take_available_width();
        ui.label("No scan yet.");
        return None;
    }
    let r = ui.add(
        egui::TextEdit::singleline(&mut m.search)
            .margin(crate::look::TEXT_EDIT_MARGIN)
            .hint_text("Search paths and mods")
            .desired_width(f32::INFINITY),
    );
    super::name_input(r, "Search paths and mods");
    mod_picker(ui, m);
    let project = m.project_nifs();
    // Note GH3: the pill's read runs on a worker and `poll` takes it; no pill until it lands.
    if m.project_reading() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
    }
    ui.horizontal_wrapped(|ui| {
        // Note GH3: the This project pill comes first; it combines with the chips, the picker and the search.
        if let Some((pm, nifs)) = &project {
            let r = ui
                .add(filter_button(
                    m.project_on,
                    format!("This project {}", nifs.len()),
                ))
                .on_hover_ui(|ui| {
                    ui.label(match pm {
                        Some(name) => format!("Only the NIFs with a copy in {name}"),
                        None => "Only the NIFs that use the opened folder's textures".into(),
                    });
                });
            if r.clicked() {
                m.project_on = !m.project_on;
            }
        }
        for f in crate::model::meshes::NifFilter::ALL {
            // Note GC: every row of "Any mod" wins, so Wins is offered only with a picked mod.
            if f == crate::model::meshes::NifFilter::Wins && m.selected_mod.is_none() {
                continue;
            }
            let r = ui.add(filter_button(m.filter == f, f.label()));
            if f == crate::model::meshes::NifFilter::Wins {
                r.clone()
                    .on_hover_text("NIFs where this mod's copy is the one the game loads.");
            }
            if r.clicked() {
                m.filter = f;
            }
        }
        // The texture chip (Note GC): set by "Show in Meshes"; its ✕ clears it.
        if let Some((tex, users)) = &m.tex_filter {
            let waiting = users.is_none();
            let chip = egui::Button::selectable(true, format!("Uses {tex} ✕")).truncate();
            let r = ui
                .add(chip)
                .on_hover_text("Show every mesh again, not only those that use this texture");
            // Note GC15: an unsettled store reads no users, so the chip waits instead of emptying the list.
            if waiting {
                ui.weak("cuts the list after a completed scan");
            }
            if r.clicked() {
                m.set_tex_filter(None);
            }
        }
    });
    // Review E16: the list names the scan it comes from; truncate() keeps the full line on hover and as the name.
    let line = m.scan_source_line();
    if !line.is_empty() {
        ui.add(egui::Label::new(egui::RichText::new(line).weak()).truncate());
    }
    if m.selected_mod.is_none() && m.rows_loading() {
        ui.weak("Reading the scan…");
        return None;
    }
    let visible = m.visible_nifs();
    // Rule 6.2: the filters hide rows and never deselect, so say when the selected NIF is one of the hidden.
    ui.weak(if m.selection_hidden() {
        format!(
            "{} of {} (the selected NIF is hidden by the filters)",
            crate::model::thousands(visible.len()),
            counted(m.listed(), "NIF", "NIFs")
        )
    } else {
        format!(
            "{} of {}",
            crate::model::thousands(visible.len()),
            counted(m.listed(), "NIF", "NIFs")
        )
    });
    if visible.is_empty() && m.has_rows() {
        ui.label("No mesh matches the search and the filters.");
        if ui.button("Clear search and filters").clicked() {
            m.search.clear();
            m.filter = crate::model::meshes::NifFilter::All;
            // Only a pill on show was filtering.
            m.project_on &= project.is_none();
            m.set_tex_filter(None);
        }
        return None;
    }
    let row_h = ui.spacing().interact_size.y;
    // Rule 3.7: a few pixels short of the column, so a full row never flips the scroll bar.
    let gap = ui.spacing().item_spacing.x;
    let w = ui.available_width() - 8.0 - 2.0 * gap;
    let font = egui::TextStyle::Body.resolve(ui.style());
    // Review E23: the Mod column takes what its longest name needs, up to the old cap; the Path takes the rest.
    let pad = 2.0 * ui.spacing().button_padding.x + ui.spacing().item_spacing.x;
    // Under Any mod no row has the Wins chip (Note KF), so the mod names get that room.
    let (mod_share, chip_share) = match m.selected_mod {
        None => (0.3, 0.2),
        Some(_) => (0.25, 0.25),
    };
    let mod_w = (mod_share * w)
        .min(720.0 * mod_share)
        .min(widest_mod(ui, m, &font) + pad);
    let chips_w = (chip_share * w).min(800.0 * chip_share);
    let path_w = (w - mod_w - chips_w).max(0.0);
    let text_w = (path_w - 2.0 * ui.spacing().button_padding.x).max(0.0);
    // Note GH3: with the pill on, a project row names the project mod, and the path's winner on hover when another
    // mod wins it (read off the row: the shown copy may be the project mod's losing one).
    let project_mod = project
        .filter(|_| m.project_on)
        .and_then(|(pm, nifs)| Some((pm?, nifs)));
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt("meshes-tree-scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, visible.len(), |ui, range| {
            for &i in &visible[range] {
                let (n, origin) = m.nif_at(i);
                ui.horizontal(|ui| {
                    let r = cell(ui, path_w, |ui| {
                        let shown = fit_cached(ui, "meshes", &n.path, &font, text_w);
                        let on = m.selected_nif == Some(n.copy_id);
                        let filled = on || row_filled(ui);
                        // The growing part keeps the path at the left edge.
                        let b = egui::Button::selectable(
                            on,
                            (nif_label(ui, &shown, filled), egui::Atom::grow()),
                        )
                        .gap(0.0)
                        .min_size(egui::vec2(path_w, 0.0));
                        let r = ui.add(b);
                        // The name stays the full path when the shown text is cut (rule 3.4, 8.1).
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Button, true, on, &n.path)
                        });
                        r
                    });
                    // Rules 3.4, 9.3: the whole path on hover, built only while hovered.
                    if r.on_hover_ui(|ui| {
                        ui.label(n.path.as_str());
                    })
                    .clicked()
                    {
                        picked = Some(n.copy_id);
                    }
                    match &project_mod {
                        Some((pm, nifs)) if nifs.contains(&n.path) => {
                            let r = cell(ui, mod_w, |ui| ui.weak(pm.as_str()));
                            let winner = match n.wins {
                                true => Some(origin),
                                false => n.overridden_by.as_deref(),
                            };
                            if let Some(w) = winner.filter(|w| w != pm) {
                                r.on_hover_ui(|ui| {
                                    ui.label(format!("wins: {w}"));
                                });
                            }
                        }
                        _ => {
                            cell(ui, mod_w, |ui| ui.weak(origin));
                        }
                    }
                    cell(ui, chips_w, |ui| chips_cell(ui, m, n, origin));
                });
            }
        });
    // While a scan runs or the store is not settled (a cancelled or failed scan) the store's winner tables are being
    // rewritten or left unfinished: the selection waits for the result.
    if let Some(c) = picked.filter(|_| m.store_settled()) {
        m.select_nif(c);
    }
    None
}

/// The mod picker (Note GC): "Any mod" lists every path's winner; a mod lists its own copies. Greyed while a scan
/// runs or the store is not settled (a cancelled or failed scan), as the list's selection is. Note GK: a filter box
/// on top, focused when the list opens, narrows the mods to
/// those holding every typed word (any case); Enter picks the first match.
fn mod_picker(ui: &mut egui::Ui, m: &mut MeshesModel) {
    let text = match m.selected_mod {
        Some(id) => m.mod_name(id).to_string(),
        None => "Any mod".to_string(),
    };
    let mut pick = None;
    let query_id = egui::Id::unique("meshes-mod-picker-filter");
    let pass = ui.ctx().cumulative_pass_nr();
    // Rule 3.5: the combo's width is a minimum, so it gets an exact slot.
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui(size, |ui| {
        ui.add_enabled_ui(m.store_settled(), |ui| {
            let r = egui::ComboBox::from_id_salt("meshes-mod-picker")
                .selected_text(text)
                .width(size.x)
                .truncate()
                // A click in the filter box keeps the list open; a pick closes it below.
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui_036(ui, |ui| {
                    // (text, last pass drawn): a list not drawn at the last pass has just opened.
                    let (mut q, fresh) = match ui.data(|d| d.get_temp::<(String, u64)>(query_id)) {
                        Some((q, p)) if p + 1 == pass => (q, false),
                        _ => (String::new(), true),
                    };
                    // `changed()` is also set by a Backspace in an empty box, so the text itself is compared.
                    let before = egui::util::hash(&q);
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut q)
                            .margin(crate::look::TEXT_EDIT_MARGIN)
                            .hint_text("Filter: words of the mod name")
                            .desired_width(f32::INFINITY),
                    );
                    let r = super::name_input(r, "Filter mods by name");
                    if fresh {
                        r.request_focus();
                    }
                    ui.data_mut(|d| d.insert_temp(query_id, (q.clone(), pass)));
                    let hits = picker_hits(ui, m, &q);
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        pick = hits.first().map(|&i| Some(m.mods[i as usize].id));
                    }
                    // Only the rows in view are drawn; row 0 is "Any mod", row n the (n-1)th hit. The box above stays
                    // put, so the list takes what the popup's height leaves (the popup's own scroll never engages).
                    let row_h = ui.spacing().interact_size.y;
                    let room =
                        ui.spacing().combo_height - r.rect.height() - ui.spacing().item_spacing.y;
                    let mut list = egui::ScrollArea::vertical()
                        .id_salt("meshes-mod-picker-list")
                        .max_height((room - 4.0).max(row_h))
                        .auto_shrink([false, true]);
                    // A changed filter starts the list at its first hit (Note IY5).
                    if r.changed() && egui::util::hash(&q) != before {
                        list = list.vertical_scroll_offset(0.0);
                    }
                    list.show_rows(ui, row_h, hits.len() + 1, |ui, range| {
                        for row in range {
                            let (on, name, id) = match row.checked_sub(1) {
                                None => (m.selected_mod.is_none(), "Any mod", None),
                                Some(h) => {
                                    let hit = &m.mods[hits[h] as usize];
                                    (
                                        m.selected_mod == Some(hit.id),
                                        hit.name.as_str(),
                                        Some(hit.id),
                                    )
                                }
                            };
                            if ui.selectable_label(on, name).clicked() {
                                pick = Some(id);
                            }
                        }
                    });
                    if hits.is_empty() && !q.trim().is_empty() {
                        ui.weak("No mod name has every word");
                    }
                    if pick.is_some() {
                        ui.close();
                    }
                })
                .response;
            super::name_input(r, "Mod filter")
                .on_disabled_hover_text("Available after the scan finishes");
        });
    });
    match pick {
        Some(Some(id)) if m.selected_mod != Some(id) => m.select_mod(id),
        Some(None) if m.selected_mod.is_some() => m.any_mod(),
        _ => {}
    }
}

/// The picker's matches: indices into `mods` of the mods holding every typed word (any case), in list order.
struct PickerHits {
    /// `mods_rev` and the list's length when built (a reload advances the first).
    rev: (u64, usize),
    query: String,
    idx: Arc<Vec<u32>>,
}

/// The picker's matches for `query`, kept in the context's temp data under the list's revision and the query text: a
/// reload or an edited query builds them again, nothing else does (Note IX). An empty query folds no name.
fn picker_hits(ui: &egui::Ui, m: &MeshesModel, query: &str) -> Arc<Vec<u32>> {
    let id = egui::Id::unique("meshes-mod-picker-hits");
    let rev = (m.mods_rev, m.mods.len());
    let kept = ui.data(|d| d.get_temp::<Arc<PickerHits>>(id));
    if let Some(k) = kept.filter(|k| k.rev == rev && k.query == query) {
        return k.idx.clone();
    }
    let lower = query.to_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let idx: Arc<Vec<u32>> = Arc::new(
        m.picker_indices()
            .filter(|&i| {
                words.is_empty() || {
                    #[cfg(feature = "test-hooks")]
                    bump(&PICKER_FOLDS);
                    let n = m.mods[i].name.to_lowercase();
                    words.iter().all(|w| n.contains(w))
                }
            })
            .map(|i| i as u32)
            .collect(),
    );
    let built = Arc::new(PickerHits {
        rev,
        query: query.to_owned(),
        idx: idx.clone(),
    });
    ui.data_mut(|d| d.insert_temp(id, built));
    idx
}

/// A row's chips, warnings first (Note GC16): the problem, LE, the edit badge, the status, a
/// PGPatcher copy, then the mod's own chips (a BSA, the game Data folder). Each is
/// (colour, the short text the row shows, the full text).
fn row_chips(
    vis: &egui::Visuals,
    m: &MeshesModel,
    n: &NifRow,
    origin: &str,
) -> Vec<(egui::Color32, &'static str, &'static str)> {
    // Note KH1: the text colours, not the dots'.
    let (amber, red, green) = (
        vis.warn_fg_color,
        vis.error_fg_color,
        super::status::green_text(vis.dark_mode),
    );
    // A blue of its own: the link colour reads as something to click. The neutral chips are small, so not weak (RJ9).
    let blue = match vis.dark_mode {
        true => egui::Color32::from_rgb(90, 140, 220),
        false => egui::Color32::from_rgb(55, 85, 175),
    };
    let grey = vis.text_color();
    let mut v = Vec::new();
    if n.problem.is_some() {
        v.push((red, "Problem", "Problem"));
    }
    if n.le_mesh {
        v.push((amber, "LE", "LE"));
    }
    if let Some(b) = m
        .doc_badges
        .get(&crate::model::meshes::nif_edit::badge_key(&n.path))
        .copied()
    {
        let color = match b {
            DocBadge::Pending => amber,
            DocBadge::Exported => green,
            DocBadge::Conflict => red,
        };
        v.push((color, b.chip(), b.chip()));
    }
    let status = n.status_label();
    if n.wins {
        // Under Any mod every row wins (Note GC7).
        if m.selected_mod.is_some() {
            v.push((green, status, status));
        }
    } else if n.patched_in_game {
        v.push((blue, "In game", status));
    } else {
        v.push((grey, status, status));
    }
    if n.derived {
        v.push((blue, "PGPatcher", "PGPatcher"));
    }
    // The origin's kind from the model's index (first exact name, every origin `Store::mods` lists; Note IX).
    match m.mod_kind(origin) {
        Some(KIND_BSA) => v.push((grey, "BSA", "BSA")),
        Some(KIND_DATA) => v.push((grey, "game Data", "game Data")),
        _ => {}
    }
    v
}

/// Draws a row's chips in its cell; those past the cell's edge are cut, so hovering the cell lists every chip in
/// full, with the copies and the problem's text (rules 3.4, 9.3). A shortened chip keeps its full text as its
/// AccessKit name (rule 8.1).
fn chips_cell(ui: &mut egui::Ui, m: &MeshesModel, n: &NifRow, origin: &str) {
    let chips = row_chips(ui.visuals(), m, n, origin);
    for &(color, short, full) in &chips {
        let r = chip(ui, color, short);
        if short != full {
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, full));
        }
    }
    let cover = ui.interact(
        ui.max_rect(),
        ui.scope_id().with("row-chips"),
        egui::Sense::hover(),
    );
    if chips.is_empty() && n.n_copies < 2 {
        return;
    }
    cover.on_hover_ui(|ui| {
        for &(color, _, full) in &chips {
            ui.label(egui::RichText::new(full).color(color));
        }
        if let Some(by) = &n.overridden_by {
            ui.weak(format!("Overridden by {by} · {} copies", n.n_copies));
        } else if n.n_copies > 1 {
            ui.weak(format!("{} copies", n.n_copies));
        }
        if let Some(p) = &n.problem {
            ui.weak(p);
        }
    });
}

fn detail(ui: &mut egui::Ui, m: &mut MeshesModel) {
    #[cfg(feature = "physics")]
    m.end_stale_physics();
    let row = m.selected_row().cloned();
    if row.is_none() && m.edit.is_none() && m.shapes.is_empty() {
        ui.centered_and_justified(|ui| ui.label("Select a NIF."));
        return;
    }
    // B-P33: non-finite controller times get no clock and no slider, only a line.
    let invalid = m.edit.as_ref().is_some_and(|e| e.anim_invalid());
    // No clock controls In game (simulated): the clock is paused there (F21).
    let anim = m.v3.nif_view && m.view_source && (m.v3.clock.is_some() || invalid);
    // Note GH6 (N6): the lines above the 3D view scroll when the window is short, so the frame keeps its minimum.
    // A copy the scan could not read has no 3D frame: its problem stands there instead (Note KF).
    let unreadable = m.edit.is_none() && m.shown_unreadable();
    let cap = match unreadable {
        true => ui.available_height(),
        false => head_cap(ui, anim),
    };
    ui.scope(|ui| {
        ui.spacing_mut().scroll = crate::look::thin_scroll();
        egui::ScrollArea::vertical()
            .id_salt("meshes-detail-head")
            .max_height(cap)
            .auto_shrink([false, true])
            .show(ui, |ui| detail_head(ui, m, row.as_ref()));
    });
    if unreadable {
        return;
    }
    // v2 B3: the controls first (a click this frame is ticked this frame), then the tick, then the 3D view, whose
    // request_frame then carries the new time and materials: one Render per frame.
    if anim {
        super::panel_ids::bottom(ui, "meshes-3d-anim")
            .frame(egui::Frame::new())
            .resizable(false)
            .show(ui, |ui| {
                if invalid {
                    ui.colored_label(ui.visuals().warn_fg_color, ANIM_INVALID);
                } else {
                    super::viewport3d::clock_controls(ui, &mut m.v3);
                }
            });
    } else {
        ui.skip_ahead_auto_ids(1);
    }
    #[cfg(feature = "physics")]
    physics::panel(ui, m);
    // One step per frame: a discarded first pass must not advance the clock twice.
    let dt = if ui.ctx().current_pass_index() == 0 {
        ui.input(|i| i.stable_dt)
    } else {
        0.0
    };
    m.tick_anim(dt);
    #[cfg(feature = "physics")]
    m.tick_physics(dt);
    m.v3.solo = m.edit.as_ref().is_some_and(|e| e.solo);
    let image = super::viewport3d::show(ui, &mut m.v3);
    // Note GH9 (Q1): a plain right-click on the frame while a NIF edit is open. egui opens a context menu only on a
    // secondary click, not a drag, so the right-drag orbit and the Shift+right-drag sun are untouched.
    if let Some(r) = image.filter(|_| m.edit.is_some()) {
        if r.secondary_clicked() {
            m.refresh_export_record();
        }
        r.context_menu(|ui| quick_export_menu(ui, m));
    }
}

/// The 3D frame's minimum height (Note GH6).
const PREVIEW_MIN_H: f32 = 160.0;
/// The least the lines above the frame keep when the window is too short for both (the minimum wins, rule 2.3).
const HEAD_MIN_H: f32 = 48.0;

/// The most height the lines above the 3D frame may take: what is left after the frame's minimum and the panels
/// around it. These panels' heights are last frame's, as the edit panel's width is in `draw`; the first frame has none.
fn head_cap(ui: &egui::Ui, anim: bool) -> f32 {
    let h = |id: &str| super::panel_ids::panel_rect(ui.ctx(), id).map_or(0.0, |r| r.height());
    let around =
        h("meshes-3d-bar") + h("meshes-3d-details") + if anim { h("meshes-3d-anim") } else { 0.0 };
    #[cfg(feature = "physics")]
    let around = around + h(physics::PANEL);
    (ui.available_height() - PREVIEW_MIN_H - around - ui.spacing().item_spacing.y).max(HEAD_MIN_H)
}

/// The title, the warnings and the In game / Source toggle above the 3D view.
fn detail_head(ui: &mut egui::Ui, m: &mut MeshesModel, row: Option<&NifRow>) {
    if let Some(path) = row
        .map(|n| &n.path)
        .or_else(|| m.edit.as_ref().map(|e| &e.data_path))
    {
        let editing = m.edit.is_some();
        let mut toggle = false;
        let off = m.edit_unreadable().filter(|_| !editing).map(str::to_owned);
        egui::Sides::new().shrink_left().truncate().show(
            ui,
            |ui| {
                middle_label(
                    ui,
                    "mesh-heading",
                    display_path(path),
                    egui::TextStyle::Heading,
                    false,
                );
            },
            |ui| {
                let r = ui.add_enabled(off.is_none(), egui::Button::new("Edit").selected(editing));
                let tip = match editing {
                    true => "Close the NIF edit panel",
                    false => "Edit this NIF's shaders, alpha and extra data",
                };
                toggle = super::off_or_tip(r, off.as_deref(), tip).clicked();
            },
        );
        if toggle {
            if editing {
                m.close_edit();
            } else {
                m.open_edit();
                // The session starts on Root: show the cards so a shape can be picked.
                m.shapes_col |= m.edit.is_some();
            }
        }
    }
    if let Some(n) = row {
        if n.le_mesh {
            ui.colored_label(ui.visuals().warn_fg_color, LE_WARNING);
        }
        if let Some(p) = &n.problem {
            ui.colored_label(ui.visuals().error_fg_color, format!("Problem: {p}"));
        }
        if let Some(by) = &n.overridden_by {
            ui.label(format!("Overridden by {by}"));
        }
        plugin_overrides(ui, m);
    }
    // v2 B8: during an edit the toggle always shows; In game is pgpsim over the edited NIF.
    let editing = m.edit.as_ref().is_some_and(|e| !e.le_mesh);
    if m.pair.is_some() || editing {
        // Note GH1: one label pair; in Edit the hovers say In game is simulated and Source is edited.
        // Outside Edit the other side is read from the store (`set_view_source`).
        let can = m.edit.is_some() || m.store_settled();
        let why = if m.scanning() {
            SIDE_SCANNING
        } else {
            SIDE_WAITS
        };
        ui.horizontal_wrapped(|ui| {
            if !can {
                ui.disable();
            }
            let r = ui
                .selectable_label(!m.view_source, IN_GAME)
                .on_disabled_hover_text(why);
            // Note GD7: the simulated side says what it simulates.
            let r = match editing {
                true => r.on_hover_text(pgpsim::SIMULATED_AS),
                false => r,
            };
            if r.clicked() {
                m.set_view_source(false);
            }
            let r = ui
                .selectable_label(m.view_source, SOURCE)
                .on_disabled_hover_text(why);
            let r = match editing {
                true => r.on_hover_text(EDITED_SOURCE),
                false => r,
            };
            if r.clicked() {
                m.set_view_source(true);
            }
        });
        if let Some(e) = m.edit.as_ref().filter(|_| editing && !m.view_source) {
            if m.pg_reading() {
                ui.add(egui::Label::new(READING_JSON).wrap());
                // The worker's result arrives through `poll`, which needs a frame to run.
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100));
            } else if let Some(err) = m.pg_error() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("{INSTANCE_UNREADABLE} {err}"))
                            .color(ui.visuals().warn_fg_color),
                    )
                    .wrap(),
                );
            } else {
                let scope = match m.target {
                    Some(ScanTarget::Mo2 { .. }) => IN_GAME_SCOPE,
                    _ => NO_INSTANCE,
                };
                ui.add(egui::Label::new(scope).wrap());
            }
            if let (Selection::Shape(b), Some(rows)) = (e.selection, &e.in_game) {
                for n in rows
                    .iter()
                    .filter(|(id, _, _)| id.0 == b)
                    .flat_map(|(_, _, n)| n)
                {
                    let mut t = egui::RichText::new(n.as_str());
                    if n == PGP_ENV_SCALE || is_error(n) {
                        t = t.color(ui.visuals().error_fg_color);
                    } else if is_warning(n) {
                        t = t.color(ui.visuals().warn_fg_color);
                    }
                    ui.add(egui::Label::new(t).wrap());
                }
            }
        }
        // R11 (kept by v2 B8, H9): the game still loads PGPatcher's copy, which was made from the unedited NIF.
        if m.edit
            .as_ref()
            .is_some_and(|e| e.doc.export.ops_hash.is_some())
        {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "PGPatcher output predates your edit: re-run PGPatcher.",
            );
        }
        if m.edit_preview_hidden() {
            ui.label(EDIT_HIDDEN);
        }
    }
}

/// Note GH9 (Q2-Q4): the 3D view's menu. Export this NIF writes the open edit without Review, and is off with its
/// reason on hover; with no export folder chosen Choose export folder… opens the header's picker.
fn quick_export_menu(ui: &mut egui::Ui, m: &mut MeshesModel) {
    let block = m.quick_export_block();
    let r = ui.add_enabled(block.is_none(), egui::Button::new("Export this NIF"));
    let r = match &block {
        Some(why) => r.on_disabled_hover_text(why),
        None if m.quick_export_asks() => r.on_hover_text(if m.quick_export_note().is_some() {
            "The installed NIF differs from its record. Open Review to answer Keep or Overwrite for the installed NIF."
        } else {
            "The file on disk was not written by Tessalith: opens Review to answer Keep or Overwrite"
        }),
        // ruling E6-N: on, and it is the repair of an installed NIF that is not the recorded one
        None => r.on_hover_text(
            m.quick_export_note()
                .unwrap_or("Write this NIF to the export folder now, without Review"),
        ),
    };
    if r.clicked() {
        m.request_quick_export();
        ui.ctx().request_repaint();
        ui.close();
    }
    if m.nif_export_root.is_none() {
        let off = m
            .export_running
            .then_some("An export is running")
            .or(m.export_folder_off);
        let r = ui.add_enabled(off.is_none(), egui::Button::new("Choose export folder…"));
        let r = match off {
            Some(why) => r.on_disabled_hover_text(why),
            None => r.on_hover_text("Choose where converted textures and NIF edits are written"),
        };
        if r.clicked() {
            m.pick_export_folder_request = true;
            ui.close();
        }
    }
}

/// The shape cards of the selected NIF, in the left column (owner, 2026-10-14). A click on a texture asks who else
/// uses it.
fn shapes_column(ui: &mut egui::Ui, m: &mut MeshesModel) -> Option<Selection> {
    // Meshes UI T8: the Controllers lines outside Edit come from a worker; look for its answer while one runs.
    if m.poll_card_ctrls() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
    }
    let scan_ctrls = m.shown_copy().and_then(|c| m.scan_ctrls.get(&c).cloned());
    let (mut clicked, mut open, mut pick, mut pick_root) = (None, None, None, None);
    let mut skin_act = None;
    let mut txst_act = None;
    egui::ScrollArea::vertical()
        .id_salt("meshes-shapes-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if let Some((path, users)) = &m.tex_users {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(format!("Users of {path}")).strong());
                        open_button(ui, m, path, &mut open);
                    });
                    if users.is_empty() {
                        ui.label("No NIF of the latest scan uses it.");
                    }
                    for (nif, slot, kind) in users.iter().take(MAX_LISTED) {
                        // Note GH7: slots count from 1 like the set editor; the NIF's own index is on hover.
                        ui.label(format!(
                            "{} · slot {} ({})",
                            display_path(nif),
                            slot + 1,
                            slot_name(*kind, *slot as usize)
                        ))
                        .on_hover_text(format!("NIF texture index {slot}"));
                    }
                    if users.len() > MAX_LISTED {
                        ui.label(format!("… and {} more", users.len() - MAX_LISTED));
                    }
                });
            }
            // Edit mode (spec §7): a Root card first, and a click on a card's title selects it for the panel.
            let editing = m.edit.as_ref().map(|e| e.selection);
            if let Some(sel) = editing {
                let on = sel == Selection::Root;
                card(ui, on, |ui| {
                    let r = ui
                        .add(egui::Button::selectable(
                            on,
                            egui::RichText::new("Root").strong(),
                        ))
                        .on_hover_text("The root node: its extra data");
                    if r.clicked() {
                        pick_root = Some(Selection::Root);
                    }
                });
                ui.add_space(CARD_GAP);
            }
            // While editing, the edited copy's shapes (the shown copy may be PGPatcher's, numbered differently); each
            // with its card from the edited bytes (Note CZ1), else a title only. The model's shapes and the cards both
            // run in block order (`read_model` and the scan push in block order), so one walk matches them: a card
            // belongs to the shape of its block and name (Note CZ13).
            let cards: Vec<CardRow> = match &m.edit {
                Some(e) => {
                    let mut have = e.cards.iter().peekable();
                    e.model
                        .shapes
                        .iter()
                        .map(|s| {
                            while have.next_if(|c| c.block < s.block).is_some() {}
                            let card = have.next_if(|c| {
                                c.block == s.block && c.name.as_deref() == s.name.as_deref()
                            });
                            let kind = card.is_none().then_some(&s.kind as &dyn Debug);
                            (s.block, card, s.name.as_deref(), kind)
                        })
                        .collect()
                }
                None => m
                    .shapes
                    .iter()
                    .map(|s| (s.block, Some(s), s.name.as_deref(), None))
                    .collect(),
            };
            if cards.is_empty() {
                ui.label("No shapes.");
            }
            for (block, view, name, kind) in cards {
                let on = match (editing, &m.card_sel) {
                    (Some(sel), _) => sel == Selection::Shape(block),
                    (None, Some((b, n))) => *b == block && n.as_deref() == name,
                    (None, None) => false,
                };
                // Inside Edit the edited model's lines (unsaved edits included); outside, the file's (T8).
                let ctrls = match &m.edit {
                    Some(e) => e.card_ctrls.get(&block),
                    None => scan_ctrls.as_ref().and_then(|c| c.get(&block)),
                }
                .map(String::as_str);
                card(ui, on, |ui| {
                    let title = match view {
                        Some(s) => {
                            let (p, title) = shape(ui, m, s, &mut open, on, ctrls);
                            if p.is_some() {
                                clicked = p;
                            }
                            if let Some(f) = txst_preview::row(ui, m, s) {
                                txst_act = Some((s.block, f));
                            }
                            title
                        }
                        None => {
                            // No scanned card, so no 3D index: "#–" gives every header the same form (T2 review
                            // Minor 5).
                            let title = format!("#– {}", name.unwrap_or("(unnamed)"));
                            let label = format!("Select shape {title}");
                            #[cfg(feature = "test-hooks")]
                            bump(&FALLBACK_TEXTS);
                            let fallback = kind.map_or_else(String::new, |k| format!("{k:?}"));
                            header(ui, on, &title, &fallback, &label, block)
                        }
                    };
                    if title {
                        pick = Some((block, name.map(String::from)));
                    }
                });
                ui.add_space(CARD_GAP);
                // Note GN: the Advanced Skin card under a FaceGen / FaceGen RGB tint shape's card.
                if let Some(s) = view.filter(|s| has_skin_card(s)) {
                    card(ui, false, |ui| {
                        if let Some(a) = skin_preview::body(ui, m, s) {
                            skin_act = Some((s.block, a));
                        }
                    });
                    ui.add_space(CARD_GAP);
                }
            }
        });
    match skin_act {
        Some((block, SkinAct::Pick(map, p))) => {
            if let Err(e) = m.set_skin_map(block, map, p) {
                m.error = Some(e);
            }
        }
        Some((block, SkinAct::Wet(w))) => m.set_skin_wet(block, w),
        None => {}
    }
    if let Some((block, f)) = txst_act {
        if let Err(e) = m.set_txst(block, f) {
            m.error = Some(e);
        }
    }
    if let Some(p) = clicked.filter(|_| m.store_settled()) {
        m.show_users(&p);
    }
    let mut select = None;
    match (pick, m.edit.is_some()) {
        (Some((block, name)), true) => {
            select = Some(Selection::Shape(block));
            // T2 review Minor 2: the outline and the next Edit follow this pick. T4 review Minor 5: kept in the shown
            // copy's numbering (it may be PGPatcher's): the same block and name, else the only card with that name.
            let same = m
                .shapes
                .iter()
                .any(|s| s.block == block && s.name.as_deref() == name.as_deref());
            let mut named = m
                .shapes
                .iter()
                .filter(|s| name.is_some() && s.name.as_deref() == name.as_deref());
            let shown = match (same, named.next(), named.next()) {
                (false, Some(s), None) => s.block,
                _ => block,
            };
            m.card_sel = Some((shown, name));
        }
        (Some(p), false) => m.card_sel = Some(p),
        (None, _) => {}
    }
    if let Some(s) = pick_root {
        select = Some(s);
        // Final review Minor 2: the next Edit opens on Root too (no card picked).
        m.card_sel = None;
    }
    if open.is_some() {
        m.open_in_textures = open;
    }
    select
}

/// L29: a close while a field of the edit is typed in. The focus goes, so this frame's field commits the text, and the
/// close is asked for again: true holds it for now. A minimized window draws no field: the focus stays until it is back.
pub fn ends_typing(ctx: &egui::Context, m: &MeshesModel) -> bool {
    // Under a modal (the palette) the focused field is not the edit's, and it takes the focus back every frame.
    let typing = m.edit.is_some()
        && ctx.text_edit_focused()
        && ctx.memory(|x| x.top_modal_layer().is_none());
    if let Some(id) = ctx.memory(|x| x.focused()).filter(|_| typing) {
        if ctx.input(|i| i.viewport().minimized) != Some(true) {
            ctx.memory_mut(|x| x.surrender_focus(id));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        return true;
    }
    false
}

/// One card to draw: (block, its scanned card, name, the block type of a title-only card).
type CardRow<'a> = (
    u32,
    Option<&'a ShapeView>,
    Option<&'a str>,
    Option<&'a dyn Debug>,
);

/// The gap between two shape cards.
const CARD_GAP: f32 = 8.0;

/// A shape card's frame (Meshes UI T2: every card, in both modes): the selected card is outlined and tinted with the
/// selection colour, the others get the plain group stroke.
fn card(ui: &mut egui::Ui, selected: bool, add: impl FnOnce(&mut egui::Ui)) {
    let frame = egui::Frame::new().inner_margin(6.0).corner_radius(4.0);
    let frame = match selected {
        true => {
            let s = ui.visuals().selection;
            frame.stroke(s.stroke).fill(s.bg_fill.gamma_multiply(0.15))
        }
        false => frame.stroke(ui.visuals().widgets.noninteractive.bg_stroke),
    };
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
}

/// A card's full-width header button: `title` and `kind` shown, `name` for AccessKit ("Select shape #3 Body"), the NIF block on
/// hover (built only while hovered). True when clicked.
fn header(ui: &mut egui::Ui, on: bool, title: &str, kind: &str, name: &str, block: u32) -> bool {
    // The title on the left, the block type on the right (a grow atom between them), in the button's own colour: weak
    // grey is hard to read on every fill of it (Note KH1).
    let b = egui::Button::selectable(on, egui::RichText::new(title).strong())
        .right_text(kind)
        .truncate()
        .min_size(egui::vec2(ui.available_width(), 0.0));
    let r = ui.add(b);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    let clicked = r.clicked();
    r.on_hover_ui(|ui| {
        ui.label(format!(
            "NIF block {block}\nPGPatcher 3D index: the number plugins use for this shape's alternate textures"
        ));
    });
    clicked
}

/// Item 9: "Open in Textures" after a texture path that is an item of the open folder.
fn open_button(ui: &mut egui::Ui, m: &MeshesModel, path: &str, open: &mut Option<String>) {
    if let Some(k) = m.folder_items.get(path) {
        if ui
            .small_button("Open in Textures")
            .on_hover_text("Select this texture in the Textures view")
            .clicked()
        {
            *open = Some(k.clone());
        }
    }
}

/// Winning plugin records that use this mesh and the shapes they re-texture (esp spec §4.2), every one of them
/// (Note GJ7: no inert filtering). Information only.
fn plugin_overrides(ui: &mut egui::Ui, m: &MeshesModel) {
    let shown = &m.plugin_uses;
    let title = match m.plugins_unread {
        false => format!("Plugin overrides ({})", shown.len()),
        true => "Plugin overrides".to_string(),
    };
    egui::CollapsingHeader::new(title)
        .id_salt("meshes-plugin-overrides")
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("meshes-plugin-overrides-scroll")
                .max_height(240.0)
                .show(ui, |ui| {
                    if shown.is_empty() {
                        ui.label(match m.plugins_unread {
                            false => "No plugin record of the latest scan uses this mesh.",
                            true => crate::model::known_paths::PLUGINS_UNREAD,
                        });
                    }
                    for (i, u) in shown.iter().take(MAX_LISTED).enumerate() {
                        ui.label(format!(
                            "{}{}",
                            record_label(u.edid.as_deref(), u.formid, &u.sig, &u.plugin),
                            overridden_text(u.n_overrides)
                        ));
                        ui.indent(("plugin-swaps", i), |ui| {
                            for s in &u.swaps {
                                // formid 0 = the TXST's master is not in the load order
                                let target = if s.txst_formid == 0 {
                                    "unresolved TXST".to_string()
                                } else {
                                    format!(
                                        "{} [{:08X}]",
                                        s.txst_edid.as_deref().unwrap_or("(no EDID)"),
                                        s.txst_formid
                                    )
                                };
                                // Note GO: the game goes by the 3D index (GO4: a skin texture by the skin shapes),
                                // so a swap that matches no shape re-textures nothing.
                                let (line, hit, miss) = if s.is_skin() {
                                    let field = txst_preview::skin_field(u.model_slot);
                                    let hit = m
                                        .shapes
                                        .iter()
                                        .any(|v| v.shader_kind == 1 && v.shader_type == Some(5));
                                    let miss = "No Skin Tint shape in this NIF".to_string();
                                    (format!("{field} → {target}"), hit, miss)
                                } else {
                                    let hit = u32::try_from(s.index).is_ok_and(|i| {
                                        m.shapes.iter().any(|v| v.index3d == Some(i))
                                    });
                                    let miss = format!("No shape #{} in this NIF", s.index);
                                    (
                                        format!("#{} {} → {target}", s.index, s.shape_name),
                                        hit,
                                        miss,
                                    )
                                };
                                ui.label(line);
                                // No shapes read (a NIF that failed to read): nothing to judge against.
                                if !hit && !m.shapes.is_empty() {
                                    ui.colored_label(ui.visuals().warn_fg_color, miss);
                                }
                            }
                        });
                    }
                    if shown.len() > MAX_LISTED {
                        ui.label(format!("… and {} more", shown.len() - MAX_LISTED));
                    }
                });
        });
}

/// One shape card, numbered by PGPatcher's 3D index (Meshes UI T2): the header button, then Shader, Textures, Alpha
/// and (in edit mode, `ctrls`) Controllers; the rest in a closed Details section. Returns the texture path that was
/// clicked, and whether the header was clicked.
fn shape(
    ui: &mut egui::Ui,
    m: &MeshesModel,
    s: &ShapeView,
    open: &mut Option<String>,
    on: bool,
    ctrls: Option<&str>,
) -> (Option<String>, bool) {
    let mut clicked = None;
    let number = s
        .index3d
        .map_or_else(|| "#– (not in scene tree)".to_string(), |i| format!("#{i}"));
    let name = s.name.as_deref().unwrap_or("(unnamed)");
    let picked = header(
        ui,
        on,
        &format!("{number} {name}"),
        &s.kind,
        &format!("Select shape {number} {name}"),
        s.block,
    );
    let bold = |t: String| egui::RichText::new(t).strong();
    let shader = ui.label(match s.shader_kind {
        1 => bold(
            s.shader_type
                .map_or_else(|| "type ?".into(), shader_type_name),
        ),
        2 => bold("Effect shader".into()),
        3 => bold(format!(
            "Other shader {}",
            s.params.as_deref().unwrap_or("")
        )),
        _ => egui::RichText::new("No shader"),
    });
    if let (1, Some(t)) = (s.shader_kind, s.shader_type) {
        shared_hover(shader, "shader-type", t, || {
            format!("Shader type {t} in the NIF.")
        });
    }
    let empty = s.textures.iter().filter(|t| t.is_none()).count();
    // Whether a slot resolved to a mod: the Details header's reason to exist (Note GJ8); its lines are built inside it.
    let mut resolved = false;
    ui.indent(("slots", s.block), |ui| {
        for (i, t) in s.textures.iter().enumerate() {
            let Some(p) = t else { continue };
            ui.horizontal_wrapped(|ui| {
                let name = slot_name(s.shader_kind, i);
                // Note GH7: 1-based like the set editor; the NIF's own index is on hover.
                let n = i + 1;
                ui.label(if name.is_empty() {
                    format!("slot {n}:")
                } else {
                    format!("slot {n} ({name}):")
                })
                .on_hover_text(format!("NIF texture index {i}"));
                if ui.link(p).clicked() {
                    clicked = Some(p.clone());
                }
                open_button(ui, m, p, open);
                // A missing texture stays in sight; which mod wins is a detail.
                match m.resolved.get(p) {
                    Some(TexResolution::Missing) => {
                        ui.colored_label(ui.visuals().error_fg_color, "→ missing");
                    }
                    Some(TexResolution::Found { .. }) => resolved = true,
                    _ => {}
                }
            });
        }
        match empty {
            0 => {}
            1 => {
                ui.label("(1 empty slot)");
            }
            n => {
                ui.label(format!("({n} empty slots)"));
            }
        }
    });
    match s.alpha_flags {
        Some(a) => {
            // Wrapped: the threshold is at the line's end.
            let line = alpha_line(a, s.alpha_threshold.unwrap_or(0));
            ui.add(egui::Label::new(line).wrap()).on_hover_ui(|ui| {
                ui.label(format!("flags 0x{a:04X} ({a})"));
            });
        }
        None => {
            ui.label("No NiAlphaProperty");
        }
    }
    if let Some(c) = ctrls {
        ui.horizontal(|ui| {
            ui.label("Controllers:");
            ui.label(c);
        });
    }
    // No resolved texture, nothing to show: no empty header (Note GJ8).
    if resolved {
        let details = egui::CollapsingHeader::new("Details")
            // Final review Minor 1: per edit session (0 outside Edit), so another NIF's card never inherits it.
            .id_salt((
                "shape-details",
                m.edit.as_ref().map_or(0, |e| e.session),
                s.block,
            ))
            .show(ui, |ui| shape_details(ui, &winning_mods(m, s)));
        // One "Details" per card: each is named after its shape (rule 8.4).
        let label = format!("Details of NIF block {}", s.block);
        details.header_response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::DisclosureTriangle, true, &label)
        });
    }
    (clicked, picked)
}

/// Which mod wins each of the shape's textures: (slot index, "→ mod (N copies)") for every slot the scan resolved.
fn winning_mods(m: &MeshesModel, s: &ShapeView) -> Vec<(usize, String)> {
    let mut out = vec![];
    for (i, t) in s.textures.iter().enumerate() {
        match t.as_ref().and_then(|p| m.resolved.get(p)) {
            Some(TexResolution::Found { origin, n_copies }) if *n_copies > 1 => {
                out.push((i, format!("→ {origin} ({n_copies} copies)")));
            }
            Some(TexResolution::Found { origin, .. }) => out.push((i, format!("→ {origin}"))),
            _ => continue,
        }
        #[cfg(feature = "test-hooks")]
        bump(&WINNER_TEXTS);
    }
    out
}

/// The closed part of a shape card: which mod wins each texture (the SLSF flag lists are in the NIF edit panel;
/// the geometry and raw slot lines were removed, Note GJ8).
fn shape_details(ui: &mut egui::Ui, winners: &[(usize, String)]) {
    for (i, origin) in winners {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("slot {}", i + 1))
                .on_hover_text(format!("NIF texture index {i}"));
            ui.label(origin);
        });
    }
}

/// The Meshes dialogs (the MO2 question can come from the header's MO2… button in either view). Esc closes the
/// question without an answer, and it comes back at the next start.
pub fn scan_dialogs(ctx: &egui::Context, m: &mut MeshesModel) {
    use super::dialogs::Role;
    let Some(d) = m.dialog.clone() else { return };
    let off = m.picker.off();
    let free = off.is_none();
    let (keys, clicked) = super::dialogs::dialog_hover(
        ctx,
        "meshes-mo2",
        false,
        480.0,
        "Mod Organizer 2",
        &[
            ("Open a folder instead", Role::Plain, free),
            ("Choose instance…", Role::Plain, free),
            ("Use this instance", Role::Default, true),
        ],
        &[off, off, None],
        |ui| {
            ui.label(d.text());
        },
    );
    let purpose = match clicked {
        Some(0) => PickerPurpose::ScanFolder,
        Some(1) => PickerPurpose::ChooseMo2,
        Some(_) => return m.dialog_use(),
        None if keys.enter => return m.dialog_use(),
        None => {
            if keys.cancel {
                m.dialog = None;
            }
            return;
        }
    };
    m.picker.request(ctx, purpose, None, PickerSpec::folder());
}
