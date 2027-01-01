//! Note JI1: the Settings tab of the centre column (or its own window when popped out, Note FB7). "This project" (Mode,
//! Preset and the export folder, saved in the folder's files) comes first, then "App settings" (gui.toml: Preview,
//! Checks, Export, Cache and Columns). Drawing only: every edit is collected and applied once the tab is drawn.
use super::header::{self, target_help};
use crate::look::Combo036 as _;
use crate::model::code_text::target_label;
use crate::model::fields::{rdo_label, RDO_HELP, RDO_LEVELS};
use crate::model::{AppModel, CentreTab, EXPORT_WITHOUT_REVIEW_WAIT};
use crate::settings::ChecksSettings;
use eframe::egui;
use engine::config::{RdoLevel, Target};
use engine::config_clean::ChoiceId;
use engine::rdo::{predicted, RdoClass};
use engine::target_file::{NewestFormat, TargetId};

/// The view's heading and tab name.
pub const TITLE: &str = "Settings";
const PROJECT_HEADING: &str = "This project: saved in this folder's sdc.toml and sdc-project.toml";
const APP_HEADING: &str = "App settings: these apply to every project";
/// The width of the project rows' labels, so Mode, Preset and Export folder line up.
const LABEL_W: f32 = 90.0;
/// The most characters of the export path shown; the rest is cut from the middle (rule 3.4).
const PATH_CHARS: usize = 48;
/// Open's accessible name: Export to ▾ has an "Open export folder" item, and both can be on screen (rule 8.4).
const OPEN_NAME: &str = "Settings: Open export folder";

/// Note LG: the Validate exported DDS box's hover.
const VALIDATE_HOVER: &str = "Decode each DDS again after it is encoded and check it against Skyrim's rules. Takes longer. With it on, the next export also checks the files an earlier export left unchecked, without encoding them again. Complex material _m and complex grass are always checked.";

/// The lowest and highest limit the cache box offers, in MB. The prune walks the whole folder before the window
/// opens: 5,000 MB is about 150,000 entries.
const CACHE_MB: (f64, f64) = (50.0, 5_000.0);

/// What a control asks of the model.
enum Act {
    Target(TargetId),
    Preset(Option<String>),
    Rdo(RdoLevel),
    ChooseExport,
    OpenExport,
    Live(bool),
    Checks(ChecksSettings),
    ValidateExports(bool),
    CacheMb(u32),
    /// (Textures shown, Sets shown).
    Columns(bool, bool),
    ExportWithoutReview(bool),
}

/// The tab, in the centre column or in its popped-out window.
pub fn view(ui: &mut egui::Ui, model: &mut AppModel) {
    ui.horizontal(|ui| {
        ui.heading(TITLE);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            super::centre_tabs::controls(ui, model, CentreTab::Settings)
        });
    });
    let mut acts = vec![];
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    egui::ScrollArea::vertical()
        .id_salt("settings-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            project(ui, model, &mut acts);
            ui.separator();
            app(ui, model, &mut acts);
        });
    for a in acts {
        match a {
            Act::Target(t) => model.set_target_id(t),
            Act::Preset(p) => model.set_preset(p),
            Act::Rdo(level) => model.set_rdo(level),
            Act::ChooseExport => {
                model.pick_export_folder(ui.ctx());
            }
            Act::OpenExport => {
                // As Export to ▾'s: the button is enabled only when the folder is there.
                let _ = model.open_export_folder(ui.ctx());
            }
            Act::ExportWithoutReview(on) => model.set_export_without_review(on),
            Act::Live(on) => model.set_live(on),
            Act::Checks(c) => model.set_checks(c),
            Act::ValidateExports(on) => model.set_validate_exports(on),
            Act::CacheMb(mb) => model.set_analysis_cache_mb(mb),
            Act::Columns(textures, sets) => {
                model.settings.textures_hidden = !textures;
                model.settings.sets_hidden = !sets;
                model.save_settings();
            }
        }
    }
}

/// A row's label in a fixed-width slot.
fn row_label(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let size = egui::vec2(LABEL_W, ui.spacing().interact_size.y);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_min_width(LABEL_W);
        ui.add(egui::Label::new(text).show_tooltip_when_elided(false))
    })
    .inner
}

/// "This project": Mode, Preset and the export folder; with no project open, a line that says so and no controls.
fn project(ui: &mut egui::Ui, model: &mut AppModel, acts: &mut Vec<Act>) {
    ui.label(egui::RichText::new(PROJECT_HEADING).strong());
    if model.project.is_none() {
        ui.weak("No project open");
        return;
    }
    if let Some(t) = mode_row(ui, model) {
        acts.push(Act::Target(t));
    }
    if let Some(p) = preset_row(ui, model) {
        acts.push(Act::Preset(p));
    }
    if let Some(level) = rdo_row(ui, model) {
        acts.push(Act::Rdo(level));
    }
    export_folder_row(ui, model, acts);
    if let Some(on) = opt_out_checkbox(
        ui,
        model,
        "Export without review",
        "For this project only. Off: the header's Export opens Review first.",
    ) {
        acts.push(Act::ExportWithoutReview(on));
    }
    ui.weak(
        "Mode, Preset and Archive size save with Save. The export folder saves at once unless sdc-project.toml has unsaved edits.",
    );
}

/// The project's "Export without review" box, here and in Review's footer: the text is the accessible name. Drawn off
/// with its reason while the folder's open can be cancelled (ruling 3c-13, the setter refuses then) and while
/// `sdc-project.toml` takes no edit. Returns the new value when it was toggled.
pub(super) fn opt_out_checkbox(
    ui: &mut egui::Ui,
    model: &AppModel,
    text: &str,
    hover: &str,
) -> Option<bool> {
    let off = if let Some(why) = model.refused_plan() {
        Some(why.into())
    } else if model.can_cancel_open() {
        Some(EXPORT_WITHOUT_REVIEW_WAIT.to_string())
    } else {
        model.project_read_only_reason()
    };
    let mut on = model.export_without_review();
    let r = ui.add_enabled(off.is_none(), egui::Checkbox::new(&mut on, text));
    let r = match &off {
        Some(why) => super::disabled_reason(r, why),
        None => r.on_hover_text(hover),
    };
    r.changed().then_some(on)
}

/// Note FI16 (owner O7), moved from the Presets tab (Note JI1): the project's Mode (`target` in `sdc.toml`). The pick
/// is returned for the caller to apply. The project's target wins over a preset's own Target.
fn mode_row(ui: &mut egui::Ui, model: &AppModel) -> Option<TargetId> {
    let off = model.toml_read_only_reason();
    let mut picked = None;
    ui.horizontal(|ui| {
        row_label(ui, "Mode");
        ui.add_enabled_ui(off.is_none(), |ui| {
            // Clear of the tab's floating scroll bar, as the export folder's Open.
            let s = &ui.spacing().scroll;
            let bar = s.bar_width + s.bar_outer_margin;
            let r = egui::ComboBox::from_id_salt("mode")
                .width((ui.available_width() - bar).clamp(0.0, 290.0))
                .truncate()
                .selected_text(model.mode_label())
                .show_ui_036(ui, |ui| {
                    ui.set_max_width(290.0);
                    let custom = model.custom_id();
                    for t in [Target::Cs, Target::Vanilla] {
                        let row = ui
                            .selectable_label(custom.is_none() && t == model.type_target(), target_label(t))
                            .on_hover_text(target_help(t));
                        if row.clicked() {
                            picked = Some(t.into());
                        }
                    }
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    for entry in model.modes() {
                        let rule = &entry.rules;
                        let id = rule.id.as_str();
                        let newest = match rule.newest_format {
                            NewestFormat::Bc3 => "BC3",
                            NewestFormat::Bc5 => "BC5",
                            NewestFormat::Bc7 => "BC7",
                            NewestFormat::Bc6h => "BC6H",
                        };
                        let tip = format!("{}\n{id}.toml · Newest format {newest}", entry.label);
                        let row = ui.selectable_label(custom == Some(id), &entry.label).on_hover_text(&tip);
                        if row.has_focus() && !row.hovered() { row.show_tooltip_text(tip); }
                        if row.clicked() {
                            picked = Some(rule.id.clone());
                        }
                    }
                })
                .response;
            let enabled = ui.is_enabled();
            r.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::ComboBox,
                    enabled,
                    format!("Mode (this project): {}", model.mode_label()),
                )
            });
            match &off {
                Some(why) => {
                    r.on_disabled_hover_text(why);
                }
                None => {
                    r.on_hover_ui(|ui| {
                        ui.label(model.mode_label());
                        ui.label("Choose the game setup to export for. Save writes its target to sdc.toml.");
                    });
                }
            }
        });
    });
    ui.horizontal(|ui| {
        ui.add_space(LABEL_W + ui.spacing().item_spacing.x);
        ui.weak("This beats the Target set in a preset.").on_hover_text(
            "The project's target in sdc.toml is used before the preset's Target (sdc.exe does the same).",
        );
    });
    // Note PV: while the Mode needs a choice, a click on the one shown is the choice.
    picked.filter(|t| model.mode_now().as_ref() != Some(t) || model.choice_open(ChoiceId::Target))
}

/// The project's preset: the header's Preset menu (`header::preset_entries`), without Presets…. Off while sdc.toml
/// is read-only, as Mode is. The pick (`None` = the default) when it changes the preset.
fn preset_row(ui: &mut egui::Ui, model: &mut AppModel) -> Option<Option<String>> {
    let off = model.toml_read_only_reason();
    let text = header::preset_text(model);
    let mut picked = None;
    ui.horizontal(|ui| {
        row_label(ui, "Preset");
        ui.add_enabled_ui(off.is_none(), |ui| {
            let r = egui::ComboBox::from_id_salt("settings-preset")
                .selected_text(&text)
                .show_ui_036(ui, |ui| picked = header::preset_entries(ui, model))
                .response;
            let enabled = ui.is_enabled();
            r.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::ComboBox,
                    enabled,
                    format!("Preset (this project): {text}"),
                )
            });
            match &off {
                Some(why) => {
                    r.on_disabled_hover_text(why);
                }
                None => {
                    r.on_hover_text(
                        "The preset the folder converts with; the list shows this mode's presets. Saved in sdc.toml as preset.",
                    );
                }
            }
        });
    });
    picked
}

fn rdo_row(ui: &mut egui::Ui, model: &AppModel) -> Option<RdoLevel> {
    let project = model.project.as_ref()?;
    let project_level = project.rdo_default();
    let inherited = model
        .inherited_rdo
        .as_ref()
        .filter(|_| project_level.is_none());
    let level = inherited.map_or(Some(project_level.unwrap_or_default()), |rdo| rdo.level);
    let mut picked = None;
    ui.horizontal(|ui| {
        let label = row_label(ui, "Archive size");
        ui.add_enabled_ui(!project.read_only(), |ui| {
            let response = egui::ComboBox::from_id_salt("settings-rdo")
                .selected_text(level.map_or("Varies by texture type", rdo_label))
                .show_ui_036(ui, |ui| {
                    for (choice, _, text) in RDO_LEVELS {
                        if ui.selectable_label(Some(choice) == level, text).clicked() {
                            picked = Some(choice);
                        }
                    }
                })
                .response
                .labelled_by(label.id);
            response
                .on_disabled_hover_ui(|ui| {
                    if let Some(why) = model.toml_read_only_reason() {
                        ui.label(why);
                    }
                })
                .on_hover_ui(|ui| rdo_hover(ui, level));
        });
        if let Some(inherited) = inherited {
            ui.weak(inherited.source);
        }
    });
    picked
}

fn rdo_hover(ui: &mut egui::Ui, level: Option<RdoLevel>) {
    if level == Some(RdoLevel::Off) {
        ui.label("Off writes the textures as before.");
        return;
    }
    ui.label(RDO_HELP);
    let Some(level) = level else { return };
    for (class, name) in [
        (RdoClass::Bc7Colour, "BC7 colour"),
        (RdoClass::Bc7ColourAlpha, "BC7 colour with alpha"),
        (RdoClass::Bc7Data, "BC7 data (_rmaos)"),
        (RdoClass::Bc7Normal, "BC7 normal maps"),
        (RdoClass::Bc1Colour, "BC1 colour"),
        (RdoClass::Bc1Perceptual, "BC1 colour, Perceptual"),
        (RdoClass::Bc1Data, "BC1 packed map (_rmaos)"),
        (RdoClass::Bc3ColourAlpha, "BC3 colour with alpha"),
    ] {
        match predicted(class, level) {
            Some((loss, saving)) if class == RdoClass::Bc7Normal => {
                // The normal-map loss is pooled angle-dB: 20 log10(angle / baseline angle).
                let angle = (10_f32.powf(loss / 20.0) - 1.0) * 100.0;
                ui.label(format!(
                    "{name}: +{angle:.1} % mean angle, {saving:.0} % smaller in a BSA"
                ));
            }
            Some((loss, saving)) => {
                ui.label(format!(
                    "{name}: about {loss:.1} dB, {saving:.0} % smaller in a BSA"
                ));
            }
            None => {
                ui.label(format!("{name}: off: no measured level"));
            }
        }
    }
}

/// The export folder: cut in the middle, the whole path on hover and in the accessible name (rules 3.4, 8.1), then
/// Choose… and Open, laid out first on the right so the path gives way (rule 3.3).
fn export_folder_row(ui: &mut egui::Ui, model: &AppModel, acts: &mut Vec<Act>) {
    let full = model
        .export_folder_chosen()
        .map(|p| p.display().to_string());
    let (shown, name, hover) = match &full {
        Some(f) => (
            header::elide_middle(f, PATH_CHARS),
            format!("Export folder: {f}"),
            f.clone(),
        ),
        None => (
            "Not chosen".to_string(),
            "Export folder: not chosen".to_string(),
            "No export folder chosen yet: Choose… picks one".to_string(),
        ),
    };
    // The tab's floating scroll bar senses its full width over the content's right edge: Open keeps clear of it.
    let s = &ui.spacing().scroll;
    let bar = s.bar_width + s.bar_outer_margin;
    let (choose, open) = ui
        .scope(|ui| {
            ui.set_max_width((ui.available_width() - bar).max(0.0));
            egui::Sides::new()
                .shrink_left()
                .truncate()
                .show(
                    ui,
                    |ui| {
                        let r = row_label(ui, "Export folder");
                        let enabled = ui.is_enabled();
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Label, enabled, &name)
                        });
                        r.on_hover_text(&hover);
                        ui.add(
                            egui::Label::new(&shown)
                                .truncate()
                                .show_tooltip_when_elided(false),
                        )
                        .on_hover_text(&hover);
                    },
                    // Right to left: Open first, so the row reads Choose… · Open.
                    |ui| {
                        let button = |ui: &mut egui::Ui, on: bool, text: &str, name: &str| {
                            let r = ui.add_enabled(on, egui::Button::new(text));
                            r.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, on, name)
                            });
                            r
                        };
                        // Asked only while the tab is drawn (rule 9.4).
                        let state = model.export_folder_state(ui.ctx()).folder;
                        let r = button(ui, state.is_ok(), "Open", OPEN_NAME);
                        let open = match &state {
                            Ok(p) => r.on_hover_text(format!("Show {} in Explorer", p.display())),
                            Err(why) => r.on_disabled_hover_text(why),
                        }
                        .clicked();
                        let off = header::export_folder_off(model);
                        let r = button(ui, off.is_none(), "Choose…", "Choose export folder");
                        let choose = super::off_or_tip(
                            r,
                            off,
                            "Choose where converted textures are written",
                        )
                        .clicked();
                        (choose, open)
                    },
                )
                .1
        })
        .inner;
    if choose {
        acts.push(Act::ChooseExport);
    }
    if open {
        acts.push(Act::OpenExport);
    }
}

/// "App settings": Preview, Checks, Export, Cache and Columns, each saved to gui.toml at once.
fn app(ui: &mut egui::Ui, model: &AppModel, acts: &mut Vec<Act>) {
    use super::group::group;
    ui.label(egui::RichText::new(APP_HEADING).strong());
    group(ui, "settings-preview", "Preview", None, true, |ui| {
        // Note JI1: the preview toolbar keeps its own Live encode box; this one's name says it is the setting.
        let mut live = model.settings.live_encode;
        let r = ui.checkbox(&mut live, "Live encode");
        let enabled = ui.is_enabled();
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, live, "Live encode setting")
        });
        if r.on_hover_text(
            "Encode the expanded preview after every edit (otherwise use Encode now)",
        )
        .changed()
        {
            acts.push(Act::Live(live));
        }
    });
    group(ui, "settings-checks", "Checks", None, true, |ui| {
        // The artist checks' switches (DECISIONS Note CL). Each box's AccessKit name ends in "check", apart from
        // same-text controls such as the shader's "Parallax" (K22, ui-rules 8.4).
        let now = model.settings.checks;
        let mut c = now;
        let boxes: [(&mut bool, &str, &str); 3] = [
            (&mut c.low_detail, "Low detail", "Low detail check"),
            (&mut c.green, "Green direction", "Green direction check"),
            (&mut c.parallax, "Parallax", "Parallax check"),
        ];
        for (on, text, name) in boxes {
            let r = ui.checkbox(on, text);
            let v = *on;
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, v, name));
        }
        if c != now {
            acts.push(Act::Checks(c));
        }
    });
    group(ui, "settings-export", "Export", None, true, |ui| {
        let mut on = model.settings.validate_exports;
        let r = ui.checkbox(&mut on, "Validate exported DDS");
        let enabled = ui.is_enabled();
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, "Validate exported DDS")
        });
        if r.on_hover_text(VALIDATE_HOVER).changed() {
            acts.push(Act::ValidateExports(on));
        }
    });
    group(ui, "settings-cache", "Cache", None, true, |ui| {
        if let Some(mb) = cache(ui, model) {
            acts.push(Act::CacheMb(mb));
        }
    });
    group(ui, "settings-columns", "Columns", None, true, |ui| {
        // Note BH15: which of the Textures and Sets columns are shown at all; each column's own arrow folds it to a
        // strip. Ticked = shown.
        let mut shown = [!model.settings.textures_hidden, !model.settings.sets_hidden];
        let mut changed = false;
        for (on, text) in shown.iter_mut().zip(["Textures", "Sets"]) {
            let r = ui.checkbox(on, text);
            let v = *on;
            let enabled = ui.is_enabled();
            r.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::CheckBox,
                    enabled,
                    v,
                    format!("{text} column"),
                )
            });
            let verb = if v { "Hide" } else { "Show" };
            changed |= r
                .on_hover_text(format!("{verb} the {text} column"))
                .changed();
        }
        if changed {
            acts.push(Act::Columns(shown[0], shown[1]));
        }
    });
}

/// The analysis disk cache's limit (Note HV2): one number box, in MB. The cache is pruned at start only, so the hover
/// says when a new limit applies. The limit once it is settled and changed.
fn cache(ui: &mut egui::Ui, model: &AppModel) -> Option<u32> {
    const NAME: &str = "Analysis cache limit";
    let now = f64::from(
        model
            .settings
            .analysis_cache_mb
            .unwrap_or(crate::settings::ANALYSIS_CACHE_MB),
    );
    // Built only while hovered (ui-rules 9.3).
    let tip = |ui: &mut egui::Ui| {
        ui.label(
            "The most disk space the saved analyses and thumbnails of your textures may use \
             (%LOCALAPPDATA%\\sdc\\analysis-cache). They let a folder open without reading every image again. \
             Over the limit, the ones unused for longest are deleted when Tessalith starts.",
        );
        ui.label(
            "A new limit applies the next time Tessalith starts. (gui.toml analysis_cache_mb)",
        );
    };
    ui.horizontal(|ui| {
        // The number box first: in a narrow tab the text is cut, never the box.
        let mut shown = now;
        let (r, done) = super::number_input::held_value(ui, "settings-cache-mb", now, |ui, x| {
            let r = ui.add(
                egui::DragValue::new(x)
                    .speed(10.0)
                    // A limit typed into gui.toml outside the box's range stays allowed, so that looking at the box,
                    // or leaving it, never changes it.
                    .range(CACHE_MB.0.min(now)..=CACHE_MB.1.max(now))
                    .max_decimals(0)
                    .suffix(" MB")
                    .custom_parser(super::number_input::parse_number)
                    .update_while_editing(false),
            );
            shown = *x;
            r
        });
        r.widget_info(|| {
            let mut i = egui::WidgetInfo::drag_value(true, shown);
            i.label = Some(NAME.to_string());
            i
        });
        r.on_hover_ui(tip);
        ui.label(NAME).on_hover_ui(tip);
        done.map(|mb| mb.round() as u32)
    })
    .inner
}
