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

const PICK_TARGET: &str = "Pick a mode first";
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
            "target = \"vanila\"\n",
            format!("User config: \"target = vanila\" can't be used. {mode}"),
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
    let mut m = with_user(d.path(), "target = \"vanila\"\nnonsense = 1\n");
    m.toggle_tab(sdc_gui::model::bottom::BottomTab::Problems);
    let file = d.path().join("user.toml").display().to_string();
    let mut h = harness(m);
    let shown = |h: &Harness<'static, AppModel>| h.query_all_by_label_contains(&file).count();
    assert_eq!(shown(&h), 0, "no row shows it");
    for start in ["User config: \"target", "User config: skipped"] {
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
