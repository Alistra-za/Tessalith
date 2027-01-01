//! Helper textures Task 8 (Note DY17): the helper panel edits the helper file's `helper.*` keys in `sdc.toml` (role,
//! fills, read from, invert), one undo step each. Temp dirs only.
use crate::support;
use eframe::egui;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::config::{Subtype, Target};
use sdc_gui::model::items::ItemKind;
use sdc_gui::model::AppModel;
use serde_json::{json, Value};
use std::path::Path;
use support::idle;

type H = Harness<'static, AppModel>;

const XSET: [&str; 3] = ["x.png", "x_roughness.png", "x_opacity.png"];
const CNRSET: [&str; 3] = ["x.png", "x_roughness.png", "x_cnr.png"];

/// The app at `size` with `key` selected.
fn open(m: AppModel, key: &str, size: egui::Vec2) -> H {
    let mut m = m;
    m.select_item(key);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(size)
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h.run();
    h
}

fn app(m: AppModel, key: &str) -> H {
    open(m, key, egui::vec2(1500.0, 900.0))
}

fn value(h: &H, key: &str, field: &str) -> Option<Value> {
    h.state().project.as_ref().unwrap().file_value(key, field)
}

/// Waits for the re-plan an edit started, then draws its result.
fn settle(h: &mut H) {
    h.run();
    idle(h.state_mut());
    h.run();
    h.run();
}

/// Opens the combo named `name` and picks `option`.
fn pick(h: &mut H, name: &str, option: &str) {
    let below = h.get_by_role_and_label(Role::ComboBox, name).rect().max.y;
    h.get_by_role_and_label(Role::ComboBox, name).click();
    h.run();
    // The option in the open popup: the nearest button of that label below the combo (a "G" or "CNR" label or chip may be
    // elsewhere, and a set card's member chip can sit below the combo: Note FI13 moved one there).
    let entry = |h: &H, act: &dyn Fn(&egui_kittest::Node<'_>)| {
        let n = h
            .query_all_by_role_and_label(Role::Button, option)
            .filter(|n| n.rect().min.y >= below - 1.0)
            .min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
            .unwrap_or_else(|| panic!("no {option} under {name}"));
        act(&n);
    };
    // A long list scrolls.
    entry(h, &|n| n.scroll_to_me());
    h.run();
    entry(h, &|n| n.click());
    settle(h);
}

fn click(h: &mut H, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    settle(h);
}

/// Clicks the Helper tick (Note HI4).
fn tick(h: &mut H) {
    h.get_by_role_and_label(Role::CheckBox, "Helper").click();
    settle(h);
}

fn ticked(h: &H) -> bool {
    h.get_by_role_and_label(Role::CheckBox, "Helper")
        .accesskit_node()
        .toggled()
        == Some(egui::accesskit::Toggled::True)
}

/// The rects of the `role` controls named `name` in the centre column.
fn in_centre(h: &H, role: Role, name: &str) -> Vec<egui::Rect> {
    let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre");
    h.query_all_by_role_and_label(role, name)
        .map(|n| n.rect())
        .filter(|r| c.contains(r.center()))
        .collect()
}

fn toml_text(h: &H) -> String {
    h.state().project.as_ref().unwrap().text()
}

/// The Helper row reads "set by you", with the Reset role button (a `helper.role = "none"` file, Note HI6).
fn set_by_you_on_the_helper_row(h: &H) {
    let row = h.get_by_role_and_label(Role::CheckBox, "Helper").rect();
    let on_row = |r: egui::Rect| r.center().y > row.min.y && r.center().y < row.max.y;
    assert!(
        h.query_all_by_label("set by you").any(|n| on_row(n.rect())),
        "the Helper row says set by you"
    );
    assert!(on_row(
        h.get_by_role_and_label(Role::Button, "Reset role").rect()
    ));
}

/// The Textures column's helper row for `file`, by its accessible name.
fn row_name(h: &H, file: &str) -> Option<String> {
    let prefix = format!("Helper {file}:");
    h.query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| l.starts_with(&prefix))
}

#[test]
fn role_combo_writes_helper_role() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(
        support::flat_fixture(d.path(), &XSET, ""),
        "x_roughness.png",
    );
    assert_eq!(
        h.query_all_by_label("Reset role").count(),
        0,
        "guessed role"
    );
    pick(&mut h, "Helper role", "Glossiness");
    assert_eq!(
        value(&h, "x_roughness.png", "helper.role"),
        Some(json!("glossiness"))
    );
    assert!(row_name(&h, "x_roughness.png")
        .unwrap()
        .contains("Glossiness (set by you)"));
    click(&mut h, "Reset role");
    assert_eq!(value(&h, "x_roughness.png", "helper.role"), None);
}

#[test]
fn read_and_invert_write_their_keys() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(
        support::flat_fixture(d.path(), &XSET, ""),
        "x_roughness.png",
    );
    let read = h.get_by_role_and_label(Role::ComboBox, "Read from");
    assert_eq!(read.accesskit_node().value().as_deref(), Some("Auto (R)"));
    pick(&mut h, "Read from", "G");
    assert_eq!(
        value(&h, "x_roughness.png", "helper.read"),
        Some(json!("g"))
    );
    pick(&mut h, "Read from", "Luminance");
    assert_eq!(
        value(&h, "x_roughness.png", "helper.read"),
        Some(json!("luma"))
    );
    pick(&mut h, "Read from", "Auto (R)");
    assert_eq!(value(&h, "x_roughness.png", "helper.read"), None);
    h.get_by_role_and_label(Role::CheckBox, "Invert").click();
    settle(&mut h);
    assert_eq!(
        value(&h, "x_roughness.png", "helper.invert"),
        Some(json!(true))
    );
    h.get_by_role_and_label(Role::CheckBox, "Invert").click();
    settle(&mut h);
    assert_eq!(value(&h, "x_roughness.png", "helper.invert"), None);
}

#[test]
fn not_a_helper_makes_a_tile() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(support::flat_fixture(d.path(), &XSET, ""), "x_opacity.png");
    assert!(row_name(&h, "x_opacity.png").is_some());
    tick(&mut h);
    assert_eq!(
        value(&h, "x_opacity.png", "helper.role"),
        Some(json!("none"))
    );
    let m = h.state();
    let item = m.items.iter().find(|i| i.name == "x_opacity.png").unwrap();
    assert_ne!(item.kind, ItemKind::Helper);
    assert!(m
        .visible_items()
        .iter()
        .any(|&i| m.items[i].name == "x_opacity.png"));
    assert!(row_name(&h, "x_opacity.png").is_none(), "no helper row");
    assert!(!ticked(&h));
    set_by_you_on_the_helper_row(&h);
    click(&mut h, "Reset role");
    assert_eq!(value(&h, "x_opacity.png", "helper.role"), None);
    assert!(row_name(&h, "x_opacity.png").is_some(), "the row is back");
}

/// The brief's "a `subtype` key already on that file is left untouched throughout". With a `subtype` key, clearing
/// `helper.role` leaves the file ordinary (Ruling 13: the sub-type escape hatch), so the row cannot come back here.
#[test]
fn not_a_helper_leaves_a_subtype_key_alone() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"x_opacity.png\"]\nsubtype = \"diffuse\"\nhelper.role = \"opacity\"\n";
    let mut h = app(
        support::flat_fixture(d.path(), &XSET, toml),
        "x_opacity.png",
    );
    let subtype = Some(json!("diffuse"));
    assert!(
        row_name(&h, "x_opacity.png").is_some(),
        "hand-set role wins"
    );
    tick(&mut h);
    assert_eq!(
        value(&h, "x_opacity.png", "helper.role"),
        Some(json!("none"))
    );
    assert_eq!(value(&h, "x_opacity.png", "subtype"), subtype);
    assert!(row_name(&h, "x_opacity.png").is_none());
    click(&mut h, "Reset role");
    assert_eq!(value(&h, "x_opacity.png", "helper.role"), None);
    assert_eq!(value(&h, "x_opacity.png", "subtype"), subtype);
}

#[test]
fn fills_add_and_remove_write_the_list() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(
        support::flat_fixture(d.path(), &CNRSET, ""),
        "x_roughness.png",
    );
    h.get_by_label("suggested");
    pick(&mut h, "Add fill target", "CNR alpha  x_cnr");
    assert_eq!(
        value(&h, "x_roughness.png", "helper.fills"),
        Some(json!(["rmaos.r", "cnr.a"]))
    );
    assert_eq!(h.query_all_by_label("suggested").count(), 0, "hand-set");
    click(&mut h, "Stop filling RMAOS R");
    assert_eq!(
        value(&h, "x_roughness.png", "helper.fills"),
        Some(json!(["cnr.a"]))
    );
    click(&mut h, "Stop filling CNR alpha");
    assert_eq!(
        value(&h, "x_roughness.png", "helper.fills"),
        Some(json!([]))
    );
    let row = row_name(&h, "x_roughness.png").unwrap();
    assert!(row.contains("not used"), "{row}");
    h.get_by_label("not used: no targets chosen");
}

/// Final review M1: a hand-set list shows every target from `sdc.toml` (DY18b), so ✕ on one never drops a hand target
/// that did not land (`n.a` under vanilla with no `_n`).
#[test]
fn hand_targets_that_did_not_land_stay_listed() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"x_opacity.png\"]\nhelper.fills = [\"diffuse.a\", \"n.a\"]\n";
    let mut m = support::flat_fixture(d.path(), &["x.png", "x_opacity.png"], toml);
    m.set_target(engine::config::Target::Vanilla);
    idle(&mut m);
    let mut h = app(m, "x_opacity.png");
    h.get_by_role_and_label(Role::Button, "Stop filling D alpha");
    h.get_by_role_and_label(Role::Button, "Stop filling N alpha");
    click(&mut h, "Stop filling D alpha");
    assert_eq!(
        value(&h, "x_opacity.png", "helper.fills"),
        Some(json!(["n.a"]))
    );
}

#[test]
fn fills_reset_returns_to_suggestion() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"x_roughness.png\"]\nhelper.fills = [\"cnr.a\"]\n";
    let mut h = app(
        support::flat_fixture(d.path(), &CNRSET, toml),
        "x_roughness.png",
    );
    assert_eq!(h.query_all_by_label("suggested").count(), 0);
    click(&mut h, "Reset fills");
    assert_eq!(value(&h, "x_roughness.png", "helper.fills"), None);
    h.get_by_label("suggested");
    assert_eq!(h.query_all_by_label("Reset fills").count(), 0);
}

#[test]
fn read_only_project_disables_controls() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::flat_fixture(d.path(), &XSET, "");
    support::reload_unusable(&mut m);
    let mut h = app(m, "x_roughness.png");
    for (role, name) in [
        (Role::ComboBox, "Helper role"),
        (Role::ComboBox, "Add fill target"),
        (Role::ComboBox, "Read from"),
        (Role::CheckBox, "Invert"),
        (Role::Button, "Stop filling RMAOS R"),
    ] {
        let n = h.get_by_role_and_label(role, name);
        assert!(n.accesskit_node().is_disabled(), "{name} is enabled");
    }
    h.get_by_role_and_label(Role::ComboBox, "Helper role")
        .hover();
    h.run();
    assert!(
        h.query_by_label_contains("sdc.toml is read-only").is_some(),
        "the reason on hover"
    );
}

#[test]
fn panel_controls_inside_panel_at_1100() {
    let d = tempfile::tempdir().unwrap();
    // A long set name makes every fill label long.
    let base = format!("x{}", "a".repeat(64));
    let long = format!("{base}_roughness.png");
    let (diffuse, cnr) = (format!("{base}.png"), format!("{base}_cnr.png"));
    let files = [diffuse.as_str(), cnr.as_str(), long.as_str()];
    let toml = format!("[files.\"{long}\"]\nhelper.fills = [\"rmaos.r\", \"cnr.a\"]\n");
    let h = open(
        support::flat_fixture(d.path(), &files, &toml),
        &long,
        egui::vec2(1100.0, 800.0),
    );
    let centre = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
    let mut seen = vec![];
    for n in h.query_all(egui_kittest::kittest::by()) {
        let ak = n.accesskit_node();
        if !matches!(
            ak.role(),
            Role::Button | Role::ComboBox | Role::CheckBox | Role::Link
        ) {
            continue;
        }
        let r = n.rect();
        if r.min.x < centre.min.x || r.min.x >= centre.max.x || r.min.y < centre.min.y {
            continue;
        }
        let name = ak.label().unwrap_or_default();
        assert!(
            r.max.x <= centre.max.x,
            "{name} ends at {} past {}",
            r.max.x,
            centre.max.x
        );
        seen.push(name);
    }
    let stop_cnr = "Stop filling CNR alpha".to_string();
    let stop_rmaos = "Stop filling RMAOS R".to_string();
    for want in [
        "Helper role",
        "Add fill target",
        "Read from",
        "Invert",
        &stop_cnr,
        &stop_rmaos,
        "Reset fills",
    ] {
        assert!(seen.iter().any(|s| s == want), "{want} not in {seen:?}");
    }
}

#[test]
fn one_undo_step_per_edit() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(
        support::flat_fixture(d.path(), &XSET, ""),
        "x_roughness.png",
    );
    assert!(!h.state().can_undo());
    pick(&mut h, "Helper role", "Glossiness");
    assert!(value(&h, "x_roughness.png", "helper.role").is_some());
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    settle(&mut h);
    assert_eq!(value(&h, "x_roughness.png", "helper.role"), None);
    assert!(!h.state().can_undo(), "one step");
}

/// The rect of the widget with `role` and `name` (nothing here is clipped, so it equals the interact rect).
fn irect(h: &H, role: Role, name: &str) -> egui::Rect {
    h.get_by_role_and_label(role, name).rect()
}

const HAND_FILLS: &str = "[files.\"x_roughness.png\"]\nhelper.role = \"roughness\"\nhelper.fills = [\"rmaos.r\", \"cnr.a\"]\n";

/// Owner, 2026-11-06 ("this looks sloppy"): the Fills rows share the combos' left edge and the Reset column, and the
/// Reset sits on the Add line.
#[test]
fn fills_rows_line_up() {
    let d = tempfile::tempdir().unwrap();
    let mut h = open(
        support::flat_fixture(d.path(), &CNRSET, HAND_FILLS),
        "x_roughness.png",
        egui::vec2(1280.0, 800.0),
    );
    h.run();
    let reset_role = irect(&h, Role::Button, "Reset role");
    let reset_fills = irect(&h, Role::Button, "Reset fills");
    let role = irect(&h, Role::ComboBox, "Helper role");
    let add = irect(&h, Role::ComboBox, "Add fill target");
    let near = |a: f32, b: f32, what: &str| assert!((a - b).abs() <= 1.0, "{what}: {a} vs {b}");
    near(reset_fills.min.x, reset_role.min.x, "Reset fills x");
    near(add.min.x, role.min.x, "Add combo x");
    near(add.width(), role.width(), "Add combo width");
    assert!(
        reset_fills.center().y >= add.min.y && reset_fills.center().y <= add.max.y,
        "Reset fills {reset_fills:?} is not on the Add line {add:?}"
    );
    let text_x = role.min.x + h.ctx.global_style().spacing.button_padding.x;
    for (stop, label) in [
        ("Stop filling RMAOS R", "RMAOS R  x_rmaos"),
        ("Stop filling CNR alpha", "CNR alpha  x_cnr"),
    ] {
        near(irect(&h, Role::Button, stop).min.x, reset_role.min.x, stop);
        let t = h
            .query_all_by_label(label)
            .filter(|n| n.rect().min.y > role.max.y)
            .map(|n| n.rect())
            .next()
            .unwrap_or_else(|| panic!("no {label} text"));
        near(t.min.x, text_x, label);
    }
}

/// The hint column sits on the first Fills line, not centred on the block.
#[test]
fn the_hint_column_says_set_by_you_or_suggested_on_the_first_fills_line() {
    let d = tempfile::tempdir().unwrap();
    for (toml, hint) in [("", "suggested"), (HAND_FILLS, "set by you")] {
        let h = open(
            support::flat_fixture(d.path(), &CNRSET, toml),
            "x_roughness.png",
            egui::vec2(1280.0, 800.0),
        );
        let stop = irect(&h, Role::Button, "Stop filling RMAOS R");
        let add = irect(&h, Role::ComboBox, "Add fill target");
        let hint_rect = h
            .query_all_by_label(hint)
            .map(|n| n.rect())
            .find(|r| r.min.y > irect(&h, Role::ComboBox, "Helper role").max.y)
            .unwrap_or_else(|| panic!("no {hint}"));
        assert!(
            hint_rect.center().y >= stop.min.y && hint_rect.center().y <= stop.max.y,
            "{hint} {hint_rect:?} is not on the first Fills line {stop:?}"
        );
        assert!(hint_rect.max.y < add.min.y, "{hint} sits on the Add line");
    }
}

/// Owner, 2026-11-06: the target said `bake_1001_f_rmaos B` while the button said `Show bake_1001_rmaos`. A packed
/// output's own name is the target's name; a target that did not land falls back to the set's name.
#[test]
fn a_packed_target_is_named_by_its_output() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::flat_fixture(d.path(), &CNRSET, "");
    let set = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.key.ends_with("/x") || v.key == "x")
        .expect("the x set")
        .id
        .clone();
    m.set_output_name(&set, Some("steel")).unwrap();
    idle(&mut m);
    let rep = m.item("x_roughness.png").unwrap().helper.clone().unwrap();
    let tails = m.helper_tails(&rep);
    let rmaos = engine::helper::FillTarget::parse("rmaos.r").unwrap();
    let lost = engine::helper::FillTarget::parse("m.r").unwrap();
    assert_eq!(
        sdc_gui::model::helpers::target_file(&rep, rmaos, tails),
        "steel_rmaos"
    );
    // Final review M4: a target that did not land is named by the outputs' base name, like the rows beside it.
    assert_eq!(
        sdc_gui::model::helpers::target_file(&rep, lost, tails),
        "steel_m",
        "no output of its own: another output's base name"
    );
    // Final review K2: the colour output has no suffix, and its stem is the base too.
    let colour = engine::helper::FillTarget::Alpha(engine::helper::AlphaTarget::Diffuse);
    assert_eq!(
        sdc_gui::model::helpers::target_file(&rep, colour, tails),
        "steel"
    );
    let h = app(m, "x_roughness.png");
    h.get_by_role_and_label(Role::Button, "Stop filling RMAOS R");
    h.get_by_role_and_label(Role::Button, "Show steel_rmaos");
    assert!(
        h.query_all_by_label_contains("fills RMAOS R  steel_rmaos")
            .count()
            >= 1
    );
}

/// Review pictures of the helper panel at 1100, 1280 and 1600 px (egui-ui-rules step 5). Needs a GPU and
/// `SDC_SHOTS_DIR`: `cargo test -p sdc-gui --test it helper_panel::shots -- --ignored`.
#[test]
#[ignore = "needs a GPU and SDC_SHOTS_DIR"]
fn shots() {
    let Ok(out) = std::env::var("SDC_SHOTS_DIR") else {
        return;
    };
    let d = tempfile::tempdir().unwrap();
    let files = ["x.png", "x_roughness.png", "x_cnr.png", "x_n.png"];
    let toml = "[files.\"x_roughness.png\"]\nhelper.fills = [\"rmaos.r\", \"cnr.a\"]\nhelper.read = \"g\"\n";
    // The Hair flow role and the normal it is packed into (Note PP).
    let scenes = [
        ("x_roughness.png", &files[..], toml),
        ("x_flow.png", &HAIR[..], FLOW_ROLE),
        ("x_n.png", &HAIR[..], FLOW_ROLE),
    ];
    let sizes = [(1100.0, 800.0), (1280.0, 800.0), (1600.0, 900.0)];
    for ((key, files, toml), (w, hgt)) in
        scenes.into_iter().flat_map(|s| sizes.map(|size| (s, size)))
    {
        let dir = d.path().join(key);
        std::fs::create_dir_all(&dir).unwrap();
        let mut m = support::flat_fixture(&dir, files, toml);
        support::open_texture_groups(&mut m);
        m.select_item(key);
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(w, hgt))
            .with_pixels_per_point(1.0)
            .wgpu()
            .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
        h.run_steps(10);
        let img = h.render().expect("render");
        let stem = key.trim_end_matches(".png");
        img.save(Path::new(&out).join(format!("helper-panel-{stem}-{w}.png")))
            .expect("save png");
    }
}

/// Review fix (DY17): picking the guessed role writes it, so it becomes assigned and replaces the diffuse's own
/// varying alpha, which a suggestion never does.
#[test]
fn picking_the_guessed_role_hand_sets_it() {
    let d = tempfile::tempdir().unwrap();
    image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgba([(x * 4) as u8, (y * 4) as u8, 90u8, (x * 4) as u8])
    })
    .save(d.path().join("x.png"))
    .unwrap();
    let mut h = app(
        support::flat_fixture(d.path(), &["x_opacity.png"], ""),
        "x_opacity.png",
    );
    let rep = |h: &H| {
        h.state()
            .item("x_opacity.png")
            .unwrap()
            .helper
            .clone()
            .unwrap()
    };
    assert!(!rep(&h).role_hand_set);
    assert!(
        rep(&h).fills.is_empty(),
        "a suggestion leaves real alpha: {:?}",
        rep(&h)
    );
    pick(&mut h, "Helper role", "Opacity");
    assert_eq!(
        value(&h, "x_opacity.png", "helper.role"),
        Some(json!("opacity"))
    );
    assert!(rep(&h).role_hand_set);
    assert_eq!(
        rep(&h).fills,
        [engine::helper::FillTarget::Alpha(
            engine::helper::AlphaTarget::Diffuse
        )]
    );
    h.get_by_label("✎ Opacity");
}

/// A 4x4 uncompressed A8R8G8B8 DDS at `p`.
fn tiny_dds(p: &Path) {
    let mut b: Vec<u8> = b"DDS ".to_vec();
    let mut u = |v: u32| b.extend_from_slice(&v.to_le_bytes());
    for v in [124, 0x100F, 4, 4, 16, 0, 0] {
        u(v);
    }
    for _ in 0..11 {
        u(0);
    }
    for v in [
        32,
        0x41,
        0,
        32,
        0x00ff_0000,
        0x0000_ff00,
        0x0000_00ff,
        0xff00_0000,
        0x1000,
        0,
        0,
        0,
        0,
    ] {
        u(v);
    }
    b.extend(std::iter::repeat_n(0x80u8, 64));
    std::fs::write(p, b).unwrap();
}

/// Docs review (Note DY17): an image whose name has no helper suffix can be made a helper from its own panel.
#[test]
fn ordinary_image_can_become_a_helper() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(
        support::flat_fixture(d.path(), &["x.png", "x_mask.png"], ""),
        "x_mask.png",
    );
    let item = |h: &H| h.state().item("x_mask.png").unwrap().clone();
    assert_ne!(item(&h).kind, ItemKind::Helper, "a tile to start with");
    let steps = h.state().history.undo.len();
    let opened_type = value(&h, "x_mask.png", "subtype");
    assert!(!ticked(&h), "an unticked Helper box");
    tick(&mut h);
    pick(&mut h, "Helper role", "Opacity");
    assert_eq!(
        value(&h, "x_mask.png", "helper.role"),
        Some(json!("opacity"))
    );
    let it = item(&h);
    assert_eq!(it.kind, ItemKind::Helper);
    assert_eq!(
        it.helper.unwrap().fills,
        [engine::helper::FillTarget::Alpha(
            engine::helper::AlphaTarget::Diffuse
        )]
    );
    assert!(row_name(&h, "x_mask.png")
        .unwrap()
        .contains("fills D alpha"));
    // The selection stays on the file, now the helper panel.
    h.get_by_role_and_label(Role::ComboBox, "Read from");
    // One undo step, and the subtype key is not written by it (the type the opening recorded, Note FC1, stays).
    assert_eq!(value(&h, "x_mask.png", "subtype"), opened_type);
    h.state_mut().undo();
    settle(&mut h);
    assert_eq!(value(&h, "x_mask.png", "helper.role"), None);
    assert_eq!(value(&h, "x_mask.png", "subtype"), opened_type);
    assert_eq!(h.state().history.undo.len(), steps);
}

#[test]
fn dds_has_no_helper_role_row() {
    let d = tempfile::tempdir().unwrap();
    tiny_dds(&d.path().join("y_mask.dds"));
    let h = app(
        support::flat_fixture(d.path(), &["x.png"], ""),
        "y_mask.dds",
    );
    assert_eq!(h.state().item("y_mask.dds").unwrap().kind, ItemKind::Dds);
    assert_eq!(h.query_all_by_label("Helper role").count(), 0);
    assert_eq!(
        h.query_all_by_role_and_label(Role::CheckBox, "Helper")
            .count(),
        0
    );
    h.get_by_label_contains("Already a DDS file");
}

#[test]
fn read_only_disables_the_helper_role_row() {
    let d = tempfile::tempdir().unwrap();
    let m = support::flat_fixture(d.path(), &["x.png", "x_mask.png"], "");
    let mut h = app(m, "x_mask.png");
    // The tick can't be clicked once the file is read-only.
    tick(&mut h);
    support::reload_unusable(h.state_mut());
    h.state_mut().select_item("x_mask.png");
    h.run();
    assert!(ticked(&h));
    let n = h.get_by_role_and_label(Role::CheckBox, "Helper");
    assert!(n.accesskit_node().is_disabled());
    n.hover();
    h.run();
    assert!(h.query_by_label_contains("sdc.toml is read-only").is_some());
    // The role combo is off too, with the same reason.
    let role = h.get_by_role_and_label(Role::ComboBox, "Helper role");
    assert!(role.accesskit_node().is_disabled());
    role.hover();
    h.run();
    assert!(h.query_by_label_contains("sdc.toml is read-only").is_some());
}

/// Note HI4: the tick swaps Sub-type for the role list; nothing is written until a role is picked (HI5).
#[test]
fn ticking_helper_swaps_the_dropdown_and_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(support::flat_fixture(d.path(), &XSET, ""), "x.png");
    let sub = in_centre(&h, Role::ComboBox, "Texture type");
    assert_eq!(sub.len(), 1, "{sub:?}");
    let (text, dirty) = (toml_text(&h), h.state().is_dirty());
    tick(&mut h);
    assert!(ticked(&h));
    let role = in_centre(&h, Role::ComboBox, "Helper role");
    assert_eq!(role.len(), 1, "{role:?}");
    assert!(
        (role[0].min - sub[0].min).length() <= 1.0
            && (role[0].width() - sub[0].width()).abs() <= 1.0,
        "Helper role {:?} where Type was {:?}",
        role[0],
        sub[0]
    );
    let shown = h.get_by_role_and_label(Role::ComboBox, "Helper role");
    assert_eq!(
        shown.accesskit_node().value().as_deref(),
        Some("Pick a role…")
    );
    h.get_by_label("pick a role to make this a helper");
    assert!(in_centre(&h, Role::ComboBox, "Texture type").is_empty());
    assert_eq!(toml_text(&h), text);
    assert_eq!(h.state().is_dirty(), dirty);
}

#[test]
fn picking_a_role_makes_it_a_helper() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(support::flat_fixture(d.path(), &XSET, ""), "x.png");
    tick(&mut h);
    pick(&mut h, "Helper role", "Glossiness");
    assert_eq!(
        value(&h, "x.png", engine::helper::ROLE_FIELD),
        Some(json!("glossiness"))
    );
    assert_eq!(h.state().item("x.png").unwrap().kind, ItemKind::Helper);
    // The helper panel, ticked.
    h.get_by_role_and_label(Role::ComboBox, "Read from");
    assert!(ticked(&h));
}

#[test]
fn unticking_before_picking_goes_back() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(support::flat_fixture(d.path(), &XSET, ""), "x.png");
    let text = toml_text(&h);
    tick(&mut h);
    tick(&mut h);
    assert!(!ticked(&h));
    assert_eq!(in_centre(&h, Role::ComboBox, "Texture type").len(), 1);
    assert!(in_centre(&h, Role::ComboBox, "Helper role").is_empty());
    assert_eq!(toml_text(&h), text);
}

#[test]
fn the_tick_stays_on_its_own_file() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(
        support::flat_fixture(d.path(), &["x.png", "y.png"], ""),
        "x.png",
    );
    let text = toml_text(&h);
    tick(&mut h);
    h.state_mut().select_item("y.png");
    h.run();
    h.run();
    assert!(!ticked(&h), "y reads unticked");
    assert_eq!(in_centre(&h, Role::ComboBox, "Texture type").len(), 1);
    h.state_mut().select_item("x.png");
    h.run();
    h.run();
    assert!(ticked(&h), "x is still ticked");
    assert_eq!(in_centre(&h, Role::ComboBox, "Helper role").len(), 1);
    assert_eq!(toml_text(&h), text);
}

#[test]
fn unticking_a_helper_writes_none() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(
        support::flat_fixture(d.path(), &XSET, ""),
        "x_roughness.png",
    );
    assert!(ticked(&h), "a helper reads ticked");
    tick(&mut h);
    assert_eq!(
        value(&h, "x_roughness.png", engine::helper::ROLE_FIELD),
        Some(json!("none"))
    );
    assert_eq!(
        // TPC-T4-1: an undecided texture asks its type in the card, so the Texture type row is not drawn too.
        in_centre(&h, Role::ComboBox, "Type for this texture").len(),
        1,
        "the texture panel"
    );
    assert!(!ticked(&h));
    set_by_you_on_the_helper_row(&h);
    click(&mut h, "Reset role");
    assert_eq!(
        value(&h, "x_roughness.png", engine::helper::ROLE_FIELD),
        None
    );
    assert!(ticked(&h), "the guessed helper again");
}

#[test]
fn a_helper_role_list_has_no_not_a_helper_entry() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(
        support::flat_fixture(d.path(), &XSET, ""),
        "x_roughness.png",
    );
    h.get_by_role_and_label(Role::ComboBox, "Helper role")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Glossiness");
    assert_eq!(h.query_all_by_label("Not a helper").count(), 0);
}

/// A failed image has no Type group; its Helper tick stays reachable, and ticked it offers the roles (Note HI4).
#[test]
fn a_jobless_image_keeps_the_tick() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::flat_fixture(d.path(), &XSET, "");
    let i = m.items.iter().position(|i| i.key == "x.png").unwrap();
    m.items[i].status = sdc_gui::model::items::ItemStatus::Failed("no good".into());
    m.items[i].job = None;
    let mut h = app(m, "x.png");
    h.get_by_label("Failed: no good");
    assert!(!ticked(&h));
    tick(&mut h);
    assert!(ticked(&h));
    h.get_by_role_and_label(Role::ComboBox, "Helper role");
}

const MASK_ROUGHNESS: &str = "[files.\"x_mask.png\"]\nhelper.role = \"roughness\"\n";

fn packed_keys(m: &AppModel) -> Vec<String> {
    m.items
        .iter()
        .filter(|i| i.kind == ItemKind::Packed)
        .map(|i| i.key.clone())
        .collect()
}

/// Note HS2: a joined helper's packed output is keyed as the engine reads it, under the set's name.
#[test]
fn a_joined_helpers_packed_output_is_keyed_as_the_set() {
    let d = tempfile::tempdir().unwrap();
    let m = support::flat_fixture(
        d.path(),
        &["x.png", "x_ao.png", "x_mask.png"],
        MASK_ROUGHNESS,
    );
    assert!(m.item("x_rmaos").is_some(), "{:?}", packed_keys(&m));
    assert!(m.item("x_mask_rmaos").is_none());
}

/// Note HS2 (Review Focus 3): a helper whose name differs from the set's in letter case keeps one packed item, and a
/// fill under its key reaches the job.
#[test]
fn a_joined_helper_differing_in_case_keeps_one_item() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::flat_fixture(
        d.path(),
        &["X.png", "X_ao.png", "x_mask.png"],
        MASK_ROUGHNESS,
    );
    let keys = packed_keys(&m);
    assert_eq!(keys.len(), 1, "{keys:?}");
    m.set_pack_fill(&keys[0], engine::config::RawMap::Metallic, Some(77));
    idle(&mut m);
    let job = m
        .item(&keys[0])
        .and_then(|i| i.job.as_ref())
        .expect("the job");
    assert_eq!(
        job.pack.as_ref().unwrap().channels[1],
        engine::pack::ChannelSource::Fill {
            role: engine::config::RawMap::Metallic,
            code: 77
        },
        "{keys:?}"
    );
}

// ---- Note PP: a hair flow packed into the set's normal ----

const HAIR: [&str; 3] = ["x.png", "x_n.png", "x_flow.png"];
const FLOW_ROLE: &str = "[files.\"x_flow.png\"]\nhelper.role = \"hairflow\"\n";
const PACKED_HOVER: &str = "Set by x_flow.png, packed into this texture.";

fn type_of(m: &AppModel, key: &str) -> Option<Subtype> {
    Some(m.item(key)?.job.as_ref()?.profile.subtype)
}

fn undo(h: &mut H) {
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    settle(h);
}

#[test]
fn a_flow_is_packed_from_the_helper_tick() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(support::flat_fixture(d.path(), &HAIR, ""), "x_flow.png");
    let types = |h: &H| ["x_n.png", "x_flow.png"].map(|k| type_of(h.state(), k));
    let (text, before) = (toml_text(&h), types(&h));
    assert_eq!(before, [Some(Subtype::Normal), Some(Subtype::Flow)]);
    tick(&mut h);
    pick(&mut h, "Helper role", "Hair flow");
    assert_eq!(
        value(&h, "x_flow.png", "helper.role"),
        Some(json!("hairflow"))
    );
    assert!(
        h.query_all_by_label_contains("fills N blue + alpha")
            .count()
            >= 1
    );
    assert_eq!(types(&h), [Some(Subtype::HairNormalFlow), None]);
    undo(&mut h);
    assert_eq!(toml_text(&h), text);
    assert_eq!(types(&h), before);
}

/// `helper.read` and `helper.invert` do nothing for this role, so values left from another role are not shown either.
#[test]
fn the_hair_flow_panel_has_no_read_or_invert() {
    let d = tempfile::tempdir().unwrap();
    let toml = format!(
        "{FLOW_ROLE}helper.read = \"g\"\nhelper.invert = true\n[files.\"x_ao.png\"]\nhelper.role = \"ao\"\n"
    );
    let files = ["x.png", "x_n.png", "x_flow.png", "x_ao.png"];
    let mut h = app(support::flat_fixture(d.path(), &files, &toml), "x_ao.png");
    for (key, n) in [("x_ao.png", 1), ("x_flow.png", 0)] {
        h.state_mut().select_item(key);
        h.run();
        h.run();
        assert!(ticked(&h), "{key} is a helper");
        for (role, name) in [(Role::ComboBox, "Read from"), (Role::CheckBox, "Invert")] {
            let seen = h.query_all_by_role_and_label(role, name).count();
            assert_eq!(seen, n, "{key}: {name}");
        }
    }
}

#[test]
fn unticking_exports_the_flow_again() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app(
        support::flat_fixture(d.path(), &HAIR, FLOW_ROLE),
        "x_flow.png",
    );
    let packed = Some(Subtype::HairNormalFlow);
    assert_eq!(type_of(h.state(), "x_n.png"), packed, "premise");
    tick(&mut h);
    assert_eq!(type_of(h.state(), "x_flow.png"), Some(Subtype::Flow));
    assert_eq!(type_of(h.state(), "x_n.png"), Some(Subtype::Normal));
}

/// A target list of another role stops the pack ("a hair flow only fills N blue + alpha"), and `n.ba` stops another role.
#[test]
fn a_change_to_or_from_hair_flow_drops_the_target_list() {
    // (the file, its entry, what the user does, the fills kept)
    let picks: [(&str, &str, &str, Option<Value>); 5] = [
        // The texture panel's role list: the file is no helper yet.
        (
            "x_flow.png",
            "helper.fills = [\"rmaos.r\"]\nhelper.role = \"none\"\n",
            "pick Hair flow",
            None,
        ),
        // The helper panel's.
        (
            "x_ao.png",
            "helper.role = \"ao\"\nhelper.fills = [\"rmaos.b\"]\n",
            "pick Hair flow",
            None,
        ),
        (
            "x_ao.png",
            "helper.role = \"hairflow\"\nhelper.fills = [\"n.ba\"]\n",
            "pick Glossiness",
            None,
        ),
        (
            "x_ao.png",
            "helper.role = \"hairflow\"\nhelper.fills = [\"n.ba\"]\n",
            "reset",
            None,
        ),
        // Between two other roles the list is the user's.
        (
            "x_ao.png",
            "helper.role = \"ao\"\nhelper.fills = [\"rmaos.r\"]\n",
            "pick Glossiness",
            Some(json!(["rmaos.r"])),
        ),
    ];
    for (key, entry, does, kept) in picks {
        let d = tempfile::tempdir().unwrap();
        let toml = format!("[files.\"{key}\"]\n{entry}");
        let files = ["x.png", "x_n.png", "x_flow.png", "x_ao.png"];
        let mut m = support::flat_fixture(d.path(), &files, &toml);
        let id = sdc_gui::model::sets::views(&m)[0].id.clone();
        m.set_shader(&id, Some(engine::shader::Shader::Hair.into()));
        idle(&mut m);
        let mut h = app(m, key);
        let text = toml_text(&h);
        match does {
            "reset" => click(&mut h, "Reset role"),
            _ => {
                if !ticked(&h) {
                    tick(&mut h);
                }
                pick(&mut h, "Helper role", does.trim_start_matches("pick "));
            }
        }
        let what = format!("{key}, {entry}, {does}");
        assert_ne!(toml_text(&h), text, "{what}");
        assert_eq!(value(&h, key, "helper.fills"), kept, "{what}");
        let role = match does {
            "reset" => None,
            "pick Hair flow" => Some(json!("hairflow")),
            _ => Some(json!("glossiness")),
        };
        assert_eq!(value(&h, key, "helper.role"), role, "{what}");
        if does == "pick Hair flow" {
            assert_eq!(
                type_of(h.state(), "x_n.png"),
                Some(Subtype::HairNormalFlow),
                "{what}"
            );
        }
        undo(&mut h);
        assert_eq!(toml_text(&h), text, "one step: {what}");
    }
}

#[test]
fn the_role_is_offered_only_where_it_works() {
    use engine::shader::Shader;
    let files = ["x.png", "x_n.png", "x_flow.png", "x_ao.png"];
    let model = |dir: &Path, toml: &str, vanilla: bool, shader: Shader| {
        let mut m = support::flat_fixture(dir, &files, toml);
        let id = sdc_gui::model::sets::views(&m)[0].id.clone();
        m.set_shader(&id, Some(shader.into()));
        if vanilla {
            m.set_target(engine::config::Target::Vanilla);
        }
        idle(&mut m);
        m
    };
    let mut wrong = vec![];
    for (vanilla, shader, works) in [
        (false, Shader::Hair, true),
        (true, Shader::Hair, false),
        (false, Shader::Default, false),
    ] {
        // The helper panel's list (x_ao is a helper) and the texture panel's (x_flow, once ticked).
        for key in ["x_ao.png", "x_flow.png"] {
            let d = tempfile::tempdir().unwrap();
            let mut h = app(model(d.path(), "", vanilla, shader), key);
            if !ticked(&h) {
                tick(&mut h);
            }
            h.get_by_role_and_label(Role::ComboBox, "Helper role")
                .click();
            h.run();
            h.get_by_role_and_label(Role::Button, "Glossiness");
            let offered = h
                .query_all_by_role_and_label(Role::Button, "Hair flow")
                .count();
            if (offered == 1) != works {
                wrong.push(format!(
                    "{key}, vanilla {vanilla}, {shader:?}: {offered} entries"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // A role already there stays shown, with why it fills nothing.
    for (vanilla, shader, why) in [
        (
            true,
            Shader::Hair,
            "packed hair is a Community Shaders feature",
        ),
        (false, Shader::Default, "the set's shader is not Hair"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut h = app(model(d.path(), FLOW_ROLE, vanilla, shader), "x_flow.png");
        let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre");
        let line = format!("not used: x_flow.png: {why}");
        assert!(
            h.query_all_by_label_contains(&line)
                .any(|n| c.contains(n.rect().center())),
            "{line}"
        );
        let combo = h.get_by_role_and_label(Role::ComboBox, "Helper role");
        assert_eq!(combo.accesskit_node().value().as_deref(), Some("Hair flow"));
        combo.click();
        h.run();
        assert_eq!(
            h.query_all_by_role_and_label(Role::Button, "Hair flow")
                .count(),
            1,
            "{why}"
        );
    }
}

/// The type is offered on cs, in the texture's own picker, the Undecided card's and the bulk card's; never on vanilla.
#[test]
fn the_type_is_picked_by_hand() {
    use engine::config::Target;
    const LABEL: &str = "Hair normal + flow";
    let bumps = ["a_bump.png", "b_bump.png"];
    let model = |dir: &Path, vanilla: bool| {
        let files = ["x_n.png", "y_n.png", bumps[0], bumps[1]];
        let mut m = support::flat_fixture(dir, &files, "");
        if vanilla {
            m.set_target(Target::Vanilla);
            idle(&mut m);
        }
        for b in bumps {
            assert!(m.subtype_question(b).is_some(), "premise: {b} asks");
        }
        m
    };
    // (the opener, the textures selected, the button that writes the pick)
    let pickers: [(&str, &[&str], Option<&str>); 4] = [
        ("Texture type", &["x_n.png"], None),
        ("Texture type", &["x_n.png", "y_n.png"], None),
        ("Type for this texture", &bumps[..1], Some("Confirm")),
        ("Type for 2 textures", &bumps, Some("Apply to 2")),
    ];
    for vanilla in [false, true] {
        for (opener, keys, apply) in pickers {
            let d = tempfile::tempdir().unwrap();
            let mut m = model(d.path(), vanilla);
            for (i, k) in keys.iter().enumerate() {
                m.click_item(k, i > 0, false);
            }
            let mut h = Harness::builder()
                .with_context_setup(|ctx| {
                    sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
                })
                .with_size(egui::vec2(1500.0, 900.0))
                .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
            h.run();
            h.run();
            let text = toml_text(&h);
            let steps = h.state().history.undo.len();
            let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre");
            h.query_all_by_label(opener)
                .find(|n| c.contains(n.rect().center()))
                .unwrap_or_else(|| panic!("no {opener}"))
                .click();
            h.run();
            assert!(
                h.query_all_by_label("Normal map").count() >= 1,
                "{opener}: the list is open"
            );
            let what = format!("{opener}, vanilla {vanilla}");
            if vanilla {
                assert_eq!(h.query_all_by_label(LABEL).count(), 0, "{what}");
                continue;
            }
            h.get_by_label(LABEL).scroll_to_me();
            h.run();
            // One texture's picker shows the same words in its own pane.
            if keys != ["x_n.png"] {
                support::instant_tips(&h.ctx);
                h.get_by_label(LABEL).hover();
                h.run();
                let hover = sdc_gui::model::labels::type_hover(Subtype::HairNormalFlow);
                assert!(h.query_by_label(&hover).is_some(), "{what}: the hover");
            }
            h.get_by_label(LABEL).click();
            settle(&mut h);
            if let Some(b) = apply {
                h.get_by_label(b).click();
                settle(&mut h);
            }
            for k in keys {
                assert_eq!(
                    value(&h, k, "subtype"),
                    Some(json!("hair_normal_flow")),
                    "{what}: {k}"
                );
            }
            assert_eq!(h.state().history.undo.len(), steps + 1, "{what}: one step");
            h.state_mut().undo();
            settle(&mut h);
            assert_eq!(toml_text(&h), text, "{what}: undone");
        }
    }
}

#[test]
fn the_type_sits_right_after_normal() {
    use sdc_gui::ui::settings_panel::{subtype_groups, subtype_label};
    assert_eq!(subtype_label(Subtype::HairNormalFlow), "Hair normal + flow");
    let groups = subtype_groups(|s| engine::policy::offered(engine::config::Target::Cs, s));
    let (heading, types) = groups
        .iter()
        .find(|g| g.1.contains(&Subtype::HairNormalFlow))
        .expect("a group");
    assert_eq!(*heading, "Normal maps");
    let at = types.iter().position(|s| *s == Subtype::Normal).unwrap();
    assert_eq!(types[at + 1], Subtype::HairNormalFlow);
    // Note PQ5: one entry, in the Normal class it now belongs to, while `Subtype::ALL` keeps it last.
    let all = subtype_groups(|_| true);
    let normal = all.iter().find(|g| g.0 == "Normal maps").unwrap();
    assert_eq!(
        normal.1,
        [
            Subtype::Normal,
            Subtype::HairNormalFlow,
            Subtype::LandscapeNormal,
            Subtype::Msn,
            Subtype::DetailNormal
        ]
    );
    let hair = all.iter().flat_map(|g| &g.1);
    assert_eq!(hair.filter(|s| **s == Subtype::HairNormalFlow).count(), 1);
    let preset_row = sdc_gui::model::presets::group_of(Subtype::HairNormalFlow);
    assert_eq!(preset_row, "Normal");
}

/// The set's normal as an EXR, so the Straight alpha row is there too.
fn exr_hair(dir: &Path, toml: &str) -> AppModel {
    image::DynamicImage::ImageRgba32F(image::ImageBuffer::from_pixel(
        64,
        64,
        image::Rgba([0.5f32, 0.5, 1.0, 1.0]),
    ))
    .save(dir.join("x_n.exr"))
    .unwrap();
    let mut m = support::flat_fixture(dir, &["x.png", "x_flow.png"], toml);
    support::open_texture_groups(&mut m);
    m
}

/// Catches a lock on the whole Channel guard row, a lock that also takes a hand-picked type's own row, and one that
/// takes the green rows the packed normal still reads.
#[test]
fn a_packed_normals_settings_are_off() {
    let by_hand = "[files.\"x_n.exr\"]\nsubtype = \"hair_normal_flow\"\n";
    let rows = [
        (Role::ComboBox, "Texture type"),
        (Role::ComboBox, "Alpha"),
        (Role::CheckBox, "Straight alpha"),
        (Role::CheckBox, "Channel guard A"),
    ];
    for (toml, packed) in [(FLOW_ROLE, true), (by_hand, false), ("", false)] {
        let d = tempfile::tempdir().unwrap();
        let mut h = open(
            exr_hair(d.path(), toml),
            "x_n.exr",
            egui::vec2(1500.0, 1600.0),
        );
        support::instant_tips(&h.ctx);
        let flow = !toml.is_empty();
        let mut seen = 0;
        for (role, name) in rows {
            let Some(n) = h
                .query_all_by_role_and_label(role, name)
                .find(|n| n.rect().is_finite())
            else {
                continue;
            };
            seen += 1;
            let off = if name == "Texture type" { packed } else { flow };
            assert_eq!(n.accesskit_node().is_disabled(), off, "{name}, {toml}");
            if !packed {
                continue;
            }
            n.hover();
            h.run();
            assert!(h.query_by_label(PACKED_HOVER).is_some(), "{name}'s hover");
            h.event(egui::Event::PointerGone);
            h.run();
            assert!(h.query_by_label(PACKED_HOVER).is_none(), "{name}");
        }
        assert_eq!(seen, 4, "every row is drawn, {toml}");
        for name in ["Channel guard R", "Channel guard G", "Channel guard B"] {
            let n = h.get_by_role_and_label(Role::CheckBox, name);
            assert!(!n.accesskit_node().is_disabled(), "{name}, {toml}");
        }
        let combo = h.get_by_role_and_label(Role::ComboBox, "Format");
        assert!(!combo.accesskit_node().is_disabled(), "{toml}");
    }
}

/// BC7 has no legacy header, and the engine drops one asked of a packed normal: the option is off, never a silent no-op.
#[test]
fn a_packed_normals_legacy_header_is_off_on_bc7() {
    for (format, off) in [("bc7", true), ("rgba8", false)] {
        let d = tempfile::tempdir().unwrap();
        let toml = format!("{FLOW_ROLE}[files.\"x_n.png\"]\nformat = \"{format}\"\n");
        let mut m = support::flat_fixture(d.path(), &HAIR, &toml);
        support::open_texture_groups(&mut m);
        let mut h = open(m, "x_n.png", egui::vec2(1500.0, 1600.0));
        h.get_by_role_and_label(Role::ComboBox, "DDS header")
            .click();
        h.run();
        let n = h.get_by_role_and_label(Role::Button, "Legacy FourCC");
        assert_eq!(n.accesskit_node().is_disabled(), off, "{format}");
    }
}

/// What the user set on the normal itself is untouched by a pack: the packed type and its alpha live in the plan only.
#[test]
fn the_normals_own_settings_survive() {
    let hand = "[files.\"x_n.png\"]\nsubtype = \"normal\"\nalpha.policy = \"remove\"\nalpha.exact_opaque = true\nformat = \"bc5\"\n";
    for toml in ["", hand] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::flat_fixture(d.path(), &HAIR, toml);
        let id = sdc_gui::model::sets::views(&m)[0].id.clone();
        let entry = |m: &AppModel| m.project.as_ref().unwrap().entry_fields("x_n.png");
        let before = entry(&m);
        let packed = |m: &AppModel| type_of(m, "x_n.png") == Some(Subtype::HairNormalFlow);
        type Step = (&'static str, fn(&mut AppModel, &str), bool);
        let steps: [Step; 9] = [
            ("pack", |m, _| set_flow(m), true),
            ("undo", |m, _| m.undo(), false),
            ("redo", |m, _| m.redo(), true),
            (
                "save and reopen",
                |m, _| {
                    m.save().unwrap();
                    let toml = m.project.as_ref().unwrap().path().to_path_buf();
                    m.open_folder(toml.parent().unwrap().to_path_buf());
                },
                true,
            ),
            (
                "another shader",
                |m, id| m.set_shader(id, Some(engine::shader::Shader::Default.into())),
                false,
            ),
            (
                "hair again",
                |m, id| m.set_shader(id, Some(engine::shader::Shader::Hair.into())),
                true,
            ),
            (
                "vanilla",
                |m, _| m.set_target(engine::config::Target::Vanilla),
                false,
            ),
            (
                "cs again",
                |m, _| m.set_target(engine::config::Target::Cs),
                true,
            ),
            (
                "untick",
                |m, _| {
                    m.set_helper_role("x_flow.png", Some(engine::helper::HelperRole::NotHelper));
                },
                false,
            ),
        ];
        for (what, step, now) in steps {
            step(&mut m, &id);
            idle(&mut m);
            assert_eq!(packed(&m), now, "{what}, {toml}");
            assert_eq!(entry(&m), before, "{what}, {toml}");
        }
        assert_eq!(type_of(&m, "x_n.png"), Some(Subtype::Normal));
    }
}

fn set_flow(m: &mut AppModel) {
    let role = engine::helper::HelperRole::Raw(engine::config::RawMap::HairFlow);
    m.set_helper_role("x_flow.png", Some(role));
}

/// The diffuse's follow-on moves the normals Tessalith typed on its own; a packed one waits for the untick as it is.
#[test]
fn a_pbr_diffuse_leaves_a_packed_normals_recorded_type_alone() {
    use engine::shader::Shader;
    let d = tempfile::tempdir().unwrap();
    let mut m = support::flat_fixture(d.path(), &HAIR, "");
    let id = sdc_gui::model::sets::views(&m)[0].id.clone();
    m.set_shader(&id, Some(Shader::Hair.into()));
    idle(&mut m);
    set_flow(&mut m);
    idle(&mut m);
    let recorded = Some(Subtype::Normal);
    assert_eq!(m.untouched_normal("x_n.png"), recorded, "premise");
    let entry = |m: &AppModel| m.project.as_ref().unwrap().entry_fields("x_n.png");
    let before = entry(&m);
    for st in [Subtype::PbrAlbedo, Subtype::Diffuse] {
        m.decide("x.png", sdc_gui::model::Answer::Subtype(st));
        idle(&mut m);
        assert_eq!(type_of(&m, "x.png"), Some(st));
        let packed = Some(Subtype::HairNormalFlow);
        assert_eq!(type_of(&m, "x_n.png"), packed, "premise, {st:?}");
        assert_eq!(entry(&m), before, "{st:?}");
        assert_eq!(m.untouched_normal("x_n.png"), recorded, "{st:?}");
    }
}

/// Legacy is off where no selected normal can take it, and says how many can where some do.
#[test]
fn the_bulk_header_list_counts_the_packed_normals() {
    for (y, reach) in [("bc7", 0), ("rgba8", 1)] {
        let d = tempfile::tempdir().unwrap();
        let toml = format!(
            "{FLOW_ROLE}[files.\"y_flow.png\"]\nhelper.role = \"hairflow\"\n[files.\"x_n.png\"]\nformat = \"bc7\"\n[files.\"y_n.png\"]\nformat = \"{y}\"\n"
        );
        let files = [
            "x.png",
            "x_n.png",
            "x_flow.png",
            "y.png",
            "y_n.png",
            "y_flow.png",
        ];
        let mut m = support::flat_fixture(d.path(), &files, &toml);
        support::open_texture_groups(&mut m);
        for k in ["x_n.png", "y_n.png"] {
            assert_eq!(type_of(&m, k), Some(Subtype::HairNormalFlow), "premise");
        }
        let mut h = open(m, "x_n.png", egui::vec2(1500.0, 1600.0));
        h.state_mut().click_item("y_n.png", true, false);
        h.run();
        h.run();
        h.get_by_role_and_label(Role::ComboBox, "DDS header")
            .click();
        h.run();
        let legacy = format!("Legacy FourCC ({reach} of 2)");
        let n = h.get_by_role_and_label(Role::Button, &legacy);
        assert_eq!(n.accesskit_node().is_disabled(), reach == 0, "{y}");
        let n = h.get_by_role_and_label(Role::Button, "DX10 extended header (2 of 2)");
        assert!(!n.accesskit_node().is_disabled(), "{y}");
    }
}

/// The engine reads the role and the target list from every table that names the file, the one without its extension
/// included. A table another file reads too keeps its list: that file may need it.
#[test]
fn a_role_change_drops_the_target_list_of_every_table_that_is_the_files_own() {
    use engine::config::RawMap;
    use engine::helper::HelperRole;
    let hair = ["x.png", "x_n.png", "x_flow.png"];
    let shared = ["x.png", "x_n.png", "x_flow.png", "x_flow.tga"];
    let own_none = "[files.\"x_flow.png\"]\nhelper.role = \"none\"\n";
    let (flow, ao) = (
        HelperRole::Raw(RawMap::HairFlow),
        HelperRole::Raw(RawMap::Ao),
    );
    // (the files, sdc.toml, the role picked, whether a list stays)
    let cases: [(&[&str], String, HelperRole, bool); 5] = [
        (
            &hair,
            format!("[files.x_flow]\nhelper.fills = []\n{own_none}"),
            flow,
            false,
        ),
        // Two lists, and both go: a removal that stops at the first leaves one.
        (
            &hair,
            format!("[files.x_flow]\nhelper.fills = []\n{own_none}helper.fills = [\"rmaos.r\"]\n"),
            flow,
            false,
        ),
        (
            &hair,
            "[files.x_flow]\nhelper.role = \"hairflow\"\nhelper.fills = [\"n.ba\"]\n[files.\"x_flow.png\"]\nhelper.invert = true\n".into(),
            ao,
            false,
        ),
        // Between two other roles the list is the user's, wherever it stands.
        (
            &hair,
            format!("[files.x_flow]\nhelper.fills = [\"rmaos.r\"]\n{own_none}"),
            ao,
            true,
        ),
        (
            &shared,
            format!("[files.x_flow]\nhelper.fills = []\n{own_none}"),
            flow,
            true,
        ),
    ];
    let mut wrong = vec![];
    for (files, toml, role, stays) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::flat_fixture(d.path(), files, &toml);
        let text = |m: &AppModel| m.project.as_ref().unwrap().text();
        let (before, steps) = (text(&m), m.history.undo.len());
        m.set_helper_role("x_flow.png", Some(role));
        let after = text(&m);
        if after.contains("helper.fills") != stays {
            wrong.push(toml);
            continue;
        }
        assert_eq!(m.history.undo.len(), steps + 1, "one step: {toml}");
        m.undo();
        assert_eq!(text(&m), before, "{toml}");
        m.redo();
        idle(&mut m);
        let packed = type_of(&m, "x_n.png") == Some(Subtype::HairNormalFlow);
        assert_eq!(packed, role == flow && !stays, "{after}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `x_n` typed Hair normal + flow by hand beside a plain `y_n` and an undecided `a_bump`.
fn hand_typed(dir: &Path) -> AppModel {
    let toml = "[files.\"x_n.png\"]\nsubtype = \"hair_normal_flow\"\n";
    let files = ["x.png", "x_n.png", "y.png", "y_n.png", "a_bump.png"];
    support::flat_fixture(dir, &files, toml)
}

const FLOW_TYPE: &str = "Hair normal + flow";

/// A pick that waits for Confirm does not outlive the target it was made under.
#[test]
fn a_waiting_type_pick_goes_with_its_target() {
    let hair = json!("hair_normal_flow");
    let d = tempfile::tempdir().unwrap();
    let mut h = app(hand_typed(d.path()), "a_bump.png");
    h.get_by_label("Type for this texture").click();
    h.run();
    h.get_by_label(FLOW_TYPE).scroll_to_me();
    h.run();
    h.get_by_label(FLOW_TYPE).click();
    h.run();
    let shown = |h: &H| {
        let n = h.get_by_role_and_label(Role::ComboBox, "Type for this texture");
        n.accesskit_node().value().map(|v| v.to_string())
    };
    assert_eq!(shown(&h).as_deref(), Some(FLOW_TYPE), "premise: picked");
    h.state_mut().set_target(engine::config::Target::Vanilla);
    settle(&mut h);
    assert_ne!(shown(&h).as_deref(), Some(FLOW_TYPE));
    click(&mut h, "Confirm");
    assert_ne!(value(&h, "a_bump.png", "subtype"), Some(hair));
}

/// The list is drawn from the active texture, whose own type the others cannot have.
#[test]
fn the_bulk_type_list_leaves_out_what_the_target_lacks() {
    let d = tempfile::tempdir().unwrap();
    let mut m = hand_typed(d.path());
    m.set_target(engine::config::Target::Vanilla);
    idle(&mut m);
    m.select_item("y_n.png");
    let mut h = app(m, "y_n.png");
    h.state_mut().click_item("x_n.png", true, false);
    h.run();
    h.run();
    let entries = |h: &H| {
        h.query_all_by_role_and_label(Role::Button, FLOW_TYPE)
            .count()
    };
    let closed = entries(&h);
    let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre");
    h.query_all_by_label("Texture type")
        .find(|n| c.contains(n.rect().center()))
        .expect("the row")
        .click();
    h.run();
    assert!(h.query_all_by_label("Normal map").count() >= 1, "open");
    assert_eq!(entries(&h), closed, "not in the list");
}

/// `hand_typed` with `from` landed and `to` in the document, its plan still out: nothing here polls the model.
fn between_targets(dir: &Path, from: Target, to: Target) -> AppModel {
    let mut m = hand_typed(dir);
    m.set_target(from);
    idle(&mut m);
    m.set_target(to);
    m
}

/// The plan of a changed target can take seconds, and the bulk row and Copy settings work meanwhile. Catches the landed
/// plan's target in the planner, the copy's second look at a skipped field, or the writer.
#[test]
fn a_type_is_judged_by_the_documents_target_while_its_plan_runs() {
    use sdc_gui::model::bulk::{plan_bulk_edit, BulkOp, Change};
    use sdc_gui::model::Answer;
    const WHY: &str = "this target does not have the type";
    let hair = || json!("hair_normal_flow");
    let y = || ["y_n.png".to_string()];
    let own = |m: &AppModel| m.project.as_ref().unwrap().file_value("y_n.png", "subtype");
    let mut wrong = vec![];
    for (from, to) in [(Target::Cs, Target::Vanilla), (Target::Vanilla, Target::Cs)] {
        let has = to == Target::Cs;
        for how in ["a field", "an answer", "bulk", "Copy settings"] {
            let d = tempfile::tempdir().unwrap();
            let mut m = between_targets(d.path(), from, to);
            assert!(m.target == from && m.plan_wait(), "premise: {to:?} is out");
            let before = own(&m);
            assert_ne!(before, Some(hair()), "premise");
            let planned = plan_bulk_edit(&m, &y(), "subtype", &BulkOp::Set(hair()));
            match how {
                "a field" => m.set_field("y_n.png", "subtype", hair()),
                "an answer" => m.decide("y_n.png", Answer::Subtype(Subtype::HairNormalFlow)),
                "bulk" => m.apply_bulk_edit(&y(), "subtype", BulkOp::Set(hair())),
                _ => m.apply_copy_settings("x_n.png", &y(), &["subtype".to_string()]),
            }
            let want = if has { Some(hair()) } else { before };
            let skip = Change::Skip(WHY.into());
            let report = m.bulk.report.take();
            let told = !["bulk", "Copy settings"].contains(&how)
                || report.is_some_and(|r| r.contains(WHY) != has);
            if own(&m) != want || (planned[0].1 == skip) == has || !told {
                wrong.push((to, how));
            }
            idle(&mut m);
            assert_eq!(m.target, to);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The bulk row stays live during that plan, so its list offers what the writer takes.
#[test]
fn the_bulk_type_list_follows_the_documents_target_while_its_plan_runs() {
    let mut wrong = vec![];
    for (from, to) in [(Target::Cs, Target::Vanilla), (Target::Vanilla, Target::Cs)] {
        let d = tempfile::tempdir().unwrap();
        let mut h = app(between_targets(d.path(), from, from), "y_n.png");
        h.state_mut().click_item("x_n.png", true, false);
        h.run();
        h.state_mut().set_target(to);
        h.run_steps(4);
        let entries = |h: &H| {
            h.query_all_by_role_and_label(Role::Button, FLOW_TYPE)
                .count()
        };
        let closed = entries(&h);
        let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre");
        h.query_all_by_label("Texture type")
            .find(|n| c.contains(n.rect().center()))
            .expect("the row")
            .click();
        h.run_steps(4);
        assert!(h.query_all_by_label("Normal map").count() >= 1, "open");
        assert_eq!(h.state().target, from, "premise: {to:?} is out");
        if (entries(&h) > closed) != (to == Target::Cs) {
            wrong.push(to);
        }
        idle(h.state_mut());
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// What is there already stays shown and can be corrected.
#[test]
fn vanilla_gives_no_other_texture_the_packed_type() {
    use sdc_gui::model::bulk::BulkOp;
    use sdc_gui::model::Answer;
    let hair = || json!("hair_normal_flow");
    let d = tempfile::tempdir().unwrap();
    let mut m = hand_typed(d.path());
    m.set_target(engine::config::Target::Vanilla);
    idle(&mut m);
    let y = || ["y_n.png".to_string()];
    let own = |m: &AppModel| m.project.as_ref().unwrap().file_value("y_n.png", "subtype");
    let before = own(&m);
    let mut wrong = vec![];
    for how in ["a field", "an answer", "bulk", "Copy settings"] {
        match how {
            "a field" => m.set_field("y_n.png", "subtype", hair()),
            "an answer" => m.decide("y_n.png", Answer::Subtype(Subtype::HairNormalFlow)),
            "bulk" => m.apply_bulk_edit(&y(), "subtype", BulkOp::Set(hair())),
            _ => m.apply_copy_settings("x_n.png", &y(), &["subtype".to_string()]),
        }
        let why = "this target does not have the type";
        let report = m.bulk.report.take();
        if own(&m) != before {
            wrong.push(how);
            m.undo();
            idle(&mut m);
        } else if ["bulk", "Copy settings"].contains(&how) {
            assert!(report.is_some_and(|r| r.contains(why)), "{how}");
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");

    let mut h = app(m, "x_n.png");
    let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre");
    let row = h
        .query_all_by_role_and_label(Role::ComboBox, "Texture type")
        .find(|n| c.contains(n.rect().center()))
        .expect("the row");
    assert_eq!(row.accesskit_node().value().as_deref(), Some(FLOW_TYPE));
    h.state_mut()
        .set_field("x_n.png", "subtype", json!("normal"));
    assert_eq!(value(&h, "x_n.png", "subtype"), Some(json!("normal")));
}

/// A rule gives `y_n` the type, which Vanilla cannot replace, so the texture keeps it. An entry of its own would outlive
/// the rule. Catches the type a texture already has let through the write check.
#[test]
fn a_type_the_target_lacks_is_not_written_where_a_rule_gives_it() {
    use sdc_gui::model::bulk::BulkOp;
    use sdc_gui::model::Answer;
    let hair = || json!("hair_normal_flow");
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"x_n.png\"]\nsubtype = \"hair_normal_flow\"\n\n[[rules]]\nmatch = { glob = \"**/y_n.png\" }\nsubtype = \"hair_normal_flow\"\n";
    let mut m = support::flat_fixture(d.path(), &["x.png", "x_n.png", "y.png", "y_n.png"], toml);
    m.set_target(engine::config::Target::Vanilla);
    idle(&mut m);
    assert_eq!(
        type_of(&m, "y_n.png"),
        Some(Subtype::HairNormalFlow),
        "premise"
    );
    let y = || ["y_n.png".to_string()];
    let mut wrong = vec![];
    for how in ["a field", "an answer", "bulk", "Copy settings"] {
        match how {
            "a field" => m.set_field("y_n.png", "subtype", hair()),
            "an answer" => m.decide("y_n.png", Answer::Subtype(Subtype::HairNormalFlow)),
            "bulk" => m.apply_bulk_edit(&y(), "subtype", BulkOp::Set(hair())),
            _ => m.apply_copy_settings("x_n.png", &y(), &["subtype".to_string()]),
        }
        let report = m.bulk.report.take();
        let own = m.project.as_ref().unwrap().file_value("y_n.png", "subtype");
        if own.is_some() {
            wrong.push(how);
            m.undo();
            idle(&mut m);
        } else if ["bulk", "Copy settings"].contains(&how) {
            let why = "this target does not have the type";
            assert!(report.is_some_and(|r| r.contains(why)), "{how}");
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The engine forces Straight alpha on for the type, so only the reset can take a stale `false` out of the file.
#[test]
fn a_hand_picked_exrs_straight_alpha_can_be_reset() {
    let own = "[files.\"x_n.exr\"]\nalpha.exr_straight = false\n";
    let by_hand = format!("{own}subtype = \"hair_normal_flow\"\n");
    let two = "[files.x_n]\nalpha.exr_straight = false\n[files.\"x_n.exr\"]\nsubtype = \"hair_normal_flow\"\n";
    for (toml, arrow) in [
        (by_hand, true),
        (two.to_string(), true),
        (format!("{own}{FLOW_ROLE}"), false),
    ] {
        let d = tempfile::tempdir().unwrap();
        let size = egui::vec2(1500.0, 1600.0);
        let mut h = open(exr_hair(d.path(), &toml), "x_n.exr", size);
        let kind = type_of(h.state(), "x_n.exr");
        assert_eq!(kind, Some(Subtype::HairNormalFlow), "premise");
        let row = |h: &H| {
            h.get_by_role_and_label(Role::CheckBox, "Straight alpha")
                .rect()
                .center()
                .y
        };
        let on_row = |h: &H, y: f32| {
            h.query_all_by_role_and_label(Role::Button, "Reset Straight alpha")
                .filter(|n| n.rect().y_range().contains(y))
                .count()
        };
        let y = row(&h);
        assert_eq!(on_row(&h, y), usize::from(arrow), "{toml}");
        if !arrow {
            continue;
        }
        h.query_all_by_role_and_label(Role::Button, "Reset Straight alpha")
            .find(|n| n.rect().y_range().contains(y))
            .unwrap()
            .click();
        settle(&mut h);
        let held = toml_text(&h).contains("exr_straight");
        assert!(!held, "{}", toml_text(&h));
        let y = row(&h);
        assert_eq!(on_row(&h, y), 0, "nothing left to reset");
    }
}

/// The role stands in a table that names another file too. Catches a reset that changes that file's role, and one that does
/// nothing without a word.
#[test]
fn a_role_of_a_shared_table_is_not_reset() {
    let d = tempfile::tempdir().unwrap();
    image::GrayImage::from_pixel(64, 64, image::Luma([90]))
        .save(d.path().join("x_roughness.tga"))
        .unwrap();
    let toml = "[files.x_roughness]\nhelper.role = \"glossiness\"\n\
        [inputs.\"x_roughness.tga\"]\nas = \"y_roughness.tga\"\n";
    let mut h = app(
        support::flat_fixture(d.path(), &XSET, toml),
        "x_roughness.png",
    );
    let before = toml_text(&h);
    click(&mut h, "Reset role");
    assert_eq!(toml_text(&h), before);
    let why = "The [files] table \"x_roughness\" in sdc.toml that also matches another texture decides this setting.";
    assert!(h.state().messages.entries().any(|r| r.text.contains(why)));
    pick(&mut h, "Helper role", "Metallic");
    let role = |k: &str| {
        let doc = h.state().project.as_ref().unwrap();
        doc.effective_value(k, "helper.role")
    };
    assert_eq!(role("x_roughness.png"), Some(json!("metallic")));
    assert_eq!(role("x_roughness.tga"), Some(json!("glossiness")));
}

/// Invert stands in a table that names another file too. Catches a tick that can't be taken away for one of them.
#[test]
fn an_invert_of_a_shared_table_is_switched_off_for_one_file() {
    let d = tempfile::tempdir().unwrap();
    image::GrayImage::from_pixel(64, 64, image::Luma([90]))
        .save(d.path().join("x_roughness.tga"))
        .unwrap();
    let toml = "[inputs.\"x_roughness.tga\"]\nas = \"y_roughness.tga\"\n\
        [files.x_roughness]\nhelper.invert = true\n";
    let mut h = app(
        support::flat_fixture(d.path(), &XSET, toml),
        "x_roughness.png",
    );
    let before = toml_text(&h);
    for on in [false, true] {
        h.get_by_role_and_label(Role::CheckBox, "Invert").click();
        settle(&mut h);
        let inverts = |k: &str| h.state().item(k).unwrap().helper.as_ref().unwrap().invert;
        assert_eq!(inverts("x_roughness.png"), on);
        assert!(inverts("x_roughness.tga"));
        assert!(toml_text(&h).starts_with(&before), "{}", toml_text(&h));
    }
}

/// Whether the set takes a flow is a search over the sets, so a frame with the role list closed must not ask.
#[test]
fn the_role_list_asks_for_the_sets_shader_only_while_open() {
    use sdc_gui::model::{hot_calls, Hot};
    let d = tempfile::tempdir().unwrap();
    let mut h = app(support::flat_fixture(d.path(), &HAIR, ""), "x_flow.png");
    tick(&mut h);
    let role = || h.get_by_role_and_label(Role::ComboBox, "Helper role");
    role();
    let before = hot_calls(Hot::HairFlowAsks);
    h.run();
    assert_eq!(hot_calls(Hot::HairFlowAsks), before, "closed");
    h.get_by_role_and_label(Role::ComboBox, "Helper role")
        .click();
    h.run();
    assert!(hot_calls(Hot::HairFlowAsks) > before, "open");
}

/// Reset all keeps what the flow set on a packed normal, and says so only when one is selected.
#[test]
fn the_reset_all_question_names_what_a_packed_normal_keeps() {
    const KEPT: &str = "keeps its own texture type and alpha settings";
    for (key, says) in [("x_n.png", 1), ("x.png", 0)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::flat_fixture(d.path(), &HAIR, FLOW_ROLE);
        m.dialog = Some(sdc_gui::model::Dialog::ConfirmResetAll(vec![key.into()]));
        let h = app(m, key);
        assert_eq!(h.query_all_by_label_contains(KEPT).count(), says, "{key}");
        h.get_by_label_contains("acknowledged warnings are kept");
    }
}

/// Note PY: a stored target reads under the name of the output the set packs, and so does what an edit writes. Green is
/// another map there, so it keeps its name and its reason. Catches the stored name shown, offered a second time or left
/// behind by the ✕.
#[test]
fn a_target_under_the_other_name_reads_as_the_packed_output() {
    use engine::shader::Shader;
    const ROUGH: &str = "x_roughness.png";
    let d = tempfile::tempdir().unwrap();
    let toml =
        "[files.\"x_roughness.png\"]\nhelper.fills = [\"rmaos.r\", \"rfaos.r\", \"rmaos.g\"]\n";
    let files = ["x.png", ROUGH, "x_ao.png"];
    let mut m = support::flat_fixture(d.path(), &files, toml);
    m.set_shader("x", Some(Shader::AdvancedSkin.into()));
    idle(&mut m);
    assert!(m.item("x_rfaos").is_some(), "premise: it packs _rfaos");
    let mut h = app(m, ROUGH);
    let count = |h: &H, name: &str| h.query_all_by_role_and_label(Role::Button, name).count();
    assert_eq!(count(&h, "Stop filling RFAOS R"), 1);
    assert_eq!(count(&h, "Stop filling RMAOS R"), 0);
    assert_eq!(count(&h, "Stop filling RMAOS G"), 1);
    assert!(h.query_all_by_label_contains("RFAOS R  x_rfaos").count() >= 1);
    assert!(h
        .query_by_label_contains("Skipped RMAOS G: the set packs _rfaos, whose G is fuzz")
        .is_some());
    let below = irect(&h, Role::ComboBox, "Add fill target").max.y;
    h.get_by_role_and_label(Role::ComboBox, "Add fill target")
        .click();
    h.run();
    let offered = |name: &str| {
        h.query_all_by_role_and_label(Role::Button, name)
            .any(|n| n.rect().min.y >= below - 1.0)
    };
    assert!(offered("RFAOS A  x_rfaos"), "premise: the list is open");
    assert!(!offered("RFAOS R  x_rfaos"), "R is filled");
    h.key_press(egui::Key::Escape);
    h.run();

    let before = toml_text(&h);
    click(&mut h, "Stop filling RFAOS R");
    assert_eq!(value(&h, ROUGH, "helper.fills"), Some(json!(["rmaos.g"])));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    settle(&mut h);
    assert_eq!(toml_text(&h), before);
    pick(&mut h, "Add fill target", "RFAOS A  x_rfaos");
    assert_eq!(
        value(&h, ROUGH, "helper.fills"),
        Some(json!(["rfaos.r", "rmaos.g", "rfaos.a"]))
    );
}

/// T97: a Helper tick without a role belongs to its file, not to the file of the same name in the next folder.
#[test]
fn the_tick_stays_in_its_own_folder() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut h = app(support::flat_fixture(a.path(), &XSET, ""), "x.png");
    tick(&mut h);
    assert!(ticked(&h));
    let root = h.state().root.clone().unwrap();
    let other = support::flat_fixture(b.path(), &XSET, "").root.unwrap();
    let mut go = |to: &Path| {
        h.state_mut().open_folder(to.to_path_buf());
        idle(h.state_mut());
        h.state_mut().select_item("x.png");
        h.run();
        ticked(&h)
    };
    assert!(!go(&other), "another folder's x.png");
    assert!(go(&root), "back in the first");
}
