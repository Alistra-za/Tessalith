//! egui drawing of the model (M3a spec §2). No logic beyond mapping input to model calls.
pub mod about;
pub mod actions;
pub mod also_tab;
pub mod archives;
pub mod bottom;
pub mod bulk_panel;
pub mod centre_tabs;
pub mod cm_card;
pub mod color;
pub mod columns;
pub mod cs_pbr;
pub mod cube_section;
pub mod dialogs;
pub mod drawer;
pub mod group;
pub mod header;
pub mod helper_panel;
pub mod input_name;
mod inspector_section;
pub mod json_editor;
pub mod marker_dialog;
mod match_row;
pub mod meshes;
pub mod messages;
pub mod motion;
mod number_input;
pub mod pack_dialog;
pub mod panel_ids;
pub mod path_picker;
pub mod pgp_fields;
pub mod presets;
pub mod preview;
pub mod problems;
pub mod rename_dialog;
pub mod review;
pub mod row_reveal;
pub mod set_editor;
pub mod set_preview;
pub mod sets_column;
pub mod settings_panel;
pub mod settings_tab;
pub mod skin_card;
pub mod slot_commands;
pub mod status;
pub mod thumbs;
pub mod type_picker;
pub mod viewport3d;
pub mod xpmf;

use crate::model::picker::PickerPurpose;
use crate::model::{AppModel, CentreTab, Selection};
use eframe::egui;
use std::cell::RefCell;

/// The badge rule lives in the model (the "Has warnings" filter shares it).
pub use crate::model::counts_toward_badge;

/// Retain a drawing value while it is in use. Text layout must run outside the context lock.
fn paint_cached<T: Clone + Send + Sync + 'static>(
    ctx: &egui::Context,
    key: egui::Id,
    build: impl FnOnce() -> T,
) -> T {
    type Cache<T> = egui::cache::FramePublisher<egui::Id, T>;
    if let Some(value) = ctx.memory_mut(|m| {
        let cache = m.caches.cache::<Cache<T>>();
        let value = cache.get(&key)?.clone();
        cache.set(key, value.clone());
        Some(value)
    }) {
        return value;
    }
    let value = build();
    ctx.memory_mut(|m| m.caches.cache::<Cache<T>>().set(key, value.clone()));
    value
}

/// Measurements of paint work on the current GUI thread.
#[cfg(feature = "test-hooks")]
pub mod paint_counts {
    use std::cell::Cell;

    #[derive(Clone, Copy)]
    pub enum Work {
        Title,
        TitleFit,
        ShortTitles,
        OutputSummary,
        OutputLine,
        Format,
        Picker,
        FoldedNames,
        FoldedGroups,
        FoldedItemLookups,
        DropPosition,
        PanelSize,
    }

    thread_local! { static BUILDS: Cell<[usize; 12]> = const { Cell::new([0; 12]) }; }

    impl Work {
        pub(super) fn built(self) {
            BUILDS.with(|b| {
                let mut counts = b.get();
                counts[self as usize] += 1;
                b.set(counts);
            });
        }
        pub fn count(self) -> usize {
            BUILDS.with(|b| b.get()[self as usize])
        }
    }
}

/// Per-window drawing state that is not part of the model.
#[derive(Default)]
pub struct State {
    pub thumbs: thumbs::ThumbCache,
    pub drawer: drawer::DrawerState,
    pub preview: preview::PreviewUi,
    pub drops: sets_column::DropState,
    pub slot_cmds: slot_commands::SlotCmdState,
    /// What is on the GPU; set by the app, empty in tests.
    pub gpu: preview::GpuStatus,
    /// The set preview (P1-A). `Default` is disabled and does no IO; `SdcApp::new` builds the enabled one.
    pub set3d: crate::model::set_preview::SetPreview,
    /// The `model.folder_epoch` `drops` and `slot_cmds` belong to; `None` until the first frame adopts it.
    pub folder_epoch: Option<u64>,
    /// The `model.ids_epoch` the ids `drops` and `slot_cmds` hold belong to; `None` until the first frame adopts it.
    pub ids_epoch: Option<u64>,
}

thread_local! {
    static TEST_STATE: RefCell<State> = RefCell::new(State::default());
}

/// Draw with a thread-local [`State`]: for tests, which have no app to own one.
pub fn draw(ui: &mut egui::Ui, model: &mut AppModel) {
    TEST_STATE.with(|s| draw_with(ui, model, &mut s.borrow_mut()));
}

fn centre_id() -> egui::Id {
    egui::Id::unique("centre-rect")
}

/// A9: the centre's rect as of the last frame: the CentralPanel's in the Sets view, the area under the header and
/// the scan row in the Meshes view (K7: it has no CentralPanel of ours).
pub fn centre_rect(ctx: &egui::Context) -> Option<egui::Rect> {
    ctx.data(|d| d.get_temp(centre_id()))
}

/// Call just before `bottom::draw`: the area under the header (the Sets view's CentralPanel overwrites it later).
pub fn record_centre_rect(ui: &egui::Ui) {
    let r = ui.available_rect_before_wrap();
    ui.ctx().data_mut(|d| d.insert_temp(centre_id(), r));
}

pub fn draw_with(ui: &mut egui::Ui, model: &mut AppModel, state: &mut State) {
    draw_with_scan(ui, model, state, None);
}

pub(crate) fn new_project_line(ui: &mut egui::Ui, model: &mut AppModel) {
    if model.never_saved && model.needs_write() {
        panel_ids::top(ui, "new-project-line").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("New project: nothing saved yet.");
                let r = ui.button("Write project files now").on_hover_text(
                    "Writes sdc.toml and sdc-project.toml with the types Tessalith set, so sdc.exe plans the same.",
                );
                commit_click(ui, &r, model, AppModel::write_project_now);
            });
        });
    } else {
        // A panel consumes one parent id. Keep focused editors and pending values stable as the line appears.
        ui.skip_ahead_auto_ids(1);
    }
}

/// A pending or visible modal owns the window, including Explorer and in-app drops (Note JW2).
pub(crate) fn drop_blocked(
    ctx: &egui::Context,
    model: &AppModel,
    drops: &sets_column::DropState,
    cmds: &slot_commands::SlotCmdState,
) -> bool {
    model.dialog.is_some()
        || drops.pending.is_some()
        || cmds.open.is_some()
        || ctx.memory(|m| m.top_modal_layer()).is_some()
}

pub(crate) fn scan_feedback(ui: &mut egui::Ui, meshes: &mut crate::model::meshes::MeshesModel) {
    if meshes::scan_row_shown(meshes) {
        panel_ids::top(ui, "textures-scan").show(ui, |ui| meshes::scan_row(ui, meshes));
    } else {
        // The panel takes one parent auto id; keeping the slot stops every later auto-id widget (the Filter files and
        // Search textures fields) changing id, and losing keyboard focus, when a scan starts or ends.
        ui.skip_ahead_auto_ids(1);
    }
    meshes::scan_dialogs(ui.ctx(), meshes);
}

/// [`draw_with`] with the mod scan's row under the header (the app passes its Meshes model; tests pass `None`).
pub fn draw_with_scan(
    ui: &mut egui::Ui,
    model: &mut AppModel,
    state: &mut State,
    scan: Option<&mut crate::model::meshes::MeshesModel>,
) {
    state.thumbs.sweep(model.items_rev());
    // The texture panel's forced-open latch follows the selection even in a frame no panel draws.
    model.observe_panel_selection();
    // A Go to no row took (its texture or field was never drawn) is dropped after a few passes. Every frame: an
    // `Option` test and a compare, no allocation (Note LH7).
    if model.nav.reveal_field.as_ref().is_some_and(|r| {
        ui.ctx().cumulative_pass_nr() > r.pass + crate::model::nav::REVEAL_FIELD_PASSES
    }) {
        model.nav.reveal_field = None;
    }
    // Likewise for a set that got another id; a refusal holds none.
    if state
        .ids_epoch
        .replace(model.ids_epoch)
        .is_some_and(|e| e != model.ids_epoch)
    {
        let refused = |p: &sets_column::Pending| matches!(p, sets_column::Pending::Refused(_));
        state.drops.pending = state.drops.pending.take().filter(refused);
        state.slot_cmds = Default::default();
        sets_column::end_id_drag(ui.ctx());
    }
    // Trace-debug #52: a modal or Slot commands left open would act on the new folder's set of the same id.
    if state
        .folder_epoch
        .replace(model.folder_epoch)
        .is_some_and(|e| e != model.folder_epoch)
    {
        state.drops = sets_column::DropState {
            last_choice: state.drops.last_choice,
            ..Default::default()
        };
        state.slot_cmds = Default::default();
    }
    // Item 17: files dropped from Explorer wait for a slot card to take them (see the end of this function).
    let modal = drop_blocked(ui.ctx(), model, &state.drops, &state.slot_cmds);
    let paths: Vec<std::path::PathBuf> = if modal {
        ui.input(|i| {
            if let Some(f) = i.raw.dropped_files.first() {
                model.open_skipped(f.path(), "a dialog is open");
            }
        });
        Vec::new()
    } else {
        ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        })
    };
    // A folder drop waits for the focused field as a click does (Note FC8): the field commits as it draws this frame.
    if !paths.is_empty() {
        centre_tabs::end_typing(ui.ctx());
    }
    let previous_strip = state.drops.strip.take();
    state.drops.file = (!paths.is_empty()).then(|| {
        // Note JW2: a release on the previous strip belongs to Sets even if the editor now occupies that space.
        let pos = drop_pos(ui.ctx())
            .filter(|&p| sets_column::strip_owner_at(&previous_strip, p).is_none());
        sets_column::FileDrop { paths, pos }
    });
    run_deferred(ui.ctx(), model);
    if model.before_click.is_some() {
        let left = ui.ctx().options(|o| o.input_options.max_double_click_delay)
            - f64::from(ui.input(|i| i.pointer.time_since_last_click()));
        if left > 0.0 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(left));
        } else {
            model.end_pending_click();
        }
    }
    model.follow_preview();
    // First, before any widget sees the keys (items 5 and 19).
    let mesh = mesh_up(model, &state.set3d);
    actions::keys(
        ui.ctx(),
        model,
        state.drops.pending.is_some() || state.slot_cmds.open.is_some(),
        mesh,
    );
    // Before the columns get their widths and the new picture is compared below.
    model.follow_preview();
    // The column sets it again if it draws; a hidden or collapsed column leaves Up and Down off.
    model.nav.cols = 0;
    if let Some(m) = scan {
        header::draw(ui, model, Some(&mut *m));
        new_project_line(ui, model);
        scan_feedback(ui, m);
    } else {
        header::draw(ui, model, None);
        new_project_line(ui, model);
    }
    // A9: what is left under the header and the scan row, for windows that must not cover them.
    record_centre_rect(ui);
    // Under the header and the scan row, before the columns (R7).
    bottom::draw(ui, model, &mut state.drawer, false);
    // Note FB7: a new selection (or preview) brings the selection back to the front of the centre.
    let changed = ui.data_mut(|d| {
        let prev = d.get_temp_mut_or_insert_with(egui::Id::unique("centre-tab-seen"), || {
            let set = selected_set_id(model);
            (model.selection.clone(), model.expanded.clone(), set)
        });
        if prev.0 == model.selection && prev.1 == model.expanded {
            false
        } else {
            // A plan can give the selected set another key: that is no new selection. A set that gets its first file
            // or loses its last one counts as one: its editor starts anew.
            let set = selected_set_id(model);
            let both_keyed = matches!(
                (&prev.0, &model.selection),
                (Selection::Set(_), Selection::Set(_))
            );
            let same_set = both_keyed
                && matches!((&prev.2, &set), (Some(a), Some(b)) if engine::sets::same_id(a, b));
            let changed = !same_set || prev.1 != model.expanded;
            prev.0.clone_from(&model.selection);
            prev.1.clone_from(&model.expanded);
            prev.2 = set;
            changed
        }
    });
    if changed {
        model.centre_tab = CentreTab::Selection;
    }
    let window_clip = ui.clip_rect();
    // Note RJ8: a column's own height can be more than a small window has left, and its line is painted by this `ui`.
    ui.set_clip_rect(window_clip.intersect(ui.available_rect_before_wrap()));
    // A11: no columns until a folder is open. Note JI7: nothing is drawn at the window's right edge in any state.
    if model.root.is_some() {
        let (thumbs, drops, cmds) = (&mut state.thumbs, &mut state.drops, &mut state.slot_cmds);
        // Each column stops at its minimum and leaves the columns after it theirs and the centre its floor. Note RI: the
        // floor doesn't ask what the centre shows, so a click moves no column; the set editor and the picture fit what they
        // get.
        let floor = set_preview::CENTRE_MIN;
        let mesh = set_preview::cards_on_mesh(model, &state.set3d);
        let (hidden, collapsed) = Column::Sets.flags(&mut model.settings);
        let textures_max = ui.available_width() - sets_reserved(*hidden, *collapsed) - floor;
        column_panel(
            ui,
            Column::Textures,
            TEXTURES_W,
            columns::TEXTURES_MIN..=textures_max,
            model,
            |ui, model| {
                columns::textures(ui, model, thumbs);
            },
        );
        column_panel(
            ui,
            Column::Sets,
            SETS_W,
            columns::SETS_MIN..=ui.available_width() - floor,
            model,
            |ui, model| {
                drops.strip = previous_strip;
                sets_column::draw(ui, model, thumbs, drops, cmds, mesh);
            },
        );
    }
    model.check_card_item();
    // Note RA2: after every click of the columns, so the first frame with a new selection shows it.
    model.follow_preview();
    let three_d = mesh_up(model, &state.set3d);
    let c = egui::CentralPanel::default().show(ui, |ui| centre(ui, model, state, three_d));
    ui.set_clip_rect(window_clip);
    ui.ctx()
        .data_mut(|d| d.insert_temp(centre_id(), c.response.rect));
    // Folders (or files, which stand for their folder) dropped anywhere but on a slot card open like Open folder
    // (spec §5.1).
    if let Some(f) = state.drops.file.take() {
        model.want_dropped(&f.paths);
        let blocked = drop_blocked(ui.ctx(), model, &state.drops, &state.slot_cmds)
            || egui::Popup::is_any_open(ui.ctx())
            || columns::combo_menu_open(ui.ctx());
        actions::try_open(ui.ctx(), model, blocked);
    }
    if let Some(id) = model.rename_set.take() {
        state.drops.pending = Some(sets_column::Pending::Rename {
            text: id.clone(),
            id,
            error: None,
        });
    }
    // Here, not in the Sets column: a hidden column must still show a drop's Replace prompt (item 17).
    if let Some(why) = ui
        .ctx()
        .data_mut(|d| d.remove_temp::<String>(egui::Id::unique("share-refused")))
    {
        state.drops.pending = Some(sets_column::Pending::Refused(why));
    }
    sets_column::pending_modal(ui.ctx(), model, &mut state.drops);
    // Here, not in the set editor: a pill member's slot menu opens it while a texture is selected (F3a Task 8).
    slot_commands::draw(ui.ctx(), model, &mut state.slot_cmds);
    dialogs::draw(ui.ctx(), model);
    centre_tabs::popped(ui.ctx(), model);
    // AG132: only while the centre shows the 3D view (not over an expanded preview, the bulk panel or a tab). The front
    // tab is read here, after `centre()` ran: a strip click this frame must show or hide the window this frame.
    set_preview::settings_window(
        ui.ctx(),
        model,
        three_d && model.centre_front() == CentreTab::Selection && set_editor_shown(model, three_d),
    );
    // T7 K10: last, so it is over everything and survives a virtualised source.
    columns::drag_ghost(ui.ctx(), model, &mut state.thumbs);
    // Note FB7: this view has the centre, so a view opened this frame is already shown.
    model.reveal_centre = false;
}

/// The id of the selected set, when a set is selected and there.
fn selected_set_id(model: &AppModel) -> Option<String> {
    let active = model.resolved_selection();
    let set = matches!(active.selection, Selection::Set(_) | Selection::SetId(_));
    active
        .index
        .filter(|_| set)
        .map(|i| active.views[i].id.clone())
}

/// Whether the centre shows a set on its mesh, for the selection as it is now.
fn mesh_up(model: &AppModel, s: &crate::model::set_preview::SetPreview) -> bool {
    let shown = if model.in_bulk() {
        &Selection::None
    } else {
        &model.selection
    };
    set_preview::mesh_shown(model, s, shown)
}

/// Note FC8: runs `f` now, or, while a text field had the focus at this frame's start, ends the edit (the field
/// commits on its focus loss when it draws this frame) and runs `f` first thing next frame. One click or key, never a
/// second: the deferral is one frame, for a press and release that landed in one frame (a touchpad tap, a slow frame,
/// Ctrl+S), so the field's commit lands before the save, the export or the new selection (supersedes CA14/BS7/BS14's
/// refusal; BN3's deferral). The field may be in another window of the app (Note RT1).
pub(crate) fn after_commit(
    ctx: &egui::Context,
    model: &mut AppModel,
    f: impl FnOnce(&mut AppModel) + 'static,
) {
    if !ctx.egui_wants_keyboard_input()
        && !actions::focused_at_start(ctx)
        && !centre_tabs::field_anywhere(ctx)
    {
        return f(model);
    }
    commit_first(ctx, model, f);
}

/// Ends the typing in every window and runs `f` in the main window's first frame after all of it has committed.
fn commit_first(
    ctx: &egui::Context,
    model: &mut AppModel,
    f: impl FnOnce(&mut AppModel) + 'static,
) {
    centre_tabs::end_typing(ctx);
    model.after_commit.push(Box::new(f));
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}

/// Note FC8: what waited for a text field to commit; the field drew since, so it has. Called at the start of the main
/// window's frame.
pub(crate) fn run_deferred(ctx: &egui::Context, model: &mut AppModel) {
    if !centre_tabs::main_starts(ctx) {
        return;
    }
    for f in std::mem::take(&mut model.after_commit) {
        f(model);
    }
}

/// `after_commit` for a click that replaces what the centre shows: the focused field, the set editor's or the docked
/// tool's, draws once more and commits first.
pub(super) fn navigate(
    ctx: &egui::Context,
    model: &mut AppModel,
    f: impl FnOnce(&egui::Context, &mut AppModel) + 'static,
) {
    let nav_ctx = ctx.clone();
    after_commit(ctx, model, move |m| f(&nav_ctx, m));
}

/// Note FC8: a button that saves (Save, Export, Review's Export) blurs a focused text field on the press, so the
/// field commits on that frame and the release runs `f` (`after_commit` covers a press and release in one frame).
pub(crate) fn commit_click(
    ui: &egui::Ui,
    r: &egui::Response,
    model: &mut AppModel,
    f: impl FnOnce(&mut AppModel) + 'static,
) {
    blur_on_press(ui, r.rect);
    if r.clicked() {
        after_commit(ui.ctx(), model, f);
    }
}

/// Whether a click on `r` came from Enter or Space. `clicked()` is true for those as for the pointer; a screen reader's
/// click counts as a pointer's.
pub(crate) fn by_key(r: &egui::Response) -> bool {
    r.has_focus()
        && r.ctx
            .input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space))
}

/// The accent (Note IN13): `b` filled with the selection colour, the header Review button's fill. It is the one place
/// that colour is chosen for a button, and a page gives it to one control per state.
pub(crate) fn accent_fill<'a>(ui: &egui::Ui, b: egui::Button<'a>) -> egui::Button<'a> {
    b.fill(ui.visuals().selection.bg_fill)
}

/// The height of an accent button: two rows, what the header's Review button rests at.
pub(crate) fn accent_height(ui: &egui::Ui) -> f32 {
    2.0 * ui.spacing().interact_size.y
}

/// The ring a keyboard-focused accent button or tile wears: 2 px in the selection stroke's colour, outside it, since the
/// button's own focus stroke is as light as the fill it sits on, and a tile has none.
pub(crate) fn accent_focus_ring(ui: &egui::Ui, r: &egui::Response) {
    if r.has_focus() {
        ui.painter().rect_stroke(
            r.rect.expand(2.0),
            ui.visuals().widgets.inactive.corner_radius,
            egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
            egui::StrokeKind::Outside,
        );
    }
}

/// E28: names an input widget for AccessKit (screen readers, kittest finders) when nothing visible beside it does.
/// The name says what the field is for; a combo's choice and a box's text stay its value. It wins over the hover
/// sentence egui 0.37 copies into an empty name in either order: the hover fills only an empty name
/// (`R\egui-0.37.0\src\response.rs:797-813`), and this sets the name outright (`:1087-1093`).
pub(crate) fn name_input(r: egui::Response, name: &str) -> egui::Response {
    r.accessible_name(name)
}

/// egui's disabled tooltip does not set the AccessKit description.
fn disabled_reason(r: egui::Response, why: &str) -> egui::Response {
    r.ctx
        .accesskit_node_builder(r.id, |b| b.set_description(why));
    r.on_disabled_hover_text(why)
}

/// The width of `text` laid out on one line in `font`; the colour does not change it.
pub(crate) fn text_width(ui: &egui::Ui, text: &str, font: &egui::FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::PLACEHOLDER)
        .size()
        .x
}

/// What the width of a text in `font` depends on besides the text: a key for widths kept by `paint_cached`.
fn font_key(ui: &egui::Ui, font: &egui::FontId) -> egui::Id {
    let generation = crate::fonts::generation(ui.ctx());
    egui::Id::unique((font, ui.pixels_per_point().to_bits(), generation))
}

/// The disabled hover with `off` as the reason; an enabled control keeps its hover. Unlike [`disabled_reason`] it sets
/// no AccessKit description (Note NX8 keeps that to five controls).
fn off_hover(r: egui::Response, off: Option<&str>) -> egui::Response {
    match off {
        Some(why) => r.on_disabled_hover_text(why),
        None => r,
    }
}

/// [`off_hover`], with `tip` as the hover while the control is enabled.
fn off_or_tip(r: egui::Response, off: Option<&str>, tip: &str) -> egui::Response {
    match off {
        Some(why) => r.on_disabled_hover_text(why),
        None => r.on_hover_text(tip),
    }
}

/// Ends text input when the primary press lands in `rect`, so a commit-on-focus-loss field drawn later this frame
/// commits before the release acts.
pub(crate) fn blur_on_press(ui: &egui::Ui, rect: egui::Rect) {
    if ui.input(|i| i.pointer.primary_pressed()) && ui.rect_contains_pointer(rect) {
        ui.memory_mut(|m| m.stop_text_input());
    }
}

/// Note KI: whether `r` was clicked by the pointer or by AccessKit. egui marks Enter or Space on a focused button and an
/// AccessKit Click alike (a "fake" primary click), so the source is read from the click itself, never from the keys of
/// its frame. A button that writes, deletes or exports acts on this, not on `clicked()` (Note FC5).
pub(crate) fn pointer_click(ui: &egui::Ui, r: &egui::Response) -> bool {
    r.clicked()
        && (r.clicked_by(egui::PointerButton::Primary)
            || ui.input(|i| i.has_accesskit_action_request(r.id, egui::accesskit::Action::Click)))
}

/// Mirrors `centre`'s and `set_editor::draw`'s routing: true when the centre shows a set of the plan, its slot rows or
/// its mesh, rather than a texture's picture, the bulk panel or a hint. Callers add the side (`!three_d` = the slot
/// rows, `three_d` = the mesh and its settings window). Keep it in step with those two;
/// `set_panel.rs::no_window_edge_strip_in_any_state` pins it against the set editor's tabs (public for the tests, which
/// also ask it about the slot rows).
pub fn set_editor_shown(model: &AppModel, three_d: bool) -> bool {
    model.root.is_some()
        && model.expanded.is_none()
        && !model.in_bulk()
        && (three_d
            || matches!(&model.selection, Selection::Set(_) | Selection::SetId(_))
                && model.resolved_selection().index.is_some())
}

/// GH8: a pending NIF edit in Meshes uses the header and bottom tabs without a texture project. Note IL4: no header
/// edit controls in Archives, where nothing they act on is shown; the bottom bar stays (`bottom_bar_visible`).
fn edit_controls_visible(ctx: &egui::Context, model: &AppModel) -> bool {
    !header::archives_view_active(ctx) && bottom_bar_visible(ctx, model)
}

/// The bottom bar's rule, the same in every view (Note IN12).
fn bottom_bar_visible(ctx: &egui::Context, model: &AppModel) -> bool {
    model.root.is_some() || (header::meshes_view_active(ctx) && !model.nif_review_rows().is_empty())
}

pub fn no_project_banner(ui: &mut egui::Ui, model: &mut AppModel) {
    panel_ids::top(ui, "no-project-banner").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("No project open. This list is your MO2 instance; open a folder to edit its textures.");
            let off = model.picker.off();
            let open = ui.add_enabled(off.is_none(), egui::Button::new("Open folder…"));
            if name_input(open, "Open a texture folder from the Meshes banner")
                .on_disabled_hover_text(off.unwrap_or_default())
                .clicked()
            {
                model.pick(ui.ctx(), PickerPurpose::OpenFolder, model.open_folder_spec());
            }
        });
    });
}

/// A11: with no folder, one big Open folder…, the recent folders and the drop hint.
fn start_screen(ui: &mut egui::Ui, model: &mut AppModel) {
    let mut open = None;
    let mut pick = false;
    ui.spacing_mut().scroll = crate::look::thin_scroll();
    let room = ui.available_height();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((room / 3.0).max(0.0));
                ui.label(egui::RichText::new(model.empty_hint()).heading());
                ui.add_space(12.0);
                let b = egui::Button::new(egui::RichText::new("Open folder…").size(18.0).strong())
                    .min_size(egui::vec2(240.0, 44.0))
                    .fill(ui.visuals().selection.bg_fill);
                pick = crate::model::picker::button(ui, &model.picker, b);
                if !model.settings.recent.is_empty() {
                    ui.add_space(16.0);
                    ui.weak("Recent");
                    model.look_for_recent(ui.ctx());
                    for p in &model.settings.recent {
                        let r = ui.link(header::recent_text(model, p));
                        if header::recent_hover(model, p, r).clicked() {
                            open = Some(p.clone());
                        }
                    }
                    if model.recent.opening().is_some() {
                        ui.weak(dialogs::LOOKING);
                    }
                }
                ui.add_space(16.0);
                ui.weak("Or drag a folder onto the window.");
            })
        });
    if pick {
        model.pick(
            ui.ctx(),
            PickerPurpose::OpenFolder,
            model.open_folder_spec(),
        );
    }
    if let Some(p) = open {
        model.open_recent(ui.ctx(), p);
    }
}

/// Note RJ7: the file types Tessalith converts. Krita and OpenRaster files are found but refused (Note FM).
static READ_TYPES: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let types: Vec<_> = std::iter::once("dds")
        .chain(engine::discover::IMAGE_EXTS)
        .filter(|t| !["kra", "ora"].contains(t))
        .map(str::to_uppercase)
        .collect();
    format!("Tessalith reads {}.", types.join(", "))
});

/// Note RJ7: the centre of a folder with nothing in it that Tessalith reads.
fn empty_folder(ui: &mut egui::Ui, model: &mut AppModel) {
    let Some(root) = &model.root else { return };
    let mut pick = false;
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() / 3.0).max(0.0));
        ui.label(format!("No textures in {}.", root.display()));
        ui.weak(READ_TYPES.as_str());
        ui.add_space(12.0);
        let b = egui::Button::new("Open another folder…");
        pick = crate::model::picker::button(ui, &model.picker, b);
    });
    if pick {
        model.pick(
            ui.ctx(),
            PickerPurpose::OpenFolder,
            model.open_folder_spec(),
        );
    }
}

fn track_scroll_target(ctx: &egui::Context, now: Option<&Selection>) {
    ctx.data_mut(|d| {
        let seen = d.get_temp_mut_or_insert_with::<Option<Option<Selection>>>(
            egui::Id::unique("centre-shown"),
            || None,
        );
        if seen.as_ref().is_some_and(|old| old.as_ref() == now) {
            return;
        }
        *seen = Some(now.cloned());
        d.insert_temp(egui::Id::unique("centre-scroll-reset"), true);
    })
}

fn take_scroll_reset(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| {
        d.remove_temp::<bool>(egui::Id::unique("centre-scroll-reset"))
            .unwrap_or(false)
    })
}

/// The docked tool in place of the Meshes list, below the shared header and banner.
pub fn centre_over_meshes(ui: &mut egui::Ui, model: &mut AppModel, state: &mut State) {
    egui::CentralPanel::default().show(ui, |ui| {
        let back = ui.link("Back to meshes");
        commit_click(ui, &back, model, |m| m.centre_over_meshes = false);
        centre(ui, model, state, false);
    });
    if model.centre_front() == CentreTab::Selection {
        model.centre_over_meshes = false;
        ui.ctx().request_repaint();
    }
}

/// The centre: a docked Presets, JSON editor or Settings tab in front (Note FB7, JI1), else the preview of an expanded
/// texture, else the settings of the selected texture or set, else a hint.
fn centre(ui: &mut egui::Ui, model: &mut AppModel, state: &mut State, three_d: bool) {
    let bulk = model.in_bulk();
    track_scroll_target(ui.ctx(), (!bulk).then_some(&model.selection));
    // Before the start screen: Presets… opens with no folder too (K5).
    centre_tabs::strip(ui, model);
    match model.centre_front() {
        CentreTab::Presets => return presets::view(ui, model),
        CentreTab::Json => return json_editor::view(ui, model),
        CentreTab::Settings => return settings_tab::view(ui, model),
        CentreTab::Selection if model.centre_over_meshes => {
            // A click on Selection opens Textures. Closing or popping the tool uncovers Meshes.
            model.reveal_centre |= model.centre_tab == CentreTab::Selection;
            return;
        }
        CentreTab::Selection => {}
    }
    if model.root.is_none() {
        start_screen(ui, model);
        return;
    }
    if model.expanded.is_some() {
        preview::draw(ui, model, &mut state.preview, &state.gpu);
        return;
    }
    // A texture expanded again starts fitted.
    state.preview = preview::PreviewUi::default();
    // F3a D2/D3: two or more textures or sets.
    if bulk {
        let top = take_scroll_reset(ui.ctx());
        bulk_panel::draw(ui, model, top);
        return;
    }
    let active = model.resolved_selection();
    match &active.selection {
        Selection::Item(key) => {
            if model.item(key).is_some() {
                let line = egui::Layout::right_to_left(egui::Align::Min);
                ui.with_layout(line, |ui| set_preview::preview_button(ui, model));
            }
            // ui-rules 3.2 (Note JI7): a bar drawn without hover, so a panel taller than the window says so.
            ui.spacing_mut().scroll = crate::look::thin_scroll();
            let mut area = egui::ScrollArea::vertical()
                .id_salt("centre-texture")
                .auto_shrink([false, false]);
            if take_scroll_reset(ui.ctx()) {
                area = area.vertical_scroll_offset(0.0);
            }
            area.show(ui, |ui| {
                settings_panel::draw(ui, model, key, settings_panel::Surface::Centre)
            });
        }
        Selection::Set(_) | Selection::SetId(_) => {
            let view = set_editor::View {
                switch: state.set3d.can_draw(model),
                three_d,
                noise_uv: three_d.then(|| state.set3d.mato_noise_uv_scale()).flatten(),
            };
            set_editor::draw(
                ui,
                model,
                &active,
                &mut state.thumbs,
                &mut state.slot_cmds,
                &mut state.drops,
                view,
            );
            if three_d {
                set_preview::draw(ui, model, &mut state.set3d);
            }
        }
        Selection::None if model.folder_empty() => empty_folder(ui, model),
        Selection::None => {
            ui.centered_and_justified(|ui| ui.label("Select a texture or a set."));
        }
    }
}

/// Item 17 (DECISIONS AG98): where a file from Explorer was dropped, in this window's points. winit 0.30 reports a
/// drop without a position and no mouse moves reach the window during the drag, so the pointer egui knows is stale:
/// on Windows the cursor is read from the OS and placed with the window's inner position, or is unknown if the
/// lookup fails. Elsewhere, and without viewport information (tests), use egui's last pointer position.
fn drop_pos(ctx: &egui::Context) -> Option<egui::Pos2> {
    #[cfg(feature = "test-hooks")]
    paint_counts::Work::DropPosition.built();
    #[cfg(windows)]
    if let Some(inner) = ctx.input(|i| i.viewport().inner_rect) {
        return os_cursor(ctx, inner);
    }
    ctx.pointer_latest_pos()
}

#[cfg(windows)]
fn os_cursor(ctx: &egui::Context, inner: egui::Rect) -> Option<egui::Pos2> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    #[cfg(feature = "test-hooks")]
    if ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("failed-cursor-lookup")) == Some(true)) {
        return None;
    }
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: GetCursorPos writes one POINT through a valid pointer.
    if unsafe { GetCursorPos(&mut p) } == 0 {
        return None;
    }
    // egui-winit gives `inner_rect` in the same points as the widgets (pixels / (native scale × zoom)).
    let ppp = ctx.pixels_per_point();
    Some(egui::pos2(p.x as f32 / ppp, p.y as f32 / ppp) - inner.min.to_vec2())
}

/// Simulate GetCursorPos failing in this harness's viewport.
#[cfg(all(windows, feature = "test-hooks"))]
pub fn fail_cursor_lookup(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("failed-cursor-lookup"), true));
}

/// The two resizable columns of the Textures view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Textures,
    Sets,
}

impl Column {
    fn ids(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Column::Textures => ("textures", "textures-strip", "Textures"),
            Column::Sets => ("sets", "sets-strip", "Sets"),
        }
    }

    /// (hidden by the header checkbox, collapsed to a strip by its arrow).
    pub fn flags(self, s: &mut crate::settings::GuiSettings) -> (&mut bool, &mut bool) {
        match self {
            Column::Textures => (&mut s.textures_hidden, &mut s.textures_collapsed),
            Column::Sets => (&mut s.sets_hidden, &mut s.sets_collapsed),
        }
    }
}

/// A resizable column, a thin named strip when it is collapsed, or nothing when the header hides it. The strip has
/// its own id: egui keeps a panel's size per id, and the strip's 24 px must not become the column's width.
fn column_panel(
    ui: &mut egui::Ui,
    column: Column,
    width: f32,
    range: std::ops::RangeInclusive<f32>,
    model: &mut AppModel,
    content: impl FnOnce(&mut egui::Ui, &mut AppModel),
) {
    let (id, strip_id, name) = column.ids();
    let (hidden, collapsed) = {
        let (h, c) = column.flags(&mut model.settings);
        (*h, *c)
    };
    if hidden {
        // The panel's or the strip's auto id, so what the centre draws keeps its own (and the keyboard focus).
        ui.skip_ahead_auto_ids(1);
        return;
    }
    // Too narrow a window: the minimum wins, and egui caps the column at the width left (never below zero).
    let range = *range.start()..=range.end().max(*range.start());
    if collapsed {
        let expand = panel_ids::left(ui, strip_id)
            .resizable(false)
            .exact_size(columns::STRIP_WIDTH)
            .frame(egui::Frame::new().fill(ui.visuals().panel_fill))
            .show(ui, |ui| {
                columns::strip_button(ui, name).on_hover_text(format!("Expand the {name} column"))
            })
            .inner
            .clicked();
        if expand {
            *column.flags(&mut model.settings).1 = false;
            model.save_settings();
        }
    } else {
        let panel = panel_ids::left(ui, id)
            .default_size(width)
            .size_range(range);
        chosen_width_panel(ui, id, width, panel, |ui| {
            // Text that would not fit truncates: otherwise it holds the column wider than the drag left it.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            // Trace-debug #11: blur text fields on the press, while the old set is still drawn, so its
            // commit-on-focus-loss runs before the release changes the selection (AO1). A press and release in one
            // frame defer the selection a frame instead (`after_commit`, Note FC8 for BN3).
            blur_on_press(ui, ui.max_rect());
            content(ui, model)
        });
    }
}

/// The Textures column's width before the user drags it.
const TEXTURES_W: f32 = 380.0;

/// The Sets column's width before the user drags it: five chips a card row, beside the thin bar's 6 px gutter
/// (Note JJ2; 260 before the gutter).
pub(crate) const SETS_W: f32 = 266.0;

/// What the Sets column keeps of the row: nothing when hidden, its strip when collapsed, else its minimum (Note NW11).
fn sets_reserved(hidden: bool, collapsed: bool) -> f32 {
    if hidden {
        0.0
    } else if collapsed {
        columns::STRIP_WIDTH
    } else {
        columns::SETS_MIN
    }
}

/// The width the user dragged panel `id` to (what `chosen_width_panel` stores), if any.
pub(crate) fn chosen_width(ctx: &egui::Context, id: &str) -> Option<f32> {
    ctx.data_mut(|d| d.get_persisted::<f32>(panel_ids::chosen_width_id(id)))
}

/// Shows `panel` (built by `panel_ids` on `ui` under the salt `id`) at the width the user dragged to,
/// `panel_ids::chosen_width_id(id)`, or `width` before any drag. egui stores the width it drew, clamped to `size_range`
/// and the window; keeping the chosen width apart gives it back once the clamp lifts (a window widened again, a preview
/// closed), and it is what gui.toml saves (`layout.rs`).
pub(crate) fn chosen_width_panel(
    ui: &mut egui::Ui,
    id: &str,
    width: f32,
    panel: egui::Panel,
    add: impl FnOnce(&mut egui::Ui),
) {
    use egui::containers::panel::PanelState;
    let panel_id =
        panel_ids::panel_id(ui.ctx(), id).expect("the panel was built through panel_ids");
    let chosen = panel_ids::chosen_width_id(id);
    let resize = ui.ctx().read_response(panel_ids::resize_id(panel_id));
    let released = resize.as_ref().is_some_and(|r| r.drag_stopped());
    if !released && !resize.is_some_and(|r| r.dragged()) {
        let w = ui
            .data_mut(|d| d.get_persisted::<f32>(chosen))
            .unwrap_or(width);
        let outer_rect = egui::Rect::from_min_size(
            ui.available_rect_before_wrap().min,
            egui::vec2(w, ui.available_height()),
        );
        ui.data_mut(|d| d.insert_persisted(panel_id, PanelState { outer_rect }));
    }
    panel.show(ui, add);
    // egui stores the released width during `show`.
    if let Some(s) = PanelState::load(ui.ctx(), panel_id).filter(|_| released) {
        ui.data_mut(|d| d.insert_persisted(chosen, s.outer_rect.width()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Note NW11: a hidden Sets column keeps no room, a collapsed one its strip.
    #[test]
    fn sets_reserved_follows_the_columns_state() {
        assert_eq!(sets_reserved(true, false), 0.0);
        assert_eq!(sets_reserved(false, true), columns::STRIP_WIDTH);
        assert_eq!(sets_reserved(false, false), columns::SETS_MIN);
    }
}
