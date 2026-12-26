//! Note FB7 (review C6, amendment F): Presets, the TruePBR JSON editor and Settings (Note JI1) are tabs of the centre
//! column, not floating windows. Pop out shows a view in an OS window of its own (for a second monitor); Dock brings it
//! back.
use super::{json_editor, presets, settings_tab};
use crate::model::{AppModel, CentreTab};
use eframe::egui;

/// The views that can be docked or popped out: (tab, title, popped-out window size, body).
type Body = fn(&mut egui::Ui, &mut AppModel);
const VIEWS: [(CentreTab, &str, [f32; 2], Body); 3] = [
    (
        CentreTab::Presets,
        presets::TITLE,
        [900.0, 760.0],
        presets::view,
    ),
    (
        CentreTab::Json,
        json_editor::WINDOW_TITLE,
        [980.0, 760.0],
        json_editor::view,
    ),
    (
        CentreTab::Settings,
        settings_tab::TITLE,
        [720.0, 760.0],
        settings_tab::view,
    ),
];

/// (open, popped out) of a view; `Selection` has neither.
fn flags(model: &mut AppModel, tab: CentreTab) -> Option<(&mut bool, &mut bool)> {
    match tab {
        CentreTab::Selection => None,
        CentreTab::Presets => Some((&mut model.presets_open, &mut model.presets_popped)),
        CentreTab::Json => Some((&mut model.json_editor_open, &mut model.json_editor_popped)),
        CentreTab::Settings => Some((&mut model.settings_tab_open, &mut model.settings_tab_popped)),
    }
}

/// The tab strip over the centre while a view is docked there: Selection, then each docked view. A click brings
/// that tab to the front. Accessible names end in "tab" so they never collide with the views' headings (rule 8.1).
/// It takes one auto id whether drawn or not, so the centre's widgets keep theirs when a view opens or closes.
pub fn strip(ui: &mut egui::Ui, model: &mut AppModel) {
    let docked: Vec<(CentreTab, &str)> = VIEWS
        .iter()
        .filter(|(t, ..)| flags(model, *t).is_some_and(|(open, popped)| *open && !*popped))
        .map(|(t, title, ..)| (*t, *title))
        .collect();
    if docked.is_empty() {
        ui.skip_ahead_auto_ids(1);
        return;
    }
    let front = model.centre_front();
    // One child scope: it advances the parent's auto ids by exactly one, as the skip above does.
    ui.push_id("centre-tabs", |ui| strip_row(ui, model, front, docked));
}

fn strip_row(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    front: CentreTab,
    docked: Vec<(CentreTab, &str)>,
) {
    ui.horizontal_wrapped(|ui| {
        for (tab, title) in std::iter::once((CentreTab::Selection, "Selection")).chain(docked) {
            let on = front == tab;
            let text = egui::RichText::new(title);
            let r = ui.add(
                egui::Button::selectable(on, if on { text.strong() } else { text })
                    .frame_when_inactive(true),
            );
            r.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("{title} tab"))
            });
            if tab == CentreTab::Selection {
                r.clone().on_hover_text("The selected texture or set");
            }
            // Note FC8, HS9: the switch hides the view this frame, so a focused field commits first.
            super::commit_click(ui, &r, model, move |m| m.centre_tab = tab);
        }
    });
    ui.separator();
}

/// Close, then Pop out (docked) or Dock (popped out): for the right-to-left end of a view's heading row. The visible
/// text is short; the accessible name adds the view ("Close Presets"), since one view can be docked while the other
/// is popped out (rule 8.4).
pub fn controls(ui: &mut egui::Ui, model: &mut AppModel, tab: CentreTab) {
    let title = VIEWS.iter().find(|v| v.0 == tab).map_or("", |v| v.1);
    let Some((_, popped)) = flags(model, tab) else {
        return;
    };
    let button = |ui: &mut egui::Ui, text: &str, hover: &str| {
        let (r, enabled) = (ui.button(text), ui.is_enabled());
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, enabled, format!("{text} {title}"))
        });
        if hover.is_empty() {
            r
        } else {
            r.on_hover_text(hover)
        }
    };
    let popped = *popped;
    let close = button(ui, "Close", "");
    super::commit_click(ui, &close, model, move |m| {
        if let Some((open, _)) = flags(m, tab) {
            *open = false;
        }
    });
    let toggle = if popped {
        button(ui, "Dock", "Back into the centre column")
    } else {
        button(
            ui,
            "Pop out",
            "Show it in a window of its own, for a second monitor",
        )
    };
    super::commit_click(ui, &toggle, model, move |m| {
        if let Some((_, flag)) = flags(m, tab) {
            *flag = !popped;
            if popped {
                m.centre_tab = tab;
                m.reveal_centre = true;
            }
        }
    });
}

/// Note RT1: the windows with the keyboard focus in a text field, and those asked to end that typing, a bit each: the
/// main window's, then `VIEWS`'. egui keeps the focus per window, and only the window being drawn can change its own.
#[derive(Clone, Copy, Default, PartialEq)]
struct Typing {
    field: u8,
    end: u8,
}

const MAIN: u8 = 1;

/// The bit of view `n` of [`VIEWS`].
fn view_bit(n: usize) -> u8 {
    MAIN << (n + 1)
}

fn view_id(title: &str) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("sdc-centre-view", title))
}

/// The bit of the window being drawn.
fn own_bit(ctx: &egui::Context) -> u8 {
    let id = ctx.viewport_id();
    if id == egui::ViewportId::ROOT {
        return MAIN;
    }
    let view = VIEWS.iter().position(|v| view_id(v.1) == id);
    view.map_or(MAIN, view_bit)
}

fn typing_id() -> egui::Id {
    egui::Id::unique("windows-typing")
}

fn typing(ctx: &egui::Context) -> Typing {
    ctx.data(|d| d.get_temp(typing_id())).unwrap_or_default()
}

fn set_typing(ctx: &egui::Context, f: impl FnOnce(&mut Typing)) {
    ctx.data_mut(|d| f(d.get_temp_mut_or_default(typing_id())));
}

/// Whether a text field of any window has the keyboard focus, as of that window's last frame.
pub(super) fn field_anywhere(ctx: &egui::Context) -> bool {
    typing(ctx).field != 0
}

/// [`field_anywhere`], but for the window being drawn.
pub(super) fn field_elsewhere(ctx: &egui::Context) -> bool {
    let field = typing(ctx).field;
    field != 0 && field & !own_bit(ctx) != 0
}

/// Ends the typing in every window but the one being drawn, each as it next draws.
fn end_typing_elsewhere(ctx: &egui::Context) {
    if field_elsewhere(ctx) {
        let own = own_bit(ctx);
        set_typing(ctx, |t| t.end |= t.field & !own);
    }
}

/// Ends the typing in every window: each focused field commits as it next draws.
pub(super) fn end_typing(ctx: &egui::Context) {
    ctx.memory_mut(|m| m.stop_text_input());
    end_typing_elsewhere(ctx);
}

/// A press in one window ends the typing in the others, as a press beside a field does in the field's own window.
fn end_typing_on_press(ctx: &egui::Context) {
    if ctx.input(|i| i.pointer.any_pressed()) {
        end_typing_elsewhere(ctx);
    }
}

/// The start of a main window's frame, before anything draws; more than once in a frame is as once. False while a
/// window still has to draw the field it was asked to leave: what waits for the typed text waits for the next frame.
pub(super) fn main_starts(ctx: &egui::Context) -> bool {
    end_typing_on_press(ctx);
    let end = typing(ctx).end;
    if end & MAIN != 0 {
        ctx.memory_mut(|m| m.stop_text_input());
    }
    end == 0
}

fn is_popped(model: &mut AppModel, tab: CentreTab) -> bool {
    flags(model, tab).is_some_and(|(open, popped)| *open && *popped)
}

/// Each popped-out view in its own OS window (an embedded one where the platform has none, and by default in tests).
/// Closing the window closes the view. Immediate viewports: they draw with the app's model. Called once in each frame
/// of the main window, after its fields.
pub fn popped(ctx: &egui::Context, model: &mut AppModel) {
    let before = typing(ctx);
    if !VIEWS.iter().any(|v| is_popped(model, v.0)) {
        if before != Typing::default() {
            set_typing(ctx, |t| *t = Typing::default());
            ctx.request_repaint();
        }
        return;
    }
    window_drawn(ctx, MAIN);
    for (n, (tab, title, size, body)) in VIEWS.into_iter().enumerate() {
        if !is_popped(model, tab) {
            set_typing(ctx, |t| {
                t.field &= !view_bit(n);
                t.end &= !view_bit(n);
            });
            continue;
        }
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("{title} — {}", crate::PRODUCT_NAME))
            .with_inner_size(size);
        ctx.show_viewport_immediate(view_id(title), builder, |ui, class| {
            let close = ui.ctx().input(|i| i.viewport().close_requested());
            if close {
                if let Some((open, _)) = flags(model, tab) {
                    *open = false;
                }
            }
            match class {
                egui::ViewportClass::EmbeddedWindow => body(ui, model),
                _ => own_window(ui, model, view_bit(n), close, body),
            }
        });
    }
    // The header's Save follows, and what waits for a window to end its typing runs.
    if typing(ctx) != before {
        ctx.request_repaint();
    }
}

/// A popped-out view in an OS window, which has its own keyboard focus and keys. `close`: its title bar's X was
/// pressed, so this is its last frame.
fn own_window(ui: &mut egui::Ui, model: &mut AppModel, bit: u8, close: bool, body: Body) {
    let ctx = ui.ctx().clone();
    // Before the body: a field commits as it draws without the focus it had.
    if close || typing(&ctx).end & bit != 0 {
        ctx.memory_mut(|m| m.stop_text_input());
    }
    end_typing_on_press(&ctx);
    super::actions::popped_keys(&ctx, model);
    egui::CentralPanel::default().show(ui, |ui| body(ui, model));
    super::actions::copy_from_the_field_alone(&ctx);
    window_drawn(&ctx, bit);
}

/// The window of `bit` has drawn its fields, so it has ended the typing it was asked to end.
fn window_drawn(ctx: &egui::Context, bit: u8) {
    let field = super::actions::text_field_focused(ctx);
    set_typing(ctx, |t| {
        t.end &= !bit;
        t.field = (t.field & !bit) | if field { bit } else { 0 };
    });
}
