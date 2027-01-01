//! The set preview (P1-A, spec §2.3): the set's 3D view, in the centre pane under the set editor's header row while
//! Preview is on (Note RA), and the Preview button itself. Draws `SetPreview`; the frame, the CS toggle and the problem
//! lists are the shared `ui::viewport3d::show`. No logic beyond mapping input to model calls.
use super::input_name::NAME_LEAST;
use crate::look::Combo036 as _;
use crate::model::set_preview::{
    badge_text, builtin_name, cap_text, count_text, Candidates, EncState, MeshChoice, Outcome,
    Pick, PreviewMode, SetPreview, BUILTINS, GRASS_APPROX, JSON_WINS, MATO_HOVER, MATO_TOGGLE,
    MODE_LABEL_ENCODED, MODE_LABEL_SOURCE, NEEDS_CS, NO_MATCH, TILING, WAITS_FOR_EXPORT,
    WAITS_FOR_PLAN,
};
use crate::model::sets::SetView;
use crate::model::{AppModel, Selection};
use eframe::egui::{self, AtomExt as _};
use render3d::ShapeStatus;
use std::fmt::Write as _;
use std::sync::{Arc, LazyLock};

static RDO_NOTICE: LazyLock<Arc<egui::RichText>> =
    LazyLock::new(|| Arc::new(egui::RichText::new(crate::model::preview::RDO_SKIPPED)));

/// SLSF1.29 External Emittance: the preview draws the NIF colour (captures C1, frame6171: the engine sends exactly that
/// in an interior); outdoors the engine can substitute the cell or weather colour.
const EMISSIVE_APPROX: &str =
    "External emittance: in game the cell or weather can change this glow colour";
/// SLSF1 bit 29: External Emittance.
const SLSF1_EMISSIVE: u32 = 1 << 29;
/// The width the centre pane keeps at the least.
pub const CENTRE_MIN: f32 = 360.0;
/// The 3D settings window's width when it has no saved rect (it can be resized narrower; egui sets no minimum).
pub const SETTINGS_WINDOW_W: f32 = 460.0;
/// Its height, in a centre that has the room.
const SETTINGS_WINDOW_H: f32 = 620.0;
/// The tallest the shape warnings above the frame get.
const LIST_MAX: f32 = 80.0;

/// Whether a mesh shows for `sel` (Note RA1): Preview is on, it can draw, and `sel` names a set of the plan. Nothing else
/// decides it. With several entries selected, ask for `Selection::None`.
pub fn mesh_shown(m: &AppModel, s: &SetPreview, sel: &Selection) -> bool {
    cards_on_mesh(m, s)
        && matches!(sel, Selection::Set(_) | Selection::SetId(_))
        && if *sel == m.selection {
            m.resolved_selection().index.is_some()
        } else {
            let views = crate::model::sets::views(m);
            sel.set_index(&views).is_some_and(|i| !views[i].is_group())
        }
}

/// [`mesh_shown`] for the set of any card, the same for every one: a card's set is in the plan.
pub(super) fn cards_on_mesh(m: &AppModel, s: &SetPreview) -> bool {
    s.can_draw(m) && m.settings.set_view_3d && !m.group_selected()
}

/// The Preview button (Note RA12): a set on its mesh or its slot rows, a texture's picture or its settings alone. It is
/// on over any picture: one opened over several selected textures leaves the saved state off.
pub(super) fn preview_button(ui: &mut egui::Ui, m: &mut AppModel) {
    let group =
        matches!(m.selection, Selection::Set(_) | Selection::SetId(_)) && m.group_selected();
    let on = !group && (m.settings.set_view_3d || m.expanded.is_some());
    // One id wherever it stands, so it keeps the keyboard focus through its own click.
    let one_id = egui::UiBuilder::new().scope_id(egui::Id::unique("preview-button"));
    let r = ui
        .scope_builder(one_id, |ui| {
            ui.add_enabled(
                !group,
                egui::Button::selectable(on, "Preview").frame_when_inactive(true),
            )
            .on_disabled_hover_text("This shader group has no 3D preview.")
        })
        .inner
        .on_hover_text(if on {
            "Turn the preview off"
        } else {
            "Show the set on its mesh, or the texture beside its encoded result"
        });
    if r.clicked() {
        let toggle = m.preview_toggle();
        next_frame(ui, m, &r, toggle);
    }
}

/// Runs `f`, for a click on `r`, in the next frame, so this one is drawn whole and a focused field in it commits first
/// (Note FC8). A click of the pointer takes the field's focus by itself, a screen reader's doesn't. `r` keeps its own.
fn next_frame(
    ui: &egui::Ui,
    m: &mut AppModel,
    r: &egui::Response,
    f: impl FnOnce(&mut AppModel) + 'static,
) {
    if !r.has_focus() {
        ui.memory_mut(|mem| mem.stop_text_input());
    }
    m.after_commit.push(Box::new(f));
    ui.ctx().request_repaint();
}

/// `add` with the Preview button at the right end of its first row. The button is laid out first: what `add` draws wraps
/// in the room it leaves.
pub(super) fn beside_button<R>(
    ui: &mut egui::Ui,
    m: &mut AppModel,
    add: impl FnOnce(&mut egui::Ui, &mut AppModel) -> R,
) -> R {
    // Top-aligned, both: centring wrapped rows in last frame's height never settles.
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        preview_button(ui, m);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
            add(ui, m)
        })
        .inner
    })
    .inner
}

pub fn draw(ui: &mut egui::Ui, m: &mut AppModel, s: &mut SetPreview) {
    s.shown = true;
    let top = ui.available_rect_before_wrap().top();
    ui.data_mut(|d| d.insert_temp(top_id(), top));
    // Edits arrive as keys, text or clicks; pointer moves and drags (the orbit) keep the throttle.
    if ui.ctx().input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key { .. }
                    | egui::Event::Text(_)
                    | egui::Event::Paste(_)
                    | egui::Event::PointerButton { .. }
            )
        })
    }) {
        s.input = true;
    }
    // AG132: the set's name and path are the set editor's header row above this view; no heading of its own.
    let active = m.resolved_selection();
    if active.target.is_none() {
        ui.label("Select a set to preview it in 3D.");
        return;
    }
    let Some((simulated, landscape, grass)) =
        s.fp.as_ref()
            .filter(|fp| Some(&fp.set_key) == active.target.as_ref())
            .map(|fp| (fp.entry.is_some(), fp.landscape, fp.grass))
    else {
        ui.label(PREPARING);
        return;
    };
    let view = active.view();
    crate::ui::viewport3d::prelude(ui.ctx(), &mut s.v3);
    // One toolbar line, then what needs attention; the frame takes the rest above the collapsed Details.
    super::panel_ids::top(ui, "set-3d-bar")
        .frame(egui::Frame::new())
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                mode_toggle(ui, s);
                if landscape {
                    // Note BM (review M4): short, so the toolbar stays one line at 1024 pt (BH13).
                    ui.label("Mesh: Plane").on_hover_text(
                        "A PBR texture set or PBR Landscape set previews on the plane",
                    );
                    let mut t = s.tiling;
                    if ui
                        .add(
                            egui::Slider::new(&mut t, 1.0..=3.0)
                                .step_by(0.5)
                                .text(TILING),
                        )
                        .changed()
                    {
                        s.set_tiling(t);
                    }
                } else {
                    mesh_picker(ui, s);
                }
                if s.mato_available() {
                    mato_toggle(ui, s);
                }
                crate::ui::viewport3d::toolbar(ui, &mut s.v3);
            });
            for line in s.mato_lines() {
                ui.add(egui::Label::new(egui::RichText::new(&line).weak()).truncate())
                    .on_hover_text(&line);
            }
            if !simulated {
                ui.colored_label(ui.visuals().warn_fg_color, NEEDS_CS);
            }
            if grass {
                ui.colored_label(ui.visuals().warn_fg_color, GRASS_APPROX);
            }
            if s.stopped {
                ui.colored_label(ui.visuals().warn_fg_color, WAITS_FOR_PLAN);
            } else if s.enc.paused {
                ui.colored_label(ui.visuals().warn_fg_color, WAITS_FOR_EXPORT);
            }
            if let Candidates::Error(e) = &s.candidates {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            members(ui, s, view, true);
            shapes(ui, s, true);
            for n in &s.notices {
                ui.colored_label(ui.visuals().warn_fg_color, n);
            }
            crate::ui::viewport3d::warnings(ui, &mut s.v3);
        });
    super::panel_ids::bottom(ui, "set-3d-details")
        .frame(egui::Frame::new())
        .resizable(false)
        .show(ui, |ui| {
            crate::ui::viewport3d::details_footer(ui, crate::ui::viewport3d::SET_DETAILS, |ui| {
                if simulated {
                    ui.label(JSON_WINS);
                }
                ui.label(egui::RichText::new(cap_text()).small());
                mesh_line(ui, s, simulated);
                members(ui, s, view, false);
                shapes(ui, s, false);
                if emissive_shown(s) {
                    ui.label(EMISSIVE_APPROX);
                }
                crate::ui::viewport3d::details(ui, &mut s.v3);
            });
        });
    if !crate::ui::viewport3d::le_mesh(&s.v3) {
        crate::ui::viewport3d::image(ui, &mut s.v3);
    }
    if s.busy() || s.v3.busy() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
    }
}

/// The mesh combo, on the toolbar line: "Mesh: Auto (Sphere)" and its list.
fn mesh_picker(ui: &mut egui::Ui, s: &mut SetPreview) {
    let pick = s.pick();
    let mut chosen = None;
    let pick_name = match &pick {
        Pick::Nif(c) => c.label(),
        Pick::Builtin(b) => builtin_name(*b).to_string(),
    };
    let current = match s.choice() {
        MeshChoice::Auto => format!("Mesh: Auto ({pick_name})"),
        _ => format!("Mesh: {pick_name}"),
    };
    // Note JJ1 (ui-rules 3.5): an exact-width slot. The combo lays itself out in a child `horizontal`, which the
    // toolbar's wrapped row places before its width is known, so it ran past the window instead of taking the next
    // row. The slot's width is the whole text's, so the row wraps first; a row narrower than that truncates the text,
    // with the whole of it on hover (and in the accessible value).
    let sp = ui.spacing();
    let need = egui::WidgetText::from(current.as_str())
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Button,
        )
        .size()
        .x
        + sp.icon_spacing
        + sp.icon_width
        + 2.0 * sp.button_padding.x;
    let width = need.min(ui.max_rect().width());
    let slot = egui::vec2(width, ui.spacing().interact_size.y);
    ui.allocate_ui(slot, |ui| {
        let cut = width < need;
        if cut {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        }
        let r = egui::ComboBox::from_id_salt("set-3d-mesh")
            .width(width)
            .selected_text(current.as_str())
            .show_ui_036(ui, |ui| {
                if ui
                    .selectable_label(s.choice() == MeshChoice::Auto, "Auto")
                    .clicked()
                {
                    chosen = Some(MeshChoice::Auto);
                }
                if let Candidates::Ready(list) = &s.candidates {
                    for c in list {
                        let sel = matches!(&pick, Pick::Nif(p) if p.load_copy_id == c.load_copy_id);
                        let r = ui
                            .add_enabled_ui(!c.le_mesh, |ui| ui.selectable_label(sel, c.label()))
                            .inner;
                        if r.clicked() {
                            chosen = Some(MeshChoice::Nif(c.load_copy_id));
                        }
                    }
                }
                ui.separator();
                for (b, name) in BUILTINS {
                    let sel = matches!(pick, Pick::Builtin(x) if x == b);
                    if ui.selectable_label(sel, name).clicked() {
                        chosen = Some(MeshChoice::Builtin(b));
                    }
                }
            });
        let r = super::name_input(r.response, "Preview mesh");
        if cut {
            r.on_hover_text(current.as_str());
        }
    });
    if let Some(c) = chosen {
        s.choose(c);
    }
}

/// Where the mesh list comes from, in Details (an error is a warning above the frame instead).
fn mesh_line(ui: &mut egui::Ui, s: &SetPreview, simulated: bool) {
    match &s.candidates {
        Candidates::NoStore(t) => {
            ui.label(t);
        }
        Candidates::Querying => {
            ui.label("Looking for meshes that use this diffuse…");
        }
        Candidates::Ready(v) if v.is_empty() && simulated => {
            ui.label(NO_MATCH);
        }
        Candidates::Ready(v) if !v.is_empty() => {
            ui.label(count_text(v.len()));
        }
        _ => {}
    }
}

/// "Slot: state" for one member; the slot reads the set's own name for it (an RFAOS on a skin set, Note HE1).
pub fn member_text(view: Option<&SetView>, m: &crate::model::set_preview::Member) -> String {
    let slot = view.map_or_else(|| m.slot.kind.label(), |v| v.slot_text(m.slot.kind));
    format!("{slot}: {}", m.state.label())
}

/// The maps' encode states: with `attention`, the failed, stale and blocked ones (above the frame); else the others
/// (Details).
fn members(ui: &mut egui::Ui, s: &SetPreview, view: Option<&SetView>, attention: bool) {
    let shown: Vec<_> = s
        .enc
        .members
        .values()
        .filter(|m| {
            attention
                == matches!(
                    m.state,
                    EncState::Failed(_) | EncState::Stale(_) | EncState::Blocked(_)
                )
        })
        .collect();
    if shown.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for m in shown {
            let mut text = member_text(view, m);
            // The time of the bytes on show, so the two modes can be compared (Fresh already says it).
            if let (false, Some(e)) = (matches!(m.state, EncState::Fresh(_)), m.state.shown()) {
                let _ = write!(text, " · last {:.0} ms", e.ms);
            }
            let draw_status = |ui: &mut egui::Ui| match &m.state {
                EncState::Failed(_) => ui.colored_label(ui.visuals().error_fg_color, text),
                EncState::Stale(_) | EncState::Blocked(_) => {
                    ui.colored_label(ui.visuals().warn_fg_color, text)
                }
                _ => ui.label(text),
            };
            if m.state.rdo_notice().is_some() {
                ui.vertical(|ui| {
                    draw_status(ui);
                    ui.label(Arc::clone(&RDO_NOTICE));
                });
            } else {
                draw_status(ui);
            }
        }
    });
}

fn mode_toggle(ui: &mut egui::Ui, s: &mut SetPreview) {
    let mut mode = s.mode();
    ui.radio_value(&mut mode, PreviewMode::Encoded, MODE_LABEL_ENCODED);
    ui.radio_value(&mut mode, PreviewMode::Source, MODE_LABEL_SOURCE);
    if mode != s.mode() {
        s.set_mode(mode);
    }
}

/// Note GG: the snow/ash layer of the followed set's `cs_mato` block, drawn over the PBR shapes. Session only.
fn mato_toggle(ui: &mut egui::Ui, s: &mut SetPreview) {
    let mut on = s.mato_layer;
    if ui
        .checkbox(&mut on, MATO_TOGGLE)
        .on_hover_text(MATO_HOVER)
        .changed()
    {
        s.set_mato_layer(on);
    }
}

/// Any shape on show has an emissive colour (SLSF1 bit 29): the panel's rows, or the viewport's loaded shapes.
fn emissive_shown(s: &SetPreview) -> bool {
    let on = |m: &nif::material::MaterialState| m.drawn() && m.slsf1 & SLSF1_EMISSIVE != 0;
    s.rows.iter().any(|r| on(&r.material))
        || s.v3
            .shapes
            .iter()
            .any(|i| i.status != ShapeStatus::Hidden && on(&i.material))
}

/// The shapes: with `attention`, the failed shaders, the skipped shapes and the patch badges (above the frame); else
/// the rest, compiling and patched lines (Details).
fn shapes(ui: &mut egui::Ui, s: &SetPreview, attention: bool) {
    // Spec §1 criterion 4: a shader that failed to compile is named, and one still compiling says so.
    for i in &s.v3.shapes {
        match &i.status {
            ShapeStatus::Failed {
                error,
                showing_previous,
            } if attention => {
                let kept = if *showing_previous {
                    " (previous look kept)"
                } else {
                    ""
                };
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("{}: shader failed: {error}{kept}", i.name),
                );
            }
            ShapeStatus::Pending { .. } if !attention => {
                ui.label(format!("{}: compiling…", i.name));
            }
            _ => {}
        }
    }
    let needs = |o: &Outcome| match o {
        Outcome::Skip(_) | Outcome::Crash(_) => true,
        Outcome::Patched { badges } => !badges.is_empty(),
        Outcome::NoMatch | Outcome::Plain => false,
    };
    let rows: Vec<_> = s
        .rows
        .iter()
        .filter(|r| needs(&r.outcome) == attention)
        .collect();
    if rows.is_empty() {
        return;
    }
    let list = |ui: &mut egui::Ui| {
        for r in rows {
            match &r.outcome {
                Outcome::Skip(_) | Outcome::Crash(_) => {
                    ui.colored_label(ui.visuals().error_fg_color, r.text());
                }
                Outcome::Patched { badges } => {
                    ui.label(r.text());
                    for b in badges {
                        ui.colored_label(ui.visuals().warn_fg_color, badge_text(b));
                    }
                }
                Outcome::NoMatch | Outcome::Plain => {
                    ui.label(r.text());
                }
            }
        }
    };
    // Above the frame the list is capped; Details scrolls as a whole.
    if attention {
        egui::ScrollArea::vertical()
            .id_salt("set-3d-shapes")
            .max_height(LIST_MAX)
            .show(ui, list);
    } else {
        list(ui);
    }
}

/// What the 3D view says until its first fingerprint is ready.
pub const PREPARING: &str = "Preparing the preview…";
/// The header-row button that shows or hides the 3D view's settings window (AG132), while no picture is picked.
pub const SETTINGS_BUTTON: &str = "TruePBR settings…";
/// The most of its text the settings button shows.
const SETTINGS_TEXT_MAX: f32 = 220.0;
/// The settings window's id: one window whatever it shows, so its place and size carry over.
pub fn settings_window_id() -> egui::Id {
    egui::Id::unique("set-3d-settings-window")
}

/// Where the 3D view starts, under the set editor's header rows, as of this frame.
fn top_id() -> egui::Id {
    egui::Id::unique("set-3d-top")
}

/// Where the settings window first opens (Note RA6): at the centre's right edge, under the header rows. A centre
/// narrower than the window keeps the right edge.
fn first_window_rect(ctx: &egui::Context) -> egui::Rect {
    let centre = super::centre_rect(ctx).unwrap_or_else(|| ctx.content_rect());
    let top = ctx
        .data(|d| d.get_temp::<f32>(top_id()))
        .unwrap_or(centre.top());
    let height = (centre.bottom() - top).min(SETTINGS_WINDOW_H);
    egui::Rect::from_min_size(
        egui::pos2(centre.right() - SETTINGS_WINDOW_W, top),
        egui::vec2(SETTINGS_WINDOW_W, height),
    )
}

/// What the settings window's size has been doing since it was first drawn this session (Note FM31).
#[derive(Clone, Copy)]
struct SizeFit {
    /// The size asked for (`default_rect`), which egui only reads when it makes the window.
    asked: egui::Vec2,
    last: egui::Vec2,
    frames: u32,
    still: u32,
    /// What egui drew over `asked` once the size held, or None while it is still moving.
    extra: Option<egui::Vec2>,
}

/// Frames the drawn size must hold before the extra is taken, and the most it may take.
const FIT_STILL: u32 = 3;
const FIT_MAX_FRAMES: u32 = 60;
/// An excess past this is not taken off, and the window is saved as drawn. On egui 0.37 that is a saved width far
/// under the content's minimum width, a clamp to the window, or the user's resize.
const FIT_MAX_EXTRA: f32 = 16.0;

/// egui can draw a `Window` bigger than `default_rect` asks, and then a saved size would grow at every start. On egui
/// 0.37 with the pinned look the excess is the content's minimum width: a size at least that wide is drawn as asked,
/// and a narrower one is drawn at the content's width (262.1 points for a set's TruePBR settings; both measured in the
/// kittest harness). This is the drawn rect less that excess, which is what `default_rect` takes back: save and
/// restore are the identity while no content wider than the first is shown and the window is not dragged (the
/// `shortcut:` below says what those two cases save). None until the size has settled.
// shortcut: the excess is measured once per session, from the content shown first. The content already changes with
// the selection (a texture's own settings, the JSON panel, skin, CS and complex material cards), though in the kittest
// fixture its minimum width stayed 262.1 for the set, each member and other sets' textures. When later content is
// wider, egui widens the window and never narrows it (`Resize` keeps the largest size), so the wider width less the
// first excess is saved: a saved width can step up to the widest content's minimum, never past it, and holds there.
// A drag in a session that measured an excess is saved that excess (at most `FIT_MAX_EXTRA`) narrower. Upgrade when
// a saved width is seen to pass the widest content's minimum, or a dragged width must come back exactly: then save the
// size the user dragged the window to, kept apart from the drawn rect (as `column_panel` keeps a chosen width), so no
// excess is measured.
pub fn settings_window_saved_rect(ctx: &egui::Context) -> Option<egui::Rect> {
    let id = settings_window_id();
    let r = ctx.memory(|m| m.area_rect(id))?;
    let extra = ctx.data(|d| d.get_temp::<SizeFit>(id))?.extra?;
    Some(egui::Rect::from_min_size(r.min, r.size() - extra))
}

/// Watches the drawn size after `settings_window` has shown the window, until it holds still.
fn measure_window_extra(ctx: &egui::Context, asked: egui::Vec2) {
    let id = settings_window_id();
    let Some(drawn) = ctx.memory(|m| m.area_rect(id)).map(|r| r.size()) else {
        return;
    };
    let settled = ctx.data_mut(|d| {
        let fit = d.get_temp_mut_or_insert_with(id, || SizeFit {
            asked,
            last: egui::Vec2::ZERO,
            frames: 0,
            still: 0,
            extra: None,
        });
        if fit.extra.is_some() {
            return true;
        }
        fit.frames += 1;
        fit.still = if drawn == fit.last { fit.still + 1 } else { 0 };
        fit.last = drawn;
        if fit.still >= FIT_STILL || fit.frames >= FIT_MAX_FRAMES {
            let extra = drawn - fit.asked;
            fit.extra = Some(if extra.abs().max_elem() <= FIT_MAX_EXTRA {
                extra
            } else {
                egui::Vec2::ZERO
            });
        }
        fit.extra.is_some()
    });
    if !settled {
        ctx.request_repaint();
    }
}

/// What the settings window of set `v` has to show: the picked picture's settings, or any of the set's own.
fn has_window(m: &AppModel, v: &SetView) -> bool {
    m.card_item.is_some() || has_set_settings(m, v)
}

/// The TruePBR settings, the skin card, the CS PBR section (CS target) or the complex material card, as the slot rows'
/// view shows them.
fn has_set_settings(m: &AppModel, v: &SetView) -> bool {
    crate::model::sets::shows_json_panel(v, m.target)
        || v.skin
        || m.target == engine::config::Target::Cs
        || v.shows_cm_card
}

/// The name of what the settings window shows.
fn settings_name(m: &AppModel) -> String {
    match &m.card_item {
        Some(k) => format!("{} settings", m.item(k).map_or(k.as_str(), |i| &i.name)),
        None => "TruePBR settings".to_string(),
    }
}

/// The settings button of the mesh's header row (Note RA13), measured before the name beside it is drawn.
pub(super) struct SettingsButton {
    text: String,
    /// The room the text gets where it is cut.
    cut: Option<f32>,
    /// What the button takes of the row, with the spacing before it.
    pub width: f32,
}

/// The settings button of `v`, which starts a row with its name; none while the window has nothing to show. A long text
/// is cut so that the name box beside it keeps its least width.
pub(super) fn settings_button(ui: &egui::Ui, m: &AppModel, v: &SetView) -> Option<SettingsButton> {
    if !has_window(m, v) {
        return None;
    }
    let mut text = settings_name(m);
    text.push('…');
    let s = ui.spacing();
    let around = s.item_spacing.x + 2.0 * s.button_padding.x;
    let need = super::text_width(ui, &text, &egui::TextStyle::Button.resolve(ui.style())).ceil();
    let left = ui.available_size_before_wrap().x - NAME_LEAST - around;
    let shown = need.min(SETTINGS_TEXT_MAX).min(left).max(0.0);
    Some(SettingsButton {
        text,
        cut: (shown < need).then_some(shown),
        width: shown + around,
    })
}

/// Draws `b`, which opens or closes the settings window: filled with the accent while it is closed, outlined while it is
/// open (Note IN13).
pub(super) fn settings_toggle(ui: &mut egui::Ui, m: &mut AppModel, b: &SettingsButton) {
    let open = m.settings.set_settings_open;
    let mut text = egui::RichText::new(&b.text);
    if !open {
        // Strong: the plain text colour is 3.6:1 on the accent in the dark theme (Note KH1).
        text = text.strong();
    }
    let button = match b.cut {
        Some(w) => egui::Button::new(text.atom_max_width(w)),
        None => egui::Button::new(text),
    };
    // In a scope in both states, so its id, and with it the keyboard focus, survives a click.
    let r = ui
        .scope(|ui| {
            if !open {
                return ui.add(super::accent_fill(ui, button));
            }
            // By the visuals: a button's own `stroke` makes it 2 px larger, except under the pointer.
            let w = &mut ui.visuals_mut().widgets;
            for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                state.weak_bg_fill = egui::Color32::TRANSPARENT;
                state.bg_stroke = egui::Stroke::new(1.0, state.fg_stroke.color);
            }
            ui.add(button)
        })
        .inner;
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, &b.text));
    super::accent_focus_ring(ui, &r);
    let tip = if open {
        "Close the settings window"
    } else {
        "Open these settings in a window. An edit shows on the mesh."
    };
    let r = match b.cut {
        Some(_) => r.on_hover_text(format!("{}\n{tip}", b.text)),
        None => r.on_hover_text(tip),
    };
    if r.clicked() {
        let toggle = move |m: &mut AppModel| {
            m.settings.set_settings_open = !open;
            m.save_settings();
        };
        // Only closing takes fields away.
        if open {
            next_frame(ui, m, &r, toggle);
        } else {
            toggle(m);
        }
    }
}

/// AG132: the 3D view's settings in a movable, resizable window: the own settings of the picture picked on the set's card
/// (Note RA3), then the set's TruePBR settings (coat group, NiAlphaProperty and the rest) and, for an Advanced skin set,
/// the skin card. It follows the selection; a selection with none of them closes it. Nothing shows while Preview is off.
pub fn settings_window(ctx: &egui::Context, m: &mut AppModel, three_d: bool) {
    let leaving = egui::Id::unique("settings-window-leaving");
    let left = ctx.data_mut(|d| d.remove_temp::<()>(leaving)).is_some();
    if !three_d || !m.settings.set_settings_open {
        // A close that waited for a field ends here too: the window would be back with the mesh.
        if left && m.settings.set_settings_open {
            m.settings.set_settings_open = false;
            m.save_settings();
        }
        return;
    }
    let active = m.resolved_selection();
    let picked = m.card_item.clone();
    let item = picked.as_ref();
    if !active.view().is_some_and(|v| has_window(m, v)) {
        m.settings.set_settings_open = false;
        m.save_settings();
        return;
    }
    let title = settings_name(m);
    let rect = m.settings.layout.settings_window.map_or_else(
        || first_window_rect(ctx),
        |[x, y, w, h]| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)),
    );
    let mut open = true;
    egui::Window::new(title)
        .id(settings_window_id())
        .open(&mut open)
        .resizable(true)
        .default_rect(rect)
        .constrain(true)
        .scroll([false, true])
        .show(ctx, |ui| {
            if let Some(k) = item {
                crate::ui::settings_panel::draw(
                    ui,
                    m,
                    k,
                    crate::ui::settings_panel::Surface::Window,
                );
            }
            let current = m.resolved_selection();
            if let Some(v) = current.view() {
                if item.is_some() && has_set_settings(m, v) {
                    ui.separator();
                    ui.strong(format!("Set {}", v.id));
                }
                if crate::model::sets::shows_json_panel(v, m.target) {
                    crate::ui::cs_pbr::pgp_panel(ui, m, v);
                }
                if v.skin {
                    crate::ui::skin_card::card(ui, m, v);
                }
                crate::ui::cs_pbr::card(ui, m, v);
                crate::ui::cs_pbr::section(ui, m, v);
                crate::ui::cm_card::section(ui, m, v);
            }
        });
    measure_window_extra(ctx, rect.size());
    if !open && !left && ctx.egui_wants_keyboard_input() {
        // The fields are drawn by now: the window draws once more, so the focused one commits (Note FC8).
        ctx.memory_mut(|mem| mem.stop_text_input());
        ctx.data_mut(|d| d.insert_temp(leaving, ()));
        ctx.request_repaint();
    } else if !open || left {
        m.settings.set_settings_open = false;
        m.save_settings();
    }
}
