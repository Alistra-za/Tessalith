//! The centre panel for a selected texture (M3a spec §2.4): the decisions it still needs, then its settings by group,
//! each with where its value came from. Drawing only: every edit is a call on the model, applied after drawing.
use super::columns::AMBER;
use super::status::code_hover;
use super::type_picker::TypeKind;
use crate::look::Combo036 as _;
use crate::model::bottom::{At, Level, Problem};
use crate::model::code_text::{
    alpha_confirm_text, alpha_label, change_line, code_line, not_a_cube,
};
use crate::model::fields::{
    auto_subtype_reason, bc3_pair, channel_text, field_help, filter_option_lock,
    filter_option_note, flow_lock, format_choices, format_option_lock, green_view,
    guard_channel_lock, guard_on, is_weighting, landscape_bc1_lock, mips_on, packed_header_lock,
    packed_hover, provenance_text, requested_pair, texture_format_choices, weighting_option_lock,
    weighting_options, FieldView, BAKE_LIMIT, BC1_ALPHA_HOVER, BC3_CHOICES, BC3_CUSTOM, BC3_SEARCH,
    BC3_STORAGE_LABEL, CHANNEL_GUARD, EDGE_FIELD, EXR_STRAIGHT_HOVER, FILTER_FIELD, FILTER_OPTIONS,
    GREEN_FIELD, GUARD_A_HOVER, GUARD_FIELDS, GUARD_LETTERS, GUARD_RGB_HOVER, HEADER_OPTIONS,
    HELPER_HELP, LEVELS_FIELD, NOT_VALID, PACKED_LOCK, PARALLAX_HOVER, UNIT_BASE_LABEL,
    VARIANCE_BAKE, WEIGHTING,
};
use crate::model::format_rule::Retype;
use crate::model::helpers::packed_flow;
use crate::model::items::{Decision, ItemKind, ItemStatus};
use crate::model::labels::{
    bc3_custom_label, effort_choice, type_hover, variance_bake_help, UNORM_HOVER, UNORM_LABEL,
};
use crate::model::nav::RevealField;
use crate::model::panel_groups::{self, GroupSummary, PanelGroup, SummaryExtra};
use crate::model::{Answer, AppModel, Selection, SetTarget};
use crate::ui::group::{collapsing_group, GroupHead};
use eframe::egui;
use engine::codes::{Code, Warning};
use engine::config::{
    AlphaPolicy, ColorTag, CubeLayout, CubeStyle, FaceFlip, Format, GreenConvention, MipFilter,
    Profile, ResizeMode, Subtype, Target, ALPHA_THRESHOLD,
};
use engine::helper::HelperRole;
use engine::policy::ResolvedJob;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// What a control asks of the model; applied once the drawing is over.
#[derive(Debug, PartialEq)]
pub enum Action {
    Set(&'static str, Value),
    Clear(&'static str),
    Decide(Answer),
    /// The single card's Confirm and likely-type buttons: decide, then select the next undecided texture in view.
    DecideAndAdvance(Answer),
    Select(String),
    Reencode(bool),
    /// Note HI4: a role picked under the ticked Helper box, or `None` (Reset) for the role guessed from the name.
    HelperRole(Option<HelperRole>),
    /// "Used by N meshes": a shape link; the app brings Meshes forward for it.
    ShowMesh(crate::model::used_by::MeshPick),
    /// "Show all in Meshes": the texture's scan path, as the Meshes texture filter takes it.
    ShowAllInMeshes(String),
    /// A group header's click: write the open state to `gui.toml`.
    SetGroupOpen(PanelGroup, bool),
    /// "+{n} more" on the first screen: open Problems on this texture's set (`Some`), or unfiltered (`None`).
    OpenProblems(Option<SetTarget>),
    /// A row took the waiting Go to's focus: it is done.
    RevealTaken,
    /// The Undecided card's Go to (Note NS7): open the field's group and focus it, as a Problems row's Go to does.
    GoTo(&'static str),
}

/// Where the texture panel is drawn: the centre column, the 3D settings window, or the preview's 280 px strip.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Surface {
    Centre,
    Window,
    Strip,
}

impl Surface {
    /// The slot of this surface in each per-surface cache (`panel_cache`, `texture_problems`).
    fn slot(self) -> usize {
        match self {
            Surface::Centre => 0,
            Surface::Window => 1,
            Surface::Strip => 2,
        }
    }
}

/// Note HI4: an image's Helper row. `on` is the ticked box before a role is picked, held only in egui temp data (HI5);
/// `none` is a file the user unticked (`helper.role = "none"`).
struct HelperTick {
    id: egui::Id,
    on: bool,
    none: bool,
}

/// The groups the preview strip draws, in panel order.
const STRIP_GROUPS: [PanelGroup; 3] = [
    PanelGroup::Alpha,
    PanelGroup::Mipmaps,
    PanelGroup::Compression,
];
/// Note HI1: the label column's width, on the texture, helper and cubemap rows.
pub(super) const LABEL_W: f32 = 150.0;
/// Note HI1: every control's width on those rows (rule 3.5: `ComboBox::width` is only a minimum).
pub const CONTROL_W: f32 = 200.0;
/// Note JI3: the note column's least width (hint and ↺); the control column gives way first.
pub(super) const NOTE_MIN: f32 = 120.0;
/// Note JI3: the control column's least width before the label column shrinks (the set editor's `COMBO_W`).
pub(super) const CONTROL_MIN: f32 = super::set_editor::COMBO_W;
/// Note HI3: the controls' width in the preview's 280 px strip.
pub const COMPACT_CONTROL_W: f32 = 140.0;

/// The width of a row's ↺.
const RESET_W: f32 = 19.0;
/// A 4096 px side has 13 mip levels.
const MAX_LEVELS: u32 = 13;

/// An enum's options as (JSON value, label).
pub type Options = Vec<(Value, String)>;

fn opt(v: Value, label: &str) -> (Value, String) {
    (v, label.to_string())
}

pub fn subtype_label(st: Subtype) -> String {
    crate::model::labels::subtype_name(st)
}

/// The heading of the PBR group in every sub-type dropdown.
pub const PBR_HEADING: &str = "PBR (Community Shaders)";
/// The heading of the Advanced skin group, right after the PBR one.
pub const SKIN_HEADING: &str = "Advanced skin (Community Shaders)";
/// The heading of the last group: what no other group claims.
pub const OTHER_HEADING: &str = "Other";

#[cfg(feature = "test-hooks")]
thread_local! {
    static GROUP_BUILDS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// `subtype_groups` calls on this thread (tests: a view with no open list builds no groups).
#[cfg(feature = "test-hooks")]
pub fn group_builds() -> u32 {
    GROUP_BUILDS.get()
}

/// The sub-types `keep` accepts, grouped for a dropdown: the PBR ones first (every `pbr_*`, `rmaos` and
/// `coat_normal`) under `PBR_HEADING`, then the Advanced skin ones (skin_albedo, skin_rfaos, skin_sk, skin_wet, skin_detail) under `SKIN_HEADING`, then the
/// rest by category (`hair_normal_flow`, a Normal, right after the plain normal), and `ui_sky` and `cubemap` last under
/// `OTHER_HEADING`. Empty groups are left out.
pub fn subtype_groups(keep: impl Fn(Subtype) -> bool) -> Vec<(&'static str, Vec<Subtype>)> {
    use engine::config::Category;
    #[cfg(feature = "test-hooks")]
    GROUP_BUILDS.set(GROUP_BUILDS.get() + 1);
    let is_pbr = Subtype::is_pbr_map;
    // The skin group reads in the order a set uses them, not in `Subtype::ALL`'s.
    let skin = [
        Subtype::SkinAlbedo,
        Subtype::SkinRfaos,
        Subtype::SkinSk,
        Subtype::SkinWet,
        Subtype::SkinDetail,
    ];
    let is_skin = |s: Subtype| skin.contains(&s);
    let is_other = |s: Subtype| matches!(s, Subtype::UiSky | Subtype::Cubemap);
    let claimed = |s: Subtype| is_pbr(s) || is_skin(s) || is_other(s);
    let kept: Vec<Subtype> = Subtype::ALL.into_iter().filter(|s| keep(*s)).collect();
    let pick = |f: &dyn Fn(Subtype) -> bool| -> Vec<Subtype> {
        kept.iter().copied().filter(|s| f(*s)).collect()
    };
    let mut groups: Vec<(&'static str, Vec<Subtype>)> = vec![
        (PBR_HEADING, pick(&is_pbr)),
        (
            SKIN_HEADING,
            skin.into_iter().filter(|s| keep(*s)).collect(),
        ),
    ];
    for (cat, name) in [
        (Category::Color, "Colour maps"),
        (Category::Normal, "Normal maps"),
        (Category::Grayscale, "Grayscale maps"),
        (Category::MixedPacked, "Packed and data"),
        (Category::Hdr, "HDR maps"),
    ] {
        let mut types = pick(&|s| !claimed(s) && s.category() == cat);
        // `Subtype::ALL` has hair last; the picker shows it beside the plain normal.
        if let Some(hair) = types.iter().position(|s| *s == Subtype::HairNormalFlow) {
            types.remove(hair);
            let after = types.iter().position(|s| *s == Subtype::Normal);
            types.insert(after.map_or(0, |i| i + 1), Subtype::HairNormalFlow);
        }
        groups.push((name, types));
    }
    groups.push((OTHER_HEADING, pick(&is_other)));
    groups.retain(|(_, v)| !v.is_empty());
    groups
}

/// The sub-type groups a picker offers under `target` (`engine::policy::offered_for`: `complex_grass` only in a
/// grass context, complex grass design §3.7, Note FC10).
pub fn offered_groups<'a>(
    target: impl Into<crate::model::Mode<'a>>,
    grass: bool,
) -> Vec<(&'static str, Vec<Subtype>)> {
    let mode = target.into();
    let mut groups = subtype_groups(|s| mode.offered(s, grass));
    if !mode.installed.is_empty() {
        groups.push(("Your types", mode.installed.to_vec()));
    }
    groups
}

const ALPHA_POLICIES: [AlphaPolicy; 5] = [
    AlphaPolicy::Remove,
    AlphaPolicy::Cutout,
    AlphaPolicy::Blend,
    AlphaPolicy::CutoutBlend,
    AlphaPolicy::Data,
];

pub fn alpha_options() -> Options {
    ALPHA_POLICIES
        .into_iter()
        .map(|p| (json!(p), alpha_label(p).into()))
        .collect()
}

/// Note FM35: the alpha question as one dropdown, open on `shown` (the resolved type). Picking an entry, the shown one
/// too, is the answer; each entry's hover says what it does. `None` while nothing is picked. `why` is the hover while
/// the dropdown is off. `place` starts the AccessKit name ("Problems alpha type: Cutout"), so the dropdowns of the
/// texture panel (`""`), Problems and Review, which can be on screen together, have distinct names (rule 8.4).
fn alpha_dropdown(
    ui: &mut egui::Ui,
    id: egui::Id,
    shown: AlphaPolicy,
    why: &str,
    place: &str,
) -> Option<AlphaPolicy> {
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(alpha_label(shown))
        .show_ui_036(ui, |ui| {
            for p in ALPHA_POLICIES {
                let r = ui.selectable_label(p == shown, alpha_label(p));
                if r.on_hover_text(alpha_hint(p)).clicked() {
                    picked = Some(p);
                }
            }
        })
        .response;
    let name = match place {
        "" => format!("Alpha type: {}", alpha_label(shown)),
        p => format!("{p} alpha type: {}", alpha_label(shown)),
    };
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, r.enabled(), &name));
    if !why.is_empty() {
        r.on_disabled_hover_text(why);
    }
    picked
}

/// Note HI7: the alpha question, [`alpha_dropdown`] and a Confirm button on one line, in reading order in either
/// layout direction (a Problems row is right to left). Confirm answers with the shown type, as picking it does. Its
/// accessible name is "Confirm alpha" after `place` ("Problems confirm alpha"), so the sub-type's "Confirm" stays unique.
pub fn alpha_question(
    ui: &mut egui::Ui,
    id: egui::Id,
    shown: AlphaPolicy,
    why: &str,
    place: &str,
) -> Option<AlphaPolicy> {
    if ui.layout().prefer_right_to_left() {
        let ok = alpha_confirm(ui, shown, why, place);
        alpha_dropdown(ui, id, shown, why, place).or(ok)
    } else {
        let picked = alpha_dropdown(ui, id, shown, why, place);
        picked.or(alpha_confirm(ui, shown, why, place))
    }
}

/// The Confirm button of an alpha question: answers with `shown`. Its accessible name is "Confirm alpha" after
/// `place` ("Problems confirm alpha"); `why` is its hover while it is off.
fn alpha_confirm(
    ui: &mut egui::Ui,
    shown: AlphaPolicy,
    why: &str,
    place: &str,
) -> Option<AlphaPolicy> {
    let r = ui.button("Confirm");
    let name = match place {
        "" => "Confirm alpha".to_string(),
        p => format!("{p} confirm alpha"),
    };
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), &name));
    let r = r.on_hover_text(format!(
        "Use {} and close this question",
        alpha_label(shown)
    ));
    let r = match why {
        "" => r,
        w => r.on_disabled_hover_text(w),
    };
    r.clicked().then_some(shown)
}

/// Note JI5: the slot row's alpha type, left to right: the dropdown on `shown`, then Confirm while the type is still
/// the engine's proposal (`asked`). Only a current plan can rule out a pick of the shown entry (TW6). The caller sets the dropdown's width (`spacing.combo_width`).
pub fn alpha_choice(
    ui: &mut egui::Ui,
    id: egui::Id,
    shown: AlphaPolicy,
    asked: bool,
    failed: bool,
    why: &str,
    place: &str,
) -> Option<AlphaPolicy> {
    let picked = alpha_dropdown(ui, id, shown, why, place).filter(|p| failed || *p != shown);
    if asked {
        picked.or(alpha_confirm(ui, shown, why, place))
    } else {
        picked
    }
}

/// One line on what an alpha meaning does (Note FB8, review C12): the hover of each entry of the alpha dropdown.
pub fn alpha_hint(policy: AlphaPolicy) -> &'static str {
    match policy {
        AlphaPolicy::Remove => "Drops the alpha channel: the texture is fully solid",
        AlphaPolicy::Cutout => {
            "Alpha cuts holes: pixels over the threshold stay solid, the rest vanish (leaves, fences)"
        }
        AlphaPolicy::Blend => "Alpha fades smoothly: soft see-through edges (glass, hair)",
        AlphaPolicy::CutoutBlend => "Alpha cuts holes and also fades the edges",
        AlphaPolicy::Data => {
            "The alpha is kept as data (a mask or a height): it is written as it is, not as see-through"
        }
    }
}

/// The Resize row's values, which the set editor's Size combo lists too (Note NZ4).
pub(super) const RESIZE_OPTIONS: [(ResizeMode, &str); 4] = [
    (ResizeMode::None, "None"),
    (ResizeMode::Half, "Half"),
    (ResizeMode::Quarter, "Quarter"),
    (ResizeMode::Eighth, "Eighth"),
];

/// The types the target has, under their headings, and `current` whatever the target.
pub(super) fn type_options(target: crate::model::Mode<'_>, current: Option<Subtype>) -> Options {
    let mut groups = subtype_groups(|s| Some(s) == current || target.offered(s, false));
    if !target.installed.is_empty() {
        groups.push(("Your types", target.installed.to_vec()));
    }
    groups
        .into_iter()
        .flat_map(|(heading, members)| {
            std::iter::once((Value::Null, heading.to_string()))
                .chain(members.into_iter().map(|s| (json!(s), subtype_label(s))))
        })
        .collect()
}

/// Options for the fields that pick from a list; `None` for the checkboxes and the slider.
pub(crate) fn options_of(field: &str, target: Target, p: &Profile) -> Option<Options> {
    picker_options(field, target, p).map(Cow::into_owned)
}

pub(super) fn picker_options<'a>(
    field: &str,
    target: impl Into<crate::model::Mode<'a>>,
    p: &Profile,
) -> Option<Cow<'static, [(Value, String)]>> {
    let target = target.into();
    if let Some(options) = effort_options(field, p) {
        return Some(Cow::Borrowed(options));
    }
    if field == VARIANCE_BAKE {
        return Some(Cow::Borrowed(&SWITCH_OPTIONS[..]));
    }
    Some(Cow::Owned(match field {
        "subtype" => type_options(target, Some(p.subtype)),
        // Note IA2: named by the baker; the change it makes is in brackets.
        crate::model::fields::MSN_SOURCE => vec![
            opt(json!("skyrim"), "Skyrim MSN (no change)"),
            opt(json!("swap_gb"), "Blender object-space (swap G and B)"),
            opt(
                json!("invert_b"),
                "Marmoset right-handed or Substance (invert B)",
            ),
            opt(json!("invert_gb"), "Marmoset left-handed (invert G and B)"),
        ],
        f if f == GREEN_FIELD.0 => vec![
            opt(json!(GreenConvention::Directx), "DirectX"),
            opt(
                json!(GreenConvention::Opengl),
                if p.subtype.is_custom() {
                    "OpenGL (flip normal Y)"
                } else {
                    "OpenGL (flip green)"
                },
            ),
        ],
        "color.content" => vec![
            opt(json!("srgb"), "sRGB-encoded colour"),
            opt(json!("linear"), "Linear data"),
        ],
        // The tags the engine allows with the current format, and the current one marked when it is not allowed.
        "color.tag" => {
            let cur = requested_pair(p);
            let allowed = crate::model::format_rule::allowed(p.subtype, target);
            let stray = (!allowed.contains(&cur)).then_some(cur);
            allowed
                .into_iter()
                .chain(stray)
                .filter(|(f, _)| *f == cur.0)
                .filter_map(|(f, t)| {
                    let name = match t {
                        ColorTag::Srgb => "_SRGB",
                        ColorTag::Unorm => UNORM_LABEL,
                        ColorTag::NotApplicable => return None,
                    };
                    let mark = if stray == Some((f, t)) { NOT_VALID } else { "" };
                    Some((json!(t), format!("{name}{mark}")))
                })
                .collect()
        }
        "alpha.policy" => alpha_options(),
        "alpha.compare" => vec![
            opt(json!("gt"), "Greater than"),
            opt(json!("ge"), "Greater than or equal"),
        ],
        "mips.levels" => {
            let mut v = vec![
                opt(json!("full"), "Full chain"),
                opt(json!("none"), "None (base level only)"),
            ];
            v.extend((2..=MAX_LEVELS).map(|n| (json!(n), format!("{n} levels"))));
            v
        }
        "mips.normal_base" => vec![
            opt(json!("renormalize"), UNIT_BASE_LABEL),
            opt(json!("keep"), "Keep as authored"),
        ],
        "mips.edge" => vec![opt(json!("wrap"), "Wrap"), opt(json!("clamp"), "Clamp")],
        "resize" => RESIZE_OPTIONS
            .into_iter()
            .map(|(mode, name)| opt(json!(mode), name))
            .collect(),
        // Note FM44: own size, or a texture-set slot by the set editor's name for it (PBR names for a PBR map).
        "resize_relative_to" => {
            let pbr = target.base == Target::Cs && p.subtype.is_pbr_map();
            // A profile does not know its set's shader, so slot 3 names both its maps.
            let names = pbr.then_some(crate::model::sets::SlotNames::PbrUnpicked);
            std::iter::once(opt(json!("self"), "Own size"))
                .chain((1..=8u8).map(|n| {
                    let name = crate::model::sets::slot_name(names, n);
                    (json!(format!("slot{n}")), format!("Slot {n} · {name}"))
                }))
                .collect()
        }
        // A hand-written floor outside the list (300) is listed too, so the combo reads "300 px".
        "resize_floor" => {
            let mut v = vec![64, 128, 256, 512, 1024, 2048];
            if !v.contains(&p.resize_floor) {
                v.push(p.resize_floor);
                v.sort_unstable();
            }
            v.into_iter()
                .map(|n| (json!(n), format!("{n} px")))
                .collect()
        }
        "mips.coverage" => vec![
            opt(json!("auto"), "Auto"),
            opt(json!("on"), "On"),
            opt(json!("off"), "Off"),
        ],
        // A (format, tag) pair, so a pick never leaves a tag the format cannot take; applied with `set_format`.
        // Note HI11: the name alone; the tag is the DDS tag row's.
        "format" => format_choices(target.base, p)
            .into_iter()
            .map(|(e, label)| (json!(e), label))
            .collect(),
        "encoder.rdo" => RDO_OPTIONS.clone(),
        "header" => HEADER_OPTIONS
            .iter()
            .map(|(v, l)| opt(json!(v), l))
            .collect(),
        "mips.filter" => FILTER_OPTIONS
            .iter()
            .map(|(m, l)| opt(json!(m), l))
            .collect(),
        // Cubemap (Note DT7). Auto is the unset layout, "none" the unset style.
        "cubemap.layout" => std::iter::once(opt(json!("auto"), "Auto"))
            // Faces is detected from a six-file set, never chosen.
            .chain(
                PICKABLE_LAYOUTS
                    .iter()
                    .map(|(l, label)| opt(json!(l), label)),
            )
            .collect(),
        "cubemap.style" => vec![
            opt(json!("none"), "None"),
            opt(json!(CubeStyle::VanillaMetal), "Vanilla metal"),
            opt(json!(CubeStyle::Room), "Room"),
            opt(json!(CubeStyle::Eye), "Eye"),
            opt(json!(CubeStyle::Hd), "HD"),
        ],
        "cubemap.face_size" => std::iter::once(opt(json!("auto"), "Auto"))
            .chain((2..=12).map(|n| (json!(1u32 << n), format!("{} px", 1u32 << n))))
            .collect(),
        "cubemap.face_rotate" => [0, 90, 180, 270]
            .map(|d| (json!(d), format!("{d}°")))
            .to_vec(),
        "cubemap.face_flip" => vec![
            opt(json!(FaceFlip::None), "No flip"),
            opt(json!(FaceFlip::H), "Flip H"),
            opt(json!(FaceFlip::V), "Flip V"),
        ],
        _ => return None,
    }))
}

/// The summary label for a known value, including hidden Effort values. Other fields may build their whole picker
/// list, so callers use this only when the summary cache's inputs change.
pub(crate) fn option_label(
    field: &str,
    target: Target,
    p: &Profile,
    value: &Value,
) -> Option<String> {
    if let Some((_, label)) = value.as_str().and_then(|id| effort_choice(field, id)) {
        return Some(label.to_owned());
    }
    picker_options(field, target, p)?
        .iter()
        .find(|(v, _)| v == value)
        .map(|(_, label)| label.clone())
}

static EFFORT_OPTIONS: std::sync::LazyLock<Options> = std::sync::LazyLock::new(|| {
    BC3_CHOICES
        .iter()
        .map(|&(id, _, _)| opt(Value::from(id), effort_choice(BC3_SEARCH, id).unwrap().1))
        .collect()
});

pub(super) fn effort_value(field: &str, p: &Profile) -> &'static Value {
    static ULTRAFAST: std::sync::LazyLock<Value> =
        std::sync::LazyLock::new(|| Value::from("ultrafast"));
    static CUSTOM: std::sync::LazyLock<Value> =
        std::sync::LazyLock::new(|| Value::from(BC3_CUSTOM));
    match crate::model::fields::effort_id(field, p) {
        "ultrafast" => &ULTRAFAST,
        "fast" => &EFFORT_OPTIONS[0].0,
        "default" => &EFFORT_OPTIONS[1].0,
        "max" => &EFFORT_OPTIONS[2].0,
        BC3_CUSTOM => &CUSTOM,
        _ => unreachable!("an effort choice"),
    }
}

fn effort_options(field: &str, p: &Profile) -> Option<&'static [(Value, String)]> {
    static CUSTOM: std::sync::LazyLock<[Options; 3]> = std::sync::LazyLock::new(|| {
        [("fast", "default"), ("fast", "max"), ("default", "fast")].map(|(bc1, radius)| {
            let mut options = EFFORT_OPTIONS.clone();
            options.push((Value::from(BC3_CUSTOM), bc3_custom_label(bc1, radius)));
            options
        })
    });
    Some(match field {
        "encoder.effort" | "encoder.bc45_search_radius" => &EFFORT_OPTIONS[..],
        "encoder.bc1_search" => &EFFORT_OPTIONS[..2],
        BC3_SEARCH => match bc3_pair(p) {
            ("fast", "default") => &CUSTOM[0],
            ("fast", "max") => &CUSTOM[1],
            ("default", "fast") => &CUSTOM[2],
            _ => &EFFORT_OPTIONS[..],
        },
        _ => return None,
    })
}

static RDO_OPTIONS: std::sync::LazyLock<Options> = std::sync::LazyLock::new(|| {
    crate::model::fields::RDO_LEVELS
        .into_iter()
        .map(|(_, id, label)| (Value::from(id), label.to_owned()))
        .collect()
});

static SWITCH_OPTIONS: std::sync::LazyLock<Options> =
    std::sync::LazyLock::new(|| vec![opt(json!(true), "On"), opt(json!(false), "Off")]);

/// Note JI4: the hover of the BC3 Effort row's read-only entry for a pair no choice names.
const CUSTOM_HOVER: &str =
    "Mixed values from a preset or [files]; pick Fast, Default or Max to set both";

/// The layouts a user can pick, in display order. `Faces` (a six-file set) is not chosen but detected.
const PICKABLE_LAYOUTS: [(CubeLayout, &str); 4] = [
    (CubeLayout::Hcross, "Horizontal cross"),
    (CubeLayout::Vcross, "Vertical cross"),
    (CubeLayout::Hstrip, "Horizontal strip"),
    (CubeLayout::Vstrip, "Vertical strip"),
];

fn display_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A combo over `options`; the new value when one is picked.
pub(super) fn combo(
    ui: &mut egui::Ui,
    id: egui::Id,
    current: &Value,
    options: &[(Value, String)],
    mixed: bool,
) -> (Option<Value>, egui::Response) {
    combo_for("", ui, id, current, options, mixed)
}

/// [`combo`] for `field`: the Alpha field's five options carry `alpha_hint` as their hover (Note FB8, review C12).
pub(super) fn combo_for(
    field: &str,
    ui: &mut egui::Ui,
    id: egui::Id,
    current: &Value,
    options: &[(Value, String)],
    mixed: bool,
) -> (Option<Value>, egui::Response) {
    let shown = mixed.then(|| egui::RichText::new("— mixed").weak());
    combo_locked(field, ui, id, current, options, shown, |_| {
        OptionExtra::default()
    })
}

/// An entry of an open Format list: `bpp` (`fields::bpp`) at its right edge, weak unless it is the selected one, and in
/// its accessible name. Every such list is drawn lowest `bpp` first (Note PA3), by a stable sort where it is drawn: a
/// list's own order chooses formats (`format_rule::pair_for`, `best`).
pub(super) fn format_button<'a>(
    selected: bool,
    label: impl Into<egui::WidgetText>,
    bpp: usize,
) -> egui::Button<'a> {
    let b = egui::Button::selectable(selected, label);
    let bpp = format!("{bpp} bpp");
    // Weak text is unreadable on the selection colour.
    if selected {
        b.right_text(bpp)
    } else {
        b.shortcut_text(bpp)
    }
}

/// A list option: with its bits per pixel for a format, plain otherwise.
fn option_button<'a>(
    selected: bool,
    label: impl Into<egui::WidgetText>,
    bpp: Option<usize>,
) -> egui::Button<'a> {
    match bpp {
        Some(bpp) => format_button(selected, label, bpp),
        None => egui::Button::selectable(selected, label),
    }
}

/// What an open list adds to one option: the reason it is off (Note NC5: the texture panel's Format row), and a format's
/// bits per pixel (Note NZ7), which order the list.
#[derive(Default)]
pub(super) struct OptionExtra {
    pub off: Option<String>,
    pub bpp: Option<usize>,
}

/// [`combo_for`] with an `OptionExtra` per option: one that is off is drawn disabled with its reason on hover. `extra`
/// runs only while the list is open, once per option.
pub(super) fn combo_locked(
    field: &str,
    ui: &mut egui::Ui,
    id: egui::Id,
    current: &Value,
    options: &[(Value, String)],
    shown: Option<egui::RichText>,
    extra: impl Fn(&Value) -> OptionExtra,
) -> (Option<Value>, egui::Response) {
    // Note FB4: "— mixed" and "— not set" (no value, nothing to mix) are drawn weak, never the word `null`.
    let shown = shown.unwrap_or_else(|| {
        if current.is_null() {
            // A null option is a group heading, so a null value never matches one.
            egui::RichText::new("— not set").weak()
        } else if let Some((_, label)) = current.as_str().and_then(|id| effort_choice(field, id)) {
            egui::RichText::new(label)
        } else {
            match options.iter().find(|(v, _)| v == current) {
                // Rule 3.5: "Slot 8 · Back-light / specular" held its panel ~90 px past its edge, so the closed combo
                // shows "Slot 8"; the list and the hover keep the slot's name.
                Some((_, l)) if field == "resize_relative_to" => {
                    egui::RichText::new(l.split(" · ").next().unwrap_or(l))
                }
                Some((_, l)) => egui::RichText::new(l),
                None => egui::RichText::new(display_value(current)),
            }
        }
    });
    // Rule 3.4: the BC3 row's Custom entry is longer than the combo, and "OpenGL (flip green)" than a narrow centre's, so
    // the closed combo shows it whole on hover.
    let custom = field == BC3_SEARCH && current.as_str() == Some(BC3_CUSTOM);
    let full = (field == "resize_relative_to" || field == GREEN_FIELD.0 || custom)
        .then(|| options.iter().find(|(v, _)| v == current))
        .flatten()
        .map(|(_, l)| l.as_str());
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .show_ui_036(ui, |ui| {
            let mut row = |(v, label): &(Value, String), OptionExtra { off, bpp }: OptionExtra| {
                let button = |on: bool| option_button(on, label, bpp);
                // A null value is a non-selectable group heading.
                if v.is_null() {
                    ui.label(egui::RichText::new(label).weak());
                } else if field == BC3_SEARCH && v.as_str() == Some(BC3_CUSTOM) {
                    // Note JI4: the mixed pair is shown, never picked.
                    ui.add_enabled(false, egui::Button::selectable(v == current, label))
                        .on_disabled_hover_text(CUSTOM_HOVER);
                } else if let Some(why) = off {
                    ui.add_enabled(false, button(v == current))
                        .on_disabled_hover_text(why);
                } else {
                    let mut r = ui.add(button(v == current));
                    if field == "alpha.policy" {
                        if let Ok(p) = serde_json::from_value::<AlphaPolicy>(v.clone()) {
                            r = r.on_hover_text(alpha_hint(p));
                        }
                    } else if field == "subtype" {
                        if let Ok(st) = serde_json::from_value::<Subtype>(v.clone()) {
                            r = r.on_hover_ui(|ui| {
                                ui.label(type_hover(st));
                            });
                        }
                    } else if field == "color.tag" && *v == json!(ColorTag::Unorm) {
                        r = r.on_hover_text(UNORM_HOVER);
                    }
                    if r.clicked() {
                        picked = Some(v.clone());
                    }
                }
            };
            if field == "format" {
                let mut rows: Vec<_> = options.iter().map(|o| (o, extra(&o.0))).collect();
                rows.sort_by_key(|(_, x)| x.bpp);
                rows.into_iter().for_each(|(o, x)| row(o, x));
            } else {
                options.iter().for_each(|o| row(o, extra(&o.0)));
            }
        })
        .response;
    let r = match full {
        Some(l) => r.on_hover_ui(|ui| {
            ui.label(l);
        }),
        None => r,
    };
    // Note RJ18: a green direction that is only assumed can be picked as the user's own answer. Note SG: a shown format
    // may be automatic or inherited, and picking it stores it (an equal write is no edit).
    let picked = picked.filter(|v| v != current || field == GREEN_FIELD.0 || field == "format");
    (picked, r)
}

/// A slider keeps its value locally while it is dragged and commits on release: every commit is a full re-plan.
/// `committed` marks a value already sent, shown until the new plan lands.
#[derive(Clone, Copy)]
struct Pending {
    value: u32,
    committed: bool,
}

/// A slider over `range` that returns a value only when the drag ends (or a click or key press settles it), and a typed
/// one when its box is left (Esc keeps the old).
/// `id` keeps the in-progress value between frames; `name` is the accessible name.
pub fn commit_slider(
    ui: &mut egui::Ui,
    model_busy: bool,
    id: egui::Id,
    current: u32,
    range: std::ops::RangeInclusive<u32>,
    name: &str,
    mixed: bool,
) -> (Option<u32>, egui::Response) {
    let mut pending: Option<Pending> = ui.data(|d| d.get_temp(id));
    if let Some(p) = pending {
        if (!mixed && p.value == current) || (p.committed && !model_busy) {
            pending = None;
        }
    }
    let mut value = pending.map_or(current, |p| p.value);
    // Typing `current` over "mixed" is no change to egui, and still a value for every row.
    let typed = std::cell::Cell::new(false);
    // A mixed value shows as text until the user gives one.
    let unset = mixed && pending.is_none();
    let mut slider = egui::Slider::new(&mut value, range)
        .update_while_editing(false)
        .custom_parser(|s| {
            // `12 8` over "mixed" is two numbers, not 128 for every selected texture.
            if mixed && s.trim().contains(char::is_whitespace) {
                return None;
            }
            let v = super::number_input::parse_number(s);
            typed.set(unset && v.is_some());
            v
        });
    if unset {
        slider = slider.custom_formatter(|_, _| "— mixed".to_string());
    }
    let r = ui.add(slider);
    r.widget_info(|| egui::WidgetInfo::slider(r.enabled(), f64::from(value), name));
    if super::number_input::left_by_esc(ui, id, &r) {
        pending = pending.filter(|p| p.committed);
    } else if r.changed() || typed.get() {
        if typed.get() {
            super::number_input::text_done(ui, id);
        }
        pending = Some(Pending {
            value,
            committed: false,
        });
    }
    let released = r.drag_stopped()
        || r.lost_focus()
        || r.clicked()
        || (r.changed() && !r.dragged() && !r.is_pointer_button_down_on());
    let mut out = None;
    if released {
        if let Some(Pending {
            value,
            committed: false,
        }) = pending
        {
            if mixed || value != current {
                out = Some(value);
                pending = Some(Pending {
                    value,
                    committed: true,
                });
            }
        }
    }
    ui.data_mut(|d| match pending {
        Some(p) => {
            d.insert_temp(id, p);
        }
        None => {
            d.remove::<Pending>(id);
        }
    });
    (out, r)
}

fn threshold(
    ui: &mut egui::Ui,
    model_busy: bool,
    key: &str,
    current: u8,
    mixed: bool,
) -> (Option<Value>, egui::Response) {
    let id = egui::Id::unique(("threshold", key));
    let (out, r) = commit_slider(
        ui,
        model_busy,
        id,
        u32::from(current),
        u32::from(*ALPHA_THRESHOLD.start())..=u32::from(*ALPHA_THRESHOLD.end()),
        THRESHOLD_NAME,
        mixed,
    );
    (out.map(|v| json!(v)), r)
}

/// The Bake limit's number box (Note PS4). It has no egui range and writes its number in full: on blur egui parses the
/// box's own text again and clamps it to the range, so either a range or a rounded text would rewrite a value nobody
/// edited. An edit is brought into the engine's (0, 1] here instead.
fn bake_limit(
    ui: &mut egui::Ui,
    busy: bool,
    id: egui::Id,
    f: &FieldView,
    mixed: bool,
) -> (Option<Value>, egui::Response) {
    // What a row without one value stands on. It has to differ from every number a user can give, 0 included, or that
    // edit is no change to egui and is lost; a drag and the arrow keys still start at 0.
    const NONE: f64 = -f64::MIN_POSITIVE;
    let current = f.value.as_f64().filter(|_| !mixed).unwrap_or(NONE);
    let unset = if mixed { "— mixed" } else { "— not set" };
    let (out, r) = super::number_input::held(ui, id, current, busy, true, |ui, v| {
        let came_in = *v;
        let r = ui.add(
            egui::DragValue::new(v)
                .speed(0.005)
                .update_while_editing(false)
                .custom_formatter(move |x, _| {
                    if x == NONE {
                        unset.to_string()
                    } else {
                        x.to_string()
                    }
                }),
        );
        if r.changed() {
            *v = if !v.is_finite() {
                came_in
            } else if *v > 1.0 {
                1.0
            } else if *v <= 0.0 {
                0.001
            } else {
                *v
            };
        }
        r
    });
    (out.map(|v| json!(v)), r)
}

/// The threshold slider's own name: it says more than its row's "Threshold" label.
const THRESHOLD_NAME: &str = "Alpha threshold";

/// E28: an [`editor`] linked to its row's label with `labelled_by`, which in egui 0.37 clears the control's own name
/// (`response.rs:1065-1071`; 0.36.2 kept it, and a screen reader reads a control's own name first). Call it after the
/// link: it names again the one editor whose own name says more than the label, the threshold slider, as 0.36.2
/// announced it. Every other editor's own name is the label's words (a tick box, BC7 weighting) or nothing (a combo,
/// whose text is its value), so the label names it.
pub(super) fn own_name_after_link(r: egui::Response, field: &str) -> egui::Response {
    match field {
        "alpha.threshold" => super::name_input(r, THRESHOLD_NAME),
        _ => r,
    }
}

/// A weighting dropdown, BC7's (DECISIONS Note CP) or BC1/BC3's (Note NF4), for the texture panel and the preset
/// editor: every option of the row `f.field` with one line of hover text, each disabled with its reason where
/// `weighting_option_lock` gives one for `p`. Named `f.label` for a screen reader.
pub(super) fn weighting_combo(
    ui: &mut egui::Ui,
    id: egui::Id,
    target: Target,
    p: &Profile,
    f: &FieldView,
    mixed: bool,
) -> (Option<Value>, egui::Response) {
    let options = weighting_options(f.field);
    let current = f.value.as_str().unwrap_or("linear");
    let shown = if mixed {
        "— mixed"
    } else {
        options
            .iter()
            .find(|o| o.0 == current)
            .map_or(current, |o| o.1)
    };
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .show_ui_036(ui, |ui| {
            for &(v, label, hover) in options {
                let lock = weighting_option_lock(target, p, v);
                let r = ui.add_enabled(
                    lock.is_none(),
                    egui::Button::selectable(!mixed && v == current, label),
                );
                match lock {
                    Some(why) => {
                        // PERCEPTUAL_HOVER, a tick's hover too, ends without a full stop.
                        let stop = if hover.ends_with('.') { "" } else { "." };
                        r.on_disabled_hover_text(format!("{hover}{stop} Not here: {why}."));
                    }
                    None => {
                        if r.on_hover_text(hover).clicked() && (mixed || v != current) {
                            picked = Some(json!(v));
                        }
                    }
                }
            }
        })
        .response;
    // M4: named for a screen reader, with the shown option as its value.
    r.widget_info(|| {
        let mut i = egui::WidgetInfo::labeled(egui::Role::ComboBox, r.enabled(), f.label);
        i.current_text_value = Some(shown.to_string());
        i
    });
    (picked, r)
}

/// Note NS9: the hover text of one entry of the mixed Effort row, by rung.
pub(super) type RungHover<'a> = Option<&'a dyn Fn(&str) -> String>;

/// Shown on an entry no selected texture can take.
pub(super) const NO_REACH_HOVER: &str = "None of the selected textures can take this";

/// E14: the bulk combo of a value-dependent row (filter, BC7 weighting, Format, DDS tag). Each entry reads "{option}
/// ({k} of {total})" and is enabled when a write of it reaches some texture (`BulkField::option_reach`); a pick
/// dispatches when it differs from the row's one value (a mixed row has none). The closed combo shows the bare option.
pub(super) fn reach_combo(
    ui: &mut egui::Ui,
    id: egui::Id,
    field: &str,
    current: &Value,
    reach: &[(String, Value, usize)],
    total: usize,
    (mixed, busy, rung_hover): (bool, bool, RungHover),
) -> (Option<Value>, egui::Response) {
    use crate::model::fields::{bpp, format_name};
    use serde::Deserialize as _;
    let shown = if mixed {
        egui::RichText::new("— mixed").weak()
    } else if current.is_null() {
        egui::RichText::new("— not set").weak()
    } else {
        match reach.iter().find(|(_, v, _)| v == current) {
            Some((l, _, _)) => egui::RichText::new(l),
            // Note NS11: the list leaves out a current format the types do not allow.
            None => egui::RichText::new(
                (field == "format")
                    .then(|| Format::deserialize(current).ok())
                    .flatten()
                    .map_or_else(|| display_value(current), |f| format_name(f).to_string()),
            ),
        }
    };
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .show_ui_036(ui, |ui| {
            let mut row = |(label, v, k): &(String, Value, usize), bpp: Option<usize>| {
                let on = *k > 0 && !busy;
                let text = format!("{label} ({k} of {total})");
                let selected = !mixed && v == current;
                let r = ui.add_enabled(on, option_button(selected, text, bpp));
                let hover = if is_weighting(field) {
                    weighting_options(field)
                        .iter()
                        .find(|o| v.as_str() == Some(o.0))
                        .map(|o| o.2)
                } else if field == "color.tag" && *v == json!(ColorTag::Unorm) {
                    Some(UNORM_HOVER)
                } else {
                    None
                };
                // Note NS9: the mixed Effort row's hover is built from the plan when it is shown.
                if let (Some(f), true) = (rung_hover, on || *k == 0) {
                    let rung = v.as_str().unwrap_or_default();
                    let r = r
                        .on_hover_ui(|ui| {
                            ui.label(f(rung));
                        })
                        .on_disabled_hover_ui(|ui| {
                            ui.label(f(rung));
                        });
                    if on && r.clicked() && v != current {
                        picked = Some(v.clone());
                    }
                    return;
                }
                // An entry that reaches nothing stays off after the plan too, so waiting is no reason for it.
                // Note SG: a shown format may be automatic, so picking it stores it.
                let r = match (on, hover) {
                    (false, _) if *k == 0 => r.on_disabled_hover_text(NO_REACH_HOVER),
                    (false, _) => r.on_disabled_hover_text("Wait for the plan to finish"),
                    (true, Some(h)) => r.on_hover_text(h),
                    (true, None) => r,
                };
                if on && r.clicked() && (v != current || field == "format") {
                    picked = Some(v.clone());
                }
            };
            if field == "format" {
                let bits = |v| Format::deserialize(v).ok().map(|f| bpp(f, None));
                let mut rows: Vec<_> = reach.iter().map(|r| (r, bits(&r.1))).collect();
                rows.sort_by_key(|r| r.1);
                rows.into_iter().for_each(|(r, b)| row(r, b));
            } else {
                reach.iter().for_each(|r| row(r, None));
            }
        })
        .response;
    (picked, r)
}

/// The checkbox fields, each with its hover (`None` inside: a row with no hover); `None` for any other field.
fn checkbox_hover(field: &str) -> Option<Option<&'static str>> {
    Some(match field {
        // The bulk editor's job is just one texture. The panel supplies the applicable help after linking.
        "alpha.keep_hidden_color" => None,
        "alpha.parallax" => Some(PARALLAX_HOVER),
        "encoder.bc1_alpha" => Some(BC1_ALPHA_HOVER),
        "alpha.exr_straight" => Some(EXR_STRAIGHT_HOVER),
        // Task 6g: the Channel guard row's fields, as the bulk panel's rows draw them.
        "alpha.exact_opaque" => Some(GUARD_A_HOVER),
        "encoder.channel_guard.r" | "encoder.channel_guard.g" | "encoder.channel_guard.b" => {
            Some(GUARD_RGB_HOVER)
        }
        _ => return None,
    })
}

pub(super) fn editor(
    ui: &mut egui::Ui,
    key: &str,
    target: crate::model::Mode<'_>,
    job: &ResolvedJob,
    busy: bool,
    f: &FieldView,
    mixed: bool,
) -> (Option<Value>, egui::Response) {
    match f.field {
        "alpha.threshold" => {
            let cur = f.value.as_u64().unwrap_or(128).clamp(
                u64::from(*ALPHA_THRESHOLD.start()),
                u64::from(*ALPHA_THRESHOLD.end()),
            ) as u8;
            threshold(ui, busy, key, cur, mixed)
        }
        BAKE_LIMIT => bake_limit(ui, busy, egui::Id::unique((key, f.field)), f, mixed),
        field @ "encoder.rdo" => combo_for(
            field,
            ui,
            egui::Id::unique((key, field)),
            &f.value,
            &RDO_OPTIONS,
            mixed,
        ),
        field if is_weighting(field) => {
            let id = egui::Id::unique((key, field));
            weighting_combo(ui, id, target.base, &job.profile, f, mixed)
        }
        field if let Some(hover) = checkbox_hover(field) => {
            let mut b = f.value.as_bool().unwrap_or(false);
            let mut r = ui.add(egui::Checkbox::new(&mut b, "").indeterminate(mixed));
            if let Some(h) = hover {
                r = r.on_hover_text(h);
            }
            // The box has no text of its own, so it takes the row's label as its AccessKit name (FM42, Note HP M1).
            r.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::CheckBox, r.enabled(), b, f.label)
            });
            (r.changed().then(|| json!(b)), r)
        }
        field => {
            // The bulk panel's `job` is one of the selected textures: its type is listed only as the row's own value.
            let options = if field == "subtype" {
                Cow::Owned(type_options(
                    target,
                    serde_json::from_value(f.value.clone()).ok(),
                ))
            } else {
                picker_options(field, target, &job.profile).unwrap_or_default()
            };
            let format;
            let current = if field == "format" {
                format = json!(requested_pair(&job.profile));
                &format
            } else {
                &f.value
            };
            combo_for(
                field,
                ui,
                egui::Id::unique((key, field)),
                current,
                &options,
                mixed,
            )
        }
    }
}

/// Note NC5: the texture panel's Format combo, `editor`'s with each format the source cannot take
/// (`format_option_lock`, FMT-BC6H-SOURCE) disabled and its reason on hover. The Presets editor's Format row stays
/// file-independent: it draws `combo_for`.
fn format_editor(ui: &mut egui::Ui, cx: &Ctx, f: &FieldView) -> (Option<Value>, egui::Response) {
    use serde::Deserialize as _;
    let p = &cx.job.profile;
    let retypes = cx.retype != Retype::No;
    let (source, alpha) = (cx.facts.as_ref().map(|x| &x.0), cx.facts.map(|x| x.1));
    let options: Options = texture_format_choices(cx.target, cx.job, cx.analysis, source, retypes)
        .into_iter()
        .map(|(e, label)| (json!(e), label))
        .collect();
    let current = json!(requested_pair(p));
    let invalid = options
        .iter()
        .any(|(v, label)| v == &current && label.ends_with(NOT_VALID));
    let marked = p.stores_bc3_colour_as_bc1();
    let shown = marked.then(|| egui::RichText::new(BC3_STORAGE_LABEL));
    let extra = |v: &Value| {
        let Ok(pick) = Format::deserialize(&v[0]) else {
            return OptionExtra::default();
        };
        OptionExtra {
            off: format_option_lock(cx.target.base, p.subtype, source, alpha, pick)
                .or_else(|| landscape_bc1_lock(cx.job, cx.analysis, pick).map(String::from))
                .or_else(|| cx.retype.off(pick).map(String::from))
                .or_else(|| (invalid && v == &current).then(|| NOT_VALID.trim().to_owned())),
            bpp: Some(crate::model::fields::bpp(pick, Some(p))),
        }
    };
    let id = egui::Id::unique((cx.key, f.field));
    let (picked, response) = combo_locked(f.field, ui, id, &current, &options, shown, extra);
    let response = if marked {
        response.on_hover_text("BC3 is set. Alpha is removed, so this texture is stored as BC1.")
    } else {
        response
    };
    (picked, response)
}

/// The texture panel's DDS header combo: `editor`'s, with Legacy off on a packed normal whose format has none (Note PP).
fn header_editor(ui: &mut egui::Ui, cx: &Ctx, f: &FieldView) -> (Option<Value>, egui::Response) {
    let options = picker_options(f.field, cx.target, &cx.job.profile).unwrap_or_default();
    let extra = |v: &Value| OptionExtra {
        off: if cx.target.legacy_only() && v == "dx10" {
            Some("This mode needs a legacy header. Choose Auto.".into())
        } else {
            packed_header_lock(cx.job, v).map(String::from)
        },
        bpp: None,
    };
    let id = egui::Id::unique((cx.key, f.field));
    combo_locked(f.field, ui, id, &f.value, &options, None, extra)
}

/// Everything a group's rows need besides the group name.
pub struct Ctx<'a> {
    pub key: &'a str,
    /// `model.folder_epoch`: state kept per texture key does not carry into another folder.
    pub epoch: u64,
    pub job: &'a ResolvedJob,
    pub target: crate::model::Mode<'a>,
    pub busy: bool,
    /// Note HI1, HI17: off (the texture panel in the centre and in the 3D settings window), the rows stand in a
    /// `LABEL_W` label column and a `CONTROL_W` control column; on in the strip.
    pub compact: bool,
    /// Note HI14: the alpha question is open, so `job` holds the proposal (display only) and the Alpha row says so.
    pub alpha_asked: bool,
    /// Why the rows' edits are off, shown on their disabled hover: `sdc.toml` is read-only, or (the texture panel,
    /// `AppModel::fix_off`, Note FK) a plan is in flight.
    pub edit_off: Option<String>,
    /// The item's warnings (the Compression group shows the HDR reason).
    pub warnings: &'a [Warning],
    /// Where this panel is drawn; `compact` is `surface == Surface::Strip`.
    pub surface: Surface,
    /// `model.settings.texture_groups`, read by `panel_groups::is_open_in`.
    pub groups: &'a BTreeMap<String, bool>,
    /// Groups opened for a problem or a Go to, until the user's click (`model.panel_forced`, for the selected item).
    pub forced: &'a BTreeSet<PanelGroup>,
    /// Groups that hold a field one of this texture's problems points at: each header's dot (`texture_problems`).
    /// and the worst level of each (`panel_groups::problem_levels`).
    pub problem_groups: &'a BTreeMap<PanelGroup, Level>,
    /// The header summaries and marks, built with `views` (`panel_cache`).
    pub summaries: &'a [(PanelGroup, GroupSummary)],
    /// A Go to waiting for a row of this texture: only the centre holds one, so the window and the strip never take
    /// the focus (`model.nav.reveal_field`).
    pub reveal: Option<&'a RevealField>,
    /// Note NC5: the item's source facts and alpha content, which the Format row's BC6H lock reads; `None` until a
    /// plan has read the source.
    pub facts: Option<(engine::image::SourceInfo, engine::presets::AlphaContent)>,
    /// The item's analysis, which the Format row's offer reads (Note NZ).
    pub analysis: Option<&'a engine::analyse::Analysis>,
    /// What a two-channel pick in the Format row does (Note NZ1).
    pub retype: Retype,
    /// The output's level count, as the size line shows it; `None` in the strip and while the size is not known.
    pub mips: Option<u32>,
    /// Note RJ16: why the size floor keeps this texture's Resize from doing anything.
    pub floor_stop: Option<&'a str>,
    /// Why an acknowledgement has no table to go to (`AppModel::ack_off`).
    pub ack_off: Option<&'static str>,
}

/// What a field row asks of the model.
pub enum RowEdit {
    Set(Value),
    /// Use the inherited value again.
    Clear,
}

/// A row's label cell (Note HI1): with `aligned`, exactly the label column's width (`LABEL_W` where the row fits) and
/// cut short with the whole text on hover (rule 3.4); otherwise a plain label. With `help` (Note HI9), a `?` ends the
/// cell and the label shows the same help on hover.
pub(super) fn field_label(
    ui: &mut egui::Ui,
    aligned: bool,
    label: &str,
    help: Option<&str>,
) -> egui::Response {
    if !aligned {
        let Some(t) = help else {
            return ui.label(label);
        };
        return ui
            .horizontal(|ui| {
                let l = ui.label(label);
                help_mark(ui, label, t);
                help_hover(l, t)
            })
            .inner;
    }
    let w = column_widths(ui).0;
    label_slot(ui, w, label, help)
}

/// An exactly `w` wide label cell, cut short; with `help`, a `?` right-aligned at its end (Note HI9).
fn label_slot(ui: &mut egui::Ui, w: f32, label: &str, help: Option<&str>) -> egui::Response {
    control_slot(ui, w, |ui| match help {
        None => ui.add(egui::Label::new(label).truncate()),
        Some(t) => {
            let (l, _) = egui::Sides::new().shrink_left().truncate().show(
                ui,
                |ui| ui.add(egui::Label::new(label).truncate()),
                |ui| help_mark(ui, label, t),
            );
            help_hover(l, t)
        }
    })
}

/// `t` on hover, also while the row is off (`edit_off`, a lock): a disabled widget shows only its disabled hover.
fn help_hover(r: egui::Response, t: &str) -> egui::Response {
    r.on_hover_text(t).on_disabled_hover_text(t)
}

/// A weak `?` in a small ring that shows `text` on hover (Note HI9), named "Help: {name}" for a screen reader.
pub(super) fn help_mark(ui: &mut egui::Ui, name: &str, text: &str) -> egui::Response {
    const D: f32 = 14.0;
    let (rect, r) = ui.allocate_exact_size(egui::vec2(D, D), egui::Sense::hover());
    let color = ui.visuals().weak_text_color();
    let p = ui.painter();
    p.circle_stroke(rect.center(), D / 2.0 - 0.5, egui::Stroke::new(1.0, color));
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "?",
        egui::FontId::proportional(10.0),
        color,
    );
    r.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, r.enabled(), format!("Help: {name}"))
    });
    help_hover(r, text)
}

/// The label and control columns' widths: `LABEL_W` and `CONTROL_W`, both scaled down alike where a row would run
/// past the visible edge (a narrow centre; rules 3.1, 3.8). The rest of the row keeps three gaps, ↺, an elided hint
/// and a margin (rule 3.7): a row as wide as the centre widens it past the window.
/// Measured from the grid's left edge, so every row of a grid gets the same two widths.
pub(super) fn column_widths(ui: &egui::Ui) -> (f32, f32) {
    column_widths_beside(ui, 0.0)
}

/// `column_widths` for a grid whose control cells also hold a `trail` wide button (the helper panel's ✕ and Reset):
/// the label column is the same, the control gives up what the button needs where the row would not fit.
pub(super) fn column_widths_beside(ui: &egui::Ui, trail: f32) -> (f32, f32) {
    column_widths_at(ui, ui.max_rect().left(), trail)
}

/// `column_widths_beside` for a grid whose left edge is `left` (the Undecided box lines up with the groups below it).
///
/// Note JI3, HI1: the note column (hint and ↺) keeps `NOTE_MIN`, so as the room shrinks the control gives way first,
/// from `CONTROL_W` to `CONTROL_MIN`, then the label, from `LABEL_W` to `interact_size.x`; only below that does the
/// note give way. One rule for every caller, so controls keep one x and one width across groups.
fn column_widths_at(ui: &egui::Ui, left: f32, trail: f32) -> (f32, f32) {
    let s = ui.spacing();
    let room = ui.clip_rect().right() - left - 2.0 * s.item_spacing.x - NOTE_MIN;
    let control = (room - LABEL_W - trail).clamp(CONTROL_MIN, CONTROL_W);
    let label = (room - control - trail).min(LABEL_W).max(s.interact_size.x);
    (label, control)
}

/// An exactly `w` wide cell (rule 3.5): text in it is cut short, and a combo in it is `w` wide. A slider's rail leaves
/// room for its value box.
pub(super) fn control_slot<R>(
    ui: &mut egui::Ui,
    w: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let h = ui.spacing().interact_size.y;
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(egui::vec2(w, h), layout, |ui| {
        ui.set_min_size(egui::vec2(w, h));
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        let s = ui.spacing_mut();
        s.combo_width = w;
        s.slider_width = w - s.interact_size.x - s.item_spacing.x;
        add(ui)
    })
    .inner
}

/// A row's label and control cells (Note HI1, HI3). The control is `CONTROL_W` wide; in the strip,
/// `COMPACT_CONTROL_W`. A control with no name of its own (a combo's text is its value) is named after the row's
/// label.
fn control_cell(
    ui: &mut egui::Ui,
    cx: &Ctx,
    label: &str,
    help: Option<&str>,
    add: impl FnOnce(&mut egui::Ui) -> (Option<Value>, egui::Response),
) -> (Option<Value>, egui::Response) {
    let l = row_label(ui, cx, label, help);
    let (v, r) = control_slot(ui, control_width(ui, cx), add);
    (v, r.labelled_by(l.id))
}

/// A row's width of control cell: `COMPACT_CONTROL_W` in the strip, else the grid's control column.
fn control_width(ui: &egui::Ui, cx: &Ctx) -> f32 {
    if cx.compact {
        COMPACT_CONTROL_W
    } else {
        column_widths(ui).1
    }
}

/// A row's label cell (Note HI1, HI3), in the grid's label column or, in the strip, in what the control leaves.
fn row_label(ui: &mut egui::Ui, cx: &Ctx, label: &str, help: Option<&str>) -> egui::Response {
    if !cx.compact {
        field_label(ui, true, label, help)
    } else {
        // The strip's labels take the room the control and ↺ leave (bounded by the visible edge, rule 3.8), cut
        // short with the whole text on hover, so a 140 px control fits the 280 px strip.
        let s = ui.spacing();
        let room = ui.clip_rect().right() - ui.cursor().min.x;
        let w =
            (room - COMPACT_CONTROL_W - 2.0 * s.item_spacing.x - RESET_W).max(s.interact_size.x);
        let l = label_slot(ui, w, label, None);
        // Note HI18: the strip is narrow, so no `?` (it cut the strip's labels); the label carries the help.
        match help {
            Some(t) => help_hover(l, t),
            None => l,
        }
    }
}

/// The Channel guard row (Task 6g, Note LR, LR8): its label, then four ticks, R, G, B and A, each over its own field
/// of `GUARD_FIELDS`, then the row's provenance and ↺ (which clears the four). Not through `control_cell`: its
/// `labelled_by` would take each tick's own name, "Channel guard R", away. Drawn once per frame for the selected
/// texture, so it builds nothing but the four boxes (no `format!`, hover text on `on_hover_ui`, which runs only
/// while a tooltip shows).
fn guard_row(ui: &mut egui::Ui, cx: &Ctx, f: &FieldView, actions: &mut Vec<Action>) {
    let p = &cx.job.profile;
    let on = guard_on(p);
    row_label(ui, cx, f.label, field_help(CHANNEL_GUARD));
    control_slot(ui, control_width(ui, cx), |ui| {
        ui.scope(|ui| {
            // Four boxes with their letters fit the strip's 140 px with a tighter gap.
            ui.spacing_mut().item_spacing.x = 6.0;
            if f.lock.is_some() {
                ui.disable();
            }
            for (i, (field, name)) in GUARD_FIELDS.into_iter().enumerate() {
                let letter = GUARD_LETTERS[i];
                let lock = (i == 3)
                    .then(|| flow_lock(cx.job, field).or_else(|| guard_channel_lock(p, 'A')))
                    .flatten();
                let flow = packed_flow(cx.job).filter(|_| lock == Some(PACKED_LOCK));
                let mut b = on[i];
                let r = ui.add_enabled(lock.is_none(), egui::Checkbox::new(&mut b, letter));
                // The box's text is the letter alone; a screen reader hears "Channel guard A".
                r.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::CheckBox, r.enabled(), b, name)
                });
                let hover = if i == 3 {
                    GUARD_A_HOVER
                } else {
                    GUARD_RGB_HOVER
                };
                let r = if r.enabled() {
                    r.on_hover_ui(|ui| {
                        ui.label(hover);
                    })
                } else {
                    // A disabled box shows only its disabled hover: the text, then why it is off.
                    r.on_disabled_hover_ui(|ui| {
                        ui.label(hover);
                        if let Some(flow) = flow {
                            ui.label(packed_hover(flow));
                        } else if let Some(why) = lock.or(f.lock).or(cx.edit_off.as_deref()) {
                            ui.label(why);
                        }
                    })
                };
                // A Go to for one of the four fields (ALPHA-EXACT-OFF-M names the A) focuses its tick.
                take_field_focus(cx, field, &r, actions);
                if r.changed() {
                    actions.push(Action::Set(field, json!(b)));
                }
            }
        });
    });
    let hint = |ui: &mut egui::Ui| {
        if cx.compact {
            ui.label("");
        } else if let Some(reason) = f.lock {
            hint_label(ui, reason);
        } else {
            hint_label(ui, &provenance_text(&f.provenance));
        }
    };
    if hint_and_reset(ui, f.edited, f.label, hint) {
        actions.push(Action::Clear(CHANNEL_GUARD));
    }
    ui.end_row();
}

fn lock_text(cx: &Ctx, why: &str) -> String {
    let st = cx.job.profile.subtype;
    if st.is_custom() && why == crate::model::fields::FIXED_BY_TYPE {
        format!("Set by {}.toml", st.id())
    } else {
        why.into()
    }
}

/// One grid row of a field: its label, its editor (disabled with the reason when locked), where the value came from
/// (or the lock's reason), and a reset when the texture's own entry sets it. `compact` leaves the provenance blank. The
/// row's edit goes to `actions`, and a waiting Go to for this field takes the focus here.
pub fn field_row(ui: &mut egui::Ui, cx: &Ctx, f: &FieldView, actions: &mut Vec<Action>) {
    let mut edit = None;
    let custom = cx.job.profile.subtype.is_custom();
    let help = if custom && f.field == GREEN_FIELD.0 {
        Some("OpenGL flips the Y component of each normal. Direction and scalar channels stay as stored.")
    } else if custom && f.field == "mips.normal_base" {
        Some("This type writes unit vectors at every mip level.")
    } else if custom && f.field == WEIGHTING {
        Some("The four weights are in R, G, B, A order. Pick a weighting to override the type file. Linear gives all channels equal weight.")
    } else if f.field == VARIANCE_BAKE {
        let own_bumps = cx.job.profile.subtype.info().self_bakes();
        Some(variance_bake_help(own_bumps))
    } else if f.field == "alpha.keep_hidden_color" {
        Some(crate::model::fields::keep_hidden_hover(&cx.job.profile))
    } else {
        field_help(f.field)
    };
    let (set, r) = control_cell(ui, cx, f.label, help, |ui| {
        ui.scope(|ui| {
            if f.lock.is_some() {
                ui.disable();
            }
            if f.field == "subtype" {
                return subtype_field(ui, cx, f);
            }
            if f.field == "format" {
                return format_editor(ui, cx, f);
            }
            if f.field == "header" {
                return header_editor(ui, cx, f);
            }
            editor(ui, cx.key, cx.target, cx.job, cx.busy, f, false)
        })
        .inner
    });
    let r = own_name_after_link(r, f.field);
    take_field_focus(cx, f.field, &r, actions);
    let r = switch_hover(r, f.field, help);
    let r = strip_idle(cx, f.field, r);
    if let Some(flow) = packed_flow(cx.job).filter(|_| f.lock == Some(PACKED_LOCK)) {
        r.on_disabled_hover_ui(|ui| {
            ui.label(packed_hover(flow));
        });
    } else if let Some(reason) = f.lock.map(|why| lock_text(cx, why)).or(cx.edit_off.clone()) {
        r.on_disabled_hover_text(reason);
    }
    if let Some(v) = set {
        edit = Some(RowEdit::Set(v));
    }
    let hint = |ui: &mut egui::Ui| {
        if cx.compact {
            ui.label("");
        } else if let Some(reason) = f.lock {
            hint_label(ui, &lock_text(cx, reason));
        } else if let Some(reason) =
            crate::model::fields::no_effect_reason(&cx.job.profile, f.field)
                .or_else(|| crate::model::fields::bake_limit_idle(cx.job, f.field, cx.mips))
        {
            hint_label(ui, reason);
        } else if let Some(reason) = cx.floor_stop.filter(|_| f.field == "resize") {
            hint_label(ui, reason);
        } else if cx.alpha_asked && f.field == "alpha.policy" {
            hint_label(ui, "proposed: confirm above");
        } else if let Some(m) = (f.field == GREEN_FIELD.0)
            .then(|| message_of(cx.warnings, Code::InGreenUnstated))
            .flatten()
        {
            ui.label(egui::RichText::new(provenance_text(&f.provenance)).small())
                .on_hover_ui(|ui| code_hover(ui, m, Code::InGreenUnstated.as_str()));
        } else if let Some(why) = (f.field == "subtype")
            .then(|| auto_subtype_reason(cx.job))
            .flatten()
        {
            // M6 Track E (Note U4): a sub-type an accepted High suggestion decided; hover says why.
            ui.label(egui::RichText::new("(auto)").small())
                .on_hover_text(why);
        } else {
            hint_label(ui, &provenance_text(&f.provenance));
        }
    };
    if hint_and_reset(ui, f.edited, f.label, hint) {
        edit = Some(RowEdit::Clear);
    }
    ui.end_row();
    push_edit(actions, f.field, edit);
}

/// The strip has no hint column, so idle settings say why on the control.
fn strip_idle(cx: &Ctx, field: &str, r: egui::Response) -> egui::Response {
    if !cx.compact || field == "alpha.keep_hidden_color" {
        return r;
    }
    match crate::model::fields::no_effect_reason(&cx.job.profile, field) {
        Some(why) => r.on_hover_text(why),
        None => r,
    }
}

/// Link the control to its label first: egui names an unnamed one after its hover.
pub(super) fn switch_hover(
    r: egui::Response,
    field: &str,
    help: Option<&'static str>,
) -> egui::Response {
    match help.filter(|_| matches!(field, VARIANCE_BAKE | "alpha.keep_hidden_color")) {
        Some(t) => r.on_hover_ui(|ui| {
            ui.label(t);
        }),
        None => r,
    }
}

/// A Go to waiting for `field` (only the centre's `Ctx` holds one): focus its control, scroll it to the middle and tell
/// the model it was taken. An `Option` test and one `&str` compare per row per frame.
pub(super) fn take_field_focus(
    cx: &Ctx,
    field: &str,
    r: &egui::Response,
    actions: &mut Vec<Action>,
) {
    if focus_if(cx.reveal, field, r) {
        actions.push(Action::RevealTaken);
    }
}

/// The one rule every row that can be a `FIX_FIELDS` target follows (the field rows, the Filter row, the cube rows, the
/// Channel guard row's ticks):
/// when the waiting Go to names `field`, focus `r` (a disabled control keeps no focus; the group is open and the row
/// scrolled to all the same) and scroll it to the middle. True when the request was for this row, so it is taken.
pub(super) fn focus_if(reveal: Option<&RevealField>, field: &str, r: &egui::Response) -> bool {
    let hit = reveal.is_some_and(|q| q.field == field);
    if hit {
        r.request_focus();
        r.scroll_to_me(Some(egui::Align::Center));
    }
    hit
}

/// A row's hint, cut to the room left with the whole text on one tooltip (Note FI12, rule 3.4).
fn hint_label(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(egui::RichText::new(text).small())
            .truncate()
            .show_tooltip_when_elided(false),
    )
    .on_hover_text(text);
}

/// The last cell of a field row: ↺ (when `edited`) is laid out first on the right, the hint takes what is left
/// (Note FI12, rule 3.3), so the reset never leaves the panel. Returns true when ↺ is clicked.
fn hint_and_reset(
    ui: &mut egui::Ui,
    edited: bool,
    label: &str,
    hint: impl FnOnce(&mut egui::Ui),
) -> bool {
    // The panel's scroll bar (floating, thin in the centre: rule 3.2) senses its full width, which reaches over the
    // content's right edge, and with Levels, Size and DDS header (Note JI3) the panel scrolls at 800 px high: ↺ keeps
    // clear of it, or its click goes to the bar.
    let s = &ui.spacing().scroll;
    let bar = s.bar_width + s.bar_outer_margin;
    // The strip's last cell holds the ↺ alone: it takes that room before it keeps clear of the bar.
    let least = if edited { RESET_W } else { 0.0 };
    ui.scope(|ui| {
        ui.set_max_width((ui.available_width() - bar).max(least));
        egui::Sides::new()
            .shrink_left()
            .truncate()
            .show(ui, hint, |ui| {
                edited
                    && name_reset(ui.small_button("↺"), label)
                        .on_hover_text("Use the inherited value")
                        .clicked()
            })
            .1
    })
    .inner
}

/// A row grid's least column width. egui's own 40 px holds from a grid's second row on: in the strip, whose last column
/// has `RESET_W`, that is past the edge, and the strip would scroll sideways.
fn least_col(ui: &egui::Ui, cx: &Ctx) -> f32 {
    if cx.compact {
        0.0
    } else {
        ui.spacing().interact_size.x
    }
}

/// Name a reset from the row it belongs to before adding its hover text (Note JL4).
pub(super) fn name_reset(r: egui::Response, label: &str) -> egui::Response {
    r.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            r.enabled(),
            format_args!("Reset {label}"),
        )
    });
    r
}

/// The Sub-type field (Note FB9, owner amendment J): a button showing the type that opens the type picker, the
/// engine's suggestion pinned on top. Named and valued as the combo it replaces.
fn subtype_field(ui: &mut egui::Ui, cx: &Ctx, f: &FieldView) -> (Option<Value>, egui::Response) {
    let current = serde_json::from_value::<Subtype>(f.value.clone())
        .ok()
        .map(|s| cx.target.bind(s));
    let shown = current.map_or_else(|| display_value(&f.value), subtype_label);
    // It fills its cell, as the combos do (Note HI1); capped at CONTROL_W in case a cell is ever unbounded.
    let fill = egui::vec2(ui.available_width().min(CONTROL_W), 0.0);
    let r = if let Some(st) = current.filter(|st| st.is_custom()) {
        ui.add(
            egui::Button::new(format!("▾ {shown}"))
                .min_size(fill)
                .truncate(),
        )
        .on_hover_text(type_hover(st))
        .on_disabled_hover_text(&shown)
    } else {
        ui.add(egui::Button::new(format!("{shown} \u{25BE}")).min_size(fill))
    };
    r.widget_info(|| {
        let mut i = egui::WidgetInfo::labeled(egui::Role::ComboBox, r.enabled(), f.label);
        i.current_text_value = Some(shown.clone());
        i
    });
    let id = egui::Id::unique(("sub-type-picker", cx.key));
    let suggested = cx.job.suggestions.first().map(|s| s.subtype);
    let grass = engine::policy::grass_context(cx.job);
    let kind = TypeKind::SubType;
    let picked = super::type_picker::show(ui, id, &r, current, suggested, kind, cx.target, grass);
    (picked.filter(|s| Some(*s) != current).map(|s| json!(s)), r)
}

/// The basic Mipmaps rows: the on/off tick box, the level count (Note JI3; not in the strip), then the filter.
fn mipmaps_rows(ui: &mut egui::Ui, cx: &Ctx, views: &[FieldView], actions: &mut Vec<Action>) {
    // Each row is drawn when `panel_views` carries it (a profile may hide one); the cached views were read once.
    let find = |field: &str| views.iter().find(|v| v.field == field);
    if let Some(f) = find(LEVELS_FIELD.0) {
        mips_tick_and_levels(ui, cx, f, actions);
    }
    if let Some(filter) = find(FILTER_FIELD.0) {
        filter_row(ui, cx, filter, actions);
    }
    if let Some(e) = find(EDGE_FIELD.0) {
        field_row(ui, cx, e, actions);
    }
}

/// The Mipmaps tick row and, outside the strip, the Levels row under it.
fn mips_tick_and_levels(ui: &mut egui::Ui, cx: &Ctx, f: &FieldView, actions: &mut Vec<Action>) {
    let mut on = mips_on(&f.value);
    let label = "Mipmaps";
    let help = Some(crate::model::fields::MIPMAPS_HELP);
    let (_, ticked) = control_cell(ui, cx, label, help, |ui| {
        let live = cx.edit_off.is_none() && f.lock.is_none();
        let r = ui.add_enabled(live, egui::Checkbox::new(&mut on, ""));
        let on = on;
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, r.enabled(), on, label));
        (None, r)
    });
    let ticked = match f.lock.or(cx.edit_off.as_deref()) {
        Some(why) => super::disabled_reason(ticked, why),
        None => ticked,
    };
    if ticked.changed() {
        actions.push(Action::Set(
            f.field,
            json!(if on { "full" } else { "none" }),
        ));
    }
    // Note JI3: the Levels row below carries the count's note and ↺; only the strip, which has no Levels row, puts the
    // ↺ on the tick row.
    let hint = |ui: &mut egui::Ui| {
        ui.label("");
    };
    if hint_and_reset(ui, cx.compact && f.edited, label, hint) {
        actions.push(Action::Clear(f.field));
    }
    ui.end_row();
    if !cx.compact {
        field_row(ui, cx, f, actions);
    }
}

/// The live Filter combo: every option is listed, the ones S-mips-2 bars for this profile disabled with the reason.
fn filter_row(ui: &mut egui::Ui, cx: &Ctx, f: &FieldView, actions: &mut Vec<Action>) {
    const OPTIONS: [(MipFilter, &str); 4] = FILTER_OPTIONS;
    let current = cx.job.profile.mips.filter;
    let locks = OPTIONS.map(|(m, _)| filter_option_lock(&cx.job.profile, m));
    let mut picked = None;
    let help = crate::model::fields::field_help(f.field);
    let (_, r) = control_cell(ui, cx, f.label, help, |ui| {
        if f.lock.is_some() {
            ui.disable();
        }
        let r = egui::ComboBox::from_id_salt((cx.key, f.field))
            .selected_text(OPTIONS.iter().find(|o| o.0 == current).map_or("", |o| o.1))
            .show_ui_036(ui, |ui| {
                for ((m, label), lock) in OPTIONS.into_iter().zip(locks) {
                    let r = ui.add_enabled(
                        lock.is_none(),
                        egui::Button::selectable(m == current, label),
                    );
                    match lock {
                        Some(why) => {
                            r.on_disabled_hover_text(why);
                        }
                        None => {
                            let r = match filter_option_note(&cx.job.profile, m) {
                                Some(note) => r.on_hover_text(note),
                                None => r,
                            };
                            // A pick equal to the shown filter writes only over a fallback of the texture's own Kaiser.
                            if r.clicked()
                                && (m != current || f.edited && f.provenance == "fallback")
                            {
                                picked = Some(m);
                            }
                        }
                    }
                }
            })
            .response;
        (None, r)
    });
    take_field_focus(cx, f.field, &r, actions);
    // Only Box is open: say why on the combo itself.
    let r = match locks[1..]
        .iter()
        .all(Option::is_some)
        .then_some(locks[1])
        .flatten()
    {
        Some(why) => r.on_hover_text(why),
        None => r,
    };
    let r = strip_idle(cx, f.field, r);
    if let Some(why) = f.lock.or(cx.edit_off.as_deref()) {
        r.on_disabled_hover_text(why);
    }
    if let Some(m) = picked {
        actions.push(Action::Set(f.field, json!(m)));
    }
    let hint = |ui: &mut egui::Ui| {
        if cx.compact {
            ui.label("");
        } else if current == MipFilter::Tent && f.provenance == "fallback" {
            // Tent as a fallback is the range rule (Note LZ2): a static text, nothing built per frame.
            hint_label(ui, crate::model::fields::FILTER_RANGE_TEXT);
        } else if let Some(reason) = f
            .lock
            .or_else(|| crate::model::fields::no_effect_reason(&cx.job.profile, f.field))
        {
            hint_label(ui, reason);
        } else {
            hint_label(ui, &provenance_text(&f.provenance));
        }
    };
    if hint_and_reset(ui, f.edited, f.label, hint) {
        actions.push(Action::Clear(f.field));
    }
    ui.end_row();
}

/// Note PP: whether the texture's set takes a hair flow. It searches the sets, so only an open role list asks.
fn takes_flow(model: &AppModel, key: &str) -> bool {
    let set = model.item(key).and_then(|i| i.set_key.as_deref());
    set.is_some_and(|k| model.takes_hair_flow(k))
}

/// "Helper role [Pick a role…]" in the Sub-type row's place while the Helper box is ticked (Note HI4, HI5).
fn helper_role_row(
    ui: &mut egui::Ui,
    key: &str,
    flow: &dyn Fn() -> bool,
    edit_off: &Option<String>,
    actions: &mut Vec<Action>,
) {
    field_label(ui, true, "Helper role", None);
    let w = column_widths(ui).1;
    if let Some(role) = super::helper_panel::role_combo(ui, key, None, false, flow, edit_off, w) {
        actions.push(Action::HelperRole(Some(role)));
    }
    hint_label(ui, "pick a role to make this a helper");
    ui.end_row();
}

/// The Helper row under Sub-type (Note HI4): the tick only swaps the row above, nothing is written (HI5). A file the
/// user unticked says so, with the way back to the guessed role.
fn helper_tick_row(
    ui: &mut egui::Ui,
    t: &HelperTick,
    edit_off: &Option<String>,
    actions: &mut Vec<Action>,
) {
    field_label(ui, true, "Helper", Some(HELPER_HELP));
    let w = column_widths(ui).1;
    let r = control_slot(ui, w, |ui| {
        super::helper_panel::helper_tick(ui, t.on, 0, edit_off)
    });
    if r.changed() {
        ui.data_mut(|d| {
            if t.on {
                d.remove_temp::<bool>(t.id);
            } else {
                d.insert_temp(t.id, true);
            }
        });
    }
    let none = t.none && !t.on;
    let hint = |ui: &mut egui::Ui| match none {
        true => hint_label(ui, "set by you"),
        false => {
            ui.label("");
        }
    };
    let reset = egui::Sides::new()
        .shrink_left()
        .truncate()
        .show(ui, hint, |ui| {
            none && super::helper_panel::reset(
                ui,
                "Reset role",
                "Use the role guessed from the name",
                edit_off,
            )
        })
        .1;
    if reset {
        actions.push(Action::HelperRole(None));
    }
    ui.end_row();
}

/// What a row edit asks of the model, as an action.
fn push_edit(actions: &mut Vec<Action>, field: &'static str, edit: Option<RowEdit>) {
    match edit {
        Some(RowEdit::Set(v)) => actions.push(Action::Set(field, v)),
        Some(RowEdit::Clear) => actions.push(Action::Clear(field)),
        None => {}
    }
}

/// A click on a group header (`Action::SetGroupOpen`), on this panel and on the bulk panel: store the state and save it.
pub(super) fn set_group_open(model: &mut AppModel, g: PanelGroup, open: bool) {
    panel_groups::set_open(&mut model.settings, g, open);
    // Rule 4: the user's click ends a forced open of this group, so a closed group stays closed.
    if !open {
        model.panel_forced.groups.remove(&g);
    }
    model.save_settings();
}

/// Whether group `g` is drawn open: the user's saved state, or forced open (a problem or a Go to).
pub(super) fn group_open(cx: &Ctx, g: PanelGroup) -> bool {
    open_with(cx.groups, cx.forced, g)
}

/// [`group_open`] over its two inputs, for the header drawn after `Ctx` is gone (Sources).
fn open_with(
    groups: &BTreeMap<String, bool>,
    forced: &BTreeSet<PanelGroup>,
    g: PanelGroup,
) -> bool {
    panel_groups::is_open_in(groups, g) || forced.contains(&g)
}

/// The no-group set a draw of a key other than the selected item reads as `Ctx::forced`.
static NO_GROUPS: BTreeSet<PanelGroup> = BTreeSet::new();

/// The header of group `g` over its summary and marks, from the panel's cache.
pub(super) fn group_head<'a>(cx: &'a Ctx, g: PanelGroup) -> GroupHead<'a> {
    let s = cx.summaries.iter().find(|(x, _)| *x == g).map(|(_, s)| s);
    GroupHead {
        title: g.title(),
        summary: s.map_or("", |s| s.text.as_str()),
        summary_hover: s.and_then(|s| s.hover.as_deref()),
        changed: s.is_some_and(|s| s.changed),
        problem: cx
            .problem_groups
            .get(&g)
            .map(|l| super::problems::status_of(*l)),
    }
}

/// A group of the panel: its header, then `body` under it, disabled with the rows while `edit_off` is set (Note FK3:
/// the header above stays clickable, so it is drawn outside the disabled scope). A click on the header is an action.
fn grouped(
    ui: &mut egui::Ui,
    cx: &Ctx,
    g: PanelGroup,
    actions: &mut Vec<Action>,
    body: impl FnOnce(&mut egui::Ui, &mut Vec<Action>),
) {
    let open = group_open(cx, g);
    let r = collapsing_group(
        ui,
        g.id(),
        &group_head(cx, g),
        open,
        cx.forced.contains(&g),
        |ui| {
            if cx.edit_off.is_some() {
                ui.disable();
            }
            body(ui, actions);
        },
    );
    if r.toggled {
        actions.push(Action::SetGroupOpen(g, !open));
    }
}

/// One group's rows, from `views` (`panel_cache`, built once per input change). The Cubemap, Channels and Sources
/// groups are drawn by `cube_section`, `channels` and `inspector_section`.
pub fn group_section(
    ui: &mut egui::Ui,
    cx: &Ctx,
    g: PanelGroup,
    views: &[FieldView],
    actions: &mut Vec<Action>,
) {
    grouped(ui, cx, g, actions, |ui, actions| {
        egui::Grid::new((cx.key, g.id()))
            .num_columns(3)
            .min_col_width(least_col(ui, cx))
            .show(ui, |ui| {
                // Mipmaps draws its own three rows first; any other field routed to it takes the generic loop.
                let own = [LEVELS_FIELD.0, FILTER_FIELD.0, EDGE_FIELD.0];
                if g == PanelGroup::Mipmaps {
                    mipmaps_rows(ui, cx, views, actions);
                }
                for f in views
                    .iter()
                    .filter(|f| panel_groups::panel_group(f.field) == Some(g))
                    .filter(|f| !(g == PanelGroup::Mipmaps && own.contains(&f.field)))
                    // Note LQ2: the strip keeps the rows it showed, so not the colour rows Compression now holds;
                    // nor DDS header (Note JI3).
                    .filter(|f| {
                        !(cx.compact && (f.field.starts_with("color.") || f.field == "header"))
                    })
                {
                    if f.field == CHANNEL_GUARD {
                        guard_row(ui, cx, f, actions);
                    } else {
                        field_row(ui, cx, f, actions);
                    }
                }
            });
        if g == PanelGroup::Compression {
            if let Some(w) = cx.warnings.iter().find(|w| w.code == Code::FmtHdrSource) {
                ui.weak(&w.message);
            }
        }
    });
}

/// The rows under the texture's name, before any group (Task 4): Texture type and the Helper rows (not in the strip),
/// then Format, in `FIRST_SCREEN` order, and a normal's Green direction (`green`, Note RJ18), with the check's guess on a
/// line of its own under the rows: the strip has no notes. While the Undecided card asks the type (`show_type` off) it has its own picker,
/// so the Texture type row is left out and the Helper rows stay (the card has no Helper tick; TPC-T4-1).
fn first_screen(
    ui: &mut egui::Ui,
    cx: &Ctx,
    views: &[FieldView],
    (tick, flow): (Option<&HelperTick>, &dyn Fn() -> bool),
    show_type: bool,
    green: Option<&FieldView>,
    actions: &mut Vec<Action>,
) {
    egui::Grid::new((cx.key, "first-screen"))
        .num_columns(3)
        .min_col_width(least_col(ui, cx))
        .show(ui, |ui| {
            // Note FK3: the rows wait.
            if cx.edit_off.is_some() {
                ui.disable();
            }
            for f in panel_groups::FIRST_SCREEN
                .iter()
                .filter_map(|name| views.iter().find(|v| v.field == *name))
            {
                if f.field != "subtype" {
                    field_row(ui, cx, f, actions);
                    continue;
                }
                if cx.compact {
                    continue;
                }
                // Note HI4: an image's Helper row under Sub-type; ticked, the role list takes Sub-type's place.
                if tick.is_some_and(|t| t.on) {
                    helper_role_row(ui, cx.key, flow, &cx.edit_off, actions);
                } else if show_type {
                    field_row(ui, cx, f, actions);
                }
                if let Some(t) = tick {
                    helper_tick_row(ui, t, &cx.edit_off, actions);
                }
            }
            if let Some(f) = green {
                field_row(ui, cx, f, actions);
            }
        });
    if let Some(m) = green.and_then(|_| message_of(cx.warnings, Code::ChkGreenGuess)) {
        ui.label(egui::RichText::new("Looks OpenGL (curl test)").small())
            .on_hover_ui(|ui| code_hover(ui, m, Code::ChkGreenGuess.as_str()));
    }
}

/// How many of this texture's problems the first screen lists before "+{n} more".
const PROBLEM_ROWS: usize = 3;

/// The first screen's lines under a texture's problem rows, built with the rows (`texture_problems`' slot), never per
/// frame (Note LH7): "+{n} more" with the set it opens Problems on, and "{m} notes in Problems".
pub struct ProblemLines {
    /// How many rows "+{n} more" stands for; 0 draws no button.
    more: usize,
    more_text: Arc<egui::RichText>,
    /// The set "+{n} more" opens Problems on (`problems_target`), or `None` for the whole list.
    target: Option<SetTarget>,
    notes: Option<Arc<egui::RichText>>,
}

/// The lines under `rows` problem rows and `notes` notes; `target` is read only when there are more rows than
/// `PROBLEM_ROWS`.
pub fn problem_lines(rows: usize, notes: usize, target: Option<SetTarget>) -> ProblemLines {
    let more = rows.saturating_sub(PROBLEM_ROWS);
    let plural = if notes == 1 { "note" } else { "notes" };
    ProblemLines {
        more,
        more_text: Arc::new(egui::RichText::new(format!("+{more} more"))),
        target: target.filter(|_| more > 0),
        notes: (notes > 0)
            .then(|| Arc::new(egui::RichText::new(format!("{notes} {plural} in Problems")).weak())),
    }
}

/// This texture's problems on the first screen: up to `PROBLEM_ROWS` one-line rows (the full text and the code on
/// hover), then a "+{n} more" button that opens Problems on the texture's set (or unfiltered with none), then a weak
/// line for the notes the panel does not list. `lines` holds the last two, built once (`problem_lines`).
pub fn first_screen_problems(
    ui: &mut egui::Ui,
    rows: &[Problem],
    lines: &ProblemLines,
    actions: &mut Vec<Action>,
) {
    for p in rows.iter().take(PROBLEM_ROWS) {
        let text = p.shown();
        let r = ui.add(
            egui::Label::new(egui::RichText::new(&*text))
                .truncate()
                .show_tooltip_when_elided(false),
        );
        r.on_hover_ui(|ui| {
            ui.label(&*text);
            if let Some(codes) = p.codes_text() {
                ui.weak(codes);
            }
        });
    }
    if lines.more > 0 {
        let more = lines.more;
        let r = ui.small_button(lines.more_text.clone());
        // Built only while AccessKit asks for it (Note LH7).
        r.widget_info(|| {
            let plural = if more == 1 { "problem" } else { "problems" };
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                format!("{more} more {plural}: open Problems"),
            )
        });
        let hover = if lines.target.is_some() {
            "Show every problem of this texture's set in Problems."
        } else {
            "Show every problem in Problems."
        };
        if r.on_hover_text(hover).clicked() {
            actions.push(Action::OpenProblems(lines.target.clone()));
        }
    }
    if let Some(notes) = &lines.notes {
        ui.label(notes.clone());
    }
}

/// Everything the panel reads per frame that only an input change moves: the rows' views and the eight header
/// summaries (`panel_cache`).
struct PanelCache {
    views: Vec<FieldView>,
    summaries: Vec<(PanelGroup, GroupSummary)>,
    /// `AppModel::floor_stop_text`.
    floor_stop: Option<String>,
    /// `fields::green_view`.
    green: Option<FieldView>,
}

/// A cache slot's inputs beside its value (rule 9.1): the drawn key and `AppModel::panel_cache_inputs`.
struct PanelSlot {
    key: String,
    inputs: crate::model::bulk::PanelInputs,
    /// The alpha proposal `draw` writes into the job it passes (display only): the builder reads it, so it is keyed.
    proposal: Option<AlphaPolicy>,
    cache: Arc<PanelCache>,
}

/// The ids of a per-surface cache slot, hashed once (`Id::unique` records a debug name for every call).
fn slot_id(cache: &'static str, surface: Surface) -> egui::Id {
    static IDS: std::sync::OnceLock<[[egui::Id; 3]; 2]> = std::sync::OnceLock::new();
    let ids = IDS.get_or_init(|| {
        ["panel-cache", "panel-problems"]
            .map(|c| [0, 1, 2].map(|s| egui::Id::unique(("texture-panel-slot", c, s))))
    });
    ids[usize::from(cache == "panel-problems")][surface.slot()]
}

/// The views and summaries of `key`'s panel, kept in one slot per `Surface` and rebuilt only when the drawn key or
/// one of `AppModel::panel_cache_inputs` moves. A hit clones one `Arc` and compares a `String` with a `&str` and
/// plain values: no allocation.
fn panel_cache(
    ctx: &egui::Context,
    surface: Surface,
    model: &AppModel,
    key: &str,
    job: &ResolvedJob,
    proposal: Option<AlphaPolicy>,
) -> Arc<PanelCache> {
    let id = slot_id("panel-cache", surface);
    let inputs = model.panel_cache_inputs();
    if let Some(slot) = ctx.data(|d| d.get_temp::<Arc<PanelSlot>>(id)) {
        if slot.key == key && slot.inputs == inputs && slot.proposal == proposal {
            return slot.cache.clone();
        }
    }
    let target = model.type_target();
    let mut views = panel_groups::panel_views(target, job);
    let bake = |f: &str| matches!(f, VARIANCE_BAKE | BAKE_LIMIT);
    // Note PU: the landed provenance also names a table the texture shares with another, which these rows leave alone.
    let own = |v: &&mut FieldView| crate::model::uses_applied(Some(job), v.field);
    let doc = model.project.as_ref();
    // One answer for all of these rows: they read the same tables.
    let tables = model.row_tables(key);
    for v in views.iter_mut().filter(own) {
        v.edited = doc.is_some_and(|p| {
            if crate::model::resets_by_table(Some(job), v.field) {
                tables.owns(p, v.field)
            } else {
                v.edited && !tables.only_shared(p, v.field)
            }
        });
    }
    // The Channels lines are read-only text no field carries: one per packed channel, from `pack.r` .. `pack.a`.
    let lines = ["r", "g", "b", "a"].map(|ch| {
        job.provenance
            .get(&format!("pack.{ch}"))
            .map(|p| channel_text(&p.to_string()))
    });
    let channels = lines
        .iter()
        .any(Option::is_some)
        .then(|| lines.each_ref().map(|l| l.as_deref().unwrap_or("")));
    let extra = SummaryExtra { channels };
    let mut summaries: Vec<_> = PanelGroup::ALL
        .into_iter()
        .map(|g| {
            (
                g,
                panel_groups::summary(g, &views, target, &job.profile, &extra),
            )
        })
        .collect();
    let floor_stop = model.floor_stop_text(job);
    let size = summaries.iter_mut().find(|(g, _)| *g == PanelGroup::Size);
    if let (Some(why), Some((_, s))) = (&floor_stop, size.filter(|(_, s)| !s.all_locked)) {
        s.text.clone_from(why);
    }
    // After the summaries, which leave a locked row out: the bake still runs.
    let wait = model.type_wait(&model.dirty_folded(), key);
    for v in views.iter_mut().filter(own) {
        let bake = bake(v.field);
        let lock = if bake { wait } else { v.lock };
        v.lock = lock.or_else(|| tables.off(doc?, v.field));
        // A locked row keeps its ↺, which would edit by the old type too.
        v.edited &= !bake || wait.is_none();
    }
    let mut green = green_view(model.target, job);
    if let Some(v) = &mut green {
        // As above: the plan can have its value from an entry that no reset of this texture clears.
        v.edited = doc.is_some_and(|p| tables.owns(p, v.field));
    }
    let cache = Arc::new(PanelCache {
        views,
        summaries,
        floor_stop,
        green,
    });
    let slot = Arc::new(PanelSlot {
        key: key.to_owned(),
        inputs,
        proposal,
        cache: cache.clone(),
    });
    ctx.data_mut(|d| d.insert_temp(id, slot));
    cache
}

/// A `texture_problems` slot: what it was built from beside what it holds.
struct ProblemSlot {
    key: String,
    /// Whether `key` was the selected item: `problems_target` reads the selection.
    selected: bool,
    /// The whole list the rows were taken from; holding it keeps its address from being reused for a new list.
    source: Arc<Vec<Problem>>,
    rows: Vec<Problem>,
    /// `panel_groups::problem_levels` over the rows and the Decide rows, built with them: a header reads it every frame.
    groups: BTreeMap<PanelGroup, Level>,
    /// The Undecided card's Go to buttons (Note NS7), built with the rows.
    go_to: Vec<GoTo>,
    /// The "+{n} more" and notes lines, built with the rows.
    lines: ProblemLines,
}

/// One **Go to {field label}** of the Undecided card: the field a blocking code it names points at (`fix_field`).
struct GoTo {
    field: &'static str,
    text: String,
}

/// The card's buttons: one per field the Decide rows' `also` codes point at. A row's own `code` is left out: its Problems
/// row carries the Go to (Note NC5). LOSS-ALPHA-DATA is left out while the alpha question is open, as the question
/// answers it (Note FM35).
fn card_go_tos(decide: &[Problem], alpha_asked: bool) -> Vec<GoTo> {
    let mut out: Vec<GoTo> = vec![];
    for c in decide.iter().flat_map(|p| p.also.iter()) {
        let Some(field) = panel_groups::fix_field(c.as_str()) else {
            continue;
        };
        if (alpha_asked && *c == Code::LossAlphaData) || out.iter().any(|g| g.field == field) {
            continue;
        }
        out.push(GoTo {
            field,
            text: format!("Go to {}", crate::model::bulk::field_label(field)),
        });
    }
    out
}

/// The codes whose first-screen widget is not the problem row: the card's low-confidence line and the green line.
/// FMT-HDR-SOURCE is not one: its line is in the Compression group, which starts closed, and as an Info code it counts
/// as a note (LQ7).
const SAID_ELSEWHERE: [Code; 3] = [
    Code::SugLowConfidence,
    Code::InGreenUnstated,
    Code::ChkGreenGuess,
];

/// This texture's problem rows (`panel_groups::is_panel_problem`, less what another widget says), the groups those
/// rows and its Decide rows point at with their worst level (`problem_levels`, for the header dots and the forced-open
/// fill), the Undecided card's Go to buttons (`card_go_tos`) and the lines
/// under the rows (`problem_lines`), in the surface's slot. The slot is used while its key is the drawn one, the
/// selection still is (or is not) that key, and its source list is `bottom::problems(model)` itself (`Arc::ptr_eq`:
/// `problems` hands out the cached `Arc` until its key moves), so a frame neither rescans the list nor formats a line.
/// What a rebuild reads besides the list moves it too: `alpha_asked` and the item's set are functions of the item, and
/// the list's key holds `items_rev`; the selected item's set view comes from the set views, which the list's key holds
/// too.
fn texture_problems(
    ctx: &egui::Context,
    surface: Surface,
    model: &AppModel,
    key: &str,
) -> Arc<ProblemSlot> {
    let all = crate::model::bottom::problems(model);
    let id = slot_id("panel-problems", surface);
    let selected = matches!(&model.selection, Selection::Item(k) if k == key);
    if let Some(slot) = ctx.data(|d| d.get_temp::<Arc<ProblemSlot>>(id)) {
        if slot.key == key && slot.selected == selected && Arc::ptr_eq(&slot.source, &all) {
            return slot;
        }
    }
    let alpha_asked = model
        .item(key)
        .is_some_and(|i| crate::model::items::alpha_asked(i).is_some());
    let (rows, decide, notes) = panel_problem_rows(&all, key, alpha_asked);
    let groups = panel_groups::problem_levels(rows.iter().chain(&decide));
    let go_to = card_go_tos(&decide, alpha_asked);
    let target = (rows.len() > PROBLEM_ROWS)
        .then(|| problems_target(model, key))
        .flatten();
    let slot = Arc::new(ProblemSlot {
        key: key.to_owned(),
        selected,
        source: all,
        lines: problem_lines(rows.len(), notes, target),
        rows,
        groups,
        go_to,
    });
    ctx.data_mut(|d| d.insert_temp(id, slot.clone()));
    slot
}

/// The first screen's rows of texture `key` out of the whole problem list, its Decide rows, and its note count. Left out
/// of the rows, besides notes (`is_panel_problem`): rows another widget of the first screen already says (TPC-T4-2, as
/// `other_warnings` left them out), namely the Decide row (the Undecided card is it, so it comes back as the second
/// value, for its group marks and Go to buttons: Note NS7) and the `SAID_ELSEWHERE` codes; and, while the alpha question
/// is open (`alpha_asked`), a LOSS-ALPHA-DATA row, which the question answers (Note FM35).
pub fn panel_problem_rows(
    all: &[Problem],
    key: &str,
    alpha_asked: bool,
) -> (Vec<Problem>, Vec<Problem>, usize) {
    let has = |p: &Problem, c: Code| p.code == Some(c) || p.also.contains(&c);
    let mut rows = vec![];
    let mut decide = vec![];
    let mut notes = 0;
    for p in all
        .iter()
        .filter(|p| matches!(&p.at, At::Texture(k) if k == key))
    {
        if !panel_groups::is_panel_problem(p) {
            notes += 1;
        } else if p.level == Level::Decide {
            decide.push(p.clone());
        } else if !SAID_ELSEWHERE.iter().any(|c| has(p, *c))
            && !(alpha_asked && has(p, Code::LossAlphaData))
        {
            rows.push(p.clone());
        }
    }
    (rows, decide, notes)
}

/// The set `+{n} more` opens Problems on: the selected item's set view (a key-less set by its id), or another drawn
/// item's `set_key`; `None` when the texture is in no set.
pub fn problems_target(model: &AppModel, key: &str) -> Option<SetTarget> {
    let active = model.resolved_selection();
    if matches!(&active.selection, crate::model::Selection::Item(k) if k == key) {
        return active.view().map(SetTarget::view);
    }
    model
        .item(key)
        .and_then(|i| i.set_key.as_deref())
        .map(SetTarget::from)
}

fn message_of(warnings: &[Warning], code: Code) -> Option<&str> {
    warnings
        .iter()
        .find(|w| w.code == code)
        .map(crate::model::code_text::window_message)
}

/// A small edit button that is off, with `off`'s reason on hover, while `off` is set (Note FK).
pub(super) fn waiting_button(
    ui: &mut egui::Ui,
    off: &Option<String>,
    text: &str,
) -> egui::Response {
    let r = ui.add_enabled(off.is_none(), egui::Button::new(text).small());
    match off {
        Some(why) => super::disabled_reason(r, why),
        None => r,
    }
}

/// The amber "Undecided" box: one control per decision, each writing an explicit answer, then a Go to per field a
/// blocking code names (Note NS7; centre panel only).
fn decision_box(
    ui: &mut egui::Ui,
    cx: &Ctx,
    decisions: &[Decision],
    alpha: Option<AlphaPolicy>,
    likely: &[(Subtype, String)],
    go_to: &[GoTo],
    actions: &mut Vec<Action>,
) {
    let warnings = cx.warnings;
    // Note HI13: where the groups' grids start (a group's body is not indented, as the first screen's rows are not),
    // so the box's rows line up with theirs.
    let left = (!cx.compact).then(|| ui.max_rect().left());
    let frame = egui::Frame::new()
        .stroke(egui::Stroke::new(2.0, AMBER))
        .corner_radius(4.0)
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.colored_label(
                ui.visuals().warn_fg_color,
                egui::RichText::new("Undecided").strong(),
            );
            // Note FK2: the answers wait for the plan; the reason is the box's hover, so nothing moves. Go to is
            // navigation, which a plan wait or a read-only file never blocks (LQ2), so it is drawn outside this scope.
            ui.scope(|ui| {
                if cx.edit_off.is_some() {
                    ui.disable();
                }
                for d in decisions {
                    match d {
                        Decision::Subtype { suggested } => {
                            subtype_decision(ui, cx, left, *suggested, likely, actions)
                        }
                        // Note HI7, HI13: the dropdown on the resolved type and Confirm, in the Alpha row's columns (the
                        // strip keeps FM35's line); the engine's reason is the label's hover.
                        Decision::AlphaMeaning => {
                            if let Some(shown) = alpha {
                                let id = egui::Id::unique(("alpha-decision", cx.key));
                                let mut picked = None;
                                let label = match left {
                                    Some(left) => decision_row(ui, left, "Alpha", |ui, _| {
                                        picked = alpha_question(ui, id, shown, "", "");
                                    }),
                                    None => {
                                        let line = ui.label(alpha_confirm_text(shown));
                                        ui.horizontal(|ui| {
                                            picked = alpha_question(ui, id, shown, "", "");
                                        });
                                        line
                                    }
                                };
                                if let Some(m) = message_of(warnings, Code::SugLowConfidence) {
                                    label.on_hover_text(m);
                                }
                                if let Some(p) = picked {
                                    actions.push(Action::Decide(Answer::Alpha(p)));
                                }
                            }
                        }
                        // Note GU2: no layout answer is left; the sub-type picker above is the way out.
                        Decision::NotACubeSource => {
                            ui.label(not_a_cube(Some(cx.job)));
                        }
                        Decision::Acknowledge(code) => {
                            // Note FB8: the sentence, with the code on its hover.
                            ui.label(egui::RichText::new(code_line(*code)).strong())
                                .on_hover_text(code.as_str());
                            if let Some(m) = message_of(warnings, *code) {
                                ui.label(m);
                            }
                            let label = crate::model::code_text::ack_label_for_texture(*code);
                            if ui
                                .add_enabled(cx.ack_off.is_none(), egui::Button::new(label))
                                .on_hover_text(code_line(*code))
                                .on_disabled_hover_text(cx.ack_off.unwrap_or_default())
                                .clicked()
                            {
                                actions.push(Action::Decide(Answer::Acknowledge(*code)));
                            }
                        }
                        // Note JF3: a block Acknowledge cannot clear: the sentence, the engine's message and, for a type
                        // the mode does not have, the type picker. Any other such code names its fix in the sentence.
                        Decision::Change(code) => {
                            ui.label(egui::RichText::new(change_line(*code)).strong())
                                .on_hover_text(code.as_str());
                            if let Some(m) = message_of(warnings, *code) {
                                ui.label(m);
                            }
                            if *code == Code::CfgUnavailable {
                                // No likely-type buttons: this type is decided but blocked, not undecided (3d-T11-2).
                                subtype_decision(ui, cx, left, None, &[], actions);
                            }
                        }
                    }
                    ui.add_space(4.0);
                }
            });
            // Note NS7: the block's fix is a field the panel has; the button says which, and the group's dot says where.
            // Only the centre panel takes the focus request, so the strip and the window offer no button.
            for g in go_to.iter().filter(|_| cx.surface == Surface::Centre) {
                if ui.button(&g.text).clicked() {
                    actions.push(Action::GoTo(g.field));
                }
            }
        });
    if let Some(why) = &cx.edit_off {
        // Over every control of the box: a disabled widget shows no hover of its own here.
        ui.interact(
            frame.response.rect,
            ui.scope_id().with(("decision-why", cx.key)),
            egui::Sense::hover(),
        )
        .on_hover_text(why);
    }
    ui.add_space(6.0);
}

/// Note HI13: a row of the Undecided box in the groups' two columns: `label` in the label column (`left` is the groups'
/// left edge, so the box's frame inset cancels out), then the controls; `add` gets the control column's width, which
/// is also the row's `combo_width`. Where the box is too narrow for that width and a Confirm button (1100 px), the
/// dropdown gives up the difference, so Confirm is never cut short (rule 3.1). Returns the label.
fn decision_row(
    ui: &mut egui::Ui,
    left: f32,
    label: &str,
    add: impl FnOnce(&mut egui::Ui, f32),
) -> egui::Response {
    ui.horizontal(|ui| {
        let (lw, cw) = column_widths_at(ui, left, 0.0);
        let s = ui.spacing();
        let confirm = egui::WidgetText::from("Confirm")
            .into_galley(ui, None, f32::INFINITY, egui::TextStyle::Button)
            .size()
            .x
            + 2.0 * s.button_padding.x;
        let room = ui.max_rect().right() - (left + lw) - 2.0 * s.item_spacing.x - confirm;
        let cw = cw.min(room).max(s.interact_size.x);
        let w = (left + lw - ui.cursor().min.x).max(0.0);
        let l = control_slot(ui, w, |ui| ui.add(egui::Label::new(label).truncate()));
        ui.spacing_mut().combo_width = cw;
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        add(ui, cw);
        l
    })
    .inner
}

/// The likely types of one texture, built again only when the items, the document or the target change (the pairing
/// walks the `[files]` keys, so it is not run every frame).
fn cached_likely(ui: &egui::Ui, model: &AppModel, key: &str) -> Vec<(Subtype, String)> {
    let id = ui.scope_id().with(("likely-types", key));
    let stamp = (
        model.items_rev(),
        model.project.as_ref().map_or(0, |p| p.rev()),
        model.mode_key(),
    );
    if let Some((s, v)) =
        ui.data(|d| d.get_temp::<((u64, u64, crate::model::ModeKey), Vec<(Subtype, String)>)>(id))
    {
        if s == stamp {
            return v;
        }
    }
    let v = crate::model::likely::likely_types(model, &[key.to_string()]);
    ui.data_mut(|d| d.insert_temp(id, (stamp, v.clone())));
    v
}

/// Task 11: the likely types of an undecided card as buttons (the label, the reason on hover, "Use {label}" as the
/// name). Returns the one clicked; the caller acts on it (the single card writes it and moves on, the bulk card puts
/// it in its combo).
pub(super) fn likely_buttons(ui: &mut egui::Ui, likely: &[(Subtype, String)]) -> Option<Subtype> {
    if likely.is_empty() {
        return None;
    }
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        for (st, why) in likely {
            let label = subtype_label(*st);
            let r = ui.button(&label).on_hover_text(why);
            super::helper_panel::named(&r, egui::Role::Button, &format!("Use {label}"), None);
            if r.clicked() {
                picked = Some(*st);
            }
        }
    });
    picked
}

/// A combo of the sub-types available under the target, the suggestion preselected, and a Confirm button. Aligned,
/// they stand in the control column under the sentence (Note HI13). `likely` are the buttons above the combo; a click
/// on one answers as Confirm does (ruling 3d-T12-1).
fn subtype_decision(
    ui: &mut egui::Ui,
    cx: &Ctx,
    left: Option<f32>,
    suggested: Option<Subtype>,
    likely: &[(Subtype, String)],
    actions: &mut Vec<Action>,
) {
    ui.label("What kind of texture is this?");
    // Only a click in the combo or on a likely type is a pick; without one the combo follows the suggestion, and a
    // pick belongs to this folder's texture (Note NW12) and lasts while the target has the type.
    let id = egui::Id::unique(("confirm-subtype", cx.epoch, cx.key));
    let grass = engine::policy::grass_context(cx.job);
    let mut pick: Option<Subtype> = ui
        .data(|d| d.get_temp(id))
        .flatten()
        .map(|st| cx.target.bind(st))
        .filter(|st| cx.target.offered(*st, grass));
    let mut chosen = pick.unwrap_or_else(|| suggested.unwrap_or(cx.job.profile.subtype));
    if let Some(st) = likely_buttons(ui, likely) {
        (pick, chosen) = (Some(st), st);
        actions.push(Action::DecideAndAdvance(Answer::Subtype(st)));
    }
    let mut controls = |ui: &mut egui::Ui| {
        let r = egui::ComboBox::from_id_salt(id)
            .selected_text(subtype_label(chosen))
            .show_ui_036(ui, |ui| {
                for (heading, members) in offered_groups(cx.target, grass) {
                    ui.label(egui::RichText::new(heading).weak());
                    for st in members {
                        if super::type_picker::choice(
                            ui,
                            st,
                            chosen == st,
                            crate::model::labels::type_info(st).label,
                            cx.target.lock(st),
                        ) {
                            chosen = st;
                            pick = Some(st);
                        }
                    }
                }
            })
            .response;
        super::helper_panel::named(
            &r,
            egui::Role::ComboBox,
            "Type for this texture",
            Some(&subtype_label(chosen)),
        );
        chosen
    };
    let confirm_button = |ui: &mut egui::Ui, st| {
        let locked = cx.target.lock(st);
        ui.add_enabled(locked.is_none(), egui::Button::new("Confirm"))
            .on_disabled_hover_text(locked.unwrap_or_default())
            .clicked()
    };
    let confirm = match left {
        Some(left) => {
            let mut ok = false;
            decision_row(ui, left, "", |ui, w| {
                let shown = control_slot(ui, w, &mut controls);
                ok = confirm_button(ui, shown);
            });
            ok
        }
        None => {
            ui.horizontal(|ui| {
                let shown = controls(ui);
                confirm_button(ui, shown)
            })
            .inner
        }
    };
    if confirm {
        actions.push(Action::DecideAndAdvance(Answer::Subtype(chosen)));
    }
    ui.data_mut(|d| d.insert_temp(id, pick));
}

/// One line per packed channel, from the job's `pack.r` … `pack.a` provenance, under the Channels header.
fn channels(ui: &mut egui::Ui, job: &ResolvedJob) {
    for (ch, name) in [("r", "R"), ("g", "G"), ("b", "B"), ("a", "A")] {
        if let Some(p) = job.provenance.get(&format!("pack.{ch}")) {
            ui.label(format!("{name}: {}", channel_text(&p.to_string())));
        }
    }
}

/// A failed texture's line (Note FB8: the sentences, not the codes; the codes are the label's hover).
fn error_text(codes: &[Code]) -> String {
    format!(
        "Error: {}",
        codes
            .iter()
            .map(|c| code_line(*c))
            .collect::<Vec<_>>()
            .join("; ")
    )
}

fn error_codes(codes: &[Code]) -> String {
    codes
        .iter()
        .map(|c| c.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Why `sdc.toml` cannot take an edit, when its file is read-only.
/// Item 9: the meshes that use this texture, winner first, from the scan database (read off the UI thread).
fn used_by(ui: &mut egui::Ui, model: &mut AppModel, key: &str, actions: &mut Vec<Action>) {
    let Some(u) = model.used_by_for(key) else {
        return;
    };
    // A read still outstanding (or a scan since the answer) leaves the answer on screen for context, but nothing
    // that acts on it: its copy ids may not exist any more, in this store or in the one Meshes reads.
    // While a scan is unsettled the store is being rewritten and no read runs: the links say so, not "reading".
    let unsettled = model.scan_store_unsettled;
    let reading = !unsettled
        && (model.used_by.pending.is_some() || model.used_by.stale || model.meshes_rows_loading);
    // `MeshesModel::store_path` and `AppModel::scan_db` are the one value (`SdcApp::new` copies it, nothing sets
    // either again), so a plain comparison cannot differ by spelling.
    let other_store = u
        .as_ref()
        .is_some_and(|u| model.meshes_store.as_ref().is_some_and(|s| *s != u.store));
    let why_off = if unsettled {
        Some(USED_BY_SCAN_WHY)
    } else if reading {
        Some(USED_BY_READING_WHY)
    } else if other_store {
        Some(USED_BY_OTHER_STORE_WHY)
    } else {
        None
    };
    let title = match &u {
        Some(u) => crate::model::used_by::header_line(u.total_copies),
        None => "Used by meshes".to_string(),
    };
    // The list's open state is not a setting: egui temp data, closed at start (planner's call, plan Task 4).
    let open_id = used_by_open_id();
    let open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let head = GroupHead {
        title: &title,
        summary: "",
        summary_hover: None,
        changed: false,
        problem: None,
    };
    let r = collapsing_group(ui, "used-by-meshes", &head, open, false, |ui| {
        let Some(u) = u else {
            ui.weak("Reading the scan database…");
            return;
        };
        if let Some(e) = &u.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        if u.rows.is_empty() && u.error.is_none() {
            ui.weak(format!("No mesh of the latest scan uses {}.", u.tex));
        }
        for r in &u.rows {
            used_by_group(ui, r, &u.store, why_off, actions);
        }
        if u.more > 0 {
            ui.weak(crate::model::used_by::more_line(u.more));
        }
        // The row facts are per copy above; this is the texture-wide filter.
        if reading {
            let link = ui.add_enabled(false, egui::Link::new("Reading meshes..."));
            link.on_disabled_hover_text(USED_BY_READING_WHY);
        } else if !u.rows.is_empty() {
            let link = ui.add_enabled(why_off.is_none(), egui::Link::new("Show all in Meshes"));
            match why_off {
                Some(why) => {
                    link.on_disabled_hover_text(why);
                }
                None => {
                    if link.clicked() {
                        // Note GC: app.rs switches the view
                        actions.push(Action::ShowAllInMeshes(u.tex.clone()));
                    }
                }
            }
        }
    });
    if r.toggled {
        ui.data_mut(|d| d.insert_temp(open_id, !open));
    }
}

/// Where the Used by header keeps its open flag.
fn used_by_open_id() -> egui::Id {
    static ID: std::sync::OnceLock<egui::Id> = std::sync::OnceLock::new();
    *ID.get_or_init(|| egui::Id::unique("used-by-meshes"))
}

/// Why they are off while a scan runs, or after one that did not finish.
const USED_BY_SCAN_WHY: &str =
    "A scan is running or did not finish, so this list may change. These links work once a scan has finished.";
/// Why the Used-by links are off while the list is being read.
const USED_BY_READING_WHY: &str =
    "The mesh list is still being read. These links work once it has finished.";
/// Why they are off when Meshes reads another scan database than this list.
const USED_BY_OTHER_STORE_WHY: &str =
    "Meshes shows another scan database than this list was read from.";

/// One NIF in one mod name: its path (cut in the middle when it does not fit, the whole path on hover and in the
/// accessible name), then each copy with its own facts and its own shape links. A group of several copies shows no
/// row-level priority or rank: its copies come from different origins.
fn used_by_group(
    ui: &mut egui::Ui,
    r: &crate::model::used_by::MeshUser,
    store: &std::path::Path,
    why_off: Option<&str>,
    actions: &mut Vec<Action>,
) {
    use crate::model::used_by::{user_line, DECIDED_ALPHA, DECIDED_ALPHA_HOVER};
    let glyph = ui.fonts_mut(|f| f.glyph_width(&egui::TextStyle::Body.resolve(ui.style()), '0'));
    let chars = (ui.available_width() / glyph).floor().max(12.0) as usize;
    let cut = super::header::elide_middle(&r.nif, chars);
    let elided = cut != r.nif;
    let label = ui.add(
        egui::Label::new(&cut)
            .truncate()
            .show_tooltip_when_elided(!elided),
    );
    // The whole path is the name whether or not our cut applied: egui may still end-truncate a path it did not cut.
    label.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &r.nif));
    if elided {
        label.on_hover_text(&r.nif);
    }
    for c in &r.copies {
        ui.horizontal_wrapped(|ui| {
            ui.weak(user_line(&r.mod_name, c.priority, c.bsa));
            if let Some(by) = &c.overridden_by {
                // The same mod name in another root reads as nonsense bare: name the root as well.
                match c.overridden_root.as_ref().filter(|_| *by == r.mod_name) {
                    Some(root) => {
                        let cut = super::header::elide_middle(root, 40);
                        let shown = format!("(overridden by {by} at {cut})");
                        let full = format!("(overridden by {by} at {root})");
                        let l = ui.weak(&shown);
                        if shown != full {
                            l.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Label, true, &full)
                            });
                            l.on_hover_text(&full);
                        }
                    }
                    None => {
                        ui.weak(format!("(overridden by {by})"));
                    }
                }
            }
            if c.decided_alpha {
                ui.colored_label(ui.visuals().warn_fg_color, DECIDED_ALPHA)
                    .on_hover_text(DECIDED_ALPHA_HOVER);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add_space(12.0);
            for (block, name) in &c.shapes {
                let shown = name.clone().unwrap_or_else(|| format!("Shape {block}"));
                let accessible = format!(
                    "Open {} at {shown} (copy {}, block {block})",
                    r.nif, c.copy_id
                );
                let on = why_off.is_none();
                let link = ui.add_enabled(on, egui::Link::new(&shown));
                link.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, on, &accessible));
                match why_off {
                    Some(why) => {
                        link.on_disabled_hover_text(why);
                    }
                    None => {
                        let clicked = link.clicked();
                        link.on_hover_text(format!(
                            "Open this mesh in Meshes with {shown} selected."
                        ));
                        if clicked {
                            actions.push(Action::ShowMesh(crate::model::used_by::MeshPick {
                                store: store.to_path_buf(),
                                copy_id: c.copy_id,
                                block: *block,
                                shape: name.clone(),
                            }));
                        }
                    }
                }
            }
        });
    }
}

const REENCODE_HOVER: &str = "Decode it and encode it again with this project's settings. Block-compressed files lose some quality.";

/// Draw texture `key`'s settings on `surface`. The preview strip (`Surface::Strip`) keeps the decision box, the Format
/// row and the Alpha, Mipmaps and Compression groups, without provenance text.
pub fn draw(ui: &mut egui::Ui, model: &mut AppModel, key: &str, surface: Surface) {
    let compact = surface == Surface::Strip;
    // `panel_forced` rule 1: a new selection starts a new latch. Only the model's selection resets it, whichever key
    // this call draws (the centre and the strip draw two items in one frame). `draw_with_scan` observes it too, every
    // frame; this call covers a caller that draws the panel alone.
    model.observe_panel_selection();
    // The latch holds groups for this draw only when it is the selected item's (read once: every header uses it), and
    // only in the full settings: beside a picture a group stays as the user left it (Note RA14).
    let forced_here = surface == Surface::Centre
        && matches!(&model.selection, Selection::Item(k) if k == key)
        && model.panel_forced.item == key;
    let Some(item) = model.item(key) else {
        ui.weak("This texture is no longer in the plan.");
        return;
    };
    if let Some(h) = item.helper.clone() {
        return super::helper_panel::draw(ui, model, key, &h);
    }
    let (name, job_key, kind, status) = (
        item.name.clone(),
        item.job_key.clone(),
        item.kind,
        item.status.clone(),
    );
    // The texture's own list shows its check results, Info included (preflight K5, X3).
    let (decisions, warnings, mut job) = (
        item.decisions.clone(),
        model.item_messages(key),
        item.job.clone(),
    );
    let alpha = crate::model::items::alpha_asked(item);
    // Note HI14: while the alpha is asked, every row reads as Confirm would leave it. This clone is display only.
    if let (Some(j), Some(p)) = (job.as_mut(), alpha) {
        j.profile.alpha.policy = p;
    }
    let packed_output = match &status {
        ItemStatus::PackedInto(j) => model
            .items
            .iter()
            .find(|i| i.kind == ItemKind::Packed && &i.job_key == j)
            .map(|i| i.key.clone()),
        _ => None,
    };
    let busy = model.edit_busy();
    let read_only = model.project.as_ref().is_some_and(|p| p.read_only());
    // Note FK: the panel shows the last plan; until the edit's partial plan lands (Note FL: or its full plan, when it
    // has no partial) every edit control is off, as Problems' fix buttons are (CA12), so a click is not lost to a
    // stale view. A read-only `sdc.toml` gives its own reason first.
    let edit_off = model.fix_off();
    // Note FI3: why the re-encode button is off (read-only first), and whether it would write over its source. Only a
    // skipped DDS draws that button, so nothing else pays for the scan or the file-system check each frame.
    let skipped_dds = kind == ItemKind::Dds && job.is_none();
    let reencode_off = edit_off.clone().or_else(|| {
        skipped_dds
            .then(|| cached_blocker(ui.ctx(), model, key))
            .flatten()
    });
    let reencoding = model.reencode_on(key);
    let mut actions = vec![];
    if !compact {
        let views = crate::model::sets::views(model);
        let set_key = model.item(key).and_then(|i| i.set_key.as_deref());
        let owner = model
            .owner_index(key)
            .map(|i| views[i].key.as_str())
            .filter(|k| Some(*k) == set_key);
        if let Some(sk) = owner {
            let label = super::columns::set_label(&super::columns::export_prefix(model), sk);
            if ui.link(format!("← {label}")).clicked() {
                let key = sk.to_owned();
                model.select_set(&key);
            }
        }
        ui.heading(&name);
        ui.weak(if job_key.is_empty() { key } else { &job_key });
        // Note FI3: a DDS re-encoded by `sdc.toml` (it has a job, or failed at plan) offers the way back.
        if reencoding {
            let r = ui
                .add_enabled(edit_off.is_none(), egui::Button::new("Stop re-encoding"))
                .on_hover_text(
                    "Leave the DDS file as it is again: it is not written to the export.",
                );
            let r = match &edit_off {
                Some(why) => super::disabled_reason(r, why),
                None => r,
            };
            if r.clicked() {
                actions.push(Action::Reencode(false));
            }
        }
        // Review E20: under the heading, above the type row, so it is on the first screen.
        used_by(ui, model, key, &mut actions);
        ui.add_space(4.0);
    }
    // Note HI4 (DY17): any image can be made a helper from its Helper tick, one with no helper suffix too (HI15: one in
    // no set as well). A file the user unticked (`helper.role = "none"`) reads unticked, "set by you".
    let tick = (kind == ItemKind::Image && !compact).then(|| {
        let id = super::helper_panel::tick_id(model, key);
        HelperTick {
            id,
            on: ui.data(|d| d.get_temp(id)).unwrap_or(false),
            none: model
                .project
                .as_ref()
                .and_then(|p| p.effective_value(key, engine::helper::ROLE_FIELD))
                .is_some_and(|v| v == json!("none")),
        }
    });
    let mut cube_edits: super::cube_section::Edits = vec![];
    // Note FK3: with a job, each edit control waits on `edit_off` itself, so the headers stay usable read-only.
    ui.add_enabled_ui(!read_only || job.is_some(), |ui| match &job {
        None => {
            match &status {
                ItemStatus::Skipped(r) => ui.label(format!("Skipped: {r}")),
                ItemStatus::Failed(e) => ui.label(format!("Failed: {e}")),
                ItemStatus::PackedInto(j) => ui.label(format!("This map is packed into {j}.")),
                ItemStatus::Error(c) => ui.label(error_text(c)).on_hover_text(error_codes(c)),
                ItemStatus::NeedsDecision | ItemStatus::Ready => ui.label(""),
            };
            if kind == ItemKind::Dds {
                ui.label("Already a DDS file: it is left as it is and not written to the export.");
                // Note FI3: the S6 `reencode` selector from a button, not a hand edit.
                let mut hover = String::from(REENCODE_HOVER);
                if writes_into_source(ui.ctx(), model, key, &job_key) {
                    hover.push_str(" It cannot be written into the folder it comes from.");
                }
                let r = ui
                    .add_enabled(
                        reencode_off.is_none(),
                        egui::Button::new("Re-encode this file"),
                    )
                    .on_hover_text(hover);
                let r = match &reencode_off {
                    Some(why) => super::disabled_reason(r, why),
                    None => r,
                };
                if r.clicked() {
                    actions.push(Action::Reencode(true));
                }
            }
            if let Some(out) = packed_output {
                if ui.button("Show packed output").clicked() {
                    actions.push(Action::Select(out));
                }
            }
            // Note HI4: no Type group, so the Helper row stands alone and stays reachable (with the roles once ticked).
            if let Some(t) = &tick {
                egui::Grid::new(("helper-jobless", key))
                    .num_columns(3)
                    .show(ui, |ui| {
                        if edit_off.is_some() {
                            ui.disable();
                        }
                        if t.on {
                            let flow = || takes_flow(model, key);
                            helper_role_row(ui, key, &flow, &edit_off, &mut actions);
                        }
                        helper_tick_row(ui, t, &edit_off, &mut actions);
                    });
            }
        }
        Some(job) => {
            // Once per input change, not once per frame: every row, header and summary below reads this.
            let pc = panel_cache(ui.ctx(), surface, model, key, job, alpha);
            // `size_of` needs `&mut model`, which `cx` below keeps shared: ask now, draw the line in its place.
            let size = (!compact).then(|| model.size_of(key));
            let problems = texture_problems(ui.ctx(), surface, model, key);
            // Rule 2 (LQ5): the selected item's first draw after its job resolves (no open need of any kind: type, alpha,
            // cube layout ...) on a settled plan adds its problems' groups, once, so a problem the answer or the plan
            // raises opens its group.
            // Settled is `plan_wait`, not `fix_off`: a read-only `sdc.toml` keeps edits off, never navigation (LQ2).
            let settled = !model.plan_wait()
                && !matches!(job.status, engine::policy::JobStatus::Unresolved { .. });
            if forced_here && !model.panel_forced.filled && settled {
                model
                    .panel_forced
                    .groups
                    .extend(problems.groups.keys().copied());
                model.panel_forced.filled = true;
            }
            let forced = if forced_here {
                &model.panel_forced.groups
            } else {
                &NO_GROUPS
            };
            let cx = Ctx {
                key,
                epoch: model.folder_epoch,
                job,
                target: model.type_mode(),
                busy,
                compact,
                alpha_asked: alpha.is_some(),
                edit_off: edit_off.clone(),
                warnings: &warnings,
                surface,
                groups: &model.settings.texture_groups,
                forced,
                problem_groups: &problems.groups,
                summaries: &pc.summaries,
                reveal: (surface == Surface::Centre)
                    .then_some(model.nav.reveal_field.as_ref())
                    .flatten()
                    .filter(|q| q.item == key),
                facts: model
                    .item(key)
                    .and_then(|i| Some((i.source?, i.analysis.as_ref()?.alpha))),
                analysis: model.item(key).and_then(|i| i.analysis.as_deref()),
                retype: model.retype_for(key),
                mips: size.flatten().map(|s| s.mips),
                floor_stop: pc.floor_stop.as_deref(),
                ack_off: model.item(key).and_then(|i| model.ack_off(i)),
            };
            match &status {
                ItemStatus::Skipped(r) => {
                    ui.label(format!("Skipped: {r}"));
                }
                ItemStatus::Error(c) => {
                    ui.colored_label(ui.visuals().error_fg_color, error_text(c))
                        .on_hover_text(error_codes(c));
                }
                _ => {}
            }
            if !decisions.is_empty() {
                let likely = if decisions
                    .iter()
                    .any(|d| matches!(d, Decision::Subtype { .. }))
                {
                    cached_likely(ui, model, key)
                } else {
                    vec![]
                };
                decision_box(
                    ui,
                    &cx,
                    &decisions,
                    alpha,
                    &likely,
                    &problems.go_to,
                    &mut actions,
                );
            }
            let asks_type = decisions
                .iter()
                .any(|d| matches!(d, Decision::Subtype { .. }));
            let flow = || takes_flow(model, key);
            let tick = (tick.as_ref(), &flow as &dyn Fn() -> bool);
            let green = pc.green.as_ref();
            first_screen(ui, &cx, &pc.views, tick, !asks_type, green, &mut actions);
            if let Some(d) = job.profile.subtype.definition() {
                ui.label(format!("Set by {}.toml", d.id));
                for i in 0..4 {
                    if let Some(label) = crate::model::labels::lane(d, i) {
                        if let Some(pk) = job.displayed_pack() {
                            let value = crate::model::pack_fills::packed_lane(
                                &pk.channels[i],
                                d.neutral[i],
                            );
                            ui.label(format!("{label}  {value}"));
                        } else {
                            ui.label(label);
                        }
                    }
                }
            }
            if let Some(size) = size {
                size_line(ui, size, || model.dims_pending_for(key));
                first_screen_problems(ui, &problems.rows, &problems.lines, &mut actions);
            }
            // Panel order is `PanelGroup::ALL`; Sources is drawn last, after this closure (a jobless texture has it too).
            for g in PanelGroup::ALL {
                match g {
                    PanelGroup::Sources => {}
                    PanelGroup::Cubemap if !compact => {
                        // Draws nothing unless the item is a cube map (`cube_section`'s own check), from the cached
                        // views, which hold a cube's rows.
                        let open = group_open(&cx, g);
                        let (edits, toggled, taken) = super::cube_section::cube_section(
                            ui,
                            model,
                            &cx,
                            &pc.views,
                            &group_head(&cx, g),
                            open,
                            cx.forced.contains(&g),
                        );
                        if toggled {
                            actions.push(Action::SetGroupOpen(g, !open));
                        }
                        if taken {
                            actions.push(Action::RevealTaken);
                        }
                        cube_edits = edits;
                    }
                    PanelGroup::Channels
                        if !compact
                            && kind == ItemKind::Packed
                            && !job.profile.subtype.is_custom() =>
                    {
                        grouped(ui, &cx, g, &mut actions, |ui, _| channels(ui, job));
                    }
                    PanelGroup::Cubemap | PanelGroup::Channels => {}
                    g if !compact || STRIP_GROUPS.contains(&g) => {
                        group_section(ui, &cx, g, &pc.views, &mut actions);
                    }
                    _ => {}
                }
            }
        }
    });
    for (k, f, v) in cube_edits {
        match v {
            Some(v) => model.set_cube_field(&k, &f, v),
            None => model.clear_field(&k, &f),
        }
    }
    if !compact {
        // Note JI3: the preset inspector, folded by default, last.
        let g = PanelGroup::Sources;
        // `Ctx` is gone here, so the header reads the same two inputs through `open_with`, the rule `group_open` is.
        let forced = if forced_here {
            &model.panel_forced.groups
        } else {
            &NO_GROUPS
        };
        let open = open_with(&model.settings.texture_groups, forced, g);
        let instant = forced.contains(&g);
        let head = GroupHead {
            title: g.title(),
            summary: panel_groups::SOURCES_SUMMARY,
            summary_hover: None,
            changed: false,
            problem: None,
        };
        if super::inspector_section::section(ui, model, key, &head, open, instant) {
            actions.push(Action::SetGroupOpen(g, !open));
        }
    }
    for a in actions {
        match a {
            Action::Set("format", v) => {
                if let Ok((f, t)) = serde_json::from_value::<(Format, ColorTag)>(v) {
                    model.set_format(key, f, t);
                }
            }
            // Note NS8: a pick is written as it is, so DirectX beats an OpenGL that a preset or a rule gives.
            Action::Set(f, v) if f == GREEN_FIELD.0 => {
                if let Ok(g) = serde_json::from_value(v) {
                    model.decide(key, Answer::Green(g));
                }
            }
            Action::Set(f, v) => model.set_field(key, f, v),
            Action::Clear(f) => model.clear_field(key, f),
            Action::Decide(a) => model.decide(key, a),
            Action::DecideAndAdvance(a) => model.decide_and_advance(key, a),
            Action::Select(k) => model.select_item(&k),
            Action::ShowMesh(p) => model.show_mesh = Some(p),
            Action::ShowAllInMeshes(t) => model.show_in_meshes = Some(t),
            Action::Reencode(on) => model.set_reencode(&[key.to_string()], on),
            Action::HelperRole(r) => {
                let id = super::helper_panel::tick_id(model, key);
                ui.data_mut(|d| d.remove_temp::<bool>(id));
                model.set_helper_role(key, r);
            }
            Action::SetGroupOpen(g, open) => set_group_open(model, g, open),
            Action::OpenProblems(Some(target)) => model.open_set_problems(target),
            Action::OpenProblems(None) => model.open_problems(None),
            Action::RevealTaken => model.nav.reveal_field = None,
            Action::GoTo(field) => model.go_to_field(key, field, ui.ctx().cumulative_pass_nr()),
        }
    }
}

/// Item 22 (DECISIONS AG118): the DDS this texture writes: format, size after any resize, mips, bytes. A compressed
/// size is also its video memory.
/// `pending` is asked only for an unknown size: it scans every waiting file (Note NW12).
fn size_line(
    ui: &mut egui::Ui,
    size: Option<crate::model::out_size::SizeEst>,
    pending: impl FnOnce() -> bool,
) {
    use crate::model::{fields::format_name, out_size::human};
    match size {
        Some(e) => {
            ui.label(format!(
                "Output: {} · {}×{} · {} mips · {} ≈ VRAM",
                format_name(e.format),
                e.width,
                e.height,
                e.mips,
                human(e.chain_bytes)
            ))
            .on_hover_text(format!(
                "{} bytes of mip data + {} bytes of header = {} bytes on disk",
                e.chain_bytes,
                e.header_bytes,
                e.file_bytes()
            ));
        }
        None => {
            ui.weak(size_unknown_text(pending()));
        }
    }
}

/// While the source sizes are still being read the size is not unknown, only late (Note NW12).
pub(super) fn size_unknown_text(pending: bool) -> &'static str {
    if pending {
        "Reading the source size…"
    } else {
        "Output size unknown: the source size could not be read."
    }
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static SAME_FILE_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `engine::dds::same_file` calls the re-encode hover has made on this thread (tests: a settled frame makes at most one a second).
#[cfg(feature = "test-hooks")]
pub fn same_file_calls() -> u64 {
    SAME_FILE_CALLS.get()
}

/// How long a same-file answer is reused: the hover text is presentation only, the re-encode checks the paths itself.
const SAME_FILE_TTL: f64 = 1.0;

/// Whether re-encoding DDS `key` would write over its own source (Note FI3): the output path is the input's file. The
/// check reads the file system, and the button's accessible description needs it on every frame, so it is kept for
/// `SAME_FILE_TTL` per (key, job key) and items revision (a landing that moves the output root advances it).
fn writes_into_source(ctx: &egui::Context, model: &AppModel, key: &str, job_key: &str) -> bool {
    let id = egui::Id::unique(("reencode-same-file", key, job_key));
    let now = ctx.input(|i| i.time);
    let rev = model.items_rev();
    if let Some((at, at_rev, same)) = ctx.data(|d| d.get_temp::<(f64, u64, bool)>(id)) {
        if at_rev == rev && now - at < SAME_FILE_TTL {
            return same;
        }
    }
    #[cfg(feature = "test-hooks")]
    SAME_FILE_CALLS.set(SAME_FILE_CALLS.get() + 1);
    let same = engine::dds::same_file(
        &model.item(key).map(|i| i.input.clone()).unwrap_or_default(),
        &model.sets_root().join(job_key),
    );
    ctx.data_mut(|d| d.insert_temp(id, (now, rev, same)));
    same
}
/// `AppModel::reencode_blocker`, kept for the items revision: it scans every item and the panel asks each frame.
fn cached_blocker(ctx: &egui::Context, model: &AppModel, key: &str) -> Option<String> {
    let id = egui::Id::unique(("reencode-blocker", key));
    let rev = model.items_rev();
    if let Some((r, answer)) = ctx.data(|d| d.get_temp::<(u64, Option<String>)>(id)) {
        if r == rev {
            return answer;
        }
    }
    let answer = model.reencode_blocker(key);
    ctx.data_mut(|d| d.insert_temp(id, (rev, answer.clone())));
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_line_says_reading_while_sizes_are_pending() {
        assert_eq!(size_unknown_text(true), "Reading the source size…");
        assert_eq!(
            size_unknown_text(false),
            "Output size unknown: the source size could not be read."
        );
    }

    /// T20: over a mixed value every typed number is one edit, the one the slider stands on too; text that is no number
    /// is none, and neither is `inf` or `nan`, over a mixed value or a single one.
    #[test]
    fn a_number_typed_over_mixed_is_one_edit() {
        use egui_kittest::kittest::Queryable as _;
        let typed_over = |mixed: bool, text: &str, end: egui::Key| {
            let draw = move |ui: &mut egui::Ui, out: &mut Vec<u32>| {
                let id = egui::Id::unique("t");
                out.extend(commit_slider(ui, false, id, 128, 0..=255, "t", mixed).0);
            };
            let mut h = egui_kittest::Harness::builder()
                .with_context_setup(|ctx| {
                    crate::fonts::install_system_fonts(ctx).expect("system fonts");
                })
                .build_ui_state(draw, vec![]);
            h.run();
            h.get_by_role(egui::accesskit::Role::SpinButton).focus();
            h.run();
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.event(egui::Event::Text(text.into()));
            h.run();
            h.key_press(end);
            h.run();
            h.state().clone()
        };
        for text in ["nan", "inf", "-inf", "1e999"] {
            for mixed in [true, false] {
                let out = typed_over(mixed, text, egui::Key::Enter);
                assert!(out.is_empty(), "{text}, mixed {mixed}: {out:?}");
            }
        }
        assert_eq!(typed_over(false, "200", egui::Key::Enter), [200]);
        let typed = |text: &str, end: egui::Key| typed_over(true, text, end);
        assert_eq!(typed("200", egui::Key::Enter), [200]);
        assert_eq!(typed("128", egui::Key::Enter), [128]);
        assert!(typed("x", egui::Key::Enter).is_empty());
        assert!(typed("128", egui::Key::Escape).is_empty());
    }
}
