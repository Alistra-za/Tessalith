//! The Archives view (Note IL4): a Skyrim SE archive's contents. Runs every frame.
use crate::model::archives::ArchivesModel;
use eframe::egui;

/// The view's heading.
pub const HEADING: &str = "Archives";
/// What the empty view says.
pub const EMPTY_TEXT: &str = "Open a Skyrim SE archive (.bsa) to see what is inside.";

/// The centre of the Archives view, under the shared header.
pub fn show(ui: &mut egui::Ui, _m: &mut ArchivesModel) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading(HEADING);
        ui.label(EMPTY_TEXT);
    });
}
