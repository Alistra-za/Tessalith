//! The set editor's XPMF profile card (Note GI, design X1, X3, X7, X9) on Landscape and PBR Landscape sets: the
//! `Write XPMF profile` toggle, then one row per `xpmf_json::FIELDS` key, laid out as the CS PBR card's rows. Drawing
//! only: every change is a model call made after drawing.
use crate::model::labels::readable;
use crate::model::sets::SetView;
use crate::model::xpmf_json::{card_values, Field, FieldKind, FIELDS};
use crate::model::AppModel;
use eframe::egui;
use engine::sets::same_id;
use serde_json::{json, Map, Value};

pub const CARD: &str = "XPMF profile";
pub const TOGGLE: &str = "Write XPMF profile";
pub const NOT_PREVIEWED: &str = "Not shown in the preview";
const TOGGLE_HOVER: &str =
    "Writes SKSE\\Plugins\\XPMF\\tessalith_<set>.json on Export. A row left at its greyed \
                            default is written as Tessalith fills it, or left to XPMF. Turning it off removes the \
                            block's values; Undo brings them back.";
const RESET_HOVER: &str = "Back to the default";

/// ui-rules 8.4: a repeated control gets a name with its key (call after `ui.add`).
fn named(r: egui::Response, kind: egui::Role, name: String) -> egui::Response {
    let on = r.enabled();
    r.widget_info(|| egui::WidgetInfo::labeled(kind, on, name.clone()));
    r
}

enum Act {
    On(bool),
    Value(&'static str, Option<Value>),
}

/// The sets whose card has rows: Landscape and PBR Landscape, on either target.
pub use crate::model::xpmf_json::is_landscape as shows;

/// What a row needs besides its own value.
struct Cx<'a> {
    m: &'a AppModel,
    v: &'a SetView,
    /// M8: the effective noise scale (the profile's, else the preview's picked record's), where the Override starts.
    noise_uv: Option<f32>,
}

/// `noise_uv`: the 3D preview's picked MATO record's noise UV scale, if it has one (M8).
pub fn card(ui: &mut egui::Ui, model: &mut AppModel, v: &SetView, noise_uv: Option<f32>) {
    let mut acts = vec![];
    let m: &AppModel = model;
    let block = m.sets_doc.as_ref().and_then(|d| {
        d.entries()
            .iter()
            .find(|e| same_id(&e.id, &v.id))
            .and_then(|e| e.xpmf.clone())
    });
    // M2: a block on a set that lost its landscape shader keeps a toggle to remove it.
    if !shows(v) && block.is_none() {
        return;
    }
    // The model's own check, so the card is never enabled while its edits are dropped.
    let off = m.sets_read_only_reason();
    let editable = off.is_none();
    let why = off.unwrap_or_default();
    // C14: the checkbox inside is the one control showing on or off, so the header says it only while the card is closed.
    let head = egui::RichText::new(if block.is_some() { "on" } else { "off" }).weak();
    super::group::group_closed_value(
        ui,
        ("xpmf", v.id.as_str()),
        CARD,
        (None, Some(head)),
        true,
        |ui| {
            ui.add_enabled_ui(editable, |ui| {
                let mut on = block.is_some();
                if ui
                    .checkbox(&mut on, TOGGLE)
                    .on_hover_text(TOGGLE_HOVER)
                    .changed()
                {
                    acts.push(Act::On(on));
                }
                let Some(b) = &block else {
                    return;
                };
                let c = card_values(m, &v.id);
                if let Some(e) = c.profile.as_ref().err().or(c.refusal.as_ref()) {
                    ui.colored_label(ui.visuals().warn_fg_color, e);
                }
                if !shows(v) {
                    return;
                }
                // The effective noise scale as the preview takes it: the profile's own when usable, else the record's.
                let own = own_noise(b);
                let cx = Cx {
                    m,
                    v,
                    noise_uv: own.or(noise_uv),
                };
                let none = Map::new();
                let defaults = c.defaults.as_ref().unwrap_or(&none);
                // X9: the effective pbr, the block's over the default.
                let pbr = b.get("pbr").or(defaults.get("pbr")) == Some(&json!(true));
                for f in FIELDS {
                    if f.key == "specularMult" && pbr {
                        continue;
                    }
                    row(ui, &cx, f, b.get(f.key), defaults.get(f.key), &mut acts);
                }
            })
            .response
            .on_disabled_hover_text(&why);
        },
    );
    for a in acts {
        match a {
            Act::On(on) => model.set_xpmf_on(&v.id, on),
            Act::Value(k, x) => model.set_xpmf_value(&v.id, k, x),
        }
    }
}

/// A readable label; the key is on hover.
fn label_of(key: &str) -> String {
    match key {
        "editorIds" => "Editor IDs".into(),
        "excludeEditorIds" => "Exclude editor IDs".into(),
        "pbr" => "PBR".into(),
        "lodIdentifier" => "LOD identifier".into(),
        "lodMaterial" => "LOD material".into(),
        "lodMaterialHD" => "LOD material HD".into(),
        k => readable(k),
    }
}

/// The greyed default: Tessalith's value (`dflt`, from `defaults`) where it fills the key, else XPMF's own.
fn default_text(f: &Field, dflt: Option<&Value>) -> String {
    match dflt {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => (if *b { "on" } else { "off" }).into(),
        Some(Value::Array(a)) if a.is_empty() => "none".into(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| x.as_str().unwrap_or_default())
            .collect::<Vec<_>>()
            .join(", "),
        _ => match f.default {
            Some("true") => "on".into(),
            Some("false") => "off".into(),
            Some(d) => d.into(),
            None => "not written".into(),
        },
    }
}

/// Whether a stored value has the type the row edits (a hand-edited TOML may hold anything; the export's schema check
/// refuses it with a note).
fn typed(kind: FieldKind, v: &Value) -> bool {
    match kind {
        FieldKind::Bool => v.is_boolean(),
        FieldKind::Number { .. } => v.is_number(),
        FieldKind::Text | FieldKind::Texture => v.is_string(),
        FieldKind::Patterns => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
    }
}

fn row(
    ui: &mut egui::Ui,
    cx: &Cx,
    f: &'static Field,
    cur: Option<&Value>,
    dflt: Option<&Value>,
    acts: &mut Vec<Act>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(label_of(f.key)).on_hover_ui(|ui| {
            ui.weak(format!("JSON key: {}", f.key));
            if !f.preview {
                ui.label(NOT_PREVIEWED);
            }
        });
        match cur {
            Some(c) if !typed(f.kind, c) => {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "wrong type in sdc-project.toml; not written",
                );
            }
            _ => match f.kind {
                FieldKind::Bool => bool_value(ui, f, cur, dflt, acts),
                FieldKind::Number { .. } => number_value(ui, cx, f, cur, dflt, acts),
                FieldKind::Text | FieldKind::Texture => text_value(ui, cx.v, f, cur, dflt, acts),
                FieldKind::Patterns => patterns_value(ui, cx.m, cx.v, f, cur, dflt, acts),
            },
        }
        if cur.is_some() {
            let r = ui.small_button("Reset").on_hover_text(RESET_HOVER);
            let name = format!("Reset {}", f.key);
            if named(r, egui::Role::Button, name).clicked() {
                acts.push(Act::Value(f.key, None));
            }
        }
    });
}

fn bool_value(
    ui: &mut egui::Ui,
    f: &'static Field,
    cur: Option<&Value>,
    dflt: Option<&Value>,
    acts: &mut Vec<Act>,
) {
    let fallback = dflt
        .and_then(Value::as_bool)
        .unwrap_or(f.default == Some("true"));
    let mut on = cur.and_then(Value::as_bool).unwrap_or(fallback);
    let text = if cur.is_some() {
        egui::RichText::new("")
    } else {
        egui::RichText::new("default").weak()
    };
    let r = ui.checkbox(&mut on, text);
    let (enabled, name) = (r.enabled(), format!("{} enabled", label_of(f.key)));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, name.clone()));
    if r.changed() {
        acts.push(Act::Value(f.key, Some(json!(on))));
    }
}

/// The profile's own `noiseUVScale` when the preview would use it (Note IO3).
fn own_noise(b: &Map<String, Value>) -> Option<f32> {
    b.get("noiseUVScale")
        .and_then(Value::as_f64)
        .map(|x| x as f32)
        .filter(|x| x.is_finite() && *x > 0.0 && (1.0 / x).is_finite())
}

/// The DragValue range: `None` for a key with no finite bound (`falloffScale`, `falloffBias`), so the drag is
/// unbounded. An exclusive minimum is stored at least 0.01 above it (the drag step); no bound is infinite.
fn range(kind: FieldKind) -> Option<std::ops::RangeInclusive<f64>> {
    let FieldKind::Number {
        min,
        max,
        exclusive_min,
    } = kind
    else {
        return None;
    };
    let lo = min
        .is_finite()
        .then_some(if exclusive_min { min + 0.01 } else { min });
    match (lo, max) {
        (None, None) => None,
        (lo, hi) => Some(lo.unwrap_or(f64::MIN)..=hi.unwrap_or(f64::MAX)),
    }
}

/// M8: where Override starts. `noiseUVScale` takes the picked record's value, else vanilla's usual 48 (vanilla runs
/// 20 to 1500, so 1 would be a long drag away), and the two tile sizes follow the effective noise scale (Note IO3);
/// the other keys take XPMF's numeric default where it has one, else 1. Inside the range, except the tile sizes.
fn override_start(
    f: &Field,
    noise_uv: Option<f32>,
    r: &Option<std::ops::RangeInclusive<f64>>,
) -> f64 {
    let noise = noise_uv.map_or(48.0, f64::from);
    // The preview tiles the diffuse and normal at 0.2 and the detail at 0.8 textures per noise tile, so a tile of
    // N / 0.2 and N / 0.8 world units leaves it as it is.
    // The two tile sizes skip the clamp: the schema takes any positive value, and lifting one to the drag floor would
    // change the tiling the click is meant to keep.
    let start = if f.key == "noiseUVScale" {
        noise
    } else if f.key == "materialUVScale" {
        return noise * 5.0;
    } else if f.key == "detailUVScale" {
        return noise * 1.25;
    } else {
        f.default.and_then(|d| d.parse().ok()).unwrap_or(1.0)
    };
    r.as_ref()
        .map_or(start, |r| start.clamp(*r.start(), *r.end()))
}

/// About 256 drag steps over a bounded range; a key with no finite maximum scales with its value (M8), so 1500 is not
/// a 150,000 px drag.
fn drag_speed(r: &Option<std::ops::RangeInclusive<f64>>, x: f64) -> f64 {
    match r {
        Some(r) if r.end() - r.start() < 1e6 => (r.end() - r.start()) / 256.0,
        _ => (x.abs() * 0.005).max(0.01),
    }
}

fn number_value(
    ui: &mut egui::Ui,
    cx: &Cx,
    f: &'static Field,
    cur: Option<&Value>,
    dflt: Option<&Value>,
    acts: &mut Vec<Act>,
) {
    let r = range(f.kind);
    let Some(mut x) = cur.and_then(Value::as_f64) else {
        ui.weak(format!("default: {}", default_text(f, dflt)));
        let b = ui
            .small_button("Override")
            .on_hover_text("Write a value of your own");
        if named(b, egui::Role::Button, format!("Override {}", f.key)).clicked() {
            acts.push(Act::Value(
                f.key,
                Some(json!(override_start(f, cx.noise_uv, &r))),
            ));
        }
        return;
    };
    // A stored value outside the range stays until the user edits it: no egui range, which would clamp it when the box
    // is only visited.
    let speed = drag_speed(&r, x);
    let was = x;
    let (b, typed) = super::number_input::add_box(
        ui,
        egui::DragValue::new(&mut x)
            .speed(speed)
            .custom_formatter(super::number_input::exact_text::<f64>)
            .custom_parser(super::number_input::parse_number)
            .update_while_editing(false),
    );
    super::name_input(b, &label_of(f.key));
    if typed {
        let x = r.map_or(x, |r| x.clamp(*r.start(), *r.end()));
        if x != was {
            acts.push(Act::Value(f.key, Some(json!(x))));
        }
    }
}

/// A text or texture path, committed on Enter or focus loss (Esc cancels). An empty `name` (R13) or text is a reset;
/// an empty texture over one Tessalith fills is stored as `""`, the game's own (X5).
fn text_value(
    ui: &mut egui::Ui,
    v: &SetView,
    f: &'static Field,
    cur: Option<&Value>,
    dflt: Option<&Value>,
    acts: &mut Vec<Act>,
) {
    let id = egui::Id::unique(("xpmf-text", f.key, v.id.as_str()));
    let mut text = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| cur.and_then(Value::as_str).unwrap_or_default().to_string());
    let hint = if f.kind == FieldKind::Texture && cur == Some(&json!("")) {
        "the game's".to_string()
    } else if dflt.is_some() || f.default.is_some() {
        default_text(f, dflt)
    } else {
        String::new()
    };
    let width = if f.kind == FieldKind::Texture {
        260.0
    } else {
        180.0
    };
    let r = crate::look::text_box(
        ui,
        egui::TextEdit::singleline(&mut text)
            .hint_text(hint)
            .desired_width(width),
    );
    let r = super::name_input(r, &label_of(f.key));
    // ui-rules §3.4: a clipped value stays readable on hover.
    let r = if text.is_empty() {
        r
    } else {
        r.on_hover_ui(|ui| {
            ui.label(&text);
        })
    };
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    }
    if r.lost_focus() {
        // Review I1: only text changed during this focus is an edit; tabbing through an unset row writes nothing.
        let edited = ui.data_mut(|d| d.remove_temp::<String>(id)).is_some();
        let t = text.trim();
        if edited
            && !ui.input(|i| i.key_pressed(egui::Key::Escape))
            && cur.and_then(Value::as_str) != Some(t)
        {
            let game = f.kind == FieldKind::Texture && dflt.is_some();
            let new = match t {
                "" if game => Some(json!("")),
                "" => None,
                t => Some(json!(t)),
            };
            if new.as_ref() != cur {
                acts.push(Act::Value(f.key, new));
            }
        }
    }
}

/// X3: a list of EditorID patterns. The MATO lists take the scan's single-pass material objects as well as typed
/// wildcards; the `*Skip` lists are over STAT EditorIDs, which the scan does not list, so they take typed ones only.
/// An emptied list is a reset (R13 for `editorIds`).
fn patterns_value(
    ui: &mut egui::Ui,
    m: &AppModel,
    v: &SetView,
    f: &'static Field,
    cur: Option<&Value>,
    dflt: Option<&Value>,
    acts: &mut Vec<Act>,
) {
    let strs = |x: Option<&Value>| -> Vec<String> {
        x.and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let set = |l: Vec<String>| Act::Value(f.key, (!l.is_empty()).then(|| json!(l)));
    // An edit starts from the list shown: the block's, else the greyed default.
    let list = if cur.is_some() { strs(cur) } else { strs(dflt) };
    if cur.is_none() {
        ui.weak(format!("default: {}", default_text(f, dflt)));
    } else {
        for (i, p) in list.iter().enumerate() {
            ui.monospace(p);
            let r = ui.small_button("×").on_hover_text("Remove this pattern");
            let name = format!("Remove pattern {p} from {}", f.key);
            if named(r, egui::Role::Button, name).clicked() {
                let mut l = list.clone();
                l.remove(i);
                acts.push(set(l));
            }
        }
    }
    let id = egui::Id::unique(("xpmf-pattern", f.key, v.id.as_str()));
    let mut text: String = ui.data(|d| d.get_temp(id).unwrap_or_default());
    let r = crate::look::text_box(
        ui,
        egui::TextEdit::singleline(&mut text)
            .hint_text("EditorID or *wildcard*")
            .desired_width(140.0),
    );
    let r = super::name_input(r, &format!("{} pattern to add", label_of(f.key)));
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let add = ui.small_button("Add");
    let add = named(add, egui::Role::Button, format!("Add pattern to {}", f.key));
    let t = text.trim().to_string();
    if (add.clicked() || enter) && !t.is_empty() && !list.contains(&t) {
        let mut l = list.clone();
        l.push(t);
        acts.push(set(l));
        text.clear();
    }
    let picks = if matches!(f.key, "editorIds" | "excludeEditorIds") && !text.trim().is_empty() {
        cached_picks(ui, id, m, &text)
    } else {
        Default::default()
    };
    ui.data_mut(|d| d.insert_temp(id, text));
    let new: Vec<_> = picks.iter().filter(|(e, _)| !list.contains(e)).collect();
    if !new.is_empty() {
        ui.end_row();
        ui.weak("From the scan:");
        for (e, label) in new {
            let r = ui.small_button(format!("+ {label}"));
            if named(r, egui::Role::Button, format!("Add {e} to {}", f.key)).clicked() {
                let mut l = list.clone();
                l.push(e.clone());
                acts.push(set(l));
            }
        }
    }
}

/// ui-rules 9: the picks are rebuilt only when the typed text or the scan (its cached `Arc`) changes, not by
/// lower-casing every scanned EDID each frame.
fn cached_picks(
    ui: &egui::Ui,
    id: egui::Id,
    m: &AppModel,
    text: &str,
) -> std::sync::Arc<Vec<(String, String)>> {
    type Cached = (String, usize, std::sync::Arc<Vec<(String, String)>>);
    let Ok(r) = m.scan_records() else {
        return Default::default();
    };
    let scan = std::sync::Arc::as_ptr(&r) as usize;
    let key = id.with("picks");
    if let Some((t, s, p)) = ui.data(|d| d.get_temp::<Cached>(key)) {
        if t == text && s == scan {
            return p;
        }
    }
    let p = std::sync::Arc::new(picks(&r, text));
    ui.data_mut(|d| d.insert_temp::<Cached>(key, (text.to_string(), scan, p.clone())));
    p
}

/// The XPMF picker's rows for the typed text: none until something is typed, single-pass material objects only.
fn picks(r: &crate::model::cs_pbr::ScanRecords, typed: &str) -> Vec<(String, String)> {
    if typed.trim().is_empty() {
        return vec![];
    }
    super::cs_pbr::mato_picks(r, typed, true)
}

#[cfg(test)]
mod tests {
    use super::{drag_speed, override_start, picks};
    use crate::model::cs_pbr::ScanRecords;
    use crate::model::xpmf_json::FIELDS;
    use modscan::plugin_store::WinRec;

    fn rec(edid: &str, flags: Option<u32>) -> WinRec {
        WinRec {
            formid: 1,
            edid: edid.into(),
            plugin: "Test.esp".into(),
            mato_flags: flags,
        }
    }

    /// Review I3: nothing until something is typed; then single-pass material objects only.
    #[test]
    fn picker_needs_a_query_and_keeps_single_pass() {
        let r = ScanRecords {
            txst: vec![],
            mato: vec![
                rec("SnowMat1P", Some(1)),
                rec("SnowMatMulti", Some(0)),
                rec("SnowMatOld", None),
                rec("AshMat1P", Some(3)),
            ],
        };
        assert!(picks(&r, "").is_empty(), "an empty query lists nothing");
        assert!(picks(&r, "  ").is_empty());
        let got: Vec<String> = picks(&r, "snow").into_iter().map(|(e, _)| e).collect();
        assert_eq!(got, ["SnowMat1P"]);
        let got: Vec<String> = picks(&r, "MAT1p").into_iter().map(|(e, _)| e).collect();
        assert_eq!(got, ["SnowMat1P", "AshMat1P"]);
    }

    /// M7: turning the toggle off drops the block's values, and the hover says so and names Undo.
    #[test]
    fn toggle_hover_says_off_removes_the_values() {
        assert!(super::TOGGLE_HOVER.contains("Turning it off removes the block's values"));
        assert!(super::TOGGLE_HOVER.contains("Undo brings them back"));
    }

    fn field(key: &str) -> &'static crate::model::xpmf_json::Field {
        FIELDS.iter().find(|f| f.key == key).unwrap()
    }

    /// M8: the noise scale starts at 48 (or the record's value), not 1; other keys are as before.
    #[test]
    fn noise_uv_scale_override_starts_at_a_vanilla_value() {
        let f = field("noiseUVScale");
        let r = super::range(f.kind);
        assert_eq!(override_start(f, None, &r), 48.0);
        assert_eq!(override_start(f, Some(170.5), &r), 170.5);
        assert_eq!(override_start(f, Some(-3.0), &r), 0.01, "inside the range");
        assert_eq!(
            override_start(
                field("shelterFade"),
                Some(170.5),
                &super::range(field("shelterFade").kind)
            ),
            64.0
        );
        assert_eq!(override_start(field("falloffScale"), None, &None), 1.0);
    }

    /// Note IO3: the tile sizes start at the value that gives the preview's captured tiling (0.2 and 0.8 tiles per
    /// noise tile): the noise scale over 0.2 and over 0.8.
    #[test]
    fn tile_size_overrides_start_at_the_previews_tiling() {
        let (m, d) = (field("materialUVScale"), field("detailUVScale"));
        assert_eq!(override_start(m, None, &super::range(m.kind)), 240.0);
        assert_eq!(override_start(m, Some(60.0), &super::range(m.kind)), 300.0);
        assert_eq!(override_start(d, None, &super::range(d.kind)), 60.0);
        assert_eq!(override_start(d, Some(60.0), &super::range(d.kind)), 75.0);
    }

    /// A noise scale below the drag floor still seeds the tile sizes as computed, so the click leaves the tiling alone.
    #[test]
    fn tile_size_overrides_are_not_lifted_to_the_drag_floor() {
        let (m, d) = (field("materialUVScale"), field("detailUVScale"));
        let noise = 0.001f32;
        let n = f64::from(noise);
        assert_eq!(
            override_start(m, Some(noise), &super::range(m.kind)),
            n * 5.0
        );
        assert_eq!(
            override_start(d, Some(noise), &super::range(d.kind)),
            n * 1.25
        );
    }

    /// A noise value that is not an `f32` the preview takes falls back like a missing one.
    #[test]
    fn an_unusable_profile_noise_scale_is_not_the_cards() {
        let own = |v: serde_json::Value| super::own_noise(v.as_object().unwrap());
        assert_eq!(own(serde_json::json!({"noiseUVScale": 60.0})), Some(60.0));
        assert_eq!(own(serde_json::json!({"noiseUVScale": 1e39})), None);
        assert_eq!(own(serde_json::json!({"noiseUVScale": 0.0})), None);
        assert_eq!(own(serde_json::json!({})), None);
    }

    /// M8: a key with no finite maximum drags in proportion to its value; a bounded one in 256 steps.
    #[test]
    fn unbounded_drag_speed_scales_with_the_value() {
        let r = super::range(field("noiseUVScale").kind);
        assert_eq!(drag_speed(&r, 0.5), 0.01);
        assert_eq!(drag_speed(&r, 1000.0), 5.0);
        assert_eq!(drag_speed(&None, -1000.0), 5.0);
        let b = super::range(field("shelterFade").kind);
        assert_eq!(drag_speed(&b, 1000.0), 0.5);
    }
}
