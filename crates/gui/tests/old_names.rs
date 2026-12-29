//! Note RF: the Files tab lists the old files an export copied to new names. The tests read the section as it is drawn.
use crate::not_written::{export_and_wait, output, read};
use crate::support;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::bottom::BottomTab;
use sdc_gui::model::old_names::OldRow;
use sdc_gui::model::shell::ShellRequest;
use sdc_gui::model::AppModel;
use sdc_gui::ui::drawer::DrawerState;
use std::path::{Path, PathBuf};
use support::*;

type H = Harness<'static, (AppModel, DrawerState)>;

const SENTENCE: &str =
    "These files have a new name or place now and are still in the export folder. Another mod, \
                        mesh or plugin may still use them; delete them yourself when you're sure.";

/// `textures/g/{set}.png` and `{set}_n.png`, unlike those of any other `tint`: Note RE copies the first equal file, which
/// must be the renamed set's own.
fn sources(dir: &Path, set: &str, tint: u8) {
    let g = dir.join("textures/g");
    colour(&g.join(format!("{set}.png")), tint);
    image::ImageBuffer::from_fn(64, 64, |x, _| {
        image::Rgb([128 + u8::from(x % 8 == 0) * (tint / 8), 128, 255])
    })
    .save(g.join(format!("{set}_n.png")))
    .unwrap();
}

/// The source files of a set get another name, and the project is planned again.
fn rename(m: &mut AppModel, from: &str, to: &str) {
    let g = m.root.clone().unwrap().join("g");
    for map in ["", "_n", "_m"] {
        let at = |set: &str| g.join(format!("{set}{map}.png"));
        if at(from).exists() {
            std::fs::rename(at(from), at(to)).unwrap();
        }
    }
    m.replan();
    idle_long(m);
}

/// Sets `a` and `u` exported, then `a`'s source files named `head`: the next export copies `a.dds` and `a_n.dds`.
fn renamed(dir: &Path) -> AppModel {
    sources(dir, "a", 40);
    sources(dir, "u", 90);
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    export_and_wait(&mut m);
    rename(&mut m, "a", "head");
    m
}

fn listed(dir: &Path) -> AppModel {
    let mut m = renamed(dir);
    assert_eq!(export_and_wait(&mut m).copied, 2, "guard");
    m
}

fn folder(m: &AppModel) -> PathBuf {
    output(m, "u").parent().unwrap().to_owned()
}

fn harness_of(m: AppModel, size: egui::Vec2) -> H {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            sdc_gui::ui::bottom::restore_height(ctx, 600.0);
        })
        .with_size(size)
        .build_ui_state(
            |ui, (m, st): &mut (AppModel, DrawerState)| {
                m.poll();
                sdc_gui::ui::bottom::draw(ui, m, st, false);
            },
            (m, DrawerState::default()),
        );
    h.run();
    h
}

fn harness(m: AppModel) -> H {
    harness_of(m, egui::vec2(1100.0, 900.0))
}

/// Opens or closes the section.
fn toggle(h: &mut H) {
    h.get_by_label_contains("Old names (").click();
    h.run();
}

fn open(m: AppModel) -> H {
    let mut h = harness(m);
    toggle(&mut h);
    h
}

fn settle(h: &mut H) {
    idle_long(&mut h.state_mut().0);
    h.run();
}

/// The Files tab is opened again.
fn look_again(h: &mut H) {
    h.state_mut().0.show_tab(BottomTab::Messages);
    settle(h);
    h.state_mut().0.show_tab(BottomTab::Files);
    settle(h);
}

/// Each row of the open section, `path: now …`, its size left out. `Sides` adds the right side first.
fn rows(h: &H) -> Vec<String> {
    let labels = h.query_all_by_role(egui::accesskit::Role::Label);
    let texts: Vec<String> = labels.filter_map(|n| n.accesskit_node().value()).collect();
    let rows = texts.windows(2).filter(|w| w[0].starts_with("now "));
    rows.map(|w| format!("{}: {}", w[1], w[0].rsplit_once(" · ").unwrap().0))
        .collect()
}

const A: &str = "textures/g/a.dds: now head.dds";
const A_N: &str = "textures/g/a_n.dds: now head_n.dds";

/// The export's own copies and nothing else, closed until it's clicked; the button selects the old file. Catches a list of
/// every record without a set, one that names the new file, and one that touches a file.
#[test]
fn a_renamed_set_lists_its_old_files() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(renamed(d.path()));
    assert!(h.query_by_label_contains("Old names").is_none(), "no copy");
    let m = &mut h.state_mut().0;
    let old = folder(m).join("a.dds");
    let bytes = read(&old);
    assert_eq!(export_and_wait(m).copied, 2, "guard");
    h.run();
    h.get_by_label("Old names (2)");
    assert!(h.query_by_label(SENTENCE).is_none(), "closed");
    toggle(&mut h);
    h.get_by_label(SENTENCE);
    assert_eq!(rows(&h), [A, A_N]);
    let size = vfs::fmt::human(bytes.len() as u64);
    h.get_by_label(&format!("now head.dds · {size}"));
    h.get_by_label("Show in Explorer: textures/g/a.dds").click();
    h.run();
    let asked = h.state_mut().0.take_shell();
    let [ShellRequest::Reveal(p)] = &asked[..] else {
        panic!("{asked:?}");
    };
    assert!(engine::publish::path_key(p) == engine::publish::path_key(&old));
    assert!(read(&old) == bytes, "untouched");
}

/// Two exports' old names stand together, a name that was itself copied on points to the last one. Catches a list of
/// the last export alone and an old name shown as the new one.
#[test]
fn later_exports_add_their_old_files() {
    let d = tempfile::tempdir().unwrap();
    let mut h = open(listed(d.path()));
    let next = |h: &mut H, from: &str, to: &str| {
        let m = &mut h.state_mut().0;
        rename(m, from, to);
        assert_eq!(export_and_wait(m).copied, 2, "guard");
        h.run();
        rows(h)
    };
    let row = |old: &str, new: &str| {
        ["", "_n"].map(|map| format!("textures/g/{old}{map}.dds: now {new}{map}.dds"))
    };
    let want = [row("a", "head"), row("u", "b")].concat();
    assert_eq!(next(&mut h, "u", "b"), want);
    let want = [row("a", "head"), row("b", "c"), row("u", "c")].concat();
    assert_eq!(next(&mut h, "b", "c"), want);
}

/// A new name that a later export wrote anew holds another texture, so what is copied from it is no copy of the first one.
/// The normal map, not written again, is still followed. Catches a chain of paths alone.
#[test]
fn a_name_written_again_ends_the_chain() {
    let d = tempfile::tempdir().unwrap();
    let mut h = open(listed(d.path()));
    let m = &mut h.state_mut().0;
    rename(m, "u", "b");
    assert_eq!(export_and_wait(m).copied, 2, "guard");
    colour(&m.root.clone().unwrap().join("g/b.png"), 160);
    m.replan();
    idle_long(m);
    assert_eq!(export_and_wait(m).copied, 0, "guard: encoded");
    rename(m, "b", "c");
    assert_eq!(export_and_wait(m).copied, 2, "guard");
    h.run();
    let want = [
        A,
        A_N,
        "textures/g/b.dds: now c.dds",
        "textures/g/b_n.dds: now c_n.dds",
        "textures/g/u.dds: now b.dds",
        "textures/g/u_n.dds: now c_n.dds",
    ];
    assert_eq!(rows(&h), want);
}

/// The sources of the Also project get other names, or their first ones `back`, and are exported.
fn also_renamed(m: &mut AppModel, back: bool) {
    let t = m.root.clone().unwrap().join("textures");
    for (from, to) in [
        ("pbr/arm/steel", "pbr/arm/blade"),
        ("pbr/arm/steel_n", "pbr/arm/blade_n"),
        ("pbr/arm/steel_rmaos", "pbr/arm/blade_rmaos"),
        ("clutter/cup", "clutter/mug"),
        ("clutter/cup_n", "clutter/mug_n"),
    ] {
        let (from, to) = if back { (to, from) } else { (from, to) };
        let at = |f: &str| t.join(format!("{f}.png"));
        std::fs::rename(at(from), at(to)).unwrap();
    }
    m.replan();
    idle_long(m);
    export_through(m);
    idle_long(m);
}

/// An Also export with a Vanilla folder, then the same under other names.
fn also_listed(dir: &Path) -> AppModel {
    let mut m = crate::also_export::project(dir);
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    assert!(m.also_on(), "guard: {}", m.status_line);
    export_through(&mut m);
    idle_long(&mut m);
    also_renamed(&mut m, false);
    m
}

/// Another name for the Vanilla folder forgets the files, also when the first one comes back. Catches a check of the
/// folder the plan writes alone.
#[test]
fn another_vanilla_folder_forgets_the_old_files() {
    let d = tempfile::tempdir().unwrap();
    let mut h = open(also_listed(d.path()));
    assert!(
        rows(&h).iter().any(|r| r.starts_with("Mod Vanilla/")),
        "guard"
    );
    for name in [Some("Plain".to_owned()), None] {
        let m = &mut h.state_mut().0;
        m.set_also_settings(|c| c.names.vanilla = name.clone());
        m.show_tab(BottomTab::Files);
        settle(&mut h);
        let shown = h.query_by_label_contains("Old names").is_some();
        assert!(!shown, "{name:?}");
    }
}

/// Every folder of an Also export, each path below the export folder, and none of them once an export writes the first
/// names again. Catches a list of the main folder alone, and one that asks the window's plan alone, which has no Vanilla
/// paths.
#[test]
fn an_also_export_lists_every_folder() {
    use engine::events::EventKind;
    let d = tempfile::tempdir().unwrap();
    let m = also_listed(d.path());
    let out = d.path().join("out");
    let events = m.export.events.iter().filter_map(|e| match &e.kind {
        EventKind::FileDone { copied_from, .. } => copied_from.as_ref().map(PathBuf::from),
        _ => None,
    });
    let mut from: Vec<String> = events
        .map(|p| p.strip_prefix(&out).unwrap().display().to_string())
        .collect();
    from.sort();
    for folder in ["Mod PBR/", "Mod Vanilla/"] {
        assert!(from.iter().any(|f| f.starts_with(folder)), "guard {from:?}");
    }
    let mut h = open(m);
    let mut shown: Vec<String> = rows(&h)
        .iter()
        .map(|r| r.split_once(": now ").unwrap().0.to_owned())
        .collect();
    shown.sort();
    assert_eq!(shown, from);
    also_renamed(&mut h.state_mut().0, true);
    h.run();
    assert_eq!(rows(&h), [""; 0], "every first name is written again");
}

const A_M: &str = "textures/g/a_m.dds: now head_m.dds";

/// `listed` with a complex material on set `a`, whose JSON an export wrote; and that JSON.
fn listed_with_json(dir: &Path) -> (AppModel, PathBuf) {
    sources(dir, "a", 40);
    sources(dir, "u", 90);
    image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgba([(x * 4) as u8, (y * 4) as u8, 90, (40 + x * 2) as u8])
    })
    .save(dir.join("textures/g/a_m.png"))
    .unwrap();
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    let views = sdc_gui::model::sets::views(&m);
    let id = views.iter().find(|v| v.key.ends_with("g/a")).unwrap();
    m.set_cm_export(&id.id.clone(), true);
    idle_long(&mut m);
    export_and_wait(&mut m);
    let json = folder(&m).join("a_m.json");
    assert!(json.is_file(), "guard");
    rename(&mut m, "a", "head");
    assert_eq!(export_and_wait(&mut m).copied, 3, "guard");
    (m, json)
}

/// An old texture's JSON is named while it holds the bytes Tessalith recorded for it. Catches a JSON named because it is
/// there, and one named because its bytes are recorded for another file.
#[test]
fn an_old_json_is_named_while_nobody_changed_it() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, json) = listed_with_json(d.path());
    let mut b = read(&json);
    std::fs::write(json.with_file_name("a_n.json"), &b).unwrap();
    m.recheck_old_names();
    idle_long(&mut m);
    let mut h = open(m);
    assert_eq!(rows(&h), [A, &format!("{A_M} · with a_m.json"), A_N]);
    *b.last_mut().unwrap() = b' ';
    std::fs::write(&json, b).unwrap();
    look_again(&mut h);
    assert_eq!(rows(&h), [A, A_M, A_N]);
}

/// A record of another spelling names no JSON, since two spellings can be two files. Catches a look-up by the folded path.
#[test]
fn a_json_recorded_under_another_spelling_is_not_named() {
    use sdc_gui::sets_doc::HashTable::ComplexMaterial;
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = listed_with_json(d.path());
    let doc = m.sets_doc.as_mut().unwrap();
    let was = doc.recorded_shas(ComplexMaterial);
    let mut shas = was.clone();
    let key = shas.keys().find(|k| k.ends_with("/g/a_m.json")).unwrap();
    let (key, other) = (key.clone(), key.replace("/g/a_m", "/G/a_m"));
    let sha = shas.remove(&key).unwrap();
    shas.insert(other.clone(), sha);
    let touched = [key.clone(), other.clone()].into();
    doc.record_table(ComplexMaterial, &shas, &touched).unwrap();
    let now = doc.recorded_shas(ComplexMaterial);
    assert!(
        now.contains_key(&other) && !now.contains_key(&key),
        "guard: {now:?}"
    );
    idle_long(&mut m);
    assert_eq!(rows(&open(m)), [A, A_M, A_N]);
}

/// A path the plan writes again is no old name, before any export.
#[test]
fn a_file_the_plan_writes_again_is_not_listed() {
    let d = tempfile::tempdir().unwrap();
    let mut h = open(listed(d.path()));
    rename(&mut h.state_mut().0, "head", "a");
    h.run();
    assert!(h.query_by_label_contains("Old names").is_none());
    rename(&mut h.state_mut().0, "a", "head");
    h.run();
    assert_eq!(rows(&h), [A, A_N], "remembered");
}

/// The frame that shows a new plan shows no row of a path it writes, while the disk is still to be asked, and an answer
/// from before that plan is not taken. Catches rows that stay until the next answer, and an answer to an earlier question.
#[test]
fn a_new_plan_takes_its_rows_at_once() {
    use sdc_gui::worker::WorkerMsg;
    let d = tempfile::tempdir().unwrap();
    let mut h = open(listed(d.path()));
    let m = &mut h.state_mut().0;
    let g = m.root.clone().unwrap().join("g");
    std::fs::rename(g.join("head.png"), g.join("a.png")).unwrap();
    m.hold_plan_results = true;
    m.replan();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let plan = loop {
        assert!(std::time::Instant::now() < end, "no plan");
        m.poll();
        let now = m.generation();
        let mut held = m.take_held().into_iter();
        let ours = |x: &WorkerMsg| matches!(x, WorkerMsg::Planned { generation, .. } if *generation == now);
        if let Some(plan) = held.find(ours) {
            break plan;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    m.recheck_old_names();
    m.poll();
    // The answer of that look waits in its channel, untaken, when the plan lands.
    std::thread::sleep(std::time::Duration::from_millis(300));
    m.hold_plan_results = false;
    m.handle_held(plan);
    h.step();
    assert_eq!(rows(&h), [A_N], "the first frame");
    settle(&mut h);
    assert_eq!(rows(&h), [A_N]);
}

/// The frame that ends an export shows no row from before it. Catches rows that name the last export's names until the disk
/// was asked, and a history that goes with the rows.
#[test]
fn an_ended_export_takes_the_rows_at_once() {
    let d = tempfile::tempdir().unwrap();
    let mut h = open(listed(d.path()));
    let m = &mut h.state_mut().0;
    rename(m, "head", "tip");
    h.run();
    assert_eq!(rows(&h), [A, A_N], "guard");
    export_through(&mut h.state_mut().0);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    assert!(h.state().0.export.running.is_some(), "guard");
    while h.state().0.export.running.is_some() {
        assert!(std::time::Instant::now() < end, "the export did not end");
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(rows(&h), [""; 0], "the frame that ends the export");
    settle(&mut h);
    let want = [
        "textures/g/a.dds: now tip.dds",
        "textures/g/a_n.dds: now tip_n.dds",
    ];
    assert_eq!(rows(&h), want);
}

/// Outside the cs mode an export copies a borrowed map to the borrower's own name, so that name is no old one. Catches a
/// check of the converted files alone.
#[test]
fn the_name_of_a_borrowed_copy_is_not_listed() {
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    let d = tempfile::tempdir().unwrap();
    sources(d.path(), "a", 40);
    sources(d.path(), "u", 90);
    let mut m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    m.set_target(engine::config::Target::Vanilla);
    idle_long(&mut m);
    export_and_wait(&mut m);
    let g = m.root.clone().unwrap().join("g");
    std::fs::rename(g.join("u_n.png"), g.join("own_n.png")).unwrap();
    m.replan();
    idle_long(&mut m);
    assert_eq!(export_and_wait(&mut m).copied, 1, "guard");
    let mut h = open(m);
    assert_eq!(rows(&h), ["textures/g/u_n.dds: now own_n.dds"], "guard");
    let m = &mut h.state_mut().0;
    let out = m.drop_choice("g/a_n.png", "g/u", DropChoice::Share);
    assert!(matches!(out, DropOutcome::Joined), "guard: {out:?}");
    settle(&mut h);
    assert_eq!(rows(&h), [""; 0]);
}

/// `İ` has a lower case of two characters, which no path of the export has. Catches a place worked out from the texture's
/// lower-cased key.
#[test]
fn the_place_of_a_skipped_source_is_found_in_any_spelling() {
    let d = tempfile::tempdir().unwrap();
    sources(d.path(), "u", 90);
    let folder = d.path().join("textures/İ");
    colour(&folder.join("a.png"), 40);
    let mut m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    export_and_wait(&mut m);
    std::fs::rename(folder.join("a.png"), folder.join("head.png")).unwrap();
    m.replan();
    idle_long(&mut m);
    assert_eq!(export_and_wait(&mut m).copied, 1, "guard");
    let mut h = open(m);
    assert_eq!(rows(&h), ["textures/İ/a.dds: now head.dds"], "guard");
    let m = &mut h.state_mut().0;
    std::fs::copy(output(m, "u"), folder.join("a.dds")).unwrap();
    m.replan();
    settle(&mut h);
    assert_eq!(rows(&h), [""; 0]);
}

/// A DDS source is skipped, but its place in the export is taken: after a full plan, and after a fast re-plan of another
/// set. Catches a check of the files that are converted alone, and one of the re-planned sets alone.
#[test]
fn the_place_of_a_skipped_source_is_not_listed() {
    let d = tempfile::tempdir().unwrap();
    let mut h = open(listed(d.path()));
    let m = &mut h.state_mut().0;
    let g = m.root.clone().unwrap().join("g");
    std::fs::copy(output(m, "u"), g.join("a.dds")).unwrap();
    m.replan();
    settle(&mut h);
    assert_eq!(rows(&h), [A_N], "the full plan");
    let m = &mut h.state_mut().0;
    let (partial, full) = held_edit(m, |m| {
        m.set_field("g/u.png", "header", serde_json::json!("dx10"))
    });
    m.handle_held(partial);
    for _ in 0..20 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
        assert_eq!(rows(&h), [A_N], "the fast plan");
    }
    let m = &mut h.state_mut().0;
    assert!(m.full_plan_pending(), "guard: only the partial landed");
    m.hold_plan_results = false;
    m.handle_held(full);
    settle(&mut h);
    assert_eq!(rows(&h), [A_N], "the full plan behind it");
}

/// One file in two spellings is one row. The events are made up: an export has one record of a file.
#[test]
fn another_spelling_of_a_listed_file_is_the_same_row() {
    use engine::events::EventKind;
    let d = tempfile::tempdir().unwrap();
    let mut m = renamed(d.path());
    export_and_wait(&mut m);
    let mut events = m.export.events.clone();
    let mut upper = 0;
    for e in &mut events {
        if let EventKind::FileDone {
            copied_from: Some(from),
            ..
        } = &mut e.kind
        {
            *from = from.replace("/g/a", "/G/A").replace('/', "\\");
            upper += 1;
        }
    }
    assert_eq!(upper, 2, "guard");
    m.export.events.extend(events);
    let summary = m.export.summary.clone().unwrap();
    m.end_export_with(Ok(summary));
    idle_long(&mut m);
    harness(m).get_by_label("Old names (2)");
}

/// The disk is asked when the export ends, when the tab opens and when the button finds no file; not by a frame. Catches a
/// look per frame, and a button that does nothing.
#[test]
fn a_file_that_is_gone_leaves_at_the_next_look() {
    let d = tempfile::tempdir().unwrap();
    let mut h = open(listed(d.path()));
    let old = folder(&h.state().0);
    std::fs::remove_file(old.join("a.dds")).unwrap();
    h.run_steps(5);
    settle(&mut h);
    assert_eq!(rows(&h), [A, A_N], "no frame looks");
    look_again(&mut h);
    assert_eq!(rows(&h), [A_N], "the tab was opened");
    std::fs::remove_file(old.join("a_n.dds")).unwrap();
    h.get_by_label("Show in Explorer: textures/g/a_n.dds")
        .click();
    h.step();
    settle(&mut h);
    assert!(h.query_by_label_contains("Old names").is_none());
    assert!(h.state_mut().0.take_shell().is_empty());
}

/// Another export folder, output folder or project forgets the files, also when the first one comes back. Catches rows of a
/// folder the export no longer writes to.
#[test]
fn another_folder_forgets_the_old_files() {
    type Change = fn(&mut AppModel, &Path);
    let changes: [(&str, Change, Change); 3] = [
        (
            "export folder",
            |m, d| m.set_export_folder(d.join("elsewhere")),
            |m, d| m.set_export_folder(d.join("export")),
        ),
        (
            "output folder",
            |m, _| m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true),
            |m, _| m.set_also_tick(engine::presets::AlsoTarget::Vanilla, false),
        ),
        (
            "project",
            |m, d| m.open_folder(d.join("other/textures")),
            |m, d| m.open_folder(d.join("textures")),
        ),
    ];
    for (what, there, back) in changes {
        let d = tempfile::tempdir().unwrap();
        sources(&d.path().join("other"), "z", 7);
        let mut h = open(listed(d.path()));
        assert_eq!(rows(&h).len(), 2, "guard");
        let before = h.state().0.output_root();
        for change in [there, back] {
            change(&mut h.state_mut().0, d.path());
            settle(&mut h);
            let m = &mut h.state_mut().0;
            m.show_tab(BottomTab::Files);
            settle(&mut h);
            assert!(h.query_by_label_contains("Old names").is_none(), "{what}");
        }
        assert_eq!(h.state().0.output_root(), before, "guard: {what}");
    }
}

/// Only the rows on screen are laid out, however many there are; a cut text ends before the next one and the button; and a
/// settled frame goes through no old file. The history and the rows are made up: ten thousand files aren't written.
#[test]
fn ten_thousand_rows_draw_only_the_visible_ones() {
    use engine::events::EventKind;
    use sdc_gui::model::{hot_calls, Hot};
    let d = tempfile::tempdir().unwrap();
    let mut m = listed(d.path());
    let path = |i: usize| format!("textures/{}a{i:05}.dds", "long_folder_name/".repeat(12));
    let copied = |k: &EventKind| matches!(k, EventKind::FileDone { copied_from, .. } if copied_from.is_some());
    let one = m.export.events.iter().find(|e| copied(&e.kind));
    let one = one.unwrap().clone();
    m.export.events = (0..10_000)
        .map(|i| {
            let mut e = one.clone();
            if let EventKind::FileDone {
                output,
                copied_from,
                ..
            } = &mut e.kind
            {
                let at = |f: String| d.path().join(f).display().to_string();
                *output = at(format!("new{i}.dds"));
                *copied_from = Some(at(path(i)));
            }
            e
        })
        .collect();
    let summary = m.export.summary.clone().unwrap();
    m.end_export_with(Ok(summary));
    idle_long(&mut m);
    let row = |i: usize| OldRow {
        key: String::new(),
        path: path(i).into(),
        shown: path(i),
        now: format!("now {}.dds · 1.4 MiB", "a_long_new_name_".repeat(12)),
        button: format!("Show in Explorer: {}", path(i)),
    };
    m.old_names.rows = (0..10_000).map(row).collect();
    let mut h = harness(m);
    h.get_by_label("Old names (10000)");
    toggle(&mut h);
    let of = |start: &'static str| {
        let labels = h.query_all_by_role(egui::accesskit::Role::Label);
        let starts = move |v: &str| v.starts_with(start);
        let ours = labels.filter(move |n| n.accesskit_node().value().is_some_and(|v| starts(&v)));
        ours.map(|n| n.rect()).collect::<Vec<_>>()
    };
    let (paths, names) = (of("textures/long_folder_name/"), of("now a_long"));
    let buttons = h.query_all_by_label_contains("Show in Explorer: textures/long_folder_name/");
    let buttons: Vec<egui::Rect> = buttons.map(|n| n.rect()).collect();
    assert!((5..20).contains(&buttons.len()), "{}", buttons.len());
    assert_eq!((paths.len(), names.len()), (buttons.len(), buttons.len()));
    for b in &buttons {
        let beside = |r: &&egui::Rect| r.y_range().contains(b.center().y);
        let path = paths.iter().find(beside).unwrap();
        let name = names.iter().find(beside).unwrap();
        assert!(
            0.0 < path.min.x && path.max.x <= name.min.x && name.max.x <= b.min.x,
            "{path} {name} {b}"
        );
        assert!(b.max.x < 1100.0, "{b}");
    }
    let before = hot_calls(Hot::OldNameChecks);
    h.run_steps(20);
    assert_eq!(hot_calls(Hot::OldNameChecks), before, "a settled frame");
    h.get_by_label("Old names (10000)");
    h.state_mut().0.recheck_old_names();
    settle(&mut h);
    assert_eq!(hot_calls(Hot::OldNameChecks), before + 1, "guard: counted");
    // The history was asked: of all its files, set `a`'s two exist.
    h.get_by_label("Old names (2)");
}

/// Review pictures at 1100 and 1280 px, the section open and closed. Needs a GPU and `SDC_SHOTS_DIR`:
/// `cargo test -p sdc-gui -p sdc --test it old_names::shots -- --ignored`.
#[test]
#[ignore = "needs a GPU and SDC_SHOTS_DIR"]
fn shots() {
    let Ok(out) = std::env::var("SDC_SHOTS_DIR") else {
        eprintln!("skipped: SDC_SHOTS_DIR is not set");
        return;
    };
    let d = tempfile::tempdir().unwrap();
    for (w, opened) in [(1100, true), (1100, false), (1280, true), (1280, false)] {
        let mut m = ready_project(d.path(), &["a", "u"]);
        m.show_tab(BottomTab::Files);
        m.old_names.rows = [
            (
                "textures/actors/character/male/body.dds",
                "now steelbody.dds · 5.3 MiB",
            ),
            (
                "textures/actors/character/male/body_m.dds",
                "now steelbody_m.dds · with body_m.json · 2.7 MiB",
            ),
            (
                "textures/actors/character/male/body_n.dds",
                "now steelbody_n.dds · 5.3 MiB",
            ),
            (
                "textures/pbr/armor/cuirass.dds",
                "now breastplate.dds · 10.7 MiB",
            ),
            (
                "textures/pbr/armor/cuirass_rmaos.dds",
                "now breastplate_rmaos.dds · 10.7 MiB",
            ),
            (
                "Mod Vanilla/textures/clutter/cup.dds",
                "now mug.dds · 699.2 KiB",
            ),
        ]
        .map(|(shown, now)| OldRow {
            key: String::new(),
            path: shown.into(),
            shown: shown.into(),
            now: now.into(),
            button: format!("Show in Explorer: {shown}"),
        })
        .into();
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
                sdc_gui::ui::bottom::restore_height(ctx, 420.0);
            })
            .with_size(egui::vec2(w as f32, 800.0))
            .with_pixels_per_point(1.0)
            .with_theme(egui::Theme::Dark)
            .wgpu()
            .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
        h.run_steps(10);
        if opened {
            h.get_by_label("Old names (6)").click();
            h.run_steps(20);
        }
        let img = h.render().expect("render");
        let state = if opened { "open" } else { "closed" };
        img.save(Path::new(&out).join(format!("old-names-{state}-{w}-dark.png")))
            .expect("save png");
    }
}

const OLD: &str = "textures/old/a_n.dds: now textures/g/a_n.dds";

/// Sets `a` and `u` exported, then `a_n.dds` made as 3.6 left it: at another path, with a record of an older encode. The
/// next export encodes it at its path again (Note RE copies no such record). The old file is `textures/old/a_n.dds`.
fn encoded_again(dir: &Path) -> (AppModel, PathBuf) {
    encoded_again_from(dir, "old")
}

/// `encoded_again` with the old file in folder `was` of the export's `textures`.
fn encoded_again_from(dir: &Path, was: &str) -> (AppModel, PathBuf) {
    sources(dir, "a", 40);
    sources(dir, "u", 90);
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    export_and_wait(&mut m);
    let at = folder(&m);
    let root = at.parent().unwrap();
    let old = root.join(was).join("a_n.dds");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::rename(at.join("a_n.dds"), &old).unwrap();
    let manifest = root.join("_sdc/manifest.jsonl");
    let lines = String::from_utf8(read(&manifest)).unwrap();
    let lines: Vec<String> = lines
        .lines()
        .map(|l| {
            let mut r: serde_json::Value = serde_json::from_str(l).unwrap();
            if r["output"] == "g/a_n.dds" {
                r["output"] = format!("{was}/a_n.dds").into();
                r["engine_version"] = "3.6.0".into();
                r["encode_version"] = "3.6.0".into();
            }
            format!("{r}\n")
        })
        .collect();
    std::fs::write(&manifest, lines.concat()).unwrap();
    assert_eq!(export_and_wait(&mut m).copied, 0, "guard: encoded");
    assert!(at.join("a_n.dds").is_file(), "guard: written");
    (m, old)
}

/// Note SZ. Also the second look after the user removed the file.
#[test]
fn a_file_encoded_again_at_another_path_is_listed() {
    let d = tempfile::tempdir().unwrap();
    let (m, old) = encoded_again(d.path());
    let bytes = read(&old);
    let mut h = open(m);
    assert_eq!(rows(&h), [OLD]);
    assert!(read(&old) == bytes, "untouched");
    look_again(&mut h);
    assert_eq!(rows(&h), [OLD], "it stays listed");
    std::fs::remove_file(&old).unwrap();
    look_again(&mut h);
    assert!(h.query_by_label_contains("Old names").is_none());
}

#[test]
fn an_edited_old_file_is_not_listed() {
    let d = tempfile::tempdir().unwrap();
    let (m, old) = encoded_again(d.path());
    let mut h = open(m);
    assert_eq!(rows(&h), [OLD], "guard");
    let mut bytes = read(&old);
    *bytes.last_mut().unwrap() ^= 1;
    std::fs::write(&old, bytes).unwrap();
    look_again(&mut h);
    assert!(h.query_by_label_contains("Old names").is_none());
}

/// A file another set writes by now, and the place of a source that is read but not converted.
#[test]
fn an_old_file_the_plan_uses_is_not_listed() {
    for dds in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (m, old) = encoded_again(d.path());
        let mut h = open(m);
        assert_eq!(rows(&h), [OLD], "guard");
        let at = d.path().join("textures/old");
        if dds {
            std::fs::create_dir_all(&at).unwrap();
            std::fs::copy(&old, at.join("a_n.dds")).unwrap();
        } else {
            sources(d.path(), "u", 90);
            colour(&at.join("a.png"), 200);
            std::fs::copy(d.path().join("textures/g/u_n.png"), at.join("a_n.png")).unwrap();
        }
        h.state_mut().0.replan();
        settle(&mut h);
        assert!(h.query_by_label_contains("Old names").is_none(), "{dds}");
    }
}

#[test]
fn without_textures_an_xpmf_profile_still_names_the_old_file() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("project");
    colour(&root.join("g/a.png"), 40);
    let mut m = opened_as_the_app(root, d.path().join("export"));
    export_and_wait(&mut m);
    rename(&mut m, "a", "head");
    assert_eq!(export_and_wait(&mut m).copied, 1);
    let profile = m.output_root().join("SKSE/Plugins/XPMF/mine.json");
    let mut h = open(m);
    assert_eq!(rows(&h), ["g/a.dds: now head.dds"]);
    std::fs::create_dir_all(profile.parent().unwrap()).unwrap();
    std::fs::write(profile, r#"{"diffuseTexture":"g/a.dds"}"#).unwrap();
    look_again(&mut h);
    assert!(rows(&h).is_empty(), "{:?}", rows(&h));
}

/// The export folder can itself be the game's `textures` folder or lie in it.
#[test]
fn an_export_into_a_textures_folder_still_reads_explicit_slots() {
    for (folder, slot) in [
        ("mod/textures", r"textures\\g\\A.dds"),
        ("mod/textures/armor", r"armor\\g\\a.dds"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("project");
        colour(&root.join("g/a.png"), 40);
        let mut m = opened_as_the_app(root, d.path().join(folder));
        export_and_wait(&mut m);
        rename(&mut m, "a", "head");
        assert_eq!(export_and_wait(&mut m).copied, 1);
        let json = m.output_root().join("PBRNIFPatcher/mine.json");
        let mut h = open(m);
        assert_eq!(rows(&h), ["g/a.dds: now head.dds"], "{folder}");
        std::fs::create_dir_all(json.parent().unwrap()).unwrap();
        std::fs::write(&json, r#"[{"slot1": "other\\g\\a.dds"}]"#).unwrap();
        look_again(&mut h);
        assert_eq!(rows(&h).len(), 1, "{folder}: another texture's path");
        std::fs::write(&json, format!(r#"[{{"slot1": "{slot}"}}]"#)).unwrap();
        look_again(&mut h);
        assert!(rows(&h).is_empty(), "{folder}: {:?}", rows(&h));
    }
}

#[test]
fn old_names_read_explicit_pgp_slots_as_written() {
    let d = tempfile::tempdir().unwrap();
    let (m, _) = encoded_again(d.path());
    let mut h = open(m);
    let json = d.path().join("export/PBRNIFPatcher/mine.json");
    std::fs::create_dir_all(json.parent().unwrap()).unwrap();
    for path in [
        r"Data\\textures\\old\\a_n.dds",
        "old/a_n.dds",
        r"old\\a_n",
        r"old\\a",
    ] {
        std::fs::write(&json, format!(r#"[{{"slot2":"{path}"}}]"#)).unwrap();
        look_again(&mut h);
        assert_eq!(rows(&h), [OLD], "{path}");
    }
}

#[test]
fn xpmf_paths_protect_old_names_only_by_their_profile_rule() {
    let d = tempfile::tempdir().unwrap();
    let (m, _) = encoded_again(d.path());
    let mut h = open(m);
    let export = d.path().join("export");
    assert_eq!(rows(&h), [OLD]);
    let profile = export.join("Skse/plugins/XPMF/tessalith_rock01.json");
    std::fs::create_dir_all(profile.parent().unwrap()).unwrap();
    for path in [r"OLD\\a_n", "Data/old/a_n.dds", "DATA/textures/old/A_n"] {
        std::fs::write(&profile, format!(r#"{{"detailNormalTexture":"{path}"}}"#)).unwrap();
        look_again(&mut h);
        assert_eq!(rows(&h), Vec::<String>::new(), "{path}");
    }
    std::fs::write(&profile, r#"{"detailNormalTexture":"old/a_n","#).unwrap();
    look_again(&mut h);
    assert!(
        rows(&h).is_empty(),
        "even a broken profile still names the file"
    );
    std::fs::write(&profile, r#"{"detailNormalTexture":"old/a"}"#).unwrap();
    look_again(&mut h);
    assert_eq!(rows(&h), [OLD], "an XPMF path is not a PGPatcher stem");
}

/// A slot path typed for another set, and a JSON file of the mod's own.
#[test]
fn an_old_file_something_names_is_not_listed() {
    let d = tempfile::tempdir().unwrap();
    let (m, _) = encoded_again(d.path());
    let mut h = open(m);
    assert_eq!(rows(&h), [OLD], "guard");
    let json = d.path().join("export/PBRNIFPatcher/mine.json");
    std::fs::create_dir_all(json.parent().unwrap()).unwrap();
    std::fs::write(&json, r#"[{"slot2": "Textures\\old\\A_n.dds"}]"#).unwrap();
    look_again(&mut h);
    assert!(h.query_by_label_contains("Old names").is_none(), "JSON");
    std::fs::write(&json, r#"[{"slot2": "textures\\old\\\u0061_n.dds"}]"#).unwrap();
    look_again(&mut h);
    assert!(h.query_by_label_contains("Old names").is_none(), "escaped");
    std::fs::write(&json, r#"{"textures/old/a_n.dds": true}"#).unwrap();
    look_again(&mut h);
    assert!(h.query_by_label_contains("Old names").is_none(), "a key");
    std::fs::remove_file(&json).unwrap();
    look_again(&mut h);
    assert_eq!(rows(&h), [OLD], "guard");
    let m = &mut h.state_mut().0;
    let views = sdc_gui::model::sets::views(m);
    let id = views.iter().find(|v| v.key.ends_with("g/u")).unwrap();
    let id = id.id.clone();
    crate::slot_follow::type_path(m, &id, 3, "textures\\old\\a_n.dds");
    settle(&mut h);
    assert!(
        h.query_by_label_contains("Old names").is_none(),
        "slot path"
    );
}

/// The files of an export folder below the project, moved to where an export without the `textures` part would have put
/// them: what Note SK5 changed. Their records stand in the manifest there.
fn old_layout(folder: &Path) {
    for e in std::fs::read_dir(folder.join("textures")).unwrap() {
        let e = e.unwrap();
        std::fs::rename(e.path(), folder.join(e.file_name())).unwrap();
    }
}

#[test]
fn files_of_an_old_layout_are_listed() {
    let d = tempfile::tempdir().unwrap();
    sources(d.path(), "a", 40);
    let export = d.path().join("textures/build");
    let mut m = opened_as_the_app(d.path().join("textures"), export.clone());
    export_and_wait(&mut m);
    old_layout(&export);
    export_and_wait(&mut m);
    let mut h = open(m);
    let want = ["a", "a_n"].map(|f| format!("g/{f}.dds: now textures/g/{f}.dds"));
    assert_eq!(rows(&h), want);
    let json = export.join("PBRNIFPatcher/mine.json");
    std::fs::create_dir_all(json.parent().unwrap()).unwrap();
    std::fs::write(&json, r#"[{"slot1": "textures\\g\\a.dds"}]"#).unwrap();
    look_again(&mut h);
    assert_eq!(rows(&h), want, "it names the new place");
    // A stem of a texture without a suffix.
    std::fs::write(&json, r#"[{"texture": "build/g/a"}]"#).unwrap();
    look_again(&mut h);
    assert!(
        h.query_by_label_contains("Old names").is_none(),
        "{:?}",
        rows(&h)
    );
}

/// Each Also folder has its own manifest, and the plan knows the paths of the PBR folder alone. One of them is named
/// `textures`, the case of Note SK5.
#[test]
fn files_of_an_old_layout_in_also_folders_are_listed() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("Mod/textures/armor");
    colour(&root.join("teeth.png"), 40);
    image::ImageBuffer::from_pixel(64, 64, image::Rgb([128u8, 128, 255]))
        .save(root.join("teeth_n.png"))
        .unwrap();
    let out = d.path().join("out");
    let mut m = opened_as_the_app(root, out.clone());
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    m.set_also_settings(|c| c.names.vanilla = Some("textures".into()));
    let run = |m: &mut AppModel| {
        idle_long(m);
        export_through(m);
        idle_long(m);
    };
    run(&mut m);
    let folders = ["armor PBR", "textures"].map(|f| out.join(f));
    for folder in &folders {
        let at = folder.join("textures/armor");
        for e in std::fs::read_dir(&at).unwrap() {
            let e = e.unwrap();
            std::fs::rename(e.path(), folder.join(e.file_name())).unwrap();
        }
    }
    run(&mut m);
    let h = open(m);
    let shown = rows(&h);
    for f in ["armor PBR", "textures"] {
        let want = format!("{f}/teeth_n.dds: now {f}/textures/armor/teeth_n.dds");
        assert!(shown.contains(&want), "{shown:?}");
    }
}

/// A PGPatcher entry names a set's textures by the stem, with `pbr\` left out or put in front. Catches a search for
/// whole paths alone, and one for any text the stem starts with.
#[test]
fn an_old_file_a_stem_names_is_not_listed() {
    for (was, names, others) in [
        (
            "old",
            [r"old\\a", r"pbr\\Old\\A"],
            [r"old\\ab", r"old\\a_x"],
        ),
        (
            "pbr/old",
            [r"old\\a", r"textures\\pbr\\old\\a"],
            [r"old\\ab", "old"],
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let (m, _) = encoded_again_from(d.path(), was);
        let mut h = open(m);
        let listed = rows(&h);
        assert_eq!(listed.len(), 1, "guard: {listed:?}");
        let json = d.path().join("export/PBRNIFPatcher/mine.json");
        std::fs::create_dir_all(json.parent().unwrap()).unwrap();
        for (stem, used) in (names.map(|n| (n, true)).into_iter()).chain(others.map(|n| (n, false)))
        {
            std::fs::write(&json, format!(r#"[{{"texture": "{stem}"}}]"#)).unwrap();
            look_again(&mut h);
            let now = if used { vec![] } else { listed.clone() };
            assert_eq!(rows(&h), now, "{was}: {stem}");
        }
    }
}

/// The file at the new place was replaced by another program and the export kept it: the old one may be the only good
/// copy left.
#[test]
fn an_old_file_whose_replacement_is_not_ours_is_not_listed() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, old) = encoded_again(d.path());
    let new = folder(&m).join("a_n.dds");
    std::fs::write(&new, b"someone else's").unwrap();
    export_and_wait(&mut m);
    assert_eq!(read(&new), b"someone else's", "guard: kept");
    assert!(old.is_file(), "guard");
    let h = harness(m);
    assert!(h.query_by_label_contains("Old names").is_none());
}

/// A file reached through a junction can be a source under another spelling (RF2).
#[cfg(windows)]
#[test]
fn a_file_behind_a_link_is_not_listed() {
    let d = tempfile::tempdir().unwrap();
    let (m, old) = encoded_again(d.path());
    let mut h = open(m);
    assert_eq!(rows(&h), [OLD], "guard");
    let elsewhere = d.path().join("elsewhere");
    let at = old.parent().unwrap().to_owned();
    std::fs::rename(&at, &elsewhere).unwrap();
    crate::command_check::dir_link(&at, &elsewhere);
    look_again(&mut h);
    assert!(h.query_by_label_contains("Old names").is_none());
}

/// A manifest that can't be read ends no search: the next look reads it. It is the one of an old layout, which the export
/// itself does not write.
#[cfg(windows)]
#[test]
fn a_manifest_that_cannot_be_read_is_asked_again() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    sources(d.path(), "a", 40);
    let export = d.path().join("textures/build");
    let mut m = opened_as_the_app(d.path().join("textures"), export.clone());
    export_and_wait(&mut m);
    old_layout(&export);
    export_and_wait(&mut m);
    // A pair of the current layout alone: it must not be offered either while the other manifest can't be read.
    let at = export.join("textures");
    std::fs::create_dir_all(at.join("old")).unwrap();
    std::fs::rename(at.join("g/a_n.dds"), at.join("old/a_n.dds")).unwrap();
    let manifest = at.join("_sdc/manifest.jsonl");
    let lines = String::from_utf8(read(&manifest)).unwrap();
    let lines = lines.replace("\"g/a_n.dds\"", "\"old/a_n.dds\"");
    std::fs::write(&manifest, lines).unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(export.join("_sdc/manifest.jsonl"))
        .unwrap();
    export_and_wait(&mut m);
    let mut h = open_or_not(m);
    assert!(
        h.query_by_label_contains("Old names").is_none(),
        "guard: held"
    );
    drop(held);
    look_again(&mut h);
    toggle(&mut h);
    assert_eq!(rows(&h).len(), 3, "{:?}", rows(&h));
}

fn open_or_not(m: AppModel) -> H {
    let mut h = harness(m);
    if h.query_by_label_contains("Old names (").is_some() {
        toggle(&mut h);
    }
    h
}

/// A JSON file that can't be read may name the old file: nothing is offered until it was read.
#[cfg(windows)]
#[test]
fn a_json_that_cannot_be_read_holds_the_list_back() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    let (m, _) = encoded_again(d.path());
    let json = folder(&m).join("mine.json");
    std::fs::write(&json, "{}").unwrap();
    let mut h = open(m);
    assert_eq!(rows(&h), [OLD], "guard");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&json)
        .unwrap();
    look_again(&mut h);
    assert!(h.query_by_label_contains("Old names").is_none());
    drop(held);
    look_again(&mut h);

    assert_eq!(rows(&h), [OLD]);
}

/// An export of one set says nothing of the others: their old files stay listed.
#[test]
fn an_export_of_another_set_keeps_the_old_file_listed() {
    let d = tempfile::tempdir().unwrap();
    let (m, _) = encoded_again(d.path());
    let mut h = open(m);
    assert_eq!(rows(&h), [OLD], "guard");
    crate::partial_export::export_sets(&mut h.state_mut().0, &["g/u"], "Export set g/u");
    settle(&mut h);
    assert_eq!(rows(&h), [OLD]);
}

/// The project opened again: the look waits for the plan, and then the rows are back.
#[test]
fn a_reopened_project_lists_the_old_file_again() {
    let d = tempfile::tempdir().unwrap();
    let (m, _) = encoded_again(d.path());
    let mut h = open(m);
    assert_eq!(rows(&h), [OLD], "guard");
    let m = &mut h.state_mut().0;
    let root = m.root.clone().unwrap();
    m.open_folder(root);
    settle(&mut h);
    assert_eq!(rows(&h), [OLD]);
}
