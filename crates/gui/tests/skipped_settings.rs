//! Note PV: a setting that needs a choice holds back every export, and each skipped setting has a row.
use crate::support;
use eframe::egui;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use engine::presets::AlsoTarget;
use sdc_gui::model::bottom::{problems, At, Fix, Level, Problem};
use sdc_gui::model::AppModel;
use std::path::Path;
use support::{idle, ready_project, tree_hashes};

const PICK_TARGET: &str = "Pick a value for target first";
const FOREIGN: &[u8] = b"not the DDS Tessalith wrote";

/// `text` becomes the user config of `m`, planned again.
fn user_config(m: &mut AppModel, dir: &Path, text: &str) {
    let path = dir.join("user.toml");
    std::fs::write(&path, text).unwrap();
    m.user_config = Some(path);
    m.replan();
    idle(m);
}

/// The clean project `g/a`, `g/u` with the user config `text`.
fn with_user(dir: &Path, text: &str) -> AppModel {
    let mut m = ready_project(dir, &["a", "u"]);
    user_config(&mut m, dir, text);
    m
}

/// The project's `sdc.toml` becomes `text`, read and planned again.
fn project_text(m: &mut AppModel, dir: &Path, text: &str) {
    std::fs::write(dir.join("textures/sdc.toml"), text).unwrap();
    m.reload_documents();
    idle(m);
}

fn blocks(m: &AppModel) -> Vec<Problem> {
    let rows = problems(m);
    rows.iter()
        .filter(|p| p.level == Level::Blocks)
        .cloned()
        .collect()
}

fn skipped_rows(m: &AppModel) -> Vec<Problem> {
    let rows = problems(m);
    rows.iter()
        .filter(|p| p.level == Level::Warning && p.text.contains("skipped"))
        .cloned()
        .collect()
}

fn harness(m: AppModel) -> Harness<'static, AppModel> {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h
}

#[test]
fn an_open_choice_in_the_user_config_blocks_every_route() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "u"]);
    support::export_through(&mut m);
    idle(&mut m);
    let out = m.item("g/a.png").unwrap().job.clone().unwrap().output;
    std::fs::write(&out, FOREIGN).unwrap();
    support::export_through(&mut m);
    idle(&mut m);
    assert_eq!(m.export.not_written.len(), 1, "guard: a row to overwrite");

    user_config(&mut m, d.path(), "target = \"vanila\"\n");
    assert!(m.dialog.is_none(), "{:?}", m.dialog);
    assert_eq!(m.export_files(), 4, "planning goes on with the default");
    let export = d.path().join("export");
    let before = tree_hashes(&[&export]);
    let nothing = |m: &mut AppModel, route: &str| {
        idle(m);
        assert_eq!(m.review_gate(), Err(PICK_TARGET.into()), "{route}");
        assert_eq!(tree_hashes(&[&export]), before, "{route}");
        assert!(m.review.is_some(), "{route}: Review lists the choice");
        m.close_review();
    };

    m.export.not_written[0].selected = true;
    m.overwrite_not_written().unwrap();
    nothing(&mut m, "Overwrite");
    m.export_clicked();
    m.export_from_review();
    nothing(&mut m, "Review's Export");
    m.replan();
    m.export_clicked();
    nothing(&mut m, "a queued click");
    m.set_export_without_review(true);
    m.header_export_clicked();
    nothing(&mut m, "an export without review");
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle(&mut m);
    let before = tree_hashes(&[d.path().join("export").as_path()]);
    let keys = [m.sets[0].key.clone()].into();
    m.export_sets(keys, "Export set".into());
    idle(&mut m);
    m.export_from_review();
    idle(&mut m);
    assert_eq!(m.review_gate(), Err(PICK_TARGET.into()), "a scoped export");
    assert_eq!(tree_hashes(&[&export]), before, "a scoped export");

    assert!(m.is_dirty(), "guard: the tick is unsaved");
    m.save().unwrap();
    assert!(!m.is_dirty(), "saving works");
}

/// The file changed after the plan, so only the worker's own check can refuse. Catches an export that ends in an error
/// and leaves the old rows.
#[test]
fn a_user_config_that_went_bad_refuses_the_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_user(d.path(), "");
    assert!(m.review_gate().is_ok(), "{:?}", m.review_gate());
    std::fs::write(d.path().join("user.toml"), "target = \"vanila\"\n").unwrap();
    support::export_through(&mut m);
    idle(&mut m);
    assert_eq!(support::dds_under(&d.path().join("export")), 0);
    assert_eq!(m.review_gate(), Err(PICK_TARGET.into()));
    assert_eq!(blocks(&m).len(), 1, "{:#?}", blocks(&m));
}

/// Catches a check of the folder names that only a whole-project export with a tick reaches.
#[test]
fn a_bad_folder_name_holds_a_scoped_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "u"]);
    let elsewhere = d.path().join("elsewhere");
    let name = elsewhere.display().to_string().replace('\\', "/");
    let text = format!("[export]\nalso = [\"vanilla\"]\nnames.pbr = \"{name}\"\n");
    project_text(&mut m, d.path(), &text);
    let keys = [m.sets[0].key.clone()].into();
    m.export_sets(keys, "Export set".into());
    idle(&mut m);
    m.export_from_review();
    idle(&mut m);
    let why = m.review_gate().unwrap_err();
    assert!(why.starts_with("export.names.pbr = "), "{why}");
    assert!(!elsewhere.exists() && support::dds_under(d.path()) == 0);
    let h = harness(m);
    h.get_by_label("Blockers (1)");
    assert_eq!(h.query_all_by_label_contains("export.names.pbr").count(), 1);
}

/// The preset is found by the id it declares: its file has another name.
#[test]
fn a_refused_preset_in_use_is_one_row() {
    let d = tempfile::tempdir().unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::write(
        presets.join("another-name.toml"),
        "schema_version = 1\nid = \"oldy\"\nversion = \"1.0.0\"\nbase = \"cs-qualty\"\n",
    )
    .unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    m.user_presets = Some(presets);
    let one_row = |m: &AppModel, by: &str| {
        let all = problems(m);
        let rows: Vec<_> = all
            .iter()
            .filter(|p| p.text.contains("oldy") || p.text.contains("another-name"))
            .collect();
        assert_eq!(rows.len(), 1, "{by}: {rows:#?}");
        assert_eq!(rows[0].level, Level::Blocks, "{by}");
        assert_eq!(
            rows[0].text, "Preset oldy was skipped: unknown preset 'cs-qualty'",
            "{by}"
        );
        assert_eq!(rows[0].fix, Some(Fix::ChoosePreset), "{by}");
        assert_eq!(m.review_gate(), Err(rows[0].text.clone()), "{by}");
    };
    project_text(&mut m, d.path(), "preset = \"oldy\"\n");
    one_row(&m, "the project");
    project_text(&mut m, d.path(), "");
    assert!(m.review_gate().is_ok(), "guard: not in use, a warning");
    user_config(&mut m, d.path(), "preset = \"oldy\"\n");
    one_row(&m, "the user config");
}

fn click(h: &mut Harness<'static, AppModel>, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run();
}

/// Catches menus that hand on a click only when it changes what they show.
#[test]
fn picking_the_value_shown_settles_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_user(d.path(), "target = \"vanila\"\n");
    m.open_settings_tab();
    let mut h = harness(m);
    let shown = "Community Shaders (cs)";
    click(
        &mut h,
        Role::ComboBox,
        &format!("Mode (this project): {shown}"),
    );
    click(&mut h, Role::Button, shown);
    idle(h.state_mut());
    let text = h.state().project.as_ref().unwrap().text();
    assert!(text.contains("target = \"cs\""), "{text}");
    assert!(h.state().review_gate().is_ok());

    for user in [
        "preset = \"ghost\"\n",
        "preset = 3\n",
        "preset = \"cs-max\"\n",
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = with_user(d.path(), user);
        assert_eq!(m.review_gate().is_ok(), user.contains("cs-max"), "{user}");
        m.choose_preset = Some(0);
        let mut h = harness(m);
        h.get_by_label("cs-quality · default").click();
        h.run();
        let m = h.state_mut();
        idle(m);
        let text = m.project.as_ref().unwrap().text();
        assert!(text.contains("preset = \"cs-quality\""), "{user}: {text}");
        assert_eq!(m.batch_preset, "cs-quality", "{user}");
        assert!(m.review_gate().is_ok(), "{user}: {:?}", m.review_gate());
    }
}

/// The project's own missing preset has **Use the default**: that text goes, one Undo brings it back.
#[test]
fn use_the_default_removes_only_that_text() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let line = "preset = \"ghost\"\n";
    let text = format!("target = \"cs\"\n{line}# mine\n[defaults]\nmips.filter = \"box\"\n");
    project_text(&mut m, d.path(), &text);
    m.toggle_tab(sdc_gui::model::bottom::BottomTab::Problems);
    let mut h = harness(m);
    let now = |h: &Harness<'static, AppModel>| h.state().project.as_ref().unwrap().text();
    let before = now(&h);
    assert!(before.starts_with(&text), "guard: {before}");
    click(&mut h, Role::Button, "Use the default for preset");
    assert_eq!(now(&h), before.replace(line, ""));
    idle(h.state_mut());
    assert!(h.state().review_gate().is_ok());
    h.state_mut().undo();
    assert_eq!(now(&h), before);
}

#[test]
fn the_user_config_row_has_no_reset() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_user(d.path(), "[export]\nalso = [\"vanilla\"]\n");
    let file = d.path().join("user.toml");
    let rows = blocks(&m);
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let start = format!("{}: \"", file.display());
    let end = "\" can't be used. Until you pick a value: it is ignored.";
    assert!(
        rows[0].text.starts_with(&start) && rows[0].text.ends_with(end),
        "{}",
        rows[0].text
    );
    assert_eq!(rows[0].at, At::Project);
    assert_eq!(rows[0].fix, Some(Fix::OpenInEditor(file)));
    assert_eq!(rows[0].second_fix, None);
    m.export_clicked();
    let h = harness(m);
    h.get_by_label("Blockers (1)");
    h.get_by_role_and_label(Role::Button, "Open in editor");
    assert!(h.query_by_label_contains("Use the default").is_none());
}

/// Catches a mark kept by the row's sentence (two rows read alike) and one that takes the project's `sdc.toml` for a
/// preset file of that name.
#[test]
fn each_warning_row_is_marked_by_itself() {
    let d = tempfile::tempdir().unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::write(
        presets.join("sdc.toml"),
        "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\nnonsense = 1\n",
    )
    .unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    m.user_presets = Some(presets);
    user_config(&mut m, d.path(), "nonsense = 1\n[defaults]\nnonsense = 1\n");
    let rows = skipped_rows(&m);
    assert_eq!(rows.len(), 3, "{rows:#?}");
    assert!(rows.iter().all(|r| r.code.is_none() && r.fix.is_none()));
    let mut texts: Vec<_> = rows.iter().map(|r| r.text.clone()).collect();
    texts.sort();
    texts.dedup();
    assert_eq!(texts.len(), 2, "guard: two rows read alike: {texts:#?}");

    m.set_export_without_review(true);
    for (done, _) in rows.iter().enumerate() {
        m.header_export_clicked();
        assert!(m.review.is_some(), "an open row holds the export back");
        m.close_review();
        let row = skipped_rows(&m)
            .into_iter()
            .find(|r| !r.intended)
            .expect("an open row");
        m.mark_intended(row.mark.clone().unwrap(), true, &row.text);
        idle(&mut m);
        let open = skipped_rows(&m).iter().filter(|r| !r.intended).count();
        assert_eq!(open, 2 - done);
    }
    m.header_export_clicked();
    assert!(m.review.is_none(), "nothing is left to look at");
    idle(&mut m);
    assert_eq!(m.export.summary.as_ref().unwrap().exit_code(), 0);
}
