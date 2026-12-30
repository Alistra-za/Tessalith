export const meta = {
  name: 'trace-debug',
  description: 'Systematic trace debugging: per-section tracers find bugs, each finding gets its own skeptical reviewer, confirmed ones become fix briefs',
  whenToUse: 'Whole-repo or multi-crate bug hunt in Tessalith. Section IDs are the ones in SECTIONS; a `sections` list saved against a revision before 96e141c50 names other code. Args (all optional): {date: "YYYY-MM-DD", repo: "<checkout path>", sections: ["E1",...], rounds: 1, maxReviews: 80, minorBriefs: false, out: "<report dir>", target: "<cargo build dir>"}',
  phases: [
    { title: 'Scout', detail: 'map every crates/*/src file to a section; flag unassigned files' },
    { title: 'Trace', detail: 'one tracer per section, entry point to sink' },
    { title: 'Review', detail: 'one skeptical reviewer per finding, defaults to refuted', model: 'claude-sonnet-5-5' },
    { title: 'Handoff', detail: 'fix brief per confirmed bug, then one report file' },
  ],
}

// Sections are sized for one agent's context: about 6-8k lines of source each (~10 tokens per line of Rust),
// leaving room for grep output, neighbours' signatures, tests and the agent's own reasoning. Tests are grepped,
// never read wholesale. Sizes are line counts on main 7b01082a5 (2026-12-07); the Scout
// re-checks coverage. A `single` section is one file over the budget that cannot be split. quality-audit.js carries
// the same table: change both together.
const SECTIONS = [
  { id: 'E1', name: 'Engine: batch API and planning', lines: 7200,
    paths: ['crates/engine/src/api.rs', 'crates/engine/src/api/request.rs', 'crates/engine/src/api/plan.rs',
      'crates/engine/src/api/error.rs', 'crates/engine/src/api/settings.rs', 'crates/engine/src/api/budget.rs',
      'crates/engine/src/api/grouping.rs', 'crates/engine/src/api/prepare.rs', 'crates/engine/src/api/plan_sets.rs',
      'crates/engine/src/api/planning.rs'],
    entry: 'BatchRequest -> preflight -> batch preparation -> per-set planning; cancellation, memory budget and admission (admit_all)' },
  { id: 'E9', name: 'Engine: batch execution, output ownership and currency', lines: 6000,
    paths: ['crates/engine/src/api/run.rs', 'crates/engine/src/api/current.rs', 'crates/engine/src/api/run/',
      'crates/engine/src/api/current/'],
    entry: 'plan -> run -> events; overwrite claims, if-changed, preview verdicts, encode age, quality ranks and cleanup' },
  { id: 'E2', name: 'Engine: discovery, grouping, manifest, events, artist checks, codes, schemas, migration', lines: 7600,
    paths: ['crates/engine/src/lib.rs', 'discover.rs', 'group.rs', 'sets.rs', 'manifest.rs', 'events.rs', 'reports.rs', 'checks.rs', 'ev_scope.rs', 'profile.rs',
      'codes.rs', 'schemas.rs', 'migrate.rs'],
    entry: 'discovery of inputs, set grouping, manifest load/append/compaction, per-image artist-check statistics, warning codes, schema generation, config migration' },
  { id: 'E3', name: 'Engine: policy, config, presets, overrides, suggestions', lines: 7500,
    paths: ['crates/engine/src/policy.rs', 'overrides.rs', 'presets.rs', 'config.rs', 'suggest.rs'],
    entry: 'profile resolution for one file: preset chain -> config -> rules -> [files] -> --set; sub-type suggestion' },
  { id: 'E4', name: 'Engine: pixel pipeline and texcore loaders (load, ops, resize, coverage)', lines: 6900, hot: true,
    paths: ['crates/engine/src/pipeline.rs', 'ops.rs', 'dilate.rs', 'resize.rs', 'coverage.rs', 'quantize.rs', 'sysmem.rs', 'crates/texcore/src/load.rs',
      'decode.rs', 'psd.rs', 'image.rs', 'transfer.rs', 'lib.rs'],
    entry: 'one job: load a source (PNG/PSD/EXR/DDS) -> preprocess ops -> resize -> coverage preservation -> quantize; sRGB and game-gamma curves; pixel buffer sizes and the system-memory query' },
  { id: 'E5', name: 'Engine: mips, filters, cubemaps (engine and texcore)', lines: 6500, hot: true,
    paths: ['crates/engine/src/mips.rs', 'filter.rs', 'crates/engine/src/cube/', 'crates/texcore/src/cube/'],
    entry: 'mip chain and its filters (Kaiser and the others); cube layouts, latlong sampling, RGBE, filtering -> six-face DDS and the cube marker' },
  { id: 'E6', name: 'Engine: encode, DDS write, validation, publish', lines: 7700, hot: true,
    paths: ['crates/engine/src/encode.rs', 'crates/engine/src/encode/', 'crates/engine/src/analyse.rs', 'crates/engine/src/validate/', 'crates/texcore/src/dds.rs',
      'crates/engine/src/publish.rs'],
    entry: 'mip chain -> BCn/encoder choice (A1 weights) -> fixups -> DDS header -> engine::publish (observe, claim, no-clobber or owned replace, remove_if, rename_noclobber); validation of written files' },
  { id: 'E7', name: 'Engine: shaders, packing, helper fills, bake, grass', lines: 7900,
    paths: ['crates/engine/src/shader.rs', 'grass.rs', 'crates/engine/src/pack/', 'crates/engine/src/helper/', 'crates/engine/src/bake/'],
    entry: 'set shader pick (explicit/auto rules/mesh votes) -> member re-typing -> helper roles and fills -> pack recipes (_rmaos/_rfaos/_m/_orm) -> bakes -> complex grass stacking' },
  { id: 'E8', name: 'Engine: derived and extra outputs; session, fast re-plan, analysis cache', lines: 5700, hot: true,
    paths: ['crates/engine/src/derive/', 'crates/engine/src/also/', 'crates/engine/src/session.rs', 'skeleton.rs', 'analysis_store.rs'],
    entry: 'derived outputs (_m, recipes) planned and assembled; Also export\'s PBR, Vanilla and CM phases into sibling roots; a session\'s cached analysis in memory and in the on-disk store (keys, read-back, prune); the fast re-plan that patches the last full plan or falls back to a full plan' },
  { id: 'B1', name: 'Encoders: bcenc BC1 (rgbcx port)', lines: 8600, hot: true,
    paths: ['crates/bcenc/src/bc1/', 'crates/bcenc/src/lib.rs', 'hits.rs', 'path.rs'],
    entry: '4x4 block -> initial endpoints -> fit and refine -> selectors (SSE2/AVX2 paths with one result) -> packed BC1; the order tables' },
  { id: 'B2', name: 'Encoders: bcenc BC4/BC5, BC6H refine (rrefine)', lines: 6200, hot: true,
    paths: ['crates/bcenc/src/bc4.rs', 'crates/bcenc/src/bc4/', 'crates/bcenc/src/coverage_tests.rs', 'crates/rrefine/src/'],
    entry: 'BC4/BC5 block search and bounds; BC6H block refine: metric, guard, search' },
  { id: 'B3', name: 'Encoders: RDO (bcrdo, engine rdo), encoders-sys FFI', lines: 5200, hot: true,
    paths: ['crates/bcrdo/src/', 'crates/engine/src/rdo/', 'crates/encoders-sys/src/'],
    entry: 'RDO level -> cost model (LZ4 entry rule) -> smoothing/prefilter -> guard against quality loss; FFI into the vendored bc7e and ISPC TC objects' },
  { id: 'G1', name: 'GUI core: app shell, worker, project, settings, recovery, undo history, file dialogs', lines: 8100, gui: true,
    paths: ['crates/gui/src/app.rs', 'main.rs', 'lib.rs', 'worker.rs', 'crash_log.rs', 'project.rs', 'settings.rs', 'layout.rs', 'crates/gui/src/settings/',
      'crates/gui/src/model/history.rs', 'shell.rs', 'picker.rs'],
    entry: 'frame loop -> worker results; open folder; edit -> undo/redo -> dirty/rev -> save/reload/crash recovery; ProjectDoc (sdc.toml); gui.toml settings, two-window merge and window layout memory; the file-dialog worker and Explorer requests' },
  { id: 'G2', name: 'GUI model root: AppModel (model/mod.rs, one file)', lines: 8100, gui: true, single: true,
    paths: ['crates/gui/src/model/mod.rs'],
    entry: 'AppModel::poll -> re-plan; selection, view switches and the state every view reads; recovery apply' },
  { id: 'G3', name: 'GUI sets doc, set groups, items, navigation, helpers', lines: 7100, gui: true,
    paths: ['crates/gui/src/sets_doc.rs', 'crates/gui/src/model/set_groups.rs', 'items.rs', 'nav.rs', 'pack_fills.rs', 'helpers.rs', 'set_json_copy.rs',
      'new_set_note.rs', 'crates/gui/src/ui/helper_panel.rs'],
    entry: 'SetsDoc (sdc-project.toml) read/write; set groups; column items; keyboard navigation and palette search; helper roles and pack fills; copying a set\'s JSON' },
  { id: 'G4', name: 'GUI set views: model/sets.rs, shared alpha', lines: 6900, gui: true,
    paths: ['crates/gui/src/model/sets.rs', 'shared_alpha.rs', 'borrowed_unused.rs'],
    entry: 'set views built from the plan + sets doc; a shared normal\'s alpha kept across sets; Tessalith\'s own DDS files that a borrowed texture displaced' },
  { id: 'G5', name: 'GUI exports: PGPatcher JSON, CS PBR records, complex material, XPMF, CS skin; Files drawer', lines: 7500, gui: true,
    paths: ['crates/gui/src/model/pbr_export.rs', 'cs_pbr.rs', 'cs_pbr_export.rs', 'cm_json.rs', 'xpmf_json.rs', 'cs_skin_json.rs', 'json_finish.rs', 'export.rs',
      'skin.rs', 'crates/gui/src/ui/drawer.rs'],
    entry: 'Export click -> DDS batch -> JSON blocks (PGPatcher, CS PBRTextureSets/MaterialObjects, _m.json, XPMF profiles, .csskin.json) -> pbr_export::finish for TruePBR, json_finish::finish_guarded for the other four -> hash records -> overwrite guards; the drawer\'s Files tab with the export report' },
  { id: 'G6', name: 'GUI PGPatcher schema and fields, XPMF, CS PBR and card UIs, JSON editor', lines: 6200, gui: true,
    paths: ['crates/gui/src/pgp/', 'crates/gui/src/model/sections.rs', 'crates/gui/src/ui/pgp_fields.rs', 'xpmf.rs', 'cs_pbr.rs', 'cm_card.rs', 'skin_card.rs',
      'json_editor.rs'],
    entry: 'PGPatcher keys, prefixes, schema validation and writer; the field widgets that edit them; PGPatcher delete entries; XPMF and CS PBR panels; the JSON editor' },
  { id: 'G7', name: 'GUI preview: 2D preview, set preview, pixel readouts, GPU upload', lines: 7600, gui: true, hot: true,
    paths: ['crates/gui/src/model/preview.rs', 'set_preview.rs', 'view.rs', 'heatmap.rs', 'readout.rs', 'crates/gui/src/render/', 'crates/gui/src/ui/preview.rs',
      'set_preview.rs'],
    entry: 'select a texture/set -> preview source decode -> GPU upload -> heatmaps; pixel readouts from the preview\'s CPU images' },
  { id: 'G8', name: 'GUI Sets column UI', lines: 6300, gui: true, hot: true,
    paths: ['crates/gui/src/ui/sets_column.rs', 'thumbs.rs', 'crates/gui/src/model/sets_filter.rs'],
    entry: 'drag-and-drop in the Sets column; set filters; thumbnail cache eviction' },
  { id: 'G9', name: 'GUI main window UI: shell, header, columns, actions, centre tabs, fonts, look', lines: 8000, gui: true, hot: true,
    paths: ['crates/gui/src/ui/mod.rs', 'header.rs', 'columns.rs', 'actions.rs', 'centre_tabs.rs', 'path_picker.rs', 'color.rs', 'panel_ids.rs', 'motion.rs',
      'crates/gui/src/model/texture_view.rs', 'crates/gui/src/fonts.rs', 'look.rs'],
    entry: 'keyboard shortcuts and focus guards; modal drop guard; header view tabs and Save; columns, column filtering and panel layout; centre tabs and pop-out windows; the reduced-motion switch; fonts and visuals' },
  { id: 'G10', name: 'GUI texture settings panel, Settings tab, presets, inspector', lines: 8100, gui: true,
    paths: ['crates/gui/src/ui/settings_panel.rs', 'settings_tab.rs', 'presets.rs', 'group.rs', 'inspector_section.rs', 'crates/gui/src/model/presets.rs',
      'panel_groups.rs', 'likely.rs', 'inspector.rs', 'out_size.rs'],
    entry: 'the texture settings panel (its groups, likely types, output size from the engine\'s format and mip rules, the inspector\'s provenance of resolved preset fields); the Settings tab -> gui.toml app preferences; preset creator save/load' },
  { id: 'G11', name: 'GUI review, problems, messages, bottom bar', lines: 8600, gui: true, hot: true,
    paths: ['crates/gui/src/model/review.rs', 'checks.rs', 'messages.rs', 'code_text.rs', 'bottom.rs', 'crates/gui/src/ui/review.rs', 'problems.rs', 'bottom.rs',
      'status.rs', 'messages.rs'],
    entry: 'plan -> Problems/Review rows and the export gate (non-modal review, acknowledgements, write-time checks); the Messages tab; the bottom bar, which hands the Files tab to the drawer (G5)' },
  { id: 'G12', name: 'GUI export scope, Also, target mod, TXST map, cubemaps, dialogs', lines: 4300, gui: true,
    paths: ['crates/gui/src/model/also.rs', 'export_scope.rs', 'target_mod.rs', 'txst_map.rs', 'cube_cross.rs', 'marker.rs', 'crates/gui/src/ui/also_tab.rs',
      'dialogs.rs', 'about.rs', 'cube_section.rs', 'marker_dialog.rs'],
    entry: 'export scope (set, group, N sets) and what a run leaves out; the Also export tab; the target mod and sets mapped to TXST records; dialogs that write documents; the About dialog\'s licence and build-source links; cube section, cross preview and marker cubes' },
  { id: 'G13', name: 'GUI field edits: bulk edit, rename, input names, fields, follow rules', lines: 7600, gui: true,
    paths: ['crates/gui/src/model/bulk.rs', 'rename.rs', 'input_name.rs', 'fields.rs', 'labels.rs', 'auto_flags.rs', 'auto_record.rs', 'encoding_follow.rs',
      'pbr_follow.rs', 'normal_follow.rs', 'reencode.rs', 'format_rule.rs'],
    entry: 'multi-select bulk edits; input/output rename with regex; field edits, their labels and the values that follow them, written to sdc.toml as one undo step; decisions recorded automatically' },
  { id: 'G14', name: 'GUI set editor UI: set editor, bulk panel, rename and input-name dialogs, type picker', lines: 4700, gui: true,
    paths: ['crates/gui/src/ui/set_editor.rs', 'row_reveal.rs', 'bulk_panel.rs', 'rename_dialog.rs', 'input_name.rs', 'slot_commands.rs', 'type_picker.rs',
      'number_input.rs'],
    entry: 'widget -> model edit paths (each control must write exactly one undoable edit); set editor cards and row reveal, slot commands and the type picker' },
  { id: 'G15', name: 'GUI Archives page and Pack dialog', lines: 7300, gui: true,
    paths: ['crates/gui/src/model/archives.rs', 'pack.rs', 'crates/gui/src/ui/archives.rs', 'pack_dialog.rs'],
    entry: 'open a BSA -> table, filter, sort, keyboard -> Extract (scope, destination, Overwrite rows); Create (survey, rules, replace question, loader plugin) -> vfs; Pack dialog' },
  { id: 'S1', name: 'Scan store and its GUI queries: modscan, used-by, known paths', lines: 5500, hot: true,
    paths: ['crates/modscan/src/', 'crates/gui/src/model/used_by.rs', 'known_paths.rs'],
    entry: 'MO2 instance -> modlist/BSAs -> parallel parse -> SQLite store (cache reuse, derived PGPatcher copies, winners) -> GUI queries (used-by, known paths)' },
  { id: 'S2', name: 'GUI Meshes view and 3D viewport model', lines: 7000, gui: true, hot: true,
    paths: ['crates/gui/src/model/meshes.rs', 'viewport3d.rs', 'crates/gui/src/ui/meshes.rs', 'viewport3d.rs'],
    entry: 'Meshes view: mesh votes, alpha, plugin overrides; 3D viewport model -> render thread messages -> device loss handling' },
  { id: 'S3', name: 'NIF editing model: edit document, controllers, export, PG entries', lines: 6300, gui: true,
    paths: ['crates/gui/src/model/meshes/'],
    entry: 'mesh selection -> NIF edit document (fields, extra data, controllers, curves) -> undo -> export to the Textures export folder with orphan cleanup; PGPatcher entries per mesh' },
  { id: 'S4', name: 'NIF editing UI: edit panel, fields, extra data, controllers, curves', lines: 4900, gui: true,
    paths: ['crates/gui/src/ui/meshes/'],
    entry: 'edit panel widgets -> NIF edit document; curve editor; skin and TXST previews' },
  { id: 'R1', name: 'render3d core: scene, device, shader compile', lines: 7300, hot: true,
    paths: ['crates/render3d/src/lib.rs', 'scene.rs', 'device.rs', 'compile.rs', 'pool.rs', 'permutation.rs', 'cbuffer.rs', 'includes.rs', 'source.rs',
      'bundled.rs', 'parse.rs', 'cache.rs', 'builtin.rs'],
    entry: 'NIF bytes -> parse -> scene -> shader permutation compile (background queue) and cache (the bundled CS tree) -> device; device loss' },
  { id: 'R2', name: 'Readers: nif, esp', lines: 8600,
    paths: ['crates/nif/src/', 'crates/esp/src/'],
    entry: 'hostile input files (NIF/ESP from the internet) -> bounded parsers; NIF write-back of edited blocks' },
  { id: 'R3', name: 'render3d draw path and extras: materials, textures, draw, shadows, CS settings, replay, HDRI', lines: 7300, hot: true,
    paths: ['crates/render3d/src/material.rs', 'textures.rs', 'glint_noise.rs', 'mesh.rs', 'draw.rs', 'floor.rs', 'shadow.rs', 'convert.rs', 'cs_settings.rs',
      'replay.rs', 'hdri.rs', 'background.rs', 'composite.rs', 'golden.rs', 'debug.rs'],
    entry: 'material state -> texture upload (BC, mips, cubes, the glint noise map) -> draw, floor and shadows; CS settings profile -> shader defines; frame replay and golden comparison; HDRI backdrop and compositing; debug views' },
  { id: 'R4', name: 'BSA read, extract and pack: vfs, lz4f', lines: 8000,
    paths: ['crates/vfs/src/', 'crates/lz4f/src/'],
    entry: 'hostile BSA archives -> bounded reader -> extract (rules, aliases, publish); pack/create -> archive and plugin publish; LZ4 frames' },
  { id: 'R5', name: 'CLI and PGPatcher sim: cli, pgpsim', lines: 6800,
    paths: ['crates/cli/src/', 'crates/pgpsim/src/'],
    entry: 'CLI verbs -> exit codes and stdout/JSON; PGPatcher simulation (slots, matching, patch)' },
]
// Test-only research harnesses (#[cfg(test)] modules of engine): left out of every section on purpose.
const NOT_TRACED = ['crates/engine/src/mip_compare.rs', 'mip_metrics.rs', 'mip_quality.rs', 'mip_render.rs', 'profile_fixture.rs']
// The Scout reports anything unassigned.

const FINDINGS = {
  type: 'object',
  properties: {
    findings: {
      type: 'array',
      items: {
        type: 'object',
        properties: {
          title: { type: 'string' },
          file: { type: 'string', description: 'repo-relative path' },
          line: { type: 'integer' },
          severity: { type: 'string', enum: ['critical', 'important', 'minor'] },
          trace: { type: 'string', description: 'the path traced: entry -> ... -> the faulty line, with file:line hops' },
          failing_case: { type: 'string', description: 'concrete input/state -> wrong output/crash/data loss' },
          evidence: { type: 'string', description: 'what you read or ran that shows it (quote the condition, name the test you ran)' },
        },
        required: ['title', 'file', 'line', 'severity', 'trace', 'failing_case', 'evidence'],
      },
    },
    covered: { type: 'string', description: 'entry points traced end to end' },
    not_covered: { type: 'string', description: 'what you did not get to, and why' },
  },
  required: ['findings', 'covered', 'not_covered'],
}

const VERDICT = {
  type: 'object',
  properties: {
    refuted: { type: 'boolean' },
    reason: { type: 'string' },
    reproduced: { type: 'boolean', description: 'true only if you ran something that showed the failure' },
    severity: { type: 'string', enum: ['critical', 'important', 'minor'] },
    duplicate_of: { type: 'string', description: 'title of an earlier finding this repeats, if any' },
  },
  required: ['refuted', 'reason', 'reproduced', 'severity'],
}

const BRIEF = {
  type: 'object',
  properties: {
    title: { type: 'string' },
    files: { type: 'array', items: { type: 'string' } },
    red_test: { type: 'string', description: 'the failing test to write first: file, name, what it asserts' },
    fix: { type: 'string', description: 'smallest correct fix, with the shared code to change' },
    risk: { type: 'string' },
    owner: { type: 'string', description: '"main" or "nif-team" (modscan, nif, esp, vfs, render3d, pgpsim)' },
  },
  required: ['title', 'files', 'red_test', 'fix', 'risk', 'owner'],
}

// Skills each agent loads with the Skill tool before starting. Rust CLI Skills (plugin `rust-cli-skills`) are optional:
// loaded only when the Skill tool lists them, so the workflow runs the same without the plugin.
const RUST = n => `rust-cli-skills:rust-${n}`
const SKEPTIC = 'workflow-skeptic'
const SECTION_SKILLS = {
  E1: [RUST('concurrency'), RUST('errors')],                        // batch threads, cancellation
  E2: [RUST('concurrency'), RUST('filesystem'), RUST('errors')],   // manifest lock and compaction
  E4: [RUST('memory'), RUST('errors')],                             // pixel buffers, system-memory query
  E6: [RUST('filesystem'), RUST('errors')],                         // engine::publish
  E8: [RUST('concurrency'), RUST('filesystem')],                    // session caches, the on-disk analysis store
  G15: [RUST('filesystem'), RUST('concurrency')],                   // extract and create workers, destination writes
  S1: [RUST('concurrency'), RUST('filesystem')],                    // SQLite store, parallel scan
  R1: [RUST('memory')],                                             // GPU buffers
  R2: [RUST('io'), RUST('errors')],                                 // hostile NIF/ESP parsers
  R3: [RUST('memory')],                                             // texture uploads
  R4: [RUST('io'), RUST('errors'), RUST('filesystem')],             // hostile BSA reader, extract and pack publish
  R5: [RUST('errors'), RUST('cli-testing')],                        // CLI exit codes and streams
}
// The ponytail skill is not in these lists, since its own hook gives it to every subagent.
const skillLine = (required, optional) =>
  (required.length ? `Before anything else, load these skills with the Skill tool and follow them: ${required.join(', ')}.` : '') +
  (optional.length ? ` Load each of these ONLY if the Skill tool lists it (skip silently if not): ${optional.join(', ')}. Apply them to your section only, not as a reason to widen scope.` : '')

const a = args || {}
const ROUNDS = a.rounds || 1
const pick = a.sections ? SECTIONS.filter(s => a.sections.includes(s.id)) : SECTIONS
const OUT = a.out || '.superpowers/sdd/trace-debug'
// Scripts can't read the clock (Date is unavailable for resume), so pass {date: "YYYY-MM-DD"}.
const DATE = a.date || 'undated'
// The checkout to trace: a repo root or a worktree path. Default: the session's working directory.
const REPO = a.repo || 'the current working directory (the repo root)'
// Fan-out caps: reviewers are high-effort, so bound them; minor findings get no fix brief unless asked.
const MAX_REVIEWS = a.maxReviews || 80
const MINOR_BRIEFS = !!a.minorBriefs
let reviewsStarted = 0
let reviewsSkipped = 0

// One shared build dir for the whole run (cargo serialises on its lock); tracers never build. Pass {target: "<dir>"}
// to build on another drive; a relative path is under the repo.
const TARGET = a.target || 'target/trace-shared'
const BASE = `Read-only: do not edit, commit, push or spawn subagents. Never run \`python -\` heredocs. Never touch %LOCALAPPDATA%\\sdc or the owner's game and mod folders. Work in ${REPO}.`
const RULES_TRACE = `${BASE} Do not run cargo: read, grep and reason. Existing evidence beats a build.`
const RULES = `${BASE} If you must run a test, run one targeted existing test binary with --offline, CARGO_BUILD_JOBS=4, CARGO_TARGET_DIR=${TARGET} (shared; never delete it yourself), \`-- --skip render_ --test-threads=4\` (GPU render_ tests can hang). Capture output to a file; never pipe it through head.`
log(`Planned: 1 scout + ${pick.length * ROUNDS} tracers + up to ${MAX_REVIEWS} reviewers + briefs for ${MINOR_BRIEFS ? 'all' : 'critical/important'} confirmed findings + 1 report`)

phase('Scout')
const scout = await agent(
  `List every .rs file under crates/*/src with \`git ls-files 'crates/*/src/*.rs' 'crates/*/src/**/*.rs'\`. Here is the section table (a path ending in / means the whole folder; a bare file name belongs to the folder of the previous full path in the same list):\n${JSON.stringify(SECTIONS.map(s => ({ id: s.id, paths: s.paths })), null, 1)}\nThese test-only files are in no section on purpose; do not report them: ${JSON.stringify(NOT_TRACED)} (same folder rule).\nReport files that match no section, and for each the section it fits best by subsystem. Report every section path that no longer exists (renamed or deleted). Also report each section's real line count today (wc -l of its files). ${RULES_TRACE}`,
  { label: 'scout:coverage', schema: {
    type: 'object',
    properties: {
      unassigned: { type: 'array', items: { type: 'object', properties: { file: { type: 'string' }, section: { type: 'string' } }, required: ['file', 'section'] } },
      missing: { type: 'array', items: { type: 'object', properties: { path: { type: 'string' }, section: { type: 'string' } }, required: ['path', 'section'] } },
      lines: { type: 'array', items: { type: 'object', properties: { id: { type: 'string' }, lines: { type: 'integer' } }, required: ['id', 'lines'] } },
    },
    required: ['unassigned', 'missing', 'lines'],
  } })
const extra = {}
for (const u of (scout && scout.unassigned) || []) (extra[u.section] = extra[u.section] || []).push(u.file)
if (scout && scout.unassigned.length) log(`Scout: ${scout.unassigned.length} unassigned files added to their nearest section`)
if (scout && scout.missing.length) log(`STALE SECTION TABLE: ${scout.missing.length} paths no longer exist (${scout.missing.map(m => m.section + ':' + m.path).join(', ')}). Update SECTIONS in trace-debug.js and quality-audit.js.`)
for (const l of (scout && scout.lines) || []) {
  if (l.lines > 9000 && !(SECTIONS.find(s => s.id === l.id) || {}).single) log(`Section ${l.id} is ${l.lines} lines: over one agent's comfortable budget; split it in SECTIONS`)
}

// Dedup across sections and rounds: same file within 6 lines AND overlapping titles (half the words) counts as seen.
// Different bugs close together survive; the reviewer's duplicate_of catches the rest.
const words = t => new Set(t.toLowerCase().split(/[^a-z0-9_]+/).filter(w => w.length > 2))
const similar = (x, y) => { const A = words(x), B = words(y); let n = 0; A.forEach(w => { if (B.has(w)) n++ }); return n >= Math.min(A.size, B.size) / 2 }
const seen = []
const isSeen = f => seen.some(s => s.file === f.file && Math.abs(s.line - f.line) <= 6 && similar(s.title, f.title))
const confirmed = []
const refuted = []
const notCovered = {}

for (let round = 1; round <= ROUNDS; round++) {
  const prior = seen.map(s => `${s.file}:${s.line} ${s.title}`).join('\n') || '(none)'
  await pipeline(pick,
    s => agent(
      `You are a trace debugger for section ${s.id} — ${s.name} — of the Tessalith repo (Rust) in ${REPO}.${round > 1 && notCovered[s.id] ? `\nThis is round ${round}. Focus on what the previous round did not cover: ${notCovered[s.id]}` : ''}
${skillLine(['superpowers:systematic-debugging'], SECTION_SKILLS[s.id] || [])} You are finding bugs, not fixing them: stop at root cause and evidence.
Your files: ${JSON.stringify(s.paths.concat(extra[s.id] || []))} (a bare file name is in the folder of the previous full path).
Size: about ${s.lines} lines of source. Context budget: read the files on the main paths in full; for the rest read signatures and skim. Do not read test files wholesale — grep them for what you need. You may follow a call into another section, but only read the called function, not its file.
Method — systematic tracing, not browsing:
1. List the section's entry points (${s.entry}).
2. For each, trace data from where it enters to where it leaves (written file, GPU, DB, UI state, exit code). At every hop ask: what input breaks this? Empty, zero, max size, non-ASCII path, duplicate key, concurrent call, cancelled mid-way, file changed on disk, error swallowed, callers that disagree with the callee's contract, the same rule computed two different ways.
3. Record only bugs with a concrete failing case (input/state -> wrong result, crash, data loss, hang). Shortcuts marked \`shortcut:\` are decisions, not bugs, unless the stated limit is already crossed. Behaviour recorded in .claude/DECISIONS.md as a ruling is intended — cite it if you think it's wrong rather than reporting it as a bug. A 1.x ID the digest cites is in .claude/DECISIONS-1.x.md (frozen; rulings under its \`# Archived\` heading are not in force).
4. Prefer evidence you can show: quote the condition, or run one targeted existing test / a tiny probe. Max 8 findings; most severe first.
Already reported (do not repeat):\n${prior}
${RULES_TRACE}`,
      { label: `trace:${s.id}${ROUNDS > 1 ? ':r' + round : ''}`, phase: 'Trace', schema: FINDINGS }),
    (res, s) => {
      if (!res) { log(`${s.id}: tracer returned nothing`); return [] }
      log(`${s.id}: ${res.findings.length} findings; not covered: ${res.not_covered.slice(0, 120)}`)
      notCovered[s.id] = (notCovered[s.id] ? notCovered[s.id] + ' | ' : '') + res.not_covered
      let fresh = res.findings.filter(f => !isSeen(f))
      fresh.forEach(f => seen.push(f))
      const room = Math.max(0, MAX_REVIEWS - reviewsStarted)
      if (fresh.length > room) {
        reviewsSkipped += fresh.length - room
        log(`${s.id}: review cap reached; ${fresh.length - room} findings not reviewed (raise args.maxReviews)`)
        fresh = fresh.slice(0, room) // tracers list most severe first
      }
      reviewsStarted += fresh.length
      return parallel(fresh.map(f => () =>
        agent(
          `Skeptically review this bug report from section ${s.id}. Your job is to REFUTE it. Default to refuted=true unless the code clearly shows the failure.
${skillLine(['superpowers:verification-before-completion', 'superpowers:receiving-code-review'], [])} Treat the report as a claim to verify, not as feedback to accept.
Title: ${f.title}
Location: ${f.file}:${f.line} (severity claimed: ${f.severity})
Trace: ${f.trace}
Failing case: ${f.failing_case}
Evidence: ${f.evidence}
Check: does the traced path really reach that line with that input? Is there a guard elsewhere (caller validation, earlier return, type invariant)? Is it intended (.claude/DECISIONS.md ruling, a \`shortcut:\` comment within its limit)? Is the failing case reachable by a real user? Reproduce if a targeted existing test or a tiny probe can show it; set reproduced=true only if you saw it fail. Re-grade severity honestly.
${RULES}`,
          { label: `review:${s.id}:${f.file.split('/').pop()}:${f.line}`, phase: 'Review', schema: VERDICT, effort: 'high', agentType: SKEPTIC })
          .then(v => ({ f, s: s.id, v }))))
    },
    async (reviews, s) => {
      // Counts thrown reviews and reviews with no verdict.
      const lost = (reviews || []).filter(r => !r || !r.v).length
      if (lost) log(`${s.id}: ${lost} reviews returned no verdict (is .claude/agents/${SKEPTIC}.md loaded?)`)
      for (const r of (reviews || []).filter(Boolean)) {
        if (!r.v || r.v.refuted || r.v.duplicate_of) { refuted.push(r); continue }
        if (r.v.severity === 'minor' && !MINOR_BRIEFS) {
          confirmed.push({ section: r.s, severity: r.v.severity, reproduced: r.v.reproduced, finding: r.f, review: r.v.reason, brief: null })
          continue
        }
        const brief = await agent(
          `Turn this confirmed bug into a self-contained fix brief for an implementer who has not seen this conversation.
${skillLine(['superpowers:test-driven-development'], [])} Write the brief only; do not implement.
Bug: ${r.f.title} at ${r.f.file}:${r.f.line} (severity ${r.v.severity}; reviewer: ${r.v.reason}; reproduced: ${r.v.reproduced})
Trace: ${r.f.trace}
Failing case: ${r.f.failing_case}
Give the RED test to write first, the smallest correct fix (grep every caller of what you change; fix shared code once), the risk, and the owner. ${RULES}`,
          { label: `brief:${r.s}:${r.f.file.split('/').pop()}:${r.f.line}`, phase: 'Handoff', schema: BRIEF, effort: 'low' })
        confirmed.push({ section: r.s, severity: r.v.severity, reproduced: r.v.reproduced, finding: r.f, review: r.v.reason, brief })
      }
    })
  log(`Round ${round}: ${confirmed.length} confirmed, ${refuted.length} refuted so far`)
}

phase('Handoff')
const order = { critical: 0, important: 1, minor: 2 }
confirmed.sort((x, y) => order[x.severity] - order[y.severity])
const report = await agent(
  `Write the trace-debug report to ${OUT}/${DATE}-report.md under ${REPO} (create the folder; this path is gitignored scratch). Plain English, short sentences.
Sections: Summary (counts by severity, sections traced, rounds, findings not reviewed because of the cap: ${reviewsSkipped}), Confirmed (one block per bug, most severe first: title, file:line, failing case, reviewer's reason, reproduced yes/no, then the fix brief when there is one: RED test, fix, risk, owner; minor findings without a brief get "brief: write at fix time"), Refuted (one line each with the reviewer's reason), Not covered (per section, from the tracers).
After writing the report, delete the shared build folder ${TARGET} (a relative path is under ${REPO}) if it exists (it is this run's scratch).
Data: ${JSON.stringify({ notCovered, confirmed, refuted: refuted.map(r => ({ s: r.s, title: r.f.title, at: `${r.f.file}:${r.f.line}`, why: r.v ? (r.v.duplicate_of ? 'duplicate of ' + r.v.duplicate_of : r.v.reason) : 'reviewer returned nothing' })) })}
Do not edit anything else. Return the report path.`,
  { label: 'report', phase: 'Handoff' })

return { report, confirmed: confirmed.length, refuted: refuted.length, by_severity: confirmed.reduce((m, c) => (m[c.severity] = (m[c.severity] || 0) + 1, m), {}) }
