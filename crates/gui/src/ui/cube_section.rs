//! The cubemap section of a cube's settings (cubemap GUI step, Note DT7-DT12): one row per `cubemap.*` key, in four
//! groups. Drawing only: the edits come back as (item key, dotted field, value) and the panel applies them through
//! `AppModel::set_field` / `clear_field`, so sdc.toml stays the only place a setting is written.
use super::group::{collapsing_group, GroupHead};
use super::settings_panel::{combo, options_of, Ctx, Options};
use crate::model::code_text::not_a_cube;
use crate::model::fields::{provenance_text, FieldView};
use crate::model::nav::RevealField;
use crate::model::AppModel;
use eframe::egui;
use engine::config::{CubeLayout, FaceFlip, Subtype};
use engine::policy::{JobStatus, Need, ResolvedJob};
use serde_json::{json, Value};
use std::ops::RangeInclusive;

/// (item key, field, value); `None` clears the field.
pub type Edits = Vec<(String, String, Option<Value>)>;

/// A field's edit: `Some(Some(v))` sets it, `Some(None)` clears it, `None` leaves it.
type Edit = Option<Option<Value>>;

/// What ticking "Highlight clamp" or "Blur" first writes (Note DT10): the engine's own examples.
const FIRST_CLAMP: f64 = 4.0;
const FIRST_BLUR: f64 = 0.35;
const FACE_NAMES: [&str; 6] = ["+X", "-X", "+Y", "-Y", "+Z", "-Z"];

/// Every selected item is a cube; `key` alone when the selection is a set or empty. The keys `selected_items` returns,
/// read in place: this runs every frame a texture panel is drawn (Note LH7).
fn all_cubes(model: &AppModel, key: &str) -> bool {
    let cube = |k: &str| {
        model
            .item(k)
            .and_then(|i| i.job.as_ref())
            .is_some_and(|j| j.profile.subtype == Subtype::Cubemap)
    };
    if model.in_bulk() && !model.multi.sets {
        return model.multi.keys.iter().all(|k| cube(k));
    }
    match &model.selection {
        crate::model::Selection::Item(k) => cube(k),
        _ => cube(key),
    }
}

/// A drag value that returns its value once per gesture (drag release or Enter), not every frame
/// ([`super::number_input::held`]); one already sent stays on show until the re-plan lands. The engine range
/// bounds the widget, but a value already outside it is shown as it is and never rewritten (ruling R2).
#[allow(
    clippy::too_many_arguments,
    reason = "the Ui, the busy flag and the widget id, then the value and its range, speed, suffix and accessible name; the caller has each one at the call site, and a struct would be built per call only to be taken apart here"
)]
fn num(
    ui: &mut egui::Ui,
    busy: bool,
    id: egui::Id,
    current: f64,
    range: RangeInclusive<f64>,
    speed: f64,
    suffix: &str,
    name: &str,
) -> (Option<f64>, egui::Response) {
    super::number_input::held(ui, id, current, busy, true, |ui, v| {
        let r = ui.add(
            egui::DragValue::new(v)
                .range(range)
                .clamp_existing_to_range(false)
                .speed(speed)
                .max_decimals(3)
                .custom_parser(super::number_input::parse_number)
                .suffix(suffix),
        );
        let x = *v;
        r.widget_info(|| {
            let mut i = egui::WidgetInfo::new(egui::Role::SpinButton);
            i.enabled = r.enabled();
            i.label = Some(name.to_string());
            i.value = Some(x);
            i
        });
        r
    })
}

/// A colour button over raw 0..255 codes; the new codes once the picker's pointer is released.
fn colour(
    ui: &mut egui::Ui,
    busy: bool,
    id: egui::Id,
    current: [u8; 3],
    name: &str,
) -> (Option<[u8; 3]>, egui::Response) {
    let mut pending: Option<([u8; 3], bool)> = ui.data(|d| d.get_temp(id));
    if pending.is_some_and(|(v, sent)| v == current || (sent && !busy)) {
        pending = None;
    }
    let mut c = pending.map_or(current, |p| p.0);
    let r = ui.color_edit_button_srgb(&mut c);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), name));
    if r.changed() {
        pending = Some((c, false));
    }
    let mut out = None;
    if let Some((pv, false)) = pending {
        if !ui.input(|i| i.pointer.any_down()) && pv != current {
            out = Some(pv);
            pending = Some((pv, true));
        }
    }
    ui.data_mut(|d| match pending {
        Some(p) => {
            d.insert_temp(id, p);
        }
        None => d.remove::<([u8; 3], bool)>(id),
    });
    (out, r)
}

/// A combo over `options`, named for a screen reader with the shown option as its value.
fn named_combo(
    ui: &mut egui::Ui,
    id: egui::Id,
    current: &Value,
    options: &Options,
    name: &str,
) -> (Option<Value>, egui::Response) {
    let (picked, r) = combo(ui, id, current, options, false);
    let shown = options
        .iter()
        .find(|(v, _)| v == current)
        .map_or_else(|| current.to_string(), |(_, l)| l.clone());
    r.widget_info(|| {
        let mut i = egui::WidgetInfo::labeled(egui::Role::ComboBox, r.enabled(), name);
        i.current_text_value = Some(shown.clone());
        i
    });
    (picked, r)
}

fn checkbox(ui: &mut egui::Ui, on: bool, name: &str) -> (Option<bool>, egui::Response) {
    let mut v = on;
    let r = ui.add(egui::Checkbox::new(&mut v, ""));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, r.enabled(), v, name));
    (r.changed().then_some(v), r)
}

/// What a section draws with: the job, why sdc.toml is read-only, whether a plan runs.
struct Cx<'a> {
    key: &'a str,
    job: &'a ResolvedJob,
    ro: Option<String>,
    busy: bool,
    /// A Go to waiting for one of this texture's rows, and whether a row took it this frame.
    reveal: Option<&'a RevealField>,
    taken: std::cell::Cell<bool>,
}

impl Cx<'_> {
    fn id(&self, field: &str) -> egui::Id {
        egui::Id::unique(("cube", self.key, field))
    }

    /// The engine's CFG-INVALID lines for `field`, shown under its row.
    /// shortcut: matches the message's leading `<field> `; read the field from structured warning data once the engine
    /// adds a field to CFG-INVALID (Note NU3).
    fn errors(&self, field: &str) -> Vec<&str> {
        let head = format!("{field} ");
        self.job
            .warnings
            .iter()
            .filter(|w| w.code == engine::codes::Code::CfgInvalid && w.message.starts_with(&head))
            .map(|w| w.message.as_str())
            .collect()
    }

    /// One grid row: label, the control (disabled with its reason on hover when locked or read-only), where the value
    /// came from or the lock's reason, a reset when the texture's own entry sets it, then the engine's error lines.
    fn row(
        &self,
        ui: &mut egui::Ui,
        f: &FieldView,
        body: impl FnOnce(&mut egui::Ui) -> (Edit, egui::Response),
    ) -> Edit {
        // Note HI1: the texture panel's label and control columns.
        let help = crate::model::fields::field_help(f.field);
        super::settings_panel::field_label(ui, true, f.label, help);
        let off = f.lock.is_some() || self.ro.is_some();
        let w = super::settings_panel::column_widths(ui).1;
        let scope = super::settings_panel::control_slot(ui, w, |ui| {
            ui.scope(|ui| {
                if off {
                    ui.disable();
                }
                body(ui)
            })
        });
        let (mut edit, r) = scope.inner;
        // A waiting Go to for this field (the centre only): focus the control, scroll it to the middle, report it taken.
        if super::settings_panel::focus_if(self.reveal, f.field, &r) {
            self.taken.set(true);
        }
        if let Some(why) = f.lock.map(str::to_string).or(self.ro.clone()) {
            // Over every widget of the row, not just the first (a disabled widget is still hoverable).
            explain(
                ui,
                scope.response.rect,
                ui.scope_id().with(("cube-why", f.field)),
                why,
            );
        }
        match f.lock {
            Some(why) => ui.label(egui::RichText::new(why).small()),
            None => ui.label(egui::RichText::new(provenance_text(&f.provenance)).small()),
        };
        if f.edited
            && ui
                .add_enabled(self.ro.is_none(), egui::Button::new("↺").small())
                .on_hover_text("Use the inherited value")
                .clicked()
        {
            edit = Some(None);
        }
        ui.end_row();
        for e in self.errors(f.field) {
            ui.label("");
            // Truncated to the panel with the full engine text on hover, so a long line cannot widen the column.
            ui.add(
                egui::Label::new(egui::RichText::new(e).color(ui.visuals().error_fg_color))
                    .truncate(),
            )
            .on_hover_text(e);
            ui.end_row();
        }
        edit
    }
}

/// Hover text `why` over `rect`, on a widget that only senses hovering.
fn explain(ui: &mut egui::Ui, rect: egui::Rect, id: egui::Id, why: String) {
    ui.interact(rect, id, egui::Sense::hover())
        .on_hover_text(why);
}

fn find<'a>(views: &'a [FieldView], field: &str) -> &'a FieldView {
    views
        .iter()
        .find(|f| f.field == field)
        .expect("a cube field")
}

fn grid<R>(ui: &mut egui::Ui, cx: &Cx, name: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.label(egui::RichText::new(name).strong());
    egui::Grid::new(cx.id(name))
        .num_columns(4)
        .show(ui, add)
        .inner
}

/// The cubemap section of `panel.key` under its group header `head` (open when `open`); no edits and nothing drawn
/// unless `panel.job` is a cube and every selected item is one (a mixed selection shows no cube rows and writes no
/// `cubemap.*` key, Note DT8). The job, the Go to waiting for one of this texture's rows (`panel.reveal`, the centre's
/// only) and `views` are the panel's (`views` from `settings_panel::panel_cache`, which holds a cube's rows), so a
/// frame builds nothing here (Note LH7). Returns the edits, whether the header was toggled (the caller writes the open
/// state) and whether a row took the Go to. `instant`: the group is forced open, so it opens without sliding.
pub fn cube_section(
    ui: &mut egui::Ui,
    model: &AppModel,
    panel: &Ctx<'_>,
    views: &[FieldView],
    head: &GroupHead<'_>,
    open: bool,
    instant: bool,
) -> (Edits, bool, bool) {
    let (key, job) = (panel.key, panel.job);
    if job.profile.subtype != Subtype::Cubemap || !all_cubes(model, key) {
        return (vec![], false, false);
    }
    let cx = Cx {
        key,
        job,
        // Note FK: read-only `sdc.toml`, or a plan in flight (the panel's `fix_off`).
        ro: panel.edit_off.clone(),
        busy: panel.busy,
        reveal: panel.reveal,
        taken: std::cell::Cell::new(false),
    };
    let c = &job.profile.cubemap;
    // The planned layout (a six-file set is `faces`) wins over the setting, which may be unset (auto).
    let layout = job.cube.as_ref().map(|j| j.layout).or(c.layout);
    let six_files = layout == Some(CubeLayout::Faces);
    let mut edits: Edits = vec![];
    let mut put = |field: &str, e: Edit| {
        if let Some(v) = e {
            edits.push((key.to_string(), field.to_string(), v));
        }
    };
    let opts = |field: &str| options_of(field, model.target, &job.profile).unwrap_or_default();
    let name = |f: &FieldView| format!("Cubemap {}", f.label.to_lowercase());
    ui.add_space(6.0);
    let r = collapsing_group(
        ui,
        crate::model::panel_groups::PanelGroup::Cubemap.id(),
        head,
        open,
        instant,
        |ui| {
            grid(ui, &cx, "Source", |ui| {
                let f = find(views, "cubemap.layout");
                let e = cx.row(ui, f, |ui| {
                    if six_files {
                        let r = ui.label("Six face files");
                        return (None, r);
                    }
                    let cur = c.layout.map_or(json!("auto"), |l| json!(l));
                    // Note GU2: not a cube source, so no layout can help; the row stays, disabled, and says why.
                    let not_cube = matches!(&job.status, JobStatus::Unresolved { needs, .. } if needs.contains(&Need::CubeLayout));
                    let (p, r) = ui
                        .add_enabled_ui(!not_cube, |ui| {
                            named_combo(ui, cx.id(f.field), &cur, &opts(f.field), &name(f))
                        })
                        .inner;
                    let r = if not_cube {
                        r.on_disabled_hover_text(not_a_cube(Some(job)))
                    } else {
                        r
                    };
                    // Auto is the unset layout.
                    (p.map(|v| (v != json!("auto")).then_some(v)), r)
                });
                put(f.field, e);
                let f = find(views, "cubemap.face_size");
                let e = cx.row(ui, f, |ui| {
                    let cur = c.face_size.map_or(json!("auto"), |n| json!(n));
                    let (p, r) = named_combo(ui, cx.id(f.field), &cur, &opts(f.field), &name(f));
                    (p.map(|v| (v != json!("auto")).then_some(v)), r)
                });
                put(f.field, e);
                if layout == Some(CubeLayout::Vcross) {
                    let f = find(views, "cubemap.vcross_negz_rotate");
                    let e = cx.row(ui, f, |ui| {
                        let (p, r) = checkbox(ui, c.vcross_negz_rotate, &name(f));
                        (p.map(|on| toggled(f, on)), r)
                    });
                    put(f.field, e);
                }
            });
            grid(ui, &cx, "Orientation", |ui| {
                let f = find(views, "cubemap.yaw");
                let e = cx.row(ui, f, |ui| {
                    let (p, r) = num(
                        ui,
                        cx.busy,
                        cx.id(f.field),
                        c.yaw,
                        -360.0..=360.0,
                        1.0,
                        "°",
                        &name(f),
                    );
                    (p.map(|v| Some(json!(v))), r)
                });
                put(f.field, e);
                let f = find(views, "cubemap.mirror");
                let e = cx.row(ui, f, |ui| {
                    let (p, r) = checkbox(ui, c.mirror, &name(f));
                    (p.map(|on| toggled(f, on)), r)
                });
                put(f.field, e);
            });
            // Any layout is six faces to turn or flip.
            if layout.is_some() {
                faces(ui, &cx, views, &opts, &mut put);
            }
            grid(ui, &cx, "Colour grade", |ui| {
                let rows: [(&str, f64, RangeInclusive<f64>, f64); 5] = [
                    ("cubemap.exposure", c.exposure, -10.0..=10.0, 0.05),
                    ("cubemap.brightness", c.brightness, -1.0..=1.0, 0.01),
                    ("cubemap.contrast", c.contrast, -1.0..=1.0, 0.01),
                    ("cubemap.midtones", c.midtones, 0.1..=10.0, 0.01),
                    ("cubemap.saturation", c.saturation, 0.0..=2.0, 0.01),
                ];
                for (field, cur, range, speed) in rows {
                    let f = find(views, field);
                    let e = cx.row(ui, f, |ui| {
                        let (p, r) =
                            num(ui, cx.busy, cx.id(field), cur, range, speed, "", &name(f));
                        (p.map(|v| Some(json!(v))), r)
                    });
                    put(field, e);
                }
                let f = find(views, "cubemap.tint");
                let e = cx.row(ui, f, |ui| {
                    ui.horizontal(|ui| match c.tint {
                        Some(t) => {
                            let (p, r) = colour(ui, cx.busy, cx.id(f.field), t, &name(f));
                            (p.map(|v| Some(json!(v))), r)
                        }
                        None => {
                            let r = ui.button("Set a tint");
                            // White is the neutral tint.
                            ((r.clicked()).then(|| Some(json!([255, 255, 255]))), r)
                        }
                    })
                    .inner
                });
                put(f.field, e);
                let f = find(views, "cubemap.highlight_clamp");
                // shortcut: no value of `highlight_clamp` means off, so an inherited clamp cannot be unticked (as Blur,
                // Note DT13); give the engine an off value if users need it.
                let inherited = c.highlight_clamp.is_some() && !f.edited;
                let e = cx.row(ui, f, |ui| {
                    ui.horizontal(|ui| {
                        let (tick, r) = ui
                            .add_enabled_ui(!inherited, |ui| {
                                checkbox(ui, c.highlight_clamp.is_some(), &name(f))
                            })
                            .inner;
                        if inherited {
                            r.clone()
                                .on_disabled_hover_text(provenance_text(&f.provenance));
                        }
                        let Some(v) = c.highlight_clamp else {
                            return (tick.map(|_| Some(json!(FIRST_CLAMP))), r);
                        };
                        let (p, r2) = num(
                            ui,
                            cx.busy,
                            cx.id(f.field),
                            v,
                            1.0..=f64::from(f32::MAX),
                            0.1,
                            "",
                            "Cubemap highlight clamp value",
                        );
                        // Unticked is Off: the key goes.
                        (tick.map(|_| None).or(p.map(|v| Some(json!(v)))), r2)
                    })
                    .inner
                });
                put(f.field, e);
            });
            grid(ui, &cx, "Look", |ui| {
                let f = find(views, "cubemap.style");
                let e = cx.row(ui, f, |ui| {
                    let cur = c.style.map_or(json!("none"), |s| json!(s));
                    let (p, r) = named_combo(ui, cx.id(f.field), &cur, &opts(f.field), &name(f));
                    (p.map(|v| (v != json!("none")).then_some(v)), r)
                });
                put(f.field, e);
                let f = find(views, "cubemap.blur");
                // Blur the engine fills (a style, a preset) cannot be unticked: clearing the key changes
                // nothing, so the tick is disabled with the reason (Note DT13).
                let inherited = c.blur.is_some() && !f.edited;
                let e = cx.row(ui, f, |ui| {
                    ui.horizontal(|ui| {
                        let (tick, r) = ui
                            .add_enabled_ui(!inherited, |ui| {
                                checkbox(ui, c.blur.is_some(), &name(f))
                            })
                            .inner;
                        if inherited {
                            let why =
                                format!("{}; set 0 for no blur", provenance_text(&f.provenance));
                            r.clone().on_disabled_hover_text(why);
                        }
                        let Some(v) = c.blur else {
                            return (tick.map(|_| Some(json!(FIRST_BLUR))), r);
                        };
                        let (p, r2) = num(
                            ui,
                            cx.busy,
                            cx.id(f.field),
                            v,
                            0.0..=1.0,
                            0.01,
                            "",
                            "Cubemap blur value",
                        );
                        // Unticked is Off: the key goes.
                        (tick.map(|_| None).or(p.map(|v| Some(json!(v)))), r2)
                    })
                    .inner
                });
                put(f.field, e);
            });
        },
    );
    (edits, r.toggled, cx.taken.get())
}

/// A clicked box: the texture's own key goes, which shows what is inherited again; with no own key the shown value is
/// inherited, so the new one is written over it (Note SI).
// shortcut: an own key that equals the inherited value (hand-written) takes a second click; knowing the inherited value
// needs a resolve without the own entry.
fn toggled(f: &FieldView, on: bool) -> Option<Value> {
    (!f.edited).then(|| json!(on))
}

/// One compact row per face: rotation and flip. Both fields are whole arrays, so a pick rewrites the array, and an
/// array back at its default drops the own key, or is written over an inherited one.
// shortcut: as `toggled`, so a default picked over an own array brings an inherited one back; a second pick writes it.
fn faces(
    ui: &mut egui::Ui,
    cx: &Cx,
    views: &[FieldView],
    opts: &dyn Fn(&str) -> Options,
    put: &mut dyn FnMut(&str, Edit),
) {
    let c = &cx.job.profile.cubemap;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Faces").strong());
        for (field, name) in [
            ("cubemap.face_rotate", "Face rotation"),
            ("cubemap.face_flip", "Face flip"),
        ] {
            if let Some(help) = crate::model::fields::field_help(field) {
                super::settings_panel::help_mark(ui, name, help);
            }
        }
    });
    let off = cx.ro.is_some();
    let mut rot = c.face_rotate;
    let mut flip = c.face_flip;
    let (mut rot_edit, mut flip_edit) = (false, false);
    for (i, face) in FACE_NAMES.iter().enumerate() {
        let row = ui.horizontal(|ui| {
            ui.label(*face);
            ui.add_enabled_ui(!off, |ui| {
                let (p, _) = named_combo(
                    ui,
                    egui::Id::unique(("cube-rot", cx.key, i)),
                    &json!(rot[i]),
                    &opts("cubemap.face_rotate"),
                    &format!("Cubemap {face} rotation"),
                );
                if let Some(d) = p.and_then(|v| v.as_u64()) {
                    rot[i] = d as u16;
                    rot_edit = true;
                }
                let (p, _) = named_combo(
                    ui,
                    egui::Id::unique(("cube-flip", cx.key, i)),
                    &json!(flip[i]),
                    &opts("cubemap.face_flip"),
                    &format!("Cubemap {face} flip"),
                );
                if let Some(f) = p.and_then(|v| serde_json::from_value::<FaceFlip>(v).ok()) {
                    flip[i] = f;
                    flip_edit = true;
                }
            });
        });
        if let Some(why) = &cx.ro {
            explain(
                ui,
                row.response.rect,
                ui.scope_id().with(("cube-why-face", i)),
                why.clone(),
            );
        }
    }
    let own = |field: &str| find(views, field).edited;
    for (field, edited, is_default, value, reset) in [
        (
            "cubemap.face_rotate",
            rot_edit,
            rot == [0; 6],
            json!(rot),
            own("cubemap.face_rotate"),
        ),
        (
            "cubemap.face_flip",
            flip_edit,
            flip == [FaceFlip::None; 6],
            json!(flip),
            own("cubemap.face_flip"),
        ),
    ] {
        if edited {
            put(field, Some((!(is_default && reset)).then_some(value)));
        }
        for e in cx.errors(field) {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        if reset
            && ui
                .add_enabled(
                    !off,
                    egui::Button::new(format!("↺ {}", find(views, field).label)).small(),
                )
                .on_hover_text("Use the inherited value")
                .clicked()
        {
            put(field, Some(None));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::number_input::gesture::{arrow, typed, St};
    use super::*;
    use eframe::egui::accesskit::Role;

    fn cube_num(ui: &mut egui::Ui, s: &mut St) {
        let (done, _) = num(
            ui,
            false,
            egui::Id::unique("n"),
            s.cur,
            0.0..=10.0,
            0.1,
            "",
            "exposure",
        );
        s.take(done);
    }

    #[test]
    fn num_commits_a_typed_value_and_an_arrow_key_once() {
        assert_eq!(typed(cube_num, Role::SpinButton, "5"), vec![5.0]);
        assert!(typed(cube_num, Role::SpinButton, "inf").is_empty());
        assert_eq!(arrow(cube_num, Role::SpinButton, egui::Key::ArrowUp), [0.1]);
    }
}
