//! Number widgets over a model value that is written once per gesture (L29, Note FN2), shared by the set editor's
//! fill value, the cube section, Review, and the Settings and Also export tabs. Note JI7: they outlived the Advanced
//! drawer, whose module they lived in.
use eframe::egui;

/// egui's own number parsing (whitespace ignored, U+2212 read as a minus) without `inf` and `nan`, which egui would bring
/// into the box's range: they would write its largest number. A number too large for an f32 would be stored as `inf`.
pub(super) fn parse_number(s: &str) -> Option<f64> {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '\u{2212}' { '-' } else { c })
        .collect::<String>()
        .parse()
        .ok()
        .filter(|v: &f64| (*v as f32).is_finite())
}

/// A number box's text that reads back as the same `T`. egui reads the text again when the box loses focus, so a
/// shortened one rewrites a value nobody typed. A box that uses it has no egui range either, which would clamp such a
/// value: it clamps what was edited (`changed()`), with `update_while_editing(false)`.
pub(super) fn exact_text<T: egui::emath::Numeric>(
    x: f64,
    decimals: std::ops::RangeInclusive<usize>,
) -> String {
    let short = egui::emath::format_with_decimals_in_range(x, decimals);
    if short
        .parse()
        .is_ok_and(|v: f64| T::from_f64(v) == T::from_f64(x))
    {
        short
    } else {
        x.to_string()
    }
}

/// A number box named `name`; true once its value settles and differs from a known value (always after a failed plan): a drag ended, or typed
/// text was accepted by leaving the box (Enter, Tab or a click away; Esc keeps the old value). Typing "200" is one
/// edit, not three (Note FN2). Parse locally throughout focus so a plan change cannot hide an invalid draft.
/// The in-progress value of a drag, or of arrow keys on the focused box, is held in egui memory, so a caller that
/// rebuilds `value` from the model each frame still gets the final value on release or when the box is left. While
/// `busy` (a re-plan is out) a settled value stays on show until the model hands it back (Backlog R2); `scope` (the
/// texture or set the box edits) keys the held values, so they never show in another item's box. The match with what
/// came in is exact `f64` equality: a caller whose model rounds the value would hold it until the plan is idle.
pub(super) fn settled_drag<T: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    value: &mut T,
    failed: bool,
    range: std::ops::RangeInclusive<T>,
    name: &str,
    busy: bool,
    scope: &str,
) -> bool {
    let id = ui.next_auto_id().with(("settled_drag", scope));
    let came_in = *value;
    let mut shown = came_in;
    let edited = id.with("edited");
    // DragValue consumes Up/Down and discards even an invalid draft before the parser sees it.
    let draft = ui.data_mut(|d| d.remove_temp::<bool>(edited));
    if draft == Some(false) && ui.memory(|m| m.has_focus(ui.next_auto_id())) {
        ui.input_mut(|i| {
            i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
            i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
        });
    }
    let parsed = std::cell::Cell::new(None);
    let (out, r) = held(ui, id, came_in, busy, true, |ui, v| {
        let r = ui.add(
            // egui's own speed for whole numbers is 0.25, which also swallows an arrow key.
            egui::DragValue::new(v)
                .speed(1.0)
                .range(range)
                .custom_parser(|s| {
                    let n = parse_number(s);
                    parsed.set(Some(n.is_some()));
                    n
                })
                .update_while_editing(true),
        );
        let x = v.to_f64();
        r.widget_info(|| {
            let mut i = egui::WidgetInfo::drag_value(r.enabled(), x);
            i.label = Some(name.to_string());
            i
        });
        shown = *v;
        r
    });
    *value = shown;
    // A valid edit back to the landed value has no output from held. An untouched blur
    // also parses, so only a change during focus may arm that extra commit (VD4).
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        return false;
    }
    // DragValue keeps its text edit across window switches. A drag in it selects text.
    if ui.memory(|m| m.has_focus(r.id)) {
        let edit = parsed
            .get()
            .or_else(|| (r.changed() && !r.dragged()).then_some(true));
        if let Some(valid) = edit.or(draft) {
            ui.data_mut(|d| d.insert_temp(edited, valid));
        }
    } else if r.drag_stopped() || r.lost_focus() || out.is_some() {
        if parsed.get().or(draft) == Some(false) {
            ui.data_mut(|d| d.remove::<(f64, bool)>(id));
            *value = came_in;
            return false;
        }
        return out.is_some() || (failed && (r.drag_stopped() || draft.is_some()));
    }
    false
}

/// Whether Esc took the focus from the widget `r` in this pass or the one before: what was typed and not written yet goes.
/// egui 0.37 says for two passes that the focus was lost, and a number box applies its text in the second one, which no
/// longer sees the key. Called once a pass, after `r` was drawn.
pub(super) fn left_by_esc(ui: &egui::Ui, id: egui::Id, r: &egui::Response) -> bool {
    let before = ui
        .data_mut(|d| d.remove_temp::<()>(id.with("left")))
        .is_some();
    let now = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
    if now {
        text_done(ui, id);
    }
    now || before
}

/// Adds a number box; the bool is whether its change counts (Note RZ3: not the text Esc left).
pub(super) fn add_box(ui: &mut egui::Ui, w: impl egui::Widget) -> (egui::Response, bool) {
    let r = ui.add(w);
    let esc = left_by_esc(ui, r.id, &r);
    let changed = r.changed() && !esc;
    (r, changed)
}

/// The text of the box `id` is dealt with: `left_by_esc` says so to the next pass, where egui reads it once more.
pub(super) fn text_done(ui: &egui::Ui, id: egui::Id) {
    ui.data_mut(|d| d.insert_temp(id.with("left"), ()));
}

/// A widget over a model value that is written once per gesture (L29): the value in flight, and one already sent,
/// live in egui memory under `id`, so a caller that rebuilds `current` from the model each frame still sees the
/// final value. `add` draws the widget on a copy of `current` and returns its response. `Some(value)` on the frame it
/// settles and differs from `current`: a drag ended, or typed text was accepted by leaving the box (Enter, Tab or a
/// click away; Esc keeps the old value), so "200" is one edit, not three (Note FN2) and an arrow key on a focused box
/// is one too (`on_blur`: a number box, whose key presses settle when it is left). A slider (`on_blur` false) settles
/// on each key press, so arrow keys edit live. While `busy` (a re-plan is out) a settled value stays on show until the
/// model hands it back (Backlog R2). The match with `current` is exact `f64` equality: a caller whose model rounds the
/// value would hold it until the plan is idle.
pub(super) fn held<T: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    id: egui::Id,
    current: T,
    busy: bool,
    on_blur: bool,
    add: impl FnOnce(&mut egui::Ui, &mut T) -> egui::Response,
) -> (Option<T>, egui::Response) {
    let cur = current.to_f64();
    let mut pending: Option<(f64, bool)> = ui.data(|d| d.get_temp(id));
    if pending.is_some_and(|(v, sent)| v == cur || (sent && !busy)) {
        pending = None;
    }
    let mut x = pending.map_or(current, |p| T::from_f64(p.0));
    let r = add(ui, &mut x);
    if left_by_esc(ui, id, &r) {
        pending = pending.filter(|p| p.1);
    } else if r.changed() {
        pending = Some((x.to_f64(), false));
    }
    let settled = r.lost_focus()
        || ((r.drag_stopped() || (r.changed() && !r.dragged()))
            && !(on_blur && ui.memory(|m| m.has_focus(r.id))));
    let mut out = None;
    if let Some((pv, false)) = pending {
        if settled && pv != cur {
            out = Some(T::from_f64(pv));
            pending = Some((pv, true));
        }
    }
    ui.data_mut(|d| match pending {
        Some(p) => {
            d.insert_temp(id, p);
        }
        None => d.remove::<(f64, bool)>(id),
    });
    (out, r)
}

/// A number widget over a model value that is only written once it settles: the value in flight lives in egui
/// memory under `id` while it is dragged, so the drag follows the pointer and ends in exactly one edit (one undo
/// step). `Some(value)` on the frame it settles (a drag ended, a click, a typed value accepted).
pub(super) fn held_value(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    current: f64,
    add: impl FnOnce(&mut egui::Ui, &mut f64) -> egui::Response,
) -> (egui::Response, Option<f64>) {
    let (out, r) = held(ui, egui::Id::unique(id), current, false, false, add);
    (r, out)
}

/// Gesture drivers for the number-box wrappers over [`held`] (L29): a typed value and an arrow key each commit once.
#[cfg(test)]
pub(super) mod gesture {
    use eframe::egui::{self, accesskit::Role};
    use egui_kittest::kittest::Queryable as _;

    /// The model value the widget shows, and what it has committed.
    pub struct St {
        pub cur: f64,
        pub commits: Vec<f64>,
    }

    impl St {
        /// The model takes a commit at once, as an idle plan does.
        pub fn take(&mut self, v: Option<f64>) {
            if let Some(v) = v {
                self.cur = v;
                self.commits.push(v);
            }
        }
    }

    pub(super) fn harness(draw: fn(&mut egui::Ui, &mut St)) -> egui_kittest::Harness<'static, St> {
        let st = St {
            cur: 0.0,
            commits: vec![],
        };
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                crate::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(300.0, 100.0))
            .build_ui_state(draw, st);
        h.run();
        h
    }

    /// Click the box, type `text`, press Enter: what was committed.
    pub fn typed(draw: fn(&mut egui::Ui, &mut St), role: Role, text: &str) -> Vec<f64> {
        leave(draw, role, text, egui::Key::Enter)
    }

    pub fn leave(
        draw: fn(&mut egui::Ui, &mut St),
        role: Role,
        text: &str,
        key: egui::Key,
    ) -> Vec<f64> {
        let mut h = harness(draw);
        h.get_by_role(role).click();
        h.run();
        // The cursor opens at the start of the text ("0", "0.00" in a slider's box): Delete clears it.
        for _ in 0..6 {
            h.key_press(egui::Key::Delete);
            h.run();
        }
        h.get_by_role(role).type_text(text);
        h.run();
        h.key_press(key);
        h.run();
        h.run();
        h.state().commits.clone()
    }

    /// Focus the box and press the arrow key, without leaving it: what was committed so far.
    pub fn arrow_held(draw: fn(&mut egui::Ui, &mut St), role: Role, key: egui::Key) -> Vec<f64> {
        let mut h = harness(draw);
        h.get_by_role(role).focus();
        h.run();
        h.key_press(key);
        h.run();
        h.run();
        h.state().commits.clone()
    }

    /// Focus the box, press the arrow key, then leave it with Tab: what was committed.
    pub fn arrow(draw: fn(&mut egui::Ui, &mut St), role: Role, key: egui::Key) -> Vec<f64> {
        let mut h = harness(draw);
        h.get_by_role(role).focus();
        h.run();
        h.key_press(key);
        h.run();
        h.key_press(egui::Key::Tab);
        h.run();
        // A slider keeps the focus through Tab: a click on the draw function's "other" button takes it.
        if let Some(other) = h.query_by_label("other") {
            other.click();
        }
        h.run();
        h.run();
        h.state().commits.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::gesture::{arrow, typed, St};
    use super::*;
    use eframe::egui::accesskit::Role;
    use egui_kittest::kittest::Queryable as _;

    fn settled(ui: &mut egui::Ui, s: &mut St) {
        let mut v = s.cur;
        let done = settled_drag(ui, &mut v, false, 0.0..=255.0, "fill", false, "t");
        s.take(done.then_some(v));
    }

    fn held_box(ui: &mut egui::Ui, s: &mut St) {
        let (_, done) = held_value(ui, "t", s.cur, |ui, x| {
            let r = ui.add(egui::DragValue::new(x).update_while_editing(false));
            crate::ui::name_input(r, "fill")
        });
        s.take(done);
    }

    #[test]
    fn escape_discards_a_typed_number_in_both_wrappers() {
        for draw in [settled, held_box] {
            let commits = super::gesture::leave(draw, Role::SpinButton, "25", egui::Key::Escape);
            assert!(commits.is_empty(), "{commits:?}");
        }
    }

    #[test]
    fn settled_drag_commits_a_typed_value_and_an_arrow_key_once() {
        assert_eq!(typed(settled, Role::SpinButton, "25"), vec![25.0]);
        for text in ["nan", "inf", "-inf"] {
            assert!(typed(settled, Role::SpinButton, text).is_empty(), "{text}");
        }
        assert_eq!(arrow(settled, Role::SpinButton, egui::Key::ArrowUp), [1.0]);
    }

    /// A number box (`on_blur`) commits nothing while it is focused: the arrow key settles when the box is left.
    #[test]
    fn a_number_box_commits_nothing_before_it_is_left() {
        use super::gesture::arrow_held;
        assert!(arrow_held(settled, Role::SpinButton, egui::Key::ArrowUp).is_empty());
    }

    #[test]
    fn failed_fill_edits_end_with_the_gesture() {
        use egui::{Event, Key};
        let edits = [
            "caret",
            "invalid",
            "limit",
            "drag",
            "good plan",
            "step then good",
            "invalid after step",
        ]
        .map(|case| {
            let mut h = egui_kittest::Harness::builder()
                .with_context_setup(|ctx| {
                    crate::fonts::install_system_fonts(ctx).expect("system fonts");
                })
                .with_size(egui::vec2(300.0, 100.0))
                .build_ui_state(
                    move |ui, (failed, commits): &mut (bool, Vec<u8>)| {
                        let mut v = if case == "limit" { 255 } else { 93 };
                        if settled_drag(ui, &mut v, *failed, 0..=255, "fill", false, "t") {
                            commits.push(v);
                        }
                    },
                    (true, vec![]),
                );
            h.run();
            h.get_by_role(Role::SpinButton).click();
            h.run();
            match case {
                "caret" => h.key_press(Key::ArrowLeft),
                "invalid" | "invalid after step" => {
                    if case == "invalid after step" {
                        h.key_press(Key::ArrowUp);
                        h.run();
                    }
                    h.event(Event::Text("abc".into()));
                    h.run();
                    h.key_press(Key::ArrowUp);
                }
                "limit" => h.key_press(Key::ArrowUp),
                _ => {
                    h.key_press(Key::ArrowUp);
                    h.run();
                    if case != "step then good" {
                        h.key_press(Key::ArrowDown);
                        h.run();
                    }
                    if case == "drag" {
                        drag_across(&mut h, Role::SpinButton);
                        assert!(h.state().1.is_empty());
                        h.key_press(Key::Tab);
                        h.run();
                        assert_eq!(h.state().1, [93]);
                    }
                    h.state_mut().0 = false;
                    h.run_steps(2);
                    h.key_press(Key::Tab);
                    h.run();
                    h.state_mut().0 = true;
                    h.get_by_role(Role::SpinButton).focus();
                }
            }
            h.run();
            h.key_press(Key::Tab);
            h.run_steps(4);
            h.state().1.clone()
        });
        assert_eq!(
            edits,
            [vec![], vec![], vec![], vec![93], vec![], vec![94], vec![]]
        );
    }

    fn fill_draft(failed: bool, text: &str) -> egui_kittest::Harness<'static, Vec<u8>> {
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                crate::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .build_ui_state(
                move |ui, commits: &mut Vec<u8>| {
                    let mut v = 93;
                    if settled_drag(ui, &mut v, failed, 0..=255, "fill", false, "t") {
                        commits.push(v);
                    }
                },
                vec![],
            );
        h.run();
        h.get_by_role(Role::SpinButton).click();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run();
        for c in text.chars() {
            h.event(egui::Event::Text(c.to_string()));
            h.run();
        }
        h
    }

    fn drag_across<T>(h: &mut egui_kittest::Harness<'_, T>, role: Role) {
        use egui::{Event, Modifiers, PointerButton};
        let rect = h.get_by_role(role).rect().shrink(2.0);
        let from = rect.left_center();
        let to = rect.right_center();
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        for event in [
            Event::PointerMoved(from),
            button(from, true),
            Event::PointerMoved(to),
            button(to, false),
        ] {
            h.event(event);
            h.run();
        }
        h.run_steps(2);
    }

    #[test]
    fn selecting_fill_text_preserves_the_draft_until_enter_or_escape() {
        use egui::Key;
        let mut wrong = vec![];
        for failed in [false, true] {
            for draft in ["123", "12x"] {
                for key in [Key::Enter, Key::Escape] {
                    let mut h = fill_draft(failed, draft);
                    drag_across(&mut h, Role::SpinButton);
                    let shown = h.output().shapes.iter().any(
                        |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == draft),
                    );
                    let early = h.state().len();
                    h.key_press(key);
                    h.run_steps(4);
                    let want = (draft == "123" && key == Key::Enter).then_some(123);
                    if !shown || early != 0 || h.state() != want.as_slice() {
                        wrong.push((failed, draft, key, shown, early, h.state().clone()));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    #[test]
    fn switching_windows_preserves_the_fill_draft() {
        let mut wrong = vec![];
        for failed in [false, true] {
            for (draft, want) in [
                ("123", Some(123)),
                ("12x", None),
                ("93", failed.then_some(93)),
            ] {
                let mut h = fill_draft(failed, draft);
                for focused in [false, true] {
                    h.input_mut().focused = focused;
                    h.event(egui::Event::WindowFocused(focused));
                    h.run_steps(2);
                }
                assert!(h.state().is_empty());
                h.key_press(egui::Key::Enter);
                h.run_steps(4);
                if h.state() != want.as_slice() {
                    wrong.push((failed, draft, h.state().clone()));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    #[test]
    fn a_focused_slider_commits_on_drag_release() {
        let mut h = super::gesture::harness(slider_box);
        h.get_by_role(Role::Slider).focus();
        h.run();
        drag_across(&mut h, Role::Slider);
        assert_eq!(h.state().commits, [100.0]);
    }

    #[test]
    fn invalid_text_after_step_discards_the_number_in_every_plan_state() {
        use egui::{Event, Key, Modifiers};
        let mut writes = vec![];
        for (start, typing, end) in [
            (false, false, false),
            (true, false, false),
            (true, true, true),
            (false, true, true),
            (false, false, true),
            (true, true, false),
        ] {
            for empty in [false, true] {
                let mut h = egui_kittest::Harness::builder()
                    .with_context_setup(|ctx| {
                        crate::fonts::install_system_fonts(ctx).expect("system fonts");
                    })
                    .build_ui_state(
                        |ui, (failed, commits): &mut (bool, Vec<u8>)| {
                            let mut v = 93;
                            if settled_drag(ui, &mut v, *failed, 0..=255, "fill", false, "t") {
                                commits.push(v);
                            }
                        },
                        (start, vec![]),
                    );
                h.run();
                h.get_by_role(Role::SpinButton).click();
                h.run();
                h.key_press(Key::ArrowUp);
                h.run();
                h.state_mut().0 = typing;
                h.run();
                h.key_press_modifiers(Modifiers::COMMAND, Key::A);
                h.run();
                if empty {
                    h.key_press(Key::Backspace);
                } else {
                    h.event(Event::Text("abc".into()));
                }
                h.run();
                h.state_mut().0 = end;
                h.run();
                h.key_press(Key::Enter);
                h.run_steps(4);
                if !h.state().1.is_empty() {
                    writes.push((start, typing, end, empty, h.state().1.clone()));
                }
            }
        }
        assert!(writes.is_empty(), "{writes:?}");
    }

    #[test]
    fn a_failed_fill_uses_the_last_keystroke_on_blur() {
        use egui::{Event, Key, Modifiers};
        let edits = [
            ("x", "74", Key::Enter),
            ("74", "x", Key::Enter),
            ("74", "85", Key::Escape),
        ]
        .map(|(first, last, key)| {
            let mut h = egui_kittest::Harness::builder()
                .with_context_setup(|ctx| {
                    crate::fonts::install_system_fonts(ctx).expect("system fonts");
                })
                .build_ui_state(
                    |ui, commits: &mut Vec<u8>| {
                        let mut v = 93;
                        if settled_drag(ui, &mut v, true, 0..=255, "fill", false, "t") {
                            commits.push(v);
                        }
                    },
                    vec![],
                );
            h.run();
            h.get_by_role(Role::SpinButton).click();
            h.run();
            h.event(Event::Text(first.into()));
            h.run();
            h.key_press_modifiers(Modifiers::COMMAND, Key::A);
            h.run();
            h.input_mut().events.extend([
                Event::Text(last.into()),
                Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
            ]);
            h.run_steps(4);
            h.state().clone()
        });
        assert_eq!(edits, [vec![74], vec![], vec![]]);
    }

    fn slider_box(ui: &mut egui::Ui, s: &mut St) {
        let (_, done) = held_value(ui, "t", s.cur, |ui, x| {
            let r = ui.add(egui::Slider::new(x, 0.0..=100.0).show_value(false));
            crate::ui::name_input(r, "fill")
        });
        s.take(done);
    }

    /// FY1: a click on a slider settles it, and commits once.
    #[test]
    fn a_click_on_a_slider_commits_once() {
        let mut h = super::gesture::harness(slider_box);
        h.get_by_role(Role::Slider).click();
        h.run();
        h.run();
        let commits = &h.state().commits;
        assert_eq!(commits.len(), 1, "{commits:?}");
        assert!(commits[0] > 0.0, "{commits:?}");
    }

    #[test]
    fn held_value_commits_a_typed_value_and_an_arrow_key_once() {
        assert_eq!(typed(held_box, Role::SpinButton, "25"), vec![25.0]);
        assert_eq!(arrow(held_box, Role::SpinButton, egui::Key::ArrowUp), [1.0]);
    }
}
