//! Note RG: a slot path that names one of the project's own files follows that file, wherever it is written.
use crate::slot_links::{cape_project, settle};
use crate::support::*;
use engine::shader::Shader;
use sdc_gui::model::bottom::{problems, At, Problem};
use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::pbr_export::json_entries;
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::sets::*;
use sdc_gui::model::AppModel;
use sdc_gui::pgp::writer::document;
use sdc_gui::sets_doc::TxstMap;
use sdc_gui::worker::WorkerMsg;
use serde_json::{json, Value};
use std::path::Path;

/// A PBR set with no diffuse of its own, whose RMAOS is packed from its parts.
const STEEL: &str = "textures/armor/steel";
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

fn type_path(m: &mut AppModel, set: &str, n: u8, path: &str) {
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

fn eye(dir: &Path) -> AppModel {
    cape_project(dir, &[(PLATE, &["", "_n"], ""), (STEEL, PARTS, "")])
}

fn gone_rows(m: &AppModel) -> Vec<Problem> {
    let of = |p: &&Problem| {
        p.text
            .contains("is linked to a texture that is not written")
    };
    problems(m).iter().filter(of).cloned().collect()
}

/// The owner's set: no diffuse, its own RMAOS in slot 8. Picked and typed, while its files are under `textures\pbr\` (a
/// borrowed albedo puts them there) and while they are not, through a move out and back, undo and redo.
#[test]
fn a_slot_that_names_the_sets_own_rmaos_follows_it_out_of_pbr_and_back() {
    for typed in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = eye(d.path());
        borrow(&mut m, STEEL, 1, Some(PLATE));
        let under = game(&m, PACK);
        assert!(under.starts_with(r"textures\pbr\"), "premise: {under}");
        if typed {
            type_path(&mut m, STEEL, 8, &under.replace('\\', "/"));
        } else {
            pick(&mut m, STEEL, 8, PACK);
        }
        follows(&m, STEEL, 8, PACK, "at once");
        borrow(&mut m, STEEL, 1, None);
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
        borrow(&mut m, STEEL, 1, Some(PLATE));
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
    let check = |m: &AppModel, when: &str| {
        let id = holder(m);
        follows(m, HELM, 6, &pack_of(m, &id), &format!("{when} ({id})"));
        follows(m, HELM, 7, FUZZ, when);
    };
    check(&m, "picked");
    m.rename_set(PLATE, "textures/armor/shield").unwrap();
    settle(&mut m);
    assert_eq!(holder(&m), "textures/armor/shield");
    check(&m, "the set renamed");
    m.undo();
    settle(&mut m);
    check(&m, "undone");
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
    check(&m, "read under another name");
    m.undo();
    settle(&mut m);
    check(&m, "undone");
    m.redo();
    settle(&mut m);
    check(&m, "redone");
    assert!(m.clear_input_alias(&keys), "{}", m.status_line);
    settle(&mut m);
    assert_eq!(holder(&m), PLATE);
    check(&m, "the aliases removed");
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
    m.clear_output_name(STEEL);
    settle(&mut m);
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
    let lend = "[sets.borrow]\nslot6 = \"textures/armor/steel\"";
    let d = tempfile::tempdir().unwrap();
    let mut m = cape_project(
        d.path(),
        &[
            (first, &[""], ""),
            (one, &[""], lend),
            (two, &[""], lend),
            (HELM, &[""], ""),
            (STEEL, PARTS, ""),
        ],
    );
    pick(&mut m, HELM, 8, PACK);
    let before = game(&m, PACK);
    assert_eq!(before, r"textures\pbr\b\one_rmaos.dds", "premise");
    m.move_to_group(&[first.into(), two.into()], GroupTarget::New("Kit".into()))
        .unwrap();
    settle(&mut m);
    assert_eq!(m.pick_waits(), None, "no output waits for a plan");
    assert_eq!(game(&m, PACK), r"textures\pbr\c\two_rmaos.dds");
    follows(&m, HELM, 8, PACK, "grouped");
    m.ungroup("Kit").unwrap();
    settle(&mut m);
    assert_eq!(game(&m, PACK), before);
    follows(&m, HELM, 8, PACK, "ungrouped");
}

/// Note FL: the fast plan of an edit rebuilds the views from the texture, too.
#[test]
fn a_partial_plan_keeps_the_slot_on_its_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut m = eye(d.path());
    borrow(&mut m, STEEL, 1, Some(PLATE));
    pick(&mut m, STEEL, 8, PACK);
    borrow(&mut m, STEEL, 1, None);
    follows(&m, STEEL, 8, PACK, "premise: moved out");
    m.hold_plan_results = true;
    m.set_field(PACK, "mips.filter", json!("box"));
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
    let v = view(&m, STEEL);
    assert_eq!(v.linked[&8].item.as_deref(), Some(PACK));
    assert_eq!(
        v.settings["slot8"],
        json!(r"textures\armor\steel_rmaos.dds")
    );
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
            (east, &["_f"], ""),
            (west, &["_f"], ""),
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

/// Notes RG4: a slot write waits for the settled plan, is one undo step with its texture, and is none when it changes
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
    for cmd in [
        SlotCommand::Path(under.clone()),
        SlotCommand::Clear,
        SlotCommand::RemoveSlotKey,
    ] {
        let why = m.set_slot_command(STEEL, 8, cmd.clone()).unwrap_err();
        assert!(why.contains("still planning"), "{cmd:?}: {why}");
    }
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
