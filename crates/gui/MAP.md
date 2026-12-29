# GUI crate map (crates/gui)

Navigation map of the `sdc-gui` crate for developers and coding agents. The crate builds the lib `sdc_gui` and the bin `tessalith` (the app, named Tessalith; package, CLI and disk names stay `sdc`). `lib.rs` states the split: `model` holds all state and logic with no egui types, `ui` only draws it, `render` owns the GPU preview, `worker` runs engine calls off the UI thread.

How to use it: start at "Where to find" to go from a feature (a panel, a button, a rule) to the file and function that own it, then read the per-folder tables for the neighbours. Paths are relative to `crates/gui`. Names, not line numbers, are given so the map stays true as files change; grep the name. When you add, rename or remove a file under `src/`, update its line here.

## How a frame flows

`main` installs the panic hook first, then `eframe::run_native` builds `SdcApp` around an `AppModel`. Each frame eframe calls `SdcApp::logic` (polls model and archives, holds a close request while a job ends) then `SdcApp::ui`. `ui` checks `crash_log::device_lost` (if set, saves and relaunches instead of painting), calls `model.poll()` (drains the worker channel; `WorkerMsg`s become model state) and `model.tick`, polls meshes, archives and the set 3D view, then calls the `ui::` draw functions (header, bottom panel, meshes, archives, dialogs, messages, keys), which read the model and push edits back. Background work is spawned by the model through `worker::spawn_*`; threads send `WorkerMsg` back and `worker_poll` schedules repaints only while jobs are pending. At the end of `ui`, `model.recovery_changed()` feeds `crash_log::set_recovery`, so the panic hook (and the device-loss path) can write `<file>.recovery` for unsaved edits; `sync_layout_at` writes `[layout]` through `SaveDebounce`.

## Where to find

### Start-up, frame loop, app-wide plumbing
- Start-up, hook order, fonts at launch: `src/main.rs`.
- Frame loop, held close, repaint scheduling: `src/app.rs` (`logic`, `ui`, `worker_poll`).
- Panic log, recovery files, device-lost relaunch: `src/crash_log.rs`; tests crash_recovery, device_lost, recovery.
- Background jobs and message types: `src/worker.rs` (`WorkerMsg`, `spawn_guarded`); the consumer is `AppModel::poll` in `src/model/mod.rs`.
- sdc.toml read/write: `src/project.rs`; sets and JSON in sdc-project.toml: `src/sets_doc.rs`.
- gui.toml and window memory: `src/settings.rs`, `src/settings/layout.rs`, `src/layout.rs`.
- Fonts and egui style pins: `src/fonts.rs`, `src/look.rs` (tests look_036, fonts_env).
- Panel ids and rects: `src/ui/panel_ids.rs` (`left`, `right`, `top`, `bottom`, `panel_rect`, `resize_id`); salts used in `src/ui/mod.rs` (for example "new-project-line", "textures-scan"), meshes edit panel "meshes-edit".
- Accent button style and Save/Export commit-on-click: `src/ui/mod.rs` (`accent_fill`, `commit_click`, `after_commit`).
- AccessKit labels: `src/ui/mod.rs` `name_input` (and `disabled_reason`); combos, sliders and ticks label themselves with `widget_info` in `src/ui/settings_panel.rs`; view tabs get names in `src/ui/header.rs` `view_tab`.
- Status colours: `src/ui/status.rs`; reduced motion: `src/ui/motion.rs`.

### Model: state, edits, plan, save, export
- Every sdc.toml edit and its undo step: `src/model/mod.rs` `edit`, then `src/model/history.rs`.
- Plan finished hooks (auto decisions written back): `src/model/mod.rs` `finish_plan`, `src/model/auto_record.rs`.
- Re-plan triggers and staleness: `src/model/mod.rs` `replan`, `poll`, `plan_behind`.
- Opening a folder and reloading changed docs: `src/model/mod.rs` `open_folder`, `reload_changed`, `reload_documents`.
- Save and crash recovery: `src/model/mod.rs` `save`, `recovery_snapshot`, `apply_recovery`.
- Export button, queueing and finish: `src/model/mod.rs` `export_clicked`, `export_press`, `finish_export`; scope in `src/model/export_scope.rs`; report rows in `src/model/export.rs`.
- Pre-export gate (Review tab): `src/model/review.rs`; UI in `src/ui/review.rs` `tab`.
- JSON written after export: `src/model/json_finish.rs` plus `cs_pbr_export.rs`, `cm_json.rs`, `cs_skin_json.rs`, `xpmf_json.rs`, `hair_json.rs` (all under `src/model/`).
- Texture status and decisions: `src/model/items.rs`, `decide` in `src/model/mod.rs`; likely types: `src/model/likely.rs`.
- Toasts and Messages log: `src/model/messages.rs`; code sentences: `src/model/code_text.rs`.
- Keyboard navigation and command palette: `src/model/nav.rs`; UI in `src/ui/actions.rs` (`actions`, `keys`, `draw`).
- Pickers, Explorer opens, Pack, Archives state: `src/model/picker.rs`, `shell.rs`, `pack.rs`, `archives.rs`.

### Texture panel, formats, fields
- Allowed Format and tag choices in a texture's pickers: `src/model/fields.rs` `texture_encodings` (one texture: the set row and the texture panel), `format_choices` and `encoding_options` (a profile alone), `bpp` (the number beside each), `hides_format`; whether a BC5 or RG8 pick also retypes a plain normal (lists and write guard): `format_rule::AppModel::retype_for`; the hard grey-map rule: `src/model/format_rule.rs` `allowed`; the pair a bare format pick lands on (texture panel, Presets, bulk): `format_rule::pair_for`.
- Why a field is locked, hidden or no-op: `src/model/fields.rs` `field_lock`, `hidden_reason`, `no_effect_reason`.
- Which group a settings field sits in: `src/model/panel_groups.rs` `panel_group`.
- Texture panel Format combo: `src/ui/settings_panel.rs` `format_editor` (BC6H lock via `format_option_lock`), row built by `field_row`; the Presets editor's Format row is in `src/ui/presets.rs`.
- Texture panel groups, Mipmaps tick and filter rows: `src/ui/settings_panel.rs` `group_section`, `mipmaps_rows`, `filter_row`; Alpha question: `alpha_question`, `alpha_dropdown`.
- Undecided decision box and Sub-type decision: `src/ui/settings_panel.rs` `decision_box`, `subtype_decision`; picker popup: `src/ui/type_picker.rs` `show`.

### Sets, textures column, multi-select
- Textures column and its filters: `src/ui/columns.rs` `textures`; Sets column: `src/ui/sets_column.rs` `draw`.
- Set slots, ownership, engine inputs: `src/model/sets.rs`; groups: `set_groups.rs`; filters: `sets_filter.rs`.
- Set editor body, slot rows, name box: `src/ui/set_editor.rs` `draw`; name box: `src/ui/input_name.rs`; Match row: `src/ui/match_row.rs`; Also export: `src/ui/also_tab.rs`; CM card: `src/ui/cm_card.rs`; PBR cards: `src/ui/cs_pbr.rs`.
- Multi-select and bulk edits: `src/model/bulk.rs`; UI in `src/ui/bulk_panel.rs`.

### Header, bottom panel, dialogs, centre tabs
- Header Export / Save / Export to buttons: `src/ui/header.rs` `export_button`, `save_button`, `export_to_menu`, `right_end`; Open, Tools and Preset menus `open_menu`, `tools_menu`, `preset_combo`; view tabs `view_toggle`, `view_tab`.
- Messages area and toasts: `src/ui/messages.rs` `tab` (bottom tab) and `draw` (toasts); tab strip in `src/ui/bottom.rs` `tab_buttons`.
- Problems list: `src/ui/problems.rs` `tab`; each row's fix button is `Problem::fix` drawn there.
- Review tab and its Export button: `src/ui/review.rs` `tab`.
- Files tab and export report: `src/ui/drawer.rs` `files_tab`, `not_written_section`, `old_names_section`.
- Dialog Enter defaults: `src/ui/dialogs.rs` `modal_keys` and `footer_dialog` (one Enter default per dialog, Destructive buttons need a click); per-dialog choice in `close_unsaved` (Enter = Cancel), `external_change`, `error`; pack dialog Enter does nothing, on its question it is Don't replace (`src/ui/pack_dialog.rs`); marker dialog Enter = Save (`src/ui/marker_dialog.rs`); About: Enter closes.
- Centre tabs (Presets, JSON, Settings) and Pop out: `src/ui/centre_tabs.rs` `strip`, `controls`; routing in `src/ui/mod.rs` `centre`.

### Meshes, Archives, 3D
- Meshes view and NIF edit panel: `src/ui/meshes.rs` `show`; `src/ui/meshes/edit_panel.rs` `panel` (Review... button); 3D frame `src/ui/viewport3d.rs` `show`.
- NIF editing, export and badges: `src/model/meshes/nif_edit.rs`, `edit_doc.rs`, `export.rs`; Meshes list: `src/model/meshes.rs`.
- 3D viewport state: `src/model/viewport3d.rs`; set preview on a mesh: `src/model/set_preview.rs`.
- Archives page (Browse and extract, Create): `src/ui/archives.rs` `show`; bars `browse_bar`, `extract_row`, `status`; called from `src/app.rs`; model `src/model/archives.rs`.

### Preview, GPU, PGPatcher
- Preview pan, zoom, readout, heatmap: `src/model/view.rs`, `readout.rs`, `heatmap.rs`, `preview.rs`; UI `src/ui/preview.rs` `draw`.
- GPU preview and shader: `src/render/mod.rs`, `src/render/upload.rs`, `src/render/preview.wgsl` (tests render, preview_model).
- PGPatcher JSON keys, writer, validator: `src/pgp/*` (tests pgp, pgp_drag, cm_json, xpmf_json).

### Tests
- Test fixtures and kittest helpers: `tests/support/mod.rs`; real-app harness: `tests/app_harness/mod.rs`.
- Adding a test: add the file plus two lines in `tests/it/main.rs`, or a [[test]] in `Cargo.toml` if it changes process state.
- Headless UI driver and whole-app walk: `tests/ui_drive/`, `tests/ui_proof/`; doc screenshots: `tests/doc_shots/`.
- Performance and allocation budgets: `tests/alloc_frame.rs`, `tests/replan_timing.rs`.
- Build resources and release tag: `build.rs`.

## Source files

### src/ top level

- `src/app.rs` - `SdcApp`, the eframe `App`: owns the model, per-view state (`state: ui::State`, meshes, archives) and draws it. Entry points: `new`, `with_render_state`, `restore_ctx`, `sync_layout_at`, `route_3d`, and the App trait's `logic` and `ui`; private `worker_poll` picks the repaint interval (50 ms visible, 250 ms background-only).
- `src/crash_log.rs` - panic hook and device-loss handling. `install`, `install_in`, `format_panic`, `set_recovery`, `watch_device`, `device_lost`, `close_after_device_loss`, `after_device_loss_folder`, `relaunch_args`, `should_relaunch`, `mark_started`, `run_log_path`, `checked_folder`, `folder_arg`.
- `src/fonts.rs` - interface fonts: OS font by family name, embedded floor, system fallback on demand. `install_system_fonts`, `system_provider`, `Guarded`, `OsFonts` tables (`WINDOWS`, `LINUX`, `MACOS`, `os_fonts`), `floor_forced` (the `SDC_FONT` test seam), `resolve`.
- `src/layout.rs` - window and layout memory: `initial_window`, `fit_window`, `monitors`, `cap_to_surface`, `surface_cap`, `SaveDebounce` (2 s), `panel_width`, `DEFAULT_SIZE`.
- `src/lib.rs` - module list and `PRODUCT_NAME` ("Tessalith"); package, CLI and disk names stay `sdc`.
- `src/look.rs` - keeps egui 0.36.2's look on 0.37: `pin_036_style`, `Combo036`, `menu_button_036`, `thin_scroll`, `TEXT_EDIT_MARGIN`, `COMPACT_HEADER_GAP`, `text_box` (every TextEdit outside the NIF team's `ui/meshes*` files goes through it; it sets the margin and the light-theme edge); also a source-scan test that no such TextEdit bypasses it.
- `src/headless.rs` - `tessalith.exe --tessalith-headless`: one command from stdin without a window, a module of the exe (Notes PX40 to PX42); `asked`, `run`. Test headless.
- `src/main.rs` - `tessalith.exe` (no console). `main` asks `headless::asked`, else `window`: `crash_log::install`, relaunch-after-device-loss args, `eframe::run_native`, the creator closure (font install, `watch_device`, `build_model`, `open_startup_folder`, `SdcApp::new(..).with_render_state`, `restore_ctx`).
- `src/nif_cmd/` - the `sdc nif` commands as functions without a window or a project (Notes KB, KC, KJ, KR, KS, KT, KV, KW, KY, KZ): `info`, `check`, `diff` in `mod.rs` (rows built in `read.rs`), `set` in `set.rs`, `dump` in `dump.rs`, `remove`, `copy`, `new`, `node`, `order` in `blocks.rs`, `clips` in `clips.rs`, `collision` in `collision.rs`, `convert` in `convert.rs`, `export` and the way back of `set --npz` in `export.rs` with the file format in `npz.rs`, `render` in `render.rs` with `--pose` in `pose.rs`; the input walk in `files.rs`; meshes and textures by game path in `sources.rs`; where and whether a file is written in `out.rs`; the requests and answers are `engine::nif_wire` (re-exported as `rows`). Tests nif_*.
- `src/project.rs` - format-preserving `sdc.toml` editing via toml_edit. `TomlFile` (open, reload, save, restore, reconcile, changed_on_disk), `SaveError`, `AutoWrite`, `apply_auto`. GUI owns only target, preset, rdo, `[files.*]`, `[inputs]`.
- `src/project_clean.rs` - what an export can't use of `sdc-project.toml`, taken out in memory and listed (Note PX27): `clean`, `Cleaned`.
- `src/sets_doc.rs` - `sdc-project.toml` (user sets and JSON settings), format-preserving. `FILE_NAME`, `SideChanges`, `SideWrite`, `HashTable`, `RecordPreview`, `TxstMap`, `SetEntry`; a parse failure makes set editing read-only.
- `src/settings.rs` - GUI-only `gui.toml` under the app-data folder. `GuiSettings` (+ `ChecksSettings`, `MeshesSettings`, `ArchivesSettings`), `settings_path`, `load`, `load_hashed`, `save`, `save_merged*`, `push_recent`, `ANALYSIS_CACHE_MB`.
- `src/worker.rs` - engine calls on their own threads, fresh `CancelToken`, panics caught at the thread edge, one channel. `WorkerMsg`, `ChannelSink`, `spawn_guarded`, `spawn_plan`, `spawn_partial`, `spawn_source`, `spawn_encode`, `spawn_export`, `spawn_export_also`, `spawn_currency`, `spawn_dds`, `spawn_dds_thumbs`, `PlanFailure`, `MeshEvidence`, `PartialEdit`.

### src/model/

#### model/mod.rs areas

Declares all submodules (about 64; a few private: auto_record, borrowed_unused, json_finish, new_set_note, normal_follow, pack, pbr_follow, reencode, shared_alpha). Also holds the shared enums: `PlanCause`, `CentreTab`, `Selection`, `SetTarget`, `ResolvedSelection`, `ForcedOpen`, `DocKind`, `Dialog`, `ExportIntent`, `NifExportResult`, `AfterExport`, `Answer`, `StaleKind`, `ExportPress`, and the caches `ViewCache`, `ViewKey`, `OutputMemo`, `PickKey`.

Main areas (the `AppModel` struct is one big list of fields, grouped roughly like this):
- Settings and config fields: `settings` (GuiSettings), `settings_path`, `user_config`, `user_presets`, `loaded_user_presets`, `suffix_aliases`. Fns: `save_settings`, `save_settings_promoting`, `set_export_without_review`.
- Project and plan state: `root`, `project` (ProjectDoc), `sets_doc`, `history`, `target`, `items` (TextureItem), `sets` (SetItem), `producers`, `dirty`, `edit_seq`, `applied_seq`, `generation`, `planning`.
- Scan, mesh evidence and mod data: `scan_db`, `scan_running`, `mesh_votes`, `mesh_alpha`, `gras_diffuses`, `known`, `target_mod`, `used_by`, `meshes_store`, `nif_rows`, `nif_problems`. Fns: `scan_started`, `scan_finished`.
- UI selection and view state: `selection`, `multi`, `bulk`, `filter`, `prefs`, `search`, `sets_filter`, `expanded`, `card_item`, `centre_tab`, `dialog`, `bottom`, `review`, `nav`, `preview`, `view`, `messages`, `status_line`, `banner`, `kept_banner`, `match_menu`, `pending_diffuse`. Fns: `select_item`, `select_set`, `select_target`, `select_job`, `expand`, `collapse`, `set_preview_on`, `follow_preview`, `pick_card_picture`, `decide`, `decide_and_advance`, `accept_all_suggestions`, `open_presets`, `open_json_editor`, `open_settings_tab`.
- Open, reload, save: `open_folder`, `reload_changed`, `reload_documents`, `save`, `write_project_now`, `save_pending`, `refresh_banner`, `dismiss_kept_banner`, `open_in_explorer`.
- Planning and re-plan: `replan`, `finish_plan` (the settled-plan step that runs the auto-record, encoding-follow, normal-follow and new-set-note passes), `poll`, `poll_until_stale_drop`, `plan_wait`, `plan_behind`, `edit_busy`, `plan_marks`, `items_rev`, `view_key`, `pick_waits`, `plan_bar_text`, `makes_a_row`, `counts_toward_badge`.
- Edits and undo: private `edit(label, FnOnce(&mut ProjectDoc))` (the one funnel for every sdc.toml change: one undo step, then re-plan), `undo`, `redo`, `undo_label`, `redo_label`, `remove_unmatched_keys`, `remove_preset_aliases`.
- Recovery (crash and autosave): `recovery_snapshot`, `recovery_changed`, `apply_recovery`, `undo_crash_restore`, `crash_restore_on_top`; fields `recovery_key`, `crash_restore`, `held_recovery`, `offered_recovery`.
- Export: `export_clicked`, `export_queued`, `export_press`, `export_summary`, `export_root`, `export_rel`, `export_key`, `export_folder_chosen`, `export_without_review`, `finish_export`, `export_finished_text`; the pending JSON finishers (`pending_json`, `pending_cs`, `pending_cm`, `pending_xpmf`, `pending_cs_skin`, `pending_hair`), the Also-export fields (`also_*`), `export_scope`, NIF export queue (`nif_export_queued`, `nif_export_due`, `nif_approvals`). Tests drive it through `run_export`.
- Status and notes: `status_line_counts`, `edit_docs`, `undo_note_left`.

- `src/model/also.rs` - "Also export as" Vanilla and Complex Material ticks and runs (`[export]` in sdc.toml); `also_config`, `also_ticks`, `also_summary`, `also_runs`, `set_also_tick`, `is_pbr_set`.
- `src/model/archives.rs` - Archives view state: one opened Skyrim SE archive tree plus the Create tab draft; `CreateDraft`, `RuleRow`, `WillWrite`, `CreateFailure`, `LeafKind`, `max_size_from_gb`.
- `src/model/auto_flags.rs` - set feature keys that turn on by themselves from member textures (never stored); `auto_flags`, `auto_flags_for`, `resolved`, `SsHint`.
- `src/model/auto_record.rs` - writes what the settled plan decided on its own into sdc.toml (accepted High suggestions, fuzz switch); `AutoNote`, `FuzzNote`, `auto_pick`, `fuzz_recorded_skin`.
- `src/model/borrowed_unused.rs` - warnings for displaced own DDS files no material or PGPatcher entry reads; `borrowed_unused`, `all_set_warnings`.
- `src/model/bottom.rs` - bottom panel state (open, active tab, hidden kinds); `BottomTab`, `BottomPanel`, `show_tab`, `toggle_tab`, `set_kind_hidden`, `collapse_bottom`.
- `src/model/bulk.rs` - multi-selection and bulk edit plan and commands; `MultiSelection`, `BulkState`, `BulkView`, `green_reach`, `selected_items`, `selected_sets`.
- `src/model/checks.rs` - artist checks (`CHK-*` warnings) from engine check stats, gated by `[checks]`; `Check`, `CheckState`, `texture_checks`, `check_warnings`, `scale_outliers`.
- `src/model/cm_json.rs` - PGPatcher complex material JSON (`[sets.cm]`): which members get `<texture>.json`, text, warnings; `CmBlock`, `cm_block`, `set_cm_value`, `CmKind`.
- `src/model/code_text.rs` - UI sentences for warning codes (code text only on hover and Messages log; the table is `engine::codes::Code::sentence`); `code_sentence`, `note_sentence`, `row_class`, `RowClass`, `target_label`.
- `src/model/command/check.rs` - what stops an `sdc export` and what to change for it (Note PX28); `check`, `Checked`.
- `src/model/command/inventory.rs` - every file an export of the settled model would write, as it is on disk; `inspect`, `Inspected`, `ObservedFile`.
- `src/model/command/ready.rs` - what a dry run lists: each file with what the export would make of it, and the PGPatcher entries (Notes PX37 to PX39); `plan`.
- `src/model/command/refusals.rs` - the files a writer knows before the run that it will not write, each with what to change (Note PX32).
- `src/model/command/run.rs` - `sdc export` from its request to its result: the attempts, the run, the exit code and the list of files (Notes PX33 to PX36); `export`.
- `src/model/cs_pbr.rs` - Community Shaders PBR texture sets and material objects: field tables, template library, per-set blocks, scan reads, EDID checks; `Field`, `FieldKind`, `Kind`, `field_label`.
- `src/model/cs_pbr_export.rs` - writes CS runtime JSON (`PBRTextureSets` and `PBRMaterialObjects`) after a clean export; `PendingCs`, `prepare`, `finish_cs_pbr`, `edid_problem`, `refusals`.
- `src/model/cs_skin_json.rs` - CS Advanced Skin `.csskin.json` plan and write; `skin_json_plan`, `SkinMaterial`, `material_text`, `PendingCsSkin`, `CsSkinFile`.
- `src/model/cube_cross.rs` - cubemap as horizontal-cross image for screenshots; `cross_image`, `face_cap`.
- `src/model/encoding_follow.rs` - "encoding follows type": fixes format and tag a sub-type does not allow on the settled plan; `Verdict`, `verdict`.
- `src/model/export.rs` - export report rows and summary; `Row`, `RowState`, `RowKind`, `ExportSummary`, `ExportDetail`, `Finishing`, `NotWrittenRow`.
- `src/model/export_mode.rs` - the model as `sdc export` runs it: no document saved (Note PX19); `ExportMode`, `settled`, `export_finished`, `choices_made`, `take_error`.
- `src/model/export_scope.rs` - export scope (Export set, group, N sets), `write_only`, untouched-file check, orphan reports; `ExportScope`, `export_scope`, `export_sets`, `export_group`.
- `src/model/fields.rs` - pure settings-panel field logic: labels, options, locks, hidden reasons, provenance; `field_views`, `field_lock`, `hides_format`, `texture_encodings`, `format_choices`, `encoding_options`, `weighting_*`, `effort_view`, `cube_views`.
- `src/model/format_rule.rs` - the hard rule for grey maps (BC4 or R8) and allowed formats per sub-type; `allowed`, `best`, `preset_write_ok`, `fix_preset`.
- `src/model/hair_json.rs` - the JSON beside a hair normal for PGPatcher, written from what is on disk; `sidecar_text`, `HairState`, `HairRow`, `PendingHair`.
- `src/model/heatmap.rs` - error heatmap job off the UI thread; `HeatImage`, `HeatKey`, `HeatJob`, `heatmap_frame`, `heatmap_image`.
- `src/model/helpers.rs` - helper panel edits writing `helper.*` selectors of `[files]` entries; `set_base`, `fill_slot`, `fill_channel`, `helper_tails`, `current_fills`.
- `src/model/history.rs` - undo and redo over text snapshots of sdc.toml and sdc-project.toml; `History`, `Command`, `Snapshot`, `Follow`, `push`, `apply_auto`.
- `src/model/input_name.rs` - a set's input name picked from known paths via `[inputs]` aliases; `InputNamePlan`, `input_name_candidates`, `input_name_of`, `set_match_slot`, `pick_match` (a match that names the set, tried on `engine::skeleton::Skeleton::regroup`), `renaming` (sets wait while a rename lands).
- `src/model/inspector.rs` - preset inspector rows (resolved field, origin, diff vs base); `InspectorRow`, `inspector_rows`.
- `src/model/items.rs` - what columns show: texture and set items, status, decisions; `TextureItem`, `SetItem`, `ItemKind`, `ItemStatus`, `Decision`, `Producer`.
- `src/model/json_finish.rs` - shared guarded writer for the four JSON kinds (CS PBR, CM, CS skin, XPMF) and the Also phase gate; `guarded_json_phase_passed`.
- `src/model/known_paths.rs` - texture and mesh paths the mod scan knows, for path pickers; `KnownPaths`, `refresh_known_paths`, `known_textures`, `known_mesh_dirs`, `filter`.
- `src/model/labels.rs` - display names for texture types and schema keys; `type_info`, `type_hover`, `subtype_name`, `slot_type_label`, `set_slot_label`, `effort_choice`.
- `src/model/likely.rs` - up to three likely types for undecided textures with reasons; `likely_types`.
- `src/model/marker.rs` - "Make marker cube" dialog draft and write; `MarkerDraft`, `make_marker`, `open_marker_dialog`, `overwrite_marker`.
- `src/model/meshes.rs` - Meshes view model (per-mod NIF list, PGPatcher-aware badges, slots) read from the modscan store; `NifFilter`, `Banner`, `MeshesDialog`, `shader_type_name`, `slot_name`.
- `src/model/messages.rs` - the one store behind toasts and the Messages log; `Severity`, `Entry`, `Toast`, `ToastAction`, `EntryAction`.
- `src/model/mod.rs` - `AppModel`, the view-model: all GUI state and logic, no egui types; declares every submodule and the shared enums (see model/mod.rs areas below).
- `src/model/nav.rs` - keyboard navigation and command palette search; `Nav`, `Palette`, `Hit`, `palette_hits`, `rank`, `RevealSlot`, `RevealField`.
- `src/model/new_set_note.rs` - note for a type choice that makes a new set card; `new_set_notes_pending`.
- `src/model/normal_follow.rs` - untouched tangent-space normals become `pbr_normal` in PBR sets; `tangent`, `untouched_normal`, `normal_for`.
- `src/model/file_tables.rs` - which `[files]` table each setting reads, writes and resets; `row_tables`, `RowTables`, `file_tables`.
- `src/model/old_names.rs` - the old files this session's exports copied to new names (Note RF); `OldNames`, `OldRow`, `Export` (what an ended export says of its files), `Look` (the worker's read of the disk), `planned` (the plan's paths, made by its worker), `poll_old_names`, `recheck_old_names`.
- `src/model/out_size.rs` - estimated output DDS size from engine size rules; `SizeEst`, `SizeCache`, `estimate_job`, `resized_to`, `file_bytes`, `human`.
- `src/model/pack.rs` - "Pack..." dialog in Files tab: draft, job, result over `vfs::pack`; `PackDraft`, `PackModel`, `PackState`, `PackFailure`.
- `src/model/pack_fills.rs` - per-output packing fills and `_rmaos` or `_rfaos` choice; `set_pack_fill`, `set_packing_recipe`, `clear_packing_recipe`, `set_channel_helper`, `channel_roles`.
- `src/model/panel_groups.rs` - texture panel collapsible groups, field-to-group map, open state in gui.toml; `PanelGroup`, `panel_group`, `panel_views`, `GroupSummary`.
- `src/model/pbr_export.rs` - PBR export checks that block or ask, and JSON entries; `ExportIssue`, `json_entries`, `written_json_entries`, `exports_json`, `file_name_problem`.
- `src/model/pbr_follow.rs` - PBR members follow the diffuse (`pbr_albedo` or `skin_albedo`); `tag_as_grass`.
- `src/model/picker.rs` - all file pickers off the UI thread, one at a time; `Picker`, `PickerKind`, `PickerPurpose`, `PickerSpec`, `Picked`.
- `src/model/presets.rs` - preset creator (user presets folder, category rows, rows, branches, filter fallback); `category_title`, `CategoryRow`, `group_of`, `family_of`, `layout`, `suffixes_of`, `Row`, `Branch`.
- `src/model/preview.rs` - preview state machine for the expanded texture (requests, timing via `tick`, wanted results); `PreviewModel`, `SourceState`, `EncodedState`, `PreviewOut`.
- `src/model/readout.rs` - pixel readout under the cursor from CPU images; `PixelReadout`, `texel_readout`, `normal_readout`, `compare_sides`, `preview_texel`.
- `src/model/reencode.rs` - re-encoding a DDS input (the `reencode` selector); `set_reencode`, `reencode_on`, `reencode_blocker`.
- `src/model/recent.rs` - which Recent folders are gone, looked for off-thread, and the click that opens one; `RecentFolders`, `open_recent`, `remove_recent`; the same looks for the recent archives, `drop_gone_archives`.
- `src/model/rename.rs` - rename dialog model (Inputs aliases, Outputs base names); `RenameDialog`, `RenameMode`, `RenamePlan`, `Recipe`, `can_apply`.
- `src/model/review.rs` - Review tab: the pre-export gate (blockers, header answers, JSON kinds, disk state); `Review`, `HeaderAnswer`, `JsonKind`, `DiskState`, `disk_state`, `row_state`.
- `src/model/sections.rs` - delete sections (`[[pgp_sections]]`, PGPatcher entries without a set); `add_section`, `remove_section`, `delete_hits`, `TexMatch`.
- `src/model/set_groups.rs` - set groups (`[[groups]]` in sdc-project.toml); `SetGroup`, `GroupTarget`, `move_to_group`, `rename_group`, `ungroup`, `select_group`.
- `src/model/set_json_copy.rs` - copy JSON material settings from one set to others; `JsonRow`, `JsonClip`, `json_rows`, `json_skip`.
- `src/model/set_preview.rs` - live 3D set preview of the selected set on a patched game mesh (pgpsim); `PreviewMode`, `Source`, `source_of`, `variant_of`, `signature`.
- `src/model/sets.rs` - the user's texture sets: views for Sets column and editor, slot kinds, shared-slot ownership, engine inputs (`set_edits`, `output_paths`), drop rules; `SlotKind`, `slot_number`, `game_slot`.
- `src/model/sets_filter.rs` - Sets column search, filter pills, shader filter (hide only); `SetsFilter`, `SetCounts`, `visible_sets`, `set_counts`.
- `src/model/shared_alpha.rs` - normal shared into other-shader sets keeps alpha rule; `keep_alpha`, `keep_alpha_shown`.
- `src/model/looks.rs` - looks on threads of their own (Note ST1): `FolderLooks` (the export folder as drawing reads it), `check_sources_on_focus`, `sources_landed`.
- `src/model/shell.rs` - Explorer requests and export folder state; `ShellRequest`, `spawn`, `take_shell`, `export_folder_state`, `open_export_folder`.
- `src/model/skin.rs` - Advanced skin card fields (CS SkinProfile) per set; `SkinField`, `skin_field`, `skin_values`, `set_skin_value`, `bad_skin_values`.
- `src/model/target_mod.rs` - the target mod folder (read-only: plugins, mesh textures, files); `TargetMod`, `read`, `set_target_mod`, `target_picked`, `overlaps`.
- `src/model/texture_view.rs` - Textures column filters, sort, tile size, cached list; `Filter`, `SetFilter`, `SortKey`.
- `src/model/slot_paths.rs` - the file of the project a wrong slot path means: `path_hints` (Note RG6), and what is on disk at that path: `SlotLook`, `poll_slot_look` (Note RL5).
- `src/model/txst_map.rs` - what each `slotN` path names (`link_slots`, `follow`: Note RG), and a set mapped to a TXST record: outputs written at record paths, slots; `record_paths`, `record_entries`, `record_slot`, `pick_hits`, `defining_plugin`.
- `src/model/used_by.rs` - "Used by N meshes" list read on a worker; `UsedBy`, `UsedByState`, `MeshUser`, `read_users`.
- `src/model/view.rs` - pure preview maths (pan, zoom, uv, channel, exposure); `ViewState`, `Channel`, `uv_at`, `texel_at`, `exposure_factor`.
- `src/model/viewport3d.rs` - 3D viewport of the Meshes view (CS Lighting.hlsl via `render3d`); `V3State`, `MeshSpec`, `SkinEntry`, `Content`, `Frame`, `FileSource`.
- `src/model/xpmf_json.rs` - XPMF profile JSON per set (`[sets.xpmf]`); `profile`, `card_values`, `file_name`, `preview_profile`, `skipped_edids`.

### src/model/meshes/

- `src/model/meshes/edit_doc.rs` - the NIF edit document (op list stored as TOML next to the source and export); `EditDoc`, `DocOp`, `OpStatus`, `SourceId`, `ExportRec`.
- `src/model/meshes/export.rs` - NIF export outcomes, MO2 placement check, per-NIF badges; `Placement`, `placement`, `ExportOutcome`, `GuardChoice`, `DocBadge`, `pending_docs`.
- `src/model/meshes/nif_edit.rs` - NIF edit session: source copy, edit doc, undo stack, patched bytes, live Parsed preview, review rows; `NifEdit`, `NifReviewRow`, `Selection`, `Playing`, `pick_source`.
- `src/model/meshes/pg_entries.rs` - PGPatcher JSON from MO2 mod folders and pgpsim for one shape; `PgFile`, `pg_entries`, `pg_ignore`, `read_pg`, `candidates`, `crash_lines`.
- `src/model/meshes/skin_preview.rs` - Advanced Skin card (preview-only RFAOS and wetness picks); `SkinMap`, `SkinPick`, `has_skin_card`, `set_skin_map`, `set_skin_wet`.
- `src/model/meshes/txst_preview.rs` - shape card's Texture set dropdown (TXST and ARMA skin previews); `TxstChoice`, `txst_choices`, `txst_pick`, `set_txst`.
- `src/model/meshes/worklist.rs` - open NIF edit's warnings and blockers as Problems rows; `NifProblem`, `NifLevel`, `NifTab`.

### src/ui/

Frame layout of `ui/mod.rs`. Paths below are relative to `src/`.

Entry: `draw` / `draw_with` / `draw_with_scan` (tests use `draw`; the app calls `draw_with_scan` for the Textures view). Order, top to bottom:

1. `actions::keys` (key handling before any widget sees keys).
2. `header::draw` (top row: Open, Undo/Redo, MO2, Preset, Tools, view tabs, Settings, Export to / Save / Export, status line, banner).
3. `new_project_line` (top panel "new-project-line"), then `scan_feedback` (top panel "textures-scan", the mod-scan row; body is `meshes::scan_row`).
4. `record_centre_rect`, then `bottom::draw` (full-width bottom panel with tabs Problems / Review / Messages / Files; drawn BEFORE the columns).
5. Selection-change handling: sets `model.centre_tab` back to Selection; asks whether a mesh shows (`set_preview::mesh_shown`), and again after the columns.
6. If a folder is open (`model.root`): left panel `columns::textures` (Textures column), then `sets_column::draw` (Sets column), then the CentralPanel via `centre`. With no folder: `start_screen` (big Open folder, recents, drop hint) via `centre`.
7. `centre` (private): `centre_tabs::strip`, then by front tab: `presets::view` | `json_editor::view` | `settings_tab::view` | Selection content: `preview::draw` (a texture's picture), `bulk_panel::draw` (2+ selected), `set_preview::draw` (a set on its mesh) or `set_editor::draw` (its slot rows), `settings_panel::draw(..Surface::Centre)` (single texture), else a hint.
8. Modals, last: `slot_commands::draw`, `dialogs::draw` (which routes to rename, marker, about, pack dialogs), the 3D settings window (`set_preview::settings_window`), the Explorer-drop handling.
9. Outside mod.rs, app.rs calls `ui::messages::draw` (toasts, bottom right) every frame, `ui::meshes::show` for the Meshes view and `ui::archives::show` for the Archives view (both under the shared `header::draw` and `bottom::draw`).

Other mod.rs helpers: `centre_over_meshes` (docked Presets/JSON/Settings tool in the Meshes view), `no_project_banner`, `after_commit` / `commit_click` (blur a focused text field, then run Save/Export), `accent_fill` / `accent_height` / `accent_focus_ring` (accent button), `name_input` (AccessKit name for a widget), `centre_floor`, `set_editor_shown`, `drop_blocked`.

- `src/ui/about.rs` - "About Tessalith" modal dialog (copyright, licences, source link); `about`, `current`, `draw`, `draw_with`.
- `src/ui/actions.rs` - action list behind the F1 shortcut sheet, Ctrl+K command palette and key handling; `actions`, `action`, `keys_text`, `run`, `keys`, `draw`.
- `src/ui/also_tab.rs` - set editor "Also export" tab (Skip tick, Also export as ticks, legacy recipe); `body`.
- `src/ui/archives.rs` - the whole Archives view (full centre page: Browse and extract tab, Create tab, extract job rows, status band); `show`, `mark_color`, `progress_text`, `question_keys`.
- `src/ui/bottom.rs` - bottom panel tab strip and body host (Problems, Review, Messages, Files); `draw`, `open_top`.
- `src/ui/bulk_panel.rs` - centre panel when 2+ textures or sets are selected; `draw`.
- `src/ui/centre_tabs.rs` - strip of centre tabs (Selection, Presets, JSON, Settings) with Pop out / Dock, and the text being typed in each window (Note RT1); `strip`, `controls`, `popped`, `end_typing`, `field_elsewhere`.
- `src/ui/cm_card.rs` - set editor card "PGPatcher complex material"; `section`.
- `src/ui/color.rs` - shared colour input (swatch and #RRGGBB box); `color_field`, `parse_hex`, `format_hex`.
- `src/ui/columns.rs` - left Textures column (thumbnail tiles, filters, search, stats) and its strip/collapse; `textures`, `column_stats`, `collapse_arrow`, `strip_button`.
- `src/ui/cs_pbr.rs` - set editor Community Shaders PBR cards (PBR Landscape card, "CS PBR records" panel, PGPatcher box); `section`, `card`, `pgp_panel`.
- `src/ui/cube_section.rs` - cubemap settings rows in a cube's settings panel; `cube_section`.
- `src/ui/dialogs.rs` - all modal dialogs for `model.dialog` plus the shared modal footer/Enter-default machinery; `draw`, `modal_keys`, `footer_dialog`, `dialog`, `dialog_hover`, `footer_order`, `short_name`; private per dialog: `close_unsaved`, `open_unsaved`, `reload_unsaved`, `external_change`, `export_running`, `error`, `copy_settings`, `copy_set_json`, `confirm_reset_all`.
- `src/ui/drawer.rs` - Files tab of the bottom panel (last export report, Open export folder, Not written and Old names sections, Files list); `files_tab`, `not_written_section`, `old_names_section`, `report_text`, `write_report`, `warnings_hover`.
- `src/ui/group.rs` - framed collapsing group with right-aligned header value (Marmoset style); `group`, `group_with`, `group_closed_value`, `collapsing_group`, `header_name`.
- `src/ui/header.rs` - top header row (menus, Undo/Redo, Preset combo, view tabs, Settings, Export to / Save / Export buttons, status line); `draw`, `window_title`, `overflow`, `export_hover`, `undo_button`, `view_tab`, `set_meshes_view`, `set_archives_view`, `archives_view_active`, `meshes_view_active`.
- `src/ui/helper_panel.rs` - helper texture's panel in the centre (role, channels, invert); `draw`; `combo` is the exact-width combo the set editor and the Sets column's shader pick use too.
- `src/ui/input_name.rs` - the set header's input-name box with Tab completion and path list, the Match menu and +; `scans`, `edit_id`, `picker`, `add_match`.
- `src/ui/match_row.rs` - the Match row under the name box: each slot PGPatcher matches on, with path box, ▾ and ×; `draw`.
- `src/ui/inspector_section.rs` - texture panel's folded "Where these settings come from" section (preset inspector); no pub fns, called by the texture panel.
- `src/ui/json_editor.rs` - TruePBR JSON editor, a centre tab or popped-out window; `view`, `cache_builds`.
- `src/ui/marker_dialog.rs` - "Make marker cube" dialog; `draw`.
- `src/ui/meshes.rs` - Meshes view page: mesh list left, shapes of the selected NIF, scan row, MO2 button; `show`, `scan_row`, `scan_controls`, `scan_dialogs`, `mo2_button`, `undo_target`, `request_undo`.
- `src/ui/messages.rs` - toasts (bottom right) and the Messages bottom tab; `draw`, `draw_at`, `tab`, `button_text`.
- `src/ui/mod.rs` - frame entry and layout (see Frame layout of ui/mod.rs). Also the hover and name helpers: `name_input`, `disabled_reason` (sets the AccessKit description, NX8), `off_hover`, `off_or_tip` (the reason on a disabled hover, no description) and `text_width`.
- `src/ui/motion.rs` - reduced-motion switch (OS setting read once); `reduced`, `install`, `force_reduced`.
- `src/ui/number_input.rs` - number widgets that commit once per gesture (set editor fill value, cube, Review, Settings); `take`, `typed`, `arrow`, `arrow_held`.
- `src/ui/pack_dialog.rs` - "Pack textures into BSAs" dialog and its close question; `draw`, `close_question`.
- `src/ui/panel_ids.rs` - single constructor point for every egui panel and its id/rect/resize handle; `left`, `right`, `top`, `bottom`, `panel_id`, `panel_rect`, `resize_id`, `chosen_width_id`, `bottom_at`, `restore_size`.
- `src/ui/path_picker.rs` - searchable known-paths list inside a menu or popup; `list`, `menu`, `cached`.
- `src/ui/pgp_fields.rs` - PGPatcher (TruePBR) main groups and "Advanced TruePBR settings" controls in the set editor; `panel`, `context_builds`.
- `src/ui/presets.rs` - Preset creator, a centre tab or popped-out window; `view`, `value_of`, `field_options`.
- `src/ui/preview.rs` - expanded texture preview: toolbar, linked source/encoded viewports, readouts, compact settings strip; `draw`, `picture_rects`.
- `src/ui/problems.rs` - Problems bottom tab (one row per problem with its fix button); `tab`, `status_of`, `row_id`, `focus_row`, `forget_focus`.
- `src/ui/rename_dialog.rs` - bulk rename dialog; `draw`.
- `src/ui/review.rs` - Review bottom tab (blockers and undecided side by side, what export writes, Export button); `tab`, `apply`, `undecided_row`, `fix_buttons`, `also_cm_lines`.
- `src/ui/row_reveal.rs` - outline flash on the slot row a "Go to" lands on; `reveal_alpha`, `revealed`.
- `src/ui/set_editor.rs` - set editor in the centre (name box, slot rows, Material / Also export tabs and groups); `draw`, `show_also_tab`, `front_cut`.
- `src/ui/set_preview.rs` - set 3D view in the centre plus its settings window and the Preview button; `draw`, `mesh_shown`, `preview_button`, `beside_button`, `settings_window`, `settings_button`, `settings_toggle`, `member_text`.
- `src/ui/sets_column.rs` - middle Sets column (set pills, badges, drag and drop, reorder, context menu); `draw`, `pending_modal`, `pill_hover`, `chips_per_row`, `name_prompt` (the Rename and group-name dialog; answers `NameAnswer`).
- `src/ui/settings_panel.rs` - centre panel of one texture: decision cards, then settings groups (Format, Mipmaps, filter, alpha, etc.), used-by, size line; `draw` (with `Surface::Centre` or `Strip`), `field_row`, `group_section`, `commit_slider`, `subtype_label`, `alpha_question`, `alpha_choice`, `alpha_options`, `problem_lines`.
- `src/ui/settings_tab.rs` - Settings centre tab ("This project" then "App settings"); `view`.
- `src/ui/skin_card.rs` - set editor Advanced skin card (CS SkinProfile); `card`.
- `src/ui/slot_commands.rs` - Slot commands dialog; `draw`, `run`.
- `src/ui/status.rs` - status colours and dots (red/amber/green); `dot`, `label`, `weak`, `shared_stroke`, `code_hover`.
- `src/ui/thumbs.rs` - thumbnail texture cache; `get`, `paint` (the thumbnail fitted into a rect, or a grey block), `sweep`, `evict`.
- `src/ui/type_picker.rs` - sub-type picker popup (Problems "Set type..." and texture panel Sub-type); `show`.
- `src/ui/viewport3d.rs` - shared 3D frame for Meshes and set preview (orbit input, toolbar, warnings, details); `show`, `toolbar`, `warnings`, `details`, `clock_controls`.
- `src/ui/xpmf.rs` - set editor XPMF profile card (Landscape sets); `card`.

### src/ui/meshes/

- `src/ui/meshes/curve.rs` - curve graph in the edit panel's Controllers tab (keys, tangent handles, clock cursor); private drawing fns.
- `src/ui/meshes/edit_ctrl.rs` - edit panel Controllers tab (controller scalars, key table, add/remove).
- `src/ui/meshes/edit_extra.rs` - edit panel Extra data tab.
- `src/ui/meshes/edit_fields.rs` - edit panel Shader and Alpha tabs (shape fields; edits gathered as `Act`).
- `src/ui/meshes/edit_panel.rs` - right-hand NIF edit panel (Solo, pending edits, export status, Review... button, tab host); `panel`, `layout_rects`, `writes_builds`, `draft_text_builds`.
- `src/ui/meshes/skin_preview.rs` - Advanced Skin card under FaceGen shapes (RFAOS/wet picks, 3D preview only); `body`.
- `src/ui/meshes/txst_preview.rs` - shape card's "Texture set" row (TXST preview in 3D); `row`.

### src/settings/

- `src/settings/layout.rs` - the `[layout]` table of gui.toml, each field read on its own. `LayoutSettings`, `WindowSettings`, `LookSettings`, `WIDTH_IDS`, `FILTER_NAMES`, `SETS_FILTER_NAMES`, `HIDE_HELPERS`, `DETAILS_NAMES`, `sanitize`.

### src/render/

- `src/render/mod.rs` - GPU preview renderer in egui_wgpu callback resources. `PreviewRenderer` (`new`, `supports_bc`, `max_dim`, `has`, `clear`, `set_source`), `Slot`, `Params` (+ `with_display`), `UploadPath`, `DISPLAY_CODES/TONE_MAP/TONE_MAP_ENCODED`, and `paint` (adds the paint callback).
- `src/render/preview.wgsl` - the one preview pass: `vs_main`, `fs_main`; params for uv offset/scale, mip, channel isolation, alpha mask over a checkerboard, sRGB/UNORM view, HDR tone map with exposure, BC4/BC5 kinds, 3x3 tiling.
- `src/render/upload.rs` - pure format, layout and upload helpers testable without a GPU: `wgpu_format`, `block_layout`, `can_upload_bc`, `to_rgba16f`, `srgb_codes_rgba16f`.

### src/pgp/ (PGPatcher TruePBR JSON, no egui types)

- `src/pgp/alpha.rs` - NiAlphaProperty flag bits: `AlphaFlags` (`from_raw`, `raw`), `BLEND_MODES`, `TEST_FUNCS`, `DEFAULT_FLAGS`, `DEFAULT_THRESH`.
- `src/pgp/mod.rs` - module list.
- `src/pgp/prefix.rs` - slot matches and the output prefix PGPatcher derives: `derive_match_diffuse`, `active_matches`, `stored_match`, `stored_set_match`, `match_toggle`, `slot_match_path`, `check_*` path validators, `PrefixError`.
- `src/pgp/project_schema.rs` - the known keys of `sdc-project.toml`, what each takes, and the schema made from them: `keys`, `find`, `ProjectKey` (`accepts`, `stops`), `ValueKind`, `schema`.
- `src/pgp/schema.rs` - vendored `pbr.schema.json` (`SCHEMA_JSON`), key table in schema order, `REMOVED`, `NOT_EXPOSED`, `KeyKind`, `NumRange`, `Group`, `DragSpec`.
- `src/pgp/settings.rs` - a set's JSON settings by key path: `Settings` map, glint/fuzz/PBR defaults, mesh fallback (`is_mesh`, `mesh_fallback`), `number_default`, `rgb_default`, feature exclusion.
- `src/pgp/validate.rs` - draft-07 subset validator over vendored schemas: `validate`, `validate_cm`, `validate_xpmf`, schema consts (`CM_SCHEMA_JSON`, `XPMF_SCHEMA_JSON`), `KEYWORDS`.
- `src/pgp/writer.rs` - ordered JSON tree and document: `Node`, `EntryInput`, `entry_node`, `document`, `to_text`, `live`, `FIXED_FLAGS`, `FIXED_NUMBERS`.

## Tests (tests/)


#### Shared helpers
- support/mod.rs - fixtures and kittest helpers used by nearly every file (`use crate::support;` in an `it` module, `mod support;` only in a standalone `[[test]]` binary, Note PF1). Project builders: `mod_folder`, `project_with`, `ready_project`, `opened`, `opened_chosen_decided`, `pbr_opened`, `pbr_ready`, `cs_opened_chosen`, `many_sets`, `no_albedo_pair*`, `auto_project`, `pbr_wall`, `dds_pbr_sets`. Image writers: `png16`, `png16_alpha`, `colour`, `flat`, `half_alpha`, `bc1_dds`, `png_4x4`. Model drivers: `set_type`, `decide_all`, `export_through`, `choose_export`, `check_close`, `wait_picker`, `recording_picker`, `accept_drop`. Export audit: `tree_hashes`, `write_snapshot`, `PendingRemovals`, `RemovalCredits`, `compare_listing`, `listing_violations`. Kittest queries: `widget`, `shown_containing`, `shapes`, `painted_in`, `painted_cut`, `painted_elided`, `filled_rects`, `slot_rect`, `panel`, `windows`, `header_*`, `instant_tips`.
- support/projects.rs - projects with one kind of JSON or an Also export: `cs_pbr`, `cm`, `cs_skin`, `xpmf`, `hair`, `also`.
- support/exes.rs - `stage_exes`: `sdc.exe` and `tessalith.exe` as one build made them; `Started`: a run of `sdc.exe` to stop, in a job that ends with the test.
- support/app_data_guard.rs - captures the app-data and local-app-data `sdc` folders before any redirect and checks that no tool path touches them (included by replan_timing, doc_shots and others).
- app_harness/mod.rs - kittest harness around the real `SdcApp`: `harness`, `plain_harness`, `plain_app_harness`, `restored_harness`, `plain_harness_no_mo2`, `demo` (generated demo project), `settle`, `quiet`, `rect_of`, `logic_only`, `redirect_app_data`, `adapter_name`.
- doc_shots/{manifest,scenarios,compare}.rs - shots.toml manifest, one scenario fn per documentation screenshot, pixel compare.
- data/skyrim_shaped_pin.json - pinned data.

#### Groups (files are tests/<name>.rs unless noted)
- Crash, recovery, device loss: crash_recovery (panic hook writes `.recovery`), fonts_crash_hook (caught font panic is not a crash), device_lost (lost-device restart path), recovery (a `.recovery` file restores on next open), edges (source changed on disk, worker panic, no GPU), unusable_project (an `sdc.toml` the engine can't use: no plan, no save, Undo), skipped_settings (a setting that needs a choice holds every export; its rows), app_no_local_store.
- Export, save, reports: export, command_check, command_run, headless (starts the exe), export_drawer, export_folder, export_layout, export_mode, export_parity (the built `sdc.exe` against the window's Export, byte by byte), export_shell, export_stops (the built `sdc.exe` cancelled, killed and its console closed), export_undecided, partial_export, also_export, not_written, old_names, overwrite_early, file_outcomes, report_save, history, generated_sidecar, m3b_flow (build sets, block, fix, export twice), review, review_tab, review_nif_answer, pbr_export, cs_pbr_export, xpmf_export, project, project_clean, project_schema, sets_doc, settings, window_layout.
- Sets (model and editor): sets_model, sets_filter, set_cards, set_drag, set_order, set_groups, set_groups_ui, set_cleanup, set_editor_ui, set_editor_width, side_columns, set_panel, preview_button, set_json_copy, set_preview_{layout,model,ui,mato,xpmf}, slot_{alpha,file_drop,follow,links,lock,menu,menu_ui,size}, no_set, fill_from_names, wet_assign, txst_map, view_cache, pbr_folder, pbr_members, packed_tables, packing_fills, helper_{panel,picker,share}, helpers_list.
- Pickers, formats, encoding: picker (off-thread file pickers), type_picker, type_words, encoding_follows_type, grey_format, bc1_weighting, bc7_weighting, bc3_as_bc1, bc6h_colour_{gui,render}, pbr_bc5_pickers, effort_search, rdo_setting, channel_guard, resize_field, bake_limit, normal_alpha, msn_source, subtype_hints, unknown_suffix, subsurface_mode, parallax, reencode_toggle, texture_groups, textures_filter, tiles, texture_panel_layout, column_stats, column_widths, dds_thumbs, cube_preview, cubemap_gui, cubemap_keys_removed, out_size.
- Bulk, copy, rename: bulk_apply, bulk_plan, bulk_selection, bulk_sets, bulk_ui, rename, rename_outputs_scope, rename_scale, rename_slots, output_names, input_name_edit, set_moves, backlog_b4_input_name, auto_accept, auto_flags, fast_replan, plan_progress, open_cancel, open_in_textures, model.
- Archives: archives_view (Browse page on vfs fixtures), pack_dialog (Pack dialog and job), plus ui_proof/archives.rs.
- Meshes and NIF: meshes_view, meshes_header, meshes_skin_preview, meshes_txst_preview, viewport3d, nif_edit (crafted BSA path must not escape the edit mod), heel_height, used_by_meshes, known_paths_txst, mo2_button, view_menu.
- PGPatcher and shaders (JSON, CS, XPMF): pgp, pgp_drag, pgp_lock, json_errors, json_pending, match_row, match_mode_undo, alpha_prop, cm_json, complex_grass, cs_pbr, cs_pbr_ui, cs_skin_json, hair_json, skin_card, coat_card, truepbr_cards, on_defaults, pbr_landscape, landscape_slots, fuzz_follow, shader_diffuse, xpmf_card, xpmf_json, detail_tails, generate_removed.
- Presets: presets_branches, presets_creator, presets_window, inspector_section, centre_tabs (Presets and JSON editor as tabs).
- Problems, checks, text rules: problems, problems_accept, problems_notes, problems_rows, by_hand_rows, checks, checks_corpus (owner data), ack_offer, no_codes, vocabulary, labels, messages, shown_text, audit_gui_data, no_rnm_ui, tessalith.
- Preview and rendering: render (shader compile on a real adapter, skips without), preview_model, preview_readout, overlay, view (zoom/pan state), heatmap_job, backlog_b4_preview.
- kittest UI and layout: ui_smoke, accessible_names, contrast, accepted_037, look_036, egui_gotchas (bare egui behaviour), header_layout, bottom_panel, popups, scroll_bars, keyboard, dialog_keys, settings_tab, start_shell, app_shell.
- UI driver and proof: ui_drive/ (headless JSON-lines step driver: main, steps, frame, fixtures, oracles, state, checks, owned), ui_drive_owned (driver only deletes what it wrote), ui_proof.rs + ui_proof/ (driver self-tests; whole-app walk at three sizes in invariants.rs over screens.rs entries; Sets column goals in sets_column*.rs; archives.rs), doc_shots.rs (documentation screenshots; GPU render in `render_doc_shots`).
- Allocation and perf budgets: alloc_frame (allocation calls for one settled frame, global allocator), replan_timing (`#[ignore]`, owner data, edit settle time), checks_corpus, rename_scale (plan once per change, time grows with selection).
- Meta: it/main.rs (module list), it/return_scan.rs.

## Cargo targets and build.rs

- [lib] `sdc_gui` (src/lib.rs); [[bin]] `tessalith` (src/main.rs).
- `autotests = false`: only listed targets build (Note HU1).
- [[test]] `it` (tests/it/main.rs) - one binary that includes almost every tests/*.rs as a module (`#[path]`), so tests are named `<file>::<test>`; `it/return_scan.rs` is its own source scan (every early `return` in a test says why); `every_test_file_is_built` fails if a file is in neither `it` nor a [[test]].
- Own-process [[test]] targets (process-wide state): `app_no_local_store`, `doc_shots`, `meshes_header`, `app_shell`, `nif_edit`, `replan_timing`, `ui_proof` (these seven redirect %APPDATA% or %LOCALAPPDATA% to a temp dir); `crash_recovery` and `fonts_crash_hook` (install the panic hook); `device_lost` (sets the sticky device-lost flag); `fonts_env` (sets SDC_FONT); `alloc_frame` (global allocator); `ui_drive` (tests/ui_drive/main.rs, `harness = false`, a custom-main headless driver).
- Feature `test-hooks` forwards seams of render3d, modscan, engine (including the encoders-sys AVX2 cap) and vfs fault-inject; the self dev-dependency turns it on for tests.
- build.rs - on Windows compiles icon and version resources with rc.exe (found via `RC` or the Windows Kits folder; missing rc.exe only warns), and reads `SDC_RELEASE_TAG` (validated characters) for the About box link.
