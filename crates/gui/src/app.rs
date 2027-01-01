//! The eframe application: owns the model, draws it each frame.
use crate::model::heatmap::HeatImage;
use crate::model::preview::{PreviewOut, SourceOut, SourceState};
use crate::model::viewport3d::Look;
use crate::model::{AppModel, CentreTab};
use crate::render::{PreviewRenderer, Slot};
use eframe::{egui, egui_wgpu};
use std::sync::Arc;

/// The model values currently on the GPU. A texture is uploaded again only when its `Arc` changes.
#[derive(Default)]
struct Uploaded {
    source: Option<Arc<SourceOut>>,
    encoded: Option<Arc<PreviewOut>>,
    heatmap: Option<Arc<HeatImage>>,
}

/// Poll for a worker result the user is waiting to see.
const POLL_VISIBLE: std::time::Duration = std::time::Duration::from_millis(50);
/// Poll for background work only (image sizes, used-by lookups, a report save): R7, Note CF.
const POLL_BACKGROUND: std::time::Duration = std::time::Duration::from_millis(250);

/// How soon to look at the worker channels again; `None` lets the app sleep. Workers hold only a `Sender`, so
/// they can't wake the UI themselves (R7).
fn worker_poll(visible: bool, background: bool) -> Option<std::time::Duration> {
    if visible {
        Some(POLL_VISIBLE)
    } else {
        background.then_some(POLL_BACKGROUND)
    }
}

fn same<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

pub struct SdcApp {
    pub model: AppModel,
    /// The Meshes view (plan A Task 12).
    pub meshes: crate::model::meshes::MeshesModel,
    /// The Archives view (Note IL4).
    pub archives: crate::model::archives::ArchivesModel,
    pub state: crate::ui::State,
    /// The GPU state, `None` when eframe found no usable adapter (the preview is then off).
    pub render_state: Option<egui_wgpu::RenderState>,
    sent_cap: Option<(u32, f32)>,
    uploaded: Uploaded,
    was_focused: bool,
    /// The NIF editor keeps its own buffer while a shell question owns keyboard focus.
    paused_mesh_focus: Option<(u64, egui::Id)>,
    /// Waits out 2 s after the layout changed before `gui.toml` is written (AG19).
    layout_save: crate::layout::SaveDebounce,
    /// What the layout looked like last frame; `None` before the first.
    layout_probe: Option<crate::layout::Probe>,
    /// The last live capture. A save that merged another window's values moves `model.settings.layout` but not the
    /// live state, so a later capture applies only what changed from this one (review B-01).
    layout_live: Option<crate::settings::LayoutSettings>,
    /// The HDRI file a 3D panel took this frame (`route_3d`): the next `sync_layout_at` saves it.
    hdri_taken: Option<std::path::PathBuf>,
    /// `model.folder_epoch` as the last frame saw it: an open that started since leaves Archives (Note IL4).
    seen_folder_epoch: u64,
    /// A close that `logic` held because its poll ended a job: the next `ui` does that job's follow-up work, then
    /// closes if nothing holds the close (Note IQ4, ruling C11).
    close_wanted: bool,
    /// A close that waits for the Open folder look (Note IQ4).
    close_after_look: bool,
    /// Per 3D panel (meshes, set), the missing texture paths and `items_rev` its `missing_items` were built for.
    missing_for: [(Vec<String>, u64); 2],
    /// Test seam (the UI driver, Note HM3): `Some` records Explorer requests instead of spawning explorer.exe.
    #[cfg(feature = "test-hooks")]
    pub shell_log: Option<Vec<crate::model::shell::ShellRequest>>,
}

impl SdcApp {
    pub fn new(mut model: AppModel) -> SdcApp {
        model.pack.defer_start = true;
        model.refresh_known_paths();
        let mut meshes = crate::model::meshes::MeshesModel::new(
            model.scan_db.clone(),
            model.settings.meshes.clone(),
        );
        meshes.v3 = crate::model::viewport3d::Viewport3d::new();
        let mut set3d = crate::model::set_preview::SetPreview::from_settings(model.scan_db.clone());
        meshes.v3.cache_dir.clone_from(&model.shader_cache);
        set3d.v3.cache_dir.clone_from(&model.shader_cache);
        // The saved arrangement: filters, preview channel and layout, and both 3D looks (AG17).
        let layout = model.settings.layout.clone();
        crate::layout::restore_model(
            &layout,
            &mut model.filter,
            &mut model.prefs,
            &mut model.sets_filter,
            &mut model.view,
        );
        meshes.v3.look = Look::from_settings(layout.look.as_ref());
        set3d.v3.look = Look::from_settings(layout.set_look.as_ref());
        // Note IH2: one saved HDRI file for both panels, known by name until a panel needs it; `route_3d` decodes it
        // once. A file that is gone or refused drops that panel to a solid background with a notice.
        if let Some(p) = layout.hdri_file.clone() {
            meshes.v3.set_saved_hdri(p.clone());
            set3d.v3.set_saved_hdri(p);
        }
        // The Create tab's leave-out and still-pack boxes start with the saved rules.
        let archives =
            crate::model::archives::ArchivesModel::from_settings(&model.settings.archives);
        SdcApp {
            seen_folder_epoch: model.folder_epoch,
            close_wanted: false,
            close_after_look: false,
            missing_for: [(vec![], u64::MAX), (vec![], u64::MAX)],
            model,
            meshes,
            archives,
            state: crate::ui::State {
                set3d,
                ..crate::ui::State::default()
            },
            render_state: None,
            sent_cap: None,
            uploaded: Uploaded::default(),
            was_focused: true,
            paused_mesh_focus: None,
            layout_save: Default::default(),
            layout_probe: None,
            layout_live: None,
            hdri_taken: None,
            #[cfg(feature = "test-hooks")]
            shell_log: None,
        }
    }

    /// `exclude` and `except` are the boxes' rules; only a box the user edited puts its own over the saved rules
    /// (Note IQ7).
    fn start_archive_create(&mut self, exclude: Vec<String>, except: Vec<String>) {
        let draft = &self.archives.create;
        let edits = crate::model::archives::CreateRuleEdits {
            exclude: draft.exclude_edited.then_some(exclude),
            exclude_except: draft.except_edited.then_some(except),
        };
        let Some(rules) = self.model.save_create_rules(&edits) else {
            return;
        };
        let draft = &mut self.archives.create;
        if rules.saved {
            draft.exclude_edited = false;
            draft.except_edited = false;
        }
        // The save can also bring in rules from another window.
        if crate::model::archives::rule_lines(&draft.exclude_text) != rules.exclude {
            draft.exclude_text = rules.exclude.join("\n");
        }
        if crate::model::archives::rule_lines(&draft.except_text) != rules.exclude_except {
            draft.except_text = rules.exclude_except.join("\n");
        }
        self.archives
            .set_recent(&self.model.settings.archives.recent);
        self.archives
            .start_create_with(rules.exclude, rules.exclude_except);
    }

    /// Puts the saved panel widths and the Textures | Meshes view into egui, and the OS's reduced-motion setting
    /// (`ui::motion`), before the first frame.
    pub fn restore_ctx(&self, ctx: &egui::Context) {
        crate::layout::restore_ctx(ctx, &self.model.settings.layout, self.model.root.is_some());
        crate::ui::motion::install(ctx);
    }

    /// Takes the window and arrangement as they are now into the settings. `gui.toml` is written once the change has
    /// waited 2 s from its first change (AG19), and at exit.
    pub fn sync_layout_at(&mut self, ctx: &egui::Context, now: std::time::Instant) {
        let looks = (&self.meshes.v3.look, &self.state.set3d.v3.look);
        let probe = crate::layout::probe(
            ctx,
            &self.model.filter,
            &self.model.prefs,
            &self.model.sets_filter,
            &self.model.view,
            looks,
        );
        // A file a 3D panel took since the last sync is the saved one (`route_3d`); otherwise the saved path stays.
        let hdri_file = self.hdri_taken.take();
        if self.layout_probe.as_ref() != Some(&probe) || hdri_file.is_some() {
            let mut cur = crate::layout::capture(
                ctx,
                self.layout_live
                    .as_ref()
                    .unwrap_or(&self.model.settings.layout),
                &self.model.filter,
                &self.model.prefs,
                &self.model.sets_filter,
                &self.model.view,
                looks,
            );
            if hdri_file.is_some() {
                cur.hdri_file = hdri_file;
            }
            let live = cur.clone();
            let cur = match &self.layout_live {
                Some(before) if *before != self.model.settings.layout => {
                    crate::settings::merge_layout(before, &cur, &self.model.settings.layout)
                }
                _ => cur,
            };
            self.layout_live = Some(live);
            // The first frame is the starting point: what it reads that the file did not have is no change to write.
            if cur != self.model.settings.layout {
                self.model.settings.layout = cur;
                if self.layout_probe.is_some() {
                    self.layout_save.changed(now);
                }
            }
            self.layout_probe = Some(probe);
        }
        if self.layout_save.due(now) {
            self.model.save_settings();
        } else if self.layout_save.pending() {
            ctx.request_repaint_after(crate::layout::SaveDebounce::DELAY);
        }
    }

    /// Both 3D panels' links to the Textures view: which missing texture paths are items of the open folder, and a
    /// "Open in Textures" click (selects the item and switches to the Textures view).
    pub fn route_3d(&mut self, ctx: &egui::Context) {
        // Note IH2: a file one panel took (chosen there, or the saved one) is the saved path from this frame on, and the
        // other panel's too, with the same decoded environment.
        let (m, s) = (&mut self.meshes.v3, &mut self.state.set3d.v3);
        if let Some((p, env)) = m.take_accepted_hdri() {
            s.adopt_hdri(p.clone(), env);
            self.hdri_taken = Some(p);
        }
        if let Some((p, env)) = s.take_accepted_hdri() {
            m.adopt_hdri(p.clone(), env);
            self.hdri_taken = Some(p);
        }
        // The saved file is decoded once, by the first panel whose background is HDRI, while neither decodes.
        if !m.hdri_decoding() && !s.hdri_decoding() {
            if m.wants_saved_hdri() {
                m.decode_saved_hdri();
            } else if s.wants_saved_hdri() {
                s.decode_saved_hdri();
            }
        }
        let model = &mut self.model;
        let rev = model.items_rev();
        for (v, key) in [&mut self.meshes.v3, &mut self.state.set3d.v3]
            .into_iter()
            .zip(&mut self.missing_for)
        {
            let missing = v
                .report
                .as_ref()
                .map_or(&[][..], |r| &r.missing_textures[..]);
            let listed = missing.iter().take(crate::ui::viewport3d::MAX_LISTED);
            // Runs every frame: the check allocates nothing; the list is copied only on a miss.
            if key.1 != rev || !listed.clone().eq(key.0.iter()) {
                v.missing_items = listed
                    .clone()
                    .map(|p| model.item_for_game_path(p))
                    .collect();
                *key = (listed.cloned().collect(), rev);
            }
            if let Some(k) = v.show_in_textures.take() {
                crate::ui::header::set_meshes_view(ctx, false);
                model.palette_pick(&crate::model::nav::Pick::Texture(k));
            }
        }
        // Item 9: the Meshes view's texture paths, looked up again only when they or the items change.
        let m = &mut self.meshes;
        let (rev, kept) = (model.items_rev(), &m.folder_items_for);
        if rev != kept.1 || !m.listed_textures().eq(kept.0.iter().map(String::as_str)) {
            let listed: Vec<String> = m.listed_textures().map(|p| p.into_owned()).collect();
            m.folder_items = listed
                .iter()
                .filter_map(|p| Some((p.clone(), model.item_for_game_path(p)?)))
                .collect();
            m.folder_items_for = (listed, rev);
        }
        if let Some(k) = m.open_in_textures.take() {
            crate::ui::header::set_meshes_view(ctx, false);
            model.palette_pick(&crate::model::nav::Pick::Texture(k));
        }
        if let Some(t) = model.show_in_meshes.take() {
            model.centre_over_meshes = false;
            crate::ui::header::set_meshes_view(ctx, true);
            m.show_texture(t);
        }
        // A Used-by shape link brings Meshes forward and opens there (now or once its rows are read). A copy id is
        // local to its store, so a link from another database than Meshes reads, or with none open, only says so in
        // Meshes' status line (the panel keeps its links off for another database, so that is only a race).
        // `MeshesModel::store_path` is built from `AppModel::scan_db` (`SdcApp::new`) and neither is assigned again
        // outside tests, so plain equality cannot differ by spelling.
        if let Some(p) = model.show_mesh.take() {
            use crate::model::meshes::{NO_STORE_LINK, OTHER_STORE_LINK};
            model.centre_over_meshes = false;
            crate::ui::header::set_meshes_view(ctx, true);
            match &m.store_path {
                Some(s) if *s == p.store => m.show_shape(p.copy_id, p.block, p.shape),
                Some(_) => m.status = OTHER_STORE_LINK.into(),
                None => m.status = NO_STORE_LINK.into(),
            }
        }
        // Copied after the link above, so the panel's next frame sees Meshes as the link left it.
        model.meshes_store = m.store_path.clone();
        model.meshes_rows_loading = m.rows_loading();
        // Note GD1 (NIF team): a NIF worklist row's fix.
        if let Some((path, tab, field, target)) = model.nif_tab_request.take() {
            model.centre_over_meshes = false;
            crate::ui::header::set_meshes_view(ctx, true);
            m.show_nif_tab(&path, tab, field, target.as_ref());
        }
    }

    /// Creates the preview renderer in egui_wgpu's callback resources. Without a render state (no usable adapter) the
    /// app runs without a preview.
    pub fn with_render_state(mut self, rs: Option<&egui_wgpu::RenderState>) -> SdcApp {
        if let Some(rs) = rs {
            let renderer = PreviewRenderer::new(rs);
            self.model.gpu_max_dim = renderer.max_dim();
            rs.renderer.write().callback_resources.insert(renderer);
            self.state.gpu.renderer = true;
            self.render_state = Some(rs.clone());
        } else {
            self.model.gpu_available = false;
            self.model.gpu_max_dim = 0;
        }
        self
    }

    fn update_surface_cap(&mut self, ctx: &egui::Context) {
        let limit = self.model.gpu_max_dim;
        let ppp = ctx.pixels_per_point();
        if limit == 0 || self.sent_cap == Some((limit, ppp)) {
            return;
        }
        let cap = crate::layout::surface_cap(limit, ppp);
        ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(cap));
        self.sent_cap = Some((limit, ppp));
        let size = ctx.input(|i| i.viewport_rect().size());
        if size.x > cap.x || size.y > cap.y {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(cap));
            self.model.messages.log(
                crate::model::messages::Severity::Info,
                format!(
                    "Window limited to {}×{}: the graphics card's largest surface.",
                    cap.x, cap.y
                ),
            );
        }
    }

    /// Puts what the model shows on the GPU, when it changed since the last frame.
    fn sync_renderer(&mut self) {
        let Some(rs) = self.render_state.clone() else {
            return;
        };
        let expanded = self.model.expanded.is_some();
        let want_source = match &self.model.preview.source {
            SourceState::Ready(s) if expanded => Some(s.clone()),
            _ => None,
        };
        let want_encoded = self
            .model
            .preview
            .encoded
            .shown()
            .filter(|_| expanded)
            .cloned();
        // Made off the UI thread (`heatmap_frame`); the one on show stays until the next lands.
        let want_heatmap = self
            .model
            .heatmap_image()
            .filter(|_| expanded && self.model.view.heatmap);

        let mut resources = rs.renderer.write();
        let Some(renderer) = resources.callback_resources.get_mut::<PreviewRenderer>() else {
            return;
        };
        let gpu = &mut self.state.gpu;
        if !same(&self.uploaded.source, &want_source) {
            gpu.source = match &want_source {
                Some(s) => renderer.set_source(&rs, s),
                None => {
                    renderer.clear(Slot::Source);
                    false
                }
            };
            self.uploaded.source = want_source;
        }
        if !same(&self.uploaded.encoded, &want_encoded) {
            gpu.encoded = match &want_encoded {
                Some(o) => Some(renderer.set_encoded(&rs, o)),
                None => {
                    renderer.clear(Slot::Encoded);
                    None
                }
            };
            self.uploaded.encoded = want_encoded;
        }
        if !same(&self.uploaded.heatmap, &want_heatmap) {
            gpu.heatmap = match &want_heatmap {
                Some(i) => renderer.set_heatmap(&rs, i.width, i.height, &i.rgba),
                None => {
                    renderer.clear(Slot::Heatmap);
                    false
                }
            };
            self.uploaded.heatmap = want_heatmap;
        }
    }

    /// A scan ended: a finished one toasts "Scan finished: <summary>"; a paused or cancelled one repeats its note;
    /// a failed one has its dialog.
    fn scan_ended(&mut self) {
        use crate::model::messages::Severity;
        let m = &self.meshes;
        if m.error.is_some() || m.status.is_empty() {
            return;
        }
        let (sev, text) = if m.status.starts_with("Scan ") {
            (Severity::Warning, m.status.clone())
        } else {
            (Severity::Info, format!("Scan finished: {}", m.status))
        };
        self.model.messages.notify(sev, text);
    }

    /// The window regained focus: the place to look for files that changed meanwhile.
    fn focus_regained(&mut self, ctx: &egui::Context) {
        self.model.check_sources_on_focus(ctx);
    }

    /// The jobs whose end a close waits on: the export, Pack, and the Archives job.
    fn jobs_running(&self) -> [bool; 3] {
        [
            self.model.export.running.is_some(),
            self.model.pack.running(),
            self.archives.job_running(),
        ]
    }

    /// Note SH7: what a lost device, which ends the app at once, leaves about a job it cuts, and returns for the
    /// Restart dialog. A result already queued ends its job first, as before a close (Note IQ4).
    pub fn mark_cut_job(&mut self) -> Option<String> {
        self.model.drop_for_lost_device();
        drop(self.archives.picker.take());
        self.poll_model();
        self.archives.poll();
        let mut running = self.jobs_running();
        running[0] |= self.model.nif_writes_owed();
        let said = crate::crash_log::cut_note(running)?;
        if let Some(root) = &self.model.root {
            crate::crash_log::mark_cut(root, &said);
        }
        Some(said)
    }

    /// The close guard's checks (IL4's archive job first, then `AppModel::request_close`, then the open NIF edit, Note
    /// KO, then an unsaved preset, Note RN3): true when something holds the close, after raising its question or showing
    /// its report.
    fn close_held(&mut self, ctx: &egui::Context) -> bool {
        // Note RN3: taken by every check, so another guard that holds the close voids it.
        let preset_yes = self.model.preset_close_yes.take();
        if self.archives.blocks_close() {
            crate::ui::header::set_archives_view(ctx, true);
            return true;
        }
        if crate::ui::meshes::ends_typing(ctx, &self.meshes) {
            return true;
        }
        if !self.model.request_close() {
            return true;
        }
        match self.meshes.may_close(self.model.lose_nif_edit) {
            Ok(()) => self.model.preset_holds_close(preset_yes),
            Err((why, edit)) => {
                self.model
                    .ask_close(crate::model::Dialog::NifUnsaved { why, edit });
                true
            }
        }
    }

    /// The app's own close, once the Open folder request has been served.
    fn close_window(&mut self, ctx: &egui::Context) {
        self.model.shell_blocks_open = true;
        match self.archives.open_folder_pending() {
            true => self.close_after_look = true,
            false => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    /// Pack starts once the Archives page has let go of its destination (Note OP1).
    fn start_released_pack(&mut self) {
        for _ in 0..self.archives.take_choice_dropped() {
            self.model.messages.notify(
                crate::model::messages::Severity::Warning,
                crate::model::archives::CHOICE_DROPPED.to_owned(),
            );
        }
        if self.archives.take_check_failed() {
            self.model.messages.notify(
                crate::model::messages::Severity::Warning,
                "could not start a thread to check the folder, so nothing was started".to_owned(),
            );
        }
        if !self.model.pack_checking() {
            self.archives.cancel_pack_release();
        } else if self.archives.take_pack_released() {
            self.model.start_pack();
        } else if !self.archives.pack_waiting() {
            self.model.cancel_pack();
        }
    }

    fn pack_dialog_up(&self) -> bool {
        use crate::model::Dialog;
        matches!(self.model.dialog, Some(Dialog::Pack | Dialog::PackRunning))
    }

    /// tB3 I4 (Note IQ6): the Pack overlay waits, its dialog kept, under the Archives close question, and (ruling C12)
    /// while Archives shows Create with a recovery report on it, until that report is dismissed or left. Under the
    /// report only the Pack draft waits (ruling C14): Pack's close question draws above the report, to be answered,
    /// and a Pack stopping for a close is no draft, so its progress shows.
    fn pack_waits(&self, ctx: &egui::Context) -> bool {
        let report = crate::ui::header::archives_view_active(ctx)
            && self.archives.tab == crate::model::archives::PageTab::Create
            && self.archives.recovery_report_up();
        (self.archives.close_question && self.pack_dialog_up())
            || (report
                && matches!(self.model.dialog, Some(crate::model::Dialog::Pack))
                && !self.model.pack.stops_for_close())
    }

    fn draw_meshes(&mut self, ui: &mut egui::Ui) {
        use crate::model::Dialog;
        let ctx = ui.ctx();
        let asking = matches!(
            self.model.dialog,
            Some(
                Dialog::CloseUnsaved
                    | Dialog::NifUnsaved { .. }
                    | Dialog::PresetUnsaved
                    | Dialog::ReloadUnsaved
                    | Dialog::OpenUnsaved(_)
                    | Dialog::ExportRunning(_)
            )
        );
        let session = self.meshes.edit.as_ref().map(|e| e.session);
        if let Some((held_session, field)) = self.paused_mesh_focus {
            if session == Some(held_session) {
                if asking || ctx.memory(|m| m.top_modal_layer().is_some()) {
                    if self.model.dialog.is_none() {
                        ctx.request_repaint();
                    }
                    return;
                }
                ctx.memory_mut(|m| m.request_focus(field));
            }
            self.paused_mesh_focus = None;
        }
        if asking {
            let field = ctx.memory(|m| m.focused()).filter(|&id| {
                ctx.read_response(id)
                    .zip(crate::ui::panel_ids::panel_rect(ctx, "meshes-edit"))
                    .is_some_and(|(r, panel)| panel.contains(r.rect.center()))
            });
            if let Some(held) = session.zip(field) {
                // Drawing the slot behind a modal delivers lost_focus and starts its autosave.
                self.paused_mesh_focus = Some(held);
                return;
            }
        }
        crate::ui::meshes::show(ui, &mut self.meshes);
    }

    /// Note PV: both NIF writers ask this right before they write. A refusal drops the answers given for the NIF.
    fn nif_export_refused(&mut self) -> Option<String> {
        self.meshes.export_guard =
            crate::model::command::check::folder_guard(&self.model, Vec::new);
        let why = self.model.write_refused()?;
        match self.model.review.is_some() {
            true => self.meshes.drop_nif_answers(),
            false => self.meshes.clear_nif_answers(),
        }
        Some(why)
    }

    /// Note IV: the poll can run a Review Export that waited for a read, so it compares the NIF edit as it is now.
    fn poll_model(&mut self) {
        self.model.nif_edit_rev = self.meshes.nif_edit_rev();
        // Note RD: before this poll can start the export that carries it.
        if self.meshes.quick_export_requested() {
            self.model.export_click_ends_overwrite();
        }
        self.model.poll();
    }
}

impl eframe::App for SdcApp {
    /// The window's close guard. eframe 0.37 runs only this hook for a minimized root viewport and decides the close
    /// from its commands alone, so a guard in `ui` would let that close through (tB3 I1, Note IQ4).
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            // Note OP1: a minimized window draws no frame, and a Create or Pack may wait for a look.
            if ctx.input(|i| i.viewport().minimized == Some(true))
                && (self.archives.create_checking() || self.model.pack_checking())
            {
                self.archives.poll();
                self.start_released_pack();
            }
            return;
        }
        // A Pack, export, extract or Create result already queued ends its job before the close is judged; otherwise the
        // next poll would replace the question it raised and swallow the close (Note IQ4). `ui` polls again on a drawn
        // frame, which takes only what arrived since.
        let running = self.jobs_running();
        self.model.closing();
        self.poll_model();
        self.archives.poll();
        // A job this poll ended leaves work only `ui` does (Review's NIF writes, Open folder): the close waits for the
        // next drawn frame, which closes once that is done (ruling C11). So do NIF writes queued for that frame.
        let now = self.jobs_running();
        if running.iter().zip(now).any(|(&was, is)| was && !is) || self.model.nif_writes_owed() {
            self.close_wanted = true;
        }
        let held = self.close_wanted || self.close_held(ctx);
        if held {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // Whatever holds the close asks a question, which a minimized window would hide (ruling C2).
            if ctx.input(|i| i.viewport().minimized == Some(true)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Note DN: the last frame lost the device; this frame's paint would panic.
        if crate::crash_log::device_lost() {
            // DN3: eframe's own on_exit will not run, so the layout is saved (after the recovery files) here.
            let folder = self.model.root.clone();
            // Nobody can be asked: the open NIF edit is saved if it can be (Note KO).
            let _ = self.meshes.may_close(None);
            crate::crash_log::close_after_device_loss(folder.as_deref(), || {
                let cut = self.mark_cut_job();
                eframe::App::on_exit(self);
                cut
            });
        }
        let ctx = ui.ctx().clone();
        self.update_surface_cap(&ctx);
        self.poll_model();
        let closing = self.close_wanted
            || self.close_after_look
            || self.archives.close_question
            || ctx.input(|i| i.viewport().close_requested());
        self.model.shell_blocks_open = closing;
        if !closing {
            self.model.window_kept();
        }
        let now = std::time::Instant::now();
        self.model.tick(now);
        if let Some(left) = self.model.undo_note_left(now) {
            ctx.request_repaint_after(left);
        }

        // Folders (or files, which stand for their folder) dropped on the Meshes view open like Open folder (spec
        // §5.1). The Textures view handles its drops in `ui::draw_with_scan` (a slot card may take them, item 17).
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        // Note IL4: while Archives shows, the first dropped `.bsa` file opens there and nothing else opens, whichever
        // view is under it.
        if !dropped.is_empty() {
            // Review B-04: a modal that owns the window keeps the Create draft; the shell's guard decides.
            let blocked = crate::ui::drop_blocked(
                &ctx,
                &self.model,
                &self.state.drops,
                &self.state.slot_cmds,
            );
            if crate::ui::header::archives_view_active(&ctx) {
                if !blocked {
                    self.archives.repaint = ctx.clone();
                    self.archives.drop_folders(&dropped);
                }
            } else if crate::ui::header::meshes_view_active(&ctx) {
                if blocked {
                    self.model.open_skipped(&dropped[0], "a dialog is open");
                } else {
                    self.model.want_dropped(&dropped);
                }
            }
        }
        let focused = ctx.input(|i| i.focused);
        if focused && !self.was_focused {
            self.focus_regained(&ctx);
        }
        self.was_focused = focused;

        // Upload before drawing: the paint callbacks run after this frame's UI and read what is on the GPU.
        self.model.heatmap_frame();
        self.sync_renderer();
        self.meshes
            .set_nif_export_root(self.model.nif_export_root());
        self.meshes.set_project_root(self.model.root.as_deref());
        // Note FI18 (GH3's hand-over): the rev moves only when the list does, so an idle frame builds nothing.
        let (rev, paths) = self.model.output_game_paths();
        self.meshes.set_project_textures(rev, paths);
        // Note GH9: the 3D view's menu reads these and leaves its click for the next frame, here: before its lines go to
        // Messages, which name the files ahead of the result, and before a Review it asks for opens.
        self.meshes.export_running = self.model.export.running.is_some();
        self.meshes.texture_mode = Some(self.model.mode_key());
        self.meshes.export_hold = self.model.nif_export_hold();
        if self.meshes.take_quick_export_request() {
            match self.nif_export_refused() {
                Some(why) => self.meshes.quick_export_result = Some(Err(why)),
                None => self.meshes.quick_export(),
            }
        }
        // Note GD5: an export folder change's lines about the open NIF edit go to Messages.
        for line in self.meshes.messages.drain(..) {
            self.model
                .messages
                .log(crate::model::messages::Severity::Info, line);
        }
        // Note GF1: the edit panel's Review… sets the Textures model's flag, which its next poll consumes (FC5).
        if std::mem::take(&mut self.meshes.open_review_request) {
            self.model.open_review_request = true;
            ctx.request_repaint();
        }
        // Note GF (FC5's hand-overs): Review's answers, its Export and its Diff… reach the NIF edit here.
        if std::mem::take(&mut self.model.nif_clear_answers_request) {
            self.meshes.clear_nif_answers();
        }
        if let Some((path, choice, sha)) = self.model.nif_answer_request.take() {
            self.meshes.set_nif_answer(&path, choice, sha);
        }
        self.meshes.export_folder_off = crate::ui::header::export_folder_off(&self.model);
        if std::mem::take(&mut self.meshes.pick_export_folder_request) {
            self.model.pick_export_folder(&ctx);
        }
        // The edit footer's Show in Explorer: queued here, spawned by the shell loop below.
        if let Some(draft) = self.meshes.reveal_request.take() {
            if let Err(why) = self.model.reveal(&draft) {
                self.model
                    .messages
                    .log(crate::model::messages::Severity::Warning, why);
            }
        }
        let mut written = vec![];
        if let Some(approved) = self.model.take_reviewed_nif_export() {
            // Pushed even when refused: the texture export's result waits for it. With no NIF to write there is nothing
            // to ask: the check reads the presets and the configs on this thread.
            let due = !approved.paths.is_empty();
            written.push(match due.then(|| self.nif_export_refused()).flatten() {
                Some(why) => Err(why),
                None => (self.meshes)
                    .export_reviewed_nif_edits(Some(&approved), approved.approvals.as_ref()),
            });
        }
        // Note LY: an overwrite with no project: the NIF export runs now, and only when an approval names a
        // pending edit's export path (`AppModel::nif_overwrite_started`).
        if let Some(approvals) = self.model.take_nif_approvals() {
            self.meshes.load_closed_now(false);
            let answered = !self.meshes.approved_nifs(Some(&approvals)).is_empty();
            self.model.nif_overwrite_started(answered);
            // No project, so no target mod: the last project's guard must not stay.
            self.meshes.export_guard = None;
            if answered {
                written.push((self.meshes).export_reviewed_nif_edits(None, Some(&approvals)));
            }
        }
        written.extend(self.meshes.quick_export_result.take());
        // Note LY: the NIF files the writes above refused, and (FS-C122 F4) those they wrote, with the first result (the
        // export Review queued, when there is one), so they reach that export's not-written list.
        let (mut refused, mut written_paths): (Vec<_>, Vec<_>) = match written.is_empty() {
            true => (vec![], vec![]),
            false => (
                self.meshes
                    .take_nif_refused()
                    .into_iter()
                    .filter_map(|r| match r {
                        crate::model::meshes::export::ExportOutcome::Foreign {
                            path,
                            disk_sha256,
                            reason,
                        } => Some(crate::model::export::NotWrittenRow::nif_because(
                            path,
                            disk_sha256,
                            reason,
                        )),
                        _ => None,
                    })
                    .collect(),
                self.meshes.take_nif_written(),
            ),
        };
        // Note LY: Review's NIF edits come first. Their export's result is made final in `nif_export_result` in this
        // frame (`poll` above queued them), so a quick export's result after them never ends a texture export.
        for r in written {
            let refused = std::mem::take(&mut refused);
            let written_paths = std::mem::take(&mut written_paths);
            let result = match r {
                Ok(written) => crate::model::NifExportResult {
                    written,
                    refused,
                    written_paths,
                    ..Default::default()
                },
                // FC5 adds its own "NIF edits skipped: " prefix.
                Err(e) => crate::model::NifExportResult {
                    error: Some(
                        e.strip_prefix("NIF edits skipped: ")
                            .map_or(e.clone(), str::to_string),
                    ),
                    refused,
                    written_paths,
                    ..Default::default()
                },
            };
            self.model.nif_export_result(result);
        }
        self.model.drop_nif_rows(&self.meshes.take_nif_stale()); // Note OS
        if let Some(path) = self.model.nif_diff_request.take() {
            self.model.centre_over_meshes = false;
            self.meshes.show_nif_diff(&path);
        }
        self.model.take_nif_review(&self.meshes);
        self.model.set_nif_problems(self.meshes.nif_problems());
        let scanning = self.meshes.scanning();
        self.meshes.poll();
        if self.meshes.closed_loading() {
            ctx.request_repaint(); // Note KG: a few closed edits are read per frame
        }
        self.archives.repaint = ctx.clone();
        self.archives
            .page_shown(crate::ui::header::archives_view_active(&ctx));
        self.archives
            .set_project_export(self.model.project_export_ref());
        // After the handover: Archives then holds the destination of the project the recheck was asked for.
        if self.model.take_due_rechecks(&ctx) {
            self.archives.recheck_project_export();
        }
        self.archives.poll();
        // Ruling C12: a recovery report also goes to the Messages log once, with the paths it names.
        if let Some(report) = self.archives.take_recovery_log() {
            self.model
                .messages
                .log(crate::model::messages::Severity::Warning, report);
        }
        // Note IN14: saved in whichever view the open lands, as the rules are on a Create.
        // A path the file cannot hold is not remembered: it would send every later merge down its fallback.
        if let Some(opened) = self
            .archives
            .take_recent_push()
            .filter(|p| p.to_str().is_some())
        {
            self.model.settings.archives.push_recent(opened.clone());
            self.model.save_settings_promoting(Some(&opened));
            // An older look's answer no longer counts.
            self.model.recent_archives.opened(&opened);
        }
        if crate::ui::header::archives_view_active(&ctx) {
            self.model.drop_gone_archives(&ctx);
        }
        self.archives
            .set_recent(&self.model.settings.archives.recent);
        for row in &mut self.archives.recent {
            row.answered = self.model.recent_archives.answered(&row.path);
        }
        // The export or Pack that was in the way of a close has ended; close again (unsaved edits still ask). After the
        // Archives poll: a recovery report that landed in this frame holds this close too (Note IQ5).
        if self.model.take_close_ready() {
            self.close_wanted = false;
            if self.archives.job_running() || !self.archives.blocks_close() {
                self.close_window(&ctx);
            }
        }
        // The archive job that held a close has ended: the ordinary close runs again, so an unsaved edit, an export
        // or a Pack still asks.
        if self.archives.take_close_ready() {
            self.close_wanted = false;
            if self.model.request_close() {
                self.close_window(&ctx);
            }
        }
        // Ruling C11: the close `logic` held for a job's end, now that this frame's polls and the follow-up work above
        // are done. It closes once, here, unless the ordinary checks hold it (they ask, or show a recovery report).
        if std::mem::take(&mut self.close_wanted) && !self.close_held(&ctx) {
            self.close_window(&ctx);
        }
        // S-shader-10: a finished scan may change what the meshes report (re-plans when the evidence changed).
        // Trace-debug #41: after a cancel or failure the store reads empty; keep the evidence on screen.
        if scanning && !self.meshes.scanning() {
            self.scan_ended();
            // Wave 2 #6: a cancelled or failed scan leaves every origin disabled, so plans keep the evidence too.
            self.model.mesh_scan_finished(&self.meshes);
        }
        // Note GE14: the set preview shows the Meshes view's whole-run crash lines (one JSON read for both).
        if self.state.set3d.shown {
            let crashes = self.meshes.pg_crashes();
            self.state.set3d.set_crashes(crashes);
        }
        self.state.set3d.poll(&self.model);
        // Both views offer the scan (the Textures view has its row under the header).
        self.meshes.activate();
        if self.meshes.take_request() {
            self.meshes.start();
            // `begin_scan` disables every origin until the scan ends.
            if self.meshes.scanning() {
                self.model.scan_started();
                // A pause may already have ended by the next set preview poll.
                self.state.set3d.v3.set_profiles_paused(true);
            }
        }
        self.route_3d(&ctx);
        // Note IL4: an open that started since the last frame (Open, a recent folder, the palette, one a dialog held
        // back) leaves Archives for the project.
        if self.model.folder_epoch != self.seen_folder_epoch {
            self.seen_folder_epoch = self.model.folder_epoch;
            crate::ui::header::set_archives_view(&ctx, false);
        }
        // fix-r1 F5 (Note IQ5): a recovery report that kept the window open is shown on the frame it lands, from any
        // view; the inner Create tab alone would leave it unseen behind Textures or Meshes.
        if self.archives.take_show_create() {
            crate::ui::header::set_archives_view(&ctx, true);
        }
        self.model.shell_blocks_open |= self.archives.close_question
            || self.archives.close_after
            || self.archives.asked()
            || self.meshes.dialog.is_some()
            || self.state.drops.pending.is_some()
            || self.state.slot_cmds.open.is_some();
        // The key or click that answers the question must never reach Pack as well (Note IQ6).
        crate::ui::dialogs::set_pack_waits(&ctx, self.pack_waits(&ctx));
        if crate::ui::header::archives_view_active(&ctx) {
            // Notes IL4, IN12: the shared header (tabs and Settings… only), the mod scan's row, the bottom bar as in
            // Textures, then the view; no project line and no "no project" banner.
            // The window's close prompt has the keyboard: no shortcut opens a palette over it. A sets-column box does
            // not block here: only Textures draws it, so it could not be closed.
            let asks = self.archives.close_question;
            crate::ui::actions::keys(&ctx, &mut self.model, asks, false);
            let modal = |s: &Self| {
                s.model.nav.palette.is_some()
                    || s.model.nav.sheet
                    || (s.model.dialog.is_some() && !s.pack_waits(&ctx))
                    || s.model.picker.busy()
            };
            // Before the shared header registers: a focused header tab queues its neighbour as the Tab target.
            self.archives.set_modal_above(modal(self));
            crate::ui::archives::question_keys(&ctx, &self.archives);
            crate::ui::header::draw(ui, &mut self.model, Some(&mut self.meshes));
            crate::ui::scan_feedback(ui, &mut self.meshes);
            crate::ui::bottom::draw(ui, &mut self.model, &mut self.state.drawer, false);
            self.archives.set_modal_above(modal(self));
            crate::ui::archives::show(ui, &mut self.archives);
            // A Create the tab accepts: its rules go to `gui.toml` first, then the run starts with the rules saved; a
            // saved rule Create refuses writes and starts nothing (Note IQ7).
            if let Some((exclude, exclude_except)) = self.archives.take_create_request() {
                self.start_archive_create(exclude, exclude_except);
            }
            crate::ui::dialogs::draw(&ctx, &mut self.model);
            crate::ui::centre_tabs::popped(&ctx, &mut self.model);
            // A tool opened for the centre (Settings, Presets, the JSON editor, a Show) needs Textures or Meshes: the
            // flag stays for that view's branch next frame.
            if self.model.reveal_centre {
                crate::ui::header::set_archives_view(&ctx, false);
                // Set now, so the next frame's Meshes view draws the tool from its start.
                self.model.centre_over_meshes = crate::ui::header::meshes_view_active(&ctx)
                    && self.model.centre_front() != CentreTab::Selection;
                ctx.request_repaint();
            }
        } else if crate::ui::header::meshes_view_active(&ctx) {
            // The Textures view reads its keys in `ui::draw_with_scan`, where a sets-column box blocks them: no other
            // view draws it.
            crate::ui::actions::keys(&ctx, &mut self.model, false, false);
            // C7: the one header in both views (MO2… framed with Mode), then the bottom panel (R7), then the view.
            crate::ui::header::draw(ui, &mut self.model, Some(&mut self.meshes));
            crate::ui::new_project_line(ui, &mut self.model);
            if self.model.root.is_none() {
                crate::ui::no_project_banner(ui, &mut self.model);
            } else {
                ui.skip_ahead_auto_ids(1);
            }
            if self.model.centre_over_meshes {
                crate::ui::scan_feedback(ui, &mut self.meshes);
            } else {
                // `scan_feedback` takes one parent id; the plain view keeps the slot so the bottom strip's ids (the Files
                // button) are the same with or without a docked tool, and keyboard focus survives the toggle.
                ui.skip_ahead_auto_ids(1);
            }
            crate::ui::record_centre_rect(ui);
            let nif_preview = !self.model.centre_over_meshes && self.meshes.selected_nif.is_some();
            crate::ui::bottom::draw(ui, &mut self.model, &mut self.state.drawer, nif_preview);
            if self.model.centre_over_meshes {
                crate::ui::centre_over_meshes(ui, &mut self.model, &mut self.state);
            } else {
                self.draw_meshes(ui);
            }
            // The Textures model's dialogs (close with unsaved edits, an export error), the shortcut sheet and the palette
            // must show in this view too.
            crate::ui::dialogs::draw(&ctx, &mut self.model);
            // Consume reveals after popped tools too: their Show and Fix path actions target Textures.
            crate::ui::centre_tabs::popped(&ctx, &mut self.model);
            if std::mem::take(&mut self.model.reveal_centre) {
                self.model.centre_over_meshes = self.model.centre_front() != CentreTab::Selection;
                if !self.model.centre_over_meshes {
                    crate::ui::header::set_meshes_view(&ctx, false);
                }
                ctx.request_repaint();
            }
        } else {
            self.model.centre_over_meshes = false;
            self.paused_mesh_focus = None;
            crate::ui::draw_with_scan(ui, &mut self.model, &mut self.state, Some(&mut self.meshes));
        }
        // The dialog draws in each view branch above; one take here covers all of them (Note NW1).
        // A click the edited draft refuses releases nothing and leaves no request behind.
        if std::mem::take(&mut self.model.pack.start_wanted)
            && !self.model.pack_checking()
            && !self.model.pack_refused()
        {
            self.model.pack_check();
            self.archives.release_for_pack(&self.model.pack.draft.dest);
        }
        // In the click's own frame unless a disk is slow.
        self.start_released_pack();
        // A "Open in Textures" click of this frame.
        self.route_3d(&ctx);
        for v3 in [&mut self.meshes.v3, &mut self.state.set3d.v3] {
            for (ok, text) in v3.take_notices() {
                let sev = if ok {
                    crate::model::messages::Severity::Info
                } else {
                    crate::model::messages::Severity::Warning
                };
                self.model.messages.notify(sev, text);
            }
        }
        crate::ui::messages::draw(&ctx, &mut self.model);
        if let Some(p) = self.archives.open_folder_request.take() {
            self.archives.look_open_folder(p);
        }
        if let Some((p, folder)) = self.archives.take_open_folder() {
            // A file would be launched, not shown: the destination may have changed since the result landed (Note IY4).
            let why = match folder {
                Some(true) => None,
                Some(false) => Some(format!(
                    "{} is not a folder any more, so it was not opened.",
                    p.display()
                )),
                None => Some(format!(
                    "could not start a thread to check {}, so it was not opened",
                    p.display()
                )),
            };
            match why {
                None => self.model.open_in_explorer(p),
                Some(why) => self
                    .model
                    .messages
                    .notify(crate::model::messages::Severity::Warning, why),
            }
        }
        if self.close_after_look {
            if self.archives.open_folder_pending() {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            } else {
                self.close_after_look = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        // Explorer requests the drawer and the menus queued this frame (Task 5).
        for req in self.model.take_shell() {
            #[cfg(feature = "test-hooks")]
            if let Some(log) = self.shell_log.as_mut() {
                log.push(req);
                continue;
            }
            crate::model::shell::spawn(&req);
        }
        if let Some(s) = self.meshes.take_settings() {
            self.model.settings.meshes = s;
            self.model.save_settings();
        }

        crate::ui::actions::copy_from_the_field_alone(&ctx);

        // Worker results arrive on a channel, not as input events: keep frames coming while one is pending.
        let visible = self.model.busy()
            || self.model.heatmap_pending()
            || self.model.picker.busy()
            || self.meshes.scanning()
            || self.meshes.v3.busy()
            || self.state.set3d.busy()
            // GE16: the set preview's crash lines appear when the JSON read lands, even on an idle Textures view.
            || self.meshes.pg_reading()
            || self.model.pack.running()
            || self.archives.busy();
        let background = self.model.dims_pending()
            || self.model.used_by_pending()
            || self.model.report_saving
            || self.model.dds_thumbs_pending();
        if let Some(d) = worker_poll(visible, background) {
            ctx.request_repaint_after(d);
        }
        if self.model.preview.scheduled() {
            ctx.request_repaint_after(crate::model::preview::DEBOUNCE);
        }
        self.sync_layout_at(&ctx, std::time::Instant::now());
        // Last, so the panel paint that follows (where a lost device panics) has this frame's edits (Note AR).
        if let Some(files) = self.model.recovery_changed() {
            crate::crash_log::set_recovery(files);
        }
    }

    /// AG124: the panel fill, so a strip no panel paints never shows as a black bar (eframe's default is near black).
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    /// The last write: a layout change still inside its 2 s wait is not lost.
    fn on_exit(&mut self) {
        if self.layout_save.pending() {
            self.model.save_settings();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_poll_is_slow_for_background_work_only() {
        use std::time::Duration;
        assert_eq!(worker_poll(false, false), None);
        assert_eq!(worker_poll(true, false), Some(Duration::from_millis(50)));
        assert_eq!(worker_poll(true, true), Some(Duration::from_millis(50)));
        assert_eq!(worker_poll(false, true), Some(Duration::from_millis(250)));
    }
}
