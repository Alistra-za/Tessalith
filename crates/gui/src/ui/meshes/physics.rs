//! The physics controls under the Meshes view's 3D frame (Note QF).
use crate::look::Combo036 as _;
use crate::model::meshes::physics::{Role, OLD_CPU};
use crate::model::meshes::MeshesModel;
use crate::model::picker;
use crate::model::viewport3d::{Content, V3State};
use crate::ui::viewport3d::MAX_LISTED;
use eframe::egui;
use smp_sim::drive::Motion;

pub(super) const PANEL: &str = "meshes-3d-physics";
/// The most height of the files and what is said about them; the frame keeps the rest.
const LINES_H: f32 = 110.0;

fn motion_name(m: Motion) -> &'static str {
    match m {
        Motion::Stand => "Stand",
        Motion::Run => "Run",
        Motion::Turn => "Turn",
        Motion::SlowTurn => "Slow turn",
        Motion::Jump => "Jump",
        Motion::Ahead(_) => "Straight on",
    }
}

/// How strong it blows in the game's weathers: 0.16 to 0.55 in the three that were recorded.
const WINDS: [(&str, f32); 4] = [
    ("No wind", 0.0),
    ("Light wind", 0.2),
    ("Wind", 0.5),
    ("Storm", 1.0),
];

pub(super) fn panel(ui: &mut egui::Ui, m: &mut MeshesModel) {
    let shown = m.v3.content();
    let fits = m.physics.is_some() || matches!(shown, Some(Content::Mesh(s)) if !s.le_mesh);
    if m.edit.is_some() || !fits {
        ui.skip_ahead_auto_ids(1);
        return;
    }
    crate::ui::panel_ids::bottom(ui, PANEL)
        .frame(egui::Frame::new())
        .resizable(false)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| controls(ui, m));
            if m.physics.is_some() {
                ui.spacing_mut().scroll = crate::look::thin_scroll();
                egui::ScrollArea::vertical()
                    .id_salt("meshes-3d-physics-lines")
                    .max_height(LINES_H)
                    .auto_shrink([false, true])
                    .show(ui, |ui| lines(ui, m));
            }
        });
    if m.physics.as_ref().is_some_and(|p| p.busy()) {
        // Not `request_repaint_after`: egui then says that each frame took a sixtieth of a second, however long it was.
        ui.ctx().request_repaint();
    }
}

fn controls(ui: &mut egui::Ui, m: &mut MeshesModel) {
    let open = m.physics.is_some();
    let runs = smp_sim::runs_here();
    let r = ui.add_enabled(runs, egui::Button::new("Physics").selected(open));
    let r = r.on_hover_text(match open {
        true => "Close the physics and show the mesh as it is stored",
        false => "Show how this hair or cloth moves in the game (SMP)",
    });
    if r.on_disabled_hover_text(OLD_CPU).clicked() {
        match open {
            true => m.close_physics(),
            false => m.open_physics(),
        }
    }
    let drawn = !matches!(m.v3.state, V3State::Error(_));
    let Some(p) = &mut m.physics else { return };
    let setup = &mut m.physics_setup;
    ui.add_enabled_ui(p.ready() && drawn, |ui| {
        if p.playing {
            if ui.button("Pause").clicked() {
                p.playing = false;
            }
        } else if ui.button("Play").clicked() {
            p.play();
        }
        let again = ui.button("Restart");
        let again = again.on_hover_text("Play the motion again from its start");
        if again.clicked() {
            p.restart(setup);
        }
        let mut motion = setup.motion;
        combo(ui, "Motion", motion_name(motion), |ui| {
            for (_, m) in Motion::NAMES {
                ui.selectable_value(&mut motion, m, motion_name(m));
            }
        })
        .on_hover_text(
            "The actor stands for a second and then does this. The view moves with the actor.",
        );
        if motion != setup.motion {
            setup.motion = motion;
            p.restart(setup);
        }
        let mut wind = setup.wind;
        let name = WINDS.iter().find(|w| w.1 == wind).map_or("Wind", |w| w.0);
        combo(ui, "Wind", name, |ui| {
            for (name, strength) in WINDS {
                ui.selectable_value(&mut wind, strength, name);
            }
        })
        .on_hover_text("It blows from ahead of the actor who starts");
        if wind != setup.wind {
            setup.wind = wind;
            p.set_wind(setup);
        }
    });
    let mut male = setup.male;
    let name = |male: bool| if male { "Male" } else { "Female" };
    combo(ui, "Actor", name(male), |ui| {
        for m in [false, true] {
            ui.selectable_value(&mut male, m, name(m));
        }
    })
    .on_hover_text("Whose skeleton the mesh is worn on");
    if male != setup.male {
        m.set_physics_actor(male);
    }
}

fn combo(
    ui: &mut egui::Ui,
    name: &str,
    shown: &str,
    list: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let r = egui::ComboBox::from_id_salt(("meshes-physics", name))
        .selected_text(shown)
        .width(0.0)
        .show_ui_036(ui, list);
    crate::ui::name_input(r.response, name)
}

fn lines(ui: &mut egui::Ui, m: &mut MeshesModel) {
    let Some(p) = &m.physics else { return };
    if let Some(e) = &p.error {
        ui.colored_label(ui.visuals().error_fg_color, e);
    } else if !p.ready() {
        ui.weak("Reading the physics…");
    }
    crate::ui::viewport3d::failed_shapes(ui, &m.v3);
    let mut pick = None;
    for role in Role::ALL {
        let file = p.files[role as usize].as_deref();
        let name = file.and_then(|f| f.file_name());
        let name = name.map_or("not read".into(), |n| n.to_string_lossy());
        egui::Sides::new().shrink_left().truncate().show(
            ui,
            |ui| {
                let r = ui.weak(format!("{}: {name}", role.label()));
                if let Some(f) = file {
                    r.on_hover_ui(|ui| {
                        ui.label(f.display().to_string());
                    });
                }
            },
            |ui| {
                let b = egui::Button::new("Change…").small();
                ui.push_id(role.label(), |ui| {
                    if picker::button(ui, &p.picker, b) {
                        pick = Some(role);
                    }
                });
            },
        );
    }
    for n in p.notes.iter().take(MAX_LISTED) {
        ui.weak(n);
    }
    crate::ui::viewport3d::more(ui, p.notes.len(), "more note", "more notes");
    if let Some(role) = pick {
        p.pick(ui.ctx(), role, m.physics_setup.male);
    }
}
