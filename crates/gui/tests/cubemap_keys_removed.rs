//! Note IO1: PGPatcher 2.5.0 removed `cubemap` and `lock_cubemap`. Opening or reloading a project drops them from the
//! sets and the extra PGPatcher sections in memory, says so once, and the next Save writes the project without them.
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_kittest::Harness;
use sdc_gui::model::AppModel;
use serde_json::json;
use std::path::Path;
use support::*;

const LINE_END: &str = "removed in PGPatcher 2.5.0";

/// Two sets and one extra section, each carrying a removed key and an unrelated one. Only the first set has both keys
/// and the section only `cubemap`, so the distinct keys over the project are the two.
const PROJECT: &str = r"[[sets]]
id = 'landscape/rock01'
cubemap = 'textures\cubemaps\a_e.dds'
lock_cubemap = true
roughness_scale = 0.5

[[sets]]
id = 'landscape/leaf'
cubemap = 'textures\cubemaps\b_e.dds'
emissive = true

[[pgp_sections]]
match1 = 'landscape/zzz'
cubemap = 'textures\cubemaps\c_e.dds'
roughness_scale = 0.25
";

fn project_path(root: &Path) -> std::path::PathBuf {
    root.join("sdc-project.toml")
}

fn lines(m: &AppModel) -> Vec<String> {
    m.messages
        .entries()
        .map(|e| e.text.clone())
        .filter(|t| t.contains(LINE_END))
        .collect()
}

fn assert_migrated(m: &AppModel) {
    let doc = m.sets_doc.as_ref().unwrap();
    let entries = doc.entries();
    assert_eq!(entries.len(), 2);
    for e in entries.iter() {
        assert!(!e.settings.contains_key("cubemap"), "{}", e.id);
        assert!(!e.settings.contains_key("lock_cubemap"), "{}", e.id);
    }
    let rock = entries.iter().find(|e| e.id == "landscape/rock01").unwrap();
    assert_eq!(rock.settings["roughness_scale"], json!(0.5));
    let leaf = entries.iter().find(|e| e.id == "landscape/leaf").unwrap();
    assert_eq!(leaf.settings["emissive"], json!(true));
    let sections = doc.sections();
    assert_eq!(sections.len(), 1);
    assert!(!sections[0].contains_key("cubemap"));
    assert_eq!(sections[0]["match1"], json!("landscape/zzz"));
    assert_eq!(sections[0]["roughness_scale"], json!(0.25));
    let said = lines(m);
    assert_eq!(said.len(), 1, "one line for the load: {said:?}");
    assert!(
        said[0].contains("cubemap, lock_cubemap"),
        "the distinct keys, once each: {}",
        said[0]
    );
}

fn assert_saved_without_the_keys(m: &mut AppModel, root: &Path) {
    m.save().unwrap();
    let text = std::fs::read_to_string(project_path(root)).unwrap();
    assert!(!text.contains("cubemap"), "{text}");
    assert!(text.contains("roughness_scale = 0.5"), "{text}");
    assert!(text.contains("emissive = true"), "{text}");
}

#[test]
fn opening_a_project_drops_the_removed_keys_says_so_once_and_the_next_save_persists_it() {
    let d = tempfile::tempdir().unwrap();
    let root = mod_folder(d.path());
    std::fs::write(project_path(&root), PROJECT).unwrap();
    let mut m = opened_as_the_app(root.clone(), d.path().join("export"));
    assert_migrated(&m);
    assert_saved_without_the_keys(&mut m, &root);
    let again = opened_as_the_app(root, d.path().join("export"));
    assert!(lines(&again).is_empty(), "{:?}", lines(&again));
}

#[test]
fn reloading_a_project_drops_the_removed_keys_the_same_way() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_unchosen(d.path());
    let root = d.path().join("textures");
    assert!(lines(&m).is_empty());
    std::fs::write(project_path(&root), PROJECT).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_migrated(&m);
    assert_saved_without_the_keys(&mut m, &root);
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(lines(&m).len(), 1, "a clean reload adds no line");
}

/// A reload whose only removed key is `lock_cubemap`, in an extra section: the line names that key alone and the saved
/// table keeps its other key.
#[test]
fn a_section_holding_only_lock_cubemap_is_reported_and_saved_by_that_key_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_unchosen(d.path());
    let root = d.path().join("textures");
    std::fs::write(
        project_path(&root),
        "[[pgp_sections]]\nmatch1 = 'landscape/zzz'\nlock_cubemap = true\nroughness_scale = 0.25\n",
    )
    .unwrap();
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let said = lines(&m);
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(
        said[0],
        "sdc-project.toml: dropped lock_cubemap (removed in PGPatcher 2.5.0)"
    );
    m.save().unwrap();
    let text = std::fs::read_to_string(project_path(&root)).unwrap();
    assert!(!text.contains("cubemap"), "{text}");
    assert!(text.contains("[[pgp_sections]]"), "{text}");
    assert!(text.contains("roughness_scale = 0.25"), "{text}");
}

fn harness(m: AppModel) -> Harness<'static, AppModel> {
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m)
}

/// An opened migration-only project: the close prompt stays quiet (no edit of the user's), yet Save can write it. The
/// folder holds no source image, so no automatic record writes the file first.
fn migrated_project(d: &Path) -> (std::path::PathBuf, AppModel) {
    let root = d.join("textures");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(project_path(&root), PROJECT).unwrap();
    // No export folder is chosen: choosing one writes the project file itself.
    let mut m = AppModel::new(sdc_gui::settings::GuiSettings::default(), None, session());
    m.open_folder(root.clone());
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_migrated(&m);
    assert!(!m.unsaved(), "closing asks nothing about the migration");
    assert!(
        std::fs::read_to_string(project_path(&root))
            .unwrap()
            .contains("cubemap"),
        "nothing has written the file yet"
    );
    assert!(m.migration_pending());
    (root, m)
}

fn assert_file_clean_and_reopen_silent(root: &Path, d: &Path) {
    let text = std::fs::read_to_string(project_path(root)).unwrap();
    assert!(!text.contains("cubemap"), "{text}");
    let again = opened_as_the_app(root.to_path_buf(), d.join("export"));
    assert!(lines(&again).is_empty(), "{:?}", lines(&again));
}

/// Note NW11: a pending migration alone turns the Save action on.
#[test]
fn the_save_action_is_on_for_a_pending_migration() {
    let d = tempfile::tempdir().unwrap();
    let (_root, m) = migrated_project(d.path());
    assert!((sdc_gui::ui::actions::action("save").unwrap().enabled)(&m));
}

#[test]
fn the_save_button_writes_a_project_whose_only_change_is_the_migration() {
    let d = tempfile::tempdir().unwrap();
    let (root, m) = migrated_project(d.path());
    let mut h = harness(m);
    h.run();
    assert!(
        !h.get_by_role_and_label(Role::Button, "Save")
            .accesskit_node()
            .is_disabled(),
        "Save is live"
    );
    h.get_by_role_and_label(Role::Button, "Save").click();
    h.run();
    assert_file_clean_and_reopen_silent(&root, d.path());
    assert!(
        h.get_by_role_and_label(Role::Button, "Save")
            .accesskit_node()
            .is_disabled(),
        "nothing left to save"
    );
}

#[test]
fn ctrl_s_writes_a_project_whose_only_change_is_the_migration() {
    let d = tempfile::tempdir().unwrap();
    let (root, m) = migrated_project(d.path());
    let mut h = harness(m);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    h.run();
    assert_file_clean_and_reopen_silent(&root, d.path());
}

/// The newer crash recovery of the sets text holds `cubemap` where the file holds `lock_cubemap`: both are stripped
/// before it replaces the document, the unrelated recovered edit stays and Save writes it, and the one line names both.
#[test]
fn a_crash_recovery_with_a_removed_key_does_not_bring_it_back() {
    for reload in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let root = mod_folder(d.path());
        let path = project_path(&root);
        let first = reload.then(|| opened_unchosen(d.path()));
        std::fs::write(
            &path,
            "[[sets]]\nid = 'landscape/rock01'\nemissive = true\nlock_cubemap = true\n",
        )
        .unwrap();
        age(&path, 86_400);
        let recovered = "[[sets]]\nid = 'landscape/rock01'\nemissive = true\n\
                         cubemap = 'textures\\cubemaps\\a_e.dds'\nroughness_scale = 0.5\n";
        sdc_gui::crash_log::write_recovery_one(&path, recovered).unwrap();
        let mut m = if let Some(mut m) = first {
            m.reload_documents();
            assert!(m.wait_idle(std::time::Duration::from_secs(60)));
            m
        } else {
            opened_as_the_app(root.clone(), d.path().join("export"))
        };
        let e = m.sets_doc.as_ref().unwrap().entries();
        let rock = e.iter().find(|e| e.id == "landscape/rock01").unwrap();
        assert!(!rock.settings.contains_key("cubemap"), "reload {reload}");
        assert_eq!(rock.settings["roughness_scale"], json!(0.5), "kept edit");
        assert!(m.unsaved(), "the recovered edit is still unsaved");
        let said = lines(&m);
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(
            said[0],
            "sdc-project.toml: dropped cubemap, lock_cubemap (removed in PGPatcher 2.5.0)"
        );
        m.save().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("cubemap"), "reload {reload}: {text}");
        assert!(text.contains("roughness_scale = 0.5"), "{text}");
        let again = opened_as_the_app(root, d.path().join("export"));
        assert!(lines(&again).is_empty(), "{:?}", lines(&again));
    }
}

fn age(p: &Path, secs: u64) {
    std::fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs))
        .unwrap();
}

/// Ctrl+S with a text field focused saves a project whose only change is the migration, the same as the button does.
#[test]
fn ctrl_s_in_a_focused_field_writes_a_project_whose_only_change_is_the_migration() {
    let d = tempfile::tempdir().unwrap();
    let (root, m) = migrated_project(d.path());
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(400.0, 300.0))
        .build_ui_state(
            |ui, (m, text): &mut (AppModel, String)| {
                sdc_gui::ui::actions::keys(ui.ctx(), m, false, false);
                let r = ui.text_edit_singleline(text).accessible_name("Test field");
                if !r.has_focus() {
                    r.request_focus();
                }
            },
            (m, "x".to_string()),
        );
    h.run();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    h.run();
    h.run();
    assert_file_clean_and_reopen_silent(&root, d.path());
}
