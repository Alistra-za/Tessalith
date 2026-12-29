//! Note FC1: the GUI's automatic decisions (High suggestions, mesh-vote sub-types, mesh-alpha verdicts) are written
//! into the project as plain values, each recording a baseline value with one Problems row; a missing preset blocks
//! the export with a row.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use engine::config::{AlphaPolicy, Format, Subtype, Target};
use engine::presets::ConfigFile;
use engine::shader::{MeshAlpha, Shader};
use image::{ImageBuffer, Rgb, Rgba};
use sdc_gui::model::bottom::{problems, At, BottomTab, Fix, Level, Problem};
use sdc_gui::model::{AppModel, PlanCause};
use serde_json::json;
use std::path::Path;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(60);

fn rgb(root: &Path, rel: &str, px: [u8; 3]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |_, _| Rgb(px))
        .save(p)
        .unwrap();
}

/// A colour map whose alpha varies (a ramp): without evidence its alpha is asked.
fn varying(root: &Path, rel: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |x, _| Rgba([90u8, 60, 30, (x * 16) as u8]))
        .save(p)
        .unwrap();
}

fn auto_row(m: &AppModel) -> Option<Problem> {
    problems(m)
        .iter()
        .find(|p| p.level == Level::Info && p.text.contains("set automatically"))
        .cloned()
}

fn auto_steps(m: &AppModel) -> usize {
    m.history
        .undo
        .iter()
        .filter(|c| c.label.ends_with("automatically"))
        .count()
}

fn text(m: &AppModel) -> String {
    m.project.as_ref().unwrap().text()
}

fn value(m: &AppModel, key: &str, field: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(key, field)
}

fn subtype(m: &AppModel, key: &str) -> Option<serde_json::Value> {
    value(m, key, "subtype")
}

/// What `sdc convert` (CLI default `--accept-suggestions none`, no scan evidence) plans from the document's text.
fn cli_plan(root: &Path, toml: &str) -> engine::api::Plan {
    use engine::api::*;
    use engine::events::{new_batch_id, NullSink, Reporter};
    let mut req = BatchRequest::new(vec![root.to_path_buf()], root.join("../cli"), Target::Cs);
    req.recursive = true;
    req.project_config_inline = Some(ConfigFile::parse(toml, "sdc.toml").unwrap());
    let rep = Reporter::new(std::sync::Arc::new(NullSink), new_batch_id());
    Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap()
}

fn cli_job<'a>(p: &'a engine::api::Plan, name: &str) -> &'a engine::policy::ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.input.ends_with(name))
        .unwrap_or_else(|| panic!("no job {name}"))
}

#[test]
fn auto_accepted_types_are_recorded_as_the_baseline() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/rock_n.png", [128, 128, 255]);
    std::fs::write(root.join("sdc.toml"), "# my notes\n").unwrap();
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    let job = m.item("a/rock_n.png").unwrap().job.clone().unwrap();
    // The recorder's follow-up plan ran after the open settled: it is a re-check, not an open.
    assert_eq!(m.plan_cause, PlanCause::Other);
    assert_eq!(job.profile.subtype, Subtype::Normal);
    assert_eq!(
        job.provenance["subtype"].to_string(),
        "project_file",
        "a recorded value is a plain project value"
    );
    assert!(m.needs_write() && !m.unsaved());
    assert_eq!(subtype(&m, "a/rock_n.png"), Some(json!("normal")));
    let t = text(&m);
    assert_eq!(t.lines().next(), Some("# my notes"), "{t}");
    assert!(t.contains("subtype = \"normal\""), "{t}");
    // The follow-up plan adds no history.
    assert_eq!(auto_steps(&m), 0, "{:?}", m.history.undo);
    assert!(!m.can_undo());
    let row = auto_row(&m).expect("the combined row");
    assert_eq!(row.text, "1 type set automatically: rock_n.png");
    assert_eq!((row.at.clone(), row.fix.clone()), (At::Project, None));
    assert!(
        row.detail.as_deref().unwrap_or("").contains("rock_n.png: "),
        "{row:?}"
    );
    // The GUI and `sdc convert` plan the same value with the same provenance (the manifests match).
    let p = cli_plan(&root, &text(&m));
    assert_eq!(
        cli_job(&p, "rock_n.png").provenance["subtype"],
        job.provenance["subtype"]
    );
    m.undo();
    assert!(m.wait_idle(WAIT));
    assert_eq!(subtype(&m, "a/rock_n.png"), Some(json!("normal")));
    assert_eq!(text(&m).lines().next(), Some("# my notes"));
    assert!(!m.can_redo());
}

/// JY: the post-open next step is written by the plan that really settles, after the recorder's follow-up re-plan
/// (which says "Re-checking…") has landed.
#[test]
fn the_recorders_follow_up_keeps_the_post_open_next_step() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/rock_n.png", [128, 128, 255]);
    std::fs::write(root.join("sdc.toml"), "# my notes\n").unwrap();
    let mut m = AppModel::new(
        sdc_gui::settings::GuiSettings::default(),
        None,
        support::session(),
    );
    m.open_folder(root);
    assert!(m.wait_idle(WAIT));
    assert_eq!(m.plan_cause, PlanCause::Other, "the recorder re-planned");
    let step = m.next_step_text().expect("a folder is open");
    assert_eq!(m.status_note.as_deref(), Some(step.as_str()));
    assert!(m.status_line.starts_with(&step), "{}", m.status_line);
}

#[test]
fn undo_after_the_same_normal_type_is_recorded_again_still_prompts() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "rock_n.png", [128, 128, 255]);
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    m.save().unwrap();
    let saved = text(&m);
    m.clear_field("rock_n.png", "subtype");
    assert!(m.wait_idle(WAIT));
    assert_eq!(text(&m), saved);
    assert!(m.can_undo());
    m.undo();
    assert!(
        m.unsaved(),
        "Undo to the saved normal type keeps the user's edit marked"
    );
    assert!(!m.needs_write());
    assert!(!m.request_close());
}

const CONFIDENCE: &str = "Tessalith sets a type on its own only when the evidence is clear: a known file ending such as _n, the folder it is in, or the meshes and grass that use it. Anything less sure stays Undecided for you.";

/// Note FI11 (A17, D15): the row's hover names files and types in words and says when Tessalith decides on its own.
#[test]
fn the_automatic_row_says_when_tessalith_decides() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/rock_n.png", [128, 128, 255]);
    rgb(&root, "landscape/grass/g.png", [60, 120, 40]);
    let m = support::opened_as_the_app(root, d.path().join("export"));
    let detail = auto_row(&m).expect("the row").detail.unwrap_or_default();
    assert!(detail.ends_with(CONFIDENCE), "{detail}");
    assert_eq!(detail.matches(CONFIDENCE).count(), 1, "{detail}");
    assert!(
        detail.ends_with(&format!("\n\n{CONFIDENCE}")),
        "a blank line, then the paragraph: {detail}"
    );
    let row = auto_row(&m).expect("the row");
    assert!(
        row.text.starts_with("2 types set automatically: ")
            && row.text.contains("rock_n.png")
            && row.text.contains("g.png")
            && !row.text.contains("more"),
        "{}",
        row.text
    );
    // The file name and the type the picker shows, not the folder and the id.
    assert!(detail.contains("rock_n.png: Normal map"), "{detail}");
    assert!(detail.contains("g.png: Landscape diffuse"), "{detail}");
    assert!(!detail.contains("textures/") && !detail.contains("a/rock_n.png"));
    for st in Subtype::ALL {
        let id = st.id().to_string();
        assert!(!id.contains('_') || !detail.contains(&id), "raw id {id}");
    }
}

/// Undo takes back the user's edit and keeps the automatic recording.
#[test]
fn a_recording_after_a_user_edit_survives_its_undo() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/x.png", [90, 60, 30]);
    rgb(&root, "a/x_mask.png", [200, 200, 200]);
    // Note GY1: a set mate, so the former helper is not a lone unknown suffix that waits for a type.
    rgb(&root, "a/x_mask_n.png", [128, 128, 255]);
    let toml = "[files.\"a/x_mask.png\"]\nhelper.role = \"opacity\"\n";
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    assert_eq!(subtype(&m, "a/x_mask.png"), None, "a helper has no type");
    let steps = m.history.undo.len();
    m.set_field("a/x_mask.png", "helper.role", json!("none"));
    assert!(m.wait_idle(WAIT));
    let st = subtype(&m, "a/x_mask.png").expect("its type is recorded");
    assert_eq!(m.history.undo.len(), steps + 1, "{:?}", m.history.undo);
    assert_eq!(auto_steps(&m), 0);
    let row = auto_row(&m).expect("the row");
    assert_eq!(row.fix, None);
    assert!(
        row.detail.as_deref().unwrap_or("").contains(&format!(
            "x_mask.png: {}",
            sdc_gui::model::labels::subtype_name(serde_json::from_value(st.clone()).unwrap())
        )),
        "{row:?}"
    );
    m.undo();
    assert!(m.wait_idle(WAIT));
    assert_eq!(subtype(&m, "a/x_mask.png"), Some(st));
    assert_eq!(
        value(&m, "a/x_mask.png", "helper.role"),
        Some(json!("opacity"))
    );
    assert_eq!(m.history.undo.len(), steps);
    assert!(!m.unsaved());
}

/// R5: deciding a diffuse as `pbr_albedo` switches its set's members, also one whose type the plan recorded on its
/// own and nobody changed.
#[test]
fn pbr_follow_retypes_an_untouched_recorded_member() {
    use sdc_gui::model::Answer;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/iron.png", [120, 90, 60]);
    rgb(&root, "a/iron_n.png", [128, 128, 255]);
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    assert_eq!(subtype(&m, "a/iron_n.png"), Some(json!("normal")));
    m.decide("a/iron.png", Answer::Subtype(Subtype::PbrAlbedo));
    assert!(m.wait_idle(WAIT));
    assert_eq!(subtype(&m, "a/iron.png"), Some(json!("pbr_albedo")));
    assert_eq!(subtype(&m, "a/iron_n.png"), Some(json!("pbr_normal")));
    // A type the user chose is theirs: it does not follow.
    m.undo();
    assert!(m.wait_idle(WAIT));
    m.set_field("a/iron_n.png", "subtype", json!("msn"));
    assert!(m.wait_idle(WAIT));
    m.decide("a/iron.png", Answer::Subtype(Subtype::PbrAlbedo));
    assert!(m.wait_idle(WAIT));
    assert_eq!(subtype(&m, "a/iron_n.png"), Some(json!("msn")));
}

fn set_id(m: &AppModel, key_end: &str) -> String {
    sdc_gui::model::sets::views(m)
        .iter()
        .find(|v| v.key.ends_with(key_end))
        .unwrap_or_else(|| panic!("no set {key_end}"))
        .id
        .clone()
}

/// Note FC1 R5 (round 3): a shader pick re-types an untouched recorded member, and the new type is recorded, so the
/// saved text plans the same under `sdc convert`.
#[test]
fn a_shader_pick_records_the_member_type_it_re_types() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/eye.png", [120, 90, 60]);
    rgb(&root, "a/eye_n.png", [128, 128, 255]);
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    assert_eq!(subtype(&m, "a/eye_n.png"), Some(json!("normal")));
    let id = set_id(&m, "eye");
    m.set_shader(&id, Some(Shader::Eye));
    assert!(m.wait_idle(WAIT));
    assert_eq!(subtype(&m, "a/eye_n.png"), Some(json!("msn")));
    let cli = cli_plan(&root, &text(&m));
    assert_eq!(cli_job(&cli, "eye_n.png").profile.subtype, Subtype::Msn);
}

/// Loose skin maps that open as a PBR set: the plan records `pbr_albedo`, `pbr_normal` and `pbr_fuzz` on its own.
fn loose_skin(root: &Path) {
    rgb(root, "anna/body_albedo.png", [150, 110, 90]);
    rgb(root, "anna/body_normal.png", [128, 128, 255]);
    rgb(root, "anna/body_roughness.png", [120, 120, 120]);
    rgb(root, "anna/body_ao.png", [200, 200, 200]);
    rgb(root, "anna/body_f.png", [40, 40, 40]);
    rgb(root, "anna/body_sk.png", [90, 90, 90]);
}

/// Note FC1 R5 with Note DU6: Advanced Skin on a set that opened as PBR makes its untouched recorded `pbr_albedo`
/// `skin_albedo`, so the set is an Advanced skin set (a `.csskin.json`, no PGPatcher JSON), and the saved text plans
/// the same under `sdc convert`.
#[test]
fn advanced_skin_re_types_an_untouched_recorded_pbr_albedo() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    loose_skin(&root);
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    assert_eq!(
        subtype(&m, "anna/body_albedo.png"),
        Some(json!("pbr_albedo"))
    );
    let id = set_id(&m, "anna/body");
    m.set_shader(&id, Some(Shader::AdvancedSkin));
    assert!(m.wait_idle(WAIT));
    assert_eq!(
        subtype(&m, "anna/body_albedo.png"),
        Some(json!("skin_albedo"))
    );
    let views = sdc_gui::model::sets::views(&m);
    let v = views.iter().find(|v| v.id == id).unwrap();
    assert!(v.skin, "an Advanced skin set");
    assert_eq!(sdc_gui::model::sets::kind_text(&m, v), "skin");
    assert!(
        !sdc_gui::model::sets::is_json_set(v, m.target),
        "no PGPatcher JSON"
    );
    let (skins, _) = sdc_gui::model::cs_skin_json::skin_json_plan(&m);
    assert!(
        skins
            .iter()
            .any(|(_, _, json, _)| json.to_string_lossy().ends_with("body.csskin.json")),
        "a .csskin.json beside the diffuse: {skins:?}"
    );
    for i in &m.items {
        let out = i
            .job
            .as_ref()
            .map(|j| j.output.to_string_lossy().replace('\\', "/"));
        assert!(
            !out.as_deref().is_some_and(|o| o.contains("textures/pbr/")),
            "{} is not written under textures/pbr: {out:?}",
            i.key
        );
    }
    let rows = sdc_gui::model::bottom::problems(&m);
    assert!(
        !rows
            .iter()
            .any(|p| p.text.contains("needs skin_albedo") || p.text.contains("is not used by")),
        "{:?}",
        rows.iter().map(|p| &p.text).collect::<Vec<_>>()
    );
    let cli = cli_plan(&root, &text(&m));
    assert_eq!(
        cli_job(&cli, "body_albedo.png").profile.subtype,
        Subtype::SkinAlbedo
    );
    // Note DU7: leaving Advanced Skin writes the recorded type back.
    m.set_shader(&id, Some(Shader::Pbr));
    assert!(m.wait_idle(WAIT));
    assert_eq!(
        subtype(&m, "anna/body_albedo.png"),
        Some(json!("pbr_albedo"))
    );
}

/// Note FC1 R5 with Note DR2: Advanced Skin clears an untouched recorded `pbr_fuzz`, so the `_f` packs into the
/// `_rfaos` G channel as the skin fuzz mask; leaving Advanced Skin records `pbr_fuzz` again.
#[test]
fn advanced_skin_packs_an_untouched_recorded_fuzz_into_rfaos() {
    use sdc_gui::model::items::ItemStatus;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    loose_skin(&root);
    rgb(&root, "anna/body_wet.png", [128, 128, 255]);
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    assert_eq!(subtype(&m, "anna/body_f.png"), Some(json!("pbr_fuzz")));
    let id = set_id(&m, "anna/body");
    m.set_shader(&id, Some(Shader::AdvancedSkin));
    assert!(m.wait_idle(WAIT));
    // The written `rfaos` recipe makes the set Advanced skin, so the `_wet` joins it (`join_skin_wet`).
    let views = sdc_gui::model::sets::views(&m);
    let v = views.iter().find(|v| v.id == id).unwrap();
    assert!(v.members.iter().any(|k| k == "anna/body_wet.png"));
    assert_eq!(subtype(&m, "anna/body_wet.png"), Some(json!("skin_wet")));
    assert_eq!(subtype(&m, "anna/body_f.png"), None);
    let f = m.item("anna/body_f.png").unwrap();
    assert!(
        matches!(&f.status, ItemStatus::PackedInto(k) if k.ends_with("body_rfaos.dds")),
        "the _f fills _rfaos G: {:?}",
        f.status
    );
    let cli = cli_plan(&root, &text(&m));
    assert!(
        !cli.jobs.iter().any(|j| j.input.ends_with("body_f.png")),
        "sdc convert packs the _f too"
    );
    m.set_shader(&id, Some(Shader::Pbr));
    assert!(m.wait_idle(WAIT));
    assert_eq!(subtype(&m, "anna/body_f.png"), Some(json!("pbr_fuzz")));
}

/// Notes JE3, PW and DW1: under accept High a member's type the user picked that differs from the auto pick stays, except
/// the diffuse's, and a pinned
/// diffuse keeps the set from turning skin, so nothing is cleared or recorded again.
#[test]
fn advanced_skin_keeps_hand_types_and_a_pinned_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    loose_skin(&root);
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    m.set_field(
        "anna/body_albedo.png",
        "subtype",
        json!("landscape_diffuse"),
    );
    m.set_field("anna/body_f.png", "subtype", json!("pbr_subsurface"));
    assert!(m.wait_idle(WAIT));
    let id = set_id(&m, "anna/body");
    m.set_shader(&id, Some(Shader::AdvancedSkin));
    assert!(m.wait_idle(WAIT));
    assert_eq!(
        subtype(&m, "anna/body_albedo.png"),
        Some(json!("skin_albedo"))
    );
    assert_eq!(
        subtype(&m, "anna/body_f.png"),
        Some(json!("pbr_subsurface"))
    );

    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    loose_skin(&root);
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    let id = set_id(&m, "anna/body");
    m.set_slot_lock(&id, 1, true).unwrap();
    assert!(m.wait_idle(WAIT));
    let steps = m.history.undo.len();
    m.set_shader(&id, Some(Shader::AdvancedSkin));
    assert!(m.wait_idle(WAIT));
    assert_eq!(
        subtype(&m, "anna/body_albedo.png"),
        Some(json!("pbr_albedo"))
    );
    assert_eq!(subtype(&m, "anna/body_f.png"), Some(json!("pbr_fuzz")));
    assert_eq!(m.history.undo.len(), steps + 1, "the shader step only");
}

/// Note FC1 R5 (round 3): going back to Auto re-types an untouched member too, also after a reopen (a new history).
#[test]
fn choosing_auto_re_types_an_untouched_member_after_a_reopen() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/eye.png", [120, 90, 60]);
    rgb(&root, "a/eye_n.png", [128, 128, 255]);
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    let id = set_id(&m, "eye");
    m.set_shader(&id, Some(Shader::Eye));
    assert!(m.wait_idle(WAIT));
    m.save().unwrap();
    m.open_folder(root.clone());
    assert!(m.wait_idle(WAIT));
    assert_eq!(subtype(&m, "a/eye_n.png"), Some(json!("msn")));
    let id = set_id(&m, "eye");
    m.set_shader(&id, None);
    assert!(m.wait_idle(WAIT));
    assert_eq!(subtype(&m, "a/eye_n.png"), Some(json!("normal")));
    let cli = cli_plan(&root, &text(&m));
    assert_eq!(cli_job(&cli, "eye_n.png").profile.subtype, Subtype::Normal);
}

/// Note FB5: a crash restore's toast can undo it while it is the top step, so nothing is recorded over it.
#[test]
fn nothing_is_recorded_over_a_crash_restore() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/rock_n.png", [128, 128, 255]);
    let file = root.join("sdc.toml");
    std::fs::write(&file, "target = \"vanilla\"\n").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(86_400))
        .unwrap();
    // Written as the panic hook writes it (indexed, Note LY).
    sdc_gui::crash_log::write_recovery_one(&file, "target = \"cs\"\n").unwrap();
    let mut m = AppModel::new(
        sdc_gui::settings::GuiSettings::default(),
        None,
        support::session(),
    );
    m.open_folder(root);
    assert!(m.wait_idle(WAIT));
    assert_eq!(m.undo_label(), Some("Restore crash edits"));
    assert_eq!(subtype(&m, "a/rock_n.png"), None);
    m.undo_crash_restore();
    assert!(m.wait_idle(WAIT));
    // The toast's undo took the restore back whole; the plan of the saved text then records as an open does.
    let t = text(&m);
    assert!(
        t.starts_with("target = \"vanilla\"\n") && !t.contains("\"cs\""),
        "{t}"
    );
    assert!(subtype(&m, "a/rock_n.png").is_some());
    assert!(!m.can_undo());
}

/// The leading comments of a comment-only `sdc.toml` stay first when an entry is added, and come back when it goes.
#[test]
fn a_comment_only_file_keeps_its_first_line() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("sdc.toml"), "# my notes\n").unwrap();
    let mut p = sdc_gui::project::ProjectDoc::open(d.path());
    p.set_file_value("a.png", "subtype", &json!("normal"));
    assert!(p.text().starts_with("# my notes\n[files."), "{}", p.text());
    p.clear_file_value("a.png", "subtype");
    assert_eq!(p.text(), "# my notes\n");
}

/// Review Focus 1: a sub-type the user wrote is never touched; only the other file is recorded.
#[test]
fn an_explicit_subtype_is_never_touched() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/rock_n.png", [128, 128, 255]);
    rgb(&root, "a/wall_n.png", [128, 128, 255]);
    let mine = "# mine\n[files.\"a/rock_n.png\"]\nsubtype = \"msn\" # keep\n";
    std::fs::write(root.join("sdc.toml"), mine).unwrap();
    let m = support::opened_as_the_app(root, d.path().join("export"));
    assert_eq!(subtype(&m, "a/rock_n.png"), Some(json!("msn")));
    assert_eq!(subtype(&m, "a/wall_n.png"), Some(json!("normal")));
    let t = text(&m);
    assert!(t.starts_with(mine), "{t}");
    let row = auto_row(&m).expect("the combined row");
    let detail = row.detail.unwrap_or_default();
    assert!(
        detail.contains("wall_n.png") && !detail.contains("rock_n.png"),
        "{detail}"
    );
}

/// U5, CN59, R1: a mesh-alpha verdict is recorded like the High types; later evidence never rewrites a recorded
/// value; the CLI plans the same from the text with no evidence.
#[test]
fn evidence_decisions_are_recorded_and_recorded_values_stay() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let m = values_row_folder(d.path());
    let row = auto_row(&m).expect("the row");
    assert_eq!(row.text, "1 value set automatically: wall.png");
    assert_eq!(row.detail.as_deref(), Some("wall.png: cutout"));
    let p = cli_plan(&root, &text(&m));
    assert_eq!(
        cli_job(&p, "g.png").profile.subtype,
        Subtype::LandscapeDiffuse
    );
    let cw = cli_job(&p, "wall.png");
    assert_eq!(
        (cw.profile.alpha.policy, cw.profile.alpha.threshold),
        (AlphaPolicy::Cutout, 100)
    );
}

/// A folder whose plan recorded a type (before the scan) and then a mesh-alpha value (the scan's evidence); the open
/// model is returned with the evidence applied.
fn values_row_folder(dir: &Path) -> AppModel {
    let root = dir.join("textures");
    rgb(&root, "landscape/grass/g.png", [60, 120, 40]);
    varying(&root, "a/wall.png");
    let mut m = support::opened_as_the_app(root.clone(), dir.join("export"));
    // Before the scan: the colour maps are recorded as what their names say; the wall's alpha is still asked.
    assert_eq!(
        subtype(&m, "landscape/grass/g.png"),
        Some(json!("landscape_diffuse"))
    );
    assert_eq!(value(&m, "a/wall.png", "alpha.policy"), None);
    let steps = m.history.undo.len();
    // Stub evidence, as a scan that finishes later gives it: kept by the read while the store is unsettled.
    m.mesh_votes = [(
        "textures/landscape/grass/g".to_string(),
        vec![Shader::PbrGrass],
    )]
    .into();
    let tested = MeshAlpha {
        blend: false,
        test: true,
        threshold: 100,
    };
    m.mesh_alpha = [("textures/a/wall".to_string(), vec![tested])].into();
    m.scan_store_unsettled = true;
    m.replan();
    assert!(m.wait_idle(WAIT));
    // R1: the recorded sub-type is the project's; the vote does not rewrite it.
    assert_eq!(
        subtype(&m, "landscape/grass/g.png"),
        Some(json!("landscape_diffuse"))
    );
    let w = m.item("a/wall.png").unwrap().job.clone().unwrap();
    assert_eq!(
        (w.profile.alpha.policy, w.profile.alpha.threshold),
        (AlphaPolicy::Cutout, 100)
    );
    assert_eq!(
        value(&m, "a/wall.png", "alpha.policy"),
        Some(json!("cutout"))
    );
    assert_eq!(value(&m, "a/wall.png", "alpha.threshold"), Some(json!(100)));
    assert_eq!(m.history.undo.len(), steps, "the mesh verdict adds no step");
    m
}

/// `a/wall.png` and `a/wall.tga`, which `[files."a/wall"]` with `shared` in it names, and the meshes want another alpha of
/// each. The text of `sdc.toml` too.
fn one_entry_for_two(dir: &Path, shared: &str) -> (AppModel, String) {
    let root = dir.join("textures");
    varying(&root, "a/wall.png");
    varying(&root, "a/wall.tga");
    let toml =
        format!("[inputs.\"a/wall.tga\"]\nas = \"a/stone.tga\"\n\n[files.\"a/wall\"]\n{shared}\n");
    std::fs::write(root.join("sdc.toml"), &toml).unwrap();
    let mut m = support::opened_as_the_app(root, dir.join("export"));
    // Neither is what a diffuse gets without a verdict.
    let verdict = |blend| {
        vec![MeshAlpha {
            blend,
            test: !blend,
            threshold: 90,
        }]
    };
    m.mesh_alpha = [
        ("textures/a/wall".to_string(), verdict(false)),
        ("textures/a/stone".to_string(), verdict(true)),
    ]
    .into();
    m.scan_store_unsettled = true;
    m.replan();
    assert!(m.wait_idle(WAIT));
    (m, toml)
}

/// The alpha of both walls, which is what `sdc convert` plans from the text.
fn both_alphas(m: &AppModel) -> [engine::config::AlphaSpec; 2] {
    let cli = cli_plan(m.root.as_deref().unwrap(), &text(m));
    ["wall.png", "wall.tga"].map(|name| {
        let job = m.item(&format!("a/{name}")).unwrap().job.clone().unwrap();
        assert_eq!(
            job.profile.alpha,
            cli_job(&cli, name).profile.alpha,
            "{name}"
        );
        job.profile.alpha
    })
}

/// Catches a verdict written to the entry of both, and one that is planned and can't be kept.
#[test]
fn a_mesh_alpha_verdict_is_not_written_for_two_textures() {
    let d = tempfile::tempdir().unwrap();
    let (m, toml) = one_entry_for_two(d.path(), "subtype = \"diffuse\"");
    assert_eq!(text(&m), toml);
    both_alphas(&m);
}

/// An edit gives one of the two an entry of its own. Catches an alpha, or a type, that is recorded there and put into the
/// shared entry of the state that Undo brings back.
#[test]
fn undo_of_a_private_edit_leaves_the_entry_of_two_textures_alone() {
    let mut failed = vec![];
    for shared in ["subtype = \"diffuse\"", "mips.levels = 2"] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, toml) = one_entry_for_two(d.path(), shared);
        let first = both_alphas(&m);
        m.set_field("a/wall.png", "mips.levels", json!(3));
        assert!(m.wait_idle(WAIT));
        let edited = format!("{toml}\n[files.\"a/wall.png\"]\nmips.levels = 3\n");
        let mut check = |m: &AppModel, what: &str, want: &str| {
            if text(m) != want || both_alphas(m) != first {
                failed.push(format!("{shared}, {what}: {}", text(m)));
            }
        };
        check(&m, "the edit", &edited);
        undo_redo_undo_reload(&mut m, |m, what| {
            check(m, what, if what == "Redo" { &edited } else { &toml })
        });
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Undo, Redo, Undo, then Save and a fresh open, with `check` after each.
fn undo_redo_undo_reload(m: &mut AppModel, mut check: impl FnMut(&AppModel, &str)) {
    for what in ["Undo", "Redo", "second Undo", "reload"] {
        match what {
            "Redo" => m.redo(),
            "reload" => {
                m.save().unwrap();
                m.open_folder(m.root.clone().unwrap());
            }
            _ => m.undo(),
        }
        assert!(m.wait_idle(WAIT));
        check(m, what);
    }
}

/// The PNG's full name is the TGA's without its extension, so the PNG's own entry is `a/wall`, which only the edited state
/// has. Catches a type recorded there that the replay puts under the name both files read.
#[test]
fn a_type_recorded_in_a_private_entry_is_replayed_into_that_entry() {
    const TGA: &str = "a/Wall.png.tga";
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    varying(&root, "a/wall.png");
    varying(&root, TGA);
    let toml = format!("[files.\"{TGA}\"]\nsubtype = \"gray\"\n");
    std::fs::write(root.join("sdc.toml"), &toml).unwrap();
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    let mut failed = vec![];
    let mut check = |m: &AppModel, what: &str| {
        let shown = m.item(TGA).unwrap().job.as_ref().unwrap().profile.format;
        let cli = cli_job(&cli_plan(&root, &text(m)), "Wall.png.tga")
            .profile
            .format;
        if [shown, cli] != [Format::Bc4; 2] || text(m).contains("[files.\"a/wall.png\"]") {
            failed.push(format!("{what}: {shown:?}, {cli:?}\n{}", text(m)));
        }
    };
    check(&m, "the open");
    m.set_field("a/wall.png", "mips.levels", json!(3));
    assert!(m.wait_idle(WAIT));
    let recorded = "[files.\"a/wall\"]\nmips.levels = 3\nsubtype = ";
    assert!(text(&m).contains(recorded), "premise: {}", text(&m));
    check(&m, "the edit");
    undo_redo_undo_reload(&mut m, check);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A batch of three typed files and one file with a type and an alpha verdict: four distinct names (the file with
/// two writes counted once), three listed, "and 1 more"; the hover has every line and the paragraph once.
#[test]
fn a_mixed_recording_names_three_files_and_counts_the_rest() {
    let d = tempfile::tempdir().unwrap();
    let mut m = values_row_folder(d.path());
    let root = d.path().join("textures");
    for k in ["b/rock_n.png", "b/tile_n.png", "b/slab_n.png"] {
        rgb(&root, k, [128, 128, 255]);
    }
    varying(&root, "b/door_d.png");
    m.mesh_alpha.insert(
        "textures/b/door_d".to_string(),
        vec![MeshAlpha {
            blend: false,
            test: true,
            threshold: 90,
        }],
    );
    m.replan();
    assert!(m.wait_idle(WAIT));
    let row = auto_row(&m).expect("the row");
    let list = row
        .text
        .strip_prefix("5 values set automatically: ")
        .unwrap_or_else(|| panic!("{}", row.text));
    let list = list.strip_suffix(", and 1 more").expect(&row.text);
    let names: Vec<_> = list.split(", ").collect();
    let detail = row.detail.expect("hover");
    // Recording order (the hover's per-file lines are in it), not sorted by name: the first three of the four.
    let mut in_order: Vec<&str> = Vec::new();
    for l in detail.split("\n\n").next().unwrap().lines() {
        if let Some((f, _)) = l.split_once(": ") {
            if !in_order.contains(&f) {
                in_order.push(f);
            }
        }
    }
    assert_eq!(names, in_order[..3], "{}\n{detail}", row.text);
    assert_eq!(
        in_order.len(),
        4,
        "four distinct names in the hover: {detail}"
    );
    for f in ["rock_n.png", "tile_n.png", "slab_n.png", "door_d.png"] {
        assert!(detail.contains(&format!("{f}: ")), "{detail}");
    }
    assert!(detail.contains("door_d.png: cutout"), "{detail}");
    assert_eq!(detail.matches(CONFIDENCE).count(), 1, "{detail}");
    assert!(detail.ends_with(&format!("\n\n{CONFIDENCE}")), "{detail}");
}

/// Exactly three distinct files list all three in order with no ", and 0 more".
#[test]
fn exactly_three_files_add_no_more_clause() {
    let d = tempfile::tempdir().unwrap();
    let (_, m) = three_types(d.path());
    let row = auto_row(&m).expect("the row");
    assert_eq!(
        row.text,
        "3 types set automatically: x_n.png, y_n.png, z_n.png"
    );
}

/// The row counts decisions but names distinct file names: same-named files in two folders read as one name.
#[test]
fn same_named_files_in_two_folders_are_one_name() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/rock_n.png", [128, 128, 255]);
    rgb(&root, "b/rock_n.png", [128, 128, 255]);
    let m = support::opened_as_the_app(root, d.path().join("export"));
    let row = auto_row(&m).expect("the row");
    assert_eq!(row.text, "2 types set automatically: rock_n.png");
}

/// Ruling 10: a values-only row's hover is the per-file lines alone, so it never says Tessalith "sets a type".
#[test]
fn the_values_row_hover_never_speaks_of_types() {
    let d = tempfile::tempdir().unwrap();
    let mut m = values_row_folder(d.path());
    m.open_problems(Some(sdc_gui::model::bottom::ProblemsFilter::Notes));
    let mut h = harness(m);
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.run();
    h.get_by_label("1 value set automatically: wall.png")
        .hover();
    h.run();
    h.run();
    assert!(
        h.query_by_label("wall.png: cutout").is_some(),
        "the hover shows the per-file line"
    );
    assert!(h
        .query_by_label_contains("sets a type on its own")
        .is_none());
}

/// Note HR2: a mesh `remove` on a varying alpha survives Undo of a user edit; the CLI
/// plans the same from the text with no evidence.
#[test]
fn a_mesh_remove_is_recorded_and_survives_undo() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    varying(&root, "a/wall.png");
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    assert_eq!(value(&m, "a/wall.png", "alpha.policy"), None);
    m.set_json_name("wall-pack");
    assert_eq!(m.history.undo.len(), 1);
    let none = MeshAlpha {
        blend: false,
        test: false,
        threshold: 0,
    };
    m.mesh_alpha = [("textures/a/wall".to_string(), vec![none])].into();
    m.scan_store_unsettled = true;
    m.replan();
    assert!(m.wait_idle(WAIT));
    assert_eq!(
        value(&m, "a/wall.png", "alpha.policy"),
        Some(json!("remove"))
    );
    assert_eq!(value(&m, "a/wall.png", "alpha.threshold"), None);
    assert_eq!(
        auto_row(&m).expect("the row").detail.as_deref(),
        Some("wall.png: remove")
    );
    let w = m.item("a/wall.png").unwrap().job.clone().unwrap();
    let p = cli_plan(&root, &text(&m));
    let cw = cli_job(&p, "wall.png");
    assert_eq!(
        (cw.profile.alpha.policy, cw.profile.format),
        (AlphaPolicy::Remove, w.profile.format)
    );
    m.undo();
    assert!(m.sets_doc.as_ref().unwrap().json_name().is_none());
    assert!(m.can_redo());
    assert_eq!(
        value(&m, "a/wall.png", "alpha.policy"),
        Some(json!("remove")),
        "Undo keeps the mesh verdict"
    );
}

/// AM14: one rule for both tools. The GUI still plans (on the fallback) but the export is blocked by a row.
#[test]
fn a_missing_preset_blocks_export_with_a_row() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/rock_n.png", [128, 128, 255]);
    std::fs::write(root.join("sdc.toml"), "preset = \"ghost\"\n").unwrap();
    let m = support::opened_as_the_app(root, d.path().join("export"));
    assert!(!m.items.is_empty(), "the window is not empty");
    assert_eq!(
        m.review_gate(),
        Err("Preset ghost is not installed".to_string())
    );
    assert!(!m.export_is_clean());
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| {
            p.text
                == "Preset ghost is not installed. Until you pick a preset, Tessalith uses cs-quality."
        })
        .expect("the row");
    assert_eq!(
        (row.level, row.at.clone(), row.fix.clone()),
        (Level::Blocks, At::Project, Some(Fix::ChoosePreset))
    );
    assert!(
        !m.banner
            .clone()
            .unwrap_or_default()
            .contains("not found: using"),
        "{:?}",
        m.banner
    );
}

/// Trace-debug 2026-11-04 #2 (Note FO2): the header's Export click on a missing preset opens Review, writes nothing.
#[test]
fn a_missing_preset_export_click_opens_review_and_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/rock_n.png", [128, 128, 255]);
    std::fs::write(root.join("sdc.toml"), "preset = \"ghost\"\n").unwrap();
    let export = d.path().join("export");
    let mut m = support::opened_as_the_app(root, export.clone());
    assert_eq!(m.undecided(), 0);
    m.export_clicked();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.review.is_some(), "Review is open");
    assert!(m.export.summary.is_none() && m.export.running.is_none());
    let dds = |p: &std::path::Path| {
        walkdir::WalkDir::new(p)
            .into_iter()
            .flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "dds"))
    };
    assert!(!dds(&export), "no .dds written");
}

/// AM14: the row's `Choose preset…` opens the header's Preset menu.
#[test]
fn choose_preset_opens_the_preset_menu() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/rock_n.png", [128, 128, 255]);
    std::fs::write(root.join("sdc.toml"), "preset = \"ghost\"\n").unwrap();
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    m.toggle_tab(BottomTab::Problems);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    assert!(h.query_by_label("Presets…").is_none(), "the menu is closed");
    h.get_by_label("Choose preset…").click();
    h.run();
    h.get_by_label("Presets…");
    assert!(h.state().choose_preset.is_none(), "the request was taken");
}

// ---- Note FI4 (owner O1 (b)): an automatic-only state never asks; a user edit does.

const THREE: [&str; 3] = ["a/x_n.png", "a/y_n.png", "a/z_n.png"];

const COPY: &str = "a/gold_n.png";

/// The gold set takes a copy of iron's normal, whose type the next plan records.
fn duplicate_normal(m: &mut AppModel) {
    use sdc_gui::model::sets::DropChoice;
    support::accept_drop(m, "a/iron_n.png", "b/gold", DropChoice::Duplicate).unwrap();
    assert!(m.wait_idle(WAIT));
    assert_copy(m);
}

fn assert_copy(m: &AppModel) {
    assert!(m.root.as_ref().unwrap().join(COPY).exists());
    assert_eq!(subtype(m, COPY), Some(json!("normal")));
    assert!(m
        .sets_doc
        .as_ref()
        .unwrap()
        .auto_normal()
        .contains_key(COPY));
}

/// Note RH3: neither document names the copy, and no Problems row does.
fn assert_no_copy(m: &AppModel) {
    assert!(!m.root.as_ref().unwrap().join(COPY).exists());
    assert!(!text(m).contains("gold_n"), "{}", text(m));
    let sets = m.sets_doc.as_ref().unwrap().text();
    assert!(!sets.contains("gold_n"), "{sets}");
    for p in problems(m).iter() {
        let detail = p.detail.as_deref().unwrap_or_default();
        assert!(
            !p.text.contains("gold_n") && !detail.contains("gold_n"),
            "{p:?}"
        );
    }
}

fn iron_and_gold(dir: &Path, sdc_toml: &str) -> AppModel {
    let root = dir.join("textures");
    rgb(&root, "a/iron.png", [120, 60, 30]);
    rgb(&root, "a/iron_n.png", [128, 128, 255]);
    rgb(&root, "b/gold.png", [200, 160, 30]);
    if !sdc_toml.is_empty() {
        std::fs::write(root.join("sdc.toml"), sdc_toml).unwrap();
    }
    let m = support::opened_as_the_app(root, dir.join("export"));
    assert!(!m.can_undo() && !m.unsaved());
    m
}

fn undo(m: &mut AppModel) {
    m.undo();
    assert_eq!(m.dialog, None);
    assert!(m.wait_idle(WAIT));
}

fn redo(m: &mut AppModel) {
    m.redo();
    assert_eq!(m.dialog, None);
    assert!(m.wait_idle(WAIT));
}

/// Note RH3: Undo of "Duplicate the source for this set" takes the copy's automatic entry with it, and Redo brings
/// both back.
#[test]
fn undoing_a_duplicate_takes_its_automatic_entry_along() {
    let d = tempfile::tempdir().unwrap();
    let mut m = iron_and_gold(d.path(), "");
    m.set_field("a/iron.png", "format", json!("bc7"));
    assert!(m.wait_idle(WAIT));
    undo(&mut m);
    let before = text(&m);
    duplicate_normal(&mut m);
    for _ in 0..2 {
        undo(&mut m);
        assert_no_copy(&m);
        assert_eq!(text(&m), before);
        assert!(!m.unsaved(), "nothing the user made is left");
        redo(&mut m);
        assert_copy(&m);
        assert!(m.unsaved());
    }
}

/// Note RH3: the states before the duplicate don't hold the entry either.
#[test]
fn undoing_past_a_duplicate_brings_no_entry_back() {
    let d = tempfile::tempdir().unwrap();
    let mut m = iron_and_gold(d.path(), "");
    m.set_field("a/iron.png", "format", json!("bc7"));
    assert!(m.wait_idle(WAIT));
    duplicate_normal(&mut m);
    // The user's own edit of the copy's entry is a step of its own.
    m.set_field(COPY, "format", json!("bc7"));
    assert!(m.wait_idle(WAIT));
    undo(&mut m);
    assert_copy(&m);
    undo(&mut m);
    assert_no_copy(&m);
    undo(&mut m);
    assert_no_copy(&m);
    assert!(!m.unsaved());
    for _ in 0..3 {
        redo(&mut m);
    }
    assert_copy(&m);
    assert_eq!(value(&m, COPY, "format"), Some(json!("bc7")));
}

/// Note RH3: with a Save between, the files on disk hold the entry until the next Save takes it out.
#[test]
fn a_duplicate_undone_after_a_save_is_gone_after_the_next_save() {
    let d = tempfile::tempdir().unwrap();
    let mut m = iron_and_gold(d.path(), "");
    let root = m.root.clone().unwrap();
    duplicate_normal(&mut m);
    m.save().unwrap();
    assert!(!m.unsaved());
    undo(&mut m);
    assert_no_copy(&m);
    assert!(m.unsaved(), "the files still name the copy");
    redo(&mut m);
    assert_copy(&m);
    assert!(!m.unsaved(), "as saved");
    undo(&mut m);
    m.save().unwrap();
    for f in ["sdc.toml", "sdc-project.toml"] {
        let t = std::fs::read_to_string(root.join(f)).unwrap();
        assert!(!t.contains("gold_n"), "{f}: {t}");
    }
    let m = support::opened_as_the_app(root, d.path().join("export"));
    assert_no_copy(&m);
}

/// Note RH3: a type recorded after the save is no unsaved edit, before the undo and after a redo.
#[test]
fn a_duplicate_saved_before_its_type_is_recorded_stays_clean() {
    use sdc_gui::model::sets::DropChoice;
    let d = tempfile::tempdir().unwrap();
    let mut m = iron_and_gold(d.path(), "");
    support::accept_drop(&mut m, "a/iron_n.png", "b/gold", DropChoice::Duplicate).unwrap();
    m.save().unwrap();
    assert!(m.wait_idle(WAIT));
    assert_copy(&m);
    assert!(!m.unsaved(), "the type is Tessalith's own");
    undo(&mut m);
    assert_no_copy(&m);
    assert!(m.unsaved());
    redo(&mut m);
    assert_copy(&m);
    assert!(!m.unsaved());
}

/// Note RH3: Redo puts the copy's entry back in its old place, so types recorded after it, before the undo and while it
/// was undone, make no unsaved edit.
#[test]
fn a_redone_duplicate_is_as_clean_as_before_beside_later_types() {
    use sdc_gui::model::sets::DropChoice;
    let d = tempfile::tempdir().unwrap();
    let mut m = iron_and_gold(d.path(), "");
    let root = m.root.clone().unwrap();
    let add = |m: &mut AppModel, name: &str| {
        rgb(&root, name, [128, 128, 255]);
        m.reload_changed();
        assert!(m.wait_idle(WAIT));
        assert_eq!(subtype(m, name), Some(json!("normal")));
    };
    support::accept_drop(&mut m, "a/iron_n.png", "b/gold", DropChoice::Duplicate).unwrap();
    m.save().unwrap();
    assert!(m.wait_idle(WAIT));
    add(&mut m, "a/z_n.png");
    let clean = |m: &AppModel| {
        assert_copy(m);
        assert!(!m.unsaved(), "{}", text(m));
        assert!(m.recovery_snapshot().is_empty());
    };
    clean(&m);
    undo(&mut m);
    redo(&mut m);
    clean(&m);
    undo(&mut m);
    add(&mut m, "a/zz_n.png");
    redo(&mut m);
    clean(&m);
}

/// Notes RH3, RU2: an entry the user has for the name the copy would get stays theirs, with its Problems row.
#[test]
fn undoing_a_duplicate_keeps_the_users_own_entry() {
    let d = tempfile::tempdir().unwrap();
    let own = format!("[files.\"{COPY}\"]\nmips.levels = \"none\" # mine\n");
    let mut m = iron_and_gold(d.path(), &own);
    let before = text(&m);
    use sdc_gui::model::sets::DropChoice;
    support::accept_drop(&mut m, "a/iron_n.png", "b/gold", DropChoice::Duplicate).unwrap();
    assert!(m.wait_idle(WAIT));
    assert_eq!(planned(&m, "a/gold-2_n.png"), Subtype::Normal);
    undo(&mut m);
    assert_eq!(text(&m), before);
    assert_eq!(subtype(&m, COPY), None);
    assert_eq!(value(&m, COPY, "mips.levels"), Some(json!("none")));
    assert!(!m.unsaved());
    let named = |p: &Problem| p.detail.as_deref().is_some_and(|d| d.contains(COPY));
    assert_eq!(problems(&m).iter().filter(|p| named(p)).count(), 1);
}

/// Three lone normals: the plan records 3 types, and that step is on top.
fn three_types(dir: &Path) -> (std::path::PathBuf, AppModel) {
    let root = dir.join("textures");
    for k in THREE {
        rgb(&root, k, [128, 128, 255]);
    }
    let m = support::opened_as_the_app(root.clone(), dir.join("export"));
    assert!(!m.can_undo());
    assert!(m.needs_write() && !m.unsaved());
    (root, m)
}

fn saved_types(root: &Path) -> usize {
    std::fs::read_to_string(root.join("sdc.toml"))
        .unwrap_or_default()
        .matches("subtype = \"normal\"")
        .count()
}

fn harness(m: AppModel) -> egui_kittest::Harness<'static, AppModel> {
    let h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h
}

#[test]
fn an_automatic_only_folder_closes_without_a_dialog() {
    let d = tempfile::tempdir().unwrap();
    let (_, mut m) = three_types(d.path());
    assert!(m.request_close());
    assert_eq!(m.dialog, None);
}

#[test]
fn an_automatic_only_folder_opens_another_without_a_dialog() {
    let d = tempfile::tempdir().unwrap();
    let (_, mut m) = three_types(d.path());
    let other = d.path().join("other");
    rgb(&other, "b/w.png", [90, 60, 30]);
    assert!(m.request_open(other.clone()));
    assert_eq!(m.dialog, None);
    assert_eq!(m.root.as_deref(), Some(other.as_path()));
}

#[test]
fn an_automatic_only_folder_reloads_without_a_dialog() {
    let d = tempfile::tempdir().unwrap();
    let (_, mut m) = three_types(d.path());
    m.request_reload();
    assert_eq!(m.dialog, None);
    assert!(m.wait_idle(WAIT));
    // A new history: the next plan records the same types again.
    assert!(!m.can_undo());
    for k in THREE {
        assert_eq!(subtype(&m, k), Some(json!("normal")), "{k}");
    }
}

#[test]
fn header_save_is_off_for_automatic_types() {
    let d = tempfile::tempdir().unwrap();
    let (root, m) = three_types(d.path());
    assert!(!sdc_gui::ui::header::window_title(&m).contains('●'));
    let mut h = harness(m);
    h.run();
    let save = h.get_by_label("Save");
    assert!(save.accesskit_node().is_disabled());
    assert_eq!(saved_types(&root), 0);
    assert!(h.state().needs_write());
}

/// Review Focus 5: a user edit on top of the recording ends the no-dialog state; Save writes both.
#[test]
fn a_user_edit_after_the_recording_asks_and_saves_both() {
    let d = tempfile::tempdir().unwrap();
    let (root, mut m) = three_types(d.path());
    m.set_field("a/x_n.png", "format", json!("bc7"));
    assert!(m.wait_idle(WAIT));
    assert!(m.unsaved());
    assert!(sdc_gui::ui::header::window_title(&m).ends_with(" ●"));
    assert!(!m.request_close());
    assert_eq!(m.dialog, Some(sdc_gui::model::Dialog::CloseUnsaved));
    let mut h = harness(m);
    h.run();
    h.run();
    h.get_by_label("Your edits are not saved.");
    h.get_by_label("sdc.toml");
    assert!(
        h.query_by_label_contains("sdc-project.toml").is_none(),
        "only the dirty document is named"
    );
    h.state_mut().dialog = None;
    h.state_mut().save().unwrap();
    let t = std::fs::read_to_string(root.join("sdc.toml")).unwrap();
    assert!(t.contains("format = \"bc7\""), "{t}");
    assert_eq!(saved_types(&root), 3, "{t}");
}

/// Note FI3: the recording a re-encode causes joins the user's step, so the state is a user edit and asks.
#[test]
fn a_reencode_and_its_recording_ask_on_close() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for k in THREE {
        rgb(&root, k, [128, 128, 255]);
    }
    support::bc1_dds(&root.join("a/v.dds"));
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    assert!(m.needs_write() && !m.unsaved());
    m.set_reencode(&["a/v.dds".to_string()], true);
    assert!(m.wait_idle(WAIT));
    assert_eq!(m.undo_label(), Some("Re-encode 1 DDS file"));
    assert!(m.unsaved());
    assert!(!m.request_close());
    assert_eq!(m.dialog, Some(sdc_gui::model::Dialog::CloseUnsaved));
}

/// Backlog T30 (Note FP8): Review's Blockers column lists a missing preset (the gate refuses for it) with the row's
/// `Choose preset…`, instead of saying "None" beside a disabled Export.
#[test]
fn review_lists_a_missing_preset_as_a_blocker() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    rgb(&root, "a/rock_n.png", [128, 128, 255]);
    std::fs::write(root.join("sdc.toml"), "preset = \"ghost\"\n").unwrap();
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    m.export_clicked();
    assert!(m.wait_idle(WAIT));
    assert!(m.review.is_some(), "Review is open");
    let mut h = harness(m);
    h.run();
    h.run();
    h.get_by_label("Blockers (1)");
    // Listed once, in Blockers (the gate's text beside Export does not repeat it).
    assert_eq!(
        h.query_all_by_label_contains("Preset ghost is not installed")
            .count(),
        1
    );
    h.get_by_label("Choose preset…").click();
    h.run();
    h.get_by_label("Presets…");
}

/// Duplicates `a/weird.png`, a flat normal by its pixels alone, into b/gold once `role` has said what it is.
fn duplicate_weird(dir: &Path, toml: &str, role: impl FnOnce(&mut AppModel)) -> AppModel {
    use sdc_gui::model::sets::DropChoice;
    let mut m = iron_and_gold(dir, toml);
    rgb(m.root.as_ref().unwrap(), "a/weird.png", [128, 128, 255]);
    m.reload_changed();
    assert!(m.wait_idle(WAIT));
    role(&mut m);
    assert!(m.wait_idle(WAIT));
    support::accept_drop(&mut m, "a/weird.png", "b/gold", DropChoice::Duplicate).unwrap();
    assert!(m.wait_idle(WAIT));
    m
}

fn planned(m: &AppModel, key: &str) -> Subtype {
    m.item(key).unwrap().job.as_ref().unwrap().profile.subtype
}

/// Note RU1: the copy is named after what its source is read as, so the recorder types it as it types any normal.
#[test]
fn a_duplicate_of_an_aliased_file_keeps_the_role_it_is_read_as() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[inputs.\"a/weird.png\"]\nas = \"a/steel_n.png\"\n";
    let m = duplicate_weird(d.path(), toml, |_| {});
    assert_eq!(planned(&m, "a/weird.png"), Subtype::Normal, "premise");
    assert_copy(&m);
    assert!(!m.root.as_ref().unwrap().join("a/gold.png").exists());
}

/// Note RU1: a type set by hand, or by a rule that goes by the source's name, goes with the copy in the user's step.
#[test]
fn a_duplicate_keeps_a_type_its_name_does_not_give() {
    const PLAIN: &str = "a/gold.png";
    type Role = fn(&mut AppModel);
    let by_hand: Role = |m| m.set_field("a/weird.png", "subtype", json!("normal"));
    let by_rule: Role = |m| {
        let toml = m.project.as_ref().unwrap().path().to_owned();
        let rule = "[[rules]]\nmatch.glob = \"**/weird.png\"\nsubtype = \"normal\"\n";
        std::fs::write(toml, rule).unwrap();
        m.reload_documents();
    };
    for role in [by_hand, by_rule] {
        let d = tempfile::tempdir().unwrap();
        let mut m = duplicate_weird(d.path(), "", role);
        assert_eq!(planned(&m, "a/weird.png"), Subtype::Normal, "premise");
        assert_eq!(planned(&m, PLAIN), Subtype::Normal);
        assert_eq!(subtype(&m, PLAIN), Some(json!("normal")));
        let after = text(&m);
        undo(&mut m);
        assert!(!m.root.as_ref().unwrap().join(PLAIN).exists());
        let sets = m.sets_doc.as_ref().unwrap().text();
        assert!(!text(&m).contains(PLAIN) && !sets.contains(PLAIN));
        redo(&mut m);
        assert_eq!(text(&m), after);
        // With a Save between, the files on disk name the copy until the next one.
        m.save().unwrap();
        undo(&mut m);
        assert!(m.unsaved());
        m.save().unwrap();
        let files = ["sdc.toml", "sdc-project.toml"]
            .map(|f| std::fs::read_to_string(m.root.as_ref().unwrap().join(f)).unwrap_or_default());
        assert!(files.iter().all(|t| !t.contains("a/gold")), "{files:?}");
    }
}

/// Note RU1: what Tessalith wrote for the source's own set doesn't go along: the copy's set decides its type.
#[test]
fn a_duplicate_leaves_the_types_of_a_shader_pick_behind() {
    use sdc_gui::model::sets::DropChoice;
    let d = tempfile::tempdir().unwrap();
    let mut m = iron_and_gold(d.path(), "");
    m.set_shader("a/iron", Some(Shader::Pbr));
    assert!(m.wait_idle(WAIT));
    assert_eq!(subtype(&m, "a/iron_n.png"), Some(json!("pbr_normal")));
    duplicate_normal(&mut m);
    support::accept_drop(&mut m, "a/iron.png", "b/gold", DropChoice::Duplicate).unwrap();
    assert!(m.wait_idle(WAIT));
    assert_eq!(planned(&m, "a/gold.png"), Subtype::Diffuse);

    let d = tempfile::tempdir().unwrap();
    let mut m = iron_and_gold(d.path(), "");
    m.set_shader("b/gold", Some(Shader::Landscape));
    assert!(m.wait_idle(WAIT));
    assert_eq!(subtype(&m, "a/iron.png"), Some(json!("diffuse")), "premise");
    support::accept_drop(&mut m, "a/iron.png", "b/gold", DropChoice::Duplicate).unwrap();
    assert!(m.wait_idle(WAIT));
    assert_eq!(planned(&m, "a/gold.png"), Subtype::LandscapeDiffuse);
}

/// Note RU1: a DDS that is converted again fills a slot only while it is, so its copy is converted too.
#[test]
fn a_duplicate_of_a_reencoded_dds_is_converted_too() {
    use sdc_gui::model::sets::{DropChoice, SlotFill, SlotKind};
    let d = tempfile::tempdir().unwrap();
    let mut m = iron_and_gold(d.path(), "");
    support::bc1_dds(&m.root.as_ref().unwrap().join("a/lead_g.dds"));
    m.reload_changed();
    assert!(m.wait_idle(WAIT));
    m.set_reencode(&["a/lead_g.dds".into()], true);
    assert!(m.wait_idle(WAIT));
    let slot = sdc_gui::model::sets::slot_of(m.item("a/lead_g.dds").unwrap());
    assert_eq!(slot, Some(SlotKind::Emissive), "premise");
    let before = text(&m);
    support::accept_drop(&mut m, "a/lead_g.dds", "b/gold", DropChoice::Duplicate).unwrap();
    assert!(m.wait_idle(WAIT));
    let views = sdc_gui::model::sets::set_views(&m);
    let gold = views.iter().find(|v| v.id == "b/gold").unwrap();
    assert_eq!(
        gold.slots.get(&SlotKind::Emissive),
        Some(&SlotFill::Own {
            item: "a/gold_g.dds".into()
        }),
        "{:?}",
        gold.slots
    );
    undo(&mut m);
    assert_eq!(text(&m), before);
}

/// Note RU1: the same pick, then a type set by hand on that file, in the app or in `sdc.toml`: Tessalith's claim on it is
/// over.
#[test]
fn a_duplicate_keeps_a_type_set_by_hand_after_a_shader_pick() {
    use sdc_gui::model::sets::DropChoice;
    const GLOW: &str = "a/iron_g.png";
    for in_the_file in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = iron_and_gold(d.path(), "");
        rgb(m.root.as_ref().unwrap(), GLOW, [90, 60, 10]);
        m.reload_changed();
        assert!(m.wait_idle(WAIT));
        m.set_shader("a/iron", Some(Shader::Pbr));
        assert!(m.wait_idle(WAIT));
        assert!(m
            .sets_doc
            .as_ref()
            .unwrap()
            .auto_pbr()
            .contains(&GLOW.into()));
        if in_the_file {
            m.save().unwrap();
            let toml = m.project.as_ref().unwrap().path().to_owned();
            let edited = text(&m).replace("pbr_emissive", "msn");
            std::fs::write(toml, edited).unwrap();
            m.reload_documents();
        } else {
            m.set_field(GLOW, "subtype", json!("msn"));
        }
        assert!(m.wait_idle(WAIT));
        assert_eq!(planned(&m, GLOW), Subtype::Msn, "premise");
        support::accept_drop(&mut m, GLOW, "b/gold", DropChoice::Duplicate).unwrap();
        assert!(m.wait_idle(WAIT));
        assert_eq!(
            planned(&m, "a/gold_g.png"),
            Subtype::Msn,
            "in the file: {in_the_file}"
        );
    }
}
/// Note RU2: a name the documents say something about is no name for the copy; what they say stays as it is.
#[test]
fn a_duplicate_takes_no_name_the_user_wrote_about() {
    use sdc_gui::model::sets::DropChoice;
    for own in [
        "[files.\"a/gold_n\"]\nsubtype = \"height\" # mine\n",
        "[files.\"a/gold_n\"]\nsubtype = \"height\" # mine\n[files.\"a/gold_n.png\"]\nmips.levels = \"none\"\n",
        "[files.\"a/gold_n.png\"]\nmips.levels = \"none\" # mine\n",
        "[inputs.\"a/gone.png\"]\nas = \"a/gold_n\" # mine\n",
        "[inputs.\"a/gold_n.png\"]\nas = \"a/lead_g.png\" # mine\n",
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = iron_and_gold(d.path(), own);
        support::accept_drop(&mut m, "a/iron_n.png", "b/gold", DropChoice::Duplicate).unwrap();
        assert!(m.wait_idle(WAIT));
        assert!(!m.root.as_ref().unwrap().join(COPY).exists(), "{own}");
        assert_eq!(planned(&m, "a/gold-2_n.png"), Subtype::Normal);
        assert!(text(&m).contains(own.trim_end()), "{}", text(&m));
    }
}

/// Note RU2: what the user wrote about converting a DDS of that name holds, also where it can't be read.
#[test]
fn a_duplicated_dds_leaves_the_users_reencode_line_alone() {
    use sdc_gui::model::sets::{DropChoice, SlotFill, SlotKind};
    for held in ["false", "\"no\""] {
        let own = format!("[files.\"a/gold_g.dds\"]\nreencode = {held} # mine\n");
        let d = tempfile::tempdir().unwrap();
        let mut m = iron_and_gold(d.path(), &own);
        let root = m.root.clone().unwrap();
        support::bc1_dds(&root.join("a/lead_g.dds"));
        m.reload_changed();
        assert!(m.wait_idle(WAIT));
        m.set_reencode(&["a/lead_g.dds".into()], true);
        assert!(m.wait_idle(WAIT));
        support::accept_drop(&mut m, "a/lead_g.dds", "b/gold", DropChoice::Duplicate).unwrap();
        assert!(m.wait_idle(WAIT));
        let views = sdc_gui::model::sets::set_views(&m);
        let gold = views.iter().find(|v| v.id == "b/gold").unwrap();
        assert_eq!(
            gold.slots.get(&SlotKind::Emissive),
            Some(&SlotFill::Own {
                item: "a/gold-2_g.dds".into()
            }),
            "{held}"
        );
        m.save().unwrap();
        let saved = std::fs::read_to_string(root.join("sdc.toml")).unwrap();
        assert!(saved.contains(own.trim_end()), "{saved}");
    }
}

/// The gold set lists `add`, a file that isn't there (the next plan would clear the line); an edit is undone, so a Redo
/// waits. No plan lands.
fn gold_lists_a_missing_file(dir: &Path, add: &str) -> AppModel {
    let mut m = iron_and_gold(dir, "");
    rgb(m.root.as_ref().unwrap(), "a/weird.png", [128, 128, 255]);
    m.reload_changed();
    assert!(m.wait_idle(WAIT));
    m.set_field("a/weird.png", "subtype", json!("normal"));
    assert!(m.wait_idle(WAIT));
    m.hold_plan_results = true;
    m.edit_docs("list", None, true, |_, s| s.add_member("b/gold", add));
    m.set_field("a/iron.png", "format", json!("bc7"));
    m.undo();
    assert_eq!(m.history.redo.len(), 1);
    m
}

fn plans_land(m: &mut AppModel) {
    m.hold_plan_results = false;
    m.replan();
    assert!(m.wait_idle(WAIT));
}

/// Note RU1: a duplicate that writes only the copy's type, because the set lists the copy's name already, is a step like
/// any other.
#[test]
fn a_duplicate_the_set_already_lists_is_an_undo_step() {
    use sdc_gui::model::sets::{set_views, DropChoice, SlotFill, SlotKind};
    const PLAIN: &str = "a/gold.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = gold_lists_a_missing_file(d.path(), PLAIN);
    let copy = m.root.as_ref().unwrap().join(PLAIN);
    let (before, steps) = (text(&m), m.history.undo.len());
    support::accept_drop(&mut m, "a/weird.png", "b/gold", DropChoice::Duplicate).unwrap();
    plans_land(&mut m);
    for again in [false, true] {
        if again {
            redo(&mut m);
        }
        assert_eq!((m.history.undo.len(), m.history.redo.len()), (steps + 1, 0));
        assert_eq!(planned(&m, PLAIN), Subtype::Normal);
        let views = set_views(&m);
        let gold = views.iter().find(|v| v.id == "b/gold").unwrap();
        assert_eq!(
            gold.slots.get(&SlotKind::Normal),
            Some(&SlotFill::Own { item: PLAIN.into() })
        );
        undo(&mut m);
        assert!(!copy.exists());
        assert_eq!(text(&m), before);
    }
}

/// Note RU1: where the copy needs no line in either document, nothing changes and nothing is left behind.
#[test]
fn a_duplicate_that_changes_no_document_leaves_no_trace() {
    use sdc_gui::model::sets::DropChoice;
    let d = tempfile::tempdir().unwrap();
    let mut m = gold_lists_a_missing_file(d.path(), COPY);
    let (before, steps) = (text(&m), m.history.undo.len());
    support::accept_drop(&mut m, "a/iron_n.png", "b/gold", DropChoice::Duplicate).unwrap_err();
    assert!(!m.root.as_ref().unwrap().join(COPY).exists());
    assert_eq!(text(&m), before);
    assert_eq!((m.history.undo.len(), m.history.redo.len()), (steps, 1));
}

/// Note RU1: an `[inputs]` name the plan refused, here because another file has it, says nothing about the copy.
#[test]
fn a_duplicate_ignores_a_name_the_plan_refused() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[inputs.\"a/iron_n.png\"]\nas = \"a/iron_g.png\"\n";
    rgb(&d.path().join("textures"), "a/iron_g.png", [90, 60, 10]);
    let mut m = iron_and_gold(d.path(), toml);
    assert_eq!(planned(&m, "a/iron_n.png"), Subtype::Normal, "premise");
    duplicate_normal(&mut m);
}

#[test]
fn a_mesh_verdict_does_not_follow_a_stem_back_to_a_pack() {
    const LOOSE: &str = "a/x_rmaos.png";
    const STEM: &str = "a/x_rmaos";
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    varying(&root, LOOSE);
    varying(&root, "a/x_rmaos.png.tga");
    rgb(&root, "a/x.png", [61, 120, 77]);
    rgb(&root, "a/x_roughness.png", [63; 3]);
    std::fs::write(
        root.join("sdc.toml"),
        r#"[inputs."a/x_rmaos.png"]
as = "a/wall.png"
[inputs."a/x_rmaos.png.tga"]
as = "a/stone.tga"
"#,
    )
    .unwrap();
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    let packed = |m: &AppModel| {
        m.item(STEM)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .alpha
            .policy
    };
    let original = packed(&m);
    assert_ne!(original, AlphaPolicy::Cutout);
    m.save().unwrap();
    m.set_input_name("a/x", "textures/a/y").unwrap();
    assert!(m.wait_idle(WAIT));
    assert!(m.item("a/y_rmaos").is_some());
    m.mesh_alpha = [(
        "textures/a/wall".into(),
        vec![MeshAlpha {
            blend: false,
            test: true,
            threshold: 90,
        }],
    )]
    .into();
    m.scan_store_unsettled = true;
    m.set_field(LOOSE, "mips.levels", json!(3));
    assert!(m.wait_idle(WAIT));
    let verdict = |m: &AppModel| value(m, STEM, "alpha.policy");
    assert_eq!(verdict(&m), Some(json!("cutout")), "{}", text(&m));
    for _ in 0..2 {
        m.undo();
        m.undo();
        assert!(m.wait_idle(WAIT));
        assert_eq!(verdict(&m), None, "{}", text(&m));
        assert_eq!(packed(&m), original);
        assert!(!m.unsaved());
        m.redo();
        assert!(m.wait_idle(WAIT));
        assert_eq!(verdict(&m), Some(json!("cutout")), "{}", text(&m));
        m.redo();
        assert!(m.wait_idle(WAIT));
        assert_eq!(verdict(&m), Some(json!("cutout")));
        assert_eq!(value(&m, LOOSE, "mips.levels"), Some(json!(3)));
    }
}
