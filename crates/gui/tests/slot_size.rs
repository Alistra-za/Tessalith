//! Notes NZ3, NZ4: the set editor's rows read Slot (with its Match toggle), File, Size, Alpha, Format, Status; the Size
//! combo writes `resize` and shows the size each value gives.
mod support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::AppModel;
use serde_json::json;
use std::path::Path;
use std::time::Duration;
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

fn idle(m: &mut AppModel) {
    assert!(m.wait_idle(Duration::from_secs(60)));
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
fn the_size_combo_lists_each_size_and_writes_resize() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness_at(rock(d.path()), 1600.0);
    let size = "Diffuse size";
    assert_eq!(combo(&h, size).value().as_deref(), Some("2048×1024"));
    combo(&h, "Normal _n size");
    combo(&h, size).click();
    h.run();
    for l in ["None · 2048×1024", "Half · 1024×512", "Quarter · 512×256"] {
        h.get_by_label(l);
    }
    // The floor is 512 px, so Eighth stops where Quarter does: listed, and it says so.
    h.get_by_label("Eighth · 512×256").hover();
    h.run_steps(3);
    h.get_by_label(
        "Gives the same size as Quarter here. The longer side does not go under 512 px.",
    );
    let pushes = h.state().history.pushes;
    h.get_by_label("Half · 1024×512").click();
    h.run();
    assert_eq!(own(h.state(), ROCK), Some(json!("half")));
    assert_eq!(h.state().history.pushes, pushes + 1);
    idle(h.state_mut());
    h.run_steps(3);
    assert_eq!(combo(&h, size).value().as_deref(), Some("1024×512"));
    h.get_by_label("Reset Diffuse size").click();
    h.run();
    assert_eq!(own(h.state(), ROCK), None);
    idle(h.state_mut());
    h.run_steps(3);
    assert!(h.query_by_label("Reset Diffuse size").is_none());
    assert_eq!(combo(&h, size).value().as_deref(), Some("2048×1024"));
}

/// Every listed size is the one the plan gives after the pick, from each starting value, also where the size follows
/// another slot (`resize_relative_to`), whose reference the plan resolves only for a texture that has a `resize`.
#[test]
fn every_listed_size_is_what_the_pick_gives() {
    let modes = [
        ("none", "None"),
        ("half", "Half"),
        ("quarter", "Quarter"),
        ("eighth", "Eighth"),
    ];
    for relative in [None, Some("slot1"), Some("slot2"), Some("slot4")] {
        let d = tempfile::tempdir().unwrap();
        let mut m = rock(d.path());
        m.set_field(NORMAL, "resize_floor", json!(128));
        idle(&mut m);
        if let Some(r) = relative {
            m.set_field(NORMAL, "resize_relative_to", json!(r));
            idle(&mut m);
        }
        let mut h = harness_at(m, 1600.0);
        let listed = |h: &mut Harness<'static, AppModel>| -> Vec<String> {
            combo(h, "Normal _n size").click();
            h.run();
            let all = modes
                .map(|(_, name)| {
                    h.get_by_label_contains(&format!("{name} · "))
                        .accesskit_node()
                        .label()
                        .unwrap()
                })
                .to_vec();
            combo(h, "Normal _n size").click();
            h.run();
            all
        };
        let first = listed(&mut h);
        for (i, (mode, name)) in modes.iter().enumerate() {
            h.state_mut().set_field(NORMAL, "resize", json!(mode));
            idle(h.state_mut());
            h.run_steps(3);
            let got = format!("{name} · {}", planned(h.state_mut(), NORMAL));
            assert_eq!(first[i], got, "{relative:?}");
            assert_eq!(listed(&mut h), first, "{relative:?}, from {mode}");
        }
    }
}

/// (width, height) in the header of the DDS `item` was written as.
fn written(m: &AppModel, item: &str) -> (u32, u32) {
    let out = &m.item(item).unwrap().job.as_ref().unwrap().output;
    let b = std::fs::read(out).unwrap_or_else(|e| panic!("{out:?}: {e}"));
    let f = engine::dds::read_dds(&b).unwrap();
    (f.width, f.height)
}

/// What the list says for `item` is the size in the header of the file written after the pick, where the size does not
/// come from the item's own file alone: a pack of unequal sources, and a `resize_relative_to` slot with no map, a kept
/// `.dds` and a cube (whose faces count, not its file).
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
    let listed: Vec<_> = all
        .iter()
        .map(|k| {
            closed(&mut m, k);
            [ResizeMode::None, ResizeMode::Half].map(|mode| m.resized_to(k, mode))
        })
        .collect();
    // 512 halves; 256 halves on its own; half of 128 is 64; half of a 64 px face is 32.
    let want = [(512, 256), (256, 128), (256, 64), (256, 32)]
        .map(|(none, half)| [Some((none, none)), Some((half, half))]);
    assert_eq!(listed, want);
    for (i, mode) in ["none", "half"].into_iter().enumerate() {
        for k in all {
            m.set_field(k, "resize", json!(mode));
            idle(&mut m);
        }
        m.export_clicked();
        if m.review.is_some() {
            m.export_from_review();
        }
        idle(&mut m);
        for (k, l) in all.iter().zip(&listed) {
            assert_eq!(Some(written(&m, k)), l[i], "{k} {mode}");
            assert_eq!(Some(closed(&mut m, k)), l[i], "{k} {mode}, the closed row");
        }
    }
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
    m.set_shader(&set.id, Some(engine::shader::Shader::ComplexGrass));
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
    combo(&h, "Diffuse size").click();
    h.run();
    assert!(!h
        .get_by_label("Half · 64×128")
        .accesskit_node()
        .is_disabled());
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
            m.project
                .as_mut()
                .unwrap()
                .set_error("rejected by the engine");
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

/// A size no one could read shows the texture panel's words, whole on hover, and lists the values without sizes.
#[test]
fn an_unread_size_says_so() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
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
    combo(&h, "Diffuse size").click();
    h.run();
    for l in ["None", "Half", "Quarter", "Eighth"] {
        assert!(h.query_all_by_label(l).count() >= 1, "{l}");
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

/// Slot (its Match toggle at the right end, in no column of its own), thumbnail, File, Size, Alpha, Format, Status, under
/// their headings, at every width and with a long file name; no control of a row overlaps another or the status dot.
#[test]
fn the_columns_stand_in_order_and_clear_of_each_other() {
    // 1520: the rows are just wide enough for one-line titles (`WIDE_ROWS`).
    for w in [1024.0, 1100.0, 1280.0, 1520.0, 1600.0] {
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
            one(Role::Button, "Match on this (Diffuse)"),
            one(Role::Image, "Diffuse thumbnail"),
            one(Role::ComboBox, "Diffuse size"),
            slot_alpha(&h),
            one(Role::ComboBox, "Diffuse format"),
        ];
        use sdc_gui::ui::set_editor::{SIZE_MIN, SIZE_W};
        let size_w = if w >= 1520.0 { SIZE_W } else { SIZE_MIN };
        assert!(
            (diffuse[3].width() - size_w).abs() <= 0.5,
            "{w}: {diffuse:?}"
        );
        for p in diffuse.windows(2) {
            assert!(p[0].max.x <= p[1].min.x, "{w}: {p:?} in order");
        }
        // The toggle ends the Slot column: it sits at the thumbnail, below the longest title and no wider.
        let thumb = diffuse[2];
        assert!(
            (thumb.min.x - diffuse[1].max.x - 4.0).abs() <= 1.0,
            "{w}: {diffuse:?}"
        );
        let longest = [
            "Emissive (slot 3)",
            "Coat normal / Fuzz (slot 7)",
            "🔒 Subsurface / Coat diffuse (slot 8)",
        ]
        .map(|l| slot_rect(&h, l).max.x)
        .into_iter()
        .fold(0.0, f32::max);
        assert!(
            (longest - diffuse[1].max.x).abs() <= 1.0,
            "{w}: the widest title ends at {longest}, the toggle {:?}",
            diffuse[1]
        );
        // Headings over their columns.
        for (l, r) in [
            ("Size", diffuse[3]),
            ("Alpha", diffuse[4]),
            ("Format", diffuse[5]),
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

/// The floor is what the fullest rows need and no more than a few pixels over: a fill's ↺, the alpha combo, a PBR JSON
/// set's toggles. In a window that gives the centre exactly `ROWS_MIN`, the File cell keeps its 60 px.
#[test]
fn rows_min_is_what_the_fullest_rows_need() {
    let d = tempfile::tempdir().unwrap();
    let h = harness_at(fullest(d.path()), 1100.0);
    let centre = sdc_gui::ui::centre_rect(&h.ctx)
        .unwrap()
        .intersect(h.ctx.content_rect());
    assert!(
        (centre.width() - sdc_gui::ui::set_editor::ROWS_MIN).abs() <= 0.5,
        "{centre:?}"
    );
    h.get_by_label("Reset specular fill");
    let thumb = h
        .get_by_role_and_label(Role::Image, "Diffuse thumbnail")
        .rect();
    let file = combo(&h, "Diffuse size").rect().min.x - thumb.max.x - 8.0;
    assert!(
        (60.0..=72.0).contains(&file),
        "the File cell is {file} px wide"
    );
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
