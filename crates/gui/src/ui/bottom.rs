//! The bottom panel (layout v2 A1, A9): one strip of tab buttons, a body below while open. Full window width, drawn
//! before the columns (R7). Tabs: Problems, Review (while open), Messages and Files.
use super::{drawer, messages, problems, review};
use crate::model::bottom::{cached_tab_counts, tab_label, BottomTab};
use crate::model::AppModel;
use eframe::egui;

/// The tabs that have a body, in their fixed order. Review is listed only while it is open (R7).
fn tabs(model: &AppModel) -> Vec<(BottomTab, String)> {
    // Review E2: from the cached counts, so a settled frame scans no row.
    let problems = tab_label(cached_tab_counts(model));
    let mut t = vec![(BottomTab::Problems, problems)];
    if model.review.is_some() {
        t.push((BottomTab::Review, "Review".to_string()));
    }
    t.push((BottomTab::Messages, messages::button_text(model)));
    t.push((BottomTab::Files, "Files".to_string()));
    t
}

fn tab_buttons(ui: &mut egui::Ui, model: &mut AppModel) {
    let mut clicked = None;
    for (tab, text) in tabs(model) {
        let on = model.bottom.open && model.bottom.tab == tab;
        let mut r = ui.selectable_label(on, text);
        if tab == BottomTab::Problems
            && !model.nif_problems.is_empty()
            && r.enabled()
            && egui::Tooltip::should_show_tooltip(&r, false)
        {
            let n = problems::nif_problem_count(ui, model);
            if n > 0 {
                egui::Tooltip::for_widget(&r).show(|ui| {
                    let verb = if n == 1 { "comes" } else { "come" };
                    ui.label(format!("{n} of these {verb} from the NIF you are editing."));
                });
            }
        }
        if tab == BottomTab::Messages {
            // The shortcut is off in Archives (Note IL4), so the tip does not offer it there.
            r = if super::header::archives_view_active(ui.ctx()) {
                r.on_hover_text("Notes and results of this session")
            } else {
                r.on_hover_text(format!(
                    "Notes and results of this session ({})",
                    super::actions::keys_text("messages")
                ))
            };
        }
        if r.clicked() {
            clicked = Some(tab);
        }
    }
    if let Some(tab) = clicked {
        model.toggle_tab(tab);
    }
}

/// The open panel's salt (`panel_ids`), the same on every tab.
const PANEL: &str = "bottom";

/// The lowest the user can drag the panel, in points (Note RB3).
const MIN_HEIGHT: f32 = 160.0;

fn chosen_id() -> egui::Id {
    egui::Id::unique("bottom-chosen-height")
}

/// The height the user last dragged the panel to, this session or an earlier one; `None` before any drag. The one
/// source of the panel's height (Note RB1), which gui.toml saves: egui's own is what it drew, a limit's height too.
pub fn chosen_height(ctx: &egui::Context) -> Option<f32> {
    ctx.data(|d| d.get_temp(chosen_id()))
}

/// Makes `height` the user's, as a drag to it would.
pub fn restore_height(ctx: &egui::Context, height: f32) {
    ctx.data_mut(|d| d.insert_temp(chosen_id(), height));
}

/// `nif_preview`: the Meshes view with a NIF selected, whose 3D preview needs the room above the panel (Note FI18).
pub fn draw(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    drawer: &mut drawer::DrawerState,
    nif_preview: bool,
) {
    if !super::bottom_bar_visible(ui.ctx(), model) {
        if model.messages.is_open() {
            model.collapse_bottom();
        }
        problems::forget_focus(ui.ctx());
        ui.skip_ahead_auto_ids(1);
        return;
    }
    // Another folder or a new export: the cached file checks belong to another run.
    if drawer.epoch != model.drawer_epoch {
        drawer.stats.clear();
        drawer.epoch = model.drawer_epoch;
    }
    if !model.bottom.open || model.bottom.tab != BottomTab::Problems {
        problems::forget_focus(ui.ctx());
    }
    if !model.bottom.open {
        // Its own id, so the strip's height never becomes the open panel's.
        super::panel_ids::bottom(ui, "bottom-strip").show(ui, |ui| {
            ui.horizontal(|ui| tab_buttons(ui, model));
        });
        return;
    }
    let want = chosen_height(ui.ctx())
        .unwrap_or_else(|| (ui.ctx().content_rect().height() / 3.0).max(240.0));
    let available = ui.available_height();
    // Note FI18 (GH6/N6, ruling R3): room for the 3D frame's 160 px; the default height obeys it too. Note RB7: any other
    // view keeps room to scroll in.
    let max = if nif_preview {
        (available - NIF_ROOM).max(120.0)
    } else {
        (available - CENTRE_ROOM).max(MIN_HEIGHT)
    };
    // Note RB1: egui stores the height it drew, a limit's too, so the panel is given the wanted one every frame.
    super::panel_ids::restore_size(ui.ctx(), PANEL, want);
    // Note RB: one id for every tab, so a tab switch never moves the panel's top edge.
    let panel = super::panel_ids::bottom(ui, PANEL)
        .resizable(true)
        .min_size(MIN_HEIGHT)
        .max_size(max);
    let given = want.max(MIN_HEIGHT).min(max).min(available);
    let panel = panel.show(ui, |ui| {
        ui.horizontal(|ui| {
            tab_buttons(ui, model);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("▼")
                    .on_hover_text("Collapse the panel")
                    .clicked()
                {
                    model.collapse_bottom();
                }
            });
        });
        ui.separator();
        // Note RB: egui keeps the height of what a panel holds, so a tab shorter or taller than the panel would change
        // it for every tab. The body draws in a Ui of its own, and the panel holds exactly the room it had.
        let room = ui.available_rect_before_wrap();
        let body = &mut ui.new_child(egui::UiBuilder::new().max_rect(room));
        match model.bottom.tab {
            BottomTab::Messages => messages::tab(body, model),
            BottomTab::Problems => problems::tab(body, model),
            BottomTab::Review if model.review.is_some() => review::tab(body, model),
            // A closed Review shows Files.
            BottomTab::Review | BottomTab::Files => drawer::files_tab(body, model, drawer),
        }
        ui.advance_cursor_after_rect(room);
    });
    let height = panel.response.rect.height();
    // A drag that ends at a limit the panel already had is the user's height too; until it ends, its height is nobody's
    // (Note RB4). With no drag, any other height than the given one is an AccessKit resize's.
    let edge = super::panel_ids::panel_id(ui.ctx(), PANEL)
        .and_then(|p| ui.read_response(super::panel_ids::resize_id(p)));
    let (dragged, released) = edge.map_or((false, false), |r| (r.dragged(), r.drag_stopped()));
    if released || (!dragged && (height - given).abs() > 1.0) {
        restore_height(ui.ctx(), height);
    }
    let (pass, top) = (ui.ctx().cumulative_pass_nr(), panel.response.rect.top());
    ui.ctx()
        .data_mut(|d| d.insert_temp(open_top_id(), (pass, top)));
}

/// The Meshes view's 3D frame minimum (GH6's `PREVIEW_MIN_H`, private to ui/meshes.rs) plus the lines, bars and
/// spacing around it down to the bottom panel, measured at 1536x864 (Note FI18, ruling R3).
const NIF_ROOM: f32 = 160.0 + 211.0;

/// Note RB7: what the panel leaves the view above it: the set editor's two lines of reasons (`set_editor::SHORT_CENTRE`)
/// and about seven rows of controls to scroll through.
const CENTRE_ROOM: f32 = 240.0;

fn open_top_id() -> egui::Id {
    egui::Id::unique("bottom-open-top")
}

/// Note FC8: the top of the open bottom panel, when it was drawn this pass (the toasts sit above it).
pub fn open_top(ctx: &egui::Context) -> Option<f32> {
    ctx.data(|d| d.get_temp::<(u64, f32)>(open_top_id()))
        .filter(|(pass, _)| *pass == ctx.cumulative_pass_nr())
        .map(|(_, top)| top)
}
