//! Helper textures Task 9 (Note DY18): each packed channel row on the set card picks its source: a greyscale helper
//! of the set or a value. The pick writes `helper.fills` of every helper it moves the channel from or to, as one undo
//! step. Temp dirs only.
use crate::support;
use eframe::egui;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::pack::ChannelSource;
use sdc_gui::model::pack_fills::channel_helpers;
use sdc_gui::model::AppModel;
use serde_json::{json, Value};
use std::path::Path;
use support::idle;

type H = Harness<'static, AppModel>;

const RMAOS: &str = "x_rmaos";
const AO_SOURCE: &str = "AO channel source";

/// `x_ao.png` feeds `rmaos.b` by its hand-set `helper.fills`; `x_cavity2.png` is an AO helper by its hand-set role.
/// (A hand-set role alone is assigned and would win the channel by Ruling 8, so `x_ao` holds it by hand here.)
const TWO_AO: [&str; 4] = ["x.png", "x_roughness.png", "x_ao.png", "x_cavity2.png"];
const TWO_AO_TOML: &str = "[files.\"x_ao.png\"]\nhelper.fills = [\"rmaos.b\"]\n\n[files.\"x_cavity2.png\"]\nhelper.role = \"ao\"\n";

/// The set editor of the `x` set at `size`.
fn editor(mut m: AppModel, size: egui::Vec2) -> H {
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with('x'))
        .expect("the x set")
        .key
        .clone();
    m.select_set(&key);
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

fn value(h: &H, key: &str, field: &str) -> Option<Value> {
    h.state().project.as_ref().unwrap().file_value(key, field)
}

fn settle(h: &mut H) {
    h.run();
    idle(h.state_mut());
    h.run();
    h.run();
}

/// The file name of the source of channel `c` of `x_rmaos`, or `None` for a fill or default.
fn source_of(m: &AppModel, c: usize) -> Option<String> {
    let pk = m.item(RMAOS)?.job.as_ref()?.pack.as_ref()?;
    match &pk.channels[c] {
        ChannelSource::Source { path, .. } => {
            Some(path.file_name()?.to_string_lossy().into_owned())
        }
        _ => None,
    }
}

/// Opens the combo named `name` and picks `option` (the nearest node of that label below the combo).
fn pick(h: &mut H, name: &str, option: &str) {
    h.get_by_role_and_label(Role::ComboBox, name).scroll_to_me();
    h.run();
    let below = h.get_by_role_and_label(Role::ComboBox, name).rect().max.y;
    h.get_by_role_and_label(Role::ComboBox, name).click();
    h.run();
    h.query_all_by_label(option)
        .filter(|n| n.rect().min.y >= below - 1.0)
        .min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
        .unwrap_or_else(|| panic!("no {option} under {name}"))
        .click();
    settle(h);
}

/// The options of the open combo `name`: the labels of the selectable buttons under it.
fn options(h: &mut H, name: &str) -> Vec<String> {
    h.get_by_role_and_label(Role::ComboBox, name).scroll_to_me();
    h.run();
    let below = h.get_by_role_and_label(Role::ComboBox, name).rect().max.y;
    h.get_by_role_and_label(Role::ComboBox, name).click();
    h.run();
    let opts: Vec<String> = h
        .query_all_by_role(Role::Button)
        .filter(|n| n.rect().min.y >= below - 1.0)
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    h.key_press(egui::Key::Escape);
    h.run();
    opts
}

#[test]
fn picker_lists_greyscale_helpers_of_set_only() {
    let d = tempfile::tempdir().unwrap();
    let files = ["x.png", "x_ao.png", "x_n.png", "y.png", "y_ao.png"];
    let m = support::flat_fixture(d.path(), &files, "");
    // The other set's helper is a helper, just not this channel's.
    let helpers: Vec<&str> = m
        .items
        .iter()
        .filter(|i| i.helper.is_some())
        .map(|i| i.name.as_str())
        .collect();
    assert!(helpers.contains(&"y_ao.png"), "{helpers:?}");
    let listed: Vec<String> = channel_helpers(&m, RMAOS)
        .into_iter()
        .map(|(_, f, _)| f)
        .collect();
    assert_eq!(listed, ["x_ao.png"]);
    let mut h = editor(m, egui::vec2(1400.0, 900.0));
    let opts = options(&mut h, AO_SOURCE);
    assert!(opts.iter().any(|o| o == "x_ao.png"), "{opts:?}");
    assert!(opts.iter().any(|o| o == "Value"), "{opts:?}");
    assert!(!opts.iter().any(|o| o == "y_ao.png"), "{opts:?}");
}

#[test]
fn picking_b_removes_channel_from_a() {
    let d = tempfile::tempdir().unwrap();
    let m = support::flat_fixture(d.path(), &TWO_AO, TWO_AO_TOML);
    assert_eq!(
        source_of(&m, 2).as_deref(),
        Some("x_ao.png"),
        "precondition"
    );
    let mut h = editor(m, egui::vec2(1400.0, 900.0));
    let combo = h.get_by_role_and_label(Role::ComboBox, AO_SOURCE);
    assert_eq!(
        combo.accesskit_node().value().as_deref(),
        Some("Source: x_ao.png")
    );
    pick(&mut h, AO_SOURCE, "x_cavity2.png");
    assert_eq!(value(&h, "x_ao.png", "helper.fills"), Some(json!([])));
    assert_eq!(
        value(&h, "x_cavity2.png", "helper.fills"),
        Some(json!(["rmaos.b"]))
    );
    assert_eq!(source_of(h.state(), 2).as_deref(), Some("x_cavity2.png"));
    // The roughness helper was not touched: its suggestion stays live.
    assert_eq!(value(&h, "x_roughness.png", "helper.fills"), None);
    let combo = h.get_by_role_and_label(Role::ComboBox, AO_SOURCE);
    assert_eq!(
        combo.accesskit_node().value().as_deref(),
        Some("Source: x_cavity2.png")
    );
}

/// Note HE7: two raw maps of one name are not duplicates; both are listed, each keeps its own row, and the pick moves
/// the channel from the first by path to the other.
#[test]
fn picker_can_switch_between_twins() {
    let d = tempfile::tempdir().unwrap();
    let m = support::flat_fixture(
        d.path(),
        &["x.png", "x_roughness.png", "x_ao.png", "x_ao.tga"],
        "",
    );
    assert_eq!(source_of(&m, 2).as_deref(), Some("x_ao.png"));
    let rows = |m: &AppModel, n: &str| m.items.iter().filter(|i| i.name == n).count();
    assert_eq!((rows(&m, "x_ao.png"), rows(&m, "x_ao.tga")), (1, 1));
    let mut h = editor(m, egui::vec2(1400.0, 900.0));
    let opts = options(&mut h, AO_SOURCE);
    assert!(
        opts.iter().any(|o| o == "x_ao.png") && opts.iter().any(|o| o == "x_ao.tga"),
        "{opts:?}"
    );
    pick(&mut h, AO_SOURCE, "x_ao.tga");
    assert_eq!(source_of(h.state(), 2).as_deref(), Some("x_ao.tga"));
    let unused = h
        .state()
        .items
        .iter()
        .find(|i| i.name == "x_ao.png")
        .is_some_and(|i| {
            i.warnings
                .iter()
                .any(|w| w.code == engine::codes::Code::PackUnusedInput)
        });
    assert!(unused, "x_ao.png should be unused after the pick");
}

#[test]
fn picking_value_removes_channel_from_all_helpers() {
    let d = tempfile::tempdir().unwrap();
    let m = support::flat_fixture(d.path(), &["x.png", "x_roughness.png", "x_ao.png"], "");
    assert_eq!(source_of(&m, 2).as_deref(), Some("x_ao.png"), "suggested");
    let mut h = editor(m, egui::vec2(1400.0, 900.0));
    pick(&mut h, AO_SOURCE, "Value");
    assert_eq!(value(&h, "x_ao.png", "helper.fills"), Some(json!([])));
    assert_eq!(value(&h, "x_roughness.png", "helper.fills"), None);
    assert_eq!(source_of(h.state(), 2), None);
    let combo = h.get_by_role_and_label(Role::ComboBox, AO_SOURCE);
    assert_eq!(
        combo.accesskit_node().value().as_deref(),
        Some("Source: value")
    );
    // The drag box appears on the AO row.
    let row_y = combo.rect().center().y;
    assert!(
        h.query_all_by_role(Role::SpinButton)
            .any(|n| (n.rect().center().y - row_y).abs() < 6.0),
        "the AO value box"
    );
    h.state_mut()
        .set_pack_fill(RMAOS, engine::config::RawMap::Ao, Some(128));
    settle(&mut h);
    assert_eq!(value(&h, RMAOS, "packing.fill.ao"), Some(json!(128)));
    let pk = h.state().item(RMAOS).unwrap().job.as_ref().unwrap();
    assert!(
        matches!(
            pk.pack.as_ref().unwrap().channels[2],
            ChannelSource::Fill { code: 128, .. }
        ),
        "{:?}",
        pk.pack.as_ref().unwrap().channels[2]
    );
}

#[test]
fn picker_is_one_undo_step() {
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(
        support::flat_fixture(d.path(), &TWO_AO, TWO_AO_TOML),
        egui::vec2(1400.0, 900.0),
    );
    assert!(!h.state().can_undo());
    pick(&mut h, AO_SOURCE, "x_cavity2.png");
    assert_eq!(
        value(&h, "x_cavity2.png", "helper.fills"),
        Some(json!(["rmaos.b"]))
    );
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    settle(&mut h);
    assert_eq!(
        value(&h, "x_ao.png", "helper.fills"),
        Some(json!(["rmaos.b"]))
    );
    assert_eq!(value(&h, "x_cavity2.png", "helper.fills"), None);
    assert!(!h.state().can_undo(), "one step");
}

/// The "Value" option of the open combo `name`: (enabled, its hover text after hovering it).
fn value_option(h: &mut H, name: &str) -> (bool, Vec<String>) {
    h.get_by_role_and_label(Role::ComboBox, name).scroll_to_me();
    h.run();
    let below = h.get_by_role_and_label(Role::ComboBox, name).rect().max.y;
    h.get_by_role_and_label(Role::ComboBox, name).click();
    h.run();
    let opt = h
        .query_all_by_label("Value")
        .filter(|n| n.rect().min.y >= below - 1.0)
        .min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
        .expect("the Value option");
    let enabled = !opt.accesskit_node().is_disabled();
    opt.hover();
    h.run();
    let tips: Vec<String> = h
        .query_all_by_label_contains("is not a helper")
        .filter_map(|n| n.accesskit_node().label().or(n.accesskit_node().value()))
        .collect();
    (enabled, tips)
}

/// Review I1 (DY18): a channel fed by a file the engine does not report as a helper cannot be switched to a value
/// through `helper.fills`, so "Value" is disabled and says why. Every source the current engine plans is reported
/// (a pack source is a helper by `packed_role`; the skin `_f` and a pre-packed or `_p` file were tried and are either
/// helpers or no channel source), so the report is taken off the item in place, as a plan without it would leave it.
/// The picker is opened first, so a stale cached option list would also fail this (review M1: cached by items rev).
#[test]
fn value_is_disabled_for_a_non_helper_source() {
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(
        support::flat_fixture(d.path(), &["x.png", "x_roughness.png", "x_ao.png"], ""),
        egui::vec2(1600.0, 900.0),
    );
    let (enabled, _) = value_option(&mut h, AO_SOURCE);
    assert!(enabled, "a helper source first");
    h.key_press(egui::Key::Escape);
    h.run();
    {
        let m = h.state_mut();
        let i = m.items.iter().position(|i| i.key == "x_ao.png").unwrap();
        m.items[i].helper = None;
        m.invalidate_views();
    }
    h.run();
    assert_eq!(source_of(h.state(), 2).as_deref(), Some("x_ao.png"));
    let (enabled, tips) = value_option(&mut h, AO_SOURCE);
    assert!(!enabled, "Value is disabled for x_ao.png");
    assert!(
        tips.iter()
            .any(|t| t == "x_ao.png is not a helper; it feeds this channel by its name"),
        "{tips:?}"
    );
}

/// A helper's channel keeps "Value" enabled, with no such hover.
#[test]
fn value_is_enabled_for_a_helper_source() {
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(
        support::flat_fixture(d.path(), &["x.png", "x_roughness.png", "x_ao.png"], ""),
        egui::vec2(1600.0, 900.0),
    );
    let (enabled, tips) = value_option(&mut h, AO_SOURCE);
    assert!(enabled, "Value stays enabled for a helper source");
    assert!(tips.is_empty(), "{tips:?}");
}

/// Re-picking the channel's current source writes nothing.
#[test]
fn picking_the_current_source_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(
        support::flat_fixture(d.path(), &["x.png", "x_roughness.png", "x_ao.png"], ""),
        egui::vec2(1400.0, 900.0),
    );
    let steps = h.state().history.undo.len();
    pick(&mut h, AO_SOURCE, "x_ao.png");
    assert_eq!(value(&h, "x_ao.png", "helper.fills"), None);
    assert_eq!(h.state().history.undo.len(), steps);
}

#[test]
fn picker_combo_inside_card_at_1100() {
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(
        support::flat_fixture(d.path(), &TWO_AO, TWO_AO_TOML),
        egui::vec2(1100.0, 800.0),
    );
    // Note FB2: the set editor is one column; the rows end at the centre's right edge.
    let centre = sdc_gui::ui::centre_rect(&h.ctx)
        .expect("the centre is drawn")
        .intersect(h.ctx.content_rect());
    let names: Vec<String> = h
        .query_all_by_role(Role::ComboBox)
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| l.ends_with(" channel source"))
        .collect();
    assert_eq!(names.len(), 4, "R, G, B, A: {names:?}");
    for name in names {
        // Scroll to it as a user would (the column scrolls down).
        h.get_by_role_and_label(Role::ComboBox, &name)
            .scroll_to_me();
        h.run();
        let r = h.get_by_role_and_label(Role::ComboBox, &name).rect();
        assert!(
            r.max.x <= centre.max.x,
            "combo {r:?} runs past the centre at {}",
            centre.max.x
        );
        // Not clipped by the card's scroll area: the clickable rect is the whole combo.
        let clickable = h.ctx.viewport(|v| {
            // Kittest ends a run between passes: the last drawn pass is `prev_pass`.
            v.prev_pass
                .widgets
                .layers()
                .flat_map(|(_, ws)| ws.iter())
                .filter(|w| {
                    (w.rect.min - r.min).length() < 1.0 && (w.rect.max - r.max).length() < 1.0
                })
                .map(|w| w.interact_rect)
                .next()
        });
        let clickable = clickable.expect("the combo's widget rect");
        assert!(
            (clickable.min - r.min).length() < 1.0 && (clickable.max - r.max).length() < 1.0,
            "combo {r:?} is clipped to {clickable:?}"
        );
    }
}

/// Review pictures of the card's pickers at 1100, 1280 and 1600 px, closed and open (egui-ui-rules step 5). Needs a
/// GPU and `SDC_SHOTS_DIR`: `cargo test -p sdc-gui --test it helper_picker::shots -- --ignored`.
#[test]
#[ignore = "needs a GPU and SDC_SHOTS_DIR"]
fn shots() {
    let Ok(out) = std::env::var("SDC_SHOTS_DIR") else {
        return;
    };
    let d = tempfile::tempdir().unwrap();
    for (w, hgt) in [(1100.0, 800.0), (1280.0, 800.0), (1600.0, 900.0)] {
        for open in [false, true] {
            let mut m = support::flat_fixture(d.path(), &TWO_AO, TWO_AO_TOML);
            let key = m
                .sets
                .iter()
                .find(|s| s.key.ends_with('x'))
                .unwrap()
                .key
                .clone();
            m.select_set(&key);
            let mut h = Harness::builder()
                .with_context_setup(|ctx| {
                    sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
                })
                .with_size(egui::vec2(w, hgt))
                .with_pixels_per_point(1.0)
                .wgpu()
                .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
            h.run_steps(10);
            if open {
                h.get_by_role_and_label(Role::ComboBox, AO_SOURCE)
                    .scroll_to_me();
                h.run_steps(4);
                h.get_by_role_and_label(Role::ComboBox, AO_SOURCE).click();
                h.run_steps(4);
            }
            let img = h.render().expect("render");
            let state = if open { "open" } else { "closed" };
            img.save(Path::new(&out).join(format!("helper-picker-{state}-{w}.png")))
                .expect("save png");
        }
    }
}

/// Note PP: the words, the chip and the file of the two-channel fill.
#[test]
fn a_hair_flows_target_reads_n_blue_and_alpha() {
    use engine::helper::FillTarget;
    use sdc_gui::model::helpers::{fill_channel, fill_slot, fill_text, target_file};
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"x_flow.png\"]\nhelper.role = \"hairflow\"\n";
    let m = support::flat_fixture(d.path(), &["x.png", "x_n.png", "x_flow.png"], toml);
    let item = m.item("x_flow.png").expect("the flow's row");
    let h = item.helper.as_ref().expect("a helper");
    assert_eq!(h.role.label(), "Hair flow");
    assert_eq!(h.fills, [FillTarget::NormalFlow]);
    let t = h.fills[0];
    assert_eq!(fill_text(t), "N blue + alpha");
    assert_eq!(fill_channel(t), "blue + alpha");
    assert_eq!(fill_slot(t), Some(sdc_gui::model::sets::SlotKind::Normal));
    assert_eq!(target_file(h, t, m.helper_tails(h)), "x_n");
}

/// Note PY: the picker finds a stored target under the other name. Catches a second source left on the channel, and a
/// value that never shows because the old target stays.
#[test]
fn the_picker_replaces_a_target_under_the_other_name() {
    const RFAOS: &str = "x_rfaos";
    let (rough, mask) = ("x_roughness.png", "x_zmask.png");
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"x_roughness.png\"]\nhelper.fills = [\"rmaos.r\", \"rmaos.a\"]\n[files.\"x_zmask.png\"]\nhelper.role = \"roughness\"\n";
    let mut m = support::flat_fixture(d.path(), &["x.png", rough, "x_ao.png", mask], toml);
    m.set_shader("x", Some(engine::shader::Shader::AdvancedSkin.into()));
    idle(&mut m);
    let from = |m: &AppModel, c: usize| {
        let pk = m.item(RFAOS)?.job.as_ref()?.pack.as_ref()?;
        match &pk.channels[c] {
            ChannelSource::Source { path, .. } => {
                Some(path.file_name()?.to_string_lossy().into_owned())
            }
            _ => None,
        }
    };
    let list = |m: &AppModel, k: &str| m.project.as_ref().unwrap().file_value(k, "helper.fills");
    let text = |m: &AppModel| m.project.as_ref().unwrap().text();
    let before = text(&m);
    assert_eq!(from(&m, 0).as_deref(), Some(rough));
    m.set_channel_helper(RFAOS, 0, Some(mask));
    idle(&mut m);
    assert_eq!(from(&m, 0).as_deref(), Some(mask));
    assert_eq!(list(&m, rough), Some(json!(["rfaos.a"])));
    assert_eq!(list(&m, mask), Some(json!(["rfaos.r"])));
    assert_eq!(from(&m, 3).as_deref(), Some(rough));
    m.undo();
    idle(&mut m);
    assert_eq!(text(&m), before);
    m.set_channel_helper(RFAOS, 0, None);
    idle(&mut m);
    // The mask's own suggestion takes the channel once the fixed target is gone.
    assert_eq!(list(&m, rough), Some(json!(["rfaos.a"])));
    assert_eq!(from(&m, 0).as_deref(), Some(mask));
}
