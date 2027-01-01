//! Note PP: the JSON beside an exported hair normal follows the `_n.dds` on disk, whatever the export did. Every export
//! test checks the normal's layout (read from its pixels) and the JSON's text together.
use crate::support;
use engine::config::{Subtype, Target};
use engine::outcome::{FileKind, FileState, Omission};
use engine::presets::AlsoTarget;
use engine::shader::Shader;
use sdc_gui::model::hair_json::{sidecar_text, HairState};
use sdc_gui::model::helpers::HAIR_FLOW;
use sdc_gui::model::review::{DiskState, JsonKind, JsonLine};
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::sets::{set_views, SlotFill, SlotKind};
use sdc_gui::model::AppModel;
use sdc_gui::sets_doc::HashTable;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
pub(crate) use support::projects::hair::project;
use support::projects::hair::{entries, open, px, textures, uncompressed};
use support::{export_through, idle_long, opened_as_the_app};

const PACKED: &str = "{\n  \"normal_flow\": true\n}\n";
const CLEARED: &str = "{\n  \"normal_flow\": false\n}\n";
fn flow_map(path: &str) -> String {
    format!(
        "{{\n  \"flow_map\": \"{}\"\n}}\n",
        path.replace('\\', "\\\\")
    )
}

fn export(m: &mut AppModel) {
    idle_long(m);
    export_through(m);
    assert!(
        m.export.running.is_some(),
        "{} {:?}",
        m.status_line,
        m.review_gate()
    );
    idle_long(m);
}

pub(crate) fn pack(m: &mut AppModel, key: &str, on: bool) {
    let role = if on {
        HAIR_FLOW
    } else {
        engine::helper::HelperRole::NotHelper
    };
    m.set_helper_role(key, Some(role));
    idle_long(m);
}

const X_N: &str = "textures/hair/x_n.dds";
const X_FLOW: &str = "hair/x_flow.png";

fn out(m: &AppModel, rel: &str) -> PathBuf {
    m.output_root().join(rel)
}

/// Whether the uncompressed normal at `rel` holds the flow in blue and alpha.
fn holds_flow(m: &AppModel, rel: &str) -> bool {
    let bytes = std::fs::read(out(m, rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
    let f = engine::dds::read_dds(&bytes).unwrap();
    let (w, h, r) = f.levels[0].clone();
    let p = engine::decode::decode_level_rgba(f.format, w, h, &f.data[r]).unwrap()[0];
    match p[3] {
        a if a > 0.99 => false,
        a if (a - 0.5).abs() < 0.02 => true,
        _ => panic!("{rel}: {p:?}"),
    }
}

fn json_at(m: &AppModel, rel: &str) -> Option<String> {
    std::fs::read_to_string(out(m, rel).with_extension("json")).ok()
}

fn notes(m: &AppModel) -> String {
    m.export.notes.join("\n")
}

/// The normal at `rel` and its JSON, together.
#[track_caller]
fn check(m: &AppModel, rel: &str, packed: bool, json: Option<&str>) {
    assert_eq!(holds_flow(m, rel), packed, "layout of {rel}: {}", notes(m));
    assert_eq!(
        json_at(m, rel).as_deref(),
        json,
        "JSON of {rel}: {}",
        notes(m)
    );
}

fn x_flow_map() -> String {
    flow_map(r"textures\hair\x_flow.dds")
}

fn lines(m: &AppModel) -> Vec<JsonLine> {
    m.expire_review_json();
    let mut l = m.review_json();
    l.retain(|l| l.kind == JsonKind::Hair);
    l
}

fn id_of(m: &AppModel, end: &str) -> String {
    let views = set_views(m);
    let v = views.iter().find(|v| v.id.ends_with(end));
    v.unwrap_or_else(|| panic!("no set {end}")).id.clone()
}

#[test]
fn the_text_matches_pgpatcher_pr_905() {
    let separate = HairState::Separate {
        flow: r"textures\hair\x_flow.dds".into(),
    };
    for (state, want) in [
        (HairState::Packed, "{\n  \"normal_flow\": true\n}\n"),
        (
            separate,
            "{\n  \"flow_map\": \"textures\\\\hair\\\\x_flow.dds\"\n}\n",
        ),
        (HairState::Cleared, "{\n  \"normal_flow\": false\n}\n"),
    ] {
        assert_eq!(sidecar_text(&state), want);
    }
}

#[test]
fn a_separate_flow_writes_flow_map() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), false);
    export(&mut m);
    assert!(out(&m, "textures/hair/x_flow.dds").is_file());
    check(&m, X_N, false, Some(&x_flow_map()));
    assert!(
        notes(&m).contains("Hair JSON written: 1 file"),
        "{}",
        notes(&m)
    );
}

#[test]
fn a_packed_flow_writes_normal_flow() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), true);
    export(&mut m);
    assert!(!out(&m, "textures/hair/x_flow.dds").exists());
    check(&m, X_N, true, Some(PACKED));
}

/// Exports with Review open and checks that every file it changed was listed there.
fn export_as_listed(m: &mut AppModel, dir: &Path) {
    m.open_review();
    idle_long(m);
    let w = (*m.review_writes()).clone();
    let pending = support::PendingRemovals::before_export(m);
    let before = support::write_snapshot(dir, &w);
    m.export_from_review();
    idle_long(m);
    assert!(pending.started(m), "{}", m.status_line);
    let removals = pending.after_export(m);
    let after = support::write_snapshot(dir, &w);
    let seen = support::compare_listing(&w, &before, &after, None, &removals);
    assert!(seen.violations.is_empty(), "{:#?}", seen.violations);
}

/// The leftover `x_flow.dds` stays: the engine deletes nothing, and the JSON says it is not used.
#[test]
fn switching_replaces_the_json_both_ways() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), false);
    export_as_listed(&mut m, d.path());
    check(&m, X_N, false, Some(&x_flow_map()));
    pack(&mut m, X_FLOW, true);
    export_as_listed(&mut m, d.path());
    check(&m, X_N, true, Some(PACKED));
    assert!(
        out(&m, "textures/hair/x_flow.dds").is_file(),
        "the leftover"
    );
    pack(&mut m, X_FLOW, false);
    export_as_listed(&mut m, d.path());
    check(&m, X_N, false, Some(&x_flow_map()));
}

/// Without its flow the set is no Hair set any more: `wigs` is no hair folder and the shader was picked from the flow.
#[test]
fn a_removed_flow_clears_the_flag() {
    for packed in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        textures(&root.join("wigs"), "x", true);
        let mut m = open(d.path(), &root, &entries("wigs/", "x", packed));
        export(&mut m);
        let n = "textures/wigs/x_n.dds";
        let first = flow_map(r"textures\wigs\x_flow.dds");
        check(&m, n, packed, Some(if packed { PACKED } else { &first }));
        std::fs::remove_file(root.join("wigs/x_flow.png")).unwrap();
        m.replan();
        idle_long(&mut m);
        let v = set_views(&m);
        assert_ne!(v[0].shader.as_ref().unwrap().shader, Shader::Hair);
        export(&mut m);
        check(&m, n, false, Some(CLEARED));
    }
}

#[test]
fn another_shader_clears_the_flag() {
    for packed in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), packed);
        export(&mut m);
        let id = id_of(&m, "x");
        m.set_shader(&id, Some(Shader::Default.into()));
        idle_long(&mut m);
        // A helper that packs nowhere exports nothing: the flow is a texture of its own again.
        pack(&mut m, X_FLOW, false);
        export(&mut m);
        assert!(out(&m, "textures/hair/x_flow.dds").is_file());
        check(&m, X_N, false, Some(CLEARED));
    }
}

#[test]
fn a_change_to_vanilla_clears_the_flag() {
    for packed in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), packed);
        export(&mut m);
        m.set_target(Target::Vanilla);
        idle_long(&mut m);
        assert_eq!(m.target, Target::Vanilla);
        export(&mut m);
        check(&m, X_N, false, Some(CLEARED));
    }
}

#[test]
fn a_packed_normal_added_after_review_gets_its_json() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    support::colour(&root.join("hair/y.png"), 90);
    let toml = "[[rules]]\nmatch = { glob = \"**/*_n.png\" }\nsubtype = \"hair_normal_flow\"\noverrides = { format = \"rgba8\" }\n";
    let mut m = open(d.path(), &root, toml);
    assert!(lines(&m).is_empty(), "nothing at Review");
    m.before_export_worker = Some(|m| {
        let n = m.root.as_ref().unwrap().join("hair/y_n.png");
        let packed = image::Rgba([128u8, 128, 255, 128]);
        image::ImageBuffer::from_pixel(16, 16, packed)
            .save(n)
            .unwrap();
    });
    export(&mut m);
    check(&m, "textures/hair/y_n.dds", true, Some(PACKED));
}

/// Note SJ: a normal that another export records while this one runs, in a folder no check before the run saw. No JSON
/// goes through a link into the target mod; through a link that leads elsewhere it is written.
#[test]
fn a_normal_recorded_during_the_run_gets_no_json_through_a_link_into_the_target_mod() {
    for into_target in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), true);
        let target = d.path().join("mods/target");
        std::fs::create_dir_all(&target).unwrap();
        m.set_target_mod(Some(target.clone())).unwrap();
        m.save().unwrap();
        let (root, to) = (m.root.clone().unwrap(), m.export_root());
        drop(m);
        let mut m = crate::command_check::headless(&root, Some(&to));
        let behind = match into_target {
            true => target.join("other"),
            false => d.path().join("mods/sibling"),
        };
        std::fs::create_dir_all(&behind).unwrap();
        let linked = behind.clone();
        m.before_finishers = Some(Box::new(move |m| {
            let textures = out(m, "textures");
            let normal = std::fs::read(textures.join("hair/x_n.dds")).unwrap();
            std::fs::write(linked.join("x_n.dds"), normal).unwrap();
            crate::command_check::dir_link(&textures.join("other"), &linked);
            let manifest = textures.join("_sdc/manifest.jsonl");
            let mut lines = std::fs::read_to_string(&manifest).unwrap();
            let theirs = lines
                .lines()
                .find(|l| l.contains("hair/x_n.dds"))
                .unwrap_or_else(|| panic!("no record of the normal: {lines}"))
                .replace("hair/x_n.dds", "other/x_n.dds");
            lines.push_str(&theirs);
            lines.push('\n');
            std::fs::write(&manifest, lines).unwrap();
        }));
        export(&mut m);
        let json = std::fs::read_to_string(behind.join("x_n.json")).ok();
        match into_target {
            true => {
                assert_eq!(json, None, "written into the target mod: {}", notes(&m));
                let said = m.export.notes.iter().any(|n| {
                    n.contains("x_n.json") && n.contains("target mod") && n.contains("other")
                });
                assert!(said, "{}", notes(&m));
            }
            false => assert_eq!(json.as_deref(), Some(PACKED), "{}", notes(&m)),
        }
    }
}

/// The manifest append fails after the normal was replaced: what is on disk is no longer the recorded file.
#[test]
fn an_unrecorded_normal_changes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), true);
    export(&mut m);
    pack(&mut m, X_FLOW, false);
    let manifest = out(&m, "textures/_sdc/manifest.jsonl");
    let read_only = |path: &Path, on: bool| {
        let mut p = std::fs::metadata(path).unwrap().permissions();
        p.set_readonly(on);
        std::fs::set_permissions(path, p).unwrap();
    };
    let normal = m
        .item("hair/x_n.png")
        .and_then(|i| i.job.as_ref())
        .unwrap()
        .output
        .clone();
    let target = manifest.clone();
    let hook = engine::publish::on_after_publish(&normal, move || read_only(&target, true));
    export(&mut m);
    drop(hook);
    read_only(&manifest, false);
    assert!(
        m.export.summary.as_ref().unwrap().failed > 0,
        "guard: the append failed"
    );
    check(&m, X_N, false, Some(PACKED));
    let about = |n: &&String| n.contains("x_n.json");
    let said: Vec<_> = m.export.notes.iter().filter(about).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("left as it is"), "{said:?}");
}

/// The manifest is below the export folder for a project opened inside `textures`.
#[test]
fn a_nested_project_root_finds_the_record() {
    for packed in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures/hair");
        textures(&root, "x", true);
        let mut m = open(d.path(), &root, &entries("", "x", packed));
        export(&mut m);
        assert!(
            out(&m, "textures/hair/_sdc/manifest.jsonl").is_file(),
            "guard: not at the export folder"
        );
        let separate = x_flow_map();
        let want = if packed { PACKED } else { &separate };
        check(&m, X_N, packed, Some(want));
    }
}

/// Another set's texture fails, in both directions of the switch.
#[test]
fn a_failed_texture_elsewhere_changes_nothing() {
    for packed in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), !packed);
        export(&mut m);
        pack(&mut m, X_FLOW, packed);
        m.before_export_worker = Some(|m| {
            let bad = m.root.as_ref().unwrap().join("hair/bad.png");
            std::fs::write(bad, b"not an image").unwrap();
        });
        export(&mut m);
        let s = m.export.summary.as_ref().unwrap();
        assert!(s.failed > 0, "guard: {s:?}");
        let separate = x_flow_map();
        let want = if packed { PACKED } else { &separate };
        check(&m, X_N, packed, Some(want));
    }
}

/// The export is cancelled once the switched normal is on disk, with other textures still to come. The others are held
/// before they are converted, one on each thread of the engine's pool but one, until the cancel is given. The normal waits
/// for that and then runs alone: a free thread could help in its parallel work, take a held texture there and stop it.
#[test]
fn a_cancel_after_the_normal_still_writes_it() {
    // One for each thread of the pool, which has at most as many files in work: some are still to come.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    for packed in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        textures(&root.join("a"), "x", true);
        for i in 0..threads {
            support::colour(&root.join(format!("z/t{i}.png")), i as u8);
        }
        let mut m = open(d.path(), &root, &entries("a/", "x", !packed));
        export(&mut m);
        pack(&mut m, "a/x_flow.png", packed);
        m.set_reencode_all(true);
        idle_long(&mut m);
        let input = |key: &str| m.item(key).unwrap().input.clone();
        let normal = m.item("a/x_n.png").unwrap().job.as_ref().unwrap();
        let wait = |done: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(120);
            while !done() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let holding = Arc::new(AtomicUsize::new(0));
        let go = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let mut hooks = vec![];
        let mut others: Vec<String> = (0..threads).map(|i| format!("z/t{i}.png")).collect();
        others.push("a/x.png".into());
        // Packed, the flow is a source of the normal alone.
        others.extend((!packed).then(|| "a/x_flow.png".into()));
        for key in others {
            let (holding, go) = (holding.clone(), go.clone());
            // The source's hash is the conversion's first step, and the cancel is looked at right after it.
            hooks.push(engine::publish::on_hash(&input(&key), move || {
                // The last thread stays free for the normal.
                if holding.fetch_add(1, Ordering::SeqCst) + 1 < threads {
                    wait(&|| go.load(Ordering::SeqCst));
                }
            }));
        }
        hooks.push(engine::publish::on_hash(&normal.input, move || {
            wait(&|| holding.load(Ordering::SeqCst) + 1 >= threads);
        }));
        let gone = go.clone();
        hooks.push(engine::publish::on_after_publish(
            &normal.output,
            move || {
                let _ = tx.lock().unwrap().send(());
                wait(&|| gone.load(Ordering::SeqCst));
            },
        ));
        export_through(&mut m);
        rx.recv_timeout(Duration::from_secs(120))
            .expect("the normal is written");
        m.cancel_export();
        go.store(true, Ordering::SeqCst);
        idle_long(&mut m);
        drop(hooks);
        let s = m.export.summary.as_ref().unwrap();
        assert!(!s.cancelled.is_empty(), "guard: {s:?}");
        let separate = flow_map(r"textures\a\x_flow.dds");
        // The first export packed the flow, so its own file is there only if it was not among the cancelled ones.
        let flow = out(&m, "textures/a/x_flow.dds").is_file();
        let want = match packed {
            true => PACKED,
            false if flow => &separate,
            false => CLEARED,
        };
        check(&m, "textures/a/x_n.dds", packed, Some(want));
    }
}

/// The normal is blocked after the role is off, so the packed file and its JSON both stay.
#[test]
fn a_blocked_normal_keeps_its_old_pair() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), true);
    export(&mut m);
    pack(&mut m, X_FLOW, false);
    image::ImageBuffer::from_pixel(3, 3, image::Rgb([128u8, 128, 255]))
        .save(d.path().join("textures/hair/x_n.png"))
        .unwrap();
    m.replan();
    export(&mut m);
    let job = m.item("hair/x_n.png").unwrap().job.as_ref().unwrap();
    assert!(
        matches!(job.status, engine::policy::JobStatus::Blocked { .. }),
        "guard: {:?}",
        job.status
    );
    check(&m, X_N, true, Some(PACKED));
}

/// Note PV: the user config went bad after the plan, so the run refuses it. Catches a hair JSON made again from the last
/// export's manifest, as after a cancel (`a_cancel_after_the_normal_still_writes_it`).
#[test]
fn a_refused_configuration_writes_no_json() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), true);
    let user = d.path().join("user.toml");
    std::fs::write(&user, "").unwrap();
    m.user_config = Some(user.clone());
    m.replan();
    export(&mut m);
    let json = out(&m, X_N).with_extension("json");
    std::fs::remove_file(&json).unwrap();
    std::fs::write(&user, "target = \"vanila\"\n").unwrap();
    // The changed target stops the write before an export worker starts. The new plan reports it.
    export_through(&mut m);
    assert!(m.export.running.is_none());
    idle_long(&mut m);
    assert_eq!(m.plan_exit_code, Some(2));
    assert!(m.export_hold().is_some_and(|why| why.contains("vanila")));
    assert!(!json.exists(), "{}", notes(&m));
}

#[test]
fn a_missing_json_is_written_again() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), true);
    export(&mut m);
    std::fs::remove_file(out(&m, X_N).with_extension("json")).unwrap();
    export(&mut m);
    assert_eq!(m.export.summary.as_ref().unwrap().converted, 0, "guard");
    check(&m, X_N, true, Some(PACKED));
}

#[test]
fn hair_without_a_flow_and_no_record_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("hair"), "x", false);
    let mut m = open(d.path(), &root, &uncompressed("hair/", "x"));
    assert_eq!(
        set_views(&m)[0].shader.as_ref().unwrap().shader,
        Shader::Hair,
        "guard"
    );
    assert!(lines(&m).is_empty());
    export(&mut m);
    check(&m, X_N, false, None);
    assert!(!notes(&m).to_lowercase().contains("hair json"));
}

/// The user's Overwrite makes the normal Tessalith's, and the JSON comes with it.
#[test]
fn a_foreign_normal_writes_no_json() {
    for packed in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), packed);
        let n = out(&m, X_N);
        std::fs::create_dir_all(n.parent().unwrap()).unwrap();
        std::fs::write(&n, b"foreign").unwrap();
        export(&mut m);
        assert_eq!(std::fs::read(&n).unwrap(), b"foreign");
        assert_eq!(json_at(&m, X_N), None, "{}", notes(&m));
        let rows = &mut m.export.not_written;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].entry.path, n);
        rows[0].selected = true;
        m.overwrite_not_written().unwrap();
        idle_long(&mut m);
        let separate = x_flow_map();
        let want = if packed { PACKED } else { &separate };
        check(&m, X_N, packed, Some(want));
    }
}

#[test]
fn a_foreign_flow_is_not_named() {
    for recorded in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), false);
        if recorded {
            export(&mut m);
            check(&m, X_N, false, Some(&x_flow_map()));
        }
        let flow = out(&m, "textures/hair/x_flow.dds");
        std::fs::create_dir_all(flow.parent().unwrap()).unwrap();
        std::fs::write(&flow, b"foreign").unwrap();
        export(&mut m);
        assert_eq!(std::fs::read(&flow).unwrap(), b"foreign");
        check(&m, X_N, false, recorded.then_some(CLEARED));
    }
}

/// Overwrite is bound to the hash the row showed, and writes the text that matches the normal then.
#[test]
fn an_edited_json_is_kept_and_listed() {
    const EDITED: &str = "{ \"normal_flow\": true, \"strand_map\": \"mine\" }";
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), true);
    export(&mut m);
    let json = out(&m, X_N).with_extension("json");
    std::fs::write(&json, EDITED).unwrap();
    pack(&mut m, X_FLOW, false);
    let l = lines(&m);
    assert_eq!((l.len(), l[0].state), (1, DiskState::Edited), "{l:?}");
    export(&mut m);
    check(&m, X_N, false, Some(EDITED));
    let rows = &mut m.export.not_written;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].entry.path, json);
    rows[0].selected = true;
    // Edited again after the list showed it: the approval is for other bytes.
    std::fs::write(&json, "{}").unwrap();
    m.overwrite_not_written().unwrap();
    idle_long(&mut m);
    check(&m, X_N, false, Some("{}"));
    m.export.not_written[0].selected = true;
    m.overwrite_not_written().unwrap();
    idle_long(&mut m);
    check(&m, X_N, false, Some(&x_flow_map()));
    assert!(m.export.not_written.is_empty());
}

/// Two hair sets, the second using the first one's normal: one JSON, with the owner's flow. A normal the borrow hides is
/// still exported, so it keeps a JSON of its own.
#[test]
fn a_borrowed_normal_writes_one_json() {
    for own in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        for stem in ["a", "b"] {
            textures(&root.join("hair"), stem, true);
        }
        if !own {
            std::fs::remove_file(root.join("hair/b_n.png")).unwrap();
        }
        let toml = format!(
            "{}{}",
            entries("hair/", "a", false),
            entries("hair/", "b", false)
        );
        let mut m = open(d.path(), &root, &toml);
        let b = id_of(&m, "b");
        let a = id_of(&m, "a");
        m.edit_docs("Borrow", None, true, |_, s| {
            s.set_borrow(&b, 2, Some(&a));
        });
        idle_long(&mut m);
        let fill = &set_views(&m).into_iter().find(|v| v.id == b).unwrap().slots;
        let normal = &fill[&SlotKind::Normal];
        assert!(matches!(normal, SlotFill::Borrowed { .. }), "{normal:?}");
        let mut listed: Vec<PathBuf> = lines(&m).into_iter().map(|l| l.path).collect();
        listed.sort();
        let stems: &[&str] = if own { &["a", "b"] } else { &["a"] };
        let json = |s: &&str| out(&m, &format!("textures/hair/{s}_n.json"));
        assert_eq!(listed, stems.iter().map(json).collect::<Vec<_>>());
        export(&mut m);
        let written = format!("Hair JSON written: {} file", stems.len());
        assert!(notes(&m).contains(&written), "{}", notes(&m));
        let a = flow_map(r"textures\hair\a_flow.dds");
        check(&m, "textures/hair/a_n.dds", false, Some(&a));
        let hidden = "textures/hair/b_n.dds";
        assert_eq!(out(&m, hidden).exists(), own, "{}", notes(&m));
        if own {
            let b = flow_map(r"textures\hair\b_flow.dds");
            check(&m, hidden, false, Some(&b));
        } else {
            assert_eq!(json_at(&m, hidden), None);
        }
    }
}

#[test]
fn a_hand_typed_packed_normal_gets_its_json() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let packed = image::Rgba([128u8, 128, 255, 128]);
    // A set of another shader, and a hair set with a separate flow too.
    for (folder, flow) in [("misc", false), ("hair", true)] {
        textures(&root.join(folder), "x", flow);
        image::ImageBuffer::from_pixel(16, 16, packed)
            .save(root.join(folder).join("x_n.png"))
            .unwrap();
    }
    let typed = "subtype = \"hair_normal_flow\"\n";
    let toml = format!(
        "{}{typed}{}{typed}",
        uncompressed("misc/", "x"),
        uncompressed("hair/", "x")
    );
    let mut m = open(d.path(), &root, &toml);
    let misc = id_of(&m, "misc/x");
    m.set_shader(&misc, Some(Shader::Default.into()));
    export(&mut m);
    assert!(out(&m, "textures/hair/x_flow.dds").is_file());
    for n in ["textures/misc/x_n.dds", X_N] {
        check(&m, n, true, Some(PACKED));
    }
}

#[test]
fn the_flow_path_is_a_game_path() {
    // Opened above, at and inside `textures`.
    for (root, folder) in [
        ("", "textures/hair/"),
        ("textures", "hair/"),
        ("textures/hair", ""),
    ] {
        let d = tempfile::tempdir().unwrap();
        textures(&d.path().join("textures/hair"), "x", true);
        let root = d.path().join(root);
        let mut m = open(d.path(), &root, &entries(folder, "x", false));
        export(&mut m);
        check(&m, X_N, false, Some(&x_flow_map()));
    }
    // No `textures` anywhere: PGPatcher takes a path relative to that folder too.
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("src");
    textures(&root.join("hair"), "x", true);
    let mut m = open(d.path(), &root, &entries("hair/", "x", false));
    let listed = lines(&m).len();
    export(&mut m);
    check(
        &m,
        "hair/x_n.dds",
        false,
        Some(&flow_map(r"hair\x_flow.dds")),
    );
    assert_eq!(listed, 1);
    // Read as another name, in another folder.
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), false);
    let id = id_of(&m, "x");
    m.set_input_name(&id, "textures/hair/long/New").unwrap();
    export(&mut m);
    let want = flow_map(r"textures\hair\long\new_flow.dds");
    check(&m, "textures/hair/long/New_n.dds", false, Some(&want));
    // Written under another name.
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), false);
    let id = id_of(&m, "x");
    support::seed_output_name(&mut m, &id, "other");
    export(&mut m);
    let n = "textures/hair/other_n.dds";
    let flow = m.item(X_FLOW).unwrap().job.as_ref().unwrap();
    let rel = flow.output.strip_prefix(m.output_root()).unwrap();
    let rel: Vec<_> = rel.iter().map(|c| c.to_str().unwrap()).collect();
    assert_ne!(rel, ["textures", "hair", "x_flow.dds"], "guard: renamed");
    check(&m, n, false, Some(&flow_map(&rel.join("\\"))));
}

/// A hair set whose flow map PGPatcher cannot name.
pub(crate) fn refused_flow(dir: &Path) -> AppModel {
    let root = dir.join("textures");
    textures(&root.join("hår"), "x", true);
    open(dir, &root, &entries("hår/", "x", false))
}

#[test]
fn a_non_ascii_flow_path_is_not_named() {
    const N: &str = "textures/hår/x_n.dds";
    let d = tempfile::tempdir().unwrap();
    let mut m = refused_flow(d.path());
    assert!(lines(&m).is_empty(), "Review promises no file");
    let refused = [Omission::failure(
        FileKind::Hair,
        "hår/x",
        "x_n.json: its flow map cannot be named: textures/hår/x_flow.dds is not a relative ASCII .dds path",
    )];
    // After any end, as the JSON itself.
    m.before_export_worker = Some(|m| m.export.running.as_ref().unwrap().cancel());
    export(&mut m);
    assert_eq!(
        (&m.export.omissions[..], m.export.files.len()),
        (&refused[..], 0)
    );
    export(&mut m);
    check(&m, N, false, None);
    assert_eq!(
        (&m.export.omissions[..], m.export.files.len()),
        (&refused[..], 0)
    );
    let said = |m: &AppModel| {
        let named = |n: &&String| n.contains("x_flow.dds") && n.contains("not named");
        m.export.notes.iter().filter(named).count()
    };
    assert_eq!(said(&m), 1, "{}", notes(&m));
    let flow = "hår/x_flow.png";
    let written = |m: &AppModel| {
        assert_eq!(m.export.omissions, []);
        m.export.files.iter().map(|f| f.state).collect::<Vec<_>>()
    };
    pack(&mut m, flow, true);
    export(&mut m);
    check(&m, N, true, Some(PACKED));
    assert_eq!(written(&m), [FileState::Created]);
    pack(&mut m, flow, false);
    export(&mut m);
    check(&m, N, false, Some(CLEARED));
    assert_eq!(written(&m), [FileState::Replaced]);
    assert_eq!(said(&m), 1, "{}", notes(&m));
}

/// A run whose plan has no JSON for the normal still finds it packed on disk. Catches the refusal told beside the file.
#[test]
fn a_packed_normal_with_a_refused_flow_has_one_outcome() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("hår"), "x", true);
    let mut m = open(d.path(), &root, &entries("hår/", "x", true));
    export(&mut m);
    let n = out(&m, "textures/hår/x_n.dds");
    std::fs::remove_file(n.with_extension("json")).unwrap();
    // Another project with the same folders: no JSON is recorded, and its cancelled run leaves the packed normal.
    let two = d.path().join("two");
    let root = two.join("textures");
    textures(&root.join("hår"), "x", true);
    std::fs::write(root.join("sdc.toml"), entries("hår/", "x", false)).unwrap();
    let mut m = opened_as_the_app(root, d.path().join("export"));
    let listed = lines(&m);
    assert_eq!(listed.len(), 1, "{listed:?}");
    m.before_export_worker = Some(|m| m.export.running.as_ref().unwrap().cancel());
    export(&mut m);
    check(&m, "textures/hår/x_n.dds", true, Some(PACKED));
    assert_eq!(m.export.files.len(), 1, "{:?}", m.export.files);
    assert_eq!(m.export.omissions, []);
}

/// `ids` in a group that no export takes.
fn exclude(m: &mut AppModel, ids: &[String]) {
    m.move_to_group(ids, GroupTarget::New("Out".into()))
        .unwrap();
    m.set_group_excluded("Out", true).unwrap();
}

fn left_out(id: &str) -> Omission {
    Omission {
        failure: false,
        ..Omission::failure(FileKind::Hair, id, "left out of this export")
    }
}

/// Two normals, one set. Catches an omission per JSON.
#[test]
fn an_excluded_set_of_two_normals_is_left_out_once() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, id) = two_normals(d.path());
    exclude(&mut m, std::slice::from_ref(&id));
    export(&mut m);
    assert_eq!(m.export.omissions, [left_out(&id)]);
}

/// The set is no Hair set any more, so only the record of its JSON makes a row. Catches a row that names no set.
#[test]
fn a_recorded_json_belongs_to_the_set_of_its_normal() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("wigs"), "x", true);
    support::colour(&root.join("wigs/other.png"), 90);
    let mut m = open(d.path(), &root, &entries("wigs/", "x", false));
    export(&mut m);
    std::fs::remove_file(root.join("wigs/x_flow.png")).unwrap();
    m.replan();
    idle_long(&mut m);
    let id = id_of(&m, "wigs/x");
    let other = key_of(&m, "wigs/other");
    m.export_sets([other].into(), "other".into());
    idle_long(&mut m);
    if m.review.is_some() {
        m.export_from_review();
        idle_long(&mut m);
    }
    assert_eq!(m.export.omissions, [left_out(&id)], "{}", notes(&m));
    assert_eq!(m.export.files, []);
    m.close_review();
    export(&mut m);
    check(&m, "textures/wigs/x_n.dds", false, Some(CLEARED));
    let sets: Vec<_> = m.export.files.iter().map(|f| f.set.clone()).collect();
    assert_eq!(sets, [Some(id)]);
}

fn key_of(m: &AppModel, id: &str) -> String {
    let views = set_views(m);
    views
        .iter()
        .find(|v| v.id.ends_with(id))
        .unwrap()
        .key
        .clone()
}

/// The set of a recorded JSON is asked for by an export only: it visits every set.
#[test]
fn review_does_not_look_for_the_set_of_a_recorded_json() {
    use sdc_gui::model::{hot_calls, Hot};
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("wigs"), "x", true);
    let mut m = open(d.path(), &root, &entries("wigs/", "x", false));
    export(&mut m);
    std::fs::remove_file(root.join("wigs/x_flow.png")).unwrap();
    m.replan();
    idle_long(&mut m);
    let before = hot_calls(Hot::HairOwnerVisits);
    assert_eq!(lines(&m).len(), 1, "guard: the recorded JSON");
    assert_eq!(hot_calls(Hot::HairOwnerVisits) - before, 0);
    export(&mut m);
    assert!(hot_calls(Hot::HairOwnerVisits) > before);
    assert_eq!(m.export.files[0].set.as_deref(), Some("wigs/x"));
}

/// Both sets are packed on disk and their JSON was deleted: a run of `a` alone, and one with `b`'s group left out, write
/// `a`'s again and not `b`'s, though the manifest and the hash record name both.
#[test]
fn a_scoped_export_leaves_other_sets_alone() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for stem in ["a", "b"] {
        textures(&root.join("hair"), stem, true);
    }
    let toml = format!(
        "{}{}",
        entries("hair/", "a", true),
        entries("hair/", "b", true)
    );
    let mut m = open(d.path(), &root, &toml);
    export(&mut m);
    let (a, b) = ("textures/hair/a_n.dds", "textures/hair/b_n.dds");
    let gone = |m: &AppModel| {
        for n in [a, b] {
            let _ = std::fs::remove_file(out(m, n).with_extension("json"));
        }
    };
    gone(&m);
    let views = set_views(&m);
    let key = |end: &str| {
        let v = views.iter().find(|v| v.id.ends_with(end)).unwrap();
        v.key.clone()
    };
    m.export_sets([key("a")].into(), "Export set a".into());
    idle_long(&mut m);
    if m.review.is_some() {
        m.export_from_review();
        idle_long(&mut m);
    }
    check(&m, a, true, Some(PACKED));
    check(&m, b, true, None);
    gone(&m);
    let id = id_of(&m, "b");
    let group = sdc_gui::model::set_groups::GroupTarget::New("Out".into());
    m.move_to_group(&[id], group).unwrap();
    m.set_group_excluded("Out", true).unwrap();
    export(&mut m);
    check(&m, a, true, Some(PACKED));
    check(&m, b, true, None);
    m.set_group_excluded("Out", false).unwrap();
    export(&mut m);
    check(&m, b, true, Some(PACKED));
}

/// A run that leaves sets out keeps the flow map named beside a normal no texture writes any more, and still corrects a
/// "packed" JSON; a whole run clears both.
#[test]
fn a_partial_export_clears_only_a_wrong_flag_of_a_gone_texture() {
    for wrong in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), wrong);
        let hair = d.path().join("textures/hair");
        textures(&hair, "keep", false);
        m.replan();
        export(&mut m);
        let separate = x_flow_map();
        let mut before = &*separate;
        if wrong {
            // The JSON was edited while the normal became an ordinary one, and is put back: recorded, and wrong.
            let json = out(&m, X_N).with_extension("json");
            std::fs::write(&json, "{}").unwrap();
            pack(&mut m, X_FLOW, false);
            export(&mut m);
            std::fs::write(&json, PACKED).unwrap();
            before = PACKED;
        }
        check(&m, X_N, false, Some(before));
        remove_x(&mut m, &hair, &["x.png", "x_n.png", "x_flow.png"]);
        scope_to(&mut m, "keep");
        // A JSON the run keeps is not due: Review doesn't list it, and it has no outcome.
        assert_eq!(lines(&m).len(), usize::from(wrong));
        m.export_from_review();
        idle_long(&mut m);
        assert!(m.export.summary.is_some());
        check(&m, X_N, false, Some(if wrong { CLEARED } else { before }));
        let states = |m: &AppModel| -> Vec<_> {
            assert_eq!(m.export.omissions, []);
            m.export.files.iter().map(|f| f.state).collect()
        };
        let replaced = [FileState::Replaced];
        assert_eq!(states(&m), if wrong { &replaced[..] } else { &[] });
        export(&mut m);
        check(&m, X_N, false, Some(CLEARED));
        let written = if wrong {
            FileState::Current
        } else {
            FileState::Replaced
        };
        assert_eq!(states(&m), [written]);
        // Only a whole export is to write it, and without the normal it can't.
        std::fs::remove_file(out(&m, X_N)).unwrap();
        assert_eq!(lines(&m).len(), 1);
        export(&mut m);
        assert_eq!(states(&m), [FileState::Failed]);
        assert_eq!(json_at(&m, X_N).as_deref(), Some(CLEARED));
        scope_to(&mut m, "keep");
        assert_eq!(lines(&m), []);
        m.export_from_review();
        idle_long(&mut m);
        assert_eq!(states(&m), []);
    }
}

/// The same for a normal that became a model-space one, whose JSON is cleared already: a run of another set keeps it as it
/// is. One put back to "packed" is wrong and corrected.
#[test]
fn a_partial_export_leaves_a_cleared_model_space_json_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), true);
    let hair = d.path().join("textures/hair");
    textures(&hair, "keep", false);
    m.replan();
    export(&mut m);
    let json = out(&m, X_N).with_extension("json");
    pack(&mut m, X_FLOW, false);
    m.set_field("hair/x_n.png", "subtype", serde_json::json!("msn"));
    // Kept as edited, so the record still says packed.
    std::fs::write(&json, "{}").unwrap();
    export(&mut m);
    std::fs::write(&json, PACKED).unwrap();
    remove_x(&mut m, &hair, &["x.png", "x_n.png", "x_flow.png"]);
    for (listed, states) in [(1, vec![FileState::Replaced]), (0, vec![])] {
        scope_to(&mut m, "keep");
        assert_eq!(lines(&m).len(), listed);
        m.export_from_review();
        idle_long(&mut m);
        check(&m, X_N, false, Some(CLEARED));
        let got: Vec<_> = m.export.files.iter().map(|f| f.state).collect();
        assert_eq!(got, states);
    }
}

#[test]
fn an_also_export_writes_it_only_in_the_main_folder() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("hair"), "x", true);
    let arm = root.join("pbr/arm");
    support::colour(&arm.join("steel.png"), 200);
    support::flat(&arm.join("steel_n.png"));
    support::colour(&arm.join("steel_rmaos.png"), 30);
    let mut m = open(d.path(), &root, &entries("hair/", "x", true));
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    export(&mut m);
    let [main, vanilla, _] = m.also_folders();
    assert_eq!(m.output_root(), main);
    check(&m, X_N, true, Some(PACKED));
    assert!(vanilla.join("textures/arm/steel.dds").is_file(), "guard");
    let strays: Vec<_> = walkdir::WalkDir::new(d.path().join("export"))
        .into_iter()
        .map(|e| e.unwrap().into_path())
        .filter(|p| p.file_name().unwrap() == "x_n.json" && !p.starts_with(&main))
        .collect();
    assert!(strays.is_empty(), "{strays:?}");
    // The walk of the folders names files the export did not write.
    let named = |n: &&String| n.contains("x_n.json");
    assert_eq!(m.export.notes.iter().find(named), None);
}

#[test]
fn vanilla_and_non_hair_sets_write_none() {
    for vanilla in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), false);
        if vanilla {
            m.set_target(Target::Vanilla);
        } else {
            let id = id_of(&m, "x");
            m.set_shader(&id, Some(Shader::Default.into()));
        }
        idle_long(&mut m);
        assert!(lines(&m).is_empty());
        export(&mut m);
        assert_eq!(
            out(&m, "textures/hair/x_flow.dds").is_file(),
            !vanilla,
            "{vanilla} {}",
            notes(&m)
        );
        check(&m, X_N, false, None);
    }
}

/// The file under the old name stays on disk, packed, and so does its JSON; the new name gets a pair of its own.
#[test]
fn a_renamed_output_leaves_the_old_pair_matching() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), true);
    export(&mut m);
    let id = id_of(&m, "x");
    support::seed_output_name(&mut m, &id, "other");
    pack(&mut m, X_FLOW, false);
    export(&mut m);
    check(&m, X_N, true, Some(PACKED));
    let new = "textures/hair/other_n.dds";
    assert!(!holds_flow(&m, new));
    let flow = &m.item(X_FLOW).unwrap().job.as_ref().unwrap().output;
    let flow = flow.file_name().unwrap().to_str().unwrap();
    let want = flow_map(&format!(r"textures\hair\{flow}"));
    assert_eq!(json_at(&m, new), Some(want), "a JSON of its own");
}

/// A model-space normal holds no flow and has no blue to spare, so its JSON would name nothing PGPatcher can use.
#[test]
fn a_model_space_normal_writes_none() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("hair"), "x", true);
    let toml = format!("{}subtype = \"msn\"\n", entries("hair/", "x", false));
    let mut m = open(d.path(), &root, &toml);
    let job = m.item("hair/x_n.png").unwrap().job.as_ref().unwrap();
    assert_eq!(job.profile.subtype, Subtype::Msn, "guard");
    assert!(lines(&m).is_empty());
    export(&mut m);
    assert!(out(&m, "textures/hair/x_flow.dds").is_file(), "guard");
    check(&m, X_N, false, None);
}

/// The normal became a model-space one on disk: a JSON recorded for the old layout is wrong whatever it says, and Review
/// lists it.
#[test]
fn a_retype_to_model_space_clears_a_recorded_json() {
    for packed in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), packed);
        export(&mut m);
        let separate = x_flow_map();
        let first = if packed { PACKED } else { &separate };
        check(&m, X_N, packed, Some(first));
        // While the flow is packed, the pack decides the type.
        pack(&mut m, X_FLOW, false);
        m.set_field("hair/x_n.png", "subtype", serde_json::json!("msn"));
        idle_long(&mut m);
        let job = m.item("hair/x_n.png").unwrap().job.as_ref().unwrap();
        assert_eq!(job.profile.subtype, Subtype::Msn, "guard");
        let listed: Vec<_> = lines(&m).into_iter().map(|l| l.state).collect();
        export(&mut m);
        check(&m, X_N, false, Some(CLEARED));
        assert_eq!(listed, [DiskState::Ours]);
    }
}

/// Give `x_n.png` the sub-type `st` and a size that blocks it, so the file on disk keeps its old type.
fn retype_and_block(m: &mut AppModel, dir: &Path, st: &str) {
    m.set_field("hair/x_n.png", "subtype", serde_json::json!(st));
    image::ImageBuffer::from_pixel(3, 3, image::Rgb([128u8, 128, 255]))
        .save(dir.join("textures/hair/x_n.png"))
        .unwrap();
    m.replan();
    idle_long(m);
    let job = m.item("hair/x_n.png").unwrap().job.as_ref().unwrap();
    let blocked = matches!(job.status, engine::policy::JobStatus::Blocked { .. });
    assert!(blocked, "guard: {:?}", job.status);
    assert_eq!(job.profile.subtype.id(), st, "guard");
}

/// The type on disk decides, not the planned one: a model-space normal gets no flow map, an ordinary one keeps its own.
#[test]
fn a_blocked_msn_gets_no_flow_map() {
    blocked_retype("msn", "normal");
}

#[test]
fn a_normal_whose_retype_to_msn_is_blocked_keeps_its_flow_map() {
    blocked_retype("normal", "msn");
}

fn blocked_retype(first: &str, then: &str) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("hair"), "x", true);
    let toml = format!("{}subtype = \"{first}\"\n", entries("hair/", "x", false));
    let mut m = open(d.path(), &root, &toml);
    export(&mut m);
    let separate = x_flow_map();
    let want = (first == "normal").then_some(&*separate);
    check(&m, X_N, false, want);
    retype_and_block(&mut m, d.path(), then);
    export(&mut m);
    check(&m, X_N, false, want);
}

/// `x_m` was a hair normal and is now a complex material with a JSON of its own at the same path.
#[test]
fn another_json_kinds_file_is_left_to_it() {
    retype_to_complex(false);
}

/// The blocked `x_m.dds` stays packed on disk, but the plan gives its JSON to the complex material.
#[test]
fn a_blocked_retype_leaves_the_json_to_the_other_kind() {
    retype_to_complex(true);
}

fn retype_to_complex(blocked: bool) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    support::colour(&root.join("misc/x.png"), 90);
    let packed = image::Rgba([128u8, 128, 255, 128]);
    image::ImageBuffer::from_pixel(64, 64, packed)
        .save(root.join("misc/x_m.png"))
        .unwrap();
    let toml = "[files.\"misc/x_m.png\"]\nsubtype = \"hair_normal_flow\"\n";
    let mut m = open(d.path(), &root, toml);
    export(&mut m);
    let json = out(&m, "textures/misc/x_m.json");
    assert_eq!(std::fs::read_to_string(&json).unwrap(), PACKED);
    std::fs::remove_file(&json).unwrap();
    if blocked {
        image::ImageBuffer::from_pixel(2, 2, packed)
            .save(root.join("misc/x_m.png"))
            .unwrap();
        m.replan();
        idle_long(&mut m);
    }
    m.set_field(
        "misc/x_m.png",
        "subtype",
        serde_json::json!("complex_material"),
    );
    idle_long(&mut m);
    let id = id_of(&m, "misc/x");
    m.set_cm_value(&id, "glossiness", Some(serde_json::json!(80.0)));
    m.set_cm_export(&id, true);
    idle_long(&mut m);
    let job = m.item("misc/x_m.png").unwrap().job.as_ref().unwrap();
    let is_blocked = matches!(job.status, engine::policy::JobStatus::Blocked { .. });
    assert_eq!(is_blocked, blocked, "guard: {:?}", job.status);
    let mut listed = vec![];
    for _ in 0..2 {
        listed.extend(lines(&m));
        export(&mut m);
        let text = std::fs::read_to_string(&json).unwrap();
        assert!(text.contains("glossiness"), "{text}");
        assert!(m.export.not_written.is_empty(), "{}", notes(&m));
        assert!(!notes(&m).contains("hair JSON"), "{}", notes(&m));
    }
    assert!(listed.is_empty(), "{listed:?}");
    // The set lacks its complex material JSON only, for the hair record is of a file that is another kind's now.
    exclude(&mut m, &[id]);
    export(&mut m);
    let kinds: Vec<_> = m.export.omissions.iter().map(|o| o.kind).collect();
    assert_eq!(kinds, [FileKind::ComplexMaterial]);
    // It stays so once the texture is gone. The blocked one is still packed on disk.
    m.set_group_excluded("Out", false).unwrap();
    remove_x(&mut m, &root.join("misc"), &["x_m.png"]);
    export(&mut m);
    let hair = m.export.files.iter().filter(|f| f.kind == FileKind::Hair);
    let failed = hair.filter(|f| f.state == FileState::Failed).count();
    assert_eq!(failed, 0, "{:?}", m.export.files);

    if !blocked {
        let dds = json.with_extension("dds");
        let kept = std::fs::read(&json).unwrap();
        std::fs::write(&dds, b"another program's").unwrap();
        let listed = lines(&m);
        export(&mut m);
        let hair: Vec<_> = m
            .export
            .files
            .iter()
            .filter(|f| f.kind == FileKind::Hair)
            .collect();
        assert_eq!(hair.len(), 1, "{:?}", m.export.files);
        assert_eq!(hair[0].state, FileState::Failed);
        assert_eq!(hair[0].path, json);
        assert_eq!(std::fs::read(&json).unwrap(), kept);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0].path, json);
    }
}

#[test]
fn the_record_survives_restart_and_undo() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), true);
    let id = id_of(&m, "x");
    m.set_shader(&id, Some(Shader::Hair.into()));
    export(&mut m);
    m.undo();
    idle_long(&mut m);
    m.save().unwrap();
    let toml = std::fs::read_to_string(m.sets_doc.as_ref().unwrap().path()).unwrap();
    assert!(toml.contains("hair_json_sha256"), "{toml}");
    let before = m.sets_doc.as_ref().unwrap().hair_shas();
    assert_eq!(before.len(), 1);
    let root = m.root.clone().unwrap();
    drop(m);
    // From the sidecar, and from the document's own copy when the sidecar is gone.
    for keep_sidecar in [true, false] {
        let side = sdc_gui::sets_doc::SetsDoc::open(&root).sidecar_path();
        if !keep_sidecar {
            std::fs::remove_file(side).unwrap();
        }
        let mut m = opened_as_the_app(root.clone(), d.path().join("export"));
        assert_eq!(m.sets_doc.as_ref().unwrap().hair_shas(), before);
        assert_eq!(lines(&m)[0].state, DiskState::Ours);
        let packed = !holds_flow(&m, X_N);
        pack(&mut m, X_FLOW, packed);
        export(&mut m);
        let separate = x_flow_map();
        let want = if packed { PACKED } else { &separate };
        check(&m, X_N, packed, Some(want));
        // Back to the first text, so both passes start alike.
        pack(&mut m, X_FLOW, !packed);
        export(&mut m);
    }
}

#[test]
fn review_lists_the_hair_json() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), true);
    let json: PathBuf = out(&m, X_N).with_extension("json");
    for state in [DiskState::New, DiskState::Ours] {
        let l = lines(&m);
        assert_eq!(l.len(), 1, "{l:?}");
        assert_eq!((&l[0].path, l[0].state), (&json, state));
        // Whether it changes is the run's to decide.
        let w = m.review_writes();
        let listed = w.outputs.iter().find(|o| o.path == json);
        assert!(listed.is_some_and(|o| o.marked), "{:?}", w.outputs);
        export(&mut m);
    }
}

/// The cached plan follows the partial plan on its own, then the full plan.
#[test]
fn the_plan_follows_either_plan_alone() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("hair"), "x", false);
    for partial_first in [true, false] {
        let mut m = open(d.path(), &root, &uncompressed("hair/", "x"));
        assert!(lines(&m).is_empty());
        let (partial, full) = support::held_edit(&mut m, |m| {
            m.set_field(
                "hair/x_n.png",
                "subtype",
                serde_json::json!("hair_normal_flow"),
            )
        });
        m.hold_plan_results = false;
        let (first, rest) = match partial_first {
            true => (partial, Some(full)),
            false => (full, None),
        };
        m.handle_held(first);
        let landed = m.item("hair/x_n.png").unwrap().job.as_ref().unwrap();
        assert_eq!(landed.profile.subtype, Subtype::HairNormalFlow, "guard");
        assert_eq!(lines(&m).len(), 1, "partial first: {partial_first}");
        if let Some(rest) = rest {
            m.handle_held(rest);
        }
        idle_long(&mut m);
        assert_eq!(lines(&m).len(), 1, "settled");
    }
}

/// A hand-edited record that names the DDS itself, or a path with `..`, writes nothing and gets no line in Review.
#[test]
fn a_record_that_names_no_json_touches_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), false);
    textures(&d.path().join("textures/misc"), "z", false);
    m.replan();
    export(&mut m);
    // A JSON no row names, beside a normal of the project, reached only through `..`.
    let other = out(&m, "textures/misc/z_n.json");
    std::fs::write(&other, "{}").unwrap();
    let normal = out(&m, X_N);
    let bytes = std::fs::read(&normal).unwrap();
    let key = |rel: &str| out(&m, rel).to_string_lossy().replace('\\', "/");
    let sha = engine::publish::sha256_hex(&bytes);
    let mut shas = m.sets_doc.as_ref().unwrap().hair_shas();
    shas.insert(key(X_N), sha);
    let theirs = engine::publish::sha256_hex(b"{}");
    shas.insert(key("textures/hair/../misc/z_n.json"), theirs);
    let touched = shas.keys().cloned().collect();
    let doc = m.sets_doc.as_mut().unwrap();
    doc.record_table(HashTable::Hair, &shas, &touched).unwrap();
    m.replan();
    idle_long(&mut m);
    let listed: Vec<PathBuf> = lines(&m).into_iter().map(|l| l.path).collect();
    let unchanged = |m: &AppModel| {
        assert!(
            std::fs::read(out(m, X_N)).unwrap() == bytes,
            "the DDS changed"
        );
        assert!(
            m.export.not_written.is_empty(),
            "{:?}",
            m.export.not_written
        );
    };
    export(&mut m);
    unchanged(&m);
    check(&m, X_N, false, Some(&x_flow_map()));
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "{}");
    assert_eq!(listed, [normal.with_extension("json")]);
}

/// Remove the textures `files` of `folder` and plan again.
fn remove_x(m: &mut AppModel, folder: &Path, files: &[&str]) {
    for f in files {
        std::fs::remove_file(folder.join(f)).unwrap();
    }
    m.replan();
    idle_long(m);
}

#[cfg(windows)]
fn overwrite_all(m: &mut AppModel) {
    let rows = &mut m.export.not_written;
    assert!(!rows.is_empty(), "guard: something to overwrite");
    rows.iter_mut().for_each(|r| r.selected = true);
    m.overwrite_not_written().unwrap();
    idle_long(m);
}

/// Rename Inputs: `wigs/x.png` and `wigs/x_n.png` are read as `X.png` and `X_n.png`.
#[cfg(windows)]
fn upper_case(m: &mut AppModel) {
    use sdc_gui::model::rename::{Case, RenameMode};
    m.click_item("wigs/x.png", false, false);
    m.click_item("wigs/x_n.png", true, false);
    m.open_rename(RenameMode::Inputs);
    let Some(sdc_gui::model::Dialog::Rename(dialog)) = m.dialog.as_mut() else {
        panic!("guard: the Rename dialog");
    };
    dialog.recipe.case = Case::Upper;
    assert!(m.apply_rename(), "guard: renamed");
    idle_long(m);
}

/// The renamed set is outside the run and its JSON was deleted: the record under the old spelling does not bring it back.
#[cfg(windows)]
#[test]
fn a_scoped_export_leaves_a_renamed_set_alone() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let wigs = root.join("wigs");
    textures(&wigs, "x", true);
    textures(&wigs, "keep", false);
    let mut m = open(d.path(), &root, &entries("wigs/", "x", true));
    export(&mut m);
    let n = "textures/wigs/x_n.dds";
    check(&m, n, true, Some(PACKED));
    std::fs::remove_file(out(&m, n).with_extension("json")).unwrap();
    remove_x(&mut m, &wigs, &["x_flow.png"]);
    upper_case(&mut m);
    scope_to(&mut m, "keep");
    let listed = lines(&m);
    m.export_from_review();
    idle_long(&mut m);
    check(&m, n, true, None);
    assert!(listed.is_empty(), "{listed:?}");
}

/// The output's name changes only in case and the flow goes: the manifest knows the new spelling, the hash record the old
/// one. One JSON and one record are left, both under the new name.
#[cfg(windows)]
#[test]
fn a_case_only_rename_clears_the_flag() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("wigs"), "x", true);
    let mut m = open(d.path(), &root, &entries("wigs/", "x", true));
    export(&mut m);
    check(&m, "textures/wigs/x_n.dds", true, Some(PACKED));
    remove_x(&mut m, &root.join("wigs"), &["x_flow.png"]);
    upper_case(&mut m);
    export(&mut m);
    // The old file has a record under the old spelling only, so the engine asks first.
    if !m.export.not_written.is_empty() {
        overwrite_all(&mut m);
    }
    let n = "textures/wigs/X_n.dds";
    let written = &m.item("wigs/x_n.png").unwrap().job.as_ref().unwrap().output;
    assert_eq!(written, &out(&m, n), "guard: the new spelling");
    check(&m, n, false, Some(CLEARED));
    let names: Vec<String> = std::fs::read_dir(out(&m, "textures/wigs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".json"))
        .collect();
    assert_eq!(names, ["X_n.json"]);
    let shas = m.sets_doc.as_ref().unwrap().hair_shas();
    let keys: Vec<&String> = shas.keys().collect();
    assert_eq!(keys.len(), 1, "{keys:?}");
    assert!(keys[0].ends_with("wigs/X_n.json"), "{keys:?}");
}

/// Two projects export one normal to one folder: `X_n.dds` as a packed one, then `x_n.dds` as an ordinary one with the same
/// bytes. The manifest keeps both spellings. Catches the old one read as a packed normal found after Review.
#[cfg(windows)]
#[test]
fn an_older_spelling_of_an_ordinary_normal_gets_no_json() {
    let d = tempfile::tempdir().unwrap();
    let project = |folder: &str, name: &str, st: &str, red: u8| {
        let root = d.path().join(folder).join("textures");
        std::fs::create_dir_all(root.join("misc")).unwrap();
        image::ImageBuffer::from_pixel(64, 64, image::Rgba([red, 128, 255, 128]))
            .save(root.join(format!("misc/{name}.png")))
            .unwrap();
        let toml = format!(
            "[files.\"misc/{name}.png\"]\nsubtype = \"{st}\"\nformat = \"rgba8\"\nalpha.policy = \"data\"\nmips.levels = \"none\"\n"
        );
        open(d.path(), &root, &toml)
    };
    let mut m = project("one", "X_n", "hair_normal_flow", 128);
    export(&mut m);
    let n = "textures/misc/x_n.dds";
    check(&m, n, true, Some(PACKED));
    // Deleted by hand; the manifest keeps its record.
    for gone in ["X_n.json", "X_n.dds"] {
        std::fs::remove_file(out(&m, "textures/misc").join(gone)).unwrap();
    }
    let mut m = project("two", "x_n", "normal", 128);
    export(&mut m);
    let read = engine::manifest::Manifest::at(&out(&m, "textures")).read();
    let e = read.unwrap();
    let (old, new) = (&e["misc/X_n.dds"], &e["misc/x_n.dds"]);
    let types = [old, new].map(|e| e.subtype());
    assert_eq!(
        types,
        [Some(Subtype::HairNormalFlow), Some(Subtype::Normal)],
        "guard"
    );
    assert!(old.output_sha256.is_some(), "guard");
    assert_eq!(
        old.output_sha256, new.output_sha256,
        "guard: the same bytes"
    );
    assert_eq!(json_at(&m, n), None, "{}", notes(&m));

    // A different packed file now occupies the old name. Only the manifest tells the next project about it.
    std::fs::remove_file(out(&m, n)).unwrap();
    let mut m = project("three", "X_n", "hair_normal_flow", 172);
    export(&mut m);
    std::fs::remove_file(out(&m, n).with_extension("json")).unwrap();
    let mut m = project("four", "other", "normal", 128);
    let e = engine::manifest::Manifest::at(&out(&m, "textures"))
        .read()
        .unwrap();
    assert_ne!(
        e["misc/X_n.dds"].output_sha256,
        e["misc/x_n.dds"].output_sha256
    );
    export(&mut m);
    check(&m, n, true, Some(PACKED));
}

/// Two projects export one packed normal to one folder as `X_n.dds` and `x_n.dds`; a third, without it, finds both
/// spellings in the manifest and one file. Catches an outcome per spelling, and one that says the file held its text.
#[cfg(windows)]
#[test]
fn two_spellings_of_one_packed_normal_have_one_outcome() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_spellings(d.path(), d.path());
    assert_eq!(lines(&m).len(), 1);
    export(&mut m);
    assert_eq!(
        json_at(&m, "textures/misc/x_n.dds").as_deref(),
        Some(PACKED)
    );
    let files = &m.export.files;
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(files[0].state, FileState::Created);
    let names = std::fs::read_dir(out(&m, "textures/misc")).unwrap();
    let names: Vec<_> = names.map(|e| e.unwrap().file_name()).collect();
    let name = files[0].path.file_name().unwrap();
    assert!(names.iter().any(|n| n == name), "{name:?} in {names:?}");
}

/// A project without a packed normal, opened, whose export folder `to/export` has a manifest with both spellings of one
/// and no JSON beside it.
#[cfg(windows)]
pub(crate) fn two_spellings(d: &Path, to: &Path) -> AppModel {
    let project = |folder: &str, name: &str, st: &str| {
        let root = d.join(folder).join("textures");
        std::fs::create_dir_all(root.join("misc")).unwrap();
        image::ImageBuffer::from_pixel(64, 64, image::Rgba([128u8, 128, 255, 128]))
            .save(root.join(format!("misc/{name}.png")))
            .unwrap();
        let toml = format!(
            "[files.\"misc/{name}.png\"]\nsubtype = \"{st}\"\nformat = \"rgba8\"\nalpha.policy = \"data\"\nmips.levels = \"none\"\n"
        );
        open(to, &root, &toml)
    };
    for (folder, name) in [("one", "X_n"), ("two", "x_n")] {
        let mut m = project(folder, name, "hair_normal_flow");
        export(&mut m);
        let misc = out(&m, "textures/misc");
        std::fs::remove_file(misc.join("x_n.json")).unwrap();
        if folder == "one" {
            std::fs::remove_file(misc.join("X_n.dds")).unwrap();
        }
    }
    let m = project("three", "other", "normal");
    let read = engine::manifest::Manifest::at(&out(&m, "textures")).read();
    let e = read.unwrap();
    for spelling in ["misc/X_n.dds", "misc/x_n.dds"] {
        let st = e[spelling].subtype();
        assert_eq!(st, Some(Subtype::HairNormalFlow), "guard: {spelling}");
    }
    m
}

/// A PBR set of a project opened inside `textures` writes under `textures/pbr`, outside the manifest's folder.
#[test]
fn a_packed_normal_outside_the_manifest_folder_gets_its_json() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("Mod/textures/armor");
    support::colour(&root.join("iron.png"), 90);
    let packed = image::Rgba([128u8, 128, 255, 128]);
    image::ImageBuffer::from_pixel(64, 64, packed)
        .save(root.join("iron_n.png"))
        .unwrap();
    let toml = "[files.\"iron.png\"]\nsubtype = \"pbr_albedo\"\n\
                [files.\"iron_n.png\"]\nsubtype = \"hair_normal_flow\"\nformat = \"rgba8\"\n";
    let mut m = open(d.path(), &root, toml);
    export(&mut m);
    let job = m.item("iron_n.png").unwrap().job.as_ref().unwrap();
    let rel = job.output.strip_prefix(m.output_root()).unwrap();
    let rel = rel.to_str().unwrap().replace('\\', "/");
    assert!(rel.starts_with("textures/pbr/"), "guard: {rel}");
    check(&m, &rel, true, Some(PACKED));
}

/// The menu's Export set, up to its Review.
fn scope_to(m: &mut AppModel, end: &str) {
    let views = set_views(m);
    let v = views.iter().find(|v| v.id.ends_with(end)).unwrap();
    m.export_sets([v.key.clone()].into(), format!("Export set {end}"));
    assert!(m.review.is_some(), "guard: Review is open");
}

/// The textures of `x` are gone and its JSON was deleted: an export of another set writes none, so its Review lists none.
#[test]
fn a_partial_review_promises_only_what_it_writes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), false);
    let hair = d.path().join("textures/hair");
    textures(&hair, "keep", false);
    m.replan();
    export(&mut m);
    std::fs::remove_file(out(&m, X_N).with_extension("json")).unwrap();
    remove_x(&mut m, &hair, &["x.png", "x_n.png", "x_flow.png"]);
    scope_to(&mut m, "keep");
    let listed = lines(&m);
    m.export_from_review();
    idle_long(&mut m);
    check(&m, X_N, false, None);
    assert!(listed.is_empty(), "{listed:?}");
}

/// Review asks again each second. Catches the outputs of the whole project keyed for it, which only an export's look at
/// the manifest needs, with a hair normal in the project and without one.
#[test]
fn review_keys_no_outputs_of_the_whole_project() {
    use sdc_gui::model::item_scans;
    for flow in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        textures(&root.join("hair"), "x", flow);
        let m = open(d.path(), &root, &entries("hair/", "x", flow));
        let before = item_scans();
        let listed = lines(&m).len();
        assert_eq!(item_scans() - before, 0, "Review, flow {flow}");
        assert_eq!(listed, usize::from(flow));
    }
}

/// One hair set with two normals and one flow map, and its id.
fn two_normals(dir: &Path) -> (AppModel, String) {
    let root = dir.join("textures");
    textures(&root.join("hair"), "x", true);
    px(&root.join("hair/y_n.png"), [128, 128, 255]);
    let toml = format!(
        "{}{}",
        entries("hair/", "x", false),
        uncompressed("hair/", "y")
    );
    let mut m = open(dir, &root, &toml);
    let id = id_of(&m, "x");
    m.edit_docs("two normals", None, true, |_, s| {
        s.add_member(&id, "hair/y_n.png")
    });
    idle_long(&mut m);
    (m, id)
}

/// Two normals of one hair set share its flow map: three files, each read once.
#[test]
fn a_shared_flow_is_hashed_once() {
    use sdc_gui::model::{hot_calls, Hot};
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = two_normals(d.path());
    let before = hot_calls(Hot::HairFileReads);
    export(&mut m);
    for n in [X_N, "textures/hair/y_n.dds"] {
        check(&m, n, false, Some(&x_flow_map()));
    }
    assert_eq!(hot_calls(Hot::HairFileReads) - before, 3);
}

/// Two hair sets in folders that differ only in a Greek sigma, both packed. `None`: the volume folds them into one.
fn sigma_sets(d: &Path) -> Option<AppModel> {
    let root = d.join("textures");
    let folders = ["hair/\u{3c3}", "hair/\u{3c2}"];
    std::fs::create_dir_all(root.join(folders[0])).unwrap();
    if root.join(folders[1]).exists() {
        return None;
    }
    let mut toml = String::new();
    for f in folders {
        textures(&root.join(f), "x", true);
        toml += &entries(&format!("{f}/"), "x", true);
    }
    Some(open(d, &root, &toml))
}

const SIGMA_N: [&str; 2] = [
    "textures/hair/\u{3c3}/x_n.dds",
    "textures/hair/\u{3c2}/x_n.dds",
];

/// D134.
#[test]
fn two_folders_the_fold_joins_each_get_a_json() {
    let d = tempfile::tempdir().unwrap();
    let Some(mut m) = sigma_sets(d.path()) else {
        eprintln!("skipped: this volume folds the two sigmas into one folder");
        return;
    };
    assert_eq!(lines(&m).len(), 2);
    export(&mut m);
    for n in SIGMA_N {
        check(&m, n, true, Some(PACKED));
    }
}

/// D139: with both JSON deleted, a run of one set writes its own and not the other's.
#[test]
fn a_scoped_export_leaves_the_fold_twin_alone() {
    for (end, mine, other) in [("\u{3c3}/x", 0, 1), ("\u{3c2}/x", 1, 0)] {
        let d = tempfile::tempdir().unwrap();
        let Some(mut m) = sigma_sets(d.path()) else {
            eprintln!("skipped: this volume folds the two sigmas into one folder");
            return;
        };
        export(&mut m);
        for n in SIGMA_N {
            let _ = std::fs::remove_file(out(&m, n).with_extension("json"));
        }
        scope_to(&mut m, end);
        m.export_from_review();
        idle_long(&mut m);
        check(&m, SIGMA_N[mine], true, Some(PACKED));
        check(&m, SIGMA_N[other], true, None);
    }
}

/// An ordinary normal exported without a flow, then given one and planned as a blocked model-space normal.
fn blocked_msn(dir: &Path) -> AppModel {
    let root = dir.join("textures");
    textures(&root.join("hair"), "x", false);
    let mut m = open(dir, &root, &entries("hair/", "x", false));
    export(&mut m);
    check(&m, X_N, false, None);
    px(&root.join("hair/x_flow.png"), [255, 128, 0]);
    m.replan();
    idle_long(&mut m);
    retype_and_block(&mut m, dir, "msn");
    m
}

/// `blocked_msn`, saved: its texture root.
pub(crate) fn blocked_msn_with_a_new_flow(dir: &Path) -> PathBuf {
    crate::command_check::saved(blocked_msn(dir))
}

/// D135: a normal planned as model-space but blocked keeps its ordinary file, so a flow map added since is named.
#[test]
fn review_lists_the_json_of_a_blocked_msn_that_is_ordinary_on_disk() {
    let d = tempfile::tempdir().unwrap();
    let mut m = blocked_msn(d.path());
    let listed = lines(&m);
    export_as_listed(&mut m, d.path());
    check(&m, X_N, false, Some(&x_flow_map()));
    assert_eq!(listed.len(), 1, "{listed:?}");
}

/// D135: a removed set whose JSON is gone and whose DDS another program replaced gets none. Review reads no DDS, so it
/// lists the file as the run's to decide.
#[test]
fn a_removed_sets_foreign_normal_is_listed_as_the_runs_to_decide() {
    for partial in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), true);
        let hair = d.path().join("textures/hair");
        textures(&hair, "keep", false);
        m.replan();
        export(&mut m);
        std::fs::remove_file(out(&m, X_N).with_extension("json")).unwrap();
        std::fs::write(out(&m, X_N), b"another program's").unwrap();
        remove_x(&mut m, &hair, &["x.png", "x_n.png", "x_flow.png"]);
        if partial {
            scope_to(&mut m, "keep");
        }
        let listed = lines(&m);
        if partial {
            m.export_from_review();
            idle_long(&mut m);
        } else {
            export(&mut m);
        }
        assert_eq!(json_at(&m, X_N), None);
        assert_eq!(listed.len(), 1, "partial {partial}: {listed:?}");
        let files = &m.export.files;
        assert!(files.is_empty(), "partial {partial}: {files:?}");
    }
}

/// D135: the removed set's model-space normal. The record says `true` (the JSON was edited while it was retyped), or
/// what the retype wrote.
#[test]
fn review_lists_what_a_removed_model_space_set_gets() {
    for edited in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), true);
        let hair = d.path().join("textures/hair");
        textures(&hair, "keep", false);
        m.replan();
        export(&mut m);
        let json = out(&m, X_N).with_extension("json");
        pack(&mut m, X_FLOW, false);
        m.set_field("hair/x_n.png", "subtype", serde_json::json!("msn"));
        if edited {
            std::fs::write(&json, "{}").unwrap();
        }
        export(&mut m);
        std::fs::remove_file(&json).unwrap();
        remove_x(&mut m, &hair, &["x.png", "x_n.png", "x_flow.png"]);
        scope_to(&mut m, "keep");
        let listed = lines(&m).len();
        m.export_from_review();
        idle_long(&mut m);
        // Only a recorded `true` is wrong enough for a run of another set to touch.
        let want = edited.then_some(CLEARED);
        assert_eq!(json_at(&m, X_N).as_deref(), want, "edited {edited}");
        assert_eq!(listed, usize::from(edited), "edited {edited}");
    }
}

/// D135: a packed normal only the manifest names (the export folder moved, so its record names the old path) gets its
/// JSON when its textures are gone, and none when this run makes it an ordinary normal. Review lists it either way: a
/// refused or cancelled run would leave it packed.
#[test]
fn review_lists_a_packed_normal_only_the_manifest_names() {
    for removed in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        textures(&root.join("wigs"), "x", true);
        let mut m = open(d.path(), &root, &entries("wigs/", "x", true));
        export(&mut m);
        let n = "textures/wigs/x_n.dds";
        let mut m = moved(m, d.path());
        std::fs::remove_file(out(&m, n).with_extension("json")).unwrap();
        textures(&root.join("wigs"), "keep", false);
        let gone: &[&str] = match removed {
            true => &["x.png", "x_n.png", "x_flow.png"],
            false => &["x_flow.png"],
        };
        remove_x(&mut m, &root.join("wigs"), gone);
        let listed = lines(&m).len();
        export(&mut m);
        let want = removed.then_some(PACKED);
        assert_eq!(json_at(&m, n).as_deref(), want, "removed {removed}");
        assert_eq!(listed, 1, "removed {removed}");
    }
}

/// The export folder renamed, and the project opened on it: its records name the old paths.
fn moved(m: AppModel, dir: &Path) -> AppModel {
    drop(m);
    std::fs::rename(dir.join("export"), dir.join("moved")).unwrap();
    let m = support::opened_as_the_app(dir.join("textures"), dir.join("moved"));
    assert_eq!(m.target, Target::Cs);
    m
}

const STALE: &str = "it says normal_flow";

/// D137: a JSON without a record that says `true` beside a normal this export made ordinary is told once, never written.
/// The record is lost with a moved export folder, or was never stored.
#[test]
fn a_stale_flag_without_a_record_is_told_once() {
    for (folder_moved, text, told) in [
        (true, PACKED, true),
        (true, CLEARED, false),
        (false, PACKED, true),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        textures(&root.join("wigs"), "x", true);
        let mut m = open(d.path(), &root, &entries("wigs/", "x", true));
        export(&mut m);
        let n = "textures/wigs/x_n.dds";
        if folder_moved {
            m = moved(m, d.path());
        } else {
            let doc = m.sets_doc.as_mut().unwrap();
            let none = Default::default();
            doc.record_table(HashTable::Hair, &none, &Default::default())
                .unwrap();
            assert!(doc.hair_shas().is_empty(), "guard");
        }
        std::fs::write(out(&m, n).with_extension("json"), text).unwrap();
        remove_x(&mut m, &root.join("wigs"), &["x_flow.png"]);
        export(&mut m);
        check(&m, n, false, Some(text));
        assert_eq!(notes(&m).contains(STALE), told, "{}", notes(&m));
        assert!(m.export.files.is_empty(), "{:?}", m.export.files);
        assert!(m.export.not_written.is_empty(), "{}", notes(&m));
        export(&mut m);
        assert!(!notes(&m).contains(STALE), "{}", notes(&m));
    }
}

/// D137: a JSON Tessalith has a record of is kept and listed as any edited one, without the note.
#[test]
fn a_recorded_json_that_says_true_gets_no_note() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("wigs"), "x", true);
    let mut m = open(d.path(), &root, &entries("wigs/", "x", true));
    export(&mut m);
    let n = "textures/wigs/x_n.dds";
    let edited = "{\n  \"normal_flow\": true,\n  \"mine\": 1\n}\n";
    std::fs::write(out(&m, n).with_extension("json"), edited).unwrap();
    remove_x(&mut m, &root.join("wigs"), &["x_flow.png"]);
    export(&mut m);
    check(&m, n, false, Some(edited));
    assert_eq!(m.export.not_written.len(), 1, "{}", notes(&m));
    assert!(!notes(&m).contains(STALE), "{}", notes(&m));
}

/// D135: the engine refuses a normal whose name changed in case only, so the packed file stays and gets its JSON.
#[cfg(windows)]
#[test]
fn review_lists_the_json_of_a_normal_the_run_refuses() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let wigs = root.join("wigs");
    textures(&wigs, "x", true);
    let mut m = open(d.path(), &root, &entries("wigs/", "x", true));
    export(&mut m);
    let n = "textures/wigs/x_n.dds";
    let mut m = moved(m, d.path());
    std::fs::remove_file(out(&m, n).with_extension("json")).unwrap();
    std::fs::rename(wigs.join("x_n.png"), wigs.join("X_n.png")).unwrap();
    remove_x(&mut m, &wigs, &["x_flow.png"]);
    let listed = lines(&m);
    export(&mut m);
    check(&m, n, true, Some(PACKED));
    assert_eq!(listed.len(), 1, "{listed:?}");
}

/// D135: whether a run may write over another program's flow map is not for Review to know, so the JSON that would name it
/// is listed; it is written once the run can write the flow map.
#[test]
fn review_lists_the_json_while_a_foreign_flow_stands_in_the_way() {
    let d = tempfile::tempdir().unwrap();
    let mut m = blocked_msn(d.path());
    let flow = out(&m, "textures/hair/x_flow.dds");
    std::fs::write(&flow, b"another program's").unwrap();
    let listed = lines(&m);
    export(&mut m);
    check(&m, X_N, false, None);
    std::fs::remove_file(&flow).unwrap();
    export(&mut m);
    check(&m, X_N, false, Some(&x_flow_map()));
    assert_eq!(listed.len(), 1, "{listed:?}");
}

/// D135: Review asks each second, so it reads no DDS, also where only the run can say what a JSON gets.
#[test]
fn review_reads_no_dds_for_uncertain_rows() {
    use sdc_gui::model::{hot_calls, Hot};
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let mut toml = String::new();
    for i in 0..100 {
        let stem = format!("s{i}");
        textures(&root.join("hår"), &stem, true);
        toml += &entries("hår/", &stem, false);
    }
    let mut m = open(d.path(), &root, &toml);
    export(&mut m);
    assert!(out(&m, "textures/hår/s99_flow.dds").is_file(), "guard");
    let before = hot_calls(Hot::HairFileReads);
    lines(&m);
    lines(&m);
    assert_eq!(hot_calls(Hot::HairFileReads) - before, 0);
}

/// An export that only has the note of a stale flag left to give writes no JSON: the set is not in it.
#[test]
fn a_vanilla_export_of_another_set_leaves_an_excluded_packed_normal_alone() {
    for text in [None, Some(PACKED)] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        textures(&root.join("wigs"), "x", true);
        let mut m = open(d.path(), &root, &entries("wigs/", "x", true));
        export(&mut m);
        let n = "textures/wigs/x_n.dds";
        let mut m = moved(m, d.path());
        let json = out(&m, n).with_extension("json");
        std::fs::remove_file(&json).unwrap();
        if let Some(t) = text {
            std::fs::write(&json, t).unwrap();
        }
        textures(&root.join("wigs"), "keep", false);
        m.replan();
        m.set_target(Target::Vanilla);
        idle_long(&mut m);
        let id = id_of(&m, "x");
        exclude(&mut m, &[id]);
        let records = m.sets_doc.as_ref().unwrap().hair_shas();
        export(&mut m);
        assert_eq!(json_at(&m, n).as_deref(), text);
        assert!(m.export.files.is_empty(), "{:?}", m.export.files);
        assert_eq!(m.sets_doc.as_ref().unwrap().hair_shas(), records);
    }
}

/// D139: a recorded JSON whose writer was renamed in case only is that writer's, not the fold twin's.
#[cfg(windows)]
#[test]
fn a_renamed_fold_twins_record_stays_its_own() {
    let folders = ["hair/\u{3c3}", "hair/\u{3c2}"];
    for (mine, other) in [(0, 1), (1, 0)] {
        let d = tempfile::tempdir().unwrap();
        let Some(mut m) = sigma_sets(d.path()) else {
            eprintln!("skipped: this volume folds the two sigmas into one folder");
            return;
        };
        export(&mut m);
        for n in SIGMA_N {
            std::fs::remove_file(out(&m, n).with_extension("json")).unwrap();
        }
        let root = d.path().join("textures");
        let twin = root.join(folders[other]);
        std::fs::rename(twin.join("x_n.png"), twin.join("X_n.png")).unwrap();
        for f in folders {
            std::fs::remove_file(root.join(f).join("x_flow.png")).unwrap();
        }
        m.replan();
        idle_long(&mut m);
        scope_to(&mut m, &format!("{}/x", &folders[mine]["hair/".len()..]));
        m.export_from_review();
        idle_long(&mut m);
        assert_eq!(json_at(&m, SIGMA_N[mine]).as_deref(), Some(CLEARED));
        assert_eq!(json_at(&m, SIGMA_N[other]), None, "{}", notes(&m));
    }
}

/// PP10: a run of other sets writes no new `true` for a normal no set owns any more, cancelled or not.
#[test]
fn a_partial_export_starts_no_flag_for_a_removed_normal() {
    for cancel in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        textures(&root.join("wigs"), "x", true);
        let mut m = open(d.path(), &root, &entries("wigs/", "x", true));
        export(&mut m);
        let n = "textures/wigs/x_n.dds";
        let mut m = moved(m, d.path());
        std::fs::remove_file(out(&m, n).with_extension("json")).unwrap();
        textures(&root.join("wigs"), "keep", false);
        remove_x(
            &mut m,
            &root.join("wigs"),
            &["x.png", "x_n.png", "x_flow.png"],
        );
        scope_to(&mut m, "keep");
        assert_eq!(lines(&m), [], "cancel {cancel}");
        if cancel {
            m.before_export_worker = Some(|m| m.export.running.as_ref().unwrap().cancel());
        }
        m.export_from_review();
        idle_long(&mut m);
        assert_eq!(json_at(&m, n), None, "cancel {cancel}: {}", notes(&m));
    }
}

/// Only the DDS files are hard links. The old JSON belongs to the set in its own folder regardless of writer order.
#[cfg(windows)]
#[test]
fn a_linked_normal_uses_the_writer_in_the_recorded_folder() {
    let folders = ["hair/\u{3c3}", "hair/\u{3c2}"];
    for (mine, other) in [(0, 1), (1, 0)] {
        let d = tempfile::tempdir().unwrap();
        let Some(mut m) = sigma_sets(d.path()) else {
            eprintln!("skipped: this volume folds the two sigmas into one folder");
            return;
        };
        let root = d.path().join("textures");
        for f in folders {
            std::fs::remove_file(root.join(f).join("x_flow.png")).unwrap();
        }
        let folder = root.join(folders[mine]);
        std::fs::rename(folder.join("x_n.png"), folder.join("X_n.png")).unwrap();
        m.replan();
        export(&mut m);
        let n = out(&m, SIGMA_N[mine]);
        let twin = out(&m, SIGMA_N[other]);
        assert_eq!(std::fs::read(&n).unwrap(), std::fs::read(&twin).unwrap());
        std::fs::remove_file(&twin).unwrap();
        std::fs::hard_link(&n, &twin).unwrap();

        // The record from before the case change still says packed.
        let json = n.with_extension("json");
        std::fs::write(&json, PACKED).unwrap();
        let key = json.to_string_lossy().replace('\\', "/");
        let sha = engine::publish::sha256_hex(PACKED.as_bytes());
        m.sets_doc
            .as_mut()
            .unwrap()
            .record_table(HashTable::Hair, &[(key.clone(), sha)].into(), &[key].into())
            .unwrap();
        m.invalidate_views();
        scope_to(&mut m, &format!("{}/x", &folders[mine]["hair/".len()..]));
        let listed = lines(&m);
        m.export_from_review();
        idle_long(&mut m);
        check(&m, SIGMA_N[mine], false, Some(CLEARED));
        check(&m, SIGMA_N[other], false, None);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0].path, json.with_file_name("X_n.json"));
    }
}

#[cfg(windows)]
#[test]
fn a_folder_case_change_keeps_the_same_entry_beside_a_hard_link() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let hair = root.join("hair");
    textures(&hair, "ς", false);
    if hair.join("σ_n.png").exists() {
        eprintln!("skipped: this volume folds the two sigmas into one file");
        return;
    }
    textures(&hair, "σ", false);
    let mut toml = String::from("[inputs]\n\"hair/ς_n.png\" = { as = \"Hair/ς_n.png\" }\n");
    toml += &uncompressed("hair/", "ς");
    toml += &uncompressed("hair/", "σ");
    let mut m = open(d.path(), &root, &toml);
    export(&mut m);
    let mine = "textures/Hair/ς_n.dds";
    let other = "textures/hair/σ_n.dds";
    let n = out(&m, mine);
    assert_eq!(
        m.item("hair/ς_n.png").unwrap().job.as_ref().unwrap().output,
        n
    );
    let twin = out(&m, other);
    std::fs::remove_file(&twin).unwrap();
    std::fs::hard_link(&n, &twin).unwrap();
    let old = out(&m, "textures/hair/ς_n.json");
    std::fs::write(&old, PACKED).unwrap();
    let key = old.to_string_lossy().replace('\\', "/");
    let sha = engine::publish::sha256_hex(PACKED.as_bytes());
    m.sets_doc
        .as_mut()
        .unwrap()
        .record_table(HashTable::Hair, &[(key.clone(), sha)].into(), &[key].into())
        .unwrap();
    m.invalidate_views();
    scope_to(&mut m, "/ς");
    let listed = lines(&m);
    m.export_from_review();
    idle_long(&mut m);
    check(&m, mine, false, Some(CLEARED));
    check(&m, other, false, None);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, n.with_extension("json"));
}

#[cfg(windows)]
#[test]
fn a_case_change_warns_once_about_an_unrecorded_packed_flag() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let wigs = root.join("wigs");
    textures(&wigs, "x", true);
    let mut m = open(d.path(), &root, &entries("wigs/", "x", true));
    export(&mut m);
    let mut m = moved(m, d.path());
    let n = "textures/wigs/X_n.dds";
    let text = r#"{"normal_flow":true,"mine":42}"#;
    std::fs::write(out(&m, n).with_extension("json"), text).unwrap();
    remove_x(&mut m, &wigs, &["x_flow.png"]);
    upper_case(&mut m);
    export(&mut m);
    if !m.export.not_written.is_empty() {
        overwrite_all(&mut m);
    }
    check(&m, n, false, Some(text));
    assert_eq!(notes(&m).matches(STALE).count(), 1, "{}", notes(&m));
    export(&mut m);
    check(&m, n, false, Some(text));
    assert!(!notes(&m).contains(STALE), "{}", notes(&m));
    assert!(m.export.files.is_empty(), "{:?}", m.export.files);
}

#[cfg(windows)]
#[test]
fn a_third_spelling_of_an_ordinary_normal_does_not_warn_again() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("wigs"), "X", false);
    let mut m = open(d.path(), &root, &uncompressed("wigs/", "X"));
    export(&mut m);
    let n = "textures/wigs/X_n.dds";
    check(&m, n, false, None);
    let manifest = engine::manifest::Manifest::at(&out(&m, "textures"));
    let entries = manifest.read().unwrap();
    let mut ordinary = entries["wigs/X_n.dds"].raw.clone();
    ordinary["output"] = "wigs/x_n.dds".into();
    let packed = serde_json::json!({
        "schema": engine::manifest::MANIFEST_SCHEMA, "spelling":"exact", "output":"wigs/X_N.dds",
        "profile":{"subtype":"hair_normal_flow"}, "output_sha256":engine::publish::sha256_hex(b"old packed")
    });
    let before = format!("{packed}\n{ordinary}\n{}\n", entries["wigs/X.dds"].raw);
    std::fs::write(manifest.path(), &before).unwrap();
    let mine = r#"{"normal_flow":true,"mine":1}"#;
    std::fs::write(out(&m, n).with_extension("json"), mine).unwrap();
    for _ in 0..2 {
        export(&mut m);
        if !m.export.not_written.is_empty() {
            overwrite_all(&mut m);
        }
        assert!(manifest.read().unwrap().contains_key("wigs/X_n.dds"));
        check(&m, n, false, Some(mine));
        assert!(!notes(&m).contains(STALE), "{}", notes(&m));
    }
}

#[test]
fn a_normal_discovered_by_export_warns_once() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), true);
    export(&mut m);
    check(&m, X_N, true, Some(PACKED));
    let mut m = moved(m, d.path());
    let hair = d.path().join("textures/hair");
    remove_x(&mut m, &hair, &["x_flow.png", "x_n.png"]);
    m.set_export_without_review(true);
    idle_long(&mut m);
    assert!(m.item("hair/x_n.png").is_none());
    px(&hair.join("x_n.png"), [128, 128, 255]);
    m.export_clicked();
    assert!(
        m.review.is_none() && m.export.running.is_some(),
        "{}",
        m.status_line
    );
    idle_long(&mut m);
    check(&m, X_N, false, Some(PACKED));
    assert_eq!(notes(&m).matches(STALE).count(), 1, "{}", notes(&m));
    export(&mut m);
    assert!(!notes(&m).contains(STALE), "{}", notes(&m));
}

pub(crate) fn removed_normal_records(
    dir: &Path,
    names: [&str; 2],
    link: bool,
) -> Option<(AppModel, [PathBuf; 2], bool)> {
    let mut m = support::ready_project(dir, &["other"]);
    let folder = out(&m, "textures/gone");
    std::fs::create_dir_all(&folder).unwrap();
    let [a, b] = names.map(|name| folder.join(name));
    std::fs::write(&a, PACKED).unwrap();
    let separate = !b.try_exists().unwrap();
    if separate {
        if link {
            std::fs::hard_link(&a, &b).unwrap();
        } else {
            std::fs::File::create_new(&b).unwrap();
            std::fs::write(&b, PACKED).unwrap();
        }
    } else if link {
        return None;
    }

    let sha = engine::publish::sha256_hex(PACKED.as_bytes());
    let keys = [&a, &b].map(|p| p.to_string_lossy().replace('\\', "/"));
    let shas = keys.clone().map(|k| (k, sha.clone())).into();
    m.sets_doc
        .as_mut()
        .unwrap()
        .record_table(HashTable::Hair, &shas, &keys.into())
        .unwrap();
    m.invalidate_views();
    Some((m, [a, b], separate))
}

fn check_removed_normal_rows(names: [&str; 2], link: bool) {
    let d = tempfile::tempdir().unwrap();
    let Some((m, [a, b], separate)) = removed_normal_records(d.path(), names, link) else {
        eprintln!("skipped: this volume folds the two sigmas into one file");
        return;
    };
    let mut listed: Vec<_> = lines(&m).into_iter().map(|l| l.path).collect();
    if separate {
        let mut expected = [a, b];
        expected.sort();
        listed.sort();
        assert_eq!(listed, expected);
    } else {
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert!(listed[0] == a || listed[0] == b);
    }
}

#[test]
fn removed_normal_case_variants_list_each_json_once_without_a_dds() {
    check_removed_normal_rows(["x_n.json", "X_n.json"], false);
    check_removed_normal_rows(["σ_n.json", "ς_n.json"], false);
}

#[test]
fn removed_normal_hard_links_still_list_two_json_files_without_a_dds() {
    check_removed_normal_rows(["σ_n.json", "ς_n.json"], true);
}

/// Two directory entries whose names fold together, with one DDS identity and two absent JSON destinations.
#[test]
fn linked_packed_normals_in_one_folder_list_both_json_files() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    textures(&root.join("misc"), "other", false);
    let mut m = open(d.path(), &root, &uncompressed("misc/", "other"));
    let out = out(&m, "textures");
    let manifest = engine::manifest::Manifest::at(&out);
    std::fs::create_dir_all(manifest.path().parent().unwrap()).unwrap();
    let names = ["\u{3c3}_n.dds", "\u{3c2}_n.dds"];
    let [a, b] = names.map(|n| out.join(n));
    let bytes = b"packed normal";
    std::fs::write(&a, bytes).unwrap();
    if b.exists() {
        eprintln!("skipped: this volume folds the two sigmas into one file");
        return;
    }
    std::fs::hard_link(&a, &b).unwrap();
    let records = names.map(|n| {
        serde_json::json!({
        "schema":engine::manifest::MANIFEST_SCHEMA, "spelling":"exact", "output":n,
        "profile":{"subtype":"hair_normal_flow"}, "output_sha256":engine::publish::sha256_hex(bytes)
    }).to_string()
    });
    std::fs::write(manifest.path(), format!("{}\n{}\n", records[0], records[1])).unwrap();
    let mut listed: Vec<_> = lines(&m).into_iter().map(|l| l.path).collect();
    export(&mut m);
    let mut want = [a, b].map(|n| n.with_extension("json"));
    for json in &want {
        assert_eq!(std::fs::read_to_string(json).unwrap(), PACKED);
    }
    listed.sort();
    want.sort();
    assert_eq!(listed, want);
}
