//! Items 5 and 19: one action list. The F1 shortcut sheet, the Ctrl+K command palette and the key handling all read
//! [`actions`]; a menu that shows a shortcut takes its text from here ([`keys_text`]). DECISIONS AG22-AG26.
use crate::model::nav::{rank, Hit, Palette, Pick, SCATTERED};
use crate::model::picker::PickerPurpose;
use crate::model::rename::RenameMode;
use crate::model::AppModel;
use eframe::egui::{self, Key, Modifiers};
use std::fmt::Write as _;

/// Where an action works; the sheet groups by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    /// Every view, whatever is shown; in Archives only those `off_in_archives` leaves on (Note IL4).
    Global,
    /// The Textures view with no texture expanded.
    Grid,
    /// The expanded preview.
    Preview,
    /// The Textures view with no texture expanded (the selection's keys that act on sets).
    Sets,
    /// An open dialog. Its keys are its own (`dialogs::modal_keys`); they are only listed here.
    Dialogs,
    /// The 3D panel (Meshes view, set preview). `ui::viewport3d` handles its keys (the viewports are not in
    /// `AppModel`); they are only listed here.
    View3d,
    /// The PGPatcher JSON editor (`ui::json_editor` handles its keys, docked or popped out).
    JsonEditor,
    /// A focused Problems row (`ui::problems` handles its keys); only listed here.
    Problems,
}

impl Area {
    pub const ALL: [Area; 8] = [
        Area::Global,
        Area::Grid,
        Area::Preview,
        Area::Sets,
        Area::View3d,
        Area::JsonEditor,
        Area::Problems,
        Area::Dialogs,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Area::Global => "Global",
            Area::Grid => "Textures grid",
            Area::Preview => "Preview",
            Area::Sets => "Sets",
            Area::Dialogs => "Dialogs",
            Area::View3d => "3D preview",
            Area::JsonEditor => "JSON editor",
            Area::Problems => "Problems list",
        }
    }

    /// Two areas that are never live at once may share a key (Enter opens the preview from the grid and presses a
    /// dialog's default).
    pub fn exclusive_with(self, other: Area) -> bool {
        use Area::*;
        let both = |a, b| (self == a && other == b) || (self == b && other == a);
        // The set preview's 3D panel shows beside the grid: its keys never share with any other area.
        self != other
            && self != Global
            && other != Global
            && self != View3d
            && other != View3d
            && self != JsonEditor
            && other != JsonEditor
            && !both(Grid, Sets)
            && !both(Grid, Preview)
            && !both(Sets, Preview)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub mods: Modifiers,
    pub key: Key,
}

const fn key(key: Key) -> Shortcut {
    Shortcut {
        mods: Modifiers::NONE,
        key,
    }
}

const fn ctrl(key: Key) -> Shortcut {
    Shortcut {
        mods: Modifiers::COMMAND,
        key,
    }
}

const fn shift(key: Key) -> Shortcut {
    Shortcut {
        mods: Modifiers::SHIFT,
        key,
    }
}

const fn ctrl_shift(key: Key) -> Shortcut {
    Shortcut {
        mods: Modifiers {
            shift: true,
            ..Modifiers::COMMAND
        },
        key,
    }
}

impl Shortcut {
    /// "Ctrl+Shift+Z", "Shift+Left", "Esc", "?".
    pub fn text(self) -> String {
        let mut s = String::new();
        if self.mods.command || self.mods.ctrl {
            s.push_str("Ctrl+");
        }
        if self.mods.alt {
            s.push_str("Alt+");
        }
        if self.mods.shift {
            s.push_str("Shift+");
        }
        s.push_str(match self.key {
            Key::Escape => "Esc",
            Key::ArrowLeft => "Left",
            Key::ArrowRight => "Right",
            Key::ArrowUp => "Up",
            Key::ArrowDown => "Down",
            k => k.symbol_or_name(),
        });
        s
    }

    /// egui ignores an extra Shift or Alt when it matches a key, so the keys with more modifiers are tried first.
    fn weight(self) -> u8 {
        u8::from(self.mods.command || self.mods.ctrl)
            + u8::from(self.mods.shift)
            + u8::from(self.mods.alt)
    }
}

pub struct Action {
    pub id: &'static str,
    pub label: &'static str,
    pub area: Area,
    /// Empty: the palette only.
    pub keys: &'static [Shortcut],
    /// Offered in the palette (the arrow-key moves and the channel keys are not).
    pub palette: bool,
    pub enabled: fn(&AppModel) -> bool,
    /// `None`: the key is handled where it belongs (a dialog's Enter and Esc) and only listed.
    pub run: Option<fn(&mut AppModel, &egui::Context)>,
}

const fn always(_: &AppModel) -> bool {
    true
}

const fn a(
    id: &'static str,
    label: &'static str,
    area: Area,
    keys: &'static [Shortcut],
    run: fn(&mut AppModel, &egui::Context),
) -> Action {
    Action {
        id,
        label,
        area,
        keys,
        palette: true,
        enabled: always,
        run: Some(run),
    }
}

/// Left out of the palette.
const fn unlisted(x: Action) -> Action {
    Action {
        palette: false,
        ..x
    }
}

/// Enabled only when `enabled` says so.
const fn when(x: Action, enabled: fn(&AppModel) -> bool) -> Action {
    Action { enabled, ..x }
}

/// A key handled where it belongs, only listed.
const fn listed(
    id: &'static str,
    label: &'static str,
    area: Area,
    keys: &'static [Shortcut],
) -> Action {
    Action {
        id,
        label,
        area,
        keys,
        palette: false,
        enabled: always,
        run: None,
    }
}

/// Every action, in the sheet's order within each area.
pub fn actions() -> &'static [Action] {
    ACTIONS
}

use Area::{Dialogs, Global, Grid, JsonEditor, Preview, Problems, Sets, View3d};

pub static ACTIONS: &[Action] = &[
    // Global
    unlisted(a(
        PALETTE,
        "Command palette",
        Global,
        &[ctrl(Key::K)],
        |m, _| {
            m.nav.palette = Some(Palette {
                focus: true,
                ..Palette::default()
            });
        },
    )),
    a(
        "sheet",
        "Keyboard shortcuts",
        Global,
        &[key(Key::F1), key(Key::Questionmark)],
        |m, _| m.nav.sheet = true,
    ),
    a("messages", "Messages", Global, &[ctrl(Key::M)], |m, _| {
        m.toggle_tab(crate::model::bottom::BottomTab::Messages);
    }),
    when(
        a("open", "Open folder…", Global, &[], |m, ctx| {
            m.pick(ctx, PickerPurpose::OpenFolder, m.open_folder_spec());
        }),
        |m| !m.picker.busy(),
    ),
    when(
        a("save", "Save", Global, &[ctrl(Key::S)], |m, _| save(m)),
        AppModel::save_pending,
    ),
    when(
        a("export", "Export", Global, &[], |m, _| m.header_export_clicked()),
        |m| m.export_off().is_none(),
    ),
    when(
        a("undo", "Undo", Global, &[ctrl(Key::Z)], |m, ctx| {
            history_step(ctx, m, true);
        }),
        AppModel::can_undo,
    ),
    when(
        a(
            "redo",
            "Redo",
            Global,
            &[ctrl(Key::Y), ctrl_shift(Key::Z)],
            |m, ctx| {
                history_step(ctx, m, false);
            },
        ),
        AppModel::can_redo,
    ),
    a(
        "view",
        "Switch between the Textures and Meshes views",
        Global,
        &[],
        |m, ctx| {
            let meshes = super::header::meshes_view_active(ctx);
            super::navigate(ctx, m, move |ctx, m| {
                m.centre_over_meshes = false;
                super::header::set_meshes_view(ctx, !meshes);
            });
        },
    ),
    a("textures", "Textures", Global, &[], |m, ctx| {
        super::header::show_view(ctx, m, Some(false));
    }),
    a("meshes", "Meshes", Global, &[], |m, ctx| {
        super::header::show_view(ctx, m, Some(true));
    }),
    a("archives", "Archives", Global, &[], |m, ctx| {
        super::header::show_view(ctx, m, None);
    }),
    a("settings", "Settings…", Global, &[], |m, ctx| {
        super::after_commit(ctx, m, AppModel::open_settings_tab);
    }),
    a("mo2", "MO2…", Global, &[], |m, ctx| {
        m.open_mo2 = Some(ctx.cumulative_pass_nr());
    }),
    a(
        "set-3d",
        "Turn Preview on or off",
        Global,
        &[],
        |m, _| m.preview_toggle()(m),
    ),
    a("live", "Turn Live encode on or off", Global, &[], |m, _| {
        let on = !m.preview.live;
        m.set_live(on);
    }),
    when(
        a(
            "json-editor",
            "Open the PGPatcher JSON editor",
            Global,
            &[],
            |m, _| m.open_json_editor(),
        ),
        |m| super::header::shows_json_editor(m).is_ok(),
    ),
    a("presets", "Open the preset creator", Global, &[], |m, _| {
        m.open_presets()
    }),
    // Textures grid
    a(
        "select-all",
        "Select visible tiles or, from a set, matching sets with their own files outside folded groups",
        Grid,
        &[ctrl(Key::A)],
        |m, _| m.select_all_visible(),
    ),
    a("clear", "Clear the selection", Grid, &[], |m, _| {
        m.clear_selection()
    }),
    unlisted(a(
        "left",
        "Select the texture to the left",
        Grid,
        &[key(Key::ArrowLeft)],
        |m, _| m.side_move(-1),
    )),
    unlisted(a(
        "right",
        "Select the texture to the right",
        Grid,
        &[key(Key::ArrowRight)],
        |m, _| m.side_move(1),
    )),
    when(
        unlisted(a(
            "up",
            "Select the texture above",
            Grid,
            &[key(Key::ArrowUp)],
            |m, _| m.row_move(false),
        )),
        |m| m.can_step_rows() && !m.looks_over_several(),
    ),
    when(
        unlisted(a(
            "down",
            "Select the texture below",
            Grid,
            &[key(Key::ArrowDown)],
            |m, _| m.row_move(true),
        )),
        |m| m.can_step_rows() && !m.looks_over_several(),
    ),
    unlisted(a(
        "extend-left",
        "Extend the selection to the left",
        Grid,
        &[shift(Key::ArrowLeft)],
        |m, _| m.grid_move(-1, true),
    )),
    unlisted(a(
        "extend-right",
        "Extend the selection to the right",
        Grid,
        &[shift(Key::ArrowRight)],
        |m, _| m.grid_move(1, true),
    )),
    when(
        unlisted(a(
            "extend-up",
            "Extend the selection up a row",
            Grid,
            &[shift(Key::ArrowUp)],
            |m, _| m.grid_move(-m.grid_row_step(), true),
        )),
        AppModel::can_step_rows,
    ),
    when(
        unlisted(a(
            "extend-down",
            "Extend the selection down a row",
            Grid,
            &[shift(Key::ArrowDown)],
            |m, _| m.grid_move(m.grid_row_step(), true),
        )),
        AppModel::can_step_rows,
    ),
    when(
        a(
            "open-preview",
            "Turn the preview on for the selected texture",
            Grid,
            &[key(Key::Enter), key(Key::Space)],
            |m, _| m.open_active(),
        ),
        |m| matches!(m.selection, crate::model::Selection::Item(_)) && m.expanded.is_none(),
    ),
    // `keys` also runs it on a mesh. The palette has `set-3d`.
    when(
        unlisted(a(
            CLOSE_PREVIEW,
            "Turn the preview off",
            Grid,
            &[key(Key::Escape)],
            |m, _| m.collapse(),
        )),
        |m| m.expanded.is_some(),
    ),
    // Preview
    a(
        "prev-texture",
        "Previous texture",
        Preview,
        &[key(Key::OpenBracket)],
        |m, _| m.expand_step(-1),
    ),
    a(
        "next-texture",
        "Next texture",
        Preview,
        &[key(Key::CloseBracket)],
        |m, _| m.expand_step(1),
    ),
    when(
        a(
            "lens",
            "Magnifier lens on or off",
            Preview,
            &[key(Key::L)],
            |m, _| m.view.lens = !m.view.lens,
        ),
        |m| !m.shows_cube() && !m.kept_dds_unread(),
    ),
    when(
        a(
            "tile",
            "Tile the picture 3×3 on or off",
            Preview,
            &[key(Key::T)],
            |m, _| m.view.tile = !m.view.tile,
        ),
        |m| !m.shows_cube() && !m.kept_dds_unread(),
    ),
    unlisted(a(
        "channel-rgba",
        "Show RGBA",
        Preview,
        &[key(Key::Num1)],
        |m, _| m.pick_channel(0),
    )),
    unlisted(a(
        "channel-r",
        "Show R",
        Preview,
        &[key(Key::Num2)],
        |m, _| m.pick_channel(1),
    )),
    unlisted(a(
        "channel-g",
        "Show G",
        Preview,
        &[key(Key::Num3)],
        |m, _| m.pick_channel(2),
    )),
    unlisted(a(
        "channel-b",
        "Show B",
        Preview,
        &[key(Key::Num4)],
        |m, _| m.pick_channel(3),
    )),
    unlisted(a(
        "channel-a",
        "Show A",
        Preview,
        &[key(Key::Num5)],
        |m, _| m.pick_channel(4),
    )),
    unlisted(a(
        "channel-mask",
        "Show the α-mask",
        Preview,
        &[key(Key::Num6)],
        |m, _| m.pick_channel(5),
    )),
    unlisted(a(
        "mip-up",
        "Larger mip",
        Preview,
        &[key(Key::PageUp)],
        |m, _| m.step_mip(-1),
    )),
    unlisted(a(
        "mip-down",
        "Smaller mip",
        Preview,
        &[key(Key::PageDown)],
        |m, _| m.step_mip(1),
    )),
    // Sets
    a(
        "rename",
        "Rename the selected set, or the inputs of the selected textures",
        Sets,
        &[key(Key::F2)],
        |m, ctx| {
            // Note RJ15 (owner): a set selection always renames the set. A texture selection renames inputs (Note LJ3).
            if m.inputs_rename_offered() && !m.rename_keys(RenameMode::Inputs).is_empty() {
                m.open_rename(RenameMode::Inputs);
            } else {
                m.ask_set_rename();
                // The palette runs this after the frame has drawn the set dialogs.
                ctx.request_repaint();
            }
        },
    ),
    when(
        a(
            RENAME_OUTPUTS,
            "Rename outputs of the selected PGPatcher PBR sets",
            Sets,
            &[],
            |m, _| m.open_rename(RenameMode::Outputs),
        ),
        |m| !m.inputs_rename_offered() && !m.rename_keys(RenameMode::Outputs).is_empty(),
    ),
    // 3D preview (ui::viewport3d handles them)
    listed(
        "3d-reset",
        "Recentre the 3D view (as a double-click)",
        View3d,
        &[key(Key::Home)],
    ),
    listed(
        "3d-debug",
        "Next 3D debug view (Lit, Albedo, Normals, …)",
        View3d,
        &[key(Key::V)],
    ),
    listed(
        "3d-copy",
        "Copy the 3D view as an image",
        View3d,
        &[ctrl_shift(Key::C)],
    ),
    // The JSON editor (its view handles them)
    listed(
        "json-next-error",
        "Next error in the PGPatcher JSON editor",
        JsonEditor,
        &[key(Key::F8)],
    ),
    listed(
        "json-prev-error",
        "Previous error in the PGPatcher JSON editor",
        JsonEditor,
        &[shift(Key::F8)],
    ),
    // A focused Problems row (Note FB9)
    listed(
        "problems-accept",
        "Accept the focused Problems row's suggestion and go to the next row",
        Problems,
        &[key(Key::Enter), key(Key::Space)],
    ),
    // Dialogs
    listed(
        "dialog-enter",
        "Press the dialog's safe default",
        Dialogs,
        &[key(Key::Enter)],
    ),
    listed(
        "dialog-esc",
        "Cancel the dialog",
        Dialogs,
        &[key(Key::Escape)],
    ),
];

/// The palette's Rename outputs.
const RENAME_OUTPUTS: &str = "rename-outputs";

/// The palette's own id: the one key that works from a text field.
pub const PALETTE: &str = "palette";

/// Esc on a picture or a mesh: it works wherever the focus is, but for a text field (Note RA10).
const CLOSE_PREVIEW: &str = "close-preview";

/// An action by id.
pub fn action(id: &str) -> Option<&'static Action> {
    actions().iter().find(|a| a.id == id)
}

/// The shortcut text of action `id`: "Ctrl+Y or Ctrl+Shift+Z"; empty without keys.
pub fn keys_text(id: &str) -> String {
    action(id)
        .map(|a| {
            a.keys
                .iter()
                .map(|s| s.text())
                .collect::<Vec<_>>()
                .join(" or ")
        })
        .unwrap_or_default()
}

pub(super) fn nif_history(
    ctx: &egui::Context,
    model: &AppModel,
) -> Option<super::meshes::UndoTarget> {
    if model.centre_over_meshes {
        return None;
    }
    super::meshes::undo_target(ctx)
}

pub(super) fn history_step(ctx: &egui::Context, model: &mut AppModel, undo: bool) {
    if !model.centre_over_meshes && super::meshes::request_undo(ctx, undo) {
        return;
    }
    if undo {
        model.undo();
    } else {
        model.redo();
    }
}

/// Save, where there is something to save by now: the text that was being typed can turn out to be what the project has.
pub(super) fn save(model: &mut AppModel) {
    if model.save_pending() {
        // A failed save raises its own dialog.
        let _ = model.save();
    }
}

/// Whether action `a` can run now. A20: Undo / Redo follow the NIF history while its editor is visible.
fn enabled(a: &Action, model: &AppModel, ctx: &egui::Context) -> bool {
    let nif = matches!(a.id, "undo" | "redo")
        .then(|| nif_history(ctx, model))
        .flatten();
    match nif {
        Some(t) if a.id == "undo" => t.can_undo,
        Some(t) => t.can_redo,
        // The text typed in another window may be the only unsaved edit, as for the header's Save.
        None => (a.enabled)(model) || a.id == "save" && super::centre_tabs::field_elsewhere(ctx),
    }
}

/// Whether an action's area applies now.
fn live(area: Area, model: &AppModel, meshes_view: bool) -> bool {
    match area {
        Area::Global => true,
        // Note FB7: a docked Presets or JSON tab in front owns the keys; the Selection under it stays put.
        Area::Grid | Area::Sets => {
            !meshes_view && model.centre_front() == crate::model::CentreTab::Selection
        }
        Area::Preview => {
            !meshes_view
                && model.expanded.is_some()
                && model.centre_front() == crate::model::CentreTab::Selection
        }
        Area::Dialogs | Area::View3d | Area::JsonEditor | Area::Problems => false,
    }
}

/// The main window when `keys` last ran.
#[derive(Clone, Copy, Default)]
struct AtStart {
    /// A widget had the focus.
    focused: bool,
    /// A text field had it.
    field: bool,
    /// A modal or a sets-column box was open.
    modal: bool,
}

fn at_start_id() -> egui::Id {
    egui::Id::unique("sdc-keys-focus")
}

fn at_start(ctx: &egui::Context) -> AtStart {
    ctx.data(|d| d.get_temp(at_start_id())).unwrap_or_default()
}

/// Note FC14: a text field has the keyboard focus (not any focused widget: a Problems row takes focus too). Save and
/// Ctrl+S are live for it, since it may hold the only unsaved edit.
pub(crate) fn text_field_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused())
        .is_some_and(|id| egui::text_edit::TextEditState::load(ctx, id).is_some())
}

/// Note NX2: a selected label copies at the end of the frame, after the focused text field, and would replace its text on
/// the system clipboard. So a window whose field has the keyboard keeps no label selected. Call it once everything is
/// drawn: the focus can move, and a label be selected, while the frame draws.
pub(crate) fn copy_from_the_field_alone(ctx: &egui::Context) {
    // egui drops the selections of all windows; the user may be selecting text in another one.
    if ctx.text_edit_focused() && ctx.input(|i| i.focused) {
        ctx.plugin::<egui::text_selection::LabelSelectionState>()
            .lock()
            .clear_selection();
    }
}

/// Whether a widget had the keyboard focus when this frame's `keys` ran (its start).
pub(crate) fn focused_at_start(ctx: &egui::Context) -> bool {
    at_start(ctx).focused
}

/// Run action `id` (the palette's pick).
pub fn run(id: &str, model: &mut AppModel, ctx: &egui::Context) {
    if let Some(a) = action(id) {
        dispatch(a, model, ctx);
    }
}

fn messages_block(ctx: &egui::Context, model: &AppModel) -> Option<&'static str> {
    (!super::edit_controls_visible(ctx, model))
        .then_some("Open a texture folder or edit a NIF in Meshes to see Messages.")
}

/// Note IL4: off while the Archives view shows, as their target is not on screen there: every action outside `Global`,
/// and these Global ones. A NIF Undo queued in Archives would run when the user returns to Meshes.
fn off_in_archives(a: &Action) -> bool {
    a.area != Area::Global
        || matches!(
            a.id,
            "messages" | "export" | "undo" | "redo" | "set-3d" | "live" | "mo2"
        )
}

/// Runs `a`, or, while text is being typed in another window, runs it once that has committed (Note RT1).
fn dispatch(a: &'static Action, model: &mut AppModel, ctx: &egui::Context) -> Option<&'static str> {
    if super::centre_tabs::field_elsewhere(ctx) {
        let main = ctx.clone();
        super::commit_first(ctx, model, move |m| {
            act(a, m, &main);
        });
        return Some(a.id);
    }
    act(a, model, ctx)
}

fn act(a: &Action, model: &mut AppModel, ctx: &egui::Context) -> Option<&'static str> {
    if off_in_archives(a) && super::header::archives_view_active(ctx) {
        return None;
    }
    if a.id == "messages" {
        if let Some(why) = messages_block(ctx, model) {
            model.status_line = why.into();
            return None;
        }
    }
    (a.run?)(model, ctx);
    Some(a.id)
}

/// Keep the request in the model while fields commit. A deferred callback would run before the next
/// frame checks which window owns the input (Notes FC8, TS6).
pub(super) fn try_open(ctx: &egui::Context, model: &mut AppModel, blocked: bool) {
    if !model.folder_wanted() {
        return;
    }
    if blocked
        || model.shell_blocks_open
        || model.nav.palette.is_some()
        || model.nav.sheet
        || model.rename_set.is_some()
        || super::presets::question_open(ctx, model)
        || ctx.input(|i| i.viewport().close_requested())
    {
        model.cancel_wanted("another question or a close request took priority");
    } else if ctx.egui_wants_keyboard_input() || super::centre_tabs::field_anywhere(ctx) {
        super::centre_tabs::end_typing(ctx);
        ctx.request_repaint();
    } else {
        model.open_wanted();
    }
}

/// The keys of this frame. Called first thing in the frame, before any widget has seen the input: Ctrl+K must not
/// reach a focused text field (egui's Ctrl+K deletes to the end of the line), and a key that runs an action is
/// consumed so no widget acts on it too. Nothing fires while a dialog, a modal, a popup or a sets-column box
/// (`set_modal`) is open, and only Ctrl+K and Ctrl+S while a widget has the keyboard focus (Task 2's guard; Ctrl+S
/// commits the field first, Note FC8), and Esc while that widget is no text field (Note RA10). `mesh`: the centre shows a
/// set on its mesh. Returns the id of the action that ran.
pub fn keys(
    ctx: &egui::Context,
    model: &mut AppModel,
    set_modal: bool,
    mesh: bool,
) -> Option<&'static str> {
    super::run_deferred(ctx, model);
    // egui drops the focus on Esc before any widget runs, so a field focused at the last frame's start still owns
    // this frame's Esc (it only leaves the field).
    let (focused, field) = (ctx.egui_wants_keyboard_input(), text_field_focused(ctx));
    let before = at_start(ctx);
    let modal = set_modal || ctx.memory(|m| m.top_modal_layer().is_some());
    let now = AtStart {
        focused,
        field,
        modal,
    };
    ctx.data_mut(|d| d.insert_temp(at_start_id(), now));
    let esc = ctx.input(|i| i.key_pressed(Key::Escape));
    let text = focused || before.focused && esc;
    let in_field = field || before.field && esc;
    let blocked = modal
        || model.dialog.is_some()
        || egui::Popup::is_any_open(ctx)
        || super::columns::combo_menu_open(ctx);
    try_open(ctx, model, blocked);
    if blocked || model.dialog.is_some() {
        return None;
    }
    // Note FC8 (supersedes AG23 and AG32's refusal): Ctrl+S in a text field ends the edit, which commits on its focus
    // loss this frame, and saves next frame if that left anything unsaved.
    if field || super::centre_tabs::field_elsewhere(ctx) {
        let keys = action("save").map_or(&[][..], |a| a.keys);
        if keys
            .iter()
            .any(|s| ctx.input_mut(|i| i.consume_key(s.mods, s.key)))
        {
            super::after_commit(ctx, model, save);
            return Some("save");
        }
    }
    let meshes = super::header::meshes_view_active(ctx);
    let archives = super::header::archives_view_active(ctx);
    let a = pressed(
        ctx,
        |a| {
            live(a.area, model, meshes)
                && !(archives && off_in_archives(a))
                && (!text
                    || a.id == PALETTE
                    || a.id == "save"
                    || a.id == CLOSE_PREVIEW && !in_field)
        },
        |a| enabled(a, model, ctx) || mesh && a.id == CLOSE_PREVIEW,
    )?;
    dispatch(a, model, ctx)
}

/// The action among the `live` ones whose key is pressed, if it is `on`. The key is consumed.
/// Trace #7: a disabled action keeps its keys in the match when an enabled action shares the key (egui ignores
/// an extra Shift, so Ctrl+Shift+Z with nothing to redo would otherwise be Undo). It eats the key, runs nothing.
fn pressed(
    ctx: &egui::Context,
    live: impl Fn(&Action) -> bool,
    on: impl Fn(&Action) -> bool,
) -> Option<&'static Action> {
    let mut pairs: Vec<(&'static Action, Shortcut, bool)> = actions()
        .iter()
        .filter(|a| a.run.is_some() && !a.keys.is_empty() && live(a))
        .flat_map(|a| {
            let on = on(a);
            a.keys.iter().map(move |s| (a, *s, on))
        })
        .collect();
    keep_disabled_shadows(&mut pairs);
    pairs.sort_by_key(|(_, s, _)| std::cmp::Reverse(s.weight()));
    let (a, _, on) = pairs
        .into_iter()
        .find(|(_, s, _)| ctx.input_mut(|i| i.consume_key(s.mods, s.key)))?;
    on.then_some(a)
}

/// Note RT2: the keys of a popped-out window's frame, before its view draws: the Global actions, under the rules of
/// [`keys`], for a modal of the main window too. They run in the main window's next frame. Undo and Redo are the
/// project's, as with a tool docked over Meshes: the NIF editor is in the other window.
pub(super) fn popped_keys(ctx: &egui::Context, model: &mut AppModel) {
    let key = |e: &egui::Event| matches!(e, egui::Event::Key { pressed: true, .. });
    if !ctx.input(|i| i.events.iter().any(key))
        || at_start(ctx).modal
        || model.dialog.is_some()
        || model.nav.palette.is_some()
        || model.nav.sheet
        || egui::Popup::is_any_open(ctx)
        || ctx.memory(|m| m.top_modal_layer().is_some())
    {
        return;
    }
    let text = ctx.egui_wants_keyboard_input();
    let typing = text_field_focused(ctx) || super::centre_tabs::field_elsewhere(ctx);
    let archives = super::header::archives_view_active(ctx);
    let hit = pressed(
        ctx,
        |a| {
            a.area == Area::Global
                && !(archives && off_in_archives(a))
                && (!text || a.id == PALETTE || a.id == "save")
        },
        |a| (a.enabled)(model) || a.id == "save" && typing,
    );
    let Some(a) = hit else {
        return;
    };
    let main = ctx.clone();
    super::commit_first(ctx, model, move |m| {
        match a.id {
            "undo" => m.undo(),
            "redo" => m.redo(),
            _ => {
                act(a, m, &main);
            }
        }
        // What it opened is in the main window and takes the keyboard there.
        let messages = a.id == "messages" && m.messages.is_open();
        if m.dialog.is_some() || m.nav.palette.is_some() || m.nav.sheet || messages {
            main.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        }
    });
}

/// Keeps every enabled pair, and a disabled pair only when an enabled one shares its key (it eats the key, trace #7)
/// but not its exact (key, modifiers): an enabled twin of the same shortcut must win.
fn keep_disabled_shadows<T>(pairs: &mut Vec<(T, Shortcut, bool)>) {
    let live: Vec<Shortcut> = pairs.iter().filter(|p| p.2).map(|p| p.1).collect();
    pairs.retain(|p| p.2 || (live.iter().any(|s| s.key == p.1.key) && !live.contains(&p.1)));
}

/// The sheet and the palette, while open. Drawn with the dialogs, so both views have them. The palette waits while one
/// of those is open (Note RH2): it reads the arrows itself, and they are the dialog's.
pub fn draw(ctx: &egui::Context, model: &mut AppModel) {
    if model.nav.sheet {
        sheet(ctx, model);
    }
    if model.nav.palette.is_some() && model.dialog.is_none() {
        palette(ctx, model);
    }
}

/// The actions with a key and their shortcut texts, as the F1 sheet lists them.
static SHEET: std::sync::LazyLock<Vec<(&'static Action, String)>> =
    std::sync::LazyLock::new(|| {
        let keyed = actions().iter().filter(|a| !a.keys.is_empty());
        keyed.map(|a| (a, keys_text(a.id))).collect()
    });

/// The F1 sheet: every action with a key, by area.
fn sheet(ctx: &egui::Context, model: &mut AppModel) {
    let mut close = false;
    let k = super::dialogs::modal_keys(ctx, "keys-sheet", true, false, |ui| {
        ui.heading("Keyboard shortcuts");
        ui.spacing_mut().scroll = crate::look::thin_scroll();
        egui::ScrollArea::vertical()
            .max_height(520.0)
            .show(ui, |ui| {
                // Note RJ1: each section is its own grid, so the longest key of all (the font is monospaced) sets the
                // column of each.
                let mono = egui::TextStyle::Monospace.resolve(ui.style());
                let longest = SHEET
                    .iter()
                    .map(|(_, k)| k)
                    .max_by_key(|k| k.chars().count());
                let keys_w = longest.map_or(0.0, |k| super::text_width(ui, k, &mono));
                for area in Area::ALL {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(area.title()).strong());
                    egui::Grid::new(("keys-sheet", area.title()))
                        .num_columns(2)
                        .striped(true)
                        .show(ui, |ui| {
                            for (a, keys) in SHEET.iter().filter(|(a, _)| a.area == area) {
                                ui.horizontal(|ui| {
                                    ui.set_min_width(keys_w);
                                    ui.monospace(keys);
                                });
                                ui.label(a.label);
                                ui.end_row();
                            }
                        });
                }
            });
        ui.weak("Ctrl+K command palette: Enter runs the highlighted result; the arrows move the highlight.");
        close = ui.button("Close").clicked();
    });
    if close || k.cancel || k.enter {
        model.nav.sheet = false;
    }
}

/// The palette's actions in an area that applies: those that are on, and those that are off.
fn palette_actions(
    model: &AppModel,
    ctx: &egui::Context,
) -> (Vec<&'static Action>, Vec<&'static Action>) {
    let meshes_view = super::header::meshes_view_active(ctx);
    let archives = super::header::archives_view_active(ctx);
    actions()
        .iter()
        .filter(|a| {
            a.palette
                && a.run.is_some()
                && live(a.area, model, meshes_view)
                && !(archives && off_in_archives(a))
                // Note HJ1: absent, not greyed.
                && (a.id != RENAME_OUTPUTS || (a.enabled)(model))
        })
        // Not in `enabled`: Ctrl+M still runs while Messages is off, to say why on the status line.
        .partition(|a| {
            enabled(a, model, ctx) && (a.id != "messages" || messages_block(ctx, model).is_none())
        })
}

/// Note RH2: the action of `off` that matches `query` better than `first`, the best result: its greyed row, with the
/// reason.
fn best_off(
    model: &AppModel,
    off: &[&'static Action],
    query: &str,
    first: Option<&Hit>,
) -> Option<Hit> {
    if query.trim().is_empty() {
        return None;
    }
    let (mut hit, a) = off
        .iter()
        .filter_map(|a| {
            let hit = Hit {
                rank: rank(query, a.label).filter(|r| *r < SCATTERED)?,
                group: 0,
                label: a.label.into(),
                detail: String::new(),
                pick: Pick::Action(a.id),
            };
            Some((hit, a))
        })
        .min_by_key(|(h, _)| h.order())?;
    if first.is_some_and(|f| f.order() <= hit.order()) {
        return None;
    }
    hit.label = format!("{}: {}", a.label, why_off(a.id, model));
    Some(hit)
}

/// Why the palette's action `id`, which is off, can't run.
fn why_off(id: &str, model: &AppModel) -> String {
    match id {
        "undo" => "nothing to undo".into(),
        "redo" => "nothing to redo".into(),
        "save" => "nothing to save".into(),
        "messages" => "open a texture folder or edit a NIF in Meshes first".into(),
        "open-preview" if model.expanded.is_some() => "it is on".into(),
        "open-preview" => "select a texture first".into(),
        "open" => model.picker.off().unwrap_or_default().into(),
        "lens" | "tile" if model.kept_dds_unread() => "no picture yet".into(),
        "lens" | "tile" => "not for cubes".into(),
        "json-editor" => super::header::shows_json_editor(model)
            .err()
            .unwrap_or_default()
            .into(),
        "export" => model.export_off().unwrap_or_default().into(),
        _ => "not available now".into(),
    }
}

/// The Ctrl+K palette: a search field over the actions, the textures and the sets.
fn palette(ctx: &egui::Context, model: &mut AppModel) {
    let Some(mut p) = model.nav.palette.clone() else {
        return;
    };
    let (on, off) = palette_actions(model, ctx);
    let offered: Vec<_> = on
        .iter()
        .map(|a| (a.id, a.label, keys_text(a.id)))
        .collect();
    let mut chosen = None;
    let k = super::dialogs::modal_keys(ctx, "palette", true, false, |ui| {
        ui.set_min_width(420.0);
        // Before the field, so it does not move its cursor with them; a second Ctrl+K must not reach it either (egui's
        // Ctrl+K deletes to the end of the line).
        let (up, down) = ui.input_mut(|i| {
            i.consume_key(Modifiers::COMMAND, Key::K);
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
            )
        });
        let r = super::name_input(
            crate::look::text_box(
                ui,
                egui::TextEdit::singleline(&mut p.query)
                    .hint_text("Search actions, textures and sets")
                    .desired_width(f32::INFINITY),
            ),
            "Search actions, textures and sets",
        );
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        // The field keeps the focus while the palette is open: typing always searches.
        if p.focus || !r.has_focus() {
            r.request_focus();
            p.focus = false;
        }
        // The arrows move the highlight: egui must not move the focus to a result row with them.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                r.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
        let open = p.seen.as_ref() != Some(&p.query);
        let mut hits = model.palette_hits(&p.query, &offered);
        let off = best_off(model, &off, &p.query, hits.first());
        // The rows from here on can be picked.
        let first = usize::from(off.is_some());
        hits.splice(0..0, off);
        // Notes FI8, RH2: an empty query, a scattered match and an action that is off give no default row, so Enter never
        // runs something by chance.
        let named = !p.query.trim().is_empty()
            && first == 0
            && hits.first().is_some_and(|h| h.rank < SCATTERED);
        // An Enter of the frame an action came on in was not meant for its row, which was not on screen yet.
        let unseen = open && named && !r.changed();
        let mut at = if open {
            named.then_some(0)
        } else {
            let kept = |pick: &Pick| hits[first..].iter().position(|h| h.pick == *pick);
            p.pick.as_ref().and_then(kept).map(|i| i + first)
        };
        if (up || down) && first < hits.len() {
            at = Some(match at {
                None => first,
                Some(i) if up => i.saturating_sub(1).max(first),
                Some(i) => (i + 1).min(hits.len() - 1),
            });
        }
        if open {
            p.seen = at.map(|_| p.query.clone());
        }
        if p.pick.as_ref() != at.map(|i| &hits[i].pick) {
            p.pick = at.map(|i| hits[i].pick.clone());
        }
        if hits.is_empty() {
            ui.weak("Nothing matches.");
        }
        let row = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical()
            .max_height(360.0)
            .auto_shrink([false, true])
            .show_rows(ui, row, hits.len(), |ui, range| {
                for i in range {
                    let h = &hits[i];
                    if i < first {
                        ui.add_enabled(false, egui::Button::selectable(false, &h.label));
                        continue;
                    }
                    let text = format!("{}   {}", h.label, h.detail);
                    let selected = at == Some(i);
                    let r = ui.selectable_label(selected, text);
                    if selected && (up || down) {
                        r.scroll_to_me(None);
                    }
                    if r.clicked() {
                        chosen = Some(h.pick.clone());
                    }
                }
            });
        if enter && at.is_some() && !unseen {
            chosen = chosen.take().or_else(|| p.pick.clone());
        }
    });
    if k.cancel {
        model.nav.palette = None;
        return;
    }
    let Some(pick) = chosen else {
        model.nav.palette = Some(p);
        return;
    };
    model.nav.palette = None;
    match &pick {
        Pick::Action(id) => run(id, model, ctx),
        _ => {
            // A texture or a set is picked in the Textures view.
            super::navigate(ctx, model, move |ctx, m| {
                super::header::set_meshes_view(ctx, false);
                m.palette_pick(&pick);
            });
        }
    }
}

/// The "All shortcuts" table of docs/wiki/GUI-Guide.md, from [`actions`]: one row per action with a key.
pub fn markdown_table() -> String {
    let mut s = String::from("| Area | Keys | Action |\n|---|---|---|\n");
    for area in Area::ALL {
        for a in actions()
            .iter()
            .filter(|a| a.area == area && !a.keys.is_empty())
        {
            let (area, detail) = if a.id == "dialog-enter" {
                ("[Dialogs](GUI-Guide.md#dialogs)", ". In the [set-drop dialog](GUI-Sets-Column.md#moving-textures-between-sets), an unfocused Enter uses an available remembered answer. A focused answer button takes Enter itself. Replace still needs a click.")
            } else {
                (area.title(), "")
            };
            let _ = writeln!(s, "| {area} | {} | {}{detail} |", keys_text(a.id), a.label);
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sc(mods: Modifiers) -> Shortcut {
        Shortcut { mods, key: Key::Z }
    }

    #[test]
    fn a_disabled_pair_yields_to_an_enabled_twin_but_shadows_a_different_modifier() {
        let mut pairs = vec![
            (1, sc(Modifiers::COMMAND), true),
            (2, sc(Modifiers::COMMAND), false), // same (key, mods) as an enabled pair: dropped
            (3, sc(Modifiers::COMMAND | Modifiers::SHIFT), false), // same key only: kept (trace #7)
            (
                4,
                Shortcut {
                    mods: Modifiers::NONE,
                    key: Key::Enter,
                },
                false,
            ), // key nothing enabled uses: dropped
        ];
        keep_disabled_shadows(&mut pairs);
        let ids: Vec<i32> = pairs.iter().map(|p| p.0).collect();
        assert_eq!(ids, vec![1, 3]);
    }
}
