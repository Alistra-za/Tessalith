//! The set editor's **+** beside the Match menu: which slots it offers, what a pick stores, and where the menu goes.
use crate::support;
use eframe::egui::{self, accesskit::Role, Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use engine::config::Subtype;
use sdc_gui::model::bottom::{problems, reason_scans, set_ready, ProblemsFilter};
use sdc_gui::model::input_name::MatchPick;
use sdc_gui::model::pbr_export::json_entries;
use sdc_gui::model::sets::{
    free_slots, views, DropChoice, DropOutcome, SetView, SlotFill, SlotKind,
};
use sdc_gui::model::{AppModel, Selection, SetTarget};
use sdc_gui::pgp::writer::{document, entry_node, to_text};
use sdc_gui::sets_doc::{IntendedKey, TxstMap};
use sdc_gui::ui::sets_column::NO_FILES_YET;
use sdc_gui::ui::State;
use serde_json::{json, Value};
use std::path::Path;
use support::*;

type H = Harness<'static, (AppModel, State)>;

const ROCK: &str = "landscape/rock01";
const ADD: &str = "Add a match";
const EMPTY_ROW: &str = "this row matches nothing until a path is entered";

fn view(m: &AppModel, id: &str) -> SetView {
    views(m)
        .iter()
        .find(|v| v.id == id)
        .unwrap_or_else(|| panic!("no set {id}"))
        .clone()
}

fn select(m: &mut AppModel, id: &str) {
    let t = SetTarget::view(&view(m, id));
    m.select_target(t);
}

/// The app on `m` with set `id` selected.
fn harness(mut m: AppModel, id: &str) -> H {
    select(&mut m, id);
    harness_as_is(m)
}

fn harness_as_is(m: AppModel) -> H {
    harness_in(m, State::default())
}

fn harness_in(m: AppModel, state: State) -> H {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1600.0, 1400.0))
        .build_ui_state(
            |ui, (m, s): &mut (AppModel, State)| {
                sdc_gui::ui::draw_with(ui, m, s);
                // The app draws the messages after everything else.
                sdc_gui::ui::messages::draw(ui.ctx(), m);
            },
            (m, state),
        );
    h.run();
    h
}

fn settle(h: &mut H) {
    h.step();
    idle(&mut h.state_mut().0);
    h.run();
}

fn show(h: &mut H, id: &str) {
    select(&mut h.state_mut().0, id);
    h.run();
}

fn add_button(h: &H) -> Option<egui_kittest::Node<'_>> {
    h.query_by_role_and_label(Role::Button, ADD)
}

fn open_add(h: &mut H) {
    add_button(h).expect("the + button").click();
    h.run();
}

/// What the open + menu offers.
fn offered(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| l.as_bytes()[..].first().is_some_and(u8::is_ascii_digit) && l.contains(" · "))
        .collect()
}

/// Opens +, reads what it offers and closes it.
fn offers(h: &mut H) -> Vec<String> {
    open_add(h);
    let o = offered(h);
    h.key_press(Key::Escape);
    h.run();
    o
}

fn pick(h: &mut H, entry: &str) {
    open_add(h);
    h.get_by_role_and_label(Role::Button, entry).click();
    settle(h);
}

fn setting(h: &H, id: &str, key: &str) -> Option<Value> {
    view(&h.state().0, id).settings.get(key).cloned()
}

fn steps(h: &H) -> usize {
    h.state().0.history.undo.len()
}

/// Both project documents as text.
fn documents(h: &H) -> (String, String) {
    let m = &h.state().0;
    (
        m.project.as_ref().unwrap().text(),
        m.sets_doc.as_ref().unwrap().text(),
    )
}

/// The value of the row's path box for slot `slot`, `None` when there is no such row.
fn path_box(h: &H, slot: &str) -> Option<String> {
    h.query_by_role_and_label(Role::TextInput, &format!("{slot} match path"))
        .map(|n| n.accesskit_node().value().unwrap_or_default())
}

#[test]
fn plus_offers_one_to_eight_with_the_sets_names() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened_plain(d.path());
    assert_eq!(
        view(&m, ROCK).shader.as_ref().map(|p| p.shader.clone()),
        Some(engine::shader::Shader::Pbr.into()),
        "premise"
    );
    let mut h = harness(m, ROCK);
    assert_eq!(
        offers(&mut h),
        [
            "2 · Normal",
            "3 · Emissive",
            "4 · Height",
            "5 · Cubemap",
            "6 · RMAOS",
            "7 · Coat normal / Fuzz",
            "8 · Subsurface / Coat diffuse",
        ]
    );
    pick(&mut h, "2 · Normal");
    assert_eq!(
        setting(&h, ROCK, "match2"),
        Some(json!(r"landscape\rock01_n")),
        "a slot the set fills starts from its path"
    );
}

/// The button's own check agrees with the menu: a string is a row in slots 2 to 8, blank or not; any other value and a
/// blank `match1` are none.
#[test]
fn plus_shows_while_a_slot_has_no_row() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened_plain(d.path());
    let mut h = harness(m, ROCK);
    let set = |h: &mut H, key: &'static str, v: Option<Value>| {
        h.state_mut()
            .0
            .edit_docs("t", None, true, |_, s| s.set_value(ROCK, key, v));
        settle(h);
    };
    for (key, v) in [
        ("match2", "a"),
        ("match3", ""),
        ("match4", "  "),
        ("match5", "b"),
        ("match6", "c"),
        ("match7", "d"),
    ] {
        set(&mut h, key, Some(json!(v)));
    }
    assert_eq!(offers(&mut h), ["8 · Subsurface / Coat diffuse"]);
    set(&mut h, "match8", Some(json!("e")));
    assert!(add_button(&h).is_none(), "every slot has a row");
    set(&mut h, "match1", Some(json!(" ")));
    assert_eq!(offers(&mut h), ["1 · Diffuse"]);
    set(&mut h, "match1", None);
    assert!(add_button(&h).is_none(), "match1 is the derived path again");
    set(&mut h, "match4", None);
    assert_eq!(offers(&mut h), ["4 · Height"]);
}

#[test]
fn a_removed_diffuse_match_can_be_added_again() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_json_value(ROCK, "match1", Some(json!("")));
    idle(&mut m);
    let mut h = harness(m, ROCK);
    pick(&mut h, "1 · Diffuse");
    assert_eq!(setting(&h, ROCK, "match1"), None, "derived, not stored");
    let m = &mut h.state_mut().0;
    m.set_input_name(ROCK, "textures/landscape/rock02").unwrap();
    idle(m);
    let (_, e) = json_entries(m)
        .into_iter()
        .find(|(v, _)| v.id == "landscape/rock02")
        .expect("the renamed set's entry");
    assert_eq!(
        entry_node(&e).to_value()["match1"],
        json!(r"landscape\rock02.dds"),
        "the match follows the name"
    );
}

#[test]
fn plus_puts_the_menu_on_that_slot_and_renames_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    let saved = tempfile::tempdir().unwrap();
    let gui_toml = saved.path().join("gui.toml");
    m.settings_path = Some(gui_toml.clone());
    let mut h = harness(m, ROCK);
    h.get_by_value("Match 2");
    let (toml, _) = documents(&h);
    pick(&mut h, "6 · RMAOS");
    h.get_by_value("Match 6");
    assert_eq!(documents(&h).0, toml, "[inputs] and the rest of sdc.toml");
    assert_eq!(
        h.state().0.input_name_of(ROCK).as_deref(),
        Some("textures/landscape/rock01")
    );
    // A new session on the same folder, with the settings file the first one wrote.
    let mut m = pbr_opened_plain(d.path());
    m.settings = sdc_gui::settings::GuiSettings::load(&gui_toml).0;
    assert!(!view(&m, ROCK).settings.contains_key("match6"), "premise");
    harness(m, ROCK).get_by_value("Match 6");
}

/// `m/rock01`, an Advanced Skin set with an RFAOS pack, and `m/lava`, a PBR set with an RMAOS one.
fn skin_and_pbr(dir: &Path) -> AppModel {
    let r = dir.join("m");
    std::fs::create_dir_all(&r).unwrap();
    for f in ["rock01", "rock01_rfaos", "rock01_wet", "rock01_detail_n"] {
        colour(&r.join(format!("{f}.png")), 90);
    }
    for f in ["lava", "lava_n", "lava_rmaos"] {
        colour(&r.join(format!("{f}.png")), 120);
    }
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(dir.join("export")),
        ..Default::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(dir.to_path_buf());
    idle(&mut m);
    m
}

const LAVA: &str = "m/lava";

/// `skin_and_pbr` with `m/lava` borrowing the skin set's RFAOS pack.
fn lava_with_an_rfaos(dir: &Path) -> AppModel {
    let mut m = skin_and_pbr(dir);
    let rfaos = "m/rock01_rfaos.png";
    if let DropOutcome::AskReplace { kind, existing } =
        m.drop_choice(rfaos, LAVA, DropChoice::Share)
    {
        m.drop_replace(rfaos, LAVA, DropChoice::Share, kind, &existing)
            .unwrap();
    }
    // Without a pack of its own the set needs the pick to stay PBR.
    m.set_shader(LAVA, Some(engine::shader::Shader::Pbr.into()));
    idle(&mut m);
    let lava = view(&m, LAVA);
    assert!(lava.json && lava.rfaos, "premise: {lava:?}");
    m
}

#[test]
fn an_rfaos_slot_6_has_one_name() {
    const SKIN: &str = "m/rock01";
    let d = tempfile::tempdir().unwrap();
    let m = lava_with_an_rfaos(d.path());
    let lava = view(&m, LAVA);
    let six = |v: &SetView| free_slots(v).into_iter().find(|a| a.n == 6).map(|a| a.slot);
    assert_eq!(six(&lava).as_deref(), Some("RFAOS"));
    let skin = view(&m, SKIN);
    assert!(skin.skin && !skin.json && skin.rfaos, "premise");
    let mut h = harness(m, LAVA);
    assert!(offers(&mut h).contains(&"6 · RFAOS".to_string()));
    h.get_by_value("Match 2").click();
    h.run();
    h.get_by_label("Match 6 · RFAOS");
    h.key_press(Key::Escape);
    h.run();
    show(&mut h, SKIN);
    assert!(add_button(&h).is_none(), "a skin set writes no entry");
    h.get_by_label("Slot commands…").click();
    h.run();
    h.get_by_label("Slot 6 (RFAOS)");
    // Its own pack is an RMAOS.
    let d = tempfile::tempdir().unwrap();
    let rock = view(&pbr_opened_plain(d.path()), ROCK);
    assert_eq!(rock.slot_name(6), "RMAOS");
    assert_eq!(six(&rock).as_deref(), Some("RMAOS"));
}

#[test]
fn a_slot_without_a_path_is_a_stored_empty_row() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()), ROCK);
    let before = steps(&h);
    pick(&mut h, "3 · Emissive");
    assert_eq!(setting(&h, ROCK, "match3"), Some(json!("")));
    assert_eq!(steps(&h), before + 1);
    let m = &mut h.state_mut().0;
    m.save().unwrap();
    m.open_folder(m.root.clone().unwrap());
    idle(m);
    show(&mut h, ROCK);
    assert_eq!(path_box(&h, "Emissive").as_deref(), Some(""));
    assert!(!offers(&mut h).contains(&"3 · Emissive".to_string()));
    h.state_mut().0.open_problems(None);
    h.run();
    h.get_by_role_and_label(Role::Button, "Remove match")
        .click();
    settle(&mut h);
    assert_eq!(setting(&h, ROCK, "match3"), None);
    assert!(offers(&mut h).contains(&"3 · Emissive".to_string()));
}

/// Created sets with no files and one JSON setting, so they show the JSON panel and have no derived diffuse path.
fn with_empty_sets(dir: &Path, ids: &[&str]) -> AppModel {
    let mut m = pbr_opened(dir);
    for id in ids {
        m.edit_docs("t", None, true, |_, s| {
            s.create_set(id);
            s.set_value(id, "roughness_scale", Some(json!(0.5)));
        });
    }
    idle(&mut m);
    for id in ids {
        let v = view(&m, id);
        assert!(v.derived_match.is_none() && !v.json, "premise: {v:?}");
    }
    m
}

#[test]
fn diffuse_without_a_derived_path_is_pending() {
    const A: &str = "landscape/a";
    const B: &str = "landscape/b";
    const DIFFUSE: &str = "1 · Diffuse";
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(with_empty_sets(d.path(), &[A, B]), A);
    let count = |h: &mut H| offers(h).iter().filter(|o| *o == DIFFUSE).count();
    assert_eq!(count(&mut h), 1);
    assert_eq!(path_box(&h, "Diffuse"), None);
    let (docs, before) = (documents(&h), steps(&h));

    pick(&mut h, DIFFUSE);
    assert_eq!(path_box(&h, "Diffuse").as_deref(), Some(""));
    h.get_by_label(EMPTY_ROW);
    assert_eq!(count(&mut h), 0, "it has its row");
    show(&mut h, B);
    assert_eq!(path_box(&h, "Diffuse"), None, "another set");
    assert_eq!(count(&mut h), 1, "another set");
    show(&mut h, A);
    assert_eq!(path_box(&h, "Diffuse").as_deref(), Some(""));

    stop(&mut h, "Diffuse");
    assert_eq!(path_box(&h, "Diffuse"), None);
    assert_eq!(count(&mut h), 1);
    assert_eq!(documents(&h), docs, "neither + nor × writes");
    assert_eq!(steps(&h), before);

    pick(&mut h, DIFFUSE);
    h.get_by_role_and_label(Role::TextInput, "Diffuse match path")
        .focus();
    h.run();
    h.event(egui::Event::Text(r"landscape\typed.dds".into()));
    h.run();
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(setting(&h, A, "match1"), Some(json!(r"landscape\typed")));
    assert_eq!(steps(&h), before + 1);
    h.state_mut().0.undo();
    settle(&mut h);
    assert_eq!(setting(&h, A, "match1"), None);
    assert_eq!(
        path_box(&h, "Diffuse"),
        None,
        "a stored row leaves nothing pending"
    );

    // Redo brings the path back past a new pending row, and ends it.
    pick(&mut h, DIFFUSE);
    h.state_mut().0.redo();
    settle(&mut h);
    assert_eq!(path_box(&h, "Diffuse").as_deref(), Some(r"landscape\typed"));
    h.state_mut().0.undo();
    settle(&mut h);
    assert_eq!(path_box(&h, "Diffuse"), None, "Redo stored a path");

    // Another project with a set of the same id.
    pick(&mut h, DIFFUSE);
    assert_eq!(path_box(&h, "Diffuse").as_deref(), Some(""));
    let d2 = tempfile::tempdir().unwrap();
    let mut other = with_empty_sets(d2.path(), &[A]);
    other.save().unwrap();
    let m = &mut h.state_mut().0;
    m.open_folder(other.root.clone().unwrap());
    idle(m);
    show(&mut h, A);
    assert_eq!(path_box(&h, "Diffuse"), None, "another project");
    assert_eq!(count(&mut h), 1, "another project");
}

/// A pending row and the menu's slot belong to their set: another set that takes the id gets neither.
#[test]
fn a_deleted_set_takes_its_pending_match_and_its_menu_along() {
    const A: &str = "landscape/a";
    const B: &str = "landscape/b";
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(with_empty_sets(d.path(), &[A, B]), A);
    pick(&mut h, "1 · Diffuse");
    assert!(h.state().0.match_menu.contains_key(A), "premise");
    let m = &mut h.state_mut().0;
    assert!(m.delete_set(A));
    // At once: the plan of the delete has not landed.
    m.rename_set(B, A).unwrap();
    idle(m);
    assert!(!m.match_menu.contains_key(A));
    show(&mut h, A);
    assert_eq!(path_box(&h, "Diffuse"), None);
    assert!(offers(&mut h).contains(&"1 · Diffuse".to_string()));

    // A set of files, whose entry-less id goes with the plan. The other sets keep their slots.
    show(&mut h, "landscape/a");
    show(&mut h, ROCK);
    assert!(h.state().0.match_menu.contains_key(ROCK), "premise");
    let m = &mut h.state_mut().0;
    m.set_json_value(A, "roughness_scale", Some(json!(0.25)));
    idle(m);
    assert!(
        m.match_menu.contains_key(ROCK),
        "an edit ends no live set's"
    );
    assert!(m.delete_set(ROCK));
    idle(m);
    assert!(!m.match_menu.contains_key(ROCK));
}

/// The fast re-plan and the full plan of an edit elsewhere each keep the pending row and the menus' slots.
#[test]
fn a_plan_of_another_edit_keeps_the_pending_match_and_the_menus() {
    use sdc_gui::worker::WorkerMsg;
    const A: &str = "landscape/a";
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(with_empty_sets(d.path(), &[A]), ROCK);
    show(&mut h, A);
    pick(&mut h, "1 · Diffuse");
    let kept = |m: &AppModel| {
        m.pending_diffuse.contains(A)
            && m.match_menu.get(A) == Some(&1)
            && m.match_menu.contains_key(ROCK)
    };
    let m = &mut h.state_mut().0;
    assert!(kept(m), "premise");
    m.hold_plan_results = true;
    m.set_field("landscape/rock01.png", "mips.levels", json!(4));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut partials = 0;
    while m.plan_wait() {
        assert!(std::time::Instant::now() < end, "no partial plan");
        m.poll();
        for x in m.take_held() {
            if matches!(x, WorkerMsg::Partial { .. }) {
                m.handle_held(x);
                partials += 1;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(partials > 0, "premise: a fast re-plan landed");
    assert!(kept(m), "the fast re-plan");
    m.hold_plan_results = false;
    m.take_held();
    m.replan();
    idle(m);
    assert!(kept(m), "the full plan");
}

#[test]
fn a_reload_that_brings_a_path_ends_the_pending_match() {
    const A: &str = "landscape/a";
    let d = tempfile::tempdir().unwrap();
    let mut m = with_empty_sets(d.path(), &[A]);
    m.save().unwrap();
    let file = m.root.clone().unwrap().join("sdc-project.toml");
    let saved = std::fs::read_to_string(&file).unwrap();
    let mut h = harness(m, A);
    pick(&mut h, "1 · Diffuse");
    let reload = |h: &mut H, text: &str| {
        std::fs::write(&file, text).unwrap();
        h.state_mut().0.reload_documents();
        settle(h);
        show(h, A);
    };
    assert!(saved.contains("roughness_scale"), "premise: {saved}");
    reload(&mut h, &saved);
    assert_eq!(path_box(&h, "Diffuse").as_deref(), Some(""), "still open");
    let line = "roughness_scale = 0.5";
    reload(
        &mut h,
        &saved.replace(line, &format!("{line}\nmatch1 = 'landscape\\hand'")),
    );
    assert_eq!(path_box(&h, "Diffuse").as_deref(), Some(r"landscape\hand"));
    reload(&mut h, &saved);
    assert_eq!(path_box(&h, "Diffuse"), None);
}

/// A hand-written leading separator stays as it is until the path is edited.
#[test]
fn leaving_an_untouched_path_box_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.edit_docs("t", None, true, |_, s| {
        s.set_value(ROCK, "match2", Some(json!(r"\arch\eave_n")))
    });
    idle(&mut m);
    let mut h = harness(m, ROCK);
    assert_eq!(path_box(&h, "Normal").as_deref(), Some(r"\arch\eave_n"));
    let (docs, before) = (documents(&h), steps(&h));
    h.get_by_role_and_label(Role::TextInput, "Normal match path")
        .focus();
    h.run();
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!((documents(&h), steps(&h)), (docs, before));
}

/// The JSON editor names a set's slots as the set does; a delete section has no set and keeps the general names.
#[test]
fn the_json_editor_names_a_sets_slots_as_the_set_does() {
    let d = tempfile::tempdir().unwrap();
    let mut m = lava_with_an_rfaos(d.path());
    m.set_json_value(LAVA, "match6", Some(json!(r"m\lava_rmaos")));
    m.add_section("aaa_one");
    m.open_json_editor();
    idle(&mut m);
    let mut h = harness_as_is(m);
    let modes = |h: &H| -> Vec<String> {
        h.query_all_by_role(Role::ComboBox)
            .filter_map(|n| n.accesskit_node().value())
            .filter(|v| v.starts_with("Match: "))
            .collect()
    };
    assert_eq!(
        modes(&h),
        [
            "Match: exact, slot 1 (Diffuse)",
            "Match: exact, slot 6 (RFAOS)",
            "Match: exact, slot 1 (diffuse)",
        ]
    );
    h.query_all_by_label("+ key").next().unwrap().click();
    h.run();
    h.get_by_label("Match").click();
    h.run();
    h.get_by_label("Match: exact, slot 7 (Coat normal / Fuzz)");
    h.key_press(Key::Escape);
    h.run();
    h.query_all_by_value("Match: exact, slot 1 (Diffuse)")
        .next()
        .unwrap()
        .click();
    h.run();
    h.get_by_label("Match: exact, slot 3 (Emissive)");
    h.key_press(Key::Escape);
    h.run();
    h.query_all_by_label("+ key").last().unwrap().click();
    h.run();
    h.get_by_label("Match: exact, slot 3 (glow)");
}

#[test]
fn a_default_slot_is_never_saved() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(key_less_json_sets(d.path()), ROCK);
    h.get_by_value("Match 2");
    show(&mut h, "landscape/empty");
    // Match 2 is in use now: the menu keeps what it showed.
    let m = &mut h.state_mut().0;
    m.set_json_value(ROCK, "match2", Some(json!(r"landscape\rock01_n")));
    idle(m);
    show(&mut h, ROCK);
    h.get_by_value("Match 2");
    assert!(h.state().0.settings.match_slots.is_empty());
}

#[test]
fn plus_works_without_an_own_diffuse() {
    const SET: &str = "landscape/empty";
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(key_less_json_sets(d.path()), SET);
    assert!(
        h.query_by_role_and_label(Role::TextInput, sdc_gui::ui::input_name::HINT)
            .is_none(),
        "premise: no name box"
    );
    let heading = outside_sets(&h, SET).rect();
    let plus = add_button(&h).expect("the + button").rect();
    assert!(
        plus.left() >= heading.right() && heading.y_range().contains(plus.center().y),
        "{plus:?} is not right of {heading:?}"
    );
    pick(&mut h, "4 · Height");
    assert_eq!(setting(&h, SET, "match4"), Some(json!("")));
}

#[test]
fn plus_is_off_while_a_document_is_read_only() {
    for toml in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        if toml {
            make_unusable(&mut m);
        } else {
            let root = m.root.clone().unwrap();
            std::fs::write(root.join("sdc-project.toml"), "[").unwrap();
            m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(&root));
        }
        let why = m.sets_read_only_reason().expect("read-only");
        let mut h = harness(m, ROCK);
        instant_tips(&h.ctx);
        let said = |h: &H| h.query_all_by_label_contains(&why).count();
        let (docs, before, quiet) = (documents(&h), steps(&h), said(&h));
        let plus = add_button(&h).expect("the + button");
        assert!(plus.accesskit_node().is_disabled(), "sdc.toml: {toml}");
        plus.hover();
        h.run();
        h.run();
        assert_eq!(said(&h), quiet + 1, "the reason on hover, sdc.toml: {toml}");
        let at = add_button(&h).unwrap().rect().center();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        h.run();
        assert!(offered(&h).is_empty(), "no menu, sdc.toml: {toml}");
        assert_eq!((documents(&h), steps(&h)), (docs, before));
        h.get_by_value("Match 2");
    }
}

/// Types `to` over the whole path of the row's `slot`.
fn type_path(h: &mut H, slot: &str, to: &str) {
    draft_path(h, slot, to);
    h.key_press(Key::Enter);
    settle(h);
}

/// Types `to` in the path box of `slot`, which keeps the focus: nothing is committed.
fn draft_path(h: &mut H, slot: &str, to: &str) {
    let name = format!("{slot} match path");
    let path = h.get_by_role_and_label(Role::TextInput, &name);
    path.scroll_to_me();
    path.focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(egui::Event::Text(to.into()));
    h.run();
}

/// Clicks the × of the row's `slot`.
fn stop(h: &mut H, slot: &str) {
    h.get_by_role_and_label(Role::Button, &format!("Stop matching on {slot}"))
        .click();
    settle(h);
}

/// The settings of `id` whose key starts with "match".
fn matches(h: &H, id: &str) -> Vec<(String, Value)> {
    view(&h.state().0, id)
        .settings
        .into_iter()
        .filter(|(k, _)| k.starts_with("match"))
        .collect()
}

#[test]
fn the_json_is_byte_equal() {
    const WALL: &str = "arch/wall";
    const LEAF: &str = "arch/leaf";
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair(d.path());
    m.set_json_value(WALL, "rename", Some(json!("kept")));
    idle(&mut m);
    let mut h = harness(m, WALL);
    type_path(&mut h, "Diffuse", r"arch\brick");
    pick(&mut h, "2 · Normal");
    type_path(&mut h, "Normal", r"arch\brick_n.dds");
    pick(&mut h, "5 · Cubemap");
    type_path(&mut h, "Cubemap", r"textures\cubemaps\shiny_e");
    pick(&mut h, "8 · Subsurface / Coat diffuse");
    type_path(&mut h, "Subsurface / Coat diffuse", r"arch\brick_s");
    pick(&mut h, "3 · Emissive");
    show(&mut h, LEAF);
    pick(&mut h, "2 · Normal");
    stop(&mut h, "Diffuse");
    let stored = |kv: &[(&str, &str)]| -> Vec<(String, Value)> {
        kv.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
    };
    assert_eq!(
        matches(&h, WALL),
        stored(&[
            ("match1", r"arch\brick"),
            ("match2", r"arch\brick_n"),
            ("match3", ""),
            ("match5", r"textures\cubemaps\shiny_e"),
            ("match8", r"arch\brick_s"),
        ])
    );
    assert_eq!(setting(&h, WALL, "rename"), Some(json!("kept")));
    assert_eq!(
        matches(&h, LEAF),
        stored(&[("match1", ""), ("match2", r"arch\leaf_n")])
    );
    let entries: Vec<_> = json_entries(&h.state().0)
        .into_iter()
        .map(|(_, e)| e)
        .collect();
    // Recorded from the build before the Match row, where the Matching group and its + stored the same values.
    assert_eq!(to_text(&document(&entries)), EXPORTED);
}

const EXPORTED: &str = r#"{
  "$schema": "https://raw.githubusercontent.com/hakasapl/PGPatcher/main/schema/pbr.schema.json",
  "default": {
    "emissive": false,
    "parallax": false,
    "displacement_scale": 1.0,
    "specular_level": 0.04,
    "roughness_scale": 1.0,
    "subsurface": false
  },
  "entries": [
    {
      "match2": "arch\\leaf_n.dds",
      "slot1": "textures\\arch\\leaf.dds",
      "slot2": "textures\\pbr\\arch\\leaf_n.dds",
      "slot6": "textures\\pbr\\arch\\leaf_rmaos.dds"
    },
    {
      "match1": "arch\\brick.dds",
      "match2": "arch\\brick_n.dds",
      "match5": "cubemaps\\shiny_e.dds",
      "match8": "arch\\brick_s.dds",
      "slot1": "textures\\pbr\\arch\\kept.dds",
      "slot2": "textures\\pbr\\arch\\kept_n.dds",
      "slot6": "textures\\pbr\\arch\\kept_rmaos.dds"
    }
  ]
}
"#;

/// The Match row's path boxes: (accessible name, path), in reading order.
fn boxes(h: &H) -> Vec<(String, String)> {
    h.query_all_by_role(Role::TextInput)
        .filter_map(|n| {
            let n = n.accesskit_node();
            let name = n.label().filter(|l| l.ends_with(" match path"))?;
            Some((name, n.value().unwrap_or_default()))
        })
        .collect()
}

/// The scan's textures, each with its 0-based slot.
fn known(m: &mut AppModel, textures: &[(&str, u16)]) {
    m.set_known(sdc_gui::model::known_paths::KnownPaths {
        textures: textures
            .iter()
            .map(|(p, slot)| (format!("{p}.dds"), 1 << slot))
            .collect(),
        ..Default::default()
    });
}

/// What the ▾ of the row's `slot` lists; it stays open.
fn open_textures(h: &mut H, slot: &str) -> Vec<String> {
    h.get_by_role_and_label(Role::Button, &format!("Textures for {slot}"))
        .click();
    h.run();
    h.query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| l.starts_with("textures/"))
        .collect()
}

fn pick_texture(h: &mut H, slot: &str, path: &str) {
    open_textures(h, slot);
    h.get_by_role_and_label(Role::Button, path).click();
    settle(h);
}

/// Types `name` in the set's name box, as the user renames a set.
fn type_name(h: &mut H, name: &str) {
    h.get_by_role_and_label(Role::TextInput, sdc_gui::ui::input_name::HINT)
        .focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(egui::Event::Text(name.into()));
    h.run();
    h.key_press(Key::Enter);
    settle(h);
}

#[test]
fn the_match_row_lists_the_active_matches_with_their_names() {
    let d = tempfile::tempdir().unwrap();
    let mut m = lava_with_an_rfaos(d.path());
    m.set_json_value(LAVA, "match2", Some(json!(r"m\lava_n")));
    m.set_json_value(LAVA, "match6", Some(json!(r"m\lava_rfaos")));
    idle(&mut m);
    let mut h = harness(m, LAVA);
    let row = |slot: &str, path: &str| (format!("{slot} match path"), path.to_string());
    assert_eq!(
        boxes(&h),
        [
            row("Diffuse", r"m\lava"),
            row("Normal", r"m\lava_n"),
            row("RFAOS", r"m\lava_rfaos"),
        ],
        "each once in the whole window"
    );
    for slot in ["Diffuse", "Normal", "RFAOS"] {
        for name in [
            format!("Textures for {slot}"),
            format!("Stop matching on {slot}"),
        ] {
            h.get_by_role_and_label(Role::Button, &name);
        }
    }
    assert!(h.query_by_label("Matching").is_none(), "the old group");
    assert!(h.query_by_label_contains("Match on this").is_none());
    instant_tips(&h.ctx);
    h.get_by_label("Match").hover();
    h.run();
    h.run();
    h.get_by_label("The entry applies when any of these matches.");
}

#[test]
fn a_pick_in_the_match_row_never_renames() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_json_value(ROCK, "match2", Some(json!(r"landscape\rock01_n")));
    idle(&mut m);
    known(
        &mut m,
        &[
            ("textures/landscape/rock02", 0),
            ("textures/pbr/landscape/rock02", 0),
            ("textures/landscape/rock02_n", 1),
        ],
    );
    let mut h = harness(m, ROCK);
    let (toml, before) = (documents(&h).0, steps(&h));

    pick_texture(&mut h, "Normal", "textures/landscape/rock02_n");
    assert_eq!(
        setting(&h, ROCK, "match2"),
        Some(json!(r"textures\landscape\rock02_n"))
    );
    assert_eq!(steps(&h), before + 1);
    let exported = |h: &H| {
        let all = json_entries(&h.state().0);
        let (_, e) = all.into_iter().find(|(v, _)| v.id == ROCK).unwrap();
        entry_node(&e).to_value()
    };
    assert_eq!(exported(&h)["match2"], json!(r"landscape\rock02_n.dds"));

    let listed = open_textures(&mut h, "Diffuse");
    assert!(
        listed.contains(&"textures/landscape/rock02".to_string())
            && !listed
                .iter()
                .any(|p| p.contains("pbr") || p.ends_with("_n")),
        "{listed:?}"
    );
    h.key_press(Key::Escape);
    h.run();
    pick_texture(&mut h, "Diffuse", "textures/landscape/rock02");
    assert_eq!(
        setting(&h, ROCK, "match1"),
        Some(json!(r"textures\landscape\rock02"))
    );
    assert_eq!(steps(&h), before + 2);
    pick_texture(&mut h, "Diffuse", "textures/landscape/rock01");
    assert_eq!(setting(&h, ROCK, "match1"), None, "the set's own again");
    assert_eq!(steps(&h), before + 3);

    assert_eq!(documents(&h).0, toml, "[inputs] and the rest of sdc.toml");
    assert_eq!(
        h.state().0.input_name_of(ROCK).as_deref(),
        Some("textures/landscape/rock01")
    );
    h.state_mut().0.undo();
    settle(&mut h);
    assert_eq!(
        setting(&h, ROCK, "match1"),
        Some(json!(r"textures\landscape\rock02")),
        "one pick, one step"
    );
}

const ROCK02: &str = "landscape/rock02";

#[test]
fn typing_a_name_still_renames() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()), ROCK);
    type_name(&mut h, "textures/landscape/rock02");
    let m = &h.state().0;
    assert_eq!(
        m.input_name_of(ROCK02).as_deref(),
        Some("textures/landscape/rock02")
    );
    assert!(views(m).iter().all(|v| v.id != ROCK));
}

#[test]
fn an_unedited_diffuse_match_follows_the_name() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()), ROCK);
    type_name(&mut h, "textures/landscape/rock02");
    show(&mut h, ROCK02);
    assert_eq!(
        path_box(&h, "Diffuse").as_deref(),
        Some(r"landscape\rock02")
    );
    assert_eq!(setting(&h, ROCK02, "match1"), None);
}

#[test]
fn an_edit_in_the_match_row_never_renames() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()), ROCK);
    let toml = documents(&h).0;
    type_path(&mut h, "Diffuse", r"landscape\other.dds");
    assert_eq!(setting(&h, ROCK, "match1"), Some(json!(r"landscape\other")));
    assert_eq!(documents(&h).0, toml, "[inputs] and the rest of sdc.toml");
    assert_eq!(
        h.state().0.input_name_of(ROCK).as_deref(),
        Some("textures/landscape/rock01")
    );
    type_name(&mut h, "textures/landscape/rock02");
    show(&mut h, ROCK02);
    assert_eq!(
        path_box(&h, "Diffuse").as_deref(),
        Some(r"landscape\other"),
        "an edited match keeps its path under the new name"
    );
}

/// `h` with set `id` selected and its mesh on screen.
fn in_3d(mut m: AppModel, id: &str) -> H {
    use sdc_gui::model::set_preview::{SetPreview, DEFAULT_CAP};
    m.settings.set_view_3d = true;
    select(&mut m, id);
    let state = State {
        set3d: SetPreview::new(None, DEFAULT_CAP),
        ..State::default()
    };
    let h = harness_in(m, state);
    assert!(
        h.query_by_label(sdc_gui::model::viewport3d::FRAME_LABEL)
            .or_else(|| h.query_by_label(sdc_gui::ui::set_preview::PREPARING))
            .is_some(),
        "premise: the mesh is on screen"
    );
    assert!(boxes(&h).is_empty(), "premise: no Match row in 3D");
    h
}

/// The accessible name of the focused control.
fn focused(h: &H) -> Option<String> {
    [Role::TextInput, Role::Button]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .map(|n| n.accesskit_node())
        .find(|n| n.is_focused())
        .and_then(|n| n.label())
}

#[test]
fn edit_match_lands_on_the_match_row() {
    const EMPTY: &str = "landscape/a";
    let edit = |h: &mut H, id: &str| {
        let card = |h: &H| {
            h.query_all_by_label(id)
                .map(|n| n.rect())
                .find(|r| in_sets_column(h, *r))
                .expect("the card")
        };
        let at = card(h).center();
        h.hover_at(at);
        h.run();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        h.run();
        h.get_by_label("Edit match…").click();
        for _ in 0..4 {
            h.run();
        }
        assert!(!h.state().0.settings.set_view_3d);
    };
    // With a match: its first path box.
    let d = tempfile::tempdir().unwrap();
    let mut h = in_3d(pbr_opened_plain(d.path()), ROCK);
    edit(&mut h, ROCK);
    assert_eq!(focused(&h).as_deref(), Some("Diffuse match path"));
    // With only a pending Diffuse: that row.
    let d = tempfile::tempdir().unwrap();
    let mut m = with_empty_sets(d.path(), &[EMPTY]);
    m.pending_diffuse.insert(EMPTY.into());
    let mut h = in_3d(m, EMPTY);
    edit(&mut h, EMPTY);
    assert_eq!(focused(&h).as_deref(), Some("Diffuse match path"));
    // Without any: the + that adds one.
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_json_value(ROCK, "match1", Some(json!("")));
    idle(&mut m);
    let mut h = in_3d(m, ROCK);
    edit(&mut h, ROCK);
    assert_eq!(focused(&h).as_deref(), Some(ADD));
    assert_in_centre(&h, ADD);
}

#[test]
fn fix_path_lands_on_the_match_row() {
    let bad = r"..\bad-match";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_json_value(ROCK, "match2", Some(json!(bad)));
    idle(&mut m);
    m.open_problems(None);
    let mut h = in_3d(m, ROCK);
    h.get_by_label("Fix path").scroll_to_me();
    h.run();
    h.get_by_label("Fix path").click();
    for _ in 0..4 {
        h.run();
    }
    assert_eq!(focused(&h).as_deref(), Some("Normal match path"));
    assert_eq!(path_box(&h, "Normal").as_deref(), Some(bad));
}

#[test]
fn the_match_row_is_off_while_a_document_is_read_only() {
    for toml in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        if toml {
            make_unusable(&mut m);
        } else {
            let root = m.root.clone().unwrap();
            std::fs::write(root.join("sdc-project.toml"), "[").unwrap();
            m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(&root));
        }
        let why = m.sets_read_only_reason().expect("read-only");
        let mut h = harness(m, ROCK);
        instant_tips(&h.ctx);
        let said = |h: &H| h.query_all_by_label_contains(&why).count();
        let (docs, before, quiet) = (documents(&h), steps(&h), said(&h));
        for (role, name) in [
            (Role::TextInput, "Diffuse match path"),
            (Role::Button, "Textures for Diffuse"),
            (Role::Button, "Stop matching on Diffuse"),
        ] {
            let at = format!("{name}, sdc.toml: {toml}");
            let n = h.get_by_role_and_label(role, name);
            assert!(n.accesskit_node().is_disabled(), "{at}");
            let pos = n.rect().center();
            h.hover_at(pos);
            h.run();
            h.run();
            assert_eq!(said(&h), quiet + 1, "the reason on hover: {at}");
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            h.event(egui::Event::Text("x".into()));
            h.key_press(Key::Enter);
            h.run();
            assert_eq!(
                (documents(&h), steps(&h)),
                (docs.clone(), before),
                "a click and a key: {at}"
            );
            assert!(
                h.query_by_role_and_label(Role::TextInput, "Filter paths")
                    .is_none(),
                "no list: {at}"
            );
            h.hover_at(egui::pos2(5.0, 5.0));
            h.run();
        }
    }
}

/// Trace-debug #57: Esc leaves a path box without writing what was typed.
#[test]
fn esc_leaves_the_match_unchanged() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()), ROCK);
    let before = steps(&h);
    h.get_by_role_and_label(Role::TextInput, "Diffuse match path")
        .focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(egui::Event::Text(r"landscape\other".into()));
    h.run();
    assert_eq!(path_box(&h, "Diffuse").as_deref(), Some(r"landscape\other"));
    h.key_press(Key::Escape);
    settle(&mut h);
    assert_eq!(setting(&h, ROCK, "match1"), None);
    assert_eq!(steps(&h), before);
    assert_eq!(
        path_box(&h, "Diffuse").as_deref(),
        Some(r"landscape\rock01"),
        "the box reverts"
    );
}

/// `pbr_opened_plain` with `n` matches, slot 1 first, each a path of 200 characters.
fn long_matches(dir: &Path, n: usize) -> AppModel {
    let mut m = pbr_opened_plain(dir);
    for i in 1..=n {
        let path = format!(r"landscape\{}_{i}", "x".repeat(188));
        assert_eq!(path.len(), 200);
        m.set_json_value(ROCK, &format!("match{i}"), Some(json!(path)));
    }
    idle(&mut m);
    m
}

#[test]
fn eight_matches_stay_inside_the_centre() {
    for w in [1100.0, 1280.0, 1600.0] {
        let d = tempfile::tempdir().unwrap();
        let mut m = long_matches(d.path(), 8);
        select(&mut m, ROCK);
        let mut h = harness_as_is(m);
        h.set_size(egui::vec2(w, 1400.0));
        h.run_steps(4);
        let centre = sdc_gui::ui::centre_rect(&h.ctx)
            .unwrap()
            .intersect(h.ctx.content_rect());
        let v = view(&h.state().0, ROCK);
        let slots: Vec<String> = (1..=8).map(|n| v.slot_name(n).to_string()).collect();
        let bar = sdc_gui::look::thin_scroll();
        let edge = centre.right() - bar.bar_width - bar.bar_outer_margin;
        for slot in &slots {
            let rect = |role, name: &str| h.get_by_role_and_label(role, name).rect();
            let path = rect(Role::TextInput, &format!("{slot} match path"));
            let list = rect(Role::Button, &format!("Textures for {slot}"));
            let x = rect(Role::Button, &format!("Stop matching on {slot}"));
            // The slot rows name the slot too: the block's own label is the one just left of its box.
            let name = h
                .query_all_by_label(slot)
                .map(|n| n.rect())
                .filter(|r| r.right() <= path.left() && r.y_range().contains(path.center().y))
                .max_by(|a, b| a.left().total_cmp(&b.left()))
                .unwrap_or_else(|| panic!("{w}: {slot} is not on its block's line"));
            for r in [name, path, list, x] {
                assert!(
                    centre.contains_rect(r) && r.right() <= edge,
                    "{w}, {slot}: {r:?}"
                );
                assert!(
                    (r.center().y - path.center().y).abs() < 2.0,
                    "{w}, {slot}: {r:?}"
                );
            }
            assert!(
                name.right() < path.left() && path.right() < list.left() && list.right() < x.left()
            );
            assert!(
                (119.0..=361.0).contains(&path.width()),
                "{w}, {slot}: {path:?}"
            );
        }
        let mut names: Vec<String> = [Role::TextInput, Role::Button]
            .into_iter()
            .flat_map(|role| h.query_all_by_role(role))
            .filter(|n| centre.contains(n.rect().center()))
            .filter_map(|n| n.accesskit_node().label())
            .filter(|l| {
                slots
                    .iter()
                    .any(|s| l.ends_with(&format!(" {s}")) || l.starts_with(&format!("{s} match")))
            })
            .collect();
        let all = names.len();
        names.sort();
        names.dedup();
        assert_eq!(all, names.len(), "{w}: {names:?}");
        assert!(all >= 24, "{w}: {names:?}");
        for slot in slots.iter().rev() {
            h.get_by_role_and_label(Role::Button, &format!("Stop matching on {slot}"))
                .click();
            settle(&mut h);
            assert_eq!(path_box(&h, slot), None, "{w}: the × of {slot}");
        }
    }
}

/// The id of the selected set.
fn selected(m: &AppModel) -> Option<String> {
    let all = views(m);
    let v = match &m.selection {
        Selection::Set(k) => all.iter().find(|v| v.key == *k),
        Selection::SetId(id) => all.iter().find(|v| v.id == *id),
        _ => None,
    };
    v.map(|v| v.id.clone())
}

#[test]
fn a_diffuse_with_a_suffix_takes_its_settings_along() {
    const SET: &str = "arch/rock";
    const LENT: &str = "arch/leaf";
    for tail in ["_d", "_albedo"] {
        let d = tempfile::tempdir().unwrap();
        let file = format!("rock{tail}.png");
        let mut m = no_albedo_pair_with(
            d.path(),
            &[
                (&file, [120, 90, 60], Subtype::PbrAlbedo),
                ("rock_n.png", [128, 128, 255], Subtype::PbrNormal),
            ],
        );
        m.set_json_value(SET, "roughness_scale", Some(json!(0.5)));
        m.edit_docs("t", None, true, |_, s| s.set_borrow(LENT, 1, Some(SET)));
        idle(&mut m);
        let mut h = harness(m, SET);
        let docs = documents(&h);
        type_name(&mut h, "textures/arch/eave");
        let m = &h.state().0;
        assert_eq!(
            m.read_as_of(&format!("arch/{file}")),
            Some(format!("arch/eave{tail}.png")),
            "the diffuse keeps its suffix"
        );
        let entries = m.sets_doc.as_ref().unwrap().entries();
        let with = |id: &str| entries.iter().find(|e| e.id == id);
        assert_eq!(
            with("arch/eave").and_then(|e| e.settings.get("roughness_scale")),
            Some(&json!(0.5)),
            "{tail}: {entries:?}"
        );
        assert!(with(SET).is_none(), "{tail}: {entries:?}");
        assert_eq!(
            with(LENT)
                .and_then(|e| e.borrow.get(&1))
                .map(String::as_str),
            Some("arch/eave"),
            "{tail}"
        );
        assert_eq!(selected(m).as_deref(), Some("arch/eave"), "{tail}");
        h.state_mut().0.undo();
        settle(&mut h);
        assert_eq!(documents(&h), docs, "{tail}");
        assert_eq!(
            setting(&h, SET, "roughness_scale"),
            Some(json!(0.5)),
            "{tail}"
        );
    }
}

/// `stored_slots` where the user chose slot 4 for each of `ids`.
fn fours(ids: &[&str]) -> Vec<(String, u8)> {
    ids.iter().map(|id| (id.to_string(), 4)).collect()
}

/// The last part of each `match_slots` key (its set id) with its slot.
fn stored_slots(s: &sdc_gui::settings::GuiSettings) -> Vec<(String, u8)> {
    s.match_slots
        .iter()
        .map(|(k, n)| (k.rsplit('|').next().unwrap().to_string(), *n))
        .collect()
}

#[test]
fn the_renamed_set_stays_selected_with_its_menu() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    let saved = tempfile::tempdir().unwrap();
    let gui_toml = saved.path().join("gui.toml");
    m.settings_path = Some(gui_toml.clone());
    let mut h = harness(m, ROCK);
    h.get_by_value("Match 2").click();
    h.run();
    h.get_by_label("Match 4 · Height").click();
    h.run();
    let holds = |h: &H, id: &str, saved: &[&str]| {
        let m = &h.state().0;
        assert_eq!(selected(m).as_deref(), Some(id));
        h.get_by_value("Match 4");
        assert_eq!(m.match_menu.keys().collect::<Vec<_>>(), [id]);
        let stored = sdc_gui::settings::GuiSettings::load(&gui_toml).0;
        for s in [&m.settings, &stored] {
            assert_eq!(stored_slots(s), fours(saved));
        }
    };
    holds(&h, ROCK, &[ROCK]);
    type_name(&mut h, "textures/landscape/rock02");
    holds(&h, ROCK02, &[ROCK, ROCK02]);
    h.state_mut().0.undo();
    settle(&mut h);
    holds(&h, ROCK, &[ROCK, ROCK02]);
    h.state_mut().0.redo();
    settle(&mut h);
    holds(&h, ROCK02, &[ROCK, ROCK02]);
}

#[test]
fn a_renamed_set_keeps_its_default_slot_unsaved() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_json_value(ROCK, "match2", Some(json!("")));
    idle(&mut m);
    m.match_menu.insert(ROCK.into(), 2);
    let mut h = harness(m, ROCK);
    type_path(&mut h, "Normal", r"landscape\rock01_n");
    let holds = |h: &H, id: &str| {
        assert_eq!(selected(&h.state().0).as_deref(), Some(id));
        assert_eq!(
            setting(h, id, "match2"),
            Some(json!(r"landscape\rock01_n")),
            "premise: the lowest unused match is 3"
        );
        h.get_by_value("Match 2");
        assert!(h.state().0.settings.match_slots.is_empty());
    };
    holds(&h, ROCK);
    type_name(&mut h, "textures/landscape/rock02");
    holds(&h, ROCK02);
    h.state_mut().0.undo();
    settle(&mut h);
    holds(&h, ROCK);
    h.state_mut().0.redo();
    settle(&mut h);
    holds(&h, ROCK02);
}

#[test]
fn a_set_renamed_by_hand_stays_selected() {
    const HAND: &str = "landscape/cliffs";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.rename_set(ROCK, HAND).unwrap();
    idle(&mut m);
    let mut h = harness(m, HAND);
    let holds = |h: &H, name: &str| {
        let m = &h.state().0;
        assert_eq!(selected(m).as_deref(), Some(HAND));
        assert_eq!(m.input_name_of(HAND).as_deref(), Some(name));
        assert_eq!(m.match_menu.get(HAND), Some(&2));
    };
    holds(&h, "textures/landscape/rock01");
    type_name(&mut h, "textures/landscape/rock02");
    holds(&h, "textures/landscape/rock02");
    h.state_mut().0.undo();
    settle(&mut h);
    holds(&h, "textures/landscape/rock01");
    h.state_mut().0.redo();
    settle(&mut h);
    holds(&h, "textures/landscape/rock02");
}

/// A pending Diffuse row follows its set, and a selection of several sets keeps the renamed one.
#[test]
fn a_rename_takes_the_pending_match_and_the_multi_selection_along() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_json_value(ROCK, "roughness_scale", Some(json!(0.5)));
    idle(&mut m);
    m.pending_diffuse.insert(ROCK.into());
    let mut h = harness(m, ROCK);
    type_name(&mut h, "textures/landscape/rock02");
    let m = &mut h.state_mut().0;
    assert_eq!(m.pending_diffuse.iter().collect::<Vec<_>>(), [ROCK02]);
    m.click_set(SetTarget::view(&view(m, "landscape/leaf")), true, false);
    assert_eq!(m.selected_set_ids().len(), 2, "premise");
    m.undo();
    idle(m);
    assert_eq!(m.pending_diffuse.iter().collect::<Vec<_>>(), [ROCK]);
    let mut ids = m.selected_set_ids();
    ids.sort();
    assert_eq!(ids, ["landscape/leaf", ROCK]);
}

/// Enters `name` in the name box with every plan result held back.
fn type_name_held(h: &mut H, name: &str) {
    h.state_mut().0.hold_plan_results = true;
    enter_name(h, name);
    let m = &h.state().0;
    assert!(m.busy(), "premise: the plan is out");
    assert!(views(m).iter().any(|v| v.id == ROCK), "premise: not landed");
}

fn enter_name(h: &mut H, name: &str) {
    h.get_by_role_and_label(Role::TextInput, sdc_gui::ui::input_name::HINT)
        .focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(egui::Event::Text(name.into()));
    h.run();
    h.key_press(Key::Enter);
    h.step();
}

fn release(h: &mut H) {
    let m = &mut h.state_mut().0;
    m.hold_plan_results = false;
    m.take_held();
    m.replan();
    settle(h);
}

#[test]
fn a_selection_made_meanwhile_wins() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()), ROCK);
    type_name_held(&mut h, "textures/landscape/rock02");
    select(&mut h.state_mut().0, "landscape/leaf");
    release(&mut h);
    let m = &h.state().0;
    assert_eq!(selected(m).as_deref(), Some("landscape/leaf"));
    assert!(m.match_menu.contains_key(ROCK02), "the menu still moves");
}

/// Undo before the rename's plan lands: the plan that lands has the old id again.
#[test]
fn an_undo_before_the_plan_lands_keeps_the_selection_and_the_menu() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()), ROCK);
    type_name_held(&mut h, "textures/landscape/rock02");
    h.state_mut().0.undo();
    release(&mut h);
    let m = &mut h.state_mut().0;
    assert_eq!(selected(m).as_deref(), Some(ROCK));
    assert_eq!(m.match_menu.keys().collect::<Vec<_>>(), [ROCK]);
    m.redo();
    settle(&mut h);
    let m = &h.state().0;
    assert_eq!(selected(m).as_deref(), Some(ROCK02));
    assert_eq!(m.match_menu.keys().collect::<Vec<_>>(), [ROCK02]);
}

/// The fast re-plan of an edit before the rename still has the old id, so it moves nothing; the full plan does.
#[test]
fn a_fast_re_plan_leaves_the_move_to_the_full_plan() {
    const LEAF_FILE: &str = "landscape/leaf.png";
    use sdc_gui::worker::WorkerMsg;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_json_value(ROCK, "roughness_scale", Some(json!(0.5)));
    idle(&mut m);
    let mut h = harness(m, ROCK);
    let width = |m: &AppModel| {
        let job = m.item(LEAF_FILE).unwrap().job.clone().unwrap();
        job.profile.mips.kaiser_width
    };
    let m = &mut h.state_mut().0;
    assert_ne!(width(m), 6, "premise");
    m.hold_plan_results = true;
    m.set_field(LEAF_FILE, "mips.kaiser_width", json!(6));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let partial = loop {
        assert!(std::time::Instant::now() < end, "no partial plan");
        m.poll();
        let held = m.take_held();
        if let Some(x) = held
            .into_iter()
            .find(|x| matches!(x, WorkerMsg::Partial { result: Ok(_), .. }))
        {
            break x;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    // The name box would wait for the full plan; Rename inputs doesn't.
    let m = &mut h.state_mut().0;
    let own = view(m, ROCK).members;
    let own = own.iter().filter(|k| k.ends_with(".png"));
    let names: Vec<_> = own
        .map(|k| (k.clone(), k.replace("rock01", "rock02")))
        .collect();
    let names: Vec<_> = (names.iter())
        .map(|(k, n)| (k.as_str(), n.as_str()))
        .collect();
    assert!(rename_inputs(m, &names), "premise");
    h.step();
    let m = &mut h.state_mut().0;
    assert!(m.busy(), "premise: the plan is out");
    assert_eq!(view(m, ROCK).id, ROCK, "premise: not landed");
    m.handle_held(partial);
    assert_eq!(width(m), 6, "the fast plan is on screen");
    assert_eq!(selected(m).as_deref(), Some(ROCK));
    let shown = view(m, ROCK).settings;
    assert_eq!(shown.get("roughness_scale"), Some(&json!(0.5)));
    assert!(m.match_menu.contains_key(ROCK));
    release(&mut h);
    let m = &h.state().0;
    assert_eq!(selected(m).as_deref(), Some(ROCK02));
    assert_eq!(m.match_menu.keys().collect::<Vec<_>>(), [ROCK02]);
}

/// The card's Rename on a created set with no files: its id changes with the edit, not with a plan.
#[test]
fn a_card_rename_takes_a_set_without_files_along() {
    const A: &str = "landscape/a";
    const B: &str = "landscape/B";
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(with_empty_sets(d.path(), &[A]), A);
    pick(&mut h, "1 · Diffuse");
    let holds = |h: &H, id: &str| {
        let m = &h.state().0;
        assert_eq!(selected(m).as_deref(), Some(id));
        assert_eq!(path_box(h, "Diffuse").as_deref(), Some(""), "{id}");
        assert_eq!(m.pending_diffuse.iter().collect::<Vec<_>>(), [id]);
        let slot = m.match_menu.get(id).copied();
        assert_eq!(slot.unwrap_or_else(|| m.match_slot_start(&view(m, id))), 1);
    };
    holds(&h, A);
    h.state_mut().0.rename_set(A, B).unwrap();
    h.step();
    holds(&h, B);
    settle(&mut h);
    holds(&h, B);
    h.state_mut().0.undo();
    settle(&mut h);
    holds(&h, A);
    h.state_mut().0.redo();
    settle(&mut h);
    holds(&h, B);
}

#[test]
fn a_card_rename_takes_a_set_of_files_along() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()), ROCK);
    pick(&mut h, "4 · Height");
    let holds = |h: &H, id: &str, saved: &[&str]| {
        let m = &h.state().0;
        assert_eq!(selected(m).as_deref(), Some(id));
        h.get_by_value("Match 4");
        assert_eq!(m.match_menu.keys().collect::<Vec<_>>(), [id]);
        assert_eq!(stored_slots(&m.settings), fours(saved));
    };
    holds(&h, ROCK, &[ROCK]);
    h.state_mut()
        .0
        .rename_set(ROCK, "landscape/Cliffs")
        .unwrap();
    settle(&mut h);
    holds(&h, "landscape/cliffs", &["landscape/cliffs", ROCK]);
    h.state_mut().0.undo();
    settle(&mut h);
    holds(&h, ROCK, &["landscape/cliffs", ROCK]);
    h.state_mut().0.redo();
    settle(&mut h);
    holds(&h, "landscape/cliffs", &["landscape/cliffs", ROCK]);
}

/// Clearing the alias a rename wrote gives the set its first id back: a rename too.
#[test]
fn clearing_the_alias_takes_the_set_along() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()), ROCK);
    pick(&mut h, "4 · Height");
    type_name(&mut h, "textures/landscape/rock02");
    let m = &mut h.state_mut().0;
    let keys = view(m, ROCK02).members;
    assert!(m.clear_input_alias(&keys));
    settle(&mut h);
    let m = &h.state().0;
    assert_eq!(selected(m).as_deref(), Some(ROCK));
    assert_eq!(m.match_menu.keys().collect::<Vec<_>>(), [ROCK]);
    assert_eq!(stored_slots(&m.settings), fours(&[ROCK, ROCK02]));
}

/// While a rename waits for its plan the editor shows the set under its old id, with what the entry holds, and is off
/// with the reason.
#[test]
fn the_editor_waits_while_a_rename_plans() {
    const WAIT: &str = "Tessalith is still renaming this set. One moment.";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_json_value(ROCK, "match2", Some(json!(r"landscape\rock01_n")));
    idle(&mut m);
    let mut h = harness(m, ROCK);
    instant_tips(&h.ctx);
    let controls = [
        (Role::TextInput, "Diffuse match path"),
        (Role::Button, "Textures for Normal"),
        (Role::Button, "Stop matching on Normal"),
        (Role::Button, ADD),
        (Role::TextInput, sdc_gui::ui::input_name::HINT),
        (Role::Button, "Slot commands…"),
    ];
    type_name_held(&mut h, "textures/landscape/rock02");
    h.run_steps(4);
    assert_eq!(
        path_box(&h, "Normal").as_deref(),
        Some(r"landscape\rock01_n"),
        "the entry's match, before the plan lands"
    );
    let quiet = h.query_all_by_label_contains(WAIT).count();
    for (role, name) in controls {
        let n = h.get_by_role_and_label(role, name);
        assert!(n.accesskit_node().is_disabled(), "{name}");
        let at = n.rect().center();
        h.hover_at(at);
        h.run_steps(4);
        assert_eq!(
            h.query_all_by_label_contains(WAIT).count(),
            quiet + 1,
            "{name}: the reason on hover"
        );
        h.hover_at(egui::pos2(5.0, 5.0));
        h.run_steps(2);
    }
    release(&mut h);
    for (role, name) in controls {
        let n = h.get_by_role_and_label(role, name);
        assert!(!n.accesskit_node().is_disabled(), "{name}");
    }
}

/// The **All slots** tick is a set's own: a rename and its Undo leave none behind for the id's next set, and another
/// set keeps its tick.
#[test]
fn a_rename_ends_the_all_slots_tick() {
    use egui::accesskit::Toggled;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_shader("landscape/leaf", Some(engine::shader::Shader::Pbr.into()));
    m.set_field("landscape/leaf.png", "subtype", json!("pbr_albedo"));
    idle(&mut m);
    let mut h = harness(m, ROCK);
    let tick = |h: &mut H, id: &str, click: bool| {
        show(h, id);
        h.get_by_role_and_label(Role::Button, sdc_gui::ui::input_name::DROPDOWN)
            .click();
        h.run();
        let all = sdc_gui::ui::input_name::ALL_SLOTS;
        let was = h.get_by_label(all).accesskit_node().toggled();
        if click {
            h.get_by_label(all).click();
            h.run();
        }
        h.key_press(Key::Escape);
        h.run();
        was
    };
    tick(&mut h, ROCK, true);
    tick(&mut h, "landscape/leaf", true);
    show(&mut h, ROCK);
    type_name(&mut h, "textures/landscape/rock02");
    assert_eq!(tick(&mut h, ROCK02, false), Some(Toggled::False));
    h.state_mut().0.undo();
    settle(&mut h);
    assert_eq!(tick(&mut h, ROCK, false), Some(Toggled::False), "Undo");
    assert_eq!(
        tick(&mut h, "landscape/leaf", false),
        Some(Toggled::True),
        "another set"
    );
}

/// **Slot commands…** open on a set goes when the set's id does.
#[test]
fn an_open_window_that_holds_a_set_id_goes_with_the_id() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.rename_set(ROCK, "landscape/cliffs").unwrap();
    idle(&mut m);
    let mut h = harness(m, "landscape/cliffs");
    h.get_by_label("Slot commands…").click();
    h.run();
    assert!(h.state().1.slot_cmds.open.is_some(), "premise");
    h.state_mut().1.drops.pending = Some(sdc_gui::ui::sets_column::Pending::Rename {
        id: "landscape/cliffs".into(),
        text: "x".into(),
        error: None,
    });
    h.state_mut().0.undo();
    settle(&mut h);
    assert_eq!(h.state().1.slot_cmds.open, None);
    assert_eq!(h.state().1.drops.pending, None);
}

/// A press and release on another set's Fix path in one frame (a touchpad tap) commits the path being typed first.
#[test]
fn a_tap_on_fix_path_commits_the_typed_path_first() {
    const LEAF: &str = "landscape/leaf";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_shader(LEAF, Some(engine::shader::Shader::Pbr.into()));
    m.set_json_value(LEAF, "match2", Some(json!(r"..\bad-match")));
    idle(&mut m);
    m.open_problems(None);
    let mut h = harness(m, ROCK);
    h.get_by_label("Fix path").scroll_to_me();
    h.run();
    draft_path(&mut h, "Diffuse", r"landscape\typed");
    let pos = h.get_by_label("Fix path").rect().center();
    h.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.step();
    settle(&mut h);
    assert_eq!(setting(&h, ROCK, "match1"), Some(json!(r"landscape\typed")));
    assert_eq!(setting(&h, LEAF, "match1"), None);
    assert_eq!(selected(&h.state().0).as_deref(), Some(LEAF));
    assert_eq!(focused(&h).as_deref(), Some("Normal match path"));
}

/// A path that was typed and never committed ends with its box: the box starts from what is stored.
#[test]
fn a_draft_ends_with_its_box_its_path_and_its_project() {
    const STORED: &str = r"landscape\stored";
    const DRAFT: &str = r"landscape\draft";
    // The box leaves the screen without a focus loss.
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened_plain(d.path()), ROCK);
    let leaves_unchanged = |h: &mut H, path: &str| {
        assert_eq!(path_box(h, "Diffuse").as_deref(), Some(path));
        let docs = documents(h);
        h.get_by_role_and_label(Role::TextInput, "Diffuse match path")
            .focus();
        h.run();
        h.key_press(Key::Enter);
        settle(h);
        assert_eq!(documents(h), docs);
    };
    draft_path(&mut h, "Diffuse", DRAFT);
    show(&mut h, "landscape/leaf");
    show(&mut h, ROCK);
    leaves_unchanged(&mut h, r"landscape\rock01");
    // The stored path changes under the box.
    draft_path(&mut h, "Diffuse", DRAFT);
    let m = &mut h.state_mut().0;
    m.set_json_value(ROCK, "match1", Some(json!(STORED)));
    settle(&mut h);
    leaves_unchanged(&mut h, STORED);
    // Another project opens on a set of the same id and the same path, between two frames.
    let d2 = tempfile::tempdir().unwrap();
    let mut other = pbr_opened_plain(d2.path());
    other.set_json_value(ROCK, "match1", Some(json!(STORED)));
    idle(&mut other);
    other.save().unwrap();
    draft_path(&mut h, "Diffuse", DRAFT);
    let m = &mut h.state_mut().0;
    m.open_folder(other.root.clone().unwrap());
    idle(m);
    select(m, ROCK);
    h.run();
    leaves_unchanged(&mut h, STORED);
}

/// The set's own diffuse, picked on a set with no `[[sets]]` entry: nothing to remove, so no entry either.
#[test]
fn picking_the_derived_diffuse_writes_no_entry() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    known(&mut m, &[("textures/landscape/rock01", 0)]);
    m.set_field("landscape/leaf.png", "mips.levels", json!(4));
    idle(&mut m);
    m.undo();
    idle(&mut m);
    m.save().unwrap();
    assert!(m.sets_doc.as_ref().unwrap().entries().is_empty(), "premise");
    let mut h = harness(m, ROCK);
    let (docs, before) = (documents(&h), steps(&h));
    pick_texture(&mut h, "Diffuse", "textures/landscape/rock01");
    assert_eq!((documents(&h), steps(&h)), (docs, before));
    let m = &h.state().0;
    assert!(m.can_redo(), "Redo is kept");
    assert!(!m.sets_doc.as_ref().unwrap().is_dirty());
}

#[test]
fn the_hover_shows_the_whole_typed_path() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_json_value(ROCK, "match3", Some(json!("")));
    idle(&mut m);
    let mut h = harness(m, ROCK);
    instant_tips(&h.ctx);
    for (slot, stored) in [("Diffuse", r"landscape\rock01"), ("Emissive", "")] {
        let long = format!(r"landscape\{}", "y".repeat(190));
        draft_path(&mut h, slot, &long);
        let name = format!("{slot} match path");
        let pos = h
            .get_by_role_and_label(Role::TextInput, &name)
            .rect()
            .center();
        h.hover_at(pos);
        h.run();
        h.run();
        assert!(h.query_by_label(&long).is_some(), "{slot}");
        assert!(
            stored.is_empty() || h.query_by_label(stored).is_none(),
            "{slot}: the old path"
        );
        h.key_press(Key::Escape);
        h.hover_at(egui::pos2(5.0, 5.0));
        h.run();
    }
}

/// `path_contains` alone still matches; with neither, the row says that nothing does.
#[test]
fn a_path_filter_counts_as_a_match() {
    use sdc_gui::pgp::prefix::NO_MATCH;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.set_json_value(ROCK, "match1", Some(json!("")));
    idle(&mut m);
    let mut h = harness(m, ROCK);
    assert!(h.query_by_label(NO_MATCH).is_some());
    let m = &mut h.state_mut().0;
    m.set_json_value(ROCK, "path_contains", Some(json!("landscape")));
    settle(&mut h);
    assert!(h.query_by_label(NO_MATCH).is_none());
}

/// `no_albedo_pair` with a PBR set of `diffuse` and `rock_n.png`, which has a setting of its own.
fn with_rock(dir: &Path, diffuse: &str, extra: &[(&str, [u8; 3], Subtype)]) -> AppModel {
    let mut files = vec![
        (diffuse, [120, 90, 60], Subtype::PbrAlbedo),
        ("rock_n.png", [128, 128, 255], Subtype::PbrNormal),
    ];
    files.extend(extra);
    let mut m = no_albedo_pair_with(dir, &files);
    m.set_json_value(ARCH, "roughness_scale", Some(json!(0.5)));
    idle(&mut m);
    m
}

const ARCH: &str = "arch/rock";
const EAVE: &str = "arch/eave";

/// Puts the Match menu of set `id` on slot `n`, by its entry.
fn menu_to(h: &mut H, id: &str, n: u8) {
    let now = h.state().0.match_menu[id];
    if now == n {
        return;
    }
    h.get_by_value(&format!("Match {now}")).click();
    h.run();
    let entry = format!("Match {n} · {}", view(&h.state().0, id).slot_name(n));
    h.get_by_label(&entry).click();
    h.run();
    h.get_by_value(&format!("Match {n}"));
}

fn list_open(h: &H) -> bool {
    h.query_by_label_contains("Textures used in").is_some()
}

/// Opens the ▾ beside the Match menu and clicks `path` in it.
fn pick_listed(h: &mut H, path: &str) {
    open_list(h);
    h.get_by_role_and_label(Role::Button, path).click();
    settle(h);
}

/// Opens the ▾ beside the Match menu.
fn open_list(h: &mut H) {
    h.get_by_role_and_label(Role::Button, sdc_gui::ui::input_name::DROPDOWN)
        .click();
    h.run();
    assert!(list_open(h), "premise: the list");
}

fn entry(m: &AppModel, id: &str) -> Option<sdc_gui::sets_doc::SetEntry> {
    let entries = m.sets_doc.as_ref().unwrap().entries();
    entries.iter().find(|e| e.id == id).cloned()
}

#[test]
fn a_normal_pick_sets_the_match_and_the_name_in_one_step() {
    for tail in ["", "_d"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = with_rock(d.path(), &format!("rock{tail}.png"), &[]);
        known(&mut m, &[("textures/arch/eave_n", 1)]);
        let mut h = harness(m, ARCH);
        h.get_by_value("Match 2");
        let (docs, before) = (documents(&h), steps(&h));
        assert!(before > 0, "premise: a step the pick must not touch");
        pick_listed(&mut h, "textures/arch/eave_n");
        assert!(!list_open(&h), "{tail}: the pick closes the list");
        let named = |h: &H| {
            let m = &h.state().0;
            assert_eq!(
                m.read_as_of(&format!("arch/rock{tail}.png")),
                Some(format!("arch/eave{tail}.png"))
            );
            assert_eq!(
                m.read_as_of("arch/rock_n.png").as_deref(),
                Some("arch/eave_n.png")
            );
            let e = entry(m, EAVE).unwrap_or_else(|| panic!("{tail}: no entry under the new id"));
            assert_eq!(e.settings.get("roughness_scale"), Some(&json!(0.5)));
            assert_eq!(
                e.settings.get("match2"),
                Some(&json!(r"textures\arch\eave_n"))
            );
            assert!(entry(m, ARCH).is_none(), "{tail}");
            let all = json_entries(m);
            let (_, json) = all.into_iter().find(|(v, _)| v.id == EAVE).unwrap();
            assert_eq!(
                entry_node(&json).to_value()["match2"],
                json!(r"arch\eave_n.dds")
            );
            assert_eq!(selected(m).as_deref(), Some(EAVE), "{tail}");
            h.get_by_value("Match 2");
        };
        named(&h);
        assert_eq!(steps(&h), before + 1, "{tail}: one step");
        assert_eq!(
            h.state().0.history.undo.last().unwrap().label,
            "Match 2 of arch/rock"
        );
        h.state_mut().0.undo();
        settle(&mut h);
        assert_eq!(documents(&h), docs, "{tail}: one Undo");
        assert_eq!(selected(&h.state().0).as_deref(), Some(ARCH), "{tail}");
        h.get_by_value("Match 2");
        h.state_mut().0.redo();
        settle(&mut h);
        named(&h);
    }
}

/// The reasons the list gives, none of which may show after a pick that sets the match.
const REASONS: [&str; 4] = [
    "nothing is left of the name",
    "the set already has this name",
    "a cubemap doesn't name a set",
    "its name doesn't end in",
];

/// Picks that set the match alone: the slot, the path, what is stored, and what the list says before.
const MATCH_ONLY: [(u8, &str, &str, &str); 6] = [
    (
        5,
        "textures/arch/eave_e",
        r"textures\arch\eave_e",
        "Sets only Match 5: a cubemap doesn't name a set.",
    ),
    (
        2,
        "textures/arch/eave",
        r"textures\arch\eave",
        "Sets only Match 2: its name doesn't end in _msn or _n.",
    ),
    (
        2,
        "textures/arch/eave_g",
        r"textures\arch\eave_g",
        "Sets only Match 2: its name doesn't end in _msn or _n.",
    ),
    (
        2,
        "textures/arch/_n",
        r"textures\arch\_n",
        "Sets only Match 2: nothing is left of the name without _n.",
    ),
    (
        2,
        "textures/arch/rock_n",
        r"textures\arch\rock_n",
        r"Sets Match 2. This set is already named arch\rock.",
    ),
    (
        3,
        "textures/arch/ROCK_G",
        r"textures\arch\ROCK_G",
        r"Sets Match 3. This set is already named arch\rock.",
    ),
];

#[test]
fn a_pick_that_cant_name_the_set_sets_only_the_match() {
    for (n, path, stored, _) in MATCH_ONLY {
        let d = tempfile::tempdir().unwrap();
        let mut m = with_rock(d.path(), "rock.png", &[]);
        known(&mut m, &[(path, u16::from(n) - 1)]);
        let mut h = harness(m, ARCH);
        menu_to(&mut h, ARCH, n);
        let (toml, before) = (documents(&h).0, steps(&h));
        pick_listed(&mut h, path);
        assert!(!list_open(&h), "{path}: the pick closes the list");
        assert_eq!(
            setting(&h, ARCH, &format!("match{n}")),
            Some(json!(stored)),
            "{path}"
        );
        assert_eq!(documents(&h).0, toml, "{path}: [inputs]");
        assert_eq!(steps(&h), before + 1, "{path}");
        h.get_by_role_and_label(Role::Button, sdc_gui::ui::input_name::DROPDOWN)
            .click();
        h.run();
        assert!(list_open(&h), "{path}: premise");
        for why in REASONS {
            assert!(h.query_by_label_contains(why).is_none(), "{path}: {why}");
        }
    }
}

/// The reasons of `refusals` that the set's own files give, which the list says before the click. Any other set or output
/// in the way is found by the click.
const FORETOLD: [&str; 4] = [
    "arch/rock.png: arch/wall.png already has this name",
    "pick a path under textures/arch/: the project folder is read from there",
    "arch/rock_n.png: skipped (locked)",
    "arch/brick.png: arch/wall.png already writes arch/eave.dds",
];

/// A project, the set that picks, the slot, the path, and the reason.
type Refusal = (
    fn(&Path) -> AppModel,
    &'static str,
    u8,
    &'static str,
    &'static str,
);

const EAVE_N: &str = "textures/arch/eave_n";

/// `with_rock` where another set writes to the whole path `to` in the PGPatcher `rename` of `arch/wall`.
fn wall_writes(dir: &Path, to: &str, extra: &[(&str, [u8; 3], Subtype)]) -> AppModel {
    let mut m = with_rock(dir, "rock.png", extra);
    m.set_json_value("arch/wall", "rename", Some(json!(to)));
    idle(&mut m);
    m
}

/// `with_rock` where only an emissive map stands under `arch/eave`, without an entry.
fn beside_a_glow_map(dir: &Path) -> AppModel {
    let extra = [("eave_g.png", [200, 90, 20], Subtype::PbrEmissive)];
    let mut m = with_rock(dir, "rock.png", &extra);
    m.edit_docs("t", None, true, |_, s| s.delete_set(EAVE, &[]));
    idle(&mut m);
    assert!(entry(&m, EAVE).is_none(), "premise");
    assert_eq!(view(&m, EAVE).members, ["arch/eave_g.png"], "premise");
    m
}

/// `with_rock` with settings for `arch/eave`, which no file makes.
fn beside_settings_for_eave(dir: &Path) -> AppModel {
    let mut m = with_rock(dir, "rock.png", &[]);
    m.edit_docs("t", None, true, |_, s| {
        s.set_value(EAVE, "roughness_scale", Some(json!(0.7)));
    });
    idle(&mut m);
    assert!(entry(&m, EAVE).is_some(), "premise");
    m
}

/// `arch/wall` stands under the hand name `arch/eave`, and `arch/rock.png` is in a set the user made.
fn a_made_set_beside_a_hand_named_one(dir: &Path) -> AppModel {
    let mut m = with_rock(dir, "rock.png", &[]);
    m.rename_set("arch/wall", EAVE).unwrap();
    idle(&mut m);
    make_a_set(&mut m);
    m
}

/// Moves `arch/rock.png` into a set of its own, `MADE`.
fn make_a_set(m: &mut AppModel) {
    let id = m.drop_new_set("arch/rock.png").unwrap();
    if id != MADE {
        m.rename_set(&id, MADE).unwrap();
    }
    idle(m);
    let v = view(m, MADE);
    assert!(v.created && v.pbr, "premise: {v:?}");
    assert_eq!(v.members, ["arch/rock.png"], "premise");
}

const MADE: &str = "arch/made";

/// An undecided texture alone in its set has no card.
fn beside_a_set_without_a_card(dir: &Path) -> AppModel {
    let at = dir.join("textures/arch");
    std::fs::create_dir_all(&at).unwrap();
    flat_png(&at, "iron_ore.png", [90, 60, 40]);
    let m = with_rock(dir, "rock_d.png", &[]);
    let id = "arch/iron_ore";
    assert!(views(&m).iter().all(|v| v.id != id), "premise");
    assert!(m.sets.iter().any(|s| s.key.ends_with(id)), "premise");
    m
}

/// `arch/rock` borrows the normal of `arch/leaf`, which writes it as the first of the two, and `arch/tile` writes its own
/// to a record's `textures/pbr/arch/ash_n.dds`.
fn a_borrowed_normal(dir: &Path) -> AppModel {
    let files = [
        ("rock.png", [120, 90, 60], Subtype::PbrAlbedo),
        ("leaf.png", [60, 120, 60], Subtype::PbrAlbedo),
        ("tile_n.png", [128, 128, 255], Subtype::PbrNormal),
    ];
    let mut m = no_albedo_pair_with(dir, &files);
    assert_eq!(
        m.drop_choice("arch/leaf_n.png", ARCH, DropChoice::Share),
        DropOutcome::Joined
    );
    let slots = [(2, "textures/pbr/arch/ash_n.dds".to_string())].into();
    let tile = TxstMap {
        plugin: "a.esp".into(),
        formid: "000800".into(),
        edid: "Tile".into(),
        slots,
        base: None,
    };
    m.map_record("arch/tile", tile).unwrap();
    idle(&mut m);
    let owns = |id: &str| view(&m, id).owns.contains(&SlotKind::Normal);
    assert!(owns("arch/leaf") && !owns(ARCH), "premise");
    let clashes = sdc_gui::model::pbr_export::path_collisions(&m);
    assert!(clashes.is_empty(), "premise: {clashes:?}");
    m
}

/// `arch/leaf` borrows the diffuse of `arch/rock`, through `arch/mid` with `through`, and `arch/tile` writes its own normal
/// to a record's `textures/pbr/arch/ash_n.dds`: where the leaf's goes once the rock is named `ash`.
fn a_borrowed_diffuse(dir: &Path, through: bool) -> AppModel {
    let files = [
        ("rock.png", [120, 90, 60], Subtype::PbrAlbedo),
        ("tile_n.png", [128, 128, 255], Subtype::PbrNormal),
    ];
    let mut m = no_albedo_pair_with(dir, &files);
    m.edit_docs("t", None, true, |_, s| {
        if through {
            s.create_set("arch/mid");
            s.set_borrow("arch/mid", 1, Some(ARCH));
        }
        let lender = if through { "arch/mid" } else { ARCH };
        s.set_borrow("arch/leaf", 1, Some(lender));
    });
    let tile = TxstMap {
        plugin: "a.esp".into(),
        formid: "000800".into(),
        edid: "Tile".into(),
        slots: [(2, "textures/pbr/arch/ash_n.dds".to_string())].into(),
        base: None,
    };
    m.map_record("arch/tile", tile).unwrap();
    idle(&mut m);
    let (rock, leaf) = (view(&m, ARCH), view(&m, "arch/leaf"));
    assert_eq!(leaf.prefix, rock.prefix, "premise");
    let normal = leaf.slots.get(&SlotKind::Normal);
    assert!(matches!(normal, Some(SlotFill::Own { .. })), "premise");
    let clashes = sdc_gui::model::pbr_export::path_collisions(&m);
    assert!(clashes.is_empty(), "premise: {clashes:?}");
    m
}

fn refusals() -> [Refusal; 22] {
    const OTHER_SET: &str = "arch/eave is another set already";
    const SETTINGS: &str = "arch/eave already has settings of its own";
    [
        (
            |d| with_rock(d, "rock.png", &[]),
            ARCH,
            2,
            "textures/arch/wall_n",
            "arch/rock.png: arch/wall.png already has this name",
        ),
        (
            |d| no_albedo_pair_at(d, "arch", &[]),
            "wall",
            2,
            "textures/landscape/eave_n",
            "pick a path under textures/arch/: the project folder is read from there",
        ),
        (
            |d| {
                let mut m = with_rock(d, "rock.png", &[]);
                m.set_slot_lock(ARCH, 2, true).unwrap();
                idle(&mut m);
                m
            },
            ARCH,
            2,
            EAVE_N,
            "arch/rock_n.png: skipped (locked)",
        ),
        (beside_a_glow_map, ARCH, 2, EAVE_N, OTHER_SET),
        (
            |d| {
                let mut m = beside_a_glow_map(d);
                m.rename_set(EAVE, "arch/lamp").unwrap();
                idle(&mut m);
                m
            },
            ARCH,
            2,
            EAVE_N,
            "arch/lamp is another set already",
        ),
        (beside_settings_for_eave, ARCH, 2, EAVE_N, SETTINGS),
        (
            |d| {
                let mut m = beside_settings_for_eave(d);
                m.rename_set(ARCH, "arch/cliffs").unwrap();
                idle(&mut m);
                m
            },
            "arch/cliffs",
            2,
            EAVE_N,
            SETTINGS,
        ),
        (
            |d| {
                let mut m = beside_settings_for_eave(d);
                m.edit_docs("t", None, true, |_, s| s.rename_set(EAVE, "arch/lamp"));
                idle(&mut m);
                m
            },
            ARCH,
            2,
            EAVE_N,
            SETTINGS,
        ),
        (
            |d| wall_writes(d, r"textures\pbr\arch\eave", &[]),
            ARCH,
            2,
            EAVE_N,
            "arch/wall already writes textures/pbr/arch/eave.dds",
        ),
        (
            |d| {
                let mut m = with_rock(d, "rock.png", &[]);
                let at = "textures/pbr/arch/eave_n.dds";
                m.map_record(
                    "arch/leaf",
                    TxstMap {
                        plugin: "a.esp".into(),
                        formid: "000800".into(),
                        edid: "Leaf".into(),
                        slots: [(2, at.to_string())].into(),
                        base: None,
                    },
                )
                .unwrap();
                idle(&mut m);
                m
            },
            ARCH,
            3,
            "textures/arch/eave_g",
            "arch/leaf already writes textures/pbr/arch/eave_n.dds",
        ),
        (
            // A vanilla set: its files go where their names say.
            |d| {
                let brick = [
                    ("brick.png", [120, 90, 60], Subtype::Diffuse),
                    ("brick_rmaos.png", [90, 20, 255], Subtype::Rmaos),
                ];
                let mut m = wall_writes(d, r"textures\arch\eave", &brick);
                // The fixture's PBR pick made it a PBR one.
                m.decide(
                    "arch/brick.png",
                    sdc_gui::model::Answer::Subtype(Subtype::Diffuse),
                );
                idle(&mut m);
                let v = view(&m, "arch/brick");
                assert!(v.json && !v.pbr, "premise: {v:?}");
                m
            },
            "arch/brick",
            2,
            EAVE_N,
            "arch/brick.png: arch/wall.png already writes arch/eave.dds",
        ),
        (
            // A plain texture that is read from the PBR folder.
            |d| {
                let lid = [("lid.png", [120, 90, 60], Subtype::Diffuse)];
                let mut m = with_rock(d, "rock.png", &lid);
                m.decide(
                    "arch/lid.png",
                    sdc_gui::model::Answer::Subtype(Subtype::Diffuse),
                );
                m.edit_docs("t", None, true, |p, _| {
                    p.set_read_as("arch/lid.png", Some("pbr/arch/eave.png"));
                });
                idle(&mut m);
                m.set_shader(
                    "pbr/arch/eave",
                    Some(engine::shader::Shader::Default.into()),
                );
                idle(&mut m);
                m
            },
            ARCH,
            2,
            EAVE_N,
            "arch/lid.png already writes textures/pbr/arch/eave.dds",
        ),
        (
            // The pick replaces its only match, which makes the output path.
            |d| {
                let mut m = wall_writes(d, r"textures\pbr\arch\eave", &[]);
                m.set_json_value(ARCH, "match1", Some(json!("")));
                m.set_json_value(ARCH, "match2", Some(json!(r"textures\arch\old_n")));
                idle(&mut m);
                m
            },
            ARCH,
            2,
            EAVE_N,
            "arch/wall already writes textures/pbr/arch/eave.dds",
        ),
        // The engine puts `eave_detail` into the set `eave`.
        (
            beside_a_glow_map,
            ARCH,
            2,
            "textures/arch/eave_detail_n",
            OTHER_SET,
        ),
        // The diffuse `eave_d` makes the set `eave`, the normal `eave_d_n` the set `eave_d`.
        (
            |d| {
                let glow = [("eave_d_g.png", [200, 90, 20], Subtype::PbrEmissive)];
                with_rock(d, "rock.png", &glow)
            },
            ARCH,
            2,
            "textures/arch/eave_d_n",
            "arch/eave_d is another set already",
        ),
        (
            |d| with_rock(d, "rock.png", &[]),
            ARCH,
            2,
            "textures/arch/eave_d_n",
            "its textures would be in two sets, arch/eave and arch/eave_d",
        ),
        (
            a_made_set_beside_a_hand_named_one,
            MADE,
            2,
            EAVE_N,
            OTHER_SET,
        ),
        (
            |d| {
                let mut m = beside_settings_for_eave(d);
                make_a_set(&mut m);
                m
            },
            MADE,
            2,
            EAVE_N,
            SETTINGS,
        ),
        (
            beside_a_set_without_a_card,
            ARCH,
            2,
            "textures/arch/iron_ore_n",
            "arch/iron_ore is another set already",
        ),
        (
            a_borrowed_normal,
            ARCH,
            3,
            "textures/arch/ash_g",
            "arch/tile already writes textures/pbr/arch/ash_n.dds",
        ),
        (
            |d| a_borrowed_diffuse(d, false),
            ARCH,
            3,
            "textures/arch/ash_g",
            "arch/tile already writes textures/pbr/arch/ash_n.dds",
        ),
        (
            |d| a_borrowed_diffuse(d, true),
            ARCH,
            3,
            "textures/arch/ash_g",
            "arch/tile already writes textures/pbr/arch/ash_n.dds",
        ),
    ]
}

#[test]
fn a_refused_pick_changes_nothing_and_says_why() {
    for (i, (project, id, n, path, why)) in refusals().into_iter().enumerate() {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path());
        known(&mut m, &[(path, u16::from(n) - 1)]);
        let mut h = harness(m, id);
        menu_to(&mut h, id, n);
        let (docs, before) = (documents(&h), steps(&h));
        pick_listed(&mut h, path);
        assert_eq!(documents(&h), docs, "row {i}: {why}");
        assert_eq!(steps(&h), before, "row {i}: {why}");
        assert_eq!(selected(&h.state().0).as_deref(), Some(id), "row {i}");
        h.get_by_value(&format!("Match {n}"));
        assert!(list_open(&h), "row {i}: the list stays, to say {why}");
        assert!(
            h.query_by_label(why).is_some(),
            "row {i}: {why:?} is not in the list: {:?}",
            h.state().0.match_pick(&view(&h.state().0, id), n, path)
        );
    }
}

/// A set goes where the engine puts its files: with a landscape path `eave_detail` is a map of the set `eave`.
#[test]
fn a_pick_takes_the_id_the_engine_makes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_rock(d.path(), "rock.png", &[]);
    let path = "textures/landscape/eave_detail_n";
    known(&mut m, &[(path, 1)]);
    let mut h = harness(m, ARCH);
    pick_listed(&mut h, path);
    let m = &h.state().0;
    let to = "landscape/eave";
    let v = view(m, to);
    assert_eq!(v.members, ["arch/rock.png", "arch/rock_n.png"]);
    assert_eq!(
        v.settings.get("match2"),
        Some(&json!(r"textures\landscape\eave_detail_n"))
    );
    assert_eq!(selected(m).as_deref(), Some(to));
    assert!(views(m).iter().all(|v| !v.members.is_empty()));
}

/// The list and the box name the set alike: `eave_d` is the texture `eave` with its suffix.
#[test]
fn a_pick_foretells_the_name_in_the_box() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &[("rock.png", [120, 90, 60], Subtype::PbrAlbedo)]);
    let path = "textures/arch/eave_d_n";
    known(&mut m, &[(path, 1)]);
    let mut h = harness(m, ARCH);
    let m = &h.state().0;
    let MatchPick::Names { name, .. } = m.match_pick(&view(m, ARCH), 2, path) else {
        panic!("premise")
    };
    pick_listed(&mut h, path);
    let m = &h.state().0;
    assert_eq!(m.input_name_of(EAVE), Some(name));
}

/// Only what the pick brings about refuses it: not the set's own hand name, nor an output it shares with another set
/// today.
#[test]
fn what_the_set_has_today_never_refuses_a_pick() {
    let named_eave = |d: &Path| {
        let mut m = with_rock(d, "rock.png", &[]);
        m.rename_set(ARCH, EAVE).unwrap();
        idle(&mut m);
        m
    };
    let shares_an_output = |d: &Path| {
        let mut m = wall_writes(d, r"textures\pbr\arch\lid", &[]);
        m.set_json_value(ARCH, "rename", Some(json!(r"textures\pbr\arch\lid")));
        idle(&mut m);
        let rows = sdc_gui::model::pbr_export::path_collisions(&m);
        assert!(!rows.is_empty(), "premise");
        m
    };
    let projects: [fn(&Path) -> AppModel; 2] = [named_eave, shares_an_output];
    for (project, id) in projects.into_iter().zip([EAVE, ARCH]) {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path());
        known(&mut m, &[(EAVE_N, 1)]);
        let mut h = harness(m, id);
        pick_listed(&mut h, EAVE_N);
        let m = &h.state().0;
        assert_eq!(
            m.read_as_of("arch/rock.png").as_deref(),
            Some("arch/eave.png")
        );
        let e = entry(m, EAVE).unwrap();
        assert_eq!(e.renamed_from, None);
        assert_eq!(
            e.settings.get("match2"),
            Some(&json!(r"textures\arch\eave_n"))
        );
    }
}

/// Opens the ▾ list from the name box with Ctrl+Down and presses Enter on `path`, reached with Tab.
fn pick_by_keyboard(h: &mut H, path: &str) {
    h.get_by_role_and_label(Role::TextInput, sdc_gui::ui::input_name::HINT)
        .focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.key_press_modifiers(Modifiers::CTRL, Key::ArrowDown);
    h.run();
    assert!(list_open(h), "premise: the list");
    tab_to(h, path);
    h.key_press(Key::Enter);
    settle(h);
}

/// Moves the keyboard focus from the open list's filter to the row `path`.
fn tab_to(h: &mut H, path: &str) {
    h.get_by_role_and_label(Role::TextInput, "Filter paths")
        .focus();
    h.run();
    for _ in 0..8 {
        if focused(h).as_deref() == Some(path) {
            return;
        }
        h.key_press(Key::Tab);
        h.run();
    }
    panic!("Tab never reached {path}: {:?}", focused(h));
}

#[test]
fn an_all_slots_pick_works_from_the_keyboard() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_rock(d.path(), "rock.png", &[]);
    // A normal seen only in slot 4, and a diffuse seen only in slot 7.
    known(&mut m, &[(EAVE_N, 3), ("textures/arch/lid", 6)]);
    let mut h = harness(m, ARCH);
    let all_slots = |h: &mut H| {
        h.get_by_role_and_label(Role::Button, sdc_gui::ui::input_name::DROPDOWN)
            .click();
        h.run();
        h.get_by_label(sdc_gui::ui::input_name::ALL_SLOTS).click();
        h.run();
        h.key_press(Key::Escape);
        h.run();
        assert!(!list_open(h), "premise");
    };
    all_slots(&mut h);
    let before = steps(&h);
    pick_by_keyboard(&mut h, EAVE_N);
    assert_eq!(selected(&h.state().0).as_deref(), Some(EAVE));
    assert_eq!(
        setting(&h, EAVE, "match2"),
        Some(json!(r"textures\arch\eave_n"))
    );
    assert_eq!(steps(&h), before + 1);

    menu_to(&mut h, EAVE, 1);
    all_slots(&mut h);
    let before = steps(&h);
    pick_by_keyboard(&mut h, "textures/arch/lid");
    let m = &h.state().0;
    assert_eq!(selected(m).as_deref(), Some("arch/lid"));
    assert_eq!(
        m.read_as_of("arch/rock.png").as_deref(),
        Some("arch/lid.png")
    );
    assert_eq!(setting(&h, "arch/lid", "match1"), None, "derived");
    assert_eq!(steps(&h), before + 1);
}

/// Recorded from the build before a pick could name a set: the exported paths come from these.
#[test]
fn the_output_prefix_is_unchanged() {
    use sdc_gui::pgp::prefix::default_prefix;
    let prefix = |n: u8, path: &str| {
        let s = [("match1", json!("")), (&format!("match{n}"), json!(path))]
            .map(|(k, v)| (k.to_string(), v))
            .into_iter()
            .collect();
        default_prefix(&s, "unused").unwrap()
    };
    let suffixes: [(u8, &[&str]); 8] = [
        (1, &["_d", "mask"]),
        (2, &["_msn", "_n"]),
        (3, &["_g", "_sk"]),
        (4, &["_p"]),
        (5, &["_e"]),
        (6, &["_em", "_envmask", "_m", "_rmaos"]),
        (7, &["_cnr", "_f", "_i", "_s"]),
        (8, &["_b", "_bl", "_flow"]),
    ];
    for (n, list) in suffixes {
        for s in list {
            for s in [s.to_string(), s.to_uppercase()] {
                assert_eq!(
                    prefix(n, &format!(r"textures\arch\Eave{s}.dds")),
                    r"textures\pbr\arch\Eave",
                    "match{n} {s}"
                );
            }
        }
    }
    for (n, path, want) in [
        (2, r"arch\_n", r"textures\pbr\arch\"),
        (2, "_n", r"textures\pbr\"),
        (2, r"arch\eave_g", r"textures\pbr\arch\eave_g"),
        (5, r"arch\eave", r"textures\pbr\arch\eave"),
        (2, r"arch\eave_n_n", r"textures\pbr\arch\eave_n"),
    ] {
        assert_eq!(prefix(n, path), want, "match{n} {path}");
    }
}

#[test]
fn each_slots_suffixes_name_the_set() {
    let d = tempfile::tempdir().unwrap();
    let m = with_rock(d.path(), "rock.png", &[]);
    let v = view(&m, ARCH);
    let suffixes: [(u8, &[&str]); 6] = [
        (2, &["_msn", "_n"]),
        (3, &["_g", "_sk"]),
        (4, &["_p"]),
        (6, &["_em", "_envmask", "_m", "_rmaos"]),
        (7, &["_cnr", "_f", "_i", "_s"]),
        (8, &["_b", "_bl", "_flow"]),
    ];
    for (n, list) in suffixes {
        for s in list {
            for tail in [s.to_string(), s.to_uppercase(), format!("{s}.dds")] {
                let path = format!("textures/arch/eave{tail}");
                let MatchPick::Names {
                    name,
                    plan: Some(plan),
                } = m.match_pick(&v, n, &path)
                else {
                    panic!("match{n} {path}")
                };
                assert_eq!(name, "textures/arch/eave", "match{n} {path}");
                assert_eq!(
                    plan.retarget,
                    Some((ARCH.to_string(), EAVE.to_string())),
                    "match{n} {path}"
                );
            }
        }
    }
}

/// Why a pick leaves the name alone, with the slot's own suffixes.
#[test]
fn a_pick_that_names_nothing_has_a_reason() {
    let d = tempfile::tempdir().unwrap();
    let m = with_rock(d.path(), "rock.png", &[]);
    let v = view(&m, ARCH);
    for (n, path, why) in [
        (5, "textures/arch/eave_e", "a cubemap doesn't name a set"),
        (
            2,
            "textures/arch/eave_g",
            "its name doesn't end in _msn or _n",
        ),
        (4, "textures/arch/eave", "its name doesn't end in _p"),
        (
            6,
            "textures/arch/eave",
            "its name doesn't end in _em, _envmask, _m or _rmaos",
        ),
        (
            2,
            "textures/arch/_n",
            "nothing is left of the name without _n",
        ),
        (
            2,
            "textures/arch/_MSN.dds",
            "nothing is left of the name without _msn",
        ),
    ] {
        let why = why.to_string();
        assert_eq!(m.match_pick(&v, n, path), MatchPick::MatchOnly { why });
    }
}

#[test]
fn a_read_only_document_refuses_a_pick() {
    for toml in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = with_rock(d.path(), "rock.png", &[]);
        if toml {
            make_unusable(&mut m);
        } else {
            let root = m.root.clone().unwrap();
            std::fs::write(root.join("sdc-project.toml"), "[").unwrap();
            m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(&root));
        }
        let text = |m: &AppModel| {
            let (p, s) = (m.project.as_ref().unwrap(), m.sets_doc.as_ref().unwrap());
            (p.text(), s.text(), m.history.undo.len())
        };
        let before = text(&m);
        let file = if toml { "sdc.toml" } else { "sdc-project.toml" };
        for path in [EAVE_N, "textures/arch/eave"] {
            let refused = m.pick_match(ARCH, 2, path);
            assert_eq!(refused, Err(format!("{file} is read-only")), "{path}");
            assert_eq!(text(&m), before, "{file} {path}");
        }
    }
}

/// The line between the open list's heading and its rows.
fn list_line(h: &H) -> egui_kittest::Node<'_> {
    let top = h.get_by_label_contains("Textures used in").rect();
    let end = h
        .get_by_role_and_label(Role::TextInput, "Filter paths")
        .rect()
        .top();
    let mut found: Vec<_> = h
        .query_all_by_role(Role::Label)
        .filter(|n| {
            let r = n.rect();
            (r.left() - top.left()).abs() < 2.0 && r.top() >= top.bottom() - 1.0 && r.top() < end
        })
        .collect();
    assert_eq!(found.len(), 1, "one line");
    found.remove(0)
}

fn row_rect(h: &H, path: &str) -> egui::Rect {
    h.get_by_role_and_label(Role::Button, path).rect()
}

/// The line reads `said`; so does the description of row `path`.
fn says(h: &H, path: &str, said: &str) {
    assert_eq!(list_line(h).value().as_deref(), Some(said), "{path}");
    let row = h.get_by_role_and_label(Role::Button, path);
    let described = row.accesskit_node().description();
    assert_eq!(described.as_deref(), Some(said), "{path}");
}

fn point_at(h: &mut H, at: egui::Pos2) {
    h.hover_at(at);
    h.run();
}

const NOWHERE: egui::Pos2 = egui::pos2(5.0, 5.0);

/// What the list says of `path` under the pointer and with the keyboard focus, and of no row; nothing is written.
fn foretold(h: &mut H, n: u8, path: &str, said: &str) {
    let (docs, before) = (documents(h), steps(h));
    open_list(h);
    let any = match n {
        2 => "A pick sets Match 2 and names this set after the texture, without its _msn or _n.",
        3 => "A pick sets Match 3 and names this set after the texture, without its _g or _sk.",
        5 => "A pick sets Match 5. This set keeps its name.",
        n => panic!("Match {n}"),
    };
    assert_eq!(list_line(h).value().as_deref(), Some(any));
    let row = row_rect(h, path).center();
    point_at(h, row);
    says(h, path, said);
    let tip = h.query_all_by_label(said).count();
    assert_eq!(tip, 2, "the line and the row's hover: {said}");
    point_at(h, NOWHERE);
    assert_eq!(list_line(h).value().as_deref(), Some(any), "{path}");
    tab_to(h, path);
    says(h, path, said);
    assert_eq!((documents(h), steps(h)), (docs, before), "{path}");
}

fn click_row(h: &mut H, path: &str) {
    h.get_by_role_and_label(Role::Button, path).click();
    settle(h);
}

#[test]
fn the_list_says_what_a_pick_does_before_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_rock(d.path(), "rock.png", &[]);
    known(&mut m, &[(EAVE_N, 1)]);
    let mut h = harness(m, ARCH);
    let said = r"Sets Match 2 and names this set arch\eave.";
    foretold(&mut h, 2, EAVE_N, said);
    click_row(&mut h, EAVE_N);
    assert_eq!(selected(&h.state().0).as_deref(), Some(EAVE));
    let stored = Some(json!(r"textures\arch\eave_n"));
    assert_eq!(setting(&h, EAVE, "match2"), stored);

    for (n, path, stored, said) in MATCH_ONLY {
        let d = tempfile::tempdir().unwrap();
        let mut m = with_rock(d.path(), "rock.png", &[]);
        known(&mut m, &[(path, u16::from(n) - 1)]);
        let mut h = harness(m, ARCH);
        menu_to(&mut h, ARCH, n);
        let toml = documents(&h).0;
        foretold(&mut h, n, path, said);
        click_row(&mut h, path);
        let now = setting(&h, ARCH, &format!("match{n}"));
        assert_eq!(now, Some(json!(stored)), "{path}");
        assert_eq!(documents(&h).0, toml, "{path}: the name");
    }

    let mut early = vec![];
    for (project, id, n, path, why) in refusals() {
        let d = tempfile::tempdir().unwrap();
        let mut m = project(d.path());
        known(&mut m, &[(path, u16::from(n) - 1)]);
        let mut h = harness(m, id);
        menu_to(&mut h, id, n);
        let docs = documents(&h);
        let refused = format!("Changes nothing: {why}.");
        if FORETOLD.contains(&why) {
            foretold(&mut h, n, path, &refused);
            early.push(why);
        } else {
            open_list(&mut h);
        }
        click_row(&mut h, path);
        assert_eq!(documents(&h), docs, "{why}");
        assert!(h.query_by_label(why).is_some(), "{why}");
        says(&h, path, &refused);
    }
    assert_eq!(early, FORETOLD);
}

/// The trial of a pick groups every planned file, so it waits for the click.
#[test]
fn a_pick_is_tried_once_per_click() {
    use sdc_gui::model::input_name::match_trials;
    let d = tempfile::tempdir().unwrap();
    let mut m = beside_a_glow_map(d.path());
    known(&mut m, &[(EAVE_N, 1), ("textures/arch/lid_n", 1)]);
    let mut h = harness(m, ARCH);
    let before = match_trials();
    open_list(&mut h);
    for path in [EAVE_N, "textures/arch/lid_n"] {
        let at = row_rect(&h, path).center();
        point_at(&mut h, at);
        tab_to(&mut h, path);
    }
    assert_eq!(match_trials(), before);
    click_row(&mut h, EAVE_N);
    assert_eq!(match_trials(), before + 1, "refused");
    click_row(&mut h, "textures/arch/lid_n");
    assert_eq!(match_trials(), before + 2, "done");
    assert!(!list_open(&h));
}

/// The line is about the row the pick would take: the pointer rests on one while Tab goes to the other, and back.
#[test]
fn the_line_is_about_the_row_used_last() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_rock(d.path(), "rock.png", &[]);
    known(&mut m, &[(EAVE_N, 1), ("textures/arch/lid_n", 1)]);
    let mut h = harness(m, ARCH);
    let eave = r"Sets Match 2 and names this set arch\eave.";
    let lid = r"Sets Match 2 and names this set arch\lid.";
    open_list(&mut h);
    let at = row_rect(&h, EAVE_N).center();
    point_at(&mut h, at);
    says(&h, EAVE_N, eave);
    tab_to(&mut h, "textures/arch/lid_n");
    says(&h, "textures/arch/lid_n", lid);
    point_at(&mut h, at + egui::vec2(3.0, 0.0));
    says(&h, EAVE_N, eave);
}

#[test]
fn the_line_follows_the_slot_and_the_set() {
    const WALL: &str = "arch/wall";
    let d = tempfile::tempdir().unwrap();
    let mut m = with_rock(d.path(), "rock.png", &[]);
    m.set_slot_lock(WALL, 2, true).unwrap();
    idle(&mut m);
    // A normal seen only in slot 4.
    known(&mut m, &[(EAVE_N, 3)]);
    let mut h = harness(m, ARCH);
    let docs = documents(&h);
    let line = |h: &mut H, id: &str, n: u8, said: &str| {
        menu_to(h, id, n);
        open_list(h);
        let all = h.get_by_role_and_label(Role::CheckBox, sdc_gui::ui::input_name::ALL_SLOTS);
        if h.query_by_role_and_label(Role::Button, EAVE_N).is_none() {
            all.click();
            h.run();
        }
        let at = row_rect(h, EAVE_N).center();
        point_at(h, at);
        says(h, EAVE_N, said);
        h.key_press(Key::Escape);
        h.run();
        point_at(h, NOWHERE);
        assert!(!list_open(h), "premise");
    };
    let named = r"Sets Match 2 and names this set arch\eave.";
    line(&mut h, ARCH, 2, named);
    let cubemap = "Sets only Match 5: a cubemap doesn't name a set.";
    line(&mut h, ARCH, 5, cubemap);
    line(&mut h, ARCH, 2, named);
    show(&mut h, WALL);
    let pinned = "Changes nothing: arch/wall_n.png: skipped (locked).";
    line(&mut h, WALL, 2, pinned);
    assert_eq!(documents(&h), docs, "premise: no edit in between");
}

#[test]
fn the_heading_names_the_slot() {
    let heading = |m: AppModel, id: &str, n: u8| {
        let mut h = harness(m, id);
        menu_to(&mut h, id, n);
        open_list(&mut h);
        h.get_by_label_contains("Textures used in").value().unwrap()
    };
    let d = tempfile::tempdir().unwrap();
    let m = with_rock(d.path(), "rock.png", &[]);
    assert_eq!(heading(m, ARCH, 3), "Textures used in Emissive");
    let d = tempfile::tempdir().unwrap();
    let m = lava_with_an_rfaos(d.path());
    assert_eq!(heading(m, LAVA, 6), "Textures used in RFAOS");
}

#[test]
fn the_list_line_never_moves_the_rows() {
    let long = "x".repeat(200);
    let d = tempfile::tempdir().unwrap();
    let mut m = with_rock(d.path(), "rock.png", &[]);
    let path = format!("textures/arch/{long}_n");
    known(&mut m, &[(EAVE_N, 1), (&path, 1)]);
    let mut h = harness(m, ARCH);
    open_list(&mut h);
    let tops = |h: &H| (row_rect(h, EAVE_N).top(), row_rect(h, &path).top());
    let still = tops(&h);
    let at = row_rect(&h, &path).left_center() + egui::vec2(20.0, 0.0);
    point_at(&mut h, at);
    let said = format!("Sets Match 2 and names this set arch\\{long}.");
    says(&h, &path, &said);
    assert_eq!(tops(&h), still);
    let filter = h.get_by_role_and_label(Role::TextInput, "Filter paths");
    assert!(list_line(&h).rect().bottom() <= filter.rect().top());
    point_at(&mut h, NOWHERE);
    assert_eq!(tops(&h), still);
}

#[test]
fn an_idle_open_list_plans_no_rename() {
    use sdc_gui::model::input_name::match_picks;
    let d = tempfile::tempdir().unwrap();
    let mut m = with_rock(d.path(), "rock.png", &[]);
    known(&mut m, &[(EAVE_N, 1), ("textures/arch/lid_n", 1)]);
    let mut h = harness(m, ARCH);
    let before = match_picks();
    open_list(&mut h);
    assert_eq!(match_picks(), before, "no row");
    let at = row_rect(&h, EAVE_N).center();
    point_at(&mut h, at);
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(match_picks(), before + 1);
}

const LEFT_OUT: &str = "Ready: left out of the PGPatcher JSON, as intended.";
const ALSO_LEFT_OUT: &str = "Left out of the PGPatcher JSON, as intended.";
const EMPTY: &str = "landscape/empty";
const OTHER: &str = "landscape/other";

/// Takes the diffuse match of set `id` away: its entry then matches nothing.
fn unmatch(m: &mut AppModel, id: &str) {
    m.set_json_value(id, "match1", Some(json!("")));
    idle(m);
    assert!(!set_ready(m, &view(m, id)), "premise: {id} has a row");
}

/// A set that needs nothing but a match.
fn matches_nothing(dir: &Path) -> AppModel {
    let mut m = pbr_opened_plain(dir);
    assert!(set_ready(&m, &view(&m, ROCK)), "premise");
    unmatch(&mut m, ROCK);
    m
}

fn intended(h: &H) -> Vec<IntendedKey> {
    let doc = h.state().0.sets_doc.as_ref().unwrap();
    doc.intended_keys().iter().cloned().collect()
}

/// Clicks the one button whose name starts with `name`, and draws what came of it.
fn press(h: &mut H, name: &str) {
    let all = h.query_all_by_label_contains(name);
    let mut b = all.filter(|n| n.accesskit_node().role() == Role::Button);
    b.next().unwrap_or_else(|| panic!("no {name}")).click();
    assert!(b.next().is_none(), "one {name}");
    drop(b);
    h.run();
}

fn list(h: &mut H, f: ProblemsFilter) {
    h.state_mut().0.open_problems(Some(f));
    h.run();
}

#[test]
fn the_mark_goes_from_the_heading_to_problems_and_back() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(matches_nothing(d.path()), ROCK);
    let key = view(&h.state().0, ROCK).key;
    let here = ("That's intended: ", "Undo mark for ");
    let there = ("Mark as intended: ", "Undo mark: ");
    let mut stored = vec![];
    for (set, undo) in [(here, there), (there, here), (here, here), (there, there)] {
        let case = format!("{} then {}", set.0, undo.1);
        list(&mut h, ProblemsFilter::Set(key.clone()));
        let (toml, before) = (documents(&h), steps(&h));
        press(&mut h, set.0);
        assert_eq!(steps(&h), before + 1, "{case}");
        let marks = intended(&h);
        assert_eq!(marks.len(), 1, "{case}");
        let step = h.state().0.history.undo.last().unwrap().label.clone();
        stored.push((marks, documents(&h).1, step));
        assert!(h.query_by_label(LEFT_OUT).is_some(), "{case}");
        list(&mut h, ProblemsFilter::SetNotes(key.clone()));
        press(&mut h, undo.1);
        assert_eq!(intended(&h), [], "{case}");
        assert_eq!(documents(&h), toml, "{case}");
        assert!(h.query_by_label("Not ready:").is_some(), "{case}");
    }
    assert!(stored.iter().all(|s| *s == stored[0]), "{stored:?}");
}

#[test]
fn a_marked_set_reads_ready_and_says_it_is_left_out() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(matches_nothing(d.path()), ROCK);
    press(&mut h, "That's intended: ");
    h.get_by_label(LEFT_OUT);
    assert!(set_ready(&h.state().0, &view(&h.state().0, ROCK)));

    let m = &mut h.state_mut().0;
    m.set_json_value(ROCK, "alphaprop_flags", Some(json!(4096)));
    m.set_json_value(ROCK, "alphaprop_delete", Some(json!(true)));
    idle(m);
    h.run();
    h.get_by_label("Not ready:");
    h.get_by_label_contains("Delete wins");
    h.get_by_label(ALSO_LEFT_OUT);
    press(&mut h, "Undo mark for ");
    assert!(h.query_by_label(ALSO_LEFT_OUT).is_none());
    h.get_by_label_contains("That's intended: ");
}

/// A set whose only texture is borrowed has no files of its own, and none is missing once it is left out on purpose.
#[test]
fn a_set_that_only_borrows_can_be_marked_and_unmarked() {
    let d = tempfile::tempdir().unwrap();
    let mut m = key_less_json_sets(d.path());
    unmatch(&mut m, EMPTY);
    unmatch(&mut m, OTHER);
    m.edit_docs("t", None, true, |_, s| s.create_set("landscape/none"));
    idle(&mut m);
    let mut h = harness(m, EMPTY);
    let ready = |h: &H, id: &str| set_ready(&h.state().0, &view(&h.state().0, id));
    press(&mut h, "That's intended: ");
    h.get_by_label(LEFT_OUT);
    h.get_by_label("Undo mark for landscape/empty");
    assert!(ready(&h, EMPTY) && !ready(&h, OTHER));
    show(&mut h, OTHER);
    h.get_by_label("Not ready:");
    show(&mut h, "landscape/none");
    h.get_by_label(NO_FILES_YET);
    show(&mut h, EMPTY);
    press(&mut h, "Undo mark for ");
    h.get_by_label("Not ready:");
    assert!(!ready(&h, EMPTY));
}

#[test]
fn the_heading_and_its_row_have_different_button_names() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(matches_nothing(d.path()), ROCK);
    let key = view(&h.state().0, ROCK).key;
    let names = |h: &H| {
        let all = h.query_all_by_role(Role::Button);
        let all = all.filter_map(|n| n.accesskit_node().label());
        let mut l: Vec<String> = all
            .filter(|l| {
                let names = ["That's intended: ", "Mark as intended: ", "Undo mark"];
                names.iter().any(|n| l.starts_with(n))
            })
            .collect();
        l.sort();
        l
    };
    let row = "landscape/rock01: landscape/rock01: this entry matches nothing, so it is left out of the PGPatcher JSON";
    list(&mut h, ProblemsFilter::Set(key.clone()));
    assert_eq!(
        names(&h),
        [
            format!("Mark as intended: {row}"),
            format!("That's intended: {row}")
        ]
    );
    press(&mut h, "That's intended: ");
    list(&mut h, ProblemsFilter::SetNotes(key));
    assert_eq!(
        names(&h),
        [format!("Undo mark for {ROCK}"), format!("Undo mark: {row}")]
    );
}

#[test]
fn an_idle_frame_scans_no_rows() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(matches_nothing(d.path()), ROCK);
    for name in ["That's intended: ", "Undo mark for "] {
        h.get_by_label_contains(name);
        let n = reason_scans(&h.state().0);
        for _ in 0..5 {
            h.step();
        }
        assert_eq!(reason_scans(&h.state().0), n, "{name}");
        press(&mut h, name);
        assert_eq!(reason_scans(&h.state().0), n + 1, "{name}");
    }
}

#[test]
fn no_offer_without_the_row() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(matches_nothing(d.path()), ROCK);
    h.get_by_label_contains("That's intended: ");
    h.state_mut().0.set_target(engine::config::Target::Vanilla);
    settle(&mut h);
    assert!(h.query_by_label_contains("That's intended").is_none());
}

/// Both buttons are in the 3D view too, and off with the reason while nothing can be saved.
#[test]
fn the_mark_works_in_3d_and_waits_while_sdc_toml_is_unusable() {
    let d = tempfile::tempdir().unwrap();
    let mut h = in_3d(matches_nothing(d.path()), ROCK);
    press(&mut h, "That's intended: ");
    h.get_by_label(LEFT_OUT);
    let undo = "Undo mark for landscape/rock01";
    assert!(!h.get_by_label(undo).accesskit_node().is_disabled());
    make_unusable(&mut h.state_mut().0);
    h.run();
    assert!(h.get_by_label(undo).accesskit_node().is_disabled());
}

/// The cards show the sets of the last plan, so a set takes no name while a file of it is on its way to another set.
#[test]
fn a_set_takes_no_name_while_a_file_leaves_it() {
    const NORMAL: &str = "arch/rock_n.png";
    let d = tempfile::tempdir().unwrap();
    let lid = [("lid.png", [90, 60, 40], Subtype::PbrAlbedo)];
    let mut m = with_rock(d.path(), "rock.png", &lid);
    known(&mut m, &[("textures/arch/ash_g", 2)]);
    let mut h = harness(m, ARCH);
    menu_to(&mut h, ARCH, 3);
    let m = &mut h.state_mut().0;
    m.hold_plan_results = true;
    let moved = m.drop_choice(NORMAL, "arch/lid", DropChoice::Move);
    assert_eq!(moved, DropOutcome::Joined, "premise");
    h.run();
    let docs = documents(&h);
    open_list(&mut h);
    h.get_by_role_and_label(Role::Button, "textures/arch/ash_g")
        .click();
    h.run();
    let why = "Tessalith is still planning. Try again in a moment.";
    assert!(h.query_by_label(why).is_some(), "the list says why");
    let m = &mut h.state_mut().0;
    let named = m.set_input_name(ARCH, "textures/arch/ash");
    assert_eq!(named, Err(why.into()), "the name box");
    assert_eq!(documents(&h), docs);
    let m = &mut h.state_mut().0;
    m.hold_plan_results = false;
    m.take_held();
    m.replan();
    settle(&mut h);
    let m = &mut h.state_mut().0;
    assert_eq!(view(m, "arch/lid").members, ["arch/lid.png", NORMAL]);
    m.pick_match(ARCH, 3, "textures/arch/ash_g").unwrap();
    assert_eq!(
        m.read_as_of("arch/rock.png").as_deref(),
        Some("arch/ash.png")
    );
    assert_eq!(m.read_as_of(NORMAL), None, "the lid's");
}

/// A trial groups every file, so not for the sets as they are, which the last plan has.
#[test]
fn a_pick_groups_the_files_twice_and_the_name_box_once() {
    use engine::skeleton::groupings;
    let d = tempfile::tempdir().unwrap();
    let mut m = with_rock(d.path(), "rock.png", &[]);
    let before = groupings();
    m.pick_match(ARCH, 2, EAVE_N).unwrap();
    assert_eq!(groupings() - before, 2, "a pick");
    idle(&mut m);
    let before = groupings();
    m.set_input_name(EAVE, "textures/arch/ash").unwrap();
    assert_eq!(groupings() - before, 1, "the name box");
}

/// The engine takes an alias without the file's extension, and a dot in a name is no extension.
#[test]
fn a_name_stored_without_an_extension_keeps_none_and_gets_one() {
    use sdc_gui::model::rename::{plan_rename, RenameDialog, RenameMode};
    for old in ["arch/old", "arch/old.v2"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = with_rock(d.path(), "rock.png", &[]);
        m.edit_docs("t", None, true, |p, _| {
            p.set_read_as("arch/rock.png", Some(old));
            p.set_read_as("arch/rock_n.png", Some(&format!("{old}_n.png")));
        });
        idle(&mut m);
        let id = view(&m, old).id;
        assert_eq!(view(&m, old).members.len(), 2, "{old}: premise");
        let d = RenameDialog {
            mode: RenameMode::Inputs,
            keys: vec!["arch/rock.png".into(), "arch/rock_n.png".into()],
            ..RenameDialog::default()
        };
        let rows = plan_rename(&m, &d).rows;
        let new: Vec<_> = rows.iter().map(|r| r.new.clone()).collect();
        assert_eq!(new, [format!("{old}.png"), format!("{old}_n.png")]);
        assert!(!rows.iter().any(|r| r.writes()), "{old}: {rows:?}");
        m.pick_match(&id, 2, EAVE_N).unwrap();
        idle(&mut m);
        let read = ["arch/rock.png", "arch/rock_n.png"].map(|k| m.read_as_of(k));
        let want = ["arch/eave.png", "arch/eave_n.png"].map(|n| Some(n.to_string()));
        assert_eq!(read, want, "{old}");
        assert_eq!(view(&m, EAVE).members.len(), 2, "{old}");
    }
}

/// A name the box can't refuse while it is typed is refused after Enter, and the window says why.
#[test]
fn a_name_refused_after_enter_says_why() {
    type Make = fn(&mut AppModel);
    let cases: [(&str, Make); 2] = [
        ("Tessalith is still planning. Try again in a moment.", |m| {
            m.hold_plan_results = true;
            m.set_field("landscape/leaf.png", "mips.kaiser_width", json!(6));
            assert!(m.full_plan_pending(), "premise");
        }),
        (
            "landscape/rock02_rmaos already has settings in sdc.toml",
            |m| {
                m.edit_docs("t", None, true, |p, _| {
                    let field = "packing.fill.metallic";
                    p.set_exact_file_value("landscape/rock02_rmaos", field, &json!(9));
                });
                idle(m);
            },
        ),
    ];
    for (why, make) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(pbr_opened_plain(d.path()), ROCK);
        make(&mut h.state_mut().0);
        h.run();
        let docs = documents(&h);
        enter_name(&mut h, "textures/landscape/rock02");
        h.run();
        assert!(h.query_by_label_contains(why).is_some(), "{why}");
        assert_eq!(documents(&h), docs, "{why}");
    }
}

const SEVERAL: &str = "mod_a/textures/x/cape";

fn several_mods(dir: &Path) -> AppModel {
    crate::slot_links::cape_project(dir, &[(SEVERAL, &["", "_n"], "")])
}

/// BQ8: in a folder of several mods the file path is longer than the game path.
#[test]
fn an_input_name_works_in_a_folder_of_several_mods() {
    let d = tempfile::tempdir().unwrap();
    let mut m = several_mods(d.path());
    assert_eq!(
        m.input_name_of(SEVERAL).as_deref(),
        Some("textures/x/cape"),
        "premise"
    );
    let p = m.input_name_plan(SEVERAL, "textures/x/hood");
    let rows: Vec<_> = p.map(|p| p.rows).unwrap_or_else(|e| panic!("{e}"));
    let mut new: Vec<_> = rows.iter().map(|r| r.new.as_str()).collect();
    new.sort();
    assert_eq!(
        new,
        ["mod_a/textures/x/hood.png", "mod_a/textures/x/hood_n.png"]
    );
    m.set_input_name(SEVERAL, "textures/x/hood").unwrap();
    idle(&mut m);
    let id = "mod_a/textures/x/hood";
    assert_eq!(
        m.read_as_of("mod_a/textures/x/cape.png").as_deref(),
        Some("mod_a/textures/x/hood.png")
    );
    assert_eq!(m.input_name_of(id).as_deref(), Some("textures/x/hood"));
    assert_eq!(
        view(&m, id).derived_match.as_deref(),
        Some(r"mod_a\textures\x\hood")
    );
    m.set_input_name(id, "textures/x/cowl").unwrap();
    idle(&mut m);
    assert_eq!(
        m.input_name_of("mod_a/textures/x/cowl").as_deref(),
        Some("textures/x/cowl")
    );
}

#[test]
fn a_match_pick_names_a_set_in_a_folder_of_several_mods() {
    let d = tempfile::tempdir().unwrap();
    let mut m = several_mods(d.path());
    m.pick_match(SEVERAL, 2, "textures/x/hood_n").unwrap();
    idle(&mut m);
    assert!(view(&m, "mod_a/textures/x/hood")
        .settings
        .contains_key("match2"));
    assert_eq!(
        m.read_as_of("mod_a/textures/x/cape.png").as_deref(),
        Some("mod_a/textures/x/hood.png")
    );
}

#[test]
fn a_name_outside_textures_is_refused_in_a_folder_of_several_mods() {
    let d = tempfile::tempdir().unwrap();
    let m = several_mods(d.path());
    let why = m.input_name_plan(SEVERAL, "meshes/hood").unwrap_err();
    assert!(why.contains("pick a path under textures/"), "{why}");
}

/// LY19: the folder above the game path keeps its own case.
#[test]
fn a_mod_folder_keeps_its_case_under_a_new_name() {
    let d = tempfile::tempdir().unwrap();
    let m = crate::slot_links::cape_project(d.path(), &[("Mod_A/textures/x/cape", &[""], "")]);
    let id = views(&m)[0].id.clone();
    let p = m
        .input_name_plan(&id, "textures/x/hood")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(p.rows[0].new, "Mod_A/textures/x/hood.png");
}

/// The list's refusal is about that click: closing the list drops it.
#[test]
fn a_refusal_in_the_name_list_goes_when_the_list_closes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_rock(d.path(), "rock.png", &[]);
    known(&mut m, &[("textures/arch/ash_g", 2)]);
    let mut h = harness(m, ARCH);
    menu_to(&mut h, ARCH, 3);
    h.state_mut().0.hold_plan_results = true;
    h.state_mut().0.replan();
    h.run();
    open_list(&mut h);
    h.get_by_role_and_label(Role::Button, "textures/arch/ash_g")
        .click();
    h.run();
    let why = "Tessalith is still planning. Try again in a moment.";
    assert!(h.query_by_label(why).is_some(), "premise: the refusal");
    h.key_press(Key::Escape);
    h.run();
    let m = &mut h.state_mut().0;
    m.hold_plan_results = false;
    m.take_held();
    m.replan();
    settle(&mut h);
    open_list(&mut h);
    assert!(h.query_by_label(why).is_none());
}

/// L263: the mark of a packed file's row goes where its settings go.
#[test]
fn a_mark_on_a_packed_files_row_follows_a_pick() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.edit_docs("t", None, true, |p, _| {
        for (file, recipe) in [("rmaos", "rmaos"), ("rfaos", "rfaos")] {
            let key = format!("landscape/rock01_{file}");
            p.set_exact_file_value(&key, "packing.recipe", &json!(recipe));
        }
    });
    idle(&mut m);
    let row = |m: &AppModel, key: &str| {
        let rows = problems(m);
        let of = |p: &&sdc_gui::model::bottom::Problem| {
            matches!(&p.at, sdc_gui::model::bottom::At::Texture(k) if k == key) && p.mark.is_some()
        };
        let found = rows.iter().find(of).map(|p| (p.mark.clone(), p.intended));
        found.unwrap_or_else(|| panic!("no row on {key}: {rows:?}"))
    };
    let (mark, _) = row(&m, "landscape/rock01_rfaos");
    m.mark_intended(mark.unwrap(), true, "the recipes");
    idle(&mut m);
    assert!(row(&m, "landscape/rock01_rfaos").1, "premise: marked");
    m.pick_match(ROCK, 2, "textures/landscape/rock02_n")
        .unwrap();
    idle(&mut m);
    assert!(row(&m, "landscape/rock02_rfaos").1);
    let marks = m.sets_doc.as_ref().unwrap().intended();
    assert_eq!(marks.len(), 1, "{marks:?}");
    m.undo();
    idle(&mut m);
    assert!(row(&m, "landscape/rock01_rfaos").1, "undone");
}

/// What a hand wrote into a mark's line stays where the mark goes.
#[test]
fn a_moved_mark_keeps_its_own_fields_and_comments() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.edit_docs("t", None, true, |p, _| {
        for (file, recipe) in [("rmaos", "rmaos"), ("rfaos", "rfaos")] {
            let key = format!("landscape/rock01_{file}");
            p.set_exact_file_value(&key, "packing.recipe", &json!(recipe));
        }
    });
    idle(&mut m);
    let mark = problems(&m)
        .iter()
        .find(|p| {
            matches!(&p.at, sdc_gui::model::bottom::At::Texture(k) if k == "landscape/rock01_rfaos")
                && p.mark.is_some()
        })
        .and_then(|p| p.mark.clone())
        .expect("a row");
    m.mark_intended(mark, true, "the recipes");
    idle(&mut m);
    m.save().unwrap();
    let file = m.root.clone().unwrap().join("sdc-project.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let hand = text.replace("{ code = ", "# ours\n{ note = \"artist approved\", code = ");
    assert_ne!(hand, text, "premise: {text}");
    std::fs::write(&file, hand).unwrap();
    m.reload_documents();
    idle(&mut m);
    m.pick_match(ROCK, 2, "textures/landscape/rock02_n")
        .unwrap();
    idle(&mut m);
    let text = m.sets_doc.as_ref().unwrap().text();
    assert!(text.contains("rock02_rfaos"), "premise: moved: {text}");
    assert!(text.contains("note = \"artist approved\""), "{text}");
    assert!(text.contains("# ours"), "{text}");
}

/// SL2: each file keeps its own mod's folder, also one that came from another mod.
#[test]
fn each_member_keeps_its_own_mod_folder() {
    const OWN: &str = "mod_a/textures/x/cape";
    const THEIRS: &str = "mod_b/textures/x/cape";
    let d = tempfile::tempdir().unwrap();
    let mut m =
        crate::slot_links::cape_project(d.path(), &[(OWN, &[""], ""), (THEIRS, &["_n"], "")]);
    let normal = format!("{THEIRS}_n.png");
    let moved = m.drop_choice(&normal, OWN, DropChoice::Move);
    assert_eq!(moved, DropOutcome::Joined, "premise");
    idle(&mut m);
    let want = ["mod_a/textures/x/hood.png", "mod_b/textures/x/hood_n.png"];
    let new = |m: &AppModel| {
        let p = m
            .input_name_plan(OWN, "textures/x/hood")
            .unwrap_or_else(|e| panic!("{e}"));
        let mut new: Vec<String> = p.rows.into_iter().map(|r| r.new).collect();
        new.sort();
        new
    };
    assert_eq!(new(&m), want, "the box");
    m.pick_match(OWN, 2, "textures/x/hood_n").unwrap();
    idle(&mut m);
    assert_eq!(
        m.read_as_of(&format!("{OWN}.png")).as_deref(),
        Some(want[0]),
        "the pick"
    );
    assert_eq!(m.read_as_of(&normal).as_deref(), Some(want[1]), "the pick");
}

/// SL2: a file at the project's root has no mod folder, beside one that has.
#[test]
fn a_file_at_the_root_and_one_in_a_mod_each_keep_their_place() {
    for (own, theirs) in [
        ("textures/x/cape", "mod_b/textures/x/cape"),
        ("mod_a/textures/x/cape", "textures/x/cape"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m =
            crate::slot_links::cape_project(d.path(), &[(own, &[""], ""), (theirs, &["_n"], "")]);
        let normal = format!("{theirs}_n.png");
        let moved = m.drop_choice(&normal, own, DropChoice::Move);
        assert_eq!(moved, DropOutcome::Joined, "premise {own}");
        idle(&mut m);
        let diffuse = format!("{}.png", own.replace("cape", "hood"));
        let want = [
            diffuse.clone(),
            format!("{}_n.png", theirs.replace("cape", "hood")),
        ];
        let p = m
            .input_name_plan(own, "textures/x/hood")
            .unwrap_or_else(|e| panic!("{own}: {e}"));
        let mut new: Vec<String> = p.rows.into_iter().map(|r| r.new).collect();
        new.sort();
        let mut sorted = want.clone();
        sorted.sort();
        assert_eq!(new, sorted, "the box, {own}");
        m.pick_match(own, 2, "textures/x/hood_n").unwrap();
        idle(&mut m);
        let read = |k: &str| m.read_as_of(k).unwrap_or_else(|| k.to_string());
        assert_eq!(read(&format!("{own}.png")), want[0], "the pick, {own}");
        assert_eq!(read(&normal), want[1], "the pick, {own}");
    }
}
