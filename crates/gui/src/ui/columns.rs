//! The Textures and Sets columns (M3a spec §2.2–2.3). Drawing only: every click is a call on the model.
use super::thumbs::ThumbCache;
use crate::look::Combo036 as _;
use crate::model::bulk::{MenuAction, MenuEntry};
use crate::model::items::{ItemKind, ItemStatus, TextureItem};
use crate::model::texture_view::{ColumnPrefs, SetFilter, SortKey};
use crate::model::AppModel;
use eframe::egui;
use engine::events::RecipeStatus;
use std::collections::HashSet;
use std::sync::Arc;

pub(super) use super::status::{AMBER, RED};
/// Width of a collapsed column.
pub const STRIP_WIDTH: f32 = 24.0;
/// The tile size a fresh install starts at (the buttons run 64 up to `ColumnPrefs::tile_cap`, 128 at 100 %; Note FC13); the narrowest column is sized for it.
const TILE: f32 = crate::model::texture_view::ColumnPrefs::TILE_DEFAULT;
const MEMBER: f32 = 32.0;
pub(super) const MEMBER_HINT: &str = "Shift+click to open its settings.";
const TILE_MARGIN: f32 = 4.0;
const TILE_STROKE: f32 = 2.0;
/// Scroll bar and margin allowance when fitting tiles to a row.
const SCROLL_ALLOWANCE: f32 = 18.0;
/// A side panel's own chrome: `Frame::side_top_panel`'s 8 px margins and the 1 px separator.
pub(crate) const PANEL_CHROME: f32 = 2.0 * 8.0 + 1.0;
/// A set pill's chrome (`Frame::group`: 6 px margin and 1 px stroke a side).
const PILL_CHROME: f32 = 2.0 * (6.0 + 1.0);
/// The Textures column's narrowest width: its heading over one tile.
pub const TEXTURES_MIN: f32 =
    TILE + 2.0 * (TILE_MARGIN + TILE_STROKE) + SCROLL_ALLOWANCE + PANEL_CHROME;
/// Note HP12: the width one more tile column adds to the Textures column: a tile's outer width and the gap `gap`.
pub fn tile_step(tile: f32, gap: f32) -> f32 {
    tile.max(ColumnPrefs::TILE_RANGE.0) + 2.0 * (TILE_MARGIN + TILE_STROKE) + gap
}

/// Note HP12: the Textures width `max` (outer) rounded up to whole tile columns, when that stays within `cap`. A width
/// that holds less than one tile, already a whole number of them, or whose next column is past `cap` is returned as it
/// is: Sets gives its room only for a tile column it buys.
pub fn round_up_to_tiles(ui: &egui::Ui, tile: f32, max: f32, cap: f32) -> f32 {
    rounded_width(
        tile_step(tile, ui.spacing().item_spacing.x),
        ui.spacing().item_spacing.x,
        max,
        cap,
    )
}

fn rounded_width(step: f32, gap: f32, max: f32, cap: f32) -> f32 {
    let fit = (max - PANEL_CHROME - SCROLL_ALLOWANCE + gap) / step;
    if fit < 1.0 {
        return max;
    }
    let cols = (fit - 1e-3).ceil();
    let rounded = cols * step - gap + SCROLL_ALLOWANCE + PANEL_CHROME;
    if rounded <= cap {
        rounded.max(max)
    } else {
        max
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn join_and_reads_one_two_three_and_four_names() {
        assert_eq!(join_and(&s(&["a"])), "a");
        assert_eq!(join_and(&s(&["a", "b"])), "a and b");
        assert_eq!(join_and(&s(&["a", "b", "c"])), "a, b and c");
        assert_eq!(join_and(&s(&["a", "b", "c", "d"])), "a, b, c and d");
    }

    /// Ruling 3d-R5: case-insensitive order, the key breaks a tie, a source listed twice counts once.
    #[test]
    fn source_names_sort_without_case_break_ties_by_key_and_drop_repeats() {
        let keys = s(&[
            "m/b_Rough.png",
            "m/a_ao.png",
            "m/B_rough.png",
            "z/a_ao.png",
            "m/a_ao.png",
        ]);
        assert_eq!(
            sorted_file_names(keys),
            s(&["a_ao.png", "a_ao.png", "B_rough.png", "b_Rough.png"])
        );
    }

    /// Review fix: a cap below the next whole column leaves the width as it is (Sets keeps its room).
    #[test]
    fn rounding_does_not_take_room_for_a_column_it_cannot_reach() {
        let (step, gap) = (tile_step(96.0, 8.0), 8.0);
        let max = TEXTURES_MIN + 0.1 * step; // just over one column
        let next = TEXTURES_MIN + step;
        assert_eq!(rounded_width(step, gap, max, next - 1.0), max);
        assert_eq!(rounded_width(step, gap, max, max), max);
        assert!((rounded_width(step, gap, max, next) - next).abs() < 0.01);
        assert!((rounded_width(step, gap, max, next + 50.0) - next).abs() < 0.01);
        // already whole, or under one tile: unchanged
        assert_eq!(rounded_width(step, gap, next, next + 50.0), next);
        assert_eq!(
            rounded_width(step, gap, TEXTURES_MIN - 5.0, 500.0),
            TEXTURES_MIN - 5.0
        );
    }
}

/// Note HP: the space between a card's chips across and down (room for a badge on each chip's corner), and the
/// inset of the chip rows from the card's margin.
pub const DOCK_GAP_X: f32 = 16.0;
pub const DOCK_GAP_Y: f32 = 8.0;
pub const DOCK_INSET: f32 = 2.0;
/// The Sets column's narrowest width: its heading over a pill with two members in a row and the dock gap between them
/// (one alone is under egui's 96 px default).
pub const SETS_MIN: f32 =
    2.0 * MEMBER + DOCK_GAP_X + 2.0 * DOCK_INSET + PILL_CHROME + SCROLL_ALLOWANCE + PANEL_CHROME;

/// The arrow beside a column heading that collapses the column to its strip (the strip's own arrow expands it).
pub fn collapse_arrow(ui: &mut egui::Ui, model: &mut AppModel, column: crate::ui::Column) {
    let (name, label) = match column {
        crate::ui::Column::Textures => ("Textures", "Collapse Textures"),
        crate::ui::Column::Sets => ("Sets", "Collapse Sets"),
    };
    let arrow = ui.small_button("◀");
    // The name differs from the hover on purpose: the audit in `accessible_names.rs` counts an input whose name equals
    // its description as named by the hover alone.
    arrow.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if arrow
        .on_hover_text(format!("Collapse the {name} column"))
        .clicked()
    {
        *column.flags(&mut model.settings).1 = true;
        model.save_settings();
    }
}

/// A strip that can be clicked (a collapsed column, opened with it).
pub fn strip_button(ui: &mut egui::Ui, name: &str) -> egui::Response {
    strip_sensing(ui, name, egui::Sense::click())
}

fn strip_sensing(ui: &mut egui::Ui, name: &str, sense: egui::Sense) -> egui::Response {
    let widget = if sense.senses_click() {
        egui::Role::Button
    } else {
        egui::Role::Label
    };
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(STRIP_WIDTH, ui.available_height()), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(widget, ui.is_enabled(), name));
    // T7: an instant press look, under the text.
    if response.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect, 0.0, ui.visuals().widgets.active.weak_bg_fill);
    }
    let color = if response.hovered() && sense.senses_click() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let galley =
        ui.painter()
            .layout_no_wrap(name.to_string(), egui::FontId::proportional(14.0), color);
    // A clickable strip shows the arrow that opens it, above the name.
    let top = if sense.senses_click() {
        ui.painter().text(
            egui::pos2(rect.center().x, rect.top() + 4.0),
            egui::Align2::CENTER_TOP,
            "▶",
            egui::FontId::proportional(12.0),
            color,
        );
        20.0
    } else {
        0.0
    };
    // Rotated a quarter turn counter-clockwise: the text runs upward, its top edge on the left.
    let pos = egui::pos2(
        rect.center().x - galley.size().y / 2.0,
        rect.top() + 12.0 + top + galley.size().x,
    );
    ui.painter().add(
        egui::epaint::TextShape::new(pos, galley, color).with_angle(-std::f32::consts::FRAC_PI_2),
    );
    response
}

fn small_line_height(ui: &egui::Ui) -> f32 {
    ui.text_style_height(&egui::TextStyle::Small)
}

/// A tile's outer height: the thumbnail, a name line and a badge line, plus margin and stroke. Fixed, so the
/// grid can draw only the rows in view.
fn tile_height(ui: &egui::Ui, tile: f32) -> f32 {
    tile + 2.0 * (small_line_height(ui) + ui.spacing().item_spacing.y)
        + 2.0 * (TILE_MARGIN + TILE_STROKE)
}

pub(super) fn border_of(ui: &egui::Ui, status: &ItemStatus) -> egui::Color32 {
    match status {
        ItemStatus::NeedsDecision => AMBER,
        ItemStatus::Failed(_) | ItemStatus::Error(_) => RED,
        _ => ui.visuals().widgets.noninteractive.bg_stroke.color,
    }
}

/// A tile's border: Note HF1 (agent ruling): a no-set texture's is never amber, its questions count for nothing.
fn tile_border(ui: &egui::Ui, status: &ItemStatus, no_set: bool) -> egui::Color32 {
    if no_set && *status == ItemStatus::NeedsDecision {
        return ui.visuals().widgets.noninteractive.bg_stroke.color;
    }
    border_of(ui, status)
}

/// The packed output's sources as file names: each source once, by project key, sorted case-insensitively with the
/// key as the tie-break. Empty for anything that is not a generated pack.
fn pack_source_names(model: &AppModel, item: &TextureItem) -> Vec<String> {
    let (Some(root), Some(pack)) = (
        model.root.as_deref(),
        item.job.as_ref().and_then(|j| j.pack.as_ref()),
    ) else {
        return vec![];
    };
    sorted_file_names(
        pack.sources
            .iter()
            .map(|s| crate::model::items::key_of(root, &s.path))
            .collect(),
    )
}

/// The file names of `keys`: each key once, sorted by lowercase file name, then by key.
fn sorted_file_names(mut keys: Vec<String>) -> Vec<String> {
    keys.sort();
    keys.dedup();
    let name = |k: &str| crate::model::items::key_file_name(k).to_string();
    keys.sort_by_key(|k| (name(k).to_lowercase(), k.clone()));
    keys.iter().map(|k| name(k)).collect()
}

/// "a", "a and b", "a, b and c".
fn join_and(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// What a bulk edit or a change does to a packed output or to a source packed into one; empty for other files.
/// The source side reads the packed-into index (one build per items revision), but the lines are strings built per
/// ask, so only a hover builds them, and a helper row's AccessKit description (ruling 3d-T19-1); a tile's AccessKit
/// node never does (`tile_access_text`, ruling 3d-F-9b).
fn pack_lines(model: &AppModel, item: &TextureItem) -> Vec<String> {
    if item.kind == ItemKind::Packed {
        let names = pack_source_names(model, item);
        if names.is_empty() {
            return vec![];
        }
        return vec![format!(
            "Packed output, made from {}. Bulk edits change unlocked settings on this output.",
            join_and(&names)
        )];
    }
    // The outputs (their keys, once each, sorted) whose actual source list holds `item`.
    let index = model.packed_into_index();
    let outputs = index.get(&item.key).map_or(&[][..], Vec::as_slice);
    let mut lines: Vec<String> = outputs
        .iter()
        .map(|j| format!("Packed into {j}: changing this file changes {j}."))
        .collect();
    if !lines.is_empty() && item.job.is_none() {
        lines
            .push("Bulk edits skip this source because it has no settings of its own.".to_string());
    }
    lines
}

/// The hover text of a tile: what the status means, then the warnings, the marked ones last under `MARKED_LINE`. A
/// no-set texture says `No set` in place of its question and its warnings (Note HF1), and returns before the pack
/// lines. A packed output says what it is made from; a packed source says what changing it changes (ruling 3d-R5).
pub fn tile_tooltip(model: &AppModel, item: &TextureItem, no_set: bool) -> String {
    tile_text(model, item, no_set, || pack_lines(model, item))
}

/// The tile's AccessKit text: [`tile_tooltip`] without the pack lines (the key, the status with its plain "Packed
/// into {j}" line, the warnings), as the hover read before ruling 3d-R5 (rulings 3d-F-9, 3d-F-9b).
fn tile_access_text(model: &AppModel, item: &TextureItem, no_set: bool) -> String {
    tile_text(model, item, no_set, Vec::new)
}

fn tile_text(
    model: &AppModel,
    item: &TextureItem,
    no_set: bool,
    pack_lines: impl FnOnce() -> Vec<String>,
) -> String {
    let mut lines = vec![item.key.clone()];
    if no_set {
        lines.push("No set".to_string());
        if !matches!(item.status, ItemStatus::Failed(_) | ItemStatus::Error(_)) {
            return lines.join("\n");
        }
    }
    let packs = pack_lines();
    let explained = !packs.is_empty();
    lines.extend(packs);
    match &item.status {
        ItemStatus::PackedInto(_) if explained => {}
        ItemStatus::Failed(e) => lines.push(format!("Failed: {e}")),
        ItemStatus::Error(codes) => lines.push(format!(
            "Error: {}",
            codes
                .iter()
                .map(|c| c.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        ItemStatus::Skipped(r) => lines.push(r.clone()),
        ItemStatus::NeedsDecision => lines.push("Undecided".to_string()),
        ItemStatus::PackedInto(j) => lines.push(format!("Packed into {j}")),
        ItemStatus::Ready => {}
    }
    if !no_set && !item.warnings.is_empty() {
        // Final fix wave A6: a marked warning is listed under its own line, after the others.
        use crate::model::bottom::{marked, with_marked, At};
        let at = At::Texture(item.key.clone());
        let (done, open): (Vec<_>, Vec<_>) =
            item.warnings.iter().partition(|w| marked(model, &at, w));
        let text = |ws: Vec<&engine::codes::Warning>| {
            ws.into_iter()
                .map(|w| crate::model::code_text::window_message(w).to_string())
                .collect()
        };
        lines.extend(with_marked(text(open), text(done)));
    }
    lines.join("\n")
}

/// Note RJ4: in the picture's place of a file that can't be read. The reason is the tile's hover and its Problems row.
fn cant_read(ui: &egui::Ui, box_: egui::Rect) {
    let text = |pos, anchor, s: &str, font| {
        ui.painter()
            .text(pos, anchor, s, font, ui.visuals().text_color());
    };
    let c = box_.center();
    text(
        c,
        egui::Align2::CENTER_BOTTOM,
        "⚠",
        egui::FontId::proportional(24.0),
    );
    text(
        c,
        egui::Align2::CENTER_TOP,
        "Can't read",
        egui::TextStyle::Small.resolve(ui.style()),
    );
}

/// `name` as it is when `fits` takes it, else cut in the middle: its start, `…`, then its last `_part` (without one, the
/// last 8 characters) and the extension. A part with no room is cut in its own middle, after as much of the start as fits
/// (the whole of a short one), so two suffixes that differ at either end stay apart; then the extension stands alone. A
/// name with no room for even that comes back whole.
fn cut_name(name: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(name) {
        return name.to_string();
    }
    let dot = name.rfind('.').unwrap_or(name.len());
    let back = |n: usize| name[..dot].char_indices().rev().nth(n - 1).map(|(i, _)| i);
    // A leading `_` is no suffix.
    let part = name[..dot]
        .rfind('_')
        .filter(|&i| i > 0)
        .or_else(|| back(8))
        .unwrap_or(dot);
    let (ext, suffix) = (&name[dot..], name[part..dot].chars().collect::<Vec<_>>());
    let cut_suffix = (2..suffix.len() / 2).rev().map(|n| {
        let (a, b) = (&suffix[..=n], &suffix[suffix.len() - n..]);
        a.iter().chain(&['…']).chain(b).collect::<String>()
    });
    let tails = std::iter::once((part, name[part..dot].to_string(), false))
        .chain(cut_suffix.map(|s| (part, s, true)))
        .chain(std::iter::once((dot, String::new(), false)));
    for (head, tail, whole) in tails {
        let cuts = name[..head].char_indices().skip(1).map(|(i, _)| i);
        let fit = cuts
            .map(|i| format!("{}…{tail}{ext}", &name[..i]))
            .chain(whole.then(|| format!("{}{tail}{ext}", &name[..head])))
            .take_while(|s| fits(s))
            .last();
        if let Some(s) = fit {
            return s;
        }
    }
    name.to_string()
}

/// The fitted tile names of one tile width, font and pixel scale; cleared when one of them moves or at `NAMES_MAX`.
#[derive(Clone, Default)]
struct FittedNames {
    stamp: Option<(u32, egui::FontId, u32, u64)>,
    names: std::collections::HashMap<String, Arc<str>>,
}

/// More than the tiles of a screen.
const NAMES_MAX: usize = 2048;

/// Note RJ5: `cut_name` to `width` in the tile's small font, kept, so a settled frame lays out no candidate.
fn fit_name(ui: &egui::Ui, name: &str, width: f32) -> Arc<str> {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let stamp = (
        width.to_bits(),
        font.clone(),
        ui.pixels_per_point().to_bits(),
        crate::fonts::generation(ui.ctx()),
    );
    let id = egui::Id::unique("fitted-tile-names");
    let kept = ui.data_mut(|d| {
        let c = d.get_temp_mut_or_insert_with(id, FittedNames::default);
        if c.stamp.as_ref() != Some(&stamp) || c.names.len() >= NAMES_MAX {
            c.names.clear();
            c.stamp = Some(stamp);
        }
        c.names.get(name).cloned()
    });
    // Outside the data lock: the layout takes the context's own.
    kept.unwrap_or_else(|| {
        let fit: Arc<str> = cut_name(name, |s| super::text_width(ui, s, &font) <= width).into();
        ui.data_mut(|d| {
            d.get_temp_mut_or_insert_with(id, FittedNames::default)
                .names
                .insert(name.to_owned(), fit.clone());
        });
        fit
    })
}

fn tile(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    thumbs: &mut ThumbCache,
    idx: usize,
    chosen: &HashSet<String>,
    size: f32,
) {
    let inner_h = tile_height(ui, size) - 2.0 * (TILE_MARGIN + TILE_STROKE);
    let item = &model.items[idx];
    let selected = chosen.contains(&item.key);
    let no_set = model.is_no_set(&item.key);
    let fill = if selected {
        ui.visuals().selection.bg_fill.linear_multiply(0.4)
    } else {
        egui::Color32::TRANSPARENT
    };
    let key = item.key.clone();
    // T7: the tile being dragged is dimmed; the ghost follows the pointer (`drag_ghost`).
    let dim = egui::DragAndDrop::payload::<crate::ui::sets_column::DragItem>(ui.ctx())
        .is_some_and(|p| p.0 == key);
    let opacity = ui.opacity();
    if dim {
        ui.set_opacity(opacity * 0.5);
    }
    // F3b: an `[inputs]` alias shows, so it never looks like the file was renamed on disk.
    let read_as = model
        .read_as_of(&key)
        .map(|a| a.rsplit(['/', '\\']).next().unwrap_or_default().to_string());
    let resp = egui::Frame::default()
        .stroke(egui::Stroke::new(
            TILE_STROKE,
            tile_border(ui, &item.status, no_set),
        ))
        .fill(fill)
        .inner_margin(TILE_MARGIN)
        .show(ui, |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            ui.set_width(size);
            ui.set_height(inner_h);
            ui.vertical_centered(|ui| {
                match thumbs.get(ui.ctx(), item) {
                    Some(t) => {
                        ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(size, size)));
                    }
                    None => {
                        let (_, box_) = ui.allocate_space(egui::vec2(size, size));
                        if item.unreadable {
                            cant_read(ui, box_);
                        }
                    }
                }
                let shown = fit_name(ui, &item.name, size);
                ui.add(egui::Label::new(egui::RichText::new(&*shown).small()).truncate())
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &item.name));
                let mut badges = vec![];
                if no_set {
                    badges.push("No set".to_string());
                } else if crate::model::bottom::item_warned(model, item) {
                    badges.push("⚠".to_string());
                }
                if let ItemStatus::PackedInto(j) = &item.status {
                    badges.push(format!("packed into {j}"));
                }
                if item.changed_on_disk {
                    badges.push("changed on disk".to_string());
                }
                if let Some(a) = &read_as {
                    badges.push(format!("read as {a}"));
                }
                let ready = !no_set && crate::model::bottom::tile_ready(model, item);
                ui.horizontal(|ui| {
                    if ready {
                        super::status::dot(ui, super::status::Status::Ready);
                    }
                    ui.add(
                        egui::Label::new(egui::RichText::new(badges.join("  ")).small()).truncate(),
                    );
                });
            });
        })
        .response
        .interact(egui::Sense::click_and_drag())
        .on_hover_ui(|ui| {
            ui.set_max_width(ui.spacing().tooltip_width);
            ui.label(tile_tooltip(model, item, no_set));
        });
    // Rulings 3d-F-9, 3d-F-9b: egui copies an `on_hover_text` string into the node (`describe_for_accessibility`);
    // `on_hover_ui` copies nothing. Make that copy here with egui's guards, from `tile_access_text` (key, status,
    // warnings; never the pack lines). While AccessKit is on, this runs for every visible tile each pass, as the old
    // `on_hover_text` string did; it builds no pack lines, so it scans no outputs.
    if ui.ctx().has_accesskit_node(resp.id) {
        ui.ctx().accesskit_node_builder(resp.id, |b| {
            let text = tile_access_text(model, item, no_set);
            if b.description().is_none() {
                b.set_description(text.clone());
            }
            if b.role() != egui::accesskit::Role::Label
                && b.labelled_by().is_empty()
                && b.label().is_none_or(str::is_empty)
            {
                b.set_label(text);
            }
        });
    }
    ui.set_opacity(opacity);
    // T7: hover and press show instantly; the frame's stroke was chosen before `interact`, so paint over it.
    // Not on the dimmed drag source: a full-opacity stroke would make it look lit (review I1).
    let base = tile_border(ui, &item.status, no_set);
    let stroke = interact_stroke(ui, &resp, base);
    if stroke != base && !dim {
        ui.painter().rect_stroke(
            resp.rect,
            ui.visuals().widgets.noninteractive.corner_radius,
            egui::Stroke::new(TILE_STROKE, stroke),
            egui::StrokeKind::Inside,
        );
    }
    resp.dnd_set_drag_payload(crate::ui::sets_column::DragItem(key.clone()));
    // F3a D4: a right-click on an unselected tile selects it alone first.
    if resp.secondary_clicked() {
        model.right_click_item(&key);
    }
    let mut picked = None;
    resp.context_menu(|ui| {
        picked = bulk_menu(ui, &model.menu_title(false), &model.item_menu());
    });
    if let Some(a) = picked {
        model.menu_picked(a);
    } else if resp.double_clicked() {
        super::after_commit(ui.ctx(), model, move |m| m.expand(&key));
    } else if resp.clicked() {
        // Note FC8 (BN3): a new selection waits a frame for a focused field to commit.
        let mods = ui.input(|i| i.modifiers);
        super::after_commit(ui.ctx(), model, move |m| {
            // Note IN12: a plain click selects this texture alone, so another one's preview must not cover it.
            if !mods.command && !mods.shift {
                m.close_other_preview(&key);
            }
            m.click_item(&key, mods.command, mods.shift)
        });
    }
}

/// What the Textures column derives from the selection, the filters and the items; rebuilt only when those change.
pub struct ColumnStats {
    pub summary: Option<String>,
    pub chosen: HashSet<String>,
    /// The selected sets (the Sets column's per-pill test).
    pub sets: HashSet<String>,
    /// The header's "≈ VRAM: …" line for the selection (Backlog L15).
    pub vram: String,
}

#[derive(Clone)]
struct StatsKey {
    views: std::sync::Weak<Vec<crate::model::sets::SetView>>,
    items: u64,
    filter: crate::model::Filter,
    search: String,
    sort: SortKey,
    selection: crate::model::Selection,
    selection_rev: u64,
    /// Bumped when header sizes land, so the VRAM text follows with the selection unchanged.
    sizes: u64,
}

/// `changed on disk` and `undecided` stay uncounted here: they are one cheap pass and move without the items revision.
pub fn column_stats(ctx: &egui::Context, model: &mut AppModel) -> Arc<ColumnStats> {
    let views = crate::model::sets::views(model);
    let id = egui::Id::unique("column-stats");
    type Stats = Option<(StatsKey, Arc<ColumnStats>)>;
    if let Some(stats) = ctx.data_mut(|d| {
        let cache = d.get_temp_mut_or_insert_with::<Stats>(id, || None);
        cache
            .as_ref()
            .filter(|(k, _)| {
                k.views.as_ptr() == Arc::as_ptr(&views)
                    && k.items == model.items_rev()
                    && k.filter == model.filter
                    && k.search == model.search
                    && k.sort == model.prefs.sort
                    && k.selection == model.selection
                    && k.selection_rev == model.multi.selection_rev
                    && k.sizes == model.sizes_rev()
            })
            .map(|(_, stats)| stats.clone())
    }) {
        return stats;
    }
    let key = StatsKey {
        views: Arc::downgrade(&views),
        items: model.items_rev(),
        filter: model.filter.clone(),
        search: model.search.clone(),
        sort: model.prefs.sort,
        selection: model.selection.clone(),
        selection_rev: model.multi.selection_rev,
        sizes: model.sizes_rev(),
    };
    let items = model.selected_items();
    // Asking for the sizes can start a header job; the key above then changes when it lands.
    let vram = model.vram_text(&items);
    let s = Arc::new(ColumnStats {
        summary: model.selection_summary(false),
        chosen: items.into_iter().collect(),
        sets: model.selected_set_ids().into_iter().collect(),
        vram,
    });
    ctx.data_mut(|d| d.insert_temp(id, Some((key, s.clone()))));
    s
}

pub fn textures(ui: &mut egui::Ui, model: &mut AppModel, thumbs: &mut ThumbCache) {
    // Note FB13 (C23): one line however many are selected. The "undecided" link keeps its place on the right;
    // the selection count truncates, with the full text on hover.
    let stats = column_stats(ui.ctx(), model);
    // The pill counts are cached by the items revision: this is the count `undecided` makes.
    let n = model.filter_counts().needs_decision;
    let mut open_undecided = false;
    ui.horizontal(|ui| {
        collapse_arrow(ui, model, crate::ui::Column::Textures);
        egui::Sides::new().shrink_left().truncate().show(
            ui,
            |ui| {
                ui.heading("Textures");
                if let Some(s) = &stats.summary {
                    ui.add(egui::Label::new(egui::RichText::new(s).strong()).truncate());
                }
            },
            |ui| {
                // Notes FB13, RJ8: the link stays at every width, as its count alone where the title has no room beside it.
                let text = format!("{n} undecided");
                let w = |s: &str, style: egui::TextStyle| {
                    super::text_width(ui, s, &style.resolve(ui.style()))
                };
                let gap = ui.spacing().item_spacing.x;
                let both =
                    w("Textures", egui::TextStyle::Heading) + gap + w(&text, egui::TextStyle::Body);
                if n > 0 {
                    let shown = if both <= ui.available_width() {
                        egui::RichText::new(&text)
                    } else {
                        // Underlined, or a bare number doesn't look like a link.
                        egui::RichText::new(n.to_string()).underline()
                    };
                    let link = ui.link(shown.color(ui.visuals().warn_fg_color));
                    link.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &text));
                    open_undecided = link.clicked();
                }
            },
        );
    });
    if open_undecided {
        model.open_problems(Some(crate::model::bottom::ProblemsFilter::Undecided));
    }
    let changed = model.changed_on_disk_count();
    if changed > 0 {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("{changed} changed on disk"),
            );
            if ui.button("Reload").clicked() {
                model.reload_changed();
            }
        });
    }
    filter_row(ui, model);
    super::name_input(
        crate::look::text_box(
            ui,
            egui::TextEdit::singleline(&mut model.search)
                .hint_text("Search")
                .desired_width(f32::INFINITY),
        ),
        "Search textures",
    );
    ui.separator();
    let visible = model.visible_shared();
    let helpers = model.visible_helpers_shared();
    if visible.is_empty() {
        if model.root.is_some() && !model.busy() {
            if model.filters_active() && !model.items.is_empty() {
                ui.label(format!(
                    "No textures match the filters ({} hidden)",
                    model.hidden_by_filters()
                ));
                if ui.button("Clear filters").clicked() {
                    model.clear_filters();
                }
            } else {
                ui.weak("No textures to show.");
            }
        }
        if helpers.is_empty() {
            return;
        }
    }
    // One set per frame keeps the per-tile test O(1) however many are selected.
    let stats = column_stats(ui.ctx(), model);
    let chosen = &stats.chosen;
    // A tile never runs wider than the column, so a narrow column still shows one.
    let chrome = 2.0 * (TILE_MARGIN + TILE_STROKE);
    let size = model
        .prefs
        .tile
        .min(ui.available_width() - SCROLL_ALLOWANCE - chrome)
        .max(ColumnPrefs::TILE_RANGE.0);
    let tile_h = tile_height(ui, size);
    let tile_w = size + chrome;
    let gap = ui.spacing().item_spacing.x;
    let cols = (((ui.available_width() - SCROLL_ALLOWANCE + gap) / (tile_w + gap)) as usize).max(1);
    let rows = visible.len().div_ceil(cols);
    // Item 5: Up and Down move by this row's width, and a texture the keys or the palette moved to scrolls into view.
    model.nav.cols = cols;
    let row_step = tile_h + ui.spacing().item_spacing.y;

    // Note DY16: the helper group under the tiles: a header line, then fixed-height rows.
    let helper_h = helper_row_height(ui);
    let header_h = if helpers.is_empty() {
        0.0
    } else {
        // The header is a Button: its height is the larger of the minimum and one line plus its padding.
        let line =
            ui.text_style_height(&egui::TextStyle::Body) + 2.0 * ui.spacing().button_padding.y;
        line.max(ui.spacing().interact_size.y) + ui.spacing().item_spacing.y
    };
    let tiles_h = rows as f32 * row_step;
    // Item 5 and Note FB12: a texture the keys or the palette moved to scrolls into view (a tile row, or a helper row,
    // which the palette opened the group for).
    let helper_top = tiles_h + header_h;
    let reveal = model.nav.reveal_item.take().and_then(|k| {
        let tile = visible.iter().position(|&i| model.items[i].key == k);
        match tile {
            Some(n) => Some(((n / cols) as f32 * row_step, tile_h)),
            None => helpers
                .iter()
                .position(|&i| model.items[i].key == k)
                .map(|n| (helper_top + n as f32 * helper_h, helper_h)),
        }
    });
    // Note FB12: the group is open unless the user collapsed it; collapsed, only the header line is laid out.
    let open = !model.filter.hide_helpers;
    let shown = if open { helpers.len() } else { 0 };
    let total = tiles_h + header_h + shown as f32 * helper_h;
    let mut toggle = false;
    let mut drawn = 0usize;
    // ui-rules 3.2 (Note JJ2): a bar drawn without hover. Its widest (10 px, hovered) stays inside the tiles'
    // `SCROLL_ALLOWANCE`.
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            ui.set_height(total);
            let origin = ui.max_rect().min;
            let width = ui.max_rect().width();
            // Only what intersects the viewport is laid out (rule 9.2); the reveal's rectangle is computed.
            if let Some((y, h)) = reveal {
                let rect =
                    egui::Rect::from_min_size(origin + egui::vec2(0.0, y), egui::vec2(width, h));
                ui.scroll_to_rect(rect, None);
            }
            let first = (viewport.min.y / row_step).floor().max(0.0) as usize;
            let last = ((viewport.max.y / row_step).ceil().max(0.0) as usize).min(rows);
            for r in first..last {
                let row = &visible[r * cols..((r + 1) * cols).min(visible.len())];
                let rect = egui::Rect::from_min_size(
                    origin + egui::vec2(0.0, r as f32 * row_step),
                    egui::vec2(width, tile_h),
                );
                ui.push_id(("tile-row", r), |ui| {
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(rect)
                            .layout(egui::Layout::left_to_right(egui::Align::Min)),
                        |ui| {
                            for &idx in row {
                                tile(ui, model, thumbs, idx, chosen, size);
                            }
                        },
                    );
                });
            }
            if helpers.is_empty() {
                return;
            }
            let header = egui::Rect::from_min_size(
                origin + egui::vec2(0.0, tiles_h),
                egui::vec2(width, header_h),
            );
            if viewport.translate(origin.to_vec2()).intersects(header) {
                // An explicit id: opening or closing never shifts other widgets' auto ids.
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .id_salt("helpers-header")
                        .max_rect(header),
                    |ui| {
                        let name = format!("Helpers ({})", helpers.len());
                        let arrow = if open { "▾" } else { "▸" };
                        let r = ui.add(
                            egui::Button::new(
                                egui::RichText::new(format!("{arrow} {name}")).strong(),
                            )
                            .frame(false),
                        );
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Button, true, open, &name)
                        });
                        let hover = if open {
                            "Collapse the helper files (AO, masks, layers…)"
                        } else {
                            "Show the helper files (AO, masks, layers…)"
                        };
                        toggle = r.on_hover_text(hover).clicked();
                    },
                );
            }
            let top = tiles_h + header_h;
            let first = ((viewport.min.y - top) / helper_h).floor().max(0.0) as usize;
            let last = (((viewport.max.y - top) / helper_h).ceil().max(0.0) as usize).min(shown);
            for n in first..last {
                let idx = helpers[n];
                let rect = egui::Rect::from_min_size(
                    origin + egui::vec2(0.0, top + n as f32 * helper_h),
                    egui::vec2(width, helper_h),
                );
                helper_row(ui, model, thumbs, idx, chosen, rect);
                drawn += 1;
            }
        });
    if toggle {
        model.filter.hide_helpers = open;
    }
    #[cfg(feature = "test-hooks")]
    ui.ctx()
        .data_mut(|d| d.insert_temp(egui::Id::unique(HELPER_ROWS_DRAWN), drawn));
}

/// Where the helper rows laid out in the last frame are counted (tests: only the rows in view).
#[cfg(feature = "test-hooks")]
const HELPER_ROWS_DRAWN: &str = "helper-rows-drawn";

#[cfg(feature = "test-hooks")]
pub fn helper_rows_drawn(ctx: &egui::Context) -> usize {
    ctx.data(|d| d.get_temp(egui::Id::unique(HELPER_ROWS_DRAWN)))
        .unwrap_or(0)
}

/// A helper row's fixed height: 24 px, or one line of text plus 6, whichever is larger.
fn helper_row_height(ui: &egui::Ui) -> f32 {
    HELPER_ROW_H.max(ui.text_style_height(&egui::TextStyle::Body) + 6.0)
}

const HELPER_ROW_H: f32 = 24.0;
const HELPER_THUMB: f32 = 20.0;

/// Note DY16: one helper row in `rect`: a 20 px thumbnail and the file name on the left; where it goes ("→ targets"
/// or "not used") and the role chip on the right. A click selects it as a tile click does.
fn helper_row(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    thumbs: &mut ThumbCache,
    idx: usize,
    chosen: &HashSet<String>,
    rect: egui::Rect,
) {
    let item = &model.items[idx];
    let Some(h) = item.helper.clone() else {
        return;
    };
    let key = item.key.clone();
    // Note HF1: a no-set helper reads `No set` in place of its role and where it goes.
    let no_set = model.is_no_set(&key);
    let target = crate::model::items::helper_target_text(&h);
    let role = h.role.label();
    // Registered before the cells, so the truncated labels keep their hover (the topmost widget wins the click).
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("helper-row", &key)),
        egui::Sense::click_and_drag(),
    );
    // Note HH5: dropped on a set card, as a tile is (a no-set helper is on no card, so this is its one way there).
    resp.dnd_set_drag_payload(crate::ui::sets_column::DragItem(key.clone()));
    let by_you = if h.role_hand_set { " (set by you)" } else { "" };
    let name = if no_set {
        format!("Helper {}: No set", item.name)
    } else {
        format!("Helper {}: {role}{by_you}, {target}", item.name)
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    // Ruling 3d-T19-1: what changing this file changes is the row's AccessKit description (the name stays as
    // above); the drawn hover is the target label's. A no-set helper has neither. AccessKit runs the closure only
    // while a screen reader or a test reads the tree.
    if !no_set {
        ui.ctx().accesskit_node_builder(resp.id, |b| {
            let lines = pack_lines(model, item);
            if !lines.is_empty() {
                b.set_description(lines.join("\n"));
            }
        });
    }
    if chosen.contains(&key) {
        ui.painter().rect_filled(
            rect,
            2.0,
            ui.visuals().selection.bg_fill.linear_multiply(0.4),
        );
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 2.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let width = rect.width();
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.style_mut().interaction.selectable_labels = false;
        egui::Sides::new()
            .height(rect.height())
            .shrink_left()
            .truncate()
            .show(
                ui,
                |ui| {
                    let (r, _) = ui
                        .allocate_exact_size(egui::Vec2::splat(HELPER_THUMB), egui::Sense::hover());
                    thumbs.paint(ui, Some(item), r, 2.0);
                    ui.add(egui::Label::new(&item.name).truncate());
                },
                |ui| {
                    // The name keeps at least half the row; right to left: the chip, then the target.
                    ui.set_max_width(width * 0.5);
                    if no_set {
                        ui.add(egui::Label::new(egui::RichText::new("No set").weak()).truncate());
                        return;
                    }
                    role_chip(ui, &role, h.role_hand_set);
                    let shown = if let Some(sets) = crate::model::items::used_by(&h) {
                        format!("used by {sets}")
                    } else if h.fills.is_empty() {
                        "not used".to_string()
                    } else {
                        format!("→ {}", target.trim_start_matches("fills "))
                    };
                    ui.add(egui::Label::new(egui::RichText::new(shown).weak()).truncate())
                        .on_hover_ui(|ui| {
                            ui.set_max_width(ui.spacing().tooltip_width);
                            let mut lines = vec![crate::model::items::helper_target_files(
                                &h,
                                model.helper_tails(&h),
                            )];
                            lines.extend(pack_lines(model, item));
                            ui.label(lines.join("\n"));
                        });
                },
            );
    });
    if resp.clicked() {
        let mods = ui.input(|i| i.modifiers);
        super::after_commit(ui.ctx(), model, move |m| {
            m.click_item(&key, mods.command, mods.shift)
        });
    }
}

/// A helper's role as a small framed chip; a role the user set reads "✎ <role>" in amber.
fn role_chip(ui: &mut egui::Ui, role: &str, hand_set: bool) {
    let text = if hand_set {
        egui::RichText::new(format!("✎ {role}")).color(ui.visuals().warn_fg_color)
    } else {
        egui::RichText::new(role)
    };
    egui::Frame::new()
        .fill(ui.visuals().widgets.noninteractive.weak_bg_fill)
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(egui::Label::new(text.small()).truncate());
        });
}

/// A compact combo: `name` and the current choice in one box (a label beside it would hold the column wider), the
/// hover text says what it filters. `a11y` is its accessible name (E28): short, where the hover is a sentence.
fn pick<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    (name, a11y): (&str, &str),
    hover: &str,
    current: &mut T,
    options: &[(T, String)],
) {
    let text = options
        .iter()
        .find(|o| o.0 == *current)
        .map_or("?", |o| o.1.as_str());
    let r = egui::ComboBox::from_id_salt(name)
        .width(ui.available_width())
        .selected_text(format!("{name}: {text}"))
        .show_ui_036(ui, |ui| {
            for (v, label) in options {
                ui.selectable_value(current, *v, label);
            }
        })
        .response;
    super::name_input(r, a11y).on_hover_text(hover);
}

/// "Any or a value" over a filter's `Option<String>`. The current value is listed even if the folder has none of it,
/// so a saved filter is never invisible.
fn value_combo(
    ui: &mut egui::Ui,
    name: (&str, &str),
    hover: &str,
    current: &mut Option<String>,
    present: &[String],
    show: impl Fn(&str) -> String,
) {
    let extra = current.as_ref().filter(|c| !present.contains(c));
    let mut options = vec![(None, "Any".to_string())];
    options.extend(
        present
            .iter()
            .chain(extra)
            .map(|v| (Some(v.as_str()), show(v))),
    );
    let mut now = current.as_deref();
    pick(ui, name, hover, &mut now, &options);
    if now != current.as_deref() {
        *current = now.map(str::to_string);
    }
}

/// The filter pills with their counts, the Filter ▾ popup and the tile buttons, in one wrapped row (A6, R16).
fn filter_row(ui: &mut egui::Ui, model: &mut AppModel) {
    let c = model.filter_counts();
    ui.horizontal_wrapped(|ui| {
        let f = &mut model.filter;
        for (on, text, hover) in [
            (
                &mut f.needs_decision,
                format!("Undecided {}", c.needs_decision),
                "Only undecided textures: the ones that still wait for your answer",
            ),
            (
                &mut f.warnings,
                format!("Warnings {}", c.warnings),
                "Only textures with warnings",
            ),
            (
                &mut f.failed,
                format!("Failed {}", c.failed),
                "Only textures that failed to plan or export",
            ),
            (
                &mut f.not_in_set,
                format!("Not in a set {}", c.not_in_set),
                "Only textures that are not a member of any set",
            ),
        ] {
            if ui
                .add(
                    egui::Button::selectable(*on, text)
                        .corner_radius(10)
                        .frame_when_inactive(true),
                )
                .on_hover_text(hover)
                .clicked()
            {
                *on = !*on;
            }
        }
        // A7: Sort is not a filter, so it stays out of the count.
        let k = [
            f.subtype.is_some(),
            f.format.is_some(),
            f.set != SetFilter::Any,
        ]
        .iter()
        .filter(|on| **on)
        .count();
        let text = if k == 0 {
            "Filter ▾".to_string()
        } else {
            format!("Filter ({k}) ▾")
        };
        combo_menu(ui, "textures-filter", &text, |ui| filter_popup(ui, model));
        let lo = ColumnPrefs::TILE_RANGE.0;
        let hi = ColumnPrefs::tile_cap(ui.ctx().pixels_per_point());
        let tile = model.prefs.tile;
        // R16: a saved size off the 16 grid loads as it is and steps from there.
        for (glyph, name, hover, to, enabled) in [
            (
                "−",
                "Smaller tiles",
                "Smaller thumbnails",
                (tile - TILE_STEP).max(lo),
                tile > lo,
            ),
            (
                "+",
                "Larger tiles",
                "Larger thumbnails",
                (tile + TILE_STEP).min(hi),
                tile < hi,
            ),
        ] {
            let r = ui.add_enabled(enabled, egui::Button::new(glyph));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
            if r.on_hover_text(format!("{hover} ({lo} to {hi} points)"))
                .clicked()
            {
                model.prefs.tile = to;
            }
        }
    });
}

/// Where a [`combo_menu`] keeps the pass it was last shown open in, under `.with(key)`; the bare id holds
/// `(pass, key id)` of the last one open, for [`combo_menu_open`].
const COMBO_MENU: &str = "sdc-combo-menu";

/// Whether a combo menu was open at the last pass. [`super::actions::keys`] holds the shortcuts then, as it does for
/// egui's own popups, so Esc reaches the menu. A menu not drawn at the last pass (another view) is closed.
pub(crate) fn combo_menu_open(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64, egui::Id)>(egui::Id::unique(COMBO_MENU)))
        .is_some_and(|(p, _)| p + 1 == pass)
}

/// A menu that holds combos or colour pickers (final review I2; the 3D View menu, Note GK). A child popup takes
/// egui's one open-popup slot, which would close a menu kept there, so this menu keeps its own open state, under
/// `key`; and a click while one of its popups is open (a pick, or a click off it) only closes that popup. A click
/// outside, Esc or the button closes the menu.
pub(crate) fn combo_menu(
    ui: &mut egui::Ui,
    key: &str,
    label: &str,
    content: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let any = egui::Id::unique(COMBO_MENU);
    let id = any.with(key);
    let pass = ui.ctx().cumulative_pass_nr();
    let button = ui.button(label);
    let mut open = ui
        .data(|d| d.get_temp::<u64>(id))
        .is_some_and(|p| p + 1 == pass);
    let child_open = egui::Popup::is_any_open(ui.ctx());
    if button.clicked() {
        open = !open;
    }
    let shown = egui::Popup::menu(&button)
        .open_bool(&mut open)
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .show(content);
    if shown.is_some_and(|r| !child_open && !button.clicked() && r.response.clicked_elsewhere()) {
        open = false;
    }
    ui.data_mut(|d| {
        if open {
            d.insert_temp(id, pass);
            d.insert_temp(any, (pass, id));
        } else {
            d.remove::<u64>(id);
            // Only this menu's own mark: another menu drawn earlier this pass may be the open one.
            if d.get_temp::<(u64, egui::Id)>(any)
                .is_some_and(|(_, k)| k == id)
            {
                d.remove::<(u64, egui::Id)>(any);
            }
        }
    });
    button
}

/// How far a tile button moves the size.
const TILE_STEP: f32 = 16.0;
/// Every combo in the popup is this wide.
const POPUP_COMBO_WIDTH: f32 = 220.0;

/// The sub-type, format and set-membership combos and the sort. A combo is a nested layout, so each gets an
/// exact-width slot (AG124: `ComboBox::width` is only a minimum and a truncated combo takes all the room left).
fn filter_popup(ui: &mut egui::Ui, model: &mut AppModel) {
    let o = model.filter_options();
    let slot = egui::vec2(POPUP_COMBO_WIDTH, ui.spacing().interact_size.y);
    ui.allocate_ui(slot, |ui| {
        value_combo(
            ui,
            ("Filter by type", "Filter by type"),
            "Only textures of this type (the types in this folder)",
            &mut model.filter.subtype,
            &o.subtypes,
            str::to_string,
        )
    });
    ui.allocate_ui(slot, |ui| {
        value_combo(
            ui,
            ("Output format", "Output format filter"),
            "Only textures that will be written in this DDS format",
            &mut model.filter.format,
            &o.formats,
            str::to_uppercase,
        )
    });
    ui.allocate_ui(slot, |ui| {
        pick(
            ui,
            ("Set membership", "Set membership filter"),
            "Only textures in a set of more than one texture, or only those that are not",
            &mut model.filter.set,
            &SetFilter::ALL.map(|s| (s, s.label().to_string())),
        )
    });
    ui.allocate_ui(slot, |ui| {
        pick(
            ui,
            ("Sort", "Sort order"),
            "Order of the tiles. Source size lists the largest first; Status lists errors, warnings, undecided, \
             then the rest. Ties go by name.",
            &mut model.prefs.sort,
            &SortKey::ALL.map(|s| (s, s.label().to_string())),
        )
    });
}

pub(super) fn status_word(s: RecipeStatus) -> &'static str {
    match s {
        RecipeStatus::Run => "run",
        RecipeStatus::Conflict => "conflict",
        RecipeStatus::Failed => "failed",
        RecipeStatus::Disabled => "disabled",
    }
}

pub(super) fn status_colour(s: RecipeStatus, v: &egui::Visuals) -> Option<egui::Color32> {
    match s {
        RecipeStatus::Conflict => Some(v.warn_fg_color),
        RecipeStatus::Failed => Some(v.error_fg_color),
        RecipeStatus::Run | RecipeStatus::Disabled => None,
    }
}
/// T7: the stroke of a tile or chip: `base` for a status colour (AMBER, RED), else the widget visuals' press or hover
/// stroke. Instant, no animation.
pub(super) fn interact_stroke(
    ui: &egui::Ui,
    resp: &egui::Response,
    base: egui::Color32,
) -> egui::Color32 {
    let w = &ui.visuals().widgets;
    if base == AMBER || base == RED {
        base
    } else if resp.is_pointer_button_down_on() {
        w.active.bg_stroke.color
    } else if resp.hovered() {
        w.hovered.bg_stroke.color
    } else {
        base
    }
}

/// T7 K10: the dragged texture's ghost, a 40 x 40 thumbnail beside the pointer. Painted once per frame from the
/// payload, not from the source widget, so it survives a source that scrolled out of a virtualised list.
pub(super) fn drag_ghost(ctx: &egui::Context, model: &AppModel, thumbs: &mut ThumbCache) {
    let Some(key) = crate::ui::sets_column::dragged_item_key(ctx) else {
        return;
    };
    // No repaint request: the ghost moves only with pointer events, and egui repaints after the release frame's
    // events, which takes the ghost away (final review D1).
    let (Some(pos), Some(item)) = (ctx.pointer_interact_pos(), model.item(&key)) else {
        return;
    };
    let rect = egui::Rect::from_min_size(pos + egui::vec2(12.0, 12.0), egui::Vec2::splat(40.0));
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("drag-ghost"),
    ));
    match thumbs.get(ctx, item) {
        Some(t) => painter.image(
            t.id(),
            // Fitted, not stretched (review M2): a non-square thumbnail keeps its aspect in the 40 x 40 box.
            egui::Rect::from_center_size(
                rect.center(),
                t.size_vec2() * (rect.width() / t.size_vec2().max_elem()),
            ),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE.gamma_multiply(0.75),
        ),
        None => painter.rect_filled(
            rect,
            2.0,
            ctx.global_style()
                .visuals
                .widgets
                .noninteractive
                .weak_bg_fill,
        ),
    };
}

pub(super) fn member(
    ui: &mut egui::Ui,
    item: &TextureItem,
    selected: bool,
    locked: bool,
    pgp_locked: bool,
    thumbs: &mut ThumbCache,
    // A line added to the one hover (a set card's "borrowed from …"), built only when the hover shows.
    note: Option<&dyn Fn() -> String>,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(MEMBER, MEMBER), egui::Sense::click_and_drag());
    if ui.is_rect_visible(rect) {
        thumbs.paint(ui, Some(item), rect, 2.0);
        let color = if selected {
            ui.visuals().selection.stroke.color
        } else {
            interact_stroke(ui, &response, border_of(ui, &item.status))
        };
        ui.painter().rect_stroke(
            rect,
            2.0,
            egui::Stroke::new(if selected { 2.0 } else { 1.0 }, color),
            egui::StrokeKind::Inside,
        );
        paint_locks(ui, rect, locked, pgp_locked);
    }
    // built when the tooltip shows or a screen reader reads the node, not per frame; the AccessKit description says
    // what the hover says (final wave Group 5: the file, its locks and the caller's note, such as a link's target)
    let text = || {
        let mut hover = item.name.clone();
        if locked {
            hover.push_str(" (slot pinned)");
        }
        if pgp_locked {
            hover.push_str(" (kept by PGPatcher: the mesh's original texture is used)");
        }
        if let Some(n) = note {
            hover.push('\n');
            hover.push_str(&n());
        }
        hover.push('\n');
        hover.push_str(MEMBER_HINT);
        hover
    };
    ui.ctx()
        .accesskit_node_builder(response.id, |b| b.set_description(text()));
    // Note JW7: the chip can still be the drag target under +K. Give the click target its hover first.
    if response.contains_pointer()
        && ui
            .ctx()
            .viewport(|vp| vp.hits.click.is_some_and(|hit| hit.id != response.id))
    {
        return response;
    }
    response.on_hover_ui(|ui| {
        ui.label(text());
    })
}

/// The lock glyphs of a chip at `rect`, the one copy of their geometry (final wave Group 5 and ledger 92): the slot
/// pin top right (F3a Task 8), PGPatcher's lock top left (Note AN, FC9 (AN6): a grey padlock, not a status). Each is a
/// `LOCK_GLYPH` px glyph `LOCK_INSET` px in from its corner.
pub(super) fn paint_locks(ui: &egui::Ui, rect: egui::Rect, locked: bool, pgp_locked: bool) {
    if locked {
        ui.painter().text(
            rect.right_top() + egui::vec2(-LOCK_INSET, LOCK_INSET),
            egui::Align2::RIGHT_TOP,
            "🔒",
            egui::FontId::proportional(LOCK_GLYPH),
            ui.visuals().strong_text_color(),
        );
    }
    if pgp_locked {
        ui.painter().text(
            rect.left_top() + egui::vec2(LOCK_INSET, LOCK_INSET),
            egui::Align2::LEFT_TOP,
            "🔒",
            egui::FontId::proportional(LOCK_GLYPH),
            ui.visuals().weak_text_color(),
        );
    }
}

/// A chip lock's glyph size and its inset from the chip's corner (`paint_locks`; `sets_column`'s link mark sits
/// between the two lock cells).
pub(super) const LOCK_GLYPH: f32 = 10.0;
pub(super) const LOCK_INSET: f32 = 1.0;

/// The export folder as a prefix of set keys: `<export folder>/`.
pub fn export_prefix(model: &AppModel) -> String {
    format!(
        "{}/",
        model
            .sets_root()
            .to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
    )
}

/// A set key is the output path without extension; the export folder in front of it is noise.
pub fn set_label(export_root: &str, key: &str) -> String {
    let k = key.replace('\\', "/");
    if k.len() > export_root.len()
        && k.is_char_boundary(export_root.len())
        && k[..export_root.len()].eq_ignore_ascii_case(export_root)
    {
        k[export_root.len()..].to_string()
    } else {
        k
    }
}

/// Note HF6: the "Move to group" entry and its submenu, from `model.group_entries` (the header entry first). One
/// source for the set card's menu and the bulk menu. Returns the entry's response and the clicked choice.
pub(super) fn group_submenu(
    ui: &mut egui::Ui,
    entries: &[MenuEntry],
) -> (egui::Response, Option<MenuAction>) {
    let (head, items) = entries.split_first().expect("the header entry comes first");
    let mut picked = None;
    let r = ui
        .add_enabled_ui(head.disabled.is_none(), |ui| {
            crate::look::menu_button_036(ui, &head.label, |ui| {
                for l in items {
                    let r = ui.add_enabled(l.disabled.is_none(), egui::Button::new(&l.label));
                    let r = super::off_hover(r, l.disabled.as_deref());
                    if r.clicked() {
                        picked = Some(l.action.clone());
                        ui.close();
                    }
                }
            })
        })
        .response;
    (super::off_hover(r, head.disabled.as_deref()), picked)
}

/// F3a D4: a right-click menu drawn from `entries` under its count title; the members-of-kind entries go in a
/// "Select members of kind" submenu, the slot menu's links in "From another set" and "Link to a file in this set", the
/// group choices in "Move to group". The menus are lists so F3b can append. Returns the clicked action.
pub(super) fn bulk_menu(
    ui: &mut egui::Ui,
    title: &str,
    entries: &[MenuEntry],
) -> Option<MenuAction> {
    let mut picked = None;
    ui.label(egui::RichText::new(title).strong());
    ui.separator();
    let (kinds, rest): (Vec<&MenuEntry>, Vec<&MenuEntry>) = entries
        .iter()
        .partition(|e| matches!(e.action, MenuAction::SelectMembersOfKind(_)));
    let (own, rest): (Vec<&MenuEntry>, Vec<&MenuEntry>) = rest
        .into_iter()
        .partition(|e| matches!(e.action, MenuAction::OwnLink { .. }));
    // F3a Task 8: the `SlotLink` entries (`SlotBorrow` on slots 9 and 10, Note JD2) go in the "From another set"
    // submenu, which their header entry draws.
    let (links, rest): (Vec<&MenuEntry>, Vec<&MenuEntry>) = rest.into_iter().partition(|e| {
        matches!(
            e.action,
            MenuAction::SlotLink { .. } | MenuAction::SlotBorrow { .. }
        )
    });
    // Note HF6: the group choices go in the "Move to group" submenu, which its header entry draws.
    let (groups, rest): (Vec<&MenuEntry>, Vec<&MenuEntry>) = rest.into_iter().partition(|e| {
        matches!(
            e.action,
            MenuAction::ToGroup(_) | MenuAction::ToNewGroup | MenuAction::ToNoGroup
        )
    });
    for e in rest {
        if e.action == MenuAction::MoveToGroup {
            let all: Vec<MenuEntry> = std::iter::once(e)
                .chain(groups.iter().copied())
                .cloned()
                .collect();
            let (_, p) = group_submenu(ui, &all);
            picked = p.or(picked);
            continue;
        }
        let submenu = match e.action {
            MenuAction::FromAnotherSet => Some(&links),
            MenuAction::FromOwnFiles => Some(&own),
            _ => None,
        };
        if let Some(links) = submenu {
            let r = ui
                .add_enabled_ui(e.disabled.is_none(), |ui| {
                    crate::look::menu_button_036(ui, &e.label, |ui| {
                        for l in links {
                            let r =
                                ui.add_enabled(l.disabled.is_none(), egui::Button::new(&l.label));
                            let r = super::off_hover(r, l.disabled.as_deref());
                            if r.clicked() {
                                picked = Some(l.action.clone());
                                ui.close();
                            }
                        }
                    })
                })
                .response;
            if let Some(why) = &e.disabled {
                r.on_disabled_hover_text(why);
            }
            continue;
        }
        let r = ui.add_enabled(e.disabled.is_none(), egui::Button::new(&e.label));
        let r = match &e.disabled {
            Some(why) => r.on_disabled_hover_text(why),
            // Note FI11 (D14): the label is in words; the term and the key ride on hover.
            None => match &e.action {
                MenuAction::SlotLock { .. } => {
                    r.on_hover_text("Pinned slots refuse other files (sdc.toml pin)")
                }
                MenuAction::PgpLock { n, .. } => r.on_hover_text(format!(
                    "PGPatcher lock: {} in the JSON",
                    crate::pgp::prefix::lock_key(*n).unwrap_or("lock")
                )),
                _ => r,
            },
        };
        if r.clicked() {
            picked = Some(e.action.clone());
            ui.close();
        }
    }
    if !kinds.is_empty() {
        crate::look::menu_button_036(ui, "Select members of kind", |ui| {
            for e in kinds {
                if ui.button(&e.label).clicked() {
                    picked = Some(e.action.clone());
                    ui.close();
                }
            }
        });
    }
    picked
}
