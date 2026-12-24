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

/// The lowest the user can drag the panel, in points: the tabs and Review's footer at its tallest fit (Note RB).
const MIN_HEIGHT: f32 = 160.0;

fn chosen_id() -> egui::Id {
    egui::Id::unique("bottom-chosen-height")
}

/// The height the user last dragged the panel to, this session or an earlier one; `None` before any drag. gui.toml
/// saves this one: egui's own is also the default's, the Meshes cap's or a small window's.
pub fn chosen_height(ctx: &egui::Context) -> Option<f32> {
    ctx.data(|d| d.get_temp(chosen_id()))
}

/// Gives the panel the saved `height` when it is first built.
pub fn restore_height(ctx: &egui::Context, height: f32) {
    ctx.data_mut(|d| d.insert_temp(chosen_id(), height));
    super::panel_ids::restore_size(ctx, PANEL, height);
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
    let height = (ui.ctx().content_rect().height() / 3.0).max(240.0);
    // Note FI18 (GH6/N6, ruling R3): room for the 3D frame's 160 px; the default height obeys it too.
    let cap = nif_preview.then(|| (ui.available_height() - NIF_ROOM).max(120.0));
    // Note RB: one id for every tab, so a tab switch never moves the panel's top edge.
    let mut panel = super::panel_ids::bottom(ui, PANEL)
        .resizable(true)
        .default_size(cap.map_or(height, |c| height.min(c)))
        .min_size(MIN_HEIGHT);
    // After the build above, which records the panel's id that this reads.
    keep_users_height(ui.ctx(), PANEL, cap);
    if let Some(c) = cap {
        panel = panel.max_size(c);
    }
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
    let (dragged, released) = super::panel_ids::panel_id(ui.ctx(), PANEL)
        .and_then(|p| ui.read_response(super::panel_ids::resize_id(p)))
        .map_or((false, false), |r| (r.dragged(), r.drag_stopped()));
    if released {
        let height = panel.response.rect.height();
        ui.ctx().data_mut(|d| d.insert_temp(chosen_id(), height));
    }
    if cap.is_some() && (dragged || released) {
        // Resized in the Meshes view, to the cap or below it: that is the user's height now.
        ui.ctx().data_mut(|d| d.remove::<f32>(uncapped_key(PANEL)));
    }
    let (pass, top) = (ui.ctx().cumulative_pass_nr(), panel.response.rect.top());
    ui.ctx()
        .data_mut(|d| d.insert_temp(open_top_id(), (pass, top)));
}

/// The Meshes view's 3D frame minimum (GH6's `PREVIEW_MIN_H`, private to ui/meshes.rs) plus the lines, bars and
/// spacing around it down to the bottom panel, measured at 1536x864 (Note FI18, ruling R3).
const NIF_ROOM: f32 = 160.0 + 211.0;

/// Where the user's height of panel `salt` is kept aside while the Meshes cap holds it lower.
fn uncapped_key(salt: &str) -> egui::Id {
    egui::Id::unique(salt).with("uncapped")
}

/// Note FI18: the cap is the view's limit, not the user's height. A taller height is kept aside while capped and
/// given back once the cap no longer applies (the panel itself stores the clamped height).
fn keep_users_height(ctx: &egui::Context, salt: &str, cap: Option<f32>) {
    use egui::containers::panel::PanelState;
    let key = uncapped_key(salt);
    let Some(id) = super::panel_ids::panel_id(ctx, salt) else {
        return;
    };
    let Some(state) = PanelState::load(ctx, id) else {
        return;
    };
    let rect = state.outer_rect;
    match cap {
        Some(c) if rect.height() > c + 0.5 => {
            ctx.data_mut(|d| d.insert_persisted(key, rect.height()));
        }
        Some(_) => {}
        None => {
            if let Some(h) = ctx.data_mut(|d| d.get_persisted::<f32>(key)) {
                ctx.data_mut(|d| d.remove::<f32>(key));
                let outer_rect =
                    egui::Rect::from_min_max(egui::pos2(rect.min.x, rect.max.y - h), rect.max);
                ctx.data_mut(|d| d.insert_persisted(id, PanelState { outer_rect }));
            }
        }
    }
}

fn open_top_id() -> egui::Id {
    egui::Id::unique("bottom-open-top")
}

/// Note FC8: the top of the open bottom panel, when it was drawn this pass (the toasts sit above it).
pub fn open_top(ctx: &egui::Context) -> Option<f32> {
    ctx.data(|d| d.get_temp::<(u64, f32)>(open_top_id()))
        .filter(|(pass, _)| *pass == ctx.cumulative_pass_nr())
        .map(|(_, top)| top)
}
