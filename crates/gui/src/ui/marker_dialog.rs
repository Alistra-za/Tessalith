//! "Make marker cube…" dialog (cubemap GUI step, Task 6). The draft is `model.marker`; Save… opens the file dialog and
//! the model writes on its result (`model::marker`). Enter is Save…, which only opens a dialog; Esc and Cancel close.
use super::dialogs::{dialog_hover, Role};
use crate::model::messages::Severity;
use crate::model::picker::BUSY_HOVER;
use crate::model::AppModel;
use eframe::egui;

/// Help under the colour fields (the CLI's `--color` help).
pub const COLOUR_HELP: &str = "F0 = (code/255)^1.6";
/// The roughness checkbox's name.
pub const ROUGHNESS_ON: &str = "Set roughness";

fn code_field(ui: &mut egui::Ui, label: &str, v: &mut u8) {
    let l = ui.label(label);
    ui.add(egui::DragValue::new(v).range(0..=255).speed(1))
        .labelled_by(l.id);
}

pub fn draw(ctx: &egui::Context, model: &mut AppModel) {
    let busy = model.picker.busy();
    let mut d = model.marker.clone();
    let note = model.marker_note.clone();
    // A kept file offers its own Overwrite, bound to the hash the note shows; without a hash it is disabled.
    let overwrite = d.kept.as_ref().map(|nw| {
        let name = nw.path.file_name().map_or_else(
            || nw.path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        (format!("Overwrite {name}"), nw.disk_sha256.is_some())
    });
    let mut buttons = vec![
        ("Cancel", Role::Plain, true),
        ("Save…", Role::Default, !busy),
    ];
    let mut hovers = vec![None, Some(BUSY_HOVER)];
    if let Some((label, approvable)) = &overwrite {
        buttons.push((label.as_str(), Role::Destructive, *approvable));
        hovers.push(
            (!*approvable).then_some("The file could not be read, so it cannot be approved."),
        );
    }
    let (k, clicked) = dialog_hover(
        ctx,
        "make-marker",
        false,
        420.0,
        "Make marker cube",
        &buttons,
        &hovers,
        |ui| {
            ui.label(
                "A 1×1 cube that Community Shaders reads as a marker: the colour is the F0 reflectance, the alpha \
                 the roughness.",
            );
            ui.horizontal(|ui| {
                let r = ui.color_edit_button_srgb(&mut d.rgb);
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, "Marker colour")
                });
                code_field(ui, "R", &mut d.rgb[0]);
                code_field(ui, "G", &mut d.rgb[1]);
                code_field(ui, "B", &mut d.rgb[2]);
            });
            ui.weak(COLOUR_HELP);
            let mut on = d.roughness.is_some();
            if ui.checkbox(&mut on, ROUGHNESS_ON).changed() {
                d.roughness = on.then_some(0.5);
            }
            if let Some(r) = d.roughness.as_mut() {
                ui.add(egui::Slider::new(r, 0.0..=1.0).text("Roughness"));
            }
            match engine::cube::marker::alpha_of(d.roughness) {
                Ok(a) => ui.weak(format!(
                    "Alpha {a}{}",
                    if d.roughness.is_none() {
                        " (default)"
                    } else {
                        ""
                    }
                )),
                Err(e) => ui.colored_label(ui.visuals().error_fg_color, e),
            };
            // DT34: a kept or failed write says so here too, not only in the toast behind the backdrop.
            if let Some((sev, note)) = &note {
                let c = if *sev == Severity::Error {
                    ui.visuals().error_fg_color
                } else {
                    ui.visuals().warn_fg_color
                };
                ui.colored_label(c, note);
            }
        },
    );
    model.marker = d;
    if clicked == Some(0) || k.cancel {
        // A closed dialog keeps no approval for the file it showed.
        model.dialog = None;
        model.marker.kept = None;
    } else if clicked == Some(2) {
        // A refusal is already in the dialog's note (`overwrite_marker` sets it); nothing more to do here.
        let _ = model.overwrite_marker();
    } else if clicked == Some(1) || (k.enter && !busy) {
        model.pick_marker_file(ctx);
    }
}
