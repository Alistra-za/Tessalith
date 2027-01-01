//! Note PV: a setting that needs a choice holds back every export, and each skipped setting has a row.
use crate::support;
use eframe::egui;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use engine::presets::AlsoTarget;
use sdc_gui::model::bottom::{problems, At, Fix, Level, Problem};
use sdc_gui::model::AppModel;
use std::path::Path;
use support::{idle, ready_project, tree_hashes};

#[path = "../../engine/tests/old_files/mod.rs"]
mod old_files;

const PICK_TARGET: &str = "Pick a mode first";
const FOREIGN: &[u8] = b"not the DDS Tessalith wrote";

/// `text` becomes the user config of `m`, planned again.
pub(crate) fn user_config(m: &mut AppModel, dir: &Path, text: &str) {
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
pub(crate) fn project_text(m: &mut AppModel, dir: &Path, text: &str) {
    std::fs::write(dir.join("textures/sdc.toml"), text).unwrap();
    m.reload_documents();
    idle(m);
}

pub(crate) fn blocks(m: &AppModel) -> Vec<Problem> {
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

pub(crate) fn harness(m: AppModel) -> Harness<'static, AppModel> {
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

    user_config(&mut m, d.path(), "targt = \"vanila\"\n");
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
    std::fs::write(d.path().join("user.toml"), "targt = \"vanila\"\n").unwrap();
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
        let why = "Preset oldy was skipped: unknown preset 'cs-qualty'";
        let meanwhile = "Until you pick a preset, Tessalith uses cs-quality.";
        assert_eq!(rows[0].text, format!("{why}. {meanwhile}"), "{by}");
        assert_eq!(rows[0].fix, Some(Fix::ChoosePreset), "{by}");
        assert_eq!(m.review_gate(), Err(why.into()), "{by}");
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
    let mut m = with_user(d.path(), "targt = \"vanila\"\n");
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

/// The user's comments above, beside and below a setting outlive it: on the next entry, else at the end. Catches a
/// removal that takes them along, one that keeps only those above, and one that moves all of them to the end.
#[test]
fn use_the_default_keeps_the_comments_around_it() {
    // Both types are written, so that opening adds nothing to the text.
    let files = "[files.\"g/a.png\"]\nsubtype = \"diffuse\"\n\n[files.\"g/a_n.png\"]\nsubtype = \"normal\"\n";
    let export = "[export] # side\n# above\nalso = [\"vanilla\"] # beside\n";
    let names = "[export.names]\npbr = \"Custom\"\n\n[export]\nalso = [\"vanilla\"]\n\n";
    let kept = "# above\n# beside\n# below\n";
    let cases = [
        (
            "preset",
            format!("# above\npreset = \"ghost\" # beside\n# below\ntarget = \"cs\"\n{files}"),
            format!("{kept}target = \"cs\"\n{files}"),
        ),
        (
            "preset",
            format!("target = \"cs\"\n# above\npreset = \"ghost\"\n\n# below\n{files}"),
            format!("target = \"cs\"\n# above\n\n# below\n{files}"),
        ),
        (
            "export.also",
            format!("{export}# below\nskip = [\"x\"]\n{files}"),
            format!("[export] # side\n{kept}skip = [\"x\"]\n{files}"),
        ),
        (
            "export.also",
            format!("# head\n{export}# below\n{files}"),
            format!("# head\n# side\n{kept}{files}"),
        ),
        (
            "export.also",
            format!("{files}\n# head\n{export}# below\n"),
            format!("{files}\n# head\n# side\n{kept}"),
        ),
        // The child table stands before its parent.
        (
            "preset",
            format!("# above\npreset = \"ghost\" # beside\n\n# below\n{names}{files}"),
            format!("# above\n# beside\n\n# below\n{names}{files}"),
        ),
    ];
    for (path, text, want) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready_project(d.path(), &["a"]);
        project_text(&mut m, d.path(), &text);
        let now = |m: &AppModel| m.project.as_ref().unwrap().text();
        let before = now(&m);
        assert_eq!(before, text, "guard");
        let path: Vec<String> = path.split('.').map(String::from).collect();
        m.use_default(&path);
        assert_eq!(now(&m), want);
        idle(&mut m);
        m.undo();
        assert_eq!(now(&m), before, "one undo step");
        m.redo();
        idle(&mut m);
        m.save().unwrap();
        let saved = std::fs::read_to_string(d.path().join("textures/sdc.toml")).unwrap();
        assert_eq!(saved.replace("\r\n", "\n"), want);
    }
}

/// Ruling Y. Catches a row that starts with a long path, one that names no value it uses, and one that asks for a value
/// where none can be right.
#[test]
fn a_row_says_what_is_wrong_and_what_to_do() {
    let mode = "Until you pick a mode, Tessalith uses Community Shaders.";
    let preset = "Until you pick a preset, Tessalith uses cs-quality.";
    let remove =
        "works only in a project's sdc.toml. Remove it from the user config, then click Reload.";
    let cases = [
        (
            "targt = \"vanila\"\n",
            format!("User config: \"targt\" can't be used. {mode}"),
            PICK_TARGET.to_string(),
        ),
        (
            "preset = 3\n",
            format!("User config: \"preset = 3\" can't be used. {preset}"),
            "Pick a preset first".into(),
        ),
        (
            "preset = \"ghost\"\n",
            format!("Preset ghost is not installed. {preset}"),
            "Preset ghost is not installed".into(),
        ),
        (
            "[export]\nalso = [\"vanilla\"]\n",
            format!("User config: [export] {remove}"),
            "Remove [export] from the user config first".into(),
        ),
        (
            "[inputs.\"g/a.png\"]\nas = \"g/b.png\"\n",
            format!("User config: [inputs] {remove}"),
            "Remove [inputs] from the user config first".into(),
        ),
        (
            "[files.\"g/a.png\"]\nhelper.fills = [\"n.ba\"]\n",
            format!("User config: [files] {remove}"),
            "Remove [files] from the user config first".into(),
        ),
        (
            "[exprt]\nalso = [\"vanilla\"]\n",
            "User config: \"exprt\" is an unknown setting. Remove it from the user config, then click Reload."
                .into(),
            "Remove \"exprt\" from the user config first".into(),
        ),
        (
            "[defaults]\nhelper.fills = 3\n",
            "User config: \"helper\" can't be used. Until you fix it, Tessalith fills the channels set elsewhere, or \
             the suggested ones where none are set."
                .into(),
            "Fix defaults.helper in the user config first".into(),
        ),
        (
            "[defaults]\nvalidation.mips = \"al\"\n",
            "User config: \"validation.mips = al\" can't be used. Until you fix it, Tessalith uses the value set \
             elsewhere, or the default."
                .into(),
            "Fix defaults.validation.mips in the user config first".into(),
        ),
    ];
    for (user, text, gate) in cases {
        let d = tempfile::tempdir().unwrap();
        let m = with_user(d.path(), user);
        let rows = blocks(&m);
        assert_eq!(rows.len(), 1, "{user}: {rows:#?}");
        assert_eq!(rows[0].text, text, "{user}");
        assert_eq!(m.review_gate(), Err(gate), "{user}");
        let file = d.path().join("user.toml").display().to_string();
        let hover = rows[0].detail.clone().unwrap_or_default();
        assert!(hover.contains(&file), "{user}: {hover}");
    }
}

/// egui-ui-rules 3.4. Catches a path that left the row and is nowhere else, in a blocker and in a warning.
#[test]
fn the_full_path_is_on_hover() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_user(d.path(), "targt = \"vanila\"\nnonsense = 1\n");
    m.toggle_tab(sdc_gui::model::bottom::BottomTab::Problems);
    let file = d.path().join("user.toml").display().to_string();
    let mut h = harness(m);
    let shown = |h: &Harness<'static, AppModel>| h.query_all_by_label_contains(&file).count();
    assert_eq!(shown(&h), 0, "no row shows it");
    for start in ["User config: \"targt", "User config: skipped"] {
        h.query_all_by_role(Role::Label)
            .find(|n| n.value().is_some_and(|l| l.starts_with(start)))
            .unwrap_or_else(|| panic!("no row {start}"))
            .hover();
        h.run_steps(5);
        assert!(shown(&h) > 0, "{start}");
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_steps(5);
    }
}

#[test]
fn the_user_config_row_has_no_reset() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_user(d.path(), "[export]\nalso = [\"vanilla\"]\n");
    let file = d.path().join("user.toml");
    let rows = blocks(&m);
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].at, At::Project);
    assert_eq!(rows[0].fix, Some(Fix::OpenInEditor(file)));
    assert_eq!(rows[0].second_fix, None);
    m.export_clicked();
    let h = harness(m);
    h.get_by_label("Blockers (1)");
    h.get_by_role_and_label(Role::Button, "Open in editor");
    assert!(h.query_by_label_contains("Use the default").is_none());
}

/// Ruling W: `sdc-project.toml` travels with the mod. Catches a mark that names a place on this computer, and one that a
/// move of the user config or of the presets folder loses.
#[test]
fn a_mark_holds_no_path_of_this_computer() {
    let d = tempfile::tempdir().unwrap();
    let preset = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\nnonsense = 1\n";
    let config = |m: &mut AppModel, at: &str, file: &str| {
        let dir = d.path().join(at);
        let presets = dir.join("presets");
        std::fs::create_dir_all(&presets).unwrap();
        std::fs::write(presets.join(file), preset).unwrap();
        m.user_presets = Some(presets);
        user_config(m, &dir, "nonsense = 1\n");
        assert_eq!(skipped_rows(m).len(), 2, "{at}");
    };
    let mut m = ready_project(d.path(), &["a"]);
    config(&mut m, "here", "mine.toml");
    for row in skipped_rows(&m) {
        m.mark_intended(row.mark.clone().unwrap(), true, &row.text);
        idle(&mut m);
    }
    m.save().unwrap();
    let doc = m.sets_doc.as_ref().unwrap().path().to_path_buf();
    let text = std::fs::read_to_string(doc).unwrap();
    // The chosen export folder stands in this file too, on its own line.
    let marks = text.lines().find(|l| l.starts_with("intended")).unwrap();
    assert_eq!(marks.matches("nonsense").count(), 2, "guard: {marks}");
    for word in ["user.toml", "mine.toml", "here", "\\", ":"] {
        assert!(!marks.contains(word), "{word}: {marks}");
    }

    let root = d.path().join("textures");
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    config(&mut m, "there", "renamed.toml");
    let rows = skipped_rows(&m);
    assert!(rows.iter().all(|r| r.intended), "{rows:#?}");
}

/// Catches a mark that takes two presets for one because their ids differ only in spaces.
#[test]
fn presets_whose_ids_differ_in_spaces_are_marked_one_by_one() {
    let d = tempfile::tempdir().unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    for (file, id) in [("one.toml", "soft light"), ("two.toml", "soft  light")] {
        let text = format!("schema_version = 1\nid = \"{id}\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\nnonsense = 1\n");
        std::fs::write(presets.join(file), text).unwrap();
    }
    let mut m = ready_project(d.path(), &["a"]);
    m.user_presets = Some(presets);
    m.replan();
    idle(&mut m);
    let marked = |m: &AppModel| skipped_rows(m).iter().filter(|r| r.intended).count();
    assert_eq!((skipped_rows(&m).len(), marked(&m)), (2, 0), "guard");
    for done in 1..=2 {
        let mut rows = skipped_rows(&m).into_iter();
        let row = rows.find(|r| !r.intended).unwrap();
        m.mark_intended(row.mark.unwrap(), true, &row.text);
        idle(&mut m);
        assert_eq!(marked(&m), done);
    }
}

/// The question names one file. Catches a **Delete the file** that takes the file the id stands for now: an identical
/// backup, once a new plan has read the folder again; and one that takes the file asked about although the creator shows
/// another by now (`picked`).
#[test]
fn delete_hits_the_file_it_asked_about() {
    for picked in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let presets = d.path().join("presets");
        std::fs::create_dir_all(&presets).unwrap();
        let [asked, backup] = ["a.toml", "z.toml"].map(|f| presets.join(f));
        let text =
            "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
        std::fs::write(&asked, text).unwrap();
        std::fs::write(&backup, text).unwrap();
        let mut m = ready_project(d.path(), &["a"]);
        m.user_presets = Some(presets);
        project_text(&mut m, d.path(), "preset = \"mine\"\n");
        m.open_presets();
        let mut h = harness(m);
        let question = format!("Delete {}?", asked.display());
        click(&mut h, Role::Button, "Delete…");
        assert!(h.query_by_label(&question).is_some(), "guard");

        let mut kept = vec![backup];
        if picked {
            // The first file by name is the one that is loaded.
            let first = asked.with_file_name("0.toml");
            std::fs::write(&first, text).unwrap();
            h.state_mut().presets_model().select("mine");
            kept.extend([asked, first]);
        } else {
            std::fs::remove_file(&asked).unwrap();
            h.state_mut().replan();
            idle(h.state_mut());
        }
        h.run();
        assert!(h.query_by_label(&question).is_some(), "{picked}");
        click(&mut h, Role::Button, "Delete the file");
        for file in kept {
            assert_eq!(std::fs::read_to_string(file).unwrap(), text, "{picked}");
        }
        let creator = h.state_mut().presets_model();
        assert!(creator.draft.is_some() && creator.id() == "mine");
        let said = creator.error.clone().unwrap_or_default();
        assert!(
            said.contains("a.toml") && said.contains("deleted"),
            "{said}"
        );
    }
}

/// Catches a menu that keeps offering a preset the plan no longer found, one whose refresh loses the creator's draft or
/// its question, and a pick of the preset already named that plans nothing.
#[test]
fn the_preset_menu_is_as_fresh_as_the_plan() {
    let d = tempfile::tempdir().unwrap();
    let presets = d.path().join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    let file = presets.join("mine.toml");
    let text = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    std::fs::write(&file, text).unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    m.user_presets = Some(presets);
    project_text(&mut m, d.path(), "preset = \"mine\"\n");
    let offered = |m: &mut AppModel| m.preset_choices().contains(&"mine".to_string());
    assert!(offered(&mut m), "guard");
    m.presets_model().select("mine");
    m.presets_model().duplicate();
    m.presets_model().set_id("draft");
    m.presets_model().changed_on_disk = true;
    m.presets_model().error = Some("said".into());

    std::fs::remove_file(&file).unwrap();
    m.replan();
    idle(&mut m);
    assert!(m.review_gate().is_err(), "guard");
    assert!(!offered(&mut m));
    let creator = m.presets_model();
    assert_eq!((creator.id().as_str(), creator.dirty()), ("draft", true));
    assert!(creator.changed_on_disk);
    assert_eq!(creator.error.as_deref(), Some("said"));

    std::fs::write(&file, text).unwrap();
    m.open_presets();
    assert!(offered(&mut m), "guard: the creator read the folder again");
    let before = m.project.as_ref().unwrap().text();
    m.presets_open = false;
    m.choose_preset = Some(0);
    let mut h = harness(m);
    let entry = h
        .query_all_by_role(Role::Button)
        .find(|n| n.accesskit_node().label().as_deref() == Some("mine"));
    entry.expect("the menu's entry").click();
    h.run();
    let m = h.state_mut();
    idle(m);
    assert!(m.review_gate().is_ok(), "{:?}", m.review_gate());
    assert_eq!(m.batch_preset, "mine");
    assert_eq!(m.project.as_ref().unwrap().text(), before);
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

/// Types written by hand, so that opening records nothing.
pub(crate) const TYPED: &str =
    "[files.\"g/a.png\"]\nsubtype = \"diffuse\"\n\n[files.\"g/a_n.png\"]\nsubtype = \"normal\"\n";

pub(crate) fn text_of(m: &AppModel) -> String {
    m.project.as_ref().unwrap().text()
}

/// The clean project `g/a` opened again with `text` as its `sdc.toml`, which opening leaves as it is.
#[track_caller]
pub(crate) fn project(dir: &Path, text: &str) -> AppModel {
    let mut m = ready_project(dir, &["a"]);
    project_text(&mut m, dir, text);
    assert_eq!(text_of(&m), text, "opening writes nothing");
    assert!(!m.toml_unusable(), "{text}: {:?}", m.banner);
    m
}

/// One blocker row for each kind of project setting that needs a choice, no route that writes with it open, and its
/// button. Catches a file refused whole, a row lost or doubled, and a button that finds no text to remove.
#[test]
fn a_project_with_unusable_settings_opens_editable() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let rule = "[[rules]]\nmatch.glob = \"zzz\"\noverrides.format = \"bc7\"\n\n";
    for (bad, path) in [
        ("targt = \"vanilla\"\n", "targt"),
        ("preset = 3\n", "preset"),
        ("prest = \"x\"\n", "prest"),
        ("export = 3\n", "export"),
        ("[exprt]\nalso = [\"cm\"]\n\n", "exprt"),
        ("[export]\nalso = [\"cm\", \"vanila\"]\n\n", "export/also"),
        ("[export]\nbogus = 1\n\n", "export/bogus"),
        ("[export]\nskip = [\"a\", 3]\n\n", "export/skip"),
        ("[export]\nnames = \"x\"\n\n", "export/names"),
        ("[export.names]\npbr = 1\n\n", "export/names/pbr"),
        ("inputs = 3\n", "inputs"),
        ("[input.\"g/a.png\"]\nas = \"g/b.png\"\n\n", "input"),
        ("[inputs]\n\"g/a.png\" = \"g/b.png\"\n\n", "inputs/g/a.png"),
        ("[inputs.\"g/a.png\"]\nas = 3\n\n", "inputs/g/a.png"),
        (
            "[defaults]\nvalidation.mips = \"none\"\n\n",
            "defaults/validation/mips",
        ),
        (
            "[defaults]\n\"validation.mips\" = \"all\"\n\n",
            "defaults/validation.mips",
        ),
        (
            "[subtypes.glow]\nhelper.fills = []\n\n",
            "subtypes/glow/helper",
        ),
        ("[files.\"g/z.png\"]\nhelper = 5\n\n", "files/g/z.png/helper"),
        (
            "[[rules]]\nmatch.glob = \"[\"\noverrides.validation.mips = \"all\"\n\n",
            "rules/0",
        ),
        (
            &format!("{rule}[[rules]]\nmatch.glob = \"zz\"\noverrides.format = \"bc7\"\noverrides.validation.mips = 1\n\n"),
            "rules/1/overrides/validation/mips",
        ),
    ] {
        let text = format!("{bad}{TYPED}");
        project_text(&mut m, d.path(), &text);
        assert!(!m.toml_unusable(), "{bad}: {:?}", m.banner);
        assert_eq!(text_of(&m), text);
        let rows = blocks(&m);
        assert_eq!(rows.len(), 1, "{bad}: {rows:#?}");
        let fixes = [&rows[0].fix, &rows[0].second_fix];
        let button = fixes.into_iter().flatten().find_map(|f| match f {
            Fix::UseDefault(p) => Some(p.clone()),
            _ => None,
        });
        let button = button.unwrap_or_else(|| panic!("{bad}: no button"));
        assert_eq!(button.join("/"), path, "{bad}");
        assert_eq!(skipped_rows(&m).len(), 0, "{bad}: one row, not two");

        support::export_through(&mut m);
        idle(&mut m);
        m.export_from_review();
        idle(&mut m);
        m.close_review();
        assert!(m.review_gate().is_err(), "{bad}");
        assert_eq!(support::dds_under(d.path()), 0, "{bad}");

        let steps = m.history.undo.len();
        m.use_default(&button);
        idle(&mut m);
        assert_eq!(m.history.undo.len(), steps + 1, "{bad}");
        assert!(blocks(&m).is_empty(), "{bad}: {:#?}", blocks(&m));
        assert!(m.review_gate().is_ok(), "{bad}: {:?}", m.review_gate());
        assert!(text_of(&m).ends_with(TYPED), "{}", text_of(&m));
        if bad.starts_with(rule) {
            assert!(text_of(&m).starts_with(rule), "{}", text_of(&m));
        }
        m.undo();
        idle(&mut m);
        assert_eq!(text_of(&m), text, "{bad}");
        assert_eq!(blocks(&m).len(), 1, "{bad}");
    }
}

/// The user's own pick or reset of a setting settles its row, and a value the engine can't use is never the edit's doing.
#[test]
fn picking_or_resetting_clears_the_row() {
    type Edit = fn(&mut AppModel);
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let own = |line: &str| {
        TYPED.replace(
            "subtype = \"diffuse\"\n",
            &format!("subtype = \"diffuse\"\n{line}\n"),
        )
    };
    let cases: [(String, Edit, &str); 7] = [
        (
            format!("target = \"vanila\"\n{TYPED}"),
            |m| m.set_target(engine::config::Target::Cs),
            "target = \"cs\"\n",
        ),
        (
            format!("preset = 3 # mine\n{TYPED}"),
            |m| m.set_preset(None),
            "# mine\n[files",
        ),
        (
            format!("[export]\nalso = [\"vanila\"] # why\n\n{TYPED}"),
            |m| m.set_also_tick(AlsoTarget::Vanilla, true),
            "also = [\"vanilla\"] # why\n",
        ),
        (
            own("format = \"bc9\" # why"),
            |m| m.set_field("g/a.png", "format", serde_json::json!("bc1")),
            "format = \"bc1\" # why\n",
        ),
        (
            own("format = \"bc9\" # why"),
            |m| m.clear_field("g/a.png", "format"),
            "# why\n",
        ),
        (
            own("alpha.exact_opaque = true\nencoder.channel_guard.a = false"),
            |m| m.clear_field("g/a.png", "encoder.channel_guard"),
            "subtype = \"diffuse\"\n\n",
        ),
        (
            TYPED.replace("\"diffuse\"", "\"Diffuse\" # why"),
            |m| m.set_field("g/a.png", "subtype", serde_json::json!("diffuse")),
            "subtype = \"diffuse\" # why\n",
        ),
    ];
    for (text, edit, want) in cases {
        project_text(&mut m, d.path(), &text);
        assert_eq!(text_of(&m), text, "opening writes nothing");
        let refused = |m: &AppModel| {
            if text.starts_with("target =") {
                assert_eq!(m.plan_exit_code, Some(2));
                assert!(m.review_gate().unwrap_err().contains("vanila"));
            } else {
                assert_eq!(blocks(m).len() + skipped_rows(m).len(), 1, "{text}");
            }
        };
        refused(&m);
        edit(&mut m);
        idle(&mut m);
        let now = text_of(&m);
        assert!(now.contains(want), "{now}");
        assert_eq!(skipped_rows(&m).len() + blocks(&m).len(), 0, "{now}");
        m.undo();
        idle(&mut m);
        assert_eq!(text_of(&m), text);
        refused(&m);
    }
}

/// Catches a row that waits for the full plan, and one that goes before the user's edit is planned at all.
#[test]
fn a_fixed_text_drops_its_row_at_once() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(
        d.path(),
        &TYPED.replace("\"diffuse\"\n", "\"diffuse\"\nalpha.threshold = 300\n"),
    );
    assert_eq!(skipped_rows(&m).len(), 1);
    m.hold_plan_results = true;
    m.set_field("g/a.png", "alpha.threshold", serde_json::json!(90));
    assert!(skipped_rows(&m).is_empty(), "{:#?}", skipped_rows(&m));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        m.poll();
        let held = m.take_held();
        let mut partials = held
            .into_iter()
            .filter(|x| matches!(x, sdc_gui::worker::WorkerMsg::Partial { .. }));
        if let Some(partial) = partials.next() {
            m.handle_held(partial);
            break;
        }
        assert!(std::time::Instant::now() < end, "no partial plan");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(skipped_rows(&m).is_empty());
    let job = m.item("g/a.png").unwrap().job.as_ref().unwrap();
    assert_eq!(job.profile.alpha.threshold, 90, "the partial landed");
}

/// Undo, Redo and the crash recovery bring the text back with its row. Catches a list that outlives the text it was
/// made from.
#[test]
fn undo_redo_and_recovery_bring_it_back() {
    let d = tempfile::tempdir().unwrap();
    let line = "targt = \"vanilla\" # mine\n";
    let text = format!("{line}{TYPED}");
    let mut m = project(d.path(), &text);
    let row = |m: &AppModel| (blocks(m).len(), m.review_gate().is_err());
    assert_eq!(row(&m), (1, true));
    m.use_default(&["targt".into()]);
    idle(&mut m);
    assert_eq!(row(&m), (0, false));
    let without = text_of(&m);
    assert_eq!(without, format!("# mine\n{TYPED}"));
    m.undo();
    idle(&mut m);
    assert_eq!((text_of(&m), row(&m)), (text.clone(), (1, true)));
    m.redo();
    idle(&mut m);
    assert_eq!((text_of(&m), row(&m)), (without.clone(), (0, false)));
    m.save().unwrap();

    let toml = d.path().join("textures/sdc.toml");
    std::fs::File::options()
        .write(true)
        .open(&toml)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400))
        .unwrap();
    sdc_gui::crash_log::write_recovery_one(&toml, &text).unwrap();
    let mut m = support::opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    idle(&mut m);
    assert_eq!((text_of(&m), row(&m)), (text, (1, true)));
    m.undo();
    idle(&mut m);
    assert_eq!((text_of(&m), row(&m)), (without, (0, false)));
}

/// No edit of another setting touches the text: through Save, Undo, Redo and a reopened file. `NOTE` stands for the
/// comment beside each.
#[test]
fn skipped_text_survives_the_edits_beside_it() {
    use engine::config::{ColorTag, Format, ResizeMode};
    type Edit = fn(&mut AppModel);
    const A: &str = "g/a.png";
    let cases: [(&str, Edit); 9] = [
        ("color.tag = \"sgrb\" # NOTE", |m| {
            m.set_format(A, Format::Bc3, ColorTag::Unorm)
        }),
        ("format = \"bc7\"\ncolor.tag = \"sgrb\" # NOTE", |m| {
            m.clear_field(A, "format")
        }),
        ("encoder.bc7_weights = \"alfa\" # NOTE", |m| {
            m.set_format(A, Format::Bc3, ColorTag::Unorm)
        }),
        (
            "encoder.channel_guard.r = true\nencoder.channel_guard.x = 1 # NOTE",
            |m| m.clear_field(A, "encoder.channel_guard"),
        ),
        (
            "encoder.bc7_weights = \"linear\"\nencoder.perceptual = \"yes\" # NOTE",
            |m| m.clear_field(A, "encoder.bc7_weights"),
        ),
        ("resize_relative_to = \"slot9\" # NOTE", |m| {
            m.set_own_size(A, ResizeMode::Half)
        }),
        ("resize = \"half\"\nformt = \"bc1\" # NOTE", |m| {
            m.reset_all_settings(&[A.into()])
        }),
        ("allow = [\"NOPE\"] # NOTE", |m| {
            m.decide(
                A,
                sdc_gui::model::Answer::Acknowledge(engine::codes::Code::DimSmall),
            )
        }),
        ("mips.bake_clmp = 0.3 # NOTE", |m| {
            m.set_field(A, "mips.levels", serde_json::json!(2))
        }),
    ];
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    for (lines, edit) in cases {
        let text = TYPED.replace("\"diffuse\"\n", &format!("\"diffuse\"\n{lines}\n"));
        project_text(&mut m, d.path(), &text);
        assert_eq!(text_of(&m), text, "opening writes nothing");
        let bad = lines.lines().last().unwrap();
        let kept = |t: &str| {
            let code = bad.split_once(" = ").unwrap().1;
            t.matches("NOTE").count() == 1
                && (t.contains(bad)
                    || (bad.starts_with("allow") && t.contains("\"NOPE\"") && !code.is_empty()))
        };
        edit(&mut m);
        idle(&mut m);
        let after = text_of(&m);
        assert_ne!(after, text, "{lines}: the edit did nothing");
        assert!(kept(&after), "{lines}:\n{after}");
        m.undo();
        idle(&mut m);
        assert_eq!(text_of(&m), text, "{lines}: Undo");
        m.redo();
        idle(&mut m);
        assert_eq!(text_of(&m), after, "{lines}: Redo");
        m.save().unwrap();
        let file = d.path().join("textures/sdc.toml");
        assert_eq!(
            std::fs::read_to_string(file).unwrap(),
            after,
            "{lines}: Save"
        );
        m.reload_documents();
        idle(&mut m);
        assert_eq!(text_of(&m), after, "{lines}: reopened");
    }
}

/// Six cube files with codes and comments of their own. Catches a face's text lost to a copy from the first, and **Use the
/// default** repeated on the others.
#[test]
fn cube_faces_keep_their_own_text() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("textures/g");
    std::fs::create_dir_all(&dir).unwrap();
    let faces = ["px", "nx", "py", "ny", "pz", "nz"];
    let mut entries = vec![];
    for (i, f) in faces.iter().enumerate() {
        image::RgbImage::from_pixel(16, 16, image::Rgb([30 + 40 * i as u8, 20, 10]))
            .save(dir.join(format!("chrome_e_{f}.png")))
            .unwrap();
        entries.push(format!(
            "[files.\"g/chrome_e_{f}.png\"]\nsubtype = \"cubemap\"\nformt = {i} # of {f}\nallow = [\"DIM-SMALL\", \"NOPE\"]\n\n"
        ));
    }
    let text = entries.concat();
    std::fs::write(d.path().join("textures/sdc.toml"), &text).unwrap();
    let mut m = support::opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    idle(&mut m);
    assert_eq!(text_of(&m), text, "opening writes nothing");
    let key = "g/chrome_e_px.png";
    assert!(m.item(key).unwrap().job.as_ref().unwrap().cube.is_some());
    m.set_field(key, "cubemap.yaw", serde_json::json!(90));
    idle(&mut m);
    let (first, rest) = text.split_once("\n\n").unwrap();
    let now = text_of(&m);
    assert!(now.starts_with(first) && now.ends_with(rest), "{now}");
    m.undo();
    idle(&mut m);
    m.use_default(&["files".into(), key.into(), "formt".into()]);
    idle(&mut m);
    assert_eq!(
        text_of(&m),
        text.replace("formt = 0 # of px\n", "# of px\n")
    );
}

/// An automatic write that the text stops must not start a plan that wants to write it again.
#[test]
fn planning_settles_over_unusable_text() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    support::colour(&d.path().join("textures/g/a_rmaos.png"), 120);
    let normal = "[files.\"g/a_n.png\"]\n";
    let pbr = "[files.\"g/a.png\"]\nsubtype = \"pbr_albedo\"\n\n[files.\"g/a_rmaos.png\"]\nsubtype = \"rmaos\"\n\n";
    for text in [
        "files = 5\n".to_string(),
        "[files]\n\"g/a.png\" = 5\n\"g/a_n.png\" = 5\n\"g/a_rmaos.png\" = 5\n".into(),
        format!("{pbr}{normal}subtype = {{ a = 1 }}\n"),
        format!("{pbr}{normal}subtype = \"Normal\"\n"),
        // The normal of a PBR set, which the recorder would write as `pbr_normal`.
        format!("{pbr}{normal}formt = \"bc7\"\n"),
        format!("{pbr}{normal}alpha = 5\n"),
    ] {
        std::fs::write(d.path().join("textures/sdc.toml"), &text).unwrap();
        let plans = m.generation();
        m.reload_documents();
        idle(&mut m);
        assert!(!m.toml_unusable(), "{text}: {:?}", m.banner);
        assert!(
            m.generation() - plans <= 2,
            "{text}: {}",
            m.generation() - plans
        );
        assert_eq!(text_of(&m), text, "nothing is written");
        assert!(!m.is_dirty(), "{text}");
        let listed = m.sets_doc.as_ref().unwrap().text();
        assert!(!listed.contains("pbr_normal"), "{text}: {listed}");
        let (plans, rev) = (m.generation(), m.project.as_ref().unwrap().rev());
        m.replan();
        idle(&mut m);
        assert_eq!(m.generation() - plans, 1, "{text}");
        assert_eq!(m.project.as_ref().unwrap().rev(), rev, "{text}");
    }
    project_text(&mut m, d.path(), pbr);
    assert!(text_of(&m).contains("pbr_normal"), "guard: {}", text_of(&m));
}

/// Note PV: the clean-up of a format the type doesn't allow leaves an entry with text that can't be used alone.
#[test]
fn a_format_is_not_cleaned_up_beside_unusable_text() {
    for (bad, cleaned) in [("", true), ("formt = 1 # mine\n", false)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready_project(d.path(), &["a"]);
        // PBR albedo is sRGB only.
        let typed = "[files.\"g/a.png\"]\nsubtype = \"pbr_albedo\"\nformat = \"bc7\"\ncolor.tag = \"unorm\"\n";
        project_text(&mut m, d.path(), &format!("{typed}{bad}"));
        assert_eq!(!text_of(&m).contains("bc7"), cleaned, "{}", text_of(&m));
        assert!(text_of(&m).contains(bad));
    }
    // The text that can't be used is under the texture's other name.
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let split = "[defaults]\nformat = \"bc7\"\n\n[files.\"g/a\"]\nformat = \"bc77\" # mine\n\n[files.\"g/a.png\"]\nsubtype = \"pbr_albedo\"\ncolor.tag = \"unorm\"\n";
    project_text(&mut m, d.path(), split);
    // The type of the set's normal is recorded behind it.
    assert!(text_of(&m).starts_with(split), "{}", text_of(&m));
}

/// An automatic type written once the user removed the text must not go into, or be listed for, the Undo state that
/// still has it.
#[test]
fn undo_past_an_automatic_type_brings_the_text_back() {
    let key = "g/a_n.png";
    let diffuse = "[files.\"g/a.png\"]\nsubtype = \"diffuse\"\n";
    let field = TYPED.replace("\"normal\"\n", "{ a = 1 } # mine\n");
    let entry = format!("[files]\n\"{key}\" = 5 # mine\n\n{diffuse}");
    let beside = TYPED.replace("subtype = \"normal\"\n", "helper = 5 # mine\n");
    for (text, path) in [
        (field, &["files", key, "subtype"][..]),
        (entry, &["files", key]),
        (beside, &["files", key, "helper"]),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready_project(d.path(), &["a"]);
        std::fs::write(d.path().join("textures/sdc-project.toml"), "[project]\n").unwrap();
        project_text(&mut m, d.path(), &text);
        let listed = |m: &AppModel| m.sets_doc.as_ref().unwrap().text().contains(key);
        assert_eq!((text_of(&m), listed(&m)), (text.clone(), false), "guard");
        let path: Vec<String> = path.iter().map(|s| s.to_string()).collect();
        m.use_default(&path);
        idle(&mut m);
        let typed = m.project.as_ref().unwrap().file_value(key, "subtype");
        assert_eq!(typed, Some(serde_json::json!("normal")), "guard");
        assert!(listed(&m), "guard");
        m.undo();
        // Before the plan too, which would prune the list: a Save can come first.
        for planned in [false, true] {
            if planned {
                idle(&mut m);
            }
            assert_eq!(text_of(&m), text, "{planned}");
            let sets = m.sets_doc.as_ref().unwrap().text();
            assert!(!listed(&m), "{planned}: {sets}");
        }
    }
}

/// Catches a question inside the writes that reads the half-written text.
#[test]
fn a_batch_over_unusable_text_reads_the_file_once() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "u"]);
    let text = format!("{TYPED}\n{}", TYPED.replace("g/a", "g/u"));
    let bad = text.replace(
        "\"diffuse\"\n",
        "\"diffuse\"\nformt = 1\nmips.levels = \"x\"\n",
    );
    project_text(&mut m, d.path(), &bad);
    let keys = ["g/a.png".to_string(), "g/u.png".into()];
    let parses = sdc_gui::project::config_parses();
    let op = sdc_gui::model::bulk::BulkOp::Set(serde_json::json!(3));
    m.apply_bulk_edit(&keys, "mips.levels", op);
    idle(&mut m);
    assert_eq!(text_of(&m), bad.replace("\"x\"", "3"));
    assert_eq!(sdc_gui::project::config_parses() - parses, 1);
}

/// Text where a table belongs leaves an edit no place, so the edit says why. Catches an edit that replaces the text, and
/// one that is dropped in silence.
#[test]
fn an_edit_with_no_place_says_why() {
    use engine::config::{ColorTag, Format, RdoLevel};
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    type Edit = fn(&mut AppModel);
    let format: Edit = |m| m.set_format("g/a.png", Format::Bc3, ColorTag::Unorm);
    let levels: Edit = |m| m.set_field("g/a.png", "mips.levels", serde_json::json!(3));
    let reencode: Edit = |m| m.set_reencode(&["g/a.png".to_string()], true);
    let rdo: Edit = |m| m.set_rdo(RdoLevel::Light);
    let entry = "[files]\n\"g/a.png\" = 5 # mine\n";
    let field = "[files.\"g/a.png\"]\nsubtype = \"diffuse\"\nmips = 5 # mine\n";
    let defaults = "[defaults]\nencoder = 5 # mine\n";
    for (n, (text, edit)) in [
        (entry, format),
        (entry, levels),
        (entry, reencode),
        (field, levels),
        (defaults, rdo),
    ]
    .into_iter()
    .enumerate()
    {
        project_text(&mut m, d.path(), text);
        let (before, steps) = (text_of(&m), m.history.undo.len());
        assert!(before.contains("5 # mine"), "guard {n}: {before}");
        m.status_line.clear();
        m.messages.clear();
        edit(&mut m);
        let said: Vec<_> = m.messages.entries().map(|e| e.text.clone()).collect();
        let said = format!("{}{}", m.status_line, said.concat());
        assert!(said.contains("can't be used"), "{n}: {said}");
        idle(&mut m);
        assert_eq!((text_of(&m), m.history.undo.len()), (before, steps), "{n}");
    }
    // One file with no place doesn't stop the others.
    project_text(&mut m, d.path(), entry);
    m.set_reencode(&["g/a.png".to_string(), "g/a_n.png".into()], true);
    assert!(text_of(&m).contains("\"g/a.png\" = 5 # mine\n"));
    assert!(m.reencode_on("g/a_n.png") && !m.reencode_on("g/a.png"));
}

/// What the scanned meshes say is written into a file's entry, or else not used: `sdc convert` reads no scan. Catches a
/// verdict sent for an entry the recorder leaves alone.
#[test]
fn a_mesh_verdict_that_cannot_be_written_is_not_planned() {
    for (bad, used) in [("", true), ("formt = 1\n", false), ("alpha = 5\n", false)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready_project(d.path(), &["u"]);
        support::half_alpha(&d.path().join("textures/g/a.png"));
        let text = format!("[files.\"g/a.png\"]\nsubtype = \"diffuse\"\n{bad}");
        std::fs::write(d.path().join("textures/sdc.toml"), &text).unwrap();
        m.request_reload();
        idle(&mut m);
        let profile = |m: &AppModel| m.item("g/a.png").unwrap().job.clone().unwrap().profile;
        let before = (profile(&m), text_of(&m));
        let tested = engine::shader::MeshAlpha {
            blend: false,
            test: true,
            threshold: 100,
        };
        m.mesh_alpha = [("textures/g/a".to_string(), vec![tested])].into();
        m.scan_store_unsettled = true;
        m.replan();
        idle(&mut m);
        let changed = (profile(&m) != before.0, text_of(&m) != before.1);
        assert_eq!(changed, (used, used), "{bad:?}: {}", text_of(&m));
    }
}

/// Catches a raw read of the text by a copy, a count or a reset arrow.
#[test]
fn a_skipped_value_is_not_copied_or_counted() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "u"]);
    let types = format!("{TYPED}\n{}", TYPED.replace("g/a", "g/u"));
    let bad = "\"diffuse\"\nformat = \"bc9\"\nalpha.threshold = 300\nmips.levels = 3\n";
    project_text(&mut m, d.path(), &types.replacen("\"diffuse\"\n", bad, 1));
    let before = text_of(&m);
    let fields = ["format", "alpha.threshold", "mips.levels"].map(String::from);
    m.apply_copy_settings("g/a.png", &["g/u.png".into()], &fields);
    idle(&mut m);
    let p = m.project.as_ref().unwrap();
    let copied: Vec<_> = p.entry_fields("g/u.png").into_keys().collect();
    assert_eq!(copied, ["mips.levels", "subtype"]);
    assert!(text_of(&m).starts_with(before.split_once("\n\n").unwrap().0));
    assert!(!m.row_owns("g/a.png").alpha);

    // A type that can't be used is no answer yet: the suggestion fills it.
    let text = types.replacen("\"diffuse\"", "\"Diffuse\"", 1);
    let mut m = AppModel::new(m.settings.clone(), None, support::session());
    std::fs::write(d.path().join("textures/sdc.toml"), &text).unwrap();
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(d.path().join("textures"));
    idle(&mut m);
    assert_eq!(m.undecided(), 1);
    m.accept_all_suggestions();
    idle(&mut m);
    assert_eq!(m.undecided(), 0);
    assert_eq!(text_of(&m), types);
}

/// Ruling F: a bad project value that a rule of the user config hides. Catches a change of what is written.
#[test]
fn a_hidden_bad_value_changes_no_output() {
    let user = "[[rules]]\nmatch = {}\noverrides.alpha.threshold = 90\n";
    let hashes = |project: &str| {
        let d = tempfile::tempdir().unwrap();
        let mut m = with_user(d.path(), user);
        project_text(&mut m, d.path(), project);
        assert!(!m.toml_unusable(), "{:?}", m.banner);
        let job = |k: &str| m.item(k).unwrap().job.clone().unwrap().profile;
        let out = ["g/a.png", "g/a_n.png"].map(|k| serde_json::to_string(&job(k)).unwrap());
        (out, skipped_rows(&m).len(), blocks(&m).len())
    };
    let (want, 0, 0) = hashes(TYPED) else {
        panic!("premise")
    };
    let bad = format!("[defaults]\nalpha.threshold = 300\n\n{TYPED}");
    assert_eq!(hashes(&bad), (want, 1, 0));
}

/// The three faults the panel used to show on a file (Note PV): each is a warning row, and the file is planned.
#[test]
fn a_bad_code_number_or_type_is_a_warning_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let own = |line: &str| TYPED.replace("\"diffuse\"\n", &format!("\"diffuse\"\n{line}\n"));
    for (text, says) in [
        (
            own("allow = [\"DIM-SMAL\"]"),
            "\"allow = DIM-SMAL\": unknown code",
        ),
        (
            format!("[defaults]\nalpha.threshold = 300\n\n{TYPED}"),
            "\"alpha.threshold = 300\": not a value",
        ),
        (
            TYPED.replace("\"normal\"", "\"Normal\""),
            "\"subtype = Normal\": not a value",
        ),
    ] {
        project_text(&mut m, d.path(), &text);
        let rows = skipped_rows(&m);
        assert_eq!(rows.len(), 1, "{text}: {rows:#?}");
        assert!(rows[0].text.contains(says), "{}", rows[0].text);
        assert!(m.items.iter().all(|i| i.job.is_some()));
        assert!(m.review_gate().is_ok(), "a warning holds nothing back");
        assert_eq!(text_of(&m), text);
    }
}

/// A pin: it passes on the code before Note PV's project half too. Catches a list, a plan, an undo step, a reading of the
/// file or a byte more than a usable project had.
#[test]
fn a_project_that_loads_is_as_it_was() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "u"]);
    let text = "# My mod\npreset = \"cs-quality\"\ntarget = \"cs\" # shelf\n\n[defaults]\nmips.filter = \"box\"   # soft\n\n[export]\nnames.pbr = \"Mine\"\n\n[[rules]]\nmatch = { glob = \"**/u*\" }\noverrides = { mips = { levels = 3 } }\n\n# by hand\n[files.\"g/a.png\"]\nsubtype = \"diffuse\"\nformat = \"bc7\"\ncolor.tag = \"unorm\"\nallow = [\"DIM-NPOT\"]\n\n[files.\"G/A_N\"]\nsubtype = \"normal\" # stem\nalpha.policy = \"data\"\n\n[files.\"g/u.png\"]\nsubtype = \"diffuse\"\n\n[files.\"g/u_n.png\"]\nsubtype = \"normal\"\n";
    let plans = m.generation();
    project_text(&mut m, d.path(), text);
    let opened = m.generation() - plans;
    assert_eq!(text_of(&m), text);
    assert!(m.skipped_settings().is_empty() && !m.has_problem_rows());

    let strict = engine::presets::ConfigFile::parse(text, "sdc.toml").unwrap();
    assert_eq!(m.request().unwrap().project_config_inline, Some(strict));

    let parses = sdc_gui::project::config_parses();
    let plans = m.generation();
    let steps = m.history.undo.len();
    m.set_field("g/a.png", "alpha.threshold", serde_json::json!(90));
    idle(&mut m);
    m.clear_field("g/a.png", "format");
    idle(&mut m);
    m.set_field("g/a_n.png", "mips.levels", serde_json::json!(4));
    idle(&mut m);
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle(&mut m);
    let after = text
        .replace(
            "format = \"bc7\"\ncolor.tag = \"unorm\"\nallow = [\"DIM-NPOT\"]\n",
            "allow = [\"DIM-NPOT\"]\nalpha.threshold = 90\n",
        )
        .replace(
            "alpha.policy = \"data\"\n",
            "alpha.policy = \"data\"\nmips.levels = 4\n",
        );
    let outside_export = |t: &str| {
        let at = t.find("[export").unwrap()..t.find("[[rules]]").unwrap();
        (
            t[..at.start].trim_end().to_string(),
            t[at.end..].to_string(),
        )
    };
    assert_eq!(outside_export(&text_of(&m)), outside_export(&after));
    let written: toml::Table = text_of(&m).parse().unwrap();
    let export = toml::toml! { also = ["vanilla"] names.pbr = "Mine" };
    assert_eq!(written["export"], toml::Value::Table(export));
    assert_eq!(m.history.undo.len() - steps, 4);
    assert_eq!(
        sdc_gui::project::config_parses() - parses,
        4,
        "one reading an edit"
    );
    eprintln!(
        "plans: {opened} to open, {} for four edits",
        m.generation() - plans
    );
    assert_eq!((opened, m.generation() - plans), (1, 4));
}

/// The files of each older version open, plan and are saved with every line they had. Catches a write of its own that
/// tidies them up, in the project and in the preset editor.
#[test]
fn files_of_each_old_version_open() {
    for old in &old_files::OLD {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready_project(d.path(), &["a"]);
        let presets = d.path().join("presets");
        std::fs::create_dir_all(&presets).unwrap();
        let preset = presets.join("old.toml");
        std::fs::write(&preset, old.preset).unwrap();
        m.user_presets = Some(presets);
        if old.project.contains("rfaos") {
            m.targets_dir = Some(old_files::installation(d.path()));
        }
        project_text(&mut m, d.path(), old.project);
        let v = old.version;
        assert!(blocks(&m).is_empty(), "{v} {:?}", blocks(&m));
        assert_eq!(m.export_files(), 2, "{v}");
        let own = old.skipped.iter().filter(|s| s.starts_with("sdc.toml"));
        assert_eq!(
            m.project.as_ref().unwrap().skipped().len(),
            own.count(),
            "{v}"
        );
        // One warning row each, the preset's too.
        let rows = skipped_rows(&m);
        assert_eq!(rows.len(), old.skipped.len(), "{v} {rows:#?}");
        let of = |text: &str| usize::from(text.contains("[categories.color]"));
        assert_eq!(
            rows.iter().map(|r| of(&r.text)).sum::<usize>(),
            old.skipped.iter().map(|s| of(s)).sum::<usize>(),
            "{v} {rows:#?}"
        );
        let file = d.path().join("textures/sdc.toml");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), old.project, "{v}");
        m.set_field("g/a.png", "mips.levels", serde_json::json!(2));
        idle(&mut m);
        m.save().unwrap();
        let now = std::fs::read_to_string(&file).unwrap();
        assert_ne!(now, old.project, "{v}");
        assert!(
            crate::kept_text::keeps(old.project, &now, &["mips.levels"]),
            "{v}\n{now}"
        );

        m.open_presets();
        let pm = m.presets_model();
        pm.select("old");
        assert_eq!((pm.status(), pm.dirty()), (&Ok(()), false), "{v}");
        pm.save().unwrap();
        assert_eq!(std::fs::read_to_string(&preset).unwrap(), old.preset, "{v}");
    }
}
