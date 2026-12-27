//! PGPatcher settings controls (M3b spec §4.3–4.5): the main groups for a set, and the advanced keys under
//! "Advanced TruePBR settings". Drawing only; edits go through `AppModel::set_json_value` after drawing.
use crate::look::Combo036 as _;
use crate::model::auto_flags::{auto_flags_for, hint, resolved_for};
use crate::model::sets::{feature_slots, is_pbr_grass, views, SetView, SlotFill, SlotKind};
use crate::model::AppModel;
use crate::pgp::alpha::{AlphaFlags, BLEND_MODES, DEFAULT_FLAGS, DEFAULT_THRESH, TEST_FUNCS};
use crate::pgp::prefix::subsurface_pitfalls;
use crate::pgp::schema::{grass_ignores, spec, Group, KeyKind, KeySpec, NumRange, KEYS};
use crate::pgp::settings::{
    blocked_by, feature_key, feature_on, mesh_fallback, number_default, rgb_default, rgb_of,
    start_number, sub_edits, sub_mode, subsurface_group_open, Feature, Settings, SubMode,
    FEATURE_KEYS, FOLIAGE_KEY, MESH_FALLBACK_KEYS, MESH_VALUE, RGB_MAX,
};
use crate::pgp::writer::{live, FIXED_NUMBERS};
use eframe::egui;
use engine::sets::same_id;
use serde_json::{json, Value};

type Edit = (String, Option<Value>);

/// Fuzz and a coat normal cannot be in the same set (owner, 2026-10-10).
const FUZZ_BLOCKED_BY_COAT: &str = "off: the set has a coat normal (_cnr)";
const COAT_NORMAL_BLOCKED_BY_FUZZ: &str = "off: the set has a fuzz texture (_f)";

/// `glint` and `fuzz` (the Object rows) are switched by `glint_on` / `fuzz_on`; every other key is its own switch.
pub(crate) fn edit_key(key: &str) -> &str {
    match key {
        "glint" => "glint_on",
        "fuzz" => "fuzz_on",
        k => k,
    }
}

fn feature_of(key: &str) -> Option<Feature> {
    let key = edit_key(key);
    FEATURE_KEYS
        .iter()
        .find(|(_, k)| *k == key)
        .map(|(f, _)| *f)
}

/// The feature's display name: its switch key without the GUI-only `_on`.
fn feature_name(f: Feature) -> &'static str {
    feature_key(f).trim_end_matches("_on")
}

fn group_open(g: Group, own: &Settings) -> bool {
    if g == Group::Subsurface {
        return subsurface_group_open(own);
    }
    let Some(f) = group_feature(g) else {
        return true;
    };
    live(own, f)
}

fn group_feature(g: Group) -> Option<Feature> {
    Some(match g {
        Group::Emissive => Feature::Emissive,
        Group::Parallax => Feature::Parallax,
        Group::Multilayer => Feature::Multilayer,
        Group::Glint => Feature::Glint,
        Group::Fuzz => Feature::Fuzz,
        _ => return None,
    })
}

/// Note FC9 (CC9/CC10): a feature that is on but blocked reads `{state}, blocked by {x}` in amber in its header, not
/// "off". Of two exclusive features switched on by hand, the one the writer writes (`live`) reads as plain on and open;
/// the group of the other opens only for values it still holds (`kept_unused`).
fn blocked_head(
    v: &egui::Visuals,
    f: Feature,
    s: &Settings,
    state: &str,
) -> Option<egui::RichText> {
    if live(s, f) {
        return None;
    }
    let by = blocked_by(s, f)?;
    Some(
        egui::RichText::new(format!("{state}, blocked by {}", feature_name(by)))
            .color(v.warn_fg_color),
    )
}

/// Note FM33: what a card (or the Displacement scale row) says while its feature is off but the JSON still holds its
/// values. The values stay as written; the writer skips them.
pub(crate) const KEPT_NOT_USED: &str = "kept, not used";

/// Note FM33: a value of a feature that is off or blocked, still in the set's JSON (`false` is no value). Both
/// TruePBR editors read this one rule.
pub(crate) fn kept_unused(k: &KeySpec, c: &Ctx) -> bool {
    (group_feature(k.group).is_some() || k.group == Group::Subsurface)
        && c.own
            .get(edit_key(k.key))
            .is_some_and(|v| *v != Value::Bool(false))
        && !group_open(k.group, &c.eff)
}

/// The "kept, not used" line; `what` is its hover.
pub(crate) fn kept_line(ui: &mut egui::Ui, what: &str) {
    ui.label(egui::RichText::new(KEPT_NOT_USED).small())
        .on_hover_text(what);
}

fn group_title(g: Group) -> &'static str {
    match g {
        Group::Match => "Match",
        Group::Material => "Material",
        Group::Features => "Features",
        Group::Emissive => "Emissive settings",
        // No card: Displacement scale is a row of Material while Parallax is on (Note FM33).
        Group::Parallax => unreachable!("Parallax has no group; its row is drawn in Material"),
        Group::Subsurface => "Subsurface",
        Group::Multilayer => "Coat",
        Group::Glint => "Glint settings",
        Group::Fuzz => "Fuzz settings",
        Group::Vertex => "Vertex colours and depth",
        Group::Alpha => "NiAlphaProperty",
        Group::Locks => "Texture locks",
        Group::Uv => "UV",
        Group::Slots => "Slots",
    }
}

/// The visual settings (F1 spec §4 header 1), in layout v2 A3's order. The advanced keys have their own groups.
const MAIN: [Group; 7] = [
    Group::Material,
    Group::Features,
    Group::Multilayer,
    Group::Subsurface,
    Group::Emissive,
    Group::Glint,
    Group::Fuzz,
];
const ADVANCED: [Group; 4] = [Group::Match, Group::Uv, Group::Vertex, Group::Locks];

pub(crate) struct Ctx<'a> {
    /// The set's own settings (there are no inherited ones: the `default` block is fixed).
    pub(crate) own: Settings,
    /// `own` with the keys the members switch on (DECISIONS AJ7); what the card shows and the writer writes.
    pub(crate) eff: Settings,
    /// The auto keys with why: a key here that `own` leaves unset shows "(auto)".
    auto: Vec<(&'static str, &'static str)>,
    /// Keys stored `true` that the members would switch on again if removed: unticking one stores `false` (AJ8).
    comes_back: Vec<&'static str>,
    set: &'a str,
    /// Why every control is disabled, when the sets document is read-only.
    pub(crate) read_only: Option<String>,
    coat_filled: bool,
    sub_filled: bool,
    tree_anim: Option<bool>,
    fuzz_filled: bool,
    /// PBR grass design §4.3: the set is `pbr_grass`, so the keys grass ignores are not drawn.
    pub(crate) grass: bool,
    /// The set's locked slots: a locked slot command shows no remove button (DECISIONS AF6).
    pub(crate) locks: std::collections::BTreeSet<u8>,
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static CONTEXT_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How often this thread built a set's `Ctx` (tests: a folded JSON entry builds none).
#[cfg(feature = "test-hooks")]
pub fn context_builds() -> usize {
    CONTEXT_BUILDS.get()
}

pub(crate) fn context<'a>(model: &AppModel, set: &'a str) -> Ctx<'a> {
    #[cfg(feature = "test-hooks")]
    crate::model::count_identity_work();
    let all = views(model);
    context_of(model, set, all.iter().find(|v| same_id(&v.id, set)))
}

/// `context` for a caller that already holds the set's view (skips the linear id search).
pub(crate) fn context_of<'a>(model: &AppModel, set: &'a str, v: Option<&SetView>) -> Ctx<'a> {
    #[cfg(feature = "test-hooks")]
    CONTEXT_BUILDS.set(CONTEXT_BUILDS.get() + 1);
    let filled =
        |v: &SetView, s: SlotKind| feature_slots(v).get(&s).is_some_and(SlotFill::is_filled);
    let read_only = model.sets_read_only_reason();
    let own: Settings = v.as_ref().map(|v| v.settings.clone()).unwrap_or_default();
    let ss = v.as_ref().map(|v| hint(model, v)).unwrap_or_default();
    let auto = v
        .as_ref()
        .map(|v| auto_flags_for(v.json, feature_slots(v), &own, &ss))
        .unwrap_or_default();
    let comes_back = v.as_ref().map_or_else(Vec::new, |v| {
        let on = own.iter().filter(|(_, x)| **x == Value::Bool(true));
        on.filter_map(|(k, _)| {
            let mut without = own.clone();
            without.remove(k);
            let mut auto = auto_flags_for(v.json, feature_slots(v), &without, &ss).into_iter();
            auto.find(|(a, _)| *a == k.as_str()).map(|(a, _)| a)
        })
        .collect()
    });
    let eff = v
        .as_ref()
        .map(|v| resolved_for(v.json, feature_slots(v), &own, &ss))
        .unwrap_or_else(|| own.clone());
    Ctx {
        locks: v.as_ref().map(|v| v.locks.clone()).unwrap_or_default(),
        coat_filled: v.as_ref().is_some_and(|v| filled(v, SlotKind::Coat)),
        fuzz_filled: v.as_ref().is_some_and(|v| filled(v, SlotKind::Fuzz)),
        grass: v.is_some_and(is_pbr_grass),
        sub_filled: v.as_ref().is_some_and(|v| filled(v, SlotKind::Subsurface)),
        tree_anim: ss.tree_anim,
        own,
        eff,
        auto,
        comes_back,
        set,
        read_only,
    }
}

/// The TruePBR box of set `set` (F1 spec §4): the visual settings and Advanced TruePBR settings. The set
/// panel draws the two halves itself, with the CS PBR records between them (layout v2 A3, K12).
pub fn panel(ui: &mut egui::Ui, model: &mut AppModel, set: &str) {
    panel_main(ui, model, &context(model, set));
    panel_advanced(ui, model, &context(model, set));
}

pub(super) fn panel_of(ui: &mut egui::Ui, model: &mut AppModel, v: &SetView) {
    panel_main(ui, model, &context_of(model, &v.id, Some(v)));
    advanced_of(ui, model, v);
}

pub(super) fn advanced_of(ui: &mut egui::Ui, model: &mut AppModel, v: &SetView) {
    let active = model.resolved_selection();
    panel_advanced(
        ui,
        model,
        &if let Some(now) = active.view().filter(|now| now.id == v.id) {
            context_of(model, &v.id, Some(now))
        } else {
            context(model, &v.id)
        },
    );
}

/// A group header's value (layout v2 A3).
fn value(s: impl Into<String>) -> Option<egui::RichText> {
    Some(egui::RichText::new(s).weak())
}

/// The visual settings, each a framed group; a header carries a value only where one shows nowhere else
/// (layout v2 A3, C14).
pub(super) fn panel_main(ui: &mut egui::Ui, model: &mut AppModel, c: &Ctx<'_>) {
    let mut edits: Vec<Edit> = vec![];
    for g in MAIN {
        let mut keys: Vec<&KeySpec> = KEYS
            .iter()
            .filter(|k| {
                k.group == g && !k.advanced && k.kind != KeyKind::Slot && !is_sub_key(k.key)
            })
            .filter(|k| !(c.grass && grass_ignores(k.key)))
            .collect();
        // Note FM33: Parallax has no card. Its Displacement scale is a row of Material, under Roughness scale, while
        // Parallax is on, or while the JSON still holds the value (then with the "kept, not used" line).
        let mut disp_kept = false;
        if g == Group::Material && !c.grass {
            if let Some(d) = spec("displacement_scale") {
                if group_open(Group::Parallax, &c.eff) || kept_unused(d, c) {
                    disp_kept = kept_unused(d, c);
                    keys.push(d);
                }
            }
        }
        // The selector keeps Subsurface even when grass leaves it no rows.
        if keys.is_empty() && g != Group::Subsurface {
            continue;
        }
        // Material and Features are always "open"; a feature group is open while on and not blocked.
        let on = group_open(g, &c.eff);
        // Note FM33: a feature's card shows while the feature is on (blocked included: its header says so) or while the
        // JSON still holds its values. Subsurface holds its own switch (the selector), so it stays.
        let kept = keys.iter().any(|k| kept_unused(k, c));
        if let Some(f) = group_feature(g) {
            if !on && !kept && !feature_on(&c.eff, f) {
                continue;
            }
        }
        // C14 (Note FB2): a state shows once. The four feature groups say none: their Features tick is always drawn.
        // Subsurface has no tick, its selector sits in the body, so its mode shows in the header only while the group is
        // really closed (`group_closed_value`). The amber reason a feature that is on (in the JSON or by its files) is
        // blocked shows open or closed (CC10): it is a reason, not a repeat.
        let (head, closed_head) = match g {
            Group::Subsurface => {
                let mode = sub_mode(&c.eff);
                let blocked = (mode != SubMode::Off)
                    .then(|| {
                        blocked_head(ui.visuals(), Feature::Subsurface, &c.eff, sub_text(mode))
                    })
                    .flatten();
                (blocked, value(sub_text(mode)))
            }
            _ => (
                group_feature(g)
                    .filter(|f| feature_on(&c.eff, *f))
                    .and_then(|f| blocked_head(ui.visuals(), f, &c.eff, "on")),
                None,
            ),
        };
        // K16: the id carries the state, so a group opens when its feature turns on and closes when it turns off.
        super::group::group_closed_value(
            ui,
            ("pgp", g as u8, on, kept, c.set),
            group_title(g),
            (head, closed_head),
            on || kept,
            |ui| {
                if g == Group::Subsurface {
                    subsurface_selector(ui, c, &mut edits);
                }
                // A kept group shows its stored values too, so they can be seen and reset without ticking the feature.
                if kept && !on {
                    kept_line(
                        ui,
                        "These values stay in the JSON; the writer skips them while the feature is off",
                    );
                }
                if on || kept {
                    key_grid(ui, c, "pgp", g, &keys, &mut edits);
                }
                if disp_kept {
                    kept_line(
                        ui,
                        "Displacement scale: Parallax is off, so it is not written",
                    );
                }
            },
        );
    }
    alpha_section(ui, c, &mut edits);
    model.set_json_from_control(c.set, edits);
}

/// Advanced TruePBR settings: the keys most sets never need, collapsed.
pub(super) fn panel_advanced(ui: &mut egui::Ui, model: &mut AppModel, c: &Ctx<'_>) {
    let mut edits: Vec<Edit> = vec![];
    // Note FC3 (P13): `Fix path` on a field in here opens the group (only while the one-shot request lives). Of the
    // path keys only `rename` is in here; `match1`-`match8` are in the Match row (Note FC14).
    let asked = focus_request(ui.ctx()).is_some_and(|(s, k)| s == c.set && k == "rename");
    super::group::group_with(
        ui,
        ("pgp-advanced", c.set),
        "Advanced TruePBR settings",
        None,
        false,
        asked,
        |ui| {
            #[cfg(feature = "test-hooks")]
            ui.data_mut(|d| {
                d.insert_temp(
                    egui::Id::unique("advanced-observed-parallax"),
                    feature_on(&c.eff, Feature::Parallax),
                )
            });
            for g in ADVANCED {
                if !group_open(g, &c.eff) {
                    continue;
                }
                let keys: Vec<&KeySpec> = KEYS
                    .iter()
                    .filter(|k| k.group == g && k.advanced)
                    .filter(|k| !(c.grass && grass_ignores(k.key)))
                    // PGPatcher deprecates `path_contains`: only a set that has one keeps its box (Note IZ2).
                    .filter(|k| k.key != "path_contains" || c.own.contains_key(k.key))
                    .collect();
                group(ui, c, "pgp-adv", g, &keys, &mut edits);
            }
        },
    );
    model.set_json_from_control(c.set, edits);
}

/// Subsurface keys the selector owns instead of the generic rows.
fn is_sub_key(k: &str) -> bool {
    k == "subsurface" || k == FOLIAGE_KEY
}

fn sub_text(mode: SubMode) -> &'static str {
    match mode {
        SubMode::Off => "Off",
        SubMode::Standard => "Standard",
        SubMode::Foliage => "Foliage",
        SubMode::Conflict => "Standard + Foliage (conflict)",
    }
}

/// "Subsurface: Off / Standard / Foliage" (owner, 2026-10-14; DECISIONS AG101): one choice, one key. Auto (AG102) and
/// the pitfalls (AG104) show beside it.
fn subsurface_selector(ui: &mut egui::Ui, c: &Ctx, edits: &mut Vec<Edit>) {
    let mode = sub_mode(&c.eff);
    let set_by_hand = c.own.contains_key("subsurface") || c.own.contains_key(FOLIAGE_KEY);
    let auto = c
        .auto
        .iter()
        .find(|(k, _)| is_sub_key(k))
        .map(|(_, why)| *why)
        .filter(|_| !set_by_hand);
    let reason = c.read_only.clone().or_else(|| {
        blocked_by(&c.eff, Feature::Subsurface)
            .filter(|_| mode == SubMode::Off)
            .map(|b| format!("off: {} is on", feature_name(b)))
    });
    // The group's title names the row (layout v2 A3), so the combo has no label of its own.
    ui.horizontal(|ui| {
        let r = ui.add_enabled_ui(reason.is_none(), |ui| {
            let r = egui::ComboBox::from_id_salt(("pgp-subsurface", c.set))
                .selected_text(sub_text(mode))
                .show_ui_036(ui, |ui| {
                    for (m, l) in [
                        (SubMode::Off, "Off"),
                        (SubMode::Standard, "Standard"),
                        (SubMode::Foliage, "Foliage"),
                    ] {
                        // An auto value can be pinned: choosing it stores it (AG110).
                        if ui.selectable_label(mode == m, l).clicked()
                            && (mode != m || !set_by_hand)
                        {
                            for (k, v) in sub_edits(m, c.sub_filled) {
                                edits.push((k.to_string(), v));
                            }
                        }
                    }
                })
                .response;
            super::name_input(r, "Subsurface mode");
        });
        if let Some(why) = reason {
            r.response.on_disabled_hover_text(why);
        }
        if let Some(why) = auto {
            ui.label(egui::RichText::new("(auto)").small())
                .on_hover_text(why);
        } else if set_by_hand
            && c.read_only.is_none()
            && ui
                .small_button("reset")
                .on_hover_text("Remove this setting (the default applies)")
                .clicked()
        {
            edits.push(("subsurface".into(), None));
            edits.push((FOLIAGE_KEY.into(), None));
        }
    });
    for w in subsurface_pitfalls(&c.eff, c.tree_anim) {
        ui.colored_label(ui.visuals().warn_fg_color, w);
    }
}

/// Hover text for a label that needs more than its name.
fn label_hover(key: &str) -> Option<&'static str> {
    match key {
        "coat_color" => Some("Flat coat tint; multiplied by the _s coat diffuse map when Coat diffuse is on"),
        "inner_uv_scale" => Some("UV scale of the inner layer (multilayer parallax). Visible only where the diffuse alpha is below 1 and an inner-layer texture is set"),
        _ => None,
    }
}

fn group(
    ui: &mut egui::Ui,
    c: &Ctx,
    salt: &str,
    g: Group,
    keys: &[&KeySpec],
    edits: &mut Vec<Edit>,
) {
    if keys.is_empty() {
        return;
    }
    ui.label(egui::RichText::new(group_title(g)).strong());
    key_grid(ui, c, salt, g, keys, edits);
}

/// A group's rows: label, control, reset.
fn key_grid(
    ui: &mut egui::Ui,
    c: &Ctx,
    salt: &str,
    g: Group,
    keys: &[&KeySpec],
    edits: &mut Vec<Edit>,
) {
    let (left, right) = (ui.cursor().left(), ui.max_rect().right());
    // Note RI4: the text boxes of a group stand beside their labels, or all under them.
    let texts = keys.iter().filter(|k| k.kind == KeyKind::Text);
    let labels = texts.map(|k| label_width(ui, k)).fold(0.0, f32::max);
    let gap = ui.spacing().item_spacing.x;
    let beside = right - left - labels - gap - RESET_W;
    let under = beside < TEXT_LEAST;
    let width = if under {
        // The Grid keeps its second column, empty then, as wide as a button.
        right - left - gap - ui.spacing().interact_size.x - RESET_W
    } else {
        beside
    };
    let room = Room {
        right,
        // Whole, or egui rounds the box to another width when its text changes.
        text_w: width.clamp(TEXT_LEAST, TEXT_W).floor(),
        text_under: under,
    };
    egui::Grid::new((salt, g as u8, c.set))
        .num_columns(3)
        .show(ui, |ui| {
            for k in keys {
                row(ui, k, c, room, edits);
                ui.end_row();
            }
        });
    ui.add_space(6.0);
}

/// Passes a `Fix path` request lives: long enough for the view switch and the set editor to draw the field.
const FOCUS_PASSES: u64 = 10;

/// Note FC3 (P13): the live `Fix path` request (set id, field), one-shot: it is dropped once taken or after
/// `FOCUS_PASSES`, so it never holds the Advanced group open.
pub(super) fn focus_request(ctx: &egui::Context) -> Option<(String, String)> {
    let id = egui::Id::unique(super::problems::FOCUS_FIELD);
    let (s, k, at) = ctx.data(|d| d.get_temp::<(String, String, u64)>(id))?;
    if ctx.cumulative_pass_nr() > at + FOCUS_PASSES {
        ctx.data_mut(|d| d.remove::<(String, String, u64)>(id));
        return None;
    }
    Some((s, k))
}

/// Note FC3 (P13): gives `r` the focus that `Fix path` or Edit match… asked for on this field of set `set`.
pub(super) fn take_focus(ui: &egui::Ui, r: &egui::Response, set: &str, key: &str) {
    if focus_request(ui.ctx()).is_some_and(|(s, k)| s == set && k == key) {
        ui.data_mut(|d| {
            d.remove::<(String, String, u64)>(egui::Id::unique(super::problems::FOCUS_FIELD))
        });
        r.request_focus();
        r.scroll_to_me(Some(egui::Align::Center));
    }
}

/// Why this key cannot be changed now, if it cannot. A key that is already on can always be turned off.
pub(crate) fn disabled_reason(k: &KeySpec, c: &Ctx) -> Option<String> {
    if let Some(why) = &c.read_only {
        return Some(why.clone());
    }
    let on = c.eff.get(edit_key(k.key)).and_then(Value::as_bool) == Some(true);
    if on {
        return None;
    }
    // The member reasons come first: a coat normal turns multilayer on, which would otherwise be the stated reason.
    match k.key {
        "fuzz" if c.coat_filled => return Some(FUZZ_BLOCKED_BY_COAT.into()),
        "coat_normal" if c.fuzz_filled => return Some(COAT_NORMAL_BLOCKED_BY_FUZZ.into()),
        _ => {}
    }
    feature_of(k.key)
        .and_then(|f| blocked_by(&c.eff, f))
        .map(|b| format!("off: {} is on", feature_name(b)))
}

/// The room a wrapping control leaves for its row's reset, set or not, so a reset that comes moves nothing.
const RESET_W: f32 = 48.0;
/// The room a label leaves for its row's control: the widest that doesn't wrap, "not set | on | off".
const CONTROL_W: f32 = 100.0;
/// With less room than this (a 3D settings window dragged narrow) a label stays on one line and its card scrolls.
const LABEL_LEAST: f32 = 100.0;

/// A text box's width, and the least that shows a readable part of a path.
const TEXT_W: f32 = 160.0;
const TEXT_LEAST: f32 = 120.0;

/// What a group's rows have to size their cells by.
#[derive(Clone, Copy)]
struct Room {
    right: f32,
    text_w: f32,
    /// The text boxes stand under their labels.
    text_under: bool,
}

fn label_width(ui: &egui::Ui, k: &KeySpec) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    super::paint_cached(ui.ctx(), super::font_key(ui, &font).with(k.label), || {
        super::text_width(ui, k.label, &font)
    })
}

/// A row's label. Note RI4: in the narrowest cards the longest labels wrap.
fn row_label(ui: &mut egui::Ui, k: &KeySpec, right: f32) {
    let least = CONTROL_W + RESET_W + 2.0 * ui.spacing().item_spacing.x;
    let room = right - ui.cursor().left() - least;
    let r = if label_width(ui, k) > room && room >= LABEL_LEAST {
        ui.vertical(|ui| {
            ui.set_max_width(room);
            ui.label(k.label)
        })
        .inner
    } else {
        ui.label(k.label)
    };
    r.on_hover_text(label_hover(k.key).unwrap_or(k.key));
}

/// One row: label, control, and reset, up to `room.right`. A disabled control says why on hover.
fn row(ui: &mut egui::Ui, k: &KeySpec, c: &Ctx, room: Room, edits: &mut Vec<Edit>) {
    let right = room.right;
    let key = edit_key(k.key);
    let auto = c.auto.iter().find(|(a, _)| *a == key).map(|(_, why)| *why);
    let auto_true = json!(true);
    let own = c.own.get(key).or(auto.map(|_| &auto_true));
    if matches!(k.kind, KeyKind::OnlyTrue | KeyKind::Object) {
        // The checkbox carries the label, so the label is the clickable part.
        ui.label("");
    } else if k.kind == KeyKind::Text && room.text_under {
        ui.vertical(|ui| {
            row_label(ui, k, right);
            row_control(ui, k, c, own, room, edits);
        });
        ui.label("");
    } else {
        row_label(ui, k, right);
    }
    if k.kind != KeyKind::Text || !room.text_under {
        row_control(ui, k, c, own, room, edits);
    }
    if let (None, Some(why)) = (c.own.get(key), auto) {
        ui.label(egui::RichText::new("(auto)").small())
            .on_hover_text(why);
    } else if own.is_some() && c.read_only.is_none() {
        if ui
            .small_button("reset")
            .on_hover_text("Remove this setting (the default applies)")
            .clicked()
        {
            edits.push((key.to_string(), None));
        }
    } else {
        ui.label("");
    }
}

/// A row's control, off with its reason on hover while the key can't be changed.
fn row_control(
    ui: &mut egui::Ui,
    k: &KeySpec,
    c: &Ctx,
    own: Option<&Value>,
    room: Room,
    edits: &mut Vec<Edit>,
) {
    let right = room.right;
    let reason = disabled_reason(k, c);
    let r = ui.add_enabled_ui(reason.is_none(), |ui| {
        if own.is_none() && matches!(k.kind, KeyKind::Number(_) | KeyKind::Rgb | KeyKind::Rgba) {
            // An unset value shows what applies, greyed.
            ui.style_mut().visuals.override_text_color = Some(ui.visuals().weak_text_color());
        }
        let colour = matches!(k.kind, KeyKind::Rgb | KeyKind::Rgba);
        let field = if colour || matches!(k.kind, KeyKind::Number(_)) {
            // Note RI4. A Grid gives a cell the width it had last frame, so the room is measured here; and it centres the
            // first line, so the lines (a colour's, a number's note under it) start in a column of their own.
            ui.vertical(|ui| {
                ui.set_max_width((right - RESET_W - ui.max_rect().left()).max(CONTROL_W));
                if colour {
                    ui.horizontal_wrapped(|ui| control(ui, k, own.cloned(), c, edits))
                        .inner
                } else {
                    control(ui, k, own.cloned(), c, edits)
                }
            })
            .inner
        } else if k.kind == KeyKind::Text {
            // Note RI6: an id of its own, so what is being typed stays when the box goes under its label.
            let cell = egui::UiBuilder::new()
                .scope_id(egui::Id::unique(("pgp-text-cell", c.set, k.key)))
                .layout(egui::Layout::top_down(egui::Align::Min));
            ui.scope_builder(cell, |ui| {
                ui.set_max_width(room.text_w);
                control(ui, k, own.cloned(), c, edits)
            })
            .inner
        } else {
            control(ui, k, own.cloned(), c, edits)
        };
        if let Some(field) = field {
            take_focus(ui, &field, c.set, k.key);
        }
    });
    if let Some(why) = reason {
        r.response.on_disabled_hover_text(why);
    }
}

/// Returns the text field so the main set editor can handle Fix path on its own row. A colour wraps in a wrapping layout
/// and is one line in any other (the JSON editor's pill, which wraps as a whole).
pub(crate) fn control(
    ui: &mut egui::Ui,
    k: &KeySpec,
    value: Option<Value>,
    c: &Ctx,
    edits: &mut Vec<(String, Option<Value>)>,
) -> Option<egui::Response> {
    let key = edit_key(k.key).to_string();
    // Note NA6: a key stored as the mesh's own value says so; the row's reset brings the default back.
    if value.as_ref().is_some_and(|v| mesh_fallback(k.key, v)) {
        let what = match k.kind {
            KeyKind::Rgb | KeyKind::Rgba => MESH_COLOUR,
            _ => MESH_NUMBER,
        };
        ui.label(egui::RichText::new(what).weak())
            .on_hover_text(MESH_HOVER);
        return None;
    }
    match k.kind {
        KeyKind::OnlyTrue | KeyKind::Object => {
            let mut on = value.and_then(|v| v.as_bool()).unwrap_or(false);
            if ui.checkbox(&mut on, k.label).changed() {
                // Unticking an auto-on key stores an explicit off, which beats the auto value (AJ8).
                let auto =
                    c.auto.iter().any(|(a, _)| *a == key) || c.comes_back.iter().any(|a| *a == key);
                edits.push((key, (on || auto).then_some(json!(on))));
            }
        }
        KeyKind::Tri => {
            let cur = value.and_then(|v| v.as_bool());
            let mut out = None;
            ui.horizontal(|ui| {
                for (label, v) in [("not set", None), ("on", Some(true)), ("off", Some(false))] {
                    if ui.selectable_label(cur == v, label).clicked() && cur != v {
                        out = Some(v.map(Value::Bool));
                    }
                }
            });
            if let Some(v) = out {
                edits.push((key, v));
            }
        }
        KeyKind::Number(NumRange::Int(max)) => {
            // A whole number inside its range; DragValue clamps what is typed (AG27).
            // Read as a float so a hand-edited `4844.0` is 4844; a negative or fractional value is invalid, not unset.
            let stored = value.as_ref().and_then(|v| NumRange::whole(v, max));
            let invalid = value.as_ref().filter(|_| stored.is_none());
            let mut x = stored.map_or_else(|| alpha_default(k.key), i64::from);
            ui.horizontal(|ui| {
                let r = ui.add(
                    egui::DragValue::new(&mut x)
                        .range(0..=i64::from(max))
                        .speed(k.drag.speed),
                );
                let r = super::name_input(r, k.label);
                if r.changed() && stored.map(i64::from) != Some(x) {
                    edits.push((key, Some(json!(x))));
                }
                if let Some(v) = invalid {
                    ui.label(
                        egui::RichText::new(format!(
                            "stored {v} is not valid; {}",
                            NumRange::Int(max).note()
                        ))
                        .small()
                        .color(ui.visuals().warn_fg_color),
                    );
                }
            });
        }
        KeyKind::Number(range) => {
            let default = number_default(k.key).or_else(|| {
                FIXED_NUMBERS
                    .iter()
                    .find(|(d, _)| *d == k.key)
                    .map(|(_, x)| *x)
            });
            let unset_unknown = value.is_none() && default.is_none();
            let stored = value.as_ref().and_then(Value::as_f64);
            // Note NA4: an unset box drags from where the key does something (NA1), not from 0.
            let mut x = stored
                .or(default)
                .or_else(|| start_number(k.key))
                .unwrap_or(0.0);
            let (lo, hi) = range.bounds();
            // The parser is the only place a typed number is seen before DragValue clamps it.
            let typed_outside = std::cell::Cell::new(false);
            let speed = k.drag.speed_at(x);
            let mut drag = egui::DragValue::new(&mut x)
                .range(lo..=hi)
                // A hand-edited value outside the range shows as it is: clamping it here would edit the project just
                // by drawing it (F1 Review Focus 3). The writer clamps it on export.
                .clamp_existing_to_range(false)
                .custom_parser(|s| {
                    let n = super::number_input::parse_number(s)?;
                    typed_outside.set(!(lo..=hi).contains(&n));
                    Some(n)
                })
                .speed(speed)
                .max_decimals(k.drag.decimals)
                .custom_formatter(|n, _| k.drag.format(n));
            if unset_unknown {
                // No default to show: say so rather than a 0.0 that looks like one.
                drag = drag.custom_formatter(|_, _| "not set".to_string());
            }
            // Under the box in a column (the set editor's rows), beside it in a line (the JSON editor's pill).
            let below = ui.layout().is_vertical();
            let stored_outside = stored.is_some_and(|s| range.clamp(s) != s);
            let note = |ui: &mut egui::Ui| {
                // `Any` has no note and never clamps.
                if (typed_outside.get() || stored_outside) && !range.note().is_empty() {
                    ui.label(
                        egui::RichText::new(range.note())
                            .small()
                            .color(ui.visuals().warn_fg_color),
                    );
                }
            };
            let r = ui
                .horizontal(|ui| {
                    let r = super::name_input(ui.add(drag), k.label);
                    let r = match stored.and_then(|s| k.drag.stored_hover(s)) {
                        Some(t) => r.on_hover_text(t),
                        None if unset_unknown => r.on_hover_text(UNSET_HOVER),
                        None => r,
                    };
                    if !below {
                        note(ui);
                    }
                    mesh_button(ui, k, edits);
                    r
                })
                .inner;
            if below {
                note(ui);
            }
            // An equal value is no edit: `SetsDoc::set_value` marks the project dirty even then.
            if r.changed() && stored != Some(x) {
                edits.push((key, Some(json!(x))));
            }
        }
        KeyKind::Text => {
            let id = ui.make_persistent_id(("pgp-text", k.key, c.set));
            let stored = value.as_ref().and_then(Value::as_str).unwrap_or_default();
            let mut text = ui
                .data(|d| d.get_temp::<String>(id))
                .unwrap_or_else(|| stored.to_owned());
            // A file name stays in the matched folder (V3); a path moves the outputs anywhere under Data (HJ5).
            let hint = if k.key == "rename" {
                r"new file name or folder\name"
            } else {
                ""
            };
            let r = crate::look::text_box(
                ui,
                egui::TextEdit::singleline(&mut text)
                    .hint_text(hint)
                    .desired_width(TEXT_W),
            );
            let r = super::name_input(r, k.label);
            if r.changed() {
                ui.data_mut(|d| d.insert_temp(id, text.clone()));
            }
            // Committed on Enter or focus loss; an empty field removes the key.
            if r.lost_focus() {
                ui.data_mut(|d| d.remove::<String>(id));
                let t = text.trim();
                // Esc cancels (AG10/AG11, trace-debug #57).
                if text != stored && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    edits.push((key, (!t.is_empty()).then(|| json!(t))));
                }
            }
            return Some(r);
        }
        KeyKind::Rgb | KeyKind::Rgba => {
            // AG133: a float per channel, 0..=RGB_MAX; an old 0-255 colour reads as value/255.
            let mut rgb = value
                .as_ref()
                .and_then(rgb_of)
                .or(rgb_default(k.key))
                .unwrap_or([0.0; 3]);
            let mut changed = false;
            let wrap = ui.layout().main_wrap;
            // A letter and its box at its highest number.
            let pair = wrap.then(|| {
                let font = egui::TextStyle::Body.resolve(ui.style());
                let key = super::font_key(ui, &font).with("rgb-pair");
                let [letter, number] = super::paint_cached(ui.ctx(), key, || {
                    let w = |t: &str| super::text_width(ui, t, &font);
                    [w("R").max(w("G")).max(w("B")), w(&format!("{RGB_MAX:.3}"))]
                });
                let s = ui.spacing();
                let number = (number + 2.0 * s.button_padding.x).max(s.interact_size.x);
                letter + s.item_spacing.x + number
            });
            let mut fields = |ui: &mut egui::Ui| {
                // Swatch + hex (AG2) show the colour clamped to 1.0; only a change made through them writes, as
                // 0-1 values, so a stored 1.25 survives opening the picker.
                let shown = rgb.map(|x| super::color::unit_to_u8(x as f32));
                let id = egui::Id::unique(("pgp-rgb", k.key, c.set));
                if let Some(n) = super::color::color_field(ui, id, k.label, shown) {
                    rgb = n.map(|b| f64::from(b) / 255.0);
                    changed = true;
                }
                for (i, (l, channel)) in [("R", "red"), ("G", "green"), ("B", "blue")]
                    .into_iter()
                    .enumerate()
                {
                    // The letter goes to the next line with its box.
                    if pair.is_some_and(|w| ui.available_size_before_wrap().x < w) {
                        ui.end_row();
                    }
                    ui.label(l);
                    let r = ui.add(
                        egui::DragValue::new(&mut rgb[i])
                            .range(0.0..=RGB_MAX)
                            .clamp_existing_to_range(false) // shortcut: Note FO3, an AccessKit SetValue skips the range; clamp what is written if that matters
                            .speed(0.005)
                            .fixed_decimals(3),
                    );
                    changed |= super::name_input(r, &format!("{} {channel}", k.label)).changed();
                }
                mesh_button(ui, k, edits);
            };
            if wrap {
                fields(ui);
            } else {
                ui.horizontal(fields);
            }
            if changed {
                edits.push((key, Some(json!(rgb))));
            }
        }
        KeyKind::Slot => {}
    }
    None
}

/// Note NA6: the "Use the mesh's" button of a `MESH_FALLBACK_KEYS` key: stores `MESH_VALUE`, so the writer leaves the
/// key out and PGPatcher keeps the mesh's own value.
fn mesh_button(ui: &mut egui::Ui, k: &KeySpec, edits: &mut Vec<Edit>) {
    if !MESH_FALLBACK_KEYS.contains(&k.key) {
        return;
    }
    let r = ui.small_button("Use the mesh's").on_hover_text(MESH_HOVER);
    // Built only for a fallback key's row (two rows at most), so the name's allocation is not per row of the card.
    if super::name_input(r, &format!("Use the mesh's {}", k.label.to_lowercase())).clicked() {
        edits.push((edit_key(k.key).to_string(), Some(json!(MESH_VALUE))));
    }
}

/// Note NA6: what a key stored as the mesh's own value reads, and its hover.
pub const MESH_COLOUR: &str = "the mesh's own colour";
pub const MESH_NUMBER: &str = "the mesh's own value";
pub const MESH_HOVER: &str = "The JSON leaves this key out, so PGPatcher keeps the value the mesh already has. \
     Many meshes store a black emissive colour because their vanilla shader could not use one. Reset writes the \
     default again.";

/// Note NA4: the hover of every unset number with no default.
pub const UNSET_HOVER: &str =
    "Not set: the JSON leaves this key out, so PGPatcher keeps the value the mesh already has.";

/// What an `alphaprop_*` number starts from when the key is unset or first switched on (DECISIONS AG28).
pub(crate) fn alpha_default(key: &str) -> i64 {
    if key == "alphaprop_thresh" {
        i64::from(DEFAULT_THRESH)
    } else {
        i64::from(DEFAULT_FLAGS)
    }
}

const DELETE_WINS: &str = "Delete takes priority over the other alpha keys of this entry";
/// AG131: NiAlphaProperty bit 13. A capture (frame15011) showed Skyrim SE draws a blended shape in its stored triangle
/// order with the bit on or off.
pub const NO_SORTER_LABEL: &str = "No sorter (no effect in Skyrim SE)";
const NO_SORTER_HOVER: &str = "Bit 13. Skyrim SE does not sort the triangles of an alpha-blended shape, so this \
     bit changes nothing: a RenderDoc capture drew the same hair with it off and on from byte-identical index lists, \
     in the order stored in the NIF. Kept so a stored value round-trips; Tessalith never sets it.";
const ALPHA_KEYS: [&str; 4] = [
    "alphaprop_flags",
    "alphaprop_thresh",
    "alphaprop_create",
    "alphaprop_delete",
];

/// A small reset button beside an alpha key that is set: removes the key, as the other rows' reset does.
fn alpha_reset(ui: &mut egui::Ui, c: &Ctx, key: &str, edits: &mut Vec<Edit>) {
    if c.own.contains_key(key)
        && c.read_only.is_none()
        && ui
            .small_button("reset")
            .on_hover_text("Remove this setting (the default applies)")
            .clicked()
    {
        edits.push((key.to_string(), None));
    }
}

/// A key whose stored value is not a whole number in range says so, on lines of its own under its controls (Note RI4).
fn alpha_invalid_note(ui: &mut egui::Ui, c: &Ctx, key: &str, max: u32, valid: bool) {
    if let Some(v) = c.own.get(key).filter(|_| !valid) {
        ui.label(
            egui::RichText::new(format!(
                "stored {v} is not valid; {}",
                NumRange::Int(max).note()
            ))
            .small()
            .color(ui.visuals().warn_fg_color),
        );
    }
}

/// The NiAlphaProperty section (Task 4b, DECISIONS AG27-AG31): NifSkope-style flag controls composed into
/// `alphaprop_flags`, the test threshold, and the create and delete switches. Every change is one edit of the key.
fn alpha_section(ui: &mut egui::Ui, c: &Ctx, edits: &mut Vec<Edit>) {
    let set = ALPHA_KEYS.iter().any(|k| c.own.contains_key(*k));
    let head = value(if set { "set" } else { "off" });
    super::group::group(
        ui,
        ("pgp-alpha", c.set),
        "NiAlphaProperty",
        head,
        false,
        |ui| {
            let flag = |k: &str| c.own.get(k).and_then(Value::as_bool) == Some(true);
            let (deleting, editable) = (flag("alphaprop_delete"), c.read_only.is_none());
            // A float read: a hand-edited 4844.0 is 4844. A key that is set but not a whole number in range is
            // "set and invalid" (its box is ticked and a note says why), never "not set".
            let flags_set = c.own.contains_key("alphaprop_flags");
            let cur = c
                .own
                .get("alphaprop_flags")
                .and_then(|v| NumRange::whole(v, 65535))
                .map(|v| v as u16);
            let thresh_set = c.own.contains_key("alphaprop_thresh");
            let thresh = c
                .own
                .get("alphaprop_thresh")
                .and_then(|v| NumRange::whole(v, 255))
                .map(|v| v as u8);
            let r = ui.add_enabled_ui(editable && !deleting, |ui| {
                ui.horizontal(|ui| {
                    let mut on = flags_set;
                    if ui
                        .checkbox(&mut on, "Override flags")
                        .on_hover_text(
                            "Sets the flags of the NiAlphaProperty: blending, testing and their modes",
                        )
                        .changed()
                    {
                        edits.push(("alphaprop_flags".into(), on.then_some(json!(DEFAULT_FLAGS))));
                    }
                    alpha_reset(ui, c, "alphaprop_flags", edits);
                });
                alpha_invalid_note(ui, c, "alphaprop_flags", 65535, cur.is_some());
                ui.add_enabled_ui(flags_set, |ui| {
                    let f = AlphaFlags::from_raw(cur.unwrap_or(DEFAULT_FLAGS));
                    alpha_flag_controls(ui, c, f, edits);
                });
                ui.horizontal(|ui| {
                    let mut on = thresh_set;
                    if ui
                        .checkbox(&mut on, "Alpha test threshold")
                        .on_hover_text("Sets the alpha test threshold, 0-255")
                        .changed()
                    {
                        edits.push(("alphaprop_thresh".into(), on.then_some(json!(DEFAULT_THRESH))));
                    }
                    ui.add_enabled_ui(thresh_set, |ui| {
                        let mut x = thresh.unwrap_or(DEFAULT_THRESH);
                        let r = ui.add(
                            egui::DragValue::new(&mut x)
                                .range(0..=255)
                                .speed(spec("alphaprop_thresh").map_or(1.0, |k| k.drag.speed)),
                        );
                        let r = super::name_input(r, "Alpha test threshold value");
                        if r.changed() && thresh != Some(x) {
                            edits.push(("alphaprop_thresh".into(), Some(json!(x))));
                        }
                    });
                    alpha_reset(ui, c, "alphaprop_thresh", edits);
                });
                alpha_invalid_note(ui, c, "alphaprop_thresh", 255, thresh.is_some());
                ui.horizontal(|ui| {
                    let mut create = flag("alphaprop_create");
                    if ui
                        .checkbox(&mut create, "Create NiAlphaProperty if missing")
                        .on_hover_text(
                            "Gives a shape without one a new NiAlphaProperty (flags 4844, threshold 128 unless set \
                             here). Off: only an existing one is changed",
                        )
                        .changed()
                    {
                        edits.push(("alphaprop_create".into(), create.then_some(json!(true))));
                    }
                    alpha_reset(ui, c, "alphaprop_create", edits);
                });
            });
            if !deleting {
                if let Some(why) = &c.read_only {
                    r.response.on_disabled_hover_text(why);
                }
            }
            ui.add_enabled_ui(editable, |ui| {
                ui.horizontal(|ui| {
                    let mut del = deleting;
                    // The hover is on the checkbox itself: a disabled group does not reliably report hover.
                    let mut hover =
                        "Removes the NiAlphaProperty and its controller. Other shapes sharing it keep it"
                            .to_string();
                    if deleting {
                        hover = format!("{DELETE_WINS}. {hover}");
                    }
                    if ui
                        .checkbox(&mut del, "Delete NiAlphaProperty")
                        .on_hover_text(hover)
                        .changed()
                    {
                        edits.push(("alphaprop_delete".into(), del.then_some(json!(true))));
                    }
                    alpha_reset(ui, c, "alphaprop_delete", edits);
                });
            });
            ui.add_space(6.0);
        },
    );
}

/// The decoded flag controls and the raw value. One edit of `alphaprop_flags` per change.
fn alpha_flag_controls(ui: &mut egui::Ui, c: &Ctx, f: AlphaFlags, edits: &mut Vec<Edit>) {
    let mut n = f;
    ui.checkbox(&mut n.blend, "Enable blending")
        .on_hover_text("Bit 0: blend the shape with what is behind it");
    for (label, v) in [
        ("Source blend mode", &mut n.src),
        ("Destination blend mode", &mut n.dst),
    ] {
        ui.horizontal(|ui| {
            ui.label(label);
            alpha_combo(ui, (label, c.set), v, &BLEND_MODES);
        });
    }
    ui.checkbox(&mut n.test, "Enable testing")
        .on_hover_text("Bit 9: drop pixels that fail the alpha test");
    ui.horizontal(|ui| {
        ui.label("Test function");
        alpha_combo(ui, ("Test function", c.set), &mut n.func, &TEST_FUNCS);
    });
    if n != f {
        edits.push(("alphaprop_flags".into(), Some(json!(n.raw()))));
    }
    // The raw value, and a box to type one (0-65535; anything else is refused, outlined red).
    ui.horizontal(|ui| {
        ui.label(format!("= {}", f.raw()));
        let id = egui::Id::unique(("pgp-alpha-raw", c.set));
        // The buffer carries the frame it was last drawn in: one left by a collapsed section is stale (as color.rs).
        let frame = ui.ctx().cumulative_frame_nr();
        let mut text = ui
            .data(|d| d.get_temp::<(String, u64)>(id))
            .filter(|(_, at)| at + 1 >= frame)
            .map_or_else(|| f.raw().to_string(), |(t, _)| t);
        let r = crate::look::text_box(
            ui,
            egui::TextEdit::singleline(&mut text).desired_width(56.0),
        );
        let r = super::name_input(r, "Alpha flags raw value")
            .on_hover_text("edit raw: a whole number from 0 to 65535");
        let ok = text.trim().parse::<u16>().ok();
        if ok.is_none() {
            ui.painter().rect_stroke(
                r.rect,
                2.0,
                egui::Stroke::new(1.5, super::status::RED),
                egui::StrokeKind::Outside,
            );
        }
        if r.has_focus() || r.changed() {
            ui.data_mut(|d| d.insert_temp(id, (text.clone(), frame)));
        }
        if r.lost_focus() {
            ui.data_mut(|d| d.remove::<(String, u64)>(id));
            let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if let Some(v) = ok.filter(|v| *v != f.raw() && !cancelled) {
                edits.push(("alphaprop_flags".into(), Some(json!(v))));
            }
        }
    });
    // AG131: last, as it does nothing in Skyrim SE; kept so a stored bit 13 round-trips, never set automatically.
    let mut ns = f;
    if ui
        .checkbox(&mut ns.no_sorter, NO_SORTER_LABEL)
        .on_hover_text(NO_SORTER_HOVER)
        .changed()
    {
        edits.push(("alphaprop_flags".into(), Some(json!(ns.raw()))));
    }
}

/// A combo over `list`, named by `id.0` (the label beside it).
fn alpha_combo(ui: &mut egui::Ui, id: (&str, &str), v: &mut u8, list: &[&str]) {
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(list.get(usize::from(*v)).copied().unwrap_or("?"))
        .show_ui_036(ui, |ui| {
            for (i, name) in list.iter().enumerate() {
                ui.selectable_value(v, i as u8, *name);
            }
        })
        .response;
    super::name_input(r, id.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::sets::SET_VIEWS_CLONES;
    use std::sync::Arc;

    fn on(keys: &[&str]) -> Settings {
        keys.iter()
            .map(|k| (k.to_string(), Value::Bool(true)))
            .collect()
    }

    /// Hand-edited JSON can switch on two exclusive features; the writer writes glint and drops fuzz (`live`), so the
    /// header and the open state say the same.
    #[test]
    fn group_open_follows_the_writer_for_hand_edited_exclusive_features() {
        let both = on(&["glint_on", "fuzz_on"]);
        assert!(group_open(Group::Glint, &both), "the writer writes glint");
        assert!(!group_open(Group::Fuzz, &both), "and drops fuzz");
        assert!(blocked_head(&egui::Visuals::dark(), Feature::Glint, &both, "on").is_none());
        assert!(blocked_head(&egui::Visuals::dark(), Feature::Fuzz, &both, "on").is_some());
        assert!(group_open(Group::Glint, &on(&["glint_on"])));
        assert!(!group_open(Group::Emissive, &on(&["hair", "emissive"])));
        for g in [
            Group::Emissive,
            Group::Multilayer,
            Group::Glint,
            Group::Fuzz,
        ] {
            assert!(!group_open(g, &Settings::new()), "{g:?}");
        }
    }

    #[test]
    fn context_does_not_clone_the_whole_view_list() {
        let session = Arc::new(engine::session::Session::new().expect("a session"));
        let m = AppModel::new(crate::settings::GuiSettings::default(), None, session);
        SET_VIEWS_CLONES.with(|c| c.set(0));
        for _ in 0..5 {
            let c = context(&m, "some/set");
            assert_eq!(c.set, "some/set");
        }
        assert_eq!(SET_VIEWS_CLONES.with(|c| c.get()), 0);
    }
}
