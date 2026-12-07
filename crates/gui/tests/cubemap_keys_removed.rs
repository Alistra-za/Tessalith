//! Note IO1: PGPatcher 2.5.0 removed `cubemap` and `lock_cubemap`. Opening or reloading a project drops them from the
//! sets and the extra PGPatcher sections in memory, says so once, and the next Save writes the project without them.
mod support;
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
