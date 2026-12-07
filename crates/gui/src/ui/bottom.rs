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
    // Note FB10: Review has its own id, so it opens at 40 % of the window and a user resize sticks to it.
    let review = model.bottom.tab == BottomTab::Review && model.review.is_some();
    let (id, height) = if review {
        ("bottom-review", ui.ctx().content_rect().height() * 0.4)
    } else {
        ("bottom", 240.0)
    };
    // Note FI18 (GH6/N6, ruling R3): room for the 3D frame's 160 px; Review's 40 % default obeys it too.
    let cap = nif_preview.then(|| (ui.available_height() - NIF_ROOM).max(120.0));
    let mut panel = super::panel_ids::bottom(ui, id)
        .resizable(true)
        .default_size(cap.map_or(height, |c| height.min(c)));
    // After the build above, which records the panel's id that this reads.
    keep_users_height(ui.ctx(), id, cap);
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
        match model.bottom.tab {
            BottomTab::Messages => messages::tab(ui, model),
            BottomTab::Problems => problems::tab(ui, model),
            BottomTab::Review if model.review.is_some() => review::tab(ui, model),
            // A closed Review shows Files.
            BottomTab::Review | BottomTab::Files => drawer::files_tab(ui, model, drawer),
        }
    });
    let resized = super::panel_ids::panel_id(ui.ctx(), id)
        .and_then(|p| ui.read_response(super::panel_ids::resize_id(p)))
        .is_some_and(|r| r.dragged() || r.drag_stopped());
    if cap.is_some() && resized {
        // Resized in the Meshes view, to the cap or below it: that is the user's height now.
        ui.ctx().data_mut(|d| d.remove::<f32>(uncapped_key(id)));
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
