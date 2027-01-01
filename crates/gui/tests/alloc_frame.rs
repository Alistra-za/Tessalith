//! Allocation budget for one settled GUI frame (Note LF2): how many allocation calls the real `SdcApp` makes drawing
//! one frame of the demo project once nothing is pending. The counter is per thread (a frame is drawn on the test's own
//! thread; worker threads for plans and thumbnails are left out on purpose), and it is a global allocator, so this
//! file is a `[[test]]` of its own, kept apart from `it`.
mod app_harness;
#[allow(
    dead_code,
    reason = "this test never reads the doc-shot manifest's shot and exempt lists, the render adapter and fonts, or `Manifest::png`; the doc_shots test does"
)]
#[path = "doc_shots/manifest.rs"]
mod manifest;
mod support;

use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static CALLS: Cell<u64> = const { Cell::new(0) };
    static BYTES: Cell<u64> = const { Cell::new(0) };
}

/// Adds one allocation of `n` bytes to this thread's counter. `try_with`: a thread that is starting or ending has no
/// counter, and the allocator must not panic there.
fn add(n: usize) {
    let _ = CALLS.try_with(|c| c.set(c.get() + 1));
    let _ = BYTES.try_with(|b| b.set(b.get() + n as u64));
}

// The sibling counter in `crates/engine/tests/alloc_budget.rs` counts process-wide for the plans (rayon) and per thread
// for `enum_ids_do_not_allocate`; a fix to one is checked against the other.
struct Counting;
// SAFETY: forwards every call to the system allocator; only adds two per-thread counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        add(l.size());
        // SAFETY: the caller's layout contract passes straight through to `System`.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: `p` and `l` come from this allocator, which only forwards to `System`.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        add(n);
        // SAFETY: `p`, `l` and `n` come from this allocator's caller and pass straight through to `System`.
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static COUNTING: Counting = Counting;

/// Note PV: an edit reads the whole `sdc.toml` again, but the engine's check of `[files]` builds one profile for each
/// distinct value, not one for each entry: a new value costs much more than an entry that repeats one. Catches a check
/// that builds a profile per entry, and one that tries every type again when only `[files]` changed (the counts are
/// pinned in `unusable_project::one_edit_reads_the_file_once`).
#[test]
fn a_reading_of_the_project_checks_each_distinct_value_once() {
    use std::fmt::Write as _;
    let calls = |entries: usize, values: usize, rules: usize, edits_a_file: bool| {
        let d = tempfile::tempdir().unwrap();
        let mut toml = String::new();
        for i in 0..rules {
            let _ = write!(
                toml,
                "[[rules]]\nmatch.glob = \"r{i}/*\"\noverrides.mips.levels = 3\n"
            );
        }
        for i in 0..entries {
            let _ = write!(
                toml,
                "[files.\"many/t{i:04}.png\"]\nresize_floor = {}\n",
                16 + i % values
            );
        }
        std::fs::write(d.path().join("sdc.toml"), toml).unwrap();
        let mut p = sdc_gui::project::ProjectDoc::open(d.path());
        assert!(!p.read_only(), "{:?}", p.error());
        if edits_a_file {
            p.set_file_value("many/t0000.png", "resize_floor", &serde_json::json!(16));
        } else {
            p.set_target(engine::config::Target::Vanilla);
        }
        counted(|| p.config().unwrap()).1
    };
    let one_value = (calls(1_000, 101, 0, true) - calls(1_000, 1, 0, true)) / 100;
    let one_entry = (calls(2_000, 1, 0, true) - calls(1_000, 1, 0, true)) / 1_000;
    assert!(
        one_value > 2 * one_entry,
        "a value costs {one_value} calls, an entry {one_entry}"
    );
    let with_rules = calls(1, 1, 20, true);
    let rules_again = calls(1, 1, 20, false);
    assert!(
        rules_again > 5 * with_rules,
        "an edit of a file costs {with_rules} calls, one outside [files] {rules_again}"
    );
}

#[test]
fn reading_a_thousand_numeric_file_values_only_copies_the_keys() {
    let d = tempfile::tempdir().unwrap();
    let keys: Vec<_> = (0..1_000).map(|i| format!("many/t{i}.png")).collect();
    let toml: String = keys
        .iter()
        .map(|k| format!("[files.\"{k}\"]\nresize_floor = 32\n"))
        .collect();
    std::fs::write(d.path().join("sdc.toml"), toml).unwrap();
    let p = sdc_gui::project::ProjectDoc::open(d.path());
    assert!(p.skipped().is_empty());
    let (sum, calls, _) = counted(|| {
        keys.iter()
            .map(|k| p.file_value(k, "resize_floor").unwrap().as_u64().unwrap())
            .sum::<u64>()
    });
    assert_eq!(sum, 32_000);
    eprintln!("1,000 numeric file values: {calls} allocations");
    assert!(calls <= keys.len() as u64, "{calls} allocations");
}

/// Redirects the app-data folders to `tmp` and holds the lock for as long as the guard lives: the variables are
/// process-wide, and a sibling test's redirect between the `set_var` and a read would put this one's scan store in
/// the sibling's folder.
fn redirected_app_data(tmp: &std::path::Path) -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    app_harness::redirect_app_data(tmp);
    guard
}

/// The allocation calls and bytes `f` made on this thread (freed bytes still count), and its result.
fn counted<R>(f: impl FnOnce() -> R) -> (R, u64, u64) {
    let (c0, b0) = (CALLS.with(Cell::get), BYTES.with(Cell::get));
    let r = f();
    let (c1, b1) = (CALLS.with(Cell::get), BYTES.with(Cell::get));
    (r, c1 - c0, b1 - b0)
}

// Measured 2026-11-21, 5 runs of the binary, 5 frames each: 2744 calls in all 25 frames (627239 bytes), after the
// suffix and vocabulary splits stopped allocating (Note LF3). 2744 * 1.10 = 3019, rounded up to two significant
// figures.
const FRAME_CALLS: u64 = 3_100;

// Measured 2026-12-29: 3,004 calls per frame with two or 50 rules, plus 10 calls (Note PN2).
const PRESET_FRAME_CALLS: u64 = 3_014;
// Measured 2026-12-24: 662 calls more with the 12 rows of the categories open, 908 when each frame made their options and
// labels. The same margin of 10 calls.
const CATEGORY_ROWS_CALLS: u64 = 672;

/// The demo's BC7 colour map the panel frame selects.
const PANEL_KEY: &str = "architecture/stone/stonewall.png";

// Measured 2026-12-29: 6,127 calls in all 25 frames with the inspector open. Keep the margin smaller than
// one rebuild of its rows (331 calls).
const PANEL_FRAME_CALLS: u64 = 6_400;

// The calls an open About Tessalith… dialog adds to a settled frame (its modal, ten labels and two links: egui's own
// widget text; the dialog's own code allocates nothing, its one-button footer included). The count is exact and the same
// in each frame, so the budget has no margin: a Vec added to the dialog's draw fails it. Measured 2026-12-05: 196 beyond
// the panel frame in each of 5 frames.
const ABOUT_EXTRA_CALLS: u64 = 196;

#[test]
fn the_counter_counts_each_allocation() {
    let mut keep: Vec<Box<u64>> = Vec::with_capacity(1000);
    let (_, calls, _) = counted(|| {
        for _ in 0..1000 {
            keep.push(Box::new(0u64));
        }
    });
    assert_eq!(keep.len(), 1000);
    eprintln!("1,000 boxes counted as {calls} allocation calls");
    assert!(
        (1000..=1010).contains(&calls),
        "1,000 boxes counted as {calls} allocation calls"
    );
}

/// The CS card reads the statics status once a draw. On Auto that builds the set's match key; it copies the keys the
/// key is made of, not every setting, so a set with a hundred other settings costs what a set with none does.
#[test]
fn an_idle_cs_cards_lookup_does_not_copy_the_settings() {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    // A model with no scan database, which touches no user folder, so no `redirect_app_data` (it sets environment
    // variables the other tests of this binary read).
    let tmp = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(tmp.path());
    let id = "landscape/rock01";
    m.add_cs_block(id, Kind::Txst);
    m.set_cs_statics(id, Statics::Auto);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let calls_of = |m: &sdc_gui::model::AppModel| {
        let views = sdc_gui::model::sets::views(m);
        let v = views.iter().find(|v| v.id == id).expect("the set");
        // The first read fills the scan cache; the idle card's frames are the ones after it.
        m.statics_and_key(v);
        let (r, calls, _) = counted(|| m.statics_and_key(v));
        assert!(r.1.is_some(), "Auto built a key");
        calls
    };
    let few = calls_of(&m);
    for i in 0..100 {
        m.set_json_value(
            id,
            &format!("path_contains_{i}"),
            Some(serde_json::json!("x")),
        );
    }
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let many = calls_of(&m);
    eprintln!("statics_and_key: {few} allocation calls, {many} with 100 more settings");
    assert_eq!(few, many, "the lookup copies the set's settings");
    assert!(few <= 40, "a lookup made {few} allocation calls");
}
#[test]
fn the_rdo_notice_does_not_add_allocations_to_the_3d_status_text() {
    use sdc_gui::model::set_preview::{EncState, Encoded};
    use std::sync::Arc;

    let state = |rdo_skipped| {
        EncState::Fresh(Arc::new(Encoded {
            id: 1,
            dds: Arc::new(Vec::new()),
            ms: 123.0,
            rdo_skipped,
            rebuilt: None,
        }))
    };
    let ordinary = state(false);
    let skipped = state(true);
    let (ordinary_label, ordinary_calls, ordinary_bytes) = counted(|| ordinary.label());
    let (skipped_label, skipped_calls, skipped_bytes) = counted(|| skipped.label());
    assert_eq!(
        (skipped_calls, skipped_bytes),
        (ordinary_calls, ordinary_bytes),
        "the fixed notice added allocation work to the member status"
    );
    assert_eq!(skipped_label, ordinary_label);
    let (notice, calls, bytes) = counted(|| skipped.rdo_notice());
    assert!(notice.is_some());
    assert_eq!((calls, bytes), (0, 0));
    assert_eq!(ordinary.rdo_notice(), None);
}

#[test]
fn a_settled_preset_frame_reuses_the_effort_hint() {
    preset_frame(0);
    preset_frame(48);
}

fn preset_frame(extra: usize) {
    use sdc_gui::{model::AppModel, settings::GuiSettings};

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("effort-hint.toml"),
        r#"schema_version = 1
id = "effort-hint"
version = "1"
base = "cs-quality"

[[rules]]
match = { suffix = 'd', subtypes = ['diffuse'] }
overrides = { encoder = { effort = 'ultrafast' } }

[[rules]]
match = { suffix = 'd' }
overrides = { encoder = { effort = 'max' } }
"#.to_string() + &"[[rules]]\nmatch = { suffix = 'n' }\noverrides = { encoder = { effort = 'max' } }\n".repeat(extra),
    )
    .unwrap();
    let mut model = AppModel::placeholder(GuiSettings::default());
    model.user_presets = Some(dir.path().to_path_buf());
    model.open_presets();
    model.presets_model().select("effort-hint");
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1000.0))
        .build_ui_state(sdc_gui::ui::draw, model);
    h.run();
    h.get_by_label("PBR / Community Shaders").click();
    h.run();
    h.get_by_label_contains("Diffuse — ").click();
    h.run();
    h.get_by_label_contains("_d — ").click();
    h.run();
    h.get_by_label_contains("inherits: Max\nSet here: Ultra fast");
    h.get_by_label(&format!("Other rules ({}, read-only)", extra + 1));

    let calls = std::array::from_fn::<_, 5, _>(|_| counted(|| h.step()).1);
    let largest = *calls.iter().max().unwrap();
    eprintln!(
        "settled preset frame with {extra} extra rules: calls {calls:?}, largest {largest} calls"
    );
    assert!(
        largest <= PRESET_FRAME_CALLS,
        "the preset frame made {largest} allocation calls, budget {PRESET_FRAME_CALLS}"
    );
}

/// Note RC6: the three category rows open, over an older preset whose mipmaps are left out. The options, labels and names
/// that the rows draw, and the text of what is left out, change with the draft alone.
#[test]
fn a_settled_frame_of_open_categories_reuses_what_they_draw() {
    use sdc_gui::{model::AppModel, settings::GuiSettings};

    let dir = tempfile::tempdir().unwrap();
    let text = "schema_version = 1\nid = \"mine\"\nversion = \"1\"\nbase = \"cs-max\"\n[defaults]\nmips.levels = 3\n[categories.color.mips]\nlevels = 4\n[categories.data.mips]\nedge = \"clamp\"\n";
    std::fs::write(dir.path().join("mine.toml"), text).unwrap();
    let mut model = AppModel::placeholder(GuiSettings::default());
    model.user_presets = Some(dir.path().to_path_buf());
    model.open_presets();
    model.presets_model().select("mine");
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1000.0))
        .build_ui_state(sdc_gui::ui::draw, model);
    h.run();
    let mut calls = [0, 0];
    for calls in &mut calls {
        *calls = (0..5).map(|_| counted(|| h.step()).1).max().unwrap();
        for row in [
            "All colour maps (sets 1)",
            "All normal maps",
            "All data maps (sets 1)",
        ] {
            h.get_by_label(row).click();
            h.run();
        }
    }
    let rows = calls[0].abs_diff(calls[1]);
    eprintln!(
        "settled preset frame: {} calls with the categories closed, {rows} more open",
        calls[0]
    );
    assert!(
        calls[1] > calls[0],
        "the counter must see the rows: {calls:?}"
    );
    assert!(
        rows <= CATEGORY_ROWS_CALLS,
        "the open categories made {rows} allocation calls, budget {CATEGORY_ROWS_CALLS}"
    );
}

/// The empty Browse page with five recent archives (the drop block, its scroll area and outline): settled frames
/// allocate no rows.
#[test]
fn a_settled_empty_archives_page_stays_within_its_allocation_budget() {
    use sdc_gui::{model::archives::PageTab, model::AppModel, settings::GuiSettings};

    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut settings = GuiSettings::default();
    for i in 1..=5 {
        let p = tmp.path().join(format!("a{i}.bsa"));
        std::fs::write(&p, b"x").unwrap();
        settings.archives.recent.push(p);
    }
    let mut h = app_harness::plain_harness(AppModel::placeholder(settings));
    sdc_gui::ui::header::set_archives_view(&h.ctx, true);
    h.state_mut().archives.set_tab(PageTab::Browse);
    app_harness::quiet(&mut h);
    assert_eq!(
        h.query_all_by_role_and_label(Role::Link, "a5.bsa").count(),
        1,
        "the fifth recent link is not drawn, so the frame would not measure the page"
    );
    let calls: Vec<u64> = (0..5)
        .map(|_| {
            let ((), calls, _) = counted(|| {
                h.step();
            });
            calls
        })
        .collect();
    let largest = *calls.iter().max().unwrap();
    eprintln!("settled empty Archives frame: calls {calls:?}, largest {largest} calls");
    assert!(
        largest <= ARCHIVES_EMPTY_FRAME_CALLS,
        "a settled empty Archives frame made {largest} allocation calls, budget {ARCHIVES_EMPTY_FRAME_CALLS}"
    );
}

/// The Create tab with a ready count (both outcome sentences drawn): a settled frame stays near the measured cost (T18-02).
#[test]
fn a_settled_create_page_with_its_outcome_stays_within_its_allocation_budget() {
    use sdc_gui::{
        model::archives::{CreateDraft, PageTab},
        model::AppModel,
        settings::GuiSettings,
    };

    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut h = app_harness::plain_harness(AppModel::placeholder(GuiSettings::default()));
    sdc_gui::ui::header::set_archives_view(&h.ctx, true);
    app_harness::quiet(&mut h);
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.create = CreateDraft {
        input: Some(tmp.path().join("Mod")),
        name: "Mod".into(),
        dest: Some(tmp.path().join("Mod packed")),
        ..CreateDraft::default()
    };
    a.set_survey(vfs::archive::Survey {
        eligible: 9,
        at_root: 1,
        by_pattern: 2,
        refused: 1,
        top_folders: vec![("textures".into(), 3), ("source".into(), 2)],
        folder_count: 5,
        ..vfs::archive::Survey::default()
    });
    app_harness::quiet(&mut h);
    for text in [
        "9 files can be packed, in textures, source and 3 more",
        "2 files left out by your patterns",
    ] {
        assert!(
            h.query_by_label_contains(text).is_some(),
            "{text:?} is not drawn, so the frame would not measure it"
        );
    }
    let calls: Vec<u64> = (0..5)
        .map(|_| {
            let ((), calls, _) = counted(|| {
                h.step();
            });
            calls
        })
        .collect();
    let largest = *calls.iter().max().unwrap();
    eprintln!("settled Create frame: calls {calls:?}, largest {largest} calls");
    assert!(
        largest <= CREATE_OUTCOME_FRAME_CALLS,
        "a settled Create frame made {largest} allocation calls, budget {CREATE_OUTCOME_FRAME_CALLS}"
    );
}

/// [`app_harness::quiet`], then frames until the Create page's folder count has landed: the app polls it with a later
/// repaint, which `quiet` does not wait for, and the frame it lands in builds the sentences.
fn quiet_counted(h: &mut app_harness::H) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    app_harness::quiet(h);
    while matches!(
        h.state().archives.survey_shown(),
        sdc_gui::model::archives::SurveyShown::Counting(_)
    ) {
        assert!(
            std::time::Instant::now() < end,
            "the folder count never landed"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step();
    }
    app_harness::quiet(h);
}

/// The Create tab in the light theme with Options open (four text boxes with painted edges, the page's own style
/// override): a settled frame is not dearer than the dark one by a style clone per field (T22-05).
#[test]
fn a_settled_light_create_page_with_options_stays_within_its_allocation_budget() {
    use sdc_gui::{
        model::archives::{CreateDraft, PageTab},
        model::AppModel,
        settings::GuiSettings,
    };

    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut h = app_harness::plain_harness(AppModel::placeholder(GuiSettings::default()));
    h.ctx.set_theme(eframe::egui::Theme::Light);
    sdc_gui::ui::header::set_archives_view(&h.ctx, true);
    app_harness::quiet(&mut h);
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.options_open = true;
    a.create = CreateDraft {
        input: Some(tmp.path().join("Mod")),
        name: "Mod".into(),
        dest: Some(tmp.path().join("Mod packed")),
        ..CreateDraft::default()
    };
    quiet_counted(&mut h);
    assert!(
        h.query_by_role_and_label(Role::TextInput, "Split archives at")
            .is_some(),
        "Options are not open, so the frame would not measure the boxes"
    );
    let calls: Vec<u64> = (0..5)
        .map(|_| {
            let ((), calls, _) = counted(|| {
                h.step();
            });
            calls
        })
        .collect();
    let largest = *calls.iter().max().unwrap();
    eprintln!("settled light Create frame with Options: calls {calls:?}, largest {largest} calls");
    assert!(
        largest <= LIGHT_CREATE_OPTIONS_FRAME_CALLS,
        "a settled light Create frame made {largest} allocation calls, budget {LIGHT_CREATE_OPTIONS_FRAME_CALLS}"
    );
}

/// The Create tab in the wide layout with a settled result (cards, plugin, removed, saving and warning rows): a frame
/// formats no row (T19-03).
#[test]
fn a_settled_wide_create_result_stays_within_its_allocation_budget() {
    use sdc_gui::{
        model::archives::{CreateDraft, PageTab},
        model::AppModel,
        settings::GuiSettings,
    };
    use vfs::archive::{CreateOptions, CreateReport, LeftOut, Mode};
    use vfs::pack::{ArchiveSummary, PackReport};

    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut h = app_harness::plain_harness(AppModel::placeholder(GuiSettings::default()));
    sdc_gui::ui::header::set_archives_view(&h.ctx, true);
    app_harness::quiet(&mut h);
    let dest = tmp.path().join("Mod packed");
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.create = CreateDraft {
        input: Some(tmp.path().join("Mod")),
        name: "Mod".into(),
        dest: Some(dest.clone()),
        ..CreateDraft::default()
    };
    let archive = |name: &str| ArchiveSummary {
        file_name: name.into(),
        bytes: 4096,
        files: 9,
        lz4: 3,
        stored: 6,
        archive_flags: 0x7,
        file_flags: 0x1,
    };
    a.land_create(
        CreateOptions {
            input: tmp.path().join("Mod"),
            name: "Mod".into(),
            dest,
            max_size: 2_000_000_000,
            mode: Mode::Lz4,
            loader_plugin: false,
            exclude: Vec::new(),
            exclude_except: Vec::new(),
            exclude_files: Vec::new(),
        },
        Ok(CreateReport {
            pack: PackReport {
                archives: vec![archive("Mod.bsa"), archive("Mod1.bsa")],
                plugins: vec!["Mod1.esp".into()],
                removed: vec!["Old.bsa".into()],
                packed_loose_bytes: 8192,
                packed_archive_bytes: 4096,
                warnings: vec!["Mod.esp is already there and was kept".into()],
                ..PackReport::default()
            },
            replaced: Vec::new(),
            left_out: LeftOut::default(),
        }),
    );
    quiet_counted(&mut h);
    for text in ["Wrote Mod1.esp", "Removed Old.bsa"] {
        assert!(
            h.query_by_label_contains(text).is_some(),
            "{text:?} is not drawn, so the frame would not measure it"
        );
    }
    let open = h.get_by_role_and_label(Role::Button, "Open Mod.bsa").rect();
    let create = h
        .get_by_role_and_label(Role::Button, sdc_gui::ui::archives::CREATE_BUTTON)
        .rect();
    assert!(open.min.x > create.max.x, "the layout is not the wide one");
    let calls: Vec<u64> = (0..5)
        .map(|_| {
            let ((), calls, _) = counted(|| {
                h.step();
            });
            calls
        })
        .collect();
    let largest = *calls.iter().max().unwrap();
    eprintln!("settled wide Create result frame: calls {calls:?}, largest {largest} calls");
    assert!(
        largest <= CREATE_RESULT_FRAME_CALLS,
        "a settled wide Create result frame made {largest} allocation calls, budget {CREATE_RESULT_FRAME_CALLS}"
    );
}

/// The replace question with 300 archives (T20B-05): a settled frame builds only the rows on screen.
#[test]
fn a_settled_replace_question_with_many_rows_stays_within_its_allocation_budget() {
    use sdc_gui::{
        model::archives::{CreateDraft, PageTab},
        model::AppModel,
        settings::GuiSettings,
    };
    use vfs::archive::{CreateOptions, Fate, ForeignFile, ForeignWhy, Mode, Seen};

    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut h = app_harness::plain_harness(AppModel::placeholder(GuiSettings::default()));
    sdc_gui::ui::header::set_archives_view(&h.ctx, true);
    app_harness::quiet(&mut h);
    let dest = tmp.path().join("Mod packed");
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.create = CreateDraft {
        input: Some(tmp.path().join("Mod")),
        name: "Mod".into(),
        dest: Some(dest.clone()),
        ..CreateDraft::default()
    };
    let files = (0..300)
        .map(|i| ForeignFile {
            fate: Some(Fate::ReplacedOrRemoved),
            name: format!("Mod{i}.bsa"),
            path: dest.join(format!("Mod{i}.bsa")),
            seen: Some(Seen {
                len: 4096,
                modified: Some(
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000),
                ),
            }),
            why: ForeignWhy::NotOurs,
            also_listed_by: vec!["pack-other.json".into()],
        })
        .collect();
    a.show_question_for_tests(
        CreateOptions {
            input: tmp.path().join("Mod"),
            name: "Mod".into(),
            dest,
            max_size: 2_000_000_000,
            mode: Mode::Lz4,
            loader_plugin: false,
            exclude: Vec::new(),
            exclude_except: Vec::new(),
            exclude_files: Vec::new(),
        },
        files,
    );
    app_harness::quiet(&mut h);
    let painted = h
        .output()
        .shapes
        .iter()
        .filter(|c| {
            matches!(&c.shape, eframe::egui::Shape::Text(t)
                if t.galley.job.text.contains("will be replaced"))
        })
        .count();
    assert!(
        (1..100).contains(&painted),
        "{painted} rows are painted, so the frame would not measure a virtualized list"
    );
    assert!(
        h.query_by_label_contains("Mod0.bsa").is_some()
            && h.query_by_label_contains("Mod299.bsa").is_some(),
        "every archive is in the accessibility tree, painted or not (T20B-R2-06)"
    );
    let calls: Vec<u64> = (0..5)
        .map(|_| {
            let ((), calls, _) = counted(|| {
                h.step();
            });
            calls
        })
        .collect();
    let largest = *calls.iter().max().unwrap();
    eprintln!("settled replace question (300 rows): calls {calls:?}, largest {largest} calls");
    assert!(
        largest <= QUESTION_FRAME_CALLS,
        "a settled replace question made {largest} allocation calls, budget {QUESTION_FRAME_CALLS}"
    );
}

// Measured 2026-12-07, 5 frames: 1757 calls in each (the panel with its visible rows, the dimmed form, and an
// accessibility node for each of the 300 archives, about 2 calls a row, which the harness has on: 1195 calls before
// the off-screen rows were exposed, T20B-R2-06). 1757 * 1.10 = 1933, rounded up to two significant figures.
const QUESTION_FRAME_CALLS: u64 = 2_000;

// Measured 2026-12-06, 5 frames: 646 calls in each. 646 * 1.10 = 711, rounded up to two significant figures.
const CREATE_RESULT_FRAME_CALLS: u64 = 720;

// Measured 2026-12-06, 5 frames: 544 calls in each, the two outcome sentences drawn as egui's own labels (egui lays
// them out through its galley cache; the label copies each text). 544 * 1.10 = 599, rounded up to two significant
// figures.
const CREATE_OUTCOME_FRAME_CALLS: u64 = 600;
/// Measured 777 on 2026-12-07 (light theme, Options open, five settled frames).
const LIGHT_CREATE_OPTIONS_FRAME_CALLS: u64 = 800;

// Measured 2026-12-06, 5 frames: 439 calls in each. 439 * 1.10 = 483, rounded up to two significant figures.
const ARCHIVES_EMPTY_FRAME_CALLS: u64 = 490;

/// The allocation calls of five settled frames of `h`.
fn five_frames(h: &mut app_harness::H) -> Vec<u64> {
    (0..5)
        .map(|_| {
            let ((), calls, _) = counted(|| {
                h.step();
            });
            calls
        })
        .collect()
}

/// Sets in the grouped-column test: one group of this many distinct sets (the owner's FL8 load has 2,920 sets).
const GROUPED_SETS: usize = 1_000;

/// H01 (Note PJ1): a settled Sets frame over one collapsed group of 1,000 sets. The group's membership is read from the
/// document once per revision, not folded again for every set on every frame.
#[test]
fn a_settled_grouped_sets_column_stays_within_its_allocation_budget() {
    use sdc_gui::model::set_groups::GroupTarget;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::many_sets(tmp.path(), GROUPED_SETS);
    let ids: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .map(|v| v.id.clone())
        .collect();
    m.move_to_group(&ids, GroupTarget::New("Big".into()))
        .expect("grouped");
    m.set_group_collapsed("Big", true);
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    let header = format!("Group Big, {GROUPED_SETS} sets");
    assert!(
        h.query_by_label_contains(&header).is_some(),
        "the group header {header:?} is not on screen, so the frame would not measure the group"
    );
    let calls = five_frames(&mut h);
    let largest = *calls.iter().max().unwrap();
    eprintln!("settled grouped Sets frame: calls {calls:?}, largest {largest} calls");
    assert!(
        largest <= GROUPED_SETS_FRAME_CALLS,
        "a settled grouped Sets frame made {largest} allocation calls, budget {GROUPED_SETS_FRAME_CALLS}"
    );
}
// Measured 2026-12-20, 5 frames: 1340 calls in each; the same frame made 3,005,372 with the group read from the document
// and folded for every set on every frame. 1340 * 1.10 = 1474, rounded up to two significant figures.
const GROUPED_SETS_FRAME_CALLS: u64 = 1_500;

/// Sets in the bulk-selection tests: all of them are selected.
const BULK_SETS: usize = 1_000;

/// The demo-sized model with `BULK_SETS` sets, every one selected (a Ctrl+A over the Sets column).
fn every_set_selected(dir: &std::path::Path) -> sdc_gui::model::AppModel {
    let mut m = support::many_sets(dir, BULK_SETS);
    let first = m.sets[0].key.clone();
    m.select_set(&first);
    m.select_all_visible();
    assert!(m.in_bulk(), "the selection is not a bulk one");
    assert_eq!(m.selected_sets().len(), BULK_SETS);
    m
}

/// H09 (Note PJ1): a bulk view that is cached costs no allocation to ask for, however many sets are selected: the
/// cache is compared with the selection in place, not with a copy of it. (1003 calls before.)
#[test]
fn a_cached_bulk_view_does_not_copy_the_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = every_set_selected(tmp.path());
    let first = m.bulk_view();
    assert_eq!(first.chips[0].sets_with, BULK_SETS);
    let (second, calls, _) = counted(|| m.bulk_view());
    eprintln!("cached bulk_view over {BULK_SETS} sets: {calls} allocation calls");
    assert!(std::sync::Arc::ptr_eq(&first, &second), "recomputed");
    assert_eq!(calls, 0, "a cached bulk view allocated");
}

/// Note PU: while a type change of every selected texture is planned, the bulk view asks once per texture whether its
/// entry changed. A walk over the changed entries for each texture would add about n * n / 2 calls.
#[test]
fn a_bulk_view_over_a_planned_type_change_looks_each_entry_up_once() {
    use sdc_gui::model::bulk::{bulk_fields, BulkOp};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    support::write_undecided_pngs(tmp.path(), CARD_KEYS);
    let mut m =
        support::opened_as_the_app(support::mod_folder(tmp.path()), tmp.path().join("export"));
    m.select_all_visible();
    let keys = m.selected_undecided();
    let n = keys.len();
    assert!(n >= CARD_KEYS);
    m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(serde_json::json!("diffuse")));
    support::idle(&mut m);
    m.hold_plan_results = true;
    m.apply_bulk_edit(&keys, "mips.levels", BulkOp::Set(serde_json::json!(3)));
    let (_, plain, _) = counted(|| bulk_fields(&m, &keys));
    m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(serde_json::json!("rmaos")));
    assert!(m.partial_pending && m.dirty_keys.len() == n, "premise");
    let (rows, typed, _) = counted(|| bulk_fields(&m, &keys));
    eprintln!("bulk_fields over {n} textures: {plain} allocation calls, {typed} with a type change planned");
    let bake = rows.iter().find(|r| r.field == "mips.variance_bake");
    assert_eq!(bake.expect("the row").skipped[0].1, n, "all wait");
    assert!(typed < plain + 20 * n as u64);
}

/// H12 (Note PJ1): the Sets column's "N selected" line looks the selected keys up among the visible sets in place; it
/// copies none of the 1,000 visible keys (1015 calls before, 7 now: the two small tables and the text).
#[test]
fn the_sets_selection_summary_does_not_copy_every_visible_key() {
    use sdc_gui::model::SetTarget;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::many_sets(tmp.path(), BULK_SETS);
    let (a, b) = (m.sets[0].key.clone(), m.sets[1].key.clone());
    m.select_set(&a);
    m.click_set(SetTarget::Key(b), true, false);
    assert!(m.in_bulk());
    let (summary, calls, _) = counted(|| m.selection_summary(true));
    eprintln!("selection_summary over {BULK_SETS} visible sets: {calls} allocation calls");
    assert_eq!(summary.as_deref(), Some("2 selected"));
    assert!(
        calls <= SUMMARY_CALLS,
        "the summary made {calls} allocation calls, budget {SUMMARY_CALLS}"
    );
}
// Measured 2026-12-20, 5 runs: 7 calls in all five, 3 of them the text. 7 * 1.10 = 7.7, rounded up to a whole call
// (Note PN).
const SUMMARY_CALLS: u64 = 8;

/// A settled frame with every one of `BULK_SETS` sets selected: the bulk panel over the selection and the Sets column's
/// summary line. (9719 calls before H09 and H12.)
#[test]
fn a_settled_bulk_selection_frame_stays_within_its_allocation_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let m = every_set_selected(tmp.path());
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    assert!(
        h.query_by_label_contains(&format!("{BULK_SETS} sets selected"))
            .is_some(),
        "the bulk panel is not on screen, so the frame would not measure it"
    );
    let calls = five_frames(&mut h);
    let largest = *calls.iter().max().unwrap();
    eprintln!("settled bulk selection frame: calls {calls:?}, largest {largest} calls");
    assert!(
        largest <= BULK_FRAME_CALLS,
        "a settled bulk selection frame made {largest} allocation calls, budget {BULK_FRAME_CALLS}"
    );
}
// Measured 2026-12-20, 5 frames: 6716 calls in each. 6716 * 1.10 = 7388, rounded up to two significant figures.
const BULK_FRAME_CALLS: u64 = 7_400;

/// Note PS4: settled frames with the Normal map group open and its Bake limit row on screen, within the panels' own
/// budgets: the texture panel on an `_rmaos` its `_n` bakes into, then the bulk panel over two `_rmaos` that differ.
#[test]
fn settled_frames_with_the_bake_limit_row_stay_within_their_allocation_budgets() {
    use sdc_gui::model::panel_groups::{set_open, PanelGroup};
    use std::fmt::Write as _;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let dir = tmp.path().join("textures/pbr");
    std::fs::create_dir_all(&dir).unwrap();
    let mut toml = String::new();
    for (name, st, limit) in [
        ("iron_n", "pbr_normal", 0.25),
        ("iron_rmaos", "rmaos", 0.3),
        ("steel_rmaos", "rmaos", 0.5),
    ] {
        image::RgbImage::from_pixel(16, 16, image::Rgb([128, 128, 255]))
            .save(dir.join(format!("{name}.png")))
            .unwrap();
        writeln!(
            toml,
            "[files.\"pbr/{name}.png\"]\nsubtype = \"{st}\"\nmips = {{ bake_clamp = {limit} }}"
        )
        .unwrap();
    }
    std::fs::write(tmp.path().join("textures/sdc.toml"), toml).unwrap();
    let mut m = support::opened_as_the_app(tmp.path().join("textures"), tmp.path().join("export"));
    set_open(&mut m.settings, PanelGroup::NormalMap, true);
    m.select_item("pbr/iron_rmaos.png");
    let mut h = app_harness::harness(m);
    for (panel, text, budget) in [
        ("texture", "0.3", PANEL_FRAME_CALLS),
        ("bulk", "— mixed", BULK_FRAME_CALLS),
    ] {
        if panel == "bulk" {
            h.state_mut()
                .model
                .click_item("pbr/steel_rmaos.png", true, false);
        }
        app_harness::quiet(&mut h);
        let calls = five_frames(&mut h);
        let largest = *calls.iter().max().unwrap();
        eprintln!("settled {panel} panel with the Bake limit: calls {calls:?}, largest {largest}");
        let limit = h.query_by_role_and_label(Role::SpinButton, "Bake limit");
        let limit = limit.and_then(|n| n.accesskit_node().value());
        assert_eq!(limit.as_deref(), Some(text), "the row is not on screen");
        assert!(
            largest <= budget,
            "a settled {panel} panel frame made {largest} allocation calls, budget {budget}"
        );
    }
}

/// `n` PBR landscape sets, each a diffuse, a normal and a roughness map decided in `sdc.toml`, with `extra` appended
/// to it, opened as the app opens a folder.
fn pbr_landscape_sets(dir: &std::path::Path, n: usize, extra: &str) -> sdc_gui::model::AppModel {
    let names: Vec<String> = (0..n).map(|i| format!("landscape/p{i:04}")).collect();
    let files: Vec<String> = names
        .iter()
        .flat_map(|s| {
            [
                format!("{s}.png"),
                format!("{s}_normal.png"),
                format!("{s}_roughness.png"),
            ]
        })
        .collect();
    let mut toml: String = names
        .iter()
        .map(|s| {
            format!(
                "[files.\"{s}.png\"]\nsubtype = \"pbr_albedo\"\n[files.\"{s}_normal.png\"]\nsubtype = \"pbr_normal\"\n"
            )
        })
        .collect();
    toml.push_str(extra);
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    support::textures_fixture(dir, &refs, &toml)
}

#[test]
fn a_skin_slot_menu_allocates_only_for_candidates() {
    use sdc_gui::model::{
        bulk::MenuAction,
        sets::{views, SlotKind},
    };
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let measure = |n| {
        let root = tmp.path().join(format!("case{n}"));
        let m = pbr_landscape_sets(&root, n, "");
        let all = views(&m);
        let mut body = all[0].clone();
        // The slot menu only needs the empty skin slot. The other sets have no wet or detail maps.
        body.skin = true;
        let (menu, calls, _) = counted(|| m.slot_menu_of(&body, SlotKind::SkinWet));
        assert!(menu
            .0
            .iter()
            .any(|e| e.action == MenuAction::FromAnotherSet));
        calls
    };
    let (small, large) = (measure(100), measure(1_000));
    eprintln!("skin menu over 100 and 1,000 sets: {small}, {large} calls");
    assert_eq!(small, large);
}

#[test]
fn a_still_input_rename_checks_output_availability_once() {
    use sdc_gui::model::{hot_calls, rename::RenameMode, Hot};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = pbr_landscape_sets(tmp.path(), 8, "");
    m.select_item("landscape/p0000.png");
    m.open_rename(RenameMode::Inputs);
    let before = hot_calls(Hot::OutputKeyBuilds);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, m| sdc_gui::ui::dialogs::draw(ui.ctx(), m), m);
    h.run_steps(2);
    h.get_by_label("Outputs");
    let builds = hot_calls(Hot::OutputKeyBuilds) - before;
    eprintln!("Rename Outputs builds: {builds}");
    assert_eq!(builds, 1);
    h.state_mut().clear_selection();
    h.run_steps(2);
    assert!(h.query_by_label("Outputs").is_none());
}

#[test]
fn an_open_texture_menu_visits_each_set_once() {
    use sdc_gui::model::{bulk::MenuAction, hot_calls, sets::views, Hot};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = pbr_landscape_sets(tmp.path(), PBR_SETS, "");
    m.select_item("landscape/p0000.png");
    m.select_all_visible();
    assert!(m.selected_items().len() >= 3 * PBR_SETS);
    let before = hot_calls(Hot::SetTotalVisits);
    let menu = m.item_menu();
    let visits = hot_calls(Hot::SetTotalVisits) - before;
    assert!(menu.iter().any(|e| e.action == MenuAction::RenameOutputs));
    eprintln!("texture menu over {PBR_SETS} sets visited {visits} views");
    assert_eq!(visits, views(&m).len() as u64);
}

#[test]
fn slot_commands_describe_the_slots_of_the_view_they_found() {
    use sdc_gui::model::sets::{slot_gives_of, views};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let m = support::many_sets(tmp.path(), BULK_SETS);
    let all = views(&m);
    let last = all.last().expect("the last set");
    let start = engine::sets::id_folds();
    let (by_view, calls, _) = counted(|| {
        (1..=8u8)
            .map(|n| slot_gives_of(&m, last, n))
            .collect::<Vec<_>>()
    });
    eprintln!("eight slots of the last of {BULK_SETS} sets: {calls} calls");
    assert!(
        by_view.iter().any(|g| g != "nothing"),
        "every slot is empty, so the text would not show a file name"
    );
    assert_eq!(engine::sets::id_folds(), start, "by view folded ids");
    assert!(
        calls <= SLOT_GIVES_CALLS,
        "{calls} calls, budget {SLOT_GIVES_CALLS}"
    );
}
// Measured 2026-12-20: 11 calls (the eight texts, their lists and the result vector). One more for margin.
const SLOT_GIVES_CALLS: u64 = 12;

/// Note RG7: an open slot menu lists the files of 10,000 other sets and 1,000 of its own set from the kept rows. A frame
/// with it open copies none of them; the submenus are closed, so nothing else reads them.
#[test]
fn an_open_slot_menu_copies_none_of_its_file_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::many_sets(tmp.path(), 10_000);
    let set = &mut m.sets[0];
    let diffuse = set.members[0].clone();
    set.members.extend(std::iter::repeat_n(diffuse, 1_000));
    let key = set.key.clone();
    m.invalidate_views();
    m.select_set(&key);
    let id = sdc_gui::model::sets::views(&m)[0].id.clone();
    let kind = sdc_gui::model::sets::SlotKind::Diffuse;
    let rows = m.slot_menu(&id, kind).len();
    assert!(rows > 11_000, "premise: {rows} rows");
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    let closed = *five_frames(&mut h).iter().max().unwrap();
    h.get_by_label("Diffuse thumbnail").click_secondary();
    app_harness::quiet(&mut h);
    h.get_by_label_contains("Link to a file in this set");
    let open = *five_frames(&mut h).iter().max().unwrap();
    eprintln!("a settled frame: {closed} calls, {open} with the slot menu open");
    assert!(
        open.saturating_sub(closed) <= SLOT_MENU_CALLS,
        "the open menu made {open} - {closed} calls, budget {SLOT_MENU_CALLS}"
    );
}
// Measured 2026-12-25: 45117 with the menu open, 44905 without, 212 for the menu; it made 33,270 with the rows copied.
// 212 * 1.10 = 233.2, rounded up to two significant figures.
const SLOT_MENU_CALLS: u64 = 240;

/// H22 (Note PJ3): the shader filter's popup counts the sets of every shader in one pass over the views, folding each
/// id against the search once, not once per shader. The counts are the ones `sets_with_shader` gives one by one.
#[test]
fn the_shader_popup_counts_every_shader_in_one_pass() {
    use engine::shader::Shader;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = pbr_landscape_sets(tmp.path(), SKIPPED_PBR_SETS, "");
    m.sets_filter.search = "landscape".into();
    let (one_by_one, before, _) =
        counted(|| Shader::ALL.map(|s| m.sets_with_shader(s.into())).to_vec());
    let (together, calls, _) = counted(|| m.sets_with_shaders(&Shader::ALL.map(Into::into)));
    eprintln!(
        "15 shader counts over {SKIPPED_PBR_SETS} sets: one by one {before} calls, in one pass {calls}"
    );
    assert_eq!(together, one_by_one);
    let landscape = Shader::ALL
        .iter()
        .position(|s| *s == Shader::PbrLandscape)
        .unwrap();
    assert_eq!(
        together[landscape], SKIPPED_PBR_SETS,
        "the PBR landscape sets are not counted, so the counts would not tell the passes apart"
    );
    assert!(
        before > 10_000,
        "the pass no longer costs, so this measures nothing"
    );
    assert!(
        calls <= SHADER_COUNT_CALLS,
        "{calls} calls, budget {SHADER_COUNT_CALLS}"
    );
}
// Measured 2026-12-20: 905 calls in one pass, 222,402 one shader at a time. 905 * 1.10 = 996, rounded up to 1,000.
const SHADER_COUNT_CALLS: u64 = 1_000;

/// H23 (Note PJ3): the Files drawer chooses what Show in Explorer reveals for every visible row each frame, and owns a
/// path only when the button is pressed.
#[test]
fn the_files_drawer_chooses_its_reveal_target_without_owning_a_path() {
    use sdc_gui::model::export::{Row, RowState};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::opened(tmp.path());
    let rows: Vec<Row> = (0..20)
        .map(|i| Row {
            also: false,
            job_key: format!("out/{i}.dds"),
            path: format!("src/{i}.png"),
            state: RowState::Queued,
            warnings: vec![],
        })
        .collect();
    for r in &rows {
        m.export
            .outputs
            .insert(r.job_key.clone(), format!("export/{}", r.job_key));
    }
    // The baseline owns both candidates (the recorded output before testing it, then the source), which is the cost
    // the borrowed path avoids, so the owning wrapper alone would understate it.
    let original = |r: &Row, is_file: &mut dyn FnMut(&std::path::Path) -> bool| {
        let output = m
            .export
            .outputs
            .get(&r.job_key)
            .map(std::path::PathBuf::from);
        output
            .filter(|p| is_file(p))
            .or_else(|| Some(std::path::PathBuf::from(&r.path)).filter(|p| is_file(p)))
    };
    // The recorded output is absent and the source is there, as for a file not written yet.
    let (owned, before, _) = counted(|| {
        rows.iter()
            .map(|r| original(r, &mut |p| p.starts_with("src")))
            .collect::<Vec<_>>()
    });
    let (borrowed, calls, _) = counted(|| {
        rows.iter()
            .map(|r| {
                m.row_reveal_path(r, &mut |p| p.starts_with("src"))
                    .is_some()
            })
            .collect::<Vec<_>>()
    });
    eprintln!("20 Files rows: owned paths {before} calls, borrowed {calls}");
    assert!(owned
        .iter()
        .all(|t| t.as_deref().is_some_and(|p| p.starts_with("src"))));
    let wrapped: Vec<_> = rows
        .iter()
        .map(|r| m.row_reveal_with(r, &mut |p| p.starts_with("src")))
        .collect();
    assert_eq!(
        wrapped, owned,
        "the owning wrapper chooses another target than the original"
    );
    assert!(borrowed.iter().all(|b| *b));
    assert!(
        m.export.outputs.contains_key(&rows[0].job_key),
        "the recorded output is missing"
    );
    assert!(
        before >= 40,
        "the owned paths no longer allocate, so this measures nothing: {before} calls"
    );
    // The one call is the list of answers the test collects.
    assert!(
        calls <= 1,
        "choosing the targets made {calls} allocation calls"
    );
}

/// PBR landscape sets in the JSON editor test.
const JSON_SETS: usize = 300;

/// H16 (Note PJ3): a warm JSON editor frame whose search matches none of 300 entries. The match list is made once for
/// the count and the rows, with the search folded once and each name tested before any path is built.
#[test]
fn a_warm_json_editor_search_stays_within_its_allocation_budget() {
    use eframe::egui;
    use egui_kittest::Harness;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = pbr_landscape_sets(tmp.path(), JSON_SETS, "");
    m.json_editor_open = true;
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(
            |ui, m: &mut sdc_gui::model::AppModel| sdc_gui::ui::json_editor::view(ui, m),
            m,
        );
    h.run();
    h.query_all_by_role(Role::TextInput).nth(1).unwrap().click();
    h.run();
    h.query_all_by_role(Role::TextInput)
        .nth(1)
        .unwrap()
        .type_text("zzz");
    h.run();
    assert!(
        h.query_by_label_contains(&format!("showing 0 of {JSON_SETS}"))
            .is_some(),
        "the editor does not list {JSON_SETS} entries, so the frame would not measure the search"
    );
    let calls: Vec<u64> = (0..5)
        .map(|_| {
            let ((), calls, _) = counted(|| {
                h.step();
            });
            calls
        })
        .collect();
    let largest = *calls.iter().max().unwrap();
    eprintln!("warm JSON editor frame with a search: calls {calls:?}, largest {largest} calls");
    assert!(
        largest <= JSON_SEARCH_FRAME_CALLS,
        "a warm JSON editor frame made {largest} allocation calls, budget {JSON_SEARCH_FRAME_CALLS}"
    );
}
// Measured 2026-12-20, 5 frames: 3337 calls (3338 in one); 8738 before the match list was shared and the search folded
// once. 3338 * 1.10 = 3672, rounded up to two significant figures.
const JSON_SEARCH_FRAME_CALLS: u64 = 3_700;

/// Undecided textures in the Review test, each a colour map that only asks for its type.
const REVIEW_ROWS: usize = 1_000;

/// H19 (Note PJ3): a settled Review frame over 1,000 undecided rows. A row builds no list of its decisions and looks
/// its texture up once, whichever layout draws it.
#[test]
fn a_settled_review_with_many_undecided_rows_stays_within_its_allocation_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    support::write_undecided_pngs(tmp.path(), REVIEW_ROWS);
    let mut m =
        support::opened_as_the_app(support::mod_folder(tmp.path()), tmp.path().join("export"));
    let undecided = m.undecided();
    assert!(undecided >= REVIEW_ROWS);
    m.open_review();
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    // Only the rows near the view are laid out (Note RZ2), so the heading tells that the list is whole.
    assert!(
        h.query_all_by_role(Role::Link).any(|n| n
            .accesskit_node()
            .label()
            .is_some_and(|l| l.starts_with("mystery_"))),
        "no undecided row is on screen, so the frame would not measure the rows"
    );
    h.get_by_label(&format!("Undecided ({undecided})"));
    // Three caches of Review read the disk again once a second (`REVIEW_JSON_TTL`). All of them do so in this frame, so
    // on a slow machine at most one of the next five does.
    std::thread::sleep(sdc_gui::model::review::REVIEW_JSON_TTL);
    let ((), refresh, _) = counted(|| h.step());
    let lookups = sdc_gui::model::hot_calls(sdc_gui::model::Hot::ItemLookups);
    let calls = five_frames(&mut h);
    let lookups = sdc_gui::model::hot_calls(sdc_gui::model::Hot::ItemLookups) - lookups;
    eprintln!("settled Review frame: calls {calls:?}, {refresh} when it reads the disk, {lookups} item lookups in 5 frames");
    assert!(
        refresh <= REVIEW_REFRESH_CALLS && calls.iter().all(|c| *c <= REVIEW_REFRESH_CALLS),
        "a Review frame that reads the disk made {refresh} allocation calls, budget {REVIEW_REFRESH_CALLS}"
    );
    assert!(
        calls.iter().filter(|c| **c > REVIEW_FRAME_CALLS).count() <= 1,
        "settled Review frames made {calls:?} allocation calls, budget {REVIEW_FRAME_CALLS}"
    );
    assert!(
        lookups <= REVIEW_LOOKUPS,
        "5 settled Review frames made {lookups} item lookups, budget {REVIEW_LOOKUPS}"
    );
}
// Measured 2026-12-29 with the shared summary (Note VA4), plus 10% rounded up to two significant figures.
// Five frames at 2,652 calls each, 31,179 on refresh and 240 item lookups across the five settled frames.
const REVIEW_FRAME_CALLS: u64 = 3_000;
const REVIEW_REFRESH_CALLS: u64 = 35_000;
const REVIEW_LOOKUPS: u64 = 270;

/// Items one settled Textures frame may visit in whole-list counts: the undecided link and the changed-on-disk row read
/// the filter counts and a stored count, so they scan nothing.
// Measured 2026-12-20: 0 items scanned in a frame; 2014 (two passes over 1,007 items) with the two counts made in the frame.
const TEXTURES_FRAME_SCANS: u64 = 0;

/// H14 (Note PJ3): a settled Textures frame over 1,000 undecided textures counts neither the undecided ones nor the
/// ones changed on disk with a pass over the items.
#[test]
fn a_settled_textures_frame_makes_no_pass_over_the_items() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    support::write_undecided_pngs(tmp.path(), REVIEW_ROWS);
    let m = support::opened_as_the_app(support::mod_folder(tmp.path()), tmp.path().join("export"));
    assert!(m.undecided() >= REVIEW_ROWS);
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    let before = sdc_gui::model::item_scans();
    for _ in 0..5 {
        h.step();
    }
    let scanned = sdc_gui::model::item_scans() - before;
    eprintln!("5 settled Textures frames over {REVIEW_ROWS}+ items: {scanned} items scanned");
    assert_eq!(
        scanned, TEXTURES_FRAME_SCANS,
        "settled Textures frames scanned items"
    );
    // The flag is a plain field, so a pass over it is not counted: the column must not count it itself, nor ask for
    // the count that scans.
    let column = include_str!("../src/ui/columns.rs");
    assert!(
        !column.contains("changed_on_disk).count()") && !column.contains(".undecided()"),
        "ui/columns.rs counts the items itself"
    );
}

/// H15 (Note PJ3): the panel of a skipped DDS reads the re-encode blocker for the items revision and checks whether the
/// output would be the source (three canonicalizations) at most once a second, not on every frame.
#[test]
fn a_settled_skipped_dds_panel_scans_and_checks_no_file() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    support::write_undecided_pngs(tmp.path(), REVIEW_ROWS);
    let root = support::mod_folder(tmp.path());
    support::bc1_dds(&root.join("landscape/plate.dds"));
    let mut m = support::opened_as_the_app(root, tmp.path().join("export"));
    m.select_item("landscape/plate.dds");
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    assert!(
        h.query_all_by_label("Re-encode this file").count() > 0,
        "the re-encode button is not on screen, so the frame would not measure it"
    );
    let (visits, same_file) = (
        h.state().model.reencode_blocker_visits(),
        sdc_gui::ui::settings_panel::same_file_calls(),
    );
    for _ in 0..5 {
        h.step();
    }
    let visits = h.state().model.reencode_blocker_visits() - visits;
    let same_file = sdc_gui::ui::settings_panel::same_file_calls() - same_file;
    eprintln!("5 settled frames of a skipped DDS panel: {visits} items visited, {same_file} same-file checks");
    assert_eq!(visits, 0, "the blocker was searched for again");
    // The button's accessible description needs the answer, so it is kept for a second: 2 checks in these 5 frames, 5 with
    // no cache.
    assert!(same_file <= 2, "{same_file} same-file checks in 5 frames");
}

/// SKIPPED_PBR_SETS sets with a complex-material _m and its export on, so Review lists one JSON file for each, opened
/// the way tests/cm_json.rs opens it.
fn cm_json_sets(tmp: &std::path::Path) -> sdc_gui::model::AppModel {
    let src = tmp.join("src/m");
    std::fs::create_dir_all(&src).unwrap();
    for n in 0..SKIPPED_PBR_SETS {
        image::ImageBuffer::from_fn(16, 16, |x, y| {
            image::Rgb([(x * 8) as u8, (y * 8) as u8, 90u8])
        })
        .save(src.join(format!("s{n:04}.png")))
        .unwrap();
        image::ImageBuffer::from_fn(16, 16, |x, y| {
            image::Rgba([(x * 8) as u8, (y * 8) as u8, 90u8, (40 + x) as u8])
        })
        .save(src.join(format!("s{n:04}_m.png")))
        .unwrap();
    }
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(tmp.join("export")),
        ..Default::default()
    };
    let mut m = sdc_gui::model::AppModel::new(settings, None, support::session());
    m.accept = engine::policy::AcceptSuggestions::High;
    m.open_folder(tmp.join("src"));
    support::idle(&mut m);
    support::choose_export(&mut m, tmp.join("export"));
    let ids: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .map(|v| v.id.clone())
        .collect();
    for id in &ids {
        m.set_cm_export(id, true);
    }
    support::idle(&mut m);
    m
}

/// H20 (Note PJ3): Review draws the JSON files it lists from the cached lines themselves, on every frame, not from a
/// copy of each line and its path.
#[test]
fn a_warm_review_json_read_copies_no_line() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let m = cm_json_sets(tmp.path());
    m.expire_review_json();
    let first = m.review_json();
    eprintln!("{} JSON lines", first.len());
    assert!(
        first.len() >= 100,
        "{} lines: too few for the copy to show",
        first.len()
    );
    let (copied, before, _) = counted(|| m.review_json());
    let (shared, after, _) = counted(|| m.review_json_shared());
    eprintln!(
        "warm read of {} lines: copied {before} calls, shared {after}",
        copied.len()
    );
    assert_eq!(*shared, copied);
    assert!(
        before as usize >= copied.len(),
        "the copy no longer allocates"
    );
    // Measured 2026-12-20: 304 calls copying 300 lines, 3 sharing them (the cache key).
    assert!(after <= 10, "the shared read made {after} allocation calls");
}

#[test]
fn expired_pbr_review_allocation_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = pbr_landscape_sets(tmp.path(), SKIPPED_PBR_SETS, "");
    support::choose_export(&mut m, tmp.path().join("export"));
    assert!(!m.review_json().is_empty());
    m.expire_review_json();
    let (_, calls, _) = counted(|| m.review_json_shared());
    eprintln!("expired PBR review: {calls} calls");
    // 2026-12-29, 300 PBR sets: 59042 calls in three runs, plus 1%.
    assert!(calls <= 59_633, "{calls} allocation calls");
}

/// Review prepares the JSON files again each second.
#[test]
fn an_expired_review_json_read_stays_within_its_allocation_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let m = cm_json_sets(tmp.path());
    let files = m.review_json().len();
    assert_eq!(files, SKIPPED_PBR_SETS);
    m.expire_review_json();
    let (_, calls, bytes) = counted(|| m.review_json_shared());
    eprintln!("expired read of {files} lines: {calls} calls, {bytes} bytes");
    assert!(calls <= EXPIRED_JSON_CALLS, "{calls} allocation calls");
}

/// Packed outputs the helper rows' pack lines are searched among.
const PACKED_JOBS: usize = 1_000;

/// H21 (Note PJ3): a helper row's AccessKit description and a tile's hover ask which packed outputs a source feeds. The
/// answer comes from one index of the packed outputs' sources, kept for the plan's revision, not from a scan of every
/// output with a path built for each of its sources.
#[test]
fn pack_lines_read_one_index_of_the_packed_sources() {
    use sdc_gui::model::items::ItemKind;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::pbr_opened(tmp.path());
    let packed = m
        .items
        .iter()
        .find(|i| i.kind == ItemKind::Packed)
        .cloned()
        .expect("the PBR set's packed output");
    let source_key = "landscape/rock01_roughness.png";
    // Other outputs packing other sources, three each (the owner's packed jobs have three).
    for n in 0..PACKED_JOBS {
        let mut other = packed.clone();
        other.key = format!("{}{n}", packed.key);
        other.job_key = format!("{}{n}", packed.job_key);
        let root = m.root.clone().unwrap();
        for (i, s) in other
            .job
            .as_mut()
            .and_then(|j| j.pack.as_mut())
            .expect("a pack plan")
            .sources
            .iter_mut()
            .enumerate()
        {
            s.path = if i == 0 && n % 10 == 0 {
                // Every tenth output packs the source asked about too, so its line has many outputs.
                root.join("landscape/rock01_roughness.png")
            } else {
                root.join(format!("landscape/other_{n}_{i}.png"))
            };
        }
        m.items.push(other);
    }
    m.invalidate_views();
    let item = m.item(source_key).expect("a packed source");
    let first = sdc_gui::ui::columns::tile_tooltip(&m, item, false);
    assert!(
        first.contains("Packed into pbr/landscape/rock01_rmaos.dds:"),
        "the pack line is missing: {first}"
    );
    // The hover of ten helper rows, after the first built the index.
    assert_eq!(
        first.matches("Packed into ").count(),
        PACKED_JOBS / 10 + 1,
        "the source is not in the outputs the fixture says"
    );
    let (_, calls, _) = counted(|| {
        for _ in 0..10 {
            std::hint::black_box(sdc_gui::ui::columns::tile_tooltip(&m, item, false));
        }
    });
    eprintln!("ten pack-line asks over {PACKED_JOBS} packed outputs: {calls} allocation calls");
    assert!(
        calls <= PACK_LINES_CALLS,
        "ten asks made {calls} allocation calls, budget {PACK_LINES_CALLS}"
    );
    // A plan that lands after the index was built: the other outputs go, and the line follows at once.
    m.items
        .retain(|i| i.kind != ItemKind::Packed || i.job_key == packed.job_key);
    m.invalidate_views();
    let item = m.item(source_key).expect("a packed source");
    let after = sdc_gui::ui::columns::tile_tooltip(&m, item, false);
    assert_eq!(
        after.matches("Packed into ").count(),
        1,
        "the index kept the outputs of the plan before: {after}"
    );
}
// Measured 2026-12-20: 2090 calls for ten asks of a source 101 outputs pack (the first builds the index, outside the
// count); 3110 with the output keys cloned out of the index, 320,270-odd with a scan per ask. 2090 * 1.10 = 2299, rounded
// up to 2,300.
const PACK_LINES_CALLS: u64 = 2_300;

/// PBR sets, every one of them in `[export] skip`, in the Review tests.
const SKIPPED_PBR_SETS: usize = 300;

// 2026-12-29, five runs at 47,694 calls. Add 1% and round up to five significant figures.
const EXPIRED_JSON_CALLS: u64 = 48_171;

/// H02 (Note PJ3): Review draws its "Recipe settings…" link by whether a PBR set exists, not by building the set the
/// link would open, which searches the skip list for a set that is not skipped.
#[test]
fn review_asks_for_a_recipe_set_without_searching_the_skip_list() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let skip: Vec<String> = (0..SKIPPED_PBR_SETS)
        .map(|i| format!("\"landscape/p{i:04}\""))
        .collect();
    let m = pbr_landscape_sets(
        tmp.path(),
        SKIPPED_PBR_SETS,
        &format!("[export]\nskip = [{}]\n", skip.join(", ")),
    );
    assert!(
        m.also_skipped("landscape/p0000"),
        "the skip list is not read"
    );
    let start = engine::sets::id_folds();
    let (found, before, _) = counted(|| m.recipe_set().is_some());
    let after_search = engine::sets::id_folds();
    let (has, calls, _) = counted(|| m.has_recipe_set());
    eprintln!(
        "recipe_set over {SKIPPED_PBR_SETS} skipped sets: {before} calls, has_recipe_set: {calls}"
    );
    assert!(found && has, "no PBR set was found");
    assert!(
        after_search - start > 1000,
        "recipe_set did not scan the skip list"
    );
    assert_eq!(
        engine::sets::id_folds(),
        after_search,
        "has_recipe_set folded ids"
    );
    assert!(before <= 1, "ASCII skip comparisons allocated");
    assert_eq!(calls, 0, "has_recipe_set allocated");
}

/// H20 through Review itself: five settled frames of Review over 300 JSON files copy no line of the cache, and the
/// footer builds no list of them.
#[test]
fn a_settled_review_over_many_json_files_copies_no_line() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = cm_json_sets(tmp.path());
    m.open_review();
    assert!(m.review_json_shared().len() >= 100, "too few JSON lines");
    let mut h = app_harness::harness(m);
    // The panel height the budget was measured at: a lower panel shows more of the tiles and set cards above it.
    sdc_gui::ui::bottom::restore_height(&h.ctx, 360.0);
    app_harness::quiet(&mut h);
    let before = sdc_gui::model::hot_calls(sdc_gui::model::Hot::JsonCopies);
    let calls = five_frames(&mut h);
    let copies = sdc_gui::model::hot_calls(sdc_gui::model::Hot::JsonCopies) - before;
    let largest = *calls.iter().max().unwrap();
    eprintln!("settled Review over {SKIPPED_PBR_SETS} JSON files: calls {calls:?}, {copies} copies of the lines");
    // Its one line says what is written: the JSON lines are drawn from the shared list.
    assert_eq!(sdc_gui::ui::review::footer_lines(), 1);
    assert_eq!(copies, 0, "Review copied the JSON lines");
    assert!(
        largest <= REVIEW_JSON_FRAME_CALLS,
        "a settled Review frame made {largest} allocation calls, budget {REVIEW_JSON_FRAME_CALLS}"
    );
}
// Measured 2026-12-20, 5 frames: 3314 calls in each; 3617 with the lines copied and listed each frame. The ceiling sits
// 2.6 percent over the measurement so that the old count fails it.
const REVIEW_JSON_FRAME_CALLS: u64 = 3_400;
/// H02 through Review itself: five settled frames of Review over 300 skipped PBR sets search the skip list for a recipe
/// set no time.
#[test]
fn a_settled_review_over_skipped_pbr_sets_searches_no_recipe_set() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let skip: Vec<String> = (0..SKIPPED_PBR_SETS)
        .map(|i| format!("\"landscape/p{i:04}\""))
        .collect();
    let mut m = pbr_landscape_sets(
        tmp.path(),
        SKIPPED_PBR_SETS,
        &format!("[export]\nskip = [{}]\n", skip.join(", ")),
    );
    m.open_review();
    m.review.as_mut().expect("Review is open").options_open = true;
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    assert!(
        h.query_all_by_label_contains("Recipe settings").count() > 0,
        "the link is not drawn, so the frame would not ask for the recipe set"
    );
    let before = sdc_gui::model::hot_calls(sdc_gui::model::Hot::RecipeSearches);
    for _ in 0..5 {
        h.step();
    }
    let searches = sdc_gui::model::hot_calls(sdc_gui::model::Hot::RecipeSearches) - before;
    assert_eq!(
        searches, 0,
        "Review searched for a recipe set {searches} times"
    );
}

/// Review SN2 (Note PA7): `set_editor::row` asks for a title per row each frame, so an empty row's and a linked row's
/// come from what is there already.
#[test]
fn set_editor_row_titles_do_not_allocate() {
    use sdc_gui::model::sets::{set_views, SlotKind, SlotLink, SlotShown};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let root = app_harness::demo(tmp.path());
    let m = support::opened_as_the_app(root, tmp.path().join("export"));
    let v = set_views(&m)
        .into_iter()
        .find(|v| v.id.ends_with("cobble"))
        .expect("the demo's PBR set");
    let link = SlotLink {
        path: r"textures\x\lacquer_coat.dds".into(),
        from: Some("x/lacquer".into()),
        from_short: Some("lacquer".into()),
        item: Some("x/lacquer_coat.png".into()),
        kind: Some(SlotKind::Subsurface),
        row: Some(SlotKind::Subsurface),
        title: "Coat colour + strength",
        broken: None,
    };
    for kind in SlotKind::ALL {
        for shown in [SlotShown::Empty, SlotShown::Linked(&link)] {
            let (title, calls, _) = counted(|| v.row_title(kind, &shown));
            assert_eq!(calls, 0, "{title} ({kind:?})");
        }
    }
}

#[test]
fn settled_mode_frames() {
    use engine::config::Target;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let root = app_harness::demo(tmp.path());
    let targets = tmp.path().join("targets");
    std::fs::create_dir(&targets).unwrap();
    std::fs::write(
        targets.join("Trial.toml"),
        include_str!("../../../targets/classic-skyrim.toml"),
    )
    .unwrap();
    std::fs::write(targets.join("Bad.toml"), "broken").unwrap();
    for (id, target) in [
        ("cs", Target::Cs),
        ("vanilla", Target::Vanilla),
        ("Trial", Target::Vanilla),
    ] {
        let mut m = support::opened_as_the_app(root.clone(), tmp.path().join("export"));
        m.targets_dir = Some(targets.clone());
        m.set_target_id(id.parse().unwrap());
        m.replan();
        support::idle_long(&mut m);
        assert_eq!(m.target, target);
        assert_eq!(
            m.type_mode().allows(engine::config::Format::Bc7),
            id != "Trial"
        );
        assert!(sdc_gui::model::bottom::problems(&m)
            .iter()
            .any(|p| p.text.contains("Bad.toml")));
        m.open_settings_tab();
        let mut h = app_harness::harness(m);
        app_harness::quiet(&mut h);
        h.get_by_label_contains("Mode (this project)");
        let calls = five_frames(&mut h);
        eprintln!("Mode {id}: {calls:?}");
        assert!(calls.into_iter().all(|n| n <= PANEL_FRAME_CALLS));
    }
}

#[test]
fn a_settled_frame_stays_within_its_allocation_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let root = app_harness::demo(tmp.path());
    let m = support::opened_as_the_app(root, tmp.path().join("export"));
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    assert!(
        h.query_by_label("stonewall.png").is_some(),
        "the demo project is not on screen: no \"stonewall.png\" row, so an empty frame would pass as a cheap one"
    );
    let frames: Vec<(u64, u64)> = (0..5)
        .map(|_| {
            let ((), calls, bytes) = counted(|| {
                h.step();
            });
            (calls, bytes)
        })
        .collect();
    let calls: Vec<u64> = frames.iter().map(|f| f.0).collect();
    let (largest, bytes) = frames.iter().copied().max_by_key(|f| f.0).unwrap();
    eprintln!("settled frame: calls {calls:?}, largest {largest} calls, {bytes} bytes");
    assert!(
        largest <= FRAME_CALLS,
        "a settled frame made {largest} allocation calls, budget {FRAME_CALLS}"
    );
    // The same app with a BC7 colour map selected and every texture group open (they start closed, Note LQ5), so the
    // frame draws the texture panel's rows, the BC7 weighting row and the Channel guard row among them (BC7-C42, the
    // merge review's M7). Same process, after the list frame, so the environment redirect is not raced.
    {
        let m = &mut h.state_mut().model;
        support::open_texture_groups(m);
        m.select_item(PANEL_KEY);
        // An unsaved edit, so Save is live as it was when ABOUT_EXTRA_CALLS was measured: the panel frame matches the
        // live keys and a frame under a dialog does not, so one live key more or less moves the difference by a call.
        let sets = m.sets_doc.as_mut().expect("the project's sets file");
        sets.set_order(&["no/such".to_string()]);
        assert!(m.save_pending());
    }
    app_harness::quiet(&mut h);
    h.get_by_label("Show only what differs from sdc-base");
    let guard = h
        .query_all_by_role_and_label(Role::CheckBox, "Channel guard A")
        .count();
    assert_eq!(
        guard, 1,
        "the Channel guard row is not drawn, so the panel frame would not measure it"
    );
    let calls: Vec<u64> = (0..5)
        .map(|_| {
            let ((), calls, _) = counted(|| {
                h.step();
            });
            calls
        })
        .collect();
    let largest = *calls.iter().max().unwrap();
    eprintln!("settled panel frame: calls {calls:?}, largest {largest} calls");
    assert!(
        largest <= PANEL_FRAME_CALLS,
        "a settled frame with the texture panel open made {largest} allocation calls, budget {PANEL_FRAME_CALLS}"
    );
    // The same frame with About Tessalith… open over it: the dialog's own frames, beyond what the panel frame costs.
    h.state_mut().model.dialog = Some(sdc_gui::model::Dialog::About);
    app_harness::quiet(&mut h);
    assert!(
        h.query_by_label(sdc_gui::ui::about::ABOUT_TITLE).is_some(),
        "the About dialog is not on screen, so its frame would not be measured"
    );
    let with_about: Vec<u64> = (0..5)
        .map(|_| {
            let ((), calls, _) = counted(|| {
                h.step();
            });
            calls
        })
        .collect();
    let extra = with_about.iter().max().unwrap().saturating_sub(largest);
    eprintln!("settled About frame: calls {with_about:?}, {extra} beyond the panel frame");
    assert!(
        extra <= ABOUT_EXTRA_CALLS,
        "the About dialog added {extra} allocation calls to a settled frame, budget {ABOUT_EXTRA_CALLS}"
    );
}

/// Sets in the plan-view tests: one texture each (the owner's FL8 load has 2,920 sets).
const PLAN_SETS: usize = 1_500;

/// What `planned` returns: the plan, its events, the session that planned it and the texture root.
type Planned = (
    engine::api::Plan,
    Vec<engine::events::EngineEvent>,
    engine::session::Session,
    std::path::PathBuf,
);

/// A plan over `n` one-file sets (`s0000.png`, ...), as the worker builds a `PlanView` from it.
fn planned(dir: &std::path::Path, n: usize) -> Planned {
    let files: Vec<String> = (0..n).map(|i| format!("s{i:04}.png")).collect();
    planned_files(dir, &files, "")
}

/// A plan over `files` (each a small image) under the `sdc.toml` text `toml`.
fn planned_files(dir: &std::path::Path, files: &[String], toml: &str) -> Planned {
    let root = dir.join("textures");
    std::fs::create_dir_all(&root).unwrap();
    for f in files {
        std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
        image::ImageBuffer::from_fn(4, 4, |x, y| image::Rgb([x as u8 * 9, y as u8 * 9, 90u8]))
            .save(root.join(f))
            .unwrap();
    }
    if !toml.is_empty() {
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
    }
    let mut req = engine::api::BatchRequest::new(
        vec![root.clone()],
        dir.join("export"),
        engine::config::Target::Cs,
    );
    req.recursive = true;
    let session = engine::session::Session::new().unwrap();
    let events = std::sync::Arc::new(engine::events::VecSink::default());
    let rep = engine::events::Reporter::new(events.clone(), "t");
    let plan = session
        .plan_and_keep(req, &rep, &engine::api::CancelToken::default())
        .unwrap();
    (plan, events.take(), session, root)
}

/// H13 (Note PM1): `PlanView::build` lowercases each item key once to sort, not once per comparison. (Two keys for
/// every comparison before: 2,998 calls over 1,500 items already in order.)
#[test]
fn a_plan_view_lowercases_each_sort_key_once() {
    use sdc_gui::model::{hot_calls, items::PlanView, Hot};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let (plan, events, session, root) = planned(tmp.path(), PLAN_SETS);
    let before = hot_calls(Hot::SortKeys);
    let (view, calls, _) = counted(|| PlanView::build(&plan, &events, &session, &root));
    let keys = hot_calls(Hot::SortKeys) - before;
    eprintln!(
        "PlanView::build over {} items: {keys} sort keys, {calls} allocation calls",
        view.items.len()
    );
    assert_eq!(view.items.len(), PLAN_SETS);
    assert_eq!(view.sets.len(), PLAN_SETS, "one resolved set each");
    assert_eq!(keys, view.items.len() as u64, "a sort key per item");
}

/// `PBR_SETS` landscape sets (a diffuse, a normal and a roughness map, decided in `sdc.toml`), planned, so each set has a
/// packed output.
const PBR_SETS: usize = 500;

fn pbr_plan(dir: &std::path::Path, n: usize) -> Planned {
    let names: Vec<String> = (0..n).map(|i| format!("landscape/p{i:04}")).collect();
    let files: Vec<String> = names
        .iter()
        .flat_map(|s| {
            [
                format!("{s}.png"),
                format!("{s}_normal.png"),
                format!("{s}_roughness.png"),
            ]
        })
        .collect();
    let toml: String = names
        .iter()
        .map(|s| {
            format!(
                "[files.\"{s}.png\"]\nsubtype = \"pbr_albedo\"\n[files.\"{s}_normal.png\"]\nsubtype = \"pbr_normal\"\n"
            )
        })
        .collect();
    planned_files(dir, &files, &toml)
}

/// H03 (Note PM1): a set's packed outputs are read from a bucket per set key, not by testing every item for each
/// resolved set. (1,000,000 item visits over 500 sets before.)
#[test]
fn a_plan_view_finds_a_sets_packed_outputs_without_visiting_every_item() {
    use sdc_gui::model::items::{ItemKind, PlanView};
    use sdc_gui::model::{hot_calls, Hot};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let (plan, events, session, root) = pbr_plan(tmp.path(), PBR_SETS);
    let before = hot_calls(Hot::PackedJoinVisits);
    let (view, calls, _) = counted(|| PlanView::build(&plan, &events, &session, &root));
    let visits = hot_calls(Hot::PackedJoinVisits) - before;
    let packed = view
        .items
        .iter()
        .filter(|i| i.kind == ItemKind::Packed)
        .count();
    eprintln!(
        "PlanView::build over {} items ({packed} packed) in {} sets: {visits} visits, {calls} allocation calls",
        view.items.len(),
        view.sets.len()
    );
    assert!(packed >= PBR_SETS, "{packed} packed items: a set has none");
    assert_eq!(view.sets.len(), PBR_SETS);
    // Note HS2: each set's members are its raw maps and its own packed output, sorted.
    for s in &view.sets {
        let id = s.key.rsplit('/').next().unwrap();
        let want: Vec<String> = ["", "_normal", "_rmaos", "_roughness"]
            .iter()
            .map(|x| {
                format!(
                    "landscape/{id}{x}{}",
                    if *x == "_rmaos" { "" } else { ".png" }
                )
            })
            .collect();
        assert_eq!(s.members, want, "{}", s.key);
    }
    assert!(
        calls <= PLAN_VIEW_CALLS,
        "PlanView::build made {calls} allocation calls, budget {PLAN_VIEW_CALLS}"
    );
    // At least one visit per packed item: the counter must see the join, so a build that never counts it fails too.
    assert!(
        (packed as u64..=2 * packed as u64).contains(&visits),
        "{visits} item visits for {packed} packed items"
    );
}
// Measured 2026-12-20: 211,127 calls over 500 PBR sets (2,000 items). 211127 * 1.10 = 232240, rounded up to three figures.
const PLAN_VIEW_CALLS: u64 = 233_000;

/// H04 (Note PM1): a cold set-view rebuild joins each set to its sets-doc entry through one folded index, not by
/// folding ids across the entries and the views for every set. Every set has a matching entry here.
#[test]
fn a_cold_set_view_rebuild_joins_entries_through_an_index() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::many_sets(tmp.path(), PLAN_SETS);
    let ids: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .map(|v| v.id.clone())
        .collect();
    let doc = m.sets_doc.as_mut().expect("the project's sets file");
    for id in &ids {
        doc.create_set(id);
    }
    m.invalidate_views();
    let (views, calls, _) = counted(|| sdc_gui::model::sets::views(&m));
    eprintln!(
        "cold views over {} sets with matching entries: {calls} allocation calls",
        views.len()
    );
    assert_eq!(views.len(), PLAN_SETS);
    assert!(
        calls <= COLD_VIEWS_CALLS,
        "a cold set-view rebuild made {calls} allocation calls, budget {COLD_VIEWS_CALLS}"
    );
}
// Measured 2026-12-20: 136,563 calls over 1,500 sets (13,629,062 with the ids folded across the entries and views for each
// set). 136563 * 1.10 = 150219, rounded up to three figures.
const COLD_VIEWS_CALLS: u64 = 151_000;

/// H18 (Note PM1): a plan that lands over a selection of 500 sets keeps or drops each selected set without searching the
/// plan's sets for it. (125,251 sets visited by `has_card` before: 500 * 501 / 2 and the active set's own check.)
#[test]
fn a_landing_prunes_a_set_selection_without_searching_the_sets_per_key() {
    use sdc_gui::model::{hot_calls, Hot};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = pbr_landscape_sets(tmp.path(), PBR_SETS, "");
    let first = m.sets[0].key.clone();
    m.select_set(&first);
    m.select_all_visible();
    assert_eq!(m.selected_sets().len(), PBR_SETS, "every set is selected");
    let before = hot_calls(Hot::SetKeyScans);
    m.replan();
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    let visited = hot_calls(Hot::SetKeyScans) - before;
    eprintln!("prune over {PBR_SETS} selected sets: {visited} sets visited");
    assert_eq!(m.selected_sets().len(), PBR_SETS, "the selection survives");
    // The one visit is the landing's own has_card for the active set, which stays.
    assert_eq!(
        visited, 1,
        "{visited} sets visited: a selected set was looked up by key"
    );
}

/// Undecided textures in the bulk Apply test.
const APPLY_KEYS: usize = 2_000;

/// H07 (Note PM2): a bulk type Apply over 2,000 selected textures tests each supplied key against the selection once,
/// not against every key of it and of the answer so far.
#[test]
fn a_bulk_type_apply_tests_each_key_once() {
    use sdc_gui::model::{hot_calls, Hot};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    support::write_undecided_pngs(tmp.path(), APPLY_KEYS);
    let mut m =
        support::opened_as_the_app(support::mod_folder(tmp.path()), tmp.path().join("export"));
    m.select_all_visible();
    let keys = m.selected_undecided();
    assert!(
        keys.len() >= APPLY_KEYS,
        "{} undecided selected",
        keys.len()
    );
    let before = hot_calls(Hot::KeyTests);
    m.decide_many(&keys, engine::config::Subtype::Diffuse);
    let tests = hot_calls(Hot::KeyTests) - before;
    eprintln!("Apply to {} keys: {tests} key tests", keys.len());
    assert_eq!(
        tests,
        keys.len() as u64,
        "one membership probe per key, each type check passing"
    );
}

/// H05 (Note PM1): the Sets pill counts and a No JSON list look each set up among the document's complex-material
/// exports through one folded set of ids, not by folding ids across the entries for every set.
#[test]
fn the_sets_counts_and_a_no_json_list_look_exports_up_through_one_index() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::many_sets(tmp.path(), PLAN_SETS);
    let ids: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .map(|v| v.id.clone())
        .collect();
    let doc = m.sets_doc.as_mut().expect("the project's sets file");
    for id in &ids {
        doc.create_set(id);
    }
    // Two sets export a complex-material JSON; the others write none.
    doc.set_cm_export(&ids[0], true);
    doc.set_cm_export(&ids[1], true);
    m.invalidate_views();
    let _ = m.visible_sets();
    // The open shader popup asks every frame, with No JSON off: it reads no export.
    let (_, popup_calls, _) =
        counted(|| m.sets_with_shaders(&[engine::shader::Shader::Pbr.into()]));
    let (counts, count_calls, _) = counted(|| m.set_counts());
    m.sets_filter.no_json = true;
    let (list, list_calls, _) = counted(|| m.visible_sets());
    // The export set is read once per unchanged document: with No JSON on, the popup and the counts find it kept.
    let (_, popup_on_calls, _) =
        counted(|| m.sets_with_shaders(&[engine::shader::Shader::Pbr.into()]));
    m.sets_filter.ready = false;
    m.sets_filter.attention = false;
    let (on_counts, on_calls, _) = counted(|| m.set_counts());
    assert_eq!(on_counts.no_json, counts.no_json);
    assert!(
        popup_on_calls <= POPUP_ON_CALLS && on_calls <= COUNTS_ON_CALLS,
        "No JSON on: the popup made {popup_on_calls} allocation calls (budget {POPUP_ON_CALLS}), the counts {on_calls} (budget {COUNTS_ON_CALLS})"
    );
    eprintln!(
        "counts {counts:?} over {} sets: {count_calls} allocation calls; No JSON list of {}: {list_calls}; shader popup: {popup_calls}; No JSON on: popup {popup_on_calls}, counts {on_calls}",
        ids.len(),
        list.len()
    );
    assert_eq!(
        counts.no_json,
        PLAN_SETS - 2,
        "the two exporting sets write a JSON"
    );
    assert_eq!(
        list.len(),
        counts.no_json,
        "a count is what its click shows"
    );
    assert!(
        count_calls <= SET_COUNTS_CALLS,
        "the pill counts made {count_calls} allocation calls, budget {SET_COUNTS_CALLS}"
    );
    assert!(
        popup_calls <= SHADER_POPUP_CALLS,
        "the shader popup made {popup_calls} allocation calls, budget {SHADER_POPUP_CALLS}"
    );
    assert!(
        list_calls <= NO_JSON_LIST_CALLS,
        "the No JSON list made {list_calls} allocation calls, budget {NO_JSON_LIST_CALLS}"
    );
}
// Measured 2026-12-20 over 1,500 sets: 10,514 calls for the counts and 10,525 for the list; 6,754,503 and 6,754,514 with the
// ids folded across the entries for every set. Each is the measured count times 1.10, rounded up to three figures.
// With No JSON on the popup folds each set's id once (4,501 calls) and the counts do twice (9,003); the export set itself is
// read once per document. 10,512 and 27,036 when it was built for every call. Measured times 1.10, rounded up.
const POPUP_ON_CALLS: u64 = 5_000;
const COUNTS_ON_CALLS: u64 = 10_000;
const SET_COUNTS_CALLS: u64 = 11_600;
// Re-measured 2026-12-20, 5 runs: the No JSON list of 1,498 sets makes 4514 calls in all five (the counts, 10515, stay under
// SET_COUNTS_CALLS: 10515 * 1.10 = 11567 rounds up to 12,000, above its 11,600, so that one is kept). 4514 * 1.10 = 4965,
// rounded up to two significant figures (Note PN). POPUP_ON_CALLS (4501) and COUNTS_ON_CALLS (9003) re-measure to the same
// 5,000 and 10,000.
const NO_JSON_LIST_CALLS: u64 = 5_000;
// Measured 2026-12-20: 1 call for the popup's count with No JSON off (the counts vector; 2 while the off filter still built an Arc, 6,012 when the export set was built for every count).
// Re-measured 2026-12-20, 5 runs: 1 call in all five. 1 * 1.10 = 1.1, rounded up to a whole call (Note PN).
const SHADER_POPUP_CALLS: u64 = 2;

/// No-set keys in the no-set test (the sweep's case: a hundred names).
const NO_SET_KEYS: usize = 100;

/// H06 (Note PM1): `is_no_set`, asked for every item a frame draws, folds the item's path once and looks it up among the
/// folded no-set keys, instead of folding every key for every item. Twenty items that match no key.
#[test]
fn is_no_set_folds_the_item_once_not_every_key() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::opened(tmp.path());
    let doc = m.sets_doc.as_mut().expect("the project's sets file");
    for i in 0..NO_SET_KEYS {
        doc.set_no_set(&format!("Elsewhere/Skip{i:03}.png"), true);
    }
    assert!(
        m.is_no_set("elsewhere/skip007.png"),
        "a listed key is in no set"
    );
    let items: Vec<String> = (0..20).map(|i| format!("folder/x{i}.png")).collect();
    let (hits, calls, _) = counted(|| items.iter().filter(|k| m.is_no_set(k)).count());
    eprintln!(
        "is_no_set over {} items and {NO_SET_KEYS} keys: {calls} allocation calls",
        items.len()
    );
    assert_eq!(hits, 0);
    assert!(
        calls <= 4 * items.len() as u64,
        "{calls} allocation calls for {} items: a key is folded for each item",
        items.len()
    );
}

/// Added files that no item has, and shared files that one does, in the references test.
const ABSENT_REFS: usize = 100;
const SHARED_REFS: usize = 10;

/// H17 (Note PM1): a cold set-view rebuild finds the item a set's `add`, `remove` and `share` lines name through one index
/// of the plan's items, built when a line first needs it, not by folding every item's key for every line.
#[test]
fn set_lines_find_their_items_through_one_index() {
    use sdc_gui::model::sets::{views, Missing};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = pbr_landscape_sets(tmp.path(), PBR_SETS, "");
    let ids: Vec<String> = views(&m).iter().map(|v| v.id.clone()).collect();
    let doc = m.sets_doc.as_mut().expect("the project's sets file");
    for (i, id) in ids.iter().take(ABSENT_REFS).enumerate() {
        doc.add_member(id, &format!("absent/F{i:03}.png"));
    }
    // A share names an item of another set, under the spelling of a `[files]` key (any case, extension optional).
    for (i, id) in ids.iter().skip(ABSENT_REFS).take(SHARED_REFS).enumerate() {
        doc.add_share(id, &format!("Landscape/P{:04}_Normal", 400 + i));
    }
    m.invalidate_views();
    let (all, calls, _) = counted(|| views(&m));
    eprintln!("cold views with {ABSENT_REFS} absent and {SHARED_REFS} shared lines: {calls} allocation calls");
    for (i, id) in ids.iter().take(ABSENT_REFS).enumerate() {
        let v = all.iter().find(|v| &v.id == id).unwrap();
        let want = Missing::File(format!("absent/F{i:03}.png"));
        assert!(v.missing.contains(&want), "{id}: {:?}", v.missing);
    }
    for (i, id) in ids.iter().skip(ABSENT_REFS).take(SHARED_REFS).enumerate() {
        let v = all.iter().find(|v| &v.id == id).unwrap();
        let want = format!("landscape/p{:04}_normal.png", 400 + i);
        assert_eq!(v.shared_helpers, [want], "{id}");
    }
    assert!(
        calls <= SET_LINES_CALLS,
        "a cold set-view rebuild made {calls} allocation calls, budget {SET_LINES_CALLS}"
    );
}
// Measured 2026-12-20 over 500 PBR sets with 110 lines: 63,845 calls (987,344 with every item's key folded for each line).
// 63845 * 1.10 = 70230, rounded up to three figures.
const SET_LINES_CALLS: u64 = 70_300;

/// Undecided textures selected in the bulk type card test.
const CARD_KEYS: usize = 600;

/// H11 (Note PM2): a settled bulk frame with the type picker closed looks no texture up: which types every selected
/// texture is offered is worked out when the BulkView rebuilds, not per frame. (Ten types over 600 textures, 6,000 lookups a frame before.)
#[test]
fn a_closed_bulk_type_picker_looks_no_texture_up() {
    use sdc_gui::model::{hot_calls, Hot};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    support::write_undecided_pngs(tmp.path(), CARD_KEYS);
    let mut m =
        support::opened_as_the_app(support::mod_folder(tmp.path()), tmp.path().join("export"));
    m.select_all_visible();
    assert!(m.selected_undecided().len() >= CARD_KEYS);
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    assert!(
        h.query_by_label_contains("What kind are these").is_some(),
        "the bulk type card is not on screen, so the frames would not measure it"
    );
    let before = hot_calls(Hot::ItemLookups);
    for _ in 0..5 {
        h.step();
    }
    let lookups = hot_calls(Hot::ItemLookups) - before;
    eprintln!("5 settled bulk frames over {CARD_KEYS} undecided textures: {lookups} item lookups");
    assert!(
        lookups <= BULK_CARD_LOOKUPS,
        "{lookups} item lookups in 5 frames"
    );
}
// Measured 2026-12-20, 5 frames: 180 lookups in all (36 a frame, none of them the card's); 99,185 with the picker's groups
// built every frame. 180 * 1.10 = 198, rounded up to two significant figures.
const BULK_CARD_LOOKUPS: u64 = 200;

/// H10 (Note PM1): a warm JSON editor frame over 300 entries that each hold one error finds a set's errors and the
/// entries with an error through folded buckets made with the editor's cache, not by folding ids across every error for
/// every entry (the list of error spots and each entry's own lines).
#[test]
fn a_warm_json_editor_frame_with_an_error_on_every_entry_stays_within_its_allocation_budget() {
    use eframe::egui;
    use egui_kittest::Harness;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = pbr_landscape_sets(tmp.path(), JSON_SETS, "");
    let ids: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .map(|v| v.id.clone())
        .collect();
    // Two features that cannot both be on block the export of the set that has them.
    m.edit_docs("Seed feature clashes", None, true, move |_, d| {
        for id in &ids {
            d.set_value(id, "hair", Some(serde_json::json!(true)));
            d.set_value(id, "glint_on", Some(serde_json::json!(true)));
        }
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    m.json_editor_open = true;
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(
            |ui, m: &mut sdc_gui::model::AppModel| sdc_gui::ui::json_editor::view(ui, m),
            m,
        );
    h.run();
    assert!(
        h.query_by_label_contains(&format!("{JSON_SETS} errors"))
            .is_some()
            || h.query_by_label_contains(&format!("{JSON_SETS} error"))
                .is_some(),
        "the editor does not show an error on every entry, so the frame would not measure them"
    );
    let calls: Vec<u64> = (0..5)
        .map(|_| {
            let ((), calls, _) = counted(|| {
                h.step();
            });
            calls
        })
        .collect();
    let largest = *calls.iter().max().unwrap();
    eprintln!(
        "warm JSON editor frame, an error on every entry: calls {calls:?}, largest {largest} calls"
    );
    assert!(
        largest <= JSON_ERRORS_FRAME_CALLS,
        "a warm JSON editor frame made {largest} allocation calls, budget {JSON_ERRORS_FRAME_CALLS}"
    );
}
// Measured 2026-12-20, 5 frames: 95,768 calls in each; 906,676 with the errors found by folding ids across them for each
// entry. 95768 * 1.10 = 105345, rounded up to three figures.
const JSON_ERRORS_FRAME_CALLS: u64 = 105_400;

/// H11 (Note PM2): with a type picked, a settled bulk frame still asks no texture which types it is offered and copies no
/// key list: the answer is kept with the cached view and the pick is compared with the selection in place.
#[test]
fn a_settled_bulk_frame_with_a_picked_type_looks_no_texture_up_and_copies_no_keys() {
    use sdc_gui::model::{hot_calls, Hot};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    support::write_undecided_pngs(tmp.path(), CARD_KEYS);
    let mut m =
        support::opened_as_the_app(support::mod_folder(tmp.path()), tmp.path().join("export"));
    m.select_all_visible();
    let n = m.selected_undecided().len();
    assert!(n >= CARD_KEYS);
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    h.get_by_label(&format!("Type for {n} textures")).click();
    h.run();
    h.get_by_label("Height (parallax)").scroll_to_me();
    h.run();
    h.get_by_label("Height (parallax)").click();
    h.run();
    app_harness::quiet(&mut h);
    assert!(
        !h.get_by_label(&format!("Apply to {n}"))
            .accesskit_node()
            .is_disabled(),
        "the pick is not stored, so the frames would not measure it"
    );
    let before = hot_calls(Hot::ItemLookups);
    let calls = five_frames(&mut h);
    let lookups = hot_calls(Hot::ItemLookups) - before;
    let largest = *calls.iter().max().unwrap();
    eprintln!("5 bulk frames with a pick over {n} textures: {lookups} lookups, calls {calls:?}");
    assert!(
        lookups <= BULK_CARD_LOOKUPS,
        "{lookups} item lookups in 5 frames"
    );
    assert!(
        largest <= BULK_PICKED_FRAME_CALLS,
        "a settled bulk frame with a pick made {largest} allocation calls, budget {BULK_PICKED_FRAME_CALLS}"
    );
}
// Measured 2026-12-20, 5 frames: 2,767 calls in each (3,180 item lookups in all with the answer asked of each texture every
// frame, 180 now). 2767 * 1.10 = 3044, rounded up to two significant figures.
const BULK_PICKED_FRAME_CALLS: u64 = 3_100;

/// The members no slot row shows in the large-set test.
const EXTRAS: usize = 500;

/// Note RJ17, RJ12: a set with 500 members no slot row shows. A settled editor frame looks each up a fixed number of times,
/// not once for each of the others to tell equal names apart, and the open Remove member submenu asks for each entry
/// without a copy of the set.
#[test]
fn a_set_with_many_members_under_its_rows_asks_for_each_a_few_times() {
    use sdc_gui::model::{hot_calls, Hot};
    use std::fmt::Write as _;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let root = tmp.path().join("textures");
    std::fs::create_dir_all(root.join("armor")).unwrap();
    let extras: Vec<String> = (0..EXTRAS)
        .map(|i| format!("armor/worn{i:03}.png"))
        .collect();
    let mut toml = String::new();
    for f in extras.iter().map(String::as_str).chain(["armor/steel.png"]) {
        std::fs::write(root.join(f), support::png_4x4()).unwrap();
        let _ = write!(toml, "[files.\"{f}\"]\nsubtype = \"diffuse\"\n");
    }
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    let mut m = support::opened_as_the_app(root, tmp.path().join("export"));
    m.edit_docs("t", None, true, |_, s| {
        for f in &extras {
            s.add_member("armor/steel", f);
        }
    });
    support::idle(&mut m);
    let v = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == "armor/steel")
        .expect("the steel set");
    assert_eq!(v.members.len(), EXTRAS + 1, "premise");
    m.select_set(&v.key);
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    let last = format!("worn{:03}.png size", EXTRAS - 1);
    h.get_by_role_and_label(Role::ComboBox, &last);
    let before = hot_calls(Hot::ItemLookups);
    for _ in 0..5 {
        h.step();
    }
    let lookups = (hot_calls(Hot::ItemLookups) - before) as usize;
    eprintln!("5 editor frames over {EXTRAS} members under the rows: {lookups} item lookups");
    assert!(
        lookups <= MANY_MEMBERS_LOOKUPS,
        "{lookups} item lookups in 5 frames"
    );

    let sets = support::panel(&h.ctx, "sets");
    h.query_all_by_label("armor/steel")
        .find(|n| sets.contains(n.rect().center()))
        .expect("the set's card")
        .click_secondary();
    h.run_steps(12);
    let closed = *five_frames(&mut h).iter().max().unwrap();
    h.get_by_label_contains("Remove member").click();
    h.run_steps(12);
    let entry = format!("worn{:03}.png", EXTRAS - 1);
    assert!(
        h.query_all_by_role_and_label(Role::Button, &entry).count() > 0,
        "the submenu is not open, so the frames would not measure it"
    );
    let open = *five_frames(&mut h).iter().max().unwrap();
    eprintln!("the open Remove member submenu: {open} calls a frame, {closed} without it");
    let each = open.saturating_sub(closed) as usize / EXTRAS;
    assert!(
        each <= REMOVE_ENTRY_CALLS,
        "{each} allocation calls for each entry of the open submenu"
    );
}
// Measured 2026-12-25, 5 frames: 17,565 lookups (about 7 a member and frame); 1,270,065 with each member compared with all
// the others. 17565 * 1.10 = 19322, rounded up to two significant figures.
const MANY_MEMBERS_LOOKUPS: usize = 20_000;
// Measured 2026-12-26: 6 to 10 calls for each entry, because it is the small difference of two frames of 1.8 million calls;
// 1,544 with the set's view copied for each, which is what this limit has to catch.
const REMOVE_ENTRY_CALLS: usize = 50;

/// A Meshes frame's own harness: the view alone, with the system fonts as the app has them.
fn meshes_harness(
    m: sdc_gui::model::meshes::MeshesModel,
) -> egui_kittest::Harness<'static, sdc_gui::model::meshes::MeshesModel> {
    egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1100.0, 800.0))
        .build_ui_state(
            |ui, m: &mut sdc_gui::model::meshes::MeshesModel| sdc_gui::ui::meshes::show(ui, m),
            m,
        )
}

fn mesh_mod(id: i64, name: &str, kind: i32) -> modscan::store::ModRow {
    modscan::store::ModRow {
        id,
        name: name.into(),
        kind,
        priority: 0,
        derived: false,
        nifs: 1,
    }
}

fn mesh_nif(copy_id: i64, path: &str) -> modscan::store::NifRow {
    modscan::store::NifRow {
        copy_id,
        path: path.into(),
        wins: true,
        overridden_by: None,
        n_copies: 1,
        derived: false,
        le_mesh: false,
        problem: None,
        patched_in_game: false,
    }
}

/// A shape card with four texture slots, `textures/{block}_{slot}.dds`.
fn mesh_card(block: u32) -> modscan::store::ShapeView {
    modscan::store::ShapeView {
        block,
        name: Some(format!("Shape{block}").into()),
        kind: "BSTriShape".into(),
        shader_kind: 1,
        shader_type: Some(1),
        slsf1: Some(0x8000_0101),
        slsf2: Some(0x21),
        textures: (0..4)
            .map(|s| Some(format!("textures/{block}_{s}.dds")))
            .collect(),
        raw: vec![None; 4],
        alpha_flags: None,
        alpha_threshold: None,
        params: None,
        skinned: true,
        vertex_desc: None,
        num_vertices: Some(120),
        num_triangles: Some(80),
        index3d: Some(block),
    }
}

// Measured 2026-12-20 (hot-path plan Task 3), 5 frames each, the same count in every frame: 2,482 calls for the list and
// 3,065 for the cards. On the tree before the change the list frame made 6,145 (33 paths fitted, an origin scan per
// row) and the cards frame 3,165 (a winner line per resolved slot, 5 calls a card). 2,482 * 1.10 = 2,730 and
// 3,065 * 1.10 = 3,372, each rounded up to two significant figures.
const MESHES_LIST_FRAME_CALLS: u64 = 2_800;
const MESHES_CARDS_FRAME_CALLS: u64 = 3_400;

/// The Meshes list (30-odd long paths over 3,000 origins, the BSAs last) and its shape cards (20 cards, four resolved
/// slots each, every Details header closed): a settled frame fits no path, scans no origin list and builds no winner
/// line. The two columns are measured apart: Edit shows only the cards.
#[test]
fn a_settled_meshes_frame_with_cards_stays_within_its_allocation_budget() {
    use modscan::store::{TexResolution, KIND_BSA};
    use sdc_gui::model::meshes::MeshesModel;
    let measure = |h: &mut egui_kittest::Harness<'static, MeshesModel>| -> Vec<u64> {
        (0..5)
            .map(|_| {
                let ((), calls, _) = counted(|| {
                    h.step();
                });
                calls
            })
            .collect()
    };
    let mut m = MeshesModel::empty();
    let mods: Vec<_> = (0..2_900)
        .map(|i| mesh_mod(i + 1, &format!("mod{i:04}"), 1))
        .chain((0..100).map(|i| mesh_mod(2_901 + i, &format!("bsa{i:03}"), KIND_BSA)))
        .collect();
    m.set_mods(mods);
    let long = "a_very_long_folder_name/".repeat(5);
    m.winners = std::sync::Arc::new(
        (0..100)
            .map(|i| {
                (
                    mesh_nif(i + 1, &format!("meshes/{long}rock{i:02}.nif")),
                    format!("bsa{i:03}"),
                )
            })
            .collect(),
    );
    let mut h = meshes_harness(m);
    h.run();
    let drawn = h.query_all_by_role_and_label(Role::Label, "BSA").count();
    assert!(drawn >= 20, "only {drawn} rows with a BSA chip are drawn");
    let list = measure(&mut h);
    let largest = *list.iter().max().unwrap();
    eprintln!("settled Meshes list frame ({drawn} rows): calls {list:?}, largest {largest} calls");
    assert!(
        largest <= MESHES_LIST_FRAME_CALLS,
        "a settled Meshes list frame made {largest} allocation calls, budget {MESHES_LIST_FRAME_CALLS}"
    );
    // The cards: the selected NIF's shapes in the column.
    let m = h.state_mut();
    m.nifs = std::sync::Arc::new(vec![mesh_nif(7, "meshes/x.nif")]);
    m.selected_mod = Some(1);
    m.selected_nif = Some(7);
    m.shapes = (0..20).map(|i| mesh_card(10 + i)).collect();
    m.shapes_col = true;
    for b in 10..30 {
        for s in 0..4 {
            m.resolved.insert(
                format!("textures/{b}_{s}.dds"),
                TexResolution::Found {
                    origin: "mod0001".into(),
                    n_copies: 2,
                },
            );
        }
    }
    h.run();
    let cards = h
        .query_all_by_label_contains("Details of NIF block")
        .count();
    assert!(
        cards >= 3,
        "only {cards} cards with a Details header are drawn"
    );
    let frames = measure(&mut h);
    let largest = *frames.iter().max().unwrap();
    eprintln!(
        "settled Meshes cards frame ({cards} cards): calls {frames:?}, largest {largest} calls"
    );
    assert!(
        largest <= MESHES_CARDS_FRAME_CALLS,
        "a settled Meshes cards frame made {largest} allocation calls, budget {MESHES_CARDS_FRAME_CALLS}"
    );
}

/// Note PX: the export blocks are asked for many times a frame. Comparing their key, the Also folders' names included,
/// allocates nothing.
#[test]
fn cached_export_blocks_with_an_also_tick_do_not_allocate() {
    use sdc_gui::model::pbr_export::export_blocks;
    // A model with no scan database, as in `an_idle_cs_cards_lookup_does_not_copy_the_settings`.
    let tmp = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(tmp.path());
    m.set_also_location(&tmp.path().join("mods"));
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    m.set_also_settings(|c| c.names.vanilla = Some("Custom vanilla".into()));
    assert!(m.also_on());
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let first = export_blocks(&m);
    let (second, calls, _) = counted(|| export_blocks(&m));
    assert!(std::sync::Arc::ptr_eq(&first, &second), "recomputed");
    assert_eq!(calls, 0, "a cached list allocated");
}

// Measured 2026-12-27: 2191 and 2341 calls. 2341 * 1.10 = 2575, rounded up to two significant figures.
const GROUP_MENU_CALLS: u64 = 2_600;

/// The open "Move to group" menu asks for its entries every frame: each set, member and selected id is folded a fixed
/// number of times, not once per pair.
#[test]
fn the_group_menu_entries_fold_each_set_a_few_times() {
    use sdc_gui::model::{bulk::MenuAction, set_groups::GroupTarget};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::many_sets(tmp.path(), 300);
    let ids: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .map(|v| v.id.clone())
        .collect();
    m.move_to_group(&ids[..100], GroupTarget::New("Big".into()))
        .expect("grouped");
    assert_eq!(m.groups()[0].sets.len(), 100, "premise");
    // 50 sets in no group, then every set of the group.
    for (sel, group_off, none_off) in [(&ids[100..150], false, true), (&ids[..100], true, false)] {
        m.group_entries(sel); // warm the views
        let (menu, calls, _) = counted(|| m.group_entries(sel));
        eprintln!(
            "group_entries for {} of 300 sets: {calls} allocation calls",
            sel.len()
        );
        let off = |a: MenuAction| {
            menu.iter()
                .find(|e| e.action == a)
                .unwrap()
                .disabled
                .is_some()
        };
        assert_eq!(off(MenuAction::ToGroup("Big".into())), group_off);
        assert_eq!(off(MenuAction::ToNoGroup), none_off);
        assert!(
            calls <= GROUP_MENU_CALLS,
            "{calls} calls, budget {GROUP_MENU_CALLS}"
        );
    }
}

/// The words of the DDS files Re-encode leaves out are made with the bulk view, not by each frame.
#[test]
fn a_still_frame_words_no_left_out_dds_file() {
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let textures = tmp.path().join("textures");
    std::fs::create_dir_all(&textures).unwrap();
    let mut toml = "[files]\n".to_string();
    let mut bytes = b"DDS ".to_vec();
    bytes.extend_from_slice(&[0; 124]);
    for n in ["a", "b"] {
        std::fs::write(textures.join(format!("{n}.dds")), &bytes).unwrap();
        std::fmt::Write::write_fmt(&mut toml, format_args!("\"{n}.dds\" = \"bad\"\n")).unwrap();
    }
    std::fs::write(textures.join("sdc.toml"), toml).unwrap();
    let mut m = support::opened_as_the_app(textures, tmp.path().join("export"));
    m.click_item("a.dds", false, false);
    m.click_item("b.dds", true, false);
    assert_eq!(m.bulk_view().reencode.2.len(), 2, "premise: two refused");
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, m: &mut sdc_gui::model::AppModel| sdc_gui::ui::draw(ui, m),
            m,
        );
    h.run();
    let before = h.state().bulk_counts().2;
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(h.state().bulk_counts().2, before);
}

/// The Texture type list counts every type in one pass over the textures (backlog L48).
#[test]
fn the_type_reach_asks_each_texture_once_for_all_types() {
    use engine::config::Subtype;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let files: Vec<String> = (0..40).map(|i| format!("t{i:02}.png")).collect();
    let names: Vec<&str> = files.iter().map(String::as_str).collect();
    let m = support::flat_fixture(tmp.path(), &names, "");
    let types: Vec<Subtype> = sdc_gui::ui::settings_panel::subtype_groups(|_| true)
        .into_iter()
        .flat_map(|(_, t)| t)
        .collect();
    let reach = |types: &[Subtype]| sdc_gui::model::bulk::type_reach(&m, &files, types);
    reach(&types); // warm the views
    let (_, one, _) = counted(|| reach(&types[..1]));
    let (_, all, _) = counted(|| reach(&types));
    eprintln!(
        "type reach over 40 textures: {one} calls for one type, {all} for {}",
        types.len()
    );
    assert!(all <= one + 10, "{all} calls for all types, {one} for one");
}

/// A still frame copies none of the reasons Re-encode leaves files out for, however many there are (backlog B40).
#[test]
fn a_still_frame_copies_no_left_out_reason() {
    const FILES: usize = 40;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let textures = tmp.path().join("textures");
    std::fs::create_dir_all(&textures).unwrap();
    let mut bytes = b"DDS ".to_vec();
    bytes.extend_from_slice(&[0; 124]);
    let names: Vec<String> = (0..FILES)
        .map(|i| format!("f{i:02}{}.dds", "x".repeat(80)))
        .collect();
    let mut toml = "[files]\n".to_string();
    for n in &names {
        std::fs::write(textures.join(n), &bytes).unwrap();
        std::fmt::Write::write_fmt(&mut toml, format_args!("\"{n}\" = \"bad\"\n")).unwrap();
    }
    std::fs::write(textures.join("sdc.toml"), toml).unwrap();
    let frame = |selected: usize| {
        let mut m = support::opened_as_the_app(textures.clone(), tmp.path().join("export"));
        for (i, n) in names.iter().take(selected).enumerate() {
            m.click_item(n, i > 0, false);
        }
        assert_eq!(m.bulk_view().reencode.2.len(), selected, "premise: refused");
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(eframe::egui::vec2(1280.0, 800.0))
            .build_ui_state(
                |ui, m: &mut sdc_gui::model::AppModel| sdc_gui::ui::draw(ui, m),
                m,
            );
        h.run();
        counted(|| h.step()).2
    };
    let (few, many) = (frame(2), frame(FILES));
    eprintln!("still frame: {few} bytes with 2 left out, {many} with {FILES}");
    assert!(
        many < few + 4_000,
        "{few} bytes with 2 left out, {many} with {FILES}"
    );
}

/// What one hover frame of a set drag costs over a card, beyond the same frame off the cards, with one open group of
/// `n` sets: the group's first or second set is carried over its third.
fn drag_hover(n: usize, first: bool) -> (u64, u64) {
    use eframe::egui;
    use sdc_gui::model::set_groups::GroupTarget;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::many_sets(tmp.path(), n);
    let ids: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .map(|v| v.id.clone())
        .collect();
    m.move_to_group(&ids, GroupTarget::New("Big".into()))
        .expect("grouped");
    let mut h = app_harness::harness(m);
    app_harness::quiet(&mut h);
    let mut handles: Vec<egui::Rect> = h.query_all_by_label("≡").map(|n| n.rect()).collect();
    handles.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let from = handles[usize::from(!first)].center();
    let over = handles[2].center() + egui::vec2(60.0, 4.0);
    let off = egui::pos2(900.0, 500.0);
    h.hover_at(from);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    });
    h.step();
    let mut frame = |at: egui::Pos2| {
        h.event(egui::Event::PointerMoved(at));
        h.run_steps(8);
        (0..5)
            .map(|_| {
                let (_, calls, bytes) = counted(|| h.step());
                (calls, bytes)
            })
            .min()
            .unwrap()
    };
    let away = frame(off);
    let on = frame(over);
    let line = support::shapes(&h)
        .iter()
        .any(|s| matches!(s, egui::Shape::LineSegment { stroke, .. } if stroke.width == 3.0));
    assert_eq!(line, !first, "a group cannot move into its own block");
    eprintln!("{n} sets, first {first}: off {away:?}, over {on:?}");
    (on.0.saturating_sub(away.0), on.1.saturating_sub(away.1))
}

/// F35: hovering a dragged set over a card computes no new order: its cost does not grow with the group.
#[test]
fn hovering_a_dragged_set_does_not_grow_with_its_group() {
    for first in [true, false] {
        let small = drag_hover(10, first);
        let large = drag_hover(400, first);
        assert!(large.0 <= small.0 + 50, "calls: {small:?} vs {large:?}");
        assert!(large.1 <= small.1 + 512, "bytes: {small:?} vs {large:?}");
    }
}

#[test]
fn a_landing_indexes_ten_thousand_sets_with_shares() {
    use sdc_gui::model::sets::views;
    use std::fmt::Write;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::pbr_opened(tmp.path());
    let shares = 10_000 - views(&m).len();
    let mut text = String::new();
    for n in 0..shares {
        writeln!(
            text,
            "[[sets]]\nid = 'leaf{n:05}'\nborrow.slot2 = 'landscape/rock01'"
        )
        .unwrap();
    }
    m.sets_doc.as_mut().unwrap().restore(&text);
    m.invalidate_views();
    assert_eq!(views(&m).len(), 10_000);
    let (read, calls, _) = counted(|| m.check_landed_shares());
    assert_eq!(read, shares);
    eprintln!("landing over {read} shares: {calls} allocation calls");
    assert!(calls <= 150_000, "{calls} calls for {read} shares");
}

#[test]
fn mapped_views_join_records_through_an_index() {
    // 2026-12-29, largest of five plus 10%. Views 9,898 / 19,702 (69,597 / 259,101
    // with scans), outputs 4,118 / 8,220 (33,817 / 127,619 with scans).
    for (n, view_budget, output_budget) in [(100, 10_888, 4_530), (200, 21_673, 9_042)] {
        let tmp = tempfile::tempdir().unwrap();
        let _redirect = redirected_app_data(tmp.path());
        let mut m = support::many_sets(tmp.path(), n);
        let views = sdc_gui::model::sets::views(&m);
        let doc = m.sets_doc.as_mut().unwrap();
        for v in views.iter() {
            doc.create_set(&v.id);
        }
        let map = sdc_gui::sets_doc::TxstMap {
            plugin: "Skyrim.esm".into(),
            formid: "000800".into(),
            edid: "MyBody".into(),
            slots: [(1, "textures/a/b.dds".into())].into(),
            base: None,
        };
        doc.set_txst(&views[0].id, Some(&map));
        m.invalidate_views();
        let (rebuilt, calls, _) = counted(|| sdc_gui::model::sets::views(&m));
        assert_eq!(rebuilt.len(), n);
        eprintln!("mapped views {n}: {calls} calls");
        let doc = m.sets_doc.as_mut().unwrap();
        for v in views.iter().skip(1) {
            doc.set_txst(&v.id, Some(&map));
        }
        doc.entries();
        let (_, outputs, _) = counted(|| sdc_gui::model::txst_map::record_entries(&m, &views));
        eprintln!("mapped outputs {n}: {outputs} calls");
        assert!(calls <= view_budget, "{calls} allocations for {n} views");
        assert!(
            outputs <= output_budget,
            "{outputs} allocations for {n} mappings"
        );
    }
}

#[test]
fn review_checks_grass_without_reading_all_groups_again() {
    use sdc_gui::model::set_groups::GroupTarget;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = pbr_landscape_sets(tmp.path(), SKIPPED_PBR_SETS, "");
    m.set_shader(
        "landscape/p0000",
        Some(engine::shader::Shader::PbrGrass.into()),
    );
    support::idle(&mut m);
    assert!(m.also_grass());
    let ids: Vec<_> = sdc_gui::model::sets::views(&m)
        .iter()
        .map(|v| v.id.clone())
        .collect();
    m.move_to_group(&ids, GroupTarget::New("Big".into()))
        .unwrap();
    m.set_group_excluded("Big", true).unwrap();
    assert!(!m.also_grass());
    let (grass, calls, _) = counted(|| m.also_grass());
    assert!(!grass);
    eprintln!("grouped Review grass check: {calls} allocation calls");
    assert_eq!(calls, 0);
}

#[test]
fn cached_scan_facts_share_the_meshes_and_record_names() {
    use sdc_gui::model::cs_pbr::{set_key, SetFacts};
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let m = support::pbr_opened(tmp.path());
    let views = sdc_gui::model::sets::views(&m);
    let rock = views.iter().find(|v| v.id == "landscape/rock01").unwrap();
    let key = set_key(rock).unwrap();
    let _ = m.scan_facts(&key);
    m.cs_pbr.facts.borrow_mut().insert(
        key.clone(),
        Ok(SetFacts {
            plugins_unread: false,
            txst_edids: (0..10).map(|i| format!("Rock{i}")).collect(),
            statics: (0..1000).map(|i| format!("meshes/rock{i}.nif")).collect(),
        }),
    );
    let (facts, calls, _) = counted(|| m.scan_facts(&key).unwrap());
    assert_eq!(facts.statics.len(), 1000);
    assert_eq!(facts.txst_edids.len(), 10);
    assert_eq!(calls, 0);
}

#[test]
fn round16_open_edids_do_not_recheck_every_binding_per_frame() {
    use eframe::egui;
    use sdc_gui::model::cs_pbr::Kind;
    let tmp = tempfile::tempdir().unwrap();
    let _redirect = redirected_app_data(tmp.path());
    let mut m = support::pbr_opened(tmp.path());
    let targets = tmp.path().join("targets");
    std::fs::create_dir(&targets).unwrap();
    std::fs::write(
        targets.join("Trial.toml"),
        r#"schema_version=1
name="Trial"
based_on="cs"
newest_format="bc6h"
[[group]]
id="stone"
name="Stone"
slots=[{suffix="_x",type="gray",required=true}]
"#,
    )
    .unwrap();
    m.targets_dir = Some(targets);
    m.set_target_id("Trial".parse().unwrap());
    let id = "landscape/rock01";
    m.add_cs_block(id, Kind::Txst);
    m.set_cs_edids(id, Kind::Txst, &["Rock01".into()]);
    support::idle_long(&mut m);
    let measure = |m: &mut sdc_gui::model::AppModel| {
        let views = sdc_gui::model::sets::views(m);
        let v = views.iter().find(|v| v.id == id).unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).unwrap();
            })
            .with_size(egui::vec2(1000., 2000.))
            .build_ui(|ui| sdc_gui::ui::cs_pbr::card(ui, m, v));
        h.run_steps(10);
        h.get_by_label("Rock01");
        counted(|| h.step()).1
    };
    let few = measure(&mut m);
    let d = m.sets_doc.as_mut().unwrap();
    for n in 0..300 {
        let key = format!("extra{n}");
        d.set_shader(&key, Some("stone".parse().unwrap()));
        d.add_cs_block(&key, Kind::Txst);
    }
    m.replan();
    support::idle_long(&mut m);
    let many = measure(&mut m);
    eprintln!("Open EDIDs: {few} allocations, with 300 saved group sets: {many}");
    assert!(many <= few + 10);
}
