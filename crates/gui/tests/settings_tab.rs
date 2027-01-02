//! Note JI1: the Settings centre tab. "This project" (Mode, Preset, export folder) above "App settings" (Preview,
//! Checks, Cache, Columns); it opens from the header's "Settings…" as a centre tab, as Presets does (Note FB7).
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{by, NodeT as _, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::{AppModel, CentreTab};
use sdc_gui::settings::GuiSettings;
use std::time::Duration;
use support::*;

type H = Harness<'static, AppModel>;

#[test]
fn custom_mode_user_config_blocks_the_export_button_and_reloads_on_repair() {
    let d = tempfile::tempdir().unwrap();
    let folder = d.path().join("targets");
    std::fs::create_dir(&folder).unwrap();
    let user = d.path().join("config.toml");
    std::fs::write(&user, "target='Trial'").unwrap();
    let root = crate::command_check::small(d.path(), "", "");
    let mut m = AppModel::new(GuiSettings::default(), None, session());
    m.user_config = Some(user);
    m.targets_dir = Some(folder.clone());
    m.open_folder(root);
    idle_long(&mut m);
    assert!(m.export_off().is_some_and(|why| why.contains("Trial.toml")));
    assert_eq!(
        sdc_gui::model::bottom::problems(&m)
            .iter()
            .filter(|p| p.text.contains("Trial.toml"))
            .count(),
        1
    );
    m.dialog = None;
    std::fs::write(folder.join("Trial.toml"), GAME).unwrap();
    m.replan();
    idle_long(&mut m);
    assert!(m.export_off().is_none());
    assert!(m.items[0].job.is_some());
    let mut h = harness(m, 1600.);
    h.get_by_label_contains("Export to: ").click();
    h.run();
    assert!(h.query_by_label("Also export as Vanilla").is_none());
    h.get_by_label_contains("Also export is off");
}

pub(crate) fn target_window(root: &std::path::Path, dir: &std::path::Path) -> AppModel {
    let mut m = AppModel::new(GuiSettings::default(), None, session());
    m.targets_dir = Some(dir.to_owned());
    m.open_folder(root.to_owned());
    idle_long(&mut m);
    m
}

const GAME: &str = "schema_version=1\nname='Earlier game'\nbased_on='cs'\nnewest_format='bc5'\n";

#[test]
fn custom_mode_leaves_also_settings_for_the_next_builtin_mode() {
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "trial");
    let text = "target='Trial'\n[export]\nalso=['vanilla']\n[files.'textures/a/wall_n.png']\nsubtype='normal'\n";
    std::fs::write(root.join("sdc.toml"), text).unwrap();
    let mut m = target_window(&root, d.path());
    assert!(!m.also_on());
    assert!(m.also_root().is_none());
    assert!(m.export_hold().is_none(), "{}", m.status_line);
    let key = m.items[0].key.clone();
    m.set_field(&key, "subtype", serde_json::json!("complex_grass"));
    assert_eq!(m.project.as_ref().unwrap().text(), text);
    m.set_target(engine::config::Target::Cs);
    idle_long(&mut m);
    assert!(m.also_on());
}

fn game_project(dir: &std::path::Path, id: &str) -> std::path::PathBuf {
    std::fs::write(dir.join("Trial.toml"), GAME).unwrap();
    std::fs::write(dir.join("Bad.toml"), GAME.replace("bc5", "bc4")).unwrap();
    crate::command_check::small(
        dir,
        &format!("target='{id}'\n[files.'textures/a/wall_n.png']\nsubtype='normal'\n"),
        "",
    )
}

#[test]
fn custom_mode_menu_saves_the_file_id_in_one_step() {
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "cs");
    let mut m = target_window(&root, d.path());
    m.open_settings_tab();
    let mut h = harness(m, 1100.0);
    h.get_by_label(&mode_name("cs")).click();
    h.run();
    let rows = [
        "Community Shaders (cs)",
        "Base game (vanilla)",
        "Earlier game",
    ]
    .map(|s| h.get_by_role_and_label(Role::Button, s));
    assert!(
        rows[0].rect().top() < rows[1].rect().top() && rows[1].rect().top() < rows[2].rect().top()
    );
    rows[2].hover();
    h.run();
    h.get_by_label_contains("Trial.toml · Newest format BC5");
    h.get_by_role_and_label(Role::Button, "Earlier game")
        .click();
    h.run();
    idle_long(h.state_mut());
    h.run();
    h.get_by_label("Mode (this project): Earlier game");
    assert_eq!(h.state().undo_label(), Some("Mode"));
    h.state_mut().save().unwrap();
    let text = std::fs::read_to_string(root.join("sdc.toml")).unwrap();
    assert_eq!(
        text.parse::<toml::Table>().unwrap()["target"].as_str(),
        Some("Trial")
    );
    h.state_mut().undo();
    idle_long(h.state_mut());
    h.run();
    h.get_by_label(&mode_name("cs"));
}

#[test]
fn custom_mode_refreshes_choices_outputs_and_problems_like_a_fresh_open() {
    use engine::config::{Format, Target};
    use sdc_gui::model::{bottom::problems, bulk::bulk_encodings};
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "cs");
    let snapshot = |m: &AppModel| {
        let rows = problems(m);
        let issues: Vec<_> = rows.iter().map(|p| p.text.clone()).collect();
        let jobs: Vec<_> = m
            .items
            .iter()
            .filter_map(|i| {
                i.job
                    .as_ref()
                    .map(|j| (i.key.clone(), j.profile.format, j.output.clone()))
            })
            .collect();
        let formats = bulk_encodings(m, std::slice::from_ref(&jobs[0].0));
        let i = &m.items[0];
        let single = sdc_gui::model::fields::texture_format_choices(
            m.type_mode(),
            i.job.as_ref().unwrap(),
            i.analysis.as_deref(),
            i.source.as_ref(),
            false,
        );
        (
            formats,
            jobs,
            issues,
            m.output_game_paths().1.to_vec(),
            single,
        )
    };
    let mut m = target_window(&root, d.path());
    let initial = snapshot(&m);
    assert_eq!(
        initial
            .2
            .iter()
            .filter(|s| s.contains("Bad.toml:4") && s.contains("newest_format"))
            .count(),
        1,
        "{:?}",
        initial.2
    );
    assert!(m.export_hold().is_none());
    assert!(initial.0.iter().any(|(f, _)| *f == Format::Bc7));
    m.set_target_id("trial".parse().unwrap());
    idle_long(&mut m);
    m.save().unwrap();
    let limited = snapshot(&m);
    assert_eq!(limited, snapshot(&target_window(&root, d.path())));
    assert!(!limited
        .0
        .iter()
        .any(|(f, _)| matches!(f, Format::Bc7 | Format::Bc6hUf16 | Format::Rgba16f)));
    assert!(initial.4.iter().any(|((f, _), _)| *f == Format::Bc7));
    assert!(!limited.4.iter().any(|((f, _), _)| *f == Format::Bc7));
    assert_ne!(initial.1, limited.1);
    std::fs::write(d.path().join("Trial.toml"), GAME.replace("bc5", "bc7")).unwrap();
    assert_eq!(snapshot(&m), limited);
    m.replan();
    idle_long(&mut m);
    assert_eq!(snapshot(&m), snapshot(&target_window(&root, d.path())));
    assert!(snapshot(&m).0.iter().any(|(f, _)| *f == Format::Bc7));
    m.set_target(Target::Cs);
    idle_long(&mut m);
    m.save().unwrap();
    assert_eq!(snapshot(&m), initial);
    assert_eq!(snapshot(&m), snapshot(&target_window(&root, d.path())));
}

#[test]
fn custom_mode_refusal_survives_every_export_route_and_a_new_pick_recovers() {
    for (id, need) in [("Lost", "Lost.toml"), ("Bad", "Bad.toml:4")] {
        let d = tempfile::tempdir().unwrap();
        let root = game_project(d.path(), id);
        let mut m = target_window(&root, d.path());
        assert_eq!(m.plan_exit_code, Some(2));
        assert!(m.items.is_empty());
        assert!(m.export_hold().unwrap().contains(need), "{}", m.status_line);
        assert!(m.export_off().is_some_and(|msg| msg.contains(need)));
        assert!(m.review_gate().unwrap_err().contains(need));
        let mut meshes = sdc_gui::model::meshes::MeshesModel::new(None, Default::default());
        meshes.export_hold = m.nif_export_hold();
        assert!(meshes.quick_export_block().unwrap().contains(need));
        let rows = sdc_gui::model::bottom::problems(&m);
        assert_eq!(rows.iter().filter(|row| row.text.contains(need)).count(), 1);
        m.dialog = None;
        m.set_export_without_review(true);
        m.header_export_clicked();
        assert!(m.export.running.is_none());
        m.dialog = None;
        m.set_target(engine::config::Target::Cs);
        idle_long(&mut m);
        assert!(m.export_hold().is_none(), "{}", m.status_line);
        assert!(!m.items.is_empty());
    }
}

#[test]
fn custom_mode_pending_picks_use_the_new_limits() {
    use engine::config::{Format, Subtype, Target};
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "cs");
    let mut m = target_window(&root, d.path());
    let bc7 = |m: &AppModel| {
        let key = m.items[0].key.clone();
        sdc_gui::model::bulk::bulk_encodings(m, &[key])
            .iter()
            .any(|p| p.0 == Format::Bc7)
    };
    assert!(bc7(&m));
    m.set_target_id("TRIAL".parse().unwrap());
    assert!(!bc7(&m));
    assert!(!m.type_mode().offered(Subtype::ComplexGrass, true));
    idle_long(&mut m);
    m.set_target(Target::Cs);
    assert!(bc7(&m));
    idle_long(&mut m);
    m.set_target_id("Lost".parse().unwrap());
    assert!(!bc7(&m));
    idle_long(&mut m);
    assert!(!bc7(&m));
}

#[test]
fn custom_mode_refusal_stays_through_replan_and_holds_set_exports() {
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "cs");
    let mut m = target_window(&root, d.path());
    m.set_target_id("Lost".parse().unwrap());
    idle_long(&mut m);
    m.dialog = None;
    m.set_target(engine::config::Target::Cs);
    assert!(m.export_off().is_some_and(|s| s.contains("Lost.toml")));
    assert!(m.nif_export_hold().unwrap().contains("Lost.toml"));
    idle_long(&mut m);
    assert!(m.export_off().is_none());
}

#[test]
fn final_review_pick_a_matching_preset_before_or_after_the_refusal() {
    use engine::config::Target;
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "cs");
    std::fs::write(root.join("sdc.toml"), "target='cs'\npreset='cs-quality'").unwrap();
    std::fs::write(
        d.path().join("Classic.toml"),
        include_str!("../../../targets/classic-skyrim.toml"),
    )
    .unwrap();
    let mut m = target_window(&root, d.path());
    m.set_target_id("Classic".parse().unwrap());
    assert_eq!(m.target, Target::Cs);
    assert!(m.preset_choices().iter().any(|s| s == "vanilla-quality"));
    idle_long(&mut m);
    assert!(m.export_hold().is_some());
    assert!(!m.preset_choices().iter().any(|s| s == "cs-quality"));
    assert_eq!(m.presets_model().fallback, Target::Vanilla);
    m.dialog = None;
    m.open_settings_tab();
    let mut h = harness(m, 1280.);
    h.get_by_role_and_label(Role::ComboBox, "Preset (this project): cs-quality")
        .click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "vanilla-quality · default")
        .click();
    h.run_steps(4);
    idle_long(h.state_mut());
    assert!(
        h.state().export_hold().is_none(),
        "{}",
        h.state().status_line
    );
    assert_eq!(h.state().target, Target::Vanilla);
    assert_eq!(h.state().shown_preset().as_deref(), Some("vanilla-quality"));
}

#[test]
fn final_review_a_locked_suggestion_is_off_in_both_places() {
    const ROCK: &str = "landscape/rock01.png";
    for width in [1100., 1280., 1600.] {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened(d.path());
        assert!(m.subtype_question(ROCK).flatten().is_some());
        m.targets_dir = Some(d.path().join("targets"));
        m.set_target_id("Lost".parse().unwrap());
        idle_long(&mut m);
        m.dialog = None;
        m.select_item(ROCK);
        m.open_review();
        idle_long(&mut m);
        let mut h = harness_sized(m, egui::vec2(width, 1080.));
        sdc_gui::ui::bottom::restore_height(&h.ctx, 510.);
        h.ctx.global_style_mut(|s| {
            s.interaction.tooltip_delay = 0.0;
            s.interaction.show_tooltips_only_when_still = false;
        });
        h.run_steps(6);
        for label in ["Confirm", "Accept all suggestions"] {
            let button = h.get_by_role_and_label(Role::Button, label);
            assert!(button.accesskit_node().is_disabled(), "{label}");
        }
        let pos = h
            .get_by_role_and_label(Role::Button, "Confirm")
            .rect()
            .center();
        h.hover_at(pos);
        h.run_steps(4);
        h.get_by_label("Choose a mode with a readable target file");
    }
}

#[test]
fn custom_mode_preset_refusal_has_a_problem() {
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "cs");
    std::fs::write(
        root.join("sdc.toml"),
        "target='Trial'\npreset='vanilla-quality'",
    )
    .unwrap();
    let m = target_window(&root, d.path());
    let why = m.export_hold().unwrap();
    assert!(why.contains("vanilla-quality"));
    let rows = crate::skipped_settings::blocks(&m);
    assert_eq!(
        rows.iter()
            .filter(|p| p.text == why && p.fix.is_some())
            .count(),
        1,
        "{rows:?}"
    );
}

#[test]
fn custom_mode_refusal_in_review_beside_a_skipped_setting() {
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "cs");
    std::fs::write(root.join("sdc.toml"), "target='Lost'\npreset=3").unwrap();
    let mut m = target_window(&root, d.path());
    m.dialog = None;
    m.open_review();
    idle_long(&mut m);
    let why = m.export_hold().unwrap();
    assert!(!sdc_gui::model::bottom::choice_rows(&m).is_empty());
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1600., 800.))
        .build_ui_state(sdc_gui::ui::review::tab, m);
    h.run();
    assert!(!shown_containing(&h, "preset").is_empty());
    assert!(!shown_containing(&h, &why).is_empty(), "{why}");
}

#[test]
fn custom_mode_reloads_only_target_files() {
    for used in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let root = game_project(d.path(), "cs");
        let mut m = target_window(&root, d.path());
        m.set_target_id(if used { "Bad" } else { "Trial" }.parse().unwrap());
        idle_long(&mut m);
        m.dialog = None;
        let before = m.project.as_ref().unwrap().text().to_owned();
        assert_eq!(m.undo_label(), Some("Mode"));
        m.open_problems(None);
        let mut h = harness(m, 1100.);
        h.get_by_role_and_label(Role::Button, "Open in editor");
        if used {
            h.get_by_role_and_label(Role::Button, "Choose mode…");
        }
        std::fs::write(d.path().join("Bad.toml"), GAME).unwrap();
        h.get_by_role_and_label(Role::Button, "Reload Bad.toml")
            .click();
        h.run_steps(3);
        idle_long(h.state_mut());
        let m = h.state();
        assert!(m.dialog.is_none());
        assert!(m.export_off().is_none());
        assert_eq!(m.project.as_ref().unwrap().text(), before);
        assert_eq!(m.undo_label(), Some("Mode"));
        assert!(!sdc_gui::model::bottom::problems(m)
            .iter()
            .any(|p| p.text.contains("Bad.toml")));
    }
}

#[test]
fn custom_mode_menu_distinguishes_duplicates_and_bounds_long_names() {
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "cs");
    let long = "Very long ".repeat(40);
    std::fs::write(d.path().join("Copy.toml"), GAME).unwrap();
    std::fs::write(
        d.path().join("Long.toml"),
        GAME.replace("Earlier game", long.trim()),
    )
    .unwrap();
    for width in [1100., 1280., 1600.] {
        let mut m = target_window(&root, d.path());
        m.open_settings_tab();
        let mut h = harness(m, width);
        h.get_by_label(&mode_name("cs")).click();
        h.run();
        for id in ["Copy", "Trial"] {
            let label = format!("Earlier game ({id})");
            let row = h.get_by_role_and_label(Role::Button, &label);
            assert!(row
                .accesskit_node()
                .description()
                .unwrap()
                .contains(&format!("{id}.toml · Newest format BC5")));
        }
        let row = h.get_by_role_and_label(Role::Button, long.trim());
        assert!(row.rect().width() <= 290.0, "{:?}", row.rect());
    }
}

#[test]
fn custom_mode_forbidden_format_offers_no_other_tag() {
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "Trial");
    std::fs::write(
        root.join("sdc.toml"),
        "target='Trial'\n[files.'textures/a/wall_n.png']\nsubtype='diffuse'\nformat='bc7'",
    )
    .unwrap();
    let mut m = target_window(&root, d.path());
    m.select_item("textures/a/wall_n.png");
    open_texture_groups(&mut m);
    let mut h = harness(m, 1600.);
    let tag = h.get_by_role_and_label(Role::ComboBox, "DDS tag");
    assert!(tag
        .accesskit_node()
        .value()
        .unwrap()
        .contains("not valid for this map"));
    tag.click();
    h.run_steps(4);
    assert!(h.query_by_label("_SRGB").is_none());
}

#[test]
fn custom_mode_folder_problem_opens_a_folder() {
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "Trial");
    let file = d.path().join("targets");
    std::fs::write(&file, "not a directory").unwrap();
    let mut m = target_window(&root, &file);
    m.dialog = None;
    m.open_problems(None);
    let h = harness(m, 1280.);
    h.get_by_role_and_label(Role::Button, "Open folder");
    h.get_by_role_and_label(Role::Button, "Reload targets");
    assert!(h.query_by_label("Open in editor").is_none());
}

#[test]
fn custom_mode_names_the_type_with_no_legal_format() {
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "Trial");
    let text = "target='Trial'\n[files.'textures/a/wall_n.png']\nsubtype='complex_grass'\n";
    std::fs::write(root.join("sdc.toml"), text).unwrap();
    let m = target_window(&root, d.path());
    let j = m.items[0].job.as_ref().unwrap();
    assert!(j
        .warnings
        .iter()
        .any(|w| w.code.as_str() == "CFG-UNAVAILABLE" && w.message.contains("Earlier game")));
    assert_eq!(m.project.as_ref().unwrap().text(), text);
}

#[test]
fn custom_mode_keeps_forbidden_file_choices_but_wont_write_new_ones() {
    use engine::config::{ColorTag, Format};
    let d = tempfile::tempdir().unwrap();
    let root = game_project(d.path(), "trial");
    let text = "target='Trial'\n[files.'textures/a/wall_n.png']\nsubtype='normal'\nformat='bc7'\n";
    std::fs::write(root.join("sdc.toml"), text).unwrap();
    let mut m = target_window(&root, d.path());
    assert_eq!(m.plan_exit_code, None, "{}", m.status_line);
    assert!(m.project.as_ref().unwrap().text().contains("bc7"));
    let j = m.items[0].job.as_ref().unwrap();
    assert_eq!(j.profile.format, Format::Bc7);
    assert!(j
        .warnings
        .iter()
        .any(|w| w.code.as_str() == "FMT-TARGET-FORBIDS"));
    let key = m.items[0].key.clone();
    use sdc_gui::model::bulk::{plan_bulk_edit, BulkOp, Change};
    let pick = BulkOp::Set(serde_json::json!("bc7"));
    assert_ne!(
        plan_bulk_edit(&m, std::slice::from_ref(&key), "format", &pick)[0].1,
        Change::Write
    );
    m.set_format(&key, Format::Bc1, ColorTag::Unorm);
    idle_long(&mut m);
    assert_eq!(m.items[0].job.as_ref().unwrap().profile.format, Format::Bc1);
    m.set_format(&key, Format::Bc7, ColorTag::Unorm);
    idle_long(&mut m);
    assert_eq!(m.items[0].job.as_ref().unwrap().profile.format, Format::Bc1);
}

const PROJECT_HEADING: &str = "This project: saved in this folder's sdc.toml and sdc-project.toml";
const APP_HEADING: &str = "App settings: these apply to every project";

fn harness_sized(m: AppModel, size: egui::Vec2) -> H {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(size)
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    // The export folder's answer repaints whenever it lands, which would add steps to a later `run()`.
    h.state().folder_looks.borrow_mut().settle();
    h.run();
    h
}

pub(crate) fn harness(m: AppModel, width: f32) -> H {
    harness_sized(m, egui::vec2(width, 1000.0))
}

/// The header's "Settings…", as a user opens the tab.
fn open_from_header(h: &mut H) {
    h.get_by_role_and_label(Role::Button, "Settings…").click();
    h.run();
    // The tab's first look at its export folder repaints when it lands: take it before a later `run()`.
    h.state().folder_looks.borrow_mut().settle();
    h.run();
}

fn mode_name(target: &str) -> String {
    let label = match target {
        "cs" => "Community Shaders (cs)",
        "vanilla" => "Base game (vanilla)",
        other => panic!("no mode label for {other:?}"),
    };
    format!("Mode (this project): {label}")
}

/// The text of a combo: its value, or the label egui gives it (the selected text).
fn combo_text(n: &egui_kittest::Node<'_>) -> Option<String> {
    let a = n.accesskit_node();
    a.value().or(a.label()).map(|v| v.to_string())
}

/// The header's Preset combo tags the default; the Settings tab's is named "Preset (this project): …".
fn header_preset_text(h: &H) -> String {
    h.query_all_by_role(Role::ComboBox)
        .filter_map(|n| combo_text(&n))
        .find(|v| v.ends_with(" · default"))
        .expect("the header's Preset combo")
}

#[test]
fn settings_opens_as_a_centre_tab_from_the_header() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened(d.path()), 1400.0);
    h.get_by_role_and_label(Role::Button, "Settings…").click();
    h.run();
    assert_eq!(h.state().centre_front(), CentreTab::Settings);
    assert_in_centre(&h, "Settings tab");
    assert_in_centre(&h, "Pop out Settings");
    assert_eq!(windows(&h), 0);
}

#[test]
fn the_settings_tab_holds_exactly_five_groups() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.open_settings_tab();
    let h = harness(m, 1400.0);
    let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
    let project = h.get_by_label(PROJECT_HEADING).rect();
    let app = h.get_by_label(APP_HEADING).rect();
    assert!(project.bottom() <= app.top(), "{project:?} {app:?}");
    // The group titles: the labels at the first title's x under the App heading (a group's body is indented less
    // than its title, which follows the collapse arrow), in y order. A sixth group would add a sixth.
    let below_app = |r: egui::Rect| c.contains_rect(r) && r.top() >= app.bottom();
    let x0 = h
        .query_all_by_label("Preview")
        .map(|n| n.rect())
        .find(|r| below_app(*r))
        .expect("the Preview group")
        .left();
    let mut titles: Vec<(f32, String)> = h
        .query_all_by_role(Role::Label)
        .filter(|n| below_app(n.rect()) && (n.rect().left() - x0).abs() < 1.0)
        .filter_map(|n| {
            let a = n.accesskit_node();
            a.value()
                .or(a.label())
                .map(|v| (n.rect().top(), v.to_string()))
        })
        .collect();
    titles.sort_by(|a, b| a.0.total_cmp(&b.0));
    let names: Vec<&str> = titles.iter().map(|t| t.1.as_str()).collect();
    assert_eq!(names, ["Preview", "Checks", "Export", "Cache", "Columns"]);
    // Each group holds its controls: between its title and the next one.
    let ys: Vec<f32> = titles.iter().map(|t| t.0).chain([f32::INFINITY]).collect();
    let groups: [&[(Role, &str)]; 5] = [
        &[(Role::CheckBox, "Live encode setting")],
        &[
            (Role::CheckBox, "Low detail check"),
            (Role::CheckBox, "Green direction check"),
            (Role::CheckBox, "Parallax check"),
        ],
        &[(Role::CheckBox, "Validate exported DDS")],
        &[(Role::SpinButton, "Analysis cache limit")],
        &[
            (Role::CheckBox, "Textures column"),
            (Role::CheckBox, "Sets column"),
        ],
    ];
    for (i, controls) in groups.iter().enumerate() {
        for (role, name) in *controls {
            let r = h.get_by_role_and_label(*role, name).rect();
            assert!(
                r.top() > ys[i] && r.top() < ys[i + 1] && c.contains_rect(r),
                "{name} {r:?} is not in the {} group",
                names[i]
            );
        }
    }
    // This project: Mode, Preset and the export folder, between the two headings.
    let in_project = |r: egui::Rect| r.top() >= project.bottom() && r.bottom() <= app.top();
    let mode = h
        .get_by_role_and_label(Role::ComboBox, &mode_name("cs"))
        .rect();
    assert!(in_project(mode), "{mode:?}");
    let preset: Vec<_> = h
        .query_all_by_role(Role::ComboBox)
        .filter(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Preset (this project): "))
        })
        .collect();
    assert_eq!(preset.len(), 1, "one Settings Preset combo");
    assert!(in_project(preset[0].rect()), "{:?}", preset[0].rect());
    for b in ["Choose export folder", "Settings: Open export folder"] {
        let r = h.get_by_role_and_label(Role::Button, b).rect();
        assert!(in_project(r), "{b} {r:?}");
    }
}

fn settle(h: &mut H) {
    assert!(h.state_mut().wait_idle(Duration::from_secs(120)));
    h.run();
}

#[test]
fn settings_turns_the_opt_out_off() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened_chosen_decided(d.path());
    m.set_export_without_review(true);
    m.open_settings_tab();
    let mut h = harness(m, 1400.0);
    settle(&mut h);
    h.get_by_role_and_label(Role::CheckBox, "Export without review")
        .click();
    settle(&mut h);
    assert!(!h.state().export_without_review());
    h.get_by_role_and_label(Role::CheckBox, "Export without review")
        .click();
    settle(&mut h);
    assert!(h.state().export_without_review());
    // Off again, then the header's Export opens Review first and writes nothing.
    h.get_by_role_and_label(Role::CheckBox, "Export without review")
        .click();
    settle(&mut h);
    assert!(!h.state().export_without_review());
    let label = header_export_label(&h);
    h.get_by_label(&label).click();
    settle(&mut h);
    assert!(h.state().review.is_some(), "Review opened");
    assert!(h.state().export.running.is_none());
    let out = h.state().export_root();
    assert!(
        !out.exists() || std::fs::read_dir(&out).unwrap().next().is_none(),
        "nothing written under {out:?}"
    );
}

// Minor: a project document that takes no edit draws the box off with its own reason.
#[test]
fn settings_opt_out_is_off_for_a_read_only_project_document() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened_chosen_decided(d.path());
    let bad = d.path().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("sdc-project.toml"), "[[sets]\nbroken").unwrap();
    m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(&bad));
    assert!(m.sets_doc.as_ref().unwrap().read_only(), "guard");
    m.open_settings_tab();
    let mut h = harness(m, 1400.0);
    h.run();
    let name = "Export without review";
    assert!(h
        .get_by_role_and_label(Role::CheckBox, name)
        .accesskit_node()
        .is_disabled());
    h.get_by_role_and_label(Role::CheckBox, name).hover();
    h.run_steps(8);
    h.get_by_label_contains("sdc-project.toml is read-only");
    h.get_by_role_and_label(Role::CheckBox, name).click();
    h.run();
    assert!(!h.state().export_without_review());
}

// Ruling 3c-13: the setter refuses while the folder's open can be cancelled, so the box is drawn off with the reason.
#[test]
fn settings_opt_out_is_off_while_the_open_can_be_cancelled() {
    let a = tempfile::tempdir().unwrap();
    let od = tempfile::tempdir().unwrap();
    let mut m = support::opened_chosen_decided(a.path());
    m.open_folder(support::mod_folder(od.path()));
    assert!(m.can_cancel_open(), "guard: the open is in flight");
    m.open_settings_tab();
    let mut h = harness(m, 1400.0);
    h.run();
    let name = "Export without review";
    assert!(h
        .get_by_role_and_label(Role::CheckBox, name)
        .accesskit_node()
        .is_disabled());
    h.get_by_role_and_label(Role::CheckBox, name).hover();
    h.run_steps(8);
    h.get_by_label("Export without review can be set once the folder has finished opening.");
    h.get_by_role_and_label(Role::CheckBox, name).click();
    h.run();
    assert!(!h.state().export_without_review());
}

#[test]
fn no_project_open_shows_no_project_controls() {
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_settings_tab();
    let h = harness(m, 1280.0);
    h.get_by_label(PROJECT_HEADING);
    h.get_by_label("No project open");
    assert!(h.query_by_label("Export without review").is_none());
    assert!(h.query_by_label_contains("Mode (this project)").is_none());
    assert!(h.query_by_label_contains("Preset (this project)").is_none());
    assert!(h.query_by_label("Choose export folder").is_none());
    assert!(h.query_by_label("Settings: Open export folder").is_none());
    h.get_by_label("Live encode setting"); // app settings still there
}

#[test]
fn the_settings_preset_combo_sets_the_project_preset() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let default = engine::presets::default_preset_for(m.target);
    let want = m
        .preset_choices()
        .into_iter()
        .find(|id| id != default)
        .expect("a preset other than the default");
    m.open_settings_tab();
    let mut h = harness(m, 1400.0);
    h.query_all_by_role(Role::ComboBox)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Preset (this project): "))
        })
        .expect("the Settings Preset combo")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, &want).click();
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
    assert_eq!(h.state().project_preset(), Some(want.clone()));
    assert_eq!(h.state().undo_label(), Some("Preset"));
    h.get_by_role_and_label(Role::ComboBox, &format!("Preset (this project): {want}"));
    // The header's Preset combo shows the same value.
    let header = support::panel(&h.ctx, "header");
    let shown: Vec<String> = h
        .query_all_by_role(Role::ComboBox)
        .filter(|n| header.contains_rect(n.rect()))
        .filter_map(|n| combo_text(&n))
        .collect();
    assert_eq!(shown, [want]);
}

/// Review Focus 3: a long export path at 1100 px is cut in the middle, stays inside the centre, and keeps its whole
/// text in the accessible name (rules 3.4, 8.1).
#[test]
fn a_long_export_path_stays_inside_at_1100() {
    let d = tempfile::tempdir().unwrap();
    let segs: Vec<String> = (0..8).map(|i| format!("{i}{}", "x".repeat(24))).collect();
    let long = segs.iter().fold(d.path().to_path_buf(), |p, s| p.join(s));
    // The project is opened once per width: 1100 is the focus, 1280 and 1600 the other capture widths.
    for width in [1100.0f32, 1280.0, 1600.0] {
        let mut m = pbr_opened(&d.path().join(format!("w{width}")));
        m.set_export_folder(long.clone());
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.open_settings_tab();
        let full = m
            .export_folder_chosen()
            .expect("the folder is chosen")
            .display()
            .to_string();
        let mut h = harness_sized(m, egui::vec2(width, 800.0));
        h.get_by_label(&format!("Export folder: {full}"));
        let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
        assert_in_centre(&h, "Choose export folder");
        assert_in_centre(&h, "Settings: Open export folder");
        // Every node that starts right of the centre's left edge, at the centre's height, ends inside it: one pushed
        // wholly past the right edge counts too.
        let mut seen = 0;
        for n in h.query_all(by().predicate(|n| n.bounding_box().is_some())) {
            let (role, r) = (n.accesskit_node().role(), n.rect());
            if !matches!(
                role,
                Role::Label | Role::Button | Role::ComboBox | Role::CheckBox | Role::SpinButton
            ) || r.left() < c.left() - 0.5
                || r.center().y < c.top()
                || r.center().y > c.bottom()
            {
                continue;
            }
            seen += 1;
            assert!(
                r.right() <= c.right() + 0.5,
                "at {width}: {role:?} {:?} {r:?} runs past the centre {c:?}",
                n.accesskit_node().label().or(n.accesskit_node().value())
            );
        }
        assert!(seen > 10, "at {width}: the tab's nodes were read: {seen}");
        let last = segs.last().unwrap();
        let shown: Vec<(String, egui::Rect)> = h
            .query_all_by_role(Role::Label)
            .filter_map(|n| {
                let v = n.accesskit_node().value()?.to_string();
                Some((v, n.rect()))
            })
            // The row's label carries the accessible name; the path's own label holds the text drawn.
            .filter(|(v, _)| v.ends_with(last.as_str()) && !v.starts_with("Export folder: "))
            .collect();
        assert_eq!(shown.len(), 1, "at {width}: one visible path: {shown:?}");
        let text = &shown[0].0;
        let drive = full.split(['\\', '/']).next().unwrap();
        assert!(text.starts_with('…') || text.starts_with(drive), "{text}");
        assert!(text.contains('…'), "at {width}: cut in the middle: {text}");
        assert!(
            text.chars().count() < full.chars().count(),
            "{text} vs {full}"
        );
        // The whole path on hover, once (the cut label adds no tooltip of its own).
        let whole = |h: &H| {
            h.query_all_by_role(Role::Label)
                .filter(|n| n.accesskit_node().value().as_deref() == Some(full.as_str()))
                .count()
        };
        assert_eq!(whole(&h), 0, "no tooltip before the hover");
        h.hover_at(shown[0].1.center());
        h.run();
        assert_eq!(whole(&h), 1, "at {width}: the whole path on hover, once");
    }
}

/// Note JI1: with no folder chosen the row says so and Open is off with the reason; Choose… picks the folder and
/// Open then opens it.
#[test]
fn the_export_folder_buttons_choose_and_open() {
    use sdc_gui::model::picker::{PickerBackend, PickerSpec};
    use sdc_gui::model::shell::ShellRequest;
    struct Pick(std::path::PathBuf);
    impl PickerBackend for Pick {
        fn pick(&self, _: &PickerSpec) -> Option<std::path::PathBuf> {
            Some(self.0.clone())
        }
    }
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_unchosen(d.path());
    let out = d.path().join("picked");
    m.picker.set_backend(std::sync::Arc::new(Pick(out.clone())));
    m.open_settings_tab();
    let mut h = harness(m, 1400.0);
    assert_in_centre(&h, "Not chosen");
    h.get_by_label("Export folder: not chosen");
    let open = h.get_by_role_and_label(Role::Button, "Settings: Open export folder");
    assert!(open.accesskit_node().is_disabled());
    open.hover();
    h.run();
    h.get_by_label("No export folder chosen yet");

    h.get_by_role_and_label(Role::Button, "Choose export folder")
        .click();
    h.step();
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while h.state().picker.busy() {
        assert!(std::time::Instant::now() < end, "the dialog never closed");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(h.state_mut().poll());
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    assert_eq!(h.state().export_folder_chosen(), Some(out.clone()));

    std::fs::create_dir_all(&out).unwrap();
    h.run();
    h.state().folder_looks.borrow_mut().settle();
    h.run();
    h.get_by_label(&format!("Export folder: {}", out.display()));
    let open = h.get_by_role_and_label(Role::Button, "Settings: Open export folder");
    assert!(!open.accesskit_node().is_disabled());
    open.click();
    h.run();
    h.state().folder_looks.borrow_mut().settle();
    h.state_mut().poll();
    assert_eq!(h.state_mut().take_shell(), vec![ShellRequest::Open(out)]);
}

#[test]
fn app_settings_save_to_gui_toml_at_once() {
    use eframe::egui::{Event, Key, Modifiers};
    fn spin<'a>(h: &'a H) -> egui_kittest::Node<'a> {
        h.get_by_role_and_label(Role::SpinButton, "Analysis cache limit")
    }
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let toml = d.path().join("settings").join("gui.toml");
    m.settings_path = Some(toml.clone());
    m.open_settings_tab();
    let (live, low) = (m.settings.live_encode, m.settings.checks.low_detail);
    assert!(!m.settings.textures_hidden);
    let mut h = harness(m, 1400.0);
    assert_eq!(spin(&h).accesskit_node().numeric_value(), Some(500.0));

    // Note HV2: a limit from gui.toml outside the box's range is left as it is by drawing, and by leaving the box.
    h.state_mut().settings.analysis_cache_mb = Some(7);
    h.run();
    assert_eq!(spin(&h).accesskit_node().numeric_value(), Some(7.0));
    spin(&h).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().settings.analysis_cache_mb, Some(7));
    spin(&h).focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("inf".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().settings.analysis_cache_mb, Some(7), "inf");
    assert!(!toml.exists(), "drawing and leaving the box save nothing");

    // Each edit is on disk before the next one: no later save carries an earlier value.
    let saved = || GuiSettings::load(&toml).0;
    h.get_by_role_and_label(Role::CheckBox, "Live encode setting")
        .click();
    h.run();
    assert_eq!(saved().live_encode, !live, "Live encode saved at once");
    h.get_by_role_and_label(Role::CheckBox, "Low detail check")
        .click();
    h.run();
    assert_eq!(saved().checks.low_detail, !low, "Low detail saved at once");
    assert!(!saved().validate_exports);
    h.get_by_role_and_label(Role::CheckBox, "Validate exported DDS")
        .click();
    h.run();
    assert!(saved().validate_exports, "Validate saved at once");
    // The Columns tick is a check box ticked while its column shows (Note BH15's eye, now a tick).
    let toggled = |h: &H| {
        h.get_by_role_and_label(Role::CheckBox, "Textures column")
            .accesskit_node()
            .toggled()
    };
    assert_eq!(toggled(&h), Some(egui::accesskit::Toggled::True));
    h.get_by_role_and_label(Role::CheckBox, "Textures column")
        .click();
    h.run();
    assert_eq!(toggled(&h), Some(egui::accesskit::Toggled::False));
    assert!(saved().textures_hidden, "the Textures column saved at once");
    assert!(!saved().sets_hidden);
    spin(&h).focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(Event::Text("800".into()));
    h.run();
    assert_eq!(
        h.state().settings.analysis_cache_mb,
        Some(7),
        "not while typing"
    );
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let saved = GuiSettings::load(&toml).0;
    assert_eq!(saved.live_encode, !live);
    assert_eq!(saved.checks.low_detail, !low);
    assert!(saved.textures_hidden);
    assert!(saved.validate_exports);
    assert_eq!(saved.analysis_cache_mb, Some(800));
}

/// Moved from the Presets tab (Note FI16 → JI1): the project's Mode is set in the Settings tab.
#[test]
fn the_settings_tab_sets_the_project_mode() {
    use engine::config::Target;
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened(d.path()), 1400.0);
    // A preset draft open in the creator stays untouched by a Mode change (Review Focus 7 of Note FI16).
    h.state_mut().presets_model().select("cs-quality");
    open_from_header(&mut h);
    h.get_by_label(&mode_name("cs")).click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Base game (vanilla)")
        .click();
    h.run();
    // The target the plan reports lands with the re-plan.
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
    assert_eq!(h.state().target, Target::Vanilla);
    let text = h.state().project.as_ref().unwrap().text();
    assert!(text.contains("target = \"vanilla\""), "{text}");
    assert_eq!(h.state().undo_label(), Some("Mode"));
    assert!(!h.state_mut().presets_model().dirty());
    h.get_by_label(&mode_name("vanilla"));
    let want = format!(
        "{} · default",
        engine::presets::default_preset_for(Target::Vanilla)
    );
    assert_eq!(header_preset_text(&h), want);
    h.state_mut().undo();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
    assert_eq!(h.state().target, Target::Cs);
    h.get_by_label(&mode_name("cs"));
}

#[test]
fn the_mode_row_is_off_when_read_only() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    std::fs::write(d.path().join("textures/sdc.toml"), "this is = [not toml").unwrap();
    m.reload_documents();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m.project.as_ref().unwrap().read_only());
    let mut h = harness(m, 1400.0);
    open_from_header(&mut h);
    let name = mode_name("cs");
    let combo = h.get_by_label(&name);
    assert!(combo.accesskit_node().is_disabled());
    combo.hover();
    h.run();
    h.get_by_label_contains("sdc.toml is read-only");
    // The Preset combo beside it writes sdc.toml too: off for the same reason.
    let preset = h
        .query_all_by_role(Role::ComboBox)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Preset (this project): "))
        })
        .expect("the Settings Preset combo");
    assert!(preset.accesskit_node().is_disabled());
    preset.hover();
    h.run();
    h.get_by_label_contains("sdc.toml is read-only");
    assert_eq!(
        std::fs::read_to_string(d.path().join("textures/sdc.toml")).unwrap(),
        "this is = [not toml"
    );
}

#[test]
fn the_mode_row_shows_in_the_popped_out_window() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.settings_tab_popped = true;
    let mut h = harness(m, 1400.0);
    open_from_header(&mut h);
    assert_eq!(windows(&h), 1, "Settings is in a viewport of its own");
    h.get_by_label(&mode_name("cs"));
    h.get_by_label(PROJECT_HEADING);
}

#[test]
fn the_mode_says_community_shaders() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened(d.path()), 1400.0);
    open_from_header(&mut h);
    h.get_by_label("Mode (this project): Community Shaders (cs)")
        .click();
    h.run();
    assert!(h
        .query_by_role_and_label(Role::Button, "Base game (vanilla)")
        .is_some());
    assert!(h
        .query_by_label("This beats the Target set in a preset.")
        .is_some());
    assert!(h.query_by_label_contains("Wins over").is_none());
}

/// The plan's 1280 px capture of the Settings tab, as a test: the Mode row is there and its pieces do not overlap.
#[test]
fn the_mode_row_fits_at_1280() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness_sized(opened(d.path()), egui::vec2(1280.0, 800.0));
    open_from_header(&mut h);
    let heading = h.get_by_label(PROJECT_HEADING).rect();
    let label = h.get_by_label("Mode").rect();
    let combo = h.get_by_label(&mode_name("cs")).rect();
    let note = h
        .get_by_label("This beats the Target set in a preset.")
        .rect();
    let all = [heading, label, combo, note];
    for (i, a) in all.iter().enumerate() {
        assert!(a.right() <= 1280.5, "{a:?} runs off the window");
        for b in &all[i + 1..] {
            assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "{a:?} {b:?}");
        }
    }
}

/// Picks `target` in the Mode combo, which still shows `shown` while the plan is out.
fn pick_mode(h: &mut H, shown: &str, target: &str) {
    h.get_by_label(&mode_name(shown)).click();
    h.run_steps(3);
    let name = mode_name(target);
    let name = name.strip_prefix("Mode (this project): ").unwrap();
    h.get_by_role_and_label(Role::Button, name).click();
    h.run_steps(3);
}

/// A pick shows at once. Picking the previous Mode before the plan lands takes it back in one step.
#[test]
fn the_old_mode_can_be_picked_again_while_the_plan_is_out() {
    use engine::config::Target;
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened(d.path()), 1400.0);
    open_from_header(&mut h);
    let steps = |h: &H| h.state().history.undo.len();
    let land = |h: &mut H| {
        h.state_mut().hold_plan_results = false;
        assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
        h.run();
    };
    let before = steps(&h);
    h.state_mut().hold_plan_results = true;
    pick_mode(&mut h, "cs", "vanilla");
    assert_eq!(steps(&h), before + 1);
    assert_eq!(h.state().target, Target::Cs, "premise: the plan is out");
    pick_mode(&mut h, "vanilla", "cs");
    let target = |h: &H| h.state().project.as_ref().unwrap().target();
    assert_eq!(target(&h), Some(Target::Cs));
    let after = steps(&h);
    h.run_steps(5);
    assert_eq!(steps(&h), after, "one step for one pick");
    land(&mut h);
    assert_eq!(h.state().target, Target::Cs);
    // The same Mode picked again is no edit.
    pick_mode(&mut h, "cs", "cs");
    assert_eq!(steps(&h), after);

    // An Undo leaves the document without a Mode, and the old one shows until its plan lands.
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened(d.path()), 1400.0);
    open_from_header(&mut h);
    pick_mode(&mut h, "cs", "vanilla");
    land(&mut h);
    h.state_mut().hold_plan_results = true;
    h.state_mut().undo();
    h.run_steps(3);
    assert_eq!(target(&h), None, "premise");
    // The Mode that comes back is no edit, and the one that goes is.
    let all = |h: &H| {
        let (m, text) = (h.state(), h.state().project.as_ref().unwrap().text());
        (text, m.history.undo.len(), m.history.redo.len())
    };
    let undone = all(&h);
    pick_mode(&mut h, "vanilla", "cs");
    assert_eq!(all(&h), undone);
    pick_mode(&mut h, "vanilla", "vanilla");
    land(&mut h);
    assert_eq!(h.state().target, Target::Vanilla);
}

/// A Mode picked while what Mode the documents give can't be worked out is written: unknown is never "already set".
/// Right after Undo the window still shows the undone Mode, and a user config that can't be read just then hid that.
#[cfg(windows)]
#[test]
fn a_mode_picked_again_after_undo_is_written_while_the_user_config_cannot_be_read() {
    use engine::config::Target;
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let user = d.path().join("user.toml");
    std::fs::write(&user, "# none\n").unwrap();
    let mut m = pbr_opened(d.path());
    m.user_config = Some(user.clone());
    let mut h = harness(m, 1400.0);
    open_from_header(&mut h);
    pick_mode(&mut h, "cs", "vanilla");
    h.state_mut().hold_plan_results = false;
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
    h.state_mut().hold_plan_results = true;
    h.state_mut().undo();
    h.run_steps(3);
    let _held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&user)
        .unwrap();
    pick_mode(&mut h, "vanilla", "vanilla");
    let project = h.state().project.as_ref().unwrap();
    assert_eq!(project.target(), Some(Target::Vanilla));
}

/// While the plan of another edit is out, a pick of the Mode the project has anyway is no edit: from the built-in one, a
/// user config and the project's preset. Catches a pick that counts because some plan is out, and so ends Redo.
#[test]
fn the_mode_in_effect_picked_again_behind_another_plan_is_no_edit() {
    use engine::config::{RdoLevel, Target};
    for (from, mode) in [("", "cs"), ("user", "vanilla"), ("preset", "vanilla")] {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        match from {
            "user" => {
                let file = d.path().join("user.toml");
                std::fs::write(&file, "target = \"vanilla\"\n").unwrap();
                m.user_config = Some(file);
                m.replan();
            }
            "preset" => m.set_preset(Some("vanilla-quality".into())),
            _ => {}
        }
        assert!(m.wait_idle(Duration::from_secs(60)));
        let mut h = harness(m, 1400.0);
        open_from_header(&mut h);
        h.state_mut().set_rdo(RdoLevel::Light);
        settle(&mut h);
        h.state_mut().hold_plan_results = true;
        h.state_mut().undo();
        h.run_steps(3);
        let all = |h: &H| {
            let (m, text) = (h.state(), h.state().project.as_ref().unwrap().text());
            (text, m.history.undo.len(), m.history.redo.len())
        };
        let undone = all(&h);
        assert!(undone.2 == 1 && !undone.0.contains("target"), "premise");
        assert!(h.state().full_plan_pending(), "premise");
        pick_mode(&mut h, mode, mode);
        assert_eq!(all(&h), undone, "{from}");
        let other = if mode == "cs" { "vanilla" } else { "cs" };
        pick_mode(&mut h, mode, other);
        assert_eq!(all(&h).1, undone.1 + 1, "{from}: the other one is");
        h.state_mut().hold_plan_results = false;
        settle(&mut h);
        assert_ne!(h.state().target == Target::Cs, mode == "cs", "{from}");
    }
}

#[test]
fn escape_discards_a_typed_cache_limit() {
    use eframe::egui::{Event, Key, Modifiers};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let toml = d.path().join("settings/gui.toml");
    m.settings_path = Some(toml.clone());
    m.open_settings_tab();
    let mut h = harness(m, 1400.0);
    let steps = h.state().history.undo.len();
    let old = h.state().settings.analysis_cache_mb;
    h.get_by_role_and_label(Role::SpinButton, "Analysis cache limit")
        .focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(Event::Text("800".into()));
    h.run();
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert_eq!(h.state().settings.analysis_cache_mb, old);
    assert!(!toml.exists());
    assert_eq!(h.state().history.undo.len(), steps);
}
