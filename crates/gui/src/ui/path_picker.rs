//! GUI tweaks G1/G5: a searchable list of known paths, drawn inside a menu or popup. Drawing only.
use crate::model::known_paths::filter;
use eframe::egui;
use std::sync::Arc;

/// Paths listed at most; typing narrows them.
pub const LIMIT: usize = 200;

/// The width of the filter box.
pub const WIDTH: f32 = 360.0;

/// A filter box over `paths`, the matches, and (with `typed`) a "Use" row for the text as typed. Returns the pick.
pub fn list(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    paths: &[String],
    typed: bool,
) -> Option<String> {
    list_at(ui, salt, paths, typed).0
}

/// `list`, and the row the user is at: the one under the pointer or the one with the keyboard focus, whichever they
/// used last.
pub fn list_at<'a>(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    paths: &'a [String],
    typed: bool,
) -> (Option<String>, Option<(&'a str, egui::Response)>) {
    let id = egui::Id::unique(("path-picker", salt));
    let mut q = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
    let mut picked = None;
    let r = super::name_input(
        crate::look::text_box(
            ui,
            egui::TextEdit::singleline(&mut q)
                .hint_text("Filter: words of the path")
                .desired_width(WIDTH),
        ),
        "Filter paths",
    );
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, q.clone()));
    }
    let hits = filter(paths, &q, LIMIT);
    if paths.is_empty() {
        ui.weak("No known paths yet: scan your mods to list them.");
    } else if hits.len() == LIMIT {
        ui.weak(format!(
            "The first {LIMIT} matches; type more to narrow them."
        ));
    } else {
        ui.weak(format!("{} of {} paths", hits.len(), paths.len()));
    }
    if typed && !q.trim().is_empty() && ui.button(format!("Use “{}”", q.trim())).clicked() {
        picked = Some(q.trim().to_string());
    }
    // Note FC12: a list that grows inside an open menu (All slots ticked over a short slot list) asks for its rows'
    // height; otherwise it keeps the menu's last, smaller height and rows below it are clipped and take no click.
    let row = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
    let (mut hovered, mut focused) = (None, None);
    egui::ScrollArea::vertical()
        .id_salt(id.with("scroll"))
        .max_height(280.0)
        .min_scrolled_height((hits.len() as f32 * row).min(280.0))
        .show(ui, |ui| {
            for p in hits {
                let r = ui.selectable_label(false, p);
                if r.clicked() {
                    picked = Some(p.to_string());
                }
                if r.has_focus() {
                    focused = Some((p, r.clone()));
                }
                if r.hovered() {
                    hovered = Some((p, r));
                }
            }
        });
    if picked.is_some() {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    let focus_id = id.with("focused-at");
    let (now, still) = ui.input(|i| (i.time, i.pointer.time_since_last_movement()));
    if focused.as_ref().is_some_and(|(_, r)| r.gained_focus()) {
        ui.data_mut(|d| d.insert_temp(focus_id, now));
    }
    let focused_at = ui.data(|d| d.get_temp(focus_id)).unwrap_or(0.0);
    let at = match (hovered, focused) {
        (Some(_), Some(f)) if now - focused_at <= f64::from(still) => Some(f),
        (h, f) => h.or(f),
    };
    (picked, at)
}

/// `make()` cached in egui memory under `salt` while `key` stays the same (the lists can be large).
pub fn cached(
    ui: &egui::Ui,
    salt: &str,
    key: (usize, u64),
    make: impl FnOnce() -> Vec<String>,
) -> Arc<Vec<String>> {
    let id = egui::Id::unique(("path-picker-cache", salt));
    if let Some((k, v)) = ui.data(|d| d.get_temp::<((usize, u64), Arc<Vec<String>>)>(id)) {
        if k == key {
            return v;
        }
    }
    let v = Arc::new(make());
    ui.data_mut(|d| d.insert_temp(id, (key, v.clone())));
    v
}

/// `ui.menu_button` for a menu that holds [`list`] (AG125): a click inside, in the filter box, the list or its scroll
/// bar, keeps it open. A click outside, Esc or a pick (the caller's `ui.close()`) closes it.
pub fn menu<R>(
    ui: &mut egui::Ui,
    label: &str,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let config = egui::menu::MenuConfig::find(ui)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    crate::look::menu_button_036_with_config(ui, label, config, content)
}
