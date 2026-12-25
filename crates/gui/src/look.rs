//! egui 0.36.2's look, kept on egui 0.37 (owner rulings 1 and 2 of the 0.37 upgrade): its spacing, its widget
//! visuals, its TextEdit margin and no rubber band past a scroll area's edge. `fonts::install_system_fonts` applies
//! `pin_036_style` to both themes, so the app and every kittest harness get it.
use eframe::egui;

/// 0.36.2's TextEdit margin (`R\egui-0.36.2\src\widgets\text_edit\builder.rs:136`). 0.37 takes `button_padding`
/// instead, which is 2 pt short under the pinned (4, 1). `text_box` sets it; a `TextEdit` added another way sets it
/// itself, or has a frame of its own (`look::tests::every_text_edit_carries_the_036_margin`).
pub const TEXT_EDIT_MARGIN: egui::Margin = egui::Margin::symmetric(4, 2);

/// Horizontal gap that keeps the narrow project header on one row at 1055 px.
pub const COMPACT_HEADER_GAP: f32 = 3.5;

/// Sets `style` to 0.36.2's defaults where 0.37 changed them (survey 4.2a): `button_padding`, `interact_size`, the
/// widget visuals of `style`'s theme, and no rubber band. 0.37's kinetic `decay_time`/`stop_distance` stay: 0.36.2's
/// hard-coded momentum cannot be written in them. Also sets the text colours (`readable_text`).
pub fn pin_036_style(style: &mut egui::Style) {
    style.spacing.button_padding = egui::vec2(4.0, 1.0);
    style.spacing.interact_size = egui::vec2(40.0, 18.0);
    style.spacing.scroll.kinetic.rubber_band = false;
    style.visuals.widgets = if style.visuals.dark_mode {
        widgets_036_dark()
    } else {
        // The alpha is the style's value for every disabled widget; `Ui::disable` multiplies the opacity on each
        // call, so a section disabled inside a disabled one still fades twice (Note NS3, from IN20).
        style.visuals.disabled_alpha = LIGHT_DISABLED_ALPHA;
        widgets_036_light()
    };
    readable_text(&mut style.visuals);
}

/// Note RJ9: text at 4.5:1 or more on the window's ground of each theme. egui's weak text (0.6 of the text colour) is
/// 2.7:1 there, its light link blue 2.8:1.
fn readable_text(v: &mut egui::Visuals) {
    (v.warn_fg_color, v.error_fg_color) = crate::ui::status::text_colours(v.dark_mode);
    v.weak_text_color = Some(egui::Color32::from_gray(if v.dark_mode {
        135
    } else {
        100
    }));
    if !v.dark_mode {
        v.hyperlink_color = egui::Color32::from_rgb(0, 100, 180);
    }
}

/// `disabled_alpha` in the light theme: egui's 0.5 leaves a disabled field's text at a contrast of 2.6 (Note NS3).
pub(crate) const LIGHT_DISABLED_ALPHA: f32 = 0.85;

/// A text edit whose box has an edge in the light theme, where the theme's `inactive.bg_stroke` is none and a button
/// reads the same stroke (Note NS3, from IN20), and with the 0.36.2 margin (`TEXT_EDIT_MARGIN`). Every `TextEdit` in
/// `ui` goes through it (`look::tests::every_text_edit_carries_the_036_margin`).
pub(crate) fn text_box(ui: &mut egui::Ui, edit: egui::TextEdit<'_>) -> egui::Response {
    let r = ui.add(edit.margin(TEXT_EDIT_MARGIN));
    text_box_edge(ui, &r);
    r
}

/// The edge `text_box` paints over a box. The edge is painted over the box rather than set in the style, so nothing
/// is cloned per field; egui's own hover and focus strokes stay while the field is on (only a focusable response is
/// a text edit that paints them; the input name box's frame is not). It is at least one physical pixel wide: below
/// that epaint fades the line a second time and the edge drops under 1.5:1 at 80 % zoom.
pub(crate) fn text_box_edge(ui: &egui::Ui, r: &egui::Response) {
    if ui.visuals().dark_mode {
        return;
    }
    // egui paints its focus stroke on the frame the focus is lost; lost_focus stays true one frame longer.
    let own_stroke = r.sense.is_focusable()
        && ui.is_enabled()
        && (r.hovered() || r.has_focus() || ui.ctx().memory(|m| m.had_focus_last_frame(r.id)));
    if own_stroke {
        return;
    }
    let edge = ui.visuals().widgets.noninteractive.bg_stroke.color;
    let width = 1.0_f32.max(1.0 / ui.ctx().pixels_per_point());
    ui.painter().rect_stroke(
        r.rect,
        ui.visuals().widgets.inactive.corner_radius,
        egui::Stroke::new(width, edge),
        egui::StrokeKind::Inside,
    );
}

/// Shows a `ComboBox` as 0.36.2 did: inside a `ui.horizontal` row of its own (`R\egui-0.36.2\src\containers\
/// combo_box.rs:234`). 0.37 draws it in the caller's layout (`R\egui-0.37.0\src\containers\combo_box.rs:265`), so a
/// long value wraps in a vertical layout (the row gave it `TextWrapMode::Extend`, `R\egui-0.36.2\src\ui.rs:589`) and
/// a combo beside a 19 pt button sits half a point higher. Every `ComboBox` in `ui` goes through it
/// (`look::tests::every_combo_box_is_shown_through_show_ui_036`).
pub trait Combo036 {
    fn show_ui_036<R>(
        self,
        ui: &mut egui::Ui,
        menu_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<Option<R>>;
}

impl Combo036 for egui::ComboBox<'_> {
    fn show_ui_036<R>(
        self,
        ui: &mut egui::Ui,
        menu_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<Option<R>> {
        ui.horizontal(|ui| self.show_ui(ui, menu_contents)).inner
    }
}

/// 0.36.2's submenu arrow, a text glyph (`R\egui-0.36.2\src\containers\menu.rs:344-347`).
pub const SUBMENU_ARROW_036: &str = "⏵";

/// `Ui::menu_button` as 0.36.2 drew it. Inside a menu, 0.37 paints the submenu arrow as a 14 pt triangle atom
/// (`R\egui-0.37.0\src\containers\menu.rs:492-511`), so the entry is 1 px wider than 0.36.2's 13 pt "⏵" glyph and the
/// arrow sits 2 px higher. This puts the glyph back through `SubMenuButton::from_button`, the hook 0.37 gives for it
/// (`:514-518`), and keeps the accessible name the entry's text, as JL4 records (0.36.2 read "Move to group ⏵").
/// Outside a menu it is `MenuButton::new`, as `Ui::menu_button` is (`R\egui-0.37.0\src\ui.rs:2927-2931`). Every
/// menu button in `ui` goes through it (`look::tests::every_menu_button_goes_through_menu_button_036`).
pub fn menu_button_036<R>(
    ui: &mut egui::Ui,
    text: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    menu_button_036_with_config(ui, text, egui::menu::MenuConfig::find(ui), add_contents)
}

pub fn menu_button_036_with_config<R>(
    ui: &mut egui::Ui,
    text: &str,
    config: egui::menu::MenuConfig,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let closes_on_activation = matches!(
        config.close_behavior,
        egui::PopupCloseBehavior::CloseOnClick
    );
    let add_contents = move |ui: &mut egui::Ui| {
        let r = add_contents(ui);
        if closes_on_activation {
            close_on_key_activation(ui);
        }
        r
    };
    let (response, inner) = if egui::menu::is_in_menu(ui) {
        let button = egui::Button::new(text).right_text(SUBMENU_ARROW_036);
        let (r, inner) = egui::menu::SubMenuButton::from_button(button)
            .config(config)
            .ui(ui, add_contents);
        (r.accessible_name(text), inner)
    } else {
        egui::menu::MenuButton::new(text)
            .config(config)
            .ui(ui, add_contents)
    };
    egui::InnerResponse::new(inner.map(|i| i.inner), response)
}

/// Note NS2: egui closes a menu only on a pointer click (`containers/popup.rs:659-676`), so Enter or Space on a
/// focused item left it open. This closes the menu stack when the key activated a click-only widget of this menu
/// (a button or tick; not a text box or drag value, whose Enter is theirs) other than a submenu entry, which opens its
/// submenu instead.
fn close_on_key_activation(ui: &egui::Ui) {
    if !ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space)) {
        return;
    }
    let Some(id) = ui.memory(|m| m.focused()) else {
        return;
    };
    let in_this_menu = ui.ctx().viewport(|v| {
        v.this_pass.widgets.get(id).is_some_and(|w| {
            w.layer_id == ui.layer_id() && w.sense.senses_click() && !w.sense.senses_drag()
        })
    });
    let opens_submenu = egui::menu::MenuState::from_ui(ui, |s, _| {
        s.open_item == Some(egui::menu::SubMenu::id_from_widget_id(id))
    });
    if in_this_menu && !opens_submenu {
        ui.close();
    }
}

/// `ScrollStyle::thin()` without 0.37's rubber band, for the areas that scope a thin bar.
pub fn thin_scroll() -> egui::style::ScrollStyle {
    let mut s = egui::style::ScrollStyle::thin();
    s.kinetic.rubber_band = false;
    s
}

fn visuals(
    weak_bg_fill: egui::Color32,
    bg_fill: egui::Color32,
    bg_stroke: egui::Stroke,
    fg_stroke: egui::Stroke,
    corner_radius: u8,
) -> egui::style::WidgetVisuals {
    egui::style::WidgetVisuals {
        weak_bg_fill,
        bg_fill,
        bg_stroke,
        fg_stroke,
        corner_radius: egui::CornerRadius::same(corner_radius),
        expansion: 0.0,
    }
}

/// 0.36.2's `Widgets::dark()`, field by field (`R\egui-0.36.2\src\style.rs:1680-1724`).
fn widgets_036_dark() -> egui::style::Widgets {
    use egui::{Color32, Stroke};
    let grey = Color32::from_gray;
    egui::style::Widgets {
        noninteractive: visuals(
            grey(27),
            grey(27),
            Stroke::new(1.0, grey(60)),
            Stroke::new(1.0, grey(140)),
            2,
        ),
        inactive: visuals(
            grey(60),
            grey(60),
            Stroke::default(),
            Stroke::new(1.0, grey(180)),
            2,
        ),
        hovered: visuals(
            grey(70),
            grey(70),
            Stroke::new(1.0, grey(150)),
            Stroke::new(1.5, grey(240)),
            3,
        ),
        active: visuals(
            grey(55),
            grey(55),
            Stroke::new(1.0, Color32::WHITE),
            Stroke::new(2.0, Color32::WHITE),
            2,
        ),
        open: visuals(
            grey(45),
            grey(27),
            Stroke::new(1.0, grey(60)),
            Stroke::new(1.0, grey(210)),
            2,
        ),
    }
}

/// 0.36.2's `Widgets::light()`, field by field (`R\egui-0.36.2\src\style.rs:1726-1770`).
fn widgets_036_light() -> egui::style::Widgets {
    use egui::{Color32, Stroke};
    let grey = Color32::from_gray;
    egui::style::Widgets {
        noninteractive: visuals(
            grey(248),
            grey(248),
            Stroke::new(1.0, grey(190)),
            Stroke::new(1.0, grey(80)),
            2,
        ),
        inactive: visuals(
            grey(230),
            grey(230),
            Stroke::default(),
            Stroke::new(1.0, grey(60)),
            2,
        ),
        hovered: visuals(
            grey(220),
            grey(220),
            Stroke::new(1.0, grey(105)),
            Stroke::new(1.5, Color32::BLACK),
            3,
        ),
        active: visuals(
            grey(165),
            grey(165),
            Stroke::new(1.0, Color32::BLACK),
            Stroke::new(2.0, Color32::BLACK),
            2,
        ),
        open: visuals(
            grey(220),
            grey(220),
            Stroke::new(1.0, grey(160)),
            Stroke::new(1.0, Color32::BLACK),
            2,
        ),
    }
}

/// Every `.rs` file under `crates/gui/src`, for the source scans here and in `ui::panel_ids`.
#[cfg(test)]
pub(crate) fn src_rs_files() -> Vec<std::path::PathBuf> {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = vec![];
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::FontChoice;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.05
    }

    fn screen() -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        }
    }

    /// One pass with no renderer: the font texture's deltas are dropped on purpose.
    fn run(
        ctx: &egui::Context,
        input: egui::RawInput,
        ui: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        let mut out = ctx.run_ui(input, ui);
        out.textures_delta.clear();
        out
    }

    /// A context setup, as `fonts::install_system_fonts`.
    type Setup = fn(&egui::Context) -> Result<FontChoice, std::convert::Infallible>;

    /// A dark-theme context with `setup` applied (the app's `install_system_fonts`).
    fn context(setup: Setup) -> egui::Context {
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Dark);
        setup(&ctx).expect("system fonts");
        ctx
    }

    #[derive(Debug, Default)]
    struct Sizes {
        button: egui::Vec2,
        combo: egui::Vec2,
        check: egui::Vec2,
        edit: egui::Vec2,
        drag: egui::Vec2,
        drag_edit: egui::Vec2,
    }

    /// Each widget's size after 4 passes; then the DragValue is focused (edit mode) and 4 more passes run.
    fn sizes_after(setup: Setup) -> Sizes {
        let ctx = context(setup);
        let (mut text, mut on, mut value) = (String::from("x"), false, 0.0_f32);
        let mut s = Sizes::default();
        let mut drag_id = None;
        let mut pass = |ctx: &egui::Context, s: &mut Sizes, drag_id: &mut Option<egui::Id>| {
            run(ctx, screen(), |ui| {
                s.button = ui.button("Undo").rect.size();
                s.combo = egui::ComboBox::from_id_salt("look-combo")
                    .width(120.0)
                    .selected_text("A")
                    .show_ui_036(ui, |_| {})
                    .response
                    .rect
                    .size();
                s.check = ui.checkbox(&mut on, "Check").rect.size();
                s.edit = text_box(
                    ui,
                    egui::TextEdit::singleline(&mut text).margin(TEXT_EDIT_MARGIN),
                )
                .rect
                .size();
                let r = ui.add(egui::DragValue::new(&mut value));
                *drag_id = Some(r.id);
                if r.has_focus() {
                    s.drag_edit = r.rect.size();
                } else {
                    s.drag = r.rect.size();
                }
            });
        };
        for _ in 0..4 {
            pass(&ctx, &mut s, &mut drag_id);
        }
        ctx.memory_mut(|m| m.request_focus(drag_id.expect("a DragValue was drawn")));
        for _ in 0..4 {
            pass(&ctx, &mut s, &mut drag_id);
        }
        s
    }

    #[test]
    fn the_widgets_keep_their_036_sizes() {
        // Segoe UI 14 pt (fonts::install_system_fonts); 0.36.2 values from survey 4.2 and the 2026-11-16 probe (4.2a).
        let s = sizes_after(crate::fonts::install_system_fonts);
        assert!(
            near(s.button.x, 39.6) && near(s.button.y, 19.0),
            "button {:?}",
            s.button
        );
        assert!(
            near(s.combo.x, 120.0) && near(s.combo.y, 19.0),
            "combo .width(120) {:?}",
            s.combo
        );
        assert!(near(s.check.y, 18.0), "checkbox {:?}", s.check);
        assert!(
            near(s.edit.y, 21.28),
            "TextEdit with TEXT_EDIT_MARGIN {:?}",
            s.edit
        );
        assert!(
            near(s.drag.x, 40.0) && near(s.drag.y, 19.0),
            "DragValue {:?}",
            s.drag
        );
        assert!(
            near(s.drag_edit.y, 19.28),
            "DragValue in edit mode {:?}",
            s.drag_edit
        );
    }

    #[test]
    fn widget_visuals_are_036s_in_both_themes() {
        // 180: R\egui-0.36.2\src\style.rs Widgets::dark() inactive fg_stroke; 60: Widgets::light() inactive fg_stroke,
        // `:1740` ("fg_stroke: Stroke::new(1.0, Color32::from_gray(60)), // button text").
        for (theme, grey_inactive_fg) in [(egui::Theme::Dark, 180), (egui::Theme::Light, 60)] {
            let mut s = theme.default_style();
            pin_036_style(&mut s);
            let w = &s.visuals.widgets;
            assert_eq!(
                w.inactive.corner_radius,
                egui::CornerRadius::same(2),
                "{theme:?}"
            );
            assert_eq!(
                w.hovered.corner_radius,
                egui::CornerRadius::same(3),
                "{theme:?}"
            );
            assert_eq!(
                w.noninteractive.corner_radius,
                egui::CornerRadius::same(2),
                "{theme:?}"
            );
            assert_eq!(
                w.inactive.fg_stroke.color,
                egui::Color32::from_gray(grey_inactive_fg),
                "{theme:?}"
            );
        }
        // Survey 4.2a's pinned rows: active and open radii, and the dark hovered fill and text.
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let mut s = theme.default_style();
            pin_036_style(&mut s);
            assert_eq!(
                s.visuals.widgets.active.corner_radius,
                egui::CornerRadius::same(2),
                "{theme:?}"
            );
            assert_eq!(
                s.visuals.widgets.open.corner_radius,
                egui::CornerRadius::same(2),
                "{theme:?}"
            );
        }
        let mut d = egui::Theme::Dark.default_style();
        pin_036_style(&mut d);
        let w = &d.visuals.widgets;
        assert_eq!(w.inactive.weak_bg_fill, egui::Color32::from_gray(60));
        assert_eq!(w.hovered.weak_bg_fill, egui::Color32::from_gray(70));
        assert_eq!(w.active.weak_bg_fill, egui::Color32::from_gray(55));
        assert_eq!(w.hovered.fg_stroke.color, egui::Color32::from_gray(240));
    }

    struct Painted {
        text_edit_focused: egui::epaint::RectShape,
        checkbox_box: egui::epaint::RectShape,
    }

    fn rects(shape: &egui::Shape, out: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(r) => out.push(r.clone()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, out)),
            _ => {}
        }
    }

    /// The largest filled `Shape::Rect` painted inside `area` (grown by 1 pt for a stroke drawn outside). 0.37 also
    /// paints a larger unfilled rect with square corners in a checkbox's row; the box is the filled one.
    fn rect_in(shapes: &[egui::epaint::ClippedShape], area: egui::Rect) -> egui::epaint::RectShape {
        let mut all = Vec::new();
        shapes.iter().for_each(|c| rects(&c.shape, &mut all));
        all.into_iter()
            .filter(|r| {
                area.expand(1.0).contains_rect(r.rect) && r.fill != egui::Color32::TRANSPARENT
            })
            .max_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
            .unwrap_or_else(|| panic!("no rect painted in {area:?}"))
    }

    /// Dark theme: 4 passes, then the TextEdit is focused and 4 more passes run; the painted rects of the last pass.
    fn painted_after(setup: Setup) -> Painted {
        let ctx = context(setup);
        let (mut text, mut on) = (String::new(), false);
        let edit_id = egui::Id::unique("look-edit");
        let mut last = None;
        for n in 0..8 {
            if n == 4 {
                ctx.memory_mut(|m| m.request_focus(edit_id));
            }
            let (mut edit, mut check) = (egui::Rect::NOTHING, egui::Rect::NOTHING);
            let out = run(&ctx, screen(), |ui| {
                edit = text_box(
                    ui,
                    egui::TextEdit::singleline(&mut text)
                        .id(edit_id)
                        .margin(TEXT_EDIT_MARGIN),
                )
                .rect;
                check = ui.checkbox(&mut on, "Check").rect;
            });
            last = Some((out.shapes, edit, check));
        }
        let (shapes, edit, check) = last.expect("8 passes ran");
        assert!(
            ctx.memory(|m| m.has_focus(edit_id)),
            "the TextEdit took focus"
        );
        Painted {
            text_edit_focused: rect_in(&shapes, edit),
            checkbox_box: rect_in(&shapes, check),
        }
    }

    #[test]
    fn a_focused_text_edit_and_a_checkbox_paint_as_in_036() {
        // Dark theme, install_system_fonts, Context::run_ui at 1280x800. Read the painted `Shape::Rect` that lies in each
        // widget's rect (as the survey 4.2a shape probe does). 0.36.2 values from that probe.
        let p = painted_after(crate::fonts::install_system_fonts);
        assert_eq!(
            p.text_edit_focused.stroke,
            egui::Stroke::new(1.0, egui::Color32::from_rgb(0xC0, 0xDE, 0xFF))
        );
        assert_eq!(
            p.text_edit_focused.corner_radius,
            egui::CornerRadius::same(2)
        );
        assert_eq!(p.text_edit_focused.fill, egui::Color32::from_gray(10));
        assert_eq!(p.checkbox_box.corner_radius, egui::CornerRadius::same(2));
        assert_eq!(p.checkbox_box.fill, egui::Color32::from_gray(60));
        assert!(
            near(p.checkbox_box.rect.width(), 14.0),
            "{:?}",
            p.checkbox_box.rect
        );
    }

    /// A 200 pt tall area over "row 0".."row 39", its scroll style set by `scroll` from the pinned app style: row 0's
    /// painted top at rest, then while the content is dragged 200 pt down from the top and held for 2 passes.
    fn first_row_top_while_dragging_past_top(
        scroll: fn(&mut egui::style::ScrollStyle),
    ) -> (f32, Vec<f32>) {
        let ctx = context(crate::fonts::install_system_fonts);
        let mut time = 0.0;
        let mut pass = |events: Vec<egui::Event>| {
            time += 1.0 / 60.0;
            let mut top = f32::NAN;
            let mut input = screen();
            input.time = Some(time);
            input.events = events;
            run(&ctx, input, |ui| {
                ui.allocate_ui(egui::vec2(300.0, 200.0), |ui| {
                    scroll(&mut ui.spacing_mut().scroll);
                    egui::ScrollArea::vertical()
                        .id_salt("look-scroll")
                        .max_height(200.0)
                        // 300 pt wide, so the press at x = 30 lands on a row, not on the bar of a shrunk area.
                        .auto_shrink(false)
                        .show(ui, |ui| {
                            for n in 0..40 {
                                let r = ui.label(format!("row {n}"));
                                if n == 0 {
                                    top = r.rect.top();
                                }
                            }
                        });
                });
            });
            top
        };
        let start = egui::pos2(30.0, 30.0);
        let moved = |y: f32| egui::Event::PointerMoved(start + egui::vec2(0.0, y));
        let button = |pressed: bool, y: f32| egui::Event::PointerButton {
            pos: start + egui::vec2(0.0, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        // Drag-to-scroll is on only once egui has seen a touch screen (`DragScroll::OnTouch`, 0.36.2 and 0.37 alike).
        let touch = |phase| egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase,
            pos: egui::pos2(1000.0, 700.0),
            force: None,
        };
        pass(vec![
            touch(egui::TouchPhase::Start),
            touch(egui::TouchPhase::End),
        ]);
        pass(vec![moved(0.0)]);
        let rest = pass(vec![]);
        pass(vec![button(true, 0.0)]);
        for step in 1..=10 {
            pass(vec![moved(20.0 * step as f32)]);
        }
        let held = vec![pass(vec![]), pass(vec![])];
        pass(vec![button(false, 200.0)]);
        (rest, held)
    }

    #[test]
    fn a_drag_past_the_end_of_a_thin_scroll_list_stops_at_the_edge() {
        // Review Focus 5. Reads the painted row, not ScrollArea State: `clamped_offset()` hides any overscroll.
        let (rest, held) = first_row_top_while_dragging_past_top(|s| *s = thin_scroll());
        assert!(
            held.iter().all(|&t| near(t, rest)),
            "rest {rest}, held {held:?}"
        );
        // Control: the same drag with the rubber band on pulls the row below `rest`, so the drag did scroll.
        let (rest, held) = first_row_top_while_dragging_past_top(|s| {
            *s = thin_scroll();
            s.kinetic.rubber_band = true;
        });
        assert!(
            held.iter().all(|&t| t > rest + 5.0),
            "rubber band on: rest {rest}, held {held:?}"
        );
        // The app's own style (pin_036_style) on a default ScrollArea, and its control.
        let (rest, held) = first_row_top_while_dragging_past_top(|_| {});
        assert!(
            held.iter().all(|&t| near(t, rest)),
            "pinned default style: rest {rest}, held {held:?}"
        );
        let (rest, held) = first_row_top_while_dragging_past_top(|s| s.kinetic.rubber_band = true);
        assert!(
            held.iter().all(|&t| t > rest + 5.0),
            "pinned default style, rubber band on: rest {rest}, held {held:?}"
        );
        assert!(!thin_scroll().kinetic.rubber_band);
        assert_eq!(
            thin_scroll().bar_width,
            egui::style::ScrollStyle::thin().bar_width
        );
        // The pinned style turns it off for every other scroll area too.
        let mut s = egui::Style::default();
        pin_036_style(&mut s);
        assert!(!s.spacing.scroll.kinetic.rubber_band);
    }

    #[test]
    fn every_combo_box_is_shown_through_show_ui_036() {
        // `ComboBox::show_ui` and `show_index` are the only ways to show one (egui 0.37 `containers/combo_box.rs:237`,
        // `:298`), so a builder returned from a function is caught where it is shown.
        let re = regex::Regex::new(r"\.show_(ui|index)\(").unwrap();
        let (mut hits, mut own, mut through) = (vec![], false, 0);
        for f in &src_rs_files() {
            let text = std::fs::read_to_string(f).unwrap();
            through += text.matches(".show_ui_036(").count();
            for (n, line) in text.lines().enumerate() {
                if !re.is_match(line) {
                    continue;
                }
                if f.file_name().is_some_and(|n| n == "look.rs") && line.contains("self.show_ui(") {
                    own = true;
                } else {
                    hits.push(format!("{}:{}", f.display(), n + 1));
                }
            }
        }
        assert!(own, "the scan found no show_ui in Combo036 itself");
        assert!(through > 30, "the scan found {through} show_ui_036 calls");
        assert!(
            hits.is_empty(),
            "combo boxes shown without look::Combo036: {hits:#?}"
        );
    }

    /// The method names and argument texts of the builder chain that starts at `text[open..]` (an opening `(`):
    /// `(..).margin(..).hint_text(..)` gives `[("margin", ".."), ("hint_text", "..")]`. Line comments between the
    /// calls are skipped; a string literal holding an unmatched bracket would end the chain early (none does).
    fn chain_calls(text: &str, open: usize) -> Vec<(String, String)> {
        let b = text.as_bytes();
        // The index just past the `)` that closes the `(` at `i`.
        let close = |mut i: usize| {
            let mut depth = 0;
            loop {
                match b[i] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            return i + 1;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
        };
        let mut calls = vec![];
        let mut i = close(open);
        loop {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if text[i..].starts_with("//") {
                i += text[i..].find('\n').unwrap_or(text.len() - i);
                continue;
            }
            if b.get(i) != Some(&b'.') {
                return calls;
            }
            let name_end = i
                + 1
                + text[i + 1..]
                    .find(|c: char| !c.is_alphanumeric() && c != '_')
                    .unwrap();
            if b[name_end] != b'(' {
                return calls; // a field, not a call
            }
            let end = close(name_end);
            calls.push((
                text[i + 1..name_end].to_string(),
                text[name_end + 1..end - 1].to_string(),
            ));
            i = end;
        }
    }

    /// The json name field's form (`add_enabled` with a closure around `text_box`) takes the id and rect the plain
    /// `add_enabled(.., TextEdit)` took: no child `Ui` shifts the auto-id or the layout.
    #[test]
    fn a_text_box_in_add_enabled_keeps_the_plain_widgets_id_and_rect() {
        let (mut plain, mut boxed) = (String::new(), String::new());
        let (mut a, mut b) = (None, None);
        let ctx = egui::Context::default();
        run(&ctx, screen(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Name");
                let edit = egui::TextEdit::singleline(&mut plain).margin(TEXT_EDIT_MARGIN);
                let r = ui.add_enabled(false, edit);
                a = Some((r.id, r.rect));
            });
        });
        run(&ctx, screen(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Name");
                let edit = egui::TextEdit::singleline(&mut boxed).margin(TEXT_EDIT_MARGIN);
                let r = ui.add_enabled(false, |ui: &mut egui::Ui| text_box(ui, edit));
                b = Some((r.id, r.rect));
            });
        });
        assert!(a.is_some());
        assert_eq!(a, b);
    }

    /// `text_box` sets the 0.36.2 margin itself: a bare `TextEdit` through it is as tall as one that carries the
    /// margin, and 2 pt taller than the same edit through `ui.add` under the pinned button padding.
    #[test]
    fn text_box_sets_the_036_margin_on_a_bare_text_edit() {
        let ctx = context(crate::fonts::install_system_fonts);
        let (mut a, mut b, mut c) = (String::from("x"), String::from("x"), String::from("x"));
        let mut h = [0.0_f32; 3];
        // Under another name, so the margin scan does not take the deliberately bare edit for a site.
        use egui::TextEdit as Edit;
        for _ in 0..4 {
            run(&ctx, screen(), |ui| {
                h[0] = text_box(ui, Edit::singleline(&mut a)).rect.height();
                h[1] = ui
                    .add(Edit::singleline(&mut b).margin(TEXT_EDIT_MARGIN))
                    .rect
                    .height();
                h[2] = ui.add(Edit::singleline(&mut c)).rect.height();
            });
        }
        assert!(
            near(h[0], h[1]),
            "text_box {} against the margin {}",
            h[0],
            h[1]
        );
        assert!(
            near(h[0], h[2] + 2.0),
            "text_box {} against the bare edit {}",
            h[0],
            h[2]
        );
    }

    #[test]
    fn every_text_edit_carries_the_036_margin() {
        // `TextEdit::singleline` / `multiline` take 0.37's `button_padding` margin unless `.margin(..)` is set
        // (`R\egui-0.37.0\src\widgets\text_edit\builder.rs:85`, `:693-701`), 2 pt short under the pin; `Ui`'s two
        // shorthands cannot set one (`R\egui-0.37.0\src\ui.rs:1927-1941`). The needles are built here, so this
        // file's own scan text is not a site.
        let kinds = ["singleline", "multiline"];
        let builders = kinds.map(|k| format!("TextEdit::{k}("));
        let shorthands = kinds.map(|k| format!(".text_edit_{k}("));
        // Note NS3: every site is also added through `look::text_box`, which paints the light theme's edge, or is the
        // counted exemption that calls `text_box_edge`. The NIF-owned `ui/meshes.rs` and `ui/meshes/` are skipped
        // here (their margin is still checked above); the files skipped are counted, so a new one is not missed.
        // shortcut: text scan; a box added through a helper other than these two is not seen, upgrade when one
        // appears.
        let boxed = regex::Regex::new(r"text_box\(\s*ui,\s*(?:egui::)?$").unwrap();
        let bound = regex::Regex::new(r"let (\w+) =\s*(?:egui::)?$").unwrap();
        let (mut unboxed, mut boxed_n, mut skipped) =
            (vec![], 0, std::collections::BTreeSet::new());
        let (mut bare, mut exempt, mut through) = (vec![], vec![], 0);
        for f in &src_rs_files() {
            let text = std::fs::read_to_string(f).unwrap();
            let line =
                |at: usize| format!("{}:{}", f.display(), text[..at].matches('\n').count() + 1);
            for s in &shorthands {
                bare.extend(text.match_indices(s.as_str()).map(|(at, _)| line(at)));
            }
            for needle in &builders {
                for (at, _) in text.match_indices(needle.as_str()) {
                    let path = f.to_string_lossy().replace('\\', "/");
                    let is_meshes = path.contains("/ui/meshes.rs") || path.contains("/ui/meshes/");
                    let through_text_box = boxed.is_match(&text[..at])
                        || bound.captures(&text[..at]).is_some_and(|c| {
                            let end = (at + 600).min(text.len());
                            text[at..end].contains(&format!("text_box(ui, {})", &c[1]))
                        });
                    let edge_exempt =
                        f.ends_with("ui/input_name.rs") && text.contains("text_box_edge(ui,");
                    if is_meshes {
                        skipped.insert(path);
                    } else if through_text_box {
                        boxed_n += 1;
                    } else if !edge_exempt {
                        unboxed.push(line(at));
                    }
                    let calls = chain_calls(&text, at + needle.len() - 1);
                    let margin = calls.iter().find(|(name, _)| name == "margin");
                    // A custom `.frame(..)` brings its own inner margin and egui ignores `.margin(..)` then
                    // (`R\egui-0.37.0\src\widgets\text_edit\builder.rs:693-695`; 0.36.2 `:713` alike). The
                    // input-name box is the one such site, so only `ui/input_name.rs` is exempt: a framed
                    // TextEdit anywhere else must set the margin through its frame and be added here by name. The
                    // exemption is counted, so a second framed box there, or the box gone, fails below.
                    let own_frame = f.ends_with("ui/input_name.rs")
                        && calls.iter().any(|(name, _)| name == "frame");
                    // `text_box` sets the margin itself (checked below), so a box added through it needs none here.
                    if margin.is_some_and(|(_, arg)| arg.contains("TEXT_EDIT_MARGIN")) {
                        through += 1;
                    } else if own_frame {
                        through += 1;
                        exempt.push(line(at));
                    } else if through_text_box {
                        through += 1;
                    } else {
                        bare.push(line(at));
                    }
                }
            }
        }
        let look = std::fs::read_to_string(
            src_rs_files()
                .iter()
                .find(|f| is_file(f, "look.rs"))
                .unwrap(),
        )
        .unwrap();
        let text_box_fn = &look[look.find("fn text_box(").unwrap()..];
        let text_box_fn = &text_box_fn[..text_box_fn.find("\n}").unwrap()];
        assert!(
            text_box_fn.contains(".margin(TEXT_EDIT_MARGIN)"),
            "`text_box` no longer sets the margin: {text_box_fn}"
        );
        assert!(
            through >= 30,
            "the scan found {through} TextEdits with the margin"
        );
        assert_eq!(
            exempt.len(),
            1,
            "the one framed TextEdit in ui/input_name.rs: {exempt:#?}"
        );
        assert!(
            bare.is_empty(),
            "TextEdits without look::TEXT_EDIT_MARGIN: {bare:#?}"
        );
        assert!(
            unboxed.is_empty(),
            "TextEdits not added through look::text_box: {unboxed:#?}"
        );
        assert!(
            boxed_n >= 30,
            "the scan found {boxed_n} TextEdits through text_box"
        );
        assert_eq!(
            skipped.len(),
            4,
            "NIF-owned files with a TextEdit, skipped by the text_box rule: {skipped:#?}"
        );
    }

    /// `path` as `ui/status.rs`, for the scans that name a file by its tail.
    fn is_file(path: &std::path::Path, tail: &str) -> bool {
        path.ends_with(tail)
    }

    #[test]
    fn status_colours_are_defined_in_ui_status_only() {
        // Red blocks, amber warns, green is ready: one definition each (layout v2 A12, `ui/status.rs`). The needles
        // are built here, so this file's own scan text is not a hit.
        // shortcut: line by line, so a colour written across two lines or built from other numbers is not seen;
        // upgrade when a second colour table appears.
        let consts = regex::Regex::new(r"\bconst (RED|AMBER|GREEN)\b").unwrap();
        let triplets = [(230, 160, 30), (210, 60, 60), (90, 170, 90)]
            .map(|(r, g, b)| format!("from_rgb({r}, {g}, {b})"));
        let mut hits = vec![];
        for f in &src_rs_files() {
            if is_file(f, "ui/status.rs") {
                continue;
            }
            let text = std::fs::read_to_string(f).unwrap();
            for (n, l) in text.lines().enumerate() {
                if consts.is_match(l) || triplets.iter().any(|t| l.contains(t.as_str())) {
                    hits.push(format!("{}:{}", f.display(), n + 1));
                }
            }
        }
        assert!(
            hits.is_empty(),
            "status colours defined outside ui/status.rs; import RED, AMBER and GREEN from crate::ui::status instead: {hits:#?}"
        );
    }

    /// Note RJ9. The files left out are the NIF team's.
    #[test]
    fn status_text_and_small_text_take_the_readable_colours() {
        let amber =
            regex::Regex::new(r"(colored_label\(\s*|\.color\()(super::status::)?(AMBER|RED)\b")
                .unwrap();
        let faint =
            regex::Regex::new(r"\.small\(\)\s*\.weak\(\)|\.weak\(\)\s*\.small\(\)").unwrap();
        let nif = ["ui/meshes.rs", "ui/archives.rs", "ui/viewport3d.rs"];
        let mut hits = vec![];
        for f in &src_rs_files() {
            let skip = nif.iter().any(|t| is_file(f, t))
                || f.components().any(|c| c.as_os_str() == "meshes");
            if skip || is_file(f, "src/look.rs") {
                continue;
            }
            let text = std::fs::read_to_string(f).unwrap();
            for m in amber.find_iter(&text).chain(faint.find_iter(&text)) {
                let line = text[..m.start()].lines().count();
                hits.push(format!("{}:{line} {}", f.display(), m.as_str()));
            }
        }
        assert!(
            hits.is_empty(),
            "text in a status colour takes visuals().warn_fg_color or error_fg_color, and small text is not weak: {hits:#?}"
        );
    }

    #[test]
    fn scroll_bars_use_thin_scroll() {
        // `look::thin_scroll()` is the one scroll style (Note JJ2): it keeps 0.37's rubber band off. The three
        // `ScrollStyle` constructors are named only here, and every assignment to a `spacing.scroll` takes it.
        // shortcut: text scan; a style set through a variable, a re-export or a helper is not seen, upgrade when
        // one appears.
        let ctors = ["thin", "solid", "floating"].map(|k| format!("ScrollStyle::{k}("));
        let targets = ["spacing.scroll", "spacing_mut().scroll"];
        // The call under any path, ending the statement or a brace-less closure's argument.
        let thin = regex::Regex::new(
            r"^\s*(?:(?:crate|super|sdc_gui)::)*look::thin_scroll\(\)\s*(?:$|[),])",
        )
        .unwrap();
        let (mut bad_ctor, mut bad_assign, mut through) = (vec![], vec![], 0);
        for f in &src_rs_files() {
            let text = std::fs::read_to_string(f).unwrap();
            let line =
                |at: usize| format!("{}:{}", f.display(), text[..at].matches('\n').count() + 1);
            if !is_file(f, "look.rs") {
                for c in &ctors {
                    bad_ctor.extend(text.match_indices(c.as_str()).map(|(at, _)| line(at)));
                }
            }
            for t in targets {
                for (at, _) in text.match_indices(t) {
                    let rest = text[at + t.len()..].trim_start();
                    // `= value;` only: not `.kinetic.. =`, not `==`, not an argument.
                    let Some(rhs) = rest.strip_prefix('=').filter(|r| !r.starts_with('=')) else {
                        continue;
                    };
                    let rhs = &rhs[..rhs.find(';').unwrap_or(rhs.len())];
                    if thin.is_match(rhs) {
                        through += 1;
                    } else {
                        bad_assign.push(line(at));
                    }
                }
            }
        }
        assert!(through >= 10, "the scan found {through} thin_scroll sites");
        assert!(
            bad_ctor.is_empty(),
            "ScrollStyle built outside look.rs; call look::thin_scroll() instead: {bad_ctor:#?}"
        );
        assert!(
            bad_assign.is_empty(),
            "{through} assignments read; a spacing.scroll set to something other than look::thin_scroll(); assign look::thin_scroll() instead: {bad_assign:#?}"
        );
    }

    #[test]
    fn every_menu_button_goes_through_menu_button_036() {
        // `Ui::menu_button` and `SubMenuButton` are the ways to draw a submenu entry (egui 0.37 `ui.rs:2927-2931`;
        // `menu_image_button` and `menu_image_text_button` are caught too). A top-level `MenuButton` draws no arrow.
        let re =
            regex::Regex::new(r"\.menu_(image_)?(text_)?button\(|SubMenuButton|SubMenu::").unwrap();
        let (mut hits, mut through) = (vec![], 0);
        for f in &src_rs_files() {
            let text = std::fs::read_to_string(f).unwrap();
            if f.file_name().is_some_and(|n| n == "look.rs") {
                continue;
            }
            through += text.matches("look::menu_button_036(").count();
            for (n, line) in text.lines().enumerate() {
                if re.is_match(line) {
                    hits.push(format!("{}:{}", f.display(), n + 1));
                }
            }
        }
        assert!(
            through >= 12,
            "the scan found {through} menu_button_036 calls"
        );
        assert!(
            hits.is_empty(),
            "menu buttons drawn without look::menu_button_036: {hits:#?}"
        );
    }
}
