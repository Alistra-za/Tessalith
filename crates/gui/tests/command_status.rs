//! The read-only command, through the same two programs as an export.
use crate::command_check::{disk, headless, linked, project, saved, small};
use crate::command_run::{clean, request, run};
use crate::export_parity::{long, sdc};
use crate::support;
use sdc_gui::model::bottom::{problems, At, Level};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn call(root: &Path, flags: &[&str]) -> std::process::Output {
    let at = root.parent().unwrap();
    sdc(at, &at.join("app"), &["status"])
        .arg(root)
        .args(flags)
        .output()
        .unwrap()
}

#[track_caller]
fn status(root: &Path, code: i32) -> Value {
    let o = call(root, &["--json"]);
    let err = String::from_utf8_lossy(&o.stderr);
    let out = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(code), "{out} {err}");
    assert_eq!(out.lines().count(), 1, "{out} {err}");
    let r: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(r["exit_code"], code, "{r}");
    assert_eq!(r["command"], "status", "{r}");
    assert_eq!(r["kind"], "status", "{r}");
    r
}

#[test]
fn a_clean_project_exits_0() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(&long(d.path()));
    let r = status(&root, 0);
    assert!(!r["outputs"].as_array().unwrap().is_empty());
    let o = call(&root, &[]);
    assert!(o.stderr.is_empty(), "{o:?}");
    let text = String::from_utf8(o.stdout).unwrap();
    for label in [
        "Sets",
        "Textures",
        "Problems",
        "to create",
        "to replace",
        "up to date",
        "kept",
    ] {
        assert!(text.contains(label), "{text}");
    }
}

#[test]
fn the_json_is_one_object_with_these_fields() {
    let d = tempfile::tempdir().unwrap();
    let root = small(&long(d.path()), "target='vanilla'\n", "");
    let r = status(&root, 0);
    let keys = |v: &Value| {
        let mut keys = v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        keys.sort();
        keys.join(" ")
    };
    assert_eq!(keys(&r),"blocks choices command dds dds_in_folders exit_code kind loose message nif_drafts notes outputs preset problems project questions recovery scan schema sets skipped_settings target");
    assert_eq!(r["schema"], 1);
    assert_eq!(r["target"], "vanilla");
    assert!(r["preset"].as_str().unwrap().contains("vanilla"));
    let set = &r["sets"][0];
    assert_eq!(keys(set), "excluded id shader textures");
    let file = &set["textures"][0];
    assert_eq!(
        keys(file),
        "alpha_policy color_tag format key output subtype suggestion waits warnings"
    );
    assert_eq!(file["key"], "textures/a/wall_n.png");
    assert_eq!(file["subtype"], "normal");
    assert!(file["format"].is_string());
    assert_eq!(file["waits"], false);
}

fn trouble(at: &Path) -> PathBuf {
    let root = saved(linked(at, r"textures\gone_f.dds", "landscape/gone_f.png"));
    for i in 0..2 {
        support::colour(&root.join(format!("mystery{i}_1.png")), 9);
    }
    root
}

#[test]
fn no_export_folder_is_no_error() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = small(&at, "", "");
    let r = status(&root, 0);
    assert!(r["outputs"].is_null());
    assert!(r["notes"].to_string().contains("not checked"), "{r}");
    let root = trouble(&at);
    let path = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let lines = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("export_folder"))
        .collect::<Vec<_>>();
    std::fs::write(path, lines.join("\n")).unwrap();
    let r = status(&root, 1);
    assert!(r["outputs"].is_null());
    assert!(r["blocks"].to_string().contains("gone_f.png"), "{r}");
    assert!(r["questions"].to_string().contains("mystery0_1.png"), "{r}");
}

#[test]
fn blocks_and_questions_are_all_listed() {
    let d = tempfile::tempdir().unwrap();
    let root = trouble(&long(d.path()));
    let r = status(&root, 1);
    assert!(!r["outputs"].as_array().unwrap().is_empty());
    let mut req = request(&root);
    req.dry_run = true;
    let dry = run(&req);
    assert!(
        !dry.blocks.is_empty() && dry.questions.len() >= 2,
        "{dry:?}"
    );
    assert_eq!(r["blocks"], serde_json::to_value(dry.blocks).unwrap());
    assert_eq!(r["questions"], serde_json::to_value(dry.questions).unwrap());
    assert!(!r["problems"].to_string().contains("gone_f.png"), "{r}");
}

#[test]
fn a_loose_folder_has_a_status() {
    let d = tempfile::tempdir().unwrap();
    let root = long(d.path()).join("loose");
    support::flat(&root.join("steel_n.png"));
    for i in 0..22 {
        support::colour(&root.join(format!("mystery{i}_1.png")), 9);
    }
    let r = status(&root, 1);
    assert!(r["outputs"].is_null());
    assert_eq!(r["loose"].as_array().unwrap().len(), 22, "{r}");
    assert_eq!(r["loose"][0]["waits"], true);
    let text = |flags: &[&str]| String::from_utf8(call(&root, flags).stdout).unwrap();
    let brief = text(&[]);
    assert!(
        brief.contains("and 2 more") && brief.contains("subtype"),
        "{brief}"
    );
    assert!(!text(&["--verbose"]).contains("and 2 more"));
}

#[test]
fn a_broken_toml_exits_2() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for file in ["sdc.toml", "sdc-project.toml"] {
        let root = small(&at, "", "");
        std::fs::write(root.join(file), "[").unwrap();
        let r = status(&root, 2);
        assert!(r["message"].as_str().unwrap().contains(file), "{r}");
        let o = call(&root, &[]);
        assert!(o.stdout.is_empty(), "{o:?}");
        assert_eq!(
            String::from_utf8(o.stderr).unwrap(),
            format!("sdc: {}\n", r["message"].as_str().unwrap())
        );
        assert!(!r.to_string().contains("The export stops"), "{r}");
    }
    assert!(status(&at.join("gone"), 2)["message"]
        .as_str()
        .unwrap()
        .contains("gone"));
}

fn destination(at: &Path, chosen: bool) -> String {
    if chosen {
        project("export_folder", &at.join("out"), "")
    } else {
        String::new()
    }
}

fn failed_rows(chosen: bool) {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = long(&small(&at, "", &destination(&at, chosen)));
    std::fs::write(root.join("broken.png"), []).unwrap();
    for face in ["px", "nx", "py", "ny", "pz"] {
        support::colour(&root.join(format!("chrome_e_{face}.png")), 9);
    }
    let all = problems(&headless(&root, None));
    let failed = all
        .iter()
        .filter(|p| p.level == Level::Blocks)
        .collect::<Vec<_>>();
    assert!(
        failed.len() >= 2 && failed.iter().any(|p| !p.also.is_empty()),
        "{all:?}"
    );
    let r = status(&root, 1);
    assert_eq!(r["outputs"].is_array(), chosen);
    let brief = String::from_utf8(call(&root, &[]).stdout).unwrap();
    for row in failed {
        let At::Texture(key) = &row.at else {
            panic!("{row:?}")
        };
        let expected = json!({"file": key, "set": null, "text": row.shown(), "level": "blocks",
            "codes": row.also.iter().map(|c| c.as_str()).collect::<Vec<_>>(), "intended":false});
        assert!(
            r["problems"].as_array().unwrap().contains(&expected),
            "{expected} in {r}"
        );
        assert!(
            brief.contains(key) && brief.contains(row.shown().as_ref()),
            "{brief}"
        );
    }
}

#[test]
fn the_problems_are_the_windows() {
    failed_rows(true);
}

#[test]
fn failed_files_without_an_export_folder() {
    failed_rows(false);
}

#[test]
fn also_settings_without_an_export_folder() {
    let d = tempfile::tempdir().unwrap();
    let root = small(
        &long(d.path()),
        "target='vanilla'\n[export]\nalso=['vanilla']\n",
        "",
    );
    let r = status(&root, 2);
    assert!(
        r["message"].as_str().unwrap().contains("needs the cs mode"),
        "{r}"
    );
    assert!(!r.to_string().contains("The export stops"), "{r}");
}

#[test]
fn shared_path_without_an_export_folder() {
    let d = tempfile::tempdir().unwrap();
    let root = small(&long(d.path()), "", "");
    for ext in ["png", "tga"] {
        support::colour(&root.join(format!("steel.{ext}")), 9);
    }
    let r = status(&root, 1);
    let why = r["blocks"].to_string();
    for name in ["steel.dds", "steel.png", "steel.tga"] {
        assert!(why.contains(name), "{r}");
    }
    assert!(!why.contains("sdc-out") && r["outputs"].is_null(), "{r}");
}

#[test]
fn detail_slot_without_an_export_folder() {
    let d = tempfile::tempdir().unwrap();
    let root = small(&long(d.path()), "", "");
    let land = root.join("textures/landscape");
    support::colour(&land.join("dirt.png"), 9);
    support::flat(&land.join("dirt_detail.png"));
    support::flat(&land.join("dirt_detailnorm.png"));
    let r = status(&root, 1);
    let why = r["blocks"].to_string();
    for part in [
        "one slot for a detail map",
        "dirt_detail.png",
        "dirt_detailnorm.png",
    ] {
        assert!(why.contains(part), "{r}");
    }
    assert!(r["outputs"].is_null());
}

fn pitfall(marked: bool) {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_ready(&long(d.path()));
    let id = "landscape/rock01";
    for key in ["subsurface", "subsurface_foliage"] {
        m.set_json_value(id, key, Some(json!(true)));
    }
    support::idle_long(&mut m);
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| p.text.contains("are both on"))
        .unwrap();
    if marked {
        m.mark_intended(row.mark.clone().unwrap(), true, "row");
    }
    let root = saved(m);
    let r = status(&root, 1); // odd.png still needs a decision
    assert_eq!(
        r["questions"].to_string().contains("are both on"),
        !marked,
        "{r}"
    );
    let found = r["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["text"].as_str().unwrap().contains("are both on"));
    if marked {
        let all = problems(&headless(&root, None));
        let intended = all
            .iter()
            .find(|p| p.text.contains("are both on") && p.intended)
            .unwrap();
        assert_eq!(
            found.unwrap(),
            &json!({"file": null,"set": id, "level": format!("{:?}", intended.level).to_ascii_lowercase(), "intended": true, "text":intended.shown(), "codes":[]})
        );
        let text = String::from_utf8(call(&root, &["--verbose"]).stdout).unwrap();
        assert!(
            text.lines()
                .any(|l| l.contains("are both on") && l.contains("(intended)")),
            "{text}"
        );
    } else {
        assert!(found.is_none(), "{r}");
    }
}

#[test]
fn a_pitfall_is_only_a_question() {
    pitfall(false);
}

#[test]
fn verbose_shows_an_intended_warning() {
    pitfall(true);
}

#[test]
fn a_failed_plan_matches_export() {
    use sdc_gui::worker::NO_THREAD;
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let mut req = request(&root);
    req.dry_run = true;
    NO_THREAD.set(Some("plan"));
    let dry = run(&req);
    let r = read(&mut model(), &root, CancelToken::default());
    NO_THREAD.set(None);
    assert_eq!(dry.exit_code, 3, "{dry:?}");
    assert!(dry
        .message
        .as_deref()
        .unwrap()
        .contains("could not start planning"));
    assert_eq!((r.exit_code, r.message), (dry.exit_code, dry.message));
}

fn unreadable_manifest(ready: bool) {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = small(&at, "", &destination(&at, true));
    if !ready {
        std::fs::remove_file(root.join("textures/a/wall_n.png")).unwrap();
        support::colour(&root.join("mystery_1.png"), 9);
    }
    std::fs::create_dir_all(at.join("out/_sdc/manifest.jsonl")).unwrap();
    let r = status(&root, 1);
    assert!(
        r["outputs"].is_null() && r["blocks"].to_string().contains("manifest.jsonl"),
        "{r}"
    );
    let brief = String::from_utf8(call(&root, &[]).stdout).unwrap();
    assert!(
        brief.contains("Outputs not compared") && brief.contains("manifest.jsonl"),
        "{brief}"
    );
    assert!(!brief.contains("-o,"), "{brief}");
}

#[test]
fn unreadable_manifest_with_ready_jobs() {
    unreadable_manifest(true);
}

#[test]
fn unreadable_manifest_without_ready_jobs() {
    unreadable_manifest(false);
}

fn blocked_manifest_lock(settings: &str, folder: &str) {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = small(&at, settings, &destination(&at, true));
    std::fs::create_dir_all(at.join(folder).join("_sdc/manifest.lock")).unwrap();
    let why = "manifest.lock: is a folder";
    let dry = crate::export_parity::result(
        sdc(&at, &at.join("app"), &["export", "--dry-run", "--json"])
            .arg(&root)
            .output()
            .unwrap(),
    );
    assert_eq!(dry.exit_code, 1, "{dry:?}");
    assert!(dry.planned.is_empty(), "{dry:?}");
    assert!(dry.blocks[0].text.contains(why), "{dry:?}");

    let r = status(&root, 1);
    assert_eq!(r["blocks"][0]["text"], dry.blocks[0].text);
    assert_eq!(r.get("outputs"), Some(&Value::Null), "{r}");
    let brief = String::from_utf8(call(&root, &[]).stdout).unwrap();
    assert!(
        brief.contains("Outputs not compared") && brief.contains(why),
        "{brief}"
    );
}

#[test]
fn blocked_manifest_lock_in_plain_export() {
    blocked_manifest_lock("", "out");
}

#[test]
fn blocked_manifest_lock_in_also_export() {
    blocked_manifest_lock("[export]\nalso = ['vanilla']\n", "out/Mod PBR");
}

#[test]
fn an_unusable_folder_names_the_project_setting() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = small(&at, "", &destination(&at, true));
    std::fs::write(at.join("out"), b"file").unwrap();
    let r = status(&root, 2);
    let text = r["message"].as_str().unwrap();
    assert!(
        text.contains("export_folder")
            && !text.contains("-o,")
            && !text.contains("The export stops"),
        "{text}"
    );
}

#[test]
fn it_leaves_the_whole_tree_alone() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = clean(&at);
    assert_eq!(run(&request(&root)).exit_code, 0);
    let before = disk(&at);
    let r = status(&root, 0);
    assert_eq!(disk(&at), before);
    assert!(r["outputs"].to_string().contains("current"), "{r}");
}

use engine::api::CancelToken;
use engine::command_wire::{StatusRequest, StatusResult};
use sdc_gui::model::AppModel;

pub(crate) fn read(m: &mut AppModel, root: &Path, cancel: CancelToken) -> StatusResult {
    sdc_gui::model::command::status(
        m,
        &StatusRequest {
            folder: root.into(),
            ..Default::default()
        },
        &cancel,
    )
}
fn model() -> AppModel {
    AppModel::new(Default::default(), None, support::session())
}

/// Status only knows saved settings. Give both commands the fixture's
/// destination before taking the read-only snapshot.
pub(crate) fn give_folder(root: &Path, out: &Path) {
    let mut doc = sdc_gui::sets_doc::SetsDoc::open(root);
    if doc.export_folder().is_none() {
        doc.set_export_folder(out);
        doc.save(false).unwrap();
    }
}

pub(crate) fn agree(root: &Path) {
    let mut req = request(root);
    req.dry_run = true;
    let dry = run(&req);
    let r = read(&mut model(), root, CancelToken::default());
    assert_ne!(dry.exit_code, 2, "{dry:?}");
    assert_eq!(r.blocks, dry.blocks);
    assert_eq!(r.questions, dry.questions);
    assert_eq!(r.outputs.as_deref(), Some(dry.planned.as_slice()));
}

#[test]
fn status_and_a_dry_run_agree() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    agree(&root);
    assert_eq!(run(&request(&root)).exit_code, 0);
    agree(&root);
    let loose = small(d.path(), "", "");
    give_folder(&loose, &d.path().join("export"));
    agree(&loose);
}

#[test]
fn a_status_of_many_sets_is_linear() {
    let (few, many) = (
        crate::command_run::work(100, true),
        crate::command_run::work(1000, true),
    );
    eprintln!("{few} at 100 sets, {many} at 1,000");
    assert!(few > 0 && many <= few * 11, "{few} at 100, {many} at 1,000");
}

#[test]
fn cancellation_discards_every_list() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let cancel = CancelToken::default();
    let mut m = model();
    m.before_look = Some(|m| m.export_mode.as_ref().unwrap().cancel.cancel());
    let r = read(&mut m, &root, cancel.clone());
    assert!(cancel.is_cancelled());
    assert_eq!(r.exit_code, 1);
    assert!(r.message.unwrap().contains("cancelled"));
    assert!(
        r.outputs.is_none()
            && r.sets.is_empty()
            && r.loose.is_empty()
            && r.problems.is_empty()
            && r.choices.is_empty()
            && r.questions.is_empty()
            && r.blocks.is_empty()
            && r.recovery.is_empty()
            && r.nif_drafts.is_empty()
            && r.skipped_settings.is_empty()
            && r.notes.is_empty()
    );
}

#[test]
fn a_cancel_with_the_status_result_discards_it() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = clean(&at);
    let hooks = tempfile::tempdir().unwrap();
    let mut c = sdc(&at, &at.join("app"), &["status", "--json"]);
    c.arg(root).env(
        "SDC_TEST_HOLD",
        format!("result:{}", hooks.path().display()),
    );
    let mut held = support::exes::Started::new(&mut c);
    crate::export_parity::reached(hooks.path());
    held.ctrl_break();
    let out = held.ended();
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(1), "{r}");
    assert_eq!(r["message"], "Status cancelled");
    assert!(r["outputs"].is_null());
    for k in [
        "sets",
        "loose",
        "blocks",
        "questions",
        "problems",
        "choices",
        "skipped_settings",
        "recovery",
        "nif_drafts",
        "notes",
    ] {
        assert_eq!(r[k], json!([]), "{r}");
    }
}

/// `disk` without the two side files SQLite makes for a reader, and the date of the folder they are in (Note PX40).
fn untouched(at: &Path) -> BTreeMap<PathBuf, (SystemTime, Option<String>)> {
    let mut all = disk(at);
    let local = at.join("app/local/sdc");
    all.retain(|p, _| *p != local && !p.ends_with("scan.db-wal") && !p.ends_with("scan.db-shm"));
    all
}

#[track_caller]
fn looked(at: &Path, args: &[&str], code: i32) -> Value {
    let before = untouched(at);
    let o = sdc(at, &at.join("app"), &["status", "--json"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(untouched(at), before);
    assert_eq!(o.status.code(), Some(code), "{o:?}");
    serde_json::from_slice(&o.stdout).unwrap()
}

fn seed_app(at: &Path) {
    let roaming = at.join("app/roaming/sdc");
    let local = at.join("app/local/sdc");
    std::fs::create_dir_all(&roaming).unwrap();
    std::fs::create_dir_all(&local).unwrap();
    std::fs::write(roaming.join("gui.toml"), "analysis_cache_mb = 64\n").unwrap();
    drop(modscan::store::Store::open(&local.join("scan.db")).unwrap());
}

#[test]
fn status_settings_apply_once_and_leave_the_project_and_app_data_alone() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = small(&at, "[", &destination(&at, true));
    seed_app(&at);
    sdc_gui::crash_log::write_recovery_one(&root.join("sdc.toml"), "target='cs'").unwrap();
    std::fs::write(root.join("other.toml"), "target='cs'\n").unwrap();
    std::fs::write(at.join("alias.toml"),"schema_version=1\nid='extra'\nversion='1.0.0'\nbase='vanilla-quality'\n[suffix_aliases]\nultra='n'\n").unwrap();
    image::RgbImage::from_pixel(2, 2, image::Rgb([128, 128, 255]))
        .save(root.join("textures/a/iron_ultra.png"))
        .unwrap();
    support::colour(&root.join("textures/a/wall.png"), 93);
    let mut flags = [
        "mods/Mod",
        "--config",
        "mods/Mod/other.toml",
        "--target",
        "vanilla",
        "--preset",
        "vanilla-compact",
        "--preset-file",
        "alias.toml",
        "--set",
        "file:**/wall.png.format=bc1",
        "--allow",
        "DIM-SMALL",
        "--accept-suggestions",
        "high",
    ];
    for level in ["high", "none"] {
        *flags.last_mut().unwrap() = level;
        let r = looked(&at, &flags, i32::from(level == "none"));
        assert_eq!(r["target"], "vanilla", "{r}");
        assert_eq!(r["preset"], "vanilla-compact");
        assert_ne!(r["scan"], "none", "{r}");
        let dry = crate::export_parity::result(
            sdc(&at, &at.join("app"), &["export", "--json", "--dry-run"])
                .args(flags)
                .output()
                .unwrap(),
        );
        assert_eq!(r["blocks"], json!(dry.blocks));
        assert_eq!(r["questions"], json!(dry.questions));
        assert_eq!(r["outputs"], json!(dry.planned));
        if level == "high" {
            let textures = r["sets"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|set| set["textures"].as_array().unwrap())
                .collect::<Vec<_>>();
            assert!(
                textures
                    .iter()
                    .any(|i| i["key"] == "textures/a/wall.png" && i["format"] == "bc1"),
                "{r}"
            );
            assert!(
                textures
                    .iter()
                    .any(|i| i["key"] == "textures/a/iron_ultra.png" && i["subtype"] == "normal"),
                "{r}"
            );
        }
        let before = untouched(&at);
        let o = sdc(&at, &at.join("app"), &["status", "--verbose"])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(untouched(&at), before);
        let t = String::from_utf8(o.stdout).unwrap();
        for detail in ["suggested normal", "confidence:", "wall_n.png"] {
            assert!(t.contains(detail), "{detail}: {t}");
        }
        if level == "high" {
            let path: PathBuf = at.join("out/textures/a/iron_n.dds").components().collect();
            let line = format!(
                "  type normal  format bc7  tag unorm  alpha remove  output {}",
                path.display()
            );
            assert!(t.lines().any(|s| s == line), "{t}");
            assert!(
                t.contains("warning DIM-SMALL base dimension below 4 px"),
                "{t}"
            );
        }
    }
}

#[test]
fn status_vanilla_agrees_with_the_dry_run_jobs_and_blocks() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = small(&at, "target='cs'\n", &destination(&at, true));
    support::colour(&root.join("textures/a/wall.png"), 95);
    for blocked in [false, true] {
        if blocked {
            std::fs::create_dir_all(at.join("out/_sdc/manifest.lock")).unwrap();
        }
        let r = looked(
            &at,
            &["mods/Mod", "--target", "vanilla"],
            i32::from(blocked),
        );
        let mut req = request(&root);
        req.dry_run = true;
        req.settings.target = Some(engine::config::Target::Vanilla.into());
        let mut m = model();
        let dry =
            sdc_gui::model::command::export(&mut m, &req, CancelToken::default(), &mut |_| {});
        assert_eq!(dry.blocks.is_empty(), !blocked, "{dry:?}");
        // Only export accepts -o. Status omits that alternative from the same fix.
        let mut blocks = dry.blocks;
        for block in &mut blocks {
            block.fix = block.fix.replace("-o, or export_folder", "export_folder");
        }
        assert_eq!(r["blocks"], json!(blocks));
        let textures = r["sets"][0]["textures"].as_array().unwrap();
        assert_eq!(textures.len(), 2, "{r}");
        for texture in textures {
            let item = m.items.iter().find(|i| texture["key"] == i.key).unwrap();
            let job = item.job.as_ref().unwrap();
            assert_eq!(texture["subtype"], job.profile.subtype.id());
            assert_eq!(texture["format"], job.profile.format.id());
            assert_eq!(texture["suggestion"], json!(job.suggestions.first()));
            assert_eq!(texture["color_tag"], json!(job.profile.color.tag));
            assert_eq!(texture["alpha_policy"], json!(job.profile.alpha.policy));
            assert_eq!(texture["output"], json!(job.output));
            assert_eq!(texture["warnings"], json!(item.warnings));
        }
    }
}

#[test]
fn status_files_select_whole_sets_and_lenders_only() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    crate::export_parity::named_project(&at,"steel steel_rmaos iron iron_n iron_rmaos spare spare_n","","[[sets]]\nid='textures/pbr/a/steel'\nshader='pbr'\n[sets.borrow]\nslot2='textures/pbr/a/iron'\n");
    give_folder(&at.join("Mod"), &at.join("out"));
    std::fs::write(at.join("Mod/textures/pbr/a/spare_g.png"), []).unwrap();
    support::colour(&at.join("Mod/spare_1.png"), 9);
    let all = looked(&at, &["Mod"], 1);
    assert!(all["problems"].to_string().contains("spare_g.png"), "{all}");
    assert!(
        all["questions"].to_string().contains("spare_1.png"),
        "{all}"
    );
    assert!(all["choices"].to_string().contains("spare.png"), "{all}");
    assert!(
        all["loose"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["key"] == "spare_1.png" && i["waits"] == true),
        "{all}"
    );
    let file = "Mod/textures/pbr/a/steel.png";
    let r = looked(&at, &[file], 0);
    let sets = r["sets"].as_array().unwrap();
    assert_eq!(sets.len(), 2, "{r}");
    for (name, count) in [("steel", 2), ("iron", 3)] {
        let set = sets
            .iter()
            .find(|s| s["id"] == format!("textures/pbr/a/{name}"))
            .unwrap();
        assert_eq!(set["textures"].as_array().unwrap().len(), count, "{r}");
    }
    assert_eq!(r["loose"], json!([]));
    assert!(!r.to_string().contains("spare"), "{r}");
    let dry = crate::export_parity::result(
        sdc(
            &at,
            &at.join("app"),
            &["export", "--json", "--dry-run", file],
        )
        .output()
        .unwrap(),
    );
    assert_eq!(r["outputs"], json!(dry.planned));
    let other = small(&at, "", "");
    let o = looked(
        &at,
        &[file, other.join("textures/a/wall_n.png").to_str().unwrap()],
        2,
    );
    assert!(o.to_string().contains("same project"), "{o}");
}

#[test]
fn status_dds_named_and_mixed_match_inspect() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    seed_app(&at);
    let first = at.join("one/armor.DDS");
    let second = at.join("two/light_e.dds");
    support::bc1_dds(&first);
    support::bc1_dds(&second);
    let names = [first.to_str().unwrap(), second.to_str().unwrap()];
    let inspect = |json: bool| {
        let mut c = sdc(&at, &at.join("app"), &["inspect"]);
        if json {
            c.arg("--json");
        }
        let o = c.args(names).output().unwrap();
        assert!(o.status.success(), "{o:?}");
        String::from_utf8(o.stdout).unwrap()
    };
    let mut expected = inspect(true)
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(expected.len(), 2);
    assert!(
        expected[0]["mips"][0]["alpha"]["pixels"].is_number(),
        "{expected:?}"
    );
    // Inspect has a run target. Status reads named DDS headers independently of its project.
    for entry in &mut expected {
        assert_eq!(
            entry.as_object_mut().unwrap().remove("target"),
            Some(json!("cs"))
        );
    }
    let r = looked(&at, &names, 0);
    assert!(r["target"].is_null());
    assert_eq!(r["dds"], json!(expected));
    assert_eq!(r["sets"], json!([]));
    let expected_text = inspect(false);
    for flags in [&["status"][..], &["status", "--verbose"]] {
        let o = sdc(&at, &at.join("app"), flags)
            .args(names)
            .output()
            .unwrap();
        assert!(o.stderr.is_empty(), "{o:?}");
        assert_eq!(String::from_utf8(o.stdout).unwrap(), expected_text);
    }
    let root = small(&at, "", &destination(&at, true));
    std::fs::write(root.join("not_named.dds"), []).unwrap();
    let r = looked(
        &at,
        &[
            names[0],
            "mods/Mod/textures/a/wall_n.png",
            names[1],
            "--target",
            "vanilla",
        ],
        0,
    );
    assert_eq!(r["dds"], json!(expected));
    assert_eq!(r["dds_in_folders"]["count"], 0);
    assert_eq!(r["sets"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["target"], "vanilla");
    std::fs::write(&second, b"truncated").unwrap();
    let r = looked(&at, &names, 1);
    assert!(r["dds"][1]["error"].is_string(), "{r}");
}

#[test]
fn status_dds_folder_counts_good_files_and_names_problems_like_inspect() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    seed_app(&at);
    let root = at.join("textures");
    support::bc1_dds(&root.join("rock.dds"));
    support::bc1_dds(&root.join("sub/light_e.dds"));
    for bad in [false, true] {
        if bad {
            std::fs::write(root.join("bad.dds"), b"DDS ").unwrap();
        }
        let code = i32::from(bad);
        let r = looked(&at, &["textures"], code);
        assert_eq!(r["dds"], json!([]));
        let counts = &r["dds_in_folders"];
        assert_eq!(counts["count"], 2 + code);
        assert_eq!(counts["unreadable"], code);
        assert_eq!(counts["issues"], 1);
        assert_eq!(
            counts["rows"].as_array().unwrap().len(),
            1 + usize::from(bad)
        );
        assert!(counts["rows"].to_string().contains("light_e.dds"));
        assert!(!counts["rows"].to_string().contains("rock.dds"));
        let inspect = sdc(&at, &at.join("app"), &["inspect", "--recursive"])
            .arg(&root)
            .output()
            .unwrap();
        let printed = String::from_utf8(inspect.stdout).unwrap();
        assert!(printed.starts_with("DDS files:"), "{printed}");
        let text = String::from_utf8(call(&root, &[]).stdout).unwrap();
        assert!(text.contains(&printed), "{printed} in {text}");
    }
}

#[test]
fn status_dds_locked_file_is_retried() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = at.join("textures");
    let path = root.join("wall.dds");
    support::bc1_dds(&path);
    let before = untouched(&at);
    let lock = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let r = status(&root, 1);
    assert_eq!(r["dds_in_folders"]["unreadable"], 1, "{r}");
    let r = status(&path, 1);
    assert!(r["dds"][0]["error"].is_string(), "{r}");
    drop(lock);
    assert_eq!(status(&root, 0)["dds_in_folders"]["unreadable"], 0);
    assert_eq!(untouched(&at), before);
}

#[test]
fn status_dds_large_folder_checks_headers_only() {
    let d = tempfile::tempdir().unwrap();
    let root = long(d.path());
    for i in 0..1000 {
        support::bc1_dds(&root.join(format!("wall{i}.dds")));
    }
    use engine::dds_report::WHOLE_READS;
    WHOLE_READS.with(|n| n.set(0));
    let r = read(&mut model(), &root, CancelToken::default());
    assert_eq!(WHOLE_READS.with(std::cell::Cell::get), 0);
    assert_eq!(r.exit_code, 0, "{:?}", r.blocks);
    assert_eq!(json!(r)["dds_in_folders"]["count"], 1000);
}

#[test]
fn review34_dds_alone_names_the_first_project_flag() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::bc1_dds(&at.join("map.dds"));
    for (flag, value) in [
        ("--target", "vanilla"),
        ("--preset", "bogus"),
        ("--preset-file", "absent.toml"),
        ("--set", "bad=1"),
        ("--allow", "BAD"),
        ("--accept-suggestions", "none"),
        ("--config", "missing.toml"),
    ] {
        let r = looked(&at, &["map.dds", flag, value], 2);
        assert_eq!(
            r["message"],
            format!("{flag} needs a project folder or image files")
        );
    }
    let r = looked(&at, &["--allow=BAD", "map.dds", "--target", "vanilla"], 2);
    assert_eq!(
        r["message"],
        "--allow needs a project folder or image files"
    );
}

#[test]
fn review34_missing_folder_still_checks_settings() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for (flag, value) in [
        ("--allow", "NOT-A-CODE"),
        ("--set", "unknown=bad"),
        ("--preset", "bad-id"),
    ] {
        let bad = looked(&at, &["gone", flag, value], 2);
        let existing = looked(&at, &[".", flag, value], 2);
        assert_eq!(bad["message"], existing["message"], "{flag} {bad}");
    }
    let r = looked(&at, &["gone"], 2);
    assert_eq!(r["project"], json!(at.join("gone")));
}

#[test]
fn review34_missing_dds_precedes_folder_conflict() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for args in [&["missing.dds"][..], &[".", "missing.dds"]] {
        let r = looked(&at, args, 2);
        assert_eq!(r["message"], "input not found: missing.dds");
    }
}

#[test]
fn review34_folder_named_dds_and_file_conflict() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::bc1_dds(&at.join("x.dds/light.dds"));
    support::bc1_dds(&at.join("wall.dds"));
    let r = looked(&at, &["x.dds"], 0);
    assert_eq!(r["dds_in_folders"]["count"], 1, "{r}");
    assert_eq!(r["dds"], json!([]));
    let r = looked(&at, &["wall.dds", "x.dds"], 2);
    let why = r["message"].as_str().unwrap();
    assert!(
        why.contains("Give one folder or files")
            && why.contains("x.dds")
            && why.contains("wall.dds"),
        "{why}"
    );
}

#[test]
fn review34_input_advice_allows_files() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let drive = at.ancestors().last().unwrap().to_str().unwrap();
    for path in [" ", drive] {
        let r = looked(&at, &[path], 2);
        let why = r["message"].as_str().unwrap();
        assert!(
            why.contains("file") && !why.contains("Give a folder"),
            "{why}"
        );
    }
}

#[test]
fn review34_duplicate_dds_keep_argument_order_even_when_empty() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    support::bc1_dds(&at.join("real/z.dds"));
    crate::command_check::dir_link(&at.join("link"), &at.join("real"));
    std::fs::write(at.join("a.dds"), []).unwrap();
    let r = looked(
        &at,
        &[
            "real/z.dds",
            "a.dds",
            "./real/z.dds",
            "A.DDS",
            "real/z.dds",
            "link/z.dds",
        ],
        1,
    );
    let files = r["dds"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{r}");
    assert!(files[0]["path"].as_str().unwrap().ends_with("/real/z.dds"));
    assert!(files[1]["path"].as_str().unwrap().ends_with("/a.dds"));
    assert!(files[1]["error"].is_string(), "{r}");
}

#[test]
fn review34_folder_counts_reencoded_and_failed_dds() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root=small(&at,"[files.'textures/a/light_e.dds']\nreencode=true\n[files.'textures/a/bad.dds']\nreencode=true\n","");
    support::bc1_dds(&root.join("textures/a/light_e.dds"));
    support::bc1_dds(&root.join("textures/a/kept.DDS"));
    std::fs::write(root.join("textures/a/bad.dds"), []).unwrap();
    let r = looked(&at, &["mods/Mod"], 1);
    let counts = &r["dds_in_folders"];
    assert_eq!(counts["count"], 3, "{r}");
    assert_eq!(counts["issues"], 1, "{counts}");
    assert_eq!(counts["unreadable"], 1, "{counts}");
    let rows = counts["rows"].to_string();
    assert!(
        rows.contains("light_e.dds") && rows.contains("bad.dds"),
        "{rows}"
    );
}

#[test]
fn review34_verbose_includes_waiting_dds() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = at.join("Mod");
    support::bc1_dds(&root.join("textures/a/wall_n.dds"));
    support::bc1_dds(&root.join("textures/a/kept.dds"));
    support::bc1_dds(&root.join("textures/a/wall_1.dds"));
    let flags = [
        "--set",
        "file:**/wall_*.dds.reencode=true",
        "--accept-suggestions",
        "none",
        "--verbose",
    ];
    let text = String::from_utf8(call(&root, &flags).stdout).unwrap();
    assert!(
        text.lines().any(|l| l == "textures/a/wall_1.dds")
            && text.lines().any(|l| l == "textures/a/wall_n.dds")
            && text.contains("suggested normal")
            && !text.lines().any(|l| l == "textures/a/kept.dds"),
        "{text}"
    );
}

#[test]
fn review34_config_question_uses_export_wording() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = small(&at, "", "");
    support::colour(&root.join("textures/a/steel.png"), 83);
    std::fs::write(
        root.join("other.toml"),
        "target='vanilla'\n[files.'textures/a/steel.png']\nsubtype='pbr_albedo'",
    )
    .unwrap();
    let text = String::from_utf8(call(&root, &["--config", "Mod/other.toml"]).stdout).unwrap();
    assert!(
        text.contains("--allow CFG-UNAVAILABLE") && !text.contains("sdc.toml"),
        "{text}"
    );
}

#[test]
fn review34_overlap_advice_is_for_status() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    small(&at, "", &destination(&at, true));
    let config = "out/textures/a/wall_n.dds";
    std::fs::create_dir_all(at.join("out/textures/a")).unwrap();
    std::fs::write(at.join(config), "# alternate").unwrap();
    let r = looked(&at, &["mods/Mod", "--config", config], 2);
    let why = r["message"].as_str().unwrap();
    assert!(
        why.contains("also an output") && !why.contains("Choose a different output folder"),
        "{why}"
    );
}

#[test]
fn review34_allow_changes_a_block_to_a_warning() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = small(&at, "", "");
    image::RgbImage::from_pixel(2, 2, image::Rgb([128, 128, 255]))
        .save(root.join("textures/a/wall_n.png"))
        .unwrap();
    for allow in [false, true] {
        let mut args = vec!["mods/Mod"];
        if allow {
            args.extend(["--allow", "DIM-SMALL"]);
        }
        let r = looked(&at, &args, i32::from(!allow));
        let texture = &r["sets"][0]["textures"][0];
        assert_eq!(texture["waits"], !allow, "{r}");
        assert_eq!(
            r["questions"].to_string().contains("DIM-SMALL"),
            !allow,
            "{r}"
        );
        let w = texture["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["code"] == "DIM-SMALL")
            .unwrap();
        assert_eq!(w["severity"], if allow { "warning" } else { "blocking" });
    }
}

#[test]
fn review34_config_sets_the_format_without_an_override() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    let root = small(&at, "", "");
    support::colour(&root.join("textures/a/door.png"), 93);
    std::fs::write(
        root.join("other.toml"),
        "[files.'textures/a/door.png']\nformat='bc7'\n",
    )
    .unwrap();
    for (preset, config, format) in [
        ("vanilla-quality", false, "bc7"),
        ("vanilla-compact", false, "bc1"),
        ("vanilla-compact", true, "bc7"),
    ] {
        let mut args = vec!["mods/Mod", "--target", "vanilla", "--preset", preset];
        if config {
            args.extend(["--config", "mods/Mod/other.toml"]);
        }
        let r = looked(&at, &args, 0);
        let i = &r["sets"][0]["textures"][0];
        assert_eq!(i["key"], "textures/a/door.png", "{r}");
        assert_eq!(i["format"], format, "{r}");
    }
}

#[test]
fn review34_six_dds_faces_count_once_each() {
    let d = tempfile::tempdir().unwrap();
    let at = long(d.path());
    for face in ["px", "nx", "py", "ny", "pz", "nz"] {
        let name = format!("Mod/textures/cubemaps/chrome_e_{face}.dds");
        support::bc1_dds(&at.join(name));
    }
    let r = looked(
        &at,
        &["Mod", "--set", "reencode=true", "--set", "subtype=cubemap"],
        0,
    );
    assert_eq!(r["sets"][0]["textures"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["dds_in_folders"]["count"], 6, "{r}");
}
