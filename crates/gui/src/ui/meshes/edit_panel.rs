//! The NIF edit panel (spec §7, plan A17/A19): what is edited and from where, Solo, the pending edits,
//! the export status with Review… (Note GD2: NIF edits export from Review), then the Shader, Alpha, Controllers and
//! Extra data tabs.
use super::edit_fields::{self, Act};
use super::{edit_ctrl, edit_extra, fit_middle, text_width};
use crate::model::meshes::edit_doc::OpStatus;
use crate::model::meshes::nif_edit::{NifEdit, PassMarker, Selection, NO_EDITS, NO_EXPORT_FOLDER};
use crate::model::meshes::MeshesModel;
use crate::ui::status::{self, Status};
use eframe::egui;
use nif::edit::{Op, Outcome};
use nif::fields::Field;
use nif::shape_head::ShapeKind;

/// The tab list keeps at least this much height (about four slot rows) while the head above it can still give up room.
const TAB_MIN_H: f32 = 200.0;
/// The head (path, solo, pending list) keeps at least this much height, however little room there is.
const TOP_MIN_H: f32 = 48.0;
/// The footer's Diff list is at most this high, and gives way to the editor's floors down to `DIFF_MIN_H`.
const DIFF_MAX_H: f32 = 160.0;
const DIFF_MIN_H: f32 = 40.0;

const TABS: [&str; 4] = ["Shader", "Alpha", "Controllers", "Extra data"];

/// Note GH5: the footer's line for an edit with no export folder; Review's footer says the same.
const SKIPPED_NO_FOLDER: &str = "Skipped until an export folder is chosen";

/// Where the edit panel's three vertical parts were laid out in the last COMPLETED pass that drew the panel (tests
/// only): `top` is the head's consumed rect, `tab_area` the slot list's OUTER rect (a horizontal bar included),
/// `footer` the export footer, `tabs_h` the tab-strip height that pass used for its split (28.0 on the panel's first
/// pass, the measured height after).
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug)]
pub struct EditPanelRects {
    pub top: egui::Rect,
    pub tab_area: egui::Rect,
    pub footer: egui::Rect,
    pub tabs_h: f32,
}

#[cfg(feature = "test-hooks")]
const RECTS: &str = "meshes-edit-panel-rects";

/// (pass, head, tab area, tab-strip height used) of the pass that drew the panel.
#[cfg(feature = "test-hooks")]
fn store_rects(ctx: &egui::Context, top: egui::Rect, tab_area: egui::Rect, tabs_h: f32) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(RECTS), (pass, top, tab_area, tabs_h)));
}

/// The rects of the last completed pass that drew the edit panel. Not a current-pass query: during the first pass
/// after the panel closes it still returns the old entry; a completed pass that omitted the panel gives `None`.
#[cfg(feature = "test-hooks")]
pub fn layout_rects(ctx: &egui::Context) -> Option<EditPanelRects> {
    let (pass, top, tab_area, tabs_h): (u64, egui::Rect, egui::Rect, f32) =
        ctx.data(|d| d.get_temp(egui::Id::unique(RECTS)))?;
    // The counter moves on when a pass ends: read between passes, the panel's own pass is one behind.
    if ctx.cumulative_pass_nr().saturating_sub(pass) > 1 {
        return None;
    }
    let footer = crate::ui::panel_ids::panel_rect(ctx, "meshes-edit-export")?;
    Some(EditPanelRects {
        top,
        tab_area,
        footer,
        tabs_h,
    })
}

/// H23 (Note IX): the model publishes a frame's review fact only while a pass of this context runs, and the panel
/// takes it only from the same pass. Registered once per model; a model drawn in another context never sees an active
/// marker and observes afresh.
fn watch_passes(ctx: &egui::Context, m: &mut MeshesModel) {
    let marker = std::sync::Arc::new(PassMarker::default());
    let (begin, end) = (marker.clone(), marker.clone());
    ctx.on_begin_pass(
        "sdc-review-fact",
        std::sync::Arc::new(move |_| begin.begin()),
    );
    ctx.on_end_pass("sdc-review-fact", std::sync::Arc::new(move |_| end.end()));
    m.set_review_pass(marker);
}

/// How many frames a worklist fix's focus request has waited.
fn focus_age_id() -> egui::Id {
    egui::Id::unique("meshes-edit-focus-age")
}

pub fn panel(ui: &mut egui::Ui, m: &mut MeshesModel) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    let mut act = Act::default();
    let reveal_id = ui.scope_id().with("meshes-edit-reveal-draft");
    // Note GD1: a worklist fix opens its tab; its field takes focus when its widget is drawn.
    if let Some((tab, field)) = m.nif_tab.take() {
        ui.data_mut(|d| {
            d.insert_temp(egui::Id::unique("meshes-edit-tab"), tab.index());
            d.remove::<Field>(edit_fields::focus_id());
            if let Some(f) = field {
                d.insert_temp(edit_fields::focus_id(), f);
            }
            d.remove::<u8>(focus_age_id());
        });
    }
    if m.edit.is_some() && !m.has_review_pass() {
        watch_passes(ui.ctx(), m);
    }
    if let Some(e) = &m.edit {
        // Note GD18: a foreign file at the export path has a Diff…; the rows read the disk only when its stat changed.
        // H23: this pass's row already said so when the app took it (once a marker of this context is registered).
        let foreign = m.review_foreign();
        let diff = m
            .nif_diff_view
            .as_ref()
            .filter(|(p, _)| p.eq_ignore_ascii_case(&e.data_path))
            .map(|(_, l)| l.as_slice());
        // Meshes UI T3, review replay 109: the footer is drawn first (rule 2.1), so neither the head nor a long tab
        // pushes it away; the head and the tab list share what it leaves.
        // The tab strip, the editing line and the separators are drawn after the head, so their height is last
        // frame's (28 px on the first); the head gives up its room before the tab list falls under TAB_MIN_H.
        let sp = ui.spacing().item_spacing.y;
        let tabs_h_id = ui.scope_id().with("meshes-edit-tabs-h");
        let tabs_h: f32 = ui.data_mut(|d| *d.get_temp_mut_or(tabs_h_id, 28.0f32));
        // The open Diff's list gives way before the editor loses its floors (a 48 px head, the tab strip, a 48 px
        // slot list). What the footer takes besides the list is last frame's (0 before the first, and the Diff's
        // heading row joins it one frame after the Diff opens).
        let fixed_id = ui.scope_id().with("meshes-edit-footer-fixed");
        let fixed: f32 = ui.data_mut(|d| *d.get_temp_mut_or(fixed_id, 0.0f32));
        let floors = TOP_MIN_H + sp + tabs_h + TOP_MIN_H;
        // shortcut: below about 300 px of panel height the floors and DIFF_MIN_H do not fit together; the editor's
        // lower part (the tab strip, then the slot list) is cut off at the footer's top (the clip below) and the footer
        // stays whole and clickable (1280x720 with Review open leaves 323); upgrade when a window that small must work.
        let list_cap = (ui.available_height() - floors - fixed).clamp(DIFF_MIN_H, DIFF_MAX_H);
        let footer = crate::ui::panel_ids::bottom(ui, "meshes-edit-export")
            .resizable(false)
            .show(ui, |ui| {
                export_block(ui, e, foreign, diff, list_cap, &mut act, reveal_id)
            });
        ui.data_mut(|d| {
            *d.get_temp_mut_or(fixed_id, 0.0f32) =
                (footer.response.rect.height() - footer.inner).max(0.0);
        });
        // Reserving the footer moves the cursor's boundary but clips nothing: cut everything drawn from here (head,
        // tab strip, tab list) at the footer's top, so that below the limit no editor widget paints or takes input
        // inside the footer. Not a second layout pass: one clip rect for the rest of this ui.
        let mut above = ui.clip_rect();
        above.max.y = above.max.y.min(footer.response.rect.min.y);
        ui.set_clip_rect(above);
        // Thin bars stay visible without hover, for the head's list and the tab list alike.
        ui.spacing_mut().scroll = crate::look::thin_scroll();
        // The spacing the head's scroll area leaves below itself is the head's too.
        let top_cap = (ui.available_height() - TAB_MIN_H - tabs_h - sp).max(TOP_MIN_H);
        let head_y = ui.cursor().min.y;
        // egui applies the scrolled minimum after the maximum (64 by default): set it, so the head's floor is TOP_MIN_H.
        egui::ScrollArea::vertical()
            .id_salt("meshes-edit-top")
            .max_height(top_cap)
            .min_scrolled_height(TOP_MIN_H)
            .auto_shrink([false, true])
            .show(ui, |ui| top(ui, e, &mut act));
        let tabs_start = ui.cursor().min.y;
        // What the head consumed (its prepared rect would be taller when the head is short).
        #[cfg(feature = "test-hooks")]
        let top_rect = egui::Rect::from_min_max(
            egui::pos2(ui.max_rect().min.x, head_y),
            egui::pos2(ui.max_rect().max.x, tabs_start - sp),
        );
        #[cfg(not(feature = "test-hooks"))]
        let _ = head_y;
        ui.separator();
        let tab_id = egui::Id::unique("meshes-edit-tab");
        let mut tab: usize = ui.data(|d| d.get_temp(tab_id)).unwrap_or(0);
        // Note HS15: a tab click draws the old tab once more, so a field it ended the typing in commits.
        let shown = tab;
        ui.horizontal(|ui| {
            for (i, t) in TABS.iter().enumerate() {
                let r = ui.selectable_label(tab == i, *t);
                // Meshes UI T7 (rule 8.1): "Alpha tab", not the same name as the fields and headings it opens.
                let (on, name) = (tab == i, format!("{t} tab"));
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &name));
                if r.clicked() {
                    tab = i;
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(tab_id, tab));
        // Meshes UI T6 (Note CZ21): what the tabs act on, always in sight.
        let (line, class) = editing_line(e);
        let r = ui.add(egui::Label::new(line).truncate());
        // egui describes an elided label by its whole text (and shows that text on hover). The class goes after it,
        // set on the node here, because `on_hover_text` keeps a description that is already there.
        let cut = ui
            .ctx()
            .accesskit_node_builder(r.id, |n| n.description().map(str::to_owned))
            .flatten();
        match (class, cut) {
            (ClassHover::None, _) => {}
            (ClassHover::Fixed(text), None) => {
                r.on_hover_text(text);
            }
            (ClassHover::Named(k), None) => {
                super::shared_hover(r, "block-type", k, || format!("Block type: {k}."));
            }
            (class, Some(full)) => {
                let ctx = ui.ctx().clone();
                let sentence: std::sync::Arc<str> = match class {
                    ClassHover::Named(k) => {
                        super::shared_text(&ctx, "block-type", k, || format!("Block type: {k}."))
                    }
                    ClassHover::Fixed(text) => text.into(),
                    ClassHover::None => unreachable!("matched above"),
                };
                let joined = super::shared_text(&ctx, "block-type-cut", (&full, &sentence), || {
                    format!("{full} {sentence}")
                });
                ctx.accesskit_node_builder(r.id, |n| n.set_description(&*joined));
                r.on_hover_ui(move |ui| {
                    ui.label(&*sentence);
                });
            }
        }
        ui.separator();
        let measured = ui.cursor().min.y - tabs_start;
        ui.data_mut(|d| *d.get_temp_mut_or(tabs_h_id, 28.0f32) = measured);
        // Both ways: a wide row scrolls instead of widening the panel. Its OUTER height (a horizontal bar included)
        // is what is left, never more: egui's 64 px scrolled minimum, or the whole `avail` as a minimum, is applied
        // to the inner viewport, and the bar is added on top, under the footer.
        let avail = ui.available_height();
        #[cfg(feature = "test-hooks")]
        let tab_y = ui.cursor().min.y;
        egui::ScrollArea::both()
            .id_salt("meshes-edit-scroll")
            .auto_shrink([false, false])
            .max_height(avail)
            .min_scrolled_height(0.0)
            .show(ui, |ui| match shown {
                0 => edit_fields::shader_tab(ui, m, e, &mut act),
                1 => edit_fields::alpha_tab(ui, e, &mut act),
                2 => edit_ctrl::controllers_tab(ui, m, e, &mut act),
                _ => edit_extra::extra_tab(ui, e, &mut act),
            });
        // A request no widget takes within a few frames is dropped: it would fire at a later, unrelated selection.
        ui.data_mut(|d| {
            if d.get_temp::<Field>(edit_fields::focus_id()).is_some() {
                let age = d.get_temp_mut_or(focus_age_id(), 0u8);
                *age += 1;
                if *age > 3 {
                    d.remove::<Field>(edit_fields::focus_id());
                    d.remove::<u8>(focus_age_id());
                }
            }
        });
        #[cfg(feature = "test-hooks")]
        store_rects(
            ui.ctx(),
            top_rect,
            egui::Rect::from_min_max(
                egui::pos2(ui.max_rect().min.x, tab_y),
                egui::pos2(ui.max_rect().max.x, ui.cursor().min.y - sp),
            ),
            tabs_h,
        );
    }
    apply(m, act);
}

/// The editing line's hover: a sentence kept as text in the program, or a class name only the file knows.
enum ClassHover<'a> {
    None,
    Fixed(&'static str),
    /// A root class the program has no sentence for; `panel` builds "Block type: {name}." once.
    Named(&'a str),
}

/// "Editing: BodyMesh", or "Editing: Root" while the root is selected, and the block's NIF class for the hover.
fn editing_line(e: &NifEdit) -> (String, ClassHover<'_>) {
    match e.selection {
        Selection::Root => (
            "Editing: Root".into(),
            match &*e.model.root_kind {
                "" => ClassHover::None,
                "BSFadeNode" => ClassHover::Fixed(
                    "Block type: BSFadeNode, the NIF's top node. The game fades it out with distance.",
                ),
                k => ClassHover::Named(k),
            },
        ),
        Selection::Shape(b) => match e.model.shape(b) {
            Some(s) => (
                format!("Editing: {}", s.name.as_deref().unwrap_or("(unnamed)")),
                ClassHover::Fixed(shape_class_hover(s.kind)),
            ),
            None => (
                format!("Editing: block {b} (not in this NIF)"),
                ClassHover::None,
            ),
        },
    }
}

/// The hover sentence of a shape's NIF class; a plain "Block type: {kind}." except for the one a modder meets on heads.
fn shape_class_hover(kind: ShapeKind) -> &'static str {
    match kind {
        ShapeKind::BSTriShape => "Block type: BSTriShape.",
        ShapeKind::BSSubIndexTriShape => "Block type: BSSubIndexTriShape.",
        ShapeKind::BSDynamicTriShape => "Block type: BSDynamicTriShape, a shape whose vertices the game can move while it plays, as on heads and faces.",
        ShapeKind::BSMeshLODTriShape => "Block type: BSMeshLODTriShape.",
        ShapeKind::NiTriShape => "Block type: NiTriShape.",
        ShapeKind::NiTriStrips => "Block type: NiTriStrips.",
        ShapeKind::BSLODTriShape => "Block type: BSLODTriShape.",
        ShapeKind::BSSegmentedTriShape => "Block type: BSSegmentedTriShape.",
        ShapeKind::NiParticleSystem => "Block type: NiParticleSystem.",
        ShapeKind::BSStripParticleSystem => "Block type: BSStripParticleSystem.",
    }
}

fn top(ui: &mut egui::Ui, e: &NifEdit, act: &mut Act) {
    super::middle_label(
        ui,
        "mesh-edit-path",
        &e.data_path,
        egui::TextStyle::Body,
        true,
    );
    ui.label(format!("Source: {}", e.source_copy.origin));
    if let Some(g) = &e.generated {
        ui.add(egui::Label::new(egui::RichText::new(g).color(ui.visuals().warn_fg_color)).wrap());
    }
    if e.le_mesh {
        ui.colored_label(ui.visuals().warn_fg_color, "LE mesh: no 3D preview");
    }
    // Note GH2: no Undo / Redo here; the header's pair, the palette and Ctrl+Z / Ctrl+Y step the NIF history.
    let mut solo = e.solo;
    if ui.checkbox(&mut solo, "Show only this shape").changed() {
        act.solo = Some(solo);
    }
    if let Some((applied, conflicts)) = e.source_changed {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!("Source changed: {applied} applied, {conflicts} conflicts"),
        );
    }
    // One scope: the rows and lines that come and go here must not shift the tabs' auto ids (a focused field would
    // lose its focus, and a typed value its commit, when the first edit adds a row).
    ui.push_id("meshes-edit-pending", |ui| {
        // The pending list (spec §7): every op, the ones that did not apply in red with their way out. Meshes UI T3:
        // collapsible, closed until a row turns red or the footer's Show asks for it.
        let red = e
            .doc
            .ops
            .iter()
            .filter(|d| d.status == OpStatus::Conflict)
            .count();
        let seen = egui::Id::unique("meshes-edit-pending-red");
        let before: usize = ui.data(|d| d.get_temp(seen)).unwrap_or(0);
        ui.data_mut(|d| d.insert_temp(seen, red));
        let show = ui.data_mut(|d| d.remove_temp::<bool>(show_pending_id()));
        if e.doc.ops.is_empty() {
            return;
        }
        egui::CollapsingHeader::new(format!("Pending edits ({})", e.doc.ops.len()))
            .id_salt("meshes-edit-pending-list")
            .open((show.is_some() || red > before).then_some(true))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("meshes-edit-ops")
                    .max_height(OPS_MAX_H)
                    .show(ui, |ui| {
                        for (i, d) in e.doc.ops.iter().enumerate() {
                            let failed = d.status == OpStatus::Conflict;
                            let label = e.op_label_at(i);
                            op_row(ui, e, i, &label, failed, act);
                        }
                    });
            });
    });
}

const OPS_MAX_H: f32 = 120.0;

/// The footer's Show asks the pending list to open: the footer is drawn first, so the head reads the flag in the
/// same pass.
fn show_pending_id() -> egui::Id {
    egui::Id::unique("meshes-edit-show-pending")
}

fn op_row(ui: &mut egui::Ui, e: &NifEdit, i: usize, label: &str, failed: bool, act: &mut Act) {
    let (text, conflict) = match (failed, e.outcomes.get(i)) {
        (false, _) => (label.to_string(), false),
        (true, Some(Outcome::Conflict(s))) => (format!("{label}: {s}"), true),
        (true, Some(Outcome::Refused(s))) => (format!("{label}: {s}"), false),
        (true, _) => (format!("{label}: not applied"), false),
    };
    // The reason of a failed row is read in full.
    let wrap = match failed {
        true => egui::TextWrapMode::Wrap,
        false => egui::TextWrapMode::Truncate,
    };
    egui::Sides::new().shrink_left().wrap_mode(wrap).show(
        ui,
        |ui| {
            let t = egui::RichText::new(&text);
            let t = if failed {
                t.color(ui.visuals().error_fg_color)
            } else {
                t
            };
            let r = ui.add(egui::Label::new(t).wrap_mode(wrap));
            // Note GH7: the row says "Texture slot N" (1-based); the NIF's own index is on hover.
            if let Some(nif::edit::Op::SetTexturePath { slot, .. }) =
                e.doc.ops.get(i).map(|d| &d.op)
            {
                r.on_hover_text(format!("NIF texture index {slot}"));
            }
        },
        |ui| {
            if conflict {
                // Meshes UI T7 (rule 8.4): each row's buttons are named after its edit, as Revert is.
                for (text, take) in [("Take source", true), ("Keep mine", false)] {
                    let r = ui.small_button(text);
                    let name = format!("{text} {}: {label}", i + 1);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
                    if r.clicked() {
                        match take {
                            true => act.take_source = Some(i),
                            false => act.keep_mine = Some(i),
                        }
                    }
                }
            } else {
                let r = ui.small_button("Revert");
                // Several rows have a Revert: each is named after its edit.
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        format!("Revert {}: {label}", i + 1),
                    )
                });
                if r.clicked() {
                    act.revert = Some(i);
                }
            }
        },
    );
}

/// The export footer (spec §8, Meshes UI T3): a status line (Ready, or Blocked and why), what is written where, then
/// Review… (Note GD2). A read-only session shows its reason here too. `foreign`: a file Tessalith did not write is at
/// the export path (Diff… shows it); `diff`: the open Diff view's lines (Note GD18), whose list is at most `list_cap`
/// high. Returns the height the Diff list took (0 with no Diff open).
fn export_block(
    ui: &mut egui::Ui,
    e: &NifEdit,
    foreign: bool,
    diff: Option<&[String]>,
    list_cap: f32,
    act: &mut Act,
    reveal_id: egui::Id,
) -> f32 {
    ui.add_space(4.0);
    let red = e.doc.has_conflicts();
    egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| match &e.blocked {
            None => {
                status::dot(ui, Status::Ready);
                ui.colored_label(status::green_text(ui.visuals().dark_mode), "Ready");
            }
            // Review Minor 5: nothing edited yet is an idle state, not a block: a weak dot and weak text. Note GH5: so is
            // an edit with no export folder, as Review's footer lists it (`Skipped until an export folder is chosen`).
            // shortcut: a hand-drawn copy of `status::dot`; add a `Status::Idle` there (main-team file) if another view needs it.
            Some(why) if why == NO_EDITS || why == NO_EXPORT_FOLDER => {
                let (rect, r) =
                    ui.allocate_exact_size(egui::Vec2::splat(8.0), egui::Sense::hover());
                let c = ui.visuals().weak_text_color();
                ui.painter().circle_filled(rect.center(), 4.0, c);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "idle"));
                ui.weak(if why == NO_EDITS {
                    NO_EDITS
                } else {
                    SKIPPED_NO_FOLDER
                });
            }
            Some(why) => {
                status::dot(ui, Status::Blocks);
                ui.add(
                    egui::Label::new(egui::RichText::new(format!("Blocked: {why}")).color(ui.visuals().error_fg_color))
                        .truncate(),
                );
            }
        },
        |ui| {
            if red {
                let r = ui.small_button("Show");
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, "Show pending edits")
                });
                if r.clicked() {
                    ui.data_mut(|d| d.insert_temp(show_pending_id(), true));
                    ui.ctx().request_repaint();
                }
            }
            if foreign
                && ui
                    .small_button("Diff…")
                    .on_hover_text(
                        "A file Tessalith did not write is at the export path: its blocks against what the \
                         export writes.",
                    )
                    .clicked()
            {
                act.diff = Some(true);
            }
        },
    );
    if let Some(note) = e.repair_note() {
        ui.add(egui::Label::new(note).truncate())
            .on_hover_text(note);
    }
    let mut list_h = 0.0;
    if let Some(lines) = diff {
        ui.horizontal(|ui| {
            ui.strong("The file on disk against the export");
            let r = ui.small_button("Close");
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close the diff"));
            if r.clicked() {
                act.diff = Some(false);
            }
        });
        // shortcut: the lines are read at the click and go stale after a later edit; Diff… again reads them anew.
        let list_y = ui.cursor().min.y;
        egui::ScrollArea::vertical()
            .id_salt("meshes-edit-diff")
            .max_height(list_cap)
            // egui applies its 64 px scrolled minimum after the maximum: without this a cap under 64 is not obeyed.
            .min_scrolled_height(DIFF_MIN_H)
            .show(ui, |ui| {
                for l in lines {
                    let r = ui.add(egui::Label::new(egui::RichText::new(l).monospace()).truncate());
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Label,
                            true,
                            format!("Diff line: {l}"),
                        )
                    });
                }
            });
        list_h = ui.cursor().min.y - list_y - ui.spacing().item_spacing.y;
    }
    if !e.edit_mod.as_os_str().is_empty() {
        // The real destination (Note CI29), cut in the middle like the header's Export to; the full path on hover and
        // in the accessible name. MO2 joins `mods` with `/`: shown with `\` throughout.
        let text = writes_text(ui, reveal_id.with("writes"), e);
        let r = ui.add(egui::Label::new(egui::WidgetText::from(text.shown.clone())).truncate());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text.name));
        r.on_hover_ui(|ui| {
            ui.label(&text.name);
        });
    }
    draft_and_review_row(ui, e, act, reveal_id);
    list_h
}

/// The footer's last row: the draft's line on the left; Review… and Show in Explorer on the right. One row, so the
/// footer keeps the height the editor's layout floors were measured with (Task 6).
///
/// The draft line (review E6) is `Draft saved in {path}` cut in the middle to the room the buttons leave, the full path
/// on hover and in the accessible name. Before the first save (and while a switch waits on a failed save) it says so
/// and Show in Explorer is off.
fn draft_and_review_row(ui: &mut egui::Ui, e: &NifEdit, act: &mut Act, reveal_id: egui::Id) {
    let draft = e.draft_on_disk();
    egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            let Some(path) = draft else {
                ui.weak("Draft not saved yet");
                return;
            };
            let text = draft_text(ui, reveal_id.with("text"), path);
            let r = ui.add(egui::Label::new(egui::WidgetText::from(text.shown)).truncate());
            let name = text.name;
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &*name));
            r.on_hover_ui(|ui| {
                ui.label(&*name);
            });
        },
        |ui| {
            // Note GD2: NIF edits export from Review, with the textures; its NIF row carries the result, the
            // placement, the Keep / Overwrite answer and the cleanup count. The button only opens Review, so it never
            // writes.
            let r = ui
                .button("Review…")
                .on_hover_text("NIF edits export from Review, with the textures.");
            if r.clicked() {
                act.review = true;
            }
            let r = ui.add_enabled(
                draft.is_some(),
                egui::Button::new("Show in Explorer").small(),
            );
            r.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    draft.is_some(),
                    "Show in Explorer: the draft",
                )
            });
            let r = r.on_disabled_hover_text(e.draft_off_reason().unwrap_or_default());
            if r.clicked() {
                act.reveal = true;
            }
        },
    );
}

/// What the saved line shows for one path (ruling E6-Y2): the full text of the name and hover, and the line cut to the
/// room it had, each kept until its key changes, so a frame with the same path, width and font builds no string.
#[derive(Clone)]
struct DraftText {
    path: std::sync::Arc<std::path::Path>,
    name: std::sync::Arc<str>,
    fit: Option<DraftFit>,
}

/// The cut line and what it was cut for.
#[derive(Clone)]
struct DraftFit {
    width_bits: u32,
    pixels_per_point_bits: u32,
    font: egui::FontId,
    shown: std::sync::Arc<egui::RichText>,
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static WRITES_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DRAFT_TEXT_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times this thread built the saved line's text (a cache miss), for the cache's test.
#[cfg(feature = "test-hooks")]
pub fn writes_builds() -> usize {
    WRITES_BUILDS.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
pub fn draft_text_builds() -> usize {
    DRAFT_TEXT_BUILDS.with(std::cell::Cell::get)
}

/// What `draft_text` hands the row: both are `Arc` clones on a cache hit.
struct DraftShown {
    shown: std::sync::Arc<egui::RichText>,
    name: std::sync::Arc<str>,
}

/// `Draft saved in {path}` for `path`, cut in the middle to `ui.available_width()` (the room the buttons leave), from
/// the cache kept under `id` (ruling E6-Y2).
fn draft_text(ui: &egui::Ui, id: egui::Id, path: &std::path::Path) -> DraftShown {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width_bits = ui.available_width().to_bits();
    let pixels_per_point_bits = ui.ctx().pixels_per_point().to_bits();
    let mut cached = ui
        .data(|d| d.get_temp::<DraftText>(id))
        .filter(|c| *c.path == *path);
    if let Some(fit) = cached.as_ref().and_then(|c| c.fit.as_ref()) {
        if fit.width_bits == width_bits
            && fit.pixels_per_point_bits == pixels_per_point_bits
            && fit.font == font
        {
            return DraftShown {
                shown: fit.shown.clone(),
                name: cached.as_ref().map(|c| c.name.clone()).unwrap_or_default(),
            };
        }
    }
    #[cfg(feature = "test-hooks")]
    DRAFT_TEXT_BUILDS.with(|n| n.set(n.get() + 1));
    let mut c = cached.take().unwrap_or_else(|| {
        let full = path.display().to_string();
        DraftText {
            path: path.into(),
            name: format!("Draft saved in {full}").into(),
            fit: None,
        }
    });
    let full = path.display().to_string();
    let room = ui.available_width() - text_width(ui, "Draft saved in ", &font);
    let line = format!("Draft saved in {}", fit_middle(ui, &full, &font, room));
    let shown = std::sync::Arc::new(egui::RichText::new(line));
    c.fit = Some(DraftFit {
        width_bits,
        pixels_per_point_bits,
        font,
        shown: shown.clone(),
    });
    let name = c.name.clone();
    ui.data_mut(|d| d.insert_temp(id, c));
    DraftShown { shown, name }
}

/// The sentence the Writes line's hover and accessible name carry after the line itself.
const WRITES_NOTE: &str =
    "The source file is never changed. Change the folder with Export to ▾ in the header.";

struct WritesText {
    data: String,
    export: std::path::PathBuf,
    width: f32,
    scale: f32,
    font: egui::FontId,
    shown: std::sync::Arc<egui::RichText>,
    name: String,
}

fn writes_text(ui: &egui::Ui, id: egui::Id, e: &NifEdit) -> std::sync::Arc<WritesText> {
    let width = ui.available_width();
    let scale = ui.ctx().pixels_per_point();
    let font = egui::TextStyle::Body.resolve(ui.style());
    if let Some(text) = ui.data_mut(|d| d.get_temp::<std::sync::Arc<WritesText>>(id)) {
        if text.data == e.data_path
            && text.export == e.export_path
            && text.width == width
            && text.scale == scale
            && text.font == font
        {
            return text;
        }
    }
    let full = e.export_path.display().to_string().replace('/', "\\");
    let data = e.data_path.replace('/', "\\");
    let text = std::sync::Arc::new(WritesText {
        data: e.data_path.clone(),
        export: e.export_path.clone(),
        width,
        scale,
        shown: std::sync::Arc::new(egui::RichText::new(fit_writes_line(
            ui, &font, &data, &full,
        ))),
        name: format!("Writes {data} to {full}\n{WRITES_NOTE}"),
        font,
    });
    ui.data_mut(|d| d.insert_temp(id, text.clone()));
    text
}

/// `Writes {data} to {export}` cut in the middle to the footer's width (review E23): the export path first, down to
/// its first component, `…` and file name; the data path too when the line is still too wide. The text is measured
/// with `fit_middle`'s layouts only when the cached fit changes.
fn fit_writes_line(ui: &egui::Ui, font: &egui::FontId, data: &str, export: &str) -> String {
    #[cfg(feature = "test-hooks")]
    WRITES_BUILDS.with(|n| n.set(n.get() + 1));
    let width = ui.available_width();
    let line = format!("Writes {data} to {export}");
    if text_width(ui, &line, font) <= width {
        return line;
    }
    let mut parts = export.split('\\');
    let (first, last) = (parts.next().unwrap_or(export), parts.next_back());
    let floor = match last {
        Some(last) => format!("{first}\\…\\{last}"),
        None => export.to_string(),
    };
    let room = width - text_width(ui, &format!("Writes {data} to "), font);
    let export_shown = fit_middle(ui, export, font, room.max(text_width(ui, &floor, font)));
    let line = format!("Writes {data} to {export_shown}");
    if text_width(ui, &line, font) <= width {
        return line;
    }
    let room = width - text_width(ui, "Writes  to ", font) - text_width(ui, &export_shown, font);
    format!(
        "Writes {} to {export_shown}",
        fit_middle(ui, data, font, room)
    )
}

fn apply(m: &mut MeshesModel, mut act: Act) {
    // Note HS15: the same slot's Fix clicked while its path was typed is dropped: after the path its base is stale,
    // so it would only become a Conflict.
    if let Some((p, _)) = &act.path {
        act.pushes.retain(|(q, _)| {
            !matches!(
                (p.as_slice(), q.as_slice()),
                ([Op::SetTexturePath { at: a, slot: s, .. }], [Op::SetTexturePath { at: b, slot: t, .. }])
                    if a == b && s == t
            )
        });
    }
    // the typed path first: the click that ended the typing came after it; then Note IW: every push, in widget order
    // One guarded call for everything that changes the draft: a save retry by one push could finish a project switch,
    // and a later push or a row action (its index is the original session's) would land on the destination's draft.
    let pushed = act.path.is_some() || !act.pushes.is_empty();
    // The row's own button on the refused path that was corrected has nothing left to do; later rows move up.
    if let Some(gone) = act.refused_path {
        let rows = [&mut act.keep_mine, &mut act.take_source, &mut act.revert];
        for row in rows {
            *row = row
                .filter(|i| *i != gone)
                .map(|i| i - usize::from(i > gone));
        }
    }
    let rows = act.keep_mine.is_some() || act.take_source.is_some() || act.revert.is_some();
    if pushed || act.flush || rows || act.refused_path.is_some() {
        m.edit_with(|e| {
            if let Some(i) = act.refused_path {
                e.revert(i);
            }
            for (ops, merge) in act.path.into_iter().chain(act.pushes) {
                e.push(ops, merge);
            }
            if pushed {
                e.notice = act.notice;
            }
            if act.flush {
                e.flush();
            }
            if let Some(i) = act.keep_mine {
                e.keep_mine(i);
            }
            // Take source is a Revert (`NifEdit::take_source`); both name the index the panel drew, so the higher
            // goes first and the first removal cannot shift the second.
            let mut gone = [act.take_source, act.revert];
            gone.sort_unstable_by(|a, b| b.cmp(a));
            for (n, i) in gone.into_iter().flatten().enumerate() {
                if n == 0 || Some(i) != gone[0] {
                    e.revert(i);
                }
            }
        });
    }
    // v2 B6: a curve click jumps the clock (B3) and pauses it; tick_anim later this frame sends the materials.
    if let (Some(t), Some(c)) = (act.scrub, m.v3.clock.as_mut()) {
        c.scrub(t);
    }
    // v2 B7: edit_with sends nothing for an unchanged static material; the next tick_anim sends the animated ones.
    if let Some(p) = act.playing {
        m.edit_with(|e| e.set_playing(p));
    }
    if let Some(on) = act.solo {
        m.edit_with(|e| e.solo = on);
    }
    if let Some(on) = act.check {
        m.set_edit_check_exists(on);
    }
    if act.open.is_some() {
        m.open_in_textures = act.open;
    }
    // A field that lost its focus to the Review… click committed its push or typed path (and flush) above this frame
    // (rule 7.5).
    if act.reveal {
        m.reveal_request = m
            .edit
            .as_ref()
            .and_then(NifEdit::draft_on_disk)
            .map(std::path::Path::to_path_buf);
    }
    m.open_review_request |= act.review;
    match act.diff {
        Some(true) => {
            if let Some(p) = m.edit.as_ref().map(|e| e.data_path.clone()) {
                m.show_nif_diff(&p);
            }
        }
        Some(false) => m.nif_diff_view = None,
        None => {}
    }
}
