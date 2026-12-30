//! The read-only command, through the same two programs as an export.
use crate::command_check::{disk, headless, linked, saved, small};
use crate::command_run::{clean, request, run};
use crate::export_parity::{long, sdc};
use crate::support;
use sdc_gui::model::bottom::{problems, Level};
use serde_json::Value;
use std::path::{Path, PathBuf};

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
    r
}

#[test]
fn a_clean_project_exits_0() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(&long(d.path()));
    let r = status(&root, 0);
    assert!(!r["outputs"].as_array().unwrap().is_empty());
    let o = call(&root, &[]);
    let text = String::from_utf8(o.stderr).unwrap();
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
    assert_eq!(keys(&r),"blocks choices command exit_code loose message nif_drafts notes outputs preset problems project questions recovery scan schema sets skipped_settings target");
    assert_eq!(r["schema"], 1);
    assert_eq!(r["target"], "vanilla");
    assert!(r["preset"].as_str().unwrap().contains("vanilla"));
    let set = &r["sets"][0];
    assert_eq!(keys(set), "excluded id shader textures");
    let file = &set["textures"][0];
    assert_eq!(keys(file), "format key subtype waits");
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
    assert!(status(&root, 0)["outputs"].is_null());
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
    let text = |flags: &[&str]| String::from_utf8(call(&root, flags).stderr).unwrap();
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
    }
    assert!(status(&at.join("gone"), 2)["message"]
        .as_str()
        .unwrap()
        .contains("gone"));
}

#[test]
fn the_problems_are_the_windows() {
    let d = tempfile::tempdir().unwrap();
    let root = trouble(&long(d.path()));
    support::flat(&root.join("odd.png"));
    let m = headless(&root, None);
    let all = problems(&m);
    let rows = all.iter().filter(|p| {
        !matches!(p.level, Level::Blocks | Level::Decide) && (!p.question || p.intended)
    });
    let expected = rows.map(|p| p.shown()).collect::<Vec<_>>();
    assert!(!expected.is_empty(), "{all:?}");
    let r = status(&root, 1);
    let shown = r["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["text"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(shown, expected);
    let text = String::from_utf8(call(&root, &["--verbose"]).stderr).unwrap();
    assert!(text.contains(shown[0]), "{text}");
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
        },
        &cancel,
    )
}
fn model() -> AppModel {
    AppModel::new(Default::default(), None, support::session())
}

pub(crate) fn agree(root: &Path) {
    let mut req = request(root);
    req.dry_run = true;
    let dry = run(&req);
    let r = read(&mut model(), root, CancelToken::default());
    if dry.exit_code != 2 {
        assert_eq!(r.blocks, dry.blocks);
        assert_eq!(r.questions, dry.questions);
        if !dry.planned.is_empty() {
            assert_eq!(r.outputs.as_deref(), Some(dry.planned.as_slice()));
        }
    } else {
        assert!(r.outputs.is_none());
    }
}

#[test]
fn status_and_a_dry_run_agree() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    agree(&root);
    assert_eq!(run(&request(&root)).exit_code, 0);
    agree(&root);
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
    cancel.cancel();
    let r = read(&mut model(), &root, cancel);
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
            && r.notes.is_empty()
    );
}
