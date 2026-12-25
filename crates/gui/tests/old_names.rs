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
    "These files got new names and are still in the export folder. Another mod or mesh may still \
                        use them; delete them yourself when you're sure.";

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

/// Every folder of an Also export, each path below the export folder, and none of them once an export writes the first
/// names again. Catches a list of the main folder alone, and one that asks the window's plan alone, which has no Vanilla
/// paths.
#[test]
fn an_also_export_lists_every_folder() {
    use engine::events::EventKind;
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::also_export::project(d.path());
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    assert!(m.also_on(), "guard: {}", m.status_line);
    export_through(&mut m);
    idle_long(&mut m);
    let next = |m: &mut AppModel, back: bool| {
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
    };
    next(&mut m, false);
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
    next(&mut h.state_mut().0, true);
    h.run();
    assert_eq!(rows(&h), [""; 0], "every first name is written again");
}

/// An old texture's JSON is named while it holds the bytes Tessalith recorded. Catches a JSON named because it is there, and
/// one looked up under another texture.
#[test]
fn an_old_json_is_named_while_nobody_changed_it() {
    let d = tempfile::tempdir().unwrap();
    sources(d.path(), "a", 40);
    sources(d.path(), "u", 90);
    image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgba([(x * 4) as u8, (y * 4) as u8, 90, (40 + x * 2) as u8])
    })
    .save(d.path().join("textures/g/a_m.png"))
    .unwrap();
    let mut m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    let views = sdc_gui::model::sets::views(&m);
    let id = views.iter().find(|v| v.key.ends_with("g/a")).unwrap();
    m.set_cm_export(&id.id.clone(), true);
    idle_long(&mut m);
    export_and_wait(&mut m);
    let json = folder(&m).join("a_m.json");
    assert!(json.is_file(), "guard");
    // Not Tessalith's, so not named.
    std::fs::write(folder(&m).join("a_n.json"), "{}").unwrap();
    rename(&mut m, "a", "head");
    assert_eq!(export_and_wait(&mut m).copied, 3, "guard");
    let mut h = open(m);
    let a_m = "textures/g/a_m.dds: now head_m.dds";
    assert_eq!(rows(&h), [A, &format!("{a_m} · with a_m.json"), A_N]);
    let mut b = read(&json);
    *b.last_mut().unwrap() = b' ';
    std::fs::write(&json, b).unwrap();
    look_again(&mut h);
    assert_eq!(rows(&h), [A, a_m, A_N]);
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

/// Only the rows on screen are laid out, however many there are, and a cut text keeps its button in the window.
#[test]
fn ten_thousand_rows_draw_only_the_visible_ones() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    m.show_tab(BottomTab::Files);
    let row = |i: usize| OldRow {
        path: PathBuf::from(format!("a{i}.dds")),
        shown: format!("textures/{}/a{i:05}.dds", "long_folder_name/".repeat(12)),
        now: format!("now {}.dds · 1.4 MiB", "a_long_new_name_".repeat(12)),
        button: format!("Show in Explorer: a{i:05}"),
    };
    m.old_names.rows = (0..10_000).map(row).collect();
    let mut h = harness(m);
    h.get_by_label("Old names (10000)");
    toggle(&mut h);
    let buttons: Vec<egui::Rect> = h
        .query_all_by_label_contains("Show in Explorer: a")
        .map(|n| n.rect())
        .collect();
    assert!((5..20).contains(&buttons.len()), "{}", buttons.len());
    assert!(buttons.iter().all(|r| r.min.x > 0.0 && r.max.x < 1100.0));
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
