//! The Bake limit row, `mips.bake_clamp` (Note PS4): where it shows, what its number box writes and what it never
//! touches, and the bulk panel's row.
use crate::support;
use eframe::egui::{self, accesskit::Role, Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use engine::config::{Subtype, Target};
use engine::decode::{decode_level, Decoded};
use engine::policy::{JobStatus, ResolvedJob};
use image::{ImageBuffer, Rgb, Rgba};
use sdc_gui::model::fields::{hidden_reason, BAKE_LIMIT as LIMIT};
use sdc_gui::model::panel_groups::{panel_group, panel_views, PanelGroup};
use sdc_gui::model::{AppModel, Dialog};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::Path;
use support::{held_edit, idle};

const N: &str = "pbr/iron_n.png";
const RMAOS: &str = "pbr/iron_rmaos.png";
const RMAOS2: &str = "pbr/steel_rmaos.png";
const CNR: &str = "pbr/coat_cnr.png";
const M: &str = "clutter/bolt_m.png";
/// The 8 x 8 normal of [`SMALL_M`], which is 16 x 16 like every other file.
const SMALL_N: &str = "clutter/small_n.png";
const SMALL_M: &str = "clutter/small_m.png";
const WALL: &str = "clutter/wall.png";
const DOOR: &str = "clutter/door.png";
const NOTHING_BAKES: &str = "no effect: no normal map bakes into this texture";

/// Writes `textures/<key>` for each key: an `_n` whose columns alternate between ±0.9 in X (every footprint at the
/// limit), a `_cnr` like it with a varying alpha, a `_rmaos` or `_m` with R 0, else a colour ramp. The types come from
/// `[files]`, and `extra` holds more keys of a file's entry, or of `[subtypes.rmaos]` under the key `rmaos`.
fn project(dir: &Path, files: &[&str], extra: &[(&str, &str)]) -> AppModel {
    let root = dir.join("textures");
    let mut toml = String::from("[subtypes.rmaos]\nformat = \"rgba8\"\n");
    let more = |toml: &mut String, key: &str| {
        for (_, line) in extra.iter().filter(|(k, _)| *k == key) {
            writeln!(toml, "{line}").unwrap();
        }
    };
    more(&mut toml, "rmaos");
    for key in files {
        let p = root.join(key);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let side = if *key == SMALL_N { 8 } else { 16 };
        let x_of = |x: u32| if x.is_multiple_of(2) { 242u8 } else { 13 };
        let (st, img) = match key.rsplit_once('_').map(|k| k.1) {
            Some("n.png") => (
                if key.starts_with("pbr/") {
                    "pbr_normal"
                } else {
                    "normal"
                },
                ImageBuffer::from_fn(side, side, |x, _| Rgba([x_of(x), 128, 183, 255])),
            ),
            Some("cnr.png") => (
                "coat_normal",
                ImageBuffer::from_fn(16, 16, |x, y| Rgba([x_of(x), 128, 183, (y * 8) as u8])),
            ),
            Some("rmaos.png") => (
                "rmaos",
                ImageBuffer::from_pixel(16, 16, Rgba([0, 0, 200, 255])),
            ),
            Some("m.png") => (
                "complex_material",
                ImageBuffer::from_fn(16, 16, |x, _| Rgba([64, (x * 16) as u8, 200, 255])),
            ),
            _ => {
                ImageBuffer::from_fn(16, 16, |x, y| Rgb([(x * 16) as u8, (y * 16) as u8, 90]))
                    .save(p)
                    .unwrap();
                writeln!(toml, "[files.\"{key}\"]\nsubtype = \"diffuse\"").unwrap();
                more(&mut toml, key);
                continue;
            }
        };
        img.save(p).unwrap();
        writeln!(toml, "[files.\"{key}\"]\nsubtype = \"{st}\"").unwrap();
        more(&mut toml, key);
    }
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    let mut m = support::opened_as_the_app(root, dir.join("export"));
    support::open_texture_groups(&mut m);
    m
}

/// The PBR set of an `_n` and an `_rmaos` that bakes it, the `_rmaos` selected and its limit stored as `limit`.
fn baked(dir: &Path, limit: Option<&str>) -> AppModel {
    let line = limit.map(|v| format!("mips = {{ bake_clamp = {v} }}"));
    let extra: Vec<_> = line.iter().map(|l| (RMAOS, l.as_str())).collect();
    let mut m = project(dir, &[N, RMAOS], &extra);
    m.select_item(RMAOS);
    m
}

type App = Harness<'static, AppModel>;

/// The window, high enough that every row is on screen; the frame polls no plan (`land` does).
fn harness(m: AppModel) -> App {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1280.0, 2000.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h
}

fn job<'a>(m: &'a AppModel, key: &str) -> &'a ResolvedJob {
    m.item(key).and_then(|i| i.job.as_ref()).expect("a job")
}

fn own(m: &AppModel, key: &str) -> Option<Value> {
    m.project.as_ref().unwrap().file_value(key, LIMIT)
}

fn has_row(h: &App) -> bool {
    h.query_by_role_and_label(Role::SpinButton, "Bake limit")
        .is_some()
}

fn box_rect(h: &App) -> egui::Rect {
    assert!(has_row(h), "no Bake limit number box is drawn");
    h.get_by_role_and_label(Role::SpinButton, "Bake limit")
        .rect()
}

/// The number box's text.
fn shown(h: &App) -> String {
    box_rect(h);
    h.get_by_role_and_label(Role::SpinButton, "Bake limit")
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// The texts right of the number box in its row: the hint, or the bulk note.
fn hint(h: &App) -> String {
    let r = box_rect(h);
    let texts: Vec<String> = h
        .query_all_by_role(Role::Label)
        .filter(|n| n.rect().left() > r.right() && r.y_range().contains(n.rect().center().y))
        .filter_map(|n| n.accesskit_node().value())
        .collect();
    texts.join("|")
}

/// Let the plan of an edit land, then draw it.
fn land(h: &mut App) {
    h.step();
    idle(h.state_mut());
    h.run();
}

fn click_box(h: &mut App) {
    let at = box_rect(h).center();
    h.hover_at(at);
    h.run();
    h.drag_at(at);
    h.drop_at(at);
    h.run();
    assert!(
        h.get_by_role_and_label(Role::SpinButton, "Bake limit")
            .is_focused(),
        "the click opens the box"
    );
}

/// Replace the box's text by `text` and leave it with Enter.
fn type_in(h: &mut App, text: &str) {
    click_box(h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Delete);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Bake limit")
        .type_text(text);
    h.run();
    h.key_press(Key::Enter);
    land(h);
}

/// An assistive tool sets the box's number.
fn set_value(h: &mut App, v: f64) {
    let (target_node, target_tree) = h
        .get_by_role_and_label(Role::SpinButton, "Bake limit")
        .accesskit_node()
        .locate();
    h.event(egui::Event::AccessKitActionRequest(
        egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::SetValue,
            target_node,
            target_tree,
            data: Some(egui::accesskit::ActionData::NumericValue(v)),
        },
    ));
    land(h);
}

/// Press the ↺ of the Bake limit row.
fn reset(h: &mut App) {
    let y = box_rect(h).y_range();
    let at = h
        .query_all_by_label("↺")
        .find(|n| y.contains(n.rect().center().y))
        .expect("the row's reset")
        .rect()
        .center();
    h.hover_at(at);
    h.run();
    h.drag_at(at);
    h.drop_at(at);
    land(h);
}

/// Decoded R of mip 1 of the exported `_rmaos`: one value, as every footprint is alike.
fn mip1_r(m: &AppModel) -> u8 {
    let p = m.sets_root().join(&m.item(RMAOS).unwrap().job_key);
    let f =
        engine::dds::read_dds(&std::fs::read(&p).unwrap_or_else(|e| panic!("{p:?}: {e}"))).unwrap();
    let (w, h, r) = f.levels[1].clone();
    let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
        panic!("LDR expected")
    };
    assert!(px.iter().all(|p| p[0] == px[0][0]));
    px[0][0]
}

/// Catches a row on every texture, one missing on the complex `_m`, and one listed away from Normal handling.
#[test]
fn the_row_shows_only_where_a_bake_can_write() {
    let reg = engine::presets::PresetRegistry::builtin().unwrap();
    for st in Subtype::ALL {
        let p = reg.base_profile(Target::Cs, st);
        let why = hidden_reason(&p, LIMIT);
        assert_eq!(why.is_none(), st.receives_variance(), "{st:?}: {why:?}");
    }
    assert_eq!(panel_group(LIMIT), Some(PanelGroup::NormalMap));
    let d = tempfile::tempdir().unwrap();
    let rfaos = "skin/face_rfaos.png";
    let mut m = project(d.path(), &[RMAOS, CNR, M, WALL], &[]);
    let dir = d.path().join("textures/skin");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        d.path().join("textures").join(RMAOS),
        dir.join("face_rfaos.png"),
    )
    .unwrap();
    m.replan();
    idle(&mut m);
    m.set_field(rfaos, "subtype", json!("skin_rfaos"));
    idle(&mut m);
    for (key, st) in [
        (RMAOS, Subtype::Rmaos),
        (rfaos, Subtype::SkinRfaos),
        (CNR, Subtype::CoatNormal),
        (M, Subtype::ComplexMaterial),
    ] {
        assert_eq!(job(&m, key).profile.subtype, st, "premise: {key}");
        let views = panel_views(m.target, job(&m, key));
        let at = |f: &str| views.iter().position(|v| v.field == f);
        let normal = at("mips.normal").expect("Normal handling");
        assert_eq!(at(LIMIT), Some(normal + 1), "{key}");
        assert_eq!(views[normal + 1].label, "Bake limit");
    }
    m.select_item(M);
    let mut h = harness(m);
    assert!(has_row(&h), "drawn on the _m");
    h.state_mut().select_item(WALL);
    h.run();
    assert!(!has_row(&h), "not drawn on a diffuse");
}

/// Catches an edit written to the `_n`, one that takes two undo steps, and a reset that writes 0.25.
#[test]
fn an_edit_lands_on_the_baked_texture_and_resets() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(baked(d.path(), None));
    assert_eq!(shown(&h), "0.25");
    let pushes = h.state().history.pushes;
    type_in(&mut h, "0.4");
    let m = h.state();
    assert_eq!(own(m, RMAOS), Some(json!(0.4)));
    assert_eq!(own(m, N), None);
    assert_eq!(m.history.pushes, pushes + 1);
    assert_eq!(m.undo_label(), Some("Change mips.bake_clamp"));
    assert_eq!(job(m, RMAOS).profile.mips.bake_clamp, 0.4);
    assert_eq!(job(m, N).profile.mips.bake_clamp, 0.25);
    assert_eq!(shown(&h), "0.4");
    assert_eq!(hint(&h), "from this texture's settings");
    reset(&mut h);
    assert_eq!(own(h.state(), RMAOS), None);
    assert_eq!(job(h.state(), RMAOS).profile.mips.bake_clamp, 0.25);
    assert_eq!(shown(&h), "0.25");
}

/// 102 is 255 * sqrt(0.16), 128 is 255 * sqrt(0.25) rounded (`bake_config::the_receivers_limit_decides_the_written_mip`).
#[test]
fn the_limit_survives_a_save_and_reaches_the_file() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(baked(d.path(), None));
    type_in(&mut h, "0.16");
    h.state_mut().save().unwrap();
    drop(h);
    let mut m = support::opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    assert_eq!(own(&m, RMAOS), Some(json!(0.16)));
    support::export_through(&mut m);
    idle(&mut m);
    assert_eq!(mip1_r(&m), 102);
}

/// Catches an idle text read from state only the full plan refreshes.
#[test]
fn the_fast_replan_and_the_full_plan_agree_after_a_normal_edit() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(baked(d.path(), Some("0.4")));
    let state = |h: &App| {
        let j = job(h.state(), RMAOS);
        (j.bake.clone(), j.profile.mips.bake_clamp, hint(h))
    };
    let first = state(&h);
    assert!(first.0.is_some(), "premise: it bakes");
    for (value, bakes) in [("renormalize", false), ("renormalize_bake", true)] {
        let (partial, full) = held_edit(h.state_mut(), |m| {
            m.set_field(N, "mips.normal", json!(value));
        });
        h.state_mut().handle_held(partial);
        h.run();
        let after_partial = state(&h);
        h.state_mut().handle_held(full);
        h.state_mut().hold_plan_results = false;
        idle(h.state_mut());
        h.run();
        let after_full = state(&h);
        assert_eq!(after_partial, after_full, "{value}");
        assert_eq!(after_full.0.is_some(), bakes, "{value}");
        assert_eq!(after_full.1, 0.4, "{value}");
        let want = if bakes {
            "from this texture's settings"
        } else {
            NOTHING_BAKES
        };
        assert_eq!(after_full.2, want, "{value}");
    }
}

/// Catches a level count kept from before the edit while only the partial plan has landed.
#[test]
fn a_coat_normals_hint_follows_the_mip_levels_through_a_partial_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), &[CNR], &[(CNR, "mips = { levels = \"full\" }")]);
    m.select_item(CNR);
    let mut h = harness(m);
    let bakes = hint(&h);
    assert!(
        !bakes.is_empty() && !bakes.starts_with("no effect"),
        "premise: it bakes: {bakes}"
    );
    let no_levels = "no effect: the texture has no smaller mipmaps";
    for (levels, want) in [(json!(1), no_levels), (json!("full"), bakes.as_str())] {
        let (partial, full) = held_edit(h.state_mut(), |m| {
            m.set_field(CNR, "mips.levels", levels.clone());
        });
        h.state_mut().handle_held(partial);
        h.run();
        assert_eq!(hint(&h), want, "{levels}: after the partial plan");
        h.state_mut().handle_held(full);
        h.state_mut().hold_plan_results = false;
        idle(h.state_mut());
        h.run();
        assert_eq!(hint(&h), want, "{levels}: after the full plan");
    }
}

/// A normal half its `_m`'s size adds from mip 2 on. Catches a bake taken as an effect when no written mip's texel covers
/// two normal texels, and a level count or shift read from before the edit.
#[test]
fn a_bake_that_adds_nothing_in_any_written_mip_says_so() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(
        d.path(),
        &[SMALL_N, SMALL_M],
        &[
            (SMALL_N, "mips = { normal = \"renormalize_bake\" }"),
            (SMALL_M, "mips = { levels = 3 }"),
        ],
    );
    m.select_item(SMALL_M);
    let mut h = harness(m);
    let bakes = hint(&h);
    assert!(
        !bakes.is_empty() && !bakes.starts_with("no effect"),
        "premise: three levels bake: {bakes}"
    );
    let small = "no effect: the normal map is too small for these mipmaps";
    for (levels, want) in [(2, small), (3, bakes.as_str())] {
        let (partial, full) = held_edit(h.state_mut(), |m| {
            m.set_field(SMALL_M, "mips.levels", json!(levels));
        });
        for (what, plan) in [("partial", partial), ("full", full)] {
            h.state_mut().handle_held(plan);
            h.run();
            let shift = job(h.state(), SMALL_M).bake.as_ref().map(|b| b.shift);
            assert_eq!(shift, Some(-1), "premise: {levels} levels, {what}");
            assert_eq!(hint(&h), want, "{levels} levels, {what} plan");
        }
        h.state_mut().hold_plan_results = false;
        idle(h.state_mut());
    }
}

/// Catches one text for every case, a `_cnr` that asks for a `BakeJob` (it bakes its own normal), and a `mips.levels` of
/// 1 read as mipmaps.
#[test]
fn the_row_says_when_nothing_bakes() {
    let no_levels = "no effect: the texture has no smaller mipmaps";
    let off = "mips = { normal = \"renormalize\" }";
    /// The texture, the files, their extra settings and the idle text.
    type Case<'a> = (
        &'a str,
        &'a [&'a str],
        &'a [(&'a str, &'a str)],
        Option<&'a str>,
    );
    let cases: [Case<'_>; 11] = [
        (RMAOS, &[N, RMAOS], &[], None),
        (RMAOS, &[RMAOS], &[], Some(NOTHING_BAKES)),
        (RMAOS, &[N, RMAOS], &[(N, off)], Some(NOTHING_BAKES)),
        (M, &["clutter/bolt_n.png", M], &[], Some(NOTHING_BAKES)),
        (
            M,
            &["clutter/bolt_n.png", M],
            &[(
                "clutter/bolt_n.png",
                "mips = { normal = \"renormalize_bake\" }",
            )],
            None,
        ),
        (CNR, &[CNR], &[], None),
        (
            CNR,
            &[CNR],
            &[(CNR, off)],
            Some("no effect while Normal handling is Renormalise"),
        ),
        (
            CNR,
            &[CNR],
            &[(CNR, "alpha = { policy = \"remove\" }")],
            Some("no effect: the alpha is not kept as data"),
        ),
        (
            CNR,
            &[CNR],
            &[(CNR, "mips = { levels = \"none\" }")],
            Some(no_levels),
        ),
        (
            CNR,
            &[CNR],
            &[(CNR, "mips = { levels = 1 }")],
            Some(no_levels),
        ),
        (CNR, &[CNR], &[(CNR, "mips = { levels = 2 }")], None),
    ];
    for (key, files, extra, want) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), files, extra);
        m.select_item(key);
        let got = hint(&harness(m));
        match want {
            Some(w) => assert_eq!(got, w, "{key} {extra:?}"),
            None => assert!(
                !got.is_empty() && !got.starts_with("no effect"),
                "{key} {extra:?}: {got}"
            ),
        }
    }
}

/// egui parses the box's own text again on blur: a range or a rounded text would rewrite the value here.
#[test]
fn focus_and_blur_never_change_the_limit() {
    let leave = |h: &mut App, key: Key, text: &str, at: &str| {
        let pushes = h.state().history.pushes;
        let doc = [RMAOS, RMAOS2].map(|k| own(h.state(), k));
        click_box(h);
        h.key_press(key);
        h.run();
        assert_eq!(h.state().history.pushes, pushes, "{at} {key:?}");
        assert!(h.state().fix_off().is_none(), "{at} {key:?}: an edit");
        assert_eq!(
            [RMAOS, RMAOS2].map(|k| own(h.state(), k)),
            doc,
            "{at} {key:?}"
        );
        assert_eq!(shown(h), text, "{at} {key:?}");
    };
    for stored in ["0.005", "0.0005", "0.2504", "0.30000000000000004", "2"] {
        let d = tempfile::tempdir().unwrap();
        let file = if stored == "2" { "2.0" } else { stored };
        let mut h = harness(baked(d.path(), Some(file)));
        assert_eq!(shown(&h), stored);
        for key in [Key::Tab, Key::Enter, Key::Escape] {
            leave(&mut h, key, stored, stored);
        }
        if stored == "2" {
            let failed = |h: &App| matches!(job(h.state(), RMAOS).status, JobStatus::Error { .. });
            assert!(failed(&h), "premise: 2 is out of range");
            type_in(&mut h, "1");
            assert_eq!(own(h.state(), RMAOS), Some(json!(1.0)));
            assert!(!failed(&h), "1 fixes it");
        }
    }
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(two_limits(d.path()));
    for key in [Key::Tab, Key::Enter, Key::Escape] {
        leave(&mut h, key, "— mixed", "mixed");
    }
}

/// Catches a limit clamped to a rounder floor than the engine's, a range that turns `nan` into 1, and a write per frame of
/// a drag.
#[test]
fn edits_are_kept_or_brought_into_range() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(baked(d.path(), Some("0.3")));
    let edited = |h: &mut App, what: &str, want: f64, edit: &dyn Fn(&mut App)| {
        h.state_mut().set_field(RMAOS, LIMIT, json!(0.3));
        land(h);
        let pushes = h.state().history.pushes;
        edit(h);
        let writes = u64::from(want != 0.3);
        assert_eq!(own(h.state(), RMAOS), Some(json!(want)), "{what}");
        assert_eq!(h.state().history.pushes, pushes + writes, "{what}");
        assert_eq!(shown(h), format!("{want}"), "{what}");
    };
    for (text, want) in [
        ("0.0005", 0.0005),
        ("0.2504", 0.2504),
        ("5", 1.0),
        ("0", 0.001),
        ("-1", 0.001),
        ("nan", 0.3),
        ("-inf", 0.3),
    ] {
        edited(&mut h, text, want, &|h| type_in(h, text));
    }
    edited(&mut h, "SetValue 3", 1.0, &|h| set_value(h, 3.0));
    edited(&mut h, "a drag past 1", 1.0, &|h| {
        let at = box_rect(h).center();
        h.hover_at(at);
        h.run();
        h.drag_at(at);
        h.run();
        for x in [100.0, 200.0, 300.0] {
            h.hover_at(at + egui::vec2(x, 0.0));
            h.run();
            assert_eq!(own(h.state(), RMAOS), Some(json!(0.3)), "held at {x}");
        }
        h.drop_at(at + egui::vec2(300.0, 0.0));
        land(h);
    });
    edited(&mut h, "an arrow key", 0.305, &|h| {
        click_box(h);
        h.key_press(Key::ArrowUp);
        h.run();
        h.key_press(Key::Tab);
        land(h);
    });
}

/// An `_rmaos` that inherits 0.3, one with its own 0.5 and a diffuse, all selected, the first one active.
fn two_limits(dir: &Path) -> AppModel {
    let mut m = project(
        dir,
        &[RMAOS, RMAOS2, WALL],
        &[
            ("rmaos", "mips = { bake_clamp = 0.3 }"),
            (RMAOS2, "mips = { bake_clamp = 0.5 }"),
        ],
    );
    m.click_item(WALL, false, false);
    m.click_item(RMAOS2, true, false);
    m.click_item(RMAOS, true, false);
    assert!(m.in_bulk());
    m
}

/// Whether Copy settings lists the limit for the active texture; the dialog is closed again.
fn copy_offers(m: &mut AppModel) -> bool {
    m.open_copy_settings();
    match m.dialog.take() {
        Some(Dialog::CopySettings { fields, .. }) => fields.iter().any(|(f, _)| f == LIMIT),
        _ => false,
    }
}

/// Catches a box whose mixed value is one of the selected ones (typing that value would write nothing) and a write that
/// leaves out a texture whose inherited value is already the typed one.
#[test]
fn bulk_writes_the_limit_and_skips_the_rest() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(two_limits(d.path()));
    assert_eq!(shown(&h), "— mixed");
    assert_eq!(hint(&h), "— mixed · applies to 2 of 3");
    let view = h.state_mut().bulk_view();
    let row = view.rows.iter().find(|r| r.field == LIMIT).unwrap();
    let why = "roughness, coat and complex material textures only";
    assert_eq!(row.skipped, [(why.to_string(), 1)]);
    let normal_map = |h: &mut App| {
        let view = h.state_mut().bulk_view();
        let g = view.groups.iter().find(|g| g.0 == PanelGroup::NormalMap);
        g.unwrap().1.text.clone()
    };
    assert_eq!(normal_map(&mut h), "Bake limit: mixed");
    let note = h
        .query_all_by_label("— mixed · applies to 2 of 3")
        .find(|n| box_rect(&h).y_range().contains(n.rect().center().y))
        .expect("the row's note")
        .rect();
    h.hover_at(note.center());
    h.run();
    h.get_by_label(&format!(
        "— mixed · applies to 2 of 3\nlocked on 1 of 3: {why}"
    ));
    let limits = |h: &App| [RMAOS, RMAOS2].map(|k| own(h.state(), k));
    let before = [None, Some(json!(0.5))];
    assert_eq!(limits(&h), before, "premise: one inherited, one own");
    type_in(&mut h, "0.3");
    assert_eq!(limits(&h), [Some(json!(0.3)), Some(json!(0.3))]);
    h.state_mut().undo();
    land(&mut h);
    assert_eq!(limits(&h), before);
    type_in(&mut h, "0.3");
    for (key, want) in [
        (RMAOS, Some(json!(0.3))),
        (RMAOS2, Some(json!(0.3))),
        (WALL, None),
    ] {
        assert_eq!(own(h.state(), key), want, "{key}");
    }
    assert_eq!(shown(&h), "0.3");
    assert_eq!(normal_map(&mut h), "Bake limit 0.3");
    assert!(copy_offers(h.state_mut()), "the texture's own value");
    reset(&mut h);
    assert_eq!([RMAOS, RMAOS2].map(|k| own(h.state(), k)), [None, None]);
    assert_eq!(shown(&h), "0.3", "the inherited value");
    assert!(!copy_offers(h.state_mut()), "no own value");
}

/// Every bulk row's note carries its reach and skip reasons as its accessible description, with nothing hovered.
/// Catches reasons that only a tooltip holds, which a screen reader never reads.
#[test]
fn every_bulk_note_describes_its_skip_reasons_without_a_hover() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_limits(d.path());
    for g in PanelGroup::ALL {
        sdc_gui::model::panel_groups::set_open(&mut m.settings, g, true);
    }
    let mut h = harness(m);
    let limit = "— mixed · applies to 2 of 3\nlocked on 1 of 3: roughness, coat and complex material textures only";
    let mut want: Vec<String> = vec![];
    for r in &h.state_mut().bulk_view().rows {
        let mut full = r.note();
        for (why, n) in &r.skipped {
            write!(full, "\nlocked on {n} of 3: {why}").unwrap();
        }
        if r.field == LIMIT {
            assert_eq!(full, limit);
        }
        want.push(full);
    }
    let skipping = want.iter().filter(|w| w.contains('\n')).count();
    assert!(skipping > 1, "premise: other rows skip too: {want:#?}");
    let mut got: Vec<String> = h
        .query_all_by_role(Role::Label)
        .filter_map(|n| {
            let n = n.accesskit_node();
            let (value, text) = (n.value()?, n.description()?);
            (text.lines().next() == Some(value.as_str())).then_some(text)
        })
        .filter(|t| want.contains(t))
        .collect();
    want.sort();
    got.sort();
    assert_eq!(got, want);
}

/// Catches a mixed box that stands on 0: zero typed or set there is then no change and writes nothing.
#[test]
fn zero_on_a_mixed_row_writes_the_lowest_limit_to_every_receiver() {
    type Edit = fn(&mut App);
    let ways: [(&str, Edit); 3] = [
        ("typed 0", |h| type_in(h, "0")),
        ("typed -1", |h| type_in(h, "-1")),
        ("SetValue 0", |h| set_value(h, 0.0)),
    ];
    for (what, edit) in ways {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(two_limits(d.path()));
        let limits = |h: &App| [RMAOS, RMAOS2, WALL].map(|k| own(h.state(), k));
        let (before, pushes) = (limits(&h), h.state().history.pushes);
        edit(&mut h);
        let low = Some(json!(0.001));
        assert_eq!(limits(&h), [low.clone(), low, None], "{what}");
        assert_eq!(h.state().history.pushes, pushes + 1, "{what}");
        assert_eq!(shown(&h), "0.001", "{what}");
        h.state_mut().undo();
        land(&mut h);
        assert_eq!(limits(&h), before, "{what}: undone");
        assert_eq!(shown(&h), "— mixed", "{what}: undone");
    }
}

/// Note HS8: the copied Texture type decides whether the limit is written, in whichever order the two are listed. Catches a
/// verdict on the destination's old type, which overwrites the limit of an `_rmaos` that becomes a diffuse.
#[test]
fn a_copied_type_decides_whether_the_limit_is_copied() {
    let copy = |from: &str, to: &str, fields: &[&str]| {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(
            d.path(),
            &[RMAOS, WALL],
            &[
                (RMAOS, "mips = { bake_clamp = 0.16 }"),
                (WALL, "mips = { bake_clamp = 0.4 }"),
            ],
        );
        let fields: Vec<String> = fields.iter().map(|f| f.to_string()).collect();
        m.apply_copy_settings(from, &[to.to_string()], &fields);
        idle(&mut m);
        (own(&m, to), job(&m, to).profile.subtype)
    };
    for fields in [["subtype", LIMIT], [LIMIT, "subtype"]] {
        assert_eq!(
            copy(WALL, RMAOS, &fields),
            (Some(json!(0.16)), Subtype::Diffuse),
            "{fields:?}: no longer a receiver, so its own limit stays"
        );
        assert_eq!(
            copy(RMAOS, WALL, &fields),
            (Some(json!(0.16)), Subtype::Rmaos),
            "{fields:?}: now a receiver, so it takes the limit"
        );
    }
    let alone = copy(RMAOS, WALL, &[LIMIT]);
    assert_eq!(
        alone,
        (Some(json!(0.4)), Subtype::Diffuse),
        "no type copied"
    );
}

/// Catches a limit out of range blamed on a missing normal map: the engine takes the bake away because of the limit. It
/// comes before every other reason, and the box stays live.
#[test]
fn a_limit_out_of_range_is_the_reason_shown() {
    let limit_2 = "mips = { bake_clamp = 2.0 }";
    /// The texture, the files and their extra settings.
    type Case<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, &'a str)]);
    let cases: [Case<'_>; 5] = [
        (RMAOS, &[N, RMAOS], &[(RMAOS, limit_2)]),
        (RMAOS, &[RMAOS], &[(RMAOS, "mips = { bake_clamp = 0.0 }")]),
        (
            M,
            &["clutter/bolt_n.png", M],
            &[
                (
                    "clutter/bolt_n.png",
                    "mips = { normal = \"renormalize_bake\" }",
                ),
                (M, "mips = { bake_clamp = -0.5 }"),
            ],
        ),
        (CNR, &[CNR], &[(CNR, limit_2)]),
        (
            CNR,
            &[CNR],
            &[(
                CNR,
                "mips = { bake_clamp = 2.0, normal = \"renormalize\", levels = 1 }",
            )],
        ),
    ];
    for (key, files, extra) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), files, extra);
        m.select_item(key);
        let mut h = harness(m);
        assert_eq!(
            hint(&h),
            "out of range: use more than 0, up to 1",
            "{key} {extra:?}"
        );
        type_in(&mut h, "0.5");
        assert_eq!(own(h.state(), key), Some(json!(0.5)), "{key} {extra:?}");
        assert!(!hint(&h).starts_with("out of range"), "{key} {extra:?}");
    }
}

/// A 1x1 output has one level whatever `mips.levels` says. Catches a check of the setting alone.
#[test]
fn a_1x1_coat_normal_has_no_smaller_mipmaps() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), &[CNR], &[]);
    m.select_item(CNR);
    let mut h = harness(m);
    assert_eq!(hint(&h), "Tessalith's default", "premise: 16x16 bakes");
    ImageBuffer::from_pixel(1, 1, Rgba([242u8, 128, 183, 90]))
        .save(d.path().join("textures").join(CNR))
        .unwrap();
    h.state_mut().replan();
    land(&mut h);
    let size = h.state_mut().size_of(CNR).expect("the size is known");
    assert_eq!((size.width, size.height, size.mips), (1, 1, 1), "premise");
    assert_eq!(hint(&h), "no effect: the texture has no smaller mipmaps");
}

/// Catches a disabled Bake limit row over textures no bake writes, and a row that loses its skip counts.
#[test]
fn an_all_diffuse_bulk_selection_has_no_limit_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), &[WALL, DOOR, RMAOS], &[]);
    m.click_item(WALL, false, false);
    m.click_item(DOOR, true, false);
    let mut h = harness(m);
    assert!(!has_row(&h));
    let view = h.state_mut().bulk_view();
    assert!(view.rows.iter().all(|r| r.field != LIMIT));
    assert!(
        view.rows.iter().any(|r| r.field == "mips.normal"),
        "only that row is dropped"
    );
    let (_, sum) = view
        .groups
        .iter()
        .find(|g| g.0 == PanelGroup::NormalMap)
        .unwrap();
    assert_eq!(sum.text, "not used for these textures");
    h.state_mut().click_item(RMAOS, true, false);
    h.run();
    assert_eq!(shown(&h), "0.25");
    assert_eq!(hint(&h), "applies to 1 of 3");
    let view = h.state_mut().bulk_view();
    let row = view.rows.iter().find(|r| r.field == LIMIT).unwrap();
    assert_eq!((row.applies, row.total), (1, 3));
    assert_eq!(row.skipped.iter().map(|s| s.1).sum::<usize>(), 2);
}

/// Screens for a layout review: the row on an `_rmaos` (in range and out of it), a `_cnr` and an `_m` (stored as a long number at 1100 px) and in a
/// mixed bulk selection, cropped to the centre, written to `SDC_PANEL_SHOTS`. GPU (`render_`): skipped unless that
/// variable names a folder.
#[test]
// Dev tooling, not a test: it asserts nothing and runs only with `SDC_PANEL_SHOTS` set.
fn render_bake_limit_shots() {
    let Some(out) = std::env::var_os("SDC_PANEL_SHOTS").map(std::path::PathBuf::from) else {
        eprintln!("skipped: set SDC_PANEL_SHOTS");
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    type Make = fn(&Path) -> AppModel;
    let cases: [(&str, Make); 5] = [
        ("rmaos", |d| baked(d, Some("0.4"))),
        ("range", |d| baked(d, Some("2.0"))),
        ("cnr", |d| {
            let mut m = project(d, &[CNR], &[]);
            m.select_item(CNR);
            m
        }),
        ("m", |d| {
            let limit = "mips = { bake_clamp = 0.30000000000000004 }";
            let mut m = project(d, &["clutter/bolt_n.png", M], &[(M, limit)]);
            m.select_item(M);
            m
        }),
        ("bulk", two_limits),
    ];
    for (name, make) in cases {
        for w in [1100.0, 1280.0, 1600.0] {
            let d = tempfile::tempdir().unwrap();
            let mut m = make(d.path());
            for g in PanelGroup::ALL {
                let open = g == PanelGroup::NormalMap;
                sdc_gui::model::panel_groups::set_open(&mut m.settings, g, open);
            }
            let mut h = Harness::builder()
                .with_context_setup(|ctx| {
                    sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
                })
                .with_size(egui::vec2(w, 800.0))
                .wgpu()
                .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
            h.run();
            let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
            let ppp = h.ctx.pixels_per_point();
            let img = h.render().expect("render");
            let (x, y) = ((c.min.x * ppp) as u32, (c.min.y * ppp) as u32);
            let cw = ((c.width() * ppp) as u32).min(img.width() - x);
            let ch = ((c.height() * ppp) as u32).min(img.height() - y);
            image::imageops::crop_imm(&img, x, y, cw, ch)
                .to_image()
                .save(out.join(format!("task-3-{name}-{w}.png")))
                .unwrap();
        }
    }
}
