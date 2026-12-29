//! Note RG: a slot path that names one of the project's own files follows that file, wherever it is written.
use crate::not_written::{is_dds, read, tick_all, FOREIGN};
use crate::overwrite_early::{hold, until};
use crate::slot_links::{block_texts, cape_project, settle};
use crate::support::*;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::shader::Shader;
use sdc_gui::model::bottom::{flagged, kind, problems, At, BottomTab, Level, Problem};
use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::cs_pbr::Statics;
use sdc_gui::model::pbr_export::{export_asks, json_entries};
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::sets::*;
use sdc_gui::model::slot_paths::HungDisk;
use sdc_gui::model::{hot_calls, AppModel, Hot};
use sdc_gui::pgp::writer::document;
use sdc_gui::sets_doc::TxstMap;
use sdc_gui::ui::slot_commands::{self, SlotCmdState};
use sdc_gui::worker::{PlanFailure, WorkerMsg};
use serde_json::{json, Value};
use std::path::Path;

type SlotWindow = Harness<'static, (AppModel, SlotCmdState)>;

/// A PBR set with no diffuse of its own, whose RMAOS is packed from its parts.
pub(crate) const STEEL: &str = "textures/armor/steel";
const PACK: &str = "textures/armor/steel_rmaos";
/// A PBR set with an albedo.
const PLATE: &str = "textures/armor/plate";
/// A PBR set that links to files of the others.
const HELM: &str = "textures/armor/helm";
const PARTS: &[&str] = &["_n", "_roughness", "_ao"];

fn view(m: &AppModel, id: &str) -> SetView {
    let all = views(m);
    let found = all.iter().find(|v| v.id == id);
    found.unwrap_or_else(|| panic!("no set {id}")).clone()
}

/// The packed RMAOS of set `set`, by its item key.
fn pack_of(m: &AppModel, set: &str) -> String {
    let v = view(m, set);
    let pack = v.members.iter().find(|k| {
        let packed = |i: &sdc_gui::model::items::TextureItem| {
            i.job.as_ref().is_some_and(|j| j.pack.is_some())
        };
        m.item(k).is_some_and(packed)
    });
    pack.unwrap_or_else(|| panic!("{set} packs nothing: {:?}", v.members))
        .clone()
}

/// The id of the set that has `item`.
fn holder_of(m: &AppModel, item: &str) -> String {
    let all = views(m);
    let v = all.iter().find(|v| v.members.iter().any(|k| k == item));
    v.expect("a set").id.clone()
}

fn game(m: &AppModel, item: &str) -> String {
    member_game_path(m, item).unwrap_or_else(|e| panic!("{item}: {e}"))
}

fn pick(m: &mut AppModel, set: &str, n: u8, item: &str) {
    let link = MenuAction::SlotLink {
        set: set.into(),
        n,
        item: item.into(),
    };
    assert_eq!(m.run_menu(link), None, "{set} slot {n} <- {item}");
    settle(m);
}

pub(crate) fn type_path(m: &mut AppModel, set: &str, n: u8, path: &str) {
    m.set_slot_command(set, n, SlotCommand::Path(path.into()))
        .unwrap_or_else(|e| panic!("{path}: {e}"));
    settle(m);
}

/// The entry of `set` as the JSON has it.
fn entry(m: &AppModel, set: &str) -> Value {
    let all = json_entries(m);
    let (_, e) = all.iter().find(|(v, _)| v.id == set).expect("an entry");
    document(std::slice::from_ref(e)).to_value()["entries"][0].clone()
}

/// Every reader agrees: slot `n` of `set` names the file `item` writes now, and knows it is that item.
fn follows(m: &AppModel, set: &str, n: u8, item: &str, when: &str) {
    let now = game(m, item);
    let key = format!("slot{n}");
    let v = view(m, set);
    let at = |s: Option<&Value>| s.and_then(Value::as_str).unwrap_or("-").to_lowercase();
    assert_eq!(
        at(entry(m, set).get(&key)),
        now.to_lowercase(),
        "{when}: the JSON"
    );
    assert_eq!(
        at(v.settings.get(&key)),
        now.to_lowercase(),
        "{when}: the view"
    );
    let l = &v.linked[&n];
    assert_eq!(l.item.as_deref(), Some(item), "{when}: {l:?}");
}

fn borrow(m: &mut AppModel, set: &str, n: u8, from: Option<&str>) {
    m.edit_docs("Borrow", None, true, |_, s| s.set_borrow(set, n, from));
    settle(m);
}

/// Export as a user would. The written JSON, or `None` without one, and the export's notes.
fn export(m: &mut AppModel) -> (Option<Value>, String) {
    export_through(m);
    assert!(m.wait_idle(std::time::Duration::from_secs(120)));
    let text = std::fs::read_to_string(pgp_json_path(m)).ok();
    let doc = text.map(|t| serde_json::from_str(&t).unwrap());
    (doc, m.export.notes.join("\n"))
}

/// The written entry that carries `slot{n}` at a file named `file`.
fn on_disk(m: &AppModel, doc: &Value, match1: &str, n: u8) -> String {
    let all = doc["entries"].as_array().unwrap();
    let e = all.iter().find(|e| e["match1"] == match1);
    let e = e.unwrap_or_else(|| panic!("no entry {match1} in {doc}"));
    let slot = e[format!("slot{n}")]
        .as_str()
        .expect("the slot")
        .to_string();
    assert!(
        m.export_root().join(slot.replace('\\', "/")).is_file(),
        "the JSON names {slot}, which is not written"
    );
    slot
}

pub(crate) fn eye(dir: &Path) -> AppModel {
    cape_project(dir, &[(PLATE, &["", "_n"], ""), (STEEL, PARTS, "")])
}

fn gone_rows(m: &AppModel) -> Vec<Problem> {
    let of = |p: &&Problem| {
        p.text
            .contains("is linked to a texture that is not written")
    };
    problems(m).iter().filter(of).cloned().collect()
}

/// The owner's set: no diffuse, its own RMAOS in slot 8. Picked and typed, while its files are under `textures\pbr\` and
/// while a whole path keeps them out of it, through a move out and back, undo and redo.
#[test]
fn a_slot_that_names_the_sets_own_rmaos_follows_it_out_of_pbr_and_back() {
    for typed in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = eye(d.path());
        let place = |m: &mut AppModel, at: Option<&str>| {
            m.set_output_name(STEEL, at).unwrap();
            settle(m);
        };
        let under = game(&m, PACK);
        assert!(under.starts_with(r"textures\pbr\"), "premise: {under}");
        if typed {
            type_path(&mut m, STEEL, 8, &under.replace('\\', "/"));
        } else {
            pick(&mut m, STEEL, 8, PACK);
        }
        follows(&m, STEEL, 8, PACK, "at once");
        place(&mut m, Some(r"armor\steel"));
        let out = game(&m, PACK);
        assert!(!out.contains("pbr"), "premise: moved out: {out}");
        follows(&m, STEEL, 8, PACK, "moved out");
        let (doc, notes) = export(&mut m);
        let doc = doc.unwrap_or_else(|| panic!("no JSON: {notes}"));
        let six = on_disk(&m, &doc, r"armor\steel.dds", 6);
        assert_eq!(on_disk(&m, &doc, r"armor\steel.dds", 8), six, "one file");
        m.undo();
        settle(&mut m);
        assert_eq!(game(&m, PACK), under, "premise: back");
        follows(&m, STEEL, 8, PACK, "undone");
        m.redo();
        settle(&mut m);
        follows(&m, STEEL, 8, PACK, "redone");
        place(&mut m, None);
        follows(&m, STEEL, 8, PACK, "moved back");
    }
}

/// One edit, by its name (or by what is said after it).
type Move = (&'static str, fn(&mut AppModel));

/// `moves` one after the other on `m`: after each, and after its undo and redo, `HELM`'s slots 6 and 7 name what `pack`
/// and `file` write. Each move must move one of the two.
fn follow_through(m: &mut AppModel, pack: &str, file: &str, moves: &[Move]) {
    let both = |m: &AppModel, when: &str| {
        follows(m, HELM, 6, pack, when);
        follows(m, HELM, 7, file, when);
        (game(m, pack), game(m, file))
    };
    pick(m, HELM, 6, pack);
    pick(m, HELM, 7, file);
    let mut at = both(m, "picked");
    for (what, go) in moves {
        go(m);
        settle(m);
        let then = both(m, what);
        assert_ne!(then, at, "premise: {what} moves a file");
        m.undo();
        settle(m);
        assert_eq!(both(m, &format!("{what}, undone")), at, "{what}");
        m.redo();
        settle(m);
        assert_eq!(both(m, &format!("{what}, redone")), then, "{what}");
        at = then;
    }
}

/// Every setting of another PBR set that moves its outputs.
#[test]
fn a_linked_slot_follows_every_move_of_the_producers_outputs() {
    const FUZZ: &str = "textures/armor/plate_f.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (HELM, &["", "_n"], ""),
            (PLATE, &["", "_n", "_roughness", "_ao", "_f"], ""),
        ],
    );
    let pack = pack_of(&m, PLATE);
    follow_through(
        &mut m,
        &pack,
        FUZZ,
        &[
            ("Rename outputs, a name", |m| {
                m.set_json_value(PLATE, "rename", Some(json!("stone")))
            }),
            ("Rename outputs, a path", |m| {
                m.set_json_value(PLATE, "rename", Some(json!(r"textures\kit\stone")))
            }),
            ("Rename removed", |m| {
                m.set_json_value(PLATE, "rename", None)
            }),
            ("another first match", |m| {
                m.set_json_value(PLATE, "match1", Some(json!(r"kit\shield.dds")))
            }),
            ("the lowest active match is match 3", |m| {
                m.set_json_values(
                    PLATE,
                    vec![
                        ("match1".into(), Some(json!(""))),
                        ("match3".into(), Some(json!(r"kit\buckler_g.dds"))),
                    ],
                )
            }),
        ],
    );
}

/// An input alias regroups the producer under another set id: the pack's reference and the file's name follow it.
#[test]
fn a_linked_slot_follows_an_input_alias_and_a_set_rename() {
    const FUZZ: &str = "textures/armor/plate_f.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (HELM, &["", "_n"], ""),
            (PLATE, &["", "_roughness", "_ao", "_f"], ""),
        ],
    );
    // What slot 6 of `HELM` follows is the pack that has these raw maps, whatever its set is called.
    let ao = "textures/armor/plate_ao.png";
    let holder = |m: &AppModel| holder_of(m, ao);
    let pack = pack_of(&m, PLATE);
    pick(&mut m, HELM, 6, &pack);
    pick(&mut m, HELM, 7, FUZZ);
    let mut runs = 0;
    let mut check = |m: &mut AppModel, when: &str| {
        let id = holder(m);
        follows(m, HELM, 6, &pack_of(m, &id), &format!("{when} ({id})"));
        follows(m, HELM, 7, FUZZ, when);
        runs += 1;
        let out = d.path().join(format!("out/{runs}"));
        exported_to(m, out, &[(6, "plate_ao"), (7, "plate_f")], when);
    };
    check(&mut m, "picked");
    m.rename_set(PLATE, "textures/armor/shield").unwrap();
    settle(&mut m);
    assert_eq!(holder(&m), "textures/armor/shield");
    check(&mut m, "the set renamed");
    m.undo();
    settle(&mut m);
    check(&mut m, "undone");
    let read_as = |m: &mut AppModel, set: &str, name: &str, tails: &[&str]| {
        let to = |t: &&str| (format!("{set}{t}.png"), format!("{name}{t}.png"));
        let names: Vec<(String, String)> = tails.iter().map(to).collect();
        let pairs: Vec<(&str, &str)> = names.iter().map(|(a, b)| (&**a, &**b)).collect();
        assert!(rename_inputs(m, &pairs), "{set} as {name}");
        settle(m);
        names.into_iter().map(|(k, _)| k).collect::<Vec<_>>()
    };
    const SHIELD: &str = "textures/armor/shield";
    let keys = read_as(&mut m, PLATE, SHIELD, &["", "_roughness", "_ao", "_f"]);
    assert_eq!(holder(&m), SHIELD);
    check(&mut m, "read under another name");
    m.undo();
    settle(&mut m);
    check(&mut m, "undone");
    m.redo();
    settle(&mut m);
    check(&mut m, "redone");
    assert!(m.clear_input_alias(&keys), "{}", m.status_line);
    settle(&mut m);
    assert_eq!(holder(&m), PLATE);
    check(&mut m, "the aliases removed");
}

/// A file moved into another set, then shared with a third, is written where its set and its first PBR user say.
#[test]
fn a_linked_slot_follows_a_file_into_another_set() {
    const FUZZ: &str = "textures/armor/plate_f.png";
    let (stone, wall) = ("textures/kit/stone", "textures/a/wall");
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (HELM, &["", "_n"], ""),
            (PLATE, &["", "_f"], ""),
            (stone, &[""], ""),
            (wall, &[""], ""),
        ],
    );
    pick(&mut m, HELM, 7, FUZZ);
    let first = game(&m, FUZZ);
    for (to, how) in [(stone, DropChoice::Move), (wall, DropChoice::Share)] {
        let done = m.drop_choice(FUZZ, to, how);
        assert_eq!(done, DropOutcome::Joined, "{to}");
        settle(&mut m);
        follows(&m, HELM, 7, FUZZ, to);
    }
    assert_ne!(game(&m, FUZZ), first, "premise: it moved");
    m.undo();
    m.undo();
    settle(&mut m);
    assert_eq!(game(&m, FUZZ), first);
    follows(&m, HELM, 7, FUZZ, "undone");
}

/// A set's own legacy output name, a mapping and its removal, and a change of shader that packs an RFAOS in the
/// RMAOS's place.
#[test]
fn a_linked_slot_follows_an_output_name_a_mapping_and_a_recipe() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (HELM, &["", "_n"], ""),
            (STEEL, PARTS, "output_name = \"iron\""),
        ],
    );
    let pack = pack_of(&m, STEEL);
    pick(&mut m, HELM, 8, &pack);
    let named = game(&m, &pack_of(&m, STEEL));
    let from = [(8, "steel_ao")];
    exported_to(&mut m, d.path().join("out/named"), &from, "named");
    m.clear_output_name(STEEL);
    settle(&mut m);
    exported_to(
        &mut m,
        d.path().join("out/plain"),
        &from,
        "the name cleared",
    );
    let plain = game(&m, &pack_of(&m, STEEL));
    assert_ne!(named, plain, "premise");
    follows(&m, HELM, 8, &pack_of(&m, STEEL), "the name cleared");
    let map = TxstMap {
        plugin: "a.esp".into(),
        formid: "1".into(),
        edid: "S".into(),
        slots: [(6, "textures/z/a_rmaos.dds".into())].into(),
        base: None,
    };
    m.map_record(STEEL, map).unwrap();
    settle(&mut m);
    assert_eq!(game(&m, &pack_of(&m, STEEL)), r"textures\z\a_rmaos.dds");
    follows(&m, HELM, 8, &pack_of(&m, STEEL), "mapped");
    m.unmap_record(STEEL).unwrap();
    settle(&mut m);
    assert_eq!(game(&m, &pack_of(&m, STEEL)), plain);
    follows(&m, HELM, 8, &pack_of(&m, STEEL), "unmapped");
    m.set_shader(STEEL, Some(Shader::AdvancedSkin));
    settle(&mut m);
    let skin = pack_of(&m, STEEL);
    assert!(game(&m, &skin).ends_with("_rfaos.dds"), "premise: {skin}");
    follows(&m, HELM, 8, &skin, "an RFAOS");
}

/// The first PBR user of a shared file names it. Grouping changes who that is, so it plans again, and the slot follows.
#[test]
fn grouping_that_changes_the_first_user_moves_the_file_and_the_slot() {
    let (first, one, two) = ("textures/a/first", "textures/b/one", "textures/c/two");
    let (lender, pack) = ("textures/d/lender", "textures/d/lender_rmaos");
    let lend = "[sets.borrow]\nslot6 = \"textures/d/lender\"";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (first, &[""], ""),
            (one, &[""], lend),
            (two, &[""], lend),
            (HELM, &[""], ""),
            (lender, PARTS, ""),
        ],
    );
    pick(&mut m, HELM, 8, pack);
    let from = [(8, "lender_ao")];
    let written = |m: &mut AppModel, when: &str| {
        let out = d.path().join(format!("out/{when}"));
        assert_eq!(exported_to(m, out, &from, when)[0], game(m, pack), "{when}");
    };
    let before = game(&m, pack);
    assert_eq!(before, r"textures\pbr\b\one_rmaos.dds", "premise");
    m.move_to_group(&[first.into(), two.into()], GroupTarget::New("Kit".into()))
        .unwrap();
    settle(&mut m);
    assert_eq!(m.pick_waits(), None, "no output waits for a plan");
    assert_eq!(game(&m, pack), r"textures\pbr\c\two_rmaos.dds");
    follows(&m, HELM, 8, pack, "grouped");
    written(&mut m, "grouped");
    m.ungroup("Kit").unwrap();
    settle(&mut m);
    assert_eq!(game(&m, pack), before);
    follows(&m, HELM, 8, pack, "ungrouped");
    written(&mut m, "ungrouped");
    assert!(m.reorder_set(two, 0));
    settle(&mut m);
    assert_eq!(game(&m, pack), r"textures\pbr\c\two_rmaos.dds");
    follows(&m, HELM, 8, pack, "the second user moved up");
    written(&mut m, "a new order");
}

/// An edit that asked for no plan can leave the plan out of date with none running. A slot write is refused then, and
/// starts the plan it waits for, so the next try works.
#[test]
fn a_refused_slot_write_starts_the_plan_it_waits_for() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    borrow(&mut m, STEEL, 1, Some(PLATE));
    pick(&mut m, STEEL, 8, PACK);
    for path in [r"textures\black.dds", r"textures\white.dds"] {
        let cmd = SlotCommand::Path(path.into());
        m.edit_docs("By hand", None, false, |_, s| {
            let on = s
                .entries()
                .iter()
                .any(|e| e.id == STEEL && !e.borrow.is_empty());
            s.set_borrow(STEEL, 1, (!on).then_some(PLATE))
        });
        assert!(!m.full_plan_pending(), "premise: no plan is running");
        assert!(!m.inputs_settled(), "premise: the plan is out of date");
        let steps = m.history.undo.len();
        m.set_slot_command(STEEL, 8, cmd.clone()).unwrap_err();
        assert_eq!(m.history.undo.len(), steps, "refused");
        settle(&mut m);
        m.set_slot_command(STEEL, 8, cmd).unwrap();
        settle(&mut m);
    }
    assert_eq!(entry(&m, STEEL)["slot8"], json!(r"textures\white.dds"));
}

/// Note RG4: clearing a slot, or taking its command away, names no texture, so it waits for no plan.
#[test]
fn a_slot_command_without_a_path_waits_for_no_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    let stored = |m: &AppModel| {
        let entries = m.sets_doc.as_ref().unwrap().entries();
        let e = entries.iter().find(|e| e.id == STEEL).unwrap();
        e.settings.get("slot8").cloned()
    };
    pick(&mut m, STEEL, 8, PACK);
    m.hold_plan_results = true;
    m.set_json_value(PLATE, "rename", Some(json!("stone")));
    assert!(m.full_plan_pending(), "premise: a plan is out");
    m.set_slot_command(STEEL, 8, SlotCommand::Clear).unwrap();
    assert_eq!(stored(&m), Some(json!("")));
    m.set_slot_command(STEEL, 8, SlotCommand::RemoveSlotKey)
        .unwrap();
    assert_eq!(stored(&m), None);
    m.set_json_value(STEEL, "slot8", Some(json!("")));
    assert_eq!(stored(&m), Some(json!("")));
    let level = ("specular_level".to_string(), Some(json!(0.06)));
    m.set_json_values(STEEL, vec![("slot8".into(), None), level]);
    assert_eq!(stored(&m), None);
}

/// Note RG4: a path typed in **Slot commands…** while a plan runs costs the user nothing. It stays in the box with the
/// reason beside it, makes no undo step, and is written once the plan has landed. What is typed after Enter waits for
/// its own Enter.
#[test]
fn a_path_typed_while_a_plan_runs_is_written_once_it_has_landed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    let mut st = SlotCmdState::default();
    for n in [7, 8] {
        let set = STEEL.to_string();
        slot_commands::run(
            &mut m,
            &mut st,
            &mut Default::default(),
            MenuAction::SlotPath { set, n },
        );
    }
    m.hold_plan_results = true;
    m.set_json_value(PLATE, "rename", Some(json!("stone")));
    assert!(m.full_plan_pending(), "premise: a plan is out");
    let steps = m.history.undo.len();
    let mut h = slot_window(m, st);
    for (n, text) in [(7, r"textures\other\x_f.dds"), (8, RIGHT)] {
        apply_path(&mut h, n, text);
    }
    h.get_by_label("Slot 7 path").focus();
    h.run();
    h.get_by_label("Slot 7 path").type_text("x");
    h.run();
    let (m, st) = h.state_mut();
    assert_eq!(st.text[7], RIGHT, "what was typed stays");
    assert!(st.error[7].is_some(), "with the reason");
    assert_eq!(m.history.undo.len(), steps, "a refusal is no step");
    land(m);
    h.run();
    let (m, st) = h.state_mut();
    settle(m);
    follows(m, STEEL, 8, PACK, "written by itself");
    assert_eq!(m.history.undo.len(), steps + 1);
    assert_eq!((&st.error[7], &*st.text[7]), (&None, RIGHT));
    assert_eq!(view(m, STEEL).settings.get("slot7"), None);
    assert!(st.text[6].contains('x') && st.text[6] != r"textures\other\x_f.dds");
}

fn slot_window(m: AppModel, st: SlotCmdState) -> SlotWindow {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1000.0, 700.0))
        .build_ui_state(
            |ui, (m, st): &mut (AppModel, SlotCmdState)| slot_commands::draw(ui.ctx(), m, st),
            (m, st),
        );
    h.run();
    h
}

fn apply_path(h: &mut SlotWindow, n: u8, text: &str) {
    let label = format!("Slot {n} path");
    h.get_by_label(&label).focus();
    h.run();
    h.get_by_label(&label).type_text(text);
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
}

/// The held plan lands.
fn land(m: &mut AppModel) {
    m.hold_plan_results = false;
    for x in m.take_held() {
        m.sender().send(x).unwrap();
    }
    settle(m);
}

/// **Slot commands…** of STEEL while a plan is out, with the path of its own RMAOS applied on slot 8 and waiting.
fn waiting(dir: &Path) -> SlotWindow {
    let mut m = eye(dir);
    let mut st = SlotCmdState::default();
    let set = STEEL.to_string();
    slot_commands::run(
        &mut m,
        &mut st,
        &mut Default::default(),
        MenuAction::SlotPath { set, n: 8 },
    );
    m.hold_plan_results = true;
    m.set_json_value(PLATE, "rename", Some(json!("stone")));
    let mut h = slot_window(m, st);
    apply_path(&mut h, 8, RIGHT);
    let (m, st) = h.state();
    assert!(m.full_plan_pending() && st.error[7].is_some(), "premise");
    h
}

/// What the user does in the window on the frame the plan lands wins over the path that waited for it.
#[test]
fn what_is_done_on_the_frame_the_plan_lands_wins_over_the_waiting_path() {
    for case in ["edit", "clear", "close"] {
        let d = tempfile::tempdir().unwrap();
        let mut h = waiting(d.path());
        match case {
            "edit" => h.get_by_label("Slot 8 path").focus(),
            "clear" => h.get_by_label("Slot 8 command").click(),
            _ => {}
        }
        h.run();
        let (m, _) = h.state_mut();
        let steps = m.history.undo.len();
        land(m);
        // One event each, so the frame that sees the landed plan sees it.
        match case {
            "edit" => h.get_by_label("Slot 8 path").type_text("x"),
            "clear" => h.get_by_label("Clear").click_accesskit(),
            _ => h.get_by_label("Close").click_accesskit(),
        }
        h.step();
        let (m, st) = h.state_mut();
        settle(m);
        let slot = view(m, STEEL).settings.get("slot8").cloned();
        let made = m.history.undo.len() - steps;
        let want = match case {
            "clear" => (Some(json!("")), 1),
            _ => (None, 0),
        };
        assert_eq!((slot, made), want, "{case}");
        assert_eq!(st.open.is_none(), case == "close", "{case}");
    }
}

/// The first path written starts the plan the second one waits for.
#[test]
fn two_waiting_paths_are_both_written() {
    let d = tempfile::tempdir().unwrap();
    let mut h = waiting(d.path());
    let (m, st) = h.state_mut();
    let set = STEEL.to_string();
    slot_commands::run(
        m,
        st,
        &mut Default::default(),
        MenuAction::SlotPath { set, n: 7 },
    );
    h.run();
    apply_path(&mut h, 7, RIGHT);
    land(&mut h.state_mut().0);
    for _ in 0..3 {
        h.run();
        settle(&mut h.state_mut().0);
    }
    let (m, st) = h.state();
    assert_eq!((&st.error[6], &st.error[7]), (&None, &None));
    follows(m, STEEL, 7, PACK, "slot 7");
    follows(m, STEEL, 8, PACK, "slot 8");
}

/// No other plan is started for it: with inputs that never settle that would be one a frame.
#[test]
fn a_waiting_path_ends_when_its_plan_lands_out_of_date() {
    let d = tempfile::tempdir().unwrap();
    let mut h = waiting(d.path());
    let (m, _) = h.state_mut();
    land(m);
    m.edit_docs("Lock", None, false, |_, d| d.set_lock(STEEL, 2, true));
    let stale = !m.full_plan_pending() && m.pick_waits().is_some();
    assert!(stale, "premise: out of date, and none runs");
    let plans = m.generation();
    h.run();
    let (m, st) = h.state();
    assert_eq!(m.generation(), plans);
    assert_eq!(view(m, STEEL).settings.get("slot8"), None);
    assert_eq!(st.text[7], RIGHT);
    let why = st.error[7].as_deref().unwrap_or_default();
    assert!(why.contains("Apply it again"), "{why:?}");
}

/// A waiting path belongs to the documents and the set it was applied on. Read again, undone, their plan failed or the
/// set gone: it is not written, then or by a later plan. The text stays for another Apply.
#[test]
fn a_waiting_path_ends_with_its_document_its_plan_or_its_set() {
    for case in ["reload", "undo", "redo", "failed plan", "set gone"] {
        let d = tempfile::tempdir().unwrap();
        let mut h = waiting(d.path());
        let (m, _) = h.state_mut();
        match case {
            "reload" => m.reload_documents(),
            "undo" => m.undo(),
            "redo" => {
                m.undo();
                m.redo();
            }
            "failed plan" => {
                m.take_held();
                m.hold_plan_results = false;
                m.handle_held(WorkerMsg::Planned {
                    generation: m.generation(),
                    result: Err(PlanFailure {
                        message: "no".into(),
                        exit_code: 1,
                    }),
                });
            }
            _ => {
                for part in PARTS {
                    let file = d.path().join(format!("{STEEL}{part}.png"));
                    std::fs::remove_file(file).unwrap();
                }
                m.edit_docs("Delete", None, true, |_, d| d.delete_set(STEEL, &[]));
            }
        }
        let steps = m.history.undo.len();
        land(m);
        m.replan();
        settle(m);
        h.run();
        let (m, st) = h.state_mut();
        settle(m);
        assert_eq!(m.history.undo.len(), steps, "{case}: no step");
        let written = m.sets_doc.as_ref().unwrap().text().contains("slot8");
        assert!(!written, "{case}: nothing is written");
        assert_eq!(st.text[7], RIGHT, "{case}: the text stays");
        let why = st.error[7].as_deref().unwrap_or_default();
        assert!(why.contains("Apply it again"), "{case}: {why:?}");
        h.get_by_label("Slot 8 path");
    }
}

/// An unchanged frame with a followed slot and an offered path on show and the slot menu open builds no views, no rows
/// and no path, and reads the output folders no more often than a frame of the same set without the two. The window never
/// asks the disk for the path's file itself, and looks for it once.
#[test]
fn a_followed_slot_and_an_offered_path_cost_nothing_per_frame() {
    let five_frames = |linked: bool| {
        let d = tempfile::tempdir().unwrap();
        let mut m = eye(d.path());
        if linked {
            pick(&mut m, STEEL, 7, PACK);
            type_path(&mut m, STEEL, 8, WRONG);
            store_scan(&mut m, d.path(), true, &[]);
        }
        let mut h = harness(m, STEEL);
        h.get_by_label("RMAOS thumbnail").click_secondary();
        h.run_steps(10);
        h.get_by_label_contains(OWN);
        let shown = |t: &str| h.query_all_by_label_contains(t).next().is_some();
        assert_eq!(shown("steel_rmaos.dds · from this set"), linked);
        assert_eq!(shown("This project writes steel_rmaos.dds"), linked);
        let builds = |m: &AppModel| {
            let rows = sdc_gui::model::bottom::problems_builds(m);
            (view_builds(m), rows, SLOT_PATHS.with(std::cell::Cell::get))
        };
        let (built, read) = (builds(h.state()), root_reads());
        h.run_steps(5);
        assert_eq!(builds(h.state()), built, "nothing is built again");
        let now = root_reads();
        for _ in 0..5 {
            h.state_mut().poll();
            assert!(!h.state().busy(), "no look is started again");
        }
        assert_eq!(builds(h.state()), built, "nor is anything built");
        (now.0 - read.0, now.1 - read.1)
    };
    let stats = || hot_calls(Hot::SlotFileStats);
    let before = stats();
    assert_eq!(five_frames(true), five_frames(false));
    assert_eq!(stats(), before, "the worker alone asks the disk");
}

/// Note FL: the fast plan of an edit rebuilds the views from the texture, too: the followed file gets another type, and
/// the slot shows it before the full plan lands, as a build from nothing does.
#[test]
fn a_partial_plan_shows_the_followed_texture_as_it_is_now() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    let file = format!("{PLATE}_n.png");
    // The link alone ties the two sets: a borrower is rebuilt with its lender anyway.
    pick(&mut m, STEEL, 2, &file);
    follows(&m, STEEL, 2, &file, "premise");
    let before = view(&m, STEEL).linked[&2].clone();
    assert_eq!(before.kind, Some(SlotKind::Normal), "premise");
    m.hold_plan_results = true;
    m.decide(
        &file,
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::SkinSk),
    );
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let partial = loop {
        m.poll();
        let mut held = m.take_held();
        if let Some(i) = held
            .iter()
            .position(|x| matches!(x, WorkerMsg::Partial { .. }))
        {
            break held.swap_remove(i);
        }
        assert!(std::time::Instant::now() < end, "no partial plan");
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    m.handle_held(partial);
    assert!(m.full_plan_pending(), "premise: only the partial landed");
    let after = view(&m, STEEL).linked[&2].clone();
    assert_eq!(after.item.as_deref(), Some(&*file));
    assert_ne!(after.kind, before.kind, "the file is no normal any more");
    let partial = views(&m);
    m.invalidate_views();
    assert_eq!(*partial, *views(&m), "a build from nothing agrees");
}

/// A path that names no file of the project stays what was typed, and so does one that two files are written to.
#[test]
fn a_path_to_no_one_file_of_the_project_stays_text() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    for path in [
        r"textures\black.dds",
        r"textures\othermod\steel_rmaos.dds",
        r"textures\effects\glow.dds",
    ] {
        type_path(&mut m, STEEL, 8, path);
        borrow(&mut m, STEEL, 1, Some(PLATE));
        assert_eq!(entry(&m, STEEL)["slot8"], json!(path));
        borrow(&mut m, STEEL, 1, None);
        assert_eq!(entry(&m, STEEL)["slot8"], json!(path));
        let text = m.sets_doc.as_ref().unwrap().text();
        assert!(!text.contains("slot_links"), "{text}");
        assert!(gone_rows(&m).is_empty());
    }
}

/// The stored texture is dropped from the project: nothing stands in for it (not its old path, not another texture that
/// takes that path over), the set's entry is held with its reason, and Problems offers Unlink.
#[test]
fn a_slot_whose_texture_is_gone_says_so_and_holds_the_entry() {
    const FUZZ: &str = "textures/armor/plate_f.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[(HELM, &["", "_n"], ""), (PLATE, &["", "_f"], "")],
    );
    pick(&mut m, HELM, 7, FUZZ);
    let old = game(&m, FUZZ);
    let (doc, notes) = export(&mut m);
    on_disk(&m, &doc.expect(&notes), r"armor\helm.dds", 7);
    std::fs::remove_file(d.path().join(FUZZ)).unwrap();
    // Another file is written to the old path.
    let png = d.path().join("textures/armor/spare_f.png");
    flat_png(png.parent().unwrap(), "spare_f.png", [90, 90, 90]);
    m.replan();
    settle(&mut m);
    m.decide(
        "textures/armor/spare_f.png",
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::PbrFuzz),
    );
    settle(&mut m);
    let spare = holder_of(&m, "textures/armor/spare_f.png");
    m.set_shader(&spare, Some(Shader::Pbr));
    settle(&mut m);
    let map = TxstMap {
        plugin: "a.esp".into(),
        formid: "1".into(),
        edid: "S".into(),
        slots: [(7, old.replace('\\', "/"))].into(),
        base: None,
    };
    m.map_record(&spare, map).unwrap();
    settle(&mut m);
    assert!(
        game(&m, "textures/armor/spare_f.png").eq_ignore_ascii_case(&old),
        "premise: another texture has the old path"
    );
    let l = view(&m, HELM).linked[&7].clone();
    assert_eq!((l.from, l.item), (None, None), "no other texture stands in");
    assert_eq!(entry(&m, HELM).get("slot7"), None, "no path is named");
    let rows = gone_rows(&m);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(matches!(&rows[0].at, At::Set { id, .. } if id == HELM));
    assert!(rows[0]
        .text
        .contains("plate_f.png is no longer in this project"));
    let (doc, notes) = export(&mut m);
    let doc = doc.expect("the other entries are written");
    assert!(
        !doc.to_string().contains(r"armor\\helm.dds"),
        "the entry is held: {doc}"
    );
    assert!(
        notes.contains("not in JSON: textures/armor/helm (slot 7: plate_f.png"),
        "{notes}"
    );
    m.set_slot_command(HELM, 7, SlotCommand::RemoveSlotKey)
        .unwrap();
    settle(&mut m);
    assert!(gone_rows(&m).is_empty());
    let (doc, notes) = export(&mut m);
    assert!(
        doc.unwrap().to_string().contains(r"armor\\helm.dds"),
        "{notes}"
    );
}

/// The other ways a texture stops being written: its set deleted (its files go to no set), its pack unmade. Undo brings
/// each back.
#[test]
fn a_deleted_set_and_an_unmade_pack_break_the_link_until_undone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (HELM, &["", "_n"], ""),
            (PLATE, &["", "_f"], ""),
            (STEEL, PARTS, ""),
        ],
    );
    pick(&mut m, HELM, 7, "textures/armor/plate_f.png");
    pick(&mut m, HELM, 8, PACK);
    let broken: [(u8, Move); 2] = [
        (
            7,
            ("plate_f.png is in no set", |m| {
                assert!(m.delete_set(PLATE));
            }),
        ),
        (
            8,
            ("textures/armor/steel", |m| {
                for tail in ["_roughness", "_ao"] {
                    m.remove_member(STEEL, &format!("{STEEL}{tail}.png"))
                        .unwrap();
                    settle(m);
                }
            }),
        ),
    ];
    for (n, (why, go)) in broken {
        let steps = m.history.undo.len();
        go(&mut m);
        settle(&mut m);
        let rows = gone_rows(&m);
        assert_eq!(rows.len(), 1, "{why}: {rows:?}");
        assert!(rows[0].text.contains(&format!("Slot {n} is")), "{rows:?}");
        assert!(rows[0].text.contains(why), "{rows:?}");
        assert_eq!(entry(&m, HELM).get(format!("slot{n}")), None);
        while m.history.undo.len() > steps {
            m.undo();
            settle(&mut m);
        }
        assert!(gone_rows(&m).is_empty(), "undone");
    }
    follows(&m, HELM, 7, "textures/armor/plate_f.png", "undone");
    follows(&m, HELM, 8, PACK, "undone");
}

/// Two files written to one game path: a typed path could mean either, so it follows neither; a pick knows which.
#[test]
fn a_typed_path_two_files_share_stays_text_and_a_pick_names_its_own() {
    let (east, west) = ("east/textures/p/plain", "west/textures/p/plain");
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (HELM, &["", "_n"], ""),
            // With no entry their files stay under their own mod.
            (east, &["_f"], "match1 = \"\""),
            (west, &["_f"], "match1 = \"\""),
        ],
    );
    let (e, w) = (format!("{east}_f.png"), format!("{west}_f.png"));
    let path = game(&m, &e);
    assert_eq!(path, game(&m, &w), "premise");
    type_path(&mut m, HELM, 7, &path);
    assert!(!m.sets_doc.as_ref().unwrap().text().contains("slot_links"));
    pick(&mut m, HELM, 7, &w);
    assert_eq!(view(&m, HELM).linked[&7].item.as_deref(), Some(&*w));
}

/// Note RG4: a slot write waits for the settled plan, is one undo step with its texture, and is none when it changes
/// nothing; both survive a save. A pinned slot refuses another choice and still follows.
#[test]
fn a_slot_write_is_one_step_on_a_settled_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    let text = |m: &AppModel| m.sets_doc.as_ref().unwrap().text();
    borrow(&mut m, STEEL, 1, Some(PLATE));
    let under = game(&m, PACK);
    m.hold_plan_results = true;
    m.edit_docs("Unborrow", None, true, |_, s| s.set_borrow(STEEL, 1, None));
    assert!(m.full_plan_pending(), "premise: a plan is out");
    let (before, steps) = (text(&m), m.history.undo.len());
    let why = m
        .set_slot_command(STEEL, 8, SlotCommand::Path(under.clone()))
        .unwrap_err();
    assert!(why.contains("still planning"), "{why}");
    m.set_json_value(STEEL, "slot8", Some(json!(under)));
    m.set_json_values(
        STEEL,
        vec![
            ("slot8".into(), Some(json!(under))),
            ("specular_level".into(), Some(json!(0.06))),
        ],
    );
    assert_eq!((text(&m), m.history.undo.len()), (before.clone(), steps));
    assert!(
        m.status_line.contains("still planning"),
        "{}",
        m.status_line
    );
    m.hold_plan_results = false;
    for x in m.take_held() {
        m.sender().send(x).unwrap();
    }
    settle(&mut m);
    pick(&mut m, STEEL, 8, PACK);
    let linked = text(&m);
    assert_eq!(m.history.undo.len(), steps + 1);
    pick(&mut m, STEEL, 8, PACK);
    let now = game(&m, PACK);
    type_path(&mut m, STEEL, 8, &now);
    assert_eq!(
        m.history.undo.len(),
        steps + 1,
        "the same texture is no edit"
    );
    m.undo();
    settle(&mut m);
    assert_eq!(text(&m), before, "one step takes the path and its texture");
    m.redo();
    settle(&mut m);
    assert_eq!(text(&m), linked);
    m.set_slot_lock(STEEL, 8, true).unwrap();
    settle(&mut m);
    assert!(m
        .set_slot_command(STEEL, 8, SlotCommand::Path("textures/x.dds".into()))
        .is_err());
    borrow(&mut m, STEEL, 1, Some(PLATE));
    follows(&m, STEEL, 8, PACK, "pinned");
    m.save().unwrap();
    let export = m.export_root();
    drop(m);
    let mut m = opened_as_the_app(d.path().to_path_buf(), export);
    follows(&m, STEEL, 8, PACK, "reopened");
    // An older version, or a hand, wrote another path: it is what the file says.
    let edited = text(&m).replacen(
        &format!("slot8 = {}", quoted(&text(&m), "slot8")),
        r"slot8 = 'textures\hand.dds'",
        1,
    );
    m.edit_docs("By hand", None, true, |_, s| s.restore(&edited));
    settle(&mut m);
    assert!(
        text(&m).contains("slot_links"),
        "premise: the stale line stays"
    );
    assert_eq!(entry(&m, STEEL)["slot8"], json!(r"textures\hand.dds"));
}

/// The TOML text of the value of the first `key = …` line.
fn quoted(text: &str, key: &str) -> String {
    let line = text
        .lines()
        .find_map(|l| l.strip_prefix(&format!("{key} = ")));
    line.unwrap_or_else(|| panic!("{key} in {text}"))
        .to_string()
}

/// A raw map that only feeds a packed output is written nowhere, a re-encoded DDS as little as an image: no menu offers
/// it, its path follows nothing, and a slot that followed a file which becomes one is broken.
#[test]
fn a_raw_map_is_no_file_to_link_to() {
    use engine::policy::JobStatus;
    const RAW: &str = "textures/armor/steel_roughness.dds";
    let d = tempfile::tempdir().unwrap();
    bc1_dds(&d.path().join(RAW));
    let toml = format!("[files.\"{RAW}\"]\nreencode = true\nsubtype = \"pbr_emissive\"\n");
    std::fs::write(d.path().join("sdc.toml"), toml).unwrap();
    let mut m = cape_project(
        d.path(),
        &[(STEEL, &["", "_n"], ""), (HELM, &["", "_n"], "")],
    );
    let at = game(&m, RAW);
    pick(&mut m, HELM, 8, RAW);
    follows(&m, HELM, 8, RAW, "a file of its own type");
    m.clear_field(RAW, "subtype");
    settle(&mut m);
    let job = m.item(RAW).unwrap().job.as_ref().unwrap();
    assert!(
        matches!(job.status, JobStatus::PackingInput { .. }),
        "premise: {:?}",
        job.status
    );
    let l = view(&m, HELM).linked[&8].clone();
    assert!(l.broken.is_some(), "it is written nowhere: {l:?}");
    assert_eq!(gone_rows(&m).len(), 1);
    let own = own_links(&m, STEEL, SlotKind::Subsurface);
    let labels: Vec<_> = own.iter().map(|(l, ..)| l.as_str()).collect();
    assert_eq!(labels, ["steel.dds", "steel_n.dds"]);
    m.set_slot_command(HELM, 8, SlotCommand::RemoveSlotKey)
        .unwrap();
    settle(&mut m);
    type_path(&mut m, HELM, 8, &at);
    assert!(!m.sets_doc.as_ref().unwrap().text().contains("slot_links"));
    let l = view(&m, HELM).linked[&8].clone();
    assert_eq!(l.item, None, "text, no file of the project: {l:?}");
}

/// Fuzz switched on by hand, and its linked file removed: the set's own entry is held with its reason, and nothing else
/// of the export is.
#[test]
fn a_broken_fuzz_link_holds_no_other_entry() {
    const FUZZ: &str = "textures/armor/plate_f.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (HELM, &["", "_n"], ""),
            (PLATE, &["", "_f"], ""),
            (STEEL, &["", "_n"], ""),
        ],
    );
    pick(&mut m, HELM, 7, FUZZ);
    let on = ["fuzz_on", "fuzz.texture"].map(|k| (k.to_string(), Some(json!(true))));
    m.set_json_values(HELM, on.to_vec());
    settle(&mut m);
    std::fs::remove_file(d.path().join(FUZZ)).unwrap();
    m.replan();
    settle(&mut m);
    assert_eq!(gone_rows(&m).len(), 1, "premise");
    let (doc, notes) = export(&mut m);
    let doc = doc.unwrap_or_else(|| panic!("nothing was exported: {:?} {notes}", block_texts(&m)));
    let has = |f: &str| {
        let all = doc["entries"].as_array().unwrap();
        all.iter().any(|e| e["match1"] == format!(r"armor\{f}.dds"))
    };
    assert_eq!((has("steel"), has("helm")), (true, false), "{doc}");
    assert!(
        notes.contains("not in JSON: textures/armor/helm (slot 7: plate_f.png"),
        "{notes}"
    );
}

/// A followed file fills the slot it is put in, one that has no slot of its own too (a complex `_m`): the slot's feature
/// goes on as for a file of the slot's kind. A setting made by hand stays, and a path that follows nothing (an older
/// project's) gives no feature it did not give before.
#[test]
fn a_followed_file_without_a_slot_turns_the_slots_feature_on() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[(HELM, &["", "_n"], ""), (STEEL, &["", "_n", "_m"], "")],
    );
    let mask = format!("{STEEL}_m.png");
    m.decide(
        &mask,
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::ComplexMaterial),
    );
    settle(&mut m);
    let sub = |m: &AppModel| entry(m, HELM).get("subsurface").cloned();
    assert_eq!(sub(&m), None, "premise");
    pick(&mut m, HELM, 8, &mask);
    assert_eq!(sub(&m), Some(json!(true)));
    m.set_json_value(HELM, "subsurface", Some(json!(false)));
    settle(&mut m);
    assert_ne!(sub(&m), Some(json!(true)), "switched off by hand");
    m.undo();
    m.undo();
    settle(&mut m);
    let plain = entry(&m, HELM);
    pick(&mut m, HELM, 5, &mask);
    let mut five = entry(&m, HELM);
    five.as_object_mut().unwrap().remove("slot5").unwrap();
    assert_eq!(five, plain, "slot 5 has no feature");
    m.undo();
    settle(&mut m);
    let at = game(&m, &mask);
    m.edit_docs("An older project", None, false, |_, s| {
        s.set_value(HELM, "slot8", Some(json!(at)))
    });
    settle(&mut m);
    assert_eq!(sub(&m), None, "a path that follows nothing");
}

/// The keys of the project are folded once per build of the views, however many slots follow a file that is gone.
#[test]
fn many_slots_that_follow_a_missing_file_fold_the_keys_once() {
    let d = tempfile::tempdir().unwrap();
    let ids: Vec<String> = (0..6).map(|i| format!("textures/kit/s{i}")).collect();
    let gone = "slot2 = 'textures\\kit\\gone_n.dds'\n[sets.slot_links]\n\
                slot2 = { file = \"textures/kit/GONE_n.png\", path = 'textures\\kit\\gone_n.dds' }";
    let sets: Vec<(&str, &[&str], &str)> = ids.iter().map(|id| (&**id, &[""][..], gone)).collect();
    let mut m = cape_project(d.path(), &sets);
    let folded = || sdc_gui::model::txst_map::KEYS_FOLDED.with(std::cell::Cell::get);
    m.invalidate_views();
    let before = folded();
    assert_eq!(gone_rows(&m).len(), ids.len(), "premise");
    assert_eq!(folded() - before, m.items.len() as u64);
}

/// A hand-written `slot_links` that is no table: the slot can't store what it follows, so it takes no file at all, on
/// every way to write it. Nothing changes, and no undo step is made; what needs no such line still works.
#[test]
fn a_slot_is_refused_when_its_texture_cannot_be_stored() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (HELM, &["", "_n"], "slot_links = false"),
            (PLATE, &["", "_n"], ""),
        ],
    );
    let file = format!("{PLATE}_n.png");
    let at = game(&m, &file);
    let state = |m: &AppModel| (m.sets_doc.as_ref().unwrap().text(), m.history.undo.len());
    let before = state(&m);
    let link = MenuAction::SlotLink {
        set: HELM.into(),
        n: 8,
        item: file.clone(),
    };
    let why = m.run_menu(link).expect("refused");
    assert!(why.contains("slot_links"), "{why}");
    let typed = m.set_slot_command(HELM, 8, SlotCommand::Path(at.clone()));
    assert_eq!(typed, Err(why.clone()));
    m.set_json_value(HELM, "slot8", Some(json!(at)));
    assert_eq!(m.status_line, why);
    m.status_line.clear();
    m.set_json_values(
        HELM,
        vec![
            ("specular_level".into(), Some(json!(0.06))),
            ("slot8".into(), Some(json!(at))),
        ],
    );
    assert_eq!(m.status_line, why);
    assert_eq!(state(&m), before, "nothing changed");
    type_path(&mut m, HELM, 8, r"textures\othermod\x.dds");
    m.set_slot_command(HELM, 8, SlotCommand::RemoveSlotKey)
        .unwrap();
}

// ---- Linking to a file of the set, and the right path offered (RG6, RG7) ----

fn harness(mut m: AppModel, set: &str) -> Harness<'static, AppModel> {
    let key = view(&m, set).key;
    m.select_set(&key);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 1200.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h
}

const OWN: &str = "Link to a file in this set";

/// The entries of **Link to a file in this set** on slot `kind` of `set`: label, reason, action.
fn own_links(m: &AppModel, set: &str, kind: SlotKind) -> Vec<(String, Option<String>, MenuAction)> {
    let menu = m.slot_menu(set, kind);
    let at = menu.iter().position(|e| e.label == OWN);
    let rest = menu.into_iter().skip(at.expect("the header") + 1);
    rest.take_while(|e| e.label.ends_with(".dds"))
        .map(|e| (e.label, e.disabled, e.action))
        .collect()
}

/// Any file this set writes can fill any game slot: another kind's, a file displaced from its slot (`_cnr` beside `_f`)
/// and one that has no slot (a complex `_m`). A map that is packed away is no file.
#[test]
fn a_slot_links_to_any_file_its_own_set_writes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[(STEEL, &["_n", "_roughness", "_ao", "_f", "_cnr", "_m"], "")],
    );
    m.decide(
        &format!("{STEEL}_m.png"),
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::ComplexMaterial),
    );
    settle(&mut m);
    let labels = |m: &AppModel| {
        let of = |(l, ..): (String, Option<String>, MenuAction)| l;
        let mut all: Vec<_> = own_links(m, STEEL, SlotKind::Subsurface)
            .into_iter()
            .map(of)
            .collect();
        all.sort();
        all
    };
    let want = ["_cnr", "_f", "_m", "_n", "_rmaos"].map(|t| format!("steel{t}.dds"));
    assert_eq!(labels(&m), want);
    m.hold_plan_results = true;
    m.edit_docs("Rename", None, true, |_, s| {
        s.set_value(STEEL, "rename", Some(json!("iron")))
    });
    let rows = own_links(&m, STEEL, SlotKind::Subsurface);
    assert_eq!(rows.len(), want.len());
    assert!(rows.iter().all(|r| r.1.is_some()), "planning: {rows:?}");
    m.hold_plan_results = false;
    for x in m.take_held() {
        m.sender().send(x).unwrap();
    }
    settle(&mut m);
    for (label, off, action) in own_links(&m, STEEL, SlotKind::Subsurface) {
        assert_eq!(off, None, "{label}");
        assert_eq!(m.run_menu(action), None);
        settle(&mut m);
        let l = view(&m, STEEL).linked[&8].clone();
        assert!(l.path.ends_with(&label), "{label}: {l:?}");
        follows(&m, STEEL, 8, &l.item.unwrap(), &label);
    }
    // The one link that is no other set's says so, in a row of its own kind.
    let pack = pack_of(&m, STEEL);
    pick(&mut m, STEEL, 8, &pack);
    let h = harness(m, STEEL);
    h.get_by_label_contains("iron_rmaos.dds · from this set");
}

/// With no other file to link to, the entry is off with its reason.
#[test]
fn a_set_that_writes_nothing_offers_no_own_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(d.path(), &[(HELM, &[""], ""), (STEEL, &["_f"], "")]);
    m.remove_member(STEEL, &format!("{STEEL}_f.png")).unwrap();
    settle(&mut m);
    let menu = m.slot_menu(STEEL, SlotKind::Subsurface);
    let e = menu.iter().find(|e| e.label == OWN).expect("the header");
    assert_eq!(e.disabled.as_deref(), Some("this set writes no file"));
}

/// Where `STEEL`'s RMAOS is not (it was, before Note RL), and where it is.
pub(crate) const WRONG: &str = r"textures\armor\steel_rmaos.dds";
pub(crate) const RIGHT: &str = r"textures\pbr\armor\steel_rmaos.dds";

/// The unanswered rows about a slot path that may have no file.
fn path_rows(m: &AppModel) -> Vec<Problem> {
    let of = |p: &&Problem| {
        let code = p.mark.as_ref().map(|k| k.code.as_str());
        code == Some(kind::SLOT_PATH_MISSING) && !p.intended
    };
    problems(m).iter().filter(of).cloned().collect()
}

/// The rows about a slot path that a scan and the disk have no file at.
pub(crate) fn no_file_rows(m: &AppModel) -> Vec<String> {
    let rows = says(m).into_iter();
    rows.filter(|t| t.contains(": no file at ")).collect()
}

/// `no_file_rows` of sets the export writes an entry for: those, and no other row of their kind, are what it asks and
/// waits for.
fn asked_rows(m: &AppModel) -> Vec<String> {
    let rows = no_file_rows(m);
    let asks = export_asks(m).into_iter().map(|a| a.text);
    let asks: Vec<String> = asks.filter(|t| t.contains("PGPatcher skips")).collect();
    assert_eq!(asks, rows, "the export asks what Problems says");
    let waits = m.review_gate().is_err_and(|why| why == ASKS);
    assert_eq!(waits, rows.len() == 1, "{:?}", m.review_gate());
    rows
}

/// Why Review's Export is off while one slot path has no answer.
const ASKS: &str = "Answer 1 slot path question first";

/// What a row says of `WRONG` in slot 8 with the scan database in `dir`.
pub(crate) fn no_file(dir: &Path) -> String {
    no_file_in(8, dir)
}

fn no_file_in(n: u8, dir: &Path) -> String {
    let at = std::fs::metadata(dir.join("scan.db")).unwrap();
    let at = at.modified().unwrap();
    let at = vfs::fmt::local_date_time(at).unwrap();
    let date = at.split(' ').next().unwrap();
    format!(
        "Slot {n}: no file at {WRONG}. The scan of {date} knows none, and PGPatcher skips a mesh when one texture is missing. This project writes steel_rmaos.dds at {RIGHT}."
    )
}

/// What a row says of `WRONG` in slot 8 when the other mods were not looked through.
pub(crate) fn unchecked() -> String {
    format!(
        "Slot 8 names {WRONG}, which wasn't checked against the other mods. PGPatcher skips a mesh when one texture is missing. This project writes steel_rmaos.dds at {RIGHT}."
    )
}

fn says(m: &AppModel) -> Vec<String> {
    path_rows(m).into_iter().map(|p| p.text).collect()
}

/// One texture of a scan: its path, the folder or archive that has it, and whether that is a BSA.
pub(crate) type Scanned<'a> = (&'a str, &'a Path, bool);

/// A scan of a game (`game`: with the base game's own archive) that found `textures` and could read everything.
pub(crate) fn scan(m: &mut AppModel, dir: &Path, game: bool, textures: &[Scanned]) {
    store_scan(m, dir, game, textures);
    scan_ended(m, dir, &report(&[]));
}

/// A finished scan's report that lists `problems`: where, and what.
fn report(problems: &[(&str, &str)]) -> modscan::scan::Report {
    let of = |(at, what): &(&str, &str)| (at.to_string(), what.to_string());
    modscan::scan::Report {
        problems: problems.iter().map(of).collect(),
        ..Default::default()
    }
}

/// The Meshes view's scan ended with `report`, in this session, over what the database at `dir` holds.
fn scan_ended(m: &mut AppModel, dir: &Path, report: &modscan::scan::Report) {
    let db = Some(dir.join("scan.db"));
    let mut meshes = sdc_gui::model::meshes::MeshesModel::new(db, Default::default());
    (meshes.scan_completed, meshes.report) = (true, Some(report.clone()));
    m.scan_started();
    m.mesh_scan_finished(&meshes);
    drop(meshes);
    m.poll();
    settle(m);
}

/// What a scan leaves in the database, with no scan in this session.
pub(crate) fn store_scan(m: &mut AppModel, dir: &Path, game: bool, textures: &[Scanned]) {
    use modscan::store::{OriginSpec, Store, KIND_BSA, KIND_MOD};
    // Drops the frame's open database, as the app's next frame does.
    m.poll();
    let db = dir.join("scan.db");
    let mut s = Store::open(&db).unwrap();
    s.begin_scan().unwrap();
    let archive = dir.join("Base - Textures.bsa");
    let base = [("textures/base/only.dds", archive.as_path(), true)];
    let base = if game { &base[..] } else { &[] };
    let mut won = std::collections::HashMap::new();
    for (path, root, bsa) in base.iter().chain(textures) {
        let origin = s
            .upsert_origin(&OriginSpec {
                kind: if *bsa { KIND_BSA } else { KIND_MOD },
                name: root.file_name().unwrap().to_string_lossy().into_owned(),
                root: root.to_string_lossy().into_owned(),
                parent: None,
                priority: 0,
                derived_by: None,
                derived_state: None,
            })
            .unwrap();
        won.insert(s.path_ids(&[*path]).unwrap()[0], (origin, 1));
    }
    s.set_textures(&won).unwrap();
    drop(s);
    m.scan_db = Some(db);
    m.poll();
    settle(m);
}

/// A path that was wrong from the start. With no scan nobody knows whether another mod has the file: Problems says so,
/// the export doesn't wait, and the JSON keeps the path until **Use {path}**, one undo step.
#[test]
fn a_path_typed_wrong_is_offered_the_one_file_of_that_name() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    assert_eq!(entry(&m, STEEL)["slot8"], json!(WRONG), "never rewritten");
    assert_eq!(asked_rows(&m), [""; 0]);
    assert_eq!(says(&m), [unchecked()]);
    assert!(m.review_gate().is_ok(), "{:?}", m.review_gate());
    let steps = m.history.undo.len();
    let mut h = harness(m, STEEL);
    h.get_by_label(&format!("This project writes steel_rmaos.dds at {RIGHT}."));
    h.get_by_label(&format!("Use {RIGHT}")).click();
    h.run();
    let m = h.state_mut();
    settle(m);
    follows(m, STEEL, 8, PACK, "used");
    assert_eq!(m.history.undo.len(), steps + 1);
    m.undo();
    settle(m);
    assert_eq!(entry(m, STEEL)["slot8"], json!(WRONG));
    m.redo();
    settle(m);
    let (doc, notes) = export(m);
    let doc = doc.unwrap_or_else(|| panic!("no JSON: {notes}"));
    let six = on_disk(m, &doc, r"armor\steel.dds", 6);
    assert_eq!(on_disk(m, &doc, r"armor\steel.dds", 8), six, "one file");
}

/// One missing path in two slots of a set makes two rows, and each says which slot its buttons are for.
#[test]
fn two_slots_with_one_missing_path_have_two_rows() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    for n in [7, 8] {
        type_path(&mut m, STEEL, n, WRONG);
    }
    store_scan(&mut m, d.path(), true, &[]);
    assert_eq!(says(&m), [7, 8].map(|n| no_file_in(n, d.path())));
}

/// Two files of that name: neither is offered, scan or not.
#[test]
fn a_path_two_files_could_mean_offers_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (STEEL, PARTS, ""),
            ("textures/kit/steel", PARTS, ""),
            (HELM, &[""], ""),
        ],
    );
    type_path(&mut m, HELM, 8, WRONG);
    scan(&mut m, d.path(), true, &[]);
    assert_eq!(asked_rows(&m), [""; 0]);
    let h = harness(m, HELM);
    assert!(h.query_by_label_contains("This project writes").is_none());
}

/// The warning needs proof: a finished scan of a game that has no such file, and none in the export.
#[test]
fn a_path_nothing_is_at_is_a_warning_only_with_proof() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    let wrong = WRONG.replace('\\', "/");
    let other = d.path().join("mods/Other");
    let bsa = d.path().join("Other.bsa");
    let rows = |m: &mut AppModel, game: bool, textures: &[Scanned]| {
        scan(m, d.path(), game, textures);
        asked_rows(m)
    };
    assert_eq!(rows(&mut m, true, &[]), [no_file(d.path())]);
    assert_eq!(rows(&mut m, true, &[(&wrong, &bsa, true)]), [""; 0]);
    std::fs::create_dir_all(other.join("textures/armor")).unwrap();
    std::fs::write(other.join(&wrong), b"theirs").unwrap();
    assert_eq!(rows(&mut m, true, &[(&wrong, &other, false)]), [""; 0]);
    let h = harness(m, STEEL);
    assert!(
        h.query_by_label_contains("This project writes").is_none(),
        "another mod's file is what the path means"
    );
    assert_eq!(says(h.state()), [""; 0]);
    drop(h);
    let e = tempfile::tempdir().unwrap();
    let mut m = eye(e.path());
    type_path(&mut m, STEEL, 8, WRONG);
    // The scanned copy was this project's own file, and is gone since.
    let gone = d.path().join("mods/Gone");
    let of = |m: &mut AppModel, game: bool, textures: &[Scanned]| {
        scan(m, e.path(), game, textures);
        (asked_rows(m).len(), says(m))
    };
    let (n, lost) = of(&mut m, true, &[(&wrong, &gone, false)]);
    assert!(
        n == 1 && lost[0].contains("is gone, and PGPatcher"),
        "{lost:?}"
    );
    let open = (0, vec![unchecked()]);
    assert_eq!(of(&mut m, false, &[(&wrong, &gone, false)]), open);
    let empty = d.path().join("mods/Empty");
    let elsewhere = [("textures/x.dds", empty.as_path(), false)];
    assert_eq!(of(&mut m, false, &elsewhere), open, "one folder's scan");
    let warned = (1, vec![no_file(e.path())]);
    assert_eq!(of(&mut m, true, &[]), warned);
    m.scan_store_unsettled = true;
    settle(&mut m);
    assert_eq!((asked_rows(&m).len(), says(&m)), open, "a scan is running");
    m.scan_store_unsettled = false;
    settle(&mut m);
    assert_eq!((asked_rows(&m).len(), says(&m)), warned);
    // The row says it as a warning, and Problems has the button.
    let mut h = harness(m, STEEL);
    h.get_by_label(&format!("No file at {WRONG}."));
    h.get_by_label(&format!("This project writes steel_rmaos.dds at {RIGHT}."));
    let m = h.state_mut();
    m.show_tab(BottomTab::Problems);
    h.run();
    let named = format!("Use {RIGHT} for slot 8 of {STEEL}");
    h.get_by_label(&named).click();
    h.run();
    settle(h.state_mut());
    follows(h.state(), STEEL, 8, PACK, "used from Problems");
}

/// A reader that still has the database open when a scan ends (the path pickers' own, say) keeps SQLite from writing the
/// scan into the file itself, whose date and size stay. What the scan found shows all the same.
#[test]
fn a_scan_that_ends_beside_an_open_reader_is_seen() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    scan(&mut m, d.path(), true, &[]);
    assert_eq!(asked_rows(&m).len(), 1, "nobody has the file");
    let db = d.path().join("scan.db");
    let reader = modscan::store::Store::open_read_only(&db).unwrap();
    let file = || std::fs::metadata(&db).unwrap();
    let before = (file().modified().unwrap(), file().len());
    let (wrong, bsa) = (WRONG.replace('\\', "/"), d.path().join("Other.bsa"));
    scan(&mut m, d.path(), true, &[(&wrong, &bsa, true)]);
    let after = (file().modified().unwrap(), file().len());
    assert_eq!(after, before, "premise: the scan is beside the file");
    assert_eq!(asked_rows(&m), [""; 0], "an archive has it");
    drop(reader);
}

/// Note RL5: a scan left something out, or was made in an earlier session, which can't say so any more: both are asked
/// about. A scan that stopped before it touched the database leaves the one before it standing.
#[test]
fn a_scan_with_gaps_and_an_old_one_ask_alike() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    store_scan(&mut m, d.path(), true, &[]);
    assert_eq!(asked_rows(&m), [no_file(d.path())], "an earlier session's");
    let gap = [(r"C:\game\Data\Other.bsa", "in use")];
    scan_ended(&mut m, d.path(), &report(&gap));
    assert_eq!(asked_rows(&m), [no_file(d.path())], "one with a gap");
    let mut paused = sdc_gui::model::meshes::MeshesModel::new(None, Default::default());
    paused.store_untouched = true;
    m.scan_started();
    m.mesh_scan_finished(&paused);
    settle(&mut m);
    assert_eq!(asked_rows(&m), [no_file(d.path())], "one that stopped");
}

/// Note RL5: with a scan of an earlier session alone, the export waits for an answer, on every way in and with **Export
/// without review** on or off. Both answers let it through.
#[test]
fn an_old_scan_without_the_file_stops_the_export_until_it_is_answered() {
    for (skip_review, take_it) in [(false, true), (false, false), (true, true), (true, false)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = eye(d.path());
        m.set_export_without_review(skip_review);
        type_path(&mut m, STEEL, 8, WRONG);
        store_scan(&mut m, d.path(), true, &[]);
        assert_eq!(asked_rows(&m), [no_file(d.path())]);
        let steel = view(&m, STEEL).key;
        let counted = flagged(&m).ready_rows;
        let ways: [fn(&mut AppModel, String); 3] = [
            |m, _| m.header_export_clicked(),
            |m, _| m.export_clicked(),
            |m, steel| m.export_sets([steel].into(), "Export set".into()),
        ];
        for way in ways {
            way(&mut m, steel.clone());
            assert!(m.review.is_some(), "the question is shown in Review");
            m.export_from_review();
            settle(&mut m);
            assert!(m.export.summary.is_none(), "nothing is written");
            m.close_review();
        }
        let row = path_rows(&m).remove(0);
        if take_it {
            let Some(sdc_gui::model::bottom::Fix::UsePath(set, n, offer, _)) = row.fix else {
                panic!("{:?}", row.fix)
            };
            assert_eq!(m.run_menu(MenuAction::UsePath { set, n, offer }), None);
        } else {
            m.mark_intended(row.mark.unwrap(), true, "the row");
        }
        settle(&mut m);
        assert_eq!(asked_rows(&m), [""; 0]);
        assert_eq!(says(&m), [""; 0]);
        assert_eq!(flagged(&m).ready_rows, counted - 1, "it counted");
        let (doc, notes) = export(&mut m);
        let doc = doc.unwrap_or_else(|| panic!("no JSON: {notes}"));
        if take_it {
            on_disk(&m, &doc, r"armor\steel.dds", 8);
            follows(&m, STEEL, 8, PACK, "used");
        } else {
            assert_eq!(entry(&m, STEEL)["slot8"], json!(WRONG), "kept as typed");
        }
    }
}

/// An answer belongs to the slot and its exact path: another scan leaves it, and another path takes it away in the same
/// step, so the old path is asked about again when it comes back, by hand and not by Undo.
#[test]
fn an_answer_holds_for_its_path_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    assert_eq!(says(&m), [unchecked()]);
    store_scan(&mut m, d.path(), true, &[]);
    let mark = path_rows(&m).remove(0).mark.unwrap();
    m.mark_intended(mark, true, "the row");
    settle(&mut m);
    assert_eq!(asked_rows(&m), [""; 0]);
    let before = no_file(d.path());
    m.poll();
    let db = std::fs::File::options()
        .append(true)
        .open(d.path().join("scan.db"));
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    db.unwrap().set_modified(old).unwrap();
    settle(&mut m);
    assert_ne!(
        no_file(d.path()),
        before,
        "premise: the sentence is another"
    );
    assert!(no_file(d.path()).contains("The scan of 2020-09-1"));
    assert_eq!(asked_rows(&m), [""; 0], "answered for any scan");
    type_path(&mut m, STEEL, 7, r"textures\black.dds");
    assert_eq!(asked_rows(&m), [""; 0], "another slot");
    let steps = m.history.undo.len();
    type_path(&mut m, STEEL, 8, r"textures\kit\steel_rmaos.dds");
    assert_eq!(m.history.undo.len(), steps + 1);
    assert_eq!(asked_rows(&m).len(), 1, "another path is asked about");
    m.undo();
    settle(&mut m);
    assert_eq!(asked_rows(&m), [""; 0], "the path and its answer are back");
    m.redo();
    settle(&mut m);
    m.save().unwrap();
    m.reload_documents();
    settle(&mut m);
    type_path(&mut m, STEEL, 8, WRONG);
    assert_eq!(asked_rows(&m).len(), 1, "typed again, asked again");
}

/// Two folders whose names differ in their inner spaces alone are two paths, and the answer names one of them.
#[test]
fn an_answer_names_the_exact_path() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, r"textures\old kit\steel_rmaos.dds");
    store_scan(&mut m, d.path(), true, &[]);
    let mark = path_rows(&m).remove(0).mark.unwrap();
    type_path(&mut m, STEEL, 8, r"textures\old  kit\steel_rmaos.dds");
    m.mark_intended(mark, true, "a row drawn before");
    settle(&mut m);
    assert_eq!(asked_rows(&m).len(), 1);
}

/// An MO2 instance in `dir` whose profile lists `modlist`, as the Meshes view keeps it.
fn mo2(dir: &Path, modlist: &str) -> sdc_gui::settings::MeshesSettings {
    let game = dir.join("Game").display().to_string().replace('\\', "\\\\");
    let profile = dir.join("profiles/Default");
    for folder in ["Game/Data", "mods", "overwrite", "profiles/Default"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
    }
    let ini = format!("[General]\ngamePath=@ByteArray({game})\n");
    std::fs::write(dir.join("ModOrganizer.ini"), ini).unwrap();
    std::fs::write(profile.join("modlist.txt"), modlist).unwrap();
    sdc_gui::settings::MeshesSettings {
        instance: Some(dir.into()),
        profile: Some("Default".into()),
        folder: None,
    }
}

/// What an old scan can't know is looked up on disk: the file is in a mod folder it lists by now, in one added to the
/// instance since, or in the game's own folder. A mod that is switched off gives the game nothing.
#[test]
fn a_file_put_in_a_mod_since_the_scan_is_found() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    let inst = d.path().join("mo2");
    let listed = inst.join("mods/Listed");
    let wrong = WRONG.replace('\\', "/");
    m.settings.meshes = mo2(&inst, "+Added\n-Off\n+Listed\n");
    store_scan(
        &mut m,
        d.path(),
        true,
        &[("textures/x.dds", &listed, false)],
    );
    for (folder, found) in [
        ("mods/Listed", true),
        ("mods/Added", true),
        ("Game/Data", true),
        ("overwrite", true),
        ("mods/Off", false),
    ] {
        let file = inst.join(folder).join(&wrong);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        m.replan();
        settle(&mut m);
        assert_eq!(asked_rows(&m).len(), 1, "{folder}: the folder alone");
        std::fs::write(&file, b"theirs").unwrap();
        m.replan();
        settle(&mut m);
        assert_eq!(says(&m).is_empty(), found, "{folder}: {:?}", says(&m));
        std::fs::remove_file(&file).unwrap();
    }
}

/// A folder that can't be read is no proof, so the export doesn't wait: a drive that isn't there, and a profile whose
/// mod list can't be read.
#[test]
fn a_folder_that_cannot_be_read_leaves_the_path_unchecked() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    let unplugged = d.path().join("drive/mods/Listed");
    let listed = [("textures/x.dds", unplugged.as_path(), false)];
    store_scan(&mut m, d.path(), true, &listed);
    assert_eq!((asked_rows(&m).len(), says(&m)), (0, vec![unchecked()]));
    std::fs::create_dir_all(unplugged.parent().unwrap()).unwrap();
    m.replan();
    settle(&mut m);
    assert_eq!(says(&m), [no_file(d.path())], "the mod alone is gone");
    m.settings.meshes = mo2(&d.path().join("mo2"), "");
    settle(&mut m);
    assert_eq!(says(&m), [no_file(d.path())]);
    m.settings.meshes.profile = Some("Gone".into());
    settle(&mut m);
    assert_eq!((asked_rows(&m).len(), says(&m)), (0, vec![unchecked()]));
    assert!(m.review_gate().is_ok(), "{:?}", m.review_gate());
}

/// Why an export waits while the look on disk is out.
const LOOKING: &str = "Looking for the files of the slot paths";

/// `eye` with `WRONG` typed in slot 8 of STEEL, a scan that knows no such file, and one put into a scanned mod since:
/// the look finds it, so there is no row. Returns that file, and the folder of the mod, which is outside the project.
fn found_since(dir: &Path) -> (AppModel, std::path::PathBuf, tempfile::TempDir) {
    let mut m = eye(dir);
    let mods = tempfile::tempdir().unwrap();
    let listed = mods.path().join("Listed");
    let file = listed.join(WRONG.replace('\\', "/"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"theirs").unwrap();
    type_path(&mut m, STEEL, 8, WRONG);
    store_scan(&mut m, dir, true, &[("textures/x.dds", &listed, false)]);
    assert_eq!(asked_rows(&m), [""; 0], "premise: another mod has it");
    (m, file, mods)
}

/// The full plan lands, and nothing after it.
fn plan_lands(m: &mut AppModel) {
    until(m, "the plan", |m| !m.full_plan_pending());
}

/// Note RL11: an export clicked while a plan runs waits for the look after that plan too, and goes by what that one
/// finds: a file taken away since the last look is asked about, and one still there lets the export run by itself.
#[test]
fn a_queued_export_goes_by_the_look_after_its_plan() {
    for (gone, header) in [(true, true), (true, false), (false, true), (false, false)] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, file, _mods) = found_since(d.path());
        m.set_export_without_review(true);
        settle(&mut m);
        for p in problems(&m).iter().filter(|p| p.level == Level::Warning) {
            m.mark_intended(p.mark.clone().unwrap(), true, "the row");
        }
        settle(&mut m);
        assert!(m.header_answer().now, "premise: {:?}", m.review_gate());
        if gone {
            std::fs::remove_file(&file).unwrap();
        }
        m.hold_slot_look = true;
        m.replan();
        if header {
            m.header_export_clicked();
        } else {
            m.export_clicked();
        }
        plan_lands(&mut m);
        for _ in 0..20 {
            m.poll();
        }
        assert!(m.export_queued() && m.busy(), "it waits for the look");
        assert!(m.review.is_none() && m.export.running.is_none());
        assert!(m.header_answer().now, "the button keeps its last answer");
        assert_eq!(m.review_gate(), Err(LOOKING.into()));
        m.hold_slot_look = false;
        settle(&mut m);
        let said: Vec<_> = m.messages.entries().map(|e| e.text.clone()).collect();
        let why = format!("{header} {said:?} {:?}", m.review_gate());
        assert_eq!(m.review.is_some(), gone, "{why}");
        assert_eq!(m.export.summary.is_some(), !gone, "{why}");
        assert_eq!(asked_rows(&m).len(), usize::from(gone));
    }
}

/// Note RL11: an Overwrite chosen while an export runs starts by itself, and waits for the look after that export.
#[test]
fn an_early_overwrite_goes_by_the_look_after_its_export() {
    for gone in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, file, _mods) = found_since(d.path());
        export(&mut m);
        let out = |m: &AppModel, key: String| {
            let job = m.item(&key).unwrap().job.as_ref().unwrap();
            job.output.clone()
        };
        let foreign = out(&m, format!("{PLATE}.png"));
        let held = hold(&out(&m, format!("{PLATE}_n.png")));
        std::fs::write(&foreign, FOREIGN).unwrap();
        flat_png(
            &d.path().join("textures/armor"),
            "plate_n.png",
            [90, 90, 255],
        );
        m.replan();
        settle(&mut m);
        export_through(&mut m);
        until(&mut m, "the file is listed", |m| {
            !m.export.not_written.is_empty()
        });
        tick_all(&mut m);
        m.overwrite_not_written().unwrap();
        if gone {
            std::fs::remove_file(&file).unwrap();
        }
        drop(held);
        settle(&mut m);
        let said: Vec<_> = m.messages.entries().map(|e| e.text.clone()).collect();
        assert_eq!(m.review.is_some(), gone, "{said:#?} {:?}", says(&m));
        assert_eq!(is_dds(&foreign), !gone);
        assert_eq!(read(&foreign) == FOREIGN, gone, "kept until it is answered");
        assert_eq!(asked_rows(&m).len(), usize::from(gone));
    }
}

/// Note RL11: an Export click that waits for the look says so once, whatever is planned meanwhile, and only after a wait
/// one can see. The next click says it again.
#[test]
fn an_export_that_waits_for_a_look_says_so_once() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _file, _mods) = found_since(d.path());
    let said = |m: &AppModel| {
        let text = format!(
            "Looking for the file in slot 8 of {STEEL} first; the export goes on after that"
        );
        m.messages.entries().filter(|e| e.text == text).count()
    };
    m.hold_slot_look = true;
    m.replan();
    let clicked = std::time::Instant::now();
    m.export_clicked();
    until(&mut m, "the message", |m| said(m) > 0);
    assert!(clicked.elapsed() >= std::time::Duration::from_millis(500));
    m.replan();
    plan_lands(&mut m);
    m.poll();
    std::thread::sleep(std::time::Duration::from_millis(600));
    m.poll();
    assert_eq!(said(&m), 1);
    m.export_clicked();
    until(&mut m, "the second message", |m| said(m) > 1);
    m.hold_slot_look = false;
    settle(&mut m);
    assert!(m.export.summary.is_some());
    assert_eq!(said(&m), 2);
}

/// Note RL11: the look for a path of STEEL holds up an export of STEEL and one of the whole project, and none of PLATE.
#[test]
fn a_look_holds_up_only_the_sets_it_is_for() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    store_scan(&mut m, d.path(), true, &[]);
    m.hold_slot_look = true;
    m.set_slot_command(STEEL, 8, SlotCommand::Path(WRONG.into()))
        .unwrap();
    until(&mut m, "the look starts", |m| m.slot_looks() > 0);
    plan_lands(&mut m);
    let looking = Err(LOOKING.to_string());
    m.open_review();
    assert_eq!(m.review_gate(), looking, "the whole project");
    m.close_review();
    for (set, waits) in [(PLATE, false), (STEEL, true)] {
        let key = view(&m, set).key;
        m.export_sets([key].into(), "Export set".into());
        assert!(m.review.is_some());
        assert_eq!(m.review_gate() == looking, waits, "{set}");
        assert_eq!(m.review_gate().is_ok(), !waits, "{set}");
        m.close_review();
        m.poll();
    }
    m.hold_slot_look = false;
    settle(&mut m);
    assert_eq!(asked_rows(&m).len(), 1);
}

/// Note RL11: a look that hangs on a drive starts no second one, whatever is planned meanwhile. Its answer is to an older
/// plan, so it is dropped, and one look more is made for the newest.
#[test]
fn one_look_runs_at_a_time_and_an_old_answer_is_dropped() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, file, _mods) = found_since(d.path());
    let before = m.slot_looks();
    m.hold_slot_look = true;
    m.replan();
    until(&mut m, "the look starts", |m| m.slot_looks() > before);
    // Long enough for the look to have found the file.
    std::thread::sleep(std::time::Duration::from_millis(300));
    std::fs::remove_file(&file).unwrap();
    for _ in 0..3 {
        m.replan();
        plan_lands(&mut m);
        m.poll();
    }
    assert_eq!(m.slot_looks(), before + 1, "one at a time");
    let gates = |m: &AppModel, why: &str| {
        // The first one builds what the later ones, a frame each, only compare.
        assert_eq!(m.review_gate(), Err(why.into()));
        let read = root_reads();
        for _ in 0..5 {
            assert_eq!(m.review_gate(), Err(why.into()));
        }
        let now = root_reads();
        (now.0 - read.0, now.1 - read.1)
    };
    let waiting = gates(&m, LOOKING);
    m.hold_slot_look = false;
    m.poll();
    assert_eq!(m.review_gate(), Err(LOOKING.into()), "the old answer");
    settle(&mut m);
    assert_eq!(m.slot_looks(), before + 2);
    assert_eq!(asked_rows(&m).len(), 1);
    assert_eq!(waiting, gates(&m, ASKS), "a frame that waits costs no more");
}

/// Where `PLATE`'s normal is not. By name it comes before `WRONG`.
const PLATE_WRONG: &str = r"textures\armor\plate_n.dds";

/// `eye` with a wrong path in a slot of PLATE and of STEEL, and a scan with two mods in a folder each, `hangs` and
/// `other`, that got those files since. Returns the folder with the two.
fn on_two_disks(dir: &Path) -> (AppModel, tempfile::TempDir) {
    let mut m = eye(dir);
    let mods = tempfile::tempdir().unwrap();
    let [one, two] = ["hangs/One", "other/Two"].map(|f| mods.path().join(f));
    for (folder, path) in [(&one, PLATE_WRONG), (&two, WRONG)] {
        let file = folder.join(path.replace('\\', "/"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"theirs").unwrap();
    }
    type_path(&mut m, PLATE, 8, PLATE_WRONG);
    type_path(&mut m, STEEL, 8, WRONG);
    let scanned = [
        ("textures/x.dds", &*one, false),
        ("textures/y.dds", &*two, false),
    ];
    store_scan(&mut m, dir, true, &scanned);
    assert_eq!(says(&m), [""; 0], "premise: two mods have the files");
    (m, mods)
}

/// Note RL11: the disk with PLATE's file hangs, or the one with the MO2 instance too. STEEL's file is on another, so an
/// export of STEEL goes on, and the next one as well, for which every path is looked up again. PLATE and the whole project
/// wait until the disk answers.
#[test]
fn a_disk_that_hangs_holds_up_only_the_sets_that_need_it() {
    for with_mo2 in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, mods) = on_two_disks(d.path());
        let hangs = mods.path().join("hangs");
        if with_mo2 {
            m.settings.meshes = mo2(&hangs.join("mo2"), "");
            settle(&mut m);
        }
        let key = |m: &AppModel, set: &str| view(m, set).key;
        let looking = Err(LOOKING.to_string());
        let hung = HungDisk::at(&hangs);
        m.replan();
        plan_lands(&mut m);
        m.poll();
        hung.reached();
        for round in ["first", "after an export"] {
            m.export_sets([key(&m, STEEL)].into(), "Export set".into());
            until(&mut m, round, |m| m.review_gate().is_ok());
            m.export_from_review();
            assert!(m.export.running.is_some(), "{round}: {}", m.status_line);
            until(&mut m, "the export's end", |m| m.export.running.is_none());
            m.poll();
            m.export_sets([key(&m, PLATE)].into(), "Export set".into());
            assert_eq!(m.review_gate(), looking, "{round}: its own file");
            m.close_review();
            m.poll();
            m.open_review();
            assert_eq!(m.review_gate(), looking, "{round}: the whole project");
            m.close_review();
            m.poll();
        }
        drop(hung);
        settle(&mut m);
        assert_eq!(says(&m), [""; 0]);
        m.open_review();
        assert_ne!(m.review_gate(), looking);
    }
}

/// Note RL11: the disk with MO2's mods hangs before it says which of them are there. The game's folder and `overwrite`,
/// which no scan has seen, are on others and have the file.
#[test]
fn mods_that_hang_hold_up_no_other_folder_of_the_instance() {
    for place in ["Game/Data", "overwrite"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = eye(d.path());
        type_path(&mut m, STEEL, 8, WRONG);
        store_scan(&mut m, d.path(), true, &[]);
        assert_eq!(asked_rows(&m).len(), 1, "premise");
        let inst = d.path().join("mo2");
        let settings = mo2(&inst, "+Slow\n");
        std::fs::create_dir(inst.join("mods/Slow")).unwrap();
        let file = inst.join(place).join(WRONG.replace('\\', "/"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"theirs").unwrap();
        let hung = HungDisk::at(&inst.join("mods"));
        m.settings.meshes = settings;
        m.poll();
        hung.reached();
        until(&mut m, place, |m| {
            m.review_gate() != Err(LOOKING.to_string())
        });
        assert_eq!(asked_rows(&m), [""; 0], "{place}");
        drop(hung);
        settle(&mut m);
        assert_eq!(asked_rows(&m), [""; 0], "{place}");
    }
}

/// Note PX48: a path no scan speaks of is no question, and the command has a note about it. That one is waited for too.
#[test]
fn a_look_for_a_note_is_waited_for() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, mods) = (eye(d.path()), tempfile::tempdir().unwrap());
    type_path(&mut m, STEEL, 8, WRONG);
    let listed = mods.path().join("One");
    std::fs::create_dir(&listed).unwrap();
    store_scan(
        &mut m,
        d.path(),
        false,
        &[("textures/x.dds", &listed, false)],
    );
    assert_eq!(says(&m), [unchecked()], "premise");
    let hung = HungDisk::at(mods.path());
    m.replan();
    plan_lands(&mut m);
    m.poll();
    hung.reached();
    assert!(!m.settled());
    drop(hung);
    until(&mut m, "the note's answer", |m| m.settled());
    assert_eq!(says(&m), [unchecked()]);
}

/// A frame that waits for an answer builds no request: that reads the project's folders, however many frames pass.
#[test]
fn a_frame_that_waits_for_a_look_builds_no_request() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _file, mods) = found_since(d.path());
    let five_polls = |m: &mut AppModel| {
        let read = root_reads();
        for _ in 0..5 {
            m.poll();
        }
        let now = root_reads();
        (now.0 - read.0, now.1 - read.1)
    };
    let hung = HungDisk::at(mods.path());
    m.replan();
    plan_lands(&mut m);
    m.poll();
    hung.reached();
    let waiting = five_polls(&mut m);
    drop(hung);
    settle(&mut m);
    let settled = five_polls(&mut m);
    assert_eq!((waiting, settled), ((0, 0), (0, 0)));
}

/// An answer about a path is void once another path took its place, also when the first one comes back: the file is gone
/// by then. No plan runs in between.
#[test]
fn a_path_that_comes_back_is_looked_up_again() {
    for undone in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, file, _mods) = found_since(d.path());
        let (looks, plans) = (m.slot_looks(), m.generation());
        m.hold_slot_look = true;
        let kit = SlotCommand::Path(r"textures\kit\steel_rmaos.dds".into());
        m.set_slot_command(STEEL, 8, kit).unwrap();
        until(&mut m, "the look starts", |m| m.slot_looks() > looks);
        std::fs::remove_file(&file).unwrap();
        if undone {
            m.undo();
        } else {
            m.set_slot_command(STEEL, 8, SlotCommand::Path(WRONG.into()))
                .unwrap();
        }
        m.hold_slot_look = false;
        settle(&mut m);
        assert_eq!(m.generation() == plans, !undone, "premise: {undone}");
        assert_eq!(asked_rows(&m).len(), 1, "undone: {undone}");
    }
}

/// Note PX48: `sdc export` waits for a look that is due, also before a frame has started it. Catches a wait for the running
/// one alone.
#[test]
fn a_look_that_is_due_is_waited_for() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    store_scan(&mut m, d.path(), true, &[]);
    until(&mut m, "the first look", |m| m.settled());
    m.settings.meshes = mo2(&d.path().join("mo2"), "+Nowhere\n");
    assert!(!m.settled(), "another instance asks again");
    until(&mut m, "the second look", |m| m.settled());
}

/// A mod MO2 lists whose folder is there and can't be read may have the file: that is no proof, while one with no
/// folder at all has nothing.
#[test]
fn a_listed_mod_that_cannot_be_read_leaves_the_path_unchecked() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    store_scan(&mut m, d.path(), true, &[]);
    let inst = d.path().join("mo2");
    m.settings.meshes = mo2(&inst, "+Nowhere\n");
    settle(&mut m);
    assert_eq!(asked_rows(&m).len(), 1, "no such folder");
    // A name no file system takes: asking for it is an error, as it is for a folder that may not be opened.
    mo2(&inst, &format!("+{}\n", "x".repeat(300)));
    m.replan();
    settle(&mut m);
    assert_eq!((asked_rows(&m).len(), says(&m)), (0, vec![unchecked()]));
}

/// A file that is found settles the path, whatever else can't be read: the instance was moved, so the folders of the
/// last scan are gone, and a mod of its own has the file now.
#[test]
fn a_file_found_wins_over_a_folder_that_is_gone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    let old = d.path().join("moved/mods/Listed");
    store_scan(&mut m, d.path(), true, &[("textures/x.dds", &old, false)]);
    let inst = d.path().join("mo2");
    m.settings.meshes = mo2(&inst, "+Added\n");
    settle(&mut m);
    assert_eq!(says(&m), [unchecked()], "premise");
    let file = inst.join("mods/Added").join(WRONG.replace('\\', "/"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"theirs").unwrap();
    m.replan();
    settle(&mut m);
    assert_eq!(says(&m), [""; 0]);
}

/// NTFS keeps `\u{3c3}` and `\u{3c2}` apart, which `publish::path_key` does not: both mods are looked in.
#[test]
fn two_mods_whose_names_fold_alike_are_both_looked_in() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    store_scan(&mut m, d.path(), true, &[]);
    let inst = d.path().join("mo2");
    m.settings.meshes = mo2(&inst, "+\u{3c3}\n+\u{3c2}\n");
    for holder in ["\u{3c3}", "\u{3c2}"] {
        let of = |name: &str| inst.join("mods").join(name).join(WRONG.replace('\\', "/"));
        for name in ["\u{3c3}", "\u{3c2}"] {
            std::fs::create_dir_all(of(name).parent().unwrap()).unwrap();
        }
        std::fs::write(of(holder), b"theirs").unwrap();
        m.replan();
        settle(&mut m);
        assert_eq!(says(&m), [""; 0], "{holder}");
        std::fs::remove_file(of(holder)).unwrap();
    }
}

/// The export waits only for a set whose PGPatcher entry it writes: not for one outside the export's sets, and not for
/// one whose entry is switched off. The row stays.
#[test]
fn a_set_the_export_writes_no_entry_for_is_not_waited_for() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    store_scan(&mut m, d.path(), true, &[]);
    let plate = view(&m, PLATE).key;
    m.export_sets([plate].into(), "Export set".into());
    assert!(m.review.is_some());
    assert!(m.review_gate().is_ok(), "{:?}", m.review_gate());
    assert!(export_asks(&m).is_empty());
    assert_eq!(says(&m), [no_file(d.path())]);
    assert!(!m.header_answer().accent, "the whole project still asks");
    m.close_review();
    settle(&mut m);
    assert_eq!(asked_rows(&m).len(), 1);
    m.add_cs_block(STEEL, sdc_gui::model::cs_pbr::Kind::Txst);
    m.set_cs_statics(STEEL, Statics::Never);
    settle(&mut m);
    assert!(export_asks(&m).is_empty());
    assert!(m.review_gate().is_ok(), "{:?}", m.review_gate());
}

/// An entry the export leaves out anyway, because another slot follows a texture that is gone, is no reason to ask: the
/// row stays, and the other sets export. Unlinked, the entry is written again and the question is there.
#[test]
fn an_entry_that_is_held_already_asks_nothing() {
    let d = tempfile::tempdir().unwrap();
    let files = [
        (HELM, &["", "_n"][..], ""),
        (PLATE, &["", "_f"][..], ""),
        (STEEL, PARTS, ""),
    ];
    let mut m = cape_project(d.path(), &files);
    pick(&mut m, HELM, 7, "textures/armor/plate_f.png");
    type_path(&mut m, HELM, 8, WRONG);
    store_scan(&mut m, d.path(), true, &[]);
    assert_eq!(asked_rows(&m).len(), 1);
    std::fs::remove_file(d.path().join("textures/armor/plate_f.png")).unwrap();
    m.replan();
    settle(&mut m);
    assert_eq!(gone_rows(&m).len(), 1, "premise: the entry is held");
    assert_eq!(says(&m), [no_file(d.path())], "the row stays");
    assert!(export_asks(&m).is_empty());
    assert!(m.review_gate().is_ok(), "{:?}", m.review_gate());
    m.set_slot_command(HELM, 7, SlotCommand::RemoveSlotKey)
        .unwrap();
    settle(&mut m);
    assert_eq!(asked_rows(&m).len(), 1);
}

/// Note PY7: `B`'s own recipe is refused, so its entry is left out for sure and asks nothing. `E` borrows that file, and an
/// export without `B` would take the file of an earlier one: `E` asks. Both keep their row.
#[test]
fn a_refused_recipe_takes_the_question_from_its_own_set_alone() {
    use crate::slot_links::{B, E};
    const PATH: &str = r"textures\kit\helm_f.dds";
    let d = tempfile::tempdir().unwrap();
    let toml = "[inputs.\"textures/s/other.png\"]\nas = \"textures/b/cape.png\"\n[files.\"textures/s/cape_rmaos\"]\nmips.filter = \"box\"\n";
    std::fs::write(d.path().join("sdc.toml"), toml).unwrap();
    let sets = [
        ("textures/s/cape", &["", "_n", "_roughness"][..], ""),
        ("textures/s/other", &["", "_n"][..], ""),
        ("textures/s/stone", &["_roughness"][..], ""),
        (B, &[][..], "share = [\"textures/s/stone_roughness.png\"]"),
        (
            E,
            &["", "_n"][..],
            &format!("[sets.borrow]\nslot6 = \"{B}\""),
        ),
        (HELM, &["", "_f"][..], ""),
    ];
    let mut m = cape_project(d.path(), &sets);
    for set in [B, E] {
        type_path(&mut m, set, 8, PATH);
    }
    store_scan(&mut m, d.path(), true, &[]);
    assert_eq!(no_file_rows(&m).len(), 2, "{:?}", says(&m));
    let asks = export_asks(&m).into_iter();
    let asks = asks.filter(|a| a.text.contains("PGPatcher skips"));
    assert_eq!(asks.map(|a| a.set_id).collect::<Vec<_>>(), [E]);
}

/// As above, for a set whose first map came in with `add`: its own refused recipe takes the question from it too.
#[test]
fn a_refused_recipe_in_a_set_filled_with_add_asks_nothing() {
    use crate::slot_links::B;
    const PATH: &str = r"textures\kit\helm_f.dds";
    let d = tempfile::tempdir().unwrap();
    let toml = "[inputs.\"textures/s/other.png\"]\nas = \"textures/b/cape.png\"\n[files.\"textures/s/cape_rmaos\"]\nmips.filter = \"box\"\n";
    std::fs::write(d.path().join("sdc.toml"), toml).unwrap();
    let sets = [
        ("textures/s/cape", &["", "_n", "_roughness"][..], ""),
        ("textures/s/other", &["", "_n"][..], ""),
        ("textures/s/stone", &["_roughness"][..], ""),
        (B, &[][..], "add = [\"textures/s/stone_roughness.png\"]"),
        (HELM, &["", "_f"][..], ""),
    ];
    let mut m = cape_project(d.path(), &sets);
    type_path(&mut m, B, 8, PATH);
    store_scan(&mut m, d.path(), true, &[]);
    assert_eq!(no_file_rows(&m).len(), 1, "{:?}", says(&m));
    let asks = export_asks(&m).into_iter();
    let asks = asks.filter(|a| a.text.contains("PGPatcher skips"));
    assert_eq!(asks.map(|a| a.set_id).collect::<Vec<_>>(), [""; 0]);
    // A slot linked to that output keeps the entry held: the export writes no such file.
    pick(&mut m, B, 6, "textures/s/stone_roughness.png");
    let asks = export_asks(&m).into_iter();
    let asks = asks.filter(|a| a.text.contains("PGPatcher skips"));
    assert_eq!(asks.map(|a| a.set_id).collect::<Vec<_>>(), [""; 0]);
}

/// The rows, the asks and the gate say the same at every step of an edit, its fast plan included.
#[test]
fn the_row_and_the_question_agree_while_an_edit_lands() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    store_scan(&mut m, d.path(), true, &[]);
    let mut seen = vec![];
    for path in [WRONG, RIGHT, WRONG] {
        m.set_slot_command(STEEL, 8, SlotCommand::Path(path.into()))
            .unwrap();
        loop {
            m.poll();
            let rows = path_rows(&m);
            let asks = export_asks(&m);
            let asks: Vec<_> = asks.iter().map(|a| &a.text).collect();
            assert_eq!(asks, rows.iter().map(|p| &p.text).collect::<Vec<_>>());
            assert!(rows.is_empty() || m.review_gate().is_err());
            seen.push(rows.len());
            if !m.busy() {
                break;
            }
        }
        assert_eq!(path_rows(&m).len(), usize::from(path == WRONG));
    }
    assert!(seen.contains(&0) && seen.contains(&1), "{seen:?}");
}

/// Review shows the question with both answers, and **Use {path}** is off on a pinned slot, with the reason.
#[test]
fn review_shows_the_question_with_its_answers() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    store_scan(&mut m, d.path(), true, &[]);
    let row = format!("{STEEL}: {}", no_file(d.path()));
    let named = [
        format!("Use {RIGHT} for slot 8 of {STEEL}"),
        format!("Mark as intended: {row}"),
    ];
    m.header_export_clicked();
    let mut h = harness(m, STEEL);
    h.get_by_label(&row);
    h.get_by_label("Blockers (1)");
    h.get_by_label(ASKS);
    h.get_by_label(&named[1]).click();
    h.step();
    settle(h.state_mut());
    h.run();
    assert!(h.query_by_label(&row).is_none(), "answered");
    assert!(h.state().review.is_some() && h.state().review_gate().is_ok());
    h.state_mut().undo();
    settle(h.state_mut());
    h.state_mut().set_slot_lock(STEEL, 8, true).unwrap();
    settle(h.state_mut());
    h.run();
    let off = |h: &Harness<AppModel>, n: &str| h.get_by_label(n).accesskit_node().is_disabled();
    assert_eq!([off(&h, &named[0]), off(&h, &named[1])], [true, false]);
    h.get_by_label(&named[0]).hover();
    h.run_steps(60);
    h.get_by_label(SLOT_LOCKED);
    h.state_mut().set_slot_lock(STEEL, 8, false).unwrap();
    settle(h.state_mut());
    h.run();
    h.get_by_label(&named[0]).click();
    h.step();
    settle(h.state_mut());
    h.run();
    follows(h.state(), STEEL, 8, PACK, "used from Review");
    assert!(h.state().review_gate().is_ok());
}

/// Review pictures of the question at 1280 px, in Problems and in Review, and of the unchecked row. Needs a GPU and
/// `SDC_SHOTS_DIR`: `cargo test -p sdc-gui -p sdc --test it slot_follow::shots -- --ignored`.
#[test]
#[ignore = "needs a GPU and SDC_SHOTS_DIR"]
fn shots() {
    let Ok(out) = std::env::var("SDC_SHOTS_DIR") else {
        eprintln!("skipped: SDC_SHOTS_DIR is not set");
        return;
    };
    for state in ["problems", "review", "unchecked"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = eye(d.path());
        type_path(&mut m, STEEL, 8, WRONG);
        if state != "unchecked" {
            store_scan(&mut m, d.path(), true, &[]);
        }
        m.show_tab(BottomTab::Problems);
        if state == "review" {
            m.header_export_clicked();
        }
        let key = view(&m, STEEL).key;
        m.select_set(&key);
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
                sdc_gui::ui::bottom::restore_height(ctx, 300.0);
            })
            .with_size(egui::vec2(1280.0, 800.0))
            .with_pixels_per_point(1.0)
            .with_theme(egui::Theme::Dark)
            .wgpu()
            .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
        h.run_steps(20);
        let img = h.render().expect("render");
        img.save(Path::new(&out).join(format!("slot-path-{state}-1280.png")))
            .expect("save png");
    }
}

/// A record of the exports that can't be read proves nothing either.
#[test]
fn an_unreadable_export_record_proves_nothing_missing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    std::fs::create_dir_all(m.export_root().join("_sdc/manifest.jsonl")).unwrap();
    scan(&mut m, d.path(), true, &[]);
    assert_eq!((asked_rows(&m).len(), says(&m)), (0, vec![unchecked()]));
}

/// A project opened inside `textures` records the files it writes beside its output root by their full path. With the
/// export folder below another folder named `textures`, that path says nothing about the folders above the export: a file
/// there is not in the game, in whatever spelling the export folder is chosen by now.
#[test]
fn a_file_above_the_export_folder_answers_no_slot_path() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("mod/textures/armor");
    std::fs::create_dir_all(&root).unwrap();
    let mut m = cape_project(&root, &[("steel", PARTS, "")]);
    let out = d.path().join("textures/work/out");
    m.set_export_folder(out.clone());
    settle(&mut m);
    let (_, notes) = export(&mut m);
    assert!(
        out.join("textures/pbr/steel_rmaos.dds").is_file(),
        "{notes}"
    );
    let record = engine::manifest::Manifest::at(&out.join("textures/armor"));
    let record = record.read().unwrap();
    let whole = |e: &engine::manifest::ManifestEntry| Path::new(&e.output).is_absolute();
    assert!(record.values().any(whole), "premise: {record:?}");

    let above = d.path().join(WRONG.replace('\\', "/"));
    std::fs::create_dir_all(above.parent().unwrap()).unwrap();
    std::fs::write(above, b"no mod's").unwrap();
    type_path(&mut m, "steel", 8, WRONG);
    store_scan(&mut m, d.path(), true, &[]);
    assert_eq!(no_file_rows(&m).len(), 1, "{:?}", says(&m));
    m.set_export_folder(d.path().join("TEXTURES/Work/out"));
    settle(&mut m);
    assert_eq!(no_file_rows(&m).len(), 1, "spelled otherwise");
}

/// The files of `a_file_above_the_export_folder_answers_no_slot_path`, with a target mod that ships one of them.
#[test]
fn a_file_written_beside_the_output_root_is_listed_as_replaced() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("mod/textures/armor");
    std::fs::create_dir_all(&root).unwrap();
    let mut m = cape_project(&root, &[("steel", PARTS, "")]);
    let theirs = "textures/pbr/steel_rmaos.dds";
    let target = d.path().join("target");
    std::fs::create_dir_all(target.join("textures/pbr")).unwrap();
    std::fs::write(target.join(theirs), b"theirs").unwrap();
    m.set_target_mod(Some(target)).unwrap();
    until(&mut m, "the target mod", |m| m.target().is_some());
    for out in ["out", "textures/work/out", "TEXTURES/Work/two"] {
        let out = d.path().join(out);
        m.set_export_folder(out.clone());
        settle(&mut m);
        let (_, notes) = export(&mut m);
        assert!(out.join(theirs).is_file(), "{notes}");
        assert_eq!(m.target_replaces(&view(&m, "steel")), [theirs], "{out:?}");
    }
}

/// The export folder is a mod of the MO2 instance too, under another spelling: with the other case, through a junction, or as
/// the mod's own `textures` folder. The project's file there is not another mod's, so the path is offered the file it means.
/// A file in another mod, and one in a mod that differs from the export folder in `\u{3c3}` alone, still is.
#[test]
fn the_export_folder_as_a_mod_under_another_name_is_no_other_mod() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    store_scan(&mut m, d.path(), true, &[]);
    let inst = d.path().join("mo2");
    m.settings.meshes = mo2(&inst, "+Mine\u{3c3}\n+Mine\u{3c2}\n+Mine\n+Other\n");
    let mods = inst.join("mods");
    let at = |mod_name: &str| mods.join(mod_name).join(WRONG.replace('\\', "/"));
    for name in ["Mine", "Other", "Mine\u{3c3}", "Mine\u{3c2}"] {
        std::fs::create_dir_all(at(name).parent().unwrap()).unwrap();
    }
    let link = d.path().join("link");
    crate::command_check::dir_link(&link, &mods);
    let shown = |m: &AppModel| {
        let hints = sdc_gui::model::slot_paths::path_hints(m);
        hints
            .get(STEEL)
            .and_then(|s| s.get(&8))
            .map(|h| h.state.clone())
    };
    let ours = Some(sdc_gui::model::slot_paths::PathState::Ours);
    for export in [
        mods.join("Mine"),
        mods.join("MINE"),
        inst.join("Mods/mine/Textures"),
        link.join("Mine"),
    ] {
        let why = export.display().to_string();
        std::fs::write(at("Mine"), b"written before").unwrap();
        m.set_export_folder(export);
        settle(&mut m);
        assert_eq!(shown(&m), ours, "{why}");
        std::fs::write(at("Other"), b"theirs").unwrap();
        m.replan();
        settle(&mut m);
        assert_eq!(shown(&m), None, "{why}: another mod has it too");
        std::fs::remove_file(at("Other")).unwrap();
    }
    std::fs::remove_file(at("Mine")).unwrap();
    std::fs::write(at("Mine\u{3c2}"), b"theirs").unwrap();
    m.set_export_folder(mods.join("Mine\u{3c3}"));
    settle(&mut m);
    assert_eq!(shown(&m), None, "two folders on this disk");
}

/// **Use {path}** goes by the slot and the project alone, so the click waits for no drive: a file put back at the path
/// meanwhile, by hand or in a mod a scan has found since, makes the link to the project's own file no less right.
#[test]
fn use_path_reads_no_disk_at_the_click() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    scan(&mut m, d.path(), true, &[]);
    m.show_tab(BottomTab::Problems);
    let file = m.export_root().join(WRONG.replace('\\', "/"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let mut h = harness(m, STEEL);
    std::fs::write(&file, b"put back").unwrap();
    h.run();
    let stats = hot_calls(Hot::SlotFileStats);
    h.get_by_label(&format!("Use {RIGHT} for slot 8 of {STEEL}"))
        .click();
    h.run();
    assert_eq!(hot_calls(Hot::SlotFileStats), stats, "the window's thread");
    settle(h.state_mut());
    follows(h.state(), STEEL, 8, PACK, "used");
}

/// The candidate is checked again too: the offer of a row drawn before is refused once it names another file, or none.
#[test]
fn an_offer_that_changed_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    type_path(&mut m, STEEL, 8, WRONG);
    let offer = |stored: &str, now: &str, item: &str| MenuAction::UsePath {
        set: STEEL.into(),
        n: 8,
        offer: sdc_gui::model::slot_paths::PathHint {
            item: item.into(),
            name: "steel_rmaos.dds".into(),
            now: now.into(),
            stored: stored.into(),
            state: sdc_gui::model::slot_paths::PathState::Unchecked,
        },
    };
    let text = |m: &AppModel| m.sets_doc.as_ref().unwrap().text();
    let before = text(&m);
    let plate = format!("{PLATE}_n.png");
    for stale in [
        offer(r"textures\x.dds", RIGHT, PACK),
        offer(WRONG, r"textures\kit\steel_rmaos.dds", PACK),
        offer(WRONG, RIGHT, &plate),
    ] {
        assert_eq!(m.run_menu(stale.clone()), None);
        settle(&mut m);
        assert_eq!(text(&m), before, "{stale:?}");
    }
    let bsa = d.path().join("Other.bsa");
    let wrong = WRONG.replace('\\', "/");
    scan(&mut m, d.path(), true, &[(&wrong, &bsa, true)]);
    assert_eq!(says(&m), [""; 0], "another mod has it by now");
    assert_eq!(m.run_menu(offer(WRONG, RIGHT, PACK)), None);
    settle(&mut m);
    follows(&m, STEEL, 8, PACK, "used");
}

/// A pinned slot takes no command: Problems says so on **Unlink** and **Use {path}** instead of refusing the click.
#[test]
fn problems_offers_no_command_on_a_pinned_slot() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (HELM, &["", "_n"], ""),
            (PLATE, &["", "_f"], ""),
            (STEEL, PARTS, ""),
        ],
    );
    pick(&mut m, HELM, 7, "textures/armor/plate_f.png");
    type_path(&mut m, HELM, 8, WRONG);
    std::fs::remove_file(d.path().join("textures/armor/plate_f.png")).unwrap();
    scan(&mut m, d.path(), true, &[]);
    m.replan();
    settle(&mut m);
    m.show_tab(BottomTab::Problems);
    let names = [
        format!("Unlink slot 7 of {HELM}"),
        format!("Use {RIGHT} for slot 8 of {HELM}"),
    ];
    let mut h = harness(m, HELM);
    let off = |h: &Harness<AppModel>| {
        let is_off = |n: &String| h.get_by_label(n).accesskit_node().is_disabled();
        names.each_ref().map(is_off)
    };
    assert_eq!(off(&h), [false, false]);
    for n in [7, 8] {
        h.state_mut().set_slot_lock(HELM, n, true).unwrap();
    }
    settle(h.state_mut());
    h.run();
    assert_eq!(off(&h), [true, true]);
    h.get_by_label(&names[0]).hover();
    h.run_steps(60);
    h.get_by_label(SLOT_LOCKED);
}

/// The rows of a project of 10,000 sets know whether their slot is pinned: a warm frame asks no set's view.
#[test]
fn a_warm_problems_frame_looks_no_set_up_for_its_slot_buttons() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (HELM, &["", "_n"], ""),
            (PLATE, &["", "_n", "_rmaos"], ""),
            (STEEL, PARTS, ""),
        ],
    );
    type_path(&mut m, HELM, 8, WRONG);
    scan(&mut m, d.path(), true, &[]);
    let plate = m.sets.iter().find(|s| s.key.ends_with("plate"));
    let plate = plate.unwrap().clone();
    m.sets.extend((0..10_000).map(|i| {
        let mut s = plate.clone();
        s.key = format!("{}{i:05}", plate.key);
        s
    }));
    m.invalidate_views();
    assert!(views(&m).len() >= 10_000, "premise");
    m.show_tab(BottomTab::Problems);
    let mut h = harness(m, PLATE);
    h.get_by_label(&format!("Use {RIGHT} for slot 8 of {HELM}"));
    let asks = || hot_calls(Hot::SlotOffAsks);
    let before = asks();
    h.step();
    assert_eq!(asks() - before, 0);
}

/// Exports to the empty folder `out`: the paths the entry of `HELM` has in `slots`, each with a part of the name of the
/// texture it follows. The file is there, and the exports' record says it was made from that texture.
#[track_caller]
fn exported_to(
    m: &mut AppModel,
    out: std::path::PathBuf,
    slots: &[(u8, &str)],
    when: &str,
) -> Vec<String> {
    m.set_export_folder(out);
    settle(m);
    let (doc, notes) = export(m);
    let doc = doc.unwrap_or_else(|| panic!("{when}: no JSON: {notes}"));
    let record = engine::manifest::Manifest::at(&m.export_root());
    let record = record.read().unwrap();
    let path = |(n, from): &(u8, &str)| {
        let slot = on_disk(m, &doc, r"armor\helm.dds", *n);
        let made = record.values().find(|e| {
            let at = e.output.replace('/', "\\");
            at.eq_ignore_ascii_case(&slot)
        });
        let made = made.unwrap_or_else(|| panic!("{when}: no record of {slot}"));
        assert!(made.raw.to_string().contains(from), "{when}: {}", made.raw);
        slot
    };
    slots.iter().map(path).collect()
}

/// What an export really writes, after each way a followed file moves and each of its undos and redos: in an empty
/// folder every time, the JSON's slot names a file that is there, and the exports' record says it was made from the
/// followed texture.
#[test]
fn every_move_exports_the_slot_and_the_file_to_one_place() {
    const FUZZ: &str = "textures/armor/plate_f.png";
    const KIT: &str = "textures/kit/stone";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (HELM, &["", "_n"], ""),
            (PLATE, &["", "_n", "_roughness", "_ao", "_f"], ""),
            (KIT, &["", "_n"], ""),
        ],
    );
    let pack = pack_of(&m, PLATE);
    pick(&mut m, HELM, 6, &pack);
    pick(&mut m, HELM, 7, FUZZ);
    let mut runs = 0;
    let mut exported = |m: &mut AppModel, when: &str| {
        runs += 1;
        let out = d.path().join(format!("out/{runs}"));
        exported_to(m, out, &[(6, "plate_ao"), (7, "plate_f")], when)
    };
    let moves: [Move; 7] = [
        ("Rename outputs", |m| {
            m.set_json_value(PLATE, "rename", Some(json!(r"textures\kit\iron")))
        }),
        ("another first match", |m| {
            let first = ("match1".to_string(), Some(json!(r"kit\shield.dds")));
            m.set_json_values(PLATE, vec![("rename".into(), None), first])
        }),
        ("no diffuse", |m| {
            m.set_json_value(PLATE, "match1", None);
            settle(m);
            m.remove_member(PLATE, &format!("{PLATE}.png")).unwrap();
        }),
        ("a mapping", |m| {
            let slots = [
                (6, "textures/z/a_rmaos.dds".into()),
                (7, "textures/z/a_f.dds".into()),
            ];
            let map = TxstMap {
                plugin: "a.esp".into(),
                formid: "1".into(),
                edid: "S".into(),
                slots: slots.into(),
                base: None,
            };
            m.map_record(PLATE, map).unwrap()
        }),
        ("the file in another set", |m| {
            let done = m.drop_choice(FUZZ, KIT, DropChoice::Move);
            assert_eq!(done, DropOutcome::Joined);
        }),
        ("the mapping removed", |m| m.unmap_record(PLATE).unwrap()),
        ("another recipe", |m| {
            m.set_shader(PLATE, Some(Shader::AdvancedSkin))
        }),
    ];
    let mut at = exported(&mut m, "picked");
    for (what, go) in moves {
        let steps = m.history.undo.len();
        go(&mut m);
        settle(&mut m);
        let made = m.history.undo.len() - steps;
        let then = exported(&mut m, what);
        assert_ne!(then, at, "premise: {what} moves a file");
        for _ in 0..made {
            m.undo();
            settle(&mut m);
        }
        assert_eq!(exported(&mut m, &format!("{what}, undone")), at, "{what}");
        for _ in 0..made {
            m.redo();
            settle(&mut m);
        }
        assert_eq!(exported(&mut m, &format!("{what}, redone")), then, "{what}");
        at = then;
    }
}

/// A borrow of a borrow of a refused recipe's file: the entry at the end of the line is left out as the middle one is.
#[test]
fn a_borrow_of_a_borrow_of_a_refused_file_gets_no_entry_either() {
    use crate::slot_links::{B, E};
    const F: &str = "textures/s/far";
    let d = tempfile::tempdir().unwrap();
    let toml = "[inputs.\"textures/s/other.png\"]\nas = \"textures/b/cape.png\"\n[files.\"textures/s/cape_rmaos\"]\nmips.filter = \"box\"\n";
    std::fs::write(d.path().join("sdc.toml"), toml).unwrap();
    let borrow = |from: &str| format!("[sets.borrow]\nslot6 = \"{from}\"");
    let (from_b, from_e) = (borrow(B), borrow(E));
    let sets = [
        ("textures/s/cape", &["", "_n", "_roughness"][..], ""),
        ("textures/s/other", &["", "_n"][..], ""),
        ("textures/s/stone", &["_roughness"][..], ""),
        (B, &[][..], "share = [\"textures/s/stone_roughness.png\"]"),
        (E, &["", "_n"][..], from_b.as_str()),
        (F, &["", "_n"][..], from_e.as_str()),
    ];
    let m = cape_project(d.path(), &sets);
    let p = sdc_gui::model::pbr_export::prepare(&m).unwrap();
    let held = |set: &str| {
        let entry = p.entries.iter().find(|(id, ..)| id == set);
        entry.is_some_and(|(_, deps, _)| deps.iter().any(|x| x.refused))
    };
    assert!(held(E), "premise: {:?}", p.entries);
    assert!(held(F), "{:?}", p.entries);
}

/// The command goes by the writer's rule: a refused recipe of a set outside the run leaves its earlier file to decide.
#[test]
fn a_refused_recipe_outside_the_run_stops_the_command_only_without_its_file() {
    use crate::slot_links::{B, E};
    use sdc_gui::model::command::check::check;
    use sdc_gui::model::command::inventory::inspect;
    const F: &str = "textures/s/far";
    let d = tempfile::tempdir().unwrap();
    let toml = "[inputs.\"textures/s/other.png\"]\nas = \"textures/b/cape.png\"\n[files.\"textures/s/cape_rmaos\"]\nmips.filter = \"box\"\n";
    std::fs::write(d.path().join("sdc.toml"), toml).unwrap();
    let borrow = |from: &str| format!("[sets.borrow]\nslot6 = \"{from}\"");
    let (from_b, from_e) = (borrow(B), borrow(E));
    let sets = [
        ("textures/s/cape", &["", "_n", "_roughness"][..], ""),
        ("textures/s/other", &["", "_n"][..], ""),
        ("textures/s/stone", &["_roughness"][..], ""),
        (B, &[][..], "share = [\"textures/s/stone_roughness.png\"]"),
        (E, &["", "_n"][..], from_b.as_str()),
        (F, &["", "_n"][..], from_e.as_str()),
    ];
    let mut m = cape_project(d.path(), &sets);
    crate::partial_export::group(&mut m, "out", &[B, E]);
    m.set_group_excluded("out", true).unwrap();
    settle(&mut m);
    let file = m.output_root().join("textures/pbr/b/cape_rmaos.dds");
    let root = crate::command_check::saved(m);
    let blocks = || {
        let m = crate::command_check::headless(&root, None);
        let seen = inspect(&m, &engine::api::CancelToken::default()).unwrap();
        let said = check(&m, &seen);
        let written = sdc_gui::model::pbr_export::prepare(&m).unwrap();
        assert!(written.entries.iter().any(|(id, ..)| id == F), "premise");
        (said.blocks.iter())
            .filter(|b| b.text.contains("cape_rmaos"))
            .count()
    };
    assert!(blocks() > 0, "without the file");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"an earlier export's").unwrap();
    assert_eq!(blocks(), 0, "with the file");
    let mut m = crate::command_check::headless(&root, None);
    m.export_mode = None;
    export_through(&mut m);
    idle_long(&mut m);
    let text = std::fs::read_to_string(pgp_json_path(&m)).unwrap();
    assert!(text.contains(r"s\\far"), "{text}");
}
