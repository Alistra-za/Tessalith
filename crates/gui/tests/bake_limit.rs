//! The Bake limit row, `mips.bake_clamp` (Note PS4): where it shows, what its number box writes and what it never
//! touches, and the bulk panel's row. The Variance bake row above it, `mips.variance_bake` (Note PU): its defaults, what
//! it says and what a pick does, in the panel, in bulk, in the closed header and in the sources list.
use crate::support;
use eframe::egui::{self, accesskit::Role, Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use engine::config::{Subtype, Target};
use engine::decode::{decode_level, Decoded};
use engine::policy::{JobStatus, ResolvedJob};
use image::{ImageBuffer, Rgb, Rgba};
use sdc_gui::model::bulk::{plan_bulk_edit, BulkOp, Change};
use sdc_gui::model::fields::{hidden_reason, BAKE_LIMIT as LIMIT};
use sdc_gui::model::panel_groups::{panel_group, panel_views, summary, PanelGroup, SummaryExtra};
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
const M2: &str = "clutter/nut_m.png";
const BOLT_N: &str = "clutter/bolt_n.png";
const FACE_N: &str = "pbr/face_n.png";
const RFAOS: &str = "pbr/face_rfaos.png";
const SWITCH: &str = "mips.variance_bake";
/// The 8 x 8 normal of [`SMALL_M`], which is 16 x 16 like every other file.
const SMALL_N: &str = "clutter/small_n.png";
const SMALL_M: &str = "clutter/small_m.png";
const WALL: &str = "clutter/wall.png";
const DOOR: &str = "clutter/door.png";
const NOTHING_BAKES: &str = "no effect: no normal map bakes into this texture";
const SWITCHED_OFF: &str = "no effect while Variance bake is off";
const OFF: &str = "mips = { variance_bake = false }";
const ON: &str = "mips = { variance_bake = true }";
const WAITING: &str = "Wait for the plan to finish";
const NOT_A_RECEIVER: &str = "roughness, coat and complex material textures only";

/// Writes `textures/<key>` for each key: an `_n` whose columns alternate between ±0.9 in X (every footprint at the
/// limit), a `_cnr` like it with a varying alpha, a `_rmaos`, `_rfaos` or `_m` with R 0, else a colour ramp. The types come from
/// `[files]`, and `extra` holds more keys of a file's entry, of `[subtypes.rmaos]` under the key `rmaos`, or of
/// `[defaults]` under the key `defaults`.
fn project(dir: &Path, files: &[&str], extra: &[(&str, &str)]) -> AppModel {
    let root = dir.join("textures");
    let mut toml = String::from("[defaults]\n");
    let more = |toml: &mut String, key: &str| {
        for (_, line) in extra.iter().filter(|(k, _)| *k == key) {
            writeln!(toml, "{line}").unwrap();
        }
    };
    more(&mut toml, "defaults");
    toml.push_str("[subtypes.rmaos]\nformat = \"rgba8\"\n");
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
            Some("rfaos.png") => (
                "skin_rfaos",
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

/// The selected texture, the files and their extra settings (`project`).
type Setup<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, &'a str)]);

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

/// Press the reset button of the row named `row`.
fn reset(h: &mut App, row: &str) {
    let at = h
        .get_by_role_and_label(Role::Button, &format!("Reset {row}"))
        .rect()
        .center();
    h.hover_at(at);
    h.run();
    h.drag_at(at);
    h.drop_at(at);
    land(h);
}

/// Decoded R of mip 1 of the exported texture `key`: one value, as every footprint is alike.
fn mip1_r(m: &AppModel, key: &str) -> u8 {
    let p = m.sets_root().join(&m.item(key).unwrap().job_key);
    let f =
        engine::dds::read_dds(&std::fs::read(&p).unwrap_or_else(|e| panic!("{p:?}: {e}"))).unwrap();
    let (w, h, r) = f.levels[1].clone();
    let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
        panic!("LDR expected")
    };
    assert!(px.iter().all(|p| p[0] == px[0][0]));
    px[0][0]
}

/// Catches a row on every texture, one missing on the complex `_m`, and one listed away from Variance bake.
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
    let mut m = project(d.path(), &[RMAOS, RFAOS, CNR, M, WALL], &[]);
    for (key, st) in [
        (RMAOS, Subtype::Rmaos),
        (RFAOS, Subtype::SkinRfaos),
        (CNR, Subtype::CoatNormal),
        (M, Subtype::ComplexMaterial),
    ] {
        assert_eq!(job(&m, key).profile.subtype, st, "premise: {key}");
        let views = panel_views(m.target, job(&m, key));
        let at = |f: &str| views.iter().position(|v| v.field == f);
        let switch = at(SWITCH).expect("Variance bake");
        assert_eq!(at(LIMIT), Some(switch + 1), "{key}");
        assert_eq!(views[switch + 1].label, "Bake limit");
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
    reset(&mut h, "Bake limit");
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
    assert_eq!(mip1_r(&m, RMAOS), 102);
}

/// Catches an idle text read from state only the full plan refreshes.
#[test]
fn the_fast_replan_and_the_full_plan_agree_after_a_switch() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(baked(d.path(), Some("0.4")));
    let state = |h: &App| {
        let j = job(h.state(), RMAOS);
        (j.bake.clone(), j.profile.mips.bake_clamp, hint(h))
    };
    let first = state(&h);
    assert!(first.0.is_some(), "premise: it bakes");
    for value in [false, true] {
        let (partial, full) = held_edit(h.state_mut(), |m| {
            m.set_field(RMAOS, SWITCH, json!(value));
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
        assert_eq!(after_full.0.is_some(), value, "{value}");
        assert_eq!(after_full.1, 0.4, "{value}");
        let want = if value {
            "from this texture's settings"
        } else {
            SWITCHED_OFF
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
        &[(SMALL_M, "mips = { levels = 3, variance_bake = true }")],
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
    /// The texture, the files, their extra settings and the idle text.
    type Case<'a> = (
        &'a str,
        &'a [&'a str],
        &'a [(&'a str, &'a str)],
        Option<&'a str>,
    );
    let cases: [Case<'_>; 8] = [
        (RMAOS, &[N, RMAOS], &[], None),
        (RMAOS, &[RMAOS], &[], Some(NOTHING_BAKES)),
        (M, &[BOLT_N, M], &[(M, ON)], None),
        (CNR, &[CNR], &[], None),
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
    assert_eq!(normal_map(&mut h), "Variance bake on, Bake limit: mixed");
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
    assert_eq!(normal_map(&mut h), "Variance bake on, Bake limit 0.3");
    assert!(copy_offers(h.state_mut()), "the texture's own value");
    reset(&mut h, "Bake limit");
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
    let cases: [Setup<'_>; 5] = [
        (RMAOS, &[N, RMAOS], &[(RMAOS, limit_2)]),
        (RMAOS, &[RMAOS], &[(RMAOS, "mips = { bake_clamp = 0.0 }")]),
        (
            M,
            &[BOLT_N, M],
            &[(M, "mips = { bake_clamp = -0.5, variance_bake = true }")],
        ),
        (CNR, &[CNR], &[(CNR, limit_2)]),
        (
            CNR,
            &[CNR],
            &[(
                CNR,
                "mips = { bake_clamp = 2.0, variance_bake = false, levels = 1 }",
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
    assert!(view
        .rows
        .iter()
        .all(|r| ![SWITCH, LIMIT].contains(&r.field)));
    assert!(
        view.rows.iter().any(|r| r.field == "mips.normal_base"),
        "only those rows are dropped"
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

fn own_switch(m: &AppModel, key: &str) -> Option<Value> {
    m.project.as_ref().unwrap().file_value(key, SWITCH)
}

/// The text the Variance bake combo shows, `None` where the row is not drawn.
fn switch_shown(h: &App) -> Option<String> {
    h.query_by_role_and_label(Role::ComboBox, "Variance bake")
        .map(|n| n.accesskit_node().value().unwrap_or_default())
}

/// Pick `option` in the Variance bake combo and let the plan land.
fn pick(h: &mut App, option: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Variance bake")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, option).click();
    land(h);
}

/// The header text of the Normal map group on the single panel.
fn header_of(m: &AppModel, key: &str) -> String {
    let j = job(m, key);
    let extra = SummaryExtra { channels: None };
    summary(
        PanelGroup::NormalMap,
        &panel_views(m.target, j),
        m.target,
        &j.profile,
        &extra,
    )
    .text
}

fn select(m: &mut AppModel, keys: &[&str]) {
    m.click_item(keys[0], false, false);
    for k in &keys[1..] {
        m.click_item(k, true, false);
    }
    assert_eq!(m.in_bulk(), keys.len() > 1);
}

fn bulk_header(m: &mut AppModel) -> String {
    let view = m.bulk_view();
    let g = view.groups.iter().find(|g| g.0 == PanelGroup::NormalMap);
    g.unwrap().1.text.clone()
}

/// Every type a bake can write into beside the normal it reads, an `_m` that is off, and textures no bake writes.
const EACH_TYPE: [&str; 8] = [N, RMAOS, FACE_N, RFAOS, CNR, BOLT_N, M, WALL];

/// Catches a row on the normal map or a diffuse, one missing on one of the four, one below Bake limit, and the retired
/// row left anywhere.
#[test]
fn the_switch_shows_above_bake_limit_on_the_four_types() {
    let reg = engine::presets::PresetRegistry::builtin().unwrap();
    for st in Subtype::ALL {
        let p = reg.base_profile(Target::Cs, st);
        let want = (!st.receives_variance()).then_some(NOT_A_RECEIVER);
        assert_eq!(hidden_reason(&p, SWITCH), want, "{st:?}");
    }
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), &EACH_TYPE, &[]);
    for key in EACH_TYPE {
        let views = panel_views(m.target, job(&m, key));
        let at = |f: &str| views.iter().position(|v| v.field == f);
        let receives = [RMAOS, RFAOS, CNR, M].contains(&key);
        assert_eq!(at(SWITCH).is_some(), receives, "{key}");
        if let Some(n) = at(SWITCH) {
            assert_eq!(views[n].label, "Variance bake");
            assert_eq!(at(LIMIT), Some(n + 1), "{key}");
        }
    }
    m.select_item(WALL);
    let mut h = harness(m);
    for key in EACH_TYPE {
        h.state_mut().select_item(key);
        h.run();
        let receives = [RMAOS, RFAOS, CNR, M].contains(&key);
        assert_eq!(switch_shown(&h).is_some(), receives, "{key}: drawn");
        assert_eq!(h.query_all_by_label("Normal handling").count(), 0, "{key}");
        if receives {
            let combo = h.get_by_role_and_label(Role::ComboBox, "Variance bake");
            let gap = box_rect(&h).top() - combo.rect().bottom();
            assert!((0.0..12.0).contains(&gap), "{key}: right above, {gap} px");
        }
    }
}

/// Catches one default for every type, a `null` the profile's missing key gives, and a reader that forgets the type.
#[test]
fn the_default_is_the_types_own() {
    let d = tempfile::tempdir().unwrap();
    let m = project(d.path(), &EACH_TYPE, &[]);
    let mut h = harness(m);
    for (key, on) in [(RMAOS, true), (RFAOS, true), (CNR, true), (M, false)] {
        let m = h.state();
        let views = panel_views(m.target, job(m, key));
        let view = views.iter().find(|v| v.field == SWITCH).expect("the row");
        assert_eq!(view.value, json!(on), "{key}: the panel");
        assert_eq!((view.provenance.as_str(), view.edited), ("builtin", false));
        let preset = sdc_gui::ui::presets::value_of(&job(m, key).profile, SWITCH);
        assert_eq!(preset, json!(on), "{key}: the preset editor's reader");
        let rows = sdc_gui::model::bulk::bulk_fields(m, &[key.into(), WALL.into()]);
        let row = rows.iter().find(|r| r.field == SWITCH).expect("a bulk row");
        assert_eq!(row.value, Some(json!(on)), "{key}: bulk");
        h.state_mut().select_item(key);
        h.run();
        let text = if on { "On" } else { "Off" };
        assert_eq!(switch_shown(&h).as_deref(), Some(text), "{key}: drawn");
    }
}

/// Catches a reason that comes after "no normal map bakes", one that only the `_cnr` gives, and a box greyed while off.
#[test]
fn off_says_why_bake_limit_has_no_effect() {
    let cases: [Setup<'_>; 6] = [
        (RMAOS, &[N, RMAOS], &[(RMAOS, OFF)]),
        (RMAOS, &[RMAOS], &[(RMAOS, OFF)]),
        (RFAOS, &[FACE_N, RFAOS], &[(RFAOS, OFF)]),
        (CNR, &[CNR], &[(CNR, OFF)]),
        (M, &[BOLT_N, M], &[(M, OFF)]),
        (M, &[BOLT_N, M], &[]),
    ];
    for (key, files, extra) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), files, extra);
        m.select_item(key);
        let mut h = harness(m);
        assert_eq!(hint(&h), SWITCHED_OFF, "{key} {extra:?}");
        type_in(&mut h, "0.5");
        assert_eq!(own(h.state(), key), Some(json!(0.5)), "{key}: a live box");
        assert_eq!(hint(&h), SWITCHED_OFF, "{key}: after the edit");
    }
}

/// Catches an off text on every texture without a bake: these are on, and what is missing is the normal map.
#[test]
fn on_without_a_normal_keeps_the_old_reason() {
    let cases: [Setup<'_>; 3] = [
        (RMAOS, &[RMAOS], &[]),
        (RFAOS, &[RFAOS], &[(RFAOS, ON)]),
        (M, &[M], &[(M, ON)]),
    ];
    for (key, files, extra) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), files, extra);
        m.select_item(key);
        assert_eq!(hint(&harness(m)), NOTHING_BAKES, "{key}");
    }
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), &[BOLT_N, M], &[(M, ON)]);
    assert!(job(&m, M).bake.is_some(), "premise: a decided _n bakes");
    m.accept = engine::policy::AcceptSuggestions::None;
    m.clear_field(BOLT_N, "subtype");
    idle(&mut m);
    assert!(
        m.undecided_keys().iter().any(|k| k == BOLT_N),
        "premise: undecided"
    );
    m.select_item(M);
    assert_eq!(hint(&harness(m)), NOTHING_BAKES, "an undecided _n");
}

/// Catches a pick written to the `_n`, one that plans nothing, and a reset that writes the default instead of removing
/// the key.
#[test]
fn switching_off_and_resetting_replans() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(baked(d.path(), None));
    assert!(job(h.state(), RMAOS).bake.is_some(), "premise: it bakes");
    pick(&mut h, "Off");
    assert_eq!(own_switch(h.state(), RMAOS), Some(json!(false)));
    assert_eq!(own_switch(h.state(), N), None);
    assert!(
        job(h.state(), RMAOS).bake.is_none(),
        "the plan bakes nothing"
    );
    assert_eq!(switch_shown(&h).as_deref(), Some("Off"));
    reset(&mut h, "Variance bake");
    assert_eq!(own_switch(h.state(), RMAOS), None, "the key is gone");
    assert!(job(h.state(), RMAOS).bake.is_some(), "it bakes again");
    assert_eq!(switch_shown(&h).as_deref(), Some("On"));
}

/// An `_rmaos` (on), an `_m` (off) and an `_n`. Catches a bulk value read from the unserialised key (both would be
/// "not set"), a write to the `_n`, and an off note that hides the reach or the skip reason.
#[test]
fn bulk_switches_the_receivers_and_skips_the_rest() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), &[N, RMAOS, BOLT_N, M], &[]);
    select(&mut m, &[N, M, RMAOS]);
    let mut h = harness(m);
    let row = |h: &mut App, field: &str| {
        let view = h.state_mut().bulk_view();
        view.rows.iter().find(|r| r.field == field).unwrap().clone()
    };
    assert_eq!(switch_shown(&h).as_deref(), Some("\u{2014} mixed"));
    let r = row(&mut h, SWITCH);
    assert_eq!((r.value.clone(), r.applies, r.total), (None, 2, 3));
    assert_eq!(r.skipped, [(NOT_A_RECEIVER.to_string(), 1)]);
    assert_eq!(hint(&h), "applies to 2 of 3", "one receiver bakes");
    pick(&mut h, "Off");
    let switches = |h: &App| [RMAOS, M, N].map(|k| own_switch(h.state(), k));
    assert_eq!(switches(&h), [Some(json!(false)), Some(json!(false)), None]);
    let report = h.state().bulk.report.clone();
    assert_eq!(
        report,
        Some(format!(
            "Variance bake: written to 2 of 3; locked on 1 of 3: {NOT_A_RECEIVER}"
        ))
    );
    assert_eq!(switch_shown(&h).as_deref(), Some("Off"));
    let note = format!("{SWITCHED_OFF} · applies to 2 of 3");
    assert_eq!(hint(&h), note, "every receiver is off");
    let hover = row(&mut h, LIMIT).hover;
    assert_eq!(hover, format!("{note}\nlocked on 1 of 3: {NOT_A_RECEIVER}"));
    type_in(&mut h, "0.5");
    assert_eq!(own(h.state(), RMAOS), Some(json!(0.5)), "a live box");
    pick(&mut h, "On");
    assert_eq!(hint(&h), "applies to 2 of 3");
    assert!(job(h.state(), M).bake.is_some(), "the _m bakes its gloss");
    reset(&mut h, "Variance bake");
    assert_eq!(switches(&h), [None, None, None]);
}

/// The off note of a bulk selection follows the document while the plan of the pick still runs, as the row's own value
/// does (Note FB3), and an out-of-range limit is no "no effect". Catches a note read from the landed jobs alone.
#[test]
fn the_bulk_off_note_agrees_with_the_switch_above_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), &[N, RMAOS, RMAOS2], &[]);
    select(&mut m, &[RMAOS, RMAOS2]);
    let seen = |m: &mut AppModel| {
        let view = m.bulk_view();
        let row = |f: &str| view.rows.iter().find(|r| r.field == f).unwrap();
        (row(SWITCH).value.clone(), row(LIMIT).hover.clone())
    };
    let keys = [RMAOS.to_string(), RMAOS2.to_string()];
    let off = (
        Some(json!(false)),
        format!("{SWITCHED_OFF} · applies to 2 of 2"),
    );
    let on = (Some(json!(true)), "applies to 2 of 2".to_string());
    for (v, want) in [(false, off), (true, on)] {
        m.apply_bulk_edit(&keys, SWITCH, BulkOp::Set(json!(v)));
        assert!(m.busy(), "premise: the plan runs");
        assert_eq!(seen(&mut m), want, "{v}: while it runs");
        idle(&mut m);
        assert_eq!(seen(&mut m), want, "{v}: landed");
    }
    let bad = "mips = { bake_clamp = 2.0, variance_bake = false }";
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), &[RMAOS, RMAOS2], &[(RMAOS, bad), (RMAOS2, bad)]);
    select(&mut m, &[RMAOS, RMAOS2]);
    let error = "applies to 2 of 2";
    assert_eq!(seen(&mut m).1, error, "an error, not idle");
    m.hold_plan_results = true;
    m.apply_bulk_edit(&keys, LIMIT, BulkOp::Set(json!(0.5)));
    let idle_note = format!("{SWITCHED_OFF} · applies to 2 of 2");
    assert_eq!(seen(&mut m).1, idle_note, "repaired, no plan landed");
    m.undo();
    assert_eq!(seen(&mut m).1, error, "undone, no plan landed");
}

/// Two `_m` that become diffuse, two diffuses that become `_m`, and two `_m` whose own type is cleared, with their own
/// switch and limit. Catches a bulk pick, a reset or a copy decided from the landed type while that change is planned:
/// it would write the switch onto a texture that is a diffuse by then.
#[test]
fn the_bake_rows_wait_for_a_type_change() {
    let own_both = "mips = { variance_bake = false, bake_clamp = 0.4 }";
    let copied = "mips = { variance_bake = true, bake_clamp = 0.16 }";
    let cases = [
        ([M, M2], Some("diffuse")),
        ([WALL, DOOR], Some("complex_material")),
        ([M, M2], None),
    ];
    for (keys, to) in cases {
        let d = tempfile::tempdir().unwrap();
        let extra = [
            (M, own_both),
            (M2, own_both),
            (WALL, own_both),
            (DOOR, own_both),
            (RMAOS, copied),
        ];
        let mut m = project(d.path(), &[M, M2, WALL, DOOR, RMAOS], &extra);
        select(&mut m, &keys);
        let mut h = harness(m);
        let m = h.state_mut();
        let keys = keys.map(str::to_string);
        let (partial, full) = held_edit(m, |m| {
            let op = to.map_or(BulkOp::Clear, |t| BulkOp::Set(json!(t)));
            m.apply_bulk_edit(&keys, "subtype", op);
        });
        let docs = |m: &AppModel| {
            let p = m.project.as_ref().unwrap();
            [M, M2, WALL, DOOR].map(|k| p.entry_fields(k))
        };
        let (before, pushes) = (docs(m), m.history.pushes);
        for (field, set) in [(SWITCH, json!(true)), (LIMIT, json!(0.5))] {
            for op in [BulkOp::Set(set), BulkOp::Clear] {
                m.apply_bulk_edit(&keys, field, op.clone());
                let report = m.bulk.report.clone().unwrap();
                assert!(report.contains(WAITING), "{to:?} {op:?}: {report}");
                assert_eq!(docs(m), before, "{to:?} {field} {op:?}");
            }
        }
        m.apply_copy_settings(RMAOS, &keys, &[SWITCH.into(), LIMIT.into()]);
        let report = m.bulk.report.clone().unwrap();
        assert_eq!(report.matches(WAITING).count(), 2, "{to:?}: {report}");
        assert_eq!(docs(m), before, "{to:?}: copy");
        assert_eq!(m.history.pushes, pushes, "{to:?}: no step");
        for r in m.bulk_view().rows.iter() {
            if [SWITCH, LIMIT].contains(&r.field) {
                assert_eq!((r.applies, r.edited), (0, 0), "{to:?}");
                assert_eq!(r.skipped, [(WAITING.to_string(), 2)], "{to:?}");
            }
        }
        h.run();
        assert!(switch_shown(&h).is_some(), "{to:?}: the row stays");
        assert_eq!(hint(&h), format!("{WAITING} · applies to 0 of 2"), "{to:?}");
        for (role, name) in [
            (Role::ComboBox, "Variance bake"),
            (Role::SpinButton, "Bake limit"),
        ] {
            let node = h.get_by_role_and_label(role, name);
            assert!(node.accesskit_node().is_disabled(), "{to:?}: {name}");
        }
        assert_eq!(h.query_all_by_label("Reset Variance bake").count(), 0);
        support::instant_tips(&h.ctx);
        let mark = h.get_by_label("Help: Variance bake").rect().center();
        h.hover_at(mark);
        h.run();
        let general = "Writes to this texture; the normal map is only read.";
        assert!(
            h.query_by_label_contains(general).is_some(),
            "{to:?}: an `_m` reads its set's normal map"
        );
        h.hover_at(egui::pos2(1.0, 1.0));
        h.state_mut().handle_held(partial);
        assert!(h.state().full_plan_pending(), "premise: only the partial");
        h.run();
        let receives = to == Some("complex_material");
        let want = if receives {
            Change::Write
        } else {
            Change::Skip(NOT_A_RECEIVER.into())
        };
        for op in [BulkOp::Set(json!(true)), BulkOp::Clear] {
            let plan = plan_bulk_edit(h.state(), &keys, SWITCH, &op);
            assert!(plan.iter().all(|(_, c)| *c == want), "{to:?}: {plan:?}");
        }
        assert_eq!(switch_shown(&h).is_some(), receives, "{to:?}: the partial");
        if receives {
            let combo = h.get_by_role_and_label(Role::ComboBox, "Variance bake");
            assert!(!combo.accesskit_node().is_disabled(), "live again");
            assert_eq!(hint(&h), format!("{SWITCHED_OFF} · applies to 2 of 2"));
        }
        let m = h.state_mut();
        m.handle_held(full);
        m.hold_plan_results = false;
        idle(m);
        let (switch, limit) = match to {
            Some("complex_material") => (json!(true), json!(0.5)),
            // With no type of its own the `_m` lands as one no bake writes.
            _ => (json!(false), json!(0.4)),
        };
        m.apply_bulk_edit(&keys, SWITCH, BulkOp::Set(json!(true)));
        m.apply_bulk_edit(&keys, LIMIT, BulkOp::Set(json!(0.5)));
        let report = m.bulk.report.clone().unwrap();
        assert!(!report.contains(WAITING), "{to:?}: landed: {report}");
        for k in &keys {
            assert_eq!(own_switch(m, k), Some(switch.clone()), "{to:?}: landed");
            assert_eq!(own(m, k), Some(limit.clone()), "{to:?}: landed");
        }
    }
}

/// The wait is for the texture's own type change only. Catches a guard over every edit in flight, and one that refuses a
/// copy that decides the type itself.
#[test]
fn only_an_unknown_type_makes_the_bake_rows_wait() {
    let d = tempfile::tempdir().unwrap();
    let extra = [(RMAOS, "mips = { variance_bake = true, bake_clamp = 0.16 }")];
    let mut m = project(d.path(), &[M, M2, WALL, RMAOS], &extra);
    let _held = held_edit(&mut m, |m| {
        m.set_field(M, "subtype", json!("diffuse"));
        m.set_field(M2, "mips.levels", json!(3));
    });
    let keys = [M, M2, WALL].map(str::to_string);
    let plan = plan_bulk_edit(&m, &keys, SWITCH, &BulkOp::Set(json!(true)));
    let skip = |why: &str| Change::Skip(why.to_string());
    let want = [skip(WAITING), Change::Write, skip(NOT_A_RECEIVER)];
    let got: Vec<Change> = plan.into_iter().map(|(_, c)| c).collect();
    assert_eq!(got, want);
    let fields = ["subtype", SWITCH, LIMIT].map(str::to_string);
    m.apply_copy_settings(RMAOS, &[M.to_string()], &fields);
    assert_eq!(
        own_switch(&m, M),
        Some(json!(true)),
        "the type is copied too"
    );
    assert_eq!(own(&m, M), Some(json!(0.16)));
}

/// The engine reads `[files."clutter/bolt_m"]` as the entry of `bolt_m.png`, and an edit keeps that spelling. Catches a
/// wait that looks the changed entry up by the texture's full name only, also when its last field, the type, is cleared.
#[test]
fn an_entry_without_the_extension_makes_the_bake_rows_wait_too() {
    for to in [Some("diffuse"), None] {
        let d = tempfile::tempdir().unwrap();
        drop(project(d.path(), &[M, RMAOS], &[(RMAOS, ON)]));
        let root = d.path().join("textures");
        let toml = std::fs::read_to_string(root.join("sdc.toml")).unwrap();
        let bare = toml.replace("clutter/bolt_m.png", "clutter/Bolt_m");
        assert_ne!(bare, toml);
        std::fs::write(root.join("sdc.toml"), bare).unwrap();
        let mut m = support::opened_as_the_app(root, d.path().join("export"));
        assert!(job(&m, M).profile.subtype.receives_variance(), "premise");
        let _held = held_edit(&mut m, |m| match to {
            Some(t) => m.set_field(M, "subtype", json!(t)),
            None => m.clear_field(M, "subtype"),
        });
        assert!(m.dirty_keys.contains("clutter/Bolt_m"), "premise");
        let keys = [M.to_string()];
        for op in [BulkOp::Set(json!(true)), BulkOp::Clear] {
            let plan = plan_bulk_edit(&m, &keys, SWITCH, &op);
            assert_eq!(plan[0].1, Change::Skip(WAITING.into()), "{to:?} {op:?}");
        }
        m.apply_copy_settings(RMAOS, &keys, &[SWITCH.into()]);
        assert_eq!(own_switch(&m, M), None, "{to:?}: copy");
    }
}

/// A full plan that fails before the partial of a type change leaves the old jobs with no plan on its way. Catches writes
/// decided from those jobs, a row that says to wait for a plan nobody runs, and one still off once the plan is run again.
#[test]
fn a_failed_plan_keeps_the_bake_rows_off_until_the_next_one() {
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    const AGAIN: &str = "The plan must run again first.";
    for (keys, to) in [([M, M2], "diffuse"), ([WALL, DOOR], "complex_material")] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), &[M, M2, WALL, DOOR, RMAOS], &[(RMAOS, ON)]);
        select(&mut m, &keys);
        let keys = keys.map(str::to_string);
        let (partial, _full) = held_edit(&mut m, |m| {
            m.apply_bulk_edit(&keys, "subtype", BulkOp::Set(json!(to)));
        });
        m.handle_held(WorkerMsg::Planned {
            generation: m.generation(),
            result: Err(PlanFailure {
                exit_code: 2,
                message: "the input folder is gone".into(),
            }),
        });
        m.handle_held(partial);
        m.dialog = None;
        for field in [SWITCH, LIMIT] {
            for op in [BulkOp::Set(json!(0.5)), BulkOp::Clear] {
                for (k, c) in plan_bulk_edit(&m, &keys, field, &op) {
                    assert_eq!(c, Change::Skip(AGAIN.into()), "{to}: {k} {field}");
                }
            }
        }
        m.apply_copy_settings(RMAOS, &keys, &[SWITCH.into()]);
        assert_eq!(own_switch(&m, &keys[0]), None, "{to}: copy");
        let view = m.bulk_view();
        let row = view.rows.iter().find(|r| r.field == SWITCH).unwrap();
        let note = "The plan must run again first · applies to 0 of 2";
        assert_eq!(row.hover.lines().next(), Some(note), "{to}");
        m.hold_plan_results = false;
        m.replan();
        idle(&mut m);
        m.apply_bulk_edit(&keys, SWITCH, BulkOp::Set(json!(true)));
        let on = (to == "complex_material").then_some(json!(true));
        for k in &keys {
            assert_eq!(own_switch(&m, k), on, "{to}: planned again");
        }
    }
}

/// An `_rmaos` that is off beside a diffuse whose new type is planned. Catches an off note that goes away for a texture no
/// bake writes before or after, and one that stays for a texture about to become a receiver.
#[test]
fn a_type_change_outside_the_bake_keeps_the_bulk_off_note() {
    for (to, off) in [("normal", true), ("complex_material", false)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), &[RMAOS, WALL], &[(RMAOS, OFF)]);
        select(&mut m, &[RMAOS, WALL]);
        let _held = held_edit(&mut m, |m| m.set_field(WALL, "subtype", json!(to)));
        let view = m.bulk_view();
        let row = view.rows.iter().find(|r| r.field == LIMIT).unwrap();
        assert_eq!(row.skipped, [(WAITING.to_string(), 1)], "premise: {to}");
        assert_eq!(
            row.hover.starts_with(SWITCHED_OFF),
            off,
            "{to}: {}",
            row.hover
        );
    }
}

const ROCK: &str = "pbr/rock_rmaos";
/// Its key without what follows the last dot is [`ROCK`].
const DOTTED: &str = "pbr/rock_rmaos.v2_rmaos";

/// The PBR sets `rock` and `rock_rmaos.v2`, each with a bumpy normal and a roughness of 0 that is packed; `more` is added
/// to `sdc.toml`.
fn two_packed(dir: &Path, more: &str) -> AppModel {
    let pbr = dir.join("textures/pbr");
    std::fs::create_dir_all(&pbr).unwrap();
    let mut toml = String::from("[subtypes.rmaos]\nformat = \"rgba8\"\n");
    for base in ["rock", "rock_rmaos.v2"] {
        let save = |end: &str, px: &dyn Fn(u32) -> [u8; 3]| {
            ImageBuffer::from_fn(16, 16, |x, _| Rgb(px(x)))
                .save(pbr.join(format!("{base}{end}.png")))
                .unwrap();
        };
        save("", &|x| [(x * 16) as u8, 90, 90]);
        save("_n", &|x| {
            [if x.is_multiple_of(2) { 242 } else { 13 }, 128, 183]
        });
        save("_roughness", &|_| [0; 3]);
        for (end, st) in [("", "pbr_albedo"), ("_n", "pbr_normal")] {
            writeln!(toml, "[files.\"pbr/{base}{end}.png\"]\nsubtype = \"{st}\"").unwrap();
        }
    }
    let root = dir.join("textures");
    std::fs::write(root.join("sdc.toml"), toml + more).unwrap();
    let mut m = support::opened_as_the_app(root, dir.join("export"));
    support::open_texture_groups(&mut m);
    for key in [ROCK, DOTTED] {
        assert!(job(&m, key).pack.is_some(), "premise: {key} is packed");
    }
    m
}

/// Whether each of the two packed outputs bakes: by its plan, then by the DDS an export writes (R 128 at the limit).
fn packed_bakes(m: &mut AppModel) -> [bool; 2] {
    let planned = [ROCK, DOTTED].map(|k| job(m, k).bake.is_some());
    support::export_through(m);
    idle(m);
    let written = [ROCK, DOTTED].map(|k| match mip1_r(m, k) {
        0 => false,
        128 => true,
        r => panic!("{k}: {r}"),
    });
    assert_eq!(planned, written, "the plan and the files");
    planned
}

/// The table spelled exactly `table`, as text.
fn table(m: &AppModel, table: &str) -> Option<String> {
    m.project.as_ref().unwrap().exact_file_entry_text(table)
}

/// A packed output's key has no extension, so the dot in `rock_rmaos.v2_rmaos` is part of its name and the table of
/// `rock_rmaos` is another texture's. Catches an edit, a bulk edit, a reset or a copy that lands there: the next export
/// would then bake the wrong texture.
#[test]
fn a_packed_bake_edit_leaves_another_textures_table_alone() {
    type Edit = fn(&mut AppModel, bool);
    let ways: [(&str, Edit); 3] = [
        ("single", |m, on| m.set_field(DOTTED, SWITCH, json!(on))),
        ("bulk", |m, on| {
            let keys = [DOTTED.to_string()];
            m.apply_bulk_edit(&keys, SWITCH, BulkOp::Set(json!(on)));
        }),
        ("copy", |m, on| {
            m.set_field(RFAOS, SWITCH, json!(on));
            idle(m);
            m.apply_copy_settings(RFAOS, &[DOTTED.to_string()], &[SWITCH.to_string()]);
        }),
    ];
    for (what, edit) in ways {
        let d = tempfile::tempdir().unwrap();
        let rfaos = d.path().join("textures").join(RFAOS);
        std::fs::create_dir_all(rfaos.parent().unwrap()).unwrap();
        ImageBuffer::from_pixel(16, 16, Rgba([0u8, 0, 200, 255]))
            .save(&rfaos)
            .unwrap();
        let more =
            format!("[files.\"{RFAOS}\"]\nsubtype = \"skin_rfaos\"\n[files.\"{ROCK}\"]\n{ON}\n");
        let mut m = two_packed(d.path(), &more);
        let other = table(&m, ROCK);
        assert!(other.is_some(), "premise");
        assert_eq!(packed_bakes(&mut m), [true; 2], "{what}: premise");
        edit(&mut m, false);
        idle(&mut m);
        assert_eq!(table(&m, ROCK), other, "{what}");
        assert_eq!(packed_bakes(&mut m), [true, false], "{what}: off");
        let keys = [DOTTED.to_string(), ROCK.to_string()];
        let rows = sdc_gui::model::bulk::bulk_fields(&m, &keys);
        let row = rows.iter().find(|r| r.field == SWITCH).unwrap();
        assert_eq!((row.value.clone(), row.edited), (None, 2), "{what}");
        // A reset with nothing of its own left clears nothing of the other's.
        for _ in 0..2 {
            m.clear_field(DOTTED, SWITCH);
            m.apply_bulk_edit(&keys[..1], SWITCH, BulkOp::Clear);
            idle(&mut m);
        }
        assert_eq!(table(&m, ROCK), other, "{what}: reset");
        assert_eq!(table(&m, DOTTED), None, "{what}: reset");
        assert_eq!(packed_bakes(&mut m), [true; 2], "{what}: reset");
        let rows = sdc_gui::model::bulk::bulk_fields(&m, &keys);
        let row = rows.iter().find(|r| r.field == SWITCH).unwrap();
        assert_eq!(row.edited, 1, "{what}: only the other's is left");
        m.set_field(ROCK, SWITCH, json!(false));
        assert!(m.busy(), "premise: the plan runs");
        let rows = sdc_gui::model::bulk::bulk_fields(&m, &keys[..1]);
        let row = rows.iter().find(|r| r.field == SWITCH).unwrap();
        assert_eq!(row.value, Some(json!(true)), "{what}: while it runs");
    }
}

/// The engine also reads a packed output's table under its virtual file name, after the one without the extension. Catches
/// a pick it overrides, a reset that leaves it, and a copy that cannot read it.
#[test]
fn a_packed_textures_full_name_table_is_read_written_and_reset() {
    let full = format!("{ROCK}.png");
    let d = tempfile::tempdir().unwrap();
    let more = format!(
        "[files.\"{ROCK}\"]\nmips = {{ bake_clamp = 0.16, variance_bake = true }}\n\
         [files.\"{full}\"]\nmips = {{ bake_clamp = 0.25, variance_bake = false }}\n"
    );
    let mut m = two_packed(d.path(), &more);
    assert_eq!(
        packed_bakes(&mut m),
        [false, true],
        "premise: the full name"
    );
    m.apply_copy_settings(ROCK, &[DOTTED.to_string()], &[SWITCH.to_string()]);
    idle(&mut m);
    assert_eq!(packed_bakes(&mut m), [false; 2], "copied");
    m.select_item(ROCK);
    let mut h = harness(m);
    pick(&mut h, "On");
    assert_eq!(switch_shown(&h).as_deref(), Some("On"));
    assert_eq!(packed_bakes(h.state_mut()), [true, false], "picked");
    pick(&mut h, "Off");
    for row in ["Variance bake", "Bake limit"] {
        reset(&mut h, row);
        assert_eq!(
            h.query_all_by_label(&format!("Reset {row}")).count(),
            0,
            "{row}: nothing of its own is left"
        );
    }
    let m = h.state_mut();
    assert_eq!((table(m, ROCK), table(m, &full)), (None, None));
    assert_eq!(packed_bakes(m), [true, false], "reset");
}

/// A packed output's type is its recipe's, whatever its entry says. Catches a copy that judges the switch by the copied
/// type: an `_rmaos`' switch and type written onto a packed `_p`, and a diffuse's switch refused by a packed `_rmaos`.
#[test]
fn a_copy_onto_a_packed_texture_judges_it_by_its_recipe() {
    const TYPE: &str = "Texture type: written to 0 of 1; locked on 1 of 1: the type comes from what is packed into this texture";
    for (from, to, own, written) in [
        (RMAOS, "pbr/rock_p", true, None),
        (WALL, ROCK, false, Some(json!(false))),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        for (key, st) in [(RMAOS, "rmaos"), (WALL, "diffuse")] {
            std::fs::create_dir_all(root.join(key).parent().unwrap()).unwrap();
            ImageBuffer::from_pixel(16, 16, Rgb([0u8, 90, 200]))
                .save(root.join(key))
                .unwrap();
            let line = format!("[files.\"{key}\"]\nsubtype = \"{st}\"\n");
            std::fs::write(d.path().join(st), line).unwrap();
        }
        ImageBuffer::from_fn(16, 16, |x, _| image::Luma([(x * 16) as u8]))
            .save({
                std::fs::create_dir_all(root.join("pbr")).unwrap();
                root.join("pbr/rock_height.png")
            })
            .unwrap();
        let more = ["rmaos", "diffuse"].map(|f| std::fs::read_to_string(d.path().join(f)).unwrap());
        let mut m = two_packed(d.path(), &more.concat());
        let recipe = job(&m, to).profile.subtype;
        assert!(job(&m, to).pack.is_some(), "premise: {to}");
        m.set_field(from, SWITCH, json!(own));
        idle(&mut m);
        for fields in [["subtype", SWITCH], [SWITCH, "subtype"]] {
            m.apply_copy_settings(from, &[to.to_string()], &fields.map(str::to_string));
            idle(&mut m);
            let report = m.bulk.report.clone().unwrap();
            assert!(report.contains(TYPE), "{to}: {report}");
            assert_eq!(
                report.contains(NOT_A_RECEIVER),
                written.is_none(),
                "{report}"
            );
            let p = m.project.as_ref().unwrap();
            assert_eq!(p.file_value(to, SWITCH), written, "{to}");
            assert_eq!(p.file_value(to, "subtype"), None, "{to}");
            assert_eq!(job(&m, to).profile.subtype, recipe);
        }
    }
}

/// An entry's Texture type does nothing on a packed output, so it never makes the bake rows wait. Catches a comparison of
/// that dead type with the recipe's.
#[test]
fn a_dead_type_on_a_packed_texture_does_not_make_it_wait() {
    let d = tempfile::tempdir().unwrap();
    let more = format!("[files.\"{ROCK}\"]\nsubtype = \"diffuse\"\n");
    let mut m = two_packed(d.path(), &more);
    let _held = held_edit(&mut m, |m| m.set_field(ROCK, "mips.levels", json!(3)));
    let keys = [ROCK.to_string()];
    let plan = plan_bulk_edit(&m, &keys, SWITCH, &BulkOp::Set(json!(false)));
    assert_eq!(plan[0].1, Change::Write);
    let plan = plan_bulk_edit(&m, &keys, "subtype", &BulkOp::Clear);
    assert_eq!(plan[0].1, Change::Write, "the dead type can be cleared");
}

/// Catches a single panel that takes a pick or a reset after a failed plan, judged by the type before it, and one that
/// stays off once the plan ran again.
#[test]
fn the_single_panel_waits_for_the_plan_to_run_again_too() {
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    for (to, receives) in [("diffuse", false), ("rmaos", true)] {
        let d = tempfile::tempdir().unwrap();
        let own_both = "mips = { variance_bake = false, bake_clamp = 0.4 }";
        let mut m = project(d.path(), &[M], &[(M, own_both)]);
        m.select_item(M);
        let mut h = harness(m);
        let controls = |h: &App| {
            [
                (Role::ComboBox, "Variance bake"),
                (Role::SpinButton, "Bake limit"),
            ]
            .map(|(r, n)| {
                let node = h.query_by_role_and_label(r, n)?;
                Some(!node.accesskit_node().is_disabled())
            })
        };
        let resets = |h: &App| {
            ["Reset Variance bake", "Reset Bake limit"].map(|n| h.query_all_by_label(n).count())
        };
        assert_eq!(
            (controls(&h), resets(&h)),
            ([Some(true); 2], [1; 2]),
            "premise"
        );
        let m = h.state_mut();
        m.hold_plan_results = true;
        m.set_field(M, "subtype", json!(to));
        m.handle_held(WorkerMsg::Planned {
            generation: m.generation(),
            result: Err(PlanFailure {
                exit_code: 2,
                message: "the input folder is gone".into(),
            }),
        });
        m.dialog = None;
        assert!(m.fix_off().is_none(), "premise: nothing is running");
        h.run();
        assert_eq!(
            (controls(&h), resets(&h)),
            ([Some(false); 2], [0; 2]),
            "{to}"
        );
        assert_eq!(hint(&h), "The plan must run again first.", "{to}");
        let m = h.state_mut();
        m.hold_plan_results = false;
        m.replan();
        idle(m);
        h.run();
        let want = if receives {
            ([Some(true); 2], [1; 2])
        } else {
            ([None; 2], [0; 2])
        };
        assert_eq!((controls(&h), resets(&h)), want, "{to}: planned again");
    }
}

/// [`RMAOS`], and `Big_rmaos.png` beside an aliased `big_rmaos.tga`, whose table `shared` turns the switch off; `more`
/// is added to `sdc.toml`.
fn aliased(dir: &Path, shared: &str, more: &str) -> AppModel {
    let mut m = project(dir, &[RMAOS], &[]);
    let root = dir.join("textures");
    for n in ["Big_rmaos.png", "big_rmaos.tga"] {
        ImageBuffer::from_pixel(16, 16, Rgba([0u8, 0, 200, 255]))
            .save(root.join("pbr").join(n))
            .unwrap();
    }
    let toml = std::fs::read_to_string(root.join("sdc.toml")).unwrap();
    let alias = format!(
        "[files.\"{shared}\"]\nsubtype = \"rmaos\"\n{OFF}\n[inputs.\"pbr/big_rmaos.tga\"]\nas = \"pbr/copper_rmaos.tga\"\n"
    );
    std::fs::write(root.join("sdc.toml"), toml + &alias + more).unwrap();
    m.reload_documents();
    idle(&mut m);
    assert!(m.item("pbr/big_rmaos.tga").is_some(), "premise: two inputs");
    m
}

/// A shared table that decides after the texture's own refuses the pick, not the reset. Catches a bulk row that hides the
/// reset there, and one that offers it on a texture in a locked slot.
#[test]
fn a_bulk_reset_counts_a_texture_whose_pick_is_refused() {
    const BIG: &str = "pbr/Big_rmaos.png";
    const SHARED: &str = "pbr/big_rmaos";
    let d = tempfile::tempdir().unwrap();
    let mut m = aliased(d.path(), SHARED, &format!("[files.\"{BIG}\"]\n{ON}\n"));
    let keys = [BIG.to_string(), RMAOS.to_string()];
    let counts = |m: &AppModel| {
        let rows = sdc_gui::model::bulk::bulk_fields(m, &keys);
        let row = rows.iter().find(|r| r.field == SWITCH).unwrap();
        (row.applies, row.edited)
    };
    assert_eq!(counts(&m), (1, 1));
    let shared = table(&m, SHARED);
    m.apply_bulk_edit(&keys, SWITCH, BulkOp::Clear);
    idle(&mut m);
    assert_eq!(table(&m, BIG), None);
    assert_eq!(table(&m, SHARED), shared);
    assert_eq!(counts(&m), (1, 0), "nothing of its own is left");
    m.set_field(RMAOS, SWITCH, json!(false));
    idle(&mut m);
    assert_eq!(counts(&m), (1, 1), "premise");
    crate::bc1_weighting::lock_slot_of(&mut m, RMAOS);
    assert_eq!(counts(&m), (0, 0), "a locked slot");
}

/// The type that decides is the last matching table's. After a failed plan, catches a wait that misses a type the engine
/// would now use, and one for a type that did not change.
#[test]
fn a_type_change_is_read_from_the_table_that_decides() {
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    const UPPER: &str = "clutter/Bolt_m.png";
    const STEM: &str = "clutter/bolt_m";
    let three = format!(
        "[files.\"{UPPER}\"]\nsubtype = \"complex_material\"\n[files.\"{STEM}\"]\nsubtype = \"diffuse\"\n\
         [files.\"{M}\"]\nsubtype = \"complex_material\"\n"
    );
    let two = format!(
        "[files.\"{STEM}\"]\nsubtype = \"complex_material\"\n[files.\"{M}\"]\nmips = {{ bake_clamp = 0.4 }}\n"
    );
    type Edit = fn(&mut AppModel);
    let cases: [(&str, Edit, Change, Subtype); 2] = [
        (
            &three,
            |m| m.clear_field(M, "subtype"),
            Change::Skip("The plan must run again first.".into()),
            Subtype::Diffuse,
        ),
        (
            &two,
            |m| m.set_field(M, "mips.levels", json!(3)),
            Change::Write,
            Subtype::ComplexMaterial,
        ),
    ];
    for (toml, edit, want, then) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::textures_fixture(d.path(), &[M], toml);
        assert_eq!(job(&m, M).profile.subtype, Subtype::ComplexMaterial);
        m.hold_plan_results = true;
        edit(&mut m);
        m.handle_held(WorkerMsg::Planned {
            generation: m.generation(),
            result: Err(PlanFailure {
                exit_code: 2,
                message: "the input folder is gone".into(),
            }),
        });
        let plan = plan_bulk_edit(&m, &[M.to_string()], SWITCH, &BulkOp::Set(json!(true)));
        assert_eq!(plan[0].1, want, "{toml}");
        m.hold_plan_results = false;
        m.replan();
        idle(&mut m);
        assert_eq!(
            job(&m, M).profile.subtype,
            then,
            "{toml}: the engine's type"
        );
    }
}

/// Copy settings stays open while its packed source leaves the plan. Catches a checklist, and a copy, that then read the
/// table of `rock_rmaos` for `rock_rmaos.v2_rmaos`.
#[test]
fn a_copy_whose_packed_source_is_gone_carries_no_bake_setting() {
    let d = tempfile::tempdir().unwrap();
    let rfaos = d.path().join("textures").join(RFAOS);
    std::fs::create_dir_all(rfaos.parent().unwrap()).unwrap();
    ImageBuffer::from_pixel(16, 16, Rgba([0u8, 0, 200, 255]))
        .save(&rfaos)
        .unwrap();
    let more = format!(
        "[files.\"{RFAOS}\"]\nsubtype = \"skin_rfaos\"\n[files.\"{ROCK}\"]\n{ON}\n[files.\"{DOTTED}.png\"]\n{OFF}\n"
    );
    let mut m = two_packed(d.path(), &more);
    let png = d.path().join("textures/pbr/rock_rmaos.v2_roughness.png");
    std::fs::remove_file(png).unwrap();
    m.hold_plan_results = true;
    m.reload_documents();
    let to = [RFAOS.to_string()];
    m.dialog = Some(Dialog::CopySettings {
        from: DOTTED.into(),
        to: to.to_vec(),
        fields: vec![(SWITCH.into(), true)],
    });
    let mut h = harness(m);
    let offered = |h: &App, on: bool| h.query_by_label(&format!("Variance bake: {on}")).is_some();
    assert!(offered(&h, false), "premise: its own Off");
    let m = h.state_mut();
    m.hold_plan_results = false;
    for msg in m.take_held() {
        m.handle_held(msg);
    }
    idle(m);
    h.run();
    let m = h.state();
    assert!(m.item(DOTTED).is_none(), "premise: the source is gone");
    assert!(matches!(m.dialog, Some(Dialog::CopySettings { .. })));
    assert_eq!([true, false].map(|on| offered(&h, on)), [false; 2]);
    let m = h.state_mut();
    let before = m.project.as_ref().unwrap().text();
    m.apply_copy_settings(DOTTED, &to, &[SWITCH.to_string()]);
    assert_eq!(m.project.as_ref().unwrap().text(), before);
}

/// `Big_rmaos.png` and an aliased `big_rmaos.tga` share the table `pbr/big_rmaos`. Catches a pick or a reset that changes
/// the shared table, a reset offered for it, and a pick that a later shared table would override without a word.
#[test]
fn a_table_shared_by_two_textures_is_not_a_bake_rows_to_change() {
    const BIG: &str = "pbr/Big_rmaos.png";
    const SHARED: &str = "pbr/big_rmaos";
    for (shared, taken) in [("pbr/BIG_rmaos", true), (SHARED, false)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = aliased(d.path(), shared, "");
        let before = table(&m, shared);
        m.select_item(BIG);
        let mut h = harness(m);
        assert_eq!(switch_shown(&h).as_deref(), Some("Off"), "{shared}");
        assert_eq!(h.query_all_by_label("Reset Variance bake").count(), 0);
        let combo = h.get_by_role_and_label(Role::ComboBox, "Variance bake");
        assert_eq!(combo.accesskit_node().is_disabled(), !taken, "{shared}");
        let m = h.state_mut();
        let keys = [BIG.to_string()];
        let plan = plan_bulk_edit(m, &keys, SWITCH, &BulkOp::Set(json!(true)));
        assert_eq!(plan[0].1 == Change::Write, taken, "{shared}: {plan:?}");
        let rows = sdc_gui::model::bulk::bulk_fields(m, &keys);
        let row = rows.iter().find(|r| r.field == SWITCH).unwrap();
        assert_eq!(
            (row.applies, row.edited),
            (usize::from(taken), 0),
            "{shared}"
        );
        if !taken {
            m.set_field(RMAOS, SWITCH, json!(true));
            idle(m);
            m.apply_copy_settings(RMAOS, &keys, &[SWITCH.to_string()]);
            let report = m.bulk.report.clone().unwrap();
            let why = "also matches another texture decides this setting";
            assert!(report.contains(why), "{report}");
        }
        m.set_field(BIG, SWITCH, json!(true));
        m.clear_field(BIG, LIMIT);
        idle(m);
        assert_eq!(job(m, BIG).profile.mips.variance_bake, Some(taken));
        assert_eq!(table(m, shared), before, "{shared}");
    }
}

/// Catches a reader that takes the type's default where `[defaults]` decides, and a reset or an undo that ends there.
#[test]
fn an_inherited_switch_reaches_every_reader() {
    for (key, normal, inherited) in [(RMAOS, N, false), (M, BOLT_N, true)] {
        let d = tempfile::tempdir().unwrap();
        let line = if inherited { ON } else { OFF };
        let mut m = project(d.path(), &[normal, key, WALL], &[("defaults", line)]);
        let check = |m: &AppModel, on: bool, from: &str, what: &str| {
            let j = job(m, key);
            assert_eq!(j.bake.is_some(), on, "{key} {what}: the plan");
            let views = panel_views(m.target, j);
            let view = views.iter().find(|v| v.field == SWITCH).unwrap();
            assert_eq!(view.value, json!(on), "{key} {what}: the panel");
            assert_eq!(view.provenance, from, "{key} {what}: the panel");
            let preset = sdc_gui::ui::presets::value_of(&j.profile, SWITCH);
            assert_eq!(preset, json!(on), "{key} {what}: the preset reader");
            let rows = sdc_gui::model::bulk::bulk_fields(m, &[key.into(), WALL.into()]);
            let row = rows.iter().find(|r| r.field == SWITCH).unwrap();
            assert_eq!(row.value, Some(json!(on)), "{key} {what}: bulk");
            let reg = m.session.as_ref().unwrap().engine().registry();
            let rows = sdc_gui::model::inspector::inspector_rows(j, reg);
            let row = rows.into_iter().find(|r| r.field == SWITCH).unwrap();
            assert_eq!(row.value, json!(on), "{key} {what}: the sources");
            assert_eq!(row.provenance, from, "{key} {what}: the sources");
            // The type's own default is On for the `_rmaos` and Off for the `_m`: the opposite of what is inherited.
            assert_eq!(row.differs_from_base, on == inherited, "{key} {what}");
        };
        check(&m, inherited, "project_config", "inherited");
        m.set_field(key, SWITCH, json!(!inherited));
        idle(&mut m);
        check(&m, !inherited, "project_file", "its own");
        m.clear_field(key, SWITCH);
        idle(&mut m);
        check(&m, inherited, "project_config", "reset");
        m.undo();
        idle(&mut m);
        check(&m, !inherited, "project_file", "undone");
    }
}

/// Catches the general sentence on a `_cnr`, which reads no other file, a `_cnr` sentence over a selection that also holds
/// an `_rmaos`, and a hover missing from the label, its `?` or the combo.
#[test]
fn the_hover_says_where_the_bake_reads_and_writes() {
    const SHARED: &str = "Adds roughness in the smaller mipmaps where the normal map is bumpy, so distant bumps don't turn shiny.";
    let general = format!("{SHARED} Writes to this texture; the normal map is only read.");
    let coat = format!("{SHARED} Uses this texture's own bumps.");
    let cases: [(&[&str], &String); 6] = [
        (&[RMAOS], &general),
        (&[M], &general),
        (&[CNR], &coat),
        (&[CNR, WALL], &coat),
        (&[CNR, RMAOS], &general),
        (&[RMAOS, WALL], &general),
    ];
    for (keys, want) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path(), &[RMAOS, M, CNR, WALL], &[]);
        select(&mut m, keys);
        let mut h = harness(m);
        support::instant_tips(&h.ctx);
        let combo = h
            .get_by_role_and_label(Role::ComboBox, "Variance bake")
            .rect();
        let mark = h.get_by_label("Help: Variance bake").rect();
        let label = h
            .query_all_by_role(Role::Label)
            .find(|n| n.accesskit_node().value().as_deref() == Some("Variance bake"))
            .expect("the row's label")
            .rect();
        assert!(!label.intersects(mark) && !label.intersects(combo));
        for (what, at) in [
            ("label", label.center()),
            ("combo", combo.center()),
            ("?", mark.center()),
        ] {
            h.hover_at(egui::pos2(1.0, 1.0));
            h.run();
            let tips = |h: &App| {
                h.query_all_by_role(Role::Label)
                    .filter(|n| n.accesskit_node().value().as_ref() == Some(want))
                    .count()
            };
            assert_eq!(tips(&h), 0, "{keys:?}: nothing hovered");
            h.hover_at(at);
            h.run();
            assert_eq!(tips(&h), 1, "{keys:?}: {what}");
        }
    }
}

/// Note HS8, as `a_copied_type_decides_whether_the_limit_is_copied`: catches an explicit switch lost on the way to another
/// receiver, and one written over the own value of a texture the copy turns into a diffuse.
#[test]
fn copying_an_explicit_switch_rejudges_the_target_type() {
    let copy = |from: &str, to: &str, fields: &[&str]| {
        let d = tempfile::tempdir().unwrap();
        let files = [RMAOS, WALL, BOLT_N, M];
        let mut m = project(d.path(), &files, &[(RMAOS, ON), (WALL, OFF)]);
        let fields: Vec<String> = fields.iter().map(|f| f.to_string()).collect();
        m.apply_copy_settings(from, &[to.to_string()], &fields);
        idle(&mut m);
        let j = job(&m, to);
        (own_switch(&m, to), j.profile.subtype, j.bake.is_some())
    };
    assert_eq!(
        copy(RMAOS, M, &[SWITCH]),
        (Some(json!(true)), Subtype::ComplexMaterial, true),
        "an explicit On turns the gloss bake on"
    );
    assert_eq!(
        copy(RMAOS, WALL, &[SWITCH]),
        (Some(json!(false)), Subtype::Diffuse, false),
        "no bake writes a diffuse"
    );
    for fields in [["subtype", SWITCH], [SWITCH, "subtype"]] {
        assert_eq!(
            copy(RMAOS, WALL, &fields),
            (Some(json!(true)), Subtype::Rmaos, false),
            "{fields:?}: now a receiver, so it takes the switch"
        );
        assert_eq!(
            copy(WALL, RMAOS, &fields),
            (Some(json!(true)), Subtype::Diffuse, false),
            "{fields:?}: no longer a receiver, so its own switch stays"
        );
    }
}

/// Catches the raw key (missing by default, different from the base when it says the default), a row on a texture nothing
/// bakes into, the retired key, and a made-up origin.
#[test]
fn the_sources_list_shows_the_switch_in_effect() {
    let stale = "mips = { normal = \"renormalize_bake\", variance_bake = true }";
    let d = tempfile::tempdir().unwrap();
    let extra = [
        (RMAOS2, ON),
        (RFAOS, OFF),
        (M, OFF),
        (N, stale),
        (WALL, stale),
    ];
    let files = [N, RMAOS, RMAOS2, RFAOS, CNR, M, WALL];
    let mut m = project(d.path(), &files, &extra);
    let rows = |m: &AppModel, key: &str| {
        let reg = m.session.as_ref().unwrap().engine().registry();
        sdc_gui::model::inspector::inspector_rows(job(m, key), reg)
    };
    let seen = |m: &AppModel, key: &str| {
        let r = rows(m, key).into_iter().find(|r| r.field == SWITCH);
        r.map(|r| (r.value, r.provenance, r.differs_from_base))
    };
    let row = |v: bool, from: &str, differs: bool| Some((json!(v), from.to_string(), differs));
    assert_eq!(seen(&m, RMAOS), row(true, "builtin", false));
    assert_eq!(seen(&m, CNR), row(true, "builtin", false));
    assert_eq!(seen(&m, RMAOS2), row(true, "project_file", false));
    assert_eq!(seen(&m, RFAOS), row(false, "project_file", true));
    assert_eq!(seen(&m, M), row(false, "project_file", false));
    assert_eq!(seen(&m, N), None, "the _n");
    assert_eq!(seen(&m, WALL), None, "a diffuse");
    for key in files {
        let retired = rows(&m, key).into_iter().any(|r| r.field == "mips.normal");
        assert!(!retired, "{key}");
    }
    m.set_field(M, SWITCH, json!(true));
    idle(&mut m);
    assert_eq!(seen(&m, M), row(true, "project_file", true));
    m.clear_field(M, SWITCH);
    idle(&mut m);
    assert_eq!(seen(&m, M), row(false, "builtin", false), "reset");
    let mut h = harness(m);
    let listed = |h: &mut App, key: &str| {
        h.state_mut().select_item(key);
        h.run();
        h.query_by_label("Variance bake (mips.variance_bake)")
            .is_some()
    };
    assert!(listed(&mut h, RMAOS2), "drawn with every row");
    h.get_by_label_contains("Show only what differs from")
        .click();
    h.run();
    assert!(
        !listed(&mut h, RMAOS2),
        "an explicit default is no difference"
    );
    assert!(listed(&mut h, RFAOS), "off differs");
}

/// An `_rmaos` that a second set shares, one whose set borrows its normal, and a packed one. After each toggle the partial
/// plan alone gives every job (its bake and its notes) and every closed header the full plan gives, and makes the open
/// preview's encode stale. Catches a partial that leaves a baked texture, or its preview, on its old switch.
#[test]
fn a_partial_replan_agrees_with_the_full_plan() {
    use sdc_gui::model::preview::EncodedState;
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    const PACKED: &str = "pbr/plate_rmaos";
    let d = tempfile::tempdir().unwrap();
    let typed = [
        ("pbr/iron.png", "pbr_albedo"),
        (N, "pbr_normal"),
        (RMAOS, "rmaos"),
        ("pbr/cloak.png", "pbr_albedo"),
        ("pbr/steel.png", "pbr_albedo"),
        (RMAOS2, "rmaos"),
        ("pbr/plate.png", "pbr_albedo"),
        ("pbr/plate_n.png", "pbr_normal"),
    ];
    let mut toml = String::new();
    for (key, st) in typed {
        writeln!(toml, "[files.\"{key}\"]\nsubtype = \"{st}\"").unwrap();
    }
    let mut files: Vec<&str> = typed.iter().map(|t| t.0).collect();
    files.extend(["pbr/plate_roughness.png", "pbr/plate_ao.png"]);
    let mut m = support::textures_fixture(d.path(), &files, &toml);
    for (item, to) in [(N, "pbr/steel"), (N, "pbr/cloak"), (RMAOS, "pbr/cloak")] {
        let o = m.drop_choice(item, to, DropChoice::Share);
        assert!(matches!(o, DropOutcome::Joined), "{item} to {to}: {o:?}");
        idle(&mut m);
    }
    let shared = sdc_gui::model::sets::shared_roughness(&m);
    assert_eq!(shared.len(), 1, "premise: a shared producer");
    assert_eq!(shared[0].users.len(), 2, "premise: two sets use it");
    assert!(job(&m, PACKED).pack.is_some(), "premise: packed");
    let state = |m: &AppModel| -> Vec<(String, ResolvedJob, String)> {
        let jobs = m.items.iter().filter(|i| i.job.is_some());
        jobs.map(|i| (i.key.clone(), job(m, &i.key).clone(), header_of(m, &i.key)))
            .collect()
    };
    let bakes = |m: &AppModel| [RMAOS, RMAOS2, PACKED].map(|k| job(m, k).bake.is_some());
    assert_eq!(bakes(&m), [true; 3], "premise: all bake");
    for (n, key) in [RMAOS, RMAOS2, PACKED].into_iter().enumerate() {
        for on in [false, true] {
            let mut want = [true; 3];
            want[n] = on;
            // A picture that is open stays as it is: each round wants a new one.
            m.collapse();
            m.expand(key);
            m.encode_now();
            idle(&mut m);
            let encoded = |m: &AppModel| matches!(m.preview.encoded, EncodedState::Done(_));
            assert!(encoded(&m) && !m.preview.scheduled(), "premise: {key} {on}");
            let (partial, full) = held_edit(&mut m, |m| m.set_field(key, SWITCH, json!(on)));
            m.handle_held(partial);
            assert_eq!(bakes(&m), want, "{key} {on}: the partial plan alone");
            let stale = matches!(m.preview.encoded, EncodedState::Stale(_));
            assert!(stale && m.preview.scheduled(), "{key} {on}: the preview");
            let after_partial = state(&m);
            m.handle_held(full);
            m.hold_plan_results = false;
            idle(&mut m);
            let after_full = state(&m);
            assert_eq!(after_partial.len(), after_full.len());
            for (p, f) in after_partial.iter().zip(&after_full) {
                assert_eq!(p, f, "{key} {on}");
            }
            let head = if on {
                "Variance bake on, Bake limit 0.25"
            } else {
                "Variance bake off"
            };
            assert_eq!(header_of(&m, key), head);
        }
    }
}

/// Design 3 of Note PU. Catches the base level on a `_cnr` (its row is live), a limit named while nothing uses it, "not
/// used" over a normal whose format forces unit length, and one bulk text for every selection.
#[test]
fn the_closed_header_names_the_switch() {
    const ON_TEXT: &str = "Variance bake on, Bake limit 0.25";
    const UNIT: &str = "Renormalise to unit length";
    const N2: &str = "pbr/steel_n.png";
    let d = tempfile::tempdir().unwrap();
    let files = [
        N, RMAOS, RMAOS2, FACE_N, N2, RFAOS, CNR, BOLT_N, M, WALL, DOOR,
    ];
    let keep = "mips = { normal_base = \"keep\" }";
    let bc5 = "format = \"bc5\"";
    let extra = [(RMAOS2, OFF), (BOLT_N, keep), (FACE_N, bc5), (N2, bc5)];
    let mut m = project(d.path(), &files, &extra);
    for (key, want) in [
        (RMAOS, ON_TEXT),
        (RFAOS, ON_TEXT),
        (CNR, ON_TEXT),
        (RMAOS2, "Variance bake off"),
        (M, "Variance bake off"),
        (N, UNIT),
        (BOLT_N, "Keep as authored"),
        (FACE_N, UNIT),
        (WALL, "not used for this texture"),
    ] {
        assert_eq!(header_of(&m, key), want, "{key}");
    }
    for (keys, want) in [
        (&[RMAOS, RFAOS][..], ON_TEXT),
        (&[CNR, N], ON_TEXT),
        (&[RMAOS, RMAOS2], "Variance bake: mixed, Bake limit 0.25"),
        (&[RMAOS2, M, WALL], "Variance bake off"),
        (&[N, BOLT_N], "Normal base level: mixed"),
        (&[FACE_N, N2], UNIT),
        (&[FACE_N, WALL], UNIT),
        (&[WALL, DOOR], "not used for these textures"),
    ] {
        select(&mut m, keys);
        assert_eq!(bulk_header(&mut m), want, "{keys:?}");
    }
    m.select_item(RMAOS2);
    sdc_gui::model::panel_groups::set_open(&mut m.settings, PanelGroup::NormalMap, false);
    let h = harness(m);
    h.get_by_label("Normal map, collapsed, changed: Variance bake off");
}

/// Screens for a layout review: the rows on an `_rmaos` (in range, out of it and switched off), an `_n`, a `_cnr` and an `_m` (stored as a long number at 1100 px) and in a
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
    let cases: [(&str, Make); 7] = [
        ("rmaos", |d| baked(d, Some("0.4"))),
        ("rmaos-off", |d| {
            let mut m = project(d, &[N, RMAOS], &[(RMAOS, OFF)]);
            m.select_item(RMAOS);
            m
        }),
        ("n", |d| {
            let mut m = project(d, &[N, RMAOS], &[]);
            m.select_item(N);
            m
        }),
        ("range", |d| baked(d, Some("2.0"))),
        ("cnr", |d| {
            let mut m = project(d, &[CNR], &[]);
            m.select_item(CNR);
            m
        }),
        ("m", |d| {
            let limit = "mips = { bake_clamp = 0.30000000000000004 }";
            let mut m = project(d, &[BOLT_N, M], &[(M, limit)]);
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
                .save(out.join(format!("bake-{name}-{w}.png")))
                .unwrap();
        }
    }
}

/// The CFG-INVALID line of an out-of-range Bake limit names it, and its code leads to the row's group.
#[test]
fn a_limit_out_of_range_names_the_row_and_marks_normal_map() {
    use sdc_gui::model::bottom::{problems, At};
    use sdc_gui::model::panel_groups::problem_levels;
    let d = tempfile::tempdir().unwrap();
    let m = project(
        d.path(),
        &[RMAOS, N],
        &[(RMAOS, "mips = { bake_clamp = 2.0 }")],
    );
    let rows = problems(&m);
    let row = rows
        .iter()
        .find(|p| p.code == Some(engine::codes::Code::CfgInvalid))
        .unwrap_or_else(|| panic!("premise: {rows:?}"));
    assert_eq!(row.at, At::Texture(RMAOS.into()));
    assert!(row.shown().starts_with("Bake limit: "), "{}", row.shown());
    assert!(
        problem_levels([row]).contains_key(&panel_group(LIMIT).unwrap()),
        "{row:?}"
    );
}

/// F26: a right-click on another tile is a selection change like a click, so the typed number is written first.
#[test]
fn a_right_click_on_another_tile_writes_the_typed_limit_to_its_own_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), &[N, RMAOS, FACE_N, RFAOS], &[]);
    m.select_item(RMAOS);
    let mut h = harness(m);
    click_box(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Delete);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Bake limit")
        .type_text("0.6");
    h.run();
    h.get_by_label("face_rfaos.png").click_secondary();
    land(&mut h);
    land(&mut h);
    assert!(h.state().is_selected(RFAOS, false));
    assert_eq!(own(h.state(), RFAOS), None, "not the clicked texture's");
    assert_eq!(own(h.state(), RMAOS), Some(json!(0.6)));
}

#[test]
fn escape_discards_a_typed_bake_limit() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(baked(d.path(), Some("0.4")));
    let steps = h.state().history.undo.len();
    click_box(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Delete);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Bake limit")
        .type_text("0.16");
    h.run();
    h.key_press(Key::Escape);
    land(&mut h);
    assert_eq!(own(h.state(), RMAOS), Some(json!(0.4)));
    assert_eq!(h.state().history.undo.len(), steps);
}
