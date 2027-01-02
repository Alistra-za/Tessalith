//! The preset creator (Note AM, owner design §2): a centre-column tab, or its own window when popped out (Note FB7).
//! Drawing only: every edit is collected and applied to the `PresetsModel` after the view is drawn.
use super::settings_panel::{
    effort_value, options_of, picker_options, subtype_label, weighting_combo, Options,
};
use crate::look::Combo036 as _;
use crate::model::fields::{
    field_hidden, field_lock, filter_option_lock, format_label, format_name, is_cutout,
    weighting_value, weighting_writes, FieldView, BC1_ALPHA_HOVER, BC1_WEIGHTING,
    BC1_WEIGHTING_LABEL, BC1_WEIGHTING_OPTIONS, EFFORT_FIELDS, FILTER_OPTIONS, PERCEPTUAL_HOVER,
};
use crate::model::presets::{
    category_title, is_data, layout, CategoryDrawn, CategoryRow, CategorySetting, OwnEffort,
    PresetsModel, Row, FAMILIES, FILL_ROLES, ORM_EXAMPLE, SWIZZLE_SOURCES,
};
use crate::model::AppModel;
use eframe::egui;
use engine::config::{Format, MipFilter, PresetCategory, Profile, Subtype, Target};
use serde_json::{json, Value};

/// The view's heading and tab name.
pub const TITLE: &str = "Presets";

#[derive(Clone)]
enum Act {
    /// A Select, New or Duplicate the user confirmed over unsaved edits (AM15).
    Discard(Box<Act>),
    OpenFolder,
    Select(String),
    Duplicate,
    New,
    Id(String),
    Base(String),
    Target(Option<Target>),
    /// A field of a sub-type (`None`) or of one of its suffix branches (Note AP).
    Set(Subtype, Option<String>, &'static str, Value),
    Clear(Subtype, Option<String>, &'static str),
    /// A field of a category, `None` to drop it (Note RC6).
    Category(PresetCategory, &'static str, Option<Value>),
    AddAlias(Subtype, String, String),
    RemoveAlias(String),
    Save,
    /// The answers to a Save refused because the file changed on disk (audit item 4).
    Overwrite,
    Reload,
    KeepEditing,
    Revert,
    /// The file the question named, and its hash when the question opened (spec C12).
    Delete(String, String),
    /// The file could not be read when Delete… was pressed, so no question opened.
    DeleteUnread(String),
    ResetAll,
}

impl Act {
    /// Reads or replaces the draft, so the draft must first hold what was typed.
    fn takes_draft(&self) -> bool {
        matches!(
            self,
            Self::Select(_)
                | Self::New
                | Self::Duplicate
                | Self::Save
                | Self::Overwrite
                | Self::Reload
                | Self::Revert
                | Self::ResetAll
                | Self::Delete(..)
        )
    }
}

/// The creator, in the centre column or in its popped-out window (Note FB7).
pub fn view(ui: &mut egui::Ui, model: &mut AppModel) {
    let ctx = ui.ctx().clone();
    let ctx = &ctx;
    ui.horizontal(|ui| {
        ui.heading(TITLE);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            super::centre_tabs::controls(ui, model, crate::model::CentreTab::Presets)
        });
    });
    let pm = model.presets_model();
    pm.follow_mode();
    let mut acts = vec![];
    top_bar(ui, pm, &mut acts);
    // What reads or replaces the draft waits for the box being typed in, which commits as the body draws below.
    let (first, mut acts): (Vec<_>, Vec<_>) = acts.into_iter().partition(Act::takes_draft);
    for a in first {
        let ctx = ctx.clone();
        super::after_commit(&ctx.clone(), model, move |m| apply(&ctx, m, a));
    }
    let pm = model.presets_model();
    ui.separator();
    if pm.draft.is_none() {
        ui.weak("Pick a preset, or New.");
    } else {
        // Both ways: the grids can be wider than a narrow centre (rule 2.5).
        ui.spacing_mut().scroll = crate::look::thin_scroll();
        egui::ScrollArea::both()
            .id_salt("presets-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| body(ui, pm, &mut acts));
    }
    discard_prompt(ctx, model, &mut acts);
    for a in acts {
        apply(ctx, model, a);
    }
}

fn apply(ctx: &egui::Context, model: &mut AppModel, a: Act) {
    let target = model.target;
    let pm = model.presets_model();
    let a = match a {
        Act::Discard(inner) => *inner,
        a @ (Act::Select(_) | Act::New | Act::Duplicate) if pm.dirty() => {
            ctx.data_mut(|d| d.insert_temp(discard_id(), a));
            return;
        }
        a => a,
    };
    let mut saved = false;
    match a {
        Act::Discard(_) => {}
        Act::OpenFolder => {
            if let Some(dir) = pm.dir().map(std::path::Path::to_path_buf) {
                model
                    .shell
                    .push(crate::model::shell::ShellRequest::Open(dir));
            }
        }
        Act::Select(id) => pm.select(&id),
        Act::Duplicate => pm.duplicate(),
        Act::New => pm.new_preset(target),
        Act::Id(s) => pm.set_id(&s),
        Act::Base(s) => pm.set_base(&s),
        Act::Target(t) => pm.set_target(t),
        Act::Set(st, scope, f, v) => match scope {
            None => pm.set_field(st, f, v),
            Some(s) => pm.set_branch_field(st, &s, f, v),
        },
        Act::Clear(st, scope, f) => match scope {
            None => pm.clear_field(st, f),
            Some(s) => pm.clear_branch_field(st, &s, f),
        },
        Act::Category(c, f, v) => match v {
            Some(v) => pm.set_category_field(c, f, v),
            None => pm.clear_category_field(c, f),
        },
        Act::AddAlias(st, a, c) => match pm.add_alias(&a, &c) {
            Ok(()) => {
                ctx.data_mut(|d| d.insert_temp(open_branch_id(st, &a), true));
            }
            Err(e) => pm.error = Some(e),
        },
        Act::RemoveAlias(a) => pm.remove_alias(&a),
        Act::Save => {
            // Enabled for a box still being typed in, which may change nothing.
            if pm.dirty() && pm.status().is_ok() {
                match pm.save() {
                    Ok(_) => saved = true,
                    Err(e) => pm.error = Some(e),
                }
            }
        }
        Act::Overwrite => match pm.save_overwrite() {
            Ok(_) => saved = true,
            Err(e) => pm.error = Some(e),
        },
        Act::Reload => pm.reload_from_disk(),
        Act::KeepEditing => {
            pm.changed_on_disk = false;
            pm.error = None;
        }
        Act::Revert => pm.revert(),
        Act::Delete(file, seen) => {
            if let Err(e) = pm.delete(&file, &seen) {
                pm.error = Some(e);
            } else {
                saved = true;
            }
        }
        Act::DeleteUnread(e) => pm.error = Some(e),
        Act::ResetAll => pm.reset_all(),
    }
    if saved {
        // The presets folder changed: the next plan loads it (and the header's preset list already shows it); an
        // untouched recorded sub-type follows a new alias (Note FC1 R5).
        model.presets_saved();
    }
}

fn top_bar(ui: &mut egui::Ui, pm: &PresetsModel, acts: &mut Vec<Act>) {
    // AM16: files of the presets folder that did not load, with why.
    if !pm.skipped.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("{} preset files did not load:", pm.skipped.len()),
            );
            if pm.dir().is_some() && ui.button("Open folder").clicked() {
                acts.push(Act::OpenFolder);
            }
        });
        for (file, reason) in &pm.skipped {
            let name = std::path::Path::new(file)
                .file_name()
                .map_or(file.clone(), |n| n.to_string_lossy().into_owned());
            ui.label(egui::RichText::new(format!("{name}: {reason}")).small())
                .on_hover_text(file);
        }
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("Preset");
        let shown = pm
            .draft
            .as_ref()
            .map(|_| pm.id())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "(none)".into());
        let r = egui::ComboBox::from_id_salt("presets-pick")
            .selected_text(shown)
            .show_ui_036(ui, |ui| {
                for (id, builtin) in pm.list() {
                    let label = if builtin {
                        format!("{id} (built-in)")
                    } else {
                        id.clone()
                    };
                    if ui.selectable_label(false, label).clicked() {
                        acts.push(Act::Select(id));
                    }
                }
            })
            .response;
        super::name_input(r, "Preset to edit");
        if ui
            .add_enabled(
                pm.draft.is_some() && !pm.missing_type(),
                egui::Button::new("Duplicate"),
            )
            .on_hover_text("An editable copy under a new name (built-ins are read-only)")
            .clicked()
        {
            acts.push(Act::Duplicate);
        }
        if ui.button("New").clicked() {
            acts.push(Act::New);
        }
    });
    let Some(d) = &pm.draft else { return };
    let ro = d.read_only || pm.missing_type();
    if d.read_only {
        ui.weak("Built-in presets are read-only: Duplicate makes an editable copy.");
    }
    ui.add_enabled_ui(!ro, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("Name");
            let mut id = pm.id();
            let r =
                crate::look::text_box(ui, egui::TextEdit::singleline(&mut id).desired_width(180.0));
            if super::name_input(r, "Preset name")
                .on_hover_text("The preset's id and file name: lower-case letters, digits and '-'")
                .changed()
            {
                acts.push(Act::Id(id));
            }
            // A combo cannot wrap itself. Move the label with it, leaving room for padding and the arrow.
            let combo_label = |ui: &mut egui::Ui, label: &str| {
                let font = egui::TextStyle::Body.resolve(ui.style());
                let width = super::text_width(ui, label, &font) + ui.spacing().combo_width;
                if width_in_view(ui) < width + 40.0 {
                    ui.end_row();
                }
                ui.label(label);
            };
            combo_label(ui, "Base");
            let base = pm.base();
            let r = egui::ComboBox::from_id_salt("presets-base")
                .selected_text(&base)
                .show_ui_036(ui, |ui| {
                    for (b, _) in pm.list() {
                        if b != pm.id() && ui.selectable_label(b == base, &b).clicked() {
                            acts.push(Act::Base(b));
                        }
                    }
                })
                .response;
            super::name_input(r, "Base preset");
            combo_label(ui, "Target");
            let own = pm.own_target();
            let name = |t: Option<Target>| match t {
                Some(Target::Cs) => "cs".to_string(),
                Some(Target::Vanilla) => "vanilla".to_string(),
                None => "from the base".to_string(),
            };
            let r = egui::ComboBox::from_id_salt("presets-target")
                .selected_text(name(own))
                .show_ui_036(ui, |ui| {
                    for t in [None, Some(Target::Cs), Some(Target::Vanilla)] {
                        if ui.selectable_label(t == own, name(t)).clicked() && t != own {
                            acts.push(Act::Target(t));
                        }
                    }
                })
                .response;
            super::name_input(r, "Preset target");
        });
    });
    ui.horizontal_wrapped(|ui| {
        // A built-in offers only Duplicate (above), not three buttons that can never act (Note FB6).
        if !ro {
            let ok = pm.status().is_ok();
            let pending = ui.ctx().egui_wants_keyboard_input();
            if ui
                .add_enabled(
                    ok && (pm.dirty() || pending),
                    egui::Button::new("Save preset"),
                )
                .clicked()
            {
                acts.push(Act::Save);
            }
            if ui
                .add_enabled(pm.edited(), egui::Button::new("Revert"))
                .clicked()
            {
                acts.push(Act::Revert);
            }
            if ui
                .button("Reset preset")
                .on_hover_text("Drop every category and type override, so the base shows through")
                .clicked()
            {
                acts.push(Act::ResetAll);
            }
        }
        if pm.deletable() {
            // Trace #22: per preset, so picking another one never shows the question already asked.
            let id = delete_id(pm);
            // Spec C12: the question holds the file and its hash from when it opened; Delete removes only those bytes.
            let asking = ui.data(|d| d.get_temp::<(String, String)>(id));
            if let Some((file, seen)) = asking {
                ui.colored_label(ui.visuals().error_fg_color, format!("Delete {file}?"));
                if ui.button("Delete the file").clicked() {
                    acts.push(Act::Delete(file, seen));
                    ui.data_mut(|d| d.remove::<(String, String)>(id));
                }
                if ui.button("Keep").clicked() {
                    ui.data_mut(|d| d.remove::<(String, String)>(id));
                }
            } else if ui.button("Delete…").clicked() {
                // One read, on the click that opens the question.
                match pm.delete_seen() {
                    Ok(seen) => {
                        ui.data_mut(|d| d.insert_temp(id, seen));
                    }
                    Err(e) => acts.push(Act::DeleteUnread(e)),
                }
            }
        }
        match pm.status() {
            Ok(()) => {
                ui.weak(format!("Loads as a {} preset", target_text(pm.target)));
            }
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
        }
    });
    if let Some(e) = &pm.error {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
    // Note JG4: an Info line per row the load fixed (a format its type does not allow); Save writes it.
    if let Some(n) = pm.note() {
        for line in n.lines() {
            ui.weak(line);
        }
    }
    // Audit item 4: the file was edited by hand since it was picked.
    if pm.changed_on_disk {
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Overwrite")
                .on_hover_text("Write your version over the file")
                .clicked()
            {
                acts.push(Act::Overwrite);
            }
            if ui
                .button("Reload")
                .on_hover_text("Drop your changes and load the file")
                .clicked()
            {
                acts.push(Act::Reload);
            }
            if ui.button("Cancel").clicked() {
                acts.push(Act::KeepEditing);
            }
        });
    }
    egui::CollapsingHeader::new("TOML preview")
        .id_salt("presets-toml")
        .show(ui, |ui| {
            let mut text = pm.toml_text();
            let r = crate::look::text_box(
                ui,
                egui::TextEdit::multiline(&mut text)
                    .code_editor()
                    .interactive(false)
                    .desired_width(f32::INFINITY),
            );
            super::name_input(r, "TOML preview");
        });
}

fn target_text(t: Target) -> &'static str {
    match t {
        Target::Cs => "cs",
        Target::Vanilla => "vanilla",
    }
}

fn body(ui: &mut egui::Ui, pm: &PresetsModel, acts: &mut Vec<Act>) {
    let ro = pm.missing_type() || pm.draft.as_ref().is_some_and(|d| d.read_only);
    left_out(ui, pm);
    // AP4: rules the creator does not own are kept as they are and shown read-only.
    if pm.hand_rule_count > 0 {
        egui::CollapsingHeader::new(format!("Other rules ({}, read-only)", pm.hand_rule_count))
            .id_salt("preset-hand-rules")
            .show(ui, |ui| {
                ui.weak("Kept as written. Every matching rule applies in file order; the suffix branches come after these, so they win on the fields they set.");
                for r in pm.hand_rules() {
                    ui.label(egui::RichText::new(r).monospace());
                    ui.separator();
                }
            });
    }
    for row in pm.categories() {
        category_row(ui, pm, row, ro, acts);
    }
    // AP9, Note AZ: PBR / CS, then Vanilla; inside each, the Colour, Normal, Data and Special groups it has.
    let layout = layout();
    for (family, hint) in FAMILIES {
        egui::CollapsingHeader::new(egui::RichText::new(family).heading())
            .id_salt(("preset-family", family))
            .default_open(true)
            .show(ui, |ui| {
                ui.weak(format!("{family} — {hint}"));
                for (_, g, sts) in layout.iter().filter(|(f, _, _)| *f == family) {
                    ui.strong(*g);
                    for row in pm
                        .rows()
                        .iter()
                        .take(Subtype::ALL.len())
                        .filter(|r| sts.contains(&r.subtype))
                    {
                        row_header(ui, pm, row, ro, acts);
                    }
                }
            });
    }
    let custom = pm.rows().get(Subtype::ALL.len()..).unwrap_or_default();
    if !custom.is_empty() {
        ui.heading("Your types");
        let id = ui.scope_id().with("preset-type");
        // The index is a fast path. Adding a definition or editing its name can move the row.
        let chosen = ui.data(|d| d.get_temp::<(usize, &'static str)>(id));
        let mut index = chosen
            .and_then(|(i, name)| {
                if custom.get(i).is_some_and(|r| r.subtype.id() == name) {
                    Some(i)
                } else {
                    custom.iter().position(|r| r.subtype.id() == name)
                }
            })
            .unwrap_or(0);
        let name = subtype_label(custom[index].subtype);
        let r = egui::ComboBox::from_id_salt(id)
            .selected_text(&name)
            .width(width_in_view(ui).min(280.))
            .show_ui_036(ui, |ui| {
                for (i, row) in custom.iter().enumerate() {
                    let st = row.subtype;
                    if ui
                        .add(
                            egui::Button::selectable(
                                index == i,
                                crate::model::labels::type_info(st).label,
                            )
                            .truncate(),
                        )
                        .on_hover_ui(|ui| {
                            ui.label(crate::model::labels::type_hover(st));
                        })
                        .clicked()
                    {
                        index = i;
                    }
                }
            })
            .response;
        super::helper_panel::named(&r, egui::Role::ComboBox, "Preset type", Some(&name));
        r.on_hover_text(name);
        let selected = (index, custom[index].subtype.id());
        if Some(selected) != chosen {
            ui.data_mut(|d| d.insert_temp(id, selected));
        }
        row_header(ui, pm, &custom[index], ro, acts);
    }
}

/// What the preset holds and can't use (Note RC6), with the reason, which says where an older preset's mipmaps go.
fn left_out(ui: &mut egui::Ui, pm: &PresetsModel) {
    if pm.left_out().is_empty() {
        return;
    }
    ui.colored_label(
        ui.visuals().warn_fg_color,
        "Not used, and kept in the file:",
    );
    ui.scope(|ui| {
        ui.set_max_width(width_in_view(ui));
        for text in pm.left_out_text() {
            ui.label(egui::RichText::new(text).small());
        }
    });
}

/// From the cursor to the edge of what shows. A row that is too wide widens `available_width` past it.
fn width_in_view(ui: &egui::Ui) -> f32 {
    ui.clip_rect().right() - ui.cursor().left()
}

/// A category's row (Note RC6): its mipmap settings, over the base's and under those of its types.
fn category_row(
    ui: &mut egui::Ui,
    pm: &PresetsModel,
    row: &CategoryRow,
    ro: bool,
    acts: &mut Vec<Act>,
) {
    let c = row.category;
    let r = egui::CollapsingHeader::new(&row.title)
        .id_salt(("preset-category", c.id()))
        .show(ui, |ui| match &row.settings {
            Ok(settings) => {
                ui.add_enabled_ui(!ro, |ui| {
                    egui::Grid::new(("preset-category-grid", c.id()))
                        .num_columns(4)
                        .show(ui, |ui| {
                            for s in settings {
                                category_field_row(ui, pm, c, s, acts);
                            }
                        });
                });
            }
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
        });
    r.header_response.on_hover_ui(|ui| {
        let types = Subtype::ALL.into_iter();
        let types = types.filter(|st| PresetCategory::of(*st) == c);
        let types: Vec<String> = types.map(subtype_label).collect();
        ui.label(format!(
            "Applies to {}. A type's own setting, here or in a base, comes first.",
            types.join(", ")
        ));
    });
}

/// What an alpha filter shows while the Mip filter decides.
const AS_FILTER: &str = "As Mip filter";

fn category_field_row(
    ui: &mut egui::Ui,
    pm: &PresetsModel,
    c: PresetCategory,
    s: &CategorySetting,
    acts: &mut Vec<Act>,
) {
    let drawn = s.drawn.get_or_init(|| category_drawn(pm, c, s));
    let l = ui.label(s.label);
    let (picked, r) = super::settings_panel::combo_locked(
        s.field,
        ui,
        egui::Id::unique(("preset-category-field", c.id(), s.field)),
        &s.value,
        &drawn.options,
        Some(egui::RichText::new(&drawn.value)),
        |_| super::settings_panel::OptionExtra::default(),
    );
    super::name_input(r.labelled_by(l.id), &drawn.name);
    if picked.is_some() {
        acts.push(Act::Category(c, s.field, picked));
    }
    // Cut where the ↺ would leave a narrow centre. Laid out here: a `Ui` of its own in the cell takes the grid 8 frames to
    // settle.
    let width = (width_in_view(ui) - 2.0 * ui.spacing().interact_size.y).max(60.0);
    let cut = egui::WidgetText::from(egui::RichText::new(&drawn.base).weak()).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        width,
        egui::TextStyle::Body,
    );
    let elided = cut.elided;
    let r = ui.label(cut);
    if elided {
        r.on_hover_text(&drawn.base)
            .on_disabled_hover_text(&drawn.base);
    }
    if s.own && reset_button(ui, &drawn.reset) {
        acts.push(Act::Category(c, s.field, None));
    }
    ui.end_row();
}

fn category_drawn(pm: &PresetsModel, c: PresetCategory, s: &CategorySetting) -> CategoryDrawn {
    let options = category_options(pm, s);
    let label = |v: &Value| match v {
        Value::Null => AS_FILTER.to_string(),
        v => label_of(&options, v),
    };
    let (value, base) = (label(&s.value), format!("base: {}", label(&s.base)));
    // Rule 8.4: a type's row has controls of the same names.
    let name = format!("{}, {}", s.label, category_title(c));
    CategoryDrawn {
        options,
        value,
        base,
        reset: format!("Reset {name}"),
        name,
    }
}

fn category_options(pm: &PresetsModel, s: &CategorySetting) -> Options {
    let filters = |mitchell: bool| {
        FILTER_OPTIONS
            .into_iter()
            .map(|(f, l)| (f, json!(f), l))
            .filter(|(f, v, _)| mitchell || *f != MipFilter::Mitchell || *v == s.value)
            .map(|(_, v, l)| (v, l.to_string()))
            .collect()
    };
    match s.field {
        "mips.filter" => filters(true),
        "mips.kaiser_width" => (3..=8).map(|n| (json!(n), n.to_string())).collect(),
        // Mitchell can't be used on see-through colour.
        f if f.starts_with("mips.alpha_filter.") => filters(false),
        f => (pm.rows().iter())
            .find_map(|r| r.profile.as_ref().ok())
            .and_then(|p| options_of(f, pm.target, p))
            .unwrap_or_default(),
    }
}

fn row_header(ui: &mut egui::Ui, pm: &PresetsModel, row: &Row, ro: bool, acts: &mut Vec<Act>) {
    let st = row.subtype;
    let fmt = match &row.profile {
        Ok(p) => format_label(p.format, p.color.tag),
        Err(_) => "does not load".into(),
    };
    egui::CollapsingHeader::new(format!("{} — {fmt}", subtype_label(st)))
        .id_salt(("preset-row", st))
        .show(ui, |ui| match &row.profile {
            Ok(p) => {
                ui.add_enabled_ui(!ro, |ui| subtype_body(ui, pm, row, p, acts))
                    .inner
            }
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
        });
}

/// Note SG: the Format hover of a `pbr_normal` no layer gave a format.
const BC5_DEFAULT_HOVER: &str = "BC5 in an Advanced Skin set, and in a PBR set whose file is under textures\\pbr\\, for Community Shaders 2.1.0 or newer. It stays BC7 where a shader that reads it needs the blue channel, or a varying alpha is kept.";

/// Where a field edit lands (Note AP): the sub-type's own table (`None`, the "no suffix" default) or a suffix branch.
type Scope<'a> = Option<&'a str>;

fn sub(ui: &mut egui::Ui, st: Subtype, scope: Scope, name: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(name)
        .id_salt(("preset-sub", st, scope, name))
        .default_open(true)
        .show(ui, body);
}

fn subtype_body(ui: &mut egui::Ui, pm: &PresetsModel, row: &Row, p: &Profile, acts: &mut Vec<Act>) {
    if !row.subtype.is_custom() {
        sub(ui, row.subtype, None, "Suffixes", |ui| {
            suffixes(ui, pm, row, acts)
        });
    }
    tree(ui, pm, row, p, None, acts);
}

/// The settings tree of the sub-type (`scope` `None`) or of one of its suffix branches: the same subheaders, with
/// the base (or, in a branch, the sub-type) as the hint.
fn tree(
    ui: &mut egui::Ui,
    pm: &PresetsModel,
    row: &Row,
    p: &Profile,
    scope: Scope,
    acts: &mut Vec<Act>,
) {
    let st = row.subtype;
    sub(ui, st, scope, "Compression", |ui| {
        grid(ui, st, scope, "c", |ui| {
            let effort = own_effort(row, scope).map_or("encoder.effort", |own| own.field);
            for (f, l) in [
                ("format", "Format"),
                ("color.tag", "DDS tag"),
                (effort, "Effort"),
            ] {
                field_row(ui, pm, row, p, scope, f, l, acts);
            }
            // Final review (GUI M2): vanilla-quality sets perceptual (FM42, FM43), so a copy can turn it off here.
            // Note NF4: BC1 and BC3 pick it in the texture panel's dropdown; BC7 keeps the tick (the editor has no
            // BC7 weighting row).
            if !field_hidden(p, BC1_WEIGHTING) {
                weighting_row(ui, pm, row, p, scope, acts);
            } else if p.format == Format::Bc7 {
                let tick = Tick {
                    field: "encoder.perceptual",
                    label: "Perceptual",
                    hover: PERCEPTUAL_HOVER,
                    get: |b| b.encoder.perceptual,
                };
                tick_row(ui, pm, row, p, scope, tick, acts);
            }
        });
    });
    sub(ui, st, scope, "Resize & mips", |ui| {
        grid(ui, st, scope, "m", |ui| {
            for (f, l) in [
                ("resize", "Resize"),
                ("resize_relative_to", "Relative to"),
                ("resize_floor", "Size floor"),
                ("mips.levels", "Mip levels"),
                ("mips.filter", "Mip filter"),
            ] {
                field_row(ui, pm, row, p, scope, f, l, acts);
            }
            if is_cutout(p) {
                field_row(ui, pm, row, p, scope, "mips.coverage", "Coverage", acts);
            }
        });
    });
    if row.alpha {
        sub(ui, st, scope, "Alpha", |ui| {
            grid(ui, st, scope, "a", |ui| {
                field_row(ui, pm, row, p, scope, "alpha.policy", "Policy", acts);
                if is_cutout(p) {
                    threshold_row(ui, pm, row, p, scope, acts);
                }
                if !field_hidden(p, "alpha.keep_hidden_color") {
                    let tick = Tick {
                        field: "alpha.keep_hidden_color",
                        label: "Keep hidden colour",
                        hover: crate::model::fields::keep_hidden_hover(p),
                        get: |b| b.alpha.keep_hidden_color,
                    };
                    tick_row(ui, pm, row, p, scope, tick, acts);
                }
                // Note FM20: the same BC1-only rule as the texture panel's box.
                if !field_hidden(p, "encoder.bc1_alpha") {
                    bc1_alpha_row(ui, pm, row, p, scope, acts);
                }
            });
        });
    }
    if is_data(st) {
        sub(ui, st, scope, "Channel remap", |ui| {
            swizzle_row(ui, pm, row, p, scope, acts)
        });
        if !st.is_custom() {
            sub(ui, st, scope, "Packing fills", |ui| {
                fills(ui, pm, row, p, scope, acts)
            });
        }
    }
}

fn grid(
    ui: &mut egui::Ui,
    st: Subtype,
    scope: Scope,
    salt: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    egui::Grid::new(("preset-grid", st, scope, salt))
        .num_columns(4)
        .show(ui, body);
}

/// What `field`'s hint shows: for the sub-type, the profile under its own table and where that has the value from; for a
/// branch, what its files get without it (AP11).
fn hint_profile<'a>(
    row: &'a Row,
    scope: Scope,
    field: &str,
) -> (Option<&'a Profile>, &'static str) {
    match scope {
        None => (row.base.as_ref(), row.base_name(field)),
        Some(s) => (
            row.branches
                .iter()
                .find(|b| b.suffix == s)
                .and_then(|b| b.inherited.as_ref().ok()),
            "inherits",
        ),
    }
}

fn own_effort<'a>(row: &'a Row, scope: Scope) -> Option<&'a OwnEffort> {
    match scope {
        None => row.own_effort.as_ref(),
        Some(suffix) => row
            .branches
            .iter()
            .find(|b| b.suffix == suffix)
            .and_then(|b| b.own_effort.as_ref()),
    }
}

/// The scope's own value of `field`, when it sets one.
fn scoped(pm: &PresetsModel, st: Subtype, scope: Scope, field: &str) -> Option<Value> {
    match scope {
        None => pm.field(st, field),
        Some(s) => pm.branch_field(st, s, field),
    }
}

fn own_value(pm: &PresetsModel, st: Subtype, scope: Scope, field: &str) -> bool {
    scoped(pm, st, scope, field).is_some()
}

fn set(st: Subtype, scope: Scope, field: &'static str, v: Value) -> Act {
    Act::Set(st, scope.map(str::to_string), field, v)
}

fn clear(st: Subtype, scope: Scope, field: &'static str) -> Act {
    Act::Clear(st, scope.map(str::to_string), field)
}

/// A field's value in `p`, as the options name it (the format as `[format, tag]`). Every field row calls it twice a
/// frame; the rows every type shows first read the profile, since serialising it costs hundreds of allocations.
pub fn value_of(p: &Profile, field: &str) -> Value {
    match field {
        "format" => return json!([p.format, p.color.tag]),
        "color.tag" => return json!(p.color.tag),
        "resize" => return json!(p.resize),
        "resize_relative_to" => return json!(p.resize_relative_to),
        "resize_floor" => return json!(p.resize_floor),
        "alpha.policy" => return json!(p.alpha.policy),
        "mips.coverage" => return json!(p.mips.coverage),
        "mips.levels" => return json!(p.mips.levels),
        "mips.filter" => return json!(p.mips.filter),
        crate::model::fields::VARIANCE_BAKE => return json!(p.bakes_variance()),
        _ => {}
    }
    let v = serde_json::to_value(p).unwrap_or_default();
    v.pointer(&format!("/{}", field.replace('.', "/")))
        .cloned()
        .unwrap_or_else(|| crate::model::fields::unset_default(field))
}

/// The options a field offers for `p`: only what the engine accepts (owner design §2). The Format combo names each
/// format once (the DDS tag row beside it carries the tag, Note NS11); its value stays a pair so a pick writes both.
pub fn field_options(field: &str, t: Target, p: &Profile) -> Options {
    match field {
        "format" => {
            let cur = crate::model::fields::requested_pair(p);
            let mut pairs = crate::model::format_rule::allowed(p.subtype, t);
            let stray = !pairs.contains(&cur);
            if stray {
                pairs.push(cur);
            }
            crate::model::fields::one_per_format(cur, &pairs, stray)
                .map(|(pair, name)| (json!(pair), name))
                .collect()
        }
        "mips.filter" => options_of(field, t, p)
            .unwrap_or_default()
            .into_iter()
            .filter(|(v, _)| {
                serde_json::from_value::<MipFilter>(v.clone())
                    .is_ok_and(|f| f == p.mips.filter || filter_option_lock(p, f).is_none())
            })
            .collect(),
        _ => options_of(field, t, p).unwrap_or_default(),
    }
}

fn label_of(opts: &[(Value, String)], v: &Value) -> String {
    opts.iter().find(|(o, _)| o == v).map_or_else(
        || v.to_string().trim_matches('"').to_string(),
        |(_, l)| l.clone(),
    )
}

/// A field row: label, the value's combo, the base's (or, in a branch, the sub-type's) value as a hint, ↺ when the
/// scope sets it.
#[allow(
    clippy::too_many_arguments,
    reason = "the Ui and the presets model, the row and profile being shown, the scope, field key and label of one setting, and the act queue; each comes from a different owner per frame, so a struct would be built per row only to be taken apart here"
)]
fn field_row(
    ui: &mut egui::Ui,
    pm: &PresetsModel,
    row: &Row,
    p: &Profile,
    scope: Scope,
    field: &'static str,
    label: &str,
    acts: &mut Vec<Act>,
) {
    let st = row.subtype;
    let t = pm.target;
    let l = ui.label(label);
    let effort = EFFORT_FIELDS.contains(&field);
    let own = effort.then(|| own_effort(row, scope)).flatten();
    let opts = if effort {
        picker_options(field, t, p).unwrap_or_default()
    } else {
        std::borrow::Cow::Owned(field_options(field, t, p))
    };
    let bc5 = match scope.and_then(|s| row.branches.iter().find(|b| b.suffix == s)) {
        Some(b) => b.bc5_default,
        None => row.bc5_default,
    };
    let value;
    let cur = if effort {
        effort_value(field, p)
    } else {
        value = value_of(p, field);
        &value
    };
    let lock = field_lock(t, p, field);
    // Notes NC9, RC3: where the jobs use another filter than the stored one, the combo shows both, qualified when a rule the
    // shown profile leaves out may change that for some files; the stored value and the options' own labels are unchanged
    // (the hint column reads `opts`).
    let fallback = if field == "mips.filter" {
        match scope {
            None => row.filter_fallback,
            Some(s) => row
                .branches
                .iter()
                .find(|b| b.suffix == s)
                .and_then(|b| b.filter_fallback),
        }
    } else {
        None
    };
    let shown_opts = match fallback {
        Some(f) => {
            let mut o = opts.to_vec();
            let to_label = label_of(&opts, &json!(f.to));
            for (v, l) in &mut o {
                if v == cur {
                    *l = if f.unless_rule {
                        format!("{l} ({to_label} unless a rule applies)")
                    } else {
                        format!("{l} (uses {to_label})")
                    };
                }
            }
            std::borrow::Cow::Owned(o)
        }
        None => std::borrow::Cow::Borrowed(opts.as_ref()),
    };
    let r = ui.add_enabled_ui(lock.is_none(), |ui| {
        let (v, c) = super::settings_panel::combo_locked(
            field,
            ui,
            egui::Id::unique(("preset-field", st, scope, field)),
            cur,
            &shown_opts,
            own.and_then(|own| own.locked_label)
                .map(egui::RichText::new),
            |v| super::settings_panel::OptionExtra {
                off: None,
                bpp: (field == "format")
                    .then(|| serde_json::from_value(v[0].clone()).ok())
                    .flatten()
                    .map(|f| crate::model::fields::bpp(f, Some(p))),
            },
        );
        (v, c.labelled_by(l.id))
    });
    let resp = match crate::model::fields::cube_idle(p, field) {
        Some(why) => r.response.on_hover_text(why),
        None => r.response,
    };
    if let Some(why) = lock {
        resp.on_disabled_hover_text(why);
    } else if field == "format" && bc5 {
        resp.on_hover_text(BC5_DEFAULT_HOVER);
    } else if let Some(f) = fallback {
        resp.on_hover_ui(|ui| {
            let to = label_of(&opts, &json!(f.to));
            let st = subtype_label(st);
            let own = format!("The preset has a filter of its own for this type's alpha policy ({})", f.key);
            let mut text = match (f.key, f.why) {
                ("mips.filter", why) => format!(
                    "{st} can't keep it as shown: {}. Its files use {to} (CFG-FILTER-IGNORED)",
                    why.unwrap_or_default(),
                ),
                (_, None) => format!("{own}: its files use {to}"),
                (_, Some(why)) => format!(
                    "{own}, but {st} can't use that one: {why}. Its files use {to} (CFG-FILTER-IGNORED)"
                ),
            };
            if f.unless_rule {
                text.push_str(", except files a rule of this preset applies to (by path, set, alpha or bit depth) that sets the mip filter itself, or another format, colour or alpha: those may keep it or use the rule's filter.");
            } else {
                text.push('.');
            }
            ui.label(text);
        });
    }
    if let Some(v) = r.inner.0 {
        acts.push(set(st, scope, field, v));
    }
    let edited = if effort {
        ui.weak(own.map_or("", |own| own.hint.as_str()));
        own.is_some_and(|own| own.edited)
    } else {
        let (h, name) = hint_profile(row, scope, field);
        hint(
            ui,
            name,
            h.map(|base| match field {
                "format" => format_name(base.format).to_string(),
                _ => label_of(&opts, &value_of(base, field)),
            }),
        );
        // Note NS11: a scope that owns the format owns its tag with it; the Format reset drops both, so the tag has no
        // reset of its own to leave the base's tag (a BC6H base's `n/a`) on another format.
        own_value(pm, st, scope, field)
            && !(field == "color.tag" && own_value(pm, st, scope, "format"))
    };
    reset(ui, (st, scope, label), edited, || {
        acts.push(clear(st, scope, field))
    });
    ui.end_row();
}

fn hint(ui: &mut egui::Ui, name: &str, base: Option<String>) {
    match base {
        Some(b) => ui.weak(format!("{name}: {b}")),
        None => ui.weak(""),
    };
}

/// ↺ of the row `label`, when `scope` sets it.
fn reset(
    ui: &mut egui::Ui,
    (st, scope, label): (Subtype, Scope, &str),
    edited: bool,
    clear: impl FnOnce(),
) {
    if !edited {
        ui.label("");
        return;
    }
    let mut name = format!("Reset {label}, {}", subtype_label(st));
    if let Some(suffix) = scope {
        name.push_str(" _");
        name.push_str(suffix);
    }
    if reset_button(ui, &name) {
        clear();
    }
}

/// Rule 8.4: `name` has the field and the row, since many of these show at once.
fn reset_button(ui: &mut egui::Ui, name: &str) -> bool {
    let r = ui
        .small_button("↺")
        .on_hover_text("Drop this override: the value beside it shows through");
    super::name_input(r, name).clicked()
}

fn threshold_row(
    ui: &mut egui::Ui,
    pm: &PresetsModel,
    row: &Row,
    p: &Profile,
    scope: Scope,
    acts: &mut Vec<Act>,
) {
    let st = row.subtype;
    ui.label("Threshold");
    let mut v = p.alpha.threshold;
    let (r, changed) = super::number_input::add_box(
        ui,
        egui::DragValue::new(&mut v)
            .range(engine::config::ALPHA_THRESHOLD)
            .custom_parser(super::number_input::parse_number)
            .update_while_editing(false),
    );
    super::name_input(r, "Alpha threshold");
    if changed {
        acts.push(set(st, scope, "alpha.threshold", json!(v)));
    }
    let (h, name) = hint_profile(row, scope, "alpha.threshold");
    hint(ui, name, h.map(|b| b.alpha.threshold.to_string()));
    let edited = own_value(pm, st, scope, "alpha.threshold");
    reset(ui, (st, scope, "Alpha threshold"), edited, || {
        acts.push(clear(st, scope, "alpha.threshold"))
    });
    ui.end_row();
}

/// Note NF4: the texture panel's BC1/BC3 weighting dropdown (`settings_panel::weighting_combo`, the same options,
/// hovers and locks) over the scope's own `encoder.perceptual` and `encoder.bc1_weights`. A pick writes CP10's pair
/// (`fields::weighting_writes`) over what the scope resolves to without its own two keys (the sub-type: the draft's
/// `[defaults]` included, `Row::weighting_inherited`; a branch: every other rule, a base's of the same shape included,
/// `Branch::weighting_inherited`), so an inherited perceptual or channel pick is overridden explicitly and Linear over
/// nothing clears both; ↺ drops both.
fn weighting_row(
    ui: &mut egui::Ui,
    pm: &PresetsModel,
    row: &Row,
    p: &Profile,
    scope: Scope,
    acts: &mut Vec<Act>,
) {
    let st = row.subtype;
    let label = BC1_WEIGHTING_LABEL;
    let l = ui.label(label);
    let view = FieldView {
        field: BC1_WEIGHTING,
        label,
        value: weighting_value(BC1_WEIGHTING, p),
        provenance: String::new(),
        edited: false,
        lock: None,
    };
    let id = egui::Id::unique(("preset-field", st, scope, BC1_WEIGHTING));
    let (pick, c) = weighting_combo(ui, id, pm.target, p, &view, false);
    c.labelled_by(l.id);
    let (h, name) = hint_profile(row, scope, BC1_WEIGHTING);
    if let Some(w) = pick.as_ref().and_then(Value::as_str) {
        let own_p = scoped(pm, st, scope, "encoder.perceptual");
        let own_w = scoped(pm, st, scope, BC1_WEIGHTING);
        let inherited = match scope {
            _ if own_p.is_none() && own_w.is_none() => Some(p),
            None => row.weighting_inherited.as_ref(),
            Some(s) => row
                .branches
                .iter()
                .find(|b| b.suffix == s)
                .and_then(|b| b.weighting_inherited.as_ref()),
        };
        let (inherited, own_p, own_w) = match inherited {
            Some(b) => (b, None, None),
            // A profile that did not resolve: the scope's own values over `p` say what an override must cover.
            None => (p, own_p, own_w),
        };
        let writes = weighting_writes(
            BC1_WEIGHTING,
            w,
            Some(inherited),
            own_p.as_ref(),
            own_w.as_ref(),
        );
        for (f, v) in [("encoder.perceptual", writes.0), (BC1_WEIGHTING, writes.1)] {
            acts.push(match v {
                Some(v) => set(st, scope, f, v),
                None => clear(st, scope, f),
            });
        }
    }
    let shown = |b: &Profile| {
        let v = weighting_value(BC1_WEIGHTING, b);
        BC1_WEIGHTING_OPTIONS
            .iter()
            .find(|o| v.as_str() == Some(o.0))
            .map_or_else(String::new, |o| o.1.to_string())
    };
    hint(ui, name, h.map(shown));
    let edited =
        own_value(pm, st, scope, "encoder.perceptual") || own_value(pm, st, scope, BC1_WEIGHTING);
    reset(ui, (st, scope, label), edited, || {
        acts.push(clear(st, scope, "encoder.perceptual"));
        acts.push(clear(st, scope, BC1_WEIGHTING));
    });
    ui.end_row();
}

fn bc1_alpha_row(
    ui: &mut egui::Ui,
    pm: &PresetsModel,
    row: &Row,
    p: &Profile,
    scope: Scope,
    acts: &mut Vec<Act>,
) {
    let tick = Tick {
        field: "encoder.bc1_alpha",
        label: "1-bit alpha",
        hover: BC1_ALPHA_HOVER,
        get: |b| b.encoder.bc1_alpha,
    };
    tick_row(ui, pm, row, p, scope, tick, acts);
}

/// A check box row of the preset editor.
struct Tick {
    field: &'static str,
    label: &'static str,
    hover: &'static str,
    get: fn(&Profile) -> bool,
}

fn tick_row(
    ui: &mut egui::Ui,
    pm: &PresetsModel,
    row: &Row,
    p: &Profile,
    scope: Scope,
    t: Tick,
    acts: &mut Vec<Act>,
) {
    let st = row.subtype;
    ui.label(t.label);
    let mut v = (t.get)(p);
    let lock = field_lock(pm.target, p, t.field);
    let r = ui.add_enabled(lock.is_none(), egui::Checkbox::new(&mut v, ""));
    let r = super::off_or_tip(r, lock, t.hover);
    // The box has no text of its own, so name it for AccessKit.
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, r.enabled(), v, t.label));
    if r.changed() {
        acts.push(set(st, scope, t.field, json!(v)));
    }
    if let Some(why) = crate::model::fields::no_effect_reason(p, t.field) {
        ui.add(egui::Label::new(egui::RichText::new(why).weak()).truncate());
    } else {
        let on_off = |b: &Profile| if (t.get)(b) { "on" } else { "off" }.to_string();
        let (h, name) = hint_profile(row, scope, t.field);
        hint(ui, name, h.map(on_off));
    }
    // ↺ stays reachable on a locked row, so an own value can always be cleared.
    let edited = own_value(pm, st, scope, t.field);
    reset(ui, (st, scope, t.label), edited, || {
        acts.push(clear(st, scope, t.field))
    });
    ui.end_row();
}

fn fills(
    ui: &mut egui::Ui,
    pm: &PresetsModel,
    row: &Row,
    p: &Profile,
    scope: Scope,
    acts: &mut Vec<Act>,
) {
    let st = row.subtype;
    let get = |pr: &Profile, role: &str| {
        serde_json::to_value(&pr.packing.fill)
            .ok()
            .and_then(|v| v.get(role).and_then(Value::as_u64))
    };
    grid(ui, st, scope, "f", |ui| {
        for role in FILL_ROLES {
            let field: &'static str = match role {
                "roughness" => "packing.fill.roughness",
                "metallic" => "packing.fill.metallic",
                "ao" => "packing.fill.ao",
                "specular" => "packing.fill.specular",
                _ => "packing.fill.height",
            };
            ui.label(role);
            let cur = get(p, role);
            // An unset fill stands below every fill, or a 0 is no change to egui and is lost.
            let mut v = cur.map_or(-1, |v| v as i16);
            let label = format!("{} fill value", crate::model::labels::readable(role));
            let drag = egui::DragValue::new(&mut v)
                .range(-1..=255)
                .custom_parser(super::number_input::parse_number)
                .update_while_editing(false)
                .custom_formatter(|v, _| match v {
                    0.0.. => v.to_string(),
                    _ => "— not set".into(),
                });
            let (r, changed) = super::number_input::add_box(ui, drag);
            let r = super::name_input(r, &label);
            if cur.is_none() {
                r.clone()
                    .on_hover_text("Not set: the neutral default is used");
            }
            if changed {
                acts.push(set(st, scope, field, json!(v.max(0))));
            }
            let (h, name) = hint_profile(row, scope, field);
            hint(
                ui,
                name,
                Some(
                    h.and_then(|b| get(b, role))
                        .map_or("neutral default".into(), |v| v.to_string()),
                ),
            );
            let edited = own_value(pm, st, scope, field);
            reset(ui, (st, scope, &label), edited, || {
                acts.push(clear(st, scope, field))
            });
            ui.end_row();
        }
    });
}

/// The text box state of an add row, kept in egui memory.
fn text_state(ui: &egui::Ui, id: egui::Id) -> String {
    ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default()
}

/// The flag that opens a new alias's branch on the next frame (AP: Add alias opens its branch).
fn open_branch_id(st: Subtype, alias: &str) -> egui::Id {
    egui::Id::unique(("preset-branch-open", st, alias))
}

/// Suffixes: one branch per suffix that names the sub-type (built in, then the aliases), the ORM example under
/// rmaos, and the New alias row.
fn suffixes(ui: &mut egui::Ui, pm: &PresetsModel, row: &Row, acts: &mut Vec<Act>) {
    let st = row.subtype;
    let own = pm.suffixes(st);
    if own.is_empty() {
        ui.weak("No canonical suffix names this type, so it takes no alias.");
        return;
    }
    ui.weak(
        "No suffix: the type's settings below. A suffix's branch overrides them for its files.",
    );
    let canon: std::collections::BTreeMap<String, String> =
        pm.aliases_for(st).into_iter().collect();
    ui.indent(("preset-branches", st), |ui| {
        for b in &row.branches {
            let fmt = match &b.profile {
                Ok(p) => format_label(p.format, p.color.tag),
                Err(_) => "does not load".into(),
            };
            let name = match canon.get(&b.suffix) {
                Some(c) => format!("_{} → _{c}", b.suffix),
                None => format!("_{}", b.suffix),
            };
            let count = match b.overrides {
                0 => String::new(),
                n => format!(" (overrides {n})"),
            };
            let alpha = if b.compares_colour {
                " (+ BC7 or BC6H by source error)"
            } else if b.by_alpha {
                " (+ rules by alpha or bit depth)"
            } else {
                ""
            };
            let open = ui.data_mut(|d| d.remove_temp::<bool>(open_branch_id(st, &b.suffix)));
            egui::CollapsingHeader::new(format!("{name} — {fmt}{count}{alpha}"))
                .id_salt(("preset-branch", st, &b.suffix))
                .open(open)
                .show(ui, |ui| {
                    if b.compares_colour {
                        ui.weak("For eligible 16-bit colour, compare BC7 and BC6H on a sample. BC7 wins a tie. Values above 1 need BC6H.");
                    }
                    if b.alias && ui.small_button("Remove alias").clicked() {
                        acts.push(Act::RemoveAlias(b.suffix.clone()));
                    }
                    match &b.profile {
                        Ok(p) => tree(ui, pm, row, p, Some(&b.suffix), acts),
                        Err(e) => {
                            ui.colored_label(ui.visuals().error_fg_color, e);
                        }
                    }
                });
        }
        if st == Subtype::Rmaos {
            egui::CollapsingHeader::new("_orm → _rmaos — ORM → RMAOS (built in, read-only)")
                .id_salt(("preset-branch", st, "orm"))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(ORM_EXAMPLE).italics())
                        .on_hover_text(
                        "Engine behaviour (Note AL), read-only: nothing is written to the preset",
                    );
                });
        }
    });
    let id = egui::Id::unique(("preset-alias", st));
    let cid = egui::Id::unique(("preset-alias-canon", st));
    let mut text = text_state(ui, id);
    let mut canon = ui
        .data(|d| d.get_temp::<String>(cid))
        .filter(|c| own.contains(&c.as_str()))
        .unwrap_or_else(|| own[0].to_string());
    ui.horizontal(|ui| {
        let l = ui.label("New alias _");
        crate::look::text_box(
            ui,
            egui::TextEdit::singleline(&mut text).desired_width(120.0),
        )
        .labelled_by(l.id);
        canon_combo(ui, st, "alias", &own, &mut canon);
        let check = (!text.is_empty()).then(|| pm.check_alias(&text, &canon));
        if ui
            .add_enabled(
                matches!(check, Some(Ok(()))),
                egui::Button::new("Add alias"),
            )
            .clicked()
        {
            acts.push(Act::AddAlias(st, text.clone(), canon.clone()));
            text.clear();
        }
        if let Some(Err(e)) = check {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    });
    ui.data_mut(|d| {
        d.insert_temp(id, text);
        d.insert_temp(cid, canon);
    });
}

fn canon_combo(ui: &mut egui::Ui, st: Subtype, salt: &str, own: &[&str], canon: &mut String) {
    if own.len() < 2 {
        return;
    }
    ui.label("→");
    let r = egui::ComboBox::from_id_salt(("preset-canon", st, salt))
        .selected_text(format!("_{canon}"))
        .show_ui_036(ui, |ui| {
            for s in own {
                ui.selectable_value(canon, s.to_string(), format!("_{s}"));
            }
        })
        .response;
    super::name_input(r, "Alias maps to");
}

/// Channel remap (AM10, AP6): `channels.swizzle` of the scope, one source per output channel.
fn swizzle_row(
    ui: &mut egui::Ui,
    pm: &PresetsModel,
    row: &Row,
    p: &Profile,
    scope: Scope,
    acts: &mut Vec<Act>,
) {
    let st = row.subtype;
    let field = "channels.swizzle";
    let cur = p.channels.swizzle.clone().unwrap_or_else(|| "rgba".into());
    let mut swz: Vec<char> = cur.chars().collect();
    grid(ui, st, scope, "s", |ui| {
        ui.label("Channels");
        ui.horizontal(|ui| {
            for (i, (out, name)) in [
                ("R", "Red source"),
                ("G", "Green source"),
                ("B", "Blue source"),
                ("A", "Alpha source"),
            ]
            .into_iter()
            .enumerate()
            {
                ui.label(format!("{out} ="));
                let r = egui::ComboBox::from_id_salt(("preset-swz", st, scope, i))
                    .width(40.0)
                    .selected_text(swz.get(i).map_or(String::new(), char::to_string))
                    .show_ui_036(ui, |ui| {
                        for c in SWIZZLE_SOURCES {
                            if ui
                                .selectable_label(swz.get(i) == Some(&c), c.to_string())
                                .clicked()
                            {
                                if let Some(s) = swz.get_mut(i) {
                                    *s = c;
                                }
                            }
                        }
                    })
                    .response;
                super::name_input(r, name);
            }
        });
        let next: String = swz.iter().collect();
        if next != cur {
            acts.push(set(st, scope, field, json!(next)));
        }
        let (h, name) = hint_profile(row, scope, field);
        hint(
            ui,
            name,
            h.map(|b| b.channels.swizzle.clone().unwrap_or_else(|| "rgba".into())),
        );
        let edited = own_value(pm, st, scope, field);
        reset(ui, (st, scope, "Channels"), edited, || {
            acts.push(clear(st, scope, field))
        });
        ui.end_row();
    });
}

fn delete_id(pm: &PresetsModel) -> egui::Id {
    egui::Id::unique(("presets-delete-ask", pm.id()))
}

/// The main window cannot see a popped-out view's modal layer or its inline Delete question.
pub(super) fn question_open(ctx: &egui::Context, m: &AppModel) -> bool {
    m.presets_open
        && ctx.data(|d| {
            d.get_temp::<Act>(discard_id()).is_some()
                || m.presets.as_ref().is_some_and(|pm| {
                    pm.deletable() && d.get_temp::<(String, String)>(delete_id(pm)).is_some()
                })
        })
}

fn discard_id() -> egui::Id {
    egui::Id::unique("presets-discard")
}

/// AM15: Select, New or Duplicate over unsaved edits asks first. Discard goes on; Cancel, Esc or a click outside
/// keeps the edits.
fn discard_prompt(ctx: &egui::Context, model: &mut AppModel, acts: &mut Vec<Act>) {
    let Some(pending) = ctx.data(|d| d.get_temp::<Act>(discard_id())) else {
        return;
    };
    let id = model.presets_model().id();
    let name = if id.is_empty() {
        "the new preset".to_string()
    } else {
        id
    };
    use super::dialogs::Role;
    // Enter does nothing here (AM15), so no button is the Default.
    let buttons = [
        ("Cancel", Role::Plain, true),
        ("Discard", Role::Destructive, true),
    ];
    let (keys, clicked) = super::dialogs::dialog(
        ctx,
        "presets-discard",
        true,
        420.0,
        "Discard changes?",
        &buttons,
        |ui| {
            ui.label(format!("Discard unsaved changes to {name}?"));
        },
    );
    if clicked == Some(1) {
        acts.push(Act::Discard(Box::new(pending)));
    }
    if clicked.is_some() || keys.cancel {
        ctx.data_mut(|d| d.remove::<Act>(discard_id()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    fn top_bar_of(pm: PresetsModel) -> egui_kittest::Harness<'static, PresetsModel> {
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                crate::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(900.0, 400.0))
            .build_ui_state(|ui, pm: &mut PresetsModel| top_bar(ui, pm, &mut vec![]), pm);
        h.run();
        h
    }

    #[test]
    fn a_built_in_preset_offers_only_duplicate() {
        let dir = tempfile::tempdir().unwrap();
        let mut pm = PresetsModel::new(Some(dir.path().to_path_buf()), Target::Cs);
        pm.select("cs-quality");
        let h = top_bar_of(pm);
        for gone in ["Save preset", "Revert", "Reset preset"] {
            assert!(
                h.query_by_label(gone).is_none(),
                "{gone} is hidden on a built-in"
            );
        }
        assert!(!h.get_by_label("Duplicate").accesskit_node().is_disabled());
    }

    #[test]
    fn a_user_preset_keeps_save_revert_and_reset() {
        let dir = tempfile::tempdir().unwrap();
        let mut pm = PresetsModel::new(Some(dir.path().to_path_buf()), Target::Cs);
        pm.select("cs-quality");
        pm.duplicate();
        let off = |h: &egui_kittest::Harness<'_, PresetsModel>, name: &str| {
            h.get_by_label(name).accesskit_node().is_disabled()
        };
        let mut h = top_bar_of(pm);
        assert!(!off(&h, "Save preset"), "a copy is not saved yet");
        assert!(off(&h, "Revert"), "and has no edit to take back");
        h.state_mut().set_id("mine");
        h.run();
        assert!(!off(&h, "Revert"));
        assert!(!h
            .get_by_label("Reset preset")
            .accesskit_node()
            .is_disabled());
    }
}
