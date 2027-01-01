# GUI crate map (crates/gui)

Navigation map of the `sdc-gui` crate for developers and coding agents. The crate builds the lib `sdc_gui` and the bin `tessalith` (the app, named Tessalith; package, CLI and disk names stay `sdc`). `lib.rs` states the split: `model` holds all state and logic with no egui types, `ui` only draws it, `render` owns the GPU preview, `worker` runs engine calls off the UI thread.

How to use it: go from a feature (a panel, a button, a rule) to its file in "Where to find", then read the `//!` head of that file and of its neighbours. Paths are relative to `crates/gui`. Names, not line numbers, are given so the map stays true as files change; grep the name. A new file needs a `//!` head, and a line here only when it owns a feature someone would look for.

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
- `src/model/sets.rs` handles set slots, ownership and engine inputs. For shader groups, use `active_entries` to read settings and `skyrim_active` to guard edits (Note XG10). `set_groups.rs` handles set groups and `sets_filter.rs` handles filters.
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
- Physics of hair and cloth (feature `physics`, Note QF): `src/ui/meshes/physics.rs` `panel`, `src/model/meshes/physics.rs`, files found by `src/nif_cmd/worn.rs` (tests `physics`).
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
