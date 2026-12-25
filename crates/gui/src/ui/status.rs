//! Status colours (layout v2 A12), one source: red blocks export, amber warns or is undecided, green is ready.
//! Teal (`visuals.selection`) is the only non-status colour. Checks and Info rows are not a status (Note FC3): their
//! dot is the weak text colour.
use eframe::egui;

pub const AMBER: egui::Color32 = egui::Color32::from_rgb(230, 160, 30);
pub const RED: egui::Color32 = egui::Color32::from_rgb(210, 60, 60);
pub const GREEN: egui::Color32 = egui::Color32::from_rgb(90, 170, 90);

/// Note RJ9: amber and red as text, 4.5:1 on the grounds of the theme. The constants above are for dots, borders and
/// tiles: as text amber is 2.1:1 on the light window and red 3.7:1 on the dark one, and no one colour passes on both.
/// `look::pin_036_style` puts them in `Visuals::warn_fg_color` and `error_fg_color`, where all text takes them.
pub(crate) fn text_colours(dark: bool) -> (egui::Color32, egui::Color32) {
    let rgb = egui::Color32::from_rgb;
    if dark {
        (AMBER, rgb(240, 110, 110))
    } else {
        (rgb(140, 90, 0), rgb(180, 40, 40))
    }
}

/// Note KH1: `GREEN` as text, 4.5:1 on the window of the theme.
pub(crate) fn green_text(dark: bool) -> egui::Color32 {
    if dark {
        GREEN
    } else {
        egui::Color32::from_rgb(40, 120, 40)
    }
}

/// Note JW3: the outline of anything shared from another set (a borrowed chip, a record fill, a shared-helper row):
/// the strong text colour of the theme, so it never reads as amber ("needs a decision", V8).
pub fn shared_stroke(vis: &egui::Visuals, width: f32) -> egui::Stroke {
    egui::Stroke::new(width, vis.strong_text_color())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Blocks,
    Warning,
    Ready,
    /// Note FC3 (amends CL18): an artist check, not amber and not a ready signal.
    Check,
    /// Note FC3: a result with an action and no consequence for the export.
    Info,
    /// Review E2: a note whose fix is queued for the next export.
    Queued,
    /// Review E2: a row the user marked as intended.
    Intended,
}

impl Status {
    fn color(self, ui: &egui::Ui) -> egui::Color32 {
        match self {
            Status::Blocks => RED,
            Status::Warning => AMBER,
            Status::Ready | Status::Queued => GREEN,
            Status::Check | Status::Info | Status::Intended => ui.visuals().weak_text_color(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Status::Blocks => "blocks export",
            Status::Warning => "warning",
            Status::Ready => "ready",
            Status::Check => "check",
            Status::Info => "info",
            Status::Queued => "queued",
            Status::Intended => "intended",
        }
    }

    /// Whether a row of this status draws its sentence weak (Note FC3).
    pub fn weak(self) -> bool {
        matches!(self, Status::Check | Status::Info | Status::Intended)
    }
}

/// The width and height of `dot` (the Problems row measures its lead with it).
pub const DOT_SIZE: f32 = 8.0;

/// A `DOT_SIZE` filled circle in the status colour.
pub fn dot(ui: &mut egui::Ui, s: Status) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(DOT_SIZE), egui::Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), DOT_SIZE / 2.0, s.color(ui));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, s.label()));
    r
}

/// The hover of a line that shows a code's sentence or an Info message (Note FB8): the engine's message, then the
/// code in weak text. The one place a code is printed in the panels.
pub fn code_hover(ui: &mut egui::Ui, message: &str, codes: &str) {
    ui.label(message);
    ui.weak(codes);
}
