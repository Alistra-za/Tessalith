mod support;
use engine::codes::Code;
use engine::config::{ColorTag, Format};
use engine::dds::{read_dds, DdsPixelFormat};
use engine::policy::{JobStatus, ResolvedJob};
use sdc_gui::model::bottom::{problems, At};
use sdc_gui::model::AppModel;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(super) const ROCK: &str = "landscape/rock.png";

fn idle(m: &mut AppModel) {
    assert!(
        m.wait_idle(Duration::from_secs(60)),
        "planning did not settle"
    );
}

pub(super) fn opened(dir: &Path, format: &str, alpha: &str) -> (AppModel, PathBuf) {
    let root = dir.join("textures");
    support::colour(&root.join(ROCK), 91);
    support::flat(&root.join("landscape/rock_n.png"));
    let path = root.join("sdc.toml");
    std::fs::write(
        &path,
        format!(
            r#"
target = "vanilla"

[files."{ROCK}"]
subtype = "landscape_diffuse"
format = "{format}"
color.tag = "unorm"
alpha.policy = "{alpha}"

[files."landscape/rock_n.png"]
subtype = "landscape_normal"
"#
        ),
    )
    .unwrap();
    let m = support::opened_as_the_app(root, dir.join("export"));
    (m, path)
}

fn job(m: &AppModel) -> &ResolvedJob {
    m.item(ROCK).unwrap().job.as_ref().unwrap()
}

fn assert_bc3_pin(m: &AppModel, marked: bool) {
    let j = job(m);
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(
        j.profile.format,
        if marked { Format::Bc1 } else { Format::Bc3 }
    );
    assert_eq!(j.profile.format_requested, marked.then_some(Format::Bc3));
    assert_eq!(j.profile.color.tag, ColorTag::Unorm);
    let doc = m.project.as_ref().unwrap();
    assert_eq!(doc.file_value(ROCK, "format"), Some(json!("bc3")));
    assert_eq!(doc.file_value(ROCK, "color.tag"), Some(json!("unorm")));
    let rows = problems(m);
    let notes = rows
        .iter()
        .filter(|r| {
            r.code == Some(Code::FmtBc3AsBc1)
                && r.is_note()
                && matches!(&r.at, At::Texture(key) if key == ROCK)
        })
        .count();
    assert_eq!(notes, usize::from(marked), "{rows:#?}");
    assert!(!rows
        .iter()
        .any(|r| r.text.contains("format reset to the default")
            || r.text.contains("Encoding follows type")));
    assert!(m.encoding_note.is_none());
    assert!(!m
        .history
        .undo
        .iter()
        .any(|step| step.label == "Encoding follows type"));
}

fn assert_saved(path: &Path, alpha: &str) {
    let doc: toml::Value = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let entry = &doc["files"][ROCK];
    assert_eq!(entry["format"].as_str(), Some("bc3"));
    assert_eq!(entry["color"]["tag"].as_str(), Some("unorm"));
    assert_eq!(entry["alpha"]["policy"].as_str(), Some(alpha));
}

fn export(m: &mut AppModel, format: DdsPixelFormat) {
    let output = job(m).output.clone();
    m.export_clicked();
    if m.review.is_some() {
        m.export_from_review();
    }
    idle(m);
    assert_eq!(
        read_dds(&std::fs::read(output).unwrap()).unwrap().format,
        format
    );
}

#[test]
fn writable_landscape_keeps_the_bc3_pin_through_settle_reload_and_export() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, config) = opened(dir.path(), "bc3", "remove");
    assert_bc3_pin(&m, true);
    assert_saved(&config, "remove");
    m.save().unwrap();
    m.reload_documents();
    idle(&mut m);
    assert_bc3_pin(&m, true);
    assert_saved(&config, "remove");
    export(&mut m, DdsPixelFormat::Bc1 { srgb: false });

    m.set_field(ROCK, "alpha.policy", json!("blend"));
    idle(&mut m);
    assert_bc3_pin(&m, false);
    m.save().unwrap();
    assert_saved(&config, "blend");
    export(&mut m, DdsPixelFormat::Bc3 { srgb: false });
}

#[test]
fn a_direct_bc1_landscape_pin_still_clears() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, config) = opened(dir.path(), "bc1", "remove");
    let doc = m.project.as_ref().unwrap();
    assert_eq!(doc.file_value(ROCK, "format"), None);
    assert_eq!(doc.file_value(ROCK, "color.tag"), None);
    assert_eq!(job(&m).profile.format_requested, None);
    assert!(m.encoding_note.is_some());
    m.save().unwrap();
    let text = std::fs::read_to_string(config).unwrap();
    assert!(!text.contains("format = \"bc1\""), "{text}");
}
