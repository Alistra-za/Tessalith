//! Notes NZ3, NZ4, PA4: the set editor's rows read Slot (with its Match toggle), File, Size, Alpha, Format, Status; the
//! Size combo lists the steps of the texture's own size, each once, and a pick is measured from the texture itself.
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::AppModel;
use serde_json::json;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;
use support::idle;
use support::*;

const ROCK: &str = "landscape/rock01.png";
const NORMAL: &str = "landscape/rock01_normal.png";
const SET: &str = "landscape/rock01";

fn harness_at(m: AppModel, w: f32) -> Harness<'static, AppModel> {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(w, 1200.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.run_steps(4);
    h
}

/// The PBR rock01 set, selected, its diffuse 2048x1024 and its normal 1024x1024.
fn rock(dir: &Path) -> AppModel {
    let mut m = pbr_opened_plain(dir);
    let at = |f: &str| dir.join("textures").join(f);
    image::RgbImage::from_pixel(2048, 1024, image::Rgb([90, 80, 70]))
        .save(at(ROCK))
        .unwrap();
    image::RgbImage::from_pixel(1024, 1024, image::Rgb([128, 128, 255]))
        .save(at(NORMAL))
        .unwrap();
    m.replan();
    idle(&mut m);
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with(SET))
        .unwrap()
        .key
        .clone();
    m.select_set(&key);
    m
}

fn own(m: &AppModel, key: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(key, "resize")
}

fn own_relative(m: &AppModel, key: &str) -> Option<serde_json::Value> {
    m.project
        .as_ref()
        .unwrap()
        .file_value(key, "resize_relative_to")
}

/// The entries of the open size list, top to bottom, and the selected one.
fn entries(h: &Harness<'static, AppModel>) -> (Vec<String>, Option<String>) {
    let mut all: Vec<(f32, String, bool)> = h
        .query_all_by_role(Role::Button)
        .filter_map(|n| {
            let label = n.accesskit_node().label()?;
            let on = n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True);
            let name = label.split(" · ").next().unwrap();
            let step = ["None", "Half", "Quarter", "Eighth"].contains(&name);
            let size = label
                .split_once('×')
                .is_some_and(|(w, _)| w.parse::<u32>().is_ok());
            (step || size).then(|| (n.rect().min.y, label, on))
        })
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let on: Vec<String> = all.iter().filter(|e| e.2).map(|e| e.1.clone()).collect();
    assert!(on.len() <= 1, "{on:?}");
    (
        all.into_iter().map(|e| e.1).collect(),
        on.into_iter().next(),
    )
}

/// Opens the size list of `name`, reads it and closes it.
fn listed(h: &mut Harness<'static, AppModel>, name: &str) -> (Vec<String>, Option<String>) {
    combo(h, name).click();
    h.run();
    let all = entries(h);
    combo(h, name).click();
    h.run();
    all
}

/// Clicks `entry` in the size list of `name` and waits for its plan; the undo steps it made.
fn pick(h: &mut Harness<'static, AppModel>, name: &str, entry: &str) -> u64 {
    let before = h.state().history.pushes;
    combo(h, name).click();
    h.run();
    h.get_by_role_and_label(Role::Button, entry).click();
    h.step();
    let steps = h.state().history.pushes - before;
    idle(h.state_mut());
    h.run_steps(3);
    steps
}

fn combo<'a>(h: &'a Harness<'static, AppModel>, name: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::ComboBox, name)
}

/// The output size the plan gives `key`.
fn planned(m: &mut AppModel, key: &str) -> String {
    let e = m.size_of(key).expect("a size");
    format!("{}×{}", e.width, e.height)
}

/// The natural width of a combo showing `SIZE_W`'s and `SIZE_MIN`'s longest values, in a bare ui with the app's fonts.
#[test]
fn the_size_widths_fit_their_values() {
    use sdc_gui::look::Combo036 as _;
    use sdc_gui::ui::set_editor::{SIZE_MIN, SIZE_W};
    for (text, w) in [("16384×16384", SIZE_W), ("8192×8192", SIZE_MIN)] {
        let out = std::cell::Cell::new(0.0);
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .build_ui(|ui| {
                ui.spacing_mut().combo_width = 0.0;
                let r = egui::ComboBox::from_id_salt("measure")
                    .selected_text(text)
                    .show_ui_036(ui, |_| {})
                    .response
                    .accessible_name("measure");
                out.set(r.rect.width());
            });
        h.run_steps(3);
        let got = out.get();
        assert!(
            got <= w && w <= got + 4.0,
            "{text}: measured {got}, width {w}"
        );
    }
}

#[test]
fn a_failed_plan_allows_picking_the_size_still_shown() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness_at(rock(d.path()), 1600.0);
    h.state_mut().hold_plan_results = true;
    h.state_mut().set_field(ROCK, "resize", json!("half"));
    h.state_mut()
        .set_field(ROCK, "resize_relative_to", json!("slot2"));
    crate::sets_model::fail_the_plan(h.state_mut());
    h.state_mut().hold_plan_results = false;
    h.run_steps(3);
    assert_eq!(own(h.state(), ROCK), Some(json!("half")));
    assert_eq!(pick(&mut h, "Diffuse size", "None · 2048×1024"), 1);
    assert_eq!(own(h.state(), ROCK), Some(json!("none")));
    assert_eq!(own_relative(h.state(), ROCK), Some(json!("self")));
}

#[test]
fn the_size_combo_lists_each_size_and_writes_resize() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness_at(rock(d.path()), 1600.0);
    let size = "Diffuse size";
    assert_eq!(combo(&h, size).value().as_deref(), Some("2048×1024"));
    combo(&h, "Normal size");
    // The floor is 512 px, so Eighth stops where Quarter does: one entry, the smaller reduction.
    let want = ["None · 2048×1024", "Half · 1024×512", "Quarter · 512×256"];
    let (all, on) = listed(&mut h, size);
    assert_eq!(
        (all, on.as_deref()),
        (want.map(String::from).to_vec(), Some(want[0]))
    );
    assert_eq!(pick(&mut h, size, want[0]), 0, "the current size");
    assert_eq!(own(h.state(), ROCK), None);
    assert_eq!(pick(&mut h, size, want[1]), 1);
    assert_eq!(own(h.state(), ROCK), Some(json!("half")));
    assert_eq!(
        own_relative(h.state(), ROCK),
        None,
        "measured from itself already"
    );
    assert_eq!(combo(&h, size).value().as_deref(), Some("1024×512"));
    // A stored Eighth gives the size of Quarter, which is the selected entry, and a pick of it keeps Eighth.
    h.state_mut().set_field(ROCK, "resize", json!("eighth"));
    idle(h.state_mut());
    h.run_steps(3);
    assert_eq!(listed(&mut h, size).1.as_deref(), Some(want[2]));
    assert_eq!(pick(&mut h, size, want[2]), 0);
    assert_eq!(own(h.state(), ROCK), Some(json!("eighth")));
    h.get_by_label("Reset Diffuse size").click();
    h.run();
    assert_eq!(own(h.state(), ROCK), None);
    idle(h.state_mut());
    h.run_steps(3);
    assert!(h.query_by_label("Reset Diffuse size").is_none());
    assert_eq!(combo(&h, size).value().as_deref(), Some("2048×1024"));
}

/// A source with mips is brought to a power of two before it is halved, in the list as in the file.
#[test]
fn a_listed_size_is_rounded_to_a_power_of_two_first() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    image::RgbImage::from_pixel(2000, 900, image::Rgb([90, 80, 70]))
        .save(d.path().join("textures").join(ROCK))
        .unwrap();
    m.replan();
    idle(&mut m);
    let mut h = harness_at(m, 1600.0);
    let (all, on) = listed(&mut h, "Diffuse size");
    assert_eq!(all[..2], ["None · 2048×1024", "Half · 1024×512"]);
    assert_eq!(on.as_deref(), Some("None · 2048×1024"));
    assert_eq!(pick(&mut h, "Diffuse size", "Half · 1024×512"), 1);
    let m = h.state_mut();
    m.export_clicked();
    if m.review.is_some() {
        m.export_from_review();
    }
    idle(m);
    assert_eq!(written(m, ROCK), (1024, 512));
}

/// Every listed size is the one the plan gives after the pick, from each starting value, also where the size is
/// measured from another slot (`resize_relative_to`): the list is the texture's own steps all the same, and the size the
/// plan writes is the selected one.
#[test]
fn every_listed_size_is_what_the_pick_gives() {
    let name = "Normal size";
    let steps = [
        ("None", "1024×1024"),
        ("Half", "512×512"),
        ("Quarter", "256×256"),
        ("Eighth", "128×128"),
    ];
    let want: Vec<String> = steps.map(|(n, s)| format!("{n} · {s}")).to_vec();
    for relative in [None, Some("slot1"), Some("slot2"), Some("slot4")] {
        let d = tempfile::tempdir().unwrap();
        let mut m = rock(d.path());
        m.set_field(NORMAL, "resize_floor", json!(128));
        idle(&mut m);
        let mut h = harness_at(m, 1600.0);
        for mode in ["none", "half", "quarter", "eighth"] {
            for (entry, size) in want.iter().zip(steps.map(|s| s.1)) {
                h.state_mut().set_field(NORMAL, "resize", json!(mode));
                idle(h.state_mut());
                if let Some(r) = relative {
                    h.state_mut()
                        .set_field(NORMAL, "resize_relative_to", json!(r));
                    idle(h.state_mut());
                }
                h.run_steps(3);
                let at = format!("{relative:?}, from {mode}, {entry}");
                let now = planned(h.state_mut(), NORMAL);
                let (all, on) = listed(&mut h, name);
                assert_eq!(all, want, "{at}");
                assert!(on.unwrap().ends_with(&now), "{at}: {now} is selected");
                let wrote = pick(&mut h, name, entry);
                assert_eq!(planned(h.state_mut(), NORMAL), size, "{at}");
                assert_eq!(wrote, u64::from(now != size), "{at}");
                let itself = match relative {
                    Some(_) if wrote == 1 => Some(json!("self")),
                    r => r.map(|r| json!(r)),
                };
                assert_eq!(own_relative(h.state(), NORMAL), itself, "{at}");
            }
        }
    }
}

/// A preset that measures from slot 1 can halve a map more than three times: the size it is written at is an entry of
/// its own, selected. A pick and the reset write both fields as one undo step, and the texture panel's rows say the same.
#[test]
fn a_size_measured_from_slot_1_is_shown_at_its_own_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    let at = |f: &str| d.path().join("textures").join(f);
    image::RgbImage::from_pixel(128, 128, image::Rgb([90, 80, 70]))
        .save(at(ROCK))
        .unwrap();
    m.replan();
    idle(&mut m);
    m.set_preset(Some("cs-compact".into()));
    idle(&mut m);
    m.set_field(NORMAL, "resize_floor", json!(16));
    idle(&mut m);
    let p = &m.item(NORMAL).unwrap().job.as_ref().unwrap().profile;
    assert_eq!(p.resize_reference, Some((128, 128)), "premise");
    open_texture_groups(&mut m);
    let mut h = harness_at(m, 1600.0);
    let size = "Normal size";
    let reset = "Reset Normal size";
    let steps = [
        "None · 1024×1024",
        "Half · 512×512",
        "Quarter · 256×256",
        "Eighth · 128×128",
    ];
    let measured = |h: &mut Harness<'static, AppModel>| {
        let (all, on) = listed(h, size);
        assert_eq!(all[..4], steps);
        assert_eq!(all[4..], ["64×64"]);
        assert_eq!(on.as_deref(), Some("64×64"));
    };
    measured(&mut h);
    assert!(h.query_by_label(reset).is_none(), "nothing of its own");
    assert_eq!(pick(&mut h, size, "64×64"), 0);
    assert_eq!(pick(&mut h, size, steps[1]), 1);
    let both =
        |h: &Harness<'static, AppModel>| (own(h.state(), NORMAL), own_relative(h.state(), NORMAL));
    assert_eq!(both(&h), (Some(json!("half")), Some(json!("self"))));
    let (all, on) = listed(&mut h, size);
    assert_eq!(
        (all, on.as_deref()),
        (steps.map(String::from).to_vec(), Some(steps[1]))
    );
    let set = h.state().selection.clone();
    h.state_mut().select_item(NORMAL);
    h.run_steps(3);
    for (row, value) in [("Resize", "Half"), ("Relative to", "Own size")] {
        assert_eq!(combo(&h, row).value().as_deref(), Some(value));
    }
    h.state_mut().selection = set;
    h.run_steps(3);
    h.state_mut().undo();
    idle(h.state_mut());
    h.run_steps(3);
    assert_eq!(both(&h), (None, None), "one undo step");
    pick(&mut h, size, steps[0]);
    let pushes = h.state().history.pushes;
    h.get_by_label(reset).click();
    h.step();
    assert_eq!(h.state().history.pushes, pushes + 1);
    assert_eq!(both(&h), (None, None));
    idle(h.state_mut());
    h.run_steps(3);
    measured(&mut h);
    assert!(h.query_by_label(reset).is_none());
    // The reset also clears a Relative to of its own alone.
    h.state_mut()
        .set_field(NORMAL, "resize_relative_to", json!("self"));
    idle(h.state_mut());
    h.run_steps(3);
    h.get_by_label(reset).click();
    h.step();
    assert_eq!(both(&h), (None, None));
}

/// (width, height) in the header of the DDS `item` was written as.
fn written(m: &AppModel, item: &str) -> (u32, u32) {
    let out = &m.item(item).unwrap().job.as_ref().unwrap().output;
    let b = std::fs::read(out).unwrap_or_else(|e| panic!("{out:?}: {e}"));
    let f = engine::dds::read_dds(&b).unwrap();
    (f.width, f.height)
}

/// What the closed row and the list say for an item is the size in the header of the file written, where the size does not
/// come from the item's own file alone: a pack of unequal sources, and a `resize_relative_to` slot with no map, a kept
/// `.dds` and a cube (whose faces count, not its file). The list's sizes are the item's own all the same.
#[test]
fn a_listed_size_is_the_size_of_the_written_file() {
    use engine::config::{ResizeMode, Subtype};
    use sdc_gui::model::Answer;
    const ALONE: &str = "arch/alone_n.png";
    const KEPT: &str = "arch/kept_n.png";
    const METAL: &str = "arch/metal_n.png";
    const CUBE: &str = "arch/metal_e.png";
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures/arch");
    std::fs::create_dir_all(&t).unwrap();
    for n in ["alone_n.png", "kept_n.png", "metal_n.png"] {
        image::RgbImage::from_pixel(256, 256, image::Rgb([128, 128, 255]))
            .save(t.join(n))
            .unwrap();
    }
    image::RgbImage::from_fn(384, 64, |x, _| image::Rgb([(x % 256) as u8, 9, 9]))
        .save(t.join("metal_e.png"))
        .unwrap();
    let desc = engine::dds::DdsDesc {
        width: 128,
        height: 128,
        format: engine::config::Format::Bc1,
        srgb: false,
        header: engine::dds::ResolvedHeader::Legacy,
    };
    let data = vec![[0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0].repeat(32 * 32)];
    std::fs::write(
        t.join("kept.dds"),
        engine::dds::dds_bytes(&desc, &data).unwrap(),
    )
    .unwrap();
    let mut m = pbr_opened_plain(d.path());
    for (n, side, v) in [
        ("rock01_roughness.png", 256, 120),
        ("rock01_ao.png", 512, 200),
    ] {
        image::GrayImage::from_pixel(side, side, image::Luma([v]))
            .save(d.path().join("textures/landscape").join(n))
            .unwrap();
    }
    m.replan();
    idle(&mut m);
    let pack = m
        .items
        .iter()
        .find(|i| i.key.ends_with("rock01_rmaos"))
        .expect("the packed output")
        .key
        .clone();
    m.decide(CUBE, Answer::Subtype(Subtype::Cubemap));
    idle(&mut m);
    m.set_field(CUBE, "cubemap.layout", json!("hstrip"));
    idle(&mut m);
    for (k, slot) in [(ALONE, "slot1"), (KEPT, "slot1"), (METAL, "slot5")] {
        m.decide(k, Answer::Subtype(Subtype::Normal));
        idle(&mut m);
        m.set_field(k, "resize_relative_to", json!(slot));
        idle(&mut m);
    }
    let all = [pack.as_str(), ALONE, KEPT, METAL];
    for k in all {
        m.set_field(k, "resize_floor", json!(32));
        idle(&mut m);
        let j = m.item(k).unwrap().job.as_ref().unwrap();
        assert_eq!(j.status, engine::policy::JobStatus::Ready, "{k}");
    }
    // The header reader has landed: `size_of` is what the closed row shows.
    let closed = |m: &mut AppModel, k: &str| {
        let start = std::time::Instant::now();
        loop {
            if let Some(e) = m.size_of(k) {
                return (e.width, e.height);
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{k}: no size");
            idle(m);
        }
    };
    // 512 halves; 256 halves on its own; half of 128 is 64; half of a 64 px face is 32.
    let measured = [256, 128, 64, 32].map(|n| (n, n));
    // Their own steps: the pack's canvas is 512, the normals are 256.
    let steps = [(512, 256), (256, 128), (256, 128), (256, 128)];
    for (k, (none, half)) in all.iter().zip(steps) {
        closed(&mut m, k);
        let listed = [ResizeMode::None, ResizeMode::Half].map(|mode| m.resized_to(k, mode));
        assert_eq!(listed, [Some((none, none)), Some((half, half))], "{k}");
    }
    for (mode, want) in [
        (None, measured),
        (Some(ResizeMode::None), steps.map(|s| (s.0, s.0))),
        (Some(ResizeMode::Half), steps.map(|s| (s.1, s.1))),
    ] {
        for k in all {
            match mode {
                None => m.set_field(k, "resize", json!("half")),
                Some(mode) => m.set_own_size(k, mode),
            }
            idle(&mut m);
        }
        m.export_clicked();
        if m.review.is_some() {
            m.export_from_review();
        }
        idle(&mut m);
        for (k, want) in all.into_iter().zip(want) {
            assert_eq!(written(&m, k), want, "{k} {mode:?}");
            assert_eq!(closed(&mut m, k), want, "{k} {mode:?}, the closed row");
        }
    }
}

/// Writes `value` into the `[files]` table spelled exactly `table`, and plans it.
fn write(m: &mut AppModel, table: &str, field: &str, value: serde_json::Value) {
    let p = m.project.as_mut().unwrap();
    p.set_exact_file_value(table, field, &value);
    m.replan();
    idle(m);
}

fn packed(m: &AppModel, end: &str) -> String {
    let i = m.items.iter().find(|i| i.key.ends_with(end));
    i.unwrap_or_else(|| panic!("no {end}")).key.clone()
}

/// A packed output's key has no extension, so the dot in `rock.v2_rmaos` is part of its name: the table of `rock` is
/// another texture's, which the reset neither shows nor clears.
#[test]
fn a_packed_size_reset_leaves_another_textures_table_alone() {
    const OTHER: &str = "landscape/rock";
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    for n in ["rock.v2.png", "rock.v2_roughness.png", "rock.png"] {
        image::RgbImage::from_pixel(64, 64, image::Rgb([90, 90, 90]))
            .save(d.path().join("textures/landscape").join(n))
            .unwrap();
    }
    m.replan();
    idle(&mut m);
    let set = m.sets.iter().find(|s| s.key.ends_with("landscape/rock.v2"));
    let set = set.expect("the set").key.clone();
    m.set_shader(&set, Some(engine::shader::Shader::Pbr.into()));
    idle(&mut m);
    let pack = packed(&m, "rock.v2_rmaos");
    write(&mut m, OTHER, "resize_relative_to", json!("slot2"));
    assert!(!m.row_owns(&pack).resize, "another texture's setting");
    write(&mut m, &pack, "resize", json!("half"));
    assert!(m.row_owns(&pack).resize);
    let text = |m: &AppModel| m.project.as_ref().unwrap().exact_file_entry_text(OTHER);
    let before = text(&m);
    assert!(before.is_some());
    m.clear_own_size(&pack);
    idle(&mut m);
    assert_eq!(text(&m), before);
    assert_eq!(
        m.project.as_ref().unwrap().exact_file_entry_text(&pack),
        None
    );
    assert!(!m.row_owns(&pack).resize);
}

/// The engine also reads a packed output's table under its virtual file name, after the one without the extension: a
/// pick and the reset reach the table that decides.
#[test]
fn a_packed_size_pick_beats_its_full_name_table() {
    use engine::config::ResizeMode;
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    image::GrayImage::from_pixel(512, 512, image::Luma([120]))
        .save(d.path().join("textures/landscape/rock01_roughness.png"))
        .unwrap();
    image::GrayImage::from_pixel(512, 512, image::Luma([200]))
        .save(d.path().join("textures/landscape/rock01_ao.png"))
        .unwrap();
    let pack = packed(&m, "rock01_rmaos");
    let full = format!("{pack}.png");
    write(&mut m, &pack, "resize_floor", json!(32));
    write(&mut m, &full, "resize", json!("quarter"));
    assert_eq!(planned(&mut m, &pack), "128×128", "premise");
    assert!(m.row_owns(&pack).resize);
    m.set_own_size(&pack, ResizeMode::Half);
    idle(&mut m);
    assert_eq!(planned(&mut m, &pack), "256×256");
    m.export_clicked();
    if m.review.is_some() {
        m.export_from_review();
    }
    idle(&mut m);
    assert_eq!(written(&m, &pack), (256, 256));
    m.clear_own_size(&pack);
    idle(&mut m);
    assert_eq!(planned(&mut m, &pack), "512×512");
    assert!(!m.row_owns(&pack).resize);
}

const BIG: &str = "landscape/Big.png";

/// `Big.png` and an aliased `big.tga`, which share the table `landscape/big`, with `size` in it.
fn big(dir: &Path, size: &str) -> AppModel {
    let mut m = rock(dir);
    for n in ["Big.png", "big.tga"] {
        image::RgbImage::from_pixel(64, 64, image::Rgb([90, 80, 70]))
            .save(dir.join("textures/landscape").join(n))
            .unwrap();
    }
    append(
        &mut m,
        dir,
        &format!(
            "[files.\"landscape/big\"]\n{size}\nsubtype = \"diffuse\"\n\
             [inputs.\"landscape/big.tga\"]\nas = \"pbr/copper.tga\"\n"
        ),
    );
    assert!(m.item("landscape/big.tga").is_some(), "premise: two inputs");
    m
}

/// Adds `more` to the saved `sdc.toml` and opens it again.
fn append(m: &mut AppModel, dir: &Path, more: &str) {
    m.save().unwrap();
    let toml = dir.join("textures/sdc.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, format!("{text}\n{more}")).unwrap();
    m.reload_documents();
    idle(m);
}

/// A later shared table stops a pick only where it overrides what the pick writes: a `resize`, or a reference other than
/// the texture itself.
#[test]
fn a_shared_table_that_only_says_self_leaves_the_size_to_be_picked() {
    use engine::config::ResizeMode;
    for (size, taken) in [
        ("resize_relative_to = \"self\"", true),
        ("resize_relative_to = \"slot2\"", false),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = big(d.path(), size);
        m.set_own_size(BIG, ResizeMode::Half);
        idle(&mut m);
        let got = m.item(BIG).unwrap().job.as_ref().unwrap().profile.resize;
        assert_eq!(got == ResizeMode::Half, taken, "{size}");
    }
}

/// A packed output whose name a source also has answers to no `[files]` name of its own, and there is no table to send
/// the user to.
#[test]
fn a_size_with_no_table_name_of_its_own_names_no_table() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    let at = |n: &str| d.path().join("textures/landscape").join(n);
    for n in ["rock01_roughness.png", "rock01_ao.png"] {
        std::fs::remove_file(at(n)).unwrap();
    }
    image::RgbaImage::from_pixel(64, 64, image::Rgba([120, 0, 200, 255]))
        .save(at("rock01_rmaos.png"))
        .unwrap();
    image::GrayImage::from_fn(64, 64, |x, _| image::Luma([(x * 4) as u8]))
        .save(at("rock01_specular.png"))
        .unwrap();
    m.replan();
    idle(&mut m);
    let pack = packed(&m, "rock01_rmaos");
    assert!(m.item(&format!("{pack}.png")).is_some(), "premise");
    let before = m.project.as_ref().unwrap().text();
    m.set_own_size(&pack, engine::config::ResizeMode::Half);
    assert_eq!(m.project.as_ref().unwrap().text(), before);
    let mut h = harness_at(m, 1600.0);
    let c = combo(&h, "RMAOS size");
    assert!(c.accesskit_node().is_disabled());
    c.hover();
    h.run_steps(3);
    h.get_by_label("sdc.toml has no name for this texture alone, so a size set here would change another texture too.");
}

/// A pick that has to write the virtual file name leaves a setting that counts: Problems does not offer it for removal as
/// one that names no file.
#[test]
fn a_size_written_under_the_virtual_name_is_no_unmatched_entry() {
    use engine::config::{ResizeMode, Subtype};
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    image::RgbImage::from_pixel(64, 64, image::Rgb([120, 0, 200]))
        .save(d.path().join("textures/landscape/rock01_rmaos.tga"))
        .unwrap();
    append(
        &mut m,
        d.path(),
        "[inputs.\"landscape/rock01_rmaos.tga\"]\nas = \"pbr/copper_rmaos.tga\"\n",
    );
    let pack = packed(&m, "rock01_rmaos");
    let twin = m.item("landscape/rock01_rmaos.tga").expect("premise");
    assert_eq!(twin.job.as_ref().unwrap().profile.subtype, Subtype::Rmaos);
    m.set_own_size(&pack, ResizeMode::Half);
    idle(&mut m);
    let full = format!("{pack}.png");
    let held = |m: &AppModel| m.project.as_ref().unwrap().exact_file_entry_text(&full);
    assert!(held(&m).is_some_and(|t| t.contains("half")), "{full}");
    let got = m.item(&pack).unwrap().job.as_ref().unwrap().profile.resize;
    assert_eq!(got, ResizeMode::Half);
    assert_eq!(m.unmatched_keys, Vec::<String>::new());
    write(
        &mut m,
        "landscape/nothing_rmaos.png",
        "resize",
        json!("half"),
    );
    assert_eq!(m.unmatched_keys, ["landscape/nothing_rmaos.png"]);
}

/// The engine applies `[files]` tables in key order, so a lower-case table that two textures share comes after the own
/// table of `Big.png`: a pick would change nothing, and is off with the reason.
#[test]
fn a_size_that_a_shared_table_decides_is_off_with_the_reason() {
    const WHY: &str = "A [files] table in sdc.toml that also matches another texture decides this size. Change it there.";
    let d = tempfile::tempdir().unwrap();
    let mut m = big(d.path(), "resize = \"none\"");
    let set = m.item(BIG).unwrap().set_key.clone().expect("its set");
    m.select_set(&set);
    let before = m.project.as_ref().unwrap().text();
    m.set_own_size(BIG, engine::config::ResizeMode::Half);
    assert_eq!(m.project.as_ref().unwrap().text(), before);
    assert!(!m.row_owns(BIG).resize, "the shared table is not its own");
    let mut h = harness_at(m, 1600.0);
    let c = combo(&h, "Diffuse size");
    assert!(c.accesskit_node().is_disabled());
    c.hover();
    h.run_steps(3);
    h.get_by_label(WHY);
}

/// A pack whose canvas the plan does not know shows no size, never the first source's.
#[test]
fn a_pack_of_unknown_size_lists_plain_labels() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    let pack = m
        .items
        .iter()
        .find(|i| i.key.ends_with("rock01_rmaos"))
        .unwrap()
        .key
        .clone();
    assert!(m.size_of(&pack).is_some());
    let i = m.items.iter_mut().find(|i| i.key == pack).unwrap();
    i.job.as_mut().unwrap().offer.canvas = None;
    m.invalidate_views();
    assert_eq!(m.size_of(&pack), None);
    let mut h = harness_at(m, 1600.0);
    combo(&h, "RMAOS size").click();
    h.run();
    for l in ["None", "Half", "Quarter", "Eighth"] {
        assert!(h.query_all_by_label(l).count() >= 1, "{l}");
    }
}

/// Complex grass is written at its own size: a value that would shrink it is off with the engine's reason and no size,
/// and None and the reset stay, so a `resize` set elsewhere can be undone here.
#[test]
fn complex_grass_lists_only_the_sizes_the_engine_takes() {
    const GRASS: &str = "plants/g.png";
    const WHY: &str = "complex_grass is written as BC7 UNORM at its own size (resize would have to run on each half)";
    let d = tempfile::tempdir().unwrap();
    crate::complex_grass::grass_png(&d.path().join("textures").join(GRASS), 64);
    let mut m = opened(d.path());
    let set = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.members.iter().any(|k| k == GRASS))
        .expect("the set")
        .clone();
    m.set_shader(&set.id, Some(engine::shader::Shader::ComplexGrass.into()));
    idle(&mut m);
    // 64x128: one halving stays at the floor, so Half, Quarter and Eighth all shrink it once.
    for (f, v) in [("resize_floor", json!(64)), ("resize", json!("half"))] {
        m.set_field(GRASS, f, v);
        idle(&mut m);
    }
    let job = m.item(GRASS).unwrap().job.as_ref().unwrap();
    assert!(
        job.warnings.iter().any(|w| w.message == WHY),
        "premise: the engine refuses it: {:?}",
        job.warnings
    );
    m.select_set(&set.key);
    let mut h = harness_at(m, 1600.0);
    combo(&h, "Diffuse size").click();
    h.run();
    for l in ["Half", "Quarter", "Eighth"] {
        let n = h
            .query_all_by_label(l)
            .find(|n| n.accesskit_node().role() == Role::Button)
            .unwrap_or_else(|| panic!("{l} is listed"));
        assert!(n.accesskit_node().is_disabled(), "{l}");
        n.hover();
        h.run_steps(3);
        h.get_by_label(WHY);
    }
    h.get_by_label("None · 64×128").click();
    h.run();
    assert_eq!(
        h.state()
            .project
            .as_ref()
            .unwrap()
            .file_value(GRASS, "resize"),
        Some(json!("none"))
    );
    idle(h.state_mut());
    h.run_steps(3);
    h.get_by_label("Reset Diffuse size").click();
    h.run();
    assert_eq!(
        h.state()
            .project
            .as_ref()
            .unwrap()
            .file_value(GRASS, "resize"),
        None
    );
    // Over the floor nothing shrinks, so nothing is refused.
    idle(h.state_mut());
    h.state_mut().set_field(GRASS, "resize_floor", json!(512));
    idle(h.state_mut());
    h.run_steps(3);
    let (all, on) = listed(&mut h, "Diffuse size");
    assert_eq!(all, ["None · 64×128"], "every step stops at its own size");
    assert_eq!(on.as_deref(), Some("None · 64×128"));
}

const GRASS: &str = "plants/g.png";

/// Complex grass `w` wide whose Half, refused, is measured from a normal of side `near`, and its set selected.
fn refused_grass(dir: &Path, w: u32, near: u32) -> AppModel {
    use sdc_gui::model::Answer;
    const NEAR: &str = "plants/g_n.png";
    crate::complex_grass::grass_png(&dir.join("textures").join(GRASS), w);
    image::RgbImage::from_pixel(near, near, image::Rgb([128, 128, 255]))
        .save(dir.join("textures").join(NEAR))
        .unwrap();
    let mut m = opened(dir);
    m.decide(NEAR, Answer::Subtype(engine::config::Subtype::Normal));
    idle(&mut m);
    let set = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.members.iter().any(|k| k == GRASS))
        .expect("the set")
        .clone();
    m.set_shader(&set.id, Some(engine::shader::Shader::ComplexGrass.into()));
    idle(&mut m);
    for (f, v) in [
        ("resize_floor", json!(64)),
        ("resize_relative_to", json!("slot2")),
        ("resize", json!("half")),
    ] {
        m.set_field(GRASS, f, v);
        idle(&mut m);
    }
    let p = &m.item(GRASS).unwrap().job.as_ref().unwrap().profile;
    assert_eq!(p.resize_reference, Some((near, near)), "premise");
    assert!(refused(&m), "premise");
    m.select_set(&set.key);
    m
}

fn refused(m: &AppModel) -> bool {
    let job = m.item(GRASS).unwrap().job.as_ref().unwrap();
    job.warnings
        .iter()
        .any(|w| w.message.contains("at its own size"))
}

/// Measured from a small map, the refused Half gives a size below Eighth: that size is no entry beside the selected Half.
#[test]
fn a_refused_size_is_the_one_selected_entry() {
    let d = tempfile::tempdir().unwrap();
    let mut m = refused_grass(d.path(), 1024, 64);
    assert_eq!(planned(&mut m, GRASS), "32×64", "premise");
    let mut h = harness_at(m, 1600.0);
    let (all, on) = listed(&mut h, "Diffuse size");
    assert_eq!(all, ["None · 1024×2048", "Half", "Quarter", "Eighth"]);
    assert_eq!(on.as_deref(), Some("Half"));
}

/// A refused Half measured from a larger map leaves the grass at its own size, the size None gives: None can still be
/// picked, which ends the refusal.
#[test]
fn a_refused_size_leaves_none_to_be_picked() {
    let d = tempfile::tempdir().unwrap();
    let mut m = refused_grass(d.path(), 64, 512);
    assert_eq!(planned(&mut m, GRASS), "64×128", "premise");
    let mut h = harness_at(m, 1600.0);
    assert_eq!(pick(&mut h, "Diffuse size", "None · 64×128"), 1);
    assert_eq!(own(h.state(), GRASS), Some(json!("none")));
    assert!(!refused(h.state()));
    assert_eq!(
        listed(&mut h, "Diffuse size").1.as_deref(),
        Some("None · 64×128")
    );
}

/// The rows ask the document nothing on a frame where nothing changed: a packed output with no `[files]` entry made each
/// frame walk every key twice. The reset still follows an edit at once.
#[test]
fn settled_rows_walk_no_files_keys() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness_at(rock(d.path()), 1600.0);
    let packed = combo(&h, "RMAOS size");
    assert!(
        packed.rect().height() > 0.0,
        "guard: the packed row is drawn"
    );
    h.run_steps(2);
    let before = sdc_gui::project::key_walks();
    h.run_steps(5);
    assert_eq!(sdc_gui::project::key_walks() - before, 0);
    h.state_mut().set_field(ROCK, "resize", json!("half"));
    h.step();
    h.get_by_label("Reset Diffuse size");
}

/// The combo is off while the plan runs and on a read-only `sdc.toml`, with the texture panel's reasons.
#[test]
fn the_size_combo_waits_and_locks_as_the_texture_panel_does() {
    for read_only in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = rock(d.path());
        if read_only {
            support::make_unusable(&mut m);
        } else {
            m.set_field(ROCK, "resize", json!("half"));
            assert!(m.plan_wait());
        }
        let why = m.fix_off().expect("edits are off");
        let mut h = harness_at(m, 1600.0);
        let c = combo(&h, "Diffuse size");
        assert!(c.accesskit_node().is_disabled());
        c.hover();
        h.run_steps(3);
        h.get_by_label(&why);
    }
}

/// A size no one could read shows the texture panel's words, whole on hover, and lists the values without sizes. Where
/// the texture is measured from a slot its own step is unknown too, so no value is selected and Half can be picked.
#[test]
fn an_unread_size_says_so() {
    unread_size(None);
    unread_size(Some("slot2"));
}

fn unread_size(relative: Option<&str>) {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    if let Some(r) = relative {
        for (f, v) in [("resize", "half"), ("resize_relative_to", r)] {
            m.set_field(ROCK, f, json!(v));
            idle(&mut m);
        }
    }
    m.sizes.clear_folder();
    m.session = None;
    m.sizes.reader = Some(|_| None);
    let mut h = harness_at(m, 1600.0);
    let start = std::time::Instant::now();
    while h.state().sizes.dims_len() == 0 && start.elapsed() < Duration::from_secs(60) {
        idle(h.state_mut());
        h.step();
    }
    h.run_steps(3);
    const TEXT: &str = "Output size unknown: the source size could not be read.";
    let c = combo(&h, "Diffuse size");
    assert_eq!(c.value().as_deref(), Some(TEXT));
    assert!(painted_cut(&h, c.rect()));
    c.hover();
    h.run_steps(3);
    h.get_by_label(TEXT);
    let (all, on) = listed(&mut h, "Diffuse size");
    assert_eq!(all, ["None", "Half", "Quarter", "Eighth"]);
    assert_eq!(on.as_deref(), relative.is_none().then_some("None"));
    if relative.is_some() {
        assert_eq!(pick(&mut h, "Diffuse size", "Half"), 1);
        assert_eq!(own_relative(h.state(), ROCK), Some(json!("self")));
    }
}

/// `rock` with the widest rows: a pinned slot 8 (the longest title) and a fill of its own.
fn fullest(dir: &Path) -> AppModel {
    let mut m = rock(dir);
    let packed = m
        .items
        .iter()
        .find(|i| i.key.ends_with("rock01_rmaos"))
        .expect("the packed output")
        .key
        .clone();
    m.set_pack_fill(&packed, engine::config::RawMap::Specular, Some(200));
    idle(&mut m);
    m.set_slot_lock("landscape/rock01", 8, true).unwrap();
    idle(&mut m);
    m
}

/// Slot, thumbnail, File, Size, Alpha, Format, Status, under their headings, at every width that holds one line; no control
/// of a row overlaps another or the status dot. The narrower layouts: `side_columns`.
#[test]
fn the_columns_stand_in_order_and_clear_of_each_other() {
    // 1520: the rows are just wide enough for one-line titles (`WIDE_ROWS`).
    for w in [ONE_LINE, 1520.0, 1600.0] {
        let d = tempfile::tempdir().unwrap();
        let mut m = fullest(d.path());
        m.set_alpha(ROCK, engine::config::AlphaPolicy::Blend);
        idle(&mut m);
        m.set_field(ROCK, "resize", json!("half"));
        idle(&mut m);
        let mut h = harness_at(m, w);
        h.run_steps(4);
        let centre = sdc_gui::ui::centre_rect(&h.ctx)
            .unwrap()
            .intersect(h.ctx.content_rect());
        let one = |role, l: &str| h.get_by_role_and_label(role, l).rect();
        let diffuse = [
            slot_rect(&h, "Diffuse"),
            one(Role::Image, "Diffuse thumbnail"),
            one(Role::ComboBox, "Diffuse size"),
            slot_alpha(&h),
            one(Role::ComboBox, "Diffuse format"),
        ];
        use sdc_gui::ui::set_editor::{SIZE_MIN, SIZE_W};
        let size_w = if w >= 1520.0 { SIZE_W } else { SIZE_MIN };
        assert!(
            (diffuse[2].width() - size_w).abs() <= 0.5,
            "{w}: {diffuse:?}"
        );
        for p in diffuse.windows(2) {
            assert!(p[0].max.x <= p[1].min.x, "{w}: {p:?} in order");
        }
        // The Slot column is as wide as its longest title.
        let thumb = diffuse[1];
        let longest = [
            "Emissive (slot 3)",
            "Coat normal / Fuzz (slot 7)",
            "🔒 Subsurface / Coat diffuse (slot 8)",
        ]
        .map(|l| slot_rect(&h, l).max.x)
        .into_iter()
        .fold(0.0, f32::max);
        assert!(
            (thumb.min.x - longest - 4.0).abs() <= 1.0,
            "{w}: the widest title ends at {longest}, the thumbnail {thumb:?}"
        );
        // Headings over their columns.
        for (l, r) in [
            ("Size", diffuse[2]),
            ("Alpha", diffuse[3]),
            ("Format", diffuse[4]),
        ] {
            let head = h.query_all_by_label(l).map(|n| n.rect()).find(|q| {
                centre.contains_rect(*q) && q.max.y <= r.min.y && (q.min.x - r.min.x).abs() <= 1.0
            });
            assert!(head.is_some(), "{w}: the {l} heading over {r:?}");
        }
        // No two controls of the rows overlap, and every one ends inside the centre.
        let end = one(Role::Button, "Slot commands…").min.y;
        let mut all: Vec<(String, egui::Rect)> = vec![];
        for role in [Role::Button, Role::ComboBox, Role::SpinButton, Role::Image] {
            all.extend(h.query_all_by_role(role).filter_map(|n| {
                let r = n.rect();
                let name = n.accesskit_node().label().unwrap_or_default();
                (r.min.x >= centre.min.x && r.min.y >= thumb.min.y - 1.0 && r.max.y <= end)
                    .then_some((name, r))
            }));
        }
        assert!(all.len() > 12, "{w}: {all:?}");
        // The packed row's channel names, which stand in the Alpha column.
        let alpha = diffuse[3];
        for name in ["roughness", "metallic", "AO", "specular"] {
            let r = h.get_by_role_and_label(Role::Label, name).rect();
            assert!(
                alpha.min.x <= r.min.x && r.max.x <= alpha.max.x + 4.0,
                "{w}: {name} {r:?} in the Alpha column {alpha:?}"
            );
            all.push((format!("{name} name"), r));
        }
        for (i, (a, ra)) in all.iter().enumerate() {
            assert!(
                ra.max.x <= centre.max.x - 8.0,
                "{w}: {a} {ra:?} in {centre:?}"
            );
            for (b, rb) in &all[i + 1..] {
                let over = ra.intersect(*rb);
                assert!(
                    over.width() <= 0.5 || over.height() <= 0.5,
                    "{w}: {a:?} {ra:?} overlaps {b:?} {rb:?}"
                );
            }
        }
        // Two controls of the rows never share a name.
        let mut names: Vec<&String> = all
            .iter()
            .map(|a| &a.0)
            .filter(|n| *n != "Assign…")
            .collect();
        names.sort();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "{w}: unique names {names:?}");
    }
}

/// The narrowest window whose fullest rows stand on one line.
const ONE_LINE: f32 = 1350.0;

/// At `ONE_LINE` the fullest rows (a fill's ↺, the alpha combo) leave the File cell its least width: the Format cell is
/// as wide as its fill lines, whose names take no room in it.
#[test]
fn the_narrowest_one_line_rows_leave_room_for_the_file_names() {
    let d = tempfile::tempdir().unwrap();
    let h = harness_at(fullest(d.path()), ONE_LINE);
    let reset = h.get_by_label("Reset specular fill").rect();
    let format = combo(&h, "RMAOS format").rect();
    let used = reset.max.x - format.min.x;
    // `FILL_LINE_W`, which decides the layout.
    assert!((150.0..=154.0).contains(&used), "Format is {used} px wide");
    let thumb = h
        .get_by_role_and_label(Role::Image, "Diffuse thumbnail")
        .rect();
    let file = combo(&h, "Diffuse size").rect().min.x - thumb.max.x - 8.0;
    // `FILE_MIN`, and what "Diffuse" leaves of the 108 px a wrapped title may take.
    assert!(
        (100.0..=110.0).contains(&file),
        "the File cell is {file} px wide"
    );
}

/// The steel set, selected, with an Environment Map mask and a second diffuse: two members no slot row shows.
fn steel_with_extras(dir: &Path) -> AppModel {
    steel_with(dir, &["armor/worn.png"])
}

/// The steel set, selected, with an Environment Map mask and the diffuses `extra`.
fn steel_with(dir: &Path, extra: &[&str]) -> AppModel {
    let mut files = vec!["armor/steel.png", "armor/steel_n.png", "armor/steel_m.png"];
    files.extend(extra);
    let mut toml = String::from("[files.\"armor/steel_m.png\"]\nsubtype = \"envmask\"\n");
    for f in extra {
        let _ = write!(toml, "[files.\"{f}\"]\nsubtype = \"diffuse\"\n");
    }
    let mut m = textures_fixture(dir, &files, &toml);
    m.edit_docs("t", None, true, |_, s| {
        for f in extra {
            s.add_member("armor/steel", f);
        }
    });
    idle(&mut m);
    let v = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == "armor/steel")
        .expect("the steel set");
    assert_eq!(v.members.len(), files.len(), "premise: {:?}", v.members);
    m.select_set(&v.key);
    m
}

/// Note RJ17: a member no slot row shows (the Environment Map mask, a second diffuse) has its Size and Format under the
/// rows, a diffuse its Alpha too, and they write that texture. Catches a list of the packed members only, controls that
/// write the slot row's texture, and a shown member listed again.
#[test]
fn a_member_without_a_slot_row_has_its_controls_under_the_rows() {
    const MASK: &str = "armor/steel_m.png";
    let d = tempfile::tempdir().unwrap();
    let mut h = harness_at(steel_with_extras(d.path()), 1600.0);
    let combos = |h: &Harness<'static, AppModel>, part: &str| -> Vec<String> {
        h.query_all_by_role(Role::ComboBox)
            .filter_map(|n| n.accesskit_node().label())
            .filter(|l| l.contains(part))
            .collect()
    };
    assert_eq!(
        combos(&h, " size"),
        [
            "Diffuse size",
            "Normal size",
            "steel_m.png size",
            "worn.png size"
        ]
    );
    assert_eq!(
        combos(&h, " format"),
        [
            "Diffuse format",
            "Normal format",
            "steel_m.png format",
            "worn.png format"
        ]
    );
    let alpha = combos(&h, " alpha type: ");
    assert_eq!(alpha.len(), 2, "{alpha:?}");
    assert!(alpha[1].starts_with("worn.png alpha type: "), "{alpha:?}");
    h.state_mut()
        .set_field(MASK, "resize_floor", serde_json::json!(16));
    idle(h.state_mut());
    h.run_steps(3);
    assert_eq!(pick(&mut h, "steel_m.png size", "Half · 32×32"), 1);
    assert_eq!(own(h.state(), MASK), Some(json!("half")));
    assert_eq!(own(h.state(), "armor/steel.png"), None);
    h.get_by_label("Reset steel_m.png size").click();
    h.step();
    idle(h.state_mut());
    assert_eq!(own(h.state(), MASK), None);
}

/// The dropdown whose name begins with `start`.
fn combo_from<'a>(h: &'a Harness<'_, AppModel>, start: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::ComboBox)
        .find(|n| {
            let name = n.accesskit_node().label();
            name.is_some_and(|l| l.starts_with(start))
        })
        .unwrap_or_else(|| panic!("no dropdown {start}"))
}

/// Note RJ17: the Format and Alpha of a second diffuse under the rows write that texture, and Alpha's reset takes back that
/// texture's, not the one in the Diffuse row. In a small window, where the centre scrolls and its bar floats over the
/// right edge: the wheel brings the controls up and a real click opens each. Catches a control wired to the slot's own
/// texture and a click the bar takes.
#[test]
fn a_second_diffuses_controls_write_it_in_a_small_window() {
    const WORN: &str = "armor/worn.png";
    const STEEL: &str = "armor/steel.png";
    let d = tempfile::tempdir().unwrap();
    // Three more above it, so that it starts below the window.
    let extra = [
        "armor/tint1.png",
        "armor/tint2.png",
        "armor/tint3.png",
        WORN,
    ];
    let mut h = harness_at(steel_with(d.path(), &extra), 960.0);
    h.set_size(egui::vec2(960.0, 600.0));
    h.run_steps(4);
    let text = |h: &Harness<'static, AppModel>| h.state().project.as_ref().unwrap().text();
    let own = |h: &Harness<'static, AppModel>, key: &str, f: &str| {
        h.state().project.as_ref().unwrap().file_value(key, f)
    };
    let before = text(&h);
    let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
    let format = "worn.png format";
    let at = combo_from(&h, format).rect();
    assert!(
        at.bottom() > centre.bottom(),
        "premise: scrolled off {at:?}"
    );
    for (field, start, entry, value, reset) in [
        ("format", format, "RGB8 ", json!("rgb8"), None),
        (
            "alpha.policy",
            "worn.png alpha type: ",
            "Cutout",
            json!("cutout"),
            Some("Reset worn.png alpha"),
        ),
    ] {
        // Room below for the reset the pick brings.
        let band = (centre.top(), centre.bottom() - 40.0);
        support::wheel_to(&mut h, centre.center(), band, start, |h| {
            Some(combo_from(h, start).rect())
        });
        combo_from(&h, start).click();
        h.run_steps(4);
        h.query_all_by_role(Role::Button)
            .find(|n| {
                let name = n.accesskit_node().label();
                name.is_some_and(|l| l.starts_with(entry))
            })
            .unwrap_or_else(|| panic!("no {entry} in the list"))
            .click();
        h.run_steps(4);
        idle(h.state_mut());
        h.run_steps(4);
        assert_eq!(own(&h, WORN, field), Some(value), "{start}");
        assert_eq!(own(&h, STEEL, field), None, "{start}");
        match reset {
            Some(name) => h.get_by_label(name).click(),
            // A set's Format has no reset, on a slot row either.
            None => h.state_mut().undo(),
        }
        h.run_steps(4);
        idle(h.state_mut());
        h.run_steps(4);
        assert_eq!(text(&h), before, "{start}");
    }
}

/// Note RJ17: a raw map packed into a member writes no file, so it is not listed. Catches a list of every member that
/// no slot row shows.
#[test]
fn a_raw_map_is_not_listed_under_the_rows() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    idle(&mut m);
    let v = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == "landscape/rock01")
        .expect("the rock01 set");
    let raw: Vec<String> = v
        .members
        .iter()
        .filter_map(|k| m.item(k))
        .filter(|i| matches!(i.status, sdc_gui::model::items::ItemStatus::PackedInto(_)))
        .map(|i| i.name.clone())
        .collect();
    assert!(!raw.is_empty(), "premise: {:?}", v.members);
    m.select_set(&v.key);
    let h = harness_at(m, 1600.0);
    combo(&h, "Diffuse size");
    for name in raw {
        let size = format!("{name} size");
        assert!(h.query_by_label(&size).is_none(), "{size}");
    }
}

/// Note RJ17: at every width those controls stay inside the centre, left of its scroll bar.
#[test]
fn the_controls_under_the_rows_fit_the_centre() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness_at(steel_with_extras(d.path()), 1600.0);
    for w in [960.0, 1100.0, 1280.0, 1600.0] {
        h.set_size(egui::vec2(w + 16.0, 1200.0));
        h.run_steps(4);
        let centre = sdc_gui::ui::centre_rect(&h.ctx)
            .unwrap()
            .intersect(h.ctx.content_rect());
        for name in ["steel_m.png size", "steel_m.png format", "worn.png format"] {
            let r = combo(&h, name).rect();
            assert!(
                r.min.x >= centre.min.x && r.max.x <= centre.max.x - 10.0,
                "{w} px: {name} {r:?} in {centre:?}"
            );
        }
    }
}

fn slot_alpha(h: &Harness<'static, AppModel>) -> egui::Rect {
    h.query_all_by_role(Role::ComboBox)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Slot alpha type: "))
        })
        .expect("the slot alpha combo")
        .rect()
}
